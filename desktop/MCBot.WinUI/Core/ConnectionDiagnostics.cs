using System.Text.Json;

namespace MCBot.Core;

internal sealed record ConnectionDiagnostics(string Reason,string Details)
{
    private static JsonElement Field(JsonElement? status,string name)=>
        status is {ValueKind:JsonValueKind.Object} root && root.TryGetProperty(name,out var value)?value:default;
    private static string? Text(JsonElement? status,string name)=>
        Field(status,name) is {ValueKind:JsonValueKind.String} value?value.GetString()?.Trim():null;
    private static DateTimeOffset? Time(JsonElement status,string name)=>
        DateTimeOffset.TryParse(Text(status,name),out var value)?value.ToLocalTime():null;

    public static bool StoppedAfterKick(JsonElement? status)=>
        Text(status,"status")=="stopped" && Field(status,"haltedOnKick").ValueKind==JsonValueKind.True;

    public static bool MatchesConfiguration(JsonElement status,SettingsStore settings)=>
        string.Equals(Text(status,"host"),settings.Get("MC_HOST"),StringComparison.OrdinalIgnoreCase) &&
        Field(status,"port") is {ValueKind:JsonValueKind.Number} number && number.TryGetUInt16(out var port) &&
        ushort.TryParse(settings.Get("MC_PORT"),out var configured) && port==configured &&
        Text(status,"botUsername")==settings.Get("MC_USERNAME");

    public static string KickReason(JsonElement status)=>Text(status,"kickedReason") switch
    {
        null or "" or "kicked by server" or "disconnected in configuration"=>"服务器未提供具体原因",
        var reason=>reason
    };

    public static ConnectionDiagnostics? From(JsonElement? snapshot,DateTimeOffset now)
    {
        if(snapshot is not {} status)return null;
        var state=Text(status,"status");
        var stopped=StoppedAfterKick(status);
        var disconnected=Time(status,"disconnectedAt");
        var connecting=state is "connecting" or "logged_in";
        if(!stopped && state is not ("kicked" or "reconnecting" or "offline" or "disconnected" or "error")
            && !(connecting && disconnected!=null))return null;

        var kicked=stopped||state=="kicked"||Text(status,"kickedReason")!=null;
        var error=Text(status,"lastError");
        var reason=kicked?$"踢出原因：{KickReason(status)}":"服务器已断开连接，未提供具体原因";
        if(!stopped && state!="kicked" && !string.IsNullOrWhiteSpace(error))
            reason=$"连接错误：{error}"+(kicked?$"\n上次踢出原因：{KickReason(status)}":"");

        var parts=new List<string>();
        if(disconnected is {} when)
            parts.Add("断开于 "+when.ToString(when.Date==now.LocalDateTime.Date?"HH:mm:ss":"MM-dd HH:mm:ss"));
        if(Field(status,"reconnectCount") is {ValueKind:JsonValueKind.Number} count&&count.TryGetUInt32(out var attempts))
            parts.Add($"已尝试重连 {attempts} 次");
        if(stopped)
        {
            parts.Add(Field(status,"autoReconnect").ValueKind==JsonValueKind.False?"自动重连已关闭":"已启用「被踢出后停止重连」");
            parts.Add("后台已停止，点击「打开」重新连接");
        }
        else if(state=="reconnecting"&&Time(status,"nextReconnectAt") is {} next)
        {
            var seconds=Math.Ceiling((next-now).TotalSeconds);
            parts.Add(seconds>0?$"下次重连 {next:HH:mm:ss}（{seconds:0} 秒后）":"即将重连");
        }
        else if(connecting)parts.Add("正在尝试重新连接");
        else if(Field(status,"haltedOnKick").ValueKind==JsonValueKind.True)parts.Add("正在停止后台");
        else if(Field(status,"autoReconnect").ValueKind==JsonValueKind.False)parts.Add("自动重连已关闭");
        return new(reason,string.Join("  ·  ",parts));
    }
}
