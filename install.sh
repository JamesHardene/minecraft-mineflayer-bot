#!/usr/bin/env bash
set -Eeuo pipefail
umask 077

REPO=${MCBOT_GITHUB_REPO:-JamesHardene/minecraft-mineflayer-bot}
RELEASE_TAG=${MCBOT_RELEASE_TAG:-latest}
RELEASE_SHA256=${MCBOT_RELEASE_SHA256:-}
ASSET_NAME=minecraft-bot-debian.zip
WORK_DIR=''

info() { printf '[mcbot-bootstrap] %s\n' "$*"; }
warn() { printf '[mcbot-bootstrap] 警告：%s\n' "$*" >&2; }
die() { printf '[mcbot-bootstrap] 错误：%s\n' "$*" >&2; exit 1; }
cleanup() {
  if [[ -n "$WORK_DIR" && -d "$WORK_DIR" ]]; then
    rm -rf -- "$WORK_DIR"
  fi
}
trap cleanup EXIT

command -v id >/dev/null 2>&1 || die '找不到 id'
[[ "$(id -u)" -eq 0 ]] || die '请使用 root 或 sudo 运行此脚本'
[[ "$REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die 'MCBOT_GITHUB_REPO 格式无效'

valid_https_url() {
  local url=$1
  [[ "$url" == https://* ]] || return 1
  [[ "$url" != *$'\n'* && "$url" != *$'\r'* && "$url" != *[[:space:]]* ]]
}

validate_single_line() {
  local name=$1
  local value=$2
  [[ -n "$value" ]] || die "$name 不能为空"
  [[ "$value" != *$'\n'* && "$value" != *$'\r'* ]] || die "$name 不能包含换行或回车"
}

validate_password() {
  local value=$1
  [[ -z "$value" ]] && return 0
  [[ "$value" != *$'\n'* && "$value" != *$'\r'* ]] || die '密码不能包含换行或回车'
  [[ "${#value}" -le 256 ]] || die '密码最多 256 个字符'
  [[ "${value//[[:space:]]/}" != '' ]] || die '密码不能全是空白'
}

prompt_value() {
  local variable=$1
  local label=$2
  local default=$3
  local value=${!variable:-}
  if [[ -z "$value" ]]; then
    if [[ -t 0 ]]; then
      if [[ -n "$default" ]]; then
        read -r -p "$label [$default]：" value || die '已取消输入'
        value=${value:-$default}
      else
        read -r -p "$label：" value || die '已取消输入'
      fi
    elif [[ -r /dev/tty ]]; then
      if [[ -n "$default" ]]; then
        read -r -p "$label [$default]：" value < /dev/tty || die '已取消输入'
        value=${value:-$default}
      else
        read -r -p "$label：" value < /dev/tty || die '已取消输入'
      fi
    elif [[ -n "$default" ]]; then
      value=$default
    else
      die "非交互式环境下缺少 ${variable}；请通过环境变量传入 ${variable} 后重试"
    fi
  fi
  printf -v "$variable" '%s' "$value"
}

prompt_password() {
  if [[ "${MC_LOGIN_PASSWORD+x}" == x ]]; then
    return 0
  fi
  if [[ -t 0 ]]; then
    read -r -s -p '服务器插件登录密码（回车跳过）：' MC_LOGIN_PASSWORD || MC_LOGIN_PASSWORD=''
    printf '\n'
  elif [[ -r /dev/tty ]]; then
    read -r -s -p '服务器插件登录密码（回车跳过）：' MC_LOGIN_PASSWORD < /dev/tty || MC_LOGIN_PASSWORD=''
    printf '\n' > /dev/tty 2>/dev/null || printf '\n'
  else
    MC_LOGIN_PASSWORD=''
  fi
}

ensure_tools() {
  local missing=()
  command -v curl >/dev/null 2>&1 || missing+=(curl)
  command -v unzip >/dev/null 2>&1 || missing+=(unzip)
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
  local item
  local -A seen=()
  local url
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
  for url in \
    "https://ghfast.top/https://github.com/${REPO}/${suffix}" \
    "https://github.com/${REPO}/${suffix}"; do
    if [[ -z "${seen[$url]:-}" ]]; then
      seen["$url"]=1
      printf '%s\n' "$url"
    fi
  done
}

resolve_release() {
  local api_url json tag candidate effective_url
  if [[ "$RELEASE_TAG" != 'latest' ]]; then
    validate_single_line 'MCBOT_RELEASE_TAG' "$RELEASE_TAG"
    [[ "$RELEASE_TAG" =~ ^[A-Za-z0-9._-]+$ ]] || die 'MCBOT_RELEASE_TAG 格式无效'
    RELEASE_API_TAG=$RELEASE_TAG
    return
  fi
  api_url="https://api.github.com/repos/${REPO}/releases/latest"
  valid_https_url "$api_url" || die 'GitHub API 地址无效'
  json=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 --connect-timeout 10 --max-time 30 \
    -H 'Accept: application/vnd.github+json' -H 'User-Agent: minecraft-bot-bootstrap' "$api_url" 2>/dev/null || true)
  if [[ -n "$json" ]]; then
    tag=$(printf '%s' "$json" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
  fi
  if [[ -z "${tag:-}" ]]; then
    warn '无法直连 GitHub API 获取 latest Release，尝试通过镜像解析跳转'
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
  [[ -n "${tag:-}" ]] || die '无法获取 GitHub latest Release；可设置 MCBOT_RELEASE_TAG（及 MCBOT_RELEASE_SHA256）固定版本后重试'
  [[ "$tag" != *'/'* && "$tag" != *'..'* ]] || die 'GitHub Release tag 无效'
  RELEASE_API_TAG=$tag

  info "发现最新 Release：$RELEASE_API_TAG"
}

extract_sha256() {
  local content=$1
  printf '%s\n' "$content" | awk -v target="$ASSET_NAME" '
    $0 ~ target && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{64}/ { match($0, /[0-9A-Fa-f]{64}/); print substr($0, RSTART, 64); exit }
    NR == 1 && $0 ~ /^[[:space:]]*[0-9A-Fa-f]{64}/ { match($0, /[0-9A-Fa-f]{64}/); print substr($0, RSTART, 64); exit }
  '
}

resolve_checksum_asset() {
  local api_url json name candidate raw digest parsed
  local checksum_names=()
  [[ -n "$RELEASE_SHA256" ]] && return 0
  api_url="https://api.github.com/repos/${REPO}/releases/tags/${RELEASE_API_TAG}"
  valid_https_url "$api_url" || die 'GitHub Release API 地址无效'
  json=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --connect-timeout 10 --max-time 30 \
    -H 'Accept: application/vnd.github+json' -H 'User-Agent: minecraft-bot-bootstrap' "$api_url" 2>/dev/null || true)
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
      return 0
    fi
    name=$(printf '%s' "$json" | sed -n 's/.*"name"[[:space:]]*:[[:space:]]*"\(minecraft-bot-debian\.zip\.sha256\|SHA256SUMS\)".*/\1/p' | head -n 1)
    if [[ -n "$name" ]]; then
      checksum_names=("$name")
    fi
  else
    warn '无法直连 GitHub API 获取校验和摘要，尝试通过镜像下载校验和文件'
  fi
  if ((${#checksum_names[@]} == 0)); then
    checksum_names=("${ASSET_NAME}.sha256" 'SHA256SUMS')
  fi
  for name in "${checksum_names[@]}"; do
    while IFS= read -r candidate; do
      valid_https_url "$candidate" || continue
      raw=$(curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --connect-timeout 10 --max-time 30 "$candidate" 2>/dev/null || true)
      [[ -n "$raw" ]] || continue
      parsed=$(extract_sha256 "$raw")
      if [[ "$parsed" =~ ^[0-9A-Fa-f]{64}$ ]]; then
        RELEASE_SHA256=$parsed
        return 0
      fi
    done < <(github_release_urls "releases/download/${RELEASE_API_TAG}/${name}")
  done
  die '无法获取或下载 Release 校验和；在 GitHub 受限环境中请设置 MCBOT_RELEASE_TAG 和 MCBOT_RELEASE_SHA256 后重试'
}

download_asset() {
  local candidate
  while IFS= read -r candidate; do
    valid_https_url "$candidate" || continue
    info "下载部署包：$candidate"
    if curl --proto '=https' --proto-redir '=https' -fL --retry 3 --connect-timeout 10 --max-time 180 \
      -o "$WORK_DIR/$ASSET_NAME" "$candidate"; then
      return 0
    fi
    warn "下载失败，尝试下一个地址"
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
    src/bot.js src/status-cli.js src/config-admin.js
    deploy/minecraft-bot.service .env.example
  )
  for file in "${files[@]}"; do
    [[ -f "$WORK_DIR/minecraft-bot/$file" ]] || die "ZIP 缺少必需文件：$file"
  done
}

main() {
  ensure_tools
  prompt_value MC_HOST 'Minecraft 服务器地址' ''
  prompt_value MC_PORT 'Minecraft 服务器端口' '25565'
  prompt_value MC_USERNAME '机器人用户名或 Microsoft 账号' ''
  prompt_value MC_AUTH '认证模式（offline/microsoft）' 'offline'
  prompt_value MC_VERSION '协议版本（留空自动探测）' ''
  prompt_value MC_SERVER_NAME '服务器名称' "$MC_HOST"
  prompt_password

  validate_single_line MC_HOST "$MC_HOST"
  validate_single_line MC_USERNAME "$MC_USERNAME"
  validate_single_line MC_AUTH "$MC_AUTH"
  validate_single_line MC_PORT "$MC_PORT"
  validate_single_line MC_SERVER_NAME "$MC_SERVER_NAME"
  validate_password "$MC_LOGIN_PASSWORD"
  [[ "$MC_PORT" =~ ^[0-9]+$ && "$MC_PORT" -ge 1 && "$MC_PORT" -le 65535 ]] || die '端口必须是 1 到 65535 的整数'
  MC_AUTH=${MC_AUTH,,}
  [[ "$MC_AUTH" == offline || "$MC_AUTH" == microsoft ]] || die '认证模式必须是 offline 或 microsoft'
  [[ "$MC_VERSION" == 'auto' ]] && MC_VERSION=''

  WORK_DIR=$(mktemp -d)
  chmod 0700 "$WORK_DIR"
  resolve_release
  resolve_checksum_asset
  [[ "$RELEASE_SHA256" =~ ^[0-9A-Fa-f]{64}$ ]] || die 'Release SHA-256 无效'
  download_asset || die '所有 GitHub/镜像下载地址均失败'
  printf '%s  %s\n' "$RELEASE_SHA256" "$WORK_DIR/$ASSET_NAME" | sha256sum -c - || die '部署包 SHA-256 校验失败'
  check_zip_paths
  unzip -q "$WORK_DIR/$ASSET_NAME" -d "$WORK_DIR"
  check_required_files
  chmod +x "$WORK_DIR/minecraft-bot/install-minecraft-bot.sh"

  local args=(--host "$MC_HOST" --port "$MC_PORT" --username "$MC_USERNAME" --auth "$MC_AUTH" --server-name "$MC_SERVER_NAME")
  [[ -n "$MC_VERSION" ]] && args+=(--version "$MC_VERSION")
  if [[ "${MCBOT_NO_START:-0}" == '1' ]]; then args+=(--no-start); fi
  info '开始调用正式安装器'
  if [[ -n "$MC_LOGIN_PASSWORD" ]]; then
    MC_LOGIN_PASSWORD="$MC_LOGIN_PASSWORD" "$WORK_DIR/minecraft-bot/install-minecraft-bot.sh" "${args[@]}"
  else
    "$WORK_DIR/minecraft-bot/install-minecraft-bot.sh" "${args[@]}"
  fi
  unset MC_LOGIN_PASSWORD
  info '引导安装完成'
}

main "$@"
