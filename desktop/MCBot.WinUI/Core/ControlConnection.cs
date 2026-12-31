using System.Collections.Concurrent;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;

namespace MCBot.Core;

/// <summary>One authenticated loopback subscription. Requests never cross reconnects.</summary>
internal sealed class ControlConnection : IDisposable
{
    private readonly TcpClient client;
    private readonly StreamReader reader;
    private readonly StreamWriter writer;
    private readonly string token;
    private readonly SemaphoreSlim sendLock = new(1, 1);
    private readonly ConcurrentDictionary<string, TaskCompletionSource<JsonElement>> pending = new();

    private ControlConnection(TcpClient client, string token)
    {
        this.client = client;
        this.token = token;
        var stream = client.GetStream();
        reader = new StreamReader(stream, Encoding.UTF8, false, 4096, leaveOpen:true);
        writer = new StreamWriter(stream, new UTF8Encoding(false), leaveOpen:true) { AutoFlush = true, NewLine = "\n" };
    }

    private static string? StringValue(JsonElement obj, string key) =>
        obj.ValueKind == JsonValueKind.Object && obj.TryGetProperty(key, out var item) && item.ValueKind == JsonValueKind.String
            ? item.GetString() : null;

    private static JsonElement GetStatus(JsonElement root)
    {
        if (!root.TryGetProperty("status", out var status) || string.IsNullOrWhiteSpace(StringValue(status, "status")))
            throw new InvalidDataException("机器人状态数据不完整。");
        return status.Clone();
    }

    public static async Task<(ControlConnection,JsonElement)> OpenAsync(string path, CancellationToken ct)
    {
        using var doc = JsonDocument.Parse(await File.ReadAllTextAsync(path, ct));
        var root = doc.RootElement;
        var token = StringValue(root,"token");
        if (StringValue(root,"host") != "127.0.0.1"
            || !root.TryGetProperty("pid",out var pid) || pid.ValueKind!=JsonValueKind.Number
            || !pid.TryGetInt32(out var expectedPid) || expectedPid<=0
            || !root.TryGetProperty("port",out var number) || number.ValueKind != JsonValueKind.Number
            || !number.TryGetInt32(out var port) || port is < 1 or > 65535 || token is not {Length:32} || !token.All(Uri.IsHexDigit))
            throw new InvalidDataException("本机控制文件缺少有效地址、端口或令牌。");
        var client = new TcpClient(AddressFamily.InterNetwork);
        try
        {
            await client.ConnectAsync(IPAddress.Loopback, port, ct);
            var channel = new ControlConnection(client,token);
            const string id = "winui-subscribe";
            await channel.writer.WriteLineAsync(JsonSerializer.Serialize(new { id, token, op="subscribe" }).AsMemory(), ct);
            using var ack = JsonDocument.Parse(await channel.reader.ReadLineAsync(ct) ?? throw new EndOfStreamException());
            var response = ack.RootElement;
            if (StringValue(response,"id") != id || StringValue(response,"op") != "subscribe" ||
                !response.TryGetProperty("ok",out var ok) || ok.ValueKind != JsonValueKind.True)
                throw new InvalidDataException("机器人未确认控制订阅。");
            var status=GetStatus(response);
            if(!status.TryGetProperty("processPid",out var reported) || reported.ValueKind!=JsonValueKind.Number ||
                !reported.TryGetInt32(out var actualPid) || actualPid!=expectedPid)
                throw new InvalidDataException("控制端点与机器人进程不匹配。");
            return (channel,status);
        }
        catch { client.Dispose(); throw; }
    }

    public async Task ReadEventsAsync(Action<JsonElement> onStatus, Action<JsonElement> onMessage, CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            // The maximum configured status interval is 60 seconds.
            var line = await reader.ReadLineAsync(ct).AsTask().WaitAsync(TimeSpan.FromSeconds(75), ct);
            if (line == null) break;
            using var doc = JsonDocument.Parse(line);
            var root = doc.RootElement;
            if (StringValue(root, "id") is {} id && pending.TryRemove(id, out var request))
                request.TrySetResult(root.Clone());
            else if (StringValue(root, "event") == "status") onStatus(GetStatus(root));
            else if (StringValue(root, "event") == "message") onMessage(root.Clone());
        }
    }

    public async Task SendAsync(string op, string text, CancellationToken cancellationToken)
    {
        await RequestAsync(op, text, cancellationToken);
    }

    public async Task<JsonElement> RequestAsync(string op, string text, CancellationToken cancellationToken)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        timeout.CancelAfter(TimeSpan.FromSeconds(12));
        var ct = timeout.Token;
        var id = Guid.NewGuid().ToString("N");
        await sendLock.WaitAsync(ct);
        try
        {
            var completion = new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
            pending[id] = completion;
            await writer.WriteLineAsync(JsonSerializer.Serialize(new { id, token, op, text }).AsMemory(),ct);
            var response = await completion.Task.WaitAsync(ct);
            if (!response.TryGetProperty("ok", out var ok) || ok.ValueKind != JsonValueKind.True)
                throw new InvalidOperationException(StringValue(response,"error") ?? "后端拒绝了这条消息。");
            return response;
        }
        catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
        { throw new TimeoutException(op=="reload_config"?"等待后台确认配置超时。":"等待发送确认超时，请检查聊天记录后再试。"); }
        finally { pending.TryRemove(id,out _); sendLock.Release(); }
    }

    public void Dispose()
    {
        client.Dispose();
        foreach (var item in pending)
            if (pending.TryRemove(item.Key, out var request)) request.TrySetException(new IOException("控制连接已断开。"));
    }
}
