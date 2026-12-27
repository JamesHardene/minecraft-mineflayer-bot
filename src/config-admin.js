'use strict';

const fs = require('fs');
const {
  AI_PROTOCOLS,
  AI_REASONING_EFFORTS,
  maskSecret,
  normalizeUrlInput,
  analyzeAiUrl,
  buildEndpoint,
  detectAiProvider,
  executeWithTools,
  isToolsUnsupportedError,
  sendAiRequest
} = require('./ai-client');
const {
  MC_WIKI_MODES,
  MC_WIKI_TOOL_DEF,
  DEFAULT_WIKI_BASE_URL,
  normalizeWikiBaseUrl,
  extractFocusKeywords,
  searchMinecraftWiki
} = require('./mc-wiki');

const configFile = '/etc/minecraft-bot/minecraft-bot.env';
const serviceGroup = 'minecraft-bot';
const lockFile = `${configFile}.lock`;
const editableKeys = [
  'MC_HOST', 'MC_PORT', 'MC_USERNAME', 'MC_AUTH', 'MC_VERSION', 'MC_SERVER_NAME',
  'MC_LOGIN_DELAY_SECONDS', 'MC_LOGIN_COMMAND', 'MC_RECONNECT_INITIAL_SECONDS',
  'MC_RECONNECT_MAX_SECONDS', 'MC_RECONNECT_JITTER_SECONDS', 'MC_STATUS_INTERVAL_SECONDS',
  'MC_ANTIAFK', 'MC_ANTIAFK_INTERVAL_SECONDS', 'MC_PHYSICS_ENABLED',
  'MC_AUTO_RECONNECT', 'MC_STOP_ON_KICK', 'MC_DEBUG_PACKETS',
  'MC_AI_ENABLED', 'MC_AI_PROTOCOL', 'MC_AI_API_URL', 'MC_AI_MODEL',
  'MC_AI_REASONING_EFFORT', 'MC_AI_SERVICE_TIER',
  'MC_AI_SYSTEM_PROMPT', 'MC_AI_REPLY_COMMAND',
  'MC_AI_TIMEOUT_SECONDS', 'MC_AI_COOLDOWN_SECONDS',
  'MC_AI_MAX_RPM', 'MC_AI_MAX_RPH', 'MC_AI_MAX_CONCURRENT',
  'MC_AI_CONTEXT_ENABLED', 'MC_AI_MAX_HISTORY', 'MC_AI_HISTORY_TTL_MINUTES',
  'MC_AI_MAX_REPLY_LENGTH', 'MC_AI_MAX_CHUNKS', 'MC_AI_CHUNK_DELAY_MS',
  'MC_AI_ALLOWLIST', 'MC_AI_BLOCKLIST', 'MC_AI_WHISPER_REGEX',
  'MC_AI_WIKI_MODE', 'MC_AI_WIKI_BASE_URL', 'MC_AI_WIKI_TIMEOUT_SECONDS'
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
  if (!Number.isInteger(number) || number < minimum || number > maximum) {
    fail(`${name} must be an integer between ${minimum} and ${maximum}`);
  }
  return String(number);
}

function boolean(name, value) {
  if (!/^(true|false|1|0|yes|no|on|off)$/i.test(String(value))) fail(`${name} must be true or false`);
  return /^(true|1|yes|on)$/i.test(String(value)) ? 'true' : 'false';
}

function normalizePlayerList(name, value) {
  validateSingleLine(name, value || '');
  const items = String(value || '')
    .split(/[,，\s]+/)
    .map((s) => s.trim())
    .filter(Boolean);
  for (const item of items) {
    if (!/^\.?[A-Za-z0-9_]{2,16}$/.test(item)) {
      fail(`${name} contains invalid player name: ${item}`);
    }
  }
  return Array.from(new Set(items)).join(',');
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
  const aiProtocol = String(values.MC_AI_PROTOCOL || 'auto').trim().toLowerCase() || 'auto';
  if (!AI_PROTOCOLS.includes(aiProtocol)) {
    fail(`MC_AI_PROTOCOL must be one of: ${AI_PROTOCOLS.join(', ')}`);
  }
  values.MC_AI_PROTOCOL = aiProtocol;

  const rawAiUrl = String(values.MC_AI_API_URL || '').trim();
  validateSingleLine('MC_AI_API_URL', rawAiUrl);
  const aiUrl = rawAiUrl ? normalizeUrlInput(rawAiUrl) : '';
  if (aiUrl && (!/^https?:\/\//i.test(aiUrl) || /\s/.test(aiUrl))) {
    fail('MC_AI_API_URL must be a valid http:// or https:// URL');
  }
  values.MC_AI_API_URL = aiUrl;

  validateSingleLine('MC_AI_MODEL', values.MC_AI_MODEL || '');
  values.MC_AI_MODEL = String(values.MC_AI_MODEL || 'gpt-4o-mini').trim() || 'gpt-4o-mini';

  const rawEffort = String(values.MC_AI_REASONING_EFFORT || '').trim().toLowerCase();
  const normalizedEffort = rawEffort === 'auto' ? '' : rawEffort;
  if (!AI_REASONING_EFFORTS.includes(normalizedEffort)) {
    fail('MC_AI_REASONING_EFFORT must be empty/auto, none, minimal, low, medium, high, or xhigh');
  }
  values.MC_AI_REASONING_EFFORT = normalizedEffort;

  const rawTier = String(values.MC_AI_SERVICE_TIER || '').trim();
  validateSingleLine('MC_AI_SERVICE_TIER', rawTier);
  const normalizedTier = rawTier.toLowerCase() === 'auto' ? '' : rawTier;
  if (normalizedTier && !/^[A-Za-z0-9._-]{1,32}$/.test(normalizedTier)) {
    fail('MC_AI_SERVICE_TIER must be 1-32 alphanumeric/._- characters (e.g. default, flex, priority)');
  }
  values.MC_AI_SERVICE_TIER = normalizedTier;

  validateSingleLine('MC_AI_SYSTEM_PROMPT', values.MC_AI_SYSTEM_PROMPT || '');
  values.MC_AI_SYSTEM_PROMPT = String(values.MC_AI_SYSTEM_PROMPT || '').trim();
  const aiReplyCmd = String(values.MC_AI_REPLY_COMMAND || '/m').trim();
  if (!/^\/[^\s\r\n\u0000]{1,63}$/.test(aiReplyCmd)) fail('MC_AI_REPLY_COMMAND must be a short slash command such as /m');
  values.MC_AI_REPLY_COMMAND = aiReplyCmd;
  values.MC_AI_TIMEOUT_SECONDS = integer('MC_AI_TIMEOUT_SECONDS', values.MC_AI_TIMEOUT_SECONDS || '45', 3, 180);
  values.MC_AI_COOLDOWN_SECONDS = integer('MC_AI_COOLDOWN_SECONDS', values.MC_AI_COOLDOWN_SECONDS === undefined || values.MC_AI_COOLDOWN_SECONDS === '' ? '5' : values.MC_AI_COOLDOWN_SECONDS, 0, 300);
  values.MC_AI_MAX_RPM = integer('MC_AI_MAX_RPM', values.MC_AI_MAX_RPM === undefined || values.MC_AI_MAX_RPM === '' ? '20' : values.MC_AI_MAX_RPM, 0, 600);
  values.MC_AI_MAX_RPH = integer('MC_AI_MAX_RPH', values.MC_AI_MAX_RPH === undefined || values.MC_AI_MAX_RPH === '' ? '200' : values.MC_AI_MAX_RPH, 0, 10000);
  values.MC_AI_MAX_CONCURRENT = integer('MC_AI_MAX_CONCURRENT', values.MC_AI_MAX_CONCURRENT || '3', 1, 20);
  values.MC_AI_CONTEXT_ENABLED = boolean('MC_AI_CONTEXT_ENABLED', values.MC_AI_CONTEXT_ENABLED === undefined || values.MC_AI_CONTEXT_ENABLED === '' ? 'true' : values.MC_AI_CONTEXT_ENABLED);
  values.MC_AI_MAX_HISTORY = integer('MC_AI_MAX_HISTORY', values.MC_AI_MAX_HISTORY === undefined || values.MC_AI_MAX_HISTORY === '' ? '6' : values.MC_AI_MAX_HISTORY, 0, 50);
  values.MC_AI_HISTORY_TTL_MINUTES = integer('MC_AI_HISTORY_TTL_MINUTES', values.MC_AI_HISTORY_TTL_MINUTES || '30', 1, 1440);
  values.MC_AI_MAX_REPLY_LENGTH = integer('MC_AI_MAX_REPLY_LENGTH', values.MC_AI_MAX_REPLY_LENGTH || '180', 30, 240);
  values.MC_AI_MAX_CHUNKS = integer('MC_AI_MAX_CHUNKS', values.MC_AI_MAX_CHUNKS || '2', 1, 5);
  values.MC_AI_CHUNK_DELAY_MS = integer('MC_AI_CHUNK_DELAY_MS', values.MC_AI_CHUNK_DELAY_MS === undefined || values.MC_AI_CHUNK_DELAY_MS === '' ? '800' : values.MC_AI_CHUNK_DELAY_MS, 0, 5000);
  values.MC_AI_ALLOWLIST = normalizePlayerList('MC_AI_ALLOWLIST', values.MC_AI_ALLOWLIST || '');
  values.MC_AI_BLOCKLIST = normalizePlayerList('MC_AI_BLOCKLIST', values.MC_AI_BLOCKLIST || '');

  const aiRegex = String(values.MC_AI_WHISPER_REGEX || '').trim();
  validateSingleLine('MC_AI_WHISPER_REGEX', aiRegex);
  if (aiRegex) {
    try { new RegExp(aiRegex, 'i'); } catch (error) { fail(`MC_AI_WHISPER_REGEX is invalid: ${error.message}`); }
  }
  values.MC_AI_WHISPER_REGEX = aiRegex;

  const wikiMode = String(values.MC_AI_WIKI_MODE || 'auto').trim().toLowerCase() || 'auto';
  if (!MC_WIKI_MODES.includes(wikiMode)) {
    fail(`MC_AI_WIKI_MODE must be one of: ${MC_WIKI_MODES.join(', ')}`);
  }
  values.MC_AI_WIKI_MODE = wikiMode;

  const rawWikiUrl = String(values.MC_AI_WIKI_BASE_URL || DEFAULT_WIKI_BASE_URL).trim();
  validateSingleLine('MC_AI_WIKI_BASE_URL', rawWikiUrl);
  const wikiUrl = normalizeWikiBaseUrl(rawWikiUrl);
  if (!/^https?:\/\//i.test(wikiUrl) || /\s/.test(wikiUrl)) {
    fail('MC_AI_WIKI_BASE_URL must be a valid http:// or https:// URL');
  }
  values.MC_AI_WIKI_BASE_URL = wikiUrl;
  values.MC_AI_WIKI_TIMEOUT_SECONDS = integer('MC_AI_WIKI_TIMEOUT_SECONDS', values.MC_AI_WIKI_TIMEOUT_SECONDS || '5', 2, 15);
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
    values: Object.fromEntries(
      editableKeys
        .filter((key) => key !== 'MC_LOGIN_PASSWORD' && key !== 'MC_AI_API_KEY')
        .map((key) => [key, values[key] ?? ''])
    ),
    passwordConfigured: Boolean(values.MC_LOGIN_PASSWORD),
    aiApiKeyConfigured: Boolean(values.MC_AI_API_KEY),
    aiApiKeyMasked: maskSecret(values.MC_AI_API_KEY)
  };
}

function resolveRequestApiKey(request, savedValues) {
  if (request.aiApiKeyAction === 'clear') return '';
  if (request.aiApiKeyAction === 'set') return String(request.aiApiKey || '').trim();
  if (typeof request.apiKey === 'string' && request.apiKey.trim()) return request.apiKey.trim();
  return String(savedValues.MC_AI_API_KEY || '').trim();
}

async function main(request) {
  if (!request || !['get', 'update', 'ai_probe', 'ai_test', 'ai_tool_test'].includes(request.action)) {
    fail('action must be get, update, ai_probe, ai_test, or ai_tool_test');
  }
  if (!fs.existsSync(configFile)) fail(`config file does not exist: ${configFile}`);
  const originalContent = fs.readFileSync(configFile, 'utf8');
  const values = parseEnv(originalContent);

  if (request.action === 'get') return response(values);

  if (request.action === 'ai_probe') {
    const apiUrl = String(request.apiUrl !== undefined ? request.apiUrl : (values.MC_AI_API_URL || '')).trim();
    const apiKey = resolveRequestApiKey(request, values);
    const preferredProtocol = String(request.protocol || values.MC_AI_PROTOCOL || 'auto').trim().toLowerCase();
    const probe = await detectAiProvider({ apiUrl, apiKey, preferredProtocol, timeoutMs: 10000 });
    return { ok: true, probe };
  }

  if (request.action === 'ai_test') {
    const apiUrl = String(request.apiUrl !== undefined ? request.apiUrl : (values.MC_AI_API_URL || '')).trim();
    const apiKey = resolveRequestApiKey(request, values);
    const protocol = String(request.protocol || values.MC_AI_PROTOCOL || 'auto').trim().toLowerCase();
    const model = String(request.model || values.MC_AI_MODEL || 'gpt-4o-mini').trim();
    const reasoningEffort = String(request.reasoningEffort !== undefined ? request.reasoningEffort : (values.MC_AI_REASONING_EFFORT || '')).trim();
    const serviceTier = String(request.serviceTier !== undefined ? request.serviceTier : (values.MC_AI_SERVICE_TIER || '')).trim();
    const timeoutSec = Number(request.timeoutSeconds || values.MC_AI_TIMEOUT_SECONDS || 45);
    const prompt = String(request.prompt || '请用一句话简短打个招呼，不超过20个字。').trim();
    const result = await sendAiRequest({
      apiUrl,
      apiKey,
      protocol,
      model,
      systemPrompt: '请直接简短回答，不要使用 Markdown。',
      messages: [{ role: 'user', content: prompt }],
      reasoningEffort,
      serviceTier,
      maxTokens: 160,
      timeoutMs: Math.max(5000, Math.min(180000, (Number.isFinite(timeoutSec) ? timeoutSec : 45) * 1000)),
      stream: true
    });
    return { ok: true, result };
  }

  if (request.action === 'ai_tool_test') {
    const apiUrl = String(request.apiUrl !== undefined ? request.apiUrl : (values.MC_AI_API_URL || '')).trim();
    const apiKey = resolveRequestApiKey(request, values);
    const protocol = String(request.protocol || values.MC_AI_PROTOCOL || 'auto').trim().toLowerCase();
    const model = String(request.model || values.MC_AI_MODEL || 'gpt-4o-mini').trim();
    const reasoningEffort = String(request.reasoningEffort !== undefined ? request.reasoningEffort : (values.MC_AI_REASONING_EFFORT || '')).trim();
    const serviceTier = String(request.serviceTier !== undefined ? request.serviceTier : (values.MC_AI_SERVICE_TIER || '')).trim();
    const timeoutSec = Number(request.timeoutSeconds || values.MC_AI_TIMEOUT_SECONDS || 45);
    const timeoutMs = Math.max(5000, Math.min(180000, (Number.isFinite(timeoutSec) ? timeoutSec : 45) * 1000));
    const wikiBaseUrl = normalizeWikiBaseUrl(request.wikiBaseUrl || values.MC_AI_WIKI_BASE_URL || DEFAULT_WIKI_BASE_URL);
    const wikiTimeoutSec = Number(request.wikiTimeoutSeconds || values.MC_AI_WIKI_TIMEOUT_SECONDS || 5);
    const wikiTimeoutMs = Math.max(2000, Math.min(15000, (Number.isFinite(wikiTimeoutSec) ? wikiTimeoutSec : 5) * 1000));
    const prompt = String(request.prompt || '下半砖铺一层地毯能避免小黑瞬移上面吗？').trim();
    const focusKeywords = extractFocusKeywords(prompt);

    const urlInfo = analyzeAiUrl(apiUrl);
    const requested = protocol && protocol !== 'auto'
      ? protocol
      : (urlInfo.detectedProtocol || 'openai_responses');
    const protocolsToTest = requested === 'openai_responses'
      ? ['openai_responses', 'openai_chat']
      : [requested];

    const systemPrompt = `你是一个 Minecraft 助手。必须先调用 search_minecraft_wiki 工具查询中文 Minecraft Wiki（${wikiBaseUrl}）核实后再用简短中文回答，不要使用 Markdown。`;
    const results = [];

    for (const proto of protocolsToTest) {
      const started = Date.now();
      const endpoint = buildEndpoint(apiUrl, proto, model, false);
      const calledTools = [];
      try {
        const res = await executeWithTools({
          apiUrl,
          apiKey,
          protocol: proto,
          model,
          systemPrompt,
          messages: [{ role: 'user', content: prompt }],
          tools: [MC_WIKI_TOOL_DEF],
          firstRoundToolChoice: MC_WIKI_TOOL_DEF.name,
          maxToolRounds: 2,
          onToolCall: async (toolName, args) => {
            if (toolName !== 'search_minecraft_wiki') return '未知工具';
            const q = String((args && args.query) || '').trim();
            if (!q) return '查询关键词为空';
            const wikiRes = await searchMinecraftWiki(q, {
              baseUrl: wikiBaseUrl,
              timeoutMs: wikiTimeoutMs,
              focusKeywords
            });
            const titles = wikiRes && Array.isArray(wikiRes.pages) ? wikiRes.pages.map((p) => p.title) : [];
            calledTools.push({ name: toolName, query: q, titles, cached: Boolean(wikiRes && wikiRes.cached) });
            return (wikiRes && wikiRes.contextText) || `未在中文 Minecraft Wiki 找到与 "${q}" 直接相关的词条。`;
          },
          reasoningEffort,
          serviceTier,
          maxTokens: 220,
          timeoutMs,
          stream: false
        });
        const elapsedMs = Math.max(1, Date.now() - started);
        const supported = calledTools.length > 0;
        results.push({
          protocol: proto,
          endpoint,
          status: supported ? 'supported' : 'silent_ignore',
          supported,
          elapsedMs,
          toolCalls: calledTools,
          reply: res.reply || '',
          error: null
        });
      } catch (error) {
        const elapsedMs = Math.max(1, Date.now() - started);
        results.push({
          protocol: proto,
          endpoint,
          status: isToolsUnsupportedError(error) ? 'unsupported' : 'error',
          supported: false,
          elapsedMs,
          toolCalls: calledTools,
          reply: '',
          error: error && error.message ? error.message : String(error)
        });
      }
    }

    const respRes = results.find((r) => r.protocol === 'openai_responses');
    const chatRes = results.find((r) => r.protocol === 'openai_chat');
    let recommendedProtocol = null;
    let recommendation = '';
    if (respRes && respRes.supported) {
      recommendedProtocol = 'openai_responses';
      recommendation = 'OpenAI Responses 原生支持工具调用，可直接保持当前配置。';
    } else if (chatRes && chatRes.supported) {
      recommendedProtocol = 'openai_chat';
      recommendation = respRes
        ? 'OpenAI Responses 忽略/不支持 tools，但 Chat Completions 正常支持！建议将协议固定为 openai_chat 以省去降级耗时。'
        : 'OpenAI Chat Completions 正常支持工具调用。';
    } else if (results.some((r) => r.supported)) {
      const okItem = results.find((r) => r.supported);
      recommendedProtocol = okItem.protocol;
      recommendation = `${okItem.protocol} 正常支持工具调用。`;
    } else {
      recommendation = '当前网关/模型未响应工具调用，运行时会自动熔断并直走优化后的前置 Wiki 检索（不浪费首轮等待时间）。';
    }

    return {
      ok: true,
      toolTest: {
        prompt,
        model,
        wikiBaseUrl,
        results,
        recommendedProtocol,
        recommendation
      }
    };
  }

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
process.stdin.on('end', async () => {
  try {
    const out = await main(JSON.parse(input || '{}'));
    process.stdout.write(`${JSON.stringify(out)}\n`);
  } catch (error) {
    process.stdout.write(`${JSON.stringify({ ok: false, error: error.message })}\n`);
    process.exitCode = 1;
  }
});
