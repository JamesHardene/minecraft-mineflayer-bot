using MCBot.Core;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Markup;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Navigation;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage;
using Windows.Storage.Pickers;
using Windows.Storage.Streams;
using Windows.System;
using Windows.UI.Core;
using Windows.UI.Text;
using WinRT.Interop;

namespace MCBot.Views;

public sealed partial class ChatPage : Page
{
    private sealed class LogLineState
    {
        public object? Item;
        public readonly List<(Inline Element,MinecraftChatDocument Document)> HoverSpans=[];
    }

    // A recycled text run has no popup owner. Keep one non-interactive hint
    // in the page's visual tree and never open a detached WinUI ToolTip.
    private readonly Canvas hintLayer=new(){IsHitTestVisible=false};
    private readonly RichTextBlock hintText=new(){FontFamily=new FontFamily("Consolas"),FontSize=14,TextWrapping=TextWrapping.Wrap};
    private readonly Border hint;
    private RichTextBlock? hintOwner;

    private readonly TextBlock sessionStatus=Ui.Text("","BodyTextBlockStyle",true);
    private readonly ListView messages;
    private readonly TextBox input=new(){PlaceholderText="输入消息…",AcceptsReturn=false,TextWrapping=TextWrapping.NoWrap,MaxLength=256,VerticalAlignment=VerticalAlignment.Center};
    private readonly ChatInputState inputState=new();
    private (string Host,string Port,string User)? recallScope;
    private (string Host,string Port,string User) EnsureRecallScope()
    {
        var scope=(App.Settings.Get("MC_HOST"),App.Settings.Get("MC_PORT"),App.Settings.Get("MC_USERNAME"));
        if(recallScope!=scope){inputState.ClearRecall();recallScope=scope;}
        return scope;
    }
    private readonly Button send=Ui.Button("发送","\uE724",true);
    private readonly Button historyButton=Ui.Button("查找历史","\uE721");
    // One reusable overlay button serves both cases where the user is away
    // from the newest line: scrolling up in the live log and locating a
    // historical message. It never creates a second page or message list.
    private readonly Button latestButton=new(){Visibility=Visibility.Collapsed,HorizontalAlignment=HorizontalAlignment.Right,VerticalAlignment=VerticalAlignment.Bottom,Margin=new Thickness(0,0,16,16)};
    private readonly CalendarDatePicker fromDate=new(){PlaceholderText="不限开始日期",HorizontalAlignment=HorizontalAlignment.Stretch};
    private readonly CalendarDatePicker untilDate=new(){PlaceholderText="不限结束日期",HorizontalAlignment=HorizontalAlignment.Stretch};
    private readonly Button fromTime=new(){Content="00:00"};
    private readonly Button untilTime=new(){Content="23:59"};
    private readonly ListView results=new(){SelectionMode=ListViewSelectionMode.None,IsItemClickEnabled=true};
    private readonly DispatcherTimer searchDelay=new(){Interval=TimeSpan.FromMilliseconds(200)};
    private readonly TextBox keyword=new(){PlaceholderText="搜索消息正文",MaxLength=256};
    private readonly TextBlock resultStatus=Ui.Text("","CaptionTextBlockStyle",true);
    private readonly TextBlock emptyState=Ui.Text("没有符合条件的历史记录。","BodyTextBlockStyle",true);
    private readonly InfoBar notice=new(){IsOpen=false,IsClosable=true,Severity=InfoBarSeverity.Warning};
    private readonly StackPanel composer;
    private readonly Grid historyPanel;
    private readonly ScrollViewer historyScroll;
    private readonly SplitView historySplit=(SplitView)XamlReader.Load("<SplitView xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' PanePlacement='Right' CompactPaneLength='0' PaneBackground='Transparent' DisplayMode='Overlay'/>");
    private readonly string historyHelp;
    private ScrollViewer? listScroll;
    private bool atBottom=true;
    private bool historyMode;
    private bool historyDirty;
    private bool linkDialogOpen;
    private bool sending,scrollQueued;
    private long inputVersion;
    private string? historyWarning;
    private IReadOnlyList<ChatHistoryEntry> historyResults=[];

    internal void SendForVerification(string text)
    {
        // Validate before the native single-line editor normalizes its value.
        if(ChatInputState.ValidateMessage(text) is {} error){ShowNotice(error);return;}
        input.Text=text;Send();
    }
    internal bool SendingEnabled => send.IsEnabled;
    internal void ShowHistoryForVerification(bool value=true) => ShowHistory(value);
    internal void SetHistoryPaneForVerification(bool value) => historySplit.IsPaneOpen=value;
    internal int HistoryResultCount => historyResults.Count;
    internal ChatInputState InputStateForVerification => inputState;
    internal string InputTextForVerification => input.Text;
    internal bool HistoryModeForVerification => historyMode;
    internal bool LatestVisibleForVerification=>latestButton.Visibility==Visibility.Visible;
    internal void LatestForVerification()=>GoToLatest();
    internal void ScrollUpForVerification()=>listScroll?.ChangeView(null,listScroll.ScrollableHeight-20,null,true);
    internal bool HistoryFitsPageForVerification
    {
        get
        {
            var origin=historyPanel.TransformToVisual(this).TransformPoint(default);
            return Math.Abs(origin.Y)<1&&Math.Abs(historyPanel.ActualHeight-ActualHeight)<1
                &&Math.Abs(origin.X+historyPanel.ActualWidth-ActualWidth)<2
                &&Math.Abs(historyPanel.ActualWidth-Math.Min(384,ActualWidth))<2;
        }
    }
    internal void ClearInputForVerification(){input.Text="";notice.IsOpen=false;}
    internal void SetHistoryFiltersForVerification(DateTime? first,TimeSpan firstTime,DateTime? last,TimeSpan lastTime,string? word)
    {
        fromDate.Date=first is {} firstDay?new DateTimeOffset(firstDay):null;fromTime.Content=firstTime.ToString(@"hh\:mm");
        untilDate.Date=last is {} lastDay?new DateTimeOffset(lastDay):null;untilTime.Content=lastTime.ToString(@"hh\:mm");
        keyword.Text=word??"";ApplyHistoryQuery();
    }
    // Keep the previous verification call shape while removing the sender
    // filter from both the production UI and the query itself.
    internal void SetHistoryFiltersForVerification(DateTime? first,TimeSpan firstTime,DateTime? last,TimeSpan lastTime,string? unusedSender,string? word)
        =>SetHistoryFiltersForVerification(first,firstTime,last,lastTime,word);
    internal object HistoryVerificationStatus => new
    {
        historyMode,resultCount=historyResults.Count,totalCount=App.Session.History.Count,historyDirty,
        paneOpen=historySplit.IsPaneOpen,isOpen=historySplit.IsPaneOpen,paneMode=historySplit.DisplayMode.ToString(),panePlacement=historySplit.PanePlacement.ToString(),
        splitWidth=historySplit.ActualWidth,paneWidth=historySplit.OpenPaneLength,messageWidth=messages.ActualWidth,
        messageHeight=messages.ActualHeight,filtersHeight=historyScroll.ActualHeight,filtersScrollable=historyScroll.ScrollableHeight,
        resultsHeight=results.ActualHeight,filtersWidth=historyScroll.ActualWidth,filtersColumns=1,
        fromTimeWidth=fromTime.ActualWidth,untilTimeWidth=untilTime.ActualWidth,filtersViewportWidth=historyScroll.ViewportWidth,
        inputAcceptsReturn=input.AcceptsReturn,inputComposing=inputState.IsComposing,
        canSendEnter=inputState.CanSendEnter(false,false),notice=notice.IsOpen?notice.Message:null,
        resultIds=historyResults.Select(entry=>entry.Id).ToArray()
    };
    internal bool LastMessageHasLayout => !historyMode&&messages.Items.Count>0&&messages.ContainerFromIndex(messages.Items.Count-1) is ListViewItem{ActualHeight:>0} item&&LogDescendants(item).Any(line=>line.Tag is LogLineState{Item:ChatMessage message}&&message.Id==App.Session.Messages[^1].Id&&line.ActualHeight>0);
    internal object ConsoleVerificationStatus => new
    {
        consoleMode=true,hasSenderFilter=false,
        lines=Enumerable.Range(0,messages.Items.Count).Select(index=>messages.ContainerFromIndex(index)).OfType<ListViewItem>().SelectMany(LogDescendants).Select(line=>new
        {
            text=string.Concat(LogRuns(line).Select(run=>run.Text)),
            runCount=LogRuns(line).Count(),font=line.FontFamily.Source,
            colors=LogRuns(line).Select(run=>(run.Foreground as SolidColorBrush)?.Color.ToString()).ToArray(),
            hyperlinks=line.Blocks.OfType<Paragraph>().SelectMany(paragraph=>paragraph.Inlines).OfType<Hyperlink>().Count()
        }).ToArray()
    };
    internal object VerificationStatus => new
    {
        sourceCount=App.Session.Messages.Count,uiCount=messages.Items.Count,historyMode,
        scrollOffset=listScroll?.VerticalOffset,extent=listScroll?.ExtentHeight,viewport=listScroll?.ViewportHeight,
        containers=Enumerable.Range(0,messages.Items.Count).Select(i=>
        {
            var c=messages.ContainerFromIndex(i) as ListViewItem;
            return new{index=i,exists=c!=null,height=c?.ActualHeight};
        }).ToArray()
    };

    public ChatPage()
    {
        InitializeComponent();
        var root=new Grid{RowSpacing=12,MaxWidth=1120};
        root.RowDefinitions.Add(new(){Height=GridLength.Auto});
        root.RowDefinitions.Add(new(){Height=new GridLength(1,GridUnitType.Star)});
        var header=Ui.Column(6);
        var titleRow=new Grid{ColumnSpacing=16};
        titleRow.ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});
        titleRow.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        var title=Ui.Text("对话","TitleTextBlockStyle");title.VerticalAlignment=VerticalAlignment.Center;titleRow.Children.Add(title);
        var headerActions=new StackPanel{Orientation=Orientation.Horizontal,Spacing=8,VerticalAlignment=VerticalAlignment.Center};
        headerActions.Children.Add(historyButton);
        Grid.SetColumn(headerActions,1);titleRow.Children.Add(headerActions);
        header.Children.Add(titleRow);header.Children.Add(sessionStatus);header.Children.Add(notice);root.Children.Add(header);
        var chatBody=new Grid{RowSpacing=10};chatBody.RowDefinitions.Add(new(){Height=new GridLength(1,GridUnitType.Star)});chatBody.RowDefinitions.Add(new(){Height=GridLength.Auto});
        Grid.SetRow(chatBody,1);root.Children.Add(chatBody);

        messages=new ListView{ItemsSource=App.Session.Messages,SelectionMode=ListViewSelectionMode.None,IsItemClickEnabled=false,HorizontalContentAlignment=HorizontalAlignment.Stretch,Padding=new Thickness(12),ItemTemplate=LogTemplate(),RequestedTheme=ElementTheme.Dark};
        messages.ItemContainerStyle=(Style)XamlReader.Load("""
            <Style xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" TargetType="ListViewItem">
                <Setter Property="HorizontalContentAlignment" Value="Stretch" />
                <Setter Property="Padding" Value="0" />
                <Setter Property="Margin" Value="0" />
                <Setter Property="MinHeight" Value="0" />
                <Setter Property="VerticalContentAlignment" Value="Top" />
            </Style>
            """);
        messages.ContainerContentChanging+=RenderLogContainer;
        var conversation=Ui.Card(messages,new Thickness(0));conversation.Background=new SolidColorBrush(Windows.UI.Color.FromArgb(255,12,12,12));conversation.RequestedTheme=ElementTheme.Dark;chatBody.Children.Add(conversation);
        emptyState.Visibility=Visibility.Collapsed;emptyState.HorizontalAlignment=HorizontalAlignment.Center;emptyState.VerticalAlignment=VerticalAlignment.Center;emptyState.Margin=new Thickness(24);
        latestButton.Content=new StackPanel
        {
            Orientation=Orientation.Horizontal,
            Spacing=6,
            Children={new FontIcon{Glyph="\uE74B",FontSize=14},new TextBlock{Text="最新",VerticalAlignment=VerticalAlignment.Center}}
        };
        AutomationProperties.SetName(latestButton,"跳转到最新对话");
        ToolTipService.SetToolTip(latestButton,"跳转到最新对话");
        chatBody.Children.Add(latestButton);
        latestButton.Click+=(_,_)=>GoToLatest();
        hint=Ui.Card(hintText,new Thickness(10,6,10,6));
        hint.RequestedTheme=ElementTheme.Dark;
        hint.Background=ConsoleBrush("#292929");
        hintText.Foreground=ConsoleBrush("white");
        hint.Visibility=Visibility.Collapsed;
        hintLayer.Children.Add(hint);
        chatBody.Children.Add(hintLayer);
        hintLayer.SizeChanged+=(_,_)=>HideHint();
        Unloaded+=(_,_)=>HideHint();

        historyHelp="按本地时间搜索，包含截止分钟。日期留空表示不限。点击结果定位原文，复制按钮只复制消息内容。";
        historyPanel=new Grid{RowSpacing=8,Padding=new Thickness(14,14,14,10)};
        foreach(var height in new[]{GridLength.Auto,GridLength.Auto,GridLength.Auto,new GridLength(1,GridUnitType.Star)})
            historyPanel.RowDefinitions.Add(new(){Height=height});
        var top=new Grid{ColumnSpacing=6};
        top.ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});
        top.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        top.Children.Add(keyword);
        var closePane=SmallAction("\uE8BB","关闭查找");
        Grid.SetColumn(closePane,1);top.Children.Add(closePane);historyPanel.Children.Add(top);

        var fields=Ui.Column(6);
        fields.Children.Add(DateField("开始",fromDate,fromTime));
        fields.Children.Add(DateField("截止",untilDate,untilTime));
        historyScroll=new ScrollViewer{Content=fields,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled,
            HorizontalContentAlignment=HorizontalAlignment.Stretch,VerticalScrollBarVisibility=ScrollBarVisibility.Auto};
        Grid.SetRow(historyScroll,1);historyPanel.Children.Add(historyScroll);
        var bar=new Grid{ColumnSpacing=4};
        bar.ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});
        bar.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        bar.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        resultStatus.VerticalAlignment=VerticalAlignment.Center;
        bar.Children.Add(resultStatus);
        var reset=SmallAction("\uE777","重置搜索条件");Grid.SetColumn(reset,1);bar.Children.Add(reset);
        var export=SmallAction("\uE898","导出对话");Grid.SetColumn(export,2);bar.Children.Add(export);
        var clear=SmallAction("\uE74D","清空历史");Grid.SetColumn(clear,3);bar.Children.Add(clear);
        bar.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        Grid.SetRow(bar,2);historyPanel.Children.Add(bar);
        results.ItemTemplate=(DataTemplate)XamlReader.Load("""
            <DataTemplate xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <Grid ColumnSpacing="8" Padding="0,4">
                <Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
                <StackPanel Spacing="1" VerticalAlignment="Center">
                  <TextBlock Style="{ThemeResource CaptionTextBlockStyle}" Foreground="{ThemeResource TextFillColorSecondaryBrush}"/>
                  <TextBlock TextWrapping="Wrap" MaxLines="2" TextTrimming="CharacterEllipsis"/>
                </StackPanel>
                <Button Grid.Column="1" Style="{ThemeResource SubtleButtonStyle}" AutomationProperties.Name="复制消息" ToolTipService.ToolTip="复制消息" Padding="8">
                  <FontIcon Glyph="&#xE8C8;" FontSize="14"/>
                </Button>
              </Grid>
            </DataTemplate>
            """);
        results.ItemContainerStyle=(Style)XamlReader.Load("""
            <Style xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" TargetType="ListViewItem">
                <Setter Property="HorizontalContentAlignment" Value="Stretch"/>
                <Setter Property="Padding" Value="6,0"/>
                <Setter Property="MinHeight" Value="0"/>
            </Style>
            """);
        results.ContainerContentChanging+=RenderResult;
        results.ItemClick+=(_,e)=>{if(e.ClickedItem is ChatHistoryEntry entry)JumpTo(entry);};
        AutomationProperties.SetName(results,"历史搜索结果，选择后定位到对话");
        Grid.SetRow(results,3);historyPanel.Children.Add(results);
        Grid.SetRow(emptyState,3);historyPanel.Children.Add(emptyState);
        // The history view is a right-side overlay.  It must own the complete
        // pane bounds instead of being rendered as an inset card, otherwise
        // the exposed chat surface and the 10px outer margin make the panel
        // look like a small floating box.
        var surface=(Border)XamlReader.Load("""
            <Border xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Background="{ThemeResource SolidBackgroundFillColorBaseBrush}" BorderBrush="{ThemeResource SurfaceStrokeColorDefaultBrush}" BorderThickness="1,0,0,0" CornerRadius="0"/>
            """);
        surface.Child=historyPanel;
        surface.Margin=new Thickness(0);
        historySplit.Pane=surface;
        historySplit.DisplayMode=SplitViewDisplayMode.Overlay;
        void ArrangePane()
        {
            var paneLength=Math.Min(historySplit.ActualWidth,384);
            if(Math.Abs(historySplit.OpenPaneLength-paneLength)>0.5)historySplit.OpenPaneLength=paneLength;
            if(historyScroll.MaxHeight!=double.PositiveInfinity)historyScroll.MaxHeight=double.PositiveInfinity;
        }
        historySplit.SizeChanged+=(_,_)=>ArrangePane();Loaded+=(_,_)=>ArrangePane();
        historySplit.PaneOpened+=(_,_)=>keyword.Focus(FocusState.Programmatic);
        historySplit.PaneClosed+=(_,_)=>{searchDelay.Stop();historyButton.Focus(FocusState.Programmatic);};
        closePane.Click+=(_,_)=>historySplit.IsPaneOpen=false;
        reset.Click+=(_,_)=>ResetFilters();export.Click+=async(_,_)=>await ExportHistoryAsync();clear.Click+=async(_,_)=>await ClearHistoryAsync();
        historyButton.Click+=(_,_)=>ShowHistory(true);
        searchDelay.Tick+=(_,_)=>ApplyHistoryQuery();
        keyword.TextChanged+=(_,_)=>ScheduleSearch();
        fromDate.DateChanged+=(_,_)=>ScheduleSearch();
        untilDate.DateChanged+=(_,_)=>ScheduleSearch();
        keyword.AddHandler(UIElement.KeyDownEvent,new KeyEventHandler((_,e)=>{if(e.Key==VirtualKey.Enter){e.Handled=true;ApplyHistoryQuery();}}),true);

        composer=Ui.Column(8);
        var row=new Grid{ColumnSpacing=10};row.ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});row.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        row.Children.Add(input);Grid.SetColumn(send,1);send.VerticalAlignment=VerticalAlignment.Center;row.Children.Add(send);
        row.Tag=new VerticalAlignmentGroup("聊天输入与发送",[input,send]);composer.Children.Add(row);
        composer.Children.Add(Ui.Text("Enter 发送 · 每条消息为单行 · 最多 256 字符","CaptionTextBlockStyle",true));
        Grid.SetRow(composer,1);chatBody.Children.Add(composer);
        // Only the conversation is inset. The drawer owns the full page edge.
        historySplit.Content=Ui.PageCanvas(root,new Thickness(36,24,36,28));
        Content=historySplit;
        AutomationProperties.SetName(input,"消息输入框");AutomationProperties.SetName(keyword,"历史消息内容关键字");AutomationProperties.SetName(messages,"Minecraft 控制台聊天日志");
        AutomationProperties.SetName(fromDate,"历史开始日期");AutomationProperties.SetName(fromTime,"历史开始时间");AutomationProperties.SetName(untilDate,"历史结束日期");AutomationProperties.SetName(untilTime,"历史结束时间");
        AutomationProperties.SetLiveSetting(resultStatus,AutomationLiveSetting.Polite);
        input.TextChanging+=(_,_)=>inputVersion++;
        input.TextChanged+=(_,_)=>Refresh();
        input.TextCompositionStarted+=(_,_)=>inputState.CompositionStarted();
        input.TextCompositionEnded+=(_,_)=>
        {
            inputState.CompositionEnded();
            DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low,inputState.CompleteInputTurn);
        };
        static bool HasModifiers()=>new[]{VirtualKey.Shift,VirtualKey.Control,VirtualKey.Menu,VirtualKey.LeftWindows,VirtualKey.RightWindows}
            .Any(key=>(InputKeyboardSource.GetKeyStateForCurrentThread(key)&CoreVirtualKeyStates.Down)!=0);
        input.PreviewKeyDown+=(_,e)=>
        {
            if(e.Key==VirtualKey.Enter)inputState.PreviewEnter();
            if(e.Key is not (VirtualKey.Up or VirtualKey.Down)||HasModifiers()||sending||historyMode)return;
            EnsureRecallScope();
            if(inputState.Recall(e.Key==VirtualKey.Up,input.Text) is not {} recalled)return;
            e.Handled=true;
            input.Text=recalled;
            input.Select(recalled.Length,0);
        };
        // TextBox can mark Enter handled internally. Receive that routed event
        // while leaving candidate confirmation to the active input method.
        input.AddHandler(UIElement.KeyDownEvent,new KeyEventHandler((_,e)=>
        {
            if(e.Key!=VirtualKey.Enter)return;
            if(inputState.CanSendEnter(HasModifiers(),e.KeyStatus.WasKeyDown||e.KeyStatus.RepeatCount>1))
            {e.Handled=true;Send();}
        }),true);
        input.AddHandler(UIElement.KeyUpEvent,new KeyEventHandler((_,e)=>{if(e.Key==VirtualKey.Enter)inputState.ReleaseEnter();}),true);
        input.LostFocus+=(_,_)=>inputState.Reset();
        input.Paste+=PasteSingleLine;
        send.Click+=(_,_)=>Send();
        App.Session.Changed+=Refresh;App.Settings.Changed+=_=>Refresh();
        App.Session.History.Changed+=()=>
        {
            if(historySplit.IsPaneOpen){historyDirty=true;RefreshHistoryStatus();}
            RefreshPersistenceWarning();
        };
        var queue=DispatcherQueue;
        App.Session.History.PersistenceChanged+=()=>queue.TryEnqueue(RefreshPersistenceWarning);
        App.Session.Messages.CollectionChanged+=(_,args)=>
        {
            if(historyMode||!IsLoaded||args.NewItems==null)return;
            if(!atBottom)return;
            if(!scrollQueued)scrollQueued=queue.TryEnqueue(()=>
            {
                scrollQueued=false;
                if(IsLoaded&&atBottom)ScrollToBottom();
            });
        };
        Loaded+=(_,_)=>
        {
            if(listScroll==null)
            {
                listScroll=FindScroll(messages);
                if(listScroll!=null)
                {
                    listScroll.ViewChanged+=(_,_)=>{HideHint();UpdateLatestButton();};
                    listScroll.SizeChanged+=(_,_)=>UpdateLatestButton();
                }
            }
            if(!historyMode)DispatcherQueue.TryEnqueue(ScrollToBottom);
            Refresh();RefreshPersistenceWarning();
        };
        Refresh();
    }

    private static Button SmallAction(string glyph,string label)
    {
        var button=new Button{Content=Ui.Icon(glyph,15),Style=(Style)Application.Current.Resources["SubtleButtonStyle"],Padding=new Thickness(8)};
        AutomationProperties.SetName(button,label);ToolTipService.SetToolTip(button,label);
        return button;
    }
    private Grid DateField(string label,CalendarDatePicker date,Button time)
    {
        var row=new Grid{ColumnSpacing=6};
        foreach(var width in new[]{GridLength.Auto,new GridLength(1,GridUnitType.Star),GridLength.Auto})
            row.ColumnDefinitions.Add(new(){Width=width});
        var caption=Ui.Text(label,"BodyTextBlockStyle",true);caption.VerticalAlignment=VerticalAlignment.Center;
        row.Children.Add(caption);date.MinWidth=0;Grid.SetColumn(date,1);row.Children.Add(date);
        Grid.SetColumn(time,2);row.Children.Add(time);
        var picker=new TimePickerFlyout{ClockIdentifier="24HourClock"};
        time.Flyout=picker;
        picker.Opening+=(_,_)=>picker.Time=ReadTime(time);
        picker.TimePicked+=(_,e)=>{
            time.Content=e.NewTime.ToString(@"hh\:mm",System.Globalization.CultureInfo.InvariantCulture);
            date.Date??=DateTimeOffset.Now;
            ScheduleSearch();
        };
        return row;
    }
    private static TimeSpan ReadTime(Button time)=>TimeSpan.ParseExact((string)time.Content,@"hh\:mm",System.Globalization.CultureInfo.InvariantCulture);
    private void ScheduleSearch()
    {
        if(!historySplit.IsPaneOpen)return;
        searchDelay.Stop();searchDelay.Start();
    }
    private void RenderResult(ListViewBase sender,ContainerContentChangingEventArgs e)
    {
        if(e.InRecycleQueue||e.Item is not ChatHistoryEntry entry)return;
        if(e.ItemContainer.ContentTemplateRoot is not Grid grid)
        {
            if(e.Phase==0)e.RegisterUpdateCallback(RenderResult);
            return;
        }
        var content=(StackPanel)grid.Children[0];
        ((TextBlock)content.Children[0]).Text=entry.Time.ToLocalTime().ToString("yyyy-MM-dd  HH:mm:ss");
        ((TextBlock)content.Children[1]).Text=entry.Text;
        var copy=(Button)grid.Children[1];
        copy.Tag=entry;
        copy.Click-=CopyResult;copy.Click+=CopyResult;
        AutomationProperties.SetName(e.ItemContainer,$"定位到 {entry.Timestamp} {entry.Text}");
        e.Handled=true;
    }
    private void CopyResult(object sender,RoutedEventArgs args)
    {
        if(sender is not Button {Tag: ChatHistoryEntry entry})return;
        try
        {
            var data=new DataPackage{RequestedOperation=DataPackageOperation.Copy};
            data.SetText(entry.Text);Clipboard.SetContent(data);Clipboard.Flush();
            resultStatus.Text="已复制消息";
        }
        catch(Exception error){App.LogRuntimeError("复制聊天历史",error.GetType().Name+"："+error.Message);resultStatus.Text="复制失败，请重试";}
    }
    private Guid? jumpId;
    private void JumpTo(ChatHistoryEntry entry)
    {
        var records=App.Session.History.Records;
        var target=records.FirstOrDefault(item=>item.Id==entry.Id);
        if(target==null){ApplyHistoryQuery();resultStatus.Text="记录已过期";return;}
        HideHint();
        historyMode=true;
        historySplit.IsPaneOpen=false;
        jumpId=entry.Id;
        messages.ItemsSource=records;
        composer.Visibility=Visibility.Collapsed;
        latestButton.Visibility=Visibility.Visible;
        sessionStatus.Text=entry.Time.ToLocalTime().ToString("yyyy-MM-dd  HH:mm:ss")+" · 历史对话";
        Refresh();
        DispatcherQueue.TryEnqueue(()=>{
            if(!historyMode||jumpId!=entry.Id)return;
            messages.UpdateLayout();
            messages.ScrollIntoView(target,ScrollIntoViewAlignment.Leading);
        });
    }
    internal void JumpForVerification()=>JumpTo(historyResults.Single());
    internal bool LocatedForVerification=>historyMode&&jumpId!=null&&messages.Items.OfType<ChatHistoryEntry>().Any(item=>item.Id==jumpId);
    private void Refresh()
    {
        if(!historyMode)sessionStatus.Text=App.Session.Status;
        input.IsEnabled=!historyMode&&App.Session.CanSend;
        send.IsEnabled=input.IsEnabled&&!sending&&ChatInputState.ValidateMessage(input.Text)==null;
    }
    private void ShowNotice(string message,InfoBarSeverity severity=InfoBarSeverity.Warning)
    {
        notice.Message=message;notice.Severity=severity;notice.IsOpen=true;
    }
    private void RefreshPersistenceWarning()
    {
        var warning=App.Session.History.PersistenceWarning;
        if(warning!=null)ShowNotice(warning);
        else if(historyWarning!=null&&notice.Message==historyWarning)notice.IsOpen=false;
        historyWarning=warning;
    }
    private async void Send()
    {
        if(historyMode||sending||!App.Session.CanSend)return;
        var text=input.Text;
        if(ChatInputState.ValidateMessage(text) is {} error){ShowNotice(error);return;}
        sending=true;
        input.Text="";
        var clearedVersion=inputVersion;
        input.Focus(FocusState.Programmatic);
        Refresh();
        try
        {
            var scope=EnsureRecallScope();
            await App.Session.SendAsync(scope.User,text);
            inputState.FinishRecall();
            if(scope==EnsureRecallScope()&&!App.Session.History.ContainsSensitiveContent(text))inputState.Remember(text);
            if(!historyMode&&inputVersion==clearedVersion&&App.Session.History.PersistenceWarning==null)notice.IsOpen=false;
            RefreshPersistenceWarning();
        }
        catch(Exception ex)
        {
            App.LogRuntimeError("发送聊天消息",ex.GetType().Name+"："+ex.Message);
            if(inputVersion==clearedVersion&&input.Text.Length==0)
            {
                input.Text=text;
                input.SelectionStart=text.Length;
            }
            ShowNotice(ex.Message,InfoBarSeverity.Error);
        }
        finally{sending=false;Refresh();}
    }
    private async void PasteSingleLine(object sender,TextControlPasteEventArgs args)
    {
        args.Handled=true;
        try
        {
            // Read clipboard text only in response to the user's Paste gesture.
            var content=Clipboard.GetContent();if(!content.Contains(StandardDataFormats.Text))return;
            var text=await content.GetTextAsync();
            if(text.Any(character=>character is '\r' or '\n' or '\0')){ShowNotice("聊天消息仅支持单行。粘贴内容包含换行，未插入，也未发送。");return;}
            if(input.Text.Length-input.SelectionLength+text.Length>256){ShowNotice("粘贴后会超过 256 个字符，未插入。请缩短消息。");return;}
            var position=input.SelectionStart;input.SelectedText=text;input.SelectionStart=position+text.Length;input.SelectionLength=0;
        }
        catch(Exception error) when(error is System.Runtime.InteropServices.COMException or UnauthorizedAccessException or InvalidOperationException)
        {App.LogRuntimeError("读取剪贴板",error.GetType().Name+"："+error.Message);ShowNotice("无法读取此次粘贴内容，请重试。");}
    }
    private void ShowHistory(bool value)
    {
        HideHint();
        historySplit.IsPaneOpen=value;
        if(value)
        {
            ApplyHistoryQuery();
            return;
        }
        if(!historyMode)return;
        historyMode=false;jumpId=null;atBottom=true;
        composer.Visibility=Visibility.Visible;latestButton.Visibility=Visibility.Collapsed;
        messages.ItemsSource=App.Session.Messages;
        inputState.Reset();Refresh();RefreshPersistenceWarning();
        DispatcherQueue.TryEnqueue(ScrollToBottom);
    }
    private void ApplyHistoryQuery()
    {
        searchDelay.Stop();
        if(!historySplit.IsPaneOpen)return;
        try
        {
            var query=ChatHistoryQuery.ForLocalMinutes(fromDate.Date?.Date,ReadTime(fromTime),
                untilDate.Date?.Date,ReadTime(untilTime),keyword.Text);
            historyResults=query.Apply(App.Session.History.Records).Reverse().ToArray();
            historyDirty=false;
            results.ItemsSource=historyResults;
            emptyState.Visibility=historyResults.Count==0?Visibility.Visible:Visibility.Collapsed;
            if(historyResults.Count>0)results.ScrollIntoView(historyResults[0],ScrollIntoViewAlignment.Leading);
            RefreshHistoryStatus();
        }
        catch(ArgumentException error)
        {
            results.ItemsSource=historyResults=Array.Empty<ChatHistoryEntry>();
            emptyState.Visibility=Visibility.Collapsed;
            resultStatus.Text=error.Message;
        }
    }
    private void ResetFilters()
    {
        fromDate.Date=null;untilDate.Date=null;fromTime.Content="00:00";untilTime.Content="23:59";keyword.Text="";
        ApplyHistoryQuery();
    }
    private void RefreshHistoryStatus()
    {
        resultStatus.Text=$"{historyResults.Count:N0} 条结果{(historyDirty?" · 重新搜索可刷新":"")}";
        ToolTipService.SetToolTip(resultStatus,historyHelp+(App.Session.History.FilePath is {} path?"\n"+path:""));
    }
    private async Task ExportHistoryAsync()
    {
        try
        {
            ApplyHistoryQuery();
            var rows=historyResults.Reverse().ToArray();
            if(rows.Length==0){ShowNotice("当前没有可导出的对话记录。",InfoBarSeverity.Informational);return;}
            var picker=new FileSavePicker
            {
                SuggestedStartLocation=PickerLocationId.DocumentsLibrary,
                SuggestedFileName=$"MCBot-对话-{DateTime.Now:yyyyMMdd-HHmmss}",
                DefaultFileExtension=".txt"
            };
            picker.FileTypeChoices.Add("文本日志",new List<string>{".txt"});
            picker.FileTypeChoices.Add("JSON 数据",new List<string>{".json"});
            InitializeWithWindow.Initialize(picker,WindowNative.GetWindowHandle(App.Main));
            var file=await picker.PickSaveFileAsync();
            if(file==null)return;
            if(string.Equals(file.FileType,".json",StringComparison.OrdinalIgnoreCase))
            {
                var json=System.Text.Json.JsonSerializer.Serialize(rows.Select(row=>new
                {
                    timestamp=row.Time.ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss"),
                    sender=row.Sender,
                    content=row.Text,
                    outgoing=row.Outgoing,
                    server=row.ServerName
                }),new System.Text.Json.JsonSerializerOptions{WriteIndented=true});
                await FileIO.WriteTextAsync(file,json,UnicodeEncoding.Utf8);
            }
            else
            {
                var builder=new System.Text.StringBuilder();
                builder.AppendLine("MCBot 对话记录");
                builder.AppendLine($"导出时间：{DateTimeOffset.Now:yyyy-MM-dd HH:mm:ss zzz}");
                builder.AppendLine($"记录数量：{rows.Length}");
                builder.AppendLine();
                foreach(var row in rows)
                    builder.Append('[').Append(row.Time.ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss"))
                        .Append("] ").Append(row.Sender).Append("：").AppendLine(row.Text);
                await FileIO.WriteTextAsync(file,builder.ToString(),UnicodeEncoding.Utf8);
            }
            ShowNotice($"已导出 {rows.Length:N0} 条对话记录。",InfoBarSeverity.Success);
        }
        catch(Exception ex)
        {
            App.LogRuntimeError("导出对话",ex.GetType().Name+"："+ex.Message);
            ShowNotice("导出失败："+ex.Message,InfoBarSeverity.Error);
        }
    }
    private async Task ClearHistoryAsync()
    {
        var dialog=new ContentDialog
        {
            XamlRoot=XamlRoot,Title="清空本机聊天历史？",Content="这会删除本机保存的全部对话记录，并清空当前对话。此操作无法撤销。",
            PrimaryButtonText="清空历史",CloseButtonText="取消",DefaultButton=ContentDialogButton.Close
        };
        if(await dialog.ShowAsync()!=ContentDialogResult.Primary)return;
        if(App.Session.ClearHistory())
        {
            inputState.ClearRecall();
            ShowHistory(false);ShowNotice("本机聊天历史已清空。",InfoBarSeverity.Success);
        }
        else RefreshPersistenceWarning();
    }
    private void UpdateLatestButton()
    {
        if(historyMode||listScroll==null)return;
        var bottom=listScroll.ScrollableHeight-listScroll.VerticalOffset<=0.5;
        if(bottom==atBottom)return;
        atBottom=bottom;
        latestButton.Visibility=bottom?Visibility.Collapsed:Visibility.Visible;
    }
    private void ScrollToBottom()
    {
        if(historyMode)return;
        messages.UpdateLayout();if(messages.Items.Count>0)messages.ScrollIntoView(messages.Items[^1],ScrollIntoViewAlignment.Default);
        listScroll?.ChangeView(null,listScroll.ScrollableHeight,null,true);latestButton.Visibility=Visibility.Collapsed;atBottom=true;
    }
    private void GoToLatest()
    {
        if(historyMode)ShowHistory(false);
        else ScrollToBottom();
    }
    private static ScrollViewer? FindScroll(DependencyObject root)
    {
        if(root is ScrollViewer viewer)return viewer;
        for(var i=0;i<VisualTreeHelper.GetChildrenCount(root);i++)if(FindScroll(VisualTreeHelper.GetChild(root,i)) is {} result)return result;
        return null;
    }
    private static IEnumerable<RichTextBlock> LogDescendants(DependencyObject root)
    {
        if(root is RichTextBlock line)yield return line;
        for(var i=0;i<VisualTreeHelper.GetChildrenCount(root);i++)
        {
            foreach(var descendant in LogDescendants(VisualTreeHelper.GetChild(root,i)))yield return descendant;
        }
    }
    private static IEnumerable<Run> LogRuns(RichTextBlock block) => block.Blocks.OfType<Paragraph>().SelectMany(paragraph=>Runs(paragraph.Inlines));
    private static IEnumerable<Run> Runs(IEnumerable<Inline> inlines)
    {
        foreach(var inline in inlines)
        {
            if(inline is Run run)yield return run;
            else if(inline is Span span)foreach(var child in Runs(span.Inlines))yield return child;
        }
    }
    private static DataTemplate LogTemplate() => (DataTemplate)XamlReader.Load("""
            <DataTemplate xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
                <RichTextBlock FontFamily="Consolas" FontSize="14" Foreground="#D4D4D4" TextWrapping="Wrap" IsTextSelectionEnabled="True" HorizontalAlignment="Stretch" />
            </DataTemplate>
            """);
    private void RenderLogContainer(ListViewBase sender,ContainerContentChangingEventArgs args)
    {
        if(args.InRecycleQueue)
        {
            if(args.ItemContainer.ContentTemplateRoot is RichTextBlock recycled)HideHint(recycled);
            return;
        }
        if(args.ItemContainer.ContentTemplateRoot is RichTextBlock block)
        {
            RenderLogLine(block,args.Item);args.Handled=true;
        }
        else if(args.Phase==0)args.RegisterUpdateCallback(RenderLogContainer);
    }
    internal RichTextBlock RenderLogForVerification(ChatMessage message)
    {
        var line=new RichTextBlock{FontFamily=new FontFamily("Consolas"),FontSize=14,Foreground=ConsoleBrush(null),TextWrapping=TextWrapping.Wrap,IsTextSelectionEnabled=true};
        RenderLogLine(line,message);return line;
    }
    internal Task RichClickForVerification(MinecraftChatClickEvent clickEvent) => HandleChatClickAsync(clickEvent);
    internal bool VerifyLiveHover()
    {
        foreach(var line in LogDescendants(messages))
        {
            if(line.Tag is not LogLineState state || state.HoverSpans.Count==0)continue;
            var span=state.HoverSpans[0];
            ShowHint(line,state,span.Element.ContentStart.Offset,new Windows.Foundation.Point(8,8));
            var opened=hint.Visibility==Visibility.Visible&&hintText.Blocks.OfType<Paragraph>().SelectMany(p=>Runs(p.Inlines)).Select(r=>r.Text).Aggregate("",(a,b)=>a+b)==span.Document.PlainText&&hint.XamlRoot==line.XamlRoot;
            ShowHint(line,state,-1,new Windows.Foundation.Point(0,0));
            return opened&&hint.Visibility==Visibility.Collapsed;
        }
        return false;
    }
    private void HideHint(RichTextBlock? owner=null)
    {
        if(hintOwner==null || (owner!=null && owner!=hintOwner))return;
        hintOwner=null;
        hint.Visibility=Visibility.Collapsed;
        hintText.Blocks.Clear();
    }
    private void ShowHint(RichTextBlock block,LogLineState state,int offset,Windows.Foundation.Point point)
    {
        var width=hintLayer.ActualWidth;
        var height=hintLayer.ActualHeight;
        if(!block.IsLoaded||!hintLayer.IsLoaded||width<=0||height<=0){HideHint();return;}
        var hover=state.HoverSpans.FirstOrDefault(span=>offset>=span.Element.ContentStart.Offset&&offset<span.Element.ContentEnd.Offset).Document;
        if(hover is null||string.IsNullOrEmpty(hover.PlainText)){HideHint();return;}
        if(hintOwner!=block||hintText.Blocks.Count==0||string.Concat(hintText.Blocks.OfType<Paragraph>().SelectMany(p=>Runs(p.Inlines)).Select(r=>r.Text))!=hover.PlainText)
        {
            hintOwner=block;
            hintText.Blocks.Clear();
            var paragraph=new Paragraph{Margin=new Thickness(0)};
            foreach(var span in hover.Spans)
            {
                var style=span.Style??new MinecraftChatStyle();
                paragraph.Inlines.Add(new Run
                {
                    Text=span.Text,
                    Foreground=ConsoleBrush(style.Color),
                    FontWeight=style.Bold?Microsoft.UI.Text.FontWeights.Bold:Microsoft.UI.Text.FontWeights.Normal,
                    FontStyle=style.Italic?FontStyle.Italic:FontStyle.Normal,
                    TextDecorations=(style.Underlined?TextDecorations.Underline:TextDecorations.None)|(style.Strikethrough?TextDecorations.Strikethrough:TextDecorations.None)
                });
            }
            hintText.Blocks.Add(paragraph);
            hint.MaxWidth=Math.Min(width,420);
            hint.MaxHeight=height;
            hint.Visibility=Visibility.Visible;
            hint.Measure(new Windows.Foundation.Size(width,height));
        }
        var size=hint.DesiredSize;
        Canvas.SetLeft(hint,Math.Clamp(point.X+12,0,Math.Max(0,width-size.Width)));
        Canvas.SetTop(hint,point.Y+20+size.Height<=height?point.Y+20:Math.Max(0,point.Y-size.Height-8));
    }
    private void RenderLogLine(RichTextBlock block,object item)
    {
        var (text,time,rich)=item switch
        {
            ChatMessage message=>(message.Text,message.Time,message.RichText),
            ChatHistoryEntry entry=>(entry.Text,entry.Time,entry.RichText),
            _=>("",DateTimeOffset.Now,(MinecraftChatDocument?)null)
        };
        if(block.Tag is not LogLineState state)
        {
            state=new LogLineState();block.Tag=state;
            var captured=state;
            block.PointerMoved+=(_,args)=>
            {
                if(!block.IsLoaded||!hintLayer.IsLoaded||captured.HoverSpans.Count==0){HideHint();return;}
                var position=block.GetPositionFromPoint(args.GetCurrentPoint(block).Position);
                ShowHint(block,captured,position?.Offset??-1,args.GetCurrentPoint(hintLayer).Position);
            };
            block.PointerExited+=(_,_)=>HideHint(block);
            block.PointerPressed+=(_,_)=>HideHint(block);
            block.Unloaded+=(_,_)=>HideHint(block);
        }
        HideHint(block);state.Item=item;state.HoverSpans.Clear();block.Blocks.Clear();
        block.TextHighlighters.Clear();
        var paragraph=new Paragraph{Margin=new Thickness(0)};
        var prefix=time.ToLocalTime().ToString("[HH:mm:ss] ",System.Globalization.CultureInfo.InvariantCulture);
        paragraph.Inlines.Add(new Run{Text=prefix,Foreground=ConsoleBrush("gray")});
        var rawText=rich?.Spans is {Count:>0}?rich.PlainText:text;
        if(rich?.Spans is {Count:>0} spans)
        {
            foreach(var span in spans)
            {
                var style=span.Style??new MinecraftChatStyle();
                var decoration=(style.Underlined?TextDecorations.Underline:TextDecorations.None)|(style.Strikethrough?TextDecorations.Strikethrough:TextDecorations.None);
                var run=new Run
                {
                    Text=span.Text??"",Foreground=ConsoleBrush(style.Color),
                    FontWeight=style.Bold?Microsoft.UI.Text.FontWeights.Bold:Microsoft.UI.Text.FontWeights.Normal,FontStyle=style.Italic?FontStyle.Italic:FontStyle.Normal,
                    TextDecorations=decoration
                };
                Inline element=run;
                if(span.ClickEvent is {} clickEvent)
                {
                    var hyperlink=new Hyperlink{Foreground=run.Foreground,TextDecorations=decoration};hyperlink.Inlines.Add(run);
                    hyperlink.Click+=async(_,_)=>await HandleChatClickAsync(clickEvent);element=hyperlink;
                    AutomationProperties.SetHelpText(hyperlink,"交互消息。命令仅填入输入框，外部链接打开前需要确认。");
                }
                if(span.HoverDocument is {} hoverDocument)state.HoverSpans.Add((element,hoverDocument));
                else if(!string.IsNullOrWhiteSpace(span.HoverText))state.HoverSpans.Add((element,new MinecraftChatDocument([new(span.HoverText,new MinecraftChatStyle())])));
                paragraph.Inlines.Add(element);
            }
        }
        else paragraph.Inlines.Add(new Run{Text=rawText,Foreground=ConsoleBrush(null)});
        block.Blocks.Add(paragraph);
        if(item is ChatHistoryEntry hit&&hit.Id==jumpId)
        {
            var mark=new TextHighlighter{Background=ConsoleBrush("#34536A"),Foreground=ConsoleBrush("white")};
            mark.Ranges.Add(new Microsoft.UI.Xaml.Documents.TextRange{StartIndex=0,Length=prefix.Length+rawText.Length});
            block.TextHighlighters.Add(mark);
        }
        AutomationProperties.SetName(block,prefix+rawText+(rich?.IsTruncated==true?"（富文本内容已截断）":""));
        AutomationProperties.SetHelpText(block,string.Join("\n",state.HoverSpans.Select(span=>span.Document.PlainText).Distinct()));
    }
    private async Task HandleChatClickAsync(MinecraftChatClickEvent clickEvent)
    {
        var action=clickEvent.Action?.ToLowerInvariant()??"";
        var value=clickEvent.Value??"";
        try
        {
            switch(action)
            {
                case "suggest_command":
                case "run_command":
                    if(value.Any(char.IsControl)||ChatInputState.ValidateMessage(value) is not null)
                    {ShowNotice("此消息的命令为空、含控制字符或超过 256 个字符，未填入，也未发送。");return;}
                    if(historyMode)ShowHistory(false);
                    inputState.FinishRecall();
                    input.Text=value;input.SelectionStart=input.Text.Length;input.SelectionLength=0;input.Focus(FocusState.Programmatic);
                    ShowNotice("命令已填入输入框。请检查内容后自行发送，当前未发送任何消息。",InfoBarSeverity.Informational);
                    return;
                case "copy_to_clipboard":
                    if(value.Length>16384){ShowNotice("要复制的内容过长，未写入剪贴板。");return;}
                    var package=new DataPackage{RequestedOperation=DataPackageOperation.Copy};package.SetText(value);Clipboard.SetContent(package);Clipboard.Flush();
                    ShowNotice("消息中的文字已复制到剪贴板。",InfoBarSeverity.Success);
                    return;
                case "open_url":
                    if(value.Length>2048||value.Any(char.IsControl)||!Uri.TryCreate(value,UriKind.Absolute,out var uri)||
                        (uri.Scheme!=Uri.UriSchemeHttp&&uri.Scheme!=Uri.UriSchemeHttps)||!string.IsNullOrEmpty(uri.UserInfo))
                    {ShowNotice("仅支持有效的 HTTP 或 HTTPS 链接，链接中不能包含登录凭据。");return;}
                    if(linkDialogOpen)return;
                    linkDialogOpen=true;
                    try
                    {
                        var body=Ui.Column(8);body.Children.Add(Ui.Text("此地址来自聊天消息。请确认域名及完整地址后再打开。"));
                        var address=Ui.Text(uri.AbsoluteUri);address.IsTextSelectionEnabled=true;body.Children.Add(address);
                        var dialog=new ContentDialog{XamlRoot=XamlRoot,Title="打开外部链接？",Content=body,PrimaryButtonText="打开链接",CloseButtonText="取消",DefaultButton=ContentDialogButton.Close};
                        if(await dialog.ShowAsync()!=ContentDialogResult.Primary)return;
                        if(!await global::Windows.System.Launcher.LaunchUriAsync(uri))ShowNotice("Windows 未能打开此链接。");
                    }
                    finally{linkDialogOpen=false;}
                    return;
                default:
                    ShowNotice("此聊天消息的点击操作暂不支持。未执行任何操作。",InfoBarSeverity.Informational);
                    return;
            }
        }
        catch(Exception error) when(error is System.Runtime.InteropServices.COMException or UnauthorizedAccessException or InvalidOperationException or ArgumentException)
        {App.LogRuntimeError("聊天消息交互",error.GetType().Name+"："+error.Message);ShowNotice("未能完成此次消息交互。没有自动发送消息。");}
    }
    private static SolidColorBrush ConsoleBrush(string? name)
    {
        var color=name?.ToLowerInvariant() switch
        {
            "black"=>"#000000","dark_blue"=>"#0000AA","dark_green"=>"#00AA00","dark_aqua"=>"#00AAAA",
            "dark_red"=>"#AA0000","dark_purple"=>"#AA00AA","gold"=>"#FFAA00","gray"=>"#AAAAAA",
            "dark_gray"=>"#555555","blue"=>"#5555FF","green"=>"#55FF55","aqua"=>"#55FFFF",
            "red"=>"#FF5555","light_purple"=>"#FF55FF","yellow"=>"#FFFF55","white"=>"#FFFFFF",
            _=>name is {Length:7}&&name[0]=='#'?name:"#D4D4D4"
        };
        if(color.Length==7&&color[0]=='#'&&
            byte.TryParse(color.AsSpan(1,2),System.Globalization.NumberStyles.HexNumber,null,out var red)&&
            byte.TryParse(color.AsSpan(3,2),System.Globalization.NumberStyles.HexNumber,null,out var green)&&
            byte.TryParse(color.AsSpan(5,2),System.Globalization.NumberStyles.HexNumber,null,out var blue))
            return new SolidColorBrush(Windows.UI.Color.FromArgb(255,red,green,blue));
        return new SolidColorBrush(Windows.UI.Color.FromArgb(255,212,212,212));
    }
}
