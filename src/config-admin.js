'use strict';

const fs = require('fs');
const path = require('path');

const configFile = '/etc/minecraft-bot/minecraft-bot.env';
const serviceGroup = 'minecraft-bot';
const lockFile = `${configFile}.lock`;
const editableKeys = [
  'MC_HOST', 'MC_PORT', 'MC_USERNAME', 'MC_AUTH', 'MC_VERSION', 'MC_SERVER_NAME',
  'MC_LOGIN_DELAY_SECONDS', 'MC_LOGIN_COMMAND', 'MC_RECONNECT_INITIAL_SECONDS',
  'MC_RECONNECT_MAX_SECONDS', 'MC_RECONNECT_JITTER_SECONDS', 'MC_STATUS_INTERVAL_SECONDS',
  'MC_ANTIAFK', 'MC_ANTIAFK_INTERVAL_SECONDS', 'MC_PHYSICS_ENABLED',
  'MC_AUTO_RECONNECT', 'MC_STOP_ON_KICK', 'MC_DEBUG_PACKETS',
  'MC_AI_ENABLED', 'MC_AI_API_URL', 'MC_AI_MODEL', 'MC_AI_SYSTEM_PROMPT',
  'MC_AI_REPLY_COMMAND', 'MC_AI_TIMEOUT_SECONDS', 'MC_AI_COOLDOWN_SECONDS',
  'MC_AI_MAX_HISTORY', 'MC_AI_MAX_REPLY_LENGTH', 'MC_AI_WHISPER_REGEX'
];
const pathKeys = new Set([
  'MCBOT_DATA_DIR', 'MCBOT_STATUS_FILE', 'MCBOT_CONTROL_SOCKET', 'MCBOT_CONTROL_MAX_TEXT',
  'MCBOT_SERVICE_NAME', 'MC_PROFILES_FOLDER'
]);

function fail(message) { throw new Error(message); }
function parseEnv(content) {
  const values = {};
  for (const raw of content.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('#')) continue;
    const match = line.match(/^([A-Za-z_][A-Za-z0-9_]*)=(.*)$/);
    if (!match) continue;
    let value = match[2];
    if (value.startsWith('"') && value.endsWith('"')) {
      value = value.slice(1, -1).replace(/\\([\\"])/g, '$1');
    }
    values[match[1]] = value;
  }
  return values;
}
function quoteEnv(value) {
  return `"${String(value ?? '').replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/[\r\n]/g, '')}"`;
}
function validateSingleLine(name, value, required = false) {
  if (required && !String(value || '').trim()) fail(`${name} is required`);
  if (/[\r\n\u0000]/.test(String(value || ''))) fail(`${name} cannot contain newlines or NUL`);
}
function integer(name, value, minimum, maximum) {
  const number = Number(value);
  if (!Number.isInteger(number) || number < minimum || number > maximum) fail(`${name} must be an integer between ${minimum} and ${maximum}`);
  return String(number);
}
function boolean(name, value) {
  if (!/^(true|false|1|0|yes|no|on|off)$/i.test(String(value))) fail(`${name} must be true or false`);
  return /^(true|1|yes|on)$/i.test(String(value)) ? 'true' : 'false';
}
function validate(values) {
  validateSingleLine('MC_HOST', values.MC_HOST, true);
  validateSingleLine('MC_USERNAME', values.MC_USERNAME, true);
  validateSingleLine('MC_SERVER_NAME', values.MC_SERVER_NAME || '');
  values.MC_PORT = integer('MC_PORT', values.MC_PORT || '25565', 1, 65535);
  values.MC_AUTH = String(values.MC_AUTH || 'offline').toLowerCase();
  if (!['offline', 'microsoft'].includes(values.MC_AUTH)) fail('MC_AUTH must be offline or microsoft');
  validateSingleLine('MC_VERSION', values.MC_VERSION || '');
  const normalizedVersion = String(values.MC_VERSION || '').trim();
  values.MC_VERSION = !normalizedVersion
    ? '26.1'
    : (normalizedVersion.toLowerCase() === 'auto' ? 'auto' : normalizedVersion);
  values.MC_LOGIN_DELAY_SECONDS = integer('MC_LOGIN_DELAY_SECONDS', values.MC_LOGIN_DELAY_SECONDS || '3', 0, 60);
  values.MC_RECONNECT_INITIAL_SECONDS = integer('MC_RECONNECT_INITIAL_SECONDS', values.MC_RECONNECT_INITIAL_SECONDS || '5', 1, 3600);
  values.MC_RECONNECT_MAX_SECONDS = integer('MC_RECONNECT_MAX_SECONDS', values.MC_RECONNECT_MAX_SECONDS || '300', 5, 86400);
  values.MC_RECONNECT_JITTER_SECONDS = integer('MC_RECONNECT_JITTER_SECONDS', values.MC_RECONNECT_JITTER_SECONDS || '3', 0, 300);
  values.MC_STATUS_INTERVAL_SECONDS = integer('MC_STATUS_INTERVAL_SECONDS', values.MC_STATUS_INTERVAL_SECONDS || '3', 1, 60);
  values.MC_ANTIAFK_INTERVAL_SECONDS = integer('MC_ANTIAFK_INTERVAL_SECONDS', values.MC_ANTIAFK_INTERVAL_SECONDS || '45', 10, 3600);
  values.MC_ANTIAFK = boolean('MC_ANTIAFK', values.MC_ANTIAFK === undefined ? 'true' : values.MC_ANTIAFK);
  values.MC_PHYSICS_ENABLED = boolean('MC_PHYSICS_ENABLED', values.MC_PHYSICS_ENABLED === undefined ? 'false' : values.MC_PHYSICS_ENABLED);
  values.MC_AUTO_RECONNECT = boolean('MC_AUTO_RECONNECT', values.MC_AUTO_RECONNECT === undefined ? 'true' : values.MC_AUTO_RECONNECT);
  values.MC_STOP_ON_KICK = boolean('MC_STOP_ON_KICK', values.MC_STOP_ON_KICK === undefined ? 'true' : values.MC_STOP_ON_KICK);
  values.MC_DEBUG_PACKETS = boolean('MC_DEBUG_PACKETS', values.MC_DEBUG_PACKETS === undefined ? 'false' : values.MC_DEBUG_PACKETS);
  const command = String(values.MC_LOGIN_COMMAND || '/l').trim();
  if (!/^\/[^\s\r\n\u0000]{1,63}$/.test(command)) fail('MC_LOGIN_COMMAND must be a short slash command');
  values.MC_LOGIN_COMMAND = command;
  values.MC_AI_ENABLED = boolean('MC_AI_ENABLED', values.MC_AI_ENABLED === undefined ? 'false' : values.MC_AI_ENABLED);
  const aiUrl = String(values.MC_AI_API_URL || '').trim();
  validateSingleLine('MC_AI_API_URL', aiUrl);
  if (aiUrl && (!/^https?:\/\//i.test(aiUrl) || /\s/.test(aiUrl))) fail('MC_AI_API_URL must be a valid http:// or https:// URL');
  values.MC_AI_API_URL = aiUrl;
  validateSingleLine('MC_AI_MODEL', values.MC_AI_MODEL || '');
  values.MC_AI_MODEL = String(values.MC_AI_MODEL || 'gpt-4o-mini').trim() || 'gpt-4o-mini';
  validateSingleLine('MC_AI_SYSTEM_PROMPT', values.MC_AI_SYSTEM_PROMPT || '');
  values.MC_AI_SYSTEM_PROMPT = String(values.MC_AI_SYSTEM_PROMPT || '').trim();
  const aiReplyCmd = String(values.MC_AI_REPLY_COMMAND || '/m').trim();
  if (!/^\/[^\s\r\n\u0000]{1,63}$/.test(aiReplyCmd)) fail('MC_AI_REPLY_COMMAND must be a short slash command such as /m');
  values.MC_AI_REPLY_COMMAND = aiReplyCmd;
  values.MC_AI_TIMEOUT_SECONDS = integer('MC_AI_TIMEOUT_SECONDS', values.MC_AI_TIMEOUT_SECONDS || '20', 3, 120);
  values.MC_AI_COOLDOWN_SECONDS = integer('MC_AI_COOLDOWN_SECONDS', values.MC_AI_COOLDOWN_SECONDS || '5', 0, 300);
  values.MC_AI_MAX_HISTORY = integer('MC_AI_MAX_HISTORY', values.MC_AI_MAX_HISTORY || '6', 0, 20);
  values.MC_AI_MAX_REPLY_LENGTH = integer('MC_AI_MAX_REPLY_LENGTH', values.MC_AI_MAX_REPLY_LENGTH || '180', 30, 240);
  const aiRegex = String(values.MC_AI_WHISPER_REGEX || '').trim();
  validateSingleLine('MC_AI_WHISPER_REGEX', aiRegex);
  if (aiRegex) {
    try { new RegExp(aiRegex, 'i'); } catch (error) { fail(`MC_AI_WHISPER_REGEX is invalid: ${error.message}`); }
  }
  values.MC_AI_WHISPER_REGEX = aiRegex;
}
const lockStaleMs = 60000;

function isLockStale() {
  try {
    const content = fs.readFileSync(lockFile, 'utf8').trim();
    const pid = Number(content.split(/\s+/)[0]);
    if (Number.isInteger(pid) && pid > 0) {
      try {
        process.kill(pid, 0);
        return false;
      } catch (error) {
        if (error.code === 'ESRCH') return true;
        return false;
      }
    }
    const stat = fs.statSync(lockFile);
    return Date.now() - stat.mtimeMs > lockStaleMs;
  } catch (error) {
    return error.code === 'ENOENT';
  }
}

function acquireLock() {
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      const fd = fs.openSync(lockFile, 'wx', 0o600);
      fs.writeSync(fd, `${process.pid}\n`);
      return fd;
    } catch (error) {
      if (error.code !== 'EEXIST') throw error;
      if (attempt === 0 && isLockStale()) {
        try { fs.unlinkSync(lockFile); } catch {}
        continue;
      }
      fail('配置文件正在被其他操作修改，请稍后重试');
    }
  }
  fail('配置文件正在被其他操作修改，请稍后重试');
}

function renderEnvContent(values, originalContent) {
  const managedKeys = new Set([...editableKeys, ...pathKeys, 'MC_LOGIN_PASSWORD', 'MC_AI_API_KEY']);
  const written = new Set();
  const output = [];
  for (const raw of String(originalContent || '').split(/\r?\n/)) {
    const match = raw.match(/^\s*([A-Za-z_][A-Za-z0-9_]*)=/);
    if (!match) {
      output.push(raw);
      continue;
    }
    const key = match[1];
    if (!managedKeys.has(key)) {
      output.push(raw);
      continue;
    }
    if (Object.prototype.hasOwnProperty.call(values, key)) {
      if (!written.has(key)) {
        output.push(`${key}=${quoteEnv(values[key])}`);
        written.add(key);
      }
    }
  }
  while (output.length > 0 && output[output.length - 1] === '') output.pop();
  for (const key of Object.keys(values)) {
    if (managedKeys.has(key) && !written.has(key)) {
      output.push(`${key}=${quoteEnv(values[key])}`);
      written.add(key);
    }
  }
  return `${output.join('\n')}\n`;
}

function writeAtomic(values, originalContent) {
  const lock = acquireLock();
  try {
    const content = renderEnvContent(values, originalContent);
    const temp = `${configFile}.${process.pid}.tmp`;
    fs.writeFileSync(temp, content, { encoding: 'utf8', mode: 0o640 });
    try {
      const group = require('child_process').execFileSync('getent', ['group', serviceGroup], { encoding: 'utf8' }).trim().split(':')[2];
      if (group) fs.chownSync(temp, 0, Number(group));
    } catch {}
    fs.chmodSync(temp, 0o640);
    fs.renameSync(temp, configFile);
  } finally {
    fs.closeSync(lock);
    try { fs.unlinkSync(lockFile); } catch {}
  }
}
function response(values) {
  return {
    ok: true,
    values: Object.fromEntries(editableKeys.filter((key) => key !== 'MC_LOGIN_PASSWORD' && key !== 'MC_AI_API_KEY').map((key) => [key, values[key] ?? ''])),
    passwordConfigured: Boolean(values.MC_LOGIN_PASSWORD),
    aiApiKeyConfigured: Boolean(values.MC_AI_API_KEY)
  };
}
function main(request) {
  if (!request || !['get', 'update'].includes(request.action)) fail('action must be get or update');
  if (!fs.existsSync(configFile)) fail(`config file does not exist: ${configFile}`);
  const originalContent = fs.readFileSync(configFile, 'utf8');
  const values = parseEnv(originalContent);
  if (request.action === 'get') return response(values);
  const input = request.values;
  if (!input || typeof input !== 'object' || Array.isArray(input)) fail('values must be an object');
  for (const key of Object.keys(input)) {
    if (!editableKeys.includes(key)) fail(`field is not editable: ${key}`);
    values[key] = String(input[key]);
  }
  if (request.passwordAction === 'set') {
    const password = String(request.password || '');
    if (!password || /[\r\n\u0000]/.test(password) || password.length > 256 || password.trim().length === 0) fail('MC_LOGIN_PASSWORD is invalid');
    values.MC_LOGIN_PASSWORD = password;
  } else if (request.passwordAction === 'clear') {
    delete values.MC_LOGIN_PASSWORD;
  }
  if (request.aiApiKeyAction === 'set') {
    const apiKey = String(request.aiApiKey || '').trim();
    if (!apiKey || /[\r\n\u0000]/.test(apiKey) || apiKey.length > 512) fail('MC_AI_API_KEY is invalid');
    values.MC_AI_API_KEY = apiKey;
  } else if (request.aiApiKeyAction === 'clear') {
    delete values.MC_AI_API_KEY;
  }
  validate(values);
  writeAtomic(values, originalContent);
  return response(values);
}
let input = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => { input += chunk; });
process.stdin.on('end', () => {
  try { process.stdout.write(`${JSON.stringify(main(JSON.parse(input || '{}')))}\n`); }
  catch (error) { process.stdout.write(`${JSON.stringify({ ok: false, error: error.message })}\n`); process.exitCode = 1; }
});
