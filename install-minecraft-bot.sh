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
  --username NAME         机器人离线用户名
  --auth offline          v2.0 仅支持 offline 离线登录
  --offline               --auth offline 的快捷写法
  --version VERSION       协议版本（支持 1.21.5~26.1 / 770~775，默认 26.1，或 auto 自动探测）
  --password PASSWORD     入服后发送 /l PASSWORD；仅保存到受限配置文件
  --server-name NAME      状态面板显示的服务器名称
  --no-start              安装并启用开机自启，但不立即启动服务
  --reprobe-network       强制重新检测 GitHub 通道连通性
  -h, --help              显示帮助
USAGE
}

while (($# > 0)); do
  case "$1" in
    --host) (($# >= 2)) || die '--host 需要参数'; HOST_ARG=$2; HOST_ARG_SET=1; shift 2 ;;
    --port) (($# >= 2)) || die '--port 需要参数'; PORT_ARG=$2; PORT_ARG_SET=1; shift 2 ;;
    --username) (($# >= 2)) || die '--username 需要参数'; USERNAME_ARG=$2; USERNAME_ARG_SET=1; shift 2 ;;
    --auth) (($# >= 2)) || die '--auth 需要参数'; AUTH_ARG=$2; AUTH_ARG_SET=1; shift 2 ;;
    --offline) AUTH_ARG='offline'; AUTH_ARG_SET=1; shift ;;
    --version) (($# >= 2)) || die '--version 需要参数'; VERSION_ARG=$2; VERSION_ARG_SET=1; shift 2 ;;
    --password) (($# >= 2)) || die '--password 需要参数'; PASSWORD_ARG=$2; PASSWORD_ARG_SET=1; shift 2 ;;
    --server-name) (($# >= 2)) || die '--server-name 需要参数'; SERVER_NAME_ARG=$2; SERVER_NAME_ARG_SET=1; shift 2 ;;
    --no-start) NO_START=1; shift ;;
    --reprobe-network) REPROBE_NETWORK=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "未知选项：$1；使用 --help 查看帮助" ;;
  esac
done

[[ "$(id -u)" -eq 0 ]] || die '请使用 root 或 sudo 运行此脚本'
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
  [[ "$AUTH_ARG" == 'offline' ]] || die '当前 v2.0 仅支持离线登录（--auth offline）'
fi
if [[ "$VERSION_ARG_SET" -eq 1 && "${VERSION_ARG,,}" == 'auto' ]]; then
  VERSION_ARG='auto'
fi
if [[ "$PASSWORD_ARG_SET" -eq 1 ]]; then
  [[ -n "$PASSWORD_ARG" ]] || die '--password 不能为空'
  [[ "$PASSWORD_ARG" != *$'\n'* && "$PASSWORD_ARG" != *$'\r'* ]] || die '--password 不能包含换行或回车'
  [[ "${#PASSWORD_ARG}" -le 256 ]] || die '--password 最多 256 个字符'
  [[ "${PASSWORD_ARG//[[:space:]]/}" != '' ]] || die '--password 不能全是空白'
fi

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)

ARCH=$(uname -m)
case "$ARCH" in
  x86_64|amd64) BIN_REL='bin/mcbot-linux-amd64' ;;
  aarch64|arm64) BIN_REL='bin/mcbot-linux-arm64' ;;
  *) die "不支持的 CPU 架构：$ARCH（仅支持 x86_64/amd64 与 aarch64/arm64）" ;;
esac

[[ -f "$SCRIPT_DIR/$BIN_REL" ]] || die "缺少二进制文件：$SCRIPT_DIR/$BIN_REL"
[[ -f "$SCRIPT_DIR/deploy/minecraft-bot.service" ]] || die "缺少服务文件：$SCRIPT_DIR/deploy/minecraft-bot.service"
[[ -f "$SCRIPT_DIR/.env.example" ]] || die "缺少配置模板：$SCRIPT_DIR/.env.example"

command -v systemctl >/dev/null 2>&1 || die '找不到 systemctl；请在使用 systemd 的 Debian 主机上运行'
command -v useradd >/dev/null 2>&1 || die '找不到 useradd'
command -v usermod >/dev/null 2>&1 || die '找不到 usermod'
command -v groupadd >/dev/null 2>&1 || die '找不到 groupadd'
command -v getent >/dev/null 2>&1 || die '找不到 getent'

if systemctl cat "$SERVICE_NAME" >/dev/null 2>&1; then
  info "停止已有 $SERVICE_NAME 以便安全更新二进制文件"
  systemctl stop "$SERVICE_NAME" || true
fi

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

install -d -o root -g root -m 0755 "$APP_DIR" "$APP_DIR/deploy"
install -d -o "$SERVICE_USER" -g "$SERVICE_GROUP" -m 0755 "$DATA_DIR"
install -d -o root -g "$SERVICE_GROUP" -m 0750 "$CONFIG_DIR"

# Install Rust static binary atomically
TMP_BIN=$(mktemp "$APP_DIR/mcbot.tmp.XXXXXX")
install -o root -g root -m 0755 "$SCRIPT_DIR/$BIN_REL" "$TMP_BIN"
mv -f "$TMP_BIN" "$APP_DIR/mcbot"

install -o root -g root -m 0644 "$SCRIPT_DIR/deploy/minecraft-bot.service" "$APP_DIR/deploy/minecraft-bot.service"
install -o root -g root -m 0644 "$SCRIPT_DIR/.env.example" "$APP_DIR/.env.example"
if [[ -f "$SCRIPT_DIR/VERSION" && "$SCRIPT_DIR/VERSION" != "$APP_DIR/VERSION" ]]; then
  install -o root -g root -m 0644 "$SCRIPT_DIR/VERSION" "$APP_DIR/VERSION"
fi

# Clean up legacy Node.js v1.x runtime files if upgrading
rm -rf "$APP_DIR/node_modules" "$APP_DIR/src" "$APP_DIR/package.json" "$APP_DIR/package-lock.json" "$APP_DIR/.npmrc" /usr/local/sbin/mcbot-admin

INSTALLED_VER=$("$APP_DIR/mcbot" version 2>/dev/null || true)
[[ -n "$INSTALLED_VER" ]] || die "二进制验证失败：$APP_DIR/mcbot 无法正常运行"
info "已安装原生二进制：$APP_DIR/mcbot ($INSTALLED_VER, $ARCH)"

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
exec "$APP_DIR/mcbot" config-admin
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
      if [[ -z "${seen[$url]:-}" ]]; then seen["$url"]=1; printf '%s\n' "$url"; fi
    done
  fi
  if [[ -n "$SAVED_GITHUB_BASE_URL" ]]; then
    url="${SAVED_GITHUB_BASE_URL}/${REPO}/${suffix}"
    if [[ -z "${seen[$url]:-}" ]]; then seen["$url"]=1; printf '%s\n' "$url"; fi
  fi
  for url in \
    "https://github.com/${REPO}/${suffix}" \
    "https://gh-proxy.com/https://github.com/${REPO}/${suffix}"; do
    if [[ -z "${seen[$url]:-}" ]]; then seen["$url"]=1; printf '%s\n' "$url"; fi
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
  candidates+=("https://api.github.com/${path}" "https://gh-proxy.com/https://api.github.com/${path}")
  for url in "${candidates[@]}"; do
    [[ -z "${seen[$url]:-}" ]] || continue
    seen["$url"]=1
    valid_https_url "$url" || continue
    json=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --connect-timeout 10 --max-time 20 \
      -H 'Accept: application/vnd.github+json' -H 'User-Agent: minecraft-bot-updater' "$url" 2>/dev/null || true)
    if [[ -n "$json" ]]; then printf '%s' "$json"; return 0; fi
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
  RELEASE_API_TAG=$tag
  info "目标版本：$RELEASE_API_TAG"
}

extract_md5() {
  printf '%s\n' "$1" | awk -v target="$ASSET_NAME" '
    $0 ~ target && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{32}([[:space:]]|$)/ { match($0, /[0-9A-Fa-f]{32}/); print tolower(substr($0, RSTART, 32)); exit }
    NR == 1 && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{32}([[:space:]]|$)/ { match($0, /[0-9A-Fa-f]{32}/); print tolower(substr($0, RSTART, 32)); exit }
  '
}

extract_sha256() {
  printf '%s\n' "$1" | awk -v target="$ASSET_NAME" '
    $0 ~ target && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{64}/ { match($0, /[0-9A-Fa-f]{64}/); print substr($0, RSTART, 64); exit }
    NR == 1 && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{64}/ { match($0, /[0-9A-Fa-f]{64}/); print substr($0, RSTART, 64); exit }
  '
}

resolve_checksums() {
  local name candidate raw parsed
  if [[ -z "$RELEASE_SHA256" ]]; then
    for name in "${ASSET_NAME}.sha256" 'SHA256SUMS'; do
      while IFS= read -r candidate; do
        valid_https_url "$candidate" || continue
        raw=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 1 --connect-timeout 6 --max-time 15 "$candidate" 2>/dev/null || true)
        [[ -n "$raw" ]] || continue
        parsed=$(extract_sha256 "$raw")
        if [[ "$parsed" =~ ^[0-9A-Fa-f]{64}$ ]]; then
          RELEASE_SHA256=$parsed
          break 2
        fi
      done < <(github_release_urls "releases/download/${RELEASE_API_TAG}/${name}")
    done
  fi
  [[ "$RELEASE_SHA256" =~ ^[0-9A-Fa-f]{64}$ ]] || die '无法获取 Release SHA-256 校验和'
  if [[ -z "$RELEASE_MD5" ]]; then
    for name in "${ASSET_NAME}.md5" 'MD5SUMS'; do
      while IFS= read -r candidate; do
        valid_https_url "$candidate" || continue
        raw=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 1 --connect-timeout 6 --max-time 15 "$candidate" 2>/dev/null || true)
        [[ -n "$raw" ]] || continue
        parsed=$(extract_md5 "$raw")
        if [[ "$parsed" =~ ^[0-9a-f]{32}$ ]]; then
          RELEASE_MD5=$parsed
          break 2
        fi
      done < <(github_release_urls "releases/download/${RELEASE_API_TAG}/${name}")
    done
  fi
}

load_network_preference
WORK_DIR=$(mktemp -d)
chmod 0700 "$WORK_DIR"
resolve_release
resolve_checksums

downloaded=0
while IFS= read -r candidate; do
  valid_https_url "$candidate" || continue
  info "下载更新包：$candidate"
  if curl --proto '=https' --proto-redir '=https' -fL --retry 3 --connect-timeout 10 --max-time 180 \
    -o "$WORK_DIR/$ASSET_NAME" "$candidate"; then
    downloaded=1
    break
  fi
  warn '下载失败，尝试下一个地址'
done < <(github_release_urls "releases/download/${RELEASE_API_TAG}/${ASSET_NAME}")
[[ "$downloaded" -eq 1 ]] || die '下载更新包失败'

if [[ -n "$RELEASE_MD5" ]]; then
  LOCAL_MD5=$(md5sum "$WORK_DIR/$ASSET_NAME" | awk '{print tolower($1)}')
  [[ "$LOCAL_MD5" == "$RELEASE_MD5" ]] || die "更新包 MD5 校验失败（期望 ${RELEASE_MD5}，实际 ${LOCAL_MD5}）"
  info '更新包 MD5 校验通过'
fi
printf '%s  %s\n' "$RELEASE_SHA256" "$WORK_DIR/$ASSET_NAME" | sha256sum -c - || die '更新包 SHA-256 校验失败'
info '更新包 SHA-256 校验通过'

unzip -q "$WORK_DIR/$ASSET_NAME" -d "$WORK_DIR"
chmod +x "$WORK_DIR/minecraft-bot/install-minecraft-bot.sh"
info '开始应用更新（保留已有服务器配置）'
"$WORK_DIR/minecraft-bot/install-minecraft-bot.sh"
info "已更新到 $RELEASE_API_TAG"
EOF_UPDATE

install_script_atomic /usr/local/sbin/mcbot-uninstall 0750 <<'EOF_UNINSTALL'
#!/usr/bin/env bash
set -Eeuo pipefail
systemctl disable --now minecraft-bot.service 2>/dev/null || true
rm -f /etc/systemd/system/minecraft-bot.service /usr/local/bin/mcbot /usr/local/sbin/mcbot-admin /usr/local/sbin/mcbot-config /usr/local/sbin/mcbot-update /usr/local/sbin/mcbot-uninstall
systemctl daemon-reload
rm -rf /opt/minecraft-bot /etc/minecraft-bot /var/lib/minecraft-bot
userdel minecraft-bot 2>/dev/null || true
groupdel minecraft-bot 2>/dev/null || true
EOF_UNINSTALL

# Reuse or probe GitHub channel preference (.network.env)
NETWORK_ENV_FILE="$APP_DIR/.network.env"
GITHUB_PROBE_REPO=${MCBOT_GITHUB_REPO:-JamesHardene/minecraft-mineflayer-bot}
GITHUB_PROBE_SUFFIX='releases/latest/download/minecraft-bot-debian.zip.sha256'

valid_https_url() {
  local url=$1
  [[ "$url" == https://* ]] || return 1
  [[ "$url" != *$'\n'* && "$url" != *$'\r'* && "$url" != *[[:space:]]* ]]
}

read_saved_network_value() {
  local key=$1 raw=''
  [[ -r "$NETWORK_ENV_FILE" ]] || return 0
  raw=$(sed -n "s/^[[:space:]]*${key}=//p" "$NETWORK_ENV_FILE" | tail -n 1)
  raw="${raw#"${raw%%[![:space:]]*}"}"
  raw="${raw%"${raw##*[![:space:]]}"}"
  raw="${raw#\"}"
  raw="${raw%\"}"
  raw="${raw%/}"
  if [[ -n "$raw" ]] && valid_https_url "$raw"; then printf '%s' "$raw"; fi
}

probe_url() {
  local url=$1 best_time='' best_code='' attempt result http_code total
  for attempt in 1 2; do
    result=$(curl --proto '=https' --proto-redir '=https' -LfsS --connect-timeout 5 --max-time 12 -o /dev/null -w '%{http_code} %{time_total}' "$url" 2>/dev/null || true)
    http_code=${result%% *}
    total=${result#* }
    if [[ "$http_code" =~ ^[23][0-9][0-9]$ && "$total" != "$result" ]]; then
      if [[ -z "$best_time" ]] || awk -v c="$total" -v cur="$best_time" 'BEGIN { exit !(c < cur) }'; then
        best_time=$total
        best_code=$http_code
      fi
    fi
  done
  [[ -n "$best_time" ]] && printf '%s %s\n' "$best_time" "$best_code"
}

FORCE_REPROBE=0
if [[ "$REPROBE_NETWORK" -eq 1 || "${MCBOT_REPROBE_NETWORK:-0}" == '1' ]]; then
  FORCE_REPROBE=1
fi
SAVED_GITHUB_BASE_URL=$(read_saved_network_value GITHUB_BASE_URL)
GITHUB_BASE_URL=''
if [[ "$FORCE_REPROBE" -eq 0 && -z "${MCBOT_GITHUB_MIRRORS:-}" && -n "$SAVED_GITHUB_BASE_URL" ]]; then
  GITHUB_BASE_URL=$SAVED_GITHUB_BASE_URL
  info "复用已有 GitHub 通道偏好：$GITHUB_BASE_URL（跳过测速；如需重测请加 --reprobe-network）"
elif command -v curl >/dev/null 2>&1; then
  best_url='' best_time=''
  for candidate in "https://github.com" "https://gh-proxy.com/https://github.com"; do
    res=$(probe_url "${candidate}/${GITHUB_PROBE_REPO}/${GITHUB_PROBE_SUFFIX}" || true)
    if [[ -n "$res" ]]; then
      t=${res%% *}
      if [[ -z "$best_time" ]] || awk -v c="$t" -v cur="$best_time" 'BEGIN { exit !(c < cur) }'; then
        best_url=$candidate
        best_time=$t
      fi
    fi
  done
  GITHUB_BASE_URL=$best_url
  if [[ -n "$GITHUB_BASE_URL" ]]; then
    info "选择延迟最低的 GitHub 通道：$GITHUB_BASE_URL（${best_time}s）"
  fi
fi

cat > "$NETWORK_ENV_FILE" <<EOF_NETWORK
# Generated by install-minecraft-bot.sh; no credentials are stored here.
GITHUB_BASE_URL=$GITHUB_BASE_URL
EOF_NETWORK
chmod 0644 "$NETWORK_ENV_FILE"

write_env_value() {
  local key=$1 value=$2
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
  local file=$1 key=$2 value=$3 temp rendered line found=0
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
    [[ -n "$USERNAME_VALUE" ]] || read -r -p '机器人用户名（离线模式）：' USERNAME_VALUE
    if [[ "$PORT_ARG_SET" -eq 0 && -z "${MC_PORT:-}" ]]; then read -r -p '端口 [25565]：' PORT_VALUE; PORT_VALUE=${PORT_VALUE:-25565}; fi
    if [[ "$SERVER_NAME_ARG_SET" -eq 0 && -z "$SERVER_NAME_VALUE" ]]; then read -r -p '服务器名称（默认使用地址）：' SERVER_NAME_VALUE; fi
  fi

  [[ -n "$HOST_VALUE" ]] || die '缺少服务器地址；请使用 --host 或交互式输入'
  [[ -n "$USERNAME_VALUE" ]] || die '缺少机器人账号；请使用 --username 或交互式输入'
  SERVER_NAME_VALUE=${SERVER_NAME_VALUE:-$HOST_VALUE}
  [[ "$PORT_VALUE" =~ ^[0-9]+$ && "$PORT_VALUE" -ge 1 && "$PORT_VALUE" -le 65535 ]] || die '--port 必须是 1 到 65535 的整数'
  for value in "$HOST_VALUE" "$USERNAME_VALUE" "$VERSION_VALUE" "$SERVER_NAME_VALUE"; do validate_single_line "$value"; done

  {
    write_env_value MC_HOST "$HOST_VALUE"
    write_env_value MC_PORT "$PORT_VALUE"
    write_env_value MC_USERNAME "$USERNAME_VALUE"
    write_env_value MC_AUTH 'offline'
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
  } > "$CONFIG_FILE"
  info "已创建配置文件：$CONFIG_FILE"
else
  grep -Eq '^MC_HOST=' "$CONFIG_FILE" || die "$CONFIG_FILE 缺少 MC_HOST"
  grep -Eq '^MC_USERNAME=' "$CONFIG_FILE" || die "$CONFIG_FILE 缺少 MC_USERNAME"
  if grep -Eq '^MC_AUTH="?microsoft"?' "$CONFIG_FILE" && [[ "$AUTH_ARG_SET" -eq 0 ]]; then
    warn '检测到旧配置中 MC_AUTH=microsoft；v2.0 仅支持离线登录，请改为 MC_AUTH="offline" 后启动服务'
  fi
  if [[ "$HOST_ARG_SET" -eq 1 ]]; then update_env_key "$CONFIG_FILE" MC_HOST "$HOST_ARG"; fi
  if [[ "$PORT_ARG_SET" -eq 1 ]]; then update_env_key "$CONFIG_FILE" MC_PORT "$PORT_ARG"; fi
  if [[ "$SERVER_NAME_ARG_SET" -eq 1 ]]; then update_env_key "$CONFIG_FILE" MC_SERVER_NAME "$SERVER_NAME_ARG"; fi
  if [[ "$USERNAME_ARG_SET" -eq 1 ]]; then update_env_key "$CONFIG_FILE" MC_USERNAME "$USERNAME_ARG"; fi
  if [[ "$AUTH_ARG_SET" -eq 1 ]]; then update_env_key "$CONFIG_FILE" MC_AUTH 'offline'; fi
  if [[ "$VERSION_ARG_SET" -eq 1 ]]; then
    [[ -z "$VERSION_ARG" ]] && VERSION_ARG='26.1'
    update_env_key "$CONFIG_FILE" MC_VERSION "$VERSION_ARG"
  fi
  if [[ "$PASSWORD_ARG_SET" -eq 1 ]]; then
    validate_password_value "$PASSWORD_ARG"
    update_env_key "$CONFIG_FILE" MC_LOGIN_PASSWORD "$PASSWORD_ARG"
  elif [[ "${MC_LOGIN_PASSWORD+x}" == x && -n "${MC_LOGIN_PASSWORD:-}" ]]; then
    validate_password_value "$MC_LOGIN_PASSWORD"
    update_env_key "$CONFIG_FILE" MC_LOGIN_PASSWORD "$MC_LOGIN_PASSWORD"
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
  -e "s|^ExecStart=.*$|ExecStart=$APP_DIR/mcbot daemon|" \
  -e "s|^ReadWritePaths=.*$|ReadWritePaths=$DATA_DIR /run/minecraft-bot|" \
  "$SCRIPT_DIR/deploy/minecraft-bot.service" > "$SERVICE_FILE"
chmod 0644 "$SERVICE_FILE"

install_script_atomic /usr/local/bin/mcbot 0755 <<EOF_MCBOT
#!/usr/bin/env bash
export MCBOT_STATUS_FILE="\${MCBOT_STATUS_FILE:-$DATA_DIR/status.json}"
export MCBOT_CONTROL_SOCKET="\${MCBOT_CONTROL_SOCKET:-/run/minecraft-bot/control.sock}"
export MCBOT_CONFIG_ADMIN="\${MCBOT_CONFIG_ADMIN:-/usr/local/sbin/mcbot-config}"
export MCBOT_UPDATE_HELPER="\${MCBOT_UPDATE_HELPER:-/usr/local/sbin/mcbot-update}"
exec "$APP_DIR/mcbot" "\$@"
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
