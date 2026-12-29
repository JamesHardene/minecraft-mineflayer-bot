namespace MCBot.Core;

// Event-state protection shared by the real routed-key handler and unit tests.
// No elapsed-time window is used to guess whether the user is confirming IME.
public sealed class ChatInputState
{
    public bool IsComposing { get; private set; }
    private bool enterDown;
    private bool suppressEnter;
    private bool compositionEndPending;
    private readonly List<string> sent=[];
    private int cursor;
    private string draft="";
    public void ClearRecall()
    {
        sent.Clear();
        FinishRecall();
    }
    public void FinishRecall(){cursor=sent.Count;draft="";}
    public void Remember(string text)
    {
        if(sent.Count==100)sent.RemoveAt(0);
        sent.Add(text);
        FinishRecall();
    }
    public string? Recall(bool older,string current)
    {
        if(IsComposing||compositionEndPending)return null;
        if(older)
        {
            if(cursor==0)return null;
            if(cursor==sent.Count)draft=current;
            return sent[--cursor];
        }
        if(cursor==sent.Count)return null;
        return ++cursor==sent.Count?draft:sent[cursor];
    }
    public void CompositionStarted() => IsComposing=true;
    public void CompositionEnded()
    {
        IsComposing=false;
        compositionEndPending=true;
        if(enterDown) suppressEnter=true;
    }
    public void CompleteInputTurn() => compositionEndPending=false;
    public void PreviewEnter()
    {
        enterDown=true;
        suppressEnter|=IsComposing||compositionEndPending;
    }
    public bool CanSendEnter(bool hasModifiers,bool repeated) => !hasModifiers&&!repeated&&!IsComposing&&!suppressEnter&&!compositionEndPending;
    public void ReleaseEnter(){enterDown=false;suppressEnter=false;}
    public void Reset(){IsComposing=false;enterDown=false;suppressEnter=false;compositionEndPending=false;}
    public static string? ValidateMessage(string text)
    {
        if(text.Any(character=>character is '\r' or '\n' or '\0')) return "聊天消息仅支持单行，请移除换行后发送。";
        if(string.IsNullOrWhiteSpace(text)) return "请输入消息。";
        return text.Trim().Length>256?"消息最多 256 个字符。":null;
    }
}
