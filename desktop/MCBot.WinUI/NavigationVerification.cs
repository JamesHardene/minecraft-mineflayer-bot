using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.Graphics;

namespace MCBot;

public sealed partial class MainWindow
{
    private async Task VerifyNavigationLayoutAsync(string directory,Action<string,bool,string?> check)
    {
        var samples=new List<object>();
        var scale=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this))/96d;
        var originalSize=AppWindow.Size;
        var originalPosition=AppWindow.Position;
        var presenter=(OverlappedPresenter)AppWindow.Presenter;
        var first=(NavigationViewItem)Nav.MenuItems[0];
        var entries=Nav.MenuItems.OfType<NavigationViewItem>().ToArray();
        IEnumerable<FrameworkElement> Ancestors(DependencyObject element)
        {
            for(var node=element;node!=null&&node!=Nav;node=VisualTreeHelper.GetParent(node))
                if(node is FrameworkElement e) yield return e;
        }

        async Task Sample(string scenario)
        {
            Root.UpdateLayout();
            var tops=entries.Select(item=>item.TransformToVisual(Nav).TransformPoint(new Point()).Y).ToArray();
            var firstTop=tops[0];
            // The first entry starts at the native list inset. Measure the
            // visible item position to detect extra space inside the scroll host.
            var noHeaderGap=firstTop>=-1&&firstTop<=16;
            var step=entries[0].ActualHeight+entries[0].Margin.Top+entries[0].Margin.Bottom;
            var regularSpacing=tops.Skip(1).Select((top,i)=>Math.Abs(top-tops[i]-step)).All(delta=>delta<=1);
            samples.Add(new
            {
                scenario,width=Root.ActualWidth,height=Root.ActualHeight,
                displayMode=Nav.DisplayMode.ToString(),isPaneOpen=Nav.IsPaneOpen,
                headerAttached=Nav.PaneHeader!=null,headerVisibility=(Nav.PaneHeader as FrameworkElement)?.Visibility.ToString()??"Detached",
                headerHeight=(Nav.PaneHeader as FrameworkElement)?.ActualHeight??0,firstTop,menuTops=tops,
                menuItemHeight=first.ActualHeight,expectedStep=step,noHeaderGap,regularSpacing,
                ancestors=Ancestors(first).Select(e=>new
                {
                    name=e.Name,type=e.GetType().Name,width=e.ActualWidth,height=e.ActualHeight,
                    top=e.TransformToVisual(Nav).TransformPoint(new Point()).Y,
                    layoutSlot=LayoutInformation.GetLayoutSlot(e).ToString(),
                    translation=e.Translation.ToString(),
                    scroll=e is ScrollViewer sv?new{sv.VerticalOffset,sv.ScrollableHeight,sv.ExtentHeight,sv.ViewportHeight}:null
                }).ToArray(),
                nativeParts=Descendants(Nav).OfType<FrameworkElement>().Where(e=>new[]{"MenuItemsScrollViewer","MenuItemsHost","PaneContentGrid","PaneHeaderContentBorder","PaneCustomContentBorder","ItemsContainerGrid","AutoSuggestArea","ContentPaneTopPadding","FooterContentBorder","NavigationViewBackButton","TogglePaneButton","PaneTitlePresenter"}.Contains(e.Name)).Select(e=>new
                {
                    name=e.Name,type=e.GetType().Name,width=e.ActualWidth,height=e.ActualHeight,
                    top=e.TransformToVisual(Nav).TransformPoint(new Point()).Y,
                    visibility=e.Visibility.ToString(),margin=e.Margin.ToString(),
                    maxHeight=e.MaxHeight.ToString(),verticalAlignment=e.VerticalAlignment.ToString(),
                    rows=e is Grid grid?grid.RowDefinitions.Select(r=>new{height=r.Height.ToString(),r.ActualHeight,minHeight=r.MinHeight.ToString(),maxHeight=r.MaxHeight.ToString()}).ToArray():null
                }).ToArray()
            });
            check($"Closed pane has no header gap {scenario}",!Nav.IsPaneOpen&&noHeaderGap,$"first entry y={firstTop:0.000} effective px");
            check($"Native menu item spacing {scenario}",regularSpacing,null);
            check($"Closed pane removes optional content slots {scenario}",!Nav.IsPaneOpen&&Nav.PaneHeader==null&&Nav.PaneFooter==null,null);
            if(!noHeaderGap) await SaveOwnWindowAsync(Path.Combine(directory,$"navigation-failure-{scenario}.png"));
        }

        try
        {
            presenter.Restore();
            foreach(var width in new[]{1220,800,600})
            {
                AppWindow.Resize(new SizeInt32((int)(width*scale),(int)(800*scale)));
                await Task.Delay(400);
                Nav.IsPaneOpen=false;
                await Task.Delay(400);
                await Sample($"{width}-initial-closed");
                for(var cycle=0;cycle<6;cycle++)
                {
                    Nav.IsPaneOpen=true;
                    await Task.Delay(cycle%2==0?60:240);
                    NavigateTo(cycle%2==0?"配置":"AI");
                    Nav.IsPaneOpen=false;
                    // Exercise interrupted native pane transitions as well as
                    // complete open/close transitions with the same geometry.
                    if(cycle%2==0)
                    {
                        Nav.IsPaneOpen=true;
                        Nav.IsPaneOpen=false;
                    }
                    await Task.Delay(450);
                    await Sample($"{width}-cycle-{cycle}-closed");
                }
                presenter.Maximize();
                await Task.Delay(500);
                Nav.IsPaneOpen=true;
                await Task.Delay(120);
                Nav.IsPaneOpen=false;
                await Task.Delay(500);
                await Sample($"{width}-maximized-closed");
                presenter.Restore();
                await Task.Delay(400);
                Nav.IsPaneOpen=false;
                await Task.Delay(350);
                await Sample($"{width}-restored-closed");
            }
            // Exercise the title bar callback and native selection callback
            // while the pane is crossing each adaptive layout threshold.
            var transitionWidths=new[]{1095,1065,715,685,1220,800,600};
            for(var cycle=0;cycle<4;cycle++)
            {
                foreach(var width in transitionWidths)
                {
                    presenter.Restore();
                    Nav.IsPaneOpen=false;
                    PaneToggleRequested(AppTitleBar,new object());
                    AppWindow.Resize(new SizeInt32((int)(width*scale),(int)(800*scale)));
                    await Task.Delay(35);
                    Nav.SelectedItem=entries[(cycle+width)%entries.Length];
                    Nav.IsPaneOpen=false;
                    AppWindow.Resize(new SizeInt32((int)((width<900?1220:800)*scale),(int)(800*scale)));
                    PaneToggleRequested(AppTitleBar,new object());
                    await Task.Delay(25);
                    if(width==715) presenter.Maximize();
                    Nav.IsPaneOpen=false;
                    await Task.Delay(400);
                    await Sample($"threshold-cycle-{cycle}-{width}-closed");
                }
            }
            await SaveOwnWindowAsync(Path.Combine(directory,"navigation-closed-after-stress.png"));
        }
        finally
        {
            File.WriteAllText(Path.Combine(directory,"navigation-layout.json"),JsonSerializer.Serialize(new
            {
                method="In-process native NavigationView pane transitions, rapid navigation, actual presenter maximize/restore, and item coordinates relative to NavigationView. No external input automation.",
                dpi=96*scale,samples
            },new JsonSerializerOptions{WriteIndented=true,NumberHandling=JsonNumberHandling.AllowNamedFloatingPointLiterals}));
            presenter.Restore();
            AppWindow.MoveAndResize(new RectInt32(originalPosition.X,originalPosition.Y,originalSize.Width,originalSize.Height));
            await Task.Delay(350);
            Nav.IsPaneOpen=Nav.DisplayMode==NavigationViewDisplayMode.Expanded;
            NavigateTo("主页");
        }
    }
}
