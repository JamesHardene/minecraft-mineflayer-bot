using System.Diagnostics;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;

namespace MCBot.Core;

/// <summary>Only the explicitly deployed desktop CLI is a backend. Never search the working directory.</summary>
public sealed class BackendService : IAsyncDisposable
{
    public const string Protocol = "mcbot-desktop-v1";
    public static string DefaultDirectory => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "MCBot");
    public string ExecutablePath { get; }
    public string ConfigFilePath { get; }
    public string DataDirectory { get; }
    public bool PasswordConfigured { get; private set; }
    public bool AiApiKeyConfigured { get; private set; }
    public string? ReloadWarning { get; private set; }
    public bool ReloadConfirmed { get; private set; }
    public static bool RequiresRestart(string key) => key is
        "MC_HOST" or "MC_PORT" or "MC_VERSION" or "MC_USERNAME" or "MC_AUTH"
        or "MC_LOGIN_PASSWORD" or "MC_LOGIN_COMMAND" or "MC_LOGIN_DELAY_SECONDS";
    public bool Ready { get; private set; }
    public string? StartupError { get; private set; }
    private string? connectionError;
    public event Action? ConnectionChanged;
    public string? ConnectionError
    {
        get=>connectionError;
        private set
        {
            if(connectionError==value)return;
            connectionError=value;
            ConnectionChanged?.Invoke();
        }
    }
    public event Action<JsonElement>? StatusReceived;
    public event Action<JsonElement>? MessageReceived;
    public event Action? Disconnected;
    private readonly SemaphoreSlim commands = new(1, 1);
    private readonly SemaphoreSlim connecting = new(1, 1);
    private readonly CancellationTokenSource lifetime = new();
    private ControlConnection? connection;
    private Task? monitor;
    private bool stopping;
    private bool disposed;
    private string ControlPath => Path.Combine(DataDirectory, "control.json");

    public BackendService(string? executable = null, string? configFile = null, string? dataDirectory = null)
    {
        var configured = executable ?? Environment.GetEnvironmentVariable("MCBOT_EXECUTABLE");
        ExecutablePath = Path.GetFullPath(string.IsNullOrWhiteSpace(configured)
            ? Path.Combine(AppContext.BaseDirectory, "backend", "mcbot-core.exe") : configured);
        var config = configFile ?? Environment.GetEnvironmentVariable("MCBOT_CONFIG_FILE");
        ConfigFilePath = Path.GetFullPath(string.IsNullOrWhiteSpace(config)
            ? Path.Combine(DefaultDirectory, "minecraft-bot.env") : config);
        DataDirectory = Path.GetFullPath(dataDirectory ?? Path.Combine(Path.GetDirectoryName(ConfigFilePath)!, "data"));
    }

    internal static void ValidateExecutable(string path)
    {
        if (!string.Equals(Path.GetFileName(path), "mcbot-core.exe", StringComparison.OrdinalIgnoreCase)
            || string.Equals(path, Environment.ProcessPath, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("后端必须是独立的 mcbot-core.exe，不能使用界面程序。");
        if (!File.Exists(path)) throw new FileNotFoundException($"缺少 Rust 后端文件：{path}");
        // Reject renamed UI copies, hard links, and pre-integration executables before creating a process.
        if (!ContainsProtocol(path))
            throw new InvalidOperationException("后端文件与当前桌面版不匹配，请重新构建 Rust 后端。");
    }

    private static bool ContainsProtocol(string path)
    {
        using var file=File.OpenRead(path);
        ReadOnlySpan<byte> marker="mcbot-desktop-v1"u8;
        Span<byte> buffer=stackalloc byte[16384];
        var kept=0;
        while(file.Read(buffer[kept..]) is >0 and var count)
        {
            var block=buffer[..(kept+count)];
            if(block.IndexOf(marker)>=0)return true;
            kept=Math.Min(marker.Length-1,block.Length);
            block[^kept..].CopyTo(buffer);
        }
        return false;
    }

    private Task<string> RunAsync(string command, object? input, CancellationToken cancellationToken, int? testTimeout=null)
    {
        // Process creation and file validation can block (including on Windows virus scans).
        return Task.Run(async () =>
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken, lifetime.Token);
            var ct = timeout.Token;
            // Network diagnostics only read an atomically saved configuration.
            // They must not hold the write/start/stop queue during the request.
            if(testTimeout==null)await commands.WaitAsync(ct);
            timeout.CancelAfter(TimeSpan.FromSeconds(testTimeout??(command is "start" or "stop" ? 20 : 12)));
            try
            {
                ValidateExecutable(ExecutablePath);
                var start = new ProcessStartInfo(ExecutablePath)
                {
                    WorkingDirectory = Path.GetDirectoryName(ExecutablePath)!,
                    UseShellExecute = false, CreateNoWindow = true,
                    RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
                    StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = Encoding.UTF8,
                    StandardErrorEncoding = Encoding.UTF8
                };
                start.ArgumentList.Add(command);
                start.Environment["MCBOT_CONFIG_FILE"] = ConfigFilePath;
                start.Environment["MCBOT_DATA_DIR"] = DataDirectory;
                start.Environment["MCBOT_CONTROL_SOCKET"] = ControlPath;
                start.Environment["MCBOT_STATUS_FILE"] = Path.Combine(DataDirectory, "status.json");
                start.Environment["MCBOT_DESKTOP_LOG"] = "1";
                ct.ThrowIfCancellationRequested();
                using var process = Process.Start(start) ?? throw new InvalidOperationException("无法启动 Rust 后端。");
                using var registration = ct.Register(() =>
                {
                    // Only terminate our short-lived CLI, never its independent daemon or a PID read from disk.
                    try { if (!process.HasExited) process.Kill(); }
                    catch (Exception e) when (e is InvalidOperationException or System.ComponentModel.Win32Exception) { }
                });
                // Successful start has no payload. Its child is long lived,
                // so never wait for EOF on an inherited pipe on this path.
                if(command=="start")
                {
                    process.StandardInput.Close();
                    await process.WaitForExitAsync(ct);
                    if(process.ExitCode==0)return "";
                    var failure=(await process.StandardError.ReadToEndAsync(ct)).Trim();
                    throw new InvalidOperationException(failure.Length==0?$"启动失败，退出码 {process.ExitCode}。":failure);
                }
                var output = process.StandardOutput.ReadToEndAsync(ct);
                var error = process.StandardError.ReadToEndAsync(ct);
                if (input != null) await process.StandardInput.WriteLineAsync(JsonSerializer.Serialize(input).AsMemory(), ct);
                process.StandardInput.Close();
                await process.WaitForExitAsync(ct);
                var body = (await output).Trim();
                var reason = (await error).Trim();
                if (process.ExitCode != 0 && (command != "config-admin" || body.Length == 0))
                    throw new InvalidOperationException(reason.Length == 0 ? $"后端 {command} 失败，退出码 {process.ExitCode}。" : reason);
                return body;
            }
            catch (OperationCanceledException) when (!lifetime.IsCancellationRequested && !cancellationToken.IsCancellationRequested)
            { throw new TimeoutException(testTimeout!=null?"测试超时，请检查网络和请求超时设置。":$"后端 {command} 操作超时。"); }
            finally { if(testTimeout==null)commands.Release(); }
        }, cancellationToken);
    }

    private async Task<JsonElement> AdminAsync(object input, CancellationToken ct, int? testTimeout=null)
    {
        var json = await RunAsync("config-admin", input, ct, testTimeout);
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        if (!root.TryGetProperty("ok", out var ok) || ok.ValueKind != JsonValueKind.True)
            throw new InvalidOperationException(root.TryGetProperty("error", out var reason) ? reason.GetString() : "后端配置请求失败。");
        return root.Clone();
    }

    public async Task<string> TestAiAsync(SettingsStore settings, CancellationToken ct=default)
    {
        if(!Ready)throw new InvalidOperationException("后端尚未就绪。");
        if(string.IsNullOrWhiteSpace(settings.Get("MC_AI_API_URL")))throw new InvalidOperationException("请先填写 API 地址。");
        var seconds=int.Parse(settings.Get("MC_AI_TIMEOUT_SECONDS"));
        var response=await AdminAsync(new { action="ai_test",stream=settings.AiStream },ct,seconds+10);
        var result=response.GetProperty("result");
        var reply=result.GetProperty("reply").GetString()?.Trim();
        if(string.IsNullOrEmpty(reply))throw new InvalidDataException("AI 服务返回了空内容。");
        var protocol=result.GetProperty("protocol").GetString();
        var first=result.GetProperty("streamed").GetBoolean()?$"首字 {result.GetProperty("ttftMs").GetInt64()} ms · ":"非流式 · ";
        return $"{protocol} · {first}总耗时 {result.GetProperty("totalMs").GetInt64()} ms\n{reply}";
    }

    public async Task<string> TestWikiAsync(SettingsStore settings,string keyword,CancellationToken ct=default)
    {
        if(!Ready)throw new InvalidOperationException("后端尚未就绪。");
        var seconds=int.Parse(settings.Get("MC_AI_WIKI_TIMEOUT_SECONDS"));
        var response=await AdminAsync(new {action="wiki_test",prompt=keyword.Trim()},ct,seconds+5);
        var result=response.GetProperty("result");
        return $"{result.GetProperty("title").GetString()} · {result.GetProperty("totalMs").GetInt64()} ms\n{result.GetProperty("preview").GetString()}".TrimEnd();
    }

    private async Task<JsonElement> ConfigAsync(object input, CancellationToken ct)
    {
        var root=await AdminAsync(input,ct);
        if (!root.TryGetProperty("values", out var values) || values.ValueKind != JsonValueKind.Object)
            throw new InvalidDataException("后端没有返回配置数据。");
        PasswordConfigured = root.TryGetProperty("passwordConfigured", out var p) && p.ValueKind == JsonValueKind.True;
        AiApiKeyConfigured = root.TryGetProperty("aiApiKeyConfigured", out var k) && k.ValueKind == JsonValueKind.True;
        return values.Clone();
    }

    public async Task<IReadOnlyDictionary<string, string>> GetConfigurationAsync(CancellationToken cancellationToken = default)
    {
        try
        {
            if (await RunAsync("--desktop-protocol", null, cancellationToken) != Protocol)
                throw new InvalidDataException("桌面版与 Rust 后端协议不匹配。");
            var values = await ConfigAsync(new { action = "get" }, cancellationToken);
            var result = values.EnumerateObject().ToDictionary(x => x.Name, x => x.Value.GetString() ?? "");
            Ready = true;
            StartupError = null;
            return result;
        }
        catch (Exception ex) { Ready = false; StartupError = ex.Message; throw; }
    }

    public async Task<string?> SaveConfigurationAsync(IReadOnlyDictionary<string,string> values, string? loginPassword = null, string? apiKey = null)
    {
        if (!Ready) return StartupError ?? "后端尚未就绪。";
        var request = new Dictionary<string,object> { ["action"]="update", ["values"]=values };
        if (loginPassword != null)
        {
            request["passwordAction"] = loginPassword.Length == 0 ? "clear" : "set";
            if (loginPassword.Length > 0) request["password"] = loginPassword;
        }
        if (apiKey != null)
        {
            request["aiApiKeyAction"] = apiKey.Length == 0 ? "clear" : "set";
            if (apiKey.Length > 0) request["aiApiKey"] = apiKey;
        }
        try { await ConfigAsync(request, CancellationToken.None); }
        catch (Exception ex) { return ex.Message; }

        // Persistence succeeded. A missing acknowledgement must not roll back the editor.
        ReloadWarning = null;
        ReloadConfirmed = false;
        if (apiKey == null && values.Keys.All(RequiresRestart)) return null;
        try
        {
            if (connection == null && File.Exists(ControlPath))
                await TryConnectAsync(lifetime.Token);
            if (connection is {} channel)
            {
                var ack = await channel.RequestAsync("reload_config", "", lifetime.Token);
                if (!ack.TryGetProperty("op",out var op) || op.GetString() != "reload_config")
                    throw new InvalidDataException("后台未确认配置更新。");
                ReloadConfirmed = true;
            }
            else if (File.Exists(ControlPath)) ReloadWarning = ConnectionError ?? "无法连接后台。";
        }
        catch (Exception ex) { ReloadWarning = ex.Message; }
        if (ReloadWarning != null)
            RuntimeLog.Write(Path.Combine(DataDirectory,"runtime.log"),"error","应用运行中配置",ReloadWarning);
        return null;
    }

    public async Task StartAsync(CancellationToken cancellationToken = default)
    {
        if (!Ready) throw new InvalidOperationException(StartupError ?? "后端尚未就绪。");
        var started = DateTimeOffset.FromUnixTimeMilliseconds(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds());
        await RunAsync("start", null, cancellationToken);
        await ConnectIfRunningAsync(cancellationToken);
        if (connection == null && await ReadStoppedKickAsync() is {} kick &&
            kick.TryGetProperty("startedAt",out var stamp) && stamp.ValueKind==JsonValueKind.String &&
            stamp.TryGetDateTimeOffset(out var time) && time>=started && connection==null)
        {
            ConnectionError=null;
            StatusReceived?.Invoke(kick);
            return;
        }
        if (connection == null) throw new InvalidOperationException(ConnectionError ?? "后台尚未就绪，正在重试连接。");
    }

    // The daemon can exit before the first subscription or before the last event is sent.
    internal async Task<JsonElement?> ReadStoppedKickAsync()
    {
        try
        {
            var path=Path.Combine(DataDirectory,"status.json");
            if(!File.Exists(path) || new FileInfo(path).Length>1024*1024)return null;
            await using var stream=new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete,4096,true);
            using var doc=await JsonDocument.ParseAsync(stream);
            var root=doc.RootElement;
            return ConnectionDiagnostics.StoppedAfterKick(root)?root.Clone():null;
        }
        catch(Exception ex) when(ex is IOException or JsonException or UnauthorizedAccessException){return null;}
    }

    public async Task StopAsync(CancellationToken cancellationToken = default)
    {
        stopping = true;
        try
        {
            await RunAsync("stop", null, cancellationToken);
            Disconnect();
            ConnectionError = null;
        }
        finally { stopping = false; }
    }

    public async Task ConnectIfRunningAsync(CancellationToken cancellationToken = default)
    {
        if (disposed) return;
        await TryConnectAsync(cancellationToken);
        if (!disposed) monitor ??= MonitorAsync(lifetime.Token);
    }

    private async Task MonitorAsync(CancellationToken ct)
    {
        try
        {
            using var timer = new PeriodicTimer(TimeSpan.FromSeconds(2));
            while (await timer.WaitForNextTickAsync(ct))
                if (connection == null && !stopping) await TryConnectAsync(ct);
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { }
    }

    private async Task TryConnectAsync(CancellationToken ct)
    {
        await connecting.WaitAsync(ct);
        try
        {
            if (disposed || stopping || connection != null) return;
            if (!File.Exists(ControlPath)) { ConnectionError = null; return; }
            if (new FileInfo(ControlPath).Length > 16384) throw new InvalidDataException("控制文件过大。");
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct, lifetime.Token);
            timeout.CancelAfter(TimeSpan.FromSeconds(2));
            var (channel, status) = await ControlConnection.OpenAsync(ControlPath, timeout.Token);
            if (stopping || disposed) { channel.Dispose(); return; }
            connection = channel;
            ConnectionError = null;
            StatusReceived?.Invoke(status);
            _ = ListenAsync(channel,status.GetProperty("processPid").GetInt32());
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException
            or JsonException or InvalidOperationException or SocketException or OperationCanceledException or FormatException)
        {
            var detail = ex is OperationCanceledException ? "控制连接超时，正在重试。" : $"无法连接机器人，正在重试。{ex.GetType().Name}：{ex.Message}";
            if(ConnectionError!=detail)RuntimeLog.Write(Path.Combine(DataDirectory,"runtime.log"),"error","后台连接",detail);
            ConnectionError = detail;
        }
        finally { connecting.Release(); }
    }

    private async Task ListenAsync(ControlConnection channel,int pid)
    {
        try
        {
            await channel.ReadEventsAsync(status => StatusReceived?.Invoke(status),
                message => MessageReceived?.Invoke(message), lifetime.Token);
        }
        catch (Exception ex) when (ex is IOException or JsonException or InvalidOperationException or
            OperationCanceledException or SocketException or InvalidDataException or TimeoutException)
        {
            if(!stopping&&!disposed)RuntimeLog.Write(Path.Combine(DataDirectory,"runtime.log"),"error","后台事件连接",ex.GetType().Name+"："+ex.Message);
        }
        finally
        {
            var final = !stopping && !disposed && connection==channel ? await ReadStoppedKickAsync() : null;
            if (connection == channel)
            {
                if(!stopping && !disposed && final is {} kick && kick.TryGetProperty("processPid",out var process) &&
                    process.ValueKind==JsonValueKind.Number && process.TryGetInt32(out var stoppedPid) && stoppedPid==pid)
                {
                    channel.Dispose();
                    connection=null;
                    ConnectionError=null;
                    StatusReceived?.Invoke(kick);
                }
                else
                {
                    ConnectionError = stopping || disposed ? null : "控制连接已断开，正在重试。";
                    Disconnect();
                }
            }
        }
    }

    public Task SendAsync(string op, string text, CancellationToken cancellationToken = default) =>
        (connection ?? throw new InvalidOperationException("机器人未连接。")).SendAsync(op, text, cancellationToken);

    private void Disconnect()
    {
        var current = connection;
        connection = null;
        if (current == null) return;
        current.Dispose();
        Disconnected?.Invoke();
    }

    public async ValueTask DisposeAsync()
    {
        if (disposed) return;
        disposed = true;
        lifetime.Cancel();
        Disconnect();
        if (monitor != null) await monitor;
    }
}
