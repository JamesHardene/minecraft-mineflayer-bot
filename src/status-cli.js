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
      writeAsyncOutput(`[Minecraft] ${message.text}`, '33');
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
  { key: 'MC_DEBUG_PACKETS', label: '日志输出数据包内容 (true/false)', fallback: 'false' },
  { key: 'MC_AI_ENABLED', label: 'AI 私信自动回复 (true/false)', fallback: 'false' },
  { key: 'MC_AI_API_URL', label: 'AI API 地址 (OpenAI 兼容)', fallback: '' },
  { key: 'MC_AI_API_KEY', label: 'AI API Key', secret: 'aiApiKey' },
  { key: 'MC_AI_MODEL', label: 'AI 模型名称', fallback: 'gpt-4o-mini' },
  { key: 'MC_AI_REPLY_COMMAND', label: 'AI 私信回复指令', fallback: '/m' },
  { key: 'MC_AI_SYSTEM_PROMPT', label: 'AI 系统提示词', fallback: '默认 Minecraft 助手提示词' },
  { key: 'MC_AI_COOLDOWN_SECONDS', label: 'AI 单人冷却 (秒)', fallback: '5' },
  { key: 'MC_AI_TIMEOUT_SECONDS', label: 'AI 请求超时 (秒)', fallback: '20' },
  { key: 'MC_AI_MAX_HISTORY', label: 'AI 上下文轮数 (0-20)', fallback: '6' },
  { key: 'MC_AI_MAX_REPLY_LENGTH', label: 'AI 单条最大字数 (30-240)', fallback: '180' },
  { key: 'MC_AI_WHISPER_REGEX', label: 'AI 自定义私信匹配正则 (可选)', fallback: '' }
];

async function editConfigMenu() {
  const current = configAdminRequest({ action: 'get' });
  const original = { ...current.values };
  const draft = { ...current.values };
  const secretState = {
    password: { configured: Boolean(current.passwordConfigured), action: undefined, value: '' },
    aiApiKey: { configured: Boolean(current.aiApiKeyConfigured), action: undefined, value: '' }
  };
  const allFields = [...BASIC_CONFIG_FIELDS, ...ADVANCED_CONFIG_FIELDS];
  const isFieldModified = (field) => {
    if (field.secret) {
      const sKey = field.secret === 'aiApiKey' ? 'aiApiKey' : 'password';
      return Boolean(secretState[sKey].action);
    }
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
        const sKey = field.secret === 'aiApiKey' ? 'aiApiKey' : 'password';
        const s = secretState[sKey];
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
    const advHint = showAdvanced ? 'a 收起高级/AI项' : 'a 展开高级/AI项';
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
      if (secretState.aiApiKey.action) {
        request.aiApiKeyAction = secretState.aiApiKey.action;
        if (secretState.aiApiKey.action === 'set') request.aiApiKey = secretState.aiApiKey.value;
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
        const sKey = field.secret === 'aiApiKey' ? 'aiApiKey' : 'password';
        const s = secretState[sKey];
        const promptText = sKey === 'aiApiKey'
          ? '新 AI API Key（回车保留，输入 CLEAR 清除）：'
          : '新插件密码（回车保留，输入 CLEAR 清除）：';
        const val = await promptSecret(promptText);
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
      `  7. 检查更新    8. 卸载        0. 退出        ${paint('90', '(回车刷新)')}\n`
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
      process.stdout.write('用法：mcbot [once|say TEXT|command CMD|chat|start|stop|restart|logs|update|version|help]\n');
      process.stdout.write('无参数运行会进入数字菜单；菜单 1 同时支持普通聊天和 /Minecraft 指令。\n');
      return;
    default:
      process.stderr.write(`未知命令：${command}\n`);
      process.exitCode = 2;
  }
}

main().catch(printControlError);
