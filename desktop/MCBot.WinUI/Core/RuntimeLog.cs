using System.Text;

namespace MCBot.Core;

internal static class RuntimeLog
{
    private static readonly UTF8Encoding Utf8 = new(false);
    private const long MaximumBytes = 4 * 1024 * 1024;

    public static void Write(string path, string level, string source, string detail)
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            var line = $"[{DateTimeOffset.Now:yyyy-MM-dd HH:mm:ss.fff zzz}] [{level.ToUpperInvariant()}] [{source}] {OneLine(detail, 4000)}\n";
            // The daemon uses the same sharing mode on Windows, so one writer
            // holds the handle across truncation and append.
            for (var attempt = 0; ; attempt++)
            {
                try
                {
                    using var file = new FileStream(path, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.Read);
                    var entry = Utf8.GetBytes(line);
                    if (file.Length + entry.Length > MaximumBytes)
                    {
                        var tail = new byte[(int)(MaximumBytes / 2)];
                        file.Seek(-tail.Length, SeekOrigin.End);
                        file.ReadExactly(tail);
                        var start = Array.IndexOf(tail, (byte)'\n') + 1;
                        file.Position = 0;
                        if (start > 0) file.Write(tail.AsSpan(start));
                        file.SetLength(file.Position);
                    }
                    file.Seek(0, SeekOrigin.End);
                    file.Write(entry);
                    break;
                }
                catch (IOException error) when ((error.HResult & 0xffff) == 32 && attempt < 3)
                { Thread.Sleep(8); }
            }
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ArgumentException) { }
    }

    private static string OneLine(string value, int maximumLength)
    {
        var sanitized = string.Concat(value.Select(c => char.IsControl(c) ? ' ' : c));
        var text = string.Join(' ', sanitized.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
        if (text.Length <= maximumLength) return text;
        if (char.IsHighSurrogate(text[maximumLength - 1])) maximumLength--;
        return text[..maximumLength] + "…";
    }
}
