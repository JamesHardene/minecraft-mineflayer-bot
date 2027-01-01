using System.Net;
using System.Net.Http;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace MCBot.Core;

public record ReleaseVersion(int Major,int Minor,int Patch,string Prerelease) : IComparable<ReleaseVersion>
{
    public static ReleaseVersion? Parse(string value)
    {
        var m=Regex.Match(value,@"^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$");
        if(!m.Success||!int.TryParse(m.Groups[1].Value,out var a)||!int.TryParse(m.Groups[2].Value,out var b)||!int.TryParse(m.Groups[3].Value,out var c)) return null;
        var pre=m.Groups[4].Value;
        if(pre.Length>0 && pre.Split('.').Any(s=>s.Length==0||s.All(char.IsDigit)&&s.Length>1&&s[0]=='0')) return null;
        return new(a,b,c,pre);
    }
    public int CompareTo(ReleaseVersion? other)
    {
        if(other==null) return 1;
        foreach(var c in new[]{Major.CompareTo(other.Major),Minor.CompareTo(other.Minor),Patch.CompareTo(other.Patch)}) if(c!=0) return c;
        if(Prerelease==other.Prerelease) return 0;
        if(Prerelease=="") return 1;
        if(other.Prerelease=="") return -1;
        var x=Prerelease.Split('.'); var y=other.Prerelease.Split('.');
        for(var i=0;i<Math.Min(x.Length,y.Length);i++)
        {
            var nx=x[i].All(char.IsDigit); var ny=y[i].All(char.IsDigit);
            int c;
            if(nx&&ny) c=x[i].Length==y[i].Length?string.CompareOrdinal(x[i],y[i]):x[i].Length.CompareTo(y[i].Length);
            else if(nx!=ny) c=nx?-1:1;
            else c=string.CompareOrdinal(x[i],y[i]);
            if(c!=0) return c;
        }
        return x.Length.CompareTo(y.Length);
    }
}

public record UpdateResult(string Code,string Message,string? Version=null);
public sealed class UpdateService
{
    public const string CurrentVersion="2.0.12";
    public const string Repository="https://github.com/JamesHardene/minecraft-mineflayer-bot";
    public const string LatestEndpoint="https://api.github.com/repos/JamesHardene/minecraft-mineflayer-bot/releases/latest";
    public const string LatestPage=Repository+"/releases/latest";
    private readonly HttpClient client;
    private readonly TimeProvider clock;
    private readonly SemaphoreSlim gate=new(1,1);
    private UpdateResult? cached;
    private long lastSuccess;
    public UpdateService(HttpClient? httpClient=null,TimeProvider? clock=null)
    {
        this.clock=clock??TimeProvider.System;
        client=httpClient??new HttpClient(new HttpClientHandler{AllowAutoRedirect=false}){Timeout=TimeSpan.FromSeconds(8)};
        client.DefaultRequestHeaders.UserAgent.ParseAdd("MCBot-WinUI/"+CurrentVersion);
    }
    private static UpdateResult? CompareTag(string raw)
    {
        if(raw.Length>128 || raw.Contains('\n') || ReleaseVersion.Parse(raw) is not {} latest) return null;
        return latest.CompareTo(ReleaseVersion.Parse(CurrentVersion)!)>0
            ? new("available",$"发现新版本 {raw}。可在发布页面查看详情。",raw)
            : new("current",$"当前版本 {CurrentVersion} 已是最新正式版本。",raw);
    }
    private async Task<UpdateResult?> FromPageAsync(CancellationToken token)
    {
        using var timeout=CancellationTokenSource.CreateLinkedTokenSource(token);
        timeout.CancelAfter(TimeSpan.FromSeconds(4));
        try
        {
            using var response=await client.GetAsync(LatestPage,HttpCompletionOption.ResponseHeadersRead,timeout.Token);
            if((int)response.StatusCode is not (301 or 302 or 303 or 307 or 308)
                || response.Headers.Location is not {} location
                || !Uri.TryCreate(new Uri(LatestPage),location,out var target)) return null;
            const string prefix=Repository+"/releases/tag/";
            var url=target.GetLeftPart(UriPartial.Path);
            if(!url.StartsWith(prefix,StringComparison.OrdinalIgnoreCase)) return null;
            return CompareTag(Uri.UnescapeDataString(url[prefix.Length..]));
        }
        catch(OperationCanceledException) when(!token.IsCancellationRequested){return null;}
        catch(HttpRequestException){return null;}
    }
    public async Task<UpdateResult> CheckAsync(CancellationToken cancellationToken=default)
    {
        try
        {
            await gate.WaitAsync(cancellationToken);
            try
            {
                if(cached!=null && clock.GetElapsedTime(lastSuccess)<TimeSpan.FromMinutes(5))
                    return cached with {Message=cached.Message+"（5 分钟内的缓存）"};
                var result=await FromPageAsync(cancellationToken) ?? await FromApiAsync(cancellationToken);
                if(result.Version!=null)
                {
                    cached=result;
                    lastSuccess=clock.GetTimestamp();
                }
                return result;
            }
            finally {gate.Release();}
        }
        catch(OperationCanceledException) { return new("timeout","检查更新超时或已取消，请确认网络后重试。"); }
        catch(Exception e) when(e is HttpRequestException or JsonException or InvalidOperationException)
        { return new("network-error","无法连接 GitHub 或读取发布信息，请检查网络后重试。"); }
    }
    private async Task<UpdateResult> FromApiAsync(CancellationToken cancellationToken)
    {
            using var request=new HttpRequestMessage(HttpMethod.Get,LatestEndpoint);
            request.Headers.Accept.ParseAdd("application/vnd.github+json");
            using var response=await client.SendAsync(request,cancellationToken);
            if(response.StatusCode==HttpStatusCode.NotFound) return new("no-release","仓库暂未提供可查询的正式发布，请前往发布页面查看。");
            if(response.StatusCode==HttpStatusCode.TooManyRequests || response.StatusCode==HttpStatusCode.Forbidden &&
                (response.Headers.RetryAfter!=null || response.Headers.TryGetValues("X-RateLimit-Remaining",out var remaining) && remaining.Contains("0")))
                return new("rate-limited","GitHub 请求次数已达上限，请稍后重试或到仓库查看发布记录。");
            if(response.StatusCode==HttpStatusCode.Forbidden) return new("forbidden","GitHub 拒绝访问（HTTP 403），请检查网络或到仓库查看发布记录。");
            if(!response.IsSuccessStatusCode) return new("http-error",$"检查失败（HTTP {(int)response.StatusCode}），请稍后重试。");
            using var data=JsonDocument.Parse(await response.Content.ReadAsStringAsync(cancellationToken));
            if(!data.RootElement.TryGetProperty("tag_name",out var tag)||tag.ValueKind!=JsonValueKind.String) return new("unknown","发布版本格式未知，请前往发布页面核对。");
            var raw=tag.GetString()??"";
            return CompareTag(raw) ?? new("unknown","发布版本格式未知，请前往发布页面核对。");
    }
}
