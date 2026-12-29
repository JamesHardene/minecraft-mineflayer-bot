using System.Text.Json;
using MCBot.Views;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Automation.Provider;
using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;
using Windows.Graphics;

namespace MCBot;

public sealed partial class MainWindow
{
    private sealed record ToggleMeasurement(string Scenario,string Name,bool IsOn,double ExpectedRight,double TrackRight,double Delta,double ControlWidth,double TrackWidth,bool Passed);

    private async Task VerifyToggleLayoutAsync(string directory,Action<string,bool,string?> check)
    {
        const double tolerance=1;
        var measurements=new List<ToggleMeasurement>();
        var initialPaneOpen=Nav.IsPaneOpen;
        var scale=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this))/96d;
        async Task VerifyPageAsync(string page,string scenario,bool? paneOpen=null)
        {
            NavigateTo(page);
            if(paneOpen is {} open) Nav.IsPaneOpen=open;
            if(ContentFrame.Content is ISettingsHost host)
                host.Settings.Reveal(Core.Schema.All.First(s=>s.Page==page&&s.Advanced).Key);
            await Task.Delay(600);
            Root.UpdateLayout();
            var rows=Descendants(ContentFrame).OfType<SettingRow>().Where(r=>r.ActualHeight>0).ToArray();
            var switches=rows.SelectMany(row=>new[]{row.Editor}.Concat(Descendants(row.Editor).OfType<FrameworkElement>()).OfType<ToggleSwitch>().Select(toggle=>(row,toggle))).ToArray();
            var original=switches.ToDictionary(pair=>pair.toggle,pair=>pair.toggle.IsOn);
            var before=measurements.Count;
            try
            {
                foreach(var isOn in new[]{false,true})
                {
                    foreach(var pair in switches) pair.toggle.IsOn=isOn;
                    await Task.Delay(150);
                    Root.UpdateLayout();
                    foreach(var (row,toggle) in switches)
                    {
                        var name=AutomationProperties.GetName(toggle);
                        check($"Toggle accessible name {scenario} {name} {isOn}",!string.IsNullOrWhiteSpace(name),null);
                        check($"No redundant toggle state text {scenario} {name} {isOn}",string.IsNullOrEmpty(toggle.OnContent?.ToString())&&string.IsNullOrEmpty(toggle.OffContent?.ToString()),null);
                        var peer=FrameworkElementAutomationPeer.CreatePeerForElement(toggle);
                        var provider=peer?.GetPattern(PatternInterface.Toggle) as IToggleProvider;
                        check($"Native toggle accessibility {scenario} {name} {isOn}",provider!=null&&provider.ToggleState==(toggle.IsOn?ToggleState.On:ToggleState.Off),null);
                        var track=Descendants(toggle).OfType<FrameworkElement>().FirstOrDefault(e=>e.Name=="OuterBorder");
                        check($"Native toggle track exists {scenario} {name} {isOn}",track is {ActualWidth:>0},null);
                        if(track==null) continue;
                        var expected=row.ActualWidth-row.Padding.Right;
                        var right=track.TransformToVisual(row).TransformPoint(new Point(track.ActualWidth,0)).X;
                        var delta=right-expected;
                        measurements.Add(new(scenario,name,toggle.IsOn,expected,right,delta,toggle.ActualWidth,track.ActualWidth,Math.Abs(delta)<=tolerance));
                    }
                }
            }
            finally
            {
                foreach(var (toggle,isOn) in original) toggle.IsOn=isOn;
                await Task.Delay(100);
            }
            var samples=measurements.Skip(before).ToArray();
            check($"Visible toggle tracks right aligned {scenario}",samples.Length>0&&samples.All(s=>s.Passed),$"{samples.Length} samples, max {(samples.Length==0?0:samples.Max(s=>Math.Abs(s.Delta))):0.000} effective px");
        }
        foreach(var theme in new[]{ElementTheme.Dark,ElementTheme.Light})
        foreach(var width in new[]{1220,800,600})
        {
            SetTheme(theme);
            AppWindow.Resize(new SizeInt32((int)(width*scale),(int)(800*scale)));
            await Task.Delay(250);
            foreach(var page in new[]{"配置","AI"})
                await VerifyPageAsync(page,$"{theme}-{width}-{page}");
        }
        if(AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.Maximize();
            await Task.Delay(650);
            check("Toggle regression uses actual maximized presenter",presenter.State==OverlappedPresenterState.Maximized,null);
            foreach(var theme in new[]{ElementTheme.Dark,ElementTheme.Light})
            foreach(var open in new[]{true,false})
            {
                SetTheme(theme);
                foreach(var page in new[]{"配置","AI"})
                    await VerifyPageAsync(page,$"{theme}-Maximized-Pane{(open?"Open":"Closed")}-{page}",open);
                check($"Maximized toggle pane state {theme} {open}",Nav.IsPaneOpen==open,null);
            }
            presenter.Restore();
            await Task.Delay(500);
        }
        else check("Toggle regression has an overlapped window presenter",false,null);
        File.WriteAllText(Path.Combine(directory,"toggle-layout.json"),JsonSerializer.Serialize(new
        {
            method="Native OuterBorder track right edge measured relative to its containing SettingRow padding. Default template, both states and native TogglePattern checked across restored widths and actual maximized windows with pane open and closed.",
            dpi=96*scale,toleranceEffectivePixels=tolerance,measurements
        },new JsonSerializerOptions{WriteIndented=true}));
        SetTheme(ElementTheme.Dark);
        AppWindow.Resize(new SizeInt32((int)(1220*scale),(int)(800*scale)));
        NavigateTo("主页");
        Nav.IsPaneOpen=initialPaneOpen;
        await Task.Delay(500);
    }
}
