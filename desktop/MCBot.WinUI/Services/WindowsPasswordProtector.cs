using System.Runtime.InteropServices;
using System.Security.Cryptography;
using MCBot.Core;
using Windows.Security.Cryptography;
using Windows.Security.Cryptography.DataProtection;

namespace MCBot.Services;

internal sealed class WindowsPasswordProtector : ISecretProtector
{
    public async Task<string> ProtectAsync(string value)
    {
        try
        {
            var provider=new DataProtectionProvider("LOCAL=user");
            var data=CryptographicBuffer.ConvertStringToBinary(value,BinaryStringEncoding.Utf8);
            return CryptographicBuffer.EncodeToBase64String(await provider.ProtectAsync(data));
        }
        catch(Exception e) when(e is COMException or ArgumentException)
        {throw new CryptographicException("Windows 用户数据保护失败。",e);}
    }
    public async Task<string> UnprotectAsync(string value)
    {
        try
        {
            var data=CryptographicBuffer.DecodeFromBase64String(value);
            var result=await new DataProtectionProvider().UnprotectAsync(data);
            return CryptographicBuffer.ConvertBinaryToString(BinaryStringEncoding.Utf8,result);
        }
        catch(Exception e) when(e is COMException or ArgumentException)
        {throw new CryptographicException("Windows 用户数据保护读取失败。",e);}
    }
}
