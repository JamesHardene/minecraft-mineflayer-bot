using System.Globalization;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace MCBot.Core;

public record Choice(string Value, string Label)
{
    public override string ToString() => Label;
}

public record Setting(string Key, string Name, string Description, string Default,
    string Page, string Group, string Kind = "text", double Min = 0, double Max = 0,
    int MaxLength = 256, Choice[]? Choices = null)
{
    public bool Advanced => Group == "高级配置";
    public string SearchText => $"{Name} {Description} {Key} {Group} {Page}";
}

public static class Schema
{
    private static Choice[] Options(params string[] pairs) => pairs.Select(p => { var s = p.Split('|', 2); return new Choice(s[0], s[1]); }).ToArray();
    public static readonly List<Setting> All =
    [
        new("MC_SERVER_NAME", "服务器名称", "显示在主页标题中", "我的服务器", "配置", "服务器", MaxLength:256),
        new("MC_HOST", "服务器地址", "服务器域名或 IP 地址", "play.example.com", "配置", "服务器"),
        new("MC_PORT", "端口", "默认 Minecraft Java 端口为 25565", "25565", "配置", "服务器", "number", 1, 65535),
        new("MC_VERSION", "游戏版本", "仅列出当前 Rust 核心支持的版本", "26.1", "配置", "服务器", "choice", Choices: Options("auto|自动检测", "26.1|26.1", "26.1.1|26.1.1", "26.1.2|26.1.2", "1.21.11|1.21.11", "1.21.10|1.21.10", "1.21.9|1.21.9", "1.21.8|1.21.8", "1.21.7|1.21.7", "1.21.6|1.21.6", "1.21.5|1.21.5")),
        new("MC_USERNAME", "机器人 ID", "用于离线认证的游戏 ID", "AquaBot", "配置", "登录", MaxLength:64),
        new("MC_LOGIN_COMMAND", "登录命令", "登录时使用的命令前缀", "/l", "配置", "登录", "command", MaxLength:64),
        new("MC_LOGIN_DELAY_SECONDS", "登录延迟", "连接后等待的秒数", "3", "配置", "登录", "number", 0,60),
        new("MC_AUTO_RECONNECT", "自动重连", "连接中断后自动尝试重新连接", "true", "配置", "运行", "toggle"),
        new("MC_ANTIAFK", "防挂机", "开启物理模拟后，定期转动视角以保持活跃", "true", "配置", "运行", "toggle"),
        new("MC_STOP_ON_KICK", "被踢出后停止重连", "被踢出时退出机器人后台，需手动打开", "true", "配置", "运行", "toggle"),
        new("MC_RECONNECT_INITIAL_SECONDS", "初始重连间隔", "首次重连前等待的秒数", "5", "配置", "高级配置", "number",1,3600),
        new("MC_RECONNECT_MAX_SECONDS", "最大重连间隔", "退避等待时间的上限，单位秒", "300", "配置", "高级配置", "number",5,86400),
        new("MC_RECONNECT_JITTER_SECONDS", "重连随机偏移", "增加到等待时间中的随机秒数", "3", "配置", "高级配置", "number",0,300),
        new("MC_STATUS_INTERVAL_SECONDS", "状态刷新间隔", "后台状态采样的秒数", "3", "配置", "高级配置", "number",1,60),
        new("MC_ANTIAFK_INTERVAL_SECONDS", "防挂机间隔", "每次保持活跃动作之间的秒数", "45", "配置", "高级配置", "number",10,3600),
        new("MC_PHYSICS_ENABLED", "物理模拟", "启用反作弊的服务器建议保持关闭", "false", "配置", "高级配置", "toggle"),
        new("MC_DEBUG_PACKETS", "数据包调试", "正式接入后记录收发数据包供排查", "false", "配置", "高级配置", "toggle"),
        new("MC_AI_ENABLED", "AI 自动回复", "自动处理收到的私聊消息", "false", "AI", "AI 服务", "toggle"),
        new("MC_AI_PROTOCOL", "接口协议", "自动模式优先 Responses，必要时回退 Chat", "auto", "AI", "AI 服务", "choice", Choices: Options("auto|自动选择", "openai_responses|OpenAI Responses", "openai_chat|OpenAI Chat Completions", "anthropic|Anthropic Messages", "gemini|Google Gemini")),
        new("MC_AI_API_URL", "API 地址", "启用或测试 AI 时必填，支持域名、/v1 或完整接口地址", "", "AI", "AI 服务", "url", MaxLength:512),
        new("MC_AI_MODEL", "模型", "请输入服务商提供的模型 ID", "gpt-4o-mini", "AI", "AI 服务", MaxLength:128),
        new("MC_AI_SYSTEM_PROMPT", "系统提示词", "留空时使用核心默认提示词，最多 2000 字", "", "AI", "回复", "prompt", MaxLength:2000),
        new("MC_AI_CONTEXT_ENABLED", "对话记忆", "按玩家保留最近的对话上下文", "true", "AI", "对话记忆", "toggle"),
        new("MC_AI_MAX_HISTORY", "历史消息数", "每位玩家保留的消息条数", "6", "AI", "对话记忆", "number",0,50),
        new("MC_AI_HISTORY_TTL_MINUTES", "记忆有效期", "超过此分钟数后清除上下文", "30", "AI", "对话记忆", "number",1,1440),
        new("MC_AI_WIKI_MODE", "Wiki 查询模式", "为回复提供 Minecraft Wiki 知识", "auto", "AI", "Wiki", "choice", Choices: Options("auto|自动判断", "pre_search|先查询 Wiki", "always|始终查询", "prefix|仅前缀触发", "off|关闭查询")),
        new("MC_AI_WIKI_BASE_URL", "Wiki 地址", "使用 MediaWiki 站点的根地址", "https://zh.minecraft.wiki", "AI", "Wiki", "url", MaxLength:512),
        new("MC_AI_WIKI_TIMEOUT_SECONDS", "Wiki 超时", "等待查询结果的最大秒数", "5", "AI", "Wiki", "number",2,15),
        new("MC_AI_REASONING_EFFORT", "推理强度", "由模型及服务商决定是否支持", "", "AI", "高级配置", "choice", Choices: Options("|跟随服务默认", "none|无推理", "minimal|最低", "low|低", "medium|中", "high|高", "xhigh|最高")),
        new("MC_AI_SERVICE_TIER", "服务等级", "留空跟随默认，可填服务商支持的等级", "", "AI", "高级配置", "tier", MaxLength:32),
        new("MC_AI_STREAM", "流式回复", "自动模式下 Gemini 开启，其他协议关闭", "", "AI", "高级配置", "choice", Choices: Options("|自动", "true|开启", "false|关闭")),
        new("MC_AI_REPLY_COMMAND", "私聊回复命令", "向玩家发送私聊时使用的命令前缀", "/m", "AI", "高级配置", "command", MaxLength:64),
        new("MC_AI_TIMEOUT_SECONDS", "请求超时", "等待 AI 响应的最大秒数", "45", "AI", "高级配置", "number",3,180),
        new("MC_AI_COOLDOWN_SECONDS", "回复冷却", "同一玩家两次回复之间的秒数", "5", "AI", "高级配置", "number",0,300),
        new("MC_AI_MAX_RPM", "每分钟请求上限", "设为 0 表示不限制", "20", "AI", "高级配置", "number",0,600),
        new("MC_AI_MAX_RPH", "每小时请求上限", "设为 0 表示不限制", "200", "AI", "高级配置", "number",0,10000),
        new("MC_AI_MAX_CONCURRENT", "最大并发", "同时处理的 AI 请求数量", "3", "AI", "高级配置", "number",1,20),
        new("MC_AI_MAX_REPLY_LENGTH", "每段回复长度", "每个消息段的最大字符数", "180", "AI", "高级配置", "number",30,240),
        new("MC_AI_MAX_CHUNKS", "最大分段数", "长回复允许拆分的段数", "2", "AI", "高级配置", "number",1,5),
        new("MC_AI_CHUNK_DELAY_MS", "分段发送间隔", "相邻消息段之间的毫秒数", "800", "AI", "高级配置", "number",0,5000),
        new("MC_AI_ALLOWLIST", "允许名单", "留空允许所有玩家，多个 ID 用逗号分隔", "", "AI", "高级配置", "players", MaxLength:2000),
        new("MC_AI_BLOCKLIST", "屏蔽名单", "忽略这些玩家的 AI 请求", "", "AI", "高级配置", "players", MaxLength:2000),
        new("MC_AI_WHISPER_REGEX", "私聊匹配表达式", "自定义服务器私聊格式，留空使用默认规则", "", "AI", "高级配置", "regex", MaxLength:512)
    ];
}

public class SettingsStore
{
    public static string DefaultDirectory => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "MCBot Demo");
    public string FilePath { get; }
    public Dictionary<string,string> Values { get; } = Schema.All.ToDictionary(s=>s.Key,s=>s.Default);
    public Dictionary<string,string> Drafts { get; } = [];
    public string? PersistenceWarning { get; private set; }
    public event Action<string>? Changed;
    public delegate Task<string?> SaveBackend(IReadOnlyDictionary<string,string> values, string? loginPassword, string? apiKey);
    private readonly SaveBackend? backendSave;
    private readonly SemaphoreSlim writeGate=new(1,1);
    private readonly List<(string Key,Func<Task<string?>> Commit)> editors=[];
    private readonly Dictionary<string,string> failedWrites=[];
    public bool UsesBackend => backendSave!=null;
    public bool PasswordConfigured { get; private set; }
    public bool AiApiKeyConfigured { get; private set; }
    public event Action? SecretsChanged;
    public SettingsStore(string? filePath=null, SaveBackend? backendSave=null,
        IReadOnlyDictionary<string,string>? initialValues=null)
    {
        this.backendSave=backendSave;
        FilePath=filePath??Path.Combine(DefaultDirectory,"settings.json");
        try
        {
            if(initialValues!=null)LoadBackendValues(initialValues);
            else if(!UsesBackend&&File.Exists(FilePath)&&JsonSerializer.Deserialize<Dictionary<string,string>>(File.ReadAllText(FilePath)) is {} saved)
                LoadBackendValues(saved);
        }
        catch(Exception e) when(e is IOException or JsonException or UnauthorizedAccessException or FormatException)
        {PersistenceWarning="无法读取演示设置，已使用默认值。";}
    }
    public void LoadBackendValues(IReadOnlyDictionary<string,string> values,bool passwordConfigured=false,bool aiApiKeyConfigured=false)
    {
        var updated=new Dictionary<string,string>(Values);
        foreach(var setting in Schema.All)
            if(values.TryGetValue(setting.Key,out var value)&&value!=null&&Validate(setting,value,false)==null)
                updated[setting.Key]=value;
        if(int.Parse(updated["MC_RECONNECT_INITIAL_SECONDS"],CultureInfo.InvariantCulture)>int.Parse(updated["MC_RECONNECT_MAX_SECONDS"],CultureInfo.InvariantCulture))
        {
            updated["MC_RECONNECT_INITIAL_SECONDS"]="5";
            updated["MC_RECONNECT_MAX_SECONDS"]="300";
        }
        PasswordConfigured=passwordConfigured;
        AiApiKeyConfigured=aiApiKeyConfigured;
        Apply(updated);
        SecretsChanged?.Invoke();
    }
    private void Apply(IReadOnlyDictionary<string,string> updated)
    {
        var changed=updated.Keys.Where(key=>Values[key]!=updated[key]).ToArray();
        foreach(var key in changed)Values[key]=updated[key];
        foreach(var key in changed)Changed?.Invoke(key);
    }
    public string Get(string key) => Values[key];
    public string Draft(string key) => Drafts.GetValueOrDefault(key,Get(key));
    public bool On(string key) => Get(key)=="true";
    public string ServerTitle => string.IsNullOrWhiteSpace(Get("MC_SERVER_NAME"))?"我的服务器":Get("MC_SERVER_NAME").Trim();
    public string ServerSubtitle
    {
        get
        {
            var host=Get("MC_HOST").Trim();
            if(host.Length==0||host=="play.example.com")return "尚未设置服务器地址";
            var port=Get("MC_PORT");
            if(port=="25565")return host;
            if(host.Contains(':')&&!host.StartsWith('['))host=$"[{host}]";
            return $"{host}:{port}";
        }
    }
    public bool AiStream => Get("MC_AI_STREAM") switch
    {
        "true"=>true,"false"=>false,_=>Get("MC_AI_PROTOCOL")=="gemini"
    };
    // Verification fixtures can still use synchronous file storage. Backend
    // commands always go through the async queue, including the first-run batch.
    public string? Set(string key,string value)=>TrySaveBatch(new Dictionary<string,string>{{key,value}});
    public string? TrySaveBatch(IReadOnlyDictionary<string,string> changes)
    {
        if(UsesBackend)throw new InvalidOperationException("后端设置需要异步保存。");
        if(Prepare(changes,out var update) is {} error)return error;
        var candidate=new Dictionary<string,string>(Values);
        foreach(var (key,value) in update)candidate[key]=value;
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(FilePath))!);
            var temp=FilePath+".tmp";
            File.WriteAllText(temp,JsonSerializer.Serialize(candidate,new JsonSerializerOptions{WriteIndented=true}));
            File.Move(temp,FilePath,true);
        }
        catch(Exception e) when(e is IOException or UnauthorizedAccessException)
        { return PersistenceWarning=$"无法保存设置：{e.Message}"; }
        PersistenceWarning=null;
        foreach(var key in changes.Keys)Drafts.Remove(key);
        Apply(update);
        return null;
    }
    private string? Prepare(IReadOnlyDictionary<string,string> changes,out Dictionary<string,string> update)
    {
        update=[];
        foreach(var (key,raw) in changes)
        {
            var setting=Schema.All.FirstOrDefault(s=>s.Key==key);
            if(setting==null)return "包含不支持的配置项";
            var value=raw.Trim();
            if(Validate(setting,value,false) is {} error)return $"{setting.Name}，{error}";
            if(setting.Kind=="url"&&value.Length>0&&!value.Contains("://")) value="https://"+value;
            if(value.Length==0&&key is "MC_AI_MODEL" or "MC_AI_WIKI_BASE_URL")value=setting.Default;
            if(key=="MC_AI_WIKI_BASE_URL") value=value.TrimEnd('/').Replace("/api.php","",StringComparison.OrdinalIgnoreCase);
            update[key]=value;
        }
        var fields=update;
        if((fields.ContainsKey("MC_AI_ENABLED")||fields.ContainsKey("MC_AI_API_URL"))&&
            fields.GetValueOrDefault("MC_AI_ENABLED",Get("MC_AI_ENABLED"))=="true"&&
            string.IsNullOrWhiteSpace(fields.GetValueOrDefault("MC_AI_API_URL",Get("MC_AI_API_URL"))))
            return "启用 AI 自动回复前，请先填写 API 地址。";
        int Seconds(string key)=>int.Parse(fields.GetValueOrDefault(key,Get(key)),CultureInfo.InvariantCulture);
        if(Seconds("MC_RECONNECT_INITIAL_SECONDS")>Seconds("MC_RECONNECT_MAX_SECONDS"))
            return "初始重连间隔不能大于最大间隔";
        return null;
    }
    public Task<string?> SetAsync(string key,string value)=>SaveBatchAsync(new Dictionary<string,string>{{key,value}});
    public async Task<string?> SaveBatchAsync(IReadOnlyDictionary<string,string> changes,string? loginPassword=null,string? apiKey=null)
    {
        if(backendSave==null)
            return loginPassword==null&&apiKey==null?TrySaveBatch(changes):"Rust 后端不可用，未写入凭据。";
        var requested=new Dictionary<string,string>(changes);
        await writeGate.WaitAsync();
        try
        {
            var error=Prepare(requested,out var update);
            if(error==null&&loginPassword!=null)error=LoginPasswordStore.Validate(loginPassword);
            if(error==null&&apiKey is {Length:>0}&&string.IsNullOrWhiteSpace(apiKey))error="密钥不能全为空格。";
            if(error==null&&(loginPassword!=null||apiKey!=null||update.Count>1||update.Any(p=>Get(p.Key)!=p.Value)))
            {
                try { error=await backendSave(update,loginPassword,apiKey); }
                catch(Exception ex) { error=$"写入机器人配置失败，{ex.Message}"; }
            }
            if(error!=null)
            {
                foreach(var key in requested.Keys)failedWrites[key]=error;
                return error;
            }
            foreach(var (key,raw) in requested)
            {
                failedWrites.Remove(key);
                // Never replace a newer draft with the result of an older write.
                if(Drafts.GetValueOrDefault(key)==raw)Drafts.Remove(key);
            }
            if(loginPassword!=null)PasswordConfigured=loginPassword.Length>0;
            if(apiKey!=null)AiApiKeyConfigured=apiKey.Length>0;
            Apply(update);
            if(loginPassword!=null||apiKey!=null)SecretsChanged?.Invoke();
            return null;
        }
        finally{writeGate.Release();}
    }
    public void RegisterEditor(string key,Func<Task<string?>> commit)=>editors.Add((key,commit));
    public async Task<string?> FlushAsync(Func<string,bool>? include=null)
    {
        string? error=null;
        foreach(var (key,commit) in editors.ToArray())
        {
            if(include!=null&&!include(key))continue;
            var result=await commit();
            error??=result;
        }
        await writeGate.WaitAsync();
        try { return error??failedWrites.FirstOrDefault(entry=>Drafts.ContainsKey(entry.Key)&&(include==null||include(entry.Key))).Value; }
        finally { writeGate.Release(); }
    }
    public string? Validate(Setting s, string value, bool crossValidate=true)
    {
        if(value.Any(c=>c is '\r' or '\n' or '\0')) return "请输入单行内容";
        if(value.Length>s.MaxLength) return $"最多 {s.MaxLength} 个字符";
        if(s.Key is "MC_HOST" or "MC_USERNAME" && string.IsNullOrWhiteSpace(value)) return "此项不能为空";
        if(s.Kind=="number")
        {
            if(!int.TryParse(value,NumberStyles.None,CultureInfo.InvariantCulture,out var n)||n<s.Min||n>s.Max) return $"请输入 {s.Min}–{s.Max} 之间的整数";
            if(crossValidate && s.Key=="MC_RECONNECT_INITIAL_SECONDS" && n>int.Parse(Get("MC_RECONNECT_MAX_SECONDS"))) return "初始间隔不能大于最大间隔";
            if(crossValidate && s.Key=="MC_RECONNECT_MAX_SECONDS" && n<int.Parse(Get("MC_RECONNECT_INITIAL_SECONDS"))) return "最大间隔不能小于初始间隔";
        }
        if(s.Kind=="toggle" && value is not ("true" or "false")) return "请选择开启或关闭";
        if(s.Choices!=null && !s.Choices.Any(c=>c.Value==value)) return "请选择有效选项";
        if(s.Kind=="command" && (!value.StartsWith('/')||value.Any(char.IsWhiteSpace))) return "请输入以 / 开头且不含空格的命令";
        if(s.Kind=="url" && value.Length>0)
        {
            var url=value.Contains("://")?value:"https://"+value;
            if(value.Any(char.IsWhiteSpace)||!Uri.TryCreate(url,UriKind.Absolute,out var uri)||uri.Scheme is not ("http" or "https")) return "请输入有效的 HTTP 或 HTTPS 地址";
        }
        if(s.Kind=="tier" && value.Length>0 && !Regex.IsMatch(value,@"^[A-Za-z0-9._-]+$")) return "仅支持字母、数字、点、下划线和短横线";
        if(s.Kind=="players" && value.Split([',','，',' ','\t'],StringSplitOptions.RemoveEmptyEntries).Any(p=>!Regex.IsMatch(p,@"^\.?[A-Za-z0-9_]{2,16}$"))) return "玩家 ID 应为 2–16 位字母、数字或下划线";
        if(s.Kind=="regex" && value.Length>0)
        {
            try { _=new Regex(value,RegexOptions.IgnoreCase,TimeSpan.FromMilliseconds(100)); }
            catch(ArgumentException) { return "正则表达式无效"; }
        }
        return null;
    }
}
