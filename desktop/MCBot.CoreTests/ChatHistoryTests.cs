using System.Text.Json;
using MCBot.Core;

internal static class ChatHistoryTests
{
    public static async Task RunAsync(string output,Action<string,bool> check)
    {
        var directory=Path.Combine(output,"chat-history-"+Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        void Check(string name,bool value)=>check("History "+name,value);
        bool Rejects(Action action)
        {
            try{action();return false;}catch(ArgumentException){return true;}
        }
        var start=new DateTimeOffset(2026,12,28,10,0,0,TimeSpan.Zero);
        ChatHistoryEntry Entry(string sender,string text,int minute,bool outgoing=false)=>new(Guid.NewGuid(),sender,text,start.AddMinutes(minute),outgoing,"Demo server");
        var first=Entry("River","Hello Village",0);
        var second=Entry("James","Village location",1);
        var third=Entry("river","VILLAGE found",2);
        var fourth=Entry("River_2","Village entrance",3);
        var entries=new[]{fourth,third,second,first};
        Check("empty query returns all in time order",new ChatHistoryQuery().Apply(entries).SequenceEqual(new[]{first,second,third,fourth}));
        Check("keyword trims and ignores case",new ChatHistoryQuery(Keyword:"  village  ").Apply(entries).Count==4);
        Check("time and keyword filters use AND",new ChatHistoryQuery(start.AddMinutes(1),start.AddMinutes(3),"found").Apply(entries).SequenceEqual(new[]{third}));
        Check("start included and end excluded",new ChatHistoryQuery(start.AddMinutes(1),start.AddMinutes(2)).Apply(entries).SequenceEqual(new[]{second}));
        Check("content filter with no result is empty",new ChatHistoryQuery(Keyword:"Nobody").Apply(entries).Count==0);
        Check("whitespace keyword means all",new ChatHistoryQuery(Keyword:" ").Apply(entries).Count==4);
        Check("inverted range rejected",Rejects(()=>new ChatHistoryQuery(start.AddMinutes(1),start).Apply(entries)));
        Check("equal absolute boundaries rejected",Rejects(()=>new ChatHistoryQuery(start,start).Apply(entries)));
        var simultaneous=first with{Id=Guid.NewGuid(),Text="Second simultaneous message"};
        Check("same timestamp retains input order",new ChatHistoryQuery().Apply(new[]{first,simultaneous}).SequenceEqual(new[]{first,simultaneous}));
        var utc=ChatHistoryQuery.ForLocalMinutes(new DateTime(2026,12,28),new TimeSpan(10,0,0),new DateTime(2026,12,28),new TimeSpan(10,0,0),zone:TimeZoneInfo.Utc);
        Check("same selected minute includes whole minute",utc.FromInclusive==start&&utc.UntilExclusive==start.AddMinutes(1));
        Check("last second included",utc.Apply(new[]{first with{Time=start.AddSeconds(59)}}).Count==1);
        Check("next minute excluded",utc.Apply(new[]{first with{Time=start.AddMinutes(1)}}).Count==0);
        var offset=TimeZoneInfo.CreateCustomTimeZone("Tests/UTC+08",TimeSpan.FromHours(8),"UTC+08","UTC+08");
        var local=ChatHistoryQuery.ForLocalMinutes(new DateTime(2026,12,28),new TimeSpan(18,0,0),null,TimeSpan.Zero,zone:offset);
        Check("local wall time resolved to UTC",local.FromInclusive==start&&local.UntilExclusive==null);
        Check("unselected dates ignore time values",ChatHistoryQuery.ForLocalMinutes(null,TimeSpan.Zero,null,TimeSpan.Zero,zone:offset).Apply(entries).Count==4);
        var daylight=TimeZoneInfo.CreateCustomTimeZone("Tests/Eastern",TimeSpan.FromHours(-5),"Eastern test","Standard","Daylight",
        [TimeZoneInfo.AdjustmentRule.CreateAdjustmentRule(new DateTime(2020,1,1),new DateTime(2035,12,31),TimeSpan.FromHours(1),
            TimeZoneInfo.TransitionTime.CreateFloatingDateRule(new DateTime(1,1,1,2,0,0),3,2,DayOfWeek.Sunday),
            TimeZoneInfo.TransitionTime.CreateFloatingDateRule(new DateTime(1,1,1,2,0,0),11,1,DayOfWeek.Sunday))]);
        Check("missing spring minute rejected",Rejects(()=>ChatHistoryQuery.ForLocalMinutes(new DateTime(2026,3,8),new TimeSpan(2,30,0),null,TimeSpan.Zero,zone:daylight)));
        var beforeGap=ChatHistoryQuery.ForLocalMinutes(null,TimeSpan.Zero,new DateTime(2026,3,8),new TimeSpan(1,59,0),zone:daylight);
        Check("valid minute before spring gap supported",beforeGap.UntilExclusive==new DateTimeOffset(2026,3,8,7,0,0,TimeSpan.Zero));
        var repeated=ChatHistoryQuery.ForLocalMinutes(new DateTime(2026,11,1),new TimeSpan(1,30,0),new DateTime(2026,11,1),new TimeSpan(1,30,0),zone:daylight);
        Check("autumn repeated minute includes both occurrences",repeated.FromInclusive==new DateTimeOffset(2026,11,1,5,30,0,TimeSpan.Zero)&&repeated.UntilExclusive==new DateTimeOffset(2026,11,1,6,31,0,TimeSpan.Zero));

        var path=Path.Combine(directory,"history.json");
        var store=new ChatHistoryStore(path,2,()=>"/identify");
        var message=first.ToMessage();
        Check("new archive has no saved state",!store.HasSavedState&&store.Count==0);
        Check("first message archived",store.Add(message,"Demo server")&&await store.FlushAsync()&&store.HasSavedState&&File.Exists(path));
        Check("duplicate message ID ignored",!store.Add(message,"Demo server")&&store.Count==1);
        store.Add(second.ToMessage(),"Second server");store.Add(third.ToMessage(),"Demo server");
        Check("retention limit removes oldest arrival",store.Count==2&&store.Records[0].Id==second.Id);
        Check("concurrent flush requests share the pending save", (await Task.WhenAll(store.FlushAsync(),store.FlushAsync())).All(ok=>ok));
        var reopened=new ChatHistoryStore(path,2);
        Check("restart restores message IDs and server",reopened.HasSavedState&&reopened.Count==2&&reopened.Records[0].Id==second.Id&&reopened.Records[0].ServerName=="Second server");
        var lookups=0;
        var restoredSession=new DemoSession(serverName:()=>{lookups++;return "Demo";},enableDemo:false);
        restoredSession.LoadHistory(reopened);
        Check("replay skips archiving",restoredSession.Messages.Count==2&&lookups==0);
        Check("known login commands excluded",new[]{"/login example","/L example","/register sample sample","/changepassword old new","/identify sample"}.All(text=>!store.Add(new("Bot",text,start,true),"Demo")));
        Check("recognizable credentials excluded",new[]{"password=example","API_KEY: sample","Bearer samplevalue","sk-"+new string('x',24)}.All(text=>!store.Add(new("Bot",text,start,true),"Demo")));
        Check("ordinary conversation retained",!store.ContainsSensitiveContent("The village password puzzle is fun"));

        var richPath=Path.Combine(directory,"rich-history.json");
        var legacyPath=Path.Combine(directory,"legacy-templates.json");
        var legacy=new ChatHistoryStore(legacyPath);
        var legacyDoc=new MinecraftChatDocument([
            new("%s",new()),new(" [",new()),new("[",new()),new("下界",new("red"),new("suggest_command","/hi"),"提示"),
            new("] [鸽子] <Sudo> hi",new("white")),new("]",new())]);
        var oldLine=new ChatMessage("server","[下界] [鸽子] <Sudo> hi",start,false){RichText=legacyDoc};
        legacy.Add(oldLine,"Demo");
        legacy.Add(oldLine with{Id=Guid.NewGuid(),Text=legacyDoc.PlainText,Time=start.AddSeconds(1)},"Demo");
        await legacy.FlushAsync();
        var previousFile=File.ReadAllText(legacyPath);
        var restored=new ChatHistoryStore(legacyPath);
        var corrected=restored.Records[0].ToMessage();
        Check("legacy plugin wrapper restored in history and replay",corrected.RichText?.PlainText==oldLine.Text&&corrected.Id==oldLine.Id&&
            corrected.RichText.Spans[1]==legacyDoc.Spans[3]&&restored.Records[0].RichText?.PlainText==oldLine.Text);
        Check("legacy repair preserves literal message syntax",restored.Records[1].RichText?.PlainText==legacyDoc.PlainText);
        Check("replay does not rewrite the archive",File.ReadAllText(legacyPath)==previousFile);
        var richDocument=new MinecraftChatDocument([
            new("Visit ",new("aqua",Bold:true),new("open_url","https://example.com/guide"),"Open the server guide"),
            new("guide",new("#00BCD4",Italic:true))]);
        var richMessage=new ChatMessage("River",richDocument.PlainText,start,false){RichText=richDocument};
        var richStore=new ChatHistoryStore(richPath);
        Check("rich message archived",richStore.Add(richMessage,"Demo")&&await richStore.FlushAsync());
        var richReopened=new ChatHistoryStore(richPath);
        var restoredRich=richReopened.Records.FirstOrDefault()?.RichText;
        var restoredSpan=restoredRich?.Spans.FirstOrDefault();
        Check("rich archive restores span text and order",richReopened.Count==1&&restoredRich is {Spans.Count:2}&&
            restoredRich.PlainText=="Visit guide"&&restoredRich.Spans[0].Text=="Visit "&&restoredRich.Spans[1].Text=="guide");
        Check("rich archive preserves color",restoredSpan?.Style.Color=="aqua"&&restoredRich?.Spans.ElementAtOrDefault(1)?.Style.Color=="#00BCD4");
        Check("rich archive preserves bold",restoredSpan?.Style.Bold==true);
        Check("rich archive preserves click action and value",restoredSpan?.ClickEvent==new MinecraftChatClickEvent("open_url","https://example.com/guide"));
        Check("rich archive preserves hover text",restoredSpan?.HoverText=="Open the server guide");
        Check("rich archive restores replay document",richReopened.Records.FirstOrDefault()?.ToMessage().RichText?.Spans.FirstOrDefault()==restoredSpan&&restoredSpan!=null);

        var hiddenCredentialCases=new (string Name,MinecraftChatSpan Span)[]{
            ("span text",new("password=span-only-example",new())),
            ("hover text",new("Safe fallback",new(),HoverText:"password=hover-only-example")),
            ("click value",new("Safe fallback",new(),new("suggest_command","password=click-only-example"))),
            ("login suggestion",new("Safe fallback",new(),new("suggest_command","/login example")))};
        var safeRichFile=File.ReadAllText(richPath);
        foreach(var hidden in hiddenCredentialCases)
        {
            var hiddenDocument=new MinecraftChatDocument([hidden.Span]);
            var hiddenMessage=new ChatMessage("River","Safe fallback",start.AddMinutes(1),false){RichText=hiddenDocument};
            Check($"credential only in {hidden.Name} excluded on add",!richStore.Add(hiddenMessage,"Demo")&&
                richStore.Count==1&&File.ReadAllText(richPath)==safeRichFile);
            var hiddenEntry=new ChatHistoryEntry(hiddenMessage.Id,hiddenMessage.Sender,hiddenMessage.Text,hiddenMessage.Time,
                hiddenMessage.Outgoing,"Demo"){RichText=hiddenDocument};
            var hiddenPath=Path.Combine(directory,"hidden-"+hidden.Name.Replace(' ','-')+".json");
            File.WriteAllText(hiddenPath,JsonSerializer.Serialize(new{Version=1,Messages=new[]{first,hiddenEntry}}));
            var hiddenReopened=new ChatHistoryStore(hiddenPath);
            Check($"credential only in {hidden.Name} excluded on load",hiddenReopened.HasSavedState&&
                hiddenReopened.PersistenceWarning==null&&hiddenReopened.Count==1&&hiddenReopened.Records[0].Id==first.Id);
        }

        Check("clear persists empty history",store.Clear()&&store.Count==0&&new ChatHistoryStore(path).Count==0&&new ChatHistoryStore(path).HasSavedState);
        var afterClear=new DemoSession(new ChatHistoryStore(path));
        Check("empty saved archive does not recreate samples",afterClear.Messages.Count==0);

        var burstPath=Path.Combine(directory,"burst.json");
        var burst=new ChatHistoryStore(burstPath,200);
        for(var i=0;i<300;i++)burst.Add(new("Bot",$"message {i}",start.AddSeconds(i),false),"Demo");
        Check("burst coalesces and flushes newest entries",await burst.FlushAsync()&&
            new ChatHistoryStore(burstPath).Records.Select(r=>r.Text).SequenceEqual(Enumerable.Range(100,200).Select(i=>$"message {i}")));
        burst.Add(first.ToMessage(),"Demo");
        var saving=burst.FlushAsync();
        Check("clear wins over pending writes",burst.Clear()&&await saving&&new ChatHistoryStore(burstPath).Count==0);
        Check("new records persist after clear",burst.Add(first.ToMessage(),"Demo")&&await burst.FlushAsync()&&
            new ChatHistoryStore(burstPath).Records.Single().Id==first.Id);
        var automatic=new ChatHistoryStore(Path.Combine(directory,"automatic.json"));
        automatic.Add(message,"Demo");
        for(var i=0;i<60&&!File.Exists(automatic.FilePath);i++)await Task.Delay(50);
        Check("automatic save runs without explicit flush",new ChatHistoryStore(automatic.FilePath).Count==1);

        var corruptPath=Path.Combine(directory,"corrupt.json");File.WriteAllText(corruptPath,"broken original history");
        var corrupt=new ChatHistoryStore(corruptPath);
        Check("corrupt archive warning",corrupt.PersistenceWarning!=null&&!corrupt.HasSavedState);
        corrupt.Add(message,"Demo");
        Check("corrupt archive is preserved on send",File.ReadAllText(corruptPath)=="broken original history"&&corrupt.Count==1&&corrupt.PersistenceWarning!=null);
        Check("confirmed clear repairs corrupt archive",corrupt.Clear()&&new ChatHistoryStore(corruptPath).HasSavedState&&corrupt.PersistenceWarning==null);
        var badVersion=Path.Combine(directory,"unsupported.json");File.WriteAllText(badVersion,"{\"Version\":2,\"Messages\":[]}");
        Check("unsupported document preserved",new ChatHistoryStore(badVersion).PersistenceWarning!=null&&File.ReadAllText(badVersion).Contains("2"));
        var duplicatePath=Path.Combine(directory,"duplicate.json");
        File.WriteAllText(duplicatePath,JsonSerializer.Serialize(new{Version=1,Messages=new[]{first,first,second}}));
        Check("duplicate persisted IDs removed",new ChatHistoryStore(duplicatePath).Count==2);

        var blockedPath=Path.Combine(directory,"directory-in-place-of-file");Directory.CreateDirectory(blockedPath);
        var blocked=new ChatHistoryStore(blockedPath);
        var blockedSession=new DemoSession(blocked);
        var blockedCount=blockedSession.Messages.Count;
        Check("write failure leaves visible session message",blockedSession.Send("Bot","Message remains visible")&&!await blocked.FlushAsync()&&blockedSession.Messages.Count==blockedCount+1&&blocked.PersistenceWarning!=null&&!blocked.HasSavedState);
        Check("failed clear preserves live and archived records",!blockedSession.ClearHistory()&&blockedSession.Messages.Count==blockedCount+1&&blocked.Count==blockedCount+1);

        var session=new DemoSession();var count=session.Messages.Count;
        Check("multiline rejected without partial send",!session.Send("Bot","first\nsecond")&&!session.Send("Bot","first\rsecond")&&!session.Send("Bot","first\n")&&!session.Send("Bot","\nhello")&&!session.Send("Bot","hello\r")&&session.Messages.Count==count);
        Check("NUL rejected",!session.Send("Bot","one\0two"));
        Check("single line sends and archives",session.Send("Bot"," hello ")&&session.Messages[^1].Text=="hello"&&session.History.Records[^1].Text=="hello");

        var input=new ChatInputState();input.PreviewEnter();
        Check("plain Enter sends",input.CanSendEnter(false,false));
        Check("modified Enter does not send",!input.CanSendEnter(true,false));
        Check("held Enter does not repeat sends",!input.CanSendEnter(false,true));
        input.ReleaseEnter();input.CompositionStarted();input.PreviewEnter();
        Check("composition confirmation does not send",!input.CanSendEnter(false,false));
        input.CompositionEnded();input.CompleteInputTurn();
        Check("same Enter remains suppressed after composition",!input.CanSendEnter(false,false));
        input.ReleaseEnter();input.PreviewEnter();
        Check("next separate Enter sends after composition",input.CanSendEnter(false,false));
        input.Reset();input.CompositionStarted();input.CompositionEnded();input.PreviewEnter();
        Check("composition ending before key handler is suppressed",!input.CanSendEnter(false,false));
        input.CompleteInputTurn();input.ReleaseEnter();input.PreviewEnter();
        Check("later Enter recovers from ended composition",input.CanSendEnter(false,false));
        input.Reset();input.PreviewEnter();
        Check("focus reset clears input latches",input.CanSendEnter(false,false));
        Check("validation rejects newline paste",ChatInputState.ValidateMessage("line\nline")!=null);
        var recall=new ChatInputState();
        Check("empty recall ignores arrows",recall.Recall(true,"draft")==null&&recall.Recall(false,"draft")==null);
        recall.Remember("你好");recall.Remember("/list");
        Check("previous input",recall.Recall(true,"草稿")=="/list"&&recall.Recall(true,"/list")=="你好");
        Check("oldest boundary",recall.Recall(true,"你好")==null);
        recall.CompositionStarted();
        Check("IME uses arrows",recall.Recall(false,"你好")==null);
        recall.CompositionEnded();recall.CompleteInputTurn();
        Check("next and restore draft",recall.Recall(false,"你好")=="/list"&&recall.Recall(false,"/list")=="草稿"&&recall.Recall(false,"草稿")==null);
        recall.ClearRecall();
        Check("clear recall",recall.Recall(true,"")==null);
        Check("validation accepts maximum single line",ChatInputState.ValidateMessage(new string('x',256))==null);
    }
}
