using System.Security.Cryptography;
using System.Text.Json;

namespace MCBot.Core;

public interface ISecretProtector
{
    Task<string> ProtectAsync(string value);
    Task<string> UnprotectAsync(string value);
}

// Isolated verification store. Production passwords are submitted to Rust directly.
public sealed class LoginPasswordStore(string? filePath,ISecretProtector protector)
{
    private readonly SemaphoreSlim saveLock=new(1,1);
    public string Value { get; private set; }="";
    public string? PersistenceWarning { get; private set; }
    public event Action? Changed;
    public static string? Validate(string value) => value.Length>256?"密码最多 256 个字符":
        value.Any(c=>c is '\r' or '\n' or '\0')?"密码不能包含换行或空字符":null;
    public async Task LoadAsync()
    {
        if(filePath==null||!File.Exists(filePath)) return;
        try
        {
            var saved=JsonSerializer.Deserialize<Envelope>(await File.ReadAllTextAsync(filePath));
            if(saved is not {Version:1}||saved.ProtectedValue==null) throw new JsonException();
            var value=saved.ProtectedValue.Length==0?"":await protector.UnprotectAsync(saved.ProtectedValue);
            if(Validate(value)!=null) throw new JsonException();
            Value=value;PersistenceWarning=null;Changed?.Invoke();
        }
        catch(Exception e) when(e is IOException or UnauthorizedAccessException or JsonException or CryptographicException or FormatException)
        {PersistenceWarning="无法读取已保存的登录密码，请在配置页重新输入。";}
    }
    public async Task<string?> SaveAsync(string value)
    {
        if(Validate(value) is {} invalid) return invalid;
        await saveLock.WaitAsync();
        try
        {
            try
            {
                if(filePath!=null)
                {
                    var encrypted=value.Length==0?"":await protector.ProtectAsync(value);
                    Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(filePath))!);
                    var temp=filePath+".tmp";
                    await File.WriteAllTextAsync(temp,JsonSerializer.Serialize(new Envelope(1,encrypted)));
                    File.Move(temp,filePath,true);
                }
                Value=value;PersistenceWarning=null;Changed?.Invoke();
                return null;
            }
            catch(Exception e) when(e is IOException or UnauthorizedAccessException or CryptographicException or FormatException)
            {return PersistenceWarning=$"无法保存登录密码：{e.Message}";}
        }
        finally{saveLock.Release();}
    }
    private sealed record Envelope(int Version,string ProtectedValue);
}

public sealed class SetupStateStore
{
    private readonly string filePath;
    public bool Completed { get; private set; }
    public string? PersistenceWarning { get; private set; }
    public SetupStateStore(string filePath)
    {
        this.filePath=filePath;
        if(!File.Exists(filePath)) return;
        try
        {
            var state=JsonSerializer.Deserialize<State>(File.ReadAllText(filePath));
            Completed=state is {Version:1,Completed:true};
            if(state is not {Version:1}) PersistenceWarning="引导记录无法识别，可以重新完成设置。";
        }
        catch(Exception e) when(e is IOException or UnauthorizedAccessException or JsonException)
        {PersistenceWarning="无法读取引导记录，可以重新完成设置。";}
    }
    public string? MarkCompleted()
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(filePath))!);
            var temp=filePath+".tmp";
            File.WriteAllText(temp,JsonSerializer.Serialize(new State(1,true)));
            File.Move(temp,filePath,true);
            Completed=true;PersistenceWarning=null;return null;
        }
        catch(Exception e) when(e is IOException or UnauthorizedAccessException)
        {return PersistenceWarning="常用信息已保存，但无法记录引导完成状态。下次启动可能再次显示引导。";}
    }
    private sealed record State(int Version,bool Completed);
}

// Password is intentionally excluded from generated ToString()/record output.
public sealed class SetupDraft
{
    public string Host { get; set; }="";
    public string Port { get; set; }="25565";
    public string Version { get; set; }="26.1";
    public string Username { get; set; }="";
    public bool ClearPassword { get; set; }
    public string Password { get; set; }="";
    public Dictionary<string,string> SettingsValues() => new()
    {
        ["MC_HOST"]=Host.Trim(),["MC_PORT"]=Port.Trim(),["MC_VERSION"]=Version,
        ["MC_USERNAME"]=Username.Trim()
    };
    public string? Validate(SettingsStore settings)
    {
        foreach(var (key,value) in SettingsValues())
            if(settings.Validate(Schema.All.First(s=>s.Key==key),value) is {} error)
                return $"{Schema.All.First(s=>s.Key==key).Name}，{error}";
        return LoginPasswordStore.Validate(Password);
    }
}

public sealed class FirstRunSetupService(SettingsStore settings,LoginPasswordStore password,SetupStateStore state)
{
    public async Task<string?> CompleteAsync(SetupDraft draft)
    {
        if(draft.Validate(settings) is {} invalid) return invalid;
        if(settings.UsesBackend)
        {
            // The backend never returns the saved secret. A blank placeholder
            // must preserve it until the user explicitly requests removal.
            var change=draft.ClearPassword?"":draft.Password.Length>0?draft.Password:null;
            if(await settings.SaveBatchAsync(draft.SettingsValues(),loginPassword:change) is {} error)return error;
            return state.MarkCompleted();
        }
        var previousPassword=password.Value;
        if(await password.SaveAsync(draft.Password) is {} secretError) return secretError;
        if(settings.TrySaveBatch(draft.SettingsValues()) is {} settingsError)
        {
            var rollback=await password.SaveAsync(previousPassword);
            return rollback==null?settingsError:settingsError+" 登录密码已变更，恢复旧密码失败，请重新完成引导。";
        }
        return state.MarkCompleted();
    }
}
