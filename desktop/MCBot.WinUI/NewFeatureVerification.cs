using MCBot.Core;
using MCBot.Services;
using MCBot.Views;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using System.Text.Json;
using Windows.Graphics;

namespace MCBot;

public sealed partial class MainWindow
{
    private async Task VerifyNewFeaturesAsync(string directory,Action<string,bool,string?> check)
    {
        var originalTheme=Root.RequestedTheme;var originalPage=CurrentPage;var originalSize=AppWindow.Size;
        var setupCompletedBeforePreview=App.SetupState.Completed;
        try
        {
            var scale=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this))/96d;
            var fixture=new SetupDraft{Host="demo.example.test",Port="25565",Version="auto",Username="DemoBot"};
            foreach(var (theme,width) in new[]{(ElementTheme.Dark,1220),(ElementTheme.Light,600)})
            {
                SetTheme(theme);AppWindow.Resize(new SizeInt32((int)(width*scale),(int)(720*scale)));await Task.Delay(300);
                var dialog=new FirstRunSetupDialog(Root.XamlRoot,true);
                dialog.FillForVerification(fixture);
                var showing=dialog.ShowAsync();await Task.Delay(350);
                try
                {
                    check($"Setup inherits root theme {theme}",dialog.ActualTheme==Root.ActualTheme,null);
                    check($"Setup valid fields {theme}",dialog.ValidateForVerification()==null,null);
                    for(var step=0;step<3;step++)
                    {
                        dialog.ShowStepForVerification(step);await Task.Delay(150);dialog.UpdateLayout();
                        check($"Setup step fits root {theme} {step+1}",dialog.ActualWidth>0&&dialog.ActualHeight>0&&dialog.ActualWidth<=Root.ActualWidth+1&&dialog.ActualHeight<=Root.ActualHeight+1,null);
                        await SaveRenderAsync(dialog,Path.Combine(directory,$"setup-{theme.ToString().ToLowerInvariant()}-{step+1}.png"));
                    }
                }
                finally{dialog.Hide();await showing;}
            }
            check("Setup preview cancellation does not change completion state",App.SetupState.Completed==setupCompletedBeforePreview,null);
            var secretPath=Path.Combine(directory,"crypto-fixture","password.json");
            var credential="verification-"+Guid.NewGuid().ToString("N");
            var secret=new LoginPasswordStore(secretPath,new WindowsPasswordProtector());
            var saved=await secret.SaveAsync(credential);
            check("Windows current-user password protection saves",saved==null,saved);
            var restored=new LoginPasswordStore(secretPath,new WindowsPasswordProtector());await restored.LoadAsync();
            check("Windows current-user password protection restores",saved==null&&restored.Value==credential&&restored.PersistenceWarning==null,restored.PersistenceWarning);
            check("Password plaintext absent from saved envelope",saved==null&&!File.ReadAllText(secretPath).Contains(credential),null);
            await secret.SaveAsync("");
            check("Windows saved password can be cleared",secret.Value.Length==0,null);
            NavigateTo("配置");await Task.Delay(200);
            fixture.Password="";
            var savingDialog=new FirstRunSetupDialog(Root.XamlRoot);
            savingDialog.FillForVerification(fixture);
            var savingOperation=savingDialog.ShowAsync().AsTask();await Task.Delay(250);
            try
            {
                savingDialog.InvokePrimaryForVerification();await Task.Delay(150);
                check("Setup native primary advances to robot step",savingDialog.StepForVerification==1,null);
                savingDialog.InvokePrimaryForVerification();await Task.Delay(150);
                check("Setup native primary advances to confirmation",savingDialog.StepForVerification==2,null);
                savingDialog.InvokePrimaryForVerification();
                await savingOperation.WaitAsync(TimeSpan.FromSeconds(10));
                check("Setup saves through native primary button",savingDialog.Saved&&App.SetupState.Completed&&App.Settings.Get("MC_HOST")==fixture.Host,null);
            }
            finally{if(!savingOperation.IsCompleted){savingDialog.Hide();await savingOperation;}}
            var config=(ISettingsHost)ContentFrame.Content;
            check("Setup synchronizes cached text editor",((TextBox)config.Settings.Editor("MC_HOST")).Text==fixture.Host,null);
            check("Setup synchronizes cached version editor",((ComboBox)config.Settings.Editor("MC_VERSION")).SelectedItem is Choice{Value:"auto"},null);
            var passwordEditor=Descendants(config.Settings).OfType<PasswordBox>().Single(box=>AutomationProperties.GetAutomationId(box)=="MC_LOGIN_PASSWORD");
            check("Login has a single password label and no auth picker",AutomationProperties.GetName(passwordEditor)=="登录密码"&&
                !Schema.All.Any(s=>s.Key=="MC_AUTH"||s.Description.Contains("插件")),null);
            var blocker=Path.Combine(directory,"login-password.json.tmp");Directory.CreateDirectory(blocker);
            var unsaved="draft-"+Guid.NewGuid().ToString("N");
            try
            {
                passwordEditor.Password=unsaved;
                var failed=await config.Settings.PersistLoginPasswordForVerification!();
                check("Password editor reports failed save",failed!=null&&App.LoginPassword.Value!=unsaved,null);
                NavigateTo("关于");await Task.Delay(120);NavigateTo("配置");await Task.Delay(120);
                check("Password editor retains draft after failed save and navigation",passwordEditor.Password==unsaved,null);
            }
            finally{Directory.Delete(blocker);}
            var flushed=await App.FlushPendingEditsAsync();
            check("Pending password draft flushes before exit",flushed==null&&App.LoginPassword.Value==unsaved,null);
            passwordEditor.Password="";await App.FlushPendingEditsAsync();
            SettingsNotice.IsOpen=false;
            AppWindow.Resize(new SizeInt32((int)(1220*scale),(int)(800*scale)));
            NavigateTo("主页");await Task.Delay(280);
            var previousName=App.Settings.Get("MC_SERVER_NAME");
            App.Settings.Set("MC_SERVER_NAME","测试服务器");
            var homeLabels=Descendants(ContentFrame).OfType<TextBlock>().Select(t=>t.Text).ToArray();
            check("Home displays configured server title and original address",homeLabels.Contains("测试服务器")&&homeLabels.Contains(fixture.Host)&&!homeLabels.Contains("机器人状态、运行信息与 AI 服务指标。"),null);
            var home=(HomePage)ContentFrame.Content;
            var players=Descendants(home).OfType<Button>().Single(b=>AutomationProperties.GetAutomationId(b)=="OnlinePlayers");
            check("Offline roster unavailable",!players.IsEnabled,null);
            home.RenderServerStats(JsonSerializer.SerializeToElement(new{status="online",latencyMs=32,onlinePlayers=3,maxPlayers=20,visiblePlayers=new[]{"Alex","DemoBot","Steve"}}));
            await Task.Delay(220);
            check("Home header shows latency and capacity",players.IsEnabled&&new[]{"32 ms","3 / 20"}.All(value=>Descendants(home).OfType<TextBlock>().Any(t=>t.Text==value)),null);
            await SaveOwnWindowAsync(Path.Combine(directory,"home-server-title.png"));
            var flyout=(Flyout)players.Flyout;
            flyout.ShowAt(players);
            await Task.Delay(340);
            var playerList=Descendants((FrameworkElement)flyout.Content).OfType<ListView>().Single();
            check("Native roster flyout lists players",flyout.IsOpen&&playerList.Items.Count==3&&playerList.Items[0].ToString()=="Alex",null);
            await SaveOwnWindowAsync(Path.Combine(directory,"home-players.png"));
            home.RenderServerStats(JsonSerializer.SerializeToElement(new{status="online",onlinePlayers=1,visiblePlayers=new[]{"DemoBot"}}));
            check("Open roster refreshes without a fabricated capacity",playerList.Items.Count==1&&Descendants(players).OfType<TextBlock>().Any(t=>t.Text=="1 / —"),null);
            home.RenderServerStats(null);await Task.Delay(250);
            check("Disconnect closes and empties roster",!flyout.IsOpen&&!players.IsEnabled&&playerList.Items.Count==0,null);
            Button Power(string name)=>Descendants(home).OfType<Button>().Single(b=>AutomationProperties.GetName(b)==name);
            var start=Power("打开");var restart=Power("重启");var stop=Power("停止");
            check("Home has a square restart icon to the left of Stop",restart.Content is FontIcon &&
                restart.ActualWidth>0&&Math.Abs(restart.ActualWidth-stop.ActualHeight)<1&&
                Math.Abs(restart.ActualHeight-stop.ActualHeight)<1&&restart.ActualOffset.X<stop.ActualOffset.X,null);
            var restarting=home.RunActionAsync(restart);
            check("Restart prevents overlapping commands",!restart.IsEnabled&&!stop.IsEnabled&&!start.IsEnabled,null);
            await restarting;
            check("Restart restores running controls",App.Session.Running&&restart.IsEnabled&&stop.IsEnabled&&start.Visibility==Visibility.Collapsed,null);
            await home.RunActionAsync(stop);
            check("Stopped state offers only Open",start.Visibility==Visibility.Visible&&start.IsEnabled&&restart.Visibility==Visibility.Collapsed&&stop.Visibility==Visibility.Collapsed,null);
            SetTheme(ElementTheme.Dark);
            await Task.Delay(500);
            var stopped=JsonSerializer.SerializeToElement(new {status="stopped",haltedOnKick=true,autoReconnect=false,kickedReason="玩家 DemoBot 已经在线了!",reconnectCount=0,disconnectedAt=DateTimeOffset.Now});
            home.RenderControls(stopped,false,"被服务器踢出，已停止");
            Root.UpdateLayout();
            var warning=Descendants(home).OfType<InfoBar>().Single();
            check("Stopped kick shows reason and count",warning.IsOpen&&Descendants(warning).OfType<TextBlock>().Any(t=>t.Text.Contains("DemoBot"))&&
                Descendants(warning).OfType<TextBlock>().Any(t=>t.Text.Contains("已尝试重连 0 次")),null);
            await Task.Delay(130);
            await SaveOwnWindowAsync(Path.Combine(directory,"home-kick.png"));
            await home.RunActionAsync(start);
            check("Manual start clears old kick",App.Session.Running&&!warning.IsOpen&&warning.Visibility==Visibility.Collapsed,null);
            var retry=JsonSerializer.SerializeToElement(new {status="reconnecting",kickedReason="服务器维护中",reconnectCount=2,disconnectedAt=DateTimeOffset.Now,nextReconnectAt=DateTimeOffset.Now.AddSeconds(15)});
            home.RenderControls(retry,true,"正在重连");
            Root.UpdateLayout();
            check("Retry shows schedule and running actions",warning.IsOpen&&stop.Visibility==Visibility.Visible&&Descendants(warning).OfType<TextBlock>().Any(t=>t.Text.Contains("秒后")),null);
            await Task.Delay(130);
            await SaveOwnWindowAsync(Path.Combine(directory,"home-reconnecting.png"));
            home.RenderControls(null,true,App.Session.Status);
            SetTheme(ElementTheme.Light);
            App.Settings.Set("MC_SERVER_NAME",previousName);
            NavigateTo("AI");await Task.Delay(300);
            var aiSettings=((ISettingsHost)ContentFrame.Content).Settings;
            var wikiModes=(ComboBox)aiSettings.Editor("MC_AI_WIKI_MODE");
            aiSettings.Reveal("MC_AI_WIKI_MODE");await Task.Delay(400);
            wikiModes.IsDropDownOpen=true;await Task.Delay(300);
            check("All five Wiki modes have native tooltips",wikiModes.IsDropDownOpen&&wikiModes.Items.Count==5&&
                wikiModes.Items.OfType<ComboBoxItem>().All(item=>ToolTipService.GetToolTip(item)!=null&&AutomationProperties.GetHelpText(item).Length>10),null);
            wikiModes.IsDropDownOpen=false;
            wikiModes.SelectedIndex=3;
            check("Wiki prefix selection saved",App.Settings.Get("MC_AI_WIKI_MODE")=="prefix",null);
            wikiModes.SelectedIndex=0;
            SettingsNotice.IsOpen=false;
            aiSettings.Reveal("MC_AI_API_URL");await Task.Delay(400);
            check("AI endpoint has a required input hint",aiSettings.Editor("MC_AI_API_URL") is TextBox { PlaceholderText:"请输入 API 地址" },null);
            foreach(var id in new[]{"TestAi","TestWiki"})
                check(id+" native button available",Descendants(aiSettings).OfType<Button>().Any(b=>AutomationProperties.GetAutomationId(b)==id&&b.IsEnabled&&b.ActualWidth>0),null);
            await SaveOwnWindowAsync(Path.Combine(directory,"ai-test-controls.png"));
            aiSettings.Reveal("MC_AI_WIKI_BASE_URL");await Task.Delay(650);
            await SaveOwnWindowAsync(Path.Combine(directory,"wiki-test-controls.png"));
            NavigateTo("关于");await Task.Delay(300);
            var about=Descendants(ContentFrame).OfType<SettingRow>().ToArray();
            var programLog=about.FirstOrDefault(row=>row.Title=="程序日志");
            check("About opens the application runtime log",programLog?.Editor is Button logButton&&
                AutomationProperties.GetName(logButton)=="打开程序日志"&&ToolTipService.GetToolTip(logButton)?.ToString()==App.RuntimeLogFilePath,null);
            var delete=about.Last().Editor as Button;
            check("About ends with red reset button and no duplicate links",delete?.Background is SolidColorBrush brush&&brush.Color.R>brush.Color.G&&
                AutomationProperties.GetName(delete)=="删除所有数据"&&!about.Any(r=>r.Title is "运行后端" or "常用信息引导")&&
                !Descendants(ContentFrame).OfType<HyperlinkButton>().Any(b=>b.Content?.ToString()=="打开发布页面"),null);
            var aboutScroll=(ScrollViewer)((AboutPage)ContentFrame.Content).Content;
            aboutScroll.ChangeView(null,aboutScroll.ScrollableHeight,null,true);
            await Task.Delay(300);
            await SaveOwnWindowAsync(Path.Combine(directory,"about-reset.png"));
            var confirm=AboutPage.ResetConfirmation(Root.XamlRoot);
            var operation=confirm.ShowAsync();
            await Task.Delay(320);
            await SaveOwnWindowAsync(Path.Combine(directory,"reset-confirmation.png"));
            confirm.Hide();
            check("Reset confirmation defaults to cancel and leaves setup intact",await operation!=ContentDialogResult.Primary&&
                confirm.DefaultButton==ContentDialogButton.Close&&App.SetupState.Completed&&App.Settings.Get("MC_HOST")==fixture.Host,null);
            AppWindow.Resize(new SizeInt32((int)(600*scale),(int)(720*scale)));
            var sessionCount=App.Session.Messages.Count;
            NavigateTo("对话");await Task.Delay(250);
            var chat=(ChatPage)ContentFrame.Content;
            var historyQueryToken="历史查询验证"+Guid.NewGuid().ToString("N");
            chat.SendForVerification(historyQueryToken);
            check("Single-line chat send works",App.Session.Messages.Count==sessionCount+1,null);
            var sent=App.Session.Messages.Count;
            chat.SendForVerification("first\nsecond");
            check("Embedded line break does not send",App.Session.Messages.Count==sent,null);
            await Task.Delay(300);
            await SaveOwnWindowAsync(Path.Combine(directory,"chat-current.png"));
            var consoleStatus=JsonSerializer.SerializeToElement(chat.ConsoleVerificationStatus);
            check("Chat console uses timestamped text instead of sender bubbles",consoleStatus.GetProperty("consoleMode").GetBoolean()&&
                !consoleStatus.GetProperty("hasSenderFilter").GetBoolean(),null);
            var sample=App.Session.Messages.FirstOrDefault(message=>message.RichText?.Spans.Any(span=>span.ClickEvent!=null)==true);
            var rendered=sample==null?null:chat.RenderLogForVerification(sample);
            var pluginDoc=MinecraftChatParser.Parse("""{"translate":"%s","with":[{"text":"[","extra":[{"text":"下界","color":"red"},{"text":"] [鸽子] <Sudo> hi"}]}]}""");
            var pluginMessage=new ChatMessage("server","[下界] [鸽子] <Sudo> hi",DateTimeOffset.Now,false){RichText=pluginDoc};
            var pluginRuns=chat.RenderLogForVerification(pluginMessage).Blocks.OfType<Paragraph>().SelectMany(p=>p.Inlines).OfType<Run>().ToArray();
            check("Plugin chat renders only timestamp and formatted colored body",string.Concat(pluginRuns.Select(r=>r.Text))==$"[{pluginMessage.Timestamp}] {pluginMessage.Text}"&&
                pluginRuns.Any(r=>r.Text=="下界"&&r.Foreground is SolidColorBrush red&&red.Color==Windows.UI.Color.FromArgb(255,255,85,85)),null);
            check("Live rich chat hover opens and clears inside the current visual tree",chat.VerifyLiveHover(),null);
            check("Chat console displays colored Minecraft spans and an interactive link",rendered?.Blocks.OfType<Paragraph>().SelectMany(paragraph=>paragraph.Inlines).OfType<Hyperlink>().Any()==true&&
                rendered.Blocks.OfType<Paragraph>().SelectMany(paragraph=>paragraph.Inlines).OfType<Run>().Any(run=>run.Foreground is SolidColorBrush brush&&brush.Color!=Windows.UI.Color.FromArgb(255,212,212,212)),null);
            chat.ShowHistoryForVerification();
            check("History uses a flush opaque surface",Descendants(chat).OfType<SplitView>().Single().Pane is Border { Background:SolidColorBrush{Color.A:255,Opacity:1},CornerRadius.TopLeft:0 },null);
            chat.SetHistoryPaneForVerification(false);
            check("Chat messages contain no avatars",!Descendants(chat).OfType<PersonPicture>().Any(),null);
            check("Chat does not repeat server labels",!Descendants(chat).OfType<TextBlock>().Any(text=>text.Text==fixture.Host||text.Text=="青屿生存服"),null);
            var beforeClick=App.Session.Messages.Count;
            await chat.RichClickForVerification(new MinecraftChatClickEvent("run_command","/confirm"));
            check("Minecraft run-command click only fills input",chat.InputTextForVerification=="/confirm"&&App.Session.Messages.Count==beforeClick,null);
            chat.ClearInputForVerification();
            await chat.RichClickForVerification(new MinecraftChatClickEvent("suggest_command","/confirm"));
            check("Minecraft suggest-command click does not send",chat.InputTextForVerification=="/confirm"&&App.Session.Messages.Count==beforeClick,null);
            chat.ClearInputForVerification();
            ShowSettingsNotice(true,"配置已保存。");
            await Task.Delay(400);
            check("Notification finishes at bottom right",SettingsNotice.IsOpen&&
                (SettingsNotice.RenderTransform is not TranslateTransform shift || Math.Abs(shift.X)<1),null);
            SettingsNotice.IsOpen=false;
            for(var i=0;i<60;i++)App.Session.Messages.Add(new("server",$"滚动验证 {i}",DateTimeOffset.Now,false));
            await Task.Delay(350);
            chat.ScrollUpForVerification();await Task.Delay(200);
            check("Latest appears after scrolling one line without incoming messages",chat.LatestVisibleForVerification,null);
            chat.LatestForVerification();await Task.Delay(200);
            check("Latest hides at live bottom",!chat.LatestVisibleForVerification&&chat.LastMessageHasLayout,null);
            var liveWidth=JsonSerializer.SerializeToElement(chat.HistoryVerificationStatus).GetProperty("messageWidth").GetDouble();
            chat.ShowHistoryForVerification();
            var today=DateTime.Today;
            chat.SetHistoryFiltersForVerification(today,TimeSpan.Zero,today,new TimeSpan(23,59,0),historyQueryToken);
            check("History UI combines time range and content keyword",chat.HistoryResultCount==1,null);
            chat.JumpForVerification();await Task.Delay(200);
            check("Locate a search result in the unfiltered conversation",chat.LocatedForVerification,null);
            check("Latest visible at history result",chat.LatestVisibleForVerification,null);
            chat.LatestForVerification();await Task.Delay(300);
            check("Latest restores live chat",!chat.HistoryModeForVerification&&!chat.LatestVisibleForVerification&&chat.LastMessageHasLayout,null);
            chat.ShowHistoryForVerification();
            await Task.Delay(350);
            check("Overlay preserves chat width",Math.Abs(JsonSerializer.SerializeToElement(chat.HistoryVerificationStatus).GetProperty("messageWidth").GetDouble()-liveWidth)<1,null);
            chat.SetHistoryFiltersForVerification(null,TimeSpan.Zero,null,TimeSpan.Zero,"no-match-"+Guid.NewGuid().ToString("N"));
            check("History UI displays empty result",chat.HistoryResultCount==0,null);
            chat.SetHistoryFiltersForVerification(null,TimeSpan.Zero,null,new TimeSpan(23,59,0),null);
            check("History UI can reset filters",chat.HistoryResultCount==App.Session.History.Count,null);
            var measurements=new List<object>();
            foreach(var (width,height) in new[]{(1220,800),(800,720),(600,480)})
            {
                SetTheme(width==800?ElementTheme.Light:ElementTheme.Dark);
                AppWindow.Resize(new SizeInt32((int)(width*scale),(int)(height*scale)));await Task.Delay(350);
                chat.SetHistoryPaneForVerification(true);await Task.Delay(550);Root.UpdateLayout();
                var status=chat.HistoryVerificationStatus;
                var data=JsonSerializer.SerializeToElement(status);
                check($"History pane opens on right {width}",data.GetProperty("paneOpen").GetBoolean()&&data.GetProperty("panePlacement").GetString()=="Right",null);
                check($"History overlays full page at right edge {width}",data.GetProperty("paneMode").GetString()=="Overlay"&&chat.HistoryFitsPageForVerification,null);
                check($"Search results visible {width}",data.GetProperty("resultsHeight").GetDouble()>60,null);
                check($"History results retain visible space {width}x{height}",data.GetProperty("messageHeight").GetDouble()>80,null);
                check($"History filters remain reachable {width}x{height}",data.GetProperty("filtersHeight").GetDouble()>0,null);
                check($"History time controls fit pane {width}",data.GetProperty("fromTimeWidth").GetDouble()<=data.GetProperty("filtersViewportWidth").GetDouble()+1&&data.GetProperty("untilTimeWidth").GetDouble()<=data.GetProperty("filtersViewportWidth").GetDouble()+1,null);
                measurements.Add(new{width,height,status});
                await SaveOwnWindowAsync(Path.Combine(directory,$"history-{width}x{height}.png"));
                if(width!=600)
                {
                    var time=Descendants(chat).OfType<Button>().Single(b=>AutomationProperties.GetName(b)=="历史结束时间");
                    time.Flyout.ShowAt(time);
                    try
                    {
                        await Task.Delay(400);
                        var highlight=VisualTreeHelper.GetOpenPopupsForXamlRoot(Root.XamlRoot)
                            .SelectMany(p=>Descendants(p.Child)).OfType<Grid>().FirstOrDefault(g=>g.Name=="HighlightRect");
                        var color=(highlight?.Background as SolidColorBrush)?.Color;
                        check($"Time selection follows theme {Root.ActualTheme}",color is {} c && c.R==c.G && c.G==c.B &&
                            (Root.ActualTheme==ElementTheme.Dark?c.R<128:c.R>128),color?.ToString());
                    }
                    finally{time.Flyout.Hide();await Task.Delay(250);}
                }
            }
            chat.SetHistoryPaneForVerification(false);await Task.Delay(200);
            check("History pane can collapse",!JsonSerializer.SerializeToElement(chat.HistoryVerificationStatus).GetProperty("paneOpen").GetBoolean(),null);
            await SaveOwnWindowAsync(Path.Combine(directory,"history-pane-collapsed.png"));
            File.WriteAllText(Path.Combine(directory,"history-layout.json"),JsonSerializer.Serialize(measurements,new JsonSerializerOptions{WriteIndented=true}));
            chat.ShowHistoryForVerification(false);
            check("History UI returns to live composer",chat.SendingEnabled==false,null);
        }
        finally
        {
            SetTheme(originalTheme);AppWindow.Resize(originalSize);NavigateTo(originalPage);await Task.Delay(200);
        }
    }
}
