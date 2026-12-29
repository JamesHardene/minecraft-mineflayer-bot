# MCBot Minecraft 挂机机器人

## Windows x64

从 [GitHub Releases](https://github.com/JamesHardene/minecraft-mineflayer-bot/releases/latest) 下载一个文件即可。两个版本共用同一套 WinUI 3 界面和 Rust 后端。

- [MCBot_lite.exe](https://github.com/JamesHardene/minecraft-mineflayer-bot/releases/latest/download/MCBot_lite.exe) 复用本机运行库，缺少组件时从微软下载并校验。
- [MCBot.exe](https://github.com/JamesHardene/minecraft-mineflayer-bot/releases/latest/download/MCBot.exe) 内置 .NET 和 Windows App Runtime，适合无法联网安装运行库的环境。

首次使用按向导填写服务器地址和机器人 ID。参见 [Windows 源码与构建说明](desktop/README.md)。

## Debian Linux

基于纯 Rust 静态单二进制 `mcbot` 构建的 Debian `systemd` 后台挂机机器人。进程独立于 SSH 会话运行，零 Node.js / npm 运行时依赖，支持断线指数退避重连、开机自启、纯终端交互面板 `mcbot`、Matrix 反作弊友好挂机模式，以及内置 **AI 私信自动回复** 与 **中文 Minecraft Wiki (`zh.minecraft.wiki`) 实时检索**。

- **运行时**：纯 Rust 静态单二进制（`musl` 静态链接，`amd64` / `arm64`，运行内存约 5–15 MB）
- **登录模式**：仅支持 **离线模式（`offline`）**，计算标准离线 v3 UUID，不提供 Microsoft / Mojang 正版认证
- **协议范围**：`1.21.5` ~ `26.1`（`26.1.1` / `26.1.2`），协议号 **`770` ~ `775`**；默认 `MC_VERSION=26.1`，支持 `MC_VERSION=auto` 通过 Status Ping 自动探测
- **目标系统**：Debian 11/12 及兼容的 `systemd` Linux 发行版

---

## 核心特性

- **单二进制一体化**：`/usr/local/bin/mcbot` 同时承担后台守护进程（`mcbot daemon`）、交互式管理菜单与 UTC+8 聊天控制台（`mcbot` / `mcbot chat`）及原子配置管理（`mcbot config-admin`）。
- **白名单极简解码**：Play 阶段仅解析核心包（~17 个），其余 125+ 区块/实体/粒子包零拷贝直接丢弃，极低 CPU 与内存占用。
- **Matrix AntiCheat 友好挂机**：
  - Configuration 阶段仅发送一次 `minecraft:brand=vanilla` 与 `client_information`，Play 阶段绝不重复发送。
  - `login` / `respawn` 跨维度严格按到达顺序响应 `synchronize_player_position`（`teleport_confirm` + 原坐标 `position_look`），立即响应 `ping`→`pong`、`keep_alive` 与 `chunk_batch_finished`。
  - 默认关闭物理模拟（`MC_PHYSICS_ENABLED=false`），不发送空转移动包与 `tick_end`；支持 `MC_STOP_ON_KICK=true` 与 `MC_DEBUG_PACKETS` 60 包环形诊断缓冲。
- **AI 私信自动回复（多协议 + Wiki 联动）**：
  - 独立 `9. AI 设置` 菜单（或 `mcbot ai`），支持一键配置向导、自动探测协议、在线拉取模型列表、流式测速与工具调用自测。
  - 原生兼容 **OpenAI Responses**、**OpenAI Chat Completions**、**Anthropic Messages**、**Google Gemini** 四种协议，支持纯域名、`/v1` 或完整端点地址。
  - 接入 `zh.minecraft.wiki`：支持 **Tool Calling 自主查 Wiki**、**`pre_search` 智能前置检索**、中转站不支持工具时自动降级与 30 分钟熔断、按查询次数动态发送“我想想”防干等提示、追问自动复用最近一次 Wiki 上下文。
- **安全更新与网络偏好复用**：`mcbot update` 从 GitHub Release 拉取部署包并校验 **SHA-256 + MD5**；首次安装自动测速选出最优 GitHub 通道并缓存至 `.network.env`，后续原地更新直接复用跳过重复测速。

---

## 快速安装

### 方式一：一键引导安装（推荐）

在 Debian 主机上下载并运行引导脚本 `install.sh`：

```bash
curl --proto '=https' --proto-redir '=https' -fsSL \
  [https://raw.githubusercontent.com/JamesHardene/minecraft-mineflayer-bot/main/install.sh](https://raw.githubusercontent.com/JamesHardene/minecraft-mineflayer-bot/main/install.sh) \
  -o install-minecraft-bot-bootstrap.sh
chmod +x install-minecraft-bot-bootstrap.sh
sudo ./install-minecraft-bot-bootstrap.sh
```

说明：
- 默认拉取 GitHub 最新正式 Release（`MCBOT_RELEASE_TAG=latest`），自动校验 SHA-256（及 MD5）并调用正式安装器。
- 若主机已存在 `/etc/minecraft-bot/minecraft-bot.env`，重跑脚本会自动跳过交互配置、保留原配置执行原地更新；如需重新填写配置，可设置 `MCBOT_RECONFIGURE=1`。
- 如需指定版本、非交互安装或暂不启动：

```bash
# 固定安装指定 Release
sudo MCBOT_RELEASE_TAG=v2.0.4 ./install-minecraft-bot-bootstrap.sh

# 非交互环境变量安装（密码建议交互输入，自动化时请使用短生命周期环境变量）
sudo env \
  MC_HOST=play.example.com \
  MC_PORT=25565 \
  MC_USERNAME=BotName \
  MC_VERSION=26.1 \
  MC_SERVER_NAME="我的服务器" \
  MCBOT_NO_START=1 \
  ./install-minecraft-bot-bootstrap.sh
```

> 若在 GitHub 受限环境中无法拉取 Release 校验文件，可显式传入 `MCBOT_RELEASE_TAG` 与 `MCBOT_RELEASE_SHA256`（64 位十六进制值），或通过 `MCBOT_GITHUB_MIRRORS` 追加自定义镜像。

### 方式二：本地目录直接安装

解压部署包后，在目录内运行正式安装器：

```bash
chmod +x install-minecraft-bot.sh

sudo ./install-minecraft-bot.sh \
  --host play.example.com \
  --port 25565 \
  --username BotName \
  --server-name "我的服务器"
```

常用安装选项：
- `--version VERSION`：指定协议版本（支持 `1.21.5` ~ `26.1`，默认 `26.1`，传入 `auto` 启用自动探测）。
- `--password PASSWORD`：设置服务器登录插件 `/l` 密码（生产环境更推荐通过 `MC_LOGIN_PASSWORD` 环境变量或安装后用 `mcbot` 菜单 3 / `sudoedit` 配置，避免出现在 shell history）。
- `--no-start`：完成安装并启用开机自启，但不立即启动服务。
- `--reprobe-network`：强制重新测速 GitHub 通道（等价于 `MCBOT_REPROBE_NETWORK=1`）。

### 安装目录与权限布局

| 路径 | 用途 | 权限 |
| --- | --- | --- |
| `/opt/minecraft-bot` | `VERSION`、`.network.env` 及部署元数据 | `root:root` |
| `/usr/local/bin/mcbot` | 全局 Rust 单二进制（守护进程 + 管理终端 + 配置管理） | `0755` |
| `/etc/minecraft-bot/minecraft-bot.env` | 唯一运行配置文件（含敏感密码与 API Key） | `0640` (`root:minecraft-bot`) |
| `/var/lib/minecraft-bot/status.json` | 实时运行状态（dirty-flag 原子写入） | `minecraft-bot` |
| `/run/minecraft-bot/control.sock` | 本机聊天与指令控制 Unix Socket | `0660` (`minecraft-bot` 组可读写) |
| `/etc/systemd/system/minecraft-bot.service` | `systemd` 服务单元 | `0644` |
| `/usr/local/sbin/mcbot-{config,update,uninstall}` | 受控配置写入、原地更新与卸载脚本 | `0750` |

> 通过 `sudo` 安装时会自动将当前用户加入 `minecraft-bot` 组；重新登录或执行 `newgrp minecraft-bot` 后即可免 `sudo` 使用 `mcbot say` / `mcbot chat`。

---

## `mcbot` 终端面板与命令

直接运行 `mcbot` 进入交互式主菜单（顶部直接展示当前版本号、服务状态及完整运行状态信息，回车刷新，`0`/`q`/`Ctrl+C` 退出）：

```text
  1. 进入对话    2. 编辑配置    3. 查看日志
  4. 停止服务    5. 检查更新    6. 卸载
  7. AI 设置     0. 退出        (回车刷新)
```

### 命令行快捷用法

```bash
mcbot                  # 进入交互式主菜单（直接展示详细状态）
mcbot once             # 单次打印状态面板（等同 mcbot status）
mcbot watch            # 实时刷新状态面板（按 q 退出）
mcbot say "大家好"      # 在游戏聊天栏发言
mcbot command list     # 发送 Minecraft 指令 /list
mcbot chat             # 进入持续交互聊天/指令控制台（固定 UTC+8 时间戳，:status / :help / :quit）
mcbot ai               # 直接进入 AI 设置菜单
mcbot start|stop|restart  # 控制 systemd 服务
mcbot logs             # 实时跟踪 journalctl 服务日志
mcbot update           # 检查 GitHub 最新 Release 并原地更新
mcbot version          # 查看当前安装版本
mcbot help             # 查看命令帮助
```

- **菜单 2（编辑配置）**：按编号点选修改，未保存项会以黄色 `*` 标出；默认显示常用连接/登录项，按 `a` 展开/收起高级项，按 `s` 原子保存并自动重启服务。密码输入不回显，输入 `CLEAR` 可清除。
- **菜单 1 / `mcbot chat`**：普通文本作为聊天发送，以 `/` 开头的内容作为 Minecraft 指令发送；所有控制命令仅通过本机 Unix Socket 发送给守护进程，不会在宿主机 shell 执行。

---

## AI 私信自动回复与 Minecraft Wiki 检索

机器人监听游戏内收到的**私信**（兼容原版 `whispers`、常见中文/Essentials 风格 `[玩家 -> 我] 内容` 及自定义正则 `MC_AI_WHISPER_REGEX`），通过 `MC_AI_REPLY_COMMAND`（默认 `/m`）自动回复，支持按字数自动分段发送。

在主菜单选 **`9`** 或直接运行 `mcbot ai` 进入独立设置界面，底部提供一组快捷操作：

| 快捷键 | 功能 |
| --- | --- |
| `w` | **一键配置向导**：按步骤输入 Key/地址 → 自动探测协议与模型 → 设思考强度/速度档位 → 流式测速 → 速率与上下文限制 |
| `m` | **拉取并选择模型**：调用 `/models` 拉取列表，支持分页与 `/关键词` 筛选 |
| `t` | **流式测速**：实测连通性、命中协议、首字延迟（TTFT）、整体耗时与输出速度（tok/s、字/s） |
| `f` | **工具调用自测**：用真实 MC 问题测试 `search_minecraft_wiki` 在 Responses / Chat 端点是否可用；若仅 Chat 可用可一键锁定 `openai_chat`，若中转站剥离 tools 可一键切换为 `pre_search` |
| `k` | **测试 Wiki**：直接测试 `zh.minecraft.wiki` 提词与章节抽取效果 |
| `p` | **测试私信匹配**：粘贴一条游戏聊天日志验证私信解析规则或自定义正则 |
| `c` | **清空上下文**：清空在线机器人的玩家对话缓存与工具能力熔断缓存 |
| `s` | **保存并重启**：原子写入配置并重启 `minecraft-bot.service` |

### 支持的 AI 协议（`MC_AI_PROTOCOL`）

- `auto`（默认）：根据地址特征自动识别；OpenAI 兼容地址优先尝试 `/v1/responses`，遇端点不支持时自动回退 `/v1/chat/completions`。
- `openai_responses`：OpenAI Responses API（`/v1/responses`）
- `openai_chat`：OpenAI Chat Completions API（`/v1/chat/completions`）
- `anthropic`：Anthropic Messages API（`/v1/messages`）
- `gemini`：Google Gemini API（`/v1beta/models/...`）

`MC_AI_API_URL` 可直接填写纯域名（如 `https://api.example.com`）、带 `/v1` 前缀或完整端点路径。

### Minecraft Wiki 查询模式（`MC_AI_WIKI_MODE`）

| 模式 | 说明 |
| --- | --- |
| `auto`（默认） | 优先通过模型 Tool Calling 自主查 `zh.minecraft.wiki`；若 `/v1/responses` 静默忽略或不支持 tools，自动降级尝试 `openai_chat`，均不可用时写入 30 分钟熔断缓存并直接走前置检索 |
| `pre_search` | **智能前置检索（推荐中转站使用）**：仅对 MC 相关问题直接查 Wiki 并注入参考资料，完全跳过 Tool Calling 探测，重启后首句即 0 额外等待 |
| `always` | 每条私信均尝试前置检索 Wiki |
| `prefix` | 仅当私信以 `wiki `（或 `查wiki `）开头时触发检索 |
| `off` | 关闭 Wiki 检索 |

---

## 离线登录、协议版本与反作弊说明

### 离线登录与插件自动登录

- 本程序仅支持 `offline` 模式，适用于明确开启 `online-mode=false` 且获授权的服务器。若旧配置中残留 `MC_AUTH=microsoft`，或目标服务器启用了正版加密（`encryption_begin`），进程将明确报错并拒绝登录。
- 若服务器使用登录插件，配置 `MC_LOGIN_PASSWORD` 后，机器人每次进入世界后会等待 `MC_LOGIN_DELAY_SECONDS`（默认 3 秒）并发送 `MC_LOGIN_COMMAND`（默认 `/l`）+ 密码。未配置密码时不发送。

### 支持的 Minecraft 版本与协议号

| 协议号 | Minecraft 版本 |
| --- | --- |
| `770` | `1.21.5` |
| `771` | `1.21.6` |
| `772` | `1.21.7` / `1.21.8` |
| `773` | `1.21.9` / `1.21.10` |
| `774` | `1.21.11` |
| `775` | `26.1` / `26.1.1` / `26.1.2` |

### 物理模拟与反作弊兼容性（`MC_PHYSICS_ENABLED`）

- 默认 `MC_PHYSICS_ENABLED=false`：不主动发送客户端物理移动包与 `tick_end`，跳过 Anti-AFK 视角转动，仅保持在线、响应传送确认/心跳与聊天指令收发，兼容 Matrix AntiCheat 等严格反作弊环境。
- 如需开启轻量 Anti-AFK，可在 `mcbot` 菜单 `3 → a` 展开高级项将 `MC_PHYSICS_ENABLED` 改为 `true`（`MC_ANTIAFK` 默认 `true`，每 45 秒加随机抖动微调视角，且推迟至入服登录后执行）。

---

## 网络探测、原地更新与卸载

- **首次安装**：自动对 GitHub 直连（`https://github.com`）与镜像测速，选出延迟最低的通道写入 `/opt/minecraft-bot/.network.env`。
- **原地更新（`mcbot update` / 菜单 7）**：自动复用 `.network.env` 中的 `GITHUB_BASE_URL` 下载最新 Release，执行 **MD5 + SHA-256** 校验并平滑替换 `/usr/local/bin/mcbot`。
- **强制重新测速**：

```bash
sudo MCBOT_REPROBE_NETWORK=1 /usr/local/sbin/mcbot-update
# 或本地安装器：
sudo ./install-minecraft-bot.sh --reprobe-network
```

- **卸载**：推荐使用 `mcbot` 主菜单 **`6. 卸载`**（输入 `UNINSTALL` 确认），或直接运行：

```bash
sudo /usr/local/sbin/mcbot-uninstall
```

该操作会停止并移除 `systemd` 服务、`/usr/local/bin/mcbot`、`/opt/minecraft-bot`、`/etc/minecraft-bot`、`/var/lib/minecraft-bot` 以及 `minecraft-bot` 系统用户/组。

## v2.0.1 性能与诊断

- 原配置可以直接使用。明确选择 Gemini 且允许多段时，普通私信及前置检索默认尝试流式回复。首段达到字数上限并收到后续文字时可提前发送。工具调用保持完整响应。可设置 `MC_AI_STREAM=false` 关闭，其他协议可设置 `true` 试用。部分不支持流式的 HTTP 错误会触发一次普通请求重试。
- AI 菜单 `t` 测试短回答，`tt` 测试长回答，显示响应头、首个 SSE 数据块、首字和文本事件数。`k` 显示当前进程的 Wiki 缓存及网络请求次数。
- Wiki 超时覆盖整次查询。主词条正文返回后，其他词条最多再等 900 毫秒，且不超过查询总时限。超时可能使参考资料减少。
- 日志中 `firstQueuedMs` 从处理私信到首段进入发送队列为止，P50 和 P95 统计最近最多 100 条成功入队的回复，不含服务器投递时间。模型计时按最终 HTTP 请求记录。

## v2.0.2 并发排队与界面精简

- **AI 超并发短暂排队**：达到 `MC_AI_MAX_CONCURRENT` 上限时不再直接丢弃，改为 FIFO 公平排队（等待队列上限 `2×并发`，范围 4–16，最长等待 15 秒）；等待超过 1 秒自动提示「当前问的人较多，稍等一下」，队满或超时自动回复提示。
- **单人处理中连发暂存**：同一玩家在上一句尚未回复完成时继续发私信，会暂存并自动合并追问（首次回复「先等一下，我回完上一句马上接着回你。」），待上一句发完后自动带上下文接着回复。
- **全局 `/m` 发信节流**：所有 AI 私信回复与提示通过全局发信节流器按最小间隔（复用分段间隔并限制在 350–2000 ms）串行发送，避免多人同时回包触发服务器反刷屏踢出。
- **主界面精简**：主菜单顶部直接展示完整运行状态信息，移除「详细状态」与「重启服务」菜单项（命令行 `mcbot once`/`status`/`watch`/`restart` 保持兼容）。

## v2.0.3 聊天占位符解析修复

- 修复插件服的聊天内容被显示为 `%s (...)` 的问题，支持 `%s`、`%1$s`、`%2$s` 和 `%%` 替换。
- `translate` 带有 `fallback` 模板时，使用 `with` 参数完成模板替换。兼容嵌套组件、中文内容和附加文本，保留原版翻译键与未知键的兜底行为。
- 添加回归测试，覆盖位置参数、缺失参数、百分号转义、异常索引和嵌套消息。
- Windows 桌面版提供轻量和完整两种单文件。

## v2.0.4 自动复活和聊天记录查找

机器人收到自己的死亡通知或生命值归零时立即请求复活。Windows 的历史查找面板支持按内容和时间搜索、复制正文、定位高亮原文。详见 [更新说明](release-notes/v2.0.4.md)。
