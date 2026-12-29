using MCBot.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace MCBot.Views;

public sealed partial class AboutPage : Page
{
    public AboutPage()
    {
        InitializeComponent();
        NavigationCacheMode=NavigationCacheMode.Required;
        var body=Ui.PageBody("关于","MCBot 的项目、版本与应用信息。");
        var identity=new StackPanel{Orientation=Orientation.Horizontal,Spacing=20};
        var logo=Ui.Card(new FluentServerIcon(40),new Thickness(0)); logo.Width=88;logo.Height=88;identity.Children.Add(logo);
        var title=Ui.Column(5);title.VerticalAlignment=VerticalAlignment.Center;
        title.Children.Add(Ui.Text("MCBot","TitleTextBlockStyle")); title.Children.Add(Ui.Text($"核心版本 {UpdateService.CurrentVersion} · WinUI 3","BodyTextBlockStyle",true));
        title.Children.Add(Ui.Text("Minecraft 机器人桌面管理程序","CaptionTextBlockStyle",true)); identity.Children.Add(title);
        identity.Tag=new VerticalAlignmentGroup("关于页应用信息",[logo,title]); body.Children.Add(identity);
        var project=Ui.Section("项目");
        var repo=new HyperlinkButton{Content=Ui.Text("JamesHardene / minecraft-mineflayer-bot"),NavigateUri=new Uri(UpdateService.Repository)};
        var author=new HyperlinkButton{Content="JamesHardene",NavigateUri=new Uri("https://github.com/JamesHardene")};
        project.Children.Add(Ui.Group(Ui.Row("GitHub 仓库","查看源代码、问题与发布记录",repo,"\uE943"),Ui.Row("作者","项目维护者",author,"\uE77B")));
        body.Children.Add(project);
        var version=Ui.Section("版本与更新");
        var check=Ui.Button("检查更新","\uE895");
        version.Children.Add(Ui.Group(Ui.Row("检查新版本","手动检查，结果缓存 5 分钟，不会自动下载或安装",check,"\uE777")));
        var result=new InfoBar{IsOpen=false,IsClosable=true,Severity=InfoBarSeverity.Informational};
        var progress=new ProgressBar{IsIndeterminate=true,Visibility=Visibility.Collapsed};
        version.Children.Add(progress); version.Children.Add(result);
        check.Click+=async(_,_)=>
        {
            check.IsEnabled=false;progress.Visibility=Visibility.Visible;result.IsOpen=false;
            try
            {
                var update=await App.Updates.CheckAsync();
                result.Message=update.Message;
                result.Severity=update.Code=="current"?InfoBarSeverity.Success:update.Code=="available"?InfoBarSeverity.Informational:InfoBarSeverity.Warning;
                result.IsOpen=true;
            }
            finally {check.IsEnabled=true;progress.Visibility=Visibility.Collapsed;}
        };
        body.Children.Add(version);
        var appearance=Ui.Section("应用");
        var theme=new ComboBox{Width=200,SelectedIndex=0,ItemsSource=new[]{"跟随系统","浅色","深色"}};
        theme.SelectionChanged+=(_,_)=>App.Main.SetTheme(theme.SelectedIndex switch{1=>ElementTheme.Light,2=>ElementTheme.Dark,_=>ElementTheme.Default});
        appearance.Children.Add(Ui.Group(Ui.Row("应用主题","默认跟随 Windows 的亮暗色与强调色",theme,"\uE790")));
        body.Children.Add(appearance);
        var log=Ui.Button("打开日志","\uE8A5");
        var logPath=Path.Combine(App.Backend?.DataDirectory??App.VerificationDirectory??Core.BackendService.DefaultDirectory,"mcbot.log");
        ToolTipService.SetToolTip(log,logPath);
        log.Click+=async(_,_)=>
        {
            try
            {
                if(!File.Exists(logPath)){App.Main.ShowSettingsNotice(false,"尚无运行日志，首次启动机器人后生成。","运行日志");return;}
                var file=await Windows.Storage.StorageFile.GetFileFromPathAsync(logPath);
                if(!await Windows.System.Launcher.LaunchFileAsync(file))
                    App.Main.ShowSettingsNotice(false,"请用文本编辑器打开 "+logPath,"运行日志");
            }
            catch(Exception ex){App.Main.ShowSettingsNotice(false,ex.Message,"运行日志");}
        };
        appearance.Children.Add(Ui.Group(Ui.Row("运行日志","查看启动、服务器连接与重连记录",log,"\uE9D9")));
        var reset=Ui.DestructiveButton("删除所有数据");
        reset.Click+=async(_,_)=>await App.Main.ConfirmResetAsync();
        appearance.Children.Add(Ui.Group(Ui.Row("重置应用","停止机器人并清除本机数据，恢复首次使用状态。",reset,"\uE74D")));
        Content=Ui.Scroll(body);
    }

    internal static ContentDialog ResetConfirmation(XamlRoot root)=>new()
    {
        XamlRoot=root,RequestedTheme=(root.Content as FrameworkElement)?.ActualTheme??ElementTheme.Default,
        Title="删除所有数据？",
        Content="将停止机器人，永久删除本机的配置、登录密码、API 密钥、聊天记录和运行日志。此操作无法撤销。\n\n删除后将重新显示首次使用引导。",
        PrimaryButtonText="确认删除",CloseButtonText="取消",DefaultButton=ContentDialogButton.Close
    };
}
