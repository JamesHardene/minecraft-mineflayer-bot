using System.Collections.ObjectModel;
using System.Text.Json;

namespace MCBot.Core;

public record ChatMessage(string Sender, string Text, DateTimeOffset Time, bool Outgoing)
{
    public Guid Id { get; init; } = Guid.NewGuid();
    public string Timestamp => Time.ToLocalTime().ToString("HH:mm:ss");
    public string Initials => new(Sender.Where(char.IsLetterOrDigit).Take(2).ToArray());
    public MinecraftChatDocument? RichText { get; init; }
}

// The UI owns this session. Backend callbacks resume on the calling synchronization context.
public sealed class DemoSession
{
    private readonly Func<string> serverName;
    private readonly BackendService? backend;
    private bool demoOnline=true;
    private JsonElement? liveStatus;
    private readonly bool demo;
    private bool starting;
    public const int LiveMessageLimit = 500;
    public ChatHistoryStore History { get; private set; }
    public bool Running => demo ? demoOnline : liveStatus.HasValue && State != "stopped";
    public bool Online => demo ? demoOnline : State == "online";
    public bool CanSend => Online && (!Busy || starting);
    public bool CanToggle => !Busy && (demo || backend?.Ready == true);
    public bool SwitchOn => Busy ? starting : Running;
    private string? State => liveStatus is {} status ? ReadString(status,"status") : null;
    private static string? ReadString(JsonElement root,string key) =>
        root.TryGetProperty(key,out var value) && value.ValueKind == JsonValueKind.String ? value.GetString() : null;
    public bool Busy { get; private set; }
    public DateTimeOffset ConnectedAt { get; private set; } = DateTimeOffset.Now;
    public JsonElement? LiveStatus => liveStatus;
    public string Status
    {
        get
        {
            if(Busy&&!starting)return "正在停止…";
            if(Busy&&(demo||!Running))return "正在启动…";
            if(demo)return Online?"演示运行中":"已停止";
            if(backend==null)return "后端不可用";
            if(ConnectionDiagnostics.StoppedAfterKick(liveStatus))return "被服务器踢出，已停止";
            if(!Running)return backend.StartupError ?? backend.ConnectionError ?? (backend.Ready?"已停止":"正在读取配置…");
            return State switch
            {
                "online"=>"已连接", "starting"=>"正在启动", "connecting" or "logged_in"=>"正在连接",
                "reconnecting"=>"正在重连", "offline" or "disconnected"=>"连接已断开",
                "kicked"=>"被服务器踢出", "stopping"=>"正在停止", "error"=>"连接出错", _=>"后台运行中"
            };
        }
    }
    public ObservableCollection<ChatMessage> Messages { get; } = [];
    public event Action? Changed;
    public event Action<string>? StoppedByServer;
    public DemoSession(ChatHistoryStore? history=null,Func<string>? serverName=null,BackendService? backend=null,bool enableDemo=true)
    {
        History=history??new ChatHistoryStore();
        this.serverName=serverName??(()=>"本地演示");
        this.backend=backend;
        demo=backend==null && enableDemo;
        if(History.HasSavedState)
            foreach(var entry in History.Records.TakeLast(200)) Messages.Add(entry.ToMessage());
        else if(demo)
        {
            var day=DateTimeOffset.Now.Date;
            void Add(TimeSpan time,string json)
            {
                var rich=MinecraftChatParser.Parse(json);
                Messages.Add(new("server",rich.PlainText,day.Add(time),false){RichText=rich});
            }
            Add(new(1,20,2),"""{"text":"当前有2位玩家在线，可容纳最大在线人数为20位玩家。","color":"gray"}""");
            Add(new(1,20,2),"""{"text":"default：","color":"dark_gray","extra":[{"text":"Alex","color":"white","bold":true}]}""");
            Add(new(1,20,2),"""{"text":"vip：","color":"dark_gray","extra":[{"text":"PlayerOne","color":"light_purple","bold":true}]}""");
            Add(new(1,21,35),"""{"text":"PlayerOne","color":"aqua","bold":true,"extra":[{"text":"[VIP]","color":"gold"},{"text":"离开了示例服!","color":"white"}]}""");
            Add(new(2,10,14),"""{"text":"PlayerTwo","color":"green","clickEvent":{"action":"suggest_command","value":"/msg PlayerTwo "},"hoverEvent":{"action":"show_text","contents":{"text":"点击后可填写私聊命令。请检查后手动发送。","color":"yellow"}},"extra":[{"text":"加入了示例服!","color":"white"}]}""");
            Add(new(2,10,17),"""{"text":"PlayerTwo","color":"green","extra":[{"text":"离开了示例服!","color":"white"}]}""");
            Add(new(2,10,23),"""{"text":"PlayerTwo","color":"green","extra":[{"text":"加入了示例服!","color":"white"}]}""");
            Add(new(2,10,24),"""{"text":"PlayerTwo","color":"green","extra":[{"text":"离开了示例服!","color":"white"}]}""");
            foreach(var message in Messages) History.Add(message,this.serverName());
        }
        Messages.CollectionChanged+=(_,args)=>
        {
            if(!loadingHistory&&args.NewItems!=null)
                foreach(var message in args.NewItems.OfType<ChatMessage>()) History.Add(message,this.serverName());
        };
        if(backend!=null)
        {
            backend.ConnectionChanged+=()=>Changed?.Invoke();
            backend.StatusReceived+=status=>
            {
                var notify=ConnectionDiagnostics.StoppedAfterKick(status)&&
                    (liveStatus is not {} previous||!ConnectionDiagnostics.StoppedAfterKick(previous)||
                    ReadString(previous,"startedAt")!=ReadString(status,"startedAt"));
                liveStatus=status;
                if(DateTimeOffset.TryParse(ReadString(status,"connectedAt"),out var parsed))ConnectedAt=parsed;
                Changed?.Invoke();
                if(notify)StoppedByServer?.Invoke(ConnectionDiagnostics.KickReason(status));
            };
            backend.MessageReceived+=message=>
            {
                var raw=message.TryGetProperty("component",out var component)?component.GetRawText():null;
                var rich=MinecraftChatParser.TryParse(raw,out var document)?document:null;
                var text=rich is {IsTruncated:false} && !string.IsNullOrWhiteSpace(rich.PlainText)
                    ? rich.PlainText : ReadString(message,"text")??rich?.PlainText;
                if(string.IsNullOrWhiteSpace(text))return;
                var sender=ReadString(message,"sender")??"server";
                var time=DateTimeOffset.TryParse(ReadString(message,"time"),out var parsedTime)?parsedTime:DateTimeOffset.Now;
                Append(new(sender,text,time,false){RichText=rich});
            };
            backend.Disconnected+=()=>{liveStatus=null;Changed?.Invoke();};
        }
    }

    private bool loadingHistory;
    // Called once at startup, before navigation and subscription are enabled.
    public void LoadHistory(ChatHistoryStore history)
    {
        loadingHistory=true;
        try
        {
            History=history;
            Messages.Clear();
            foreach(var item in history.Records.TakeLast(200))Messages.Add(item.ToMessage());
        }
        finally{loadingHistory=false;}
    }
    private void Append(ChatMessage message)
    {
        while(Messages.Count>=LiveMessageLimit)Messages.RemoveAt(0);
        Messages.Add(message);
    }
    public async Task ConnectIfRunningAsync(SettingsStore? settings=null)
    {
        if(backend!=null)await backend.ConnectIfRunningAsync();
        // Restore the last shutdown notice without replaying the toast on every app launch.
        if(backend is {Ready:true,ConnectionError:null} && settings!=null && liveStatus==null &&
            await backend.ReadStoppedKickAsync() is {} previous && liveStatus==null && !Busy &&
            ConnectionDiagnostics.MatchesConfiguration(previous,settings))
            liveStatus=previous;
        Changed?.Invoke();
    }
    public void ClearUnrelatedKick(SettingsStore settings)
    {
        if(liveStatus is {} status && ConnectionDiagnostics.StoppedAfterKick(status) &&
            !ConnectionDiagnostics.MatchesConfiguration(status,settings))
        {
            liveStatus=null;
            Changed?.Invoke();
        }
    }
    public async Task SetOnlineAsync(bool value)
    {
        if(Busy||Running==value)return;
        if(!CanToggle)throw new InvalidOperationException("后端尚未就绪。");
        starting=value;
        if(value)liveStatus=null;
        Busy=true;Changed?.Invoke();
        try
        {
            if(backend!=null)
            {
                if(value)await backend.StartAsync();
                else {await backend.StopAsync();liveStatus=null;}
                return;
            }
            if(value){await Task.Delay(750);ConnectedAt=DateTimeOffset.Now;}
            demoOnline=value;
        }
        finally { Busy=false;Changed?.Invoke(); }
    }
    public bool Send(string sender,string text)
    {
        if(!demo||!CanSend||ChatInputState.ValidateMessage(text)!=null)return false;
        Append(new(sender,text.Trim(),DateTimeOffset.Now,true));
        return true;
    }
    public async Task SendAsync(string sender,string text)
    {
        if(!CanSend||ChatInputState.ValidateMessage(text)!=null)throw new InvalidOperationException("机器人未在线或消息无效。");
        var clean=text.Trim();
        if(backend!=null)await backend.SendAsync(clean.StartsWith('/')?"command":"say",clean);
        Append(new(sender,clean,DateTimeOffset.Now,true));
    }
    public bool ClearHistory()
    {
        if(!History.Clear()) return false;
        Messages.Clear();Changed?.Invoke();return true;
    }
}
