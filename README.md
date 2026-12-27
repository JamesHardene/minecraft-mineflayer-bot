# Debian Mineflayer 挂机机器人

基于 [Mineflayer](https://github.com/PrismarineJS/mineflayer) 的 Debian `systemd` 后台挂机机器人。进程独立于 SSH 会话运行，支持断线指数退避重连、开机自启、纯终端交互面板 `mcbot`、反作弊友好挂机模式，以及内置 **AI 私信自动回复** 与 **中文 Minecraft Wiki (`zh.minecraft.wiki`) 实时检索**。

- **运行基线**：Node.js 24 LTS（最低 Node.js 22）、Mineflayer `4.39.1`
- **默认协议**：`MC_VERSION=26.1`（可改为其他受支持版本，或设为 `auto` 自动探测）
- **目标系统**：Debian 11/12 及兼容的 `systemd` Debian 派生系统

---

## 核心特性

- **后台常驻与优雅管理**：由 `systemd` 托管（`minecraft-bot.service`），支持 `mcbot` 交互式数字菜单与单行 CLI 控制。
- **反作弊友好挂机**：默认关闭客户端物理模拟（`MC_PHYSICS_ENABLED=false`）并声明 `vanilla` 客户端标识，避免登录冻结期或高延迟下的异常移动包触发 Matrix 等反作弊踢出。
- **双认证与插件自动登录**：支持 `offline` 离线模式与 `microsoft` 正版设备码登录；支持入服后自动发送 `/l 密码`（密码受 `0640` 权限与日志脱敏保护）。
- **AI 私信自动回复（多协议 + Wiki 联动）**：
  - 独立 `9. AI 设置` 菜单（或 `mcbot ai`），支持一键配置向导、自动探测协议、在线拉取模型列表、流式测速与工具调用自测。
  - 原生兼容 **OpenAI Responses**、**OpenAI Chat Completions**、**Anthropic Messages**、**Google Gemini** 四种协议，支持纯域名、`/v1` 或完整端点地址。
  - 接入 `zh.minecraft.wiki`：支持 **Tool Calling 自主查 Wiki**、**`pre_search` 智能前置检索**、中转站不支持工具时自动降级与 30 分钟熔断、按查询次数动态发送“我想想”防干等提示、追问自动复用最近一次 Wiki 上下文。
- **安全更新与网络偏好复用**：`mcbot update` 从 GitHub Release 拉取部署包并校验 **SHA-256 + MD5**；首次安装自动测速选出最优 GitHub 通道与 npm registry 并缓存至 `.network.env`，后续原地更新直接复用偏好跳过重复测速。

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
sudo MCBOT_RELEASE_TAG=v1.0.27 ./install-minecraft-bot-bootstrap.sh

# 非交互环境变量安装（密码建议交互输入，自动化时请使用短生命周期环境变量）
sudo env \
  MC_HOST=play.example.com \
  MC_PORT=25565 \
  MC_USERNAME=BotName \
  MC_AUTH=offline \
  MC_VERSION=26.1 \
  MC_SERVER_NAME="我的服务器" \
  MCBOT_NO_START=1 \
  ./install-minecraft-bot-bootstrap.sh
```

> 若在 GitHub 受限环境中无法拉取 Release 校验文件，可显式传入 `MCBOT_RELEASE_TAG` 与 `MCBOT_RELEASE_SHA256`（64 位十六进制值），或通过 `MCBOT_GITHUB_MIRRORS` 追加自定义镜像。

### 方式二：本地目录直接安装

克隆仓库或解压部署包后，在目录内运行正式安装器：

```bash
chmod +x install-minecraft-bot.sh

# 离线模式服务器
sudo ./install-minecraft-bot.sh \
  --offline \
  --host play.example.com \
  --port 25565 \
  --username BotName \
  --server-name "我的服务器"

# Microsoft 正版账号
sudo ./install-minecraft-bot.sh \
  --host play.example.com \
  --port 25565 \
  --username your-account@example.com \
  --auth microsoft \
  --server-name "我的服务器"
```

常用安装选项：
- `--version VERSION`：指定协议版本（默认 `26.1`，传入 `auto` 启用自动探测）。
- `--password PASSWORD`：设置服务器登录插件 `/l` 密码（生产环境更推荐通过 `MC_LOGIN_PASSWORD` 环境变量或安装后用 `mcbot` 菜单 3 / `sudoedit` 配置，避免出现在 shell history）。
- `--no-start`：完成安装并启用开机自启，但不立即启动服务。
- `--reprobe-network`：强制重新测速 GitHub 通道与 npm registry（等价于 `MCBOT_REPROBE_NETWORK=1`）。

### 安装目录与权限布局

| 路径 | 用途 | 权限 |
| --- | --- | --- |
| `/opt/minecraft-bot` | 程序代码、依赖、`VERSION`、`.npmrc`、`.network.env` | `root:root` / `node_modules` 为 `root:minecraft-bot` |
| `/etc/minecraft-bot/minecraft-bot.env` | 唯一运行配置文件（含敏感密码与 API Key） | `0640` (`root:minecraft-bot`) |
| `/var/lib/minecraft-bot` | 运行状态 `status.json` 与 Microsoft 认证缓存 `auth/` | `minecraft-bot` (`auth/` 为 `0700`) |
| `/run/minecraft-bot/control.sock` | 本机聊天与指令控制 Unix Socket | `0660` (`minecraft-bot` 组可读写) |
| `/etc/systemd/system/minecraft-bot.service` | `systemd` 服务单元 | `0644` |
| `/usr/local/bin/mcbot` | 全局终端管理命令 | `0755` |
| `/usr/local/sbin/mcbot-{config,update,uninstall}` | 受控配置写入、原地更新与卸载脚本 | `0750` |

> 通过 `sudo` 安装时会自动将当前用户加入 `minecraft-bot` 组；重新登录或执行 `newgrp minecraft-bot` 后即可免 `sudo` 使用 `mcbot say` / `mcbot chat`。

---

## `mcbot` 终端面板与命令

直接运行 `mcbot` 进入交互式主菜单（顶部显示当前版本号、在线状态、服务器地址、延迟与可见人数，回车刷新，`0`/`q`/`Ctrl+C` 退出）：

```text
  1. 进入对话    2. 详细状态    3. 编辑配置
  4. 查看日志    5. 停止服务    6. 重启服务
  7. 检查更新    8. 卸载        9. AI 设置
  0. 退出        (回车刷新)
```

### 命令行快捷用法

```bash
mcbot                  # 进入交互式主菜单
mcbot once             # 单次打印详细状态面板（等同 mcbot status）
mcbot watch            # 实时刷新状态面板（按 q 退出）
mcbot say "大家好"      # 在游戏聊天栏发言
mcbot command list     # 发送 Minecraft 指令 /list
mcbot chat             # 进入持续交互聊天/指令控制台（:status / :help / :quit）
mcbot ai               # 直接进入 9. AI 设置菜单
mcbot start|stop|restart  # 控制 systemd 服务
mcbot logs             # 实时跟踪 journalctl 服务日志
mcbot update           # 检查 GitHub 最新 Release 并原地更新
mcbot version          # 查看当前安装版本
mcbot help             # 查看命令帮助
```

- **菜单 3（编辑配置）**：按编号点选修改，未保存项会以黄色 `*` 标出；默认显示 7 个常用连接/登录项，按 `a` 展开/收起高级项，按 `s` 原子保存并自动重启服务。密码输入不回显，输入 `CLEAR` 可清除。
- **菜单 1 / `mcbot chat`**：普通文本作为聊天发送，以 `/` 开头的内容作为 Minecraft 指令发送；所有控制命令仅通过本机 Unix Socket 发送给 Mineflayer，不会在宿主机 shell 执行。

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

Wiki 检索特性：
- **俗称映射与精准章节抽取**：自动将玩家俗称（如 `小黑`→`末影人`、`下半砖`→`台阶`、`苦力怕`→`爬行者`、`含水方块`→`含水` 等）拆分为官方词条，优先抽取与问题相关的章节（如 `=== 瞬移 ===`），降权版本号/教程干扰页。
- **动态“我想想”防干等提示**：查 Wiki 时按 `max(1.6s, 查询次数 × 0.8s)` 计算延迟，超时未答完前先私信回复一次“我想想”；若提前生成完毕则自动取消发送。
- **追问上下文保留**：玩家开启上下文记忆时，会话会保留最近一次命中的 Wiki 摘录，后续追问“你确定吗 / 为什么 / Java版呢”时直接复用原文作答。
- **防刷与安全护栏**：支持单人冷却（`MC_AI_COOLDOWN_SECONDS`）、全局 RPM/RPH、最大并发数、请求超时自动致歉提示（默认 45 秒）、玩家白名单/黑名单与 API Key 日志脱敏。

---

## 认证模式与反作弊设置

### Offline 离线登录与插件自动登录

- 设置 `MC_AUTH=offline` 时，`MC_USERNAME` 为游戏内用户名，仅适用于明确开启 `online-mode=false` 且获授权的服务器。
- 若服务器使用登录插件，配置 `MC_LOGIN_PASSWORD` 后，机器人每次 `spawn` 会等待 `MC_LOGIN_DELAY_SECONDS`（默认 3 秒）并发送 `MC_LOGIN_COMMAND`（默认 `/l`）+ 密码。未配置密码时不发送。

### Microsoft 正版登录

- 设置 `MC_AUTH=microsoft` 后，首次启动运行 `mcbot logs`（或 `sudo journalctl -u minecraft-bot.service -f`），按日志中的设备码提示完成登录；凭证缓存于 `/var/lib/minecraft-bot/auth`。

### 物理模拟与反作弊兼容性（`MC_PHYSICS_ENABLED`）

- 默认 `MC_PHYSICS_ENABLED=false`：不主动发送客户端物理移动包并跳过 Anti-AFK 视角转动，仅保持在线与聊天/指令收发，兼容 Matrix AntiCheat 等严格反作弊环境。
- 如需开启轻量 Anti-AFK，可在 `mcbot` 菜单 `3 → a` 展开高级项将 `MC_PHYSICS_ENABLED` 改为 `true`（`MC_ANTIAFK` 默认 `true`，每 45 秒加随机抖动微调视角，且推迟至入服登录后执行）。

---

## 网络探测与原地更新

- **首次安装**：自动对 GitHub 直连（`https://github.com`）与镜像（`https://gh-proxy.com/https://github.com`），以及 npm registry（`registry.npmjs.org` 与 `registry.npmmirror.com`）测速，选出延迟最低的通道写入 `/opt/minecraft-bot/.network.env` 和 `/opt/minecraft-bot/.npmrc`。
- **原地更新（`mcbot update` / 菜单 7）**：
  - 自动读取 `.network.env` 中的 `GITHUB_BASE_URL` 下载最新 Release，并执行 **MD5 + SHA-256** 校验。
  - 调用新包内的 `install-minecraft-bot.sh` 时，若 `.network.env` 已有合法的 `GITHUB_BASE_URL` 和 `NPM_REGISTRY`，将**直接复用并跳过重复测速**；仅在缓存的 npm 源安装失败时自动回退重测并更新偏好。
- **强制重新测速**：网络环境变化时可执行：

```bash
sudo MCBOT_REPROBE_NETWORK=1 /usr/local/sbin/mcbot-update
# 或本地安装器：
sudo ./install-minecraft-bot.sh --reprobe-network
```

自定义镜像/源环境变量：`MCBOT_GITHUB_MIRRORS`（逗号分隔）、`MCBOT_NPM_REGISTRIES`（逗号分隔）。

---

## 常用排错与卸载

### 1. 依赖权限报错（`permission denied`）

若日志出现读取 `/opt/minecraft-bot/node_modules/.../package.json` 权限不足：

```bash
sudo systemctl stop minecraft-bot.service
sudo chown -R root:minecraft-bot /opt/minecraft-bot/node_modules
sudo find /opt/minecraft-bot/node_modules -type d -exec chmod 0755 {} +
sudo find /opt/minecraft-bot/node_modules -type f -exec chmod 0644 {} +
sudo -u minecraft-bot /usr/bin/node -e "require.resolve('mineflayer')"
sudo systemctl reset-failed minecraft-bot.service
sudo systemctl restart minecraft-bot.service
```

### 2. 缺少 `mineflayer` 模块

```bash
sudo systemctl stop minecraft-bot.service
sudo npm ci --prefix /opt/minecraft-bot --omit=dev --no-audit --no-fund --engine-strict
sudo systemctl restart minecraft-bot.service
```

### 3. 协议版本不兼容

Mineflayer `4.39.1` 支持特定协议范围。若日志提示不支持服务器协议版本，可在 `mcbot` 菜单 `3` 修改 `MC_VERSION`（例如改为 `auto` 或具体版本如 `1.21.11` / `26.1`）后按 `s` 保存重启。

### 4. 卸载

推荐使用 `mcbot` 主菜单 **`8. 卸载`**（输入 `UNINSTALL` 确认），或直接运行：

```bash
sudo /usr/local/sbin/mcbot-uninstall
```

该操作会停止并移除 `systemd` 服务、程序目录 `/opt/minecraft-bot`、配置 `/etc/minecraft-bot`、状态与认证缓存 `/var/lib/minecraft-bot` 以及 `minecraft-bot` 系统用户/组。
