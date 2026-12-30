using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

namespace MCBot.Views;

internal static class Ui
{
    public static Brush Brush(string key) => (Brush)Application.Current.Resources[key];
    public static TextBlock Text(string text,string? style=null,bool secondary=false)
    {
        var block=secondary ? (TextBlock)Microsoft.UI.Xaml.Markup.XamlReader.Load("<TextBlock xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' Foreground='{ThemeResource TextFillColorSecondaryBrush}' TextWrapping='Wrap'/>") : new TextBlock{TextWrapping=TextWrapping.Wrap};
        block.Text=text;
        if(style!=null) block.Style=(Style)Application.Current.Resources[style];
        return block;
    }
    public static FontIcon Icon(string glyph,int size=20) => new(){Glyph=glyph,FontSize=size,HorizontalAlignment=HorizontalAlignment.Center,VerticalAlignment=VerticalAlignment.Center};
    public static Border Card(UIElement content,Thickness? padding=null)
    {
        var card=(Border)Microsoft.UI.Xaml.Markup.XamlReader.Load("<Border xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' Background='{ThemeResource CardBackgroundFillColorDefaultBrush}' BorderBrush='{ThemeResource CardStrokeColorDefaultBrush}' BorderThickness='1' CornerRadius='8'/>");
        card.Padding=padding??new Thickness(20); card.Child=content;
        return card;
    }
    public static StackPanel Column(double spacing=4) => new(){Spacing=spacing};
    public static StackPanel Section(string title)
    {
        var section=Column(8);
        section.Children.Add(Text(title,"SubtitleTextBlockStyle"));
        return section;
    }
    public static SettingRow Row(string title,string detail,FrameworkElement control,string? glyph=null) => new(title,detail,control,glyph);
    public static ToggleSwitch Toggle(string name,bool isOn=false)
    {
        // The pinned WinUI template uses a 40px track, a 12px content gap and
        // a 154px default minimum width. A track-only switch needs an explicit
        // width as well as empty content so that its visible edge aligns with
        // the other row editors. The native template and TogglePattern remain.
        var toggle=new ToggleSwitch
        {
            IsOn=isOn,OnContent="",OffContent="",MinWidth=0,Width=40,
            HorizontalAlignment=HorizontalAlignment.Right,
            VerticalAlignment=VerticalAlignment.Center
        };
        AutomationProperties.SetName(toggle,name);
        return toggle;
    }
    public static Border Group(params UIElement[] rows)
    {
        var panel=Column(0);
        for(var i=0;i<rows.Length;i++)
        {
            if(i>0)
            {
                var line=(Border)Microsoft.UI.Xaml.Markup.XamlReader.Load("<Border xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' Height='1' Background='{ThemeResource DividerStrokeColorDefaultBrush}'/>");
                panel.Children.Add(line);
            }
            panel.Children.Add(rows[i]);
        }
        return Card(panel,new Thickness(0));
    }
    public static Button Button(string name,string? glyph=null,bool accent=false)
    {
        var button=new Button{MinWidth=96};
        button.HorizontalContentAlignment=HorizontalAlignment.Center;
        button.VerticalContentAlignment=VerticalAlignment.Center;
        var p=new StackPanel{Orientation=Orientation.Horizontal,Spacing=8,VerticalAlignment=VerticalAlignment.Center};
        if(glyph!=null) p.Children.Add(Icon(glyph,16));
        var label=Text(name); label.VerticalAlignment=VerticalAlignment.Center;
        p.Children.Add(label); button.Content=p;
        if(accent) button.Style=(Style)Application.Current.Resources["AccentButtonStyle"];
        AutomationProperties.SetName(button,name);
        return button;
    }
    public static Button DestructiveButton(string name)
    {
        var button=Button(name);
        foreach(var (suffix,color) in new[]{("",0xC42B1C),("PointerOver",0xAE2518),("Pressed",0x951D13)})
        {
            button.Resources["ButtonBackground"+suffix]=new SolidColorBrush(ColorHelper.FromArgb(255,(byte)(color>>16),(byte)(color>>8),(byte)color));
            button.Resources["ButtonForeground"+suffix]=new SolidColorBrush(Colors.White);
        }
        button.Background=(Brush)button.Resources["ButtonBackground"];
        button.Foreground=(Brush)button.Resources["ButtonForeground"];
        return button;
    }
    public static StackPanel PageBody(string title,string subtitle) =>
        PageBody(Text(title,"TitleTextBlockStyle"),Text(subtitle,"BodyTextBlockStyle",true));
    public static StackPanel PageBody(TextBlock title,TextBlock subtitle,FrameworkElement? trailing=null)
    {
        var body=Column(24); body.MaxWidth=1120;
        body.HorizontalAlignment=HorizontalAlignment.Stretch;
        body.VerticalAlignment=VerticalAlignment.Top;
        var header=Column(6);
        header.Children.Add(title);
        header.Children.Add(subtitle);
        if(trailing==null)body.Children.Add(header);
        else
        {
            var row=new Grid{ColumnSpacing=16};
            row.ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});
            row.ColumnDefinitions.Add(new(){Width=GridLength.Auto});
            row.Children.Add(header);
            Grid.SetColumn(trailing,1);
            row.Children.Add(trailing);
            body.Children.Add(row);
        }
        return body;
    }
    public static Grid PageCanvas(UIElement content,Thickness? padding=null)
    {
        // Keep the scrolling surface at viewport width. The inner Grid layout
        // alone owns the constrained page body and its horizontal alignment,
        // independently of ScrollContentPresenter extent/alignment handling.
        var canvas=new Grid{Tag="PageCanvas",Padding=padding??new Thickness(36,24,36,36)};
        canvas.Children.Add(content);
        return canvas;
    }
    public static ScrollViewer Scroll(UIElement content) => new()
    {
        Content=PageCanvas(content),HorizontalScrollMode=ScrollMode.Disabled,
        HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled,
        VerticalScrollBarVisibility=ScrollBarVisibility.Auto,
        HorizontalContentAlignment=HorizontalAlignment.Stretch,
        VerticalContentAlignment=VerticalAlignment.Top
    };
}

internal sealed class SettingRow : Grid
{
    public string Title { get; }
    public StackPanel Labels { get; }
    public FrameworkElement Editor { get; }
    public FontIcon? LeadingIcon { get; }
    public bool IsCompact { get; private set; }
    private readonly int labelColumn;
    private readonly double editorMaxWidth;

    public SettingRow(string title,string detail,FrameworkElement editor,string? glyph)
    {
        Title=title; Editor=editor; editorMaxWidth=editor.MaxWidth;
        MinHeight=66; Padding=new Thickness(20,12,20,12); ColumnSpacing=16;
        if(glyph!=null)
        {
            ColumnDefinitions.Add(new(){Width=GridLength.Auto});
            LeadingIcon=Ui.Icon(glyph); Children.Add(LeadingIcon);
            labelColumn=1;
        }
        ColumnDefinitions.Add(new(){Width=new GridLength(1,GridUnitType.Star)});
        ColumnDefinitions.Add(new(){Width=GridLength.Auto});
        // A wide row fills its complete height. A collapsed second row consumes
        // neither height nor spacing, including when MinHeight adds spare room.
        RowDefinitions.Add(new(){Height=new GridLength(1,GridUnitType.Star)});
        RowDefinitions.Add(new(){Height=new GridLength(0)});
        Labels=Ui.Column(3); Labels.VerticalAlignment=VerticalAlignment.Center;
        Labels.Children.Add(Ui.Text(title));
        if(detail.Length>0) Labels.Children.Add(Ui.Text(detail,"CaptionTextBlockStyle",true));
        SetColumn(Labels,labelColumn); Children.Add(Labels);
        SetColumn(editor,labelColumn+1); editor.VerticalAlignment=VerticalAlignment.Center;
        editor.HorizontalAlignment=HorizontalAlignment.Right; Children.Add(editor);
        SizeChanged+=(_,args)=>
        {
            if(args.NewSize.Width!=args.PreviousSize.Width)UpdateLayoutMode();
        };
    }

    private void UpdateLayoutMode()
    {
        var containsToggle=Editor is ToggleSwitch || Editor is Panel panel&&panel.Children.OfType<ToggleSwitch>().Any();
        var compact=!containsToggle&&(ActualWidth<360||((Editor is StackPanel or TextBox or NumberBox or ComboBox or PasswordBox or HyperlinkButton)&&ActualWidth<600));
        var iconSpace=LeadingIcon==null?0:LeadingIcon.ActualWidth+ColumnSpacing;
        var limit=Math.Min(editorMaxWidth,Math.Max(0,ActualWidth-Padding.Left-Padding.Right-iconSpace));
        if(Editor.MaxWidth!=limit)Editor.MaxWidth=limit;
        if(compact==IsCompact)return;
        IsCompact=compact;
        RowDefinitions[0].Height=IsCompact?GridLength.Auto:new GridLength(1,GridUnitType.Star);
        RowDefinitions[1].Height=IsCompact?GridLength.Auto:new GridLength(0);
        RowSpacing=IsCompact?10:0;
        SetRow(Editor,IsCompact?1:0);
        SetColumn(Editor,IsCompact?labelColumn:labelColumn+1);
        SetColumnSpan(Editor,IsCompact?2:1);
        SetColumnSpan(Labels,IsCompact?2:1);
        Editor.HorizontalAlignment=IsCompact?HorizontalAlignment.Left:HorizontalAlignment.Right;
    }
}

internal sealed record VerticalAlignmentGroup(string Name,FrameworkElement[] Elements);
