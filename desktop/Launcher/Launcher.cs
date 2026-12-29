using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Net.Http;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("MCBot")]
[assembly: AssemblyProduct("MCBot")]
[assembly: AssemblyVersion("2.0.5.0")]

internal static class Launcher
{
    const string WindowsUrl="https://download.microsoft.com/download/8eb5473d-5663-4337-a1ca-aa5030b9b194/WindowsAppRuntimeInstall-x64.exe";
    const string WindowsHash="7C092E85FC1E3E7CB2BD7D549AAAB03CAF924131F15D9B20B1855457A98205AA";
    const string NetUrl="https://builds.dotnet.microsoft.com/dotnet/Runtime/10.0.16/dotnet-runtime-10.0.16-win-x64.zip";
    const string NetHash="D1259EDDBD6DCBCEEE3EC848373BBD22DFFC49961807FEA1912E2DA29CE61E74";
    static readonly string Cache=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"MCBot.Launcher");
    static readonly string Net=Path.Combine(Cache,"dotnet-10.0.16");
    static string report;
    static Action<string,int> update;
    static Action<bool> showSetup;
    static readonly CancellationTokenSource Cancel=new CancellationTokenSource();

    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr LoadLibraryEx(string filename,IntPtr reserved,uint flags);
    [DllImport("kernel32.dll", CharSet=CharSet.Ansi,ExactSpelling=true)]
    static extern IntPtr GetProcAddress(IntPtr module,string name);
    delegate int Init(uint majorMinor,IntPtr tag,ulong version,uint flags);
    delegate void Shutdown();

    static bool HasWindowsRuntime(string app)
    {
        var module=LoadLibraryEx(Path.Combine(app,"Microsoft.WindowsAppRuntime.Bootstrap.dll"),IntPtr.Zero,0x1100);
        if(module==IntPtr.Zero)throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        var init=(Init)Marshal.GetDelegateForFunctionPointer(GetProcAddress(module,"MddBootstrapInitialize2"),typeof(Init));
        int result=init(0x10008,IntPtr.Zero,0x1F4003E2085E0000UL,0);
        if(result<0){Log("Windows App Runtime: 0x"+result.ToString("X8"));return false;}
        ((Shutdown)Marshal.GetDelegateForFunctionPointer(GetProcAddress(module,"MddBootstrapShutdown"),typeof(Shutdown)))();
        return true;
    }

    static bool HasNet(string root)
    {
        if(String.IsNullOrEmpty(root)||!Path.IsPathRooted(root)||!File.Exists(Path.Combine(root,"dotnet.exe")))return false;
        var shared=Path.Combine(root,"shared","Microsoft.NETCore.App");
        if(!Directory.Exists(shared))return false;
        foreach(var folder in Directory.GetDirectories(shared,"10.0.*"))
        {
            Version v;
            if(Version.TryParse(Path.GetFileName(folder),out v)&&v.Major==10&&v.Minor==0&&
               File.Exists(Path.Combine(folder,"hostpolicy.dll"))&&File.Exists(Path.Combine(folder,"coreclr.dll")))return true;
        }
        return false;
    }

    static string Hash(Stream stream)
    {
        using(var sha=SHA256.Create())return BitConverter.ToString(sha.ComputeHash(stream)).Replace("-","");
    }

    static void Log(string text)
    {
        if(report!=null)File.AppendAllText(report,text+Environment.NewLine);
    }

    static async Task Download(string label,string url,string path,string expected)
    {
        update("正在下载 "+label,0);
        ServicePointManager.SecurityProtocol=SecurityProtocolType.Tls12;
        using(var timeout=CancellationTokenSource.CreateLinkedTokenSource(Cancel.Token))
        using(var client=new HttpClient())
        {
            timeout.CancelAfter(TimeSpan.FromMinutes(15));
            using(var response=await client.GetAsync(url,HttpCompletionOption.ResponseHeadersRead,timeout.Token))
            {
                response.EnsureSuccessStatusCode();
                long total=response.Content.Headers.ContentLength??0;
                using(var input=await response.Content.ReadAsStreamAsync())
                using(var file=new FileStream(path,FileMode.CreateNew,FileAccess.ReadWrite,FileShare.None))
                {
                    byte[] buffer=new byte[81920];
                    int read,last=-1;
                    while((read=await input.ReadAsync(buffer,0,buffer.Length,timeout.Token))>0)
                    {
                        file.Write(buffer,0,read);
                        if(file.Length>160*1024*1024)throw new InvalidDataException("运行库文件过大。");
                        int percent=total<=0?0:(int)Math.Min(100,file.Length*100/total);
                        if(percent!=last){update("正在下载 "+label+"   "+percent+"%",percent);last=percent;}
                    }
                    file.Position=0;
                    if(Hash(file)!=expected)throw new InvalidDataException(label+" 文件校验失败，已取消安装。");
                }
            }
        }
    }

    static string ExtractApp()
    {
        var assembly=Assembly.GetExecutingAssembly();
        using(var payload=assembly.GetManifestResourceStream("app.zip"))
        {
            string path=Path.Combine(Cache,"app-"+Hash(payload).Substring(0,24));
            if(Directory.Exists(path))
            {
                bool valid=true;
                using(var list=new StreamReader(assembly.GetManifestResourceStream("files.txt")))
                {
                    string line;
                    while((line=list.ReadLine())!=null)
                    {
                        var file=Path.Combine(path,line.Substring(65));
                        if(!File.Exists(file)){valid=false;break;}
                        using(var stream=new FileStream(file,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete))
                            if(Hash(stream)!=line.Substring(0,64)){valid=false;break;}
                    }
                }
                if(valid)return path;
                Directory.Move(path,path+".incomplete-"+Guid.NewGuid().ToString("N"));
            }
            update("正在准备 MCBot…",0);
            payload.Position=0;
            string stage=path+"-"+Guid.NewGuid().ToString("N");
            using(var zip=new ZipArchive(payload,ZipArchiveMode.Read))zip.ExtractToDirectory(stage);
            Directory.Move(stage,path);
            return path;
        }
    }

    static async Task<int> Run(string args)
    {
        Directory.CreateDirectory(Cache);
        string app=ExtractApp();
        Log("app="+app);
#if FULL
        Log("Self-contained");
        await Task.FromResult(0);
#else
        string netRoot=null;
        foreach(string root in new[]{Registry.GetValue(@"HKEY_LOCAL_MACHINE\SOFTWARE\dotnet\Setup\InstalledVersions\x64","InstallLocation",null) as string,
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),"dotnet"),Net})
            if(HasNet(root)){netRoot=root;break;}
        bool windows=HasWindowsRuntime(app);
        Log("WindowsRuntime="+windows+" .NET="+netRoot);
        if(!windows||netRoot==null)
        {
            showSetup(true);
            var temp=Directory.CreateDirectory(Path.Combine(Cache,"setup-"+Guid.NewGuid().ToString("N"))).FullName;
            try
            {
                if(netRoot==null)
                {
                    var file=Path.Combine(temp,"runtime.zip");
                    await Download(".NET 10",NetUrl,file,NetHash);
                    update("正在配置 .NET 10…",100);
                    string stage=Path.Combine(temp,"runtime");
                    ZipFile.ExtractToDirectory(file,stage);
                    if(!HasNet(stage))throw new InvalidDataException(".NET 10 运行库不完整。");
                    if(Directory.Exists(Net))Directory.Move(Net,Net+".incomplete-"+Guid.NewGuid().ToString("N"));
                    Directory.Move(stage,Net);
                    netRoot=Net;
                }
                if(!windows)
                {
                    string installer=Path.Combine(temp,"WindowsAppRuntimeInstall-x64.exe");
                    await Download("Windows App Runtime 1.8",WindowsUrl,installer,WindowsHash);
                    Cancel.Token.ThrowIfCancellationRequested();
                    update("正在安装 Windows App Runtime 1.8…",100);
                    using(var process=Process.Start(new ProcessStartInfo(installer,"--quiet"){WorkingDirectory=temp,UseShellExecute=false,CreateNoWindow=true}))
                    {
                        process.WaitForExit();
                        Log("Microsoft installer: "+process.ExitCode);
                        if(!HasWindowsRuntime(app))throw new InvalidOperationException("Windows App Runtime 1.8 安装失败（0x"+process.ExitCode.ToString("X8")+"）。请检查 Windows 应用安装权限。");
                    }
                }
            }
            finally
            {
                showSetup(false);
                try{Directory.Delete(temp,true);}catch(IOException){}catch(UnauthorizedAccessException){}
            }
        }
#endif
        Cancel.Token.ThrowIfCancellationRequested();
        var info=new ProcessStartInfo(Path.Combine(app,"MCBot.exe"),args){WorkingDirectory=app,UseShellExecute=false};
#if !FULL
        info.EnvironmentVariables["DOTNET_ROOT_X64"]=netRoot;
        info.EnvironmentVariables["DOTNET_ROOT"]=netRoot;
#endif
        using(var child=Process.Start(info))
        {
            if(report!=null){child.WaitForExit();return child.ExitCode;}
            if(!child.WaitForExit(1500))return 0;
            if(child.ExitCode!=0)throw new InvalidOperationException("启动失败（0x"+child.ExitCode.ToString("X8")+"）。");
            return 0;
        }
    }

    [STAThread]
    static int Main(string[] args)
    {
        var command="";
        if(args.Length!=0)
        {
            if(args.Length!=2||args[0]!="--verify")return 2;
            var folder=Directory.CreateDirectory(Path.GetFullPath(args[1])).FullName.TrimEnd('\\');
            report=Path.Combine(folder,"launcher.log");
            command="--verify \""+folder+"\" --features-only --exit-after-verify";
        }
        Application.EnableVisualStyles();
        using(var mutex=new Mutex(false,@"Local\JamesHardene.MCBot.Launcher"))
        using(var form=new Form{Text="MCBot 运行库安装",StartPosition=FormStartPosition.CenterScreen,ClientSize=new Size(410,88),
            ShowInTaskbar=false,FormBorderStyle=FormBorderStyle.FixedToolWindow,MaximizeBox=false,MinimizeBox=false})
        {
            try{if(!mutex.WaitOne(0))return 0;}catch(AbandonedMutexException){}
            try
            {
                var label=new Label{Left=18,Top=16,Width=375,Height=26,Text="正在启动 MCBot…"};
                var bar=new ProgressBar{Left=18,Top=50,Width=374,Height=8,Style=ProgressBarStyle.Marquee};
                form.Controls.Add(label);form.Controls.Add(bar);
                var handle=form.Handle;
                showSetup=visible=>{
                    if(report!=null)return;
                    form.Invoke((Action)delegate{
                        if(visible)form.Show();
                        else form.Hide();
                    });
                };
                update=(text,percent)=>form.BeginInvoke((Action)delegate{
                    label.Text=text;
                    bar.Style=percent>0&&percent<100?ProgressBarStyle.Continuous:ProgressBarStyle.Marquee;
                    bar.Value=percent;
                });
                var task=Task.Run(()=>Run(command));
                form.FormClosing+=(sender,e)=>{if(!task.IsCompleted){e.Cancel=true;Cancel.Cancel();form.Hide();}};
                using(var timer=new System.Windows.Forms.Timer{Interval=100})
                {
                    timer.Tick+=delegate{
                        if(task.IsCompleted){timer.Stop();form.Close();Application.ExitThread();}
                    };
                    timer.Start();
                    Application.Run();
                }
                return task.GetAwaiter().GetResult();
            }
            catch(Exception ex)
            {
                if(Cancel.IsCancellationRequested)return 1;
                Log(ex.ToString());
                if(report==null)MessageBox.Show("无法启动 MCBot。\n"+ex.GetBaseException().Message+"\n请检查网络或运行库安装权限后重试。","MCBot",MessageBoxButtons.OK,MessageBoxIcon.Error);
                return 1;
            }
            finally{mutex.ReleaseMutex();}
        }
    }
}
