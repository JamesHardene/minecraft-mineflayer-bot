using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

[assembly: AssemblyTitle("MCBot")]
[assembly: AssemblyProduct("MCBot")]
[assembly: AssemblyVersion("2.0.7.0")]
[assembly: AssemblyFileVersion("2.0.7.0")]

internal static class Launcher
{
    static readonly string Cache=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"MCBot.Launcher");
    static string report;
    static Action<string,int> update;
    static readonly CancellationTokenSource Cancel=new CancellationTokenSource();

    static string Hash(Stream stream)
    {
        using(var sha=SHA256.Create())return BitConverter.ToString(sha.ComputeHash(stream)).Replace("-","");
    }

    static void Log(string text)
    {
        if(report!=null)File.AppendAllText(report,text+Environment.NewLine);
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

    static int Run(string args)
    {
        Directory.CreateDirectory(Cache);
        string app=ExtractApp();
        Log("app="+app);
        Log("Self-contained Windows package");
        Cancel.Token.ThrowIfCancellationRequested();
        var info=new ProcessStartInfo(Path.Combine(app,"MCBot.exe"),args){WorkingDirectory=app,UseShellExecute=false};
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
