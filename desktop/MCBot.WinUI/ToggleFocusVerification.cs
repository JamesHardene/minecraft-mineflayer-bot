using System.Text.Json;
using MCBot.Views;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace MCBot;

public sealed partial class MainWindow
{
    private async Task VerifyToggleFocusAsync(string directory,Action<string,bool,string?> check)
    {
        const double tolerance=1;
        var measurements=new List<object>();
        var originalTheme=Root.RequestedTheme;
        var originalFocus=FocusManager.GetFocusedElement(Root.XamlRoot) as Control;
        var output=Path.Combine(directory,"toggle-focus");
        Directory.CreateDirectory(output);

        static object RectData(Rect bounds) => new
        {
            bounds.X,bounds.Y,bounds.Width,bounds.Height,
            right=bounds.X+bounds.Width,bottom=bounds.Y+bounds.Height
        };
        static object ThicknessData(Thickness value) => new{value.Left,value.Top,value.Right,value.Bottom};
        static Rect Bounds(FrameworkElement element,UIElement relativeTo) =>
            element.TransformToVisual(relativeTo).TransformBounds(new Rect(0,0,element.ActualWidth,element.ActualHeight));
        static bool Contains(Rect outer,Rect inner) =>
            inner.X>=outer.X-tolerance&&inner.Y>=outer.Y-tolerance&&
            inner.X+inner.Width<=outer.X+outer.Width+tolerance&&
            inner.Y+inner.Height<=outer.Y+outer.Height+tolerance;

        object Part(FrameworkElement element,ToggleSwitch toggle,SettingRow row) => new
        {
            element.Name,type=element.GetType().Name,element.ActualWidth,element.ActualHeight,
            inControl=RectData(Bounds(element,toggle)),inRow=RectData(Bounds(element,row)),
            inRoot=RectData(Bounds(element,Root)),
            explicitClip=element.Clip==null?null:RectData(element.Clip.Rect)
        };

        List<object> Ancestors(ToggleSwitch toggle,Rect predictedFocusInRoot)
        {
            var ancestors=new List<object>();
            for(DependencyObject? current=toggle;current!=null;current=VisualTreeHelper.GetParent(current))
            {
                if(current is not FrameworkElement element) continue;
                var bounds=Bounds(element,Root);
                // Clip records expose application-specified clipping. WinUI may
                // also create internal layout/composition clips that Clip omits.
                Rect? explicitClip=null;
                if(element.Clip is {} clip&&clip.Transform==null)
                    explicitClip=element.TransformToVisual(Root).TransformBounds(clip.Rect);
                ancestors.Add(new
                {
                    type=element.GetType().Name,element.Name,element.ActualWidth,element.ActualHeight,
                    inRoot=RectData(bounds),layoutSlot=RectData(LayoutInformation.GetLayoutSlot(element)),
                    explicitClipLocal=element.Clip==null?null:RectData(element.Clip.Rect),
                    clipTransform=element.Clip?.Transform?.GetType().Name,
                    explicitClipInRoot=explicitClip is {} rectangle?RectData(rectangle):null,
                    focusWithinElementBounds=Contains(bounds,predictedFocusInRoot),
                    focusWithinExplicitClip=explicitClip is {} clipBounds?(bool?)Contains(clipBounds,predictedFocusInRoot):null,
                    isScrollViewport=element is ScrollViewer or ScrollContentPresenter,
                    viewport=element is ScrollViewer viewer?new{viewer.ViewportWidth,viewer.ViewportHeight,viewer.HorizontalOffset,viewer.VerticalOffset}:null
                });
                if(ReferenceEquals(element,Root)) break;
            }
            return ancestors;
        }

        try
        {
            NavigateTo("配置");
            await Task.Delay(550);
            foreach(var theme in new[]{ElementTheme.Dark,ElementTheme.Light})
            {
                SetTheme(theme);
                await Task.Delay(300);
                var rows=Descendants(ContentFrame).OfType<SettingRow>().Where(row=>row.ActualHeight>0).ToArray();
                var switches=rows.SelectMany(row=>new[]{row.Editor}.Concat(Descendants(row.Editor).OfType<FrameworkElement>()).OfType<ToggleSwitch>().Select(toggle=>(row,toggle))).ToArray();
                check($"Configuration toggles available for focus {theme}",switches.Length>0,null);
                for(var index=0;index<switches.Length;index++)
                {
                    var (row,toggle)=switches[index];
                    var name=AutomationProperties.GetName(toggle);
                    var scenario=$"{theme}-{index+1:D2}-{name}";
                    var filePrefix=$"{theme.ToString().ToLowerInvariant()}-{index+1:D2}";
                    var wasEnabled=toggle.IsEnabled;
                    try
                    {
                        toggle.StartBringIntoView(new BringIntoViewOptions{AnimationDesired=false,VerticalAlignmentRatio=.5,HorizontalAlignmentRatio=1});
                        await Task.Delay(350);
                        var focused=toggle.Focus(FocusState.Keyboard);
                        await Task.Delay(250);
                        Root.UpdateLayout();
                        check($"Native keyboard focus {scenario}",focused&&toggle.FocusState==FocusState.Keyboard&&toggle.IsEnabled,$"Focus returned {focused}, state {toggle.FocusState}, enabled {toggle.IsEnabled}");

                        var parts=Descendants(toggle).OfType<FrameworkElement>().Where(element=>element.Name is "SwitchAreaGrid" or "SwitchThumb" or "OuterBorder").ToDictionary(element=>element.Name);
                        var hasParts=parts.ContainsKey("SwitchAreaGrid")&&parts.ContainsKey("SwitchThumb")&&parts.ContainsKey("OuterBorder");
                        check($"Native focus and hit target parts {scenario}",hasParts,null);
                        if(!hasParts) continue;
                        var target=parts["SwitchAreaGrid"];
                        var targetBounds=Bounds(target,row);
                        var margin=toggle.FocusVisualMargin;
                        var predictedFocusInRow=new Rect(targetBounds.X+margin.Left,targetBounds.Y+margin.Top,
                            Math.Max(0,targetBounds.Width-margin.Left-margin.Right),Math.Max(0,targetBounds.Height-margin.Top-margin.Bottom));
                        var predictedFocusInRoot=row.TransformToVisual(Root).TransformBounds(predictedFocusInRow);
                        var fitsRow=Contains(new Rect(0,0,row.ActualWidth,row.ActualHeight),predictedFocusInRow);
                        check($"Native keyboard focus fits setting row {scenario}",fitsRow,$"Predicted right {predictedFocusInRow.X+predictedFocusInRow.Width:0.000}, row width {row.ActualWidth:0.000}");
                        var windowPath=Path.Combine(output,filePrefix+"-keyboard-window.png");
                        var rowPath=Path.Combine(output,filePrefix+"-keyboard-row.png");
                        await SaveOwnWindowAsync(windowPath);
                        await SaveRenderAsync(row,rowPath);
                        check($"Keyboard focus screenshots saved {scenario}",File.Exists(windowPath)&&new FileInfo(windowPath).Length>0&&File.Exists(rowPath)&&new FileInfo(rowPath).Length>0,null);

                        var enabledMeasurement=new
                        {
                            focusReturned=focused,focusState=toggle.FocusState.ToString(),toggle.IsEnabled,toggle.IsOn,
                            control=Part(toggle,toggle,row),row=new{row.ActualWidth,row.ActualHeight,padding=ThicknessData(row.Padding)},
                            nativeParts=parts.Values.Select(element=>Part(element,toggle,row)).ToArray(),
                            focusVisualMargin=ThicknessData(margin),focusVisualPrimaryThickness=ThicknessData(toggle.FocusVisualPrimaryThickness),
                            focusVisualSecondaryThickness=ThicknessData(toggle.FocusVisualSecondaryThickness),
                            predictedFocusInRow=RectData(predictedFocusInRow),predictedFocusInRoot=RectData(predictedFocusInRoot),
                            fitsRow,rightSpace=row.ActualWidth-predictedFocusInRow.X-predictedFocusInRow.Width,
                            ancestors=Ancestors(toggle,predictedFocusInRoot),windowPath,rowPath
                        };

                        toggle.IsEnabled=false;
                        await Task.Delay(80);
                        Root.UpdateLayout();
                        var disabledPath=Path.Combine(output,filePrefix+"-disabled-row.png");
                        var disabledWindowPath=Path.Combine(output,filePrefix+"-disabled-window.png");
                        await SaveOwnWindowAsync(disabledWindowPath);
                        await SaveRenderAsync(row,disabledPath);
                        var disabled=new
                        {
                            toggle.IsEnabled,focusState=toggle.FocusState.ToString(),
                            nativeParts=parts.Values.Select(element=>Part(element,toggle,row)).ToArray(),disabledPath,disabledWindowPath
                        };
                        check($"Native disabled state screenshot {scenario}",!toggle.IsEnabled&&File.Exists(disabledPath)&&new FileInfo(disabledPath).Length>0&&File.Exists(disabledWindowPath)&&new FileInfo(disabledWindowPath).Length>0,null);
                        measurements.Add(new{scenario,enabled=enabledMeasurement,disabled});
                    }
                    finally
                    {
                        toggle.IsEnabled=wasEnabled;
                    }
                }
            }
        }
        finally
        {
            File.WriteAllText(Path.Combine(directory,"toggle-focus.json"),JsonSerializer.Serialize(new
            {
                method="In-process keyboard FocusState and native template-part bounds. FocusVisualMargin is applied to SwitchAreaGrid to predict the focus rectangle. Keyboard-focused and disabled states each include actual own-window PNGs and local row RenderTargetBitmap PNGs.",
                limitations="Explicit UIElement.Clip and scroll viewport bounds are recorded. Internal layout/composition clips and pointer/touch hit testing are not proven by these geometry records. Row RenderTargetBitmap PNGs omit ancestor backgrounds and can omit focus visuals outside the subtree, so inspect the own-window PNGs.",
                toleranceEffectivePixels=tolerance,measurements
            },new JsonSerializerOptions{WriteIndented=true}));
            SetTheme(originalTheme);
            originalFocus?.Focus(FocusState.Programmatic);
            await Task.Delay(250);
        }
    }
}
