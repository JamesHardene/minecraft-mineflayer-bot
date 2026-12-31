using System.Runtime.InteropServices.WindowsRuntime;
using System.Text.Json;
using System.Xml.Linq;
using MCBot.Views;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Foundation;

namespace MCBot;

public sealed partial class MainWindow
{
    private async Task VerifyServerIconsAsync(string directory,Action<string,bool,string?> check)
    {
        var output=Path.Combine(directory,"server-icons");
        Directory.CreateDirectory(output);
        var measurements=new List<object>();
        var originalTheme=Root.RequestedTheme;
        var originalPage=CurrentPage;
        try
        {
            var source=Path.Combine(AppContext.BaseDirectory,FluentServerIcon.SourcePath.Replace('/',Path.DirectorySeparatorChar));
            check("Microsoft Fluent Server SVG retained with application",File.Exists(source),source);
            if(File.Exists(source))
            {
                var svg=XDocument.Load(source);
                check("Fluent Server geometry matches original Microsoft SVG",svg.Descendants().Single(element=>element.Name.LocalName=="path").Attribute("d")?.Value==FluentServerIcon.PathData,null);
                check("Fluent Server original viewBox retained",svg.Root?.Attribute("viewBox")?.Value=="0 0 24 24",null);
            }
            foreach(var theme in new[]{ElementTheme.Dark,ElementTheme.Light})
            foreach(var page in new[]{"主页","关于"})
            {
                SetTheme(theme);
                NavigateTo(page);
                await Task.Delay(500);
                Root.UpdateLayout();
                var icons=Descendants(ContentFrame).OfType<FluentServerIcon>().ToArray();
                if(page=="主页")
                {
                    var powers=Descendants(ContentFrame).OfType<SettingRow>().Where(row=>row.Title=="机器人总开关"&&row.Editor is StackPanel).ToArray();
                    check($"Home has only the single power row, no server tile {theme}",
                        icons.Length==0 && powers.Length==1 && powers[0].LeadingIcon?.Glyph=="\uE7E8",null);
                    continue;
                }
                check($"About shows MCBot without a server icon {theme}",icons.Length==0&&
                    Descendants(ContentFrame).OfType<TextBlock>().Any(text=>text.Text=="MCBot"),null);
                foreach(var icon in icons)
                {
                    if(VisualTreeHelper.GetParent(icon) is not Border card)
                    {
                        check($"Server icon tile is present {theme} {page}",false,null);
                        continue;
                    }
                    var geometry=icon.Artwork.Data.Bounds;
                    var ink=icon.Artwork.TransformToVisual(card).TransformBounds(geometry);
                    var centerX=ink.X+ink.Width/2;
                    var centerY=ink.Y+ink.Height/2;
                    var deltaX=centerX-card.ActualWidth/2;
                    var deltaY=centerY-card.ActualHeight/2;
                    check($"Server vector ink centered {theme} {page}",Math.Abs(deltaX)<=1&&Math.Abs(deltaY)<=1,$"X {deltaX:0.000}, Y {deltaY:0.000} effective px");

                    // Inspect actual rendered alpha, independently of element
                    // alignment and font metrics. The icon canvas is transparent.
                    var raster=new RenderTargetBitmap();
                    await raster.RenderAsync(icon);
                    var pixels=(await raster.GetPixelsAsync()).ToArray();
                    var minX=raster.PixelWidth;var minY=raster.PixelHeight;var maxX=-1;var maxY=-1;
                    for(var y=0;y<raster.PixelHeight;y++)
                    for(var x=0;x<raster.PixelWidth;x++)
                    {
                        if(pixels[(y*raster.PixelWidth+x)*4+3]<=16) continue;
                        minX=Math.Min(minX,x);minY=Math.Min(minY,y);maxX=Math.Max(maxX,x);maxY=Math.Max(maxY,y);
                    }
                    var rasterDeltaX=(minX+maxX+1-raster.PixelWidth)/2d;
                    var rasterDeltaY=(minY+maxY+1-raster.PixelHeight)/2d;
                    check($"Server raster ink centered {theme} {page}",maxX>=0&&Math.Abs(rasterDeltaX)<=1&&Math.Abs(rasterDeltaY)<=1,$"X {rasterDeltaX:0.000}, Y {rasterDeltaY:0.000} rendered px");
                    var prefix=$"{theme.ToString().ToLowerInvariant()}-{(page=="主页"?"home":"about")}";
                    await SaveRenderAsync(card,Path.Combine(output,prefix+"-tile.png"));
                    await SaveOwnWindowAsync(Path.Combine(output,prefix+"-window.png"));
                    measurements.Add(new
                    {
                        theme=theme.ToString(),page,
                        card=new{card.ActualWidth,card.ActualHeight},icon=new{icon.ActualWidth,icon.ActualHeight},
                        originalViewBox="0 0 24 24",originalInkBounds=new{geometry.X,geometry.Y,geometry.Width,geometry.Height},
                        inkInCard=new{ink.X,ink.Y,ink.Width,ink.Height},deltaX,deltaY,
                        raster=new{width=raster.PixelWidth,height=raster.PixelHeight,minX,minY,maxX,maxY,deltaX=rasterDeltaX,deltaY=rasterDeltaY}
                    });
                }
            }
        }
        finally
        {
            File.WriteAllText(Path.Combine(directory,"server-icons.json"),JsonSerializer.Serialize(new
            {
                method="Original Microsoft SVG geometry plus native RenderTargetBitmap alpha bounds. Both ink bounds and the surrounding tile are checked. No icon translation or corrective margin is used.",measurements
            },new JsonSerializerOptions{WriteIndented=true}));
            SetTheme(originalTheme);
            NavigateTo(originalPage);
            await Task.Delay(300);
        }
    }
}
