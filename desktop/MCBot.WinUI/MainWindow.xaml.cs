using MCBot.Core;
using MCBot.Views;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Windows.Graphics;
using Windows.UI.ViewManagement;
using System.Runtime.InteropServices;

namespace MCBot;

public sealed partial class MainWindow : Window
{
    private readonly Dictionary<string,Type> pageTypes = new()
    {
        ["主页"]=typeof(HomePage), ["配置"]=typeof(ConfigurationPage),
        ["AI"]=typeof(AiPage), ["对话"]=typeof(ChatPage), ["关于"]=typeof(AboutPage)
    };
    private readonly Dictionary<string,Page> pageInstances = new();
    private bool selecting;
    private readonly Microsoft.UI.Dispatching.DispatcherQueueTimer resizeTimer;
    private const int ResizeIntervalMs=66;
    private long lastResize;
    private readonly UISettings uiSettings = new();
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? settingsNoticeTimer;
    public string CurrentPage { get; private set; } = "主页";
    public string? SearchTarget { get; private set; }
    public MainWindow()
    {
        InitializeComponent();
        Title = "MCBot";
        SystemBackdrop = new MicaBackdrop();
        ExtendsContentIntoTitleBar=true;
        SetTitleBar(AppTitleBar);
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory,"Assets","MCBot.ico"));
        if(AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth=560;
            presenter.PreferredMinimumHeight=480;
        }
        var area=DisplayArea.GetFromWindowId(AppWindow.Id,DisplayAreaFallback.Primary).WorkArea;
        var scale=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this))/96d;
        var width=Math.Min((int)(1220*scale),(int)(area.Width*.9));
        var height=Math.Min((int)(800*scale),(int)(area.Height*.9));
        AppWindow.MoveAndResize(new RectInt32(area.X+(area.Width-width)/2,area.Y+(area.Height-height)/2,width,height));
        Root.ActualThemeChanged+=(_,_)=>ApplyCaptionTheme();
        resizeTimer=Root.DispatcherQueue.CreateTimer();
        resizeTimer.Interval=TimeSpan.FromMilliseconds(ResizeIntervalMs);
        resizeTimer.IsRepeating=true;
        resizeTimer.Tick+=(_,_)=>RefreshResize();
        Closed+=(_,_)=>resizeTimer.Stop();
        Root.SizeChanged+=WindowLayoutChanged;
        ApplyCaptionTheme();
        AppWindow.Closing+=FlushBeforeClosing;
        App.Session.StoppedByServer+=reason=>
        {
            SettingsNotice.Severity=InfoBarSeverity.Warning;
            SettingsNotice.Title="被服务器踢出，机器人已停止";
            SettingsNotice.Message=reason+"\n可在主页点击「打开」重新连接。";
            ShowTimedNotice();
        };
        NavigateTo("主页");
    }
    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(IntPtr window);
    private void WindowLayoutChanged(object sender,SizeChangedEventArgs args)
    {
        var width=args.NewSize.Width;
        var searchWidth=width<720?180:340;
        if(SearchBox.Width!=searchWidth)SearchBox.Width=searchWidth;
        // Keep the title bar live. Coalesce only bursts of small changes to
        // avoid rebuilding the whole navigation tree for each drag event.
        var now=Environment.TickCount64;
        var elapsed=now-lastResize;
        lastResize=now;
        if(elapsed>ResizeIntervalMs||Math.Abs(width-args.PreviousSize.Width)>width*.15||
           Math.Abs(args.NewSize.Height-args.PreviousSize.Height)>args.NewSize.Height*.15||
           AppWindow.Presenter is not OverlappedPresenter {State:OverlappedPresenterState.Restored})
        {
            FinishResize();
            return;
        }
        if(resizeTimer.IsRunning||Nav.ActualWidth<=0||Nav.ActualHeight<=0)return;
        Nav.Width=Nav.ActualWidth;
        Nav.Height=Nav.ActualHeight;
        Nav.HorizontalAlignment=HorizontalAlignment.Left;
        Nav.VerticalAlignment=VerticalAlignment.Top;
        resizeTimer.Start();
    }
    private void RefreshResize()
    {
        if(Environment.TickCount64-lastResize>=ResizeIntervalMs)
        {
            FinishResize();
            return;
        }
        var height=Root.RowDefinitions[1].ActualHeight;
        if(Nav.Width!=Root.ActualWidth)Nav.Width=Root.ActualWidth;
        if(Nav.Height!=height)Nav.Height=height;
    }
    private void FinishResize()
    {
        if(!resizeTimer.IsRunning)return;
        resizeTimer.Stop();
        Nav.ClearValue(FrameworkElement.WidthProperty);
        Nav.ClearValue(FrameworkElement.HeightProperty);
        Nav.ClearValue(FrameworkElement.HorizontalAlignmentProperty);
        Nav.ClearValue(FrameworkElement.VerticalAlignmentProperty);
    }
    private void ApplyCaptionTheme()
    {
        AppWindow.TitleBar.ButtonBackgroundColor=Colors.Transparent;
        AppWindow.TitleBar.ButtonInactiveBackgroundColor=Colors.Transparent;
        AppWindow.TitleBar.ButtonForegroundColor=Root.ActualTheme==ElementTheme.Dark?Colors.White:Colors.Black;
    }
    internal void SetReady(bool ready)
    {
        Nav.IsEnabled=ready;
        SearchBox.IsEnabled=ready;
    }
    internal void ShowStartupError(string reason)
    {
        App.LogRuntimeError("启动",reason);
        SettingsNotice.Severity=InfoBarSeverity.Error;
        SettingsNotice.Title="无法加载机器人配置";
        SettingsNotice.Message=reason;
        SettingsNotice.IsClosable=false;
        OpenNotice();
    }
    public void SetTheme(ElementTheme theme) => Root.RequestedTheme=theme;
    public void ShowSettingsNotice(bool succeeded,string message,string? settingName=null)
    {
        if(!succeeded)App.LogRuntimeError(settingName??"配置",message);
        SettingsNotice.Severity=succeeded?InfoBarSeverity.Success:InfoBarSeverity.Error;
        var applied= succeeded && string.Equals(message.TrimEnd('。','.'),'已应用',StringComparison.Ordinal);
        SettingsNotice.Title=applied?"已应用":succeeded?"修改成功":$"{settingName??"配置"}修改失败";
        SettingsNotice.Message=applied?string.Empty:message;
        ShowTimedNotice();
    }
    private Storyboard? noticeEntrance;
    private void OpenNotice()
    {
        settingsNoticeTimer?.Stop();
        noticeEntrance?.Stop();
        SettingsNotice.IsOpen=true;
        if(!uiSettings.AnimationsEnabled)return;
        SettingsNotice.UpdateLayout();
        var slide=new TranslateTransform();
        SettingsNotice.RenderTransform=slide;
        noticeEntrance=new Storyboard();
        var animation=new DoubleAnimation
        {
            From=SettingsNotice.ActualWidth+SettingsNotice.Margin.Right,To=0,
            Duration=new Duration(TimeSpan.FromMilliseconds(250)),
            EasingFunction=new CubicEase{EasingMode=EasingMode.EaseOut},
            FillBehavior=FillBehavior.Stop
        };
        Storyboard.SetTarget(animation,slide);
        Storyboard.SetTargetProperty(animation,"X");
        noticeEntrance.Children.Add(animation);
        noticeEntrance.Begin();
    }
    private void ShowTimedNotice()
    {
        SettingsNotice.IsClosable=true;
        OpenNotice();
        if(settingsNoticeTimer==null)
        {
            settingsNoticeTimer=Root.DispatcherQueue.CreateTimer();
            settingsNoticeTimer.Tick+=(_,_)=>
            {
                settingsNoticeTimer.Stop();
                SettingsNotice.IsOpen=false;
            };
        }
        settingsNoticeTimer.Interval=TimeSpan.FromSeconds(4.5);
        settingsNoticeTimer.Stop();
        settingsNoticeTimer.Start();
    }
    private bool closeAfterSaving;
    private bool closeInProgress;
    private bool resetting;
    internal void CloseAfterReset()
    {
        closeAfterSaving=true;
        settingsNoticeTimer?.Stop();
        Close();
    }
    internal async Task ConfirmResetAsync()
    {
        if(resetting||closeInProgress||App.Closing)return;
        resetting=true;
        try
        {
            var confirmation=AboutPage.ResetConfirmation(Root.XamlRoot);
            if(await confirmation.ShowAsync()!=ContentDialogResult.Primary)return;
            SetReady(false);
            ContentFrame.IsEnabled=false;
            SettingsNotice.IsOpen=false;
            await App.ResetAsync();
        }
        catch(Exception ex)
        {
            App.LogRuntimeError("数据重置",ex.GetType().Name+"："+ex.Message);
            if(App.Main!=this)return;
            SetReady(true);
            ContentFrame.IsEnabled=true;
            SettingsNotice.Title="数据重置失败";
            SettingsNotice.Message=ex.Message;
            SettingsNotice.Severity=InfoBarSeverity.Error;
            ShowTimedNotice();
        }
        finally{resetting=false;}
    }
    private async void FlushBeforeClosing(AppWindow sender,AppWindowClosingEventArgs args)
    {
        if(closeAfterSaving)return;
        args.Cancel=true;
        if(closeInProgress||resetting)return;
        closeInProgress=true;
        try
        {
            if(await App.FlushPendingEditsAsync() is {} warning)
            {
                // An open setup dialog already shows the save failure inline.
                if(setupShowing)return;
                var result=await new ContentDialog
                {
                    XamlRoot=Root.XamlRoot,RequestedTheme=Root.ActualTheme,
                    Title="部分配置尚未保存",
                    Content=warning+" 返回后可以重试，直接退出会丢失尚未保存的修改。",
                    PrimaryButtonText="返回修改",SecondaryButtonText="仍然退出",
                    DefaultButton=ContentDialogButton.Primary
                }.ShowAsync();
                if(result!=ContentDialogResult.Secondary)return;
            }
            if(setupShowing && App.PendingSetupSave!=null)return;
            App.Closing=true;
            SetReady(false);
            ContentFrame.IsEnabled=false;
            if(App.Backend!=null)await App.Backend.DisposeAsync();
            while(!await App.Session.History.FlushAsync())
            {
                var result=await new ContentDialog
                {
                    XamlRoot=Root.XamlRoot,Title="本机聊天记录未保存",
                    Content=App.Session.History.PersistenceWarning??"写入失败，请检查磁盘空间。",
                    PrimaryButtonText="重试保存",SecondaryButtonText="仍然退出",
                    DefaultButton=ContentDialogButton.Primary
                }.ShowAsync();
                if(result==ContentDialogResult.Secondary)break;
            }
            closeAfterSaving=true;
            DispatcherQueue.TryEnqueue(Close);
        }
        finally{closeInProgress=false;}
    }
    private bool setupShowing;
    internal async Task ShowFirstRunSetupAsync(bool reopening=false)
    {
        if(setupShowing||Root.XamlRoot==null)return;
        setupShowing=true;
        try {await new FirstRunSetupDialog(Root.XamlRoot,reopening).ShowAsync();}
        finally {setupShowing=false;}
    }
    public void NavigateTo(string name,string? target=null)
    {
        if(!pageTypes.TryGetValue(name,out _)) return;
        SearchTarget=target;
        if(!pageInstances.TryGetValue(name,out var page))
        {
            page=CreatePage(name);
            pageInstances[name]=page;
        }
        // There is intentionally no Frame.Navigate here. This app has a flat
        // primary navigation model, so retaining a navigation stack only keeps
        // old page entries and their event graphs alive without adding value.
        if(!ReferenceEquals(ContentFrame.Content,page)) ContentFrame.Content=page;
        if(target!=null && page is ISettingsHost host) host.Settings.Reveal(target);
        CurrentPage=name;
        selecting=true;
        Nav.SelectedItem=Nav.MenuItems.Concat(Nav.FooterMenuItems).OfType<NavigationViewItem>().FirstOrDefault(i=>(string)i.Tag==CurrentPage);
        selecting=false;
        if(Nav.DisplayMode!=NavigationViewDisplayMode.Expanded) Nav.IsPaneOpen=false;
    }
    private Page CreatePage(string name) => name switch
    {
        "主页" => new HomePage(),
        "配置" => new ConfigurationPage(),
        "AI" => new AiPage(),
        "对话" => new ChatPage(),
        "关于" => new AboutPage(),
        _ => throw new ArgumentOutOfRangeException(nameof(name))
    };
    private void NavSelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if(!selecting && args.SelectedItem is NavigationViewItem item && item.Tag is string name) NavigateTo(name);
    }
    private void PaneToggleRequested(TitleBar sender,object args) => Nav.IsPaneOpen=!Nav.IsPaneOpen;
    private void SearchTextChanged(AutoSuggestBox sender,AutoSuggestBoxTextChangedEventArgs args)
    {
        if(args.Reason!=AutoSuggestionBoxTextChangeReason.UserInput) return;
        var query=sender.Text.Trim();
        sender.ItemsSource=query.Length==0?null:Schema.All.Where(s=>s.SearchText.Contains(query,StringComparison.OrdinalIgnoreCase)).Take(12).Select(s=>new SearchHit(s)).ToArray();
    }
    private void SearchSubmitted(AutoSuggestBox sender,AutoSuggestBoxQuerySubmittedEventArgs args)
    {
        var hit=args.ChosenSuggestion as SearchHit ?? Schema.All.Where(s=>s.SearchText.Contains(args.QueryText,StringComparison.OrdinalIgnoreCase)).Select(s=>new SearchHit(s)).FirstOrDefault();
        if(hit!=null) { sender.IsSuggestionListOpen=false; NavigateTo(hit.Setting.Page,hit.Setting.Key); }
    }
    private record SearchHit(Setting Setting)
    {
        public override string ToString() => $"{Setting.Name} · {Setting.Page} / {Setting.Group}";
    }
}
