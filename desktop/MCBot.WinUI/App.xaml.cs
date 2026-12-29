using Microsoft.UI.Xaml;

namespace MCBot;

public partial class App : Application
{
    public static MainWindow Main { get; private set; } = null!;
    public static string? VerificationDirectory { get; } = ReadVerificationDirectory();
    private static string? backendError;
    public static Core.BackendService? Backend { get; private set; } = VerificationDirectory==null?TryCreateBackend():null;
    public static Core.SettingsStore Settings { get; private set; } = CreateSettings();
    private static string DataDirectory => VerificationDirectory ?? (Backend is {} backend
        ? Path.GetDirectoryName(backend.ConfigFilePath)! : Core.BackendService.DefaultDirectory);
    internal static string RuntimeLogFilePath => Path.Combine(VerificationDirectory ?? Backend?.DataDirectory ??
        Path.Combine(Core.BackendService.DefaultDirectory,"data"),"runtime.log");
    public static Core.LoginPasswordStore LoginPassword { get; private set; } = new(
        VerificationDirectory==null?null:Path.Combine(DataDirectory,"login-password.json"),new Services.WindowsPasswordProtector());
    public static Core.SetupStateStore SetupState { get; private set; } = new(Path.Combine(DataDirectory,"setup-state.json"));
    public static Core.DemoSession Session { get; private set; } = new(
        VerificationDirectory==null?null:CreateHistory(),
        ()=>Settings.Get("MC_HOST"), Backend, enableDemo:VerificationDirectory!=null);
    public static Core.UpdateService Updates { get; } = new();
    internal static bool Closing { get; set; }
    internal static Func<Task<string?>>? FlushLoginPasswordEdits { get; set; }
    internal static Task<string?>? PendingSetupSave { get; set; }

    private static Core.ChatHistoryStore CreateHistory() =>
        new(Path.Combine(DataDirectory,"chat-history.json"),sensitiveCommandProvider:()=>Settings.Get("MC_LOGIN_COMMAND"),
            runtimeLogPath:RuntimeLogFilePath);

    private static Core.BackendService? TryCreateBackend()
    {
        try{return new Core.BackendService();}
        catch(Exception ex){backendError=ex.Message;return null;}
    }
    private static Core.SettingsStore CreateSettings()
    {
        if(VerificationDirectory is {} path)return new Core.SettingsStore(Path.Combine(path,"test-settings.json"));
        return new Core.SettingsStore(backendSave:Backend==null
            ? (_,_,_)=>Task.FromResult<string?>("Rust 后端不可用。") : Backend.SaveConfigurationAsync);
    }
    internal static async Task<string?> FlushPendingEditsAsync()
    {
        if(PendingSetupSave is {} setup&&await setup is {} setupError)return setupError;
        if(FlushLoginPasswordEdits!=null&&await FlushLoginPasswordEdits() is {} error)return error;
        return await Settings.FlushAsync();
    }
    public App()
    {
        InitializeComponent();
        UnhandledException += (_, e) =>
        {
            LogRuntimeError("界面异常",e.Exception.GetType().Name+"："+e.Exception.Message);
            try
            {
                Directory.CreateDirectory(DataDirectory);
                File.WriteAllText(Path.Combine(DataDirectory,"crash.txt"),e.Exception.GetType().Name+Environment.NewLine+e.Exception.StackTrace);
            }
            catch(IOException) { }
            catch(UnauthorizedAccessException) { }
        };
    }
    internal static void LogRuntimeError(string source,string detail) =>
        Core.RuntimeLog.Write(RuntimeLogFilePath,"error",source,detail);
    internal static void LogRuntimeInfo(string source,string detail) =>
        Core.RuntimeLog.Write(RuntimeLogFilePath,"info",source,detail);
    private static string? ReadVerificationDirectory()
    {
        var args=Environment.GetCommandLineArgs();
        var index=Array.IndexOf(args,"--verify");
        return index>=0&&index+1<args.Length?Path.GetFullPath(args[index+1]):null;
    }
    protected override async void OnLaunched(LaunchActivatedEventArgs args)
    {
        Main = new MainWindow();
        Main.SetReady(false);
        Main.Activate();
        if(VerificationDirectory is {} directory)
        {
            await LoginPassword.LoadAsync();
            Main.SetReady(true);
            await Task.Delay(1000);
            await Main.RunVerificationAsync(directory);
            if(Environment.GetCommandLineArgs().Contains("--exit-after-verify"))
            {
                await Task.Delay(500);
                Main.Close();
            }
            return;
        }
        await InitializeDesktopAsync();
    }

    internal static async Task ResetAsync()
    {
        if(VerificationDirectory!=null||Backend is not {Ready:true} current)
            throw new InvalidOperationException("后端尚未就绪，无法确认机器人是否已停止。");
        if(Session.Busy)throw new InvalidOperationException("机器人正在启动或停止，请稍后重试。");
        // Drain pending edits before stopping the daemon. Invalid drafts are discarded.
        await FlushPendingEditsAsync();
        await Core.LocalDataReset.ResetAsync(current,Session.History);
        await current.DisposeAsync();
        FlushLoginPasswordEdits=null;
        PendingSetupSave=null;
        Backend=TryCreateBackend();
        Settings=CreateSettings();
        LoginPassword=new(null,new Services.WindowsPasswordProtector());
        SetupState=new(Path.Combine(DataDirectory,"setup-state.json"));
        Session=new(null,()=>Settings.Get("MC_HOST"),Backend,enableDemo:false);

        // A fresh frame discards all cached pages, including password editors and chat.
        var old=Main;
        Main=new MainWindow();
        Main.SetReady(false);
        Main.Activate();
        old.CloseAfterReset();
        await InitializeDesktopAsync();
    }

    private static async Task InitializeDesktopAsync()
    {
        try
        {
            if(Backend==null)throw new InvalidOperationException(backendError??"Rust 后端不可用。");
            var values=await Backend.GetConfigurationAsync();
            if(Closing)return;
            Settings.LoadBackendValues(values,Backend.PasswordConfigured,Backend.AiApiKeyConfigured);
            var history=await Task.Run(CreateHistory);
            if(Closing)return;
            Session.LoadHistory(history);
            Settings.Changed+=key=>
            {
                if(key is "MC_HOST" or "MC_PORT" or "MC_USERNAME")Session.ClearUnrelatedKick(Settings);
            };
            await Session.ConnectIfRunningAsync(Settings);
            if(Closing)return;
            Main.SetReady(true);
            LogRuntimeInfo("启动","桌面界面已就绪。");
        }
        catch(Exception ex)
        {
            if(!Closing)Main.ShowStartupError(ex.Message);
            return;
        }
        var needsSetup=!SetupState.Completed||Settings.Get("MC_HOST")=="play.example.com"||Settings.Get("MC_USERNAME")=="BotName";
        if(needsSetup && !Session.Running && !Closing)
        {
            if(Main.Content is FrameworkElement root&&root.XamlRoot==null)
            {
                var loaded=new TaskCompletionSource();
                RoutedEventHandler? onLoaded=null;
                onLoaded=(_,_)=>{root.Loaded-=onLoaded;loaded.TrySetResult();};
                root.Loaded+=onLoaded;
                await loaded.Task;
            }
            if(!Closing)await Main.ShowFirstRunSetupAsync();
        }
    }
}
