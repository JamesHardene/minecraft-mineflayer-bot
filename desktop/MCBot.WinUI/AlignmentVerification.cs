using System.Text.Json;
using MCBot.Views;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;
using Windows.Graphics;

namespace MCBot;

public sealed partial class MainWindow
{
    private sealed record AlignmentMeasurement(string Scenario,string Element,string Part,double ExpectedCenter,double ActualCenter,double Delta,bool Passed);

    private async Task VerifyAlignmentAsync(string directory,Action<string,bool,string?> check)
    {
        const double tolerance=1; // Effective pixels. Allows layout rounding at 125% DPI.
        var measurements=new List<AlignmentMeasurement>();
        var coverage=new List<object>();
        var scale=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this))/96d;

        void Measure(string scenario,string element,string part,FrameworkElement target,UIElement relativeTo,double expected)
        {
            var point=target.TransformToVisual(relativeTo).TransformPoint(new Point(0,0));
            var center=point.Y+target.ActualHeight/2;
            var delta=center-expected;
            measurements.Add(new(scenario,element,part,expected,center,delta,target.ActualHeight>0&&Math.Abs(delta)<=tolerance));
        }
        foreach(var theme in new[]{ElementTheme.Dark,ElementTheme.Light})
        foreach(var width in new[]{1220,800,600})
        {
            SetTheme(theme);
            AppWindow.Resize(new SizeInt32((int)(width*scale),(int)(800*scale)));
            await Task.Delay(250);
            foreach(var page in new[]{"主页","配置","AI","对话","关于"})
            {
                NavigateTo(page);
                if(ContentFrame.Content is ISettingsHost host)
                {
                    var key=Core.Schema.All.First(s=>s.Page==page&&s.Advanced).Key;
                    host.Settings.Reveal(key);
                }
                await Task.Delay(700);
                Root.UpdateLayout();
                var scenario=$"{theme}-{width}-{page}";
                var before=measurements.Count;
                var rows=Descendants(ContentFrame).OfType<SettingRow>().Where(r=>r.ActualHeight>0).ToArray();
                foreach(var row in rows)
                {
                    var labelCenter=row.IsCompact
                        ?row.Padding.Top+row.RowDefinitions[0].ActualHeight/2
                        :(row.ActualHeight+row.Padding.Top-row.Padding.Bottom)/2;
                    var editorCenter=row.IsCompact
                        ?row.Padding.Top+row.RowDefinitions[0].ActualHeight+row.RowSpacing+row.RowDefinitions[1].ActualHeight/2
                        :labelCenter;
                    Measure(scenario,row.Title,"标签组",row.Labels,row,labelCenter);
                    Measure(scenario,row.Title,"控件",row.Editor,row,editorCenter);
                    if(row.LeadingIcon is {} icon) Measure(scenario,row.Title,"图标",icon,row,labelCenter);
                    foreach(var toggle in new[]{row.Editor}.Concat(Descendants(row.Editor).OfType<FrameworkElement>()).OfType<ToggleSwitch>())
                    {
                        if(Descendants(toggle).OfType<FrameworkElement>().FirstOrDefault(e=>e.Name=="OuterBorder") is {} track)
                            Measure(scenario,row.Title,"原生开关轨道",track,row,editorCenter);
                    }
                    if(!row.IsCompact)
                        check($"No unused row gap {scenario} {row.Title}",row.RowSpacing==0&&row.RowDefinitions[1].ActualHeight==0,null);
                }
                foreach(var button in Descendants(ContentFrame).OfType<Button>())
                {
                    if(button.Content is not StackPanel panel||panel.Orientation!=Orientation.Horizontal||panel.ActualHeight==0) continue;
                    var name=AutomationProperties.GetName(button);
                    var center=(button.ActualHeight+button.Padding.Top-button.Padding.Bottom+button.BorderThickness.Top-button.BorderThickness.Bottom)/2;
                    Measure(scenario,name,"按钮内容",panel,button,center);
                    foreach(var child in panel.Children.OfType<FrameworkElement>())
                        Measure(scenario,name,child.GetType().Name,child,panel,panel.ActualHeight/2);
                }
                foreach(var container in Descendants(ContentFrame).OfType<FrameworkElement>())
                {
                    if(container.Tag is not VerticalAlignmentGroup group) continue;
                    foreach(var elements in group.Elements.GroupBy(e=>container is Grid?Grid.GetRow(e):0))
                    {
                        var first=elements.First();
                        var firstPoint=first.TransformToVisual(container).TransformPoint(new Point(0,0));
                        var expected=firstPoint.Y+first.ActualHeight/2;
                        foreach(var element in elements) Measure(scenario,group.Name,element.GetType().Name,element,container,expected);
                    }
                }
                var samples=measurements.Skip(before).ToArray();
                coverage.Add(new{scenario,rows=rows.Length,samples=samples.Length,maxDelta=samples.Length==0?0:samples.Max(s=>Math.Abs(s.Delta))});
                check($"Vertical alignment {scenario}",samples.Length>0&&samples.All(s=>s.Passed),$"{samples.Length} samples, max {samples.Max(s=>Math.Abs(s.Delta)):0.000} effective px");
                if(theme==ElementTheme.Dark&&width==600&&page is "配置" or "AI" or "关于")
                    await SaveOwnWindowAsync(Path.Combine(directory,$"alignment-narrow-{page}.png"));
            }
        }
        File.WriteAllText(Path.Combine(directory,"alignment.json"),JsonSerializer.Serialize(new
        {
            method="Actual WinUI layout bounds relative to each containing row. Native templates are unchanged.",
            dpi=96*scale,toleranceEffectivePixels=tolerance,coverage,measurements
        },new JsonSerializerOptions{WriteIndented=true}));
        SetTheme(ElementTheme.Dark);
        AppWindow.Resize(new SizeInt32((int)(1220*scale),(int)(800*scale)));
        NavigateTo("主页");
        await Task.Delay(500);
    }
}
