using System.Globalization;
using System.Text;
using System.Text.Json;

namespace MCBot.Core;

public sealed record MinecraftChatStyle(string? Color = null, bool Bold = false, bool Italic = false,
    bool Underlined = false, bool Strikethrough = false);

// These are untrusted event descriptors. Parsing never opens a URL, starts a
// process, executes a command, or reads a file.
public sealed record MinecraftChatClickEvent(string Action, string Value);

public sealed record MinecraftChatSpan(string Text, MinecraftChatStyle Style,
    MinecraftChatClickEvent? ClickEvent = null, string? HoverText = null,
    MinecraftChatDocument? HoverDocument = null);

public sealed record MinecraftChatDocument(IReadOnlyList<MinecraftChatSpan> Spans, bool IsTruncated = false)
{
    public string PlainText => string.Concat(Spans.Select(span => span.Text));
}

public sealed record MinecraftChatParseOptions
{
    public int MaxJsonLength { get; init; } = 262144;
    public int MaxDepth { get; init; } = 32;
    public int MaxNodes { get; init; } = 4096;
    // The shared output budget includes text generated for show_text tooltips.
    public int MaxTextLength { get; init; } = 65536;
    public int MaxSpans { get; init; } = 2048;
    public int MaxHoverTextLength { get; init; } = 4096;
    public int MaxEventLength { get; init; } = 4096;
    // Optional overrides take precedence over the bundled Java language table.
    public IReadOnlyDictionary<string, string>? Translations { get; init; }
}

public static class MinecraftChatParser
{
    private static readonly HashSet<string> NamedColors = new(StringComparer.Ordinal)
    {
        "black", "dark_blue", "dark_green", "dark_aqua", "dark_red", "dark_purple", "gold", "gray",
        "dark_gray", "blue", "green", "aqua", "red", "light_purple", "yellow", "white"
    };

    public static MinecraftChatDocument Parse(string json, MinecraftChatParseOptions? options = null)
    {
        if (!TryParse(json, out var document, options))
            throw new FormatException("The input is not a supported, bounded Minecraft chat JSON document.");
        return document;
    }

    public static bool TryParse(string? json, out MinecraftChatDocument document,
        MinecraftChatParseOptions? options = null)
    {
        document = new(Array.Empty<MinecraftChatSpan>());
        var limits = new Limits(options ?? new());
        if (string.IsNullOrWhiteSpace(json) || json.Length > limits.JsonLength) return false;
        try
        {
            // A separate hard JSON nesting ceiling prevents the DOM parser from
            // accepting unlimited nesting before component limits are applied.
            using var source = JsonDocument.Parse(json, new JsonDocumentOptions { MaxDepth = 128 });
            if (source.RootElement.ValueKind is not (JsonValueKind.Object or JsonValueKind.Array or
                JsonValueKind.String or JsonValueKind.Number or JsonValueKind.True or JsonValueKind.False)) return false;
            var reader = new Reader(limits, options?.Translations);
            var output = new Sink(reader, limits.TextLength);
            reader.Read(source.RootElement, new(new()), 0, output, allowEvents: true);
            document = new(output.Spans.AsReadOnly(), reader.Truncated);
            return true;
        }
        catch (JsonException) { return false; }
    }

    private sealed record Limits
    {
        public int JsonLength { get; }
        public int Depth { get; }
        public int Nodes { get; }
        public int TextLength { get; }
        public int Spans { get; }
        public int HoverLength { get; }
        public int EventLength { get; }
        public Limits(MinecraftChatParseOptions value)
        {
            // Public options can reduce limits. Upper ceilings preserve bounded
            // behavior even when a caller supplies excessive values.
            JsonLength = Math.Clamp(value.MaxJsonLength, 1, 1048576);
            Depth = Math.Clamp(value.MaxDepth, 1, 64);
            Nodes = Math.Clamp(value.MaxNodes, 1, 16384);
            TextLength = Math.Clamp(value.MaxTextLength, 1, 262144);
            Spans = Math.Clamp(value.MaxSpans, 1, 4096);
            HoverLength = Math.Clamp(value.MaxHoverTextLength, 0, 8192);
            EventLength = Math.Clamp(value.MaxEventLength, 0, 8192);
        }
    }

    private sealed record Context(MinecraftChatStyle Style, MinecraftChatClickEvent? ClickEvent = null,
        string? HoverText = null, MinecraftChatDocument? HoverDocument = null);

    private sealed class Sink(Reader owner, int maximumLength)
    {
        private int length;
        private bool stopped;
        public List<MinecraftChatSpan> Spans { get; } = [];
        public bool Truncated => stopped || length >= maximumLength || owner.Truncated;
        public bool Full => stopped || length >= maximumLength || Spans.Count >= owner.Limits.Spans || owner.TextRemaining == 0;

        public void Append(string text, Context context)
        {
            if (text.Length == 0) return;
            if (stopped) { owner.Truncated = true; return; }
            if (Spans.Count >= owner.Limits.Spans) { owner.Truncated = true; return; }
            var count = Math.Min(text.Length, Math.Min(maximumLength - length, owner.TextRemaining));
            // Do not split UTF-16 surrogate pairs at a truncation boundary.
            if (count > 0 && count < text.Length && char.IsHighSurrogate(text[count - 1]) && char.IsLowSurrogate(text[count])) count--;
            if (count != text.Length) { owner.Truncated = true; stopped = true; }
            if (count == 0) return;
            var value = count == text.Length ? text : text[..count];
            Spans.Add(new(value, context.Style, context.ClickEvent, context.HoverText, context.HoverDocument));
            length += count;
            owner.TextRemaining -= count;
        }
    }

    private static readonly Lazy<Dictionary<string,string>> Chinese = new(() =>
    {
        using var stream=typeof(MinecraftChatParser).Assembly.GetManifestResourceStream("MCBot.zh_cn.json");
        return JsonSerializer.Deserialize<Dictionary<string,string>>(stream!)!;
    });

    private sealed class Reader(Limits limits, IReadOnlyDictionary<string, string>? translations)
    {
        public Limits Limits { get; } = limits;
        public int TextRemaining { get; set; } = limits.TextLength;
        public bool Truncated { get; set; }
        private int nodes;

        private bool Visit(int depth)
        {
            if (depth > Limits.Depth || nodes >= Limits.Nodes) { Truncated = true; return false; }
            nodes++;
            return true;
        }

        public Context Read(JsonElement element, Context inherited, int depth, Sink output, bool allowEvents)
        {
            if (!Visit(depth)) return inherited;
            switch (element.ValueKind)
            {
                case JsonValueKind.String:
                    output.Append(element.GetString() ?? "", inherited);
                    break;
                case JsonValueKind.Number:
                case JsonValueKind.True:
                case JsonValueKind.False:
                    output.Append(element.GetRawText(), inherited);
                    break;
                case JsonValueKind.Array:
                    var parent = inherited;
                    var first = true;
                    foreach (var child in element.EnumerateArray())
                    {
                        if (output.Full) { Truncated = true; break; }
                        var effective = Read(child, parent, depth + 1, output, allowEvents);
                        if (first) { parent = effective; first = false; }
                    }
                    return parent;
                case JsonValueKind.Object:
                    var context = inherited with { Style = ReadStyle(element, inherited.Style) };
                    if (allowEvents) context = ReadEvents(element, context, depth);
                    // Mixed NBT lists can wrap a primitive string in an unnamed tag.
                    if ((String(element, "text") ?? String(element, "")) is { } text)
                        output.Append(text, context);
                    else if (String(element, "translate") is { } key)
                        ReadTranslation(element, key, context, depth, output, allowEvents);
                    if (element.TryGetProperty("extra", out var extra) && extra.ValueKind == JsonValueKind.Array && Visit(depth + 1))
                    {
                        // extra entries are siblings. Each inherits the object,
                        // while a component array inherits its own first entry.
                        foreach (var child in extra.EnumerateArray())
                        {
                            if (output.Full) { Truncated = true; break; }
                            Read(child, context, depth + 2, output, allowEvents);
                        }
                    }
                    return context;
            }
            return inherited;
        }

        private static MinecraftChatStyle ReadStyle(JsonElement element, MinecraftChatStyle parent)
        {
            var color = parent.Color;
            if (String(element, "color") is { } requested)
            {
                var normalized = requested.ToLowerInvariant();
                if (normalized == "reset") color = null;
                else if (NamedColors.Contains(normalized)) color = normalized;
                else if (requested.Length == 7 && requested[0] == '#' && requested.AsSpan(1).IndexOfAnyExcept("0123456789abcdefABCDEF") < 0)
                    color = requested.ToUpperInvariant();
            }
            return new(color, Boolean(element, "bold", parent.Bold), Boolean(element, "italic", parent.Italic),
                Boolean(element, "underlined", parent.Underlined), Boolean(element, "strikethrough", parent.Strikethrough));
        }

        private Context ReadEvents(JsonElement element, Context context, int depth)
        {
            if (Property(element, "clickEvent", "click_event", out var click))
            {
                if (click.ValueKind == JsonValueKind.Null) context = context with { ClickEvent = null };
                else if (click.ValueKind == JsonValueKind.Object && String(click, "action") is { } action)
                {
                    var value = String(click, "value") ?? String(click, "url") ?? String(click, "command") ?? String(click, "text");
                    if (value == null && click.TryGetProperty("page", out var page) && page.ValueKind == JsonValueKind.Number)
                        value = page.GetRawText();
                    if (value != null)
                    {
                        if (action.Length > 64 || value.Length > Limits.EventLength) Truncated = true;
                        else context = context with { ClickEvent = new(action, value) };
                    }
                }
            }
            if (Property(element, "hoverEvent", "hover_event", out var hover))
            {
                if (hover.ValueKind == JsonValueKind.Null) context = context with { HoverText = null, HoverDocument = null };
                else if (hover.ValueKind == JsonValueKind.Object && String(hover, "action") == "show_text" &&
                    (hover.TryGetProperty("contents", out var content) || hover.TryGetProperty("value", out content)))
                {
                    var sink = new Sink(this, Limits.HoverLength);
                    // Tooltips are plain text. Nested click/hover descriptors
                    // have no meaning here and are not recursively expanded.
                    Read(content, new(context.Style), depth + 1, sink, allowEvents: false);
                    var document = new MinecraftChatDocument(sink.Spans.AsReadOnly(), sink.Truncated);
                    context = context with
                    {
                        HoverText = document.PlainText,
                        HoverDocument = document
                    };
                }
            }
            return context;
        }

        private static string? DefaultTemplate(string key, int count) => key switch
        {
            // Match the desktop backend's plain-text formatting while keeping
            // each argument as a component with its own style and events.
            "chat.type.text" when count >= 2 => "<%s> %s",
            "chat.type.announcement" when count >= 2 => "[%s] %s",
            "chat.type.emote" when count >= 2 => "* %s %s",
            "commands.message.display.incoming" when count >= 2 => "%s whispers to you: %s",
            "commands.message.display.outgoing" when count >= 2 => "You whisper to %s: %s",
            "multiplayer.player.joined" when count > 0 => "%s joined the game",
            "multiplayer.player.left" when count > 0 => "%s left the game",
            // Plugins often put the format directly in translate, without fallback.
            _ when key.Contains("%s") || key.Contains("%%") ||
                (key.Contains("$s") && System.Text.RegularExpressions.Regex.IsMatch(key, @"%[1-9][0-9]*\$s")) => key,
            _ => null
        };

        private void ReadTranslation(JsonElement element, string key, Context context, int depth, Sink output, bool allowEvents)
        {
            var arguments = new List<JsonElement>();
            if (element.TryGetProperty("with", out var with) && with.ValueKind == JsonValueKind.Array && Visit(depth + 1))
            {
                foreach (var argument in with.EnumerateArray())
                {
                    if (arguments.Count >= Limits.Nodes) { Truncated = true; break; }
                    arguments.Add(argument);
                }
            }
            string? template = null;
            if (translations != null) translations.TryGetValue(key, out template);
            // Keep custom server formatting for ordinary player messages.
            if(key is "chat.type.text" or "chat.type.announcement" or "chat.type.emote")
                template ??= String(element,"fallback");
            template ??= Chinese.Value.GetValueOrDefault(key);
            template ??= String(element, "fallback") ?? DefaultTemplate(key, arguments.Count);
            if (template == null)
            {
                output.Append(key, context);
                if (arguments.Count > 0)
                {
                    output.Append(" [", context);
                    for (var index = 0; index < arguments.Count; index++)
                    {
                        if (output.Full) { Truncated = true; break; }
                        if (index > 0) output.Append(", ", context);
                        Read(arguments[index], context, depth + 2, output, allowEvents);
                    }
                    output.Append("]", context);
                }
                return;
            }
            // Trusted tables can still contain excessive templates. Never scan
            // or materialize more than the same bounded amount as JSON input.
            if (template.Length > Limits.JsonLength) { template = template[..Limits.JsonLength]; Truncated = true; }
            var literalStart = 0;
            var nextArgument = 0;
            for (var position = 0; position < template.Length; position++)
            {
                if (template[position] != '%') continue;
                if (output.Full) { Truncated = true; return; }
                output.Append(template[literalStart..position], context);
                var end = position + 1;
                if (end < template.Length && template[end] == '%')
                {
                    output.Append("%", context);
                    position = end;
                    literalStart = end + 1;
                    continue;
                }
                var digitStart = end;
                while (end < template.Length && template[end] is >= '0' and <= '9') end++;
                var explicitIndex = end > digitStart;
                var argumentIndex = -1;
                if (explicitIndex)
                {
                    if (end < template.Length && template[end] == '$' &&
                        int.TryParse(template.AsSpan(digitStart, end - digitStart), NumberStyles.None, CultureInfo.InvariantCulture, out var oneBased) && oneBased > 0)
                    {
                        argumentIndex = oneBased - 1;
                        end++;
                    }
                    else end = position + 1;
                }
                else argumentIndex = nextArgument;
                if (end < template.Length && template[end] == 's' && argumentIndex >= 0)
                {
                    if (!explicitIndex) nextArgument++;
                    if (argumentIndex < arguments.Count) Read(arguments[argumentIndex], context, depth + 2, output, allowEvents);
                    else output.Append(template[position..(end + 1)], context);
                    position = end;
                    literalStart = end + 1;
                }
                else
                {
                    // Unsupported/malformed placeholders remain literal.
                    output.Append("%", context);
                    literalStart = position + 1;
                }
            }
            output.Append(template[literalStart..], context);
        }

        private static string? String(JsonElement element, string name) =>
            element.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.String ? value.GetString() : null;

        private static bool Boolean(JsonElement element, string name, bool inherited) =>
            element.TryGetProperty(name, out var value) && value.ValueKind is JsonValueKind.True or JsonValueKind.False
                ? value.GetBoolean() : inherited;

        private static bool Property(JsonElement element, string first, string second, out JsonElement value) =>
            element.TryGetProperty(first, out value) || element.TryGetProperty(second, out value);
    }
}
