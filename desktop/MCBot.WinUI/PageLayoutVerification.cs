using System.Text.Json;
using MCBot.Views;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Windows.Foundation;
using Windows.Graphics;

namespace MCBot;

public sealed partial class MainWindow
{
    private async Task VerifyPageLayoutAsync(string directory,Action<string,bool,string?> check)
    {
        var results=new List<object>();
        var scale=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this))/96d;
        var presenter=(OverlappedPresenter)AppWindow.Presenter;
        object Bounds(FrameworkElement e)
        {
            var p=e.TransformToVisual(ContentFrame).TransformPoint(new Point());
            var slot=LayoutInformation.GetLayoutSlot(e);
            return new{type=e.GetType().Name,e.Name,x=p.X,y=p.Y,width=e.ActualWidth,height=e.ActualHeight,
                maxWidth=double.IsInfinity(e.MaxWidth)?(double?)null:e.MaxWidth,alignment=e.HorizontalAlignment.ToString(),
                slot=new{x=slot.X,y=slot.Y,width=slot.Width,height=slot.Height}};
        }
        foreach(var theme in new[]{ElementTheme.Dark,ElementTheme.Light})
        foreach(var mode in new[]{"1220","maximized","maximized-closed","800","600","restored"})
        {
            SetTheme(theme);
            if(mode.StartsWith("maximized")) presenter.Maximize();
            else
            {
                presenter.Restore();
                var width=int.TryParse(mode,out var n)?n:1220;
                AppWindow.Resize(new SizeInt32((int)(width*scale),(int)(800*scale)));
            }
            await Task.Delay(400);
            Nav.IsPaneOpen=mode is "1220" or "maximized" or "restored";
            await Task.Delay(400);
            foreach(var name in new[]{"主页","配置","AI","对话","关于"})
            {
                NavigateTo(name);
                await Task.Delay(550);
                Root.UpdateLayout();
                var page=(Page)ContentFrame.Content;
                var content=page.Content;
                if(content is UserControl user) content=user.Content;
                if(content is SplitView split) content=split.Content;
                var body=content is ScrollViewer scroll?(FrameworkElement)scroll.Content:(FrameworkElement)content;
                // With an outer page canvas, measure its constrained inner content.
                if(body is Grid{Tag:"PageCanvas"} canvas) body=(FrameworkElement)canvas.Children[0];
                var p=body.TransformToVisual(ContentFrame).TransformPoint(new Point());
                var left=p.X;
                var right=ContentFrame.ActualWidth-p.X-body.ActualWidth;
                var delta=left-right;
                var scenario=$"{theme}-{mode}-{name}";
                check($"Page fills host {scenario}",
                    Math.Abs(page.ActualWidth-ContentFrame.ActualWidth)<=1 &&
                    Math.Abs(page.ActualHeight-ContentFrame.ActualHeight)<=1,
                    $"Page {page.ActualWidth}x{page.ActualHeight}, host {ContentFrame.ActualWidth}x{ContentFrame.ActualHeight}");
                var passed=left>=23&&right>=23&&Math.Abs(delta)<=2&&body.ActualWidth<=1121;
                check($"Balanced page canvas {scenario}",passed,$"left {left:0.00}, right {right:0.00}, delta {delta:0.00} effective px");
                results.Add(new{scenario,state=presenter.State.ToString(),paneOpen=Nav.IsPaneOpen,
                    frameWidth=ContentFrame.ActualWidth,left,right,delta,passed,
                    elements=new[]{Bounds(body),Bounds(page),Bounds(ContentFrame)},
                    scrollParts=Descendants(page).OfType<FrameworkElement>().Where(e=>e is ScrollViewer||e is ScrollContentPresenter).Take(6).Select(Bounds).ToArray()});
                if(theme==ElementTheme.Dark&&mode.StartsWith("maximized")&&name is "主页" or "配置")
                    await SaveOwnWindowAsync(Path.Combine(directory,$"layout-{mode}-{name}.png"));
            }
        }
        File.WriteAllText(Path.Combine(directory,"page-layout.json"),JsonSerializer.Serialize(new{dpi=96*scale,
            method="Actual maximize and restore with native OverlappedPresenter, effective-pixel content bounds relative to the available Frame.",results},new JsonSerializerOptions{WriteIndented=true}));
        presenter.Restore();
        AppWindow.Resize(new SizeInt32((int)(1220*scale),(int)(800*scale)));
        Nav.IsPaneOpen=true;
        SetTheme(ElementTheme.Dark);NavigateTo("主页");await Task.Delay(500);
    }
}
