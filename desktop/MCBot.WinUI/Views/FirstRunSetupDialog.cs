using MCBot.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Automation.Provider;
using Microsoft.UI.Xaml.Controls;

namespace MCBot.Views;

internal sealed class FirstRunSetupDialog : ContentDialog
{
    private readonly TextBox host=new(){Header="服务器地址",PlaceholderText="服务器域名或 IP 地址",MaxLength=256};
    private readonly TextBox port=new(){Header="端口",MaxLength=5};
    private readonly CheckBox clearPassword=new(){Content="清除现有登录密码"};
    private readonly ComboBox version=new(){Header="游戏版本",HorizontalAlignment=HorizontalAlignment.Stretch};
    private readonly TextBox username=new(){Header="机器人 ID",MaxLength=64};
    private readonly PasswordBox password=new(){Header="登录密码",PlaceholderText="可选",MaxLength=256,PasswordRevealMode=PasswordRevealMode.Hidden};
    private readonly StackPanel fields=Ui.Column(16);
    private readonly TextBlock stepLabel=Ui.Text("","CaptionTextBlockStyle",true);
    private readonly InfoBar error=new(){IsOpen=false,IsClosable=false,Severity=InfoBarSeverity.Error};
    private readonly ScrollViewer scroll;
    private readonly bool reopening;
    private int step;
    private bool saving;
    internal bool Saved { get; private set; }

    public FirstRunSetupDialog(XamlRoot xamlRoot,bool reopening=false)
    {
        this.reopening=reopening;
        XamlRoot=xamlRoot;
        RequestedTheme=(xamlRoot.Content as FrameworkElement)?.ActualTheme??ElementTheme.Default;
        Title=reopening?"常用信息设置":"欢迎使用 MCBot";
        CloseButtonText=reopening?"取消":"稍后设置";
        DefaultButton=ContentDialogButton.Primary;
        host.Text=App.Settings.Get("MC_HOST");port.Text=App.Settings.Get("MC_PORT");
        username.Text=App.Settings.Get("MC_USERNAME");
        // Do not present the demo server and sample bot ID as user-supplied data.
        if(!reopening&&host.Text=="play.example.com")host.Text="";
        if(!reopening&&((!App.Settings.UsesBackend&&!File.Exists(App.Settings.FilePath))||username.Text=="BotName"))username.Text="";
        version.ItemsSource=Schema.All.First(s=>s.Key=="MC_VERSION").Choices;
        version.SelectedItem=version.Items.OfType<Choice>().FirstOrDefault(c=>c.Value==App.Settings.Get("MC_VERSION"));
        if(!App.Settings.UsesBackend)password.Password=App.LoginPassword.Value;
        if(App.Settings.PasswordConfigured)password.PlaceholderText="已设置，留空保留原密码";
        clearPassword.Checked+=(_,_)=>password.IsEnabled=false;
        clearPassword.Unchecked+=(_,_)=>password.IsEnabled=true;
        var body=Ui.Column(16);body.Children.Add(stepLabel);body.Children.Add(fields);body.Children.Add(error);
        scroll=new ScrollViewer{Content=body,VerticalScrollBarVisibility=ScrollBarVisibility.Auto,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled,HorizontalScrollMode=ScrollMode.Disabled};
        Content=scroll;
        foreach(var (control,name,id) in new (Control,string,string)[]
        {
            (host,"服务器地址","SetupHost"),(port,"端口","SetupPort"),
            (version,"游戏版本","SetupVersion"),(username,"机器人 ID","SetupUsername"),(password,"登录密码","SetupPassword")
        })
        {AutomationProperties.SetName(control,name);AutomationProperties.SetAutomationId(control,id);}
        PrimaryButtonClick+=NextOrSave;
        SecondaryButtonClick+=(_,args)=>{args.Cancel=true;if(!saving&&step>0){step--;ShowStep();}};
        Closing+=(_,args)=>{if(saving)args.Cancel=true;};
        Opened+=(_,_)=>{xamlRoot.Changed+=RootChanged;ResizeContent();FocusStep();};
        Closed+=(_,_)=>{xamlRoot.Changed-=RootChanged;password.Password="";};
        ShowStep();
    }
    private void RootChanged(XamlRoot sender,XamlRootChangedEventArgs args)=>ResizeContent();
    private void ResizeContent()
    {
        scroll.MaxHeight=Math.Max(120,XamlRoot.Size.Height-260);
        var padding=(Thickness)Application.Current.Resources["ContentDialogPadding"];
        var maximum=(double)Application.Current.Resources["ContentDialogMaxWidth"];
        // Use the dialog theme's content width for each step. The page's text
        // length should not make a multi-step form jump between narrow/wide.
        scroll.Width=Math.Max(0,Math.Min(maximum,XamlRoot.Size.Width-padding.Left-padding.Right)-padding.Left-padding.Right-2);
    }
    private void ShowStep()
    {
        error.IsOpen=false;fields.Children.Clear();scroll.ChangeView(null,0,null,true);
        stepLabel.Text=$"第 {step+1} 步，共 3 步";
        PrimaryButtonText=step==2?"保存并完成":"下一步";
        SecondaryButtonText=step==0?"":"上一步";
        if(step==0)
        {
            fields.Children.Add(Ui.Text("设置服务器","SubtitleTextBlockStyle"));
            fields.Children.Add(Ui.Text("这些信息会保存到 Rust 后端配置，并用于连接你填写的 Minecraft 服务器。","BodyTextBlockStyle",true));
            fields.Children.Add(host);fields.Children.Add(port);fields.Children.Add(version);
        }
        else if(step==1)
        {
            fields.Children.Add(Ui.Text("设置机器人","SubtitleTextBlockStyle"));
            fields.Children.Add(username);
            fields.Children.Add(Ui.Text("当前仅支持离线认证。请用于获得授权的服务器。","CaptionTextBlockStyle",true));
            fields.Children.Add(password);
            if(App.Settings.PasswordConfigured)fields.Children.Add(clearPassword);
            fields.Children.Add(Ui.Text("填写的登录密码将保存在本机机器人配置文件中。","CaptionTextBlockStyle",true));
            fields.Children.Add(Ui.Text("登录命令和延迟可稍后在“配置”页调整。","CaptionTextBlockStyle",true));
        }
        else
        {
            var draft=ReadDraft();
            fields.Children.Add(Ui.Text("确认常用信息","SubtitleTextBlockStyle"));
            fields.Children.Add(Ui.Text("地址  "+draft.Host.Trim()));
            fields.Children.Add(Ui.Text("端口  "+draft.Port.Trim()));
            fields.Children.Add(Ui.Text("版本  "+((Choice?)version.SelectedItem)?.Label));
            fields.Children.Add(Ui.Text("机器人 ID  "+draft.Username.Trim()));
            fields.Children.Add(Ui.Text(draft.ClearPassword?"登录密码  保存后清除":draft.Password.Length>0?"登录密码  已填写，将自动保存":App.Settings.PasswordConfigured?"登录密码  保留原密码":"登录密码  未设置"));
            fields.Children.Add(Ui.Text("这些信息可在“配置”页修改。AI 和高级配置沿用当前设置，关于页可重新打开此引导。","BodyTextBlockStyle",true));
            fields.Children.Add(new InfoBar{IsOpen=true,IsClosable=false,Severity=InfoBarSeverity.Informational,Message="保存后可在主页打开总开关，启动 Rust 后台机器人。"});
        }
        DispatcherQueue.TryEnqueue(FocusStep);
    }
    private void FocusStep()
    {
        if(step==0)host.Focus(FocusState.Programmatic);
        else if(step==1)username.Focus(FocusState.Programmatic);
    }
    private SetupDraft ReadDraft()=>new()
    {
        Host=host.Text,Port=port.Text,Version=(version.SelectedItem as Choice)?.Value??"",
        Username=username.Text,Password=clearPassword.IsChecked==true?"":password.Password,ClearPassword=clearPassword.IsChecked==true
    };
    private string? ValidateStep(SetupDraft draft)
    {
        var keys=step==0?new[]{"MC_HOST","MC_PORT","MC_VERSION"}:new[]{"MC_USERNAME"};
        foreach(var (key,value) in draft.SettingsValues().Where(p=>keys.Contains(p.Key)))
        {
            var setting=Schema.All.First(s=>s.Key==key);
            if(App.Settings.Validate(setting,value) is {} problem)return $"{setting.Name}，{problem}";
        }
        return step==1?LoginPasswordStore.Validate(draft.Password):null;
    }
    private async void NextOrSave(ContentDialog sender,ContentDialogButtonClickEventArgs args)
    {
        args.Cancel=true;
        if(saving)return;
        var draft=ReadDraft();
        if(ValidateStep(draft) is {} validation){ShowError(validation);App.Main.ShowSettingsNotice(false,validation,"配置");return;}
        if(step<2){step++;ShowStep();return;}
        var deferral=args.GetDeferral();
        saving=true;IsPrimaryButtonEnabled=false;IsSecondaryButtonEnabled=false;IsEnabled=false;
        try
        {
            var beforeSettings=new Dictionary<string,string>(App.Settings.Values);
            var beforePassword=App.LoginPassword.Value;
            var service=new FirstRunSetupService(App.Settings,App.LoginPassword,App.SetupState);
            App.PendingSetupSave=service.CompleteAsync(draft);
            if(await App.PendingSetupSave is {} problem)
            {
                ShowError(problem);
                App.Main.ShowSettingsNotice(false,problem,"配置");
            }
            else
            {
                Saved=true;
                var changed=beforeSettings.Any(entry=>App.Settings.Get(entry.Key)!=entry.Value)||beforePassword!=App.LoginPassword.Value||draft.ClearPassword||draft.Password.Length>0;
                if(changed)App.Main.ShowSettingsNotice(true,"常用信息已保存。","配置");
                args.Cancel=false;
            }
        }
        finally
        {
            draft.Password="";
            App.PendingSetupSave=null;
            saving=false;IsEnabled=true;IsPrimaryButtonEnabled=true;IsSecondaryButtonEnabled=true;deferral.Complete();
        }
    }
    private void ShowError(string message){error.Message=message;error.IsOpen=true;error.StartBringIntoView();}

    internal void FillForVerification(SetupDraft draft)
    {
        host.Text=draft.Host;port.Text=draft.Port;username.Text=draft.Username;
        version.SelectedItem=version.Items.OfType<Choice>().FirstOrDefault(c=>c.Value==draft.Version);
        password.Password=draft.Password;
    }
    internal void ShowStepForVerification(int value){step=value;ShowStep();}
    internal string? ValidateForVerification()=>ReadDraft().Validate(App.Settings);
    internal int StepForVerification=>step;
    internal void InvokePrimaryForVerification()
    {
        var button=(Button)GetTemplateChild("PrimaryButton");
        var peer=new ButtonAutomationPeer(button);
        ((IInvokeProvider)peer.GetPattern(PatternInterface.Invoke)).Invoke();
    }
}
