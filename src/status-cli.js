'use strict';

const fs = require('fs');
const net = require('net');
const path = require('path');
const readline = require('readline');
const { spawn, spawnSync } = require('child_process');

const statusFile = process.env.MCBOT_STATUS_FILE || '/var/lib/minecraft-bot/status.json';
const controlSocket = process.env.MCBOT_CONTROL_SOCKET || '/run/minecraft-bot/control.sock';
const serviceName = process.env.MCBOT_SERVICE_NAME || 'minecraft-bot.service';
const configAdmin = process.env.MCBOT_CONFIG_ADMIN || '/usr/local/sbin/mcbot-config';
const updateHelper = process.env.MCBOT_UPDATE_HELPER || '/usr/local/sbin/mcbot-update';
const githubRepo = process.env.MCBOT_GITHUB_REPO || 'JamesHardene/minecraft-mineflayer-bot';
const refreshMs = 2000;
let readlineInterface = null;
const controlTimeoutMs = 10000;
const noColor = Boolean(process.env.NO_COLOR) || !process.stdout.isTTY;

function paint(code, value) {
  return noColor ? value : `\u001b[${code}m${value}\u001b[0m`;
}

function readStatus() {
  try {
    const data = JSON.parse(fs.readFileSync(statusFile, 'utf8'));
    if (!data || typeof data !== 'object' || Array.isArray(data)) {
      throw new Error('status file does not contain a JSON object');
    }
    return data;
  } catch (error) {
    if (error.code === 'ENOENT') {
      return {
        status: 'not_started',
        serverName: '-',
        serverAddress: '-',
        botUsername: '-',
        botUuid: null,
        lastError: 'status file does not exist; the service may not have started yet'
      };
    }
    return {
      status: 'read_error',
      serverName: '-',
      serverAddress: '-',
      botUsername: '-',
      lastError: error.message
    };
  }
}

function valueOrDash(value) {
  return value === undefined || value === null || value === '' ? '-' : String(value);
}

function finite(value) {
  const number = Number(value);
  return Number.isFinite(number) ? number : null;
}

function formatDuration(milliseconds) {
  if (!Number.isFinite(milliseconds) || milliseconds < 0) return '-';
  let seconds = Math.floor(milliseconds / 1000);
  const days = Math.floor(seconds / 86400);
  seconds %= 86400;
  const hours = Math.floor(seconds / 3600);
  seconds %= 3600;
  const minutes = Math.floor(seconds / 60);
  seconds %= 60;
  const parts = [];
  if (days) parts.push(`${days}d`);
  if (hours || parts.length) parts.push(`${hours}h`);
  if (minutes || parts.length) parts.push(`${minutes}m`);
  parts.push(`${seconds}s`);
  return parts.join(' ');
}

function durationSince(iso, endIso = null) {
  if (!iso) return '-';
  const timestamp = Date.parse(iso);
  const endTimestamp = endIso ? Date.parse(endIso) : Date.now();
  if (!Number.isFinite(timestamp) || !Number.isFinite(endTimestamp) || endTimestamp < timestamp) return '-';
  return formatDuration(endTimestamp - timestamp);
}

function formatPosition(position) {
  if (!position || ![position.x, position.y, position.z].every((value) => Number.isFinite(Number(value)))) {
    return '-';
  }
  return `${Number(position.x).toFixed(2)}, ${Number(position.y).toFixed(2)}, ${Number(position.z).toFixed(2)}`;
}

function formatTime(iso) {
  if (!iso) return '-';
  const timestamp = Date.parse(iso);
  return Number.isFinite(timestamp) ? new Date(timestamp).toLocaleString() : '-';
}

function formatClockTime(iso) {
  const parsed = iso ? Date.parse(iso) : NaN;
  const timestamp = Number.isFinite(parsed) ? parsed : Date.now();
  const utc8 = new Date(timestamp + 8 * 60 * 60 * 1000);
  const pad = (n) => String(n).padStart(2, '0');
  return `${pad(utc8.getUTCHours())}:${pad(utc8.getUTCMinutes())}:${pad(utc8.getUTCSeconds())}`;
}

function statusLabel(status) {
  const labels = {
    starting: ['启动中', '33'],
    connecting: ['连接中', '33'],
    logged_in: ['已登录，等待出生点', '33'],
    online: ['在线', '32'],
    reconnecting: ['等待重连', '33'],
    offline: ['离线', '31'],
    kicked: ['被服务器踢出', '31'],
    error: ['错误', '31'],
    stopping: ['停止中', '33'],
    stopped: ['已停止', '90'],
    not_started: ['未启动', '90'],
    read_error: ['状态读取失败', '31']
  };
  const [label, color] = labels[status] || [valueOrDash(status), '37'];
  return paint(color, label);
}

function metricLine(label, value) {
  return `${paint('36', label.padEnd(14, ' '))}${valueOrDash(value)}`;
}

function render(status) {
  const lines = [];
  lines.push(paint('1;36', 'Mineflayer 机器人状态'));
  lines.push('');
  lines.push(metricLine('状态', statusLabel(status.status)));
  lines.push(metricLine('机器人用户名', status.botUsername));
  lines.push(metricLine('机器人 UUID', status.botUuid));
  lines.push(metricLine('服务器名称', status.serverName || status.host));
  lines.push(metricLine('服务器地址', status.serverAddress || (status.host ? `${status.host}:${status.port || 25565}` : null)));
  lines.push(metricLine('服务器延迟', status.latencyMs === null || status.latencyMs === undefined ? null : `${status.latencyMs} ms`));
  lines.push(metricLine('服务器人数', status.onlinePlayers === null || status.onlinePlayers === undefined ? null : `${status.onlinePlayers}（可见列表）`));
  lines.push(metricLine('所在世界', status.world));
  lines.push(metricLine('机器人坐标', formatPosition(status.position)));
  lines.push(metricLine('机器人运行时间', durationSince(status.startedAt)));
  lines.push(metricLine('连接运行时间', durationSince(status.connectedAt, status.disconnectedAt)));
  lines.push(metricLine('重连次数', status.reconnectAttempt));
  lines.push(metricLine('最后更新', formatTime(status.lastUpdateAt)));

  const tps = finite(status.tps ?? status.serverTps);
  const mspt = finite(status.mspt ?? status.serverMspt);
  if (tps !== null) lines.push(metricLine('服务器 TPS', tps));
  if (mspt !== null) lines.push(metricLine('服务器 MSPT', `${mspt} ms`));

  if (status.nextReconnectAt) lines.push(metricLine('下次重连', formatTime(status.nextReconnectAt)));
  if (status.kickedReason) lines.push(metricLine('踢出原因', status.kickedReason));
  if (status.lastError) lines.push(metricLine('最近错误', status.lastError));
  lines.push('');
  return lines.join('\n');
}

function printOnce() {
  process.stdout.write(`${render(readStatus())}\n`);
}

function watch() {
  if (!process.stdout.isTTY || !process.stdin.isTTY) {
    printOnce();
    return;
  }

  const draw = () => {
    process.stdout.write('\u001b[2J\u001b[H');
    process.stdout.write(`${render(readStatus())}\n`);
  };
  const stop = () => {
    clearInterval(timer);
    if (process.stdin.isTTY && process.stdin.setRawMode) process.stdin.setRawMode(false);
    process.stdin.pause();
    process.stdout.write('\n');
  };
  const onKey = (chunk) => {
    if (chunk.toString().toLowerCase() === 'q' || chunk[0] === 3) {
      stop();
      process.exit(0);
    }
  };

  draw();
  const timer = setInterval(draw, refreshMs);
  process.stdin.setRawMode(true);
  process.stdin.resume();
  process.stdin.on('data', onKey);
  process.once('SIGINT', () => {
    stop();
    process.exit(0);
  });
}

function connectControl() {
  return new Promise((resolve, reject) => {
    const socket = net.createConnection(controlSocket);
    let settled = false;
    const timer = setTimeout(() => {
      settled = true;
      socket.destroy();
      reject(new Error(`连接控制 socket 超时：${controlSocket}`));
    }, controlTimeoutMs);

    const fail = (error) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      reject(error);
    };
    socket.once('connect', () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      socket.setEncoding('utf8');
      resolve(socket);
    });
    socket.once('error', fail);
  });
}

function sendControlRequest(socket, request) {
  socket.write(`${JSON.stringify(request)}\n`);
}

function parseControlLines(socket, onMessage) {
  let buffer = '';
  socket.on('data', (chunk) => {
    buffer += chunk;
    let index;
    while ((index = buffer.indexOf('\n')) !== -1) {
      const line = buffer.slice(0, index).replace(/\r$/, '');
      buffer = buffer.slice(index + 1);
      if (!line) continue;
      try {
        onMessage(JSON.parse(line));
      } catch (error) {
        onMessage({ ok: false, error: `控制响应不是有效 JSON：${error.message}` });
      }
    }
  });
}

async function oneShotControl(op, text) {
  const socket = await connectControl();
  return new Promise((resolve, reject) => {
    const requestId = `cli-${Date.now()}-${Math.random().toString(16).slice(2)}`;
    const timer = setTimeout(() => {
      socket.destroy();
      reject(new Error('等待机器人响应超时'));
    }, controlTimeoutMs);
    parseControlLines(socket, (message) => {
      if (message.id !== requestId) return;
      clearTimeout(timer);
      socket.end();
      if (message.ok) resolve(message);
      else reject(new Error(message.error || '机器人拒绝了请求'));
    });
    socket.once('error', (error) => {
      clearTimeout(timer);
      reject(error);
    });
    sendControlRequest(socket, { id: requestId, op, text });
  });
}

function printControlError(error) {
  process.stderr.write(`[mcbot] ${error.message}\n`);
  process.exitCode = 1;
}

async function sendChatOnce(text) {
  if (!text || !text.trim()) throw new Error('聊天内容不能为空');
  const response = await oneShotControl('say', text);
  process.stdout.write(`已发送：${response.text}\n`);
}

async function sendCommandOnce(command) {
  if (!command || !command.trim()) throw new Error('Minecraft 指令不能为空');
  const response = await oneShotControl('command', command);
  process.stdout.write(`已发送指令：${response.command}\n`);
}

function printChatHelp() {
  process.stdout.write('输入普通文本让机器人发言；以 / 开头的内容会作为 Minecraft 指令发送。\n');
  process.stdout.write(':status 查看状态，:help 查看帮助，:quit 或 :exit 退出。\n');
}

async function chatConsole() {
  if (!process.stdin.isTTY || !process.stdout.isTTY) {
    throw new Error('mcbot chat 需要交互式 TTY；请使用 mcbot say 或 mcbot command 发送单条内容');
  }

  const socket = await connectControl();
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    if (readlineInterface) readlineInterface.close();
    socket.end();
  };

  const writeAsyncOutput = (text, color = null) => {
    const output = color ? paint(color, text) : text;
    if (!readlineInterface) {
      process.stdout.write(`${output}\n`);
      return;
    }
    readline.clearLine(process.stdout, 0);
    readline.cursorTo(process.stdout, 0);
    process.stdout.write(`${output}\n`);
    readlineInterface.prompt(true);
  };

  parseControlLines(socket, (message) => {
    if (message.event === 'message') {
      writeAsyncOutput(`[${formatClockTime(message.time)}] ${message.text}`, '33');
      return;
    }
    if (message.event === 'status') {
      writeAsyncOutput(`[状态] ${message.status.status}`, '90');
      return;
    }
    if (message.op === 'status' && message.ok) {
      writeAsyncOutput(render(message.status));
      return;
    }
    if ((message.op === 'say' || message.op === 'command') && message.ok) {
      writeAsyncOutput(`[已发送] ${message.text || message.command}`, '32');
      return;
    }
    if (message.id && message.ok === false) {
      writeAsyncOutput(`[错误] ${message.error || '请求失败'}`, '31');
    }
  });
  socket.on('close', () => {
    if (!closed) {
      process.stdout.write('\n控制连接已关闭。\n');
      process.exitCode = 1;
      closed = true;
      if (readlineInterface) readlineInterface.close();
    }
  });
  socket.on('error', (error) => {
    if (!closed) process.stderr.write(`[mcbot] 控制连接错误：${error.message}\n`);
  });

  readlineInterface = readline.createInterface({
    input: process.stdin,
    output: process.stdout,
    prompt: '> '
  });

  sendControlRequest(socket, { id: 'subscribe', op: 'subscribe' });
  printChatHelp();
  readlineInterface.prompt();

  readlineInterface.on('line', (line) => {
    const input = line.trim();
    if (!input) {
      readlineInterface.prompt();
      return;
    }
    if (input === ':quit' || input === ':exit') {
      close();
      return;
    }
    if (input === ':help') {
      printChatHelp();
      readlineInterface.prompt();
      return;
    }
    if (input === ':status') {
      sendControlRequest(socket, { id: `status-${Date.now()}`, op: 'status' });
      return;
    }

    const request = input.startsWith('/')
      ? { id: `command-${Date.now()}`, op: 'command', text: input }
      : { id: `say-${Date.now()}`, op: 'say', text: input };
    sendControlRequest(socket, request);
  });
  readlineInterface.on('close', close);

  await new Promise((resolve) => {
    const onSigint = () => {
      socket.off('close', onClose);
      close();
      resolve();
    };
    const onClose = () => {
      process.off('SIGINT', onSigint);
      resolve();
    };
    socket.once('close', onClose);
    process.once('SIGINT', onSigint);
  });
}

function runSystemctl(action, extraArgs = []) {
  const command = process.getuid && process.getuid() === 0 ? 'systemctl' : 'sudo';
  const args = command === 'systemctl' ? [action, serviceName, ...extraArgs] : ['systemctl', action, serviceName, ...extraArgs];
  const result = spawnSync(command, args, { stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`systemctl ${action} failed`);
}

function promptLine(question) {
  return new Promise((resolve, reject) => {
    const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
    let finished = false;
    rl.once('SIGINT', () => {
      if (finished) return;
      finished = true;
      rl.close();
      process.stdout.write('\n');
      const error = new Error('已取消输入');
      error.cancelled = true;
      reject(error);
    });
    rl.once('close', () => {
      if (finished) return;
      finished = true;
      resolve(null);
    });
    rl.question(question, (answer) => {
      if (finished) return;
      finished = true;
      rl.close();
      resolve(answer.trim());
    });
  });
}

function promptSecret(question) {
  return new Promise((resolve, reject) => {
    process.stdout.write(question);
    const stdin = process.stdin;
    const wasRaw = stdin.isRaw;
    const { StringDecoder } = require('string_decoder');
    const decoder = new StringDecoder('utf8');
    if (stdin.isTTY && stdin.setRawMode) stdin.setRawMode(true);
    stdin.resume();
    let value = '';
    let inEscape = false;
    let csiMode = false;
    const cleanup = () => {
      if (stdin.isTTY && stdin.setRawMode) stdin.setRawMode(Boolean(wasRaw));
      stdin.off('data', onData);
      stdin.pause();
      process.stdout.write('\n');
    };
    const onData = (chunk) => {
      const text = typeof chunk === 'string' ? chunk : decoder.write(chunk);
      for (const char of text) {
        const code = char.codePointAt(0);
        if (inEscape) {
          if (!csiMode) {
            if (char === '[' || char === 'O') {
              csiMode = true;
            } else {
              inEscape = false;
            }
          } else if (code >= 0x40 && code <= 0x7e) {
            inEscape = false;
            csiMode = false;
          }
          continue;
        }
        if (code === 0x1b) {
          inEscape = true;
          csiMode = false;
          continue;
        }
        if (code === 3) {
          cleanup();
          const error = new Error('已取消配置编辑');
          error.cancelled = true;
          reject(error);
          return;
        }
        if (code === 13 || code === 10) {
          cleanup();
          resolve(value);
          return;
        }
        if (code === 127 || code === 8) {
          value = Array.from(value).slice(0, -1).join('');
          continue;
        }
        if (code >= 32) value += char;
      }
    };
    stdin.on('data', onData);
  });
}

function configAdminRequest(request) {
  const command = process.getuid && process.getuid() === 0 ? configAdmin : 'sudo';
  const args = command === configAdmin ? [] : [configAdmin];
  const result = spawnSync(command, args, { input: `${JSON.stringify(request)}\n`, encoding: 'utf8' });
  if (result.error) throw result.error;
  const line = String(result.stdout || '').trim().split(/\r?\n/).filter(Boolean).pop();
  if (!line) throw new Error(result.stderr || '配置管理器没有返回结果');
  const response = JSON.parse(line);
  if (!response.ok) throw new Error(response.error || '配置更新失败');
  return response;
}

function readServiceState() {
  const query = (action) => {
    const result = spawnSync('systemctl', [action, serviceName], { encoding: 'utf8' });
    if (result.error) return 'unknown';
    return (result.stdout || result.stderr || '').trim() || 'unknown';
  };
  return { active: query('is-active'), enabled: query('is-enabled') };
}

const {
  AI_PROTOCOLS,
  AI_PROTOCOL_LABELS,
  maskSecret,
  normalizeUrlInput,
  analyzeAiUrl,
  parseIncomingWhisper
} = require('./ai-client');
const {
  MC_WIKI_MODES,
  MC_WIKI_MODE_LABELS,
  DEFAULT_WIKI_BASE_URL,
  normalizeWikiBaseUrl,
  searchMinecraftWiki
} = require('./mc-wiki');

const BASIC_CONFIG_FIELDS = [
  { key: 'MC_HOST', label: '服务器地址' },
  { key: 'MC_PORT', label: '服务器端口', fallback: '25565' },
  { key: 'MC_USERNAME', label: '机器人用户名' },
  { key: 'MC_AUTH', label: '认证模式 (offline/microsoft)', fallback: 'offline', normalize: (v) => v.toLowerCase() },
  { key: 'MC_VERSION', label: '协议版本 (默认 26.1，auto 自动探测)', fallback: '26.1', display: (v) => v || '26.1' },
  { key: 'MC_SERVER_NAME', label: '服务器名称' },
  { key: 'MC_LOGIN_PASSWORD', label: '插件登录密码', secret: true }
];

const ADVANCED_CONFIG_FIELDS = [
  { key: 'MC_LOGIN_COMMAND', label: '登录命令', fallback: '/l' },
  { key: 'MC_LOGIN_DELAY_SECONDS', label: '登录延迟 (秒)', fallback: '3' },
  { key: 'MC_RECONNECT_INITIAL_SECONDS', label: '初始重连 (秒)', fallback: '5' },
  { key: 'MC_RECONNECT_MAX_SECONDS', label: '最大重连 (秒)', fallback: '300' },
  { key: 'MC_RECONNECT_JITTER_SECONDS', label: '重连抖动 (秒)', fallback: '3' },
  { key: 'MC_STATUS_INTERVAL_SECONDS', label: '状态刷新 (秒)', fallback: '3' },
  { key: 'MC_ANTIAFK', label: 'Anti-AFK (true/false)', fallback: 'true' },
  { key: 'MC_ANTIAFK_INTERVAL_SECONDS', label: 'Anti-AFK 间隔 (秒)', fallback: '45' },
  { key: 'MC_PHYSICS_ENABLED', label: '物理模拟 (反作弊服建议 false)', fallback: 'false' },
  { key: 'MC_AUTO_RECONNECT', label: '断线自动重连 (true/false)', fallback: 'true' },
  { key: 'MC_STOP_ON_KICK', label: '被踢后停止重试 (true/false)', fallback: 'true' },
  { key: 'MC_DEBUG_PACKETS', label: '日志输出数据包内容 (true/false)', fallback: 'false' }
];

async function editConfigMenu() {
  const current = configAdminRequest({ action: 'get' });
  const original = { ...current.values };
  const draft = { ...current.values };
  const secretState = {
    password: { configured: Boolean(current.passwordConfigured), action: undefined, value: '' }
  };
  const allFields = [...BASIC_CONFIG_FIELDS, ...ADVANCED_CONFIG_FIELDS];
  const isFieldModified = (field) => {
    if (field.secret) return Boolean(secretState.password.action);
    return String(draft[field.key] ?? '') !== String(original[field.key] ?? '');
  };
  let showAdvanced = false;

  while (true) {
    const fields = showAdvanced ? allFields : BASIC_CONFIG_FIELDS;
    const dirtyCount = allFields.filter(isFieldModified).length;
    const dirty = dirtyCount > 0;
    process.stdout.write(`\n${paint('1;36', '编辑配置')}${dirty ? paint('33', `（有 ${dirtyCount} 项未保存修改）`) : ''}\n`);
    fields.forEach((field, idx) => {
      const modified = isFieldModified(field);
      let shown;
      if (field.secret) {
        const s = secretState.password;
        if (s.action === 'set') shown = '已修改（待保存）';
        else if (s.action === 'clear') shown = '将清除（待保存）';
        else shown = s.configured ? '已配置' : '未配置';
      } else {
        const raw = draft[field.key] ?? '';
        shown = field.display ? field.display(raw) : (raw || field.fallback || '-');
      }
      const indexText = modified ? `*${idx + 1}`.padStart(3, ' ') : String(idx + 1).padStart(3, ' ');
      const line = ` ${indexText}. ${field.label}：${shown}`;
      process.stdout.write(`${modified ? paint('1;33', line) : line}\n`);
    });
    const advHint = showAdvanced ? 'a 收起高级项' : 'a 展开高级项';
    process.stdout.write(`  ${paint('90', `[编号修改 | ${advHint} | s 保存并重启 | 0 取消返回]`)}\n`);

    let input;
    try {
      input = await promptLine('配置> ');
    } catch (error) {
      if (error.cancelled) { process.stdout.write('已取消配置编辑。\n'); return; }
      throw error;
    }
    if (input === null || input === '0' || input.toLowerCase() === 'q') {
      if (dirty) process.stdout.write('已放弃未保存的修改。\n');
      return;
    }
    if (input.toLowerCase() === 'a') {
      showAdvanced = !showAdvanced;
      continue;
    }
    if (input.toLowerCase() === 's') {
      if (!dirty) {
        process.stdout.write('未作修改。\n');
        return;
      }
      const request = { action: 'update', values: draft };
      if (secretState.password.action) {
        request.passwordAction = secretState.password.action;
        if (secretState.password.action === 'set') request.password = secretState.password.value;
      }
      const result = configAdminRequest(request);
      process.stdout.write('配置已保存，正在重启服务...\n');
      try {
        runSystemctl('restart');
        process.stdout.write('服务已重启。\n');
      } catch (error) {
        process.stderr.write(`[mcbot] 配置已保存，但服务重启失败：${error.message}\n请执行 sudo systemctl restart ${serviceName}\n`);
      }
      return result;
    }

    const index = Number(input);
    if (!Number.isInteger(index) || index < 1 || index > fields.length) {
      process.stdout.write('无效选项。\n');
      continue;
    }
    const field = fields[index - 1];
    try {
      if (field.secret) {
        const s = secretState.password;
        const val = await promptSecret('新插件密码（回车保留，输入 CLEAR 清除）：');
        if (val === 'CLEAR') {
          s.action = 'clear';
          s.value = '';
          s.configured = false;
        } else if (val) {
          s.action = 'set';
          s.value = val;
          s.configured = true;
        }
      } else {
        const cur = draft[field.key] || field.fallback || '';
        const next = await promptLine(`${field.label} [${cur || '-'}]：`);
        if (next !== null && next !== '') {
          draft[field.key] = field.normalize ? field.normalize(next) : next;
        }
      }
    } catch (error) {
      if (error.cancelled) process.stdout.write('已取消该项修改。\n');
      else throw error;
    }
  }
}

const AI_EFFORT_OPTIONS = [
  { value: '', label: '自动 / 不传（默认）' },
  { value: 'none', label: 'none（关闭思考）' },
  { value: 'minimal', label: 'minimal（极低）' },
  { value: 'low', label: 'low（低）' },
  { value: 'medium', label: 'medium（中）' },
  { value: 'high', label: 'high（高）' },
  { value: 'xhigh', label: 'xhigh（极高）' }
];

const AI_TIER_OPTIONS = [
  { value: '', label: '自动 / 不传（默认）' },
  { value: 'default', label: 'default（正常）' },
  { value: 'flex', label: 'flex（低价慢速）' },
  { value: 'priority', label: 'priority（fast / 优先高速）' },
  { value: '__custom__', label: '自定义值（如 ultra_fast / fast / scale）' }
];

const AI_CONFIG_FIELDS = [
  { key: 'MC_AI_ENABLED', label: 'AI 私信自动回复开关', fallback: 'false', kind: 'bool' },
  { key: 'MC_AI_PROTOCOL', label: 'API 协议类型', fallback: 'auto', kind: 'protocol', display: (v) => AI_PROTOCOL_LABELS[v || 'auto'] || v },
  { key: 'MC_AI_API_URL', label: 'API 地址（支持域名 / /v1 / 完整端点）', fallback: '' },
  { key: 'MC_AI_API_KEY', label: 'API Key', secret: 'aiApiKey' },
  { key: 'MC_AI_MODEL', label: '模型名称', fallback: 'gpt-4o-mini', kind: 'model' },
  { key: 'MC_AI_REASONING_EFFORT', label: '思考强度', fallback: '', kind: 'effort', display: (v) => v || '自动（不传）' },
  { key: 'MC_AI_SERVICE_TIER', label: 'OpenAI 速度档位 (service_tier)', fallback: '', kind: 'tier', display: (v) => v || '自动（不传）' },
  { key: 'MC_AI_CONTEXT_ENABLED', label: '上下文记忆开关', fallback: 'true', kind: 'bool' },
  { key: 'MC_AI_MAX_HISTORY', label: '上下文保留轮数 (0-50)', fallback: '6' },
  { key: 'MC_AI_HISTORY_TTL_MINUTES', label: '上下文过期时间 (分钟, 1-1440)', fallback: '30' },
  { key: 'MC_AI_COOLDOWN_SECONDS', label: '单人冷却时间 (秒, 0-300)', fallback: '5' },
  { key: 'MC_AI_MAX_RPM', label: '全局每分钟上限 RPM (0=不限)', fallback: '20' },
  { key: 'MC_AI_MAX_RPH', label: '全局每小时上限 RPH (0=不限)', fallback: '200' },
  { key: 'MC_AI_MAX_CONCURRENT', label: '最大并发请求数 (1-20)', fallback: '3' },
  { key: 'MC_AI_TIMEOUT_SECONDS', label: '请求超时 (秒, 3-180)', fallback: '45' },
  { key: 'MC_AI_REPLY_COMMAND', label: '私信回复指令', fallback: '/m' },
  { key: 'MC_AI_SYSTEM_PROMPT', label: '系统提示词（输入 CLEAR 恢复默认）', fallback: '默认 Minecraft 助手提示词', clearable: true },
  { key: 'MC_AI_MAX_REPLY_LENGTH', label: '单条最大字数 (30-240)', fallback: '180' },
  { key: 'MC_AI_MAX_CHUNKS', label: '最大分段条数 (1-5)', fallback: '2' },
  { key: 'MC_AI_CHUNK_DELAY_MS', label: '分段发送间隔 (毫秒, 0-5000)', fallback: '800' },
  { key: 'MC_AI_WIKI_MODE', label: 'Minecraft Wiki 查询模式', fallback: 'auto', kind: 'wikiMode', display: (v) => MC_WIKI_MODE_LABELS[v || 'auto'] || v },
  { key: 'MC_AI_WIKI_BASE_URL', label: 'Minecraft Wiki 地址', fallback: DEFAULT_WIKI_BASE_URL },
  { key: 'MC_AI_WIKI_TIMEOUT_SECONDS', label: 'Wiki 查询超时 (秒, 2-15)', fallback: '5' },
  { key: 'MC_AI_ALLOWLIST', label: '玩家白名单（逗号分隔，空=全部允许）', fallback: '', clearable: true },
  { key: 'MC_AI_BLOCKLIST', label: '玩家黑名单（逗号分隔）', fallback: '', clearable: true },
  { key: 'MC_AI_WHISPER_REGEX', label: '自定义私信匹配正则（可选）', fallback: '', clearable: true }
];

function buildAiAdminPayload(baseAction, draft, secretState, extra = {}) {
  const payload = {
    action: baseAction,
    apiUrl: draft.MC_AI_API_URL || '',
    protocol: draft.MC_AI_PROTOCOL || 'auto',
    model: draft.MC_AI_MODEL || 'gpt-4o-mini',
    reasoningEffort: draft.MC_AI_REASONING_EFFORT || '',
    serviceTier: draft.MC_AI_SERVICE_TIER || '',
    timeoutSeconds: Number(draft.MC_AI_TIMEOUT_SECONDS || 45),
    ...extra
  };
  if (secretState.aiApiKey.action === 'set') {
    payload.aiApiKeyAction = 'set';
    payload.aiApiKey = secretState.aiApiKey.value;
  } else if (secretState.aiApiKey.action === 'clear') {
    payload.aiApiKeyAction = 'clear';
  }
  return payload;
}

async function pickProtocolInteractive(currentValue) {
  process.stdout.write(`\n${paint('1;36', '选择 API 协议类型')}（当前：${AI_PROTOCOL_LABELS[currentValue || 'auto'] || currentValue}）\n`);
  AI_PROTOCOLS.forEach((proto, idx) => {
    process.stdout.write(`  ${idx + 1}. ${AI_PROTOCOL_LABELS[proto]}\n`);
  });
  const ans = await promptLine('协议编号（回车保留）：');
  if (!ans) return currentValue;
  const idx = Number(ans);
  if (Number.isInteger(idx) && idx >= 1 && idx <= AI_PROTOCOLS.length) {
    return AI_PROTOCOLS[idx - 1];
  }
  if (AI_PROTOCOLS.includes(ans.toLowerCase())) return ans.toLowerCase();
  process.stdout.write('无效编号，保持原值。\n');
  return currentValue;
}

async function pickEffortInteractive(currentValue) {
  process.stdout.write(`\n${paint('1;36', '设置思考强度')}（当前：${currentValue || '自动/不传'}）\n`);
  AI_EFFORT_OPTIONS.forEach((opt, idx) => {
    process.stdout.write(`  ${idx + 1}. ${opt.label}\n`);
  });
  const ans = await promptLine('思考强度编号（回车保留）：');
  if (!ans) return currentValue;
  const idx = Number(ans);
  if (Number.isInteger(idx) && idx >= 1 && idx <= AI_EFFORT_OPTIONS.length) {
    return AI_EFFORT_OPTIONS[idx - 1].value;
  }
  const lower = ans.toLowerCase();
  if (lower === 'auto' || lower === 'clear') return '';
  if (AI_EFFORT_OPTIONS.some((o) => o.value === lower)) return lower;
  process.stdout.write('无效选项，保持原值。\n');
  return currentValue;
}

async function pickServiceTierInteractive(currentValue) {
  process.stdout.write(`\n${paint('1;36', '设置 OpenAI 速度档位 (service_tier)')}（当前：${currentValue || '自动/不传'}）\n`);
  AI_TIER_OPTIONS.forEach((opt, idx) => {
    process.stdout.write(`  ${idx + 1}. ${opt.label}\n`);
  });
  const ans = await promptLine('速度档位编号（回车保留）：');
  if (!ans) return currentValue;
  const idx = Number(ans);
  if (Number.isInteger(idx) && idx >= 1 && idx <= AI_TIER_OPTIONS.length) {
    const picked = AI_TIER_OPTIONS[idx - 1];
    if (picked.value === '__custom__') {
      const custom = await promptLine('请输入自定义 service_tier 值（如 ultra_fast、fast、scale，回车取消）：');
      return custom ? custom.trim() : currentValue;
    }
    return picked.value;
  }
  if (ans.toLowerCase() === 'auto' || ans.toLowerCase() === 'clear') return '';
  return ans.trim();
}

async function pickModelFromList(models, currentModel) {
  const list = Array.isArray(models) ? models : [];
  if (list.length === 0) {
    const manual = await promptLine(`未获取到模型列表，请手动输入模型名 [${currentModel || 'gpt-4o-mini'}]：`);
    return manual ? manual.trim() : (currentModel || 'gpt-4o-mini');
  }

  let filtered = list;
  let page = 0;
  const pageSize = 20;
  while (true) {
    const totalPages = Math.max(1, Math.ceil(filtered.length / pageSize));
    if (page >= totalPages) page = totalPages - 1;
    const start = page * pageSize;
    const slice = filtered.slice(start, start + pageSize);

    process.stdout.write(`\n${paint('1;36', '选择模型')}（共 ${filtered.length} 个，第 ${page + 1}/${totalPages} 页，当前：${currentModel || '-'}）\n`);
    slice.forEach((m, i) => {
      const mark = m === currentModel ? paint('32', ' [当前]') : '';
      process.stdout.write(`  ${String(start + i + 1).padStart(3, ' ')}. ${m}${mark}\n`);
    });
    process.stdout.write(`  ${paint('90', '[输入编号选择 | /关键词 筛选 | n 下一页 | p 上一页 | m 手动输入 | 回车保留当前]')}\n`);

    const ans = await promptLine('模型> ');
    if (ans === null || ans === '') return currentModel;
    if (ans.toLowerCase() === 'n' && page + 1 < totalPages) { page += 1; continue; }
    if (ans.toLowerCase() === 'p' && page > 0) { page -= 1; continue; }
    if (ans.toLowerCase() === 'm') {
      const manual = await promptLine(`手动输入模型名称 [${currentModel || 'gpt-4o-mini'}]：`);
      return manual ? manual.trim() : currentModel;
    }
    if (ans.startsWith('/')) {
      const kw = ans.slice(1).trim().toLowerCase();
      filtered = kw ? list.filter((m) => m.toLowerCase().includes(kw)) : list;
      page = 0;
      if (filtered.length === 0) {
        process.stdout.write('没有匹配的模型，已恢复完整列表。\n');
        filtered = list;
      }
      continue;
    }
    const num = Number(ans);
    if (Number.isInteger(num) && num >= 1 && num <= filtered.length) {
      return filtered[num - 1];
    }
    // Allow typing model name directly
    return ans.trim();
  }
}

async function runAiLiveTest(draft, secretState, allowQuickRetry = true) {
  if (!draft.MC_AI_API_URL) {
    process.stdout.write(`${paint('33', '请先配置 API 地址后再测试。')}\n`);
    return null;
  }
  while (true) {
    process.stdout.write(`\n正在测试连通性与输出速度（模型：${draft.MC_AI_MODEL || 'gpt-4o-mini'}，协议：${draft.MC_AI_PROTOCOL || 'auto'}）...\n`);
    try {
      const res = configAdminRequest(buildAiAdminPayload('ai_test', draft, secretState));
      const r = res.result;
      const protoLabel = AI_PROTOCOL_LABELS[r.protocol] || r.protocol;
      const tokLabel = r.outputTokens !== null
        ? `${r.outputTokens} tok (${r.tokensPerSec} tok/s)`
        : `约 ${Math.round(r.outputChars * 0.7)} tok (${r.tokensPerSec} tok/s 估算)`;

      process.stdout.write(`${paint('1;32', '✓ 测试通过')}\n`);
      process.stdout.write(`  命中协议：${protoLabel}${r.fallbackUsed ? paint('33', '（Responses 不可用，已自动回退 Chat）') : ''}\n`);
      process.stdout.write(`  请求地址：${r.endpoint}\n`);
      process.stdout.write(`  回答预览：${paint('36', r.reply)}\n`);
      process.stdout.write(`  首字时间 (TTFT)：${r.ttftMs} ms${r.streamed ? '' : '（非流式响应）'}\n`);
      process.stdout.write(`  整体耗时：${(r.totalMs / 1000).toFixed(2)} s\n`);
      process.stdout.write(`  输出速度：${tokLabel} | ${r.charsPerSec} 字/s（共 ${r.outputChars} 字）\n`);
      return r;
    } catch (error) {
      process.stdout.write(`${paint('31', `✗ 测试失败：${error.message}`)}\n`);
      if (allowQuickRetry && (draft.MC_AI_REASONING_EFFORT || draft.MC_AI_SERVICE_TIER)) {
        const retry = await promptLine('可能是该模型或中转站不支持当前思考强度/速度档位，是否清除这两个参数并立即重测？[Y/n]：');
        if (retry !== null && (retry === '' || retry.toLowerCase() === 'y' || retry.toLowerCase() === 'yes')) {
          draft.MC_AI_REASONING_EFFORT = '';
          draft.MC_AI_SERVICE_TIER = '';
          continue;
        }
      }
      return null;
    }
  }
}

async function runAiWizard(draft, secretState) {
  process.stdout.write(`\n${paint('1;36', '=== AI 对话一键配置向导 ===')}\n`);
  process.stdout.write(`${paint('90', '按 Ctrl+C 可随时取消向导；回车通常保留当前值。')}\n`);

  // Step 1: API Key & API URL
  const keyHint = secretState.aiApiKey.action === 'set'
    ? `已修改 (${maskSecret(secretState.aiApiKey.value)})`
    : (secretState.aiApiKey.configured ? `已配置 (${secretState.aiApiKey.masked || '***'})` : '未配置');
  const newKey = await promptSecret(`\n[1/7] 输入 API Key（当前：${keyHint}，回车保留）：`);
  if (newKey === 'CLEAR') {
    secretState.aiApiKey.action = 'clear';
    secretState.aiApiKey.value = '';
    secretState.aiApiKey.configured = false;
  } else if (newKey) {
    secretState.aiApiKey.action = 'set';
    secretState.aiApiKey.value = newKey;
    secretState.aiApiKey.configured = true;
  }

  const rawUrl = await promptLine(`[2/7] 输入 API 地址（支持纯域名、/v1、或完整后缀）[当前：${draft.MC_AI_API_URL || '-'}]：`);
  if (rawUrl) {
    draft.MC_AI_API_URL = normalizeUrlInput(rawUrl);
  }
  if (!draft.MC_AI_API_URL) {
    process.stdout.write(`${paint('33', '未填写 API 地址，已退出向导。')}\n`);
    return;
  }

  // Step 2: Analyze URL & Auto-detect protocol + fetch models
  const urlInfo = analyzeAiUrl(draft.MC_AI_API_URL);
  const kindDesc = {
    full: '完整接口端点',
    v1_base: '/v1 前缀地址',
    gemini_base: 'Gemini 接口前缀',
    root_or_prefix: '域名或基础前缀'
  }[urlInfo.kind] || urlInfo.kind;
  process.stdout.write(`\n已识别地址形式：${paint('36', kindDesc)}（${draft.MC_AI_API_URL}）\n`);
  process.stdout.write('正在使用 API Key 自动探测协议并拉取模型列表（优先 OpenAI Responses）...\n');

  let probeResult = null;
  try {
    const res = configAdminRequest(buildAiAdminPayload('ai_probe', draft, secretState, { protocol: 'auto' }));
    probeResult = res.probe;
  } catch (error) {
    process.stdout.write(`${paint('33', `自动探测异常：${error.message}`)}\n`);
  }

  let detectedModels = [];
  if (probeResult && probeResult.ok) {
    detectedModels = probeResult.models || [];
    draft.MC_AI_PROTOCOL = probeResult.protocol === 'openai_responses' && urlInfo.kind !== 'full'
      ? 'auto'
      : probeResult.protocol;
    process.stdout.write(`${paint('32', `✓ 探测成功：${AI_PROTOCOL_LABELS[probeResult.protocol] || probeResult.protocol}`)}（发现 ${detectedModels.length} 个模型）\n`);
  } else {
    process.stdout.write(`${paint('33', '未能自动拉取模型列表（部分中转站禁用 /models，不影响后续手动填模型）。')}\n`);
    if (urlInfo.detectedProtocol) {
      draft.MC_AI_PROTOCOL = urlInfo.detectedProtocol;
      process.stdout.write(`已根据 URL 后缀预设协议：${AI_PROTOCOL_LABELS[draft.MC_AI_PROTOCOL]}\n`);
    } else {
      draft.MC_AI_PROTOCOL = 'auto';
      process.stdout.write(`已设为默认策略：${AI_PROTOCOL_LABELS.auto}\n`);
    }
  }

  const changeProto = await promptLine(`当前协议：${AI_PROTOCOL_LABELS[draft.MC_AI_PROTOCOL || 'auto']}，是否手动切换协议？[y/N]：`);
  if (changeProto && ['y', 'yes'].includes(changeProto.toLowerCase())) {
    draft.MC_AI_PROTOCOL = await pickProtocolInteractive(draft.MC_AI_PROTOCOL || 'auto');
  }

  // Step 3: Pick model
  process.stdout.write(`\n[3/7] 选择模型`);
  draft.MC_AI_MODEL = await pickModelFromList(detectedModels, draft.MC_AI_MODEL || 'gpt-4o-mini');
  process.stdout.write(`已选模型：${paint('36', draft.MC_AI_MODEL)}\n`);

  // Step 4: Reasoning effort & OpenAI service tier
  process.stdout.write(`\n[4/7] 思考强度与速度设置`);
  draft.MC_AI_REASONING_EFFORT = await pickEffortInteractive(draft.MC_AI_REASONING_EFFORT || '');
  const protoForTier = draft.MC_AI_PROTOCOL || 'auto';
  if (['auto', 'openai_responses', 'openai_chat'].includes(protoForTier)) {
    draft.MC_AI_SERVICE_TIER = await pickServiceTierInteractive(draft.MC_AI_SERVICE_TIER || '');
  } else {
    draft.MC_AI_SERVICE_TIER = '';
  }

  // Step 5: Live streaming test
  process.stdout.write(`\n[5/7] 实时连通性与速度测试`);
  const testRes = await runAiLiveTest(draft, secretState, true);
  if (testRes && testRes.fallbackUsed === 'openai_chat' && draft.MC_AI_PROTOCOL === 'auto') {
    const lockChat = await promptLine('该地址仅支持 Chat Completions，是否直接固定为 OpenAI Chat 以避免每次回退？[Y/n]：');
    if (lockChat === '' || (lockChat && ['y', 'yes'].includes(lockChat.toLowerCase()))) {
      draft.MC_AI_PROTOCOL = 'openai_chat';
    }
  }

  // Step 6: Rate limits
  process.stdout.write(`\n${paint('1;36', '[6/7] 速率与防刷限制')}（回车保留括号内默认值）\n`);
  const askInt = async (label, key, fallback) => {
    const cur = draft[key] !== undefined && draft[key] !== '' ? draft[key] : fallback;
    const ans = await promptLine(`  ${label} [${cur}]：`);
    if (ans !== null && ans !== '') draft[key] = ans.trim();
  };
  await askInt('单人冷却时间（秒，0-300）', 'MC_AI_COOLDOWN_SECONDS', '5');
  await askInt('全局每分钟上限 RPM（0=不限）', 'MC_AI_MAX_RPM', '20');
  await askInt('全局每小时上限 RPH（0=不限）', 'MC_AI_MAX_RPH', '200');
  await askInt('最大并发请求数（1-20）', 'MC_AI_MAX_CONCURRENT', '3');
  await askInt('单次请求超时（秒，3-180）', 'MC_AI_TIMEOUT_SECONDS', '45');

  // Step 7: Context toggle & limit
  process.stdout.write(`\n${paint('1;36', '[7/7] 上下文记忆与开关')}\n`);
  const curCtx = (draft.MC_AI_CONTEXT_ENABLED || 'true') === 'true';
  const ctxAns = await promptLine(`  是否开启多轮上下文记忆？[${curCtx ? 'Y/n' : 'y/N'}]：`);
  if (ctxAns !== null && ctxAns !== '') {
    draft.MC_AI_CONTEXT_ENABLED = ['y', 'yes', '1', 'true', 'on'].includes(ctxAns.toLowerCase()) ? 'true' : 'false';
  } else {
    draft.MC_AI_CONTEXT_ENABLED = curCtx ? 'true' : 'false';
  }
  if (draft.MC_AI_CONTEXT_ENABLED === 'true') {
    await askInt('上下文保留轮数上限（1-50）', 'MC_AI_MAX_HISTORY', '6');
    await askInt('上下文空闲过期时间（分钟，1-1440）', 'MC_AI_HISTORY_TTL_MINUTES', '30');
  }

  const enableAns = await promptLine('  是否启用 AI 私信自动回复？[Y/n]：');
  if (enableAns === '' || (enableAns && ['y', 'yes', '1', 'true', 'on'].includes(enableAns.toLowerCase()))) {
    draft.MC_AI_ENABLED = 'true';
  }

  process.stdout.write(`${paint('32', '\n向导已完成！请核对下方配置后输入 s 保存并重启服务。')}\n`);
}

async function pickWikiModeInteractive(currentValue) {
  process.stdout.write(`\n${paint('1;36', '选择 Minecraft Wiki 查询模式')}（当前：${MC_WIKI_MODE_LABELS[currentValue || 'auto'] || currentValue}）\n`);
  MC_WIKI_MODES.forEach((mode, idx) => {
    process.stdout.write(`  ${idx + 1}. ${MC_WIKI_MODE_LABELS[mode]}\n`);
  });
  const ans = await promptLine('模式编号（回车保留）：');
  if (!ans) return currentValue;
  const idx = Number(ans);
  if (Number.isInteger(idx) && idx >= 1 && idx <= MC_WIKI_MODES.length) {
    return MC_WIKI_MODES[idx - 1];
  }
  if (MC_WIKI_MODES.includes(ans.toLowerCase())) return ans.toLowerCase();
  process.stdout.write('无效编号，保持原值。\n');
  return currentValue;
}

async function runAiToolTestInteractive(draft, secretState) {
  if (!draft.MC_AI_API_URL) {
    process.stdout.write(`${paint('33', '请先配置 API 地址后再进行工具调用自测。')}\n`);
    return null;
  }
  const sampleDefault = '下半砖铺一层地毯能避免小黑瞬移上面吗？';
  const customPrompt = await promptLine(`输入测试问题（回车使用默认 "${sampleDefault}"）：`);
  if (customPrompt === null) return null;
  const prompt = customPrompt || sampleDefault;

  process.stdout.write(`\n正在测试工具调用 (Tool Calling + zh.minecraft.wiki)，模型：${draft.MC_AI_MODEL || 'gpt-4o-mini'}，协议：${draft.MC_AI_PROTOCOL || 'auto'}...\n`);
  try {
    const res = configAdminRequest(buildAiAdminPayload('ai_tool_test', draft, secretState, {
      prompt,
      wikiBaseUrl: draft.MC_AI_WIKI_BASE_URL || DEFAULT_WIKI_BASE_URL,
      wikiTimeoutSeconds: Number(draft.MC_AI_WIKI_TIMEOUT_SECONDS || 5)
    }));
    const report = res.toolTest;
    if (!report || !Array.isArray(report.results)) {
      process.stdout.write(`${paint('33', '未返回有效自测结果。')}\n`);
      return null;
    }

    process.stdout.write(`\n${paint('1;36', '工具调用自测结果')}（测试问题：${report.prompt}）\n`);
    for (const item of report.results) {
      const protoLabel = AI_PROTOCOL_LABELS[item.protocol] || item.protocol;
      let statusBadge;
      if (item.status === 'supported') statusBadge = paint('1;32', '✓ 支持工具调用');
      else if (item.status === 'silent_ignore') statusBadge = paint('33', '⚠ 静默忽略 tools（返回 200 但未调用工具）');
      else if (item.status === 'unsupported') statusBadge = paint('31', '✗ 接口不支持 tools');
      else statusBadge = paint('31', '✗ 请求出错');

      process.stdout.write(`  • ${protoLabel}：${statusBadge}（${(item.elapsedMs / 1000).toFixed(2)} s）\n`);
      process.stdout.write(`    地址：${paint('90', item.endpoint)}\n`);
      if (Array.isArray(item.toolCalls) && item.toolCalls.length > 0) {
        const callsText = item.toolCalls
          .map((c) => `${c.name}("${c.query}") -> [${(c.titles || []).join(', ') || '无命中'}]`)
          .join('；');
        process.stdout.write(`    工具调用：${paint('36', callsText)}\n`);
      }
      if (item.reply) {
        process.stdout.write(`    回答预览：${item.reply.slice(0, 140)}${item.reply.length > 140 ? '…' : ''}\n`);
      }
      if (item.error) {
        process.stdout.write(`    错误信息：${paint('31', item.error)}\n`);
      }
    }

    if (report.recommendation) {
      process.stdout.write(`\n  ${paint('1;33', '建议：')}${report.recommendation}\n`);
    }

    if (report.recommendedProtocol === 'openai_chat' && draft.MC_AI_PROTOCOL !== 'openai_chat') {
      const lockChat = await promptLine('是否将协议固定为 OpenAI Chat Completions (/v1/chat/completions)？[Y/n]：');
      if (lockChat === '' || (lockChat && ['y', 'yes'].includes(lockChat.toLowerCase()))) {
        draft.MC_AI_PROTOCOL = 'openai_chat';
        process.stdout.write(`${paint('32', '已切换协议为 openai_chat（请按 s 保存并重启服务生效）。')}\n`);
      }
    } else if (!report.recommendedProtocol && draft.MC_AI_WIKI_MODE !== 'pre_search') {
      const switchPre = await promptLine('当前中转站未响应工具调用，是否直接切换 Wiki 模式为 pre_search（智能前置检索，重启后首句即 0 等待）？[Y/n]：');
      if (switchPre === '' || (switchPre && ['y', 'yes'].includes(switchPre.toLowerCase()))) {
        draft.MC_AI_WIKI_MODE = 'pre_search';
        process.stdout.write(`${paint('32', '已切换 Wiki 模式为 pre_search（请按 s 保存并重启服务生效）。')}\n`);
      }
    }
    return report;
  } catch (error) {
    process.stdout.write(`${paint('31', `✗ 工具调用自测失败：${error.message}`)}\n`);
    return null;
  }
}

async function testWikiLookupInteractive(draft) {

  const sampleDefault = '信标';
  const q = await promptLine(`输入要查询的 Minecraft Wiki 关键词（回车测试 "${sampleDefault}"）：`);
  const keyword = q || sampleDefault;
  const baseUrl = normalizeWikiBaseUrl(draft.MC_AI_WIKI_BASE_URL || DEFAULT_WIKI_BASE_URL);
  const timeoutMs = Math.max(2000, Math.min(15000, Number(draft.MC_AI_WIKI_TIMEOUT_SECONDS || 5) * 1000));
  process.stdout.write(`正在查询 ${baseUrl}：${keyword}...\n`);
  try {
    const started = Date.now();
    const res = await searchMinecraftWiki(keyword, { baseUrl, timeoutMs });
    const elapsed = Date.now() - started;
    if (!res.pages || res.pages.length === 0) {
      process.stdout.write(`${paint('33', `未找到与 "${res.query}" 相关的 Wiki 词条`)}（${elapsed} ms）\n`);
      return;
    }
    process.stdout.write(`${paint('1;32', `✓ 命中 ${res.pages.length} 个词条`)}（${elapsed} ms${res.cached ? '，来自缓存' : ''}）\n`);
    res.pages.forEach((p, i) => {
      const preview = String(p.extract || p.snippet || '').replace(/\s+/g, ' ').slice(0, 140);
      process.stdout.write(`  ${i + 1}. ${paint('36', p.title)}  ${paint('90', p.url)}\n`);
      if (preview) process.stdout.write(`     ${preview}${preview.length >= 140 ? '…' : ''}\n`);
    });
  } catch (error) {
    process.stdout.write(`${paint('31', `✗ Wiki 查询失败：${error.message}`)}\n`);
  }
}

async function testWhisperMatchInteractive(draft) {
  const sampleDefault = '[JamesHardener -> 我] 你好';
  const line = await promptLine(`输入一条游戏聊天记录测试私信识别（回车使用示例 "${sampleDefault}"）：`);
  const text = line || sampleDefault;
  const botName = draft.MC_USERNAME || '';
  const customRe = draft.MC_AI_WHISPER_REGEX || null;
  try {
    const parsed = parseIncomingWhisper(text, null, botName, customRe);
    if (parsed) {
      process.stdout.write(`${paint('32', '✓ 识别为私信！')} 发送者=${paint('36', parsed.sender)}，内容=${paint('36', parsed.content)}\n`);
      process.stdout.write(`  将回复指令：${draft.MC_AI_REPLY_COMMAND || '/m'} ${parsed.sender} <AI回复内容>\n`);
    } else {
      process.stdout.write(`${paint('33', '✗ 未命中私信规则')}（若为插件特殊格式，可配置项 23 自定义私信匹配正则）。\n`);
    }
  } catch (error) {
    process.stdout.write(`${paint('31', `正则匹配出错：${error.message}`)}\n`);
  }
}

async function aiMenu() {
  const current = configAdminRequest({ action: 'get' });
  const original = { ...current.values };
  const draft = { ...current.values };
  const secretState = {
    aiApiKey: {
      configured: Boolean(current.aiApiKeyConfigured),
      masked: current.aiApiKeyMasked || '',
      action: undefined,
      value: ''
    }
  };
  let cachedModels = [];

  const isFieldModified = (field) => {
    if (field.secret) return Boolean(secretState.aiApiKey.action);
    return String(draft[field.key] ?? '') !== String(original[field.key] ?? '');
  };

  while (true) {
    const dirtyCount = AI_CONFIG_FIELDS.filter(isFieldModified).length;
    const dirty = dirtyCount > 0;
    const enabled = (draft.MC_AI_ENABLED || 'false') === 'true';
    const ctxOn = (draft.MC_AI_CONTEXT_ENABLED || 'true') === 'true';

    process.stdout.write(`\n${paint('1;36', 'AI 私信对话设置')}  状态: ${enabled ? paint('32', '已开启') : paint('90', '未开启')}${dirty ? paint('33', `（有 ${dirtyCount} 项未保存修改）`) : ''}\n`);
    AI_CONFIG_FIELDS.forEach((field, idx) => {
      const modified = isFieldModified(field);
      let shown;
      if (field.secret) {
        const s = secretState.aiApiKey;
        if (s.action === 'set') shown = `已修改 (${maskSecret(s.value)}，待保存)`;
        else if (s.action === 'clear') shown = '将清除（待保存）';
        else shown = s.configured ? `已配置 (${s.masked || '***'})` : '未配置';
      } else if (field.kind === 'bool') {
        const v = (draft[field.key] || field.fallback || 'false') === 'true';
        shown = v ? '开启 (true)' : '关闭 (false)';
      } else {
        const raw = draft[field.key] ?? '';
        shown = field.display ? field.display(raw) : (raw || field.fallback || '-');
      }
      if ((field.key === 'MC_AI_MAX_HISTORY' || field.key === 'MC_AI_HISTORY_TTL_MINUTES') && !ctxOn) {
        shown = `${shown} (上下文已关)`;
      }
      const indexText = modified ? `*${idx + 1}`.padStart(3, ' ') : String(idx + 1).padStart(3, ' ');
      const line = ` ${indexText}. ${field.label}：${shown}`;
      process.stdout.write(`${modified ? paint('1;33', line) : line}\n`);
    });
    process.stdout.write(`  ${paint('90', '[w 一键配置向导 | m 拉取并选模型 | t 流式测速 | f 工具自测 | k 测试Wiki | p 测试私信 | c 清空上下文]')}\n`);
    process.stdout.write(`  ${paint('90', '[编号单项修改 | s 保存并重启 | 0 返回主菜单]')}\n`);

    let input;
    try {
      input = await promptLine('AI> ');
    } catch (error) {
      if (error.cancelled) { process.stdout.write('已退出 AI 设置。\n'); return; }
      throw error;
    }
    if (input === null || input === '0' || input.toLowerCase() === 'q') {
      if (dirty) process.stdout.write('已放弃未保存的 AI 配置修改。\n');
      return;
    }

    const lower = input.toLowerCase();
    try {
      if (lower === 'w') {
        await runAiWizard(draft, secretState);
        continue;
      }
      if (lower === 't') {
        await runAiLiveTest(draft, secretState, true);
        continue;
      }
      if (lower === 'f') {
        await runAiToolTestInteractive(draft, secretState);
        continue;
      }
      if (lower === 'm') {
        if (!draft.MC_AI_API_URL) {
          process.stdout.write(`${paint('33', '请先配置 API 地址（项 3）或运行向导 w。')}\n`);
          continue;
        }
        process.stdout.write('正在探测协议并拉取模型列表...\n');
        const res = configAdminRequest(buildAiAdminPayload('ai_probe', draft, secretState));
        cachedModels = (res.probe && res.probe.models) || [];
        if (res.probe && res.probe.ok) {
          process.stdout.write(`${paint('32', `✓ 拉取成功，共 ${cachedModels.length} 个模型`)}（${AI_PROTOCOL_LABELS[res.probe.protocol] || res.probe.protocol}）\n`);
        } else {
          process.stdout.write(`${paint('33', '未能自动拉取模型列表，将进入手动输入。')}\n`);
        }
        draft.MC_AI_MODEL = await pickModelFromList(cachedModels, draft.MC_AI_MODEL || 'gpt-4o-mini');
        continue;
      }
      if (lower === 'k') {
        await testWikiLookupInteractive(draft);
        continue;
      }
      if (lower === 'p') {
        await testWhisperMatchInteractive(draft);
        continue;
      }
      if (lower === 'c') {
        try {
          const res = await oneShotControl('clear_ai_history', '');
          process.stdout.write(`${paint('32', `已清空在线机器人的 AI 上下文缓存（共 ${res.cleared ?? 0} 位玩家）。`)}\n`);
        } catch (error) {
          process.stdout.write(`${paint('33', `清空失败（机器人可能未运行）：${error.message}`)}\n`);
        }
        continue;
      }
      if (lower === 's') {
        if (!dirty) {
          process.stdout.write('未作修改。\n');
          return;
        }
        const request = { action: 'update', values: draft };
        if (secretState.aiApiKey.action) {
          request.aiApiKeyAction = secretState.aiApiKey.action;
          if (secretState.aiApiKey.action === 'set') request.aiApiKey = secretState.aiApiKey.value;
        }
        const result = configAdminRequest(request);
        process.stdout.write('AI 配置已保存，正在重启服务...\n');
        try {
          runSystemctl('restart');
          process.stdout.write('服务已重启。\n');
        } catch (error) {
          process.stderr.write(`[mcbot] 配置已保存，但服务重启失败：${error.message}\n请执行 sudo systemctl restart ${serviceName}\n`);
        }
        return result;
      }

      const index = Number(input);
      if (!Number.isInteger(index) || index < 1 || index > AI_CONFIG_FIELDS.length) {
        process.stdout.write('无效选项。\n');
        continue;
      }
      const field = AI_CONFIG_FIELDS[index - 1];
      if (field.secret) {
        const s = secretState.aiApiKey;
        const val = await promptSecret('新 AI API Key（回车保留，输入 CLEAR 清除）：');
        if (val === 'CLEAR') {
          s.action = 'clear';
          s.value = '';
          s.configured = false;
        } else if (val) {
          s.action = 'set';
          s.value = val;
          s.configured = true;
        }
      } else if (field.kind === 'bool') {
        const cur = (draft[field.key] || field.fallback || 'false') === 'true';
        const next = await promptLine(`${field.label}（true/false，回车直接切换）[当前：${cur}]：`);
        if (next === '') draft[field.key] = cur ? 'false' : 'true';
        else if (next !== null) draft[field.key] = /^(true|1|yes|on)$/i.test(next) ? 'true' : 'false';
      } else if (field.kind === 'protocol') {
        draft[field.key] = await pickProtocolInteractive(draft[field.key] || 'auto');
      } else if (field.kind === 'effort') {
        draft[field.key] = await pickEffortInteractive(draft[field.key] || '');
      } else if (field.kind === 'tier') {
        draft[field.key] = await pickServiceTierInteractive(draft[field.key] || '');
      } else if (field.kind === 'wikiMode') {
        draft[field.key] = await pickWikiModeInteractive(draft[field.key] || 'auto');
      } else if (field.kind === 'model') {
        if (cachedModels.length > 0) {
          draft[field.key] = await pickModelFromList(cachedModels, draft[field.key] || 'gpt-4o-mini');
        } else {
          const next = await promptLine(`${field.label} [${draft[field.key] || field.fallback}]（输入 m 可联网拉取列表）：`);
          if (next && next.toLowerCase() === 'm' && draft.MC_AI_API_URL) {
            process.stdout.write('正在拉取模型列表...\n');
            const res = configAdminRequest(buildAiAdminPayload('ai_probe', draft, secretState));
            cachedModels = (res.probe && res.probe.models) || [];
            draft[field.key] = await pickModelFromList(cachedModels, draft[field.key] || 'gpt-4o-mini');
          } else if (next) {
            draft[field.key] = next.trim();
          }
        }
      } else {
        const cur = draft[field.key] || field.fallback || '';
        const hint = field.clearable ? '（输入 CLEAR 清除）' : '';
        const next = await promptLine(`${field.label}${hint} [${cur || '-'}]：`);
        if (next !== null && next !== '') {
          if (field.clearable && next === 'CLEAR') {
            draft[field.key] = '';
          } else if (field.key === 'MC_AI_API_URL') {
            draft[field.key] = normalizeUrlInput(next);
          } else if (field.key === 'MC_AI_WIKI_BASE_URL') {
            draft[field.key] = normalizeWikiBaseUrl(next);
          } else {
            draft[field.key] = field.normalize ? field.normalize(next) : next;
          }
        }
      }
    } catch (error) {
      if (error.cancelled) process.stdout.write('已取消该操作。\n');
      else process.stderr.write(`[mcbot] ${error.message}\n`);
    }
  }
}


function normalizeVersionTag(raw) {
  const text = String(raw || '').trim();
  if (!text) return '';
  return text.startsWith('v') ? text : `v${text}`;
}

function readAppVersion() {
  const appRoot = path.resolve(__dirname, '..');
  try {
    const raw = fs.readFileSync(path.join(appRoot, 'VERSION'), 'utf8').trim();
    if (raw) return normalizeVersionTag(raw);
  } catch {}
  try {
    const pkg = JSON.parse(fs.readFileSync(path.join(appRoot, 'package.json'), 'utf8'));
    if (pkg && pkg.version) return normalizeVersionTag(pkg.version);
  } catch {}
  return 'unknown';
}

function compareSemver(a, b) {
  const parse = (v) => String(v || '').replace(/^v/i, '').split('-')[0].split('.').map((n) => Number(n) || 0);
  const pa = parse(a);
  const pb = parse(b);
  const len = Math.max(pa.length, pb.length, 3);
  for (let i = 0; i < len; i += 1) {
    const diff = (pa[i] || 0) - (pb[i] || 0);
    if (diff !== 0) return diff > 0 ? 1 : -1;
  }
  return 0;
}

async function fetchLatestReleaseTag() {
  const apiUrls = [
    `https://gh-proxy.com/https://api.github.com/repos/${githubRepo}/releases/latest`,
    `https://api.github.com/repos/${githubRepo}/releases/latest`
  ];
  for (const apiUrl of apiUrls) {
    try {
      const res = await fetch(apiUrl, {
        headers: { Accept: 'application/vnd.github+json', 'User-Agent': 'minecraft-bot-cli' },
        signal: AbortSignal.timeout(10000)
      });
      if (res.ok) {
        const data = await res.json();
        if (data && typeof data.tag_name === 'string' && data.tag_name.trim()) {
          return normalizeVersionTag(data.tag_name);
        }
      }
    } catch {}
  }
  const res = await fetch(`https://github.com/${githubRepo}/releases/latest`, {
    redirect: 'follow',
    headers: { 'User-Agent': 'minecraft-bot-cli' },
    signal: AbortSignal.timeout(10000)
  });
  const match = String(res.url || '').match(/\/releases\/tag\/([^/?#]+)/);
  if (match && match[1]) return normalizeVersionTag(match[1]);
  throw new Error('无法从 GitHub 获取最新 Release 版本');
}

const appVersion = readAppVersion();

function printCompactHeader() {
  const svc = readServiceState();
  const status = readStatus();
  const addr = status.serverAddress || (status.host ? `${status.host}:${status.port || 25565}` : '-');
  const latency = status.latencyMs == null ? '-' : `${status.latencyMs}ms`;
  const players = status.onlinePlayers == null ? '-' : `${status.onlinePlayers}人`;
  const svcBadge = svc.active === 'active' ? paint('32', svc.active) : paint('31', svc.active);

  process.stdout.write(`\n${paint('1;36', 'Mineflayer 机器人')} ${paint('33', appVersion)}  状态: ${statusLabel(status.status)}  服务: ${svcBadge} (${svc.enabled})\n`);
  process.stdout.write(`用户: ${valueOrDash(status.botUsername)} | 地址: ${addr} | 延迟: ${latency} | 在线: ${players}\n`);
  if (status.kickedReason) process.stdout.write(`${paint('31', `踢出: ${status.kickedReason}`)}\n`);
  else if (status.lastError) process.stdout.write(`${paint('31', `错误: ${status.lastError}`)}\n`);
  return svc;
}

async function updateMenu() {
  process.stdout.write(`当前版本：${paint('33', appVersion)}\n`);
  process.stdout.write('正在检查 GitHub 最新版本...\n');
  let latestTag = null;
  try {
    latestTag = await fetchLatestReleaseTag();
  } catch (error) {
    process.stdout.write(`${paint('33', `检查最新版本失败：${error.message}`)}\n`);
  }

  let promptText = '是否立即拉取最新版本并更新（保留已有配置）？[y/N]：';
  let defaultYes = false;
  if (latestTag) {
    const cmp = appVersion === 'unknown' ? -1 : compareSemver(appVersion, latestTag);
    if (cmp >= 0) {
      process.stdout.write(`${paint('32', `当前已是最新版本（${latestTag}）。`)}\n`);
      promptText = `是否仍要强制重新安装 ${latestTag}？[y/N]：`;
      defaultYes = false;
    } else {
      process.stdout.write(`发现新版本：${paint('32', latestTag)}（当前 ${appVersion}）\n`);
      promptText = `是否立即更新到 ${latestTag} 并重启服务（保留已有配置）？[Y/n]：`;
      defaultYes = true;
    }
  }

  let answer;
  try {
    answer = await promptLine(promptText);
  } catch (error) {
    if (error.cancelled) { process.stdout.write('已取消更新。\n'); return; }
    throw error;
  }
  if (answer === null) { process.stdout.write('已取消更新。\n'); return; }
  const normalized = answer.toLowerCase();
  const confirmed = defaultYes ? (normalized === '' || normalized === 'y' || normalized === 'yes') : (normalized === 'y' || normalized === 'yes');
  if (!confirmed) {
    process.stdout.write('已取消更新。\n');
    return;
  }
  if (!fs.existsSync(updateHelper)) {
    throw new Error(`找不到更新脚本：${updateHelper}；请使用 install.sh 手动重新安装一次`);
  }
  const isRoot = process.getuid && process.getuid() === 0;
  const command = isRoot ? updateHelper : 'sudo';
  const args = isRoot ? (latestTag ? [latestTag] : []) : (latestTag ? [updateHelper, latestTag] : [updateHelper]);
  const result = spawnSync(command, args, { stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error('更新失败');
  process.stdout.write(`${paint('32', '更新完成！请重新运行 mcbot 使用新版本。')}\n`);
  process.exit(0);
}

async function uninstallMenu() {
  let confirm;
  try {
    confirm = await promptLine('卸载将停止服务并删除程序、配置、状态和认证缓存。输入 UNINSTALL 确认：');
  } catch (error) {
    if (error.cancelled) { process.stdout.write('已取消卸载。\n'); return; }
    throw error;
  }
  if (confirm !== 'UNINSTALL') { process.stdout.write('已取消卸载。\n'); return; }
  const script = '/usr/local/sbin/mcbot-uninstall';
  const command = process.getuid && process.getuid() === 0 ? script : 'sudo';
  const args = command === script ? [] : [script];
  const result = spawnSync(command, args, { stdio: 'inherit' });
  if (result.status !== 0) throw new Error('卸载失败');
  process.exit(0);
}

async function mainMenu() {
  while (true) {
    const svc = printCompactHeader();
    const isRunning = svc.active === 'active';
    const toggleLabel = isRunning ? '停止服务' : '启动服务';
    process.stdout.write(
      `  1. 进入对话    2. 详细状态    3. 编辑配置\n` +
      `  4. 查看日志    5. ${toggleLabel}    6. 重启服务\n` +
      `  7. 检查更新    8. 卸载        9. AI 设置\n` +
      `  0. 退出        ${paint('90', '(回车刷新)')}\n`
    );
    let choice;
    try {
      choice = await promptLine('请选择> ');
    } catch (error) {
      if (error.cancelled) return;
      throw error;
    }
    if (choice === null || choice === '0' || choice.toLowerCase() === 'q') return;
    if (choice === '') continue;
    try {
      if (choice === '1') await chatConsole();
      else if (choice === '2') printOnce();
      else if (choice === '3') await editConfigMenu();
      else if (choice === '4') followLogsBlocking();
      else if (choice === '5') {
        const action = isRunning ? 'stop' : 'start';
        runSystemctl(action);
        process.stdout.write(isRunning ? '服务已停止。\n' : '服务已启动。\n');
      } else if (choice === '6') {
        runSystemctl('restart');
        process.stdout.write('服务已重启。\n');
      } else if (choice === '7') await updateMenu();
      else if (choice === '8') await uninstallMenu();
      else if (choice === '9' || choice.toLowerCase() === 'ai') await aiMenu();
      else process.stdout.write('无效选项。\n');
    } catch (error) {
      if (!error.cancelled) process.stderr.write(`[mcbot] ${error.message}\n`);
    }
  }
}


function serviceCommand(action) {
  runSystemctl(action);
}

function followLogs() {
  const child = spawn('journalctl', ['-u', serviceName, '-f', '--no-pager'], { stdio: 'inherit' });
  child.on('error', (error) => {
    process.stderr.write(`无法执行 journalctl：${error.message}\n`);
    process.exitCode = 1;
  });
  child.on('exit', (code, signal) => {
    if (signal) process.exitCode = 1;
    else if (code) process.exitCode = code;
  });
}

function followLogsBlocking() {
  const ignoreSigint = () => {};
  process.on('SIGINT', ignoreSigint);
  try {
    const result = spawnSync('journalctl', ['-u', serviceName, '-f', '--no-pager'], { stdio: 'inherit' });
    if (result.error) throw result.error;
  } finally {
    process.off('SIGINT', ignoreSigint);
  }
}

async function main() {
  const args = process.argv.slice(2);
  const command = args[0] || 'menu';
  const text = args.slice(1).join(' ');

  switch (command) {
    case 'menu':
      if (!process.stdin.isTTY || !process.stdout.isTTY) {
        printOnce();
        return;
      }
      await mainMenu();
      return;
    case 'watch':
      watch();
      return;
    case 'once':
    case 'status':
      printOnce();
      return;
    case 'say':
    case 'chat-once':
      await sendChatOnce(text);
      return;
    case 'command':
    case 'cmd':
      await sendCommandOnce(text);
      return;
    case 'chat':
    case 'console':
      await chatConsole();
      return;
    case 'start':
    case 'stop':
    case 'restart':
      serviceCommand(command);
      return;
    case 'logs':
      followLogs();
      return;
    case 'ai':
      if (!process.stdin.isTTY || !process.stdout.isTTY) {
        throw new Error('mcbot ai 需要交互式 TTY');
      }
      await aiMenu();
      return;
    case 'update':
      await updateMenu();
      return;
    case 'version':
    case '--version':
    case '-v':
      process.stdout.write(`${appVersion}\n`);
      return;
    case 'help':
    case '--help':
    case '-h':
      process.stdout.write('用法：mcbot [once|say TEXT|command CMD|chat|ai|start|stop|restart|logs|update|version|help]\n');
      process.stdout.write('无参数运行会进入数字菜单；菜单 1 支持聊天与 /指令，菜单 9（或 mcbot ai）进入独立 AI 设置。\n');
      return;
    default:
      process.stderr.write(`未知命令：${command}\n`);
      process.exitCode = 2;
  }
}

main().catch(printControlError);
