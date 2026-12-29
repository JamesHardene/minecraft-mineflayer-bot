using System.Security.Cryptography;
using MCBot.Core;

internal static class SetupTests
{
    public static async Task RunAsync(string output,Action<string,bool> check)
    {
        var path=Path.Combine(output,"setup-"+Guid.NewGuid().ToString("N"));Directory.CreateDirectory(path);
        var settings=new SettingsStore(Path.Combine(path,"settings.json"));
        var statePath=Path.Combine(path,"setup-state.json");var state=new SetupStateStore(statePath);
        var protector=new FakeProtector();var secretPath=Path.Combine(path,"login-password.json");
        var password=new LoginPasswordStore(secretPath,protector);
        var secret="test-only-"+Guid.NewGuid().ToString("N");
        SetupDraft Draft()=>new(){Host="  mc.example.test  ",Port="25565",Version="auto",Username="DemoBot",Password=secret};
        check("Setup starts incomplete",!state.Completed&&!File.Exists(statePath));
        var draft=Draft();
        check("Setup common fields validate",draft.Validate(settings)==null);
        check("Setup preserves existing backend server name",!draft.SettingsValues().ContainsKey("MC_SERVER_NAME"));
        draft.Host="";check("Setup requires server address",draft.Validate(settings)!=null);
        draft=Draft();draft.Username=" ";check("Setup requires robot ID",draft.Validate(settings)!=null);
        draft=Draft();draft.Port="65536";check("Setup validates port range",draft.Validate(settings)!=null);
        draft=Draft();draft.Version="unsupported";check("Setup rejects unsupported version",draft.Validate(settings)!=null);
        draft=Draft();draft.Password="line\nbreak";check("Setup rejects password line breaks",draft.Validate(settings)!=null);
        draft=Draft();draft.Password=new string('a',257);check("Setup enforces password length",draft.Validate(settings)!=null);
        var before=settings.Get("MC_HOST");
        check("Setup batch invalid field rejects whole save",settings.TrySaveBatch(new Dictionary<string,string>{{"MC_HOST","changed.test"},{"MC_PORT","0"}})!=null&&settings.Get("MC_HOST")==before&&!File.Exists(settings.FilePath));
        check("Setup batch rejects non-schema key",settings.TrySaveBatch(new Dictionary<string,string>{{"MC_LOGIN_PASSWORD",secret}})!=null);
        var sharedReady=true;
        settings.Changed+=_=>sharedReady&=settings.Get("MC_HOST")=="mc.example.test"&&settings.Get("MC_USERNAME")=="DemoBot";
        var service=new FirstRunSetupService(settings,password,state);
        check("Setup complete saves successfully",await service.CompleteAsync(Draft())==null);
        check("Setup publishes one consistent snapshot",sharedReady);
        check("Setup completion survives restart",new SetupStateStore(statePath).Completed);
        check("Setup settings survive restart",new SettingsStore(settings.FilePath).Get("MC_HOST")=="mc.example.test");
        check("Setup ordinary settings exclude password",!File.ReadAllText(settings.FilePath).Contains(secret)&&!File.ReadAllText(settings.FilePath).Contains("PASSWORD"));
        check("Setup password file uses protector output",!File.ReadAllText(secretPath).Contains(secret)&&File.ReadAllText(secretPath).Contains("opaque-"));
        var restored=new LoginPasswordStore(secretPath,protector);await restored.LoadAsync();
        check("Setup password survives store restart",restored.Value==secret&&restored.PersistenceWarning==null);
        check("Setup permits surrounding password spaces",await password.SaveAsync(" "+secret+" ")==null&&password.Value==" "+secret+" ");
        check("Setup invalid password preserves prior value",await password.SaveAsync("bad\nvalue")!=null&&password.Value==" "+secret+" ");
        await password.SaveAsync("");var cleared=new LoginPasswordStore(secretPath,protector);await cleared.LoadAsync();
        check("Setup empty password clears saved credential",cleared.Value==""&&cleared.PersistenceWarning==null);
        var blocker=Path.Combine(path,"blocker");File.WriteAllText(blocker,"file");
        var blockedSettings=new SettingsStore(Path.Combine(blocker,"settings.json"));
        var prior=blockedSettings.Get("MC_HOST");
        check("Setup failed settings write preserves live values",blockedSettings.TrySaveBatch(Draft().SettingsValues())!=null&&blockedSettings.Get("MC_HOST")==prior);
        await password.SaveAsync(secret);
        var untouchedState=new SetupStateStore(Path.Combine(path,"untouched-state.json"));
        var failed=new FirstRunSetupService(blockedSettings,password,untouchedState);
        draft=Draft();draft.Password="new-"+secret;
        check("Setup failed settings write reports error",await failed.CompleteAsync(draft)!=null&&!untouchedState.Completed);
        check("Setup restores password after settings write failure",password.Value==secret);
        var failedPassword=new LoginPasswordStore(Path.Combine(path,"failed-secret.json"),new FakeProtector{Fail=true});
        check("Setup failed protector reports safe error",await failedPassword.SaveAsync(secret) is {} warning&&!warning.Contains(secret)&&failedPassword.Value==""&&!File.Exists(Path.Combine(path,"failed-secret.json")));
        check("Setup failed password write blocks completion",await new FirstRunSetupService(settings,failedPassword,untouchedState).CompleteAsync(Draft())!=null&&!untouchedState.Completed);
        var blockedState=new SetupStateStore(Path.Combine(blocker,"setup-state.json"));
        check("Setup marker write failure does not claim completion",await new FirstRunSetupService(settings,password,blockedState).CompleteAsync(Draft())!=null&&!blockedState.Completed);
        File.WriteAllText(statePath,"bad json");
        check("Setup corrupt marker safely reopens wizard",!new SetupStateStore(statePath).Completed&&new SetupStateStore(statePath).PersistenceWarning!=null);
        File.WriteAllText(secretPath,"bad json");var corrupt=new LoginPasswordStore(secretPath,protector);await corrupt.LoadAsync();
        check("Setup corrupt password reports recoverable warning",corrupt.Value==""&&corrupt.PersistenceWarning!=null);
        var requests=new List<(IReadOnlyDictionary<string,string> Changes,string? Login,string? Api)>();
        var backend=new SettingsStore(backendSave:(changes,login,api)=>
        {
            requests.Add((changes,login,api));
            return Task.FromResult<string?>(login=="failure"?"保存失败":null);
        });
        var backendState=new SetupStateStore(Path.Combine(path,"rust-setup.json"));
        var backendService=new FirstRunSetupService(backend,failedPassword,backendState);
        backend.LoadBackendValues(new Dictionary<string,string>{{"MC_HOST","existing.test"},{"MC_PORT","70000"},{"MC_SERVER_NAME","existing"}},true,true);
        check("Backend validates initial values",backend.Get("MC_HOST")=="existing.test"&&backend.Get("MC_PORT")=="25565");
        check("Backend setup saves once without local credential copy",await backendService.CompleteAsync(Draft())==null&&requests.Count==1&&requests[0].Changes["MC_HOST"]=="mc.example.test"&&requests[0].Login==secret&&requests[0].Api==null&&backendState.Completed&&failedPassword.Value=="");
        draft=Draft();draft.Password="";draft.Host="changed.test";
        check("Empty placeholder preserves configured password",await backendService.CompleteAsync(draft)==null&&requests[^1].Login==null&&backend.PasswordConfigured);
        draft.ClearPassword=true;
        check("Explicit removal clears password only",await backendService.CompleteAsync(draft)==null&&requests[^1].Login==""&&!backend.PasswordConfigured&&backend.AiApiKeyConfigured);
        draft=Draft();draft.Password="failure";draft.Host="failure.test";
        check("Backend rejection preserves previous state",await backendService.CompleteAsync(draft)!=null&&backend.Get("MC_HOST")=="changed.test"&&!backend.PasswordConfigured);
        check("API key submitted separately from password",await backend.SaveBatchAsync(new Dictionary<string,string>(),apiKey:secret)==null&&requests[^1].Login==null&&requests[^1].Api==secret&&requests[^1].Changes.Count==0);
        check("API key removal is explicit",await backend.SaveBatchAsync(new Dictionary<string,string>(),apiKey:"")==null&&requests[^1].Api==""&&!backend.AiApiKeyConfigured);
        var pause=new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var queue=new SettingsStore(backendSave:async(_,_,_)=>{await pause.Task;return null;});
        var first=queue.SetAsync("MC_PORT","25566");
        var second=queue.SetAsync("MC_PORT","25565");
        var flush=queue.FlushAsync();
        check("Settings await pending writes on close",!first.IsCompleted&&!second.IsCompleted&&!flush.IsCompleted);
        pause.SetResult();
        check("Rapid edits preserve final value",await first==null&&await second==null&&await flush==null&&queue.Get("MC_PORT")=="25565");
        var concurrent=new LoginPasswordStore(Path.Combine(path,"concurrent-secret.json"),protector);
        await Task.WhenAll(concurrent.SaveAsync(secret),concurrent.SaveAsync("last-"+secret));
        var last=new LoginPasswordStore(Path.Combine(path,"concurrent-secret.json"),protector);await last.LoadAsync();
        check("Setup password writes are serialized",last.Value=="last-"+secret&&concurrent.PersistenceWarning==null);
    }
    // This is a persistence test double, never an encryption implementation.
    private sealed class FakeProtector : ISecretProtector
    {
        public bool Fail { get; init; }
        private readonly Dictionary<string,string> values=[];
        public Task<string> ProtectAsync(string value)
        {
            if(Fail)throw new CryptographicException();
            var token="opaque-"+Guid.NewGuid().ToString("N");values[token]=value;return Task.FromResult(token);
        }
        public Task<string> UnprotectAsync(string value)=>Task.FromResult(values[value]);
    }
}
