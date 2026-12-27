#!/usr/bin/env bash
set -Eeuo pipefail
umask 077

APP_DIR=/opt/minecraft-bot
CONFIG_DIR=/etc/minecraft-bot
CONFIG_FILE="$CONFIG_DIR/minecraft-bot.env"
DATA_DIR=/var/lib/minecraft-bot
SERVICE_NAME=minecraft-bot.service
SERVICE_USER=minecraft-bot
SERVICE_GROUP=minecraft-bot
SERVICE_FILE="/etc/systemd/system/$SERVICE_NAME"

NO_START=0
REPROBE_NETWORK=0
HOST_ARG=''
HOST_ARG_SET=0
PORT_ARG=''
PORT_ARG_SET=0
USERNAME_ARG=''
USERNAME_ARG_SET=0
AUTH_ARG=''
AUTH_ARG_SET=0
VERSION_ARG=''
VERSION_ARG_SET=0
PASSWORD_ARG=''
PASSWORD_ARG_SET=0
SERVER_NAME_ARG=''
SERVER_NAME_ARG_SET=0

info() { printf '[mcbot] %s\n' "$*"; }
warn() { printf '[mcbot] 警告：%s\n' "$*" >&2; }
die() { printf '[mcbot] 错误：%s\n' "$*" >&2; exit 1; }

usage() {
  cat <<'USAGE'
用法：sudo ./install-minecraft-bot.sh [选项]

选项：
  --host HOST             Minecraft 服务器地址
  --port PORT             Minecraft 服务器端口，默认 25565
  --username NAME         机器人账号名或 Microsoft 账号
  --auth MODE             microsoft 或 offline，默认 offline
  --offline               --auth offline 的快捷写法
  --version VERSION       Mineflayer 协议版本，默认 26.1；使用 auto 启用自动探测
  --password PASSWORD     入服后发送 /l PASSWORD；仅保存到受限配置文件
  --server-name NAME      状态面板显示的服务器名称
  --no-start              安装并启用开机自启，但不立即启动服务
  --reprobe-network       强制重新检测 GitHub 和 npm registry 连通性
  -h, --help              显示帮助

网络探测环境变量：
  MCBOT_GITHUB_MIRRORS    逗号分隔的 GitHub 镜像 URL
  MCBOT_NPM_REGISTRIES    逗号分隔的 npm registry URL
  MCBOT_GITHUB_MAX_LATENCY 直连 GitHub 的质量阈值（秒），默认 2.5
  MCBOT_REPROBE_NETWORK   设为 1 时强制重新检测 GitHub 和 npm 连通性
USAGE
}

while (($# > 0)); do
  case "$1" in
    --host)
      (($# >= 2)) || die "--host 需要参数"
      HOST_ARG=$2
      HOST_ARG_SET=1
      shift 2
      ;;
    --port)
      (($# >= 2)) || die "--port 需要参数"
      PORT_ARG=$2
      PORT_ARG_SET=1
      shift 2
      ;;
    --username)
      (($# >= 2)) || die "--username 需要参数"
      USERNAME_ARG=$2
      USERNAME_ARG_SET=1
      shift 2
      ;;
    --auth)
      (($# >= 2)) || die "--auth 需要参数"
      AUTH_ARG=$2
      AUTH_ARG_SET=1
      shift 2
      ;;
    --offline)
      AUTH_ARG='offline'
      AUTH_ARG_SET=1
      shift
      ;;
    --version)
      (($# >= 2)) || die "--version 需要参数"
      VERSION_ARG=$2
      VERSION_ARG_SET=1
      shift 2
      ;;
    --password)
      (($# >= 2)) || die "--password 需要参数"
      PASSWORD_ARG=$2
      PASSWORD_ARG_SET=1
      shift 2
      ;;
    --server-name)
      (($# >= 2)) || die "--server-name 需要参数"
      SERVER_NAME_ARG=$2
      SERVER_NAME_ARG_SET=1
      shift 2
      ;;
    --no-start)
      NO_START=1
      shift
      ;;
    --reprobe-network)
      REPROBE_NETWORK=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "未知选项：$1；使用 --help 查看帮助"
      ;;
  esac
done

[[ "$(id -u)" -eq 0 ]] || die "请使用 root 或 sudo 运行此脚本"
if [[ "$HOST_ARG_SET" -eq 1 ]]; then
  [[ -n "$HOST_ARG" ]] || die '--host 不能为空'
  [[ "$HOST_ARG" != *$'\n'* && "$HOST_ARG" != *$'\r'* ]] || die '--host 不能包含换行或回车'
fi
if [[ "$PORT_ARG_SET" -eq 1 ]]; then
  [[ "$PORT_ARG" =~ ^[0-9]+$ && "$PORT_ARG" -ge 1 && "$PORT_ARG" -le 65535 ]] || die '--port 必须是 1 到 65535 的整数'
fi
if [[ "$SERVER_NAME_ARG_SET" -eq 1 ]]; then
  [[ -n "$SERVER_NAME_ARG" ]] || die '--server-name 不能为空'
  [[ "$SERVER_NAME_ARG" != *$'\n'* && "$SERVER_NAME_ARG" != *$'\r'* ]] || die '--server-name 不能包含换行或回车'
fi
if [[ "$AUTH_ARG_SET" -eq 1 ]]; then
  AUTH_ARG=${AUTH_ARG,,}
  [[ "$AUTH_ARG" == 'offline' || "$AUTH_ARG" == 'microsoft' ]] || die '--auth/--offline 只能是 offline 或 microsoft'
fi
if [[ "$VERSION_ARG_SET" -eq 1 && "${VERSION_ARG,,}" == 'auto' ]]; then
  VERSION_ARG='auto'
fi
if [[ "$PASSWORD_ARG_SET" -eq 1 ]]; then
  [[ -n "$PASSWORD_ARG" ]] || die '--password 不能为空'
  # Bash 参数和变量无法携带 NUL；这里检查可由 shell 传递的换行和回车。
  [[ "$PASSWORD_ARG" != *$'\n'* && "$PASSWORD_ARG" != *$'\r'* ]] || die '--password 不能包含换行或回车'
  [[ "${#PASSWORD_ARG}" -le 256 ]] || die '--password 最多 256 个字符'
  [[ "${PASSWORD_ARG//[[:space:]]/}" != '' ]] || die '--password 不能全是空白'
fi
[[ -r /etc/os-release ]] || die "找不到 /etc/os-release，无法确认系统类型"
# shellcheck disable=SC1091
. /etc/os-release
if [[ "${ID:-}" != debian && "${ID_LIKE:-}" != *debian* ]]; then
  warn "当前系统不是 Debian 或 Debian 派生系统，脚本仍会继续，但未做兼容性保证"
fi

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
required_sources=(
  package.json
  package-lock.json
  src/ai-client.js
  src/mc-wiki.js
  src/bot.js
  src/status-cli.js
  src/config-admin.js
  deploy/minecraft-bot.service
  .env.example
)
for source in "${required_sources[@]}"; do
  [[ -f "$SCRIPT_DIR/$source" ]] || die "缺少源文件：$SCRIPT_DIR/$source"
done

command -v systemctl >/dev/null 2>&1 || die '找不到 systemctl；请在使用 systemd 的 Debian 主机上运行'
command -v useradd >/dev/null 2>&1 || die '找不到 useradd'
command -v usermod >/dev/null 2>&1 || die '找不到 usermod'
command -v groupadd >/dev/null 2>&1 || die '找不到 groupadd'
command -v getent >/dev/null 2>&1 || die '找不到 getent'

if systemctl cat "$SERVICE_NAME" >/dev/null 2>&1; then
  info "停止已有 $SERVICE_NAME 以便安全更新 Node.js 和依赖"
  systemctl stop "$SERVICE_NAME" || true
fi

APT_UPDATED=0
apt_install() {
  command -v apt-get >/dev/null 2>&1 || die "找不到 apt-get，无法自动安装依赖"
  if [[ "$APT_UPDATED" -eq 0 ]]; then
    info '更新 apt 软件包索引'
    apt-get update
    APT_UPDATED=1
  fi
  DEBIAN_FRONTEND=noninteractive apt-get install -y "$@"
}

if ! command -v curl >/dev/null 2>&1 || [[ ! -f /etc/ssl/certs/ca-certificates.crt ]]; then
  apt_install curl ca-certificates
fi

NODE_MIN_MAJOR=22
NODE_LTS_MAJOR=24
NODE_SOURCE_KEYRING=/etc/apt/keyrings/nodesource.gpg
NODE_SOURCE_LIST=/etc/apt/sources.list.d/nodesource.list

install_node_lts() {
  local key_temp
  info "配置 Node.js ${NODE_LTS_MAJOR} LTS 软件源"
  apt_install ca-certificates curl gnupg
  install -d -m 0755 /etc/apt/keyrings
  key_temp=$(mktemp)
  if ! curl --proto '=https' --proto-redir '=https' -fsSL \
    https://deb.nodesource.com/gpgkey/nodesource-repo.gpg.key \
    -o "$key_temp"; then
    rm -f "$key_temp"
    die '无法下载 NodeSource 签名密钥'
  fi
  if ! gpg --dearmor --yes --output "$NODE_SOURCE_KEYRING" "$key_temp"; then
    rm -f "$key_temp"
    die '无法生成 NodeSource APT 签名密钥环'
  fi
  rm -f "$key_temp"
  chmod 0644 "$NODE_SOURCE_KEYRING"
  printf 'deb [signed-by=%s] https://deb.nodesource.com/node_%s.x nodistro main\n' \
    "$NODE_SOURCE_KEYRING" "$NODE_LTS_MAJOR" > "$NODE_SOURCE_LIST"
  chmod 0644 "$NODE_SOURCE_LIST"
  info "更新 NodeSource 软件包索引"
  apt-get update
  APT_UPDATED=1
  info "安装或更新 Node.js ${NODE_LTS_MAJOR} LTS（自带 npm）"
  DEBIAN_FRONTEND=noninteractive apt-get install -y nodejs
}

read_node_major() {
  local binary=$1
  [[ -x "$binary" ]] || { printf '0'; return; }
  "$binary" -p 'Number(process.versions.node.split(".")[0])' 2>/dev/null || printf '0'
}

NODE_BIN=$(command -v node || true)
NPM_BIN=$(command -v npm || true)
node_major=$(read_node_major "$NODE_BIN")
if [[ -z "$NODE_BIN" || "$node_major" -lt "$NODE_LTS_MAJOR" || -z "$NPM_BIN" ]]; then
  install_node_lts
  hash -r 2>/dev/null || true
  NODE_BIN=$(command -v node || true)
  NPM_BIN=$(command -v npm || true)
  if [[ -x /usr/bin/node && "$(read_node_major /usr/bin/node)" -ge "$NODE_LTS_MAJOR" ]]; then
    NODE_BIN=/usr/bin/node
    NPM_BIN=/usr/bin/npm
  fi
  [[ -n "$NODE_BIN" ]] || die '安装后仍找不到 node'
  [[ -n "$NPM_BIN" ]] || die '安装后仍找不到 npm'
  node_major=$(read_node_major "$NODE_BIN")
fi
if [[ -x /usr/bin/node && "$(read_node_major /usr/bin/node)" -ge "$NODE_MIN_MAJOR" ]]; then
  NODE_BIN=/usr/bin/node
  NPM_BIN=/usr/bin/npm
  node_major=$(read_node_major "$NODE_BIN")
fi
[[ "$node_major" -ge "$NODE_MIN_MAJOR" ]] || die "需要 Node.js ${NODE_MIN_MAJOR} 或更高版本，当前版本不足"
NODE_EXEC_PATH=$($NODE_BIN -p 'process.execPath' 2>/dev/null || true)
[[ -x "$NODE_EXEC_PATH" ]] || die "Node.js 可执行文件不可用：$NODE_EXEC_PATH"
NODE_BIN_DIR=$(dirname "$NODE_EXEC_PATH")
export PATH="$NODE_BIN_DIR:$PATH"
if [[ -x "$NODE_BIN_DIR/npm" ]]; then
  NPM_BIN="$NODE_BIN_DIR/npm"
else
  NPM_BIN=$(command -v npm || true)
fi
NPM_VERSION=$($NPM_BIN --version 2>/dev/null || true)
[[ -x "$NPM_BIN" && -n "$NPM_VERSION" ]] || die "npm 可执行文件不可用：$NPM_BIN"
NODE_VERSION=$($NODE_EXEC_PATH --version 2>/dev/null || true)
[[ -n "$NODE_VERSION" ]] || die '无法读取 Node.js 版本'
info "使用 Node.js $NODE_VERSION（$NODE_EXEC_PATH）和 npm $NPM_VERSION（$NPM_BIN）"

if ! getent group "$SERVICE_GROUP" >/dev/null; then
  groupadd --system "$SERVICE_GROUP"
fi
if ! id "$SERVICE_USER" >/dev/null 2>&1; then
  useradd --system --gid "$SERVICE_GROUP" --home-dir "$DATA_DIR" --create-home --shell /usr/sbin/nologin "$SERVICE_USER"
else
  usermod --append --groups "$SERVICE_GROUP" "$SERVICE_USER"
fi

CALLER_USER=${SUDO_USER:-}
if [[ -n "$CALLER_USER" && "$CALLER_USER" != 'root' ]] && id "$CALLER_USER" >/dev/null 2>&1; then
  usermod --append --groups "$SERVICE_GROUP" "$CALLER_USER"
  info "已将 $CALLER_USER 加入 $SERVICE_GROUP 组；重新登录或执行 newgrp $SERVICE_GROUP 后可直接使用聊天控制"
fi

install -d -o root -g root -m 0755 "$APP_DIR" "$APP_DIR/src" "$APP_DIR/deploy"
install -d -o "$SERVICE_USER" -g "$SERVICE_GROUP" -m 0755 "$DATA_DIR"
install -d -o "$SERVICE_USER" -g "$SERVICE_GROUP" -m 0700 "$DATA_DIR/auth"
install -d -o root -g "$SERVICE_GROUP" -m 0750 "$CONFIG_DIR"

for source in "${required_sources[@]}"; do
  destination="$APP_DIR/$source"
  if [[ "$SCRIPT_DIR/$source" != "$destination" ]]; then
    install -o root -g root -m 0644 "$SCRIPT_DIR/$source" "$destination"
  fi
done
if [[ -f "$SCRIPT_DIR/VERSION" && "$SCRIPT_DIR/VERSION" != "$APP_DIR/VERSION" ]]; then
  install -o root -g root -m 0644 "$SCRIPT_DIR/VERSION" "$APP_DIR/VERSION"
fi
chmod 0755 "$APP_DIR/src" "$APP_DIR/deploy"
rm -f "$APP_DIR/src/profile-admin.js" /usr/local/sbin/mcbot-admin

install_script_atomic() {
  local target=$1
  local mode=$2
  local temp
  temp=$(mktemp "${target}.tmp.XXXXXX")
  cat > "$temp"
  chown root:root "$temp"
  chmod "$mode" "$temp"
  mv -f "$temp" "$target"
}

install_script_atomic /usr/local/sbin/mcbot-config 0750 <<EOF_CONFIG
#!/usr/bin/env bash
set -Eeuo pipefail
exec "$NODE_EXEC_PATH" "$APP_DIR/src/config-admin.js"
EOF_CONFIG

install_script_atomic /usr/local/sbin/mcbot-update 0750 <<'EOF_UPDATE'
#!/usr/bin/env bash
set -Eeuo pipefail
umask 077

REPO=${MCBOT_GITHUB_REPO:-JamesHardene/minecraft-mineflayer-bot}
RELEASE_TAG=${1:-${MCBOT_RELEASE_TAG:-latest}}
RELEASE_MD5=${MCBOT_RELEASE_MD5:-}
RELEASE_SHA256=${MCBOT_RELEASE_SHA256:-}
ASSET_NAME=minecraft-bot-debian.zip
NETWORK_ENV=/opt/minecraft-bot/.network.env
SAVED_GITHUB_BASE_URL=''
WORK_DIR=''

info() { printf '[mcbot-update] %s\n' "$*"; }
warn() { printf '[mcbot-update] 警告：%s\n' "$*" >&2; }
die() { printf '[mcbot-update] 错误：%s\n' "$*" >&2; exit 1; }
cleanup() {
  if [[ -n "$WORK_DIR" && -d "$WORK_DIR" ]]; then
    rm -rf -- "$WORK_DIR"
  fi
}
trap cleanup EXIT

[[ "$(id -u)" -eq 0 ]] || die '请使用 root 或 sudo 运行更新脚本'
[[ "$REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die 'MCBOT_GITHUB_REPO 格式无效'

valid_https_url() {
  local url=$1
  [[ "$url" == https://* ]] || return 1
  [[ "$url" != *$'\n'* && "$url" != *$'\r'* && "$url" != *[[:space:]]* ]]
}

load_network_preference() {
  [[ -r "$NETWORK_ENV" ]] || return 0
  local raw
  raw=$(sed -n 's/^[[:space:]]*GITHUB_BASE_URL=//p' "$NETWORK_ENV" | tail -n 1)
  raw="${raw#"${raw%%[![:space:]]*}"}"
  raw="${raw%"${raw##*[![:space:]]}"}"
  raw="${raw#\"}"
  raw="${raw%\"}"
  raw="${raw%/}"
  if [[ -n "$raw" ]] && valid_https_url "$raw"; then
    SAVED_GITHUB_BASE_URL=$raw
    info "读取网络测速偏好：GITHUB_BASE_URL=$SAVED_GITHUB_BASE_URL"
  fi
}

ensure_tools() {
  local missing=()
  command -v curl >/dev/null 2>&1 || missing+=(curl)
  command -v unzip >/dev/null 2>&1 || missing+=(unzip)
  command -v md5sum >/dev/null 2>&1 || missing+=(coreutils)
  command -v sha256sum >/dev/null 2>&1 || missing+=(coreutils)
  command -v awk >/dev/null 2>&1 || missing+=(awk)
  command -v sed >/dev/null 2>&1 || missing+=(sed)
  if ((${#missing[@]})); then
    command -v apt-get >/dev/null 2>&1 || die "缺少工具：${missing[*]}；请先安装后重试"
    apt-get update
    DEBIAN_FRONTEND=noninteractive apt-get install -y curl ca-certificates unzip coreutils gawk sed
  fi
}

github_release_urls() {
  local suffix=$1
  local item url
  local -A seen=()
  if [[ -n "${MCBOT_GITHUB_MIRRORS:-}" ]]; then
    local mirrors=()
    IFS=',' read -r -a mirrors <<< "$MCBOT_GITHUB_MIRRORS"
    for item in "${mirrors[@]}"; do
      item="${item#"${item%%[![:space:]]*}"}"
      item="${item%"${item##*[![:space:]]}"}"
      item="${item%/}"
      [[ -n "$item" ]] || continue
      url="${item}/${REPO}/${suffix}"
      if [[ -z "${seen[$url]:-}" ]]; then
        seen["$url"]=1
        printf '%s\n' "$url"
      fi
    done
  fi
  if [[ -n "$SAVED_GITHUB_BASE_URL" ]]; then
    url="${SAVED_GITHUB_BASE_URL}/${REPO}/${suffix}"
    if [[ -z "${seen[$url]:-}" ]]; then
      seen["$url"]=1
      printf '%s\n' "$url"
    fi
  fi
  for url in \
    "https://gh-proxy.com/https://github.com/${REPO}/${suffix}" \
    "https://github.com/${REPO}/${suffix}"; do
    if [[ -z "${seen[$url]:-}" ]]; then
      seen["$url"]=1
      printf '%s\n' "$url"
    fi
  done
}

github_api_get() {
  local path=$1
  local url json mirror_prefix
  local -a candidates=()
  local -A seen=()
  if [[ "$SAVED_GITHUB_BASE_URL" == 'https://github.com' ]]; then
    candidates+=("https://api.github.com/${path}")
  elif [[ "$SAVED_GITHUB_BASE_URL" == */https://github.com ]]; then
    mirror_prefix=${SAVED_GITHUB_BASE_URL%/https://github.com}
    candidates+=("${mirror_prefix}/https://api.github.com/${path}")
  fi
  candidates+=(
    "https://gh-proxy.com/https://api.github.com/${path}"
    "https://api.github.com/${path}"
  )
  for url in "${candidates[@]}"; do
    [[ -z "${seen[$url]:-}" ]] || continue
    seen["$url"]=1
    valid_https_url "$url" || continue
    json=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --connect-timeout 10 --max-time 20 \
      -H 'Accept: application/vnd.github+json' -H 'User-Agent: minecraft-bot-updater' "$url" 2>/dev/null || true)
    if [[ -n "$json" ]]; then
      printf '%s' "$json"
      return 0
    fi
  done
  return 1
}


resolve_release() {
  local json tag candidate effective_url
  if [[ "$RELEASE_TAG" != 'latest' ]]; then
    [[ "$RELEASE_TAG" =~ ^[A-Za-z0-9._-]+$ ]] || die 'MCBOT_RELEASE_TAG 格式无效'
    RELEASE_API_TAG=$RELEASE_TAG
    info "目标版本：$RELEASE_API_TAG"
    return
  fi
  info '正在查询最新 Release 版本...'
  json=$(github_api_get "repos/${REPO}/releases/latest" || true)
  if [[ -n "$json" ]]; then
    tag=$(printf '%s' "$json" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
  fi
  if [[ -z "${tag:-}" ]]; then
    warn '无法通过 GitHub API 获取 latest Release，尝试通过页面跳转解析'
    while IFS= read -r candidate; do
      valid_https_url "$candidate" || continue
      effective_url=$(curl --proto '=https' --proto-redir '=https' -fsSLI --retry 2 --connect-timeout 10 --max-time 20 \
        -o /dev/null -w '%{url_effective}' "$candidate" 2>/dev/null || true)
      if [[ "$effective_url" =~ /releases/tag/([^/?#]+) ]]; then
        tag=${BASH_REMATCH[1]}
        break
      fi
    done < <(github_release_urls 'releases/latest')
  fi
  [[ -n "${tag:-}" ]] || die '无法获取最新 Release；请检查网络或手动指定版本后重试'
  [[ "$tag" != *'/'* && "$tag" != *'..'* ]] || die 'GitHub Release tag 无效'
  RELEASE_API_TAG=$tag
  info "目标版本：$RELEASE_API_TAG"
}

extract_md5() {
  local content=$1
  printf '%s\n' "$content" | awk -v target="$ASSET_NAME" '
    $0 ~ target && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{32}([[:space:]]|$)/ { match($0, /[0-9A-Fa-f]{32}/); print tolower(substr($0, RSTART, 32)); exit }
    NR == 1 && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{32}([[:space:]]|$)/ { match($0, /[0-9A-Fa-f]{32}/); print tolower(substr($0, RSTART, 32)); exit }
  '
}

resolve_md5_asset() {
  local name candidate raw parsed
  local -A seen=()
  if [[ -n "$RELEASE_MD5" ]]; then
    RELEASE_MD5=${RELEASE_MD5,,}
    [[ "$RELEASE_MD5" =~ ^[0-9a-f]{32}$ ]] || die 'MCBOT_RELEASE_MD5 格式无效'
    info "使用指定的 MD5：${RELEASE_MD5}"
    return 0
  fi
  info "正在获取 ${RELEASE_API_TAG} 的 MD5 校验和..."
  for name in "${ASSET_NAME}.md5" 'MD5SUMS'; do
    candidate="https://github.com/${REPO}/releases/download/${RELEASE_API_TAG}/${name}"
    if valid_https_url "$candidate"; then
      seen["$candidate"]=1
      info "尝试直连 GitHub 获取 MD5（${name}）..."
      raw=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 0 --connect-timeout 4 --max-time 8 "$candidate" 2>/dev/null || true)
      if [[ -n "$raw" ]]; then
        parsed=$(extract_md5 "$raw")
        if [[ "$parsed" =~ ^[0-9a-f]{32}$ ]]; then
          RELEASE_MD5=$parsed
          info "已从 GitHub 获取 MD5：${RELEASE_MD5}"
          return 0
        fi
      fi
      warn 'GitHub 直连获取 MD5 超时或失败，正在回退到镜像通道...'
    fi
    while IFS= read -r candidate; do
      [[ -z "${seen[$candidate]:-}" ]] || continue
      seen["$candidate"]=1
      valid_https_url "$candidate" || continue
      info "尝试从镜像获取 MD5：${candidate}"
      raw=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 1 --connect-timeout 6 --max-time 15 "$candidate" 2>/dev/null || true)
      [[ -n "$raw" ]] || continue
      parsed=$(extract_md5 "$raw")
      if [[ "$parsed" =~ ^[0-9a-f]{32}$ ]]; then
        RELEASE_MD5=$parsed
        info "已获取 Release MD5（镜像回退）：${RELEASE_MD5}"
        return 0
      fi
    done < <(github_release_urls "releases/download/${RELEASE_API_TAG}/${name}")
  done
  return 1
}

extract_sha256() {
  local content=$1
  printf '%s\n' "$content" | awk -v target="$ASSET_NAME" '
    $0 ~ target && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{64}/ { match($0, /[0-9A-Fa-f]{64}/); print substr($0, RSTART, 64); exit }
    NR == 1 && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{64}/ { match($0, /[0-9A-Fa-f]{64}/); print substr($0, RSTART, 64); exit }
  '
}

resolve_checksum_asset() {
  local json name candidate raw digest parsed
  local checksum_names=()
  [[ -n "$RELEASE_SHA256" ]] && return 0
  info "正在获取 ${RELEASE_API_TAG} 的 SHA-256 校验和..."
  json=$(github_api_get "repos/${REPO}/releases/tags/${RELEASE_API_TAG}" || true)
  if [[ -n "$json" ]]; then
    digest=$(printf '%s' "$json" | awk -v target="$ASSET_NAME" '
      /"name"[[:space:]]*:/ { in_asset = ($0 ~ "\\\"" target "\\\"") }
      in_asset && /"digest"[[:space:]]*:/ {
        if (match($0, /sha256:[0-9A-Fa-f]{64}/)) { print substr($0, RSTART + 7, 64); exit }
      }
      in_asset && /^[[:space:]]*}/ { in_asset = 0 }
    ')
    if [[ "$digest" =~ ^[0-9A-Fa-f]{64}$ ]]; then
      RELEASE_SHA256=$digest
      info "已获取 Release SHA-256：${RELEASE_SHA256}"
      return 0
    fi
    name=$(printf '%s' "$json" | sed -n 's/.*"name"[[:space:]]*:[[:space:]]*"\(minecraft-bot-debian\.zip\.sha256\|SHA256SUMS\)".*/\1/p' | head -n 1)
    if [[ -n "$name" ]]; then
      checksum_names=("$name")
    fi
  else
    warn '无法通过 GitHub API 获取校验和摘要，尝试直接下载校验和文件'
  fi
  if ((${#checksum_names[@]} == 0)); then
    checksum_names=("${ASSET_NAME}.sha256" 'SHA256SUMS')
  fi
  for name in "${checksum_names[@]}"; do
    while IFS= read -r candidate; do
      valid_https_url "$candidate" || continue
      info "尝试获取 SHA-256 文件：${candidate}"
      raw=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 1 --connect-timeout 6 --max-time 15 "$candidate" 2>/dev/null || true)
      [[ -n "$raw" ]] || continue
      parsed=$(extract_sha256 "$raw")
      if [[ "$parsed" =~ ^[0-9A-Fa-f]{64}$ ]]; then
        RELEASE_SHA256=$parsed
        info "已获取 Release SHA-256：${RELEASE_SHA256}"
        return 0
      fi
    done < <(github_release_urls "releases/download/${RELEASE_API_TAG}/${name}")
  done
  die '无法获取或下载 Release 校验和'
}

download_asset() {
  local candidate
  while IFS= read -r candidate; do
    valid_https_url "$candidate" || continue
    info "下载更新包：$candidate"
    if curl --proto '=https' --proto-redir '=https' -fL --retry 3 --connect-timeout 10 --max-time 180 \
      -o "$WORK_DIR/$ASSET_NAME" "$candidate"; then
      return 0
    fi
    warn '下载失败，尝试下一个地址'
  done < <(github_release_urls "releases/download/${RELEASE_API_TAG}/${ASSET_NAME}")
  return 1
}

check_zip_paths() {
  local raw entry
  while IFS= read -r raw; do
    entry=${raw//\\//}
    [[ "$entry" == minecraft-bot/* ]] || die "ZIP 根目录异常：$raw"
    [[ "$entry" != /* && "$entry" != *'../'* && "$entry" != *'/..'* ]] || die "ZIP 包含路径穿越：$raw"
  done < <(unzip -Z1 "$WORK_DIR/$ASSET_NAME")
}

check_required_files() {
  local file
  local files=(
    install-minecraft-bot.sh package.json package-lock.json
    src/ai-client.js src/mc-wiki.js src/bot.js src/status-cli.js src/config-admin.js
    deploy/minecraft-bot.service .env.example
  )
  for file in "${files[@]}"; do
    [[ -f "$WORK_DIR/minecraft-bot/$file" ]] || die "ZIP 缺少必需文件：$file"
  done
}

ensure_tools
load_network_preference
WORK_DIR=$(mktemp -d)
chmod 0700 "$WORK_DIR"
resolve_release
resolve_checksum_asset
[[ "$RELEASE_SHA256" =~ ^[0-9A-Fa-f]{64}$ ]] || die 'Release SHA-256 无效'
resolve_md5_asset || warn '该 Release 未提供 .md5 文件，将仅使用 SHA-256 校验'
download_asset || die '下载更新包失败'
if [[ -n "$RELEASE_MD5" ]]; then
  LOCAL_MD5=$(md5sum "$WORK_DIR/$ASSET_NAME" | awk '{print tolower($1)}')
  info "校验更新包 MD5：GitHub=${RELEASE_MD5}，本地=${LOCAL_MD5}"
  [[ "$LOCAL_MD5" == "$RELEASE_MD5" ]] || die "更新包 MD5 校验失败（期望 ${RELEASE_MD5}，实际 ${LOCAL_MD5}）"
  info '更新包 MD5 校验通过'
fi
info "校验更新包 SHA-256：${RELEASE_SHA256}"
printf '%s  %s\n' "$RELEASE_SHA256" "$WORK_DIR/$ASSET_NAME" | sha256sum -c - || die '更新包 SHA-256 校验失败'
info '更新包 SHA-256 校验通过'
check_zip_paths
unzip -q "$WORK_DIR/$ASSET_NAME" -d "$WORK_DIR"
check_required_files
chmod +x "$WORK_DIR/minecraft-bot/install-minecraft-bot.sh"
info '开始应用更新（保留已有服务器配置）'
"$WORK_DIR/minecraft-bot/install-minecraft-bot.sh"
info "已更新到 $RELEASE_API_TAG"
EOF_UPDATE

install_script_atomic /usr/local/sbin/mcbot-uninstall 0750 <<'EOF_UNINSTALL'
#!/usr/bin/env bash
set -Eeuo pipefail
systemctl disable --now minecraft-bot.service 2>/dev/null || true
rm -f /etc/systemd/system/minecraft-bot.service /usr/local/bin/mcbot /usr/local/sbin/mcbot-admin /usr/local/sbin/mcbot-config /usr/local/sbin/mcbot-update /usr/local/sbin/mcbot-uninstall /opt/minecraft-bot/src/profile-admin.js
systemctl daemon-reload
rm -rf /opt/minecraft-bot /etc/minecraft-bot /var/lib/minecraft-bot
userdel minecraft-bot 2>/dev/null || true
groupdel minecraft-bot 2>/dev/null || true
EOF_UNINSTALL

valid_https_url() {
  local url=$1
  [[ "$url" == https://* ]] || return 1
  [[ "$url" != *$'\n'* && "$url" != *$'\r'* && "$url" != *[[:space:]]* ]] || return 1
}

probe_url() {
  local url=$1
  local best_time=''
  local best_code=''
  local attempt result http_code total
  for attempt in 1 2; do
    result=$(curl --proto '=https' --proto-redir '=https' -LfsS --connect-timeout 5 --max-time 15 -o /dev/null -w '%{http_code} %{time_total}' "$url" 2>/dev/null || true)
    http_code=${result%% *}
    total=${result#* }
    if [[ "$http_code" =~ ^[23][0-9][0-9]$ && "$total" != "$result" ]]; then
      if [[ -z "$best_time" ]] || awk -v candidate="$total" -v current="$best_time" 'BEGIN { exit !(candidate < current) }'; then
        best_time=$total
        best_code=$http_code
      fi
    fi
  done
  [[ -n "$best_time" ]] && printf '%s %s\n' "$best_time" "$best_code"
}

append_csv_candidates() {
  local csv=$1
  local item
  [[ -n "$csv" ]] || return 0
  IFS=',' read -r -a csv_items <<< "$csv"
  for item in "${csv_items[@]}"; do
    item="${item#"${item%%[![:space:]]*}"}"
    item="${item%"${item##*[![:space:]]}"}"
    item=${item%/}
    if [[ -n "$item" ]] && valid_https_url "$item"; then
      printf '%s\n' "$item"
    elif [[ -n "$item" ]]; then
      warn "忽略无效的 HTTPS 候选：$item"
    fi
  done
}

# Reuse saved network preferences from .network.env on in-place updates; probe only when missing, forced, or npm install fails.
NETWORK_ENV_FILE="$APP_DIR/.network.env"
GITHUB_PROBE_REPO=${MCBOT_GITHUB_REPO:-JamesHardene/minecraft-mineflayer-bot}
GITHUB_PROBE_SUFFIX='releases/latest/download/minecraft-bot-debian.zip.sha256'
GITHUB_MAX_LATENCY=${MCBOT_GITHUB_MAX_LATENCY:-2.5}
[[ "$GITHUB_MAX_LATENCY" =~ ^[0-9]+([.][0-9]+)?$ ]] || die 'MCBOT_GITHUB_MAX_LATENCY 必须是数字（单位：秒）'

read_saved_network_value() {
  local key=$1
  local raw=''
  [[ -r "$NETWORK_ENV_FILE" ]] || return 0
  raw=$(sed -n "s/^[[:space:]]*${key}=//p" "$NETWORK_ENV_FILE" | tail -n 1)
  raw="${raw#"${raw%%[![:space:]]*}"}"
  raw="${raw%"${raw##*[![:space:]]}"}"
  raw="${raw#\"}"
  raw="${raw%\"}"
  raw="${raw%/}"
  if [[ -n "$raw" ]] && valid_https_url "$raw"; then
    printf '%s' "$raw"
  fi
}

save_network_env() {
  cat > "$NETWORK_ENV_FILE" <<EOF_NETWORK
# Generated by install-minecraft-bot.sh; no credentials are stored here.
GITHUB_BASE_URL=$GITHUB_BASE_URL
NPM_REGISTRY=$NPM_REGISTRY
EOF_NETWORK
  chmod 0644 "$NETWORK_ENV_FILE"
}

probe_github_channels() {
  local candidate probe_target result time_value code_value
  local github_best_url=''
  local github_best_time=''
  local -a github_candidates=("https://github.com" "https://gh-proxy.com/https://github.com")
  if [[ -n "${MCBOT_GITHUB_MIRRORS:-}" ]]; then
    while IFS= read -r candidate; do github_candidates+=("$candidate"); done < <(append_csv_candidates "$MCBOT_GITHUB_MIRRORS")
  fi

  info '检测 GitHub 直连和镜像连通性'
  for candidate in "${github_candidates[@]}"; do
    valid_https_url "$candidate" || { warn "忽略无效的 GitHub 候选：$candidate"; continue; }
    probe_target="${candidate}/${GITHUB_PROBE_REPO}/${GITHUB_PROBE_SUFFIX}"
    result=$(probe_url "$probe_target" || true)
    if [[ -n "$result" ]]; then
      time_value=${result%% *}
      code_value=${result#* }
      info "GitHub 候选 $candidate：HTTP $code_value，最低耗时 ${time_value}s"
      if [[ -z "$github_best_time" ]] || awk -v candidate="$time_value" -v current="$github_best_time" 'BEGIN { exit !(candidate < current) }'; then
        github_best_url=$candidate
        github_best_time=$time_value
      fi
    else
      warn "GitHub 候选不可用：$candidate"
    fi
  done

  if [[ -n "$github_best_url" ]]; then
    GITHUB_BASE_URL=$github_best_url
    info "选择延迟最低的 GitHub 通道：$GITHUB_BASE_URL（${github_best_time}s）"
  else
    GITHUB_BASE_URL=''
    warn 'GitHub 不可用；本次安装没有依赖 GitHub 下载，继续探测 npm registry'
  fi
}

probe_npm_registries() {
  local candidate result time_value code_value
  local npm_best_time=''
  local -a npm_candidates=("https://registry.npmjs.org" "https://registry.npmmirror.com")
  if [[ -n "${MCBOT_NPM_REGISTRIES:-}" ]]; then
    while IFS= read -r candidate; do npm_candidates+=("$candidate"); done < <(append_csv_candidates "$MCBOT_NPM_REGISTRIES")
  fi

  info '检测 npm registry 连通性'
  NPM_REGISTRY=''
  NPM_AVAILABLE_REGISTRIES=()
  NPM_PROBED=1
  for candidate in "${npm_candidates[@]}"; do
    candidate=${candidate%/}
    valid_https_url "$candidate" || { warn "忽略无效的 npm registry：$candidate"; continue; }
    result=$(probe_url "$candidate/mineflayer" || true)
    if [[ -n "$result" ]]; then
      time_value=${result%% *}
      code_value=${result#* }
      info "npm 候选 $candidate：HTTP $code_value，最低耗时 ${time_value}s"
      NPM_AVAILABLE_REGISTRIES+=("$candidate")
      if [[ -z "$npm_best_time" ]] || awk -v candidate="$time_value" -v current="$npm_best_time" 'BEGIN { exit !(candidate < current) }'; then
        NPM_REGISTRY=$candidate
        npm_best_time=$time_value
      fi
    else
      warn "npm registry 不可用：$candidate"
    fi
  done
  [[ -n "$NPM_REGISTRY" ]] || die '所有 npm registry 均不可用，安装停止；请检查网络后重试'
}

FORCE_REPROBE=0
if [[ "$REPROBE_NETWORK" -eq 1 || "${MCBOT_REPROBE_NETWORK:-0}" == '1' ]]; then
  FORCE_REPROBE=1
fi

SAVED_GITHUB_BASE_URL=$(read_saved_network_value GITHUB_BASE_URL)
SAVED_NPM_REGISTRY=$(read_saved_network_value NPM_REGISTRY)

GITHUB_BASE_URL=''
if [[ "$FORCE_REPROBE" -eq 0 && -z "${MCBOT_GITHUB_MIRRORS:-}" && -n "$SAVED_GITHUB_BASE_URL" ]]; then
  GITHUB_BASE_URL=$SAVED_GITHUB_BASE_URL
  info "复用已有 GitHub 通道偏好：$GITHUB_BASE_URL（跳过测速；如需重测请加 --reprobe-network）"
else
  probe_github_channels
fi

NPM_REGISTRY=''
NPM_PROBED=0
NPM_AVAILABLE_REGISTRIES=()
if [[ "$FORCE_REPROBE" -eq 0 && -z "${MCBOT_NPM_REGISTRIES:-}" && -n "$SAVED_NPM_REGISTRY" ]]; then
  NPM_REGISTRY=$SAVED_NPM_REGISTRY
  NPM_AVAILABLE_REGISTRIES=("$NPM_REGISTRY")
  info "复用已有 npm registry 偏好：$NPM_REGISTRY（跳过测速；安装失败时将自动重测）"
else
  probe_npm_registries
fi

write_npmrc() {
  cat > "$APP_DIR/.npmrc" <<EOF_NPMRC
registry=$NPM_REGISTRY
fund=false
audit=true
EOF_NPMRC
  chmod 0644 "$APP_DIR/.npmrc"
}

write_npmrc
save_network_env

install_npm_dependencies() {
  local npm_action=$1
  local registry
  local -A attempted=()
  local succeeded=0
  for registry in "$NPM_REGISTRY" "${NPM_AVAILABLE_REGISTRIES[@]}"; do
    [[ -n "$registry" && -z "${attempted[$registry]:-}" ]] || continue
    attempted["$registry"]=1
    NPM_REGISTRY=$registry
    write_npmrc
    info "使用 npm registry 安装依赖：$registry"
    if (umask 022; "$NPM_BIN" --userconfig "$APP_DIR/.npmrc" --registry "$registry" "$npm_action" --omit=dev --prefix "$APP_DIR" --no-audit --no-fund --engine-strict); then
      succeeded=1
      break
    fi
    warn "npm 从 $registry 安装失败，尝试下一个候选"
  done
  if [[ "$succeeded" -eq 0 && "$NPM_PROBED" -eq 0 ]]; then
    warn "复用缓存的 npm registry 安装失败，重新检测 npm registry 连通性"
    probe_npm_registries
    for registry in "$NPM_REGISTRY" "${NPM_AVAILABLE_REGISTRIES[@]}"; do
      [[ -n "$registry" && -z "${attempted[$registry]:-}" ]] || continue
      attempted["$registry"]=1
      NPM_REGISTRY=$registry
      write_npmrc
      info "使用 npm registry 安装依赖：$registry"
      if (umask 022; "$NPM_BIN" --userconfig "$APP_DIR/.npmrc" --registry "$registry" "$npm_action" --omit=dev --prefix "$APP_DIR" --no-audit --no-fund --engine-strict); then
        succeeded=1
        break
      fi
      warn "npm 从 $registry 安装失败，尝试下一个候选"
    done
  fi
  [[ "$succeeded" -eq 1 ]] || return 1
  save_network_env
}

if ! install_npm_dependencies ci; then
  warn 'npm ci 失败，可能是旧部署的 lockfile 与 package.json 不一致；改用 npm install 更新依赖锁定文件'
  install_npm_dependencies install || die '所有可用 npm registry 都安装失败'
fi

MINEFLAYER_VERSION=$(
  cd "$APP_DIR" && "$NODE_EXEC_PATH" -p "require('mineflayer/package.json').version" 2>/dev/null || true
)
[[ "$MINEFLAYER_VERSION" == '4.39.1' ]] ||
  die "Mineflayer 版本验证失败：期望 4.39.1，实际为 ${MINEFLAYER_VERSION:-未安装}"

if ! (cd "$APP_DIR" && "$NODE_EXEC_PATH" -e "require.resolve('mineflayer')"); then
  die 'npm 安装命令返回成功，但仍无法加载 mineflayer；请检查 node_modules、npm registry 和磁盘空间后重试'
fi
if ! (cd "$APP_DIR" && "$NPM_BIN" --userconfig "$APP_DIR/.npmrc" ls mineflayer --depth=0 >/dev/null); then
  die 'Mineflayer 依赖树校验失败；请检查 npm ls mineflayer --depth=0 的输出后重试'
fi

chown -R root:"$SERVICE_GROUP" "$APP_DIR/node_modules"
chmod -R a+rX,go-w "$APP_DIR/node_modules"

write_env_value() {
  local key=$1
  local value=$2
  value=${value//$'\r'/}
  value=${value//$'\n'/}
  value=${value//\\/\\\\}
  value=${value//\"/\\\"}
  printf '%s="%s"\n' "$key" "$value"
}

validate_single_line() {
  [[ "$1" != *$'\n'* && "$1" != *$'\r'* ]] || die '配置值不能包含换行'
}

validate_password_value() {
  local value=$1
  [[ -n "$value" ]] || die '--password/MC_LOGIN_PASSWORD 不能为空'
  [[ "$value" != *$'\n'* && "$value" != *$'\r'* ]] || die '--password/MC_LOGIN_PASSWORD 不能包含换行'
  [[ "${#value}" -le 256 ]] || die '--password/MC_LOGIN_PASSWORD 最多 256 个字符'
  [[ "${value//[[:space:]]/}" != '' ]] || die '--password/MC_LOGIN_PASSWORD 不能全是空白'
}

update_env_key() {
  local file=$1
  local key=$2
  local value=$3
  local temp rendered line found=0
  temp=$(mktemp "${file}.tmp.XXXXXX") || die "无法创建配置临时文件：$file"
  rendered=$(write_env_value "$key" "$value")
  while IFS= read -r line || [[ -n "$line" ]]; do
    if [[ "$line" == "$key="* ]]; then
      if [[ "$found" -eq 0 ]]; then
        printf '%s\n' "$rendered" >> "$temp"
        found=1
      fi
    else
      printf '%s\n' "$line" >> "$temp"
    fi
  done < "$file"
  if [[ "$found" -eq 0 ]]; then
    printf '%s\n' "$rendered" >> "$temp"
  fi
  chmod 0640 "$temp"
  mv -f "$temp" "$file"
}

has_nonempty_config_value() {
  local key=$1
  awk -F= -v key="$key" '
    $1 == key {
      value = substr($0, index($0, "=") + 1)
      if (value != "" && value != "\"\"") found = 1
    }
    END { exit(found ? 0 : 1) }
  ' "$CONFIG_FILE"
}

if [[ ! -f "$CONFIG_FILE" ]]; then
  HOST_VALUE=${HOST_ARG:-${MC_HOST:-}}
  PORT_VALUE=${PORT_ARG:-${MC_PORT:-25565}}
  USERNAME_VALUE=${USERNAME_ARG:-${MC_USERNAME:-}}
  AUTH_VALUE=${AUTH_ARG:-${MC_AUTH:-offline}}
  if [[ "$VERSION_ARG_SET" -eq 1 ]]; then
    VERSION_VALUE=$VERSION_ARG
  elif [[ "${MC_VERSION+x}" == x ]]; then
    VERSION_VALUE=$MC_VERSION
  else
    VERSION_VALUE='26.1'
  fi
  [[ -z "$VERSION_VALUE" ]] && VERSION_VALUE='26.1'
  [[ "${VERSION_VALUE,,}" == 'auto' ]] && VERSION_VALUE='auto'
  if [[ "$PASSWORD_ARG_SET" -eq 1 ]]; then
    PASSWORD_VALUE=$PASSWORD_ARG
  elif [[ "${MC_LOGIN_PASSWORD+x}" == x ]]; then
    PASSWORD_VALUE=$MC_LOGIN_PASSWORD
  else
    PASSWORD_VALUE=''
  fi
  SERVER_NAME_VALUE=${SERVER_NAME_ARG:-${MC_SERVER_NAME:-}}

  if [[ -t 0 ]]; then
    [[ -n "$HOST_VALUE" ]] || read -r -p 'Minecraft 服务器地址：' HOST_VALUE
    [[ -n "$USERNAME_VALUE" ]] || read -r -p '机器人账号名或 Microsoft 账号：' USERNAME_VALUE
    if [[ "$PORT_ARG_SET" -eq 0 && -z "${MC_PORT:-}" ]]; then read -r -p '端口 [25565]：' PORT_VALUE; PORT_VALUE=${PORT_VALUE:-25565}; fi
    if [[ "$AUTH_ARG_SET" -eq 0 && -z "${MC_AUTH:-}" ]]; then read -r -p '认证模式 [offline/microsoft]（默认 offline）：' AUTH_VALUE; AUTH_VALUE=${AUTH_VALUE:-offline}; fi
    if [[ "$SERVER_NAME_ARG_SET" -eq 0 && -z "$SERVER_NAME_VALUE" ]]; then read -r -p '服务器名称（默认使用地址）：' SERVER_NAME_VALUE; fi
  fi

  [[ -n "$HOST_VALUE" ]] || die '缺少服务器地址；请使用 --host 或交互式输入'
  [[ -n "$USERNAME_VALUE" ]] || die '缺少机器人账号；请使用 --username 或交互式输入'
  SERVER_NAME_VALUE=${SERVER_NAME_VALUE:-$HOST_VALUE}
  AUTH_VALUE=${AUTH_VALUE,,}
  [[ "$AUTH_VALUE" == 'offline' || "$AUTH_VALUE" == 'microsoft' ]] || die '--auth 只能是 offline 或 microsoft'
  [[ "$PORT_VALUE" =~ ^[0-9]+$ && "$PORT_VALUE" -ge 1 && "$PORT_VALUE" -le 65535 ]] || die '--port 必须是 1 到 65535 的整数'
  for value in "$HOST_VALUE" "$USERNAME_VALUE" "$AUTH_VALUE" "$VERSION_VALUE" "$SERVER_NAME_VALUE"; do validate_single_line "$value"; done

  {
    write_env_value MC_HOST "$HOST_VALUE"
    write_env_value MC_PORT "$PORT_VALUE"
    write_env_value MC_USERNAME "$USERNAME_VALUE"
    write_env_value MC_AUTH "$AUTH_VALUE"
    write_env_value MC_VERSION "$VERSION_VALUE"
    write_env_value MC_SERVER_NAME "$SERVER_NAME_VALUE"
    write_env_value MC_LOGIN_DELAY_SECONDS '3'
    write_env_value MC_LOGIN_COMMAND '/l'
    if [[ -n "$PASSWORD_VALUE" ]]; then
      validate_password_value "$PASSWORD_VALUE"
      write_env_value MC_LOGIN_PASSWORD "$PASSWORD_VALUE"
    fi
    write_env_value MC_RECONNECT_INITIAL_SECONDS '5'
    write_env_value MC_RECONNECT_MAX_SECONDS '300'
    write_env_value MC_RECONNECT_JITTER_SECONDS '3'
    write_env_value MC_STATUS_INTERVAL_SECONDS '3'
    write_env_value MC_ANTIAFK 'true'
    write_env_value MC_ANTIAFK_INTERVAL_SECONDS '45'
    write_env_value MC_PHYSICS_ENABLED 'false'
    write_env_value MC_AUTO_RECONNECT 'true'
    write_env_value MC_STOP_ON_KICK 'true'
    write_env_value MC_DEBUG_PACKETS 'false'
    write_env_value MC_AI_ENABLED 'false'
    write_env_value MC_AI_PROTOCOL 'auto'
    write_env_value MC_AI_API_URL ''
    write_env_value MC_AI_MODEL 'gpt-4o-mini'
    write_env_value MC_AI_REASONING_EFFORT ''
    write_env_value MC_AI_SERVICE_TIER ''
    write_env_value MC_AI_REPLY_COMMAND '/m'
    write_env_value MC_AI_SYSTEM_PROMPT ''
    write_env_value MC_AI_TIMEOUT_SECONDS '45'
    write_env_value MC_AI_COOLDOWN_SECONDS '5'
    write_env_value MC_AI_MAX_RPM '20'
    write_env_value MC_AI_MAX_RPH '200'
    write_env_value MC_AI_MAX_CONCURRENT '3'
    write_env_value MC_AI_CONTEXT_ENABLED 'true'
    write_env_value MC_AI_MAX_HISTORY '6'
    write_env_value MC_AI_HISTORY_TTL_MINUTES '30'
    write_env_value MC_AI_MAX_REPLY_LENGTH '180'
    write_env_value MC_AI_MAX_CHUNKS '2'
    write_env_value MC_AI_CHUNK_DELAY_MS '800'
    write_env_value MC_AI_ALLOWLIST ''
    write_env_value MC_AI_BLOCKLIST ''
    write_env_value MC_AI_WHISPER_REGEX ''
    write_env_value MC_AI_WIKI_MODE 'auto'
    write_env_value MC_AI_WIKI_BASE_URL 'https://zh.minecraft.wiki'
    write_env_value MC_AI_WIKI_TIMEOUT_SECONDS '5'
    write_env_value MCBOT_DATA_DIR "$DATA_DIR"
    write_env_value MCBOT_STATUS_FILE "$DATA_DIR/status.json"
    write_env_value MCBOT_CONTROL_SOCKET '/run/minecraft-bot/control.sock'
    write_env_value MCBOT_CONTROL_MAX_TEXT '256'
    write_env_value MC_PROFILES_FOLDER "$DATA_DIR/auth"
  } > "$CONFIG_FILE"
  info "已创建配置文件：$CONFIG_FILE"
else
  grep -Eq '^MC_HOST=' "$CONFIG_FILE" || die "$CONFIG_FILE 缺少 MC_HOST"
  grep -Eq '^MC_USERNAME=' "$CONFIG_FILE" || die "$CONFIG_FILE 缺少 MC_USERNAME"
  if [[ "$HOST_ARG_SET" -eq 1 ]]; then
    validate_single_line "$HOST_ARG"
    update_env_key "$CONFIG_FILE" MC_HOST "$HOST_ARG"
    info '已按明确参数更新 MC_HOST'
  fi
  if [[ "$PORT_ARG_SET" -eq 1 ]]; then
    update_env_key "$CONFIG_FILE" MC_PORT "$PORT_ARG"
    info "已按明确参数更新 MC_PORT=$PORT_ARG"
  fi
  if [[ "$SERVER_NAME_ARG_SET" -eq 1 ]]; then
    validate_single_line "$SERVER_NAME_ARG"
    update_env_key "$CONFIG_FILE" MC_SERVER_NAME "$SERVER_NAME_ARG"
    info '已按明确参数更新 MC_SERVER_NAME'
  fi
  if [[ "$USERNAME_ARG_SET" -eq 1 ]]; then
    [[ -n "$USERNAME_ARG" ]] || die '--username 不能为空'
    validate_single_line "$USERNAME_ARG"
    update_env_key "$CONFIG_FILE" MC_USERNAME "$USERNAME_ARG"
    info '已按明确参数更新 MC_USERNAME'
  fi
  if [[ "$AUTH_ARG_SET" -eq 1 ]]; then
    update_env_key "$CONFIG_FILE" MC_AUTH "$AUTH_ARG"
    info "已按明确参数更新 MC_AUTH=$AUTH_ARG"
  fi
  if [[ "$VERSION_ARG_SET" -eq 1 ]]; then
    validate_single_line "$VERSION_ARG"
    [[ -z "$VERSION_ARG" ]] && VERSION_ARG='26.1'
    update_env_key "$CONFIG_FILE" MC_VERSION "$VERSION_ARG"
    if [[ "$VERSION_ARG" == 'auto' ]]; then
      info '已设置 MC_VERSION=auto，启动时将自动探测协议版本'
    else
      info "已按明确参数更新 MC_VERSION=$VERSION_ARG"
    fi
  fi
  if [[ "$PASSWORD_ARG_SET" -eq 1 ]]; then
    validate_password_value "$PASSWORD_ARG"
    update_env_key "$CONFIG_FILE" MC_LOGIN_PASSWORD "$PASSWORD_ARG"
    info '已更新服务器插件登录密码（密码不会输出）'
  elif [[ "${MC_LOGIN_PASSWORD+x}" == x && -n "${MC_LOGIN_PASSWORD:-}" ]]; then
    validate_password_value "$MC_LOGIN_PASSWORD"
    update_env_key "$CONFIG_FILE" MC_LOGIN_PASSWORD "$MC_LOGIN_PASSWORD"
    info '已按环境变量更新服务器插件登录密码（密码不会输出）'
  fi
  if ! grep -q '^MC_LOGIN_DELAY_SECONDS=' "$CONFIG_FILE"; then
    printf '\nMC_LOGIN_DELAY_SECONDS="3"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_LOGIN_COMMAND=' "$CONFIG_FILE"; then
    printf 'MC_LOGIN_COMMAND="/l"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MCBOT_CONTROL_SOCKET=' "$CONFIG_FILE"; then
    printf '\nMCBOT_CONTROL_SOCKET="/run/minecraft-bot/control.sock"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MCBOT_CONTROL_MAX_TEXT=' "$CONFIG_FILE"; then
    printf '\nMCBOT_CONTROL_MAX_TEXT="256"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_PHYSICS_ENABLED=' "$CONFIG_FILE"; then
    printf 'MC_PHYSICS_ENABLED="false"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AUTO_RECONNECT=' "$CONFIG_FILE"; then
    printf 'MC_AUTO_RECONNECT="true"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_STOP_ON_KICK=' "$CONFIG_FILE"; then
    printf 'MC_STOP_ON_KICK="true"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_DEBUG_PACKETS=' "$CONFIG_FILE"; then
    printf 'MC_DEBUG_PACKETS="false"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_ENABLED=' "$CONFIG_FILE"; then
    printf 'MC_AI_ENABLED="false"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_PROTOCOL=' "$CONFIG_FILE"; then
    printf 'MC_AI_PROTOCOL="auto"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_API_URL=' "$CONFIG_FILE"; then
    printf 'MC_AI_API_URL=""\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_MODEL=' "$CONFIG_FILE"; then
    printf 'MC_AI_MODEL="gpt-4o-mini"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_REASONING_EFFORT=' "$CONFIG_FILE"; then
    printf 'MC_AI_REASONING_EFFORT=""\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_SERVICE_TIER=' "$CONFIG_FILE"; then
    printf 'MC_AI_SERVICE_TIER=""\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_REPLY_COMMAND=' "$CONFIG_FILE"; then
    printf 'MC_AI_REPLY_COMMAND="/m"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_TIMEOUT_SECONDS=' "$CONFIG_FILE"; then
    printf 'MC_AI_TIMEOUT_SECONDS="45"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_COOLDOWN_SECONDS=' "$CONFIG_FILE"; then
    printf 'MC_AI_COOLDOWN_SECONDS="5"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_MAX_RPM=' "$CONFIG_FILE"; then
    printf 'MC_AI_MAX_RPM="20"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_MAX_RPH=' "$CONFIG_FILE"; then
    printf 'MC_AI_MAX_RPH="200"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_MAX_CONCURRENT=' "$CONFIG_FILE"; then
    printf 'MC_AI_MAX_CONCURRENT="3"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_CONTEXT_ENABLED=' "$CONFIG_FILE"; then
    printf 'MC_AI_CONTEXT_ENABLED="true"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_MAX_HISTORY=' "$CONFIG_FILE"; then
    printf 'MC_AI_MAX_HISTORY="6"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_HISTORY_TTL_MINUTES=' "$CONFIG_FILE"; then
    printf 'MC_AI_HISTORY_TTL_MINUTES="30"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_MAX_REPLY_LENGTH=' "$CONFIG_FILE"; then
    printf 'MC_AI_MAX_REPLY_LENGTH="180"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_MAX_CHUNKS=' "$CONFIG_FILE"; then
    printf 'MC_AI_MAX_CHUNKS="2"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_CHUNK_DELAY_MS=' "$CONFIG_FILE"; then
    printf 'MC_AI_CHUNK_DELAY_MS="800"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_ALLOWLIST=' "$CONFIG_FILE"; then
    printf 'MC_AI_ALLOWLIST=""\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_BLOCKLIST=' "$CONFIG_FILE"; then
    printf 'MC_AI_BLOCKLIST=""\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_WIKI_MODE=' "$CONFIG_FILE"; then
    printf 'MC_AI_WIKI_MODE="auto"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_WIKI_BASE_URL=' "$CONFIG_FILE"; then
    printf 'MC_AI_WIKI_BASE_URL="https://zh.minecraft.wiki"\n' >> "$CONFIG_FILE"
  fi
  if ! grep -q '^MC_AI_WIKI_TIMEOUT_SECONDS=' "$CONFIG_FILE"; then
    printf 'MC_AI_WIKI_TIMEOUT_SECONDS="5"\n' >> "$CONFIG_FILE"
  fi

  info "保留已有配置文件：$CONFIG_FILE"
fi
chown root:"$SERVICE_GROUP" "$CONFIG_FILE"
chmod 0640 "$CONFIG_FILE"

sed \
  -e "s|^WorkingDirectory=.*$|WorkingDirectory=$APP_DIR|" \
  -e "s|^EnvironmentFile=.*$|EnvironmentFile=-$CONFIG_FILE|" \
  -e "s|^Environment=HOME=.*$|Environment=HOME=$DATA_DIR|" \
  -e "s|^Environment=MCBOT_DATA_DIR=.*$|Environment=MCBOT_DATA_DIR=$DATA_DIR|" \
  -e "s|^Environment=MCBOT_STATUS_FILE=.*$|Environment=MCBOT_STATUS_FILE=$DATA_DIR/status.json|" \
  -e "s|^Environment=MCBOT_CONTROL_SOCKET=.*$|Environment=MCBOT_CONTROL_SOCKET=/run/minecraft-bot/control.sock|" \
  -e "s|^ExecStart=.*$|ExecStart=$NODE_EXEC_PATH $APP_DIR/src/bot.js|" \
  -e "s|^ReadWritePaths=.*$|ReadWritePaths=$DATA_DIR /run/minecraft-bot|" \
  "$SCRIPT_DIR/deploy/minecraft-bot.service" > "$SERVICE_FILE"
chmod 0644 "$SERVICE_FILE"

install_script_atomic /usr/local/bin/mcbot 0755 <<EOF_MCBOT
#!/usr/bin/env bash
export MCBOT_STATUS_FILE="\${MCBOT_STATUS_FILE:-$DATA_DIR/status.json}"
export MCBOT_CONTROL_SOCKET="\${MCBOT_CONTROL_SOCKET:-/run/minecraft-bot/control.sock}"
export MCBOT_CONFIG_ADMIN="\${MCBOT_CONFIG_ADMIN:-/usr/local/sbin/mcbot-config}"
export MCBOT_UPDATE_HELPER="\${MCBOT_UPDATE_HELPER:-/usr/local/sbin/mcbot-update}"
exec "$NODE_EXEC_PATH" "$APP_DIR/src/status-cli.js" "\$@"
EOF_MCBOT

systemctl daemon-reload
systemctl enable "$SERVICE_NAME"
if [[ "$NO_START" -eq 0 ]]; then
  systemctl restart "$SERVICE_NAME"
  info '服务已启动'
else
  info '按 --no-start 要求未立即启动服务'
fi

info '安装完成'
printf '\n'
printf '状态面板：mcbot\n'
printf '单次状态：mcbot once\n'
printf '机器人发言：mcbot say "你好"\n'
printf 'Minecraft 指令：mcbot command list\n'
printf '交互聊天：mcbot chat\n'
if has_nonempty_config_value MC_LOGIN_PASSWORD; then
  printf '服务器插件自动登录：已配置（密码不会显示）\n'
else
  printf '服务器插件自动登录：未配置\n'
fi
printf '日志跟踪：mcbot logs\n'
printf '服务状态：systemctl status %s\n' "$SERVICE_NAME"
printf '配置文件：%s\n' "$CONFIG_FILE"
