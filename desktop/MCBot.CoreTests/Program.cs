using System.Net;
using System.Text;
using System.Text.Json;
using MCBot.Core;

var results=new List<object>();
var failures=0;
void Check(string name,bool condition)
{
    results.Add(new{name,passed=condition});
    Console.WriteLine($"{(condition?"PASS":"FAIL")} {name}");
    if(!condition) failures++;
}
var output=Path.GetFullPath(args.FirstOrDefault(a=>a!="--live")??"test-results");
Directory.CreateDirectory(output);
var runtimeLogPath=Path.Combine(output,"runtime-log-check","runtime.log");
if(File.Exists(runtimeLogPath))File.Delete(runtimeLogPath);
RuntimeLog.Write(runtimeLogPath,"error","AI 测试","HTTP 401：密钥无效\r\n服务拒绝请求");
var runtimeLog=File.ReadAllText(runtimeLogPath);
Check("Runtime log records operation and reason on one line",runtimeLog.Contains("[ERROR] [AI 测试]")&&runtimeLog.Contains("HTTP 401：密钥无效 服务拒绝请求")&&runtimeLog.Count(c=>c=='\n')==1);
File.WriteAllText(runtimeLogPath,new string('x',4*1024*1024)+"\n保留的最近日志\n");
RuntimeLog.Write(runtimeLogPath,"info","后台","新的日志");
var retainedLog=File.ReadAllText(runtimeLogPath);
Check("Runtime log keeps complete recent lines when capped",retainedLog.StartsWith("保留的最近日志\n")&&
    retainedLog.Contains("[INFO] [后台] 新的日志")&&retainedLog.Count(c=>c=='\n')==2);
await SetupTests.RunAsync(output,Check);
await BackendTests.RunAsync(output,Check);
await ChatHistoryTests.RunAsync(output,Check);
MinecraftChatComponentTests.Run(Check);
var settings=new SettingsStore(Path.Combine(output,"unit-settings.json"));
Check("All schema keys unique",Schema.All.Select(s=>s.Key).Distinct().Count()==Schema.All.Count);
Check("All defaults validate",Schema.All.All(s=>settings.Validate(s,s.Default)==null));
Check("Password excluded",Schema.All.All(s=>s.Key!="MC_LOGIN_PASSWORD"));
Check("API key excluded",Schema.All.All(s=>s.Key!="MC_AI_API_KEY"));
Check("Port low rejected",settings.Set("MC_PORT","0")!=null);
Check("Port high rejected",settings.Set("MC_PORT","65536")!=null);
Check("Port text rejected",settings.Set("MC_PORT","abc")!=null);
Check("Port decimal rejected",settings.Set("MC_PORT","2.5")!=null);
Check("Valid port saved",settings.Set("MC_PORT","25566")==null&&settings.Get("MC_PORT")=="25566");
Check("Invalid port preserves value",settings.Set("MC_PORT","-1")!=null&&settings.Get("MC_PORT")=="25566");
Check("Reconnect relationship",settings.Set("MC_RECONNECT_INITIAL_SECONDS","301")!=null);
Check("Empty required value rejected",settings.Set("MC_HOST","")!=null);
Check("Newline rejected",settings.Set("MC_HOST","abc\ndef")!=null);
Check("Slash command validation",settings.Set("MC_LOGIN_COMMAND","login")?.Contains("请输入以 / 开头且不含空格的命令")==true&&settings.Get("MC_LOGIN_COMMAND")=="/l");
Check("Command whitespace rejected",settings.Set("MC_AI_REPLY_COMMAND","/m test")!=null);
Check("Offline authentication only",settings.Set("MC_AUTH","microsoft")!=null);
Check("Unsupported version rejected",settings.Set("MC_VERSION","1.20.1")!=null);
Check("Supported version saved",settings.Set("MC_VERSION","26.1.2")==null);
Check("Bad URL rejected",settings.Set("MC_AI_API_URL","ftp://example.com")!=null);
Check("AI cannot enable without endpoint",settings.Set("MC_AI_ENABLED","true")!=null&&!settings.On("MC_AI_ENABLED"));
Check("URL auto scheme",settings.Set("MC_AI_API_URL","api.example.com/v1")==null&&settings.Get("MC_AI_API_URL")=="https://api.example.com/v1");
Check("AI endpoint required only while enabled",settings.Set("MC_AI_ENABLED","true")==null&&settings.Set("MC_AI_API_URL","")!=null&&settings.Set("MC_AI_ENABLED","false")==null&&settings.Set("MC_AI_API_URL","")==null);
Check("Server identity uses the configured host",settings.Set("MC_SERVER_NAME","示例服")==null&&settings.Set("MC_HOST","mc.example.org")==null&&settings.ServerTitle=="示例服"&&settings.ServerSubtitle=="mc.example.org:25566");
Check("Default port hidden in server subtitle",settings.Set("MC_PORT","25565")==null&&settings.ServerSubtitle=="mc.example.org");
Check("Server identity handles IPv6",settings.Set("MC_HOST","::1")==null&&settings.Set("MC_PORT","25566")==null&&settings.ServerSubtitle=="[::1]:25566");
Check("Wiki API suffix normalized",settings.Set("MC_AI_WIKI_BASE_URL","https://zh.minecraft.wiki/api.php")==null&&settings.Get("MC_AI_WIKI_BASE_URL")=="https://zh.minecraft.wiki");
Check("Invalid regex rejected",settings.Set("MC_AI_WHISPER_REGEX","[")!=null);
Check("Invalid player rejected",settings.Set("MC_AI_ALLOWLIST","name-with-hyphen")!=null);
Check("Valid players accepted",settings.Set("MC_AI_ALLOWLIST","James,River_12")==null);
Check("Invalid tier rejected",settings.Set("MC_AI_SERVICE_TIER","bad tier")!=null);
Check("Tri-state default",settings.Get("MC_AI_STREAM")=="");
Check("Tri-state on",settings.Set("MC_AI_STREAM","true")==null);
Check("Tri-state off",settings.Set("MC_AI_STREAM","false")==null);
Check("Tri-state reset",settings.Set("MC_AI_STREAM","")==null);
var events=0;settings.Changed+=_=>events++;
settings.Set("MC_AUTO_RECONNECT","false");Check("Shared state event",events==1);
var loaded=new SettingsStore(settings.FilePath);Check("Settings restart persistence",loaded.Get("MC_AUTO_RECONNECT")=="false"&&loaded.Get("MC_PORT")=="25566");
Check("Saved keys allowlisted",JsonSerializer.Deserialize<Dictionary<string,string>>(File.ReadAllText(settings.FilePath))!.Keys.All(k=>Schema.All.Any(s=>s.Key==k)));
File.WriteAllText(Path.Combine(output,"corrupt-settings.json"),"bad json");
var corrupt=new SettingsStore(Path.Combine(output,"corrupt-settings.json"));Check("Corrupt file fallback",corrupt.PersistenceWarning!=null&&corrupt.Get("MC_PORT")=="25565");
var session=new DemoSession();var count=session.Messages.Count;
Check("Chat blank rejected",!session.Send("Bot","  "));
Check("Chat too long rejected",!session.Send("Bot",new string('a',257)));
Check("Chat metadata",session.Send("James","Test")&&session.Messages[^1].Sender=="James"&&session.Messages[^1].Outgoing&&session.Messages[^1].Time>DateTimeOffset.Now.AddSeconds(-5));
await session.SetOnlineAsync(false);Check("Stopped chat blocked",!session.Send("Bot","test"));
var connect=session.SetOnlineAsync(true);Check("Connecting state",session.Busy);await connect;Check("Connect completes",session.Online&&!session.Busy);
foreach(var (left,right) in new[]{("1.0.0","1.0.1"),("2.0.2","2.1.0"),("1.0.0-alpha","1.0.0-alpha.1"),("1.0.0-alpha.1","1.0.0-alpha.beta"),("1.0.0-beta.2","1.0.0-beta.11"),("1.0.0-rc.1","1.0.0")})
    Check($"SemVer {left} < {right}",ReleaseVersion.Parse(left)!.CompareTo(ReleaseVersion.Parse(right))<0);
Check("SemVer build metadata",ReleaseVersion.Parse("v2.0.2+build.4")!.CompareTo(ReleaseVersion.Parse("2.0.2"))==0);
Check("Bad versions rejected",new[]{"latest","2.0","01.0.0","1.0.0-01","1.0.0-a..b","1.0.0+build..4"}.All(s=>ReleaseVersion.Parse(s)==null));
async Task TestUpdate(string name,HttpStatusCode status,string json,string expected)
{
    var client=new HttpClient(new FakeHandler(_=>Task.FromResult(new HttpResponseMessage(status){Content=new StringContent(json,Encoding.UTF8,"application/json")})));
    var result=await new UpdateService(client).CheckAsync();Check(name,result.Code==expected);
}
await TestUpdate("Update available",HttpStatusCode.OK,"{\"tag_name\":\"v2.0.11\"}","available");
await TestUpdate("Already latest",HttpStatusCode.OK,"{\"tag_name\":\"v2.0.10\"}","current");
await TestUpdate("Older release",HttpStatusCode.OK,"{\"tag_name\":\"v1.9.9\"}","current");
await TestUpdate("No release",HttpStatusCode.NotFound,"{}","no-release");
await TestUpdate("Forbidden without quota evidence",HttpStatusCode.Forbidden,"{}","forbidden");
var clock=new UpdateClock();
int calls=0;
var redirected=new UpdateService(new HttpClient(new FakeHandler(req=>{
    calls++;
    Check("Page before API",req.RequestUri!.AbsoluteUri==UpdateService.LatestPage);
    return Task.FromResult(new HttpResponseMessage(HttpStatusCode.Found){
            Headers={Location=new Uri(UpdateService.Repository+"/releases/tag/v2.0.11")}});
})),clock);
Check("Redirect detects update",(await redirected.CheckAsync()).Version=="v2.0.11");
Check("Cached success",(await redirected.CheckAsync()).Message.Contains("缓存")&&calls==1);
clock.Advance();
Check("Cache expires",(await redirected.CheckAsync()).Code=="available"&&calls==2);
int apiCalls=0;
var fallback=new UpdateService(new HttpClient(new FakeHandler(req=>{
    if(req.RequestUri!.AbsoluteUri==UpdateService.LatestPage)
        return Task.FromResult(new HttpResponseMessage(HttpStatusCode.Found){
            Headers={Location=new Uri("https://example.org/releases/tag/v9.0.0")}});
    apiCalls++;
    var res=new HttpResponseMessage(HttpStatusCode.Forbidden);
    if(apiCalls==1)res.Headers.Add("X-RateLimit-Remaining","0");
    else {res.StatusCode=HttpStatusCode.OK;res.Content=new StringContent("{\"tag_name\":\"v2.0.10\"}");}
    return Task.FromResult(res);
})));
Check("Foreign redirect ignored and quota reported",(await fallback.CheckAsync()).Code=="rate-limited");
Check("Failed check can retry",(await fallback.CheckAsync()).Code=="current"&&apiCalls==2);
Check("API success cached",(await fallback.CheckAsync()).Code=="current"&&apiCalls==2);
await TestUpdate("Too many requests",HttpStatusCode.TooManyRequests,"{}","rate-limited");
await TestUpdate("Unknown tag",HttpStatusCode.OK,"{\"tag_name\":\"latest\"}","unknown");
await TestUpdate("Missing tag",HttpStatusCode.OK,"{}","unknown");
await TestUpdate("Invalid JSON",HttpStatusCode.OK,"bad json","network-error");
await TestUpdate("HTTP 500",HttpStatusCode.InternalServerError,"{}","http-error");
var offline=new UpdateService(new HttpClient(new FakeHandler(_=>throw new HttpRequestException("offline"))));
Check("Offline handled",(await offline.CheckAsync()).Code=="network-error");
var timeout=new UpdateService(new HttpClient(new FakeHandler(_=>throw new TaskCanceledException())));
Check("Timeout handled",(await timeout.CheckAsync()).Code=="timeout");
UpdateResult? live=null;
if(args.Contains("--live")) {live=await new UpdateService().CheckAsync();Console.WriteLine("LIVE "+JsonSerializer.Serialize(live));}
File.WriteAllText(Path.Combine(output,"core-tests.json"),JsonSerializer.Serialize(new{passed=results.Count-failures,failed=failures,results,live},new JsonSerializerOptions{WriteIndented=true}));
Console.WriteLine($"Total {results.Count}, failures {failures}");
return failures>0?1:0;

internal sealed class FakeHandler(Func<HttpRequestMessage,Task<HttpResponseMessage>> handle) : HttpMessageHandler
{
    protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request,CancellationToken cancellationToken) => handle(request);
}
internal sealed class UpdateClock : TimeProvider
{
    private long ticks;
    public override long GetTimestamp()=>ticks;
    public void Advance()=>ticks+=TimestampFrequency*300;
}
