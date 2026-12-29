# Fluent Server icon

This is Microsoft's `Server24Regular` icon from Fluent System Icons.

- Repository [microsoft/fluentui-system-icons](https://github.com/microsoft/fluentui-system-icons)
- Upstream SVG [ic_fluent_server_24_regular.svg](https://github.com/microsoft/fluentui-system-icons/blob/main/assets/Server/SVG/ic_fluent_server_24_regular.svg)
- License [MIT](LICENSE.txt), copyright Microsoft Corporation
- The checked-in SVG is the exact geometry and 24 × 24 viewBox read from the upstream source. Its shape matches `Server24Regular` in the locally available official `@fluentui/react-icons` package version `2.0.348`.
- `Views/FluentServerIcon.cs` preserves the path coordinates and viewBox in a native XAML `Path` and `Canvas`. Only the solid color is supplied by the current Windows `TextFillColorPrimaryBrush` theme resource.
- The path's visible bounds are x = 6…18 and y = 2…22. Both center on 12 in the original viewBox. No per-icon translation, margin offset or shape tracing is applied.

The previous `Segoe Fluent Icons` E968 font glyph used a full-em advance with an asymmetric ink box. Centering the text element therefore left its actual drawing slightly left of the surrounding tile's center. The new vector removes that font-metric dependency while keeping Microsoft's artwork unchanged.
