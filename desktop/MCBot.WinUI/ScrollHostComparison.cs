using System.Text.Json;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Windows.Foundation;

namespace MCBot;

public sealed partial class MainWindow
{
    // A diagnostic-only comparison of the former direct scroll content and the
    // full-width page canvas. The live page is restored after each comparison.
    private async Task VerifyScrollHostComparisonAsync(string directory,Action<string,bool,string?> check)
    {
        var observations=new List<object>();
        var presenter=(OverlappedPresenter)AppWindow.Presenter;
        var previousState=presenter.State;
        var previousPosition=AppWindow.Position;
        var previousSize=AppWindow.Size;
        var previousTheme=Root.RequestedTheme;
        var previousPaneOpen=Nav.IsPaneOpen;
        var previousPage=CurrentPage;

        async Task SettleAsync()
        {
            // Let both XAML layout and the scroll content extent settle. Repeated
            // observations below then expose any extent that is still changing.
            for(var i=0;i<4;i++)
            {
                Root.UpdateLayout();
                await Task.Delay(300);
            }
            Root.UpdateLayout();
        }

        object Measure(string page,string structure,ScrollViewer scroll,FrameworkElement inner)
        {
            var presenterElement=Descendants(scroll).OfType<ScrollContentPresenter>().First();
            var framePoint=inner.TransformToVisual(ContentFrame).TransformPoint(new Point());
            var presenterPoint=inner.TransformToVisual(presenterElement).TransformPoint(new Point());
            var layoutSlot=LayoutInformation.GetLayoutSlot(inner);
            var left=framePoint.X;
            var right=ContentFrame.ActualWidth-left-inner.ActualWidth;
            var desired=inner.DesiredSize.Width;
            var extent=scroll.ExtentWidth;
            return new
            {
                page,structure,
                state=presenter.State.ToString(),paneOpen=Nav.IsPaneOpen,
                desiredSizeWidth=desired,actualWidth=inner.ActualWidth,maxWidth=inner.MaxWidth,
                margin=new{inner.Margin.Left,inner.Margin.Top,inner.Margin.Right,inner.Margin.Bottom},
                frameWidth=ContentFrame.ActualWidth,relativeToFrameX=framePoint.X,
                relativeToScrollContentPresenterX=presenterPoint.X,
                layoutSlot=new{layoutSlot.X,layoutSlot.Y,layoutSlot.Width,layoutSlot.Height},
                scrollExtentWidth=extent,scrollViewportWidth=scroll.ViewportWidth,
                scrollHorizontalOffset=scroll.HorizontalOffset,
                left,right,centerDelta=left-right,
                excessFromCenteredPosition=left-(ContentFrame.ActualWidth-inner.ActualWidth)/2,
                actualWidthIncludingMarginsMinusDesiredSize=inner.ActualWidth+inner.Margin.Left+inner.Margin.Right-desired
            };
        }

        try
        {
            SetTheme(ElementTheme.Dark);
            presenter.Maximize();
            await SettleAsync();
            Nav.IsPaneOpen=true;
            await SettleAsync();

            foreach(var name in new[]{"主页","配置","AI","关于"})
            {
                NavigateTo(name);
                await SettleAsync();
                var page=(Page)ContentFrame.Content;
                object content=page.Content;
                if(content is UserControl user) content=user.Content;
                if(content is not ScrollViewer scroll || scroll.Content is not Grid{Tag:"PageCanvas"} canvas ||
                    canvas.Children.Count!=1 || canvas.Children[0] is not FrameworkElement inner)
                {
                    check($"Scroll host comparison structure {name}",false,"Expected a ScrollViewer containing one PageCanvas child.");
                    continue;
                }

                var previousMargin=inner.Margin;
                try
                {
                    canvas.Children.Remove(inner);
                    inner.Margin=new Thickness(36,24,36,36);
                    scroll.Content=inner;
                    await SettleAsync();
                    var directSamples=new List<object>();
                    for(var sample=0;sample<3;sample++)
                    {
                        directSamples.Add(Measure(name,"direct-constrained-content",scroll,inner));
                        await Task.Delay(250);
                    }
                    observations.Add(new{page=name,structure="direct-constrained-content",samples=directSamples});
                    await SaveOwnWindowAsync(Path.Combine(directory,$"scroll-host-direct-{name}.png"));
                }
                finally
                {
                    // Restore the same instances even if a measurement or image
                    // export fails. No settings or production state are changed.
                    scroll.Content=null;
                    inner.Margin=previousMargin;
                    if(!canvas.Children.Contains(inner)) canvas.Children.Add(inner);
                    scroll.Content=canvas;
                }

                await SettleAsync();
                var canvasSamples=new List<object>();
                for(var sample=0;sample<3;sample++)
                {
                    canvasSamples.Add(Measure(name,"full-width-canvas",scroll,inner));
                    await Task.Delay(250);
                }
                observations.Add(new{page=name,structure="full-width-canvas",samples=canvasSamples});
                var position=inner.TransformToVisual(ContentFrame).TransformPoint(new Point());
                var left=position.X;
                var right=ContentFrame.ActualWidth-left-inner.ActualWidth;
                check($"Scroll host comparison restored canvas {name}",
                    left>=23&&right>=23&&Math.Abs(left-right)<=2,
                    $"left {left:0.00}, right {right:0.00}, delta {left-right:0.00} effective px");
                await SaveOwnWindowAsync(Path.Combine(directory,$"scroll-host-canvas-{name}.png"));
            }
        }
        finally
        {
            File.WriteAllText(Path.Combine(directory,"scroll-host-comparison.json"),JsonSerializer.Serialize(new
            {
                method="In-process diagnostic comparison of the same native page instances. Direct constrained scroll content is observed without a failure assertion. The full-width canvas is restored and checked for balanced bounds.",
                dpi=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)),
                observations
            },new JsonSerializerOptions{WriteIndented=true}));
            presenter.Restore();
            AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(previousPosition.X,previousPosition.Y,previousSize.Width,previousSize.Height));
            if(previousState==OverlappedPresenterState.Maximized) presenter.Maximize();
            else if(previousState==OverlappedPresenterState.Minimized) presenter.Minimize();
            SetTheme(previousTheme);
            Nav.IsPaneOpen=previousPaneOpen;
            NavigateTo(previousPage);
            await SettleAsync();
        }
    }
}
