using System.Globalization;
using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace MCBot.Core;

public sealed record ChatHistoryEntry(Guid Id,string Sender,string Text,DateTimeOffset Time,bool Outgoing,string ServerName)
{
    public string Timestamp => Time.ToLocalTime().ToString("HH:mm:ss",CultureInfo.CurrentCulture);
    public string Initials => new(Sender.Where(char.IsLetterOrDigit).Take(2).ToArray());
    public MinecraftChatDocument? RichText { get; init; }
    public ChatMessage ToMessage() => new(Sender,Text,Time,Outgoing){Id=Id,RichText=RichText};
}

public sealed record ChatHistoryQuery(DateTimeOffset? FromInclusive=null,DateTimeOffset? UntilExclusive=null,string? Keyword=null)
{
    public string? Validate() => FromInclusive is {} from&&UntilExclusive is {} until&&from>=until?"结束时间不能早于开始时间。":null;
    public IReadOnlyList<ChatHistoryEntry> Apply(IEnumerable<ChatHistoryEntry> source)
    {
        if(Validate() is {} error) throw new ArgumentException(error);
        var keyword=Keyword?.Trim();
        return source.Where(message=>
            (FromInclusive==null||message.Time>=FromInclusive)&&
            (UntilExclusive==null||message.Time<UntilExclusive)&&
            (string.IsNullOrEmpty(keyword)||message.Text.Contains(keyword,StringComparison.OrdinalIgnoreCase)))
            .OrderBy(message=>message.Time).ToArray();
    }

    // The UI specifies local minutes. Include the complete selected end minute.
    // Ambiguous autumn-clock minutes include both occurrences, while missing
    // spring-clock minutes are rejected instead of being silently shifted.
    public static ChatHistoryQuery ForLocalMinutes(DateTime? fromDate,TimeSpan fromTime,DateTime? untilDate,TimeSpan untilTime,
        string? keyword=null,TimeZoneInfo? zone=null)
    {
        zone??=TimeZoneInfo.Local;
        if(fromTime<TimeSpan.Zero||fromTime>=TimeSpan.FromDays(1)||untilTime<TimeSpan.Zero||untilTime>=TimeSpan.FromDays(1))
            throw new ArgumentException("请选择有效的本地时间。");
        var from=fromDate is {} first?LocalBoundary(first.Date+fromTime,zone,false):null;
        DateTimeOffset? until=null;
        if(untilDate is {} last)
        {
            var endMinute=last.Date+untilTime;
            // Add a real minute after resolving the selected wall-clock minute.
            // Its next wall-clock minute can be absent during the spring jump.
            until=LocalBoundary(endMinute,zone,true)!.Value.AddMinutes(1);
        }
        var query=new ChatHistoryQuery(from,until,keyword);
        if(query.Validate() is {} error) throw new ArgumentException(error);
        return query;
    }
    private static DateTimeOffset? LocalBoundary(DateTime value,TimeZoneInfo zone,bool isEnd)
    {
        value=DateTime.SpecifyKind(value,DateTimeKind.Unspecified);
        if(zone.IsInvalidTime(value)) throw new ArgumentException("所选时间在本地时区不存在，请重新选择。");
        var offset=zone.IsAmbiguousTime(value)
            ?(isEnd?zone.GetAmbiguousTimeOffsets(value).Min():zone.GetAmbiguousTimeOffsets(value).Max())
            :zone.GetUtcOffset(value);
        return new DateTimeOffset(value,offset).ToUniversalTime();
    }
}

public sealed class ChatHistoryStore
{
    private sealed record Document(int Version,List<ChatHistoryEntry> Messages);
    private readonly List<ChatHistoryEntry> records=[];
    private readonly HashSet<Guid> ids=[];
    private readonly object gate=new();
    private readonly ConditionalWeakTable<ChatHistoryEntry,byte[]> encoded=new();
    private long revision,savedRevision;
    private Task<bool>? writer;
    private TaskCompletionSource? flushSignal;
    private readonly Func<string?>? sensitiveCommandProvider;
    private readonly string? runtimeLogPath;
    private const long MaximumFileBytes=16*1024*1024;
    public string? FilePath { get; }
    public int MaximumMessages { get; }
    public bool HasSavedState { get; private set; }
    public string? PersistenceWarning { get; private set; }
    public int Count { get { lock(gate)return records.Count; } }
    public IReadOnlyList<ChatHistoryEntry> Records { get { lock(gate)return records.ToArray(); } }
    public event Action? Changed;
    public event Action? PersistenceChanged;
    public ChatHistoryStore(string? filePath=null,int maximumMessages=5000,Func<string?>? sensitiveCommandProvider=null,string? runtimeLogPath=null)
    {
        if(maximumMessages<1||maximumMessages>50000) throw new ArgumentOutOfRangeException(nameof(maximumMessages));
        FilePath=filePath;MaximumMessages=maximumMessages;this.sensitiveCommandProvider=sensitiveCommandProvider;this.runtimeLogPath=runtimeLogPath;
        if(filePath==null||!File.Exists(filePath)) return;
        try
        {
            if(new FileInfo(filePath).Length>MaximumFileBytes) throw new InvalidDataException("History file exceeds the supported size.");
            var document=JsonSerializer.Deserialize<Document>(File.ReadAllText(filePath));
            if(document is not {Version:1,Messages:not null}) throw new InvalidDataException("Unsupported history format.");
            var clean=document.Messages.Where(ValidEntry).Where(entry=>!ContainsSensitiveContent(entry))
                .DistinctBy(entry=>entry.Id).OrderBy(entry=>entry.Time).TakeLast(MaximumMessages)
                .Select(RestoreLegacyTranslation);
            records.AddRange(clean);ids.UnionWith(records.Select(entry=>entry.Id));HasSavedState=true;
        }
        catch(Exception error) when(error is IOException or InvalidDataException or UnauthorizedAccessException or JsonException or ArgumentException)
        {
            // A damaged file is retained for deliberate recovery. It is never
            // overwritten by sample data or the next sent message.
            LogPersistenceError("读取",error);
            PersistenceWarning="无法读取本地历史，当前仅保留本次会话的记录。可在历史面板中清空损坏文件后重新保存。";
            readFailed=true;
        }
    }
    private bool readFailed;
    private static ChatHistoryEntry RestoreLegacyTranslation(ChatHistoryEntry entry)
    {
        // Old records store the rendered runs, not the original component.
        // Only unwrap the old formatter's exact run boundaries when the
        // remaining content agrees with the independently saved backend text.
        if(entry.Outgoing || entry.RichText is not {IsTruncated:false,Spans.Count:>=4} rich)return entry;
        var spans=rich.Spans;
        if(spans[0].Text is not ("%s" or "%1$s") || spans[1].Text!=" [" || spans[^1].Text!="]")return entry;
        var body=spans.Skip(2).Take(spans.Count-3).ToArray();
        if(string.Concat(body.Select(span=>span.Text))!=entry.Text)return entry;
        return entry with {RichText=new MinecraftChatDocument(body)};
    }
    private static bool ValidEntry(ChatHistoryEntry entry) => entry!=null&&entry.Id!=Guid.Empty&&
        !string.IsNullOrWhiteSpace(entry.Sender)&&entry.Sender.Length<=128&&
        !string.IsNullOrWhiteSpace(entry.Text)&&entry.Text.Length<=8192&&entry.ServerName is {Length:<=256}&&
        (entry.RichText==null||entry.RichText.Spans!=null&&entry.RichText.Spans.All(span=>span?.Text!=null));

    public bool ContainsSensitiveContent(string text)
    {
        var value=text.TrimStart();
        var command=value.Split((char[]?)null,StringSplitOptions.RemoveEmptyEntries).FirstOrDefault();
        var configured=sensitiveCommandProvider?.Invoke()?.Trim().Split(' ',StringSplitOptions.RemoveEmptyEntries).FirstOrDefault();
        if(command!=null&&(new[]{"/l","/login","/reg","/register","/changepassword","/changepass","/password"}.Contains(command,StringComparer.OrdinalIgnoreCase)||
            !string.IsNullOrEmpty(configured)&&string.Equals(command,configured,StringComparison.OrdinalIgnoreCase))) return true;
        try
        {
            return Regex.IsMatch(value,@"(?:api[_-]?key|access[_-]?token|authorization|password|密码|密钥)\s*[:=：]\s*\S+",RegexOptions.IgnoreCase|RegexOptions.CultureInvariant,TimeSpan.FromMilliseconds(100))||
                Regex.IsMatch(value,@"\bBearer\s+\S+|\bsk-(?:proj-)?[A-Za-z0-9_-]{12,}|\bAIza[0-9A-Za-z_-]{20,}|\bgh[pousr]_[A-Za-z0-9]{20,}",RegexOptions.IgnoreCase|RegexOptions.CultureInvariant,TimeSpan.FromMilliseconds(100));
        }
        catch(RegexMatchTimeoutException)
        {
            // A message may still be sent when inspection times out, but it is
            // excluded from the on-disk archive conservatively.
            return true;
        }
    }
    private bool ContainsSensitiveContent(ChatHistoryEntry entry)
    {
        if(ContainsSensitiveContent(entry.Text))return true;
        if(entry.RichText is not {} richText)return false;
        if(ContainsSensitiveContent(richText.PlainText))return true;
        return richText.Spans.Any(span=>
            span.HoverText is {} hover&&ContainsSensitiveContent(hover)||
            span.ClickEvent?.Value is {} action&&ContainsSensitiveContent(action));
    }
    public bool Add(ChatMessage message,string serverName)
    {
        var entry=new ChatHistoryEntry(message.Id,message.Sender,message.Text,message.Time,message.Outgoing,serverName){RichText=message.RichText};
        if(!ValidEntry(entry)||ContainsSensitiveContent(entry))return false;
        lock(gate)
        {
            if(!ids.Add(entry.Id))return false;
            records.Add(entry);
            if(records.Count>MaximumMessages){ids.Remove(records[0].Id);records.RemoveAt(0);}
            revision++;
            if(FilePath==null){savedRevision=revision;HasSavedState=true;}
            else if(!readFailed)StartWriter();
        }
        Changed?.Invoke();
        return true;
    }
    public bool Clear()
    {
        // Clearing must actually clear the file. Failure leaves both the current
        // list and the saved file intact and remains visible to the user.
        lock(gate)
        {
            if(FilePath!=null&&!WriteSnapshot([],revision+1))
            {
                PersistenceWarning="无法清空本地历史，现有记录未删除。请检查文件权限或磁盘状态后重试。";
                return false;
            }
            records.Clear();ids.Clear();readFailed=false;
            savedRevision=++revision;HasSavedState=true;PersistenceWarning=null;
        }
        Changed?.Invoke();return true;
    }

    // One writer per store. A fixed interval also saves a continuously busy chat.
    private void StartWriter()
    {
        if(writer!=null)return;
        flushSignal=new(TaskCreationOptions.RunContinuationsAsynchronously);
        writer=Task.Run(WriteBatchesAsync);
    }
    public Task<bool> FlushAsync()
    {
        lock(gate)
        {
            if(revision==savedRevision)return Task.FromResult(true);
            if(readFailed)return Task.FromResult(false);
            StartWriter();
            flushSignal!.TrySetResult();
            return writer!;
        }
    }
    private async Task<bool> WriteBatchesAsync()
    {
        while(true)
        {
            await Task.WhenAny(Task.Delay(500),flushSignal!.Task).ConfigureAwait(false);
            ChatHistoryEntry[] snapshot;
            long version;
            lock(gate)
            {
                if(savedRevision==revision){writer=null;return true;}
                snapshot=records.ToArray();version=revision;
            }
            var ok=WriteSnapshot(snapshot,version);
            bool finished,notify;
            lock(gate)
            {
                var previous=PersistenceWarning;
                if(version>savedRevision)
                {
                    if(ok){savedRevision=version;HasSavedState=true;PersistenceWarning=null;}
                    else PersistenceWarning="本地聊天历史保存失败，关闭程序后未保存的消息可能丢失。";
                }
                else ok=true; // A successful clear superseded this snapshot.
                notify=previous!=PersistenceWarning;
                finished=savedRevision==revision||!ok;
                if(finished)writer=null;
            }
            if(notify)PersistenceChanged?.Invoke();
            if(finished)return ok;
        }
    }
    private bool WriteSnapshot(ChatHistoryEntry[] snapshot,long version)
    {
        var temp=FilePath+"."+Guid.NewGuid().ToString("N")+".tmp";
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(FilePath!))!);
            // Reuse immutable rows, retaining the newest suffix that fits the read limit.
            var rows=new List<byte[]>(snapshot.Length);
            long remaining=MaximumFileBytes-64;
            for(var i=snapshot.Length-1;i>=0;i--)
            {
                var row=encoded.GetValue(snapshot[i],static item=>JsonSerializer.SerializeToUtf8Bytes(item));
                remaining-=row.Length+1;
                if(remaining<0)break;
                rows.Add(row);
            }
            using(var file=new FileStream(temp,FileMode.CreateNew,FileAccess.Write,FileShare.None,65536))
            {
                file.Write("{\"Version\":1,\"Messages\":["u8);
                for(var i=rows.Count-1;i>=0;i--)
                {
                    if(i!=rows.Count-1)file.WriteByte((byte)',');
                    file.Write(rows[i]);
                }
                file.Write("]}"u8);
            }
            // Clear may finish while a batch is being encoded. Never resurrect it.
            lock(gate)
                if(version>savedRevision)File.Move(temp,FilePath!,true);
            return true;
        }
        catch(Exception error) when(error is IOException or UnauthorizedAccessException or JsonException or ArgumentException)
        {
            LogPersistenceError("保存",error);
            return false;
        }
        finally
        {
            try{if(File.Exists(temp))File.Delete(temp);}catch(IOException){}catch(UnauthorizedAccessException){}
        }
    }
    private void LogPersistenceError(string operation,Exception error)
    {
        var path=runtimeLogPath;
        if(path==null&&FilePath is {} historyPath)path=Path.Combine(Path.GetDirectoryName(Path.GetFullPath(historyPath))!,"runtime.log");
        if(path==null)return;
        RuntimeLog.Write(path,
            "error","聊天历史",$"{operation}失败。{error.GetType().Name}：{error.Message}");
    }
}
