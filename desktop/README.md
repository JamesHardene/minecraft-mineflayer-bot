# MCBot Windows x64

桌面版使用 WinUI 3。首次启动会把程序解压到 `%LOCALAPPDATA%\MCBot.Launcher`，用户配置、聊天记录和日志位于 `%LOCALAPPDATA%\MCBot`。分享时只需发送生成的单个 EXE，请勿附带用户数据目录。

## 从源码构建

在 Windows x64 上安装 PowerShell 7、Visual Studio C++ 桌面开发工具及 Windows SDK、Rust stable MSVC x64 和 [global.json](global.json) 指定的 .NET SDK。首次构建需要访问 NuGet 和 crates.io。启动器使用 Windows 自带的 .NET Framework 4.x 编译器。

在仓库根目录打开 PowerShell，运行以下命令。

```powershell
Set-Location desktop
cargo test --locked
./build-winui.ps1 -Lite -Test
./build-winui.ps1 -Full
```

两个单文件位于仓库的 `dist/MCBot-Release-x64/` 目录。

| 文件 | 运行库 |
| --- | --- |
| MCBot_lite.exe | 优先使用已安装的 .NET 10 和 Windows App Runtime 1.8。缺少时下载并验证 SHA-256，Windows App Runtime 安装可能受系统权限限制。 |
| MCBot.exe | 随程序提供 .NET 和 Windows App Runtime。 |

## 聊天语言

构建脚本会执行 `./prepare-language.ps1`，按 Java 版 26.1.2 资源索引 30 中的对象 ID 查找简体中文资源。优先复用 Minecraft 本地缓存，缺失时从 Mojang 官方资源服务器下载并校验 SHA-256。只有聊天相关词条会嵌入程序，运行时无需访问翻译服务。直接运行 dotnet 命令前请先在 desktop 目录执行该脚本。

## 代码与测试

- [MCBot.WinUI](MCBot.WinUI) 包含桌面界面、配置、聊天、日志和更新检查。
- [Launcher](Launcher) 负责压缩打包、解压验证和运行库检测。
- [Rust 后端](../src) 与 Linux 共用。构建脚本先检查桌面协议标识，再将后端打包为 `backend/mcbot-core.exe`。
- [MCBot.CoreTests](MCBot.CoreTests) 通过 `-Test` 运行，使用独立配置和本机回环服务。

[自动构建](../.github/workflows/windows.yml) 在推送到 main、向 main 提交拉取请求或手动触发时运行。Windows 构建产物在 Actions 的 `MCBot-Windows-x64` 中下载。推送 v 开头的标签时，[发布流程](../.github/workflows/release.yml) 复用同一构建，等待 Windows 和 Debian 都通过后一起发布。

Windows 源码在 v2.0.3 发布后合入。查看这一版的桌面实现请使用 main 分支的首次 Windows 集成提交，原 v2.0.3 标签仅包含当时的 Linux 源码。
