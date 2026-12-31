using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using MCBot.Core;

internal static class BackendTests
{
    private static async Task CheckDiagnosticsAsync(BackendService backend,SettingsStore settings,Action<string,bool> check)
    {
        using var listener=new TcpListener(IPAddress.Loopback,0);
        listener.Start();
        var address="http://"+listener.LocalEndpoint;
        using var deadline=new CancellationTokenSource(TimeSpan.FromSeconds(20));
        var token=deadline.Token;
        async Task<string> Respond(string body,int status=200,string contentType="application/json")
        {
            using var client=await listener.AcceptTcpClientAsync(token);
            var stream=client.GetStream();
            using var reader=new StreamReader(stream,Encoding.UTF8,leaveOpen:true);
            var line=await reader.ReadLineAsync(token)??"";
            var length=0;
            while(await reader.ReadLineAsync(token) is {Length:>0} header)
                if(header.StartsWith("Content-Length:",StringComparison.OrdinalIgnoreCase))length=int.Parse(header.Split(':')[1]);
            if(length>0)
            {
                var count=0;
                var buffer=new char[length];
                while(count<length)
                {
                    var n=await reader.ReadAsync(buffer,token);
                    if(n==0)break;
                    count+=Encoding.UTF8.GetByteCount(buffer,0,n);
                }
            }
            var payload=Encoding.UTF8.GetBytes(body);
            await stream.WriteAsync(Encoding.ASCII.GetBytes($"HTTP/1.1 {status} Test\r\nContent-Type: {contentType}\r\nContent-Length: {payload.Length}\r\nConnection: close\r\n\r\n"),token);
            await stream.WriteAsync(payload,token);
            return line;
        }
        try { await backend.TestAiAsync(settings,token);check("Rust AI missing endpoint",false); }
        catch(InvalidOperationException e){check("Rust AI missing endpoint",e.Message.Contains("API 地址"));}
        var fields=new Dictionary<string,string>{{"MC_AI_API_URL",address},{"MC_AI_PROTOCOL","openai_chat"},{"MC_AI_STREAM","false"},
            {"MC_AI_WIKI_BASE_URL",address},{"MC_AI_ENABLED","false"},{"MC_AI_WIKI_MODE","off"}};
        if(await settings.SaveBatchAsync(fields) is {} error)throw new Exception(error);
        var ai=Respond("""{"choices":[{"message":{"content":"你好，测试成功"}}]}""");
        var aiResult=await backend.TestAiAsync(settings,token);
        check("Rust AI real local response with auto-reply disabled",(await ai).StartsWith("POST /v1/chat/completions ")&&aiResult.Contains("你好，测试成功")&&aiResult.Contains("非流式"));
        var wiki=Respond("""{"query":{"pages":[{"title":"信标","extract":"信标是一种能够向天空发射光柱并给予附近玩家状态效果的方块。"}]}}""");
        var wikiResult=await backend.TestWikiAsync(settings,"",token);
        var path=await wiki;
        check("Rust Wiki default query and extract",path.StartsWith("GET /api.php?")&&Uri.UnescapeDataString(path).Contains("titles=信标")&&wikiResult.Contains("发射光柱"));
        const string apiKey="diagnostic-secret-key-1234";
        if(await settings.SaveBatchAsync(new Dictionary<string,string>(),apiKey:apiKey) is {} secretError)throw new Exception(secretError);
        var denied=Respond($"{{\"metadata\":\"{new string('x', 400)}\",\"error\":{{\"message\":\"Provider rejected \\u0064{apiKey[1..]}\"}}}}",401);
        try {await backend.TestAiAsync(settings,token);check("Rust AI auth failure",false);}
        catch(InvalidOperationException e)
        {
            var diagnostic=e.Message.Contains("401")&&e.Message.Contains("Provider rejected [API 密钥已隐藏]")&&!e.Message.Contains(apiKey);
            check("Rust AI failure reports provider reason and hides API key",diagnostic);
            if(!diagnostic)Console.WriteLine("AI diagnostic received: "+e.Message.Replace(apiKey,"[test key]"));
        }
        await denied;
        if(await settings.SetAsync("MC_AI_STREAM","true") is {} streamError)throw new Exception(streamError);
        var streamFailure=Respond($"data: {{\"type\":\"error\",\"message\":\"Stream rejected {apiKey}\"}}\n\n",contentType:"text/event-stream");
        try {await backend.TestAiAsync(settings,token);check("Rust AI reports SSE provider errors",false);}
        catch(InvalidOperationException e){check("Rust AI reports SSE provider errors",
            e.Message.Contains("Stream rejected [API 密钥已隐藏]")&&!e.Message.Contains(apiKey));}
        await streamFailure;
        async Task SendWikiFailures()
        {
            var error=JsonSerializer.Serialize(new {error=new {code="badrequest",info="MediaWiki refused this query "+new string('x',470)+" "+apiKey}});
            await Respond(error);
            await Respond(error);
        }
        var wikiFailure=SendWikiFailures();
        try {await backend.TestWikiAsync(settings,"不存在",token);check("Rust Wiki reports errors from HTTP 200",false);}
        catch(InvalidOperationException e){check("Rust Wiki reports errors from HTTP 200",
            e.Message.Contains("HTTP 200")&&e.Message.Contains("MediaWiki refused this query")
            &&!e.Message.Contains("diagnostic-"));}
        await wikiFailure;
        if(await settings.SaveBatchAsync(new Dictionary<string,string>(),apiKey:"") is {} clearError)throw new Exception(clearError);
        using var cancel=new CancellationTokenSource();
        var slow=backend.TestWikiAsync(settings,"红石",cancel.Token);
        using var pending=await listener.AcceptTcpClientAsync(token);
        try
        {
            var save=await settings.SetAsync("MC_SERVER_NAME","测试服务器").WaitAsync(TimeSpan.FromSeconds(3));
            check("Rust diagnostics do not block configuration",save==null&&!slow.IsCompleted);
        }
        finally {cancel.Cancel();}
        try {await slow;check("Rust Wiki cancellation",false);}
        catch(OperationCanceledException){check("Rust Wiki cancellation",true);}
    }
    public static async Task RunAsync(string output, Action<string,bool> check)
    {
        var dir=Directory.CreateDirectory(Path.Combine(output,"backend-"+Guid.NewGuid().ToString("N"))).FullName;
        var cfg=Path.Combine(dir,"minecraft-bot.env");
        var control=Path.Combine(dir,"control.json");
        var missing=new DemoSession(enableDemo:false);
        check("No implicit demo on missing backend",!missing.Online&&!missing.CanSend&&!missing.CanToggle&&missing.Messages.Count==0);
        var demo=new DemoSession();
        for(var i=0;i<DemoSession.LiveMessageLimit+20;i++)demo.Send("Bot","entry "+i);
        check("Bounded live list retains longer searchable history",demo.Messages.Count==DemoSession.LiveMessageLimit&&demo.History.Count>demo.Messages.Count);
        foreach(var name in new[]{"MCBot.exe","mcbot.exe","mcbot-core.exe"})
        {
            var path=Path.Combine(dir,name);
            File.WriteAllText(path,"not a backend");
            try{BackendService.ValidateExecutable(path);check("Reject "+name,false);}
            catch(InvalidOperationException){check("Reject "+name,true);}
        }

        var exe=Environment.GetEnvironmentVariable("MCBOT_TEST_BACKEND");
        if(!string.IsNullOrWhiteSpace(exe))
        {
            await using var backend=new BackendService(exe,cfg,dir);
            var initial=await backend.GetConfigurationAsync();
            check("Rust bootstrap isolated config",File.Exists(cfg)&&initial["MC_HOST"]=="play.example.com");
            var settings=new SettingsStore(backendSave:backend.SaveConfigurationAsync);
            settings.LoadBackendValues(initial,backend.PasswordConfigured,backend.AiApiKeyConfigured);
            var service=new FirstRunSetupService(settings,new LoginPasswordStore(null,null!),new SetupStateStore(Path.Combine(dir,"setup.json")));
            var draft=new SetupDraft{Host="test.invalid",Username="TestBot",Password="dummy-login"};
            check("Rust setup writes login and ordinary fields",await service.CompleteAsync(draft)==null&&backend.PasswordConfigured&&!backend.AiApiKeyConfigured);
            check("Rust API key update independent of login",await settings.SaveBatchAsync(new Dictionary<string,string>(),apiKey:"dummy-api")==null&&backend.AiApiKeyConfigured&&backend.PasswordConfigured);
            var text=File.ReadAllText(cfg);
            check("Rust stores the correct fields",text.Contains("MC_LOGIN_PASSWORD=\"dummy-login\"")&&text.Contains("MC_AI_API_KEY=\"dummy-api\""));
            draft.Password="";
            draft.Username="TestBot2";
            check("Blank setup keeps password",await service.CompleteAsync(draft)==null&&backend.PasswordConfigured);
            check("Rust API clear keeps login",await settings.SaveBatchAsync(new Dictionary<string,string>(),apiKey:"")==null&&!backend.AiApiKeyConfigured&&backend.PasswordConfigured);
            check("Explicit login clear",await settings.SaveBatchAsync(new Dictionary<string,string>(),loginPassword:"")==null&&!backend.PasswordConfigured);
            var saves=await Task.WhenAll(settings.SetAsync("MC_PORT","25567"),settings.SetAsync("MC_PORT","25568"));
            var saved=await backend.GetConfigurationAsync();
            check("Rust async config queue keeps newest value",saves.All(s=>s==null)&&saved["MC_PORT"]=="25568"&&saved["MC_USERNAME"]=="TestBot2");
            await CheckDiagnosticsAsync(backend,settings,check);
            // Hold a local Minecraft connection open while the CLI returns.
            // A daemon inheriting the CLI pipes used to block the switch here.
            using var local=new TcpListener(IPAddress.Loopback,0);
            local.Start();
            var localPort=((IPEndPoint)local.LocalEndpoint).Port;
            var localSettings=new Dictionary<string,string>{
                ["MC_HOST"]="127.0.0.1",["MC_PORT"]=localPort.ToString(),["MC_AI_ENABLED"]="false"
            };
            if(await backend.SaveConfigurationAsync(localSettings) is {} error)throw new Exception(error);
            var live=new DemoSession(backend:backend,enableDemo:false);
            try
            {
                var start=System.Diagnostics.Stopwatch.StartNew();
                await live.SetOnlineAsync(true);
                check("Rust start returns while the daemon is alive",start.Elapsed<TimeSpan.FromSeconds(10)&&live.Running&&!live.Busy&&live.CanToggle);
                using var deadline=new CancellationTokenSource(TimeSpan.FromSeconds(5));
                using var peer=await local.AcceptTcpClientAsync(deadline.Token);
                check("Rust connecting status allows stop, blocks chat",!live.CanSend&&live.SwitchOn&&live.Status!="正在启动…");
                var pid=live.LiveStatus!.Value.GetProperty("processPid").GetInt32();
                var applied=new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
                void Observe(JsonElement status)
                {
                    if(status.GetProperty("autoReconnect").ValueKind==JsonValueKind.False)
                        applied.TrySetResult(status);
                }
                backend.StatusReceived+=Observe;
                var change=new Dictionary<string,string>{
                    ["MC_AUTO_RECONNECT"]="false",["MC_STATUS_INTERVAL_SECONDS"]="1",
                    ["MC_AI_MODEL"]="local-test",["MC_AI_MAX_CONCURRENT"]="1",
                    ["MC_ANTIAFK"]="false",["MC_STOP_ON_KICK"]="false"
                };
                var result=await backend.SaveConfigurationAsync(change,apiKey:"dummy-live-key");
                check("Running daemon acknowledges reload",result==null&&backend.ReloadConfirmed&&backend.ReloadWarning==null);
                var snapshot=await applied.Task.WaitAsync(deadline.Token);
                backend.StatusReceived-=Observe;
                check("Live reconnect policy changes without replacing the session",
                    !snapshot.GetProperty("stopOnKick").GetBoolean()&&snapshot.GetProperty("processPid").GetInt32()==pid&&
                    !local.Pending()&&live.SwitchOn);
                check("Clear live API key",await backend.SaveConfigurationAsync(new Dictionary<string,string>(),apiKey:"")==null
                    &&backend.ReloadConfirmed&&!backend.AiApiKeyConfigured);
                check("Connection changes stay pending",await backend.SaveConfigurationAsync(new Dictionary<string,string>{{"MC_PORT","25566"}})==null
                    &&!backend.ReloadConfirmed);
                check("Later hot save preserves active port",await backend.SaveConfigurationAsync(new Dictionary<string,string>{{"MC_AI_MODEL","another-model"}})==null
                    &&backend.ReloadConfirmed&&live.LiveStatus!.Value.GetProperty("port").GetInt32()==localPort&&!local.Pending());
                if(await backend.SaveConfigurationAsync(localSettings) is {} restoreError)throw new Exception(restoreError);
                var runtimeLog=Path.Combine(backend.DataDirectory,"runtime.log");
                check("Desktop Rust backend writes readable runtime events",File.Exists(runtimeLog)&&File.ReadAllText(runtimeLog).Contains("[后台] 正在连接服务器"));
            }
            finally{await backend.StopAsync();}
            check("Rust test daemon exits without a stale endpoint",!live.Running&&!File.Exists(control));
            using var kickTimeout=new CancellationTokenSource(TimeSpan.FromSeconds(18));
            var token=kickTimeout.Token;
            var notices=new List<string>();
            live.StoppedByServer+=notices.Add;
            async Task RejectLoginAsync()
            {
                using var client=await local.AcceptTcpClientAsync(token);
                var stream=client.GetStream();
                // Both login frames in this loopback fixture have single-byte lengths.
                for(int i=0;i<2;i++)
                {
                    var length=new byte[1];
                    await stream.ReadExactlyAsync(length,token);
                    await stream.ReadExactlyAsync(new byte[length[0]],token);
                }
                var body=Encoding.UTF8.GetBytes("""{"text":"玩家 TestBot2 已经在线了!"}""");
                await stream.WriteAsync(new byte[]{(byte)(body.Length+2),0,(byte)body.Length}.Concat(body).ToArray(),token);
            }
            foreach(var (automatic,stopOnKick) in new[]{(false,false),(true,true),(true,false)})
            {
                var options=new Dictionary<string,string>{
                    ["MC_VERSION"]="1.21.11",["MC_RECONNECT_INITIAL_SECONDS"]="1",["MC_RECONNECT_JITTER_SECONDS"]="0",
                    ["MC_AUTO_RECONNECT"]=automatic?"true":"false",["MC_STOP_ON_KICK"]="false"
                };
                if(await backend.SaveConfigurationAsync(options) is {} problem)throw new Exception(problem);
                notices.Clear();
                try
                {
                    var launch=live.SetOnlineAsync(true);
                    if(stopOnKick)
                    {
                        await launch;
                        var update=await backend.SaveConfigurationAsync(new Dictionary<string,string>{{"MC_STOP_ON_KICK","true"}});
                        check("Live kick policy acknowledged before server rejection",update==null&&backend.ReloadConfirmed);
                    }
                    await RejectLoginAsync();
                    await launch;
                    if(stopOnKick||!automatic)
                    {
                        while(notices.Count==0)await Task.Delay(15,token);
                        var notice=ConnectionDiagnostics.From(live.LiveStatus,DateTimeOffset.Now);
                        check($"Rust kick stops daemon {automatic}/{stopOnKick}",!live.Running&&!live.SwitchOn&&live.CanToggle&&!File.Exists(control));
                        check($"Rust kick keeps reason and zero retries {automatic}/{stopOnKick}",notices.Single()=="玩家 TestBot2 已经在线了!"&&
                            notice?.Details.Contains("已尝试重连 0 次")==true&&notice.Details.Contains("后台已停止"));
                        await using var reopened=new BackendService(exe,cfg,dir);
                        var restored=new DemoSession(backend:reopened,enableDemo:false);
                        var restoredSettings=new SettingsStore(Path.Combine(dir,"reopened-settings.json"));
                        restoredSettings.LoadBackendValues(await reopened.GetConfigurationAsync(),false,false);
                        await restored.ConnectIfRunningAsync(restoredSettings);
                        check($"Rust stopped reason survives window reopen {automatic}/{stopOnKick}",
                            !restored.Running&&ConnectionDiagnostics.StoppedAfterKick(restored.LiveStatus));
                        if(restoredSettings.Set("MC_HOST","other.example.test") is {} saveError)throw new Exception(saveError);
                        restored.ClearUnrelatedKick(restoredSettings);
                        check($"Other server does not inherit kick {automatic}/{stopOnKick}",restored.LiveStatus==null);
                    }
                    else
                    {
                        while(live.Status!="正在重连")await Task.Delay(15,token);
                        var notice=ConnectionDiagnostics.From(live.LiveStatus,DateTimeOffset.Now);
                        check("Rust pending retry not counted",notice?.Details.Contains("已尝试重连 0 次")==true&&notice.Details.Contains("下次重连")&&live.Running);
                        await RejectLoginAsync();
                        while(live.LiveStatus?.GetProperty("reconnectCount").GetInt32()!=1||live.Status!="正在重连")await Task.Delay(15,token);
                        check("Rust first actual retry counted once",live.SwitchOn&&notices.Count==0&&
                            ConnectionDiagnostics.From(live.LiveStatus,DateTimeOffset.Now)?.Details.Contains("已尝试重连 1 次")==true);
                    }
                }
                finally{if(File.Exists(control))await backend.StopAsync();}
            }

            var seed=new Dictionary<string,string>{{"MC_SERVER_NAME","Before reset"}};
            if(await backend.SaveConfigurationAsync(seed,"sample-password","sample-api-key") is {} saveFailure)
                throw new Exception(saveFailure);
            var historyFile=Path.Combine(dir,"chat-history.json");
            var history=new ChatHistoryStore(historyFile);
            history.Add(new ChatMessage("Player","test",DateTimeOffset.Now,false),"test");
            await history.FlushAsync();
            var setup=Path.Combine(dir,"setup-state.json");
            new SetupStateStore(setup).MarkCompleted();
            var unrelated=Path.Combine(dir,"other-file.txt");
            File.WriteAllText(unrelated,"keep");
            using(var locked=File.Open(historyFile,FileMode.Open,FileAccess.Read,FileShare.None))
            {
                try{LocalDataReset.DeleteFiles(cfg,dir);check("Locked file prevents partial reset",false);}
                catch(IOException){check("Locked file prevents partial reset",File.Exists(cfg)&&File.Exists(setup));}
            }
            try
            {
                await live.SetOnlineAsync(true);
                using var peer=await local.AcceptTcpClientAsync(token);
                await LocalDataReset.ResetAsync(backend,history);
                check("Rust reset stops an active daemon",!live.Running&&!File.Exists(control));
                check("Rust reset clears config, logs, history, setup and status",
                    new[]{cfg,historyFile,setup,Path.Combine(dir,"mcbot.log"),Path.Combine(dir,"status.json")}.All(path=>!File.Exists(path)));
                check("Rust reset keeps unrelated files",File.ReadAllText(unrelated)=="keep");
                var defaults=await backend.GetConfigurationAsync();
                check("Rust reset boots without secrets or setup",!backend.PasswordConfigured&&!backend.AiApiKeyConfigured&&
                    defaults["MC_HOST"]=="play.example.com"&&defaults["MC_AUTH"]=="offline"&&!new SetupStateStore(setup).Completed);
            }
            finally{if(File.Exists(control))await backend.StopAsync();}
        }

        await using var transport=new BackendService(Path.Combine(dir,"mcbot-core.exe"),cfg,dir);
        var session=new DemoSession(backend:transport,enableDemo:false);
        foreach(var bad in new[]{"{","{}","[]","{\"host\":\"127.0.0.1\",\"port\":0,\"token\":\"stub\"}"})
        {
            File.WriteAllText(control,bad);
            await session.ConnectIfRunningAsync();
            check("Bad endpoint handled "+bad.Length,!session.Running&&!session.CanSend&&transport.ConnectionError!=null);
        }
        using var limit=new CancellationTokenSource(TimeSpan.FromSeconds(12));
        var ct=limit.Token;
        using var listener=new TcpListener(IPAddress.Loopback,0);
        listener.Start();
        var port=((IPEndPoint)listener.LocalEndpoint).Port;
        File.WriteAllText(control,JsonSerializer.Serialize(new {host="127.0.0.1",port,token=new string('1',32),pid=Environment.ProcessId}));
        async Task WaitFor(Func<bool> test)
        {
            while(!test())await Task.Delay(15,ct);
        }
        async Task<(TcpClient,StreamReader,StreamWriter)> Accept(string status)
        {
            var socket=await listener.AcceptTcpClientAsync(ct);
            var reader=new StreamReader(socket.GetStream());
            var writer=new StreamWriter(socket.GetStream(),new UTF8Encoding(false)){AutoFlush=true};
            using var request=JsonDocument.Parse((await reader.ReadLineAsync(ct))!);
            check("Subscription requests local status",request.RootElement.GetProperty("op").GetString()=="subscribe");
            await writer.WriteLineAsync(JsonSerializer.Serialize(new {id="winui-subscribe",op="subscribe",ok=true,status=new{status,processPid=Environment.ProcessId}}));
            return (socket,reader,writer);
        }
        var connect=session.ConnectIfRunningAsync();
        var (client,input,outputStream)=await Accept("connecting");
        using(client)
        {
            await connect;
            check("Daemon running while game is connecting",session.Running&&!session.Online&&!session.CanSend);
            await outputStream.WriteLineAsync("""{"event":"status","status":{"status":"online","position":{"x":12},"aiMetrics":{"conversationCount":7}}}""");
            await WaitFor(()=>session.CanSend);
            check("Online status replaces starting and enables sending",session.Status=="已连接"&&session.Online&&session.CanSend);
            check("Live metrics refresh",session.LiveStatus!.Value.GetProperty("aiMetrics").GetProperty("conversationCount").GetInt32()==7);
            await outputStream.WriteLineAsync("""{"event":"message","text":"fallback","component":{"text":"click","color":"gold","clickEvent":{"action":"suggest_command","value":"/test"}}}""");
            await WaitFor(()=>session.Messages.Count>0);
            check("Live rich message",session.Messages[0].RichText?.Spans[0].ClickEvent?.Value=="/test");
            foreach(var (text,op) in new[]{("hello","say"),("/test","command")})
            {
                var sending=session.SendAsync("Bot",text);
                using var req=JsonDocument.Parse((await input.ReadLineAsync(ct))!);
                check("Wire "+op,req.RootElement.GetProperty("op").GetString()==op&&req.RootElement.GetProperty("text").GetString()==text);
                await outputStream.WriteLineAsync(JsonSerializer.Serialize(new{id=req.RootElement.GetProperty("id").GetString(),ok=true}));
                await sending.WaitAsync(ct);
            }
            await outputStream.WriteLineAsync("""{"event":"status","status":{"status":"kicked"}}""");
            await WaitFor(()=>!session.CanSend);
            check("Kicked disables chat",session.Running&&!session.Online);
        }
        await WaitFor(()=>!session.Running);
        var (again,_,_)=await Accept("online");
        using(again)
        {
            await WaitFor(()=>session.Online);
            check("Automatic control reconnection",session.CanSend);
        }
    }
}
