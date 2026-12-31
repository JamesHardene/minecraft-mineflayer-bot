using System.Text.Json;
using MCBot.Core;

internal static class MinecraftChatComponentTests
{
    public static void Run(Action<string, bool> check)
    {
        void Check(string name, bool value) => check("Minecraft component " + name, value);
        MinecraftChatDocument Parse(string json, MinecraftChatParseOptions? options = null) => MinecraftChatParser.Parse(json, options);

        Check("string root", Parse("\"你好，Minecraft\"").PlainText == "你好，Minecraft");
        var progress=Parse("""{"translate":"chat.type.advancement.task","with":[{"text":"Alex","click_event":{"action":"suggest_command","command":"/msg Alex "}},{"translate":"chat.square_brackets","color":"green","with":[{"translate":"advancements.story.mine_stone.title"}],"hover_event":{"action":"show_text","value":{"translate":"advancements.story.mine_stone.description"}}}]}""");
        Check("official advancement",progress.PlainText=="Alex取得了进度[石器时代]");
        Check("localized hover and player click",progress.Spans.Any(s=>s.Text=="石器时代"&&s.Style.Color=="green"&&s.HoverText=="用你的新镐挖掘石头")&&progress.Spans.Any(s=>s.Text=="Alex"&&s.ClickEvent?.Value=="/msg Alex "));
        Check("official upgrade",Parse("""{"translate":"advancements.story.upgrade_tools.title"}""").PlainText=="获得升级");
        Check("fall death",Parse("""{"translate":"death.fell.accident.generic","with":["Alex"]}""").PlainText=="Alex从高处摔了下来");
        Check("mob death",Parse("""{"translate":"death.attack.mob","with":["Alex",{"translate":"entity.minecraft.zombie"}]}""").PlainText=="Alex被僵尸杀死了");
        Check("item death",Parse("""{"translate":"death.attack.player.item","with":["Alex","Steve",{"translate":"item.minecraft.diamond_sword"}]}""").PlainText=="Alex被Steve用钻石剑杀死了");
        Check("numeric root", Parse("123").PlainText == "123");
        Check("boolean root", Parse("true").PlainText == "true");
        Check("empty object", Parse("{}").PlainText == "");
        Check("empty array", Parse("[]").Spans.Count == 0);
        Check("invalid JSON rejected", !MinecraftChatParser.TryParse("{broken}", out var invalid) && invalid.Spans.Count == 0);
        Check("null input rejected", !MinecraftChatParser.TryParse(null, out _));
        Check("null root rejected", !MinecraftChatParser.TryParse("null", out _));
        Check("trailing JSON rejected", !MinecraftChatParser.TryParse("{}{}", out _));
        Check("comments rejected", !MinecraftChatParser.TryParse("/*comment*/{}", out _));
        Check("plain text is not mistaken for JSON", !MinecraftChatParser.TryParse("normal chat text", out _));

        var inheritance = Parse("""
            {"text":"parent","color":"aqua","bold":true,"italic":true,"underlined":true,"strikethrough":true,
             "extra":[{"text":"inherited"},{"text":"override","bold":false,"italic":false,"underlined":false,"strikethrough":false,"color":"#12abEF"},{"text":"sibling"}]}
            """);
        Check("extra order", inheritance.PlainText == "parentinheritedoverridesibling");
        Check("all requested styles inherit", inheritance.Spans[1].Style == new MinecraftChatStyle("aqua", true, true, true, true));
        Check("explicit false overrides styles", inheritance.Spans[2].Style == new MinecraftChatStyle("#12ABEF"));
        Check("extra siblings inherit object independently", inheritance.Spans[3].Style.Color == "aqua" && inheritance.Spans[3].Style.Bold);
        var array = Parse("""[{"text":"first","color":"red","bold":true},{"text":"second"},{"text":"third","bold":false}]""");
        Check("component array inherits first style", array.Spans[1].Style.Color == "red" && array.Spans[1].Style.Bold);
        Check("array child can disable inherited format", !array.Spans[2].Style.Bold);
        Check("mixed primitives", Parse("""["text",12,false]""").PlainText == "text12false");
        Check("invalid style ignored", Parse("""{"text":"x","color":"not-a-color","bold":"true"}""").Spans[0].Style == new MinecraftChatStyle());
        Check("named color normalized", Parse("""{"text":"x","color":"DARK_AQUA"}""").Spans[0].Style.Color == "dark_aqua");
        Check("reset returns default color", Parse("""{"text":"a","color":"red","extra":[{"text":"b","color":"reset"}]}""").Spans[1].Style.Color == null);
        Check("unsupported components stay inert", Parse("""{"selector":"@a","nbt":"foo","extra":[{"text":"visible"}]}""").PlainText == "visible");

        var translated = Parse("""
            {"translate":"chat.type.text","color":"yellow","with":[{"text":"Player","color":"aqua","bold":true},{"text":"hello"}],
             "fallback":"<%1$s> %2$s / %1$s / %% / %s"}
            """);
        Check("indexed sequential and escaped placeholders", translated.PlainText == "<Player> hello / Player / % / Player");
        Check("translation argument style retained", translated.Spans.Any(span => span.Text == "Player" && span.Style.Color == "aqua" && span.Style.Bold));
        Check("translation argument inherits parent", translated.Spans.Any(span => span.Text == "hello" && span.Style.Color == "yellow"));
        var serverLine=Parse("""
            {"translate":"%s","with":[{"extra":[{"color":"red","text":"下界"},{"color":"white","extra":[{"extra":[{"color":"white","text":"["},{"color":"gray","text":"鸽子"},{"color":"white","text":"] <Sudo> hi"}],"text":""}],"text":"] "}],"text":"["}]}
            """);
        Check("plugin format keeps only the server brackets",serverLine.PlainText=="[下界] [鸽子] <Sudo> hi");
        Check("plugin arguments keep original colors",serverLine.Spans.Any(s=>s.Text=="下界"&&s.Style.Color=="red")&&
            serverLine.Spans.Any(s=>s.Text=="鸽子"&&s.Style.Color=="gray"));
        var formatted=Parse("""{"translate":"[%2$s] <%1$s> %3$s (100%%)","with":["Sudo","下界",{"text":"hi","click_event":{"action":"suggest_command","command":"/hi"},"hover_event":{"action":"show_text","value":{"translate":"%s","with":["提示"]}}}]}""");
        Check("indexed plugin format and percent escaping", formatted.PlainText=="[下界] <Sudo> hi (100%)");
        Check("plugin arguments keep click and hover",formatted.Spans.Any(s=>s.Text=="hi"&&s.ClickEvent?.Value=="/hi"&&s.HoverText=="提示"));
        Check("literal percent in player text survives",Parse("""{"translate":"%s","with":[{"text":"%s [hi]"}]}""").PlainText=="%s [hi]");
        Check("wrapped NBT spaces and punctuation",Parse("""{"text":"[","extra":[{"":" "},{"text":"hide"},{"":"]"}]}""").PlainText=="[ hide]");
        Check("standard player chat template",Parse("""{"translate":"chat.type.text","with":["Sudo","hi"]}""").PlainText=="<Sudo> hi");
        Check("standard announcement retains server brackets",Parse("""{"translate":"chat.type.announcement","with":["Info","hi"]}""").PlainText=="[Info] hi");
        Check("explicit fallback takes precedence over inline format",Parse("""{"translate":"%s","fallback":"[%s]","with":["hi"]}""").PlainText=="[hi]");
        var language = new MinecraftChatParseOptions { Translations = new Dictionary<string, string> { ["key"] = "%2$s meets %1$s" } };
        Check("provided language table preferred", Parse("""{"translate":"key","fallback":"unused","with":["A","B"]}""", language).PlainText == "B meets A");
        Check("unknown translation degrades without losing arguments", Parse("""{"translate":"unknown.key","with":["one",{"text":"two"}]}""").PlainText == "unknown.key [one, two]");
        Check("unknown translation without arguments", Parse("""{"translate":"unknown.key"}""").PlainText == "unknown.key");
        Check("empty fallback honored", Parse("""{"translate":"key","fallback":""}""").PlainText == "");
        Check("missing translation argument retained", Parse("""{"translate":"key","fallback":"%2$s","with":["A"]}""").PlainText == "%2$s");
        Check("malformed placeholders literal", Parse("""{"translate":"key","fallback":"%0$s %999999999999$s %d % %12s"}""").PlainText == "%0$s %999999999999$s %d % %12s");
        Check("nested translation", Parse("""{"translate":"outer","fallback":"[%s]","with":[{"translate":"inner","fallback":"%s!","with":["yes"]}]}""").PlainText == "[yes!]");

        var events = Parse("""
            {"text":"click","clickEvent":{"action":"run_command","value":"/op example"},
             "hoverEvent":{"action":"show_text","contents":{"text":"tooltip","extra":[{"text":" detail","bold":true}]}},
             "extra":[{"text":" inherited"},{"text":" cleared","clickEvent":null,"hoverEvent":null}]}
            """);
        Check("click stored as inert descriptor", events.Spans[0].ClickEvent == new MinecraftChatClickEvent("run_command", "/op example"));
        Check("hover component flattened", events.Spans[0].HoverText == "tooltip detail");
        var hoverDocument=events.Spans[0].HoverDocument;
        Check("hover component preserves rich colors", hoverDocument is {Spans.Count:2} &&
            hoverDocument.Spans[0].Style.Color == null &&
            hoverDocument.Spans[1].Style.Bold);
        Check("events inherit", events.Spans[1].ClickEvent == events.Spans[0].ClickEvent && events.Spans[1].HoverText == "tooltip detail");
        Check("explicit null clears events", events.Spans[2].ClickEvent == null && events.Spans[2].HoverText == null);
        Check("legacy hover value", Parse("""{"text":"x","hoverEvent":{"action":"show_text","value":"legacy"}}""").Spans[0].HoverText == "legacy");
        Check("snake case events", Parse("""{"text":"x","click_event":{"action":"open_url","url":"https://example.invalid"},"hover_event":{"action":"show_text","value":"hint"}}""").Spans[0] is { ClickEvent.Action: "open_url", ClickEvent.Value: "https://example.invalid", HoverText: "hint" });
        Check("unsupported hover ignored", Parse("""{"text":"x","hoverEvent":{"action":"show_item","contents":{"id":"minecraft:stone"}}}""").Spans[0].HoverText == null);
        Check("nested hover events not expanded", Parse("""{"text":"x","hoverEvent":{"action":"show_text","contents":{"text":"a","hoverEvent":{"action":"show_text","contents":{"text":"b"}}}}}""").Spans[0].HoverText == "a");
        Check("oversized click dropped", Parse("""{"text":"x","clickEvent":{"action":"open_url","value":"oversized"}}""", new() { MaxEventLength = 3 }) is { IsTruncated: true, Spans: var shortEventSpans } && shortEventSpans[0].ClickEvent == null);

        var textLimit = Parse("""{"text":"abcdef","extra":[{"text":"more"}]}""", new() { MaxTextLength = 3 });
        Check("visible text length bound", textLimit.PlainText == "abc" && textLimit.IsTruncated);
        var exact = Parse("\"abc\"", new() { MaxTextLength = 3 });
        Check("exact text limit not marked truncated", exact.PlainText == "abc" && !exact.IsTruncated);
        var unicode = Parse("""{"text":"a😀b","extra":[{"text":"z"}]}""", new() { MaxTextLength = 2 });
        Check("truncation preserves surrogate pairs and prefix", unicode.PlainText == "a" && unicode.IsTruncated);
        var spanLimit = Parse("""["a","b","c"]""", new() { MaxSpans = 2 });
        Check("span count bound", spanLimit.Spans.Count == 2 && spanLimit.PlainText == "ab" && spanLimit.IsTruncated);
        var nodeLimit = Parse("""["a","b","c"]""", new() { MaxNodes = 2 });
        Check("node count bound", nodeLimit.PlainText == "a" && nodeLimit.IsTruncated);
        var depthLimit = Parse("""{"text":"a","extra":[{"text":"b","extra":[{"text":"c"}]}]}""", new() { MaxDepth = 2 });
        Check("depth bound", depthLimit.PlainText == "ab" && depthLimit.IsTruncated);
        Check("input length bound", !MinecraftChatParser.TryParse("\"abcdef\"", out _, new() { MaxJsonLength = 4 }));
        var hoverLimit = Parse("""{"text":"visible","hoverEvent":{"action":"show_text","contents":"abcdef"}}""", new() { MaxHoverTextLength = 3 });
        Check("hover length bound", hoverLimit.Spans[0].HoverText == "abc" && hoverLimit.IsTruncated);
        var shared = Parse("""{"text":"visible","hoverEvent":{"action":"show_text","contents":"hint"}}""", new() { MaxTextLength = 6 });
        Check("hover and visible text share global budget", shared.Spans.Sum(span => span.Text.Length) + (shared.Spans[0].HoverText?.Length ?? 0) <= 6 && shared.IsTruncated);
        var expanded = Parse("""{"translate":"key","fallback":"%1$s%1$s%1$s%1$s%1$s","with":["long"]}""", new() { MaxTextLength = 7 });
        Check("translation expansion bounded", expanded.PlainText == "longlon" && expanded.IsTruncated);
        var deeplyNested = new string('[', 140) + "\"x\"" + new string(']', 140);
        Check("hard JSON nesting rejected", !MinecraftChatParser.TryParse(deeplyNested, out _));

        var roundTrip = JsonSerializer.Deserialize<MinecraftChatDocument>(JsonSerializer.Serialize(events));
        Check("document JSON round trip", roundTrip != null && roundTrip.PlainText == events.PlainText && roundTrip.Spans[0].Style == events.Spans[0].Style && roundTrip.Spans[0].ClickEvent == events.Spans[0].ClickEvent && roundTrip.Spans[0].HoverText == events.Spans[0].HoverText);
    }
}
