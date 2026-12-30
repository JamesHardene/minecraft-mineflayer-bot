using MCBot.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;
using System.Diagnostics;
using System.Net.Sockets;
using System.Text.Json;

namespace MCBot.Views;

public sealed partial class HomePage : Page
{
    private readonly TextBlock identity=Ui.Text("");
    private readonly TextBlock world=Ui.Text("");
    private readonly TextBlock coordinates=Ui.Text("");
    private readonly TextBlock uptime=Ui.Text("");
    private readonly TextBlock model=Ui.Text("");
    private readonly TextBlock apiLatency=Ui.Text("");
    private readonly TextBlock averageTtft=Ui.Text("");
    private readonly TextBlock conversationCount=Ui.Text("");
    private readonly TextBlock aiDisabled=Ui.Text("未开启 AI，开启后可查看","BodyTextBlockStyle",true);
    private readonly StackPanel aiRows=Ui.Column(0);
    private readonly Button start=Ui.Button("打开",accent:true);
    private readonly Button restart=new(){Content=Ui.Icon("\uE72C",16),Padding=new Thickness(0),MinWidth=0};
    private readonly Button stop=Ui.DestructiveButton("停止");
    private readonly TextBlock serverLatency=Ui.Text("—","BodyStrongTextBlockStyle");
    private readonly TextBlock playerCount=Ui.Text("—","BodyStrongTextBlockStyle");
    private readonly Button players=new();
    private readonly ListView roster=new(){SelectionMode=ListViewSelectionMode.None,MaxHeight=320,MinWidth=192};
    private readonly TextBlock emptyRoster=Ui.Text("暂无可见玩家","BodyTextBlockStyle",true);
    private string[] names=[];
    private readonly InfoBar warning=new(){Severity=InfoBarSeverity.Warning,IsClosable=false,Visibility=Visibility.Collapsed};
    private readonly TextBlock reason=Ui.Text("","BodyStrongTextBlockStyle");
    private readonly TextBlock progress=Ui.Text("","CaptionTextBlockStyle",true);
    private readonly Border leftCard;
    private readonly Border rightCard;
    private readonly Grid details;
    private Button? pending;
    private readonly TextBlock connectionState=Ui.Text("","CaptionTextBlockStyle",true);
    private bool detailsCompact;

    public HomePage()
    {
        InitializeComponent();
        var serverTitle=Ui.Text(App.Settings.ServerTitle,"TitleTextBlockStyle");
        var serverAddress=Ui.Text(App.Settings.ServerSubtitle,"BodyTextBlockStyle",true);
        var body=Ui.PageBody(serverTitle,serverAddress,ServerStats());

        var actions=new StackPanel{Orientation=Orientation.Horizontal,Spacing=8};
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(restart,"重启");
        ToolTipService.SetToolTip(restart,"重启");
        stop.SizeChanged+=(_,args)=>
        {
            if(args.NewSize.Height>0)restart.Width=restart.Height=args.NewSize.Height;
        };
        actions.Children.Add(start);
        actions.Children.Add(restart);
        actions.Children.Add(stop);
        foreach(var action in new[]{start,restart,stop})
            action.Click+=async(_,_)=>await RunActionAsync(action);
        var masterRow=Ui.Row("机器人总开关","",actions,"\uE7E8");
        masterRow.Labels.Children.Clear();
        masterRow.Labels.Children.Add(Ui.Text("机器人总开关","BodyStrongTextBlockStyle"));
        masterRow.Labels.Children.Add(connectionState);
        var controls=Ui.Column(8);
        controls.Children.Add(Ui.Group(masterRow));
        var messages=Ui.Column(4);
        reason.IsTextSelectionEnabled=true;
        messages.Children.Add(reason);
        messages.Children.Add(progress);
        warning.Content=messages;
        controls.Children.Add(warning);
        body.Children.Add(controls);

        var info=Ui.Section("运行信息");
        details=new Grid{ColumnSpacing=16,Tag="HomeInfoGrid"};
        details.ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});
        details.ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});
        details.RowDefinitions.Add(new(){Height=GridLength.Auto});
        details.RowDefinitions.Add(new(){Height=new GridLength(0)});

        leftCard=Ui.Group(
            Ui.Row("机器人 ID","",identity),
            Ui.Row("所在世界","",world),
            Ui.Row("坐标","",coordinates),
            Ui.Row("运行时间","",uptime));

        aiRows.Children.Add(Ui.Row("AI 模型","",model));
        AddDivider(aiRows);
        aiRows.Children.Add(Ui.Row("连接延迟","到 API 地址的 TCP 连接时间",apiLatency));
        AddDivider(aiRows);
        aiRows.Children.Add(Ui.Row("平均首字时间","TTFT",averageTtft));
        AddDivider(aiRows);
        aiRows.Children.Add(Ui.Row("累计对话数量","",conversationCount));
        aiDisabled.HorizontalAlignment=HorizontalAlignment.Center;
        aiDisabled.VerticalAlignment=VerticalAlignment.Center;
        var rightContent=new Grid();
        rightContent.Children.Add(aiRows);
        rightContent.Children.Add(aiDisabled);
        rightCard=Ui.Card(rightContent,new Thickness(0));

        details.Children.Add(leftCard);
        Grid.SetColumn(rightCard,1);
        details.Children.Add(rightCard);
        details.SizeChanged+=(_,_)=>UpdateColumnLayout();
        leftCard.SizeChanged+=(_,args)=>
        {
            if(rightCard.MinHeight!=args.NewSize.Height)rightCard.MinHeight=args.NewSize.Height;
        };
        info.Children.Add(details);
        body.Children.Add(info);
        Content=Ui.Scroll(body);

        App.Session.Changed+=()=>
        {
            RenderServerStats(App.Session.LiveStatus);
            Refresh();
        };
        App.Settings.Changed+=key=>
        {
            if(key=="MC_SERVER_NAME")serverTitle.Text=App.Settings.ServerTitle;
            if(key is "MC_HOST" or "MC_PORT")serverAddress.Text=App.Settings.ServerSubtitle;
            if(key is "MC_AI_ENABLED" or "MC_AI_API_URL" && IsLoaded)_=RefreshApiLatencyAsync();
            Refresh();
        };
        var timer=DispatcherQueue.CreateTimer();
        timer.Interval=TimeSpan.FromSeconds(1);
        timer.Tick+=(_,_)=>Refresh();
        timer.Start();
        var apiTimer=DispatcherQueue.CreateTimer();apiTimer.Interval=TimeSpan.FromSeconds(15);
        apiTimer.Tick+=async(_,_)=>await RefreshApiLatencyAsync();apiTimer.Start();
        Unloaded+=(_,_)=>{timer.Stop();apiTimer.Stop();};
        Loaded+=async(_,_)=>{timer.Start();Refresh();await RefreshApiLatencyAsync();apiTimer.Start();};
        RenderServerStats(App.Session.LiveStatus);
        Refresh();
    }

    private StackPanel ServerStats()
    {
        var group=new StackPanel{Orientation=Orientation.Horizontal,Spacing=20,VerticalAlignment=VerticalAlignment.Center};
        var latency=Ui.Column(4);
        latency.VerticalAlignment=VerticalAlignment.Center;
        latency.Children.Add(Ui.Text("连接延迟","CaptionTextBlockStyle",true));
        latency.Children.Add(serverLatency);
        group.Children.Add(latency);
        var count=Ui.Column(4);
        count.Children.Add(Ui.Text("在线人数","CaptionTextBlockStyle",true));
        var value=new StackPanel{Orientation=Orientation.Horizontal,Spacing=8};
        value.Children.Add(playerCount);
        value.Children.Add(Ui.Icon("\uE70D",12));
        count.Children.Add(value);
        players.Content=count;
        players.Padding=new Thickness(12,6,12,6);
        AutomationProperties.SetAutomationId(players,"OnlinePlayers");
        ToolTipService.SetToolTip(players,"查看在线玩家");
        var list=Ui.Column(8);
        list.Children.Add(Ui.Text("在线玩家","BodyStrongTextBlockStyle"));
        list.Children.Add(emptyRoster);
        list.Children.Add(roster);
        players.Flyout=new Flyout{Content=list,Placement=Microsoft.UI.Xaml.Controls.Primitives.FlyoutPlacementMode.BottomEdgeAlignedRight};
        group.Children.Add(players);
        return group;
    }

    internal void RenderServerStats(JsonElement? status)
    {
        var online=ReadString(status,"status")=="online";
        int? Number(string key)=>online && status is {} root && root.TryGetProperty(key,out var value)
            &&value.ValueKind==JsonValueKind.Number&&value.TryGetInt32(out var n)&&n>=0?n:null;
        var count=Number("onlinePlayers");
        var limit=Number("maxPlayers");
        serverLatency.Text=Number("latencyMs") is {} ms?$"{ms} ms":"—";
        playerCount.Text=online?$"{count?.ToString()??"—"} / {(limit>0?limit.ToString():"—")}":"—";
        var current=online&&status is {} root&&root.TryGetProperty("visiblePlayers",out var array)&&array.ValueKind==JsonValueKind.Array
            ?array.EnumerateArray().Where(p=>p.ValueKind==JsonValueKind.String&&!string.IsNullOrWhiteSpace(p.GetString())).Select(p=>p.GetString()!).ToArray()
            :Array.Empty<string>();
        if(!names.SequenceEqual(current))roster.ItemsSource=names=current;
        emptyRoster.Visibility=names.Length==0?Visibility.Visible:Visibility.Collapsed;
        roster.Visibility=names.Length==0?Visibility.Collapsed:Visibility.Visible;
        players.IsEnabled=online;
        AutomationProperties.SetName(players,"在线人数 "+playerCount.Text+"，查看在线玩家");
        if(!online&&players.Flyout.IsOpen)players.Flyout.Hide();
    }

    internal async Task RunActionAsync(Button action)
    {
        if(pending!=null||!App.Session.CanToggle)return;
        pending=action;
        Refresh();
        try
        {
            if(action!=stop&&await App.FlushPendingEditsAsync() is {} error)throw new InvalidOperationException(error);
            if(action!=start&&!App.Closing)await App.Session.SetOnlineAsync(false);
            if(action!=stop&&!App.Closing)await App.Session.SetOnlineAsync(true);
        }
        catch(Exception ex){App.Main.ShowSettingsNotice(false,ex.Message,"机器人状态");}
        finally{pending=null;Refresh();}
    }

    private static void AddDivider(Panel panel)
    {
        var line=(Border)Microsoft.UI.Xaml.Markup.XamlReader.Load("<Border xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' Height='1' Background='{ThemeResource DividerStrokeColorDefaultBrush}'/>");
        panel.Children.Add(line);
    }

    private void UpdateColumnLayout()
    {
        var compact=details.ActualWidth<720;
        if(compact==detailsCompact)return;
        detailsCompact=compact;
        details.RowDefinitions[0].Height=GridLength.Auto;
        details.RowDefinitions[1].Height=compact?GridLength.Auto:new GridLength(0);
        details.RowSpacing=compact?16:0;
        Grid.SetColumn(leftCard,0);Grid.SetRow(leftCard,0);
        Grid.SetColumn(rightCard,compact?0:1);Grid.SetRow(rightCard,compact?1:0);
        Grid.SetColumnSpan(leftCard,compact?2:1);Grid.SetColumnSpan(rightCard,compact?2:1);
        leftCard.MinHeight=0;
    }

    private void Refresh()
    {
        var status=App.Session.LiveStatus;
        identity.Text=ReadString(status,"botUsername")??(App.Session.CanToggle?App.Settings.Get("MC_USERNAME"):"—");
        world.Text=ReadString(status,"world")??"—";
        coordinates.Text=ReadPosition(status)??"—";
        var started=ReadDate(status,"startedAt")??ReadDate(status,"connectedAt")??App.Session.ConnectedAt;
        var elapsed=DateTimeOffset.Now-started;
        uptime.Text=App.Session.Running?FormatDuration(elapsed<TimeSpan.Zero?TimeSpan.Zero:elapsed):"—";
        var enabled=App.Settings.On("MC_AI_ENABLED")&&!string.IsNullOrWhiteSpace(App.Settings.Get("MC_AI_API_URL"));
        aiDisabled.Text=App.Settings.On("MC_AI_ENABLED")&&!enabled?"请先在 AI 页面填写 API 地址":"未开启 AI，开启后可查看";
        aiRows.Visibility=enabled?Visibility.Visible:Visibility.Collapsed;
        aiDisabled.Visibility=enabled?Visibility.Collapsed:Visibility.Visible;
        if(enabled)
        {
            model.Text=App.Settings.Get("MC_AI_MODEL");
            averageTtft.Text=ReadMetric(status,"averageTtftMs") is {} ttft?$"{ttft:N0} ms":"暂无数据";
            conversationCount.Text=ReadMetric(status,"conversationCount") is {} count?$"{count:N0} 次":"暂无数据";
        }
        RenderControls(status,App.Session.Running,App.Session.Status);
    }

    internal void RenderControls(JsonElement? status,bool running,string label)
    {
        connectionState.Text=pending==restart?"正在重启…":label;
        var showRunning=pending==null?running:pending!=start;
        start.Visibility=showRunning?Visibility.Collapsed:Visibility.Visible;
        restart.Visibility=stop.Visibility=showRunning?Visibility.Visible:Visibility.Collapsed;
        start.IsEnabled=restart.IsEnabled=stop.IsEnabled=pending==null&&App.Session.CanToggle;
        var notice=ConnectionDiagnostics.From(status,DateTimeOffset.Now);
        if(notice!=null)
        {
            if(reason.Text!=notice.Reason)reason.Text=notice.Reason;
            progress.Text=notice.Details;
        }
        warning.IsOpen=notice!=null;
        warning.Visibility=notice!=null?Visibility.Visible:Visibility.Collapsed;
    }

    private static string? ReadString(JsonElement? root,string key)=>root.HasValue&&root.Value.TryGetProperty(key,out var value)&&value.ValueKind==JsonValueKind.String?value.GetString():null;
    private static DateTimeOffset? ReadDate(JsonElement? root,string key)=>DateTimeOffset.TryParse(ReadString(root,key),out var value)?value:null;
    private static double? ReadMetric(JsonElement? root,string key)
    {
        if(!root.HasValue||!root.Value.TryGetProperty("aiMetrics",out var metrics)||metrics.ValueKind!=JsonValueKind.Object||!metrics.TryGetProperty(key,out var value)||value.ValueKind==JsonValueKind.Null)return null;
        return value.ValueKind==JsonValueKind.Number&&value.TryGetDouble(out var number)?number:null;
    }
    private static string? ReadPosition(JsonElement? root)
    {
        if(!root.HasValue||!root.Value.TryGetProperty("position",out var pos)||pos.ValueKind!=JsonValueKind.Object)return null;
        static string Part(JsonElement p,string key)=>p.TryGetProperty(key,out var v)&&v.ValueKind==JsonValueKind.Number&&v.TryGetDouble(out var n)?Math.Round(n,2).ToString("0.##"):"—";
        return $"{Part(pos,"x")}, {Part(pos,"y")}, {Part(pos,"z")}";
    }
    private int latencyRevision;
    private async Task RefreshApiLatencyAsync()
    {
        var revision=++latencyRevision;
        if(App.VerificationDirectory!=null||!App.Settings.On("MC_AI_ENABLED")){apiLatency.Text="—";return;}
        var endpoint=App.Settings.Get("MC_AI_API_URL");
        if(string.IsNullOrWhiteSpace(endpoint)){apiLatency.Text="未设置 API 地址";return;}
        if(!endpoint.Contains("://"))endpoint="https://"+endpoint;
        if(!Uri.TryCreate(endpoint,UriKind.Absolute,out var uri)){apiLatency.Text="地址无效";return;}
        try
        {
            using var timeout=new CancellationTokenSource(TimeSpan.FromSeconds(3));using var tcp=new TcpClient();
            var started=Stopwatch.GetTimestamp();await tcp.ConnectAsync(uri.Host,uri.IsDefaultPort?(uri.Scheme=="https"?443:80):uri.Port,timeout.Token);
            if(revision==latencyRevision)apiLatency.Text=$"{Stopwatch.GetElapsedTime(started).TotalMilliseconds:N0} ms";
        }
        catch{if(revision==latencyRevision)apiLatency.Text="连接失败";}
    }

    private static string FormatDuration(TimeSpan elapsed)
    {
        var days=(int)elapsed.TotalDays;
        return days>0?$"{days} 天 {elapsed.Hours:00}:{elapsed.Minutes:00}:{elapsed.Seconds:00}":elapsed.ToString(@"hh\:mm\:ss");
    }
}
