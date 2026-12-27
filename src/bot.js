'use strict';

const fs = require('fs');
const net = require('net');
const path = require('path');
const mineflayer = require('mineflayer');
const {
  AI_PROTOCOLS,
  AI_REASONING_EFFORTS,
  normalizeUrlInput,
  sendAiRequest,
  parseIncomingWhisper
} = require('./ai-client');
const {
  MC_WIKI_MODES,
  MC_WIKI_TOOL_DEF,
  DEFAULT_WIKI_BASE_URL,
  normalizeWikiBaseUrl,
  extractFocusKeywords,
  extractWikiQuery,
  searchMinecraftWiki
} = require('./mc-wiki');

const dataDir = process.env.MCBOT_DATA_DIR || '/var/lib/minecraft-bot';
const latestSupportedVersion = mineflayer.latestSupportedVersion || '26.1';
const oldestSupportedVersion = mineflayer.oldestSupportedVersion || '1.8.8';
const statusFile = process.env.MCBOT_STATUS_FILE || path.join(dataDir, 'status.json');
const controlSocket = process.env.MCBOT_CONTROL_SOCKET || '/run/minecraft-bot/control.sock';
const controlLineLimit = 8192;

function required(name) {
  const value = process.env[name];
  if (!value || !value.trim()) {
    throw new Error(`${name} is required`);
  }
  return value.trim();
}

function integerEnv(name, fallback, minimum, maximum) {
  const raw = process.env[name];
  if (raw === undefined || raw === '') return fallback;
  const value = Number(raw);
  if (!Number.isInteger(value) || value < minimum || value > maximum) {
    throw new Error(`${name} must be an integer between ${minimum} and ${maximum}`);
  }
  return value;
}

function secondsEnv(name, fallback, minimum, maximum) {
  const raw = process.env[name];
  const value = Number(raw === undefined || raw === '' ? fallback : raw);
  if (!Number.isFinite(value) || value < minimum || value > maximum) {
    throw new Error(`${name} must be between ${minimum} and ${maximum} seconds`);
  }
  return value * 1000;
}

function passwordArgument() {
  const args = process.argv.slice(2);
  const prefix = '--password=';
  const inline = args.find((arg) => arg.startsWith(prefix));
  if (inline !== undefined) return inline.slice(prefix.length);
  const index = args.indexOf('--password');
  if (index === -1) return undefined;
  if (index + 1 >= args.length) throw new Error('--password requires a value');
  return args[index + 1];
}

function validateLoginPassword(value) {
  if (value === undefined || value === '') return null;
  if (typeof value !== 'string') throw new Error('MC_LOGIN_PASSWORD must be a string');
  if (value.length > 256) throw new Error('MC_LOGIN_PASSWORD must be at most 256 characters');
  if (/[\r\n\u0000]/.test(value)) {
    throw new Error('MC_LOGIN_PASSWORD cannot contain newlines or NUL characters');
  }
  if (value.trim().length === 0) throw new Error('MC_LOGIN_PASSWORD cannot be blank');
  return value;
}

function validateLoginCommand(value) {
  const command = String(value || '/l').trim();
  if (!command.startsWith('/') || command.length > 64 || /[\r\n\u0000\s]/.test(command)) {
    throw new Error('MC_LOGIN_COMMAND must be a short slash command such as /l');
  }
  return command;
}

function validateSlashCommand(name, value, fallback) {
  const command = String(value || fallback).trim();
  if (!command.startsWith('/') || command.length > 64 || /[\r\n\u0000\s]/.test(command)) {
    throw new Error(`${name} must be a short slash command such as ${fallback}`);
  }
  return command;
}

function validateOptionalUrl(name, value) {
  const trimmed = String(value || '').trim();
  if (!trimmed) return '';
  const normalized = normalizeUrlInput(trimmed);
  if (/[\r\n\u0000\s]/.test(normalized) || !/^https?:\/\//i.test(normalized)) {
    throw new Error(`${name} must be a valid http:// or https:// URL`);
  }
  return normalized;
}

function parsePlayerSetEnv(name) {
  const raw = String(process.env[name] || '').trim();
  if (!raw) return new Set();
  return new Set(
    raw.split(/[,，\s]+/)
      .map((item) => item.trim().toLowerCase())
      .filter(Boolean)
  );
}

function validateOptionalSingleLine(name, value, fallback = '', maxLength = 2000) {
  const raw = value === undefined || value === null || value === '' ? fallback : String(value);
  if (/[\r\n\u0000]/.test(raw)) {
    throw new Error(`${name} cannot contain newlines or NUL characters`);
  }
  if (raw.length > maxLength) {
    throw new Error(`${name} must be at most ${maxLength} characters`);
  }
  return raw.trim();
}

function validateOptionalRegex(name, value) {
  const trimmed = String(value || '').trim();
  if (!trimmed) return null;
  try {
    return new RegExp(trimmed, 'i');
  } catch (error) {
    throw new Error(`${name} is not a valid regular expression: ${error.message}`);
  }
}

function booleanEnv(name, fallback) {
  const raw = process.env[name];
  if (raw === undefined || raw === '') return fallback;
  if (/^(1|true|yes|on)$/i.test(raw)) return true;
  if (/^(0|false|no|off)$/i.test(raw)) return false;
  throw new Error(`${name} must be true or false`);
}

function finiteNumber(value) {
  const number = Number(value);
  return Number.isFinite(number) ? number : null;
}

let sensitivePassword = null;
let sensitiveLoginCommand = '/l';
let sensitiveAiApiKey = null;

function escapeRegExp(value) {
  return String(value).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function redactSensitive(value) {
  let text = String(value || '');
  if (sensitivePassword) {
    const cmdPattern = new RegExp(`(${escapeRegExp(sensitiveLoginCommand)}\\s+)${escapeRegExp(sensitivePassword)}(?=\\s|$)`, 'g');
    text = text.replace(cmdPattern, '$1[REDACTED]');
    if (sensitivePassword.length >= 4) {
      text = text.split(sensitivePassword).join('[REDACTED]');
    } else if (text.trim() === sensitivePassword) {
      text = '[REDACTED]';
    }
  }
  if (sensitiveAiApiKey) {
    if (sensitiveAiApiKey.length >= 4) {
      text = text.split(sensitiveAiApiKey).join('[REDACTED]');
    } else if (text.trim() === sensitiveAiApiKey) {
      text = '[REDACTED]';
    }
  }
  return text;
}

function redactValue(value) {
  if (typeof value === 'string') return redactSensitive(value);
  if (Array.isArray(value)) return value.map(redactValue);
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, redactValue(item)]));
  }
  return value;
}

function extractChatText(node, depth = 0) {
  if (node === undefined || node === null || depth > 20) return '';
  if (typeof node === 'string' || typeof node === 'number' || typeof node === 'boolean') {
    return String(node);
  }
  if (Array.isArray(node)) {
    return node.map((item) => extractChatText(item, depth + 1)).join('');
  }
  if (typeof node !== 'object') return '';

  // Unwrap prismarine-nbt tagged nodes ({ type: 'string'|'compound'|'list', value: ... })
  if (typeof node.type === 'string' && Object.prototype.hasOwnProperty.call(node, 'value')) {
    if (node.type === 'string') return String(node.value || '');
    if (node.type === 'compound') return extractChatText(node.value, depth + 1);
    if (node.type === 'list') {
      const listValue = node.value && Object.prototype.hasOwnProperty.call(node.value, 'value')
        ? node.value.value
        : node.value;
      return extractChatText(listValue, depth + 1);
    }
    return '';
  }

  let text = '';
  if (Object.prototype.hasOwnProperty.call(node, 'text')) {
    text += extractChatText(node.text, depth + 1);
  } else if (Object.prototype.hasOwnProperty.call(node, '')) {
    text += extractChatText(node[''], depth + 1);
  } else if (Object.prototype.hasOwnProperty.call(node, 'fallback')) {
    text += extractChatText(node.fallback, depth + 1);
  } else if (Object.prototype.hasOwnProperty.call(node, 'translate')) {
    const key = extractChatText(node.translate, depth + 1);
    const args = Object.prototype.hasOwnProperty.call(node, 'with')
      ? extractChatText(node.with, depth + 1)
      : '';
    text += args ? `${key} (${args})` : key;
  }
  if (Object.prototype.hasOwnProperty.call(node, 'extra')) {
    text += extractChatText(node.extra, depth + 1);
  }
  return text;
}

function isUnsupportedVersionError(message) {
  const text = String(message || '');
  return /unsupported protocol version/i.test(text)
    || /server version .* is not supported/i.test(text)
    || /version .* is not supported/i.test(text)
    || /reading 'minecraftVersion'/i.test(text);
}

function formatBotError(error) {
  const raw = redactSensitive(error && error.message ? error.message : String(error || 'unknown error'));
  if (!isUnsupportedVersionError(raw)) return raw;
  const supportedRange = `${oldestSupportedVersion} ~ ${latestSupportedVersion}`;
  if (config.version === false) {
    return `不支持该服务器协议版本（Mineflayer 当前支持 ${supportedRange}）。请在 mcbot 菜单 3 中将 MC_VERSION 设为 ${latestSupportedVersion}（若为更高版本服务器，需服务端安装 ViaBackwards 等兼容插件）；原始错误：${raw}`;
  }
  return `不支持配置的协议版本 ${config.version}（Mineflayer 当前支持 ${supportedRange}）。请在 mcbot 菜单 3 中将 MC_VERSION 改为 ${latestSupportedVersion} 或其他受支持版本；原始错误：${raw}`;
}

function cleanReason(reason) {
  if (reason === undefined || reason === null) return null;
  let value;
  if (typeof reason === 'string') {
    value = reason;
    if (value.trim().startsWith('{')) {
      try {
        const extracted = extractChatText(JSON.parse(value)).replace(/\s*\n+\s*/g, ' | ').trim();
        if (extracted) value = extracted;
      } catch {
        // Keep original string if it is not valid JSON.
      }
    }
  } else {
    const extracted = extractChatText(reason).replace(/\s*\n+\s*/g, ' | ').trim();
    if (extracted) {
      value = extracted;
    } else {
      try {
        value = JSON.stringify(reason);
      } catch {
        value = String(reason);
      }
    }
  }
  return redactSensitive(value);
}


const cliPassword = passwordArgument();
const configuredPassword = process.env.MC_LOGIN_PASSWORD !== undefined
  ? process.env.MC_LOGIN_PASSWORD
  : cliPassword;
const configuredVersion = (process.env.MC_VERSION || '').trim();

const config = {
  host: required('MC_HOST'),
  port: integerEnv('MC_PORT', 25565, 1, 65535),
  username: required('MC_USERNAME'),
  auth: (process.env.MC_AUTH || 'offline').trim().toLowerCase(),
  version: configuredVersion.toLowerCase() === 'auto' ? false : (configuredVersion || '26.1'),
  serverName: (process.env.MC_SERVER_NAME || process.env.MC_HOST || '').trim(),
  reconnectInitialMs: secondsEnv('MC_RECONNECT_INITIAL_SECONDS', 5, 1, 3600),
  reconnectMaxMs: secondsEnv('MC_RECONNECT_MAX_SECONDS', 300, 5, 86400),
  reconnectJitterMs: secondsEnv('MC_RECONNECT_JITTER_SECONDS', 3, 0, 300),
  statusIntervalMs: secondsEnv('MC_STATUS_INTERVAL_SECONDS', 3, 1, 60),
  antiAfk: booleanEnv('MC_ANTIAFK', true),
  antiAfkIntervalMs: secondsEnv('MC_ANTIAFK_INTERVAL_SECONDS', 45, 10, 3600),
  physicsEnabled: booleanEnv('MC_PHYSICS_ENABLED', false),
  autoReconnect: booleanEnv('MC_AUTO_RECONNECT', true),
  stopOnKick: booleanEnv('MC_STOP_ON_KICK', true),
  debugPackets: booleanEnv('MC_DEBUG_PACKETS', false),
  profilesFolder: process.env.MC_PROFILES_FOLDER || path.join(dataDir, 'auth'),
  controlMaxText: integerEnv('MCBOT_CONTROL_MAX_TEXT', 256, 32, 4096),
  loginPassword: validateLoginPassword(configuredPassword),
  loginDelayMs: secondsEnv('MC_LOGIN_DELAY_SECONDS', 3, 0, 60),
  loginCommand: validateLoginCommand(process.env.MC_LOGIN_COMMAND || '/l'),
  aiEnabled: booleanEnv('MC_AI_ENABLED', false),
  aiProtocol: (() => {
    const p = String(process.env.MC_AI_PROTOCOL || 'auto').trim().toLowerCase() || 'auto';
    if (!AI_PROTOCOLS.includes(p)) throw new Error(`MC_AI_PROTOCOL must be one of: ${AI_PROTOCOLS.join(', ')}`);
    return p;
  })(),
  aiApiUrl: validateOptionalUrl('MC_AI_API_URL', process.env.MC_AI_API_URL || ''),
  aiApiKey: validateOptionalSingleLine('MC_AI_API_KEY', process.env.MC_AI_API_KEY || '', '', 512),
  aiModel: validateOptionalSingleLine('MC_AI_MODEL', process.env.MC_AI_MODEL || '', 'gpt-4o-mini', 128),
  aiReasoningEffort: (() => {
    const raw = String(process.env.MC_AI_REASONING_EFFORT || '').trim().toLowerCase();
    const v = raw === 'auto' ? '' : raw;
    if (!AI_REASONING_EFFORTS.includes(v)) throw new Error('MC_AI_REASONING_EFFORT is invalid');
    return v;
  })(),
  aiServiceTier: (() => {
    const raw = validateOptionalSingleLine('MC_AI_SERVICE_TIER', process.env.MC_AI_SERVICE_TIER || '', '', 32);
    return raw.toLowerCase() === 'auto' ? '' : raw;
  })(),
  aiSystemPrompt: validateOptionalSingleLine(
    'MC_AI_SYSTEM_PROMPT',
    process.env.MC_AI_SYSTEM_PROMPT || '',
    '你是 Minecraft 服务器里的友好玩家助手，请用简短自然的中文回复私信。回答 MC 问题时先直接给出明确结论（能/不能/分条件），再用 1-2 句说清核心机制和 Java/基岩版差异（如有），一次说透。已提供 Wiki 参考资料时直接以资料为准作答；被追问是否确定时直接说明依据或明确指出资料未覆盖之处，禁止和稀泥或说「我也不太确定」。严禁在结尾反问「要不要我帮你再查/确认/展开」等诱导追问的话。禁止使用 Markdown，尽量控制在 120 字以内。',
    2000
  ),
  aiReplyCommand: validateSlashCommand('MC_AI_REPLY_COMMAND', process.env.MC_AI_REPLY_COMMAND || '/m', '/m'),
  aiTimeoutMs: secondsEnv('MC_AI_TIMEOUT_SECONDS', 45, 3, 180),
  aiCooldownMs: secondsEnv('MC_AI_COOLDOWN_SECONDS', 5, 0, 300),
  aiMaxRpm: integerEnv('MC_AI_MAX_RPM', 20, 0, 600),
  aiMaxRph: integerEnv('MC_AI_MAX_RPH', 200, 0, 10000),
  aiMaxConcurrent: integerEnv('MC_AI_MAX_CONCURRENT', 3, 1, 20),
  aiContextEnabled: booleanEnv('MC_AI_CONTEXT_ENABLED', true),
  aiMaxHistory: integerEnv('MC_AI_MAX_HISTORY', 6, 0, 50),
  aiHistoryTtlMs: integerEnv('MC_AI_HISTORY_TTL_MINUTES', 30, 1, 1440) * 60 * 1000,
  aiMaxReplyLength: integerEnv('MC_AI_MAX_REPLY_LENGTH', 180, 30, 240),
  aiMaxChunks: integerEnv('MC_AI_MAX_CHUNKS', 2, 1, 5),
  aiChunkDelayMs: integerEnv('MC_AI_CHUNK_DELAY_MS', 800, 0, 5000),
  aiAllowlist: parsePlayerSetEnv('MC_AI_ALLOWLIST'),
  aiBlocklist: parsePlayerSetEnv('MC_AI_BLOCKLIST'),
  aiWhisperRegex: validateOptionalRegex('MC_AI_WHISPER_REGEX', process.env.MC_AI_WHISPER_REGEX || ''),
  aiWikiMode: (() => {
    const m = String(process.env.MC_AI_WIKI_MODE || 'auto').trim().toLowerCase() || 'auto';
    if (!MC_WIKI_MODES.includes(m)) throw new Error(`MC_AI_WIKI_MODE must be one of: ${MC_WIKI_MODES.join(', ')}`);
    return m;
  })(),
  aiWikiBaseUrl: normalizeWikiBaseUrl(validateOptionalUrl('MC_AI_WIKI_BASE_URL', process.env.MC_AI_WIKI_BASE_URL || DEFAULT_WIKI_BASE_URL)),
  aiWikiTimeoutMs: secondsEnv('MC_AI_WIKI_TIMEOUT_SECONDS', 5, 2, 15)
};

if (!['offline', 'microsoft'].includes(config.auth)) {
  throw new Error('MC_AUTH must be offline or microsoft');
}

sensitivePassword = config.loginPassword;
sensitiveLoginCommand = config.loginCommand;
sensitiveAiApiKey = config.aiApiKey || null;

const state = {
  schemaVersion: 2,
  processPid: process.pid,
  status: 'starting',
  botUsername: config.username,
  botUuid: null,
  serverName: config.serverName,
  host: config.host,
  port: config.port,
  serverAddress: `${config.host}:${config.port}`,
  auth: config.auth,
  startedAt: new Date().toISOString(),
  connectedAt: null,
  disconnectedAt: null,
  lastUpdateAt: null,
  nextReconnectAt: null,
  reconnectAttempt: 0,
  latencyMs: null,
  onlinePlayers: null,
  visiblePlayers: [],
  world: null,
  position: null,
  lastError: null,
  kickedReason: null
};

let bot = null;
let reconnectTimer = null;
let loginTimer = null;
const loginHandledBots = new WeakSet();
let statusTimer = null;
let antiAfkTimer = null;

function clearAntiAfkTimer() {
  if (antiAfkTimer) {
    clearTimeout(antiAfkTimer);
    antiAfkTimer = null;
  }
}

function scheduleAntiAfk(currentBot, delayMs = config.antiAfkIntervalMs) {
  clearAntiAfkTimer();
  if (!config.antiAfk || !config.physicsEnabled || stopping || bot !== currentBot) return;
  const jitter = Math.floor(Math.random() * 5000);
  antiAfkTimer = setTimeout(() => {
    antiAfkTimer = null;
    if (stopping || bot !== currentBot || state.status !== 'online') return;
    antiAfkTick();
    scheduleAntiAfk(currentBot, config.antiAfkIntervalMs);
  }, Math.max(1000, delayMs + jitter));
}
let controlServer = null;
const controlClients = new Set();
let stopping = false;
let haltedOnKick = false;
let statusWriteWarningShown = false;

function log(level, message, details = {}) {
  const entry = {
    time: new Date().toISOString(),
    level,
    message,
    ...details
  };
  process.stdout.write(`${JSON.stringify(redactValue(entry))}\n`);
}

function writeStatus() {
  state.lastUpdateAt = new Date().toISOString();
  const directory = path.dirname(statusFile);
  const temporaryFile = `${statusFile}.${process.pid}.tmp`;

  try {
    fs.mkdirSync(directory, { recursive: true });
    fs.writeFileSync(temporaryFile, `${JSON.stringify(redactValue(state), null, 2)}\n`, {
      encoding: 'utf8',
      mode: 0o644
    });
    fs.chmodSync(temporaryFile, 0o644);
    fs.renameSync(temporaryFile, statusFile);
    statusWriteWarningShown = false;
  } catch (error) {
    try {
      if (fs.existsSync(temporaryFile)) fs.unlinkSync(temporaryFile);
    } catch {
      // Keep the original write error as the useful diagnostic.
    }
    if (!statusWriteWarningShown) {
      log('warn', 'could not write status file', { error: error.message, statusFile });
      statusWriteWarningShown = true;
    }
  }
}

function readPlayers() {
  if (!bot || !bot.players) return [];
  return Object.values(bot.players)
    .map((player) => player && player.username)
    .filter(Boolean)
    .sort((left, right) => left.localeCompare(right));
}

function readLatency() {
  const candidates = [
    bot && bot.player && bot.player.ping,
    bot && bot.players && bot.players[bot.username] && bot.players[bot.username].ping,
    bot && bot.ping,
    bot && bot._client && bot._client.latency
  ];
  for (const candidate of candidates) {
    const value = finiteNumber(candidate);
    if (value !== null && value >= 0) return Math.round(value);
  }
  return null;
}

function updateTelemetry() {
  if (!bot) {
    writeStatus();
    return;
  }

  const players = readPlayers();
  const position = bot.entity && bot.entity.position;
  const dimension = bot.game && (bot.game.dimension || bot.game.level_name);

  state.botUsername = bot.username || config.username;
  state.botUuid = (bot.player && bot.player.uuid)
    || (bot.entity && bot.entity.uuid)
    || (bot.players && bot.players[state.botUsername] && bot.players[state.botUsername].uuid)
    || state.botUuid;
  state.latencyMs = readLatency();
  state.onlinePlayers = players.length;
  state.visiblePlayers = players.slice(0, 100);
  state.world = dimension || state.world || null;
  state.position = position
    ? {
        x: Number(position.x.toFixed(2)),
        y: Number(position.y.toFixed(2)),
        z: Number(position.z.toFixed(2))
      }
    : state.position;

  writeStatus();
}

function reconnectDelayMs(attempt) {
  const exponent = Math.min(Math.max(attempt - 1, 0), 10);
  const base = Math.min(config.reconnectMaxMs, config.reconnectInitialMs * (2 ** exponent));
  const jitter = config.reconnectJitterMs > 0
    ? Math.floor(Math.random() * (config.reconnectJitterMs + 1))
    : 0;
  return Math.min(config.reconnectMaxMs, base + jitter);
}

function scheduleReconnect() {
  if (stopping || reconnectTimer || haltedOnKick || !config.autoReconnect) return;

  const delay = reconnectDelayMs(Math.max(state.reconnectAttempt, 1));
  state.status = 'reconnecting';
  state.nextReconnectAt = new Date(Date.now() + delay).toISOString();
  writeStatus();
  log('info', 'scheduled reconnect', {
    delaySeconds: Math.ceil(delay / 1000),
    attempt: state.reconnectAttempt
  });

  reconnectTimer = setTimeout(() => {
    reconnectTimer = null;
    connect();
  }, delay);
}

function controlId(request) {
  return typeof request.id === 'string' || typeof request.id === 'number' ? request.id : null;
}

function sendControl(client, payload) {
  if (!client.socket.destroyed) {
    client.socket.write(`${JSON.stringify(redactValue(payload))}\n`);
  }
}

function controlResponse(client, request, payload) {
  sendControl(client, {
    id: controlId(request),
    ...payload
  });
}

function validateControlText(value) {
  if (typeof value !== 'string' || value.length === 0) {
    throw new Error('text is required');
  }
  if (value.length > config.controlMaxText) {
    throw new Error(`text is too long; maximum is ${config.controlMaxText} characters`);
  }
  if (/[\r\n\u0000]/.test(value)) {
    throw new Error('text cannot contain newlines or NUL characters');
  }
  if (value.trim().length === 0) {
    throw new Error('text cannot be blank');
  }
  return value;
}

function requireOnline() {
  if (!bot || state.status !== 'online') {
    throw new Error(`bot is not online (status: ${state.status})`);
  }
}

function sendMinecraftText(text) {
  requireOnline();
  bot.chat(text);
}

function normalizeCommand(value) {
  const command = validateControlText(value).trim();
  const normalized = command.startsWith('/') ? command : `/${command}`;
  if (normalized === '/') throw new Error('Minecraft command cannot be empty');
  return normalized;
}

function statusSnapshot() {
  return redactValue(JSON.parse(JSON.stringify(state)));
}

function broadcastControlEvent(payload) {
  for (const client of controlClients) {
    if (client.subscribed) sendControl(client, payload);
  }
}

function clearLoginTimer() {
  if (loginTimer) {
    clearTimeout(loginTimer);
    loginTimer = null;
  }
}

function scheduleServerLogin(currentBot) {
  if (!config.loginPassword || loginHandledBots.has(currentBot)) return;
  clearLoginTimer();
  loginHandledBots.add(currentBot);

  loginTimer = setTimeout(() => {
    loginTimer = null;
    if (stopping || bot !== currentBot || state.status !== 'online') return;
    try {
      currentBot.chat(`${config.loginCommand} ${config.loginPassword}`);
      log('info', 'server login command sent', { command: config.loginCommand });
    } catch (error) {
      log('warn', 'server login command failed', { command: config.loginCommand, error: error.message });
    }
  }, config.loginDelayMs);
}

const aiPlayerHistories = new Map();
const aiLastReplyAt = new Map();
const aiInFlightPlayers = new Set();
const aiGlobalRequestTimes = [];
const aiToolCapabilityCache = new Map();
const AI_TOOL_CAPABILITY_TTL_MS = 30 * 60 * 1000;
let aiActiveRequests = 0;

function getAiToolCacheKey() {
  return `${config.aiApiUrl}|${config.aiProtocol}|${config.aiModel}`;
}

function getCachedAiToolCapability(now = Date.now()) {
  const key = getAiToolCacheKey();
  const entry = aiToolCapabilityCache.get(key);
  if (!entry) return null;
  if (now - entry.updatedAt > AI_TOOL_CAPABILITY_TTL_MS) {
    aiToolCapabilityCache.delete(key);
    return null;
  }
  return entry;
}

function setCachedAiToolCapability(mode, reason) {
  aiToolCapabilityCache.set(getAiToolCacheKey(), {
    mode,
    reason,
    updatedAt: Date.now()
  });
}

function splitReplyChunks(text, maxChunkLength, maxChunks = 2) {
  const chars = Array.from(String(text || '').trim());
  if (chars.length === 0) return [];
  const limit = Math.max(16, maxChunkLength);
  const chunks = [];
  let offset = 0;
  while (offset < chars.length && chunks.length < maxChunks) {
    const remaining = chars.length - offset;
    if (chunks.length === maxChunks - 1 && remaining > limit) {
      chunks.push(`${chars.slice(offset, offset + Math.max(1, limit - 1)).join('').trim()}…`);
      break;
    }
    chunks.push(chars.slice(offset, offset + limit).join('').trim());
    offset += limit;
  }
  return chunks.filter(Boolean);
}

function pruneAiHistories(now) {
  for (const [key, entry] of aiPlayerHistories.entries()) {
    if (now - entry.updatedAt > config.aiHistoryTtlMs) {
      aiPlayerHistories.delete(key);
    }
  }
}

function checkGlobalAiRateLimit(now) {
  const hourCutoff = now - 3600 * 1000;
  while (aiGlobalRequestTimes.length > 0 && aiGlobalRequestTimes[0] < hourCutoff) {
    aiGlobalRequestTimes.shift();
  }
  if (config.aiMaxRph > 0 && aiGlobalRequestTimes.length >= config.aiMaxRph) {
    return 'rph_limit';
  }
  if (config.aiMaxRpm > 0) {
    const minuteCutoff = now - 60 * 1000;
    let lastMinCount = 0;
    for (let i = aiGlobalRequestTimes.length - 1; i >= 0; i -= 1) {
      if (aiGlobalRequestTimes[i] >= minuteCutoff) lastMinCount += 1;
      else break;
    }
    if (lastMinCount >= config.aiMaxRpm) return 'rpm_limit';
  }
  return null;
}

function computeWikiThinkingDelayMs(lookupCount) {
  const count = Number.isFinite(Number(lookupCount)) ? Math.max(1, Math.floor(Number(lookupCount))) : 1;
  return Math.max(1600, count * 800);
}

function createWikiThinkingNotifier(currentBot, sender) {
  const ctrl = {
    count: 0,
    firstLookupAt: 0,
    timer: null,
    sent: false,
    sentAt: 0,
    cancelled: false,
    notifyLookup() {
      ctrl.count += 1;
      if (ctrl.cancelled || ctrl.sent) return;
      const now = Date.now();
      if (!ctrl.firstLookupAt) ctrl.firstLookupAt = now;
      const targetDelayMs = computeWikiThinkingDelayMs(ctrl.count);
      const remainingMs = Math.max(0, ctrl.firstLookupAt + targetDelayMs - now);
      if (ctrl.timer) clearTimeout(ctrl.timer);
      ctrl.timer = setTimeout(() => {
        ctrl.timer = null;
        if (ctrl.cancelled || ctrl.sent) return;
        if (stopping || bot !== currentBot || state.status !== 'online') return;
        ctrl.sent = true;
        ctrl.sentAt = Date.now();
        try {
          currentBot.chat(`${config.aiReplyCommand} ${sender} 我想想`);
          log('info', 'ai wiki thinking notice sent', {
            sender,
            wikiLookups: ctrl.count,
            delayMs: targetDelayMs
          });
        } catch (err) {
          log('warn', 'ai wiki thinking notice failed', {
            sender,
            error: err && err.message ? err.message : String(err)
          });
        }
      }, remainingMs);
    },
    cancel() {
      ctrl.cancelled = true;
      if (ctrl.timer) {
        clearTimeout(ctrl.timer);
        ctrl.timer = null;
      }
    }
  };
  return ctrl;
}

async function requestAiReply(sender, content, hooks = {}) {
  if (!config.aiApiUrl) throw new Error('MC_AI_API_URL is not configured');

  const now = Date.now();
  pruneAiHistories(now);
  const playerKey = sender.toLowerCase();
  const record = aiPlayerHistories.get(playerKey);
  const useContext = config.aiContextEnabled && config.aiMaxHistory > 0;
  const history = useContext && record
    ? record.messages.slice(-(config.aiMaxHistory * 2))
    : [];
  const priorWiki = useContext && record && record.lastWiki && record.lastWiki.contextText
    && (now - (record.lastWiki.updatedAt || 0) <= config.aiHistoryTtlMs)
    ? record.lastWiki
    : null;

  const messages = [
    ...history,
    { role: 'user', content: `[${sender}] ${content}` }
  ];

  const wikiTitles = [];
  let wikiMethod = 'none';
  let latestWikiSnapshot = null;
  const notifyWikiLookup = (q) => {
    if (hooks && typeof hooks.onWikiLookupStart === 'function') {
      hooks.onWikiLookupStart(q);
    }
  };

  const appendPriorWikiPrompt = (basePrompt) => {
    if (!priorWiki) return basePrompt;
    return `${basePrompt}\n\n以下是上一轮已从中文 Minecraft Wiki（${config.aiWikiBaseUrl}）检索到的参考资料（仅在玩家追问上一轮话题如「确定吗/为什么/版本差异」时直接以此为依据给出明确答复；若玩家已切换话题则忽略，且禁止反问要不要再查）：\n${priorWiki.contextText}`;
  };

  const runPreSearchFallback = async (modeForPreSearch) => {
    let promptWithWiki = config.aiSystemPrompt;
    const wikiIntent = extractWikiQuery(content, modeForPreSearch);
    if (wikiIntent) {
      const searchInput = wikiIntent.rawQuery || wikiIntent.query || content;
      try {
        const wikiRes = await searchMinecraftWiki(searchInput, {
          baseUrl: config.aiWikiBaseUrl,
          timeoutMs: config.aiWikiTimeoutMs,
          onLookup: (term) => notifyWikiLookup(term)
        });
        if (wikiRes && wikiRes.contextText) {
          wikiMethod = 'pre_search';
          for (const p of wikiRes.pages) {
            if (p.title && !wikiTitles.includes(p.title)) wikiTitles.push(p.title);
          }
          latestWikiSnapshot = {
            query: wikiRes.query,
            titles: [...wikiTitles],
            contextText: wikiRes.contextText.slice(0, 1500),
            updatedAt: Date.now()
          };
          promptWithWiki = `${config.aiSystemPrompt}\n\n以下是从中文 Minecraft Wiki（${config.aiWikiBaseUrl}）检索到的参考资料，请直接以这些资料为准先给明确结论再简述关键机制；若资料未提及某细节请直接说明，禁止含糊推诿或反问要不要帮你再查，不使用 Markdown：\n${wikiRes.contextText}`;
          log('info', 'ai wiki context attached', {
            sender,
            query: wikiRes.query,
            terms: wikiRes.terms || [],
            reason: wikiIntent.reason,
            titles: wikiTitles,
            cached: wikiRes.cached
          });
        }
      } catch (error) {
        log('warn', 'ai wiki lookup failed', {
          sender,
          query: wikiIntent.query,
          error: error && error.message ? error.message : String(error)
        });
      }
    } else if (priorWiki) {
      wikiMethod = 'history_context';
      for (const t of priorWiki.titles || []) {
        if (t && !wikiTitles.includes(t)) wikiTitles.push(t);
      }
      promptWithWiki = appendPriorWikiPrompt(config.aiSystemPrompt);
      log('info', 'ai wiki context reused from history', {
        sender,
        titles: wikiTitles
      });
    }
    return sendAiRequest({
      apiUrl: config.aiApiUrl,
      apiKey: config.aiApiKey,
      protocol: config.aiProtocol,
      model: config.aiModel,
      systemPrompt: promptWithWiki,
      messages,
      reasoningEffort: config.aiReasoningEffort,
      serviceTier: config.aiServiceTier,
      maxTokens: 260,
      timeoutMs: config.aiTimeoutMs,
      stream: false
    });
  };

  let res;
  if (config.aiWikiMode === 'auto') {
    const autoWikiIntent = extractWikiQuery(content, 'auto');
    const cachedToolCap = getCachedAiToolCapability(now);
    if (cachedToolCap && cachedToolCap.mode === 'pre_search') {
      if (autoWikiIntent) {
        log('info', 'ai tool calling skipped by circuit breaker, using pre-search wiki directly', {
          sender,
          reason: cachedToolCap.reason,
          query: autoWikiIntent.query
        });
      }
      res = await runPreSearchFallback('auto');
    } else {
      const effectiveToolProtocol = cachedToolCap && cachedToolCap.mode === 'chat_tools'
        ? 'openai_chat'
        : config.aiProtocol;
      const focusKeywords = extractFocusKeywords(content);
      const toolSystemPrompt = appendPriorWikiPrompt(`${config.aiSystemPrompt}\n\n你可以使用 search_minecraft_wiki 工具查询中文 Minecraft Wiki（${config.aiWikiBaseUrl}）。遇到任何 Minecraft 机制、方块、物品、生物、合成、防怪或版本问题（包括俗称如小黑=末影人、半砖=台阶、小白=骷髅，以及结合上文的追问）时，必须先调用 search_minecraft_wiki 核实后直接给出明确结论，禁止含糊推诿或在结尾反问要不要帮你再查，不使用 Markdown。普通闲聊无需调用。`);
      try {
        res = await sendAiRequest({
          apiUrl: config.aiApiUrl,
          apiKey: config.aiApiKey,
          protocol: effectiveToolProtocol,
          model: config.aiModel,
          systemPrompt: toolSystemPrompt,
          messages,
          tools: [MC_WIKI_TOOL_DEF],
          firstRoundToolChoice: autoWikiIntent ? MC_WIKI_TOOL_DEF.name : 'auto',
          downgradeOnSilentToolIgnore: effectiveToolProtocol !== 'openai_chat',
          maxToolRounds: 2,
          onToolCall: async (toolName, args) => {
            if (toolName !== 'search_minecraft_wiki') return '未知工具';
            const q = String((args && args.query) || '').trim();
            if (!q) return '查询关键词为空';
            try {
              const wikiRes = await searchMinecraftWiki(q, {
                baseUrl: config.aiWikiBaseUrl,
                timeoutMs: config.aiWikiTimeoutMs,
                focusKeywords,
                onLookup: (term) => notifyWikiLookup(term)
              });
              wikiMethod = 'tool_calling';
              if (wikiRes && Array.isArray(wikiRes.pages)) {
                for (const p of wikiRes.pages) {
                  if (p.title && !wikiTitles.includes(p.title)) wikiTitles.push(p.title);
                }
              }
              if (wikiRes && wikiRes.contextText) {
                const prevText = latestWikiSnapshot ? latestWikiSnapshot.contextText : '';
                const merged = prevText ? `${prevText}\n\n${wikiRes.contextText}` : wikiRes.contextText;
                latestWikiSnapshot = {
                  query: q,
                  titles: [...wikiTitles],
                  contextText: merged.slice(0, 1500),
                  updatedAt: Date.now()
                };
              }
              log('info', 'ai wiki tool called', {
                sender,
                query: q,
                terms: (wikiRes && wikiRes.terms) || [],
                titles: wikiRes && wikiRes.pages ? wikiRes.pages.map((p) => p.title) : [],
                cached: Boolean(wikiRes && wikiRes.cached)
              });
              return (wikiRes && wikiRes.contextText) || `未在中文 Minecraft Wiki 找到与 "${q}" 直接相关的词条。`;
            } catch (err) {
              log('warn', 'ai wiki tool lookup failed', {
                sender,
                query: q,
                error: err && err.message ? err.message : String(err)
              });
              return `Wiki 查询失败：${err && err.message ? err.message : String(err)}`;
            }
          },
          reasoningEffort: config.aiReasoningEffort,
          serviceTier: config.aiServiceTier,
          maxTokens: 260,
          timeoutMs: config.aiTimeoutMs,
          stream: false
        });
        if (res.toolDowngradedFrom === 'openai_responses' && res.protocol === 'openai_chat') {
          setCachedAiToolCapability('chat_tools', 'responses_ignored_tools_chat_ok');
          log('info', 'ai tool calling auto-downgraded from openai_responses to openai_chat', {
            sender,
            model: config.aiModel
          });
        }
        if (autoWikiIntent && (!Array.isArray(res.toolCalls) || res.toolCalls.length === 0)) {
          const cbReason = res.toolDowngradeAttempted
            ? `responses_and_chat_${res.toolDowngradeResult || 'ignored'}`
            : 'ignored_tools';
          setCachedAiToolCapability('pre_search', cbReason);
          log('warn', 'ai tool calling returned 0 wiki calls for MC query, caching circuit breaker and falling back to pre-search wiki', {
            sender,
            protocol: res.protocol || effectiveToolProtocol,
            downgradeAttempted: Boolean(res.toolDowngradeAttempted),
            downgradeResult: res.toolDowngradeResult || null,
            query: autoWikiIntent.query
          });
          res = await runPreSearchFallback('auto');
        }
      } catch (error) {
        if (error && error.toolsUnsupported) {
          setCachedAiToolCapability('pre_search', 'tools_unsupported');
          log('warn', 'ai tool calling unsupported, caching circuit breaker and falling back to pre-search wiki', {
            sender,
            protocol: error.protocol || effectiveToolProtocol,
            error: error.message
          });
          res = await runPreSearchFallback('auto');
        } else {
          throw error;
        }
      }
    }
  } else {
    res = await runPreSearchFallback(config.aiWikiMode);
  }

  const reply = res.reply;
  if (!reply) throw new Error('AI API returned empty content');

  if (useContext) {
    const nextHistory = [
      ...history,
      { role: 'user', content: `[${sender}] ${content}` },
      { role: 'assistant', content: reply }
    ].slice(-(config.aiMaxHistory * 2));
    aiPlayerHistories.set(playerKey, {
      updatedAt: Date.now(),
      messages: nextHistory,
      lastWiki: latestWikiSnapshot || priorWiki || null
    });
  }

  return { reply, protocol: res.protocol, fallbackUsed: res.fallbackUsed, wikiTitles, wikiMethod };
}



function handleAiWhisper(currentBot, plainText, jsonMessage) {
  if (!config.aiEnabled || !config.aiApiUrl || stopping || bot !== currentBot || state.status !== 'online') {
    return;
  }
  const whisper = parseIncomingWhisper(
    plainText,
    jsonMessage,
    currentBot.username || config.username,
    config.aiWhisperRegex,
    extractChatText
  );
  if (!whisper) return;

  const playerKey = whisper.sender.toLowerCase();
  if (config.aiBlocklist.size > 0 && config.aiBlocklist.has(playerKey)) {
    log('info', 'ai whisper ignored by blocklist', { sender: whisper.sender });
    return;
  }
  if (config.aiAllowlist.size > 0 && !config.aiAllowlist.has(playerKey)) {
    log('info', 'ai whisper ignored by allowlist', { sender: whisper.sender });
    return;
  }

  const now = Date.now();
  const lastAt = aiLastReplyAt.get(playerKey) || 0;
  if (aiInFlightPlayers.has(playerKey)) return;
  if (config.aiCooldownMs > 0 && now - lastAt < config.aiCooldownMs) return;
  if (aiActiveRequests >= config.aiMaxConcurrent) {
    log('warn', 'ai whisper skipped due to concurrency limit', { sender: whisper.sender, limit: config.aiMaxConcurrent });
    return;
  }
  const rateLimitReason = checkGlobalAiRateLimit(now);
  if (rateLimitReason) {
    log('warn', 'ai whisper skipped due to global rate limit', { sender: whisper.sender, reason: rateLimitReason });
    return;
  }

  aiInFlightPlayers.add(playerKey);
  aiLastReplyAt.set(playerKey, now);
  aiGlobalRequestTimes.push(now);
  aiActiveRequests += 1;
  log('info', 'ai whisper detected', { sender: whisper.sender, content: whisper.content.slice(0, 120) });

  const wikiNotifier = createWikiThinkingNotifier(currentBot, whisper.sender);

  requestAiReply(whisper.sender, whisper.content, {
    onWikiLookupStart: () => wikiNotifier.notifyLookup()
  })
    .then(async ({ reply, protocol, fallbackUsed, wikiTitles, wikiMethod }) => {
      wikiNotifier.cancel();
      if (stopping || bot !== currentBot || state.status !== 'online') return;
      if (wikiNotifier.sent && config.aiChunkDelayMs > 0) {
        const sinceNotice = Date.now() - wikiNotifier.sentAt;
        if (sinceNotice < config.aiChunkDelayMs) {
          await new Promise((resolve) => setTimeout(resolve, config.aiChunkDelayMs - sinceNotice));
        }
        if (stopping || bot !== currentBot || state.status !== 'online') return;
      }
      const prefix = `${config.aiReplyCommand} ${whisper.sender} `;
      const maxChunk = Math.max(16, Math.min(config.aiMaxReplyLength, 250 - prefix.length));
      const chunks = splitReplyChunks(reply, maxChunk, config.aiMaxChunks);
      for (let i = 0; i < chunks.length; i += 1) {
        if (stopping || bot !== currentBot || state.status !== 'online') return;
        if (i > 0 && config.aiChunkDelayMs > 0) {
          await new Promise((resolve) => setTimeout(resolve, config.aiChunkDelayMs));
        }
        if (stopping || bot !== currentBot || state.status !== 'online') return;
        currentBot.chat(`${prefix}${chunks[i]}`);
      }
      log('info', 'ai whisper reply sent', {
        sender: whisper.sender,
        command: config.aiReplyCommand,
        protocol,
        fallbackUsed,
        wikiMethod,
        wikiTitles,
        wikiLookups: wikiNotifier.count,
        wikiThinkingSent: wikiNotifier.sent,
        chunks: chunks.length,
        reply: reply.slice(0, 160)
      });
    })
    .catch((error) => {
      wikiNotifier.cancel();
      const errMsg = error && error.message ? error.message : String(error);
      const isTimeout = Boolean(
        (error && (error.name === 'TimeoutError' || error.name === 'AbortError' || error.code === 'ABORT_ERR'))
        || /timeout|timed out|aborted due to timeout/i.test(errMsg)
      );
      log('warn', 'ai whisper reply failed', {
        sender: whisper.sender,
        isTimeout,
        error: errMsg
      });
      if (isTimeout && !stopping && bot === currentBot && state.status === 'online') {
        try {
          currentBot.chat(`${config.aiReplyCommand} ${whisper.sender} 抱歉，刚才查询思考超时了，可以稍后再问我一次。`);
        } catch {}
      }
    })
    .finally(() => {
      wikiNotifier.cancel();
      aiInFlightPlayers.delete(playerKey);
      aiActiveRequests = Math.max(0, aiActiveRequests - 1);
    });
}

function handleControlRequest(client, request) {
  if (!request || typeof request !== 'object' || Array.isArray(request)) {
    sendControl(client, { id: null, ok: false, error: 'request must be a JSON object' });
    return;
  }

  const operation = request.op || request.action;
  try {
    if (operation === 'say' || operation === 'chat') {
      const text = validateControlText(request.text);
      if (text.trimStart().startsWith('/')) {
        throw new Error('chat text starting with / is a Minecraft command; use command instead');
      }
      sendMinecraftText(text);
      controlResponse(client, request, { ok: true, op: 'say', text });
      return;
    }

    if (operation === 'command') {
      const command = normalizeCommand(request.text !== undefined ? request.text : request.command);
      sendMinecraftText(command);
      controlResponse(client, request, { ok: true, op: 'command', command });
      return;
    }

    if (operation === 'status') {
      controlResponse(client, request, { ok: true, op: 'status', status: statusSnapshot() });
      return;
    }

    if (operation === 'subscribe') {
      client.subscribed = true;
      controlResponse(client, request, { ok: true, op: 'subscribe', status: statusSnapshot() });
      return;
    }

    if (operation === 'clear_ai_history') {
      const cleared = aiPlayerHistories.size;
      aiPlayerHistories.clear();
      aiToolCapabilityCache.clear();
      log('info', 'ai conversation histories cleared', { cleared });
      controlResponse(client, request, { ok: true, op: 'clear_ai_history', cleared });
      return;
    }

    controlResponse(client, request, { ok: false, error: `unknown operation: ${operation || '(missing)'}` });
  } catch (error) {
    controlResponse(client, request, { ok: false, error: error.message });
  }
}

function handleControlConnection(socket) {
  const client = { socket, subscribed: false, buffer: '' };
  controlClients.add(client);
  socket.setEncoding('utf8');

  socket.on('data', (chunk) => {
    client.buffer += chunk;
    if (client.buffer.length > controlLineLimit) {
      sendControl(client, { id: null, ok: false, error: 'control request is too large' });
      socket.destroy();
      return;
    }

    let newlineIndex;
    while ((newlineIndex = client.buffer.indexOf('\n')) !== -1) {
      const line = client.buffer.slice(0, newlineIndex).replace(/\r$/, '');
      client.buffer = client.buffer.slice(newlineIndex + 1);
      if (!line) continue;
      try {
        handleControlRequest(client, JSON.parse(line));
      } catch (error) {
        sendControl(client, { id: null, ok: false, error: `invalid JSON request: ${error.message}` });
      }
    }
  });

  socket.on('close', () => controlClients.delete(client));
  socket.on('error', (error) => log('debug', 'control socket client error', { error: error.message }));
}

function removeControlSocket() {
  try {
    const info = fs.lstatSync(controlSocket);
    if (!info.isSocket()) {
      throw new Error(`control socket path exists and is not a socket: ${controlSocket}`);
    }
    fs.unlinkSync(controlSocket);
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
  }
}

function startControlServer() {
  try {
    removeControlSocket();
    controlServer = net.createServer(handleControlConnection);
    controlServer.on('error', (error) => {
      state.lastError = redactSensitive(`control socket error: ${error.message}`);
      writeStatus();
      log('error', 'control socket server error', { error: error.message, controlSocket });
      stopping = true;
      process.exitCode = 1;
      stopControlServer();
      process.exit(1);
    });
    controlServer.listen(controlSocket, () => {
      try {
        fs.chmodSync(controlSocket, 0o660);
        log('info', 'control socket listening', { controlSocket });
      } catch (error) {
        log('error', 'could not set control socket permissions', { error: error.message, controlSocket });
      }
    });
  } catch (error) {
    state.lastError = redactSensitive(`control socket could not start: ${error.message}`);
    writeStatus();
    log('error', 'control socket could not start', { error: error.message, controlSocket });
    process.exitCode = 1;
    process.exit(1);
  }
}

function stopControlServer() {
  for (const client of controlClients) client.socket.destroy();
  controlClients.clear();
  if (controlServer) {
    controlServer.close();
    controlServer = null;
  }
  try {
    const info = fs.lstatSync(controlSocket);
    if (info.isSocket()) fs.unlinkSync(controlSocket);
  } catch (error) {
    if (error.code !== 'ENOENT') log('warn', 'could not remove control socket', { error: error.message });
  }
}

function summarizePacketParams(params, depth = 0) {
  if (params === undefined || params === null) return params;
  if (Buffer.isBuffer(params) || params instanceof Uint8Array) {
    return `<Buffer ${params.length} bytes>`;
  }
  if (typeof params === 'bigint') return params.toString();
  if (typeof params === 'string') return redactSensitive(params.slice(0, 200));
  if (typeof params === 'number' || typeof params === 'boolean') return params;
  if (depth >= 3) return Array.isArray(params) ? `[Array(${params.length})]` : '[Object]';
  if (Array.isArray(params)) {
    return params.slice(0, 12).map((item) => summarizePacketParams(item, depth + 1));
  }
  if (typeof params === 'object') {
    const out = {};
    for (const [key, value] of Object.entries(params).slice(0, 20)) {
      out[key] = summarizePacketParams(value, depth + 1);
    }
    return out;
  }
  return String(params);
}

const MOVEMENT_PACKETS = new Set(['position', 'look', 'position_look', 'flying']);
const DEBUG_INBOUND_PACKETS = new Set([
  'login',
  'respawn',
  'position',
  'player_rotation',
  'held_item_slot',
  'chunk_batch_start',
  'chunk_batch_finished',
  'ping',
  'keep_alive',
  'start_configuration',
  'finish_configuration',
  'game_state_change',
  'update_health',
  'abilities',
  'kick_disconnect',
  'disconnect'
]);

const VANILLA_BRAND_PAYLOAD = Buffer.concat([Buffer.from([7]), Buffer.from('vanilla', 'utf8')]);

function attachClientPacketHooks(currentBot) {
  const recentPackets = [];
  if (!currentBot || !currentBot._client || typeof currentBot._client.write !== 'function') {
    return recentPackets;
  }
  const client = currentBot._client;
  const originalWrite = client.write.bind(client);
  let awaitingTeleportPositionLook = false;
  let movementSentInTick = false;
  let teleportAnsweredInTick = false;
  let microtaskScheduled = false;
  let brandSentInConfig = false;
  let settingsSentInConfig = false;
  let skippedInitialPlaySettings = false;
  let serverHeldSlot = 0;
  let playerLoadedSentInWorld = false;
  let replyQueueWrapped = false;

  const wrapReplyQueue = () => {
    if (replyQueueWrapped || typeof currentBot._replyOnNextTick !== 'function') return;
    replyQueueWrapped = true;
    const originalReplyOnNextTick = currentBot._replyOnNextTick;
    currentBot._replyOnNextTick = (reply) => {
      // Keep queued teleport replies in arrival order across immediate login->respawn
      // transitions so transaction-ordering anticheats (e.g. Matrix) see every teleport_confirm.
      if (reply && reply.teleport) {
        reply.teleport = false;
      }
      return originalReplyOnNextTick(reply);
    };
  };
  wrapReplyQueue();
  currentBot.on('inject_allowed', wrapReplyQueue);

  const recordPacket = (dir, name, params, extra = null) => {
    if (!config.debugPackets) return;
    if (name === 'tick_end' && !(extra && extra.dropped)) return;
    const entry = {
      time: new Date().toISOString(),
      dir,
      state: client.state || null,
      name,
      params: summarizePacketParams(params)
    };
    if (extra) Object.assign(entry, extra);
    recentPackets.push(entry);
    if (recentPackets.length > 60) recentPackets.shift();
    log('info', extra && extra.dropped ? 'packet dropped' : 'packet', entry);
  };

  const resetTickFlags = () => {
    awaitingTeleportPositionLook = false;
    movementSentInTick = false;
    teleportAnsweredInTick = false;
  };

  client.on('state', (nextState) => {
    if (nextState !== 'play') resetTickFlags();
    if (nextState === 'configuration') {
      brandSentInConfig = false;
      settingsSentInConfig = false;
      skippedInitialPlaySettings = false;
    }
  });

  const addEarlyListener = typeof client.prependListener === 'function'
    ? client.prependListener.bind(client)
    : client.on.bind(client);

  addEarlyListener('login', () => {
    wrapReplyQueue();
    serverHeldSlot = 0;
    playerLoadedSentInWorld = false;
  });

  addEarlyListener('respawn', () => {
    playerLoadedSentInWorld = false;
  });

  addEarlyListener('held_item_slot', (packet) => {
    if (packet && Number.isInteger(packet.slot) && packet.slot >= 0 && packet.slot < 9) {
      serverHeldSlot = packet.slot;
    }
  });

  if (config.debugPackets) {
    client.on('packet', (data, meta) => {
      const name = meta && meta.name;
      if (name && DEBUG_INBOUND_PACKETS.has(name)) {
        recordPacket('S->C', name, data);
      }
    });
  }

  client.write = (name, params) => {
    const isPlay = client.state === 'play';
    const isConfig = client.state === 'configuration';
    const sendsTickEnd = Boolean(
      typeof currentBot.supportFeature === 'function'
      && currentBot.supportFeature('sendsClientTickEndPacket')
    );

    if (isConfig) {
      resetTickFlags();
      if (name === 'settings') {
        if (!brandSentInConfig) {
          brandSentInConfig = true;
          const brandParams = { channel: 'minecraft:brand', data: VANILLA_BRAND_PAYLOAD };
          recordPacket('C->S', 'custom_payload', brandParams);
          originalWrite('custom_payload', brandParams);
        }
        settingsSentInConfig = true;
      } else if (name === 'custom_payload' && params && params.channel === 'minecraft:brand') {
        brandSentInConfig = true;
      }
    } else if (isPlay) {
      if (name === 'custom_payload' && params && params.channel === 'minecraft:brand' && brandSentInConfig) {
        recordPacket('C->S', name, params, { dropped: 'brand_already_sent_in_configuration' });
        return;
      }
      if (name === 'settings' && settingsSentInConfig && !skippedInitialPlaySettings) {
        skippedInitialPlaySettings = true;
        recordPacket('C->S', name, params, { dropped: 'settings_already_sent_in_configuration' });
        return;
      }
      if (name === 'held_item_slot' && params && params.slotId === serverHeldSlot) {
        recordPacket('C->S', name, params, { dropped: 'duplicate_held_item_slot' });
        return;
      }
      if (name === 'held_item_slot' && params && Number.isInteger(params.slotId)) {
        serverHeldSlot = params.slotId;
      }
      if (name === 'player_loaded') {
        if (playerLoadedSentInWorld) {
          recordPacket('C->S', name, params, { dropped: 'duplicate_player_loaded' });
          return;
        }
        playerLoadedSentInWorld = true;
      }
      if (!config.physicsEnabled) {
        if (name === 'tick_end') {
          return;
        }
        if (name === 'teleport_confirm') {
          awaitingTeleportPositionLook = true;
        } else if (MOVEMENT_PACKETS.has(name)) {
          if (name === 'position_look' && awaitingTeleportPositionLook) {
            awaitingTeleportPositionLook = false;
          } else {
            recordPacket('C->S', name, params, { dropped: 'idle_movement_suppressed' });
            return;
          }
        }
      } else if (name === 'teleport_confirm') {
        awaitingTeleportPositionLook = true;
      } else if (name === 'tick_end') {
        resetTickFlags();
      } else if (MOVEMENT_PACKETS.has(name)) {
        if (name === 'position_look' && awaitingTeleportPositionLook) {
          awaitingTeleportPositionLook = false;
          movementSentInTick = true;
          teleportAnsweredInTick = true;
          if (!sendsTickEnd && !microtaskScheduled) {
            microtaskScheduled = true;
            queueMicrotask(() => {
              microtaskScheduled = false;
              teleportAnsweredInTick = false;
              movementSentInTick = false;
            });
          }
        } else if ((sendsTickEnd && movementSentInTick) || (!sendsTickEnd && teleportAnsweredInTick)) {
          recordPacket('C->S', name, params, { dropped: 'duplicate_movement_in_tick' });
          return;
        } else if (sendsTickEnd) {
          movementSentInTick = true;
        }
      }
    } else {
      resetTickFlags();
    }

    recordPacket('C->S', name, params);
    return originalWrite(name, params);
  };
  return recentPackets;
}

function attachBotEvents(currentBot) {
  const recentPackets = attachClientPacketHooks(currentBot);
  let kickedThisSession = false;
  currentBot.on('login', () => {
    if (bot !== currentBot) return;
    state.botUsername = currentBot.username || config.username;
    state.botUuid = (currentBot.player && currentBot.player.uuid) || state.botUuid;
    state.status = 'logged_in';
    state.lastError = null;
    writeStatus();
    log('info', 'minecraft login completed', {
      username: state.botUsername,
      uuid: state.botUuid
    });
  });

  currentBot.on('spawn', () => {
    if (bot !== currentBot) return;
    state.status = 'online';
    if (!state.connectedAt) state.connectedAt = new Date().toISOString();
    state.disconnectedAt = null;
    state.nextReconnectAt = null;
    state.reconnectAttempt = 0;
    state.lastError = null;
    state.kickedReason = null;
    updateTelemetry();
    scheduleServerLogin(currentBot);
    const firstAfkDelay = config.loginPassword
      ? Math.max(config.antiAfkIntervalMs, config.loginDelayMs + 5000)
      : config.antiAfkIntervalMs;
    scheduleAntiAfk(currentBot, firstAfkDelay);
    broadcastControlEvent({ event: 'status', status: statusSnapshot() });
    log('info', 'minecraft spawn completed');
  });

  currentBot.on('messagestr', (message, position, jsonMessage, sender, verified) => {
    if (bot !== currentBot) return;
    const text = redactSensitive(String(message || '').replace(/[\r\n]+/g, ' ')).slice(0, config.controlMaxText);
    if (!text) return;
    const event = {
      event: 'message',
      time: new Date().toISOString(),
      text,
      position: typeof position === 'string' ? position : null,
      sender: typeof sender === 'string' ? sender : null,
      verified: Boolean(verified)
    };
    broadcastControlEvent(event);
    log('info', 'minecraft message received', event);
    handleAiWhisper(currentBot, message, jsonMessage);
  });

  currentBot.on('kicked', (reason) => {
    if (bot !== currentBot) return;
    kickedThisSession = true;
    clearLoginTimer();
    clearAntiAfkTimer();
    if (config.stopOnKick) {
      haltedOnKick = true;
      if (reconnectTimer) {
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
      }
      state.nextReconnectAt = null;
    }
    state.status = 'kicked';
    state.kickedReason = cleanReason(reason);
    writeStatus();
    broadcastControlEvent({ event: 'status', status: statusSnapshot() });
    const kickDetails = {
      reason: state.kickedReason,
      stopOnKick: config.stopOnKick
    };
    if (config.debugPackets) kickDetails.lastPackets = recentPackets.slice(-60);
    log('warn', 'minecraft server kicked the bot', kickDetails);
  });

  currentBot.on('error', (error) => {
    if (bot !== currentBot) return;
    const isOnline = state.status === 'online';
    const clientEnded = Boolean(
      !currentBot._client
      || currentBot._client.ended
      || (currentBot._client.socket && currentBot._client.socket.destroyed)
    );
    state.lastError = formatBotError(error);
    if (!isOnline || clientEnded) {
      clearLoginTimer();
      state.status = 'error';
    }
    writeStatus();
    broadcastControlEvent({ event: 'status', status: statusSnapshot() });
    log('error', 'minecraft client error', {
      error: state.lastError,
      online: isOnline,
      version: config.version || 'auto'
    });
    if (clientEnded && !stopping) {
      scheduleReconnect();
    }
  });

  currentBot.on('end', (reason) => {
    if (bot !== currentBot) return;
    clearLoginTimer();
    clearAntiAfkTimer();
    bot = null;
    state.disconnectedAt = new Date().toISOString();
    state.connectedAt = null;
    state.latencyMs = null;
    state.onlinePlayers = null;
    state.visiblePlayers = [];
    state.world = null;
    state.position = null;
    const stopAfterKick = Boolean(kickedThisSession && config.stopOnKick && !stopping);
    if (stopping) {
      state.status = 'stopped';
    } else if (stopAfterKick) {
      haltedOnKick = true;
      state.status = 'kicked';
      state.nextReconnectAt = null;
    } else {
      state.status = 'offline';
    }
    writeStatus();
    broadcastControlEvent({ event: 'status', status: statusSnapshot() });
    const endDetails = {
      reason: cleanReason(reason),
      stopOnKick: stopAfterKick,
      autoReconnect: config.autoReconnect
    };
    if (config.debugPackets) endDetails.lastPackets = recentPackets.slice(-60);
    log('info', 'minecraft connection ended', endDetails);
    if (stopAfterKick) {
      log('warn', 'auto-reconnect halted after kick (MC_STOP_ON_KICK=true); restart service to reconnect');
      return;
    }
    if (!config.autoReconnect && !stopping) {
      log('warn', 'auto-reconnect disabled (MC_AUTO_RECONNECT=false); restart service to reconnect');
      return;
    }
    scheduleReconnect();
  });
}

function connect() {
  if (stopping) return;
  clearLoginTimer();

  state.status = 'connecting';
  state.nextReconnectAt = null;
  state.reconnectAttempt += 1;
  writeStatus();
  broadcastControlEvent({ event: 'status', status: statusSnapshot() });
  log('info', 'connecting to minecraft server', {
    host: config.host,
    port: config.port,
    username: config.username,
    auth: config.auth,
    version: config.version || 'auto',
    attempt: state.reconnectAttempt
  });

  let currentBot;
  try {
    currentBot = mineflayer.createBot({
      host: config.host,
      port: config.port,
      username: config.username,
      auth: config.auth,
      version: config.version,
      brand: 'vanilla',
      physicsEnabled: config.physicsEnabled,
      profilesFolder: config.profilesFolder
    });
  } catch (error) {
    state.status = 'error';
    state.lastError = formatBotError(error);
    writeStatus();
    broadcastControlEvent({ event: 'status', status: statusSnapshot() });
    log('error', 'could not create minecraft client', {
      error: state.lastError,
      version: config.version || 'auto'
    });
    scheduleReconnect();
    return;
  }

  bot = currentBot;
  attachBotEvents(currentBot);
}

function antiAfkTick() {
  if (!config.antiAfk || !config.physicsEnabled || !bot || !bot.physicsEnabled || state.status !== 'online' || !bot.entity) {
    return;
  }

  const twoPi = Math.PI * 2;
  const deltaYaw = (Math.random() < 0.5 ? -1 : 1) * (0.08 + Math.random() * 0.17);
  const deltaPitch = (Math.random() - 0.5) * 0.12;
  const yaw = (((Number(bot.entity.yaw || 0) + deltaYaw) % twoPi) + twoPi) % twoPi;
  const pitch = Math.max(-Math.PI / 3, Math.min(Math.PI / 3, Number(bot.entity.pitch || 0) + deltaPitch));
  try {
    const result = bot.look(yaw, pitch, false);
    if (result && typeof result.catch === 'function') {
      result.catch((error) => log('debug', 'anti-AFK look update failed', { error: error.message }));
    }
  } catch (error) {
    log('debug', 'anti-AFK look update failed', { error: error.message });
  }
}

function shutdown(signal) {
  if (stopping) return;
  stopping = true;
  if (reconnectTimer) clearTimeout(reconnectTimer);
  if (statusTimer) clearInterval(statusTimer);
  clearAntiAfkTimer();
  clearLoginTimer();
  stopControlServer();

  state.status = 'stopping';
  writeStatus();
  log('info', 'stopping minecraft bot', { signal });

  if (!bot) {
    state.status = 'stopped';
    writeStatus();
    process.exit(0);
    return;
  }

  const forceExitTimer = setTimeout(() => process.exit(0), 5000);
  forceExitTimer.unref();
  try {
    bot.quit('service stopping');
  } catch (error) {
    log('warn', 'minecraft client quit failed', { error: error.message });
    process.exit(0);
  }
}

process.on('SIGTERM', () => shutdown('SIGTERM'));
process.on('SIGINT', () => shutdown('SIGINT'));
process.on('uncaughtException', (error) => {
  const friendlyError = formatBotError(error);
  log('fatal', 'uncaught exception', { error: friendlyError, stack: error && error.stack ? error.stack : undefined });
  state.status = 'error';
  state.lastError = friendlyError;
  writeStatus();
  stopControlServer();
  process.exit(1);
});
process.on('unhandledRejection', (error) => {
  const friendlyError = formatBotError(error);
  log('fatal', 'unhandled promise rejection', { error: friendlyError, stack: error && error.stack ? error.stack : undefined });
  state.status = 'error';
  state.lastError = friendlyError;
  writeStatus();
  stopControlServer();
  process.exit(1);
});

writeStatus();
startControlServer();
statusTimer = setInterval(updateTelemetry, config.statusIntervalMs);
connect();
