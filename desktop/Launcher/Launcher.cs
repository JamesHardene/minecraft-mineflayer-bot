using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Security.Cryptography;
using System.Threading;
using System.Windows.Forms;

[assembly: AssemblyTitle("MCBot")]
[assembly: AssemblyProduct("MCBot")]
[assembly: AssemblyVersion("2.0.12.0")]
[assembly: AssemblyFileVersion("2.0.12.0")]

internal static class Launcher
{
    static readonly string Cache=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"MCBot.Launcher");
    static string report;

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
        {
            try{if(!mutex.WaitOne(0))return 0;}catch(AbandonedMutexException){}
            try
            {
                return Run(command);
            }
            catch(Exception ex)
            {
                Log(ex.ToString());
                if(report==null)MessageBox.Show("无法启动 MCBot。\n"+ex.GetBaseException().Message,"MCBot",MessageBoxButtons.OK,MessageBoxIcon.Error);
                return 1;
            }
            finally{mutex.ReleaseMutex();}
        }
    }
}
