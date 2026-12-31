using System.Globalization;
using MCBot.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace MCBot.Views;

public interface ISettingsHost
{
    SettingsPage Settings { get; }
}
public sealed partial class ConfigurationPage : Page, ISettingsHost
{
    public SettingsPage Settings { get; }
    public ConfigurationPage()
    {
        InitializeComponent();
        Settings=new SettingsPage("配置","管理服务器、登录信息和机器人的运行行为。"); Content=Settings;
    }
}
public sealed partial class AiPage : Page, ISettingsHost
{
    public SettingsPage Settings { get; }
    public AiPage()
    {
        InitializeComponent();
        Settings=new SettingsPage("AI","设置自动回复、对话记忆与 Minecraft Wiki 查询。"); Content=Settings;
    }
}

public sealed class SettingsPage : UserControl
{
    private readonly Dictionary<string,FrameworkElement> targets=[];
    private readonly Dictionary<string,Control> editors=[];
    private Expander? advanced;
    private PasswordBox? apiKeyEditor;
    internal Control Editor(string key) => editors[key];
    internal bool AdvancedExpanded => advanced?.IsExpanded==true;
    internal Func<Task<string?>>? PersistLoginPasswordForVerification { get; private set; }
    public SettingsPage(string page,string subtitle)
    {
        var body=Ui.PageBody(page,subtitle);
        var saved=Ui.Text(page=="配置"?"服务器地址、端口、版本和登录信息在重启机器人后生效。其他设置可在运行中修改。":"新请求使用保存后的设置。输入 API 密钥后，请点击“保存密钥”。","CaptionTextBlockStyle",true);
        body.Children.Add(saved);
        foreach(var group in Schema.All.Where(s=>s.Page==page).GroupBy(s=>s.Group))
        {
            var rows=group.Select(BuildSetting).ToList();
            if(group.Key=="登录") rows.Insert(1,LoginPasswordRow());
            if(group.Key=="AI 服务")
            {
                rows.Insert(3,SecretRow(false,"API 密钥","保存后输入框会自动清空",512));
                rows.Add(TestRow(false));
            }
            if(group.Key=="Wiki")rows.Add(TestRow(true));
            if(group.Key=="高级配置")
            {
                advanced=new Expander{Header="高级配置",HorizontalAlignment=HorizontalAlignment.Stretch,HorizontalContentAlignment=HorizontalAlignment.Stretch,Content=Ui.Group(rows.ToArray())};
                body.Children.Add(advanced);
            }
            else
            {
                var section=Ui.Section(group.Key); section.Children.Add(Ui.Group(rows.ToArray())); body.Children.Add(section);
            }
        }
        Content=Ui.Scroll(body);
    }
    private StackPanel TestRow(bool wiki)
    {
        var label=wiki?"测试 Wiki":"测试 AI";
        var button=Ui.Button(label,wiki?"\uE721":"\uE768");
        AutomationProperties.SetAutomationId(button,wiki?"TestWiki":"TestAi");
        var normalContent=button.Content;
        var keyword=new TextBox{PlaceholderText="信标",MaxLength=80,Width=136,VerticalAlignment=VerticalAlignment.Center};
        AutomationProperties.SetName(keyword,"Wiki 测试关键词");
        var actions=new StackPanel{Orientation=Orientation.Horizontal,Spacing=8};
        if(wiki)actions.Children.Add(keyword);
        actions.Children.Add(button);
        var panel=Ui.Column(0);
        panel.Children.Add(Ui.Row(wiki?"词条查询":"模型连通性",
            wiki?"输入关键词，留空查询「信标」。无需启用 AI。":"发送简短测试请求，可能消耗 API 额度。不会向游戏发送消息。",actions));
        var result=new InfoBar{IsClosable=true,IsOpen=false,Margin=new Thickness(16,0,16,12)};
        panel.Children.Add(result);
        CancellationTokenSource? active=null;
        button.Click+=async(_,_)=>
        {
            if(active!=null){active.Cancel();return;}
            using var request=new CancellationTokenSource();
            active=request;
            keyword.IsEnabled=false;
            button.Content="取消测试";
            AutomationProperties.SetName(button,"取消测试");
            result.Severity=InfoBarSeverity.Informational;
            result.Title=wiki?"正在查询 Wiki…":"正在请求 AI…";
            result.Message="";
            result.IsOpen=true;
            try
            {
                var backend=App.Backend??throw new InvalidOperationException("后端未连接。");
                bool Relevant(string key)=>key.StartsWith("MC_AI_",StringComparison.Ordinal)&&key.StartsWith("MC_AI_WIKI_",StringComparison.Ordinal)==wiki;
                if(await App.Settings.FlushAsync(Relevant) is {} error)throw new InvalidOperationException(error);
                if(!wiki&&apiKeyEditor?.Password.Length>0)throw new InvalidOperationException("请先点击「保存密钥」，再测试 AI。");
                request.Token.ThrowIfCancellationRequested();
                var message=wiki?await backend.TestWikiAsync(App.Settings,keyword.Text,request.Token)
                    :await backend.TestAiAsync(App.Settings,request.Token);
                App.LogRuntimeInfo(wiki?"Wiki 测试":"AI 测试","测试成功。");
                result.Title=wiki?"Wiki 查询成功":"AI 测试成功";
                result.Message=message;
                result.Severity=InfoBarSeverity.Success;
            }
            catch(OperationCanceledException){result.Title="已取消测试";result.Message="";}
            catch(Exception ex)
            {
                App.LogRuntimeError(wiki?"Wiki 测试":"AI 测试",$"{ex.GetType().Name}：{ex.Message}");
                result.Title=wiki?"Wiki 查询失败":"AI 测试失败";
                result.Message=ex.Message;
                result.Severity=InfoBarSeverity.Error;
            }
            finally
            {
                active=null;keyword.IsEnabled=true;button.Content=normalContent;
                AutomationProperties.SetName(button,label);
                result.IsOpen=true;
            }
        };
        return panel;
    }
    private Grid LoginPasswordRow()
    {
        if(App.Settings.UsesBackend)return SecretRow(true,"登录密码","离开输入框时自动保存，留空保留现有密码",256);
        // Verification mode only uses its isolated password store.
        var password=new PasswordBox{Width=260,MaxLength=256,PlaceholderText="可选，自动保存",PasswordRevealMode=PasswordRevealMode.Hidden};
        var loaded=false;
        var dirty=false;
        async Task<string?> Persist()
        {
            if(!dirty&&(!loaded||password.Password==App.LoginPassword.Value))return null;
            var value=password.Password;
            dirty=true;
            var result=await App.LoginPassword.SaveAsync(value);
            if(result==null&&password.Password==value)dirty=false;
            if(result!=null)App.Main.ShowSettingsNotice(false,result,"登录密码");
            return result;
        }
        PersistLoginPasswordForVerification=Persist;
        App.FlushLoginPasswordEdits=Persist;
        AutomationProperties.SetName(password,"登录密码");
        AutomationProperties.SetAutomationId(password,"MC_LOGIN_PASSWORD");
        password.PasswordChanged+=(_,_)=>dirty=password.Password!=App.LoginPassword.Value;
        password.LostFocus+=async(_,_)=>await Persist();
        Loaded+=(_,_)=>{loaded=true;if(!dirty)password.Password=App.LoginPassword.Value;};
        Unloaded+=async(_,_)=>{var save=Persist();loaded=false;await save;};
        App.LoginPassword.Changed+=()=>{if(loaded&&!dirty)password.Password=App.LoginPassword.Value;};
        return Ui.Row("登录密码","自动保存，留空可清除。",password,"\uE72E");
    }
    private Grid SecretRow(bool login,string title,string detail,int maxLength)
    {
        var password=new PasswordBox{Width=220,MaxLength=maxLength,PasswordRevealMode=PasswordRevealMode.Hidden};
        if(!login)apiKeyEditor=password;
        AutomationProperties.SetName(password,title);
        AutomationProperties.SetAutomationId(password,login?"MC_LOGIN_PASSWORD":"MC_AI_API_KEY");
        var clear=Ui.Button("清除","\uE74D");
        var save=Ui.Button("保存密钥","\uE74E");
        var controls=new StackPanel{Orientation=Orientation.Horizontal,Spacing=8,VerticalAlignment=VerticalAlignment.Center};
        controls.Children.Add(password);
        if(!login)controls.Children.Add(save);
        controls.Children.Add(clear);
        Task<string?>? active=null;
        void Refresh()
        {
            var configured=login?App.Settings.PasswordConfigured:App.Settings.AiApiKeyConfigured;
            password.PlaceholderText=configured?"已设置，输入可替换":"尚未设置";
            clear.Visibility=configured?Visibility.Visible:Visibility.Collapsed;
            clear.IsEnabled=active==null&&password.Password.Length==0;
            save.IsEnabled=active==null&&password.Password.Length>0;
        }
        async Task<string?> Persist(bool remove=false)
        {
            if(active!=null)return await active;
            if(!remove&&password.Password.Length==0)return null;
            var value=remove?"":password.Password;
            active=App.Settings.SaveBatchAsync(new Dictionary<string,string>(),
                loginPassword:login?value:null,apiKey:login?null:value);
            password.IsEnabled=false;
            Refresh();
            try
            {
                var result=await active;
                if(result==null)
                {
                    password.Password="";
                    NotifySaved(login?"MC_LOGIN_PASSWORD":"MC_AI_API_KEY",title,remove?"清除":"保存");
                }
                else App.Main.ShowSettingsNotice(false,result,title);
                return result;
            }
            finally{active=null;password.IsEnabled=true;Refresh();}
        }
        password.PasswordChanged+=(_,_)=>Refresh();
        clear.Click+=async(_,_)=>await Persist(true);
        if(login)
        {
            App.FlushLoginPasswordEdits=()=>Persist();
            password.LostFocus+=async(_,_)=>await Persist();
            Unloaded+=async(_,_)=>await Persist();
        }
        else save.Click+=async(_,_)=>await Persist();
        App.Settings.SecretsChanged+=Refresh;
        Refresh();
        return Ui.Row(title,detail,controls,"\uE72E");
    }
    private static void NotifySaved(string key,string title,string action)
    {
        var message=$"{title}已{action}。";
        var backend=App.Backend;
        if(BackendService.RequiresRestart(key))
        {
            if(App.Session.Running)message+="重启机器人后生效。";
        }
        else if(backend?.ReloadWarning is {} warning)
        {
            App.Main.ShowSettingsNotice(false,message+"未确认生效，"+warning,title);
            return;
        }
        else if(backend?.ReloadConfirmed==true)
            message="已应用";
        else if(App.Session.Running)message+="尚未收到后台确认。";
        App.Main.ShowSettingsNotice(true,message,title);
    }

    private UIElement BuildSetting(Setting setting)
    {
        var error=Ui.Text("","CaptionTextBlockStyle"); error.Visibility=Visibility.Collapsed;
        error.Foreground=new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.IndianRed);
        var editorPanel=Ui.Column(4);
        Control control=null!;
        var refreshing=false;
        var revision=0;
        var editorDirty=false;
        void Draft(string raw)
        {
            if(refreshing)return;
            revision++;
            editorDirty=true;
            App.Settings.Drafts[setting.Key]=raw;
        }
        async Task<string?> Commit(string raw)
        {
            if(refreshing)return null;
            Draft(raw);
            var mine=revision;
            editorDirty=false;
            var previous=App.Settings.Get(setting.Key);
            var message=await App.Settings.SetAsync(setting.Key,raw);
            if(mine!=revision)return null;
            error.Text=message??""; error.Visibility=message==null?Visibility.Collapsed:Visibility.Visible;
            if(message!=null)
            {
                if(setting.Kind=="toggle"||setting.Choices!=null)
                {
                    App.Settings.Drafts.Remove(setting.Key);
                    RefreshEditor(setting.Key);
                }
                else editorDirty=true;
                App.Main.ShowSettingsNotice(false,message,setting.Name);
            }
            else if(previous!=App.Settings.Get(setting.Key))
            {
                NotifySaved(setting.Key,setting.Name,"保存");
            }
            return message;
        }
        if(setting.Kind=="toggle")
        {
            var toggle=Ui.Toggle(setting.Name,App.Settings.On(setting.Key));
            toggle.Toggled+=async(_,_)=>await Commit(toggle.IsOn?"true":"false");
            control=toggle;
        }
        else if(setting.Choices!=null)
        {
            var combo=new ComboBox{Width=260};
            if(setting.Key=="MC_AI_WIKI_MODE")
            {
                foreach(var option in setting.Choices)
                {
                    var help=option.Value switch
                    {
                        "auto"=>"由 AI 判断是否需要查询。模型不支持工具调用时，自动改为先查询 Wiki。",
                        "pre_search"=>"识别到 Minecraft 相关问题时，先查 Wiki，再把结果交给 AI 回答。无需模型支持工具调用。",
                        "always"=>"每条私信都会尝试查询 Wiki，包括日常聊天。回复可能需要更长时间。",
                        "prefix"=>"只有以 Wiki 查询前缀开头的私信才会触发查询，例如「wiki 信标」。",
                        "off"=>"AI 回复时不查询 Wiki。仍可使用「测试 Wiki」手动查词条。",
                        _=>option.Label
                    };
                    var item=new ComboBoxItem{Content=option.Label};
                    ToolTipService.SetToolTip(item,help);
                    AutomationProperties.SetHelpText(item,help);
                    combo.Items.Add(item);
                }
            }
            else combo.ItemsSource=setting.Choices;
            combo.SelectedIndex=Array.FindIndex(setting.Choices,c=>c.Value==App.Settings.Get(setting.Key));
            combo.SelectionChanged+=async(_,_)=> { if(combo.SelectedIndex>=0)await Commit(setting.Choices[combo.SelectedIndex].Value); };
            control=combo;
        }
        else if(setting.Kind=="number")
        {
            var number=new NumberBox{Width=156,Value=double.Parse(App.Settings.Get(setting.Key),CultureInfo.InvariantCulture),SpinButtonPlacementMode=NumberBoxSpinButtonPlacementMode.Inline,SmallChange=1,LargeChange=5,ValidationMode=NumberBoxValidationMode.Disabled};
            number.RegisterPropertyChangedCallback(NumberBox.TextProperty,(_,_)=>{if(number.Text!=App.Settings.Draft(setting.Key))Draft(number.Text);});
            number.LostFocus+=async(_,_)=>{if(editorDirty)await Commit(number.Text);};
            number.KeyDown+=async(_,e)=> {if(e.Key==Windows.System.VirtualKey.Enter){e.Handled=true;await Commit(number.Text);}};
            control=number;
        }
        else
        {
            var placeholder=setting.Key=="MC_AI_API_URL"?"请输入 API 地址":setting.Default.Length==0?"可选":"";
            var text=new TextBox{Width=260,Text=App.Settings.Draft(setting.Key),MaxLength=setting.MaxLength,PlaceholderText=placeholder,AcceptsReturn=false};
            if(setting.Kind=="prompt") {text.Height=88;text.TextWrapping=TextWrapping.Wrap;}
            text.TextChanged+=(_,_)=>{if(text.Text!=App.Settings.Draft(setting.Key))Draft(text.Text);};
            text.LostFocus+=async(_,_)=>{if(editorDirty)await Commit(text.Text);};
            text.KeyDown+=async(_,e)=> {if(e.Key==Windows.System.VirtualKey.Enter){e.Handled=true;await Commit(text.Text);}};
            control=text;
        }
        AutomationProperties.SetName(control,setting.Name);
        // Setup can update a cached configuration page. Refresh all editor
        // kinds from the shared store without committing stale UI values.
        void RefreshEditor(string key)
        {
            if(key!=setting.Key||App.Settings.Drafts.ContainsKey(key))return;
            editorDirty=false;
            refreshing=true;
            try
            {
                if(control is ToggleSwitch toggle)toggle.IsOn=App.Settings.On(key);
                else if(control is TextBox text)text.Text=App.Settings.Get(key);
                else if(control is NumberBox number)number.Value=double.Parse(App.Settings.Get(key),CultureInfo.InvariantCulture);
                else if(control is ComboBox combo)combo.SelectedIndex=Array.FindIndex(setting.Choices!,c=>c.Value==App.Settings.Get(key));
            }
            finally{refreshing=false;}
        }
        App.Settings.Changed+=RefreshEditor;
        if(control is TextBox or NumberBox)
            App.Settings.RegisterEditor(setting.Key,async()=>editorDirty?await Commit(control is TextBox text?text.Text:((NumberBox)control).Text):null);
        AutomationProperties.SetAutomationId(control,setting.Key);
        AutomationProperties.SetHelpText(control,setting.Description);
        if(setting.Key!="MC_AI_WIKI_MODE")ToolTipService.SetToolTip(control,setting.Key);
        editorPanel.Children.Add(control); editorPanel.Children.Add(error);
        var row=Ui.Row(setting.Name,setting.Description,editorPanel);
        targets[setting.Key]=row; editors[setting.Key]=control;
        return row;
    }
    public void Reveal(string key)
    {
        if(!targets.TryGetValue(key,out var row)) return;
        if(Schema.All.First(s=>s.Key==key).Advanced && advanced!=null) advanced.IsExpanded=true;
        DispatcherQueue.TryEnqueue(()=>
        {
            row.StartBringIntoView(new BringIntoViewOptions{AnimationDesired=true,VerticalAlignmentRatio=.35});
            editors[key].Focus(FocusState.Programmatic);
        });
    }
}
