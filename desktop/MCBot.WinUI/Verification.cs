using System.Runtime.InteropServices.WindowsRuntime;
using System.Runtime.InteropServices;
using System.Text.Json;
using MCBot.Views;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics;
using Windows.Graphics.Imaging;
using Windows.Storage;

namespace MCBot;

public sealed partial class MainWindow
{
    // In-process application tests. These do not inject input or inspect any other
    // app, and use an isolated settings file supplied through --verify.
    public async Task RunVerificationAsync(string directory)
    {
        Directory.CreateDirectory(directory);
        var checks=new List<object>();
        var failures=0;
        void Check(string name,bool passed,string? detail=null)
        {
            if(!passed) failures++;
            checks.Add(new{name,passed,detail});
            File.WriteAllText(Path.Combine(directory,"checks.partial.json"),JsonSerializer.Serialize(checks,new JsonSerializerOptions{WriteIndented=true}));
        }
        async Task Snapshot(string name,FrameworkElement? element=null)
        {
            await Task.Delay(450);
            if(element==null) await SaveOwnWindowAsync(Path.Combine(directory,name+".png"));
            else await SaveRenderAsync(element,Path.Combine(directory,name+".png"));
        }
        try
        {
            if(Environment.GetCommandLineArgs().Contains("--compare-scroll-host"))
            {
                await VerifyScrollHostComparisonAsync(directory,Check);
                return;
            }
            if(Environment.GetCommandLineArgs().Contains("--toggle-focus-only"))
            {
                await VerifyToggleFocusAsync(directory,Check);
                return;
            }
            if(Environment.GetCommandLineArgs().Contains("--navigation-only"))
            {
                await VerifyNavigationLayoutAsync(directory,Check);
                return;
            }
            if(Environment.GetCommandLineArgs().Contains("--resize-memory-only"))
            {
                await VerifyResizeMemoryAsync(directory,Check);
                return;
            }
            if(Environment.GetCommandLineArgs().Contains("--layout-only"))
            {
                await VerifyPageLayoutAsync(directory,Check);
                return;
            }
            if(Environment.GetCommandLineArgs().Contains("--features-only"))
            {
                await VerifyServerIconsAsync(directory,Check);
                await VerifyNewFeaturesAsync(directory,Check);
                return;
            }
            SetTheme(ElementTheme.Dark);
            Check("Five native navigation entries",Nav.MenuItems.Count+Nav.FooterMenuItems.Count==5);
            Check("No title bar back button",!AppTitleBar.IsBackButtonVisible);
            foreach(var (page,file) in new[]{("主页","01-home"),("配置","02-configuration"),("AI","03-ai"),("对话","04-chat"),("关于","05-about")})
            {
                NavigateTo(page); await Task.Delay(600);
                Check("Navigate "+page,CurrentPage==page&&ContentFrame.Content is Page);
                await Snapshot(file);
            }
            NavigateTo("配置"); await Task.Delay(350);
            var config=(ISettingsHost)ContentFrame.Content;
            var version=(ComboBox)config.Settings.Editor("MC_VERSION");
            version.IsDropDownOpen=true; await Task.Delay(450);
            var popups=VisualTreeHelper.GetOpenPopupsForXamlRoot(Root.XamlRoot);
            Check("Native ComboBox popup opens",popups.Count>0&&version.IsDropDownOpen);
            await Snapshot("06-version-control");
            if(popups.FirstOrDefault()?.Child is FrameworkElement popup) await Snapshot("06-version-popup",popup);
            version.SelectedIndex=0; version.IsDropDownOpen=false;
            Check("ComboBox selection updates shared settings",App.Settings.Get("MC_VERSION")=="auto");
            version.SelectedIndex=1;
            config.Settings.Reveal("MC_RECONNECT_INITIAL_SECONDS");await Task.Delay(450);
            Check("Search destination expands advanced group",config.Settings.AdvancedExpanded);
            await Snapshot("07-advanced");
            App.Settings.Set("MC_AUTO_RECONNECT","false");
            Check("Shared setting updates native toggle",!((ToggleSwitch)config.Settings.Editor("MC_AUTO_RECONNECT")).IsOn);
            NavigateTo("主页");await Task.Delay(400);
            var home=(HomePage)ContentFrame.Content;
            Check("Home uses button controls instead of a switch",!Descendants(home).OfType<ToggleSwitch>().Any()&&
                new[]{"打开","重启","停止"}.All(name=>Descendants(home).OfType<Button>().Any(button=>AutomationProperties.GetName(button)==name)));
            var homeText=Descendants(home).OfType<TextBlock>().Select(text=>text.Text).ToArray();
            Check("Home shows four runtime fields",new[]{"机器人 ID","所在世界","坐标","运行时间"}.All(homeText.Contains));
            var homeInfoGrid=Descendants(home).OfType<Grid>().FirstOrDefault(grid=>Equals(grid.Tag,"HomeInfoGrid"));
            Check("Home runtime information uses two columns",homeInfoGrid?.ColumnDefinitions.Count==2&&homeInfoGrid.ActualWidth>0);
            Check("Home uses AI disabled prompt or four metrics",App.Settings.On("MC_AI_ENABLED")
                ?new[]{"AI 模型","连接延迟","平均首字时间","累计对话数量"}.All(homeText.Contains)
                :homeText.Contains("未开启 AI，开启后可查看"));
            App.Settings.Set("MC_AUTO_RECONNECT","true");
            NavigateTo("AI","MC_AI_STREAM");await Task.Delay(600);
            var ai=(ISettingsHost)ContentFrame.Content;
            Check("AI advanced reveal",ai.Settings.AdvancedExpanded);
            var stream=(ComboBox)ai.Settings.Editor("MC_AI_STREAM");
            Check("Tri-state stream",stream.Items.Count==3);
            Check("Settings key search coverage",Core.Schema.All.All(s=>s.SearchText.Contains(s.Key)));
            NavigateTo("对话");await Task.Delay(400);
            var chat=(ChatPage)ContentFrame.Content;
            var before=App.Session.Messages.Count;
            chat.SendForVerification("这是一条单行本地演示消息，较长日志会自动折行并保留时间戳。");
            Check("Chat sends with ID and timestamp",App.Session.Messages.Count==before+1&&App.Session.Messages[^1].Sender==App.Settings.Get("MC_USERNAME")&&App.Session.Messages[^1].Time>DateTimeOffset.Now.AddSeconds(-10));
            chat.SendForVerification("   ");Check("Empty chat is rejected",App.Session.Messages.Count==before+1);
            await Task.Delay(1200);
            Check("New chat log line is realized with text",chat.LastMessageHasLayout);
            await Snapshot("08-chat-sent");
            File.WriteAllText(Path.Combine(directory,"chat-render-status.json"),JsonSerializer.Serialize(chat.VerificationStatus,new JsonSerializerOptions{WriteIndented=true}));
            await App.Session.SetOnlineAsync(false);
            Check("Stopped bot disables sending",!chat.SendingEnabled);
            chat.SendForVerification("should not send");Check("Stopped backend rejects sending",App.Session.Messages.Count==before+1);
            await App.Session.SetOnlineAsync(true);
            foreach(var page in new[]{"配置","AI","主页","对话","关于","AI","配置","主页"}) NavigateTo(page);
            await Task.Delay(600);
            Check("Rapid navigation keeps final selection",CurrentPage=="主页"&&(string)((NavigationViewItem)Nav.SelectedItem).Tag=="主页");
            Check("Navigation reuses one instance per page",pageInstances.Count==5&&
                ReferenceEquals(pageInstances["主页"],home)&&ReferenceEquals(pageInstances["配置"],config)&&
                ReferenceEquals(pageInstances["AI"],ai)&&ReferenceEquals(pageInstances["对话"],chat));
            NavigateTo("主页");
            Check("Selecting current page preserves its instance",ReferenceEquals(ContentFrame.Content,home));
            NavigateTo("主页");SetTheme(ElementTheme.Light);await Snapshot("09-home-light");
            var dpiScale=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this))/96d;
            AppWindow.Resize(new SizeInt32((int)(800*dpiScale),(int)(720*dpiScale)));await Task.Delay(600);
            Check("Compact navigation",Nav.DisplayMode==NavigationViewDisplayMode.Compact);
            await Snapshot("10-compact-light");
            AppWindow.Resize(new SizeInt32((int)(600*dpiScale),(int)(720*dpiScale)));await Task.Delay(600);
            Check("Narrow navigation",Nav.DisplayMode==NavigationViewDisplayMode.Minimal);
            await Snapshot("11-narrow-light");
            SetTheme(ElementTheme.Dark);AppWindow.Resize(new SizeInt32((int)(1220*dpiScale),(int)(800*dpiScale)));NavigateTo("主页");await Task.Delay(500);
            Check("XAML root has valid layout",Root.ActualWidth>0&&Root.ActualHeight>0);
            Check("No persisted secrets",!File.ReadAllText(App.Settings.FilePath).Contains("API_KEY")&&!File.ReadAllText(App.Settings.FilePath).Contains("PASSWORD"));
            await VerifyServerIconsAsync(directory,Check);
            await VerifyNewFeaturesAsync(directory,Check);
            await VerifyAlignmentAsync(directory,Check);
            await VerifyPageLayoutAsync(directory,Check);
            await VerifyScrollHostComparisonAsync(directory,Check);
            await VerifyNavigationLayoutAsync(directory,Check);
            await VerifyToggleLayoutAsync(directory,Check);
            await VerifyToggleFocusAsync(directory,Check);
            if(Environment.GetCommandLineArgs().Contains("--record-demo")) await RecordDemoAsync(directory);
            var controls=Descendants(Root).GroupBy(e=>e.GetType().Name).ToDictionary(g=>g.Key,g=>g.Count());
            File.WriteAllText(Path.Combine(directory,"native-control-counts.json"),JsonSerializer.Serialize(controls,new JsonSerializerOptions{WriteIndented=true}));
        }
        catch(Exception exception)
        {
            Check("Verification exception",false,exception.ToString());
        }
        finally
        {
            SetTheme(ElementTheme.Default);
            Environment.ExitCode=failures==0?0:1;
            File.WriteAllText(Path.Combine(directory,"verification.json"),JsonSerializer.Serialize(new{method="In-process native WinUI tests and own-window PrintWindow snapshots. No external UI automation.",dpi=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)),checks,untested=new[]{"Native keyboard and IME interaction","System animation-disabled setting","Other monitor DPI values","Visual motion comparison against Windows Settings","Offline GitHub request from the graphical button"}},new JsonSerializerOptions{WriteIndented=true}));
        }
    }
    private async Task VerifyResizeMemoryAsync(string directory,Action<string,bool,string?> check)
    {
        var scale=GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this))/96d;
        using var process=System.Diagnostics.Process.GetCurrentProcess();
        var samples=new List<object>();
        var layouts=0;
        void CountLayout(object sender,SizeChangedEventArgs args)=>layouts++;
        AppWindow.Resize(new SizeInt32((int)(900*scale),(int)(800*scale)));
        await Task.Delay(800);
        process.Refresh();
        var first=process.PrivateMemorySize64;
        Nav.SizeChanged+=CountLayout;
        const int cycles=1000;
        try
        {
            for(var cycle=1;cycle<=cycles;cycle++)
            {
                var width=780+Math.Abs(125-cycle%250)*3;
                AppWindow.Resize(new SizeInt32((int)(width*scale),(int)(800*scale)));
                await Task.Delay(12);
                if(cycle%100!=0)continue;
                process.Refresh();
                samples.Add(new{cycle,layouts,privateBytes=process.PrivateMemorySize64,workingSetBytes=process.WorkingSet64});
            }
            await Task.Delay(1200);
        }
        finally { Nav.SizeChanged-=CountLayout; }
        process.Refresh();
        var last=process.PrivateMemorySize64;
        File.WriteAllText(Path.Combine(directory,"resize-memory.json"),JsonSerializer.Serialize(new
        {
            samples,layouts,firstPrivateBytes=first,lastPrivateBytes=last,deltaPrivateBytes=last-first
        },new JsonSerializerOptions{WriteIndented=true}));
        check("Live resizing coalesces intermediate layouts",layouts>10&&layouts<cycles*0.8,
            $"layouts={layouts}, private delta={last-first:N0} bytes");
        check("Content resumes automatic sizing and fills the final window",
            double.IsNaN(Nav.Width)&&double.IsNaN(Nav.Height)&&
            Math.Abs(Nav.ActualWidth-Root.ActualWidth)<1&&
            Math.Abs(Nav.ActualHeight-Root.RowDefinitions[1].ActualHeight)<1,
            $"content={Nav.ActualWidth}x{Nav.ActualHeight}, available={Root.ActualWidth}x{Root.RowDefinitions[1].ActualHeight}");
    }
    private async Task RecordDemoAsync(string directory)
    {
        // Capture this app only. PrintWindow includes native composition animations
        // in the rendered window. Separate popup PNGs are exported by verification.
        var framesDirectory=Path.Combine(directory,"frames");Directory.CreateDirectory(framesDirectory);
        var clock=System.Diagnostics.Stopwatch.StartNew();
        var marks=new List<object>();
        var timings=new List<(string Name,double Seconds)>();
        int index=0;
        async Task CaptureFor(int milliseconds)
        {
            var end=clock.ElapsedMilliseconds+milliseconds;
            while(clock.ElapsedMilliseconds<end)
            {
                var start=clock.ElapsedMilliseconds;
                var name=$"frame-{index++:D5}.png";
                timings.Add((name,clock.Elapsed.TotalSeconds));
                await SaveOwnWindowAsync(Path.Combine(framesDirectory,name));
                var remaining=50-(int)(clock.ElapsedMilliseconds-start);
                if(remaining>0) await Task.Delay(remaining);
            }
        }
        void Mark(string description)=>marks.Add(new{time=clock.Elapsed.TotalSeconds,description});
        SetTheme(ElementTheme.Dark);NavigateTo("主页");await CaptureFor(700);
        foreach(var page in new[]{"配置","AI","对话","关于","主页","配置"})
        {Mark("导航到"+page);NavigateTo(page);await CaptureFor(900);}
        var settings=((ISettingsHost)ContentFrame.Content).Settings;
        var combo=(ComboBox)settings.Editor("MC_VERSION");
        Mark("展开原生版本选择框");combo.IsDropDownOpen=true;await CaptureFor(1000);
        combo.IsDropDownOpen=false;await CaptureFor(400);
        Mark("展开高级配置");settings.Reveal("MC_RECONNECT_INITIAL_SECONDS");await CaptureFor(1500);
        Mark("聊天发送");NavigateTo("对话");await CaptureFor(500);
        ((ChatPage)ContentFrame.Content).SendForVerification("你好！这条消息仅发送到本地演示。");await CaptureFor(1300);
        var concat=new System.Text.StringBuilder("ffconcat version 1.0\n");
        for(var i=0;i<timings.Count;i++)
        {
            concat.AppendLine($"file 'frames/{timings[i].Name}'");
            var duration=i+1<timings.Count?timings[i+1].Seconds-timings[i].Seconds:.05;
            concat.AppendLine("duration "+duration.ToString("0.000000",System.Globalization.CultureInfo.InvariantCulture));
        }
        File.WriteAllText(Path.Combine(directory,"recording.ffconcat"),concat.ToString());
        File.WriteAllText(Path.Combine(directory,"recording-timeline.json"),JsonSerializer.Serialize(new{capture="Self-rendered native window. No input injection, no desktop capture. Popup may be excluded by PrintWindow.",marks,frameCount=timings.Count,duration=clock.Elapsed.TotalSeconds},new JsonSerializerOptions{WriteIndented=true}));
        NavigateTo("主页");
    }
    private async Task SaveOwnWindowAsync(string path)
    {
        var hwnd=WinRT.Interop.WindowNative.GetWindowHandle(this);
        GetWindowRect(hwnd,out var rect);
        var width=rect.Right-rect.Left;var height=rect.Bottom-rect.Top;
        var dc=GetDC(hwnd);var memory=CreateCompatibleDC(dc);var bitmap=CreateCompatibleBitmap(dc,width,height);var old=SelectObject(memory,bitmap);
        try
        {
            if(!PrintWindow(hwnd,memory,2)) {await SaveRenderAsync(Root,path);return;}
            SelectObject(memory,old);
            var header=new BitmapInfo{Size=(uint)Marshal.SizeOf<BitmapInfo>(),Width=width,Height=-height,Planes=1,BitCount=32,SizeImage=(uint)(width*height*4)};
            var pixels=new byte[width*height*4];
            if(GetDIBits(memory,bitmap,0,(uint)height,pixels,ref header,0)==0) throw new IOException("Own-window screenshot failed");
            for(var i=3;i<pixels.Length;i+=4) pixels[i]=255;
            File.WriteAllBytes(path,[]);var file=await StorageFile.GetFileFromPathAsync(path);
            using var stream=await file.OpenAsync(FileAccessMode.ReadWrite);
            var encoder=await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId,stream);
            encoder.SetPixelData(BitmapPixelFormat.Bgra8,BitmapAlphaMode.Ignore,(uint)width,(uint)height,96,96,pixels);await encoder.FlushAsync();
        }
        finally{SelectObject(memory,old);DeleteObject(bitmap);DeleteDC(memory);ReleaseDC(hwnd,dc);}
    }
    [StructLayout(LayoutKind.Sequential)] private struct WindowRect{public int Left,Top,Right,Bottom;}
    [StructLayout(LayoutKind.Sequential)] private struct BitmapInfo{public uint Size;public int Width,Height;public ushort Planes,BitCount;public uint Compression,SizeImage;public int XPelsPerMeter,YPelsPerMeter;public uint ColorsUsed,ColorsImportant;}
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hwnd,out WindowRect rect);
    [DllImport("user32.dll")] private static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr hwnd,IntPtr dc);
    [DllImport("user32.dll")] private static extern bool PrintWindow(IntPtr hwnd,IntPtr dc,uint flags);
    [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] private static extern bool DeleteDC(IntPtr dc);
    [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleBitmap(IntPtr dc,int width,int height);
    [DllImport("gdi32.dll")] private static extern IntPtr SelectObject(IntPtr dc,IntPtr obj);
    [DllImport("gdi32.dll")] private static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] private static extern int GetDIBits(IntPtr dc,IntPtr bitmap,uint start,uint lines,[Out] byte[] data,ref BitmapInfo info,uint usage);
    private static IEnumerable<DependencyObject> Descendants(DependencyObject parent)
    {
        for(var i=0;i<VisualTreeHelper.GetChildrenCount(parent);i++)
        {
            var child=VisualTreeHelper.GetChild(parent,i);yield return child;
            foreach(var descendant in Descendants(child))yield return descendant;
        }
    }
    private static async Task SaveRenderAsync(FrameworkElement element,string filePath)
    {
        var bitmap=new RenderTargetBitmap();await bitmap.RenderAsync(element);
        if(bitmap.PixelWidth==0||bitmap.PixelHeight==0) return;
        var pixels=await bitmap.GetPixelsAsync();
        var file=await StorageFile.GetFileFromPathAsync(CreateFile(filePath));
        using var stream=await file.OpenAsync(FileAccessMode.ReadWrite);
        var encoder=await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId,stream);
        encoder.SetPixelData(BitmapPixelFormat.Bgra8,BitmapAlphaMode.Premultiplied,(uint)bitmap.PixelWidth,(uint)bitmap.PixelHeight,96,96,pixels.ToArray());
        await encoder.FlushAsync();
        static string CreateFile(string path) {File.WriteAllBytes(path,[]);return path;}
    }
}
