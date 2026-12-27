'use strict';

const AI_PROTOCOLS = ['auto', 'openai_responses', 'openai_chat', 'anthropic', 'gemini'];
const AI_REASONING_EFFORTS = ['', 'none', 'minimal', 'low', 'medium', 'high', 'xhigh'];
const AI_PROTOCOL_LABELS = {
  auto: '自动识别（优先 OpenAI Responses）',
  openai_responses: 'OpenAI Responses (/v1/responses)',
  openai_chat: 'OpenAI Chat Completions (/v1/chat/completions)',
  anthropic: 'Anthropic Messages (/v1/messages)',
  gemini: 'Google Gemini (/v1beta/models)'
};

const ANTHROPIC_VERSION = '2023-06-01';
const EFFORT_BUDGET_MAP = {
  minimal: 1024,
  low: 2048,
  medium: 4096,
  high: 8192,
  xhigh: 16384
};

function escapeRegExp(value) {
  return String(value).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function maskSecret(secret) {
  const value = String(secret || '').trim();
  if (!value) return '';
  if (value.length <= 8) return `${value.slice(0, 2)}***`;
  return `${value.slice(0, 5)}...${value.slice(-4)}`;
}

function normalizeUrlInput(rawUrl) {
  let trimmed = String(rawUrl || '').trim();
  if (!trimmed) return '';
  if (!/^https?:\/\//i.test(trimmed)) {
    trimmed = `https://${trimmed}`;
  }
  return trimmed.replace(/\/+$/, '');
}

function analyzeAiUrl(rawUrl) {
  const url = normalizeUrlInput(rawUrl);
  if (!url) return { url: '', kind: 'empty', detectedProtocol: null, baseUrl: '' };

  if (/\/responses$/i.test(url)) {
    return {
      url,
      kind: 'full',
      detectedProtocol: 'openai_responses',
      baseUrl: url.replace(/\/responses$/i, '')
    };
  }
  if (/\/chat\/completions$/i.test(url)) {
    return {
      url,
      kind: 'full',
      detectedProtocol: 'openai_chat',
      baseUrl: url.replace(/\/chat\/completions$/i, '')
    };
  }
  if (/\/messages$/i.test(url)) {
    return {
      url,
      kind: 'full',
      detectedProtocol: 'anthropic',
      baseUrl: url.replace(/\/messages$/i, '')
    };
  }
  if (/\/models\/[^/]+:(?:stream)?generateContent$/i.test(url)) {
    return {
      url,
      kind: 'full',
      detectedProtocol: 'gemini',
      baseUrl: url.replace(/\/models\/[^/]+:(?:stream)?generateContent$/i, '')
    };
  }
  if (/\/v1beta(?:\/models)?$/i.test(url)) {
    return {
      url,
      kind: 'gemini_base',
      detectedProtocol: 'gemini',
      baseUrl: url.replace(/\/models$/i, '')
    };
  }
  if (/\/v1$/i.test(url)) {
    return {
      url,
      kind: 'v1_base',
      detectedProtocol: /anthropic\.com/i.test(url) ? 'anthropic' : null,
      baseUrl: url
    };
  }
  if (/generativelanguage\.googleapis\.com/i.test(url)) {
    return {
      url,
      kind: 'gemini_base',
      detectedProtocol: 'gemini',
      baseUrl: `${url}/v1beta`
    };
  }
  if (/anthropic\.com/i.test(url)) {
    return {
      url,
      kind: 'root_or_prefix',
      detectedProtocol: 'anthropic',
      baseUrl: `${url}/v1`
    };
  }
  return {
    url,
    kind: 'root_or_prefix',
    detectedProtocol: null,
    baseUrl: url
  };
}

function buildEndpoint(rawUrl, protocol, model, stream = false) {
  const info = analyzeAiUrl(rawUrl);
  if (!info.url) return '';
  const proto = protocol && protocol !== 'auto'
    ? protocol
    : (info.detectedProtocol || 'openai_responses');

  if (info.kind === 'full' && info.detectedProtocol === proto) {
    if (proto === 'gemini') {
      if (stream) {
        const base = info.url.replace(/:generateContent$/i, ':streamGenerateContent');
        return base.includes('alt=sse') ? base : `${base}${base.includes('?') ? '&' : '?'}alt=sse`;
      }
      return info.url.replace(/:streamGenerateContent(?:\?.*)?$/i, ':generateContent');
    }
    return info.url;
  }

  let base = info.baseUrl || info.url;
  if (proto === 'openai_responses') {
    if (!/\/v\d+(?:alpha|beta)?$/i.test(base)) base = `${base}/v1`;
    return `${base}/responses`;
  }
  if (proto === 'openai_chat') {
    if (!/\/v\d+(?:alpha|beta)?$/i.test(base)) base = `${base}/v1`;
    return `${base}/chat/completions`;
  }
  if (proto === 'anthropic') {
    if (!/\/v\d+(?:alpha|beta)?$/i.test(base)) base = `${base}/v1`;
    return `${base}/messages`;
  }
  if (proto === 'gemini') {
    if (!/\/v1(?:beta)?$/i.test(base)) base = `${base}/v1beta`;
    const cleanModel = encodeURIComponent(String(model || 'gemini-2.5-flash').replace(/^models\//, ''));
    const action = stream ? 'streamGenerateContent?alt=sse' : 'generateContent';
    return `${base}/models/${cleanModel}:${action}`;
  }
  return `${base}/responses`;
}

function parseModelIds(protocol, data) {
  if (!data || typeof data !== 'object') return [];
  if (protocol === 'gemini') {
    const list = Array.isArray(data.models) ? data.models : [];
    return list
      .map((item) => {
        const raw = typeof item === 'string' ? item : (item && (item.name || item.id));
        if (!raw) return '';
        return String(raw).replace(/^models\//, '').trim();
      })
      .filter(Boolean);
  }
  const arr = Array.isArray(data.data)
    ? data.data
    : (Array.isArray(data.models) ? data.models : (Array.isArray(data) ? data : []));
  return arr
    .map((item) => (typeof item === 'string' ? item : (item && (item.id || item.name || item.model))))
    .filter((id) => typeof id === 'string' && id.trim())
    .map((id) => id.trim());
}

async function probeModelsEndpoint(url, headers, protocol, timeoutMs = 8000) {
  try {
    const res = await fetch(url, {
      method: 'GET',
      headers,
      signal: AbortSignal.timeout(timeoutMs)
    });
    if (!res.ok) return { ok: false, status: res.status, models: [] };
    const text = await res.text();
    let data = null;
    try { data = JSON.parse(text); } catch { return { ok: false, status: res.status, models: [] }; }
    const models = Array.from(new Set(parseModelIds(protocol, data)));
    if (models.length === 0 && !Array.isArray(data.data) && !Array.isArray(data.models)) {
      return { ok: false, status: res.status, models: [] };
    }
    return { ok: true, status: res.status, models };
  } catch (error) {
    return { ok: false, status: 0, error: error && error.message ? error.message : String(error), models: [] };
  }
}

async function detectAiProvider({ apiUrl, apiKey, preferredProtocol = 'auto', timeoutMs = 8000 }) {
  const info = analyzeAiUrl(apiUrl);
  if (!info.url) {
    return { ok: false, error: 'API 地址不能为空', urlKind: 'empty', models: [], attempts: [] };
  }

  const key = String(apiKey || '').trim();
  const openaiHeaders = { Accept: 'application/json' };
  if (key) openaiHeaders.Authorization = `Bearer ${key}`;

  const anthropicHeaders = { Accept: 'application/json', 'anthropic-version': ANTHROPIC_VERSION };
  if (key) anthropicHeaders['x-api-key'] = key;

  const geminiHeaders = { Accept: 'application/json' };
  if (key) geminiHeaders['x-goog-api-key'] = key;

  const base = info.baseUrl || info.url;
  const hasV1 = /\/v\d+(?:alpha|beta)?$/i.test(base);
  const v1Base = hasV1 ? base : `${base}/v1`;
  const v1betaBase = /\/v1beta$/i.test(base) ? base : `${base.replace(/\/v1$/i, '')}/v1beta`;

  const probes = [];
  const addProbe = (protocol, modelsUrl, headers, normalizedBase) => {
    if (!probes.some((p) => p.protocol === protocol && p.modelsUrl === modelsUrl)) {
      probes.push({ protocol, modelsUrl, headers, normalizedBase });
    }
  };

  const targetProto = preferredProtocol && preferredProtocol !== 'auto'
    ? preferredProtocol
    : info.detectedProtocol;

  if (targetProto === 'anthropic') {
    addProbe('anthropic', `${v1Base}/models`, anthropicHeaders, v1Base);
    addProbe('openai_responses', `${v1Base}/models`, openaiHeaders, v1Base);
  } else if (targetProto === 'gemini') {
    addProbe('gemini', `${v1betaBase}/models`, geminiHeaders, v1betaBase);
    addProbe('openai_responses', `${v1Base}/models`, openaiHeaders, v1Base);
  } else if (targetProto === 'openai_chat') {
    addProbe('openai_chat', `${v1Base}/models`, openaiHeaders, v1Base);
    if (!hasV1) addProbe('openai_chat', `${base}/models`, openaiHeaders, base);
  } else if (targetProto === 'openai_responses') {
    addProbe('openai_responses', `${v1Base}/models`, openaiHeaders, v1Base);
    if (!hasV1) addProbe('openai_responses', `${base}/models`, openaiHeaders, base);
  } else {
    // Auto detection: OpenAI (prefer Responses) -> Anthropic -> Gemini
    addProbe('openai_responses', `${v1Base}/models`, openaiHeaders, v1Base);
    if (!hasV1) addProbe('openai_responses', `${base}/models`, openaiHeaders, base);
    addProbe('anthropic', `${v1Base}/models`, anthropicHeaders, v1Base);
    addProbe('gemini', `${v1betaBase}/models`, geminiHeaders, v1betaBase);
  }

  const attempts = [];
  for (const probe of probes) {
    const result = await probeModelsEndpoint(probe.modelsUrl, probe.headers, probe.protocol, timeoutMs);
    attempts.push({
      protocol: probe.protocol,
      modelsUrl: probe.modelsUrl,
      ok: result.ok,
      status: result.status,
      count: result.models.length,
      error: result.error || null
    });
    if (result.ok) {
      const resolvedProtocol = targetProto || probe.protocol;
      return {
        ok: true,
        urlKind: info.kind,
        normalizedUrl: info.url,
        protocol: resolvedProtocol,
        modelsUrl: probe.modelsUrl,
        models: result.models,
        attempts
      };
    }
  }

  const fallbackProtocol = targetProto || 'openai_responses';
  return {
    ok: false,
    urlKind: info.kind,
    normalizedUrl: info.url,
    protocol: fallbackProtocol,
    models: [],
    attempts,
    error: '未能通过 /models 接口自动拉取模型列表（可能中转站禁用了 /models 或 Key/地址有误）'
  };
}

function cleanReplyText(text) {
  return String(text || '')
    .replace(/<think>[\s\S]*?<\/think>/gi, ' ')
    .replace(/[\r\n\t\u0000-\u001f\u007f]+/g, ' ')
    .replace(/\s{2,}/g, ' ')
    .trim();
}

function safeJsonParse(raw) {
  if (raw && typeof raw === 'object') return raw;
  try { return JSON.parse(String(raw || '{}')); } catch { return {}; }
}

function buildRequestSpec({
  apiUrl,
  apiKey,
  protocol,
  model,
  systemPrompt,
  messages,
  rawConversation,
  tools,
  toolChoice,
  reasoningEffort,
  serviceTier,
  maxTokens = 260,
  stream = false
}) {
  const endpoint = buildEndpoint(apiUrl, protocol, model, stream);
  if (!endpoint) throw new Error('MC_AI_API_URL is not configured');

  const key = String(apiKey || '').trim();
  const effort = String(reasoningEffort || '').trim().toLowerCase();
  const tier = String(serviceTier || '').trim();
  const hasTools = Array.isArray(tools) && tools.length > 0;
  const resolvedToolChoice = String(toolChoice || 'auto').trim() || 'auto';
  const headers = { 'Content-Type': 'application/json' };
  let body = {};

  if (protocol === 'openai_responses') {
    if (key) headers.Authorization = `Bearer ${key}`;
    const input = Array.isArray(rawConversation)
      ? rawConversation
      : messages.map((m) => ({
          role: m.role === 'assistant' ? 'assistant' : 'user',
          content: String(m.content || '')
        }));
    body = {
      model,
      input,
      max_output_tokens: maxTokens,
      stream: Boolean(stream)
    };
    if (systemPrompt) body.instructions = systemPrompt;
    if (hasTools) {
      body.tools = tools.map((t) => ({
        type: 'function',
        name: t.name,
        description: t.description,
        parameters: t.parameters
      }));
      if (['auto', 'none', 'required'].includes(resolvedToolChoice)) {
        body.tool_choice = resolvedToolChoice;
      } else {
        body.tool_choice = { type: 'function', name: resolvedToolChoice };
      }
    }
    if (effort && effort !== 'auto') body.reasoning = { effort };
    if (tier && tier !== 'auto') body.service_tier = tier;
  } else if (protocol === 'openai_chat') {
    if (key) headers.Authorization = `Bearer ${key}`;
    const chatMessages = Array.isArray(rawConversation)
      ? rawConversation
      : (() => {
          const arr = [];
          if (systemPrompt) arr.push({ role: 'system', content: systemPrompt });
          for (const m of messages) {
            arr.push({
              role: m.role === 'assistant' ? 'assistant' : 'user',
              content: String(m.content || '')
            });
          }
          return arr;
        })();
    body = {
      model,
      messages: chatMessages,
      max_tokens: maxTokens,
      temperature: 0.7,
      stream: Boolean(stream)
    };
    if (hasTools) {
      body.tools = tools.map((t) => ({
        type: 'function',
        function: {
          name: t.name,
          description: t.description,
          parameters: t.parameters
        }
      }));
      if (['auto', 'none', 'required'].includes(resolvedToolChoice)) {
        body.tool_choice = resolvedToolChoice;
      } else {
        body.tool_choice = { type: 'function', function: { name: resolvedToolChoice } };
      }
    }
    if (stream) body.stream_options = { include_usage: true };
    if (effort && effort !== 'auto') body.reasoning_effort = effort;
    if (tier && tier !== 'auto') body.service_tier = tier;
  } else if (protocol === 'anthropic') {
    if (key) headers['x-api-key'] = key;
    headers['anthropic-version'] = ANTHROPIC_VERSION;
    const anthMessages = Array.isArray(rawConversation)
      ? rawConversation
      : messages.map((m) => ({
          role: m.role === 'assistant' ? 'assistant' : 'user',
          content: String(m.content || '')
        }));
    body = {
      model,
      messages: anthMessages,
      max_tokens: maxTokens,
      stream: Boolean(stream)
    };
    if (systemPrompt) body.system = systemPrompt;
    if (hasTools) {
      body.tools = tools.map((t) => ({
        name: t.name,
        description: t.description,
        input_schema: t.parameters
      }));
      if (resolvedToolChoice === 'required') {
        body.tool_choice = { type: 'any' };
      } else if (resolvedToolChoice !== 'auto' && resolvedToolChoice !== 'none') {
        body.tool_choice = { type: 'tool', name: resolvedToolChoice };
      }
    }
    if (effort && effort !== 'auto' && effort !== 'none') {
      const budget = EFFORT_BUDGET_MAP[effort] || 2048;
      body.thinking = { type: 'enabled', budget_tokens: budget };
      body.max_tokens = Math.max(maxTokens, budget + 512);
    }
  } else if (protocol === 'gemini') {
    if (key) headers['x-goog-api-key'] = key;
    const contents = Array.isArray(rawConversation)
      ? rawConversation
      : messages.map((m) => ({
          role: m.role === 'assistant' ? 'model' : 'user',
          parts: [{ text: String(m.content || '') }]
        }));
    body = {
      contents,
      generationConfig: {
        maxOutputTokens: maxTokens,
        temperature: 0.7
      }
    };
    if (systemPrompt) {
      body.systemInstruction = { parts: [{ text: systemPrompt }] };
    }
    if (hasTools) {
      body.tools = [{
        functionDeclarations: tools.map((t) => ({
          name: t.name,
          description: t.description,
          parameters: t.parameters
        }))
      }];
      if (resolvedToolChoice === 'required') {
        body.toolConfig = { functionCallingConfig: { mode: 'ANY' } };
      } else if (resolvedToolChoice !== 'auto' && resolvedToolChoice !== 'none') {
        body.toolConfig = {
          functionCallingConfig: {
            mode: 'ANY',
            allowedFunctionNames: [resolvedToolChoice]
          }
        };
      }
    }
    if (effort && effort !== 'auto') {
      const budget = effort === 'none' ? 0 : (EFFORT_BUDGET_MAP[effort] || 2048);
      body.generationConfig.thinkingConfig = { thinkingBudget: budget };
    }
  } else {
    throw new Error(`Unsupported AI protocol: ${protocol}`);
  }

  return { endpoint, headers, body };
}

function extractToolCalls(protocol, data) {
  if (!data || typeof data !== 'object') return [];
  if (protocol === 'openai_responses') {
    const out = Array.isArray(data.output) ? data.output : [];
    return out
      .filter((item) => item && item.type === 'function_call' && item.name)
      .map((item) => ({
        id: item.call_id || item.id || `call_${Math.random().toString(16).slice(2)}`,
        name: item.name,
        args: safeJsonParse(item.arguments)
      }));
  }
  if (protocol === 'openai_chat') {
    const choice = Array.isArray(data.choices) ? data.choices[0] : null;
    const calls = choice && choice.message && Array.isArray(choice.message.tool_calls)
      ? choice.message.tool_calls
      : [];
    return calls
      .filter((tc) => tc && tc.function && tc.function.name)
      .map((tc) => ({
        id: tc.id || `call_${Math.random().toString(16).slice(2)}`,
        name: tc.function.name,
        args: safeJsonParse(tc.function.arguments)
      }));
  }
  if (protocol === 'anthropic') {
    const blocks = Array.isArray(data.content) ? data.content : [];
    return blocks
      .filter((b) => b && b.type === 'tool_use' && b.name)
      .map((b) => ({
        id: b.id || `toolu_${Math.random().toString(16).slice(2)}`,
        name: b.name,
        args: safeJsonParse(b.input)
      }));
  }
  if (protocol === 'gemini') {
    const cand = Array.isArray(data.candidates) ? data.candidates[0] : null;
    const parts = cand && cand.content && Array.isArray(cand.content.parts) ? cand.content.parts : [];
    return parts
      .filter((p) => p && p.functionCall && p.functionCall.name)
      .map((p, i) => ({
        id: `${p.functionCall.name}_${i}`,
        name: p.functionCall.name,
        args: safeJsonParse(p.functionCall.args)
      }));
  }
  return [];
}


function extractTextFromNonStream(protocol, data) {
  if (!data || typeof data !== 'object') return { text: '', outputTokens: null };
  if (protocol === 'openai_responses') {
    let text = '';
    if (typeof data.output_text === 'string') {
      text = data.output_text;
    } else if (Array.isArray(data.output)) {
      const parts = [];
      for (const item of data.output) {
        if (!item) continue;
        if (typeof item.text === 'string') parts.push(item.text);
        if (Array.isArray(item.content)) {
          for (const c of item.content) {
            if (c && (c.type === 'output_text' || c.type === 'text') && typeof c.text === 'string') {
              parts.push(c.text);
            }
          }
        }
      }
      text = parts.join('');
    }
    const outputTokens = data.usage && Number.isFinite(Number(data.usage.output_tokens))
      ? Number(data.usage.output_tokens)
      : null;
    return { text, outputTokens };
  }
  if (protocol === 'openai_chat') {
    const choice = Array.isArray(data.choices) ? data.choices[0] : null;
    const content = choice && choice.message ? choice.message.content : null;
    let text = '';
    if (typeof content === 'string') text = content;
    else if (Array.isArray(content)) {
      text = content.map((p) => (typeof p === 'string' ? p : (p && typeof p.text === 'string' ? p.text : ''))).join('');
    }
    const outputTokens = data.usage && Number.isFinite(Number(data.usage.completion_tokens))
      ? Number(data.usage.completion_tokens)
      : null;
    return { text, outputTokens };
  }
  if (protocol === 'anthropic') {
    const blocks = Array.isArray(data.content) ? data.content : [];
    const text = blocks.filter((b) => b && b.type === 'text' && typeof b.text === 'string').map((b) => b.text).join('');
    const outputTokens = data.usage && Number.isFinite(Number(data.usage.output_tokens))
      ? Number(data.usage.output_tokens)
      : null;
    return { text, outputTokens };
  }
  if (protocol === 'gemini') {
    const cand = Array.isArray(data.candidates) ? data.candidates[0] : null;
    const parts = cand && cand.content && Array.isArray(cand.content.parts) ? cand.content.parts : [];
    const text = parts.filter((p) => p && typeof p.text === 'string' && !p.thought).map((p) => p.text).join('');
    const outputTokens = data.usageMetadata && Number.isFinite(Number(data.usageMetadata.candidatesTokenCount))
      ? Number(data.usageMetadata.candidatesTokenCount)
      : null;
    return { text, outputTokens };
  }
  return { text: '', outputTokens: null };
}

function extractStreamEvent(protocol, payload) {
  let delta = '';
  let outputTokens = null;
  if (!payload || typeof payload !== 'object') return { delta, outputTokens };

  if (protocol === 'openai_responses') {
    if (payload.type === 'response.output_text.delta' && typeof payload.delta === 'string') {
      delta = payload.delta;
    } else if (payload.type === 'response.completed' && payload.response) {
      const u = payload.response.usage;
      if (u && Number.isFinite(Number(u.output_tokens))) outputTokens = Number(u.output_tokens);
    } else if (typeof payload.delta === 'string' && !payload.type) {
      delta = payload.delta;
    }
  } else if (protocol === 'openai_chat') {
    const choice = Array.isArray(payload.choices) ? payload.choices[0] : null;
    if (choice && choice.delta && typeof choice.delta.content === 'string') {
      delta = choice.delta.content;
    }
    if (payload.usage && Number.isFinite(Number(payload.usage.completion_tokens))) {
      outputTokens = Number(payload.usage.completion_tokens);
    }
  } else if (protocol === 'anthropic') {
    if (payload.type === 'content_block_delta' && payload.delta && payload.delta.type === 'text_delta' && typeof payload.delta.text === 'string') {
      delta = payload.delta.text;
    } else if (payload.type === 'message_delta' && payload.usage && Number.isFinite(Number(payload.usage.output_tokens))) {
      outputTokens = Number(payload.usage.output_tokens);
    }
  } else if (protocol === 'gemini') {
    const cand = Array.isArray(payload.candidates) ? payload.candidates[0] : null;
    const parts = cand && cand.content && Array.isArray(cand.content.parts) ? cand.content.parts : [];
    delta = parts.filter((p) => p && typeof p.text === 'string' && !p.thought).map((p) => p.text).join('');
    if (payload.usageMetadata && Number.isFinite(Number(payload.usageMetadata.candidatesTokenCount))) {
      outputTokens = Number(payload.usageMetadata.candidatesTokenCount);
    }
  }
  return { delta, outputTokens };
}

async function executeSingleRequest(options) {
  const { protocol, timeoutMs = 30000, stream = false } = options;
  const spec = buildRequestSpec({ ...options, stream });
  const startedAt = Date.now();
  const response = await fetch(spec.endpoint, {
    method: 'POST',
    headers: spec.headers,
    body: JSON.stringify(spec.body),
    signal: AbortSignal.timeout(timeoutMs)
  });

  if (!response.ok) {
    const errBody = await response.text().catch(() => '');
    const err = new Error(`HTTP ${response.status}: ${errBody.slice(0, 260)}`);
    err.status = response.status;
    err.endpoint = spec.endpoint;
    err.protocol = protocol;
    throw err;
  }

  const contentType = String(response.headers.get('content-type') || '').toLowerCase();
  if (!stream || !contentType.includes('text/event-stream') || !response.body) {
    const data = await response.json();
    const totalMs = Math.max(1, Date.now() - startedAt);
    const { text, outputTokens } = extractTextFromNonStream(protocol, data);
    const reply = cleanReplyText(text);
    const chars = Array.from(reply).length;
    const estTokens = outputTokens ?? Math.max(1, Math.round(chars * 0.7));
    const result = {
      ok: true,
      protocol,
      endpoint: spec.endpoint,
      streamed: false,
      reply,
      ttftMs: totalMs,
      totalMs,
      outputChars: chars,
      outputTokens,
      estimatedTokens: outputTokens === null,
      tokensPerSec: Number((estTokens / (totalMs / 1000)).toFixed(1)),
      charsPerSec: Number((chars / (totalMs / 1000)).toFixed(1))
    };
    if (options.includeRawData) result.rawData = data;
    return result;
  }

  const reader = response.body.getReader();
  const decoder = new TextDecoder('utf-8');
  let buffer = '';
  let rawText = '';
  let ttftMs = null;
  let outputTokens = null;

  const handleLine = (line) => {
    const trimmed = line.trim();
    if (!trimmed || !trimmed.startsWith('data:')) return;
    const dataStr = trimmed.slice(5).trim();
    if (!dataStr || dataStr === '[DONE]') return;
    let payload;
    try { payload = JSON.parse(dataStr); } catch { return; }
    const evt = extractStreamEvent(protocol, payload);
    if (evt.delta) {
      if (ttftMs === null) ttftMs = Math.max(1, Date.now() - startedAt);
      rawText += evt.delta;
    }
    if (evt.outputTokens !== null) outputTokens = evt.outputTokens;
  };

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    let idx;
    while ((idx = buffer.indexOf('\n')) !== -1) {
      const line = buffer.slice(0, idx);
      buffer = buffer.slice(idx + 1);
      handleLine(line);
    }
  }
  if (buffer.trim()) handleLine(buffer);

  const totalMs = Math.max(1, Date.now() - startedAt);
  if (ttftMs === null) ttftMs = totalMs;
  const reply = cleanReplyText(rawText);
  const chars = Array.from(reply).length;
  const genSeconds = Math.max(0.05, (totalMs - ttftMs > 30 ? totalMs - ttftMs : totalMs) / 1000);
  const estTokens = outputTokens ?? Math.max(1, Math.round(chars * 0.7));

  return {
    ok: true,
    protocol,
    endpoint: spec.endpoint,
    streamed: true,
    reply,
    ttftMs,
    totalMs,
    outputChars: chars,
    outputTokens,
    estimatedTokens: outputTokens === null,
    tokensPerSec: Number((estTokens / genSeconds).toFixed(1)),
    charsPerSec: Number((chars / genSeconds).toFixed(1))
  };
}

function buildInitialConversation(protocol, systemPrompt, messages) {
  if (protocol === 'openai_responses') {
    return messages.map((m) => ({
      role: m.role === 'assistant' ? 'assistant' : 'user',
      content: String(m.content || '')
    }));
  }
  if (protocol === 'openai_chat') {
    const arr = [];
    if (systemPrompt) arr.push({ role: 'system', content: systemPrompt });
    for (const m of messages) {
      arr.push({
        role: m.role === 'assistant' ? 'assistant' : 'user',
        content: String(m.content || '')
      });
    }
    return arr;
  }
  if (protocol === 'anthropic') {
    return messages.map((m) => ({
      role: m.role === 'assistant' ? 'assistant' : 'user',
      content: String(m.content || '')
    }));
  }
  if (protocol === 'gemini') {
    return messages.map((m) => ({
      role: m.role === 'assistant' ? 'model' : 'user',
      parts: [{ text: String(m.content || '') }]
    }));
  }
  return [];
}

function appendToolRound(protocol, conversation, rawResponseData, toolResults) {
  if (protocol === 'openai_responses') {
    const outItems = Array.isArray(rawResponseData.output) ? rawResponseData.output : [];
    const next = [...conversation, ...outItems];
    for (const tr of toolResults) {
      next.push({
        type: 'function_call_output',
        call_id: tr.id,
        output: String(tr.output || '')
      });
    }
    return next;
  }
  if (protocol === 'openai_chat') {
    const choice = Array.isArray(rawResponseData.choices) ? rawResponseData.choices[0] : null;
    const assistantMsg = choice && choice.message ? choice.message : { role: 'assistant', content: '' };
    const next = [...conversation, assistantMsg];
    for (const tr of toolResults) {
      next.push({
        role: 'tool',
        tool_call_id: tr.id,
        content: String(tr.output || '')
      });
    }
    return next;
  }
  if (protocol === 'anthropic') {
    const assistantContent = Array.isArray(rawResponseData.content) ? rawResponseData.content : [];
    const userBlocks = toolResults.map((tr) => ({
      type: 'tool_result',
      tool_use_id: tr.id,
      content: String(tr.output || '')
    }));
    return [
      ...conversation,
      { role: 'assistant', content: assistantContent },
      { role: 'user', content: userBlocks }
    ];
  }
  if (protocol === 'gemini') {
    const cand = Array.isArray(rawResponseData.candidates) ? rawResponseData.candidates[0] : null;
    const modelContent = cand && cand.content ? cand.content : { role: 'model', parts: [] };
    const responseParts = toolResults.map((tr) => ({
      functionResponse: {
        name: tr.name,
        response: { result: String(tr.output || '') }
      }
    }));
    return [
      ...conversation,
      modelContent,
      { role: 'user', parts: responseParts }
    ];
  }
  return conversation;
}

function isToolsUnsupportedError(error) {
  if (!error) return false;
  if (![400, 404, 422, 501].includes(error.status)) return false;
  return /tool|function|unsupported|not\s+supported|unknown\s+field|unrecognized/i.test(String(error.message || ''));
}

async function executeWithTools(options) {
  const {
    protocol,
    tools,
    onToolCall,
    firstRoundToolChoice = 'auto',
    maxToolRounds = 2,
    timeoutMs = 45000
  } = options;
  const deadline = Date.now() + timeoutMs;
  let conversation = buildInitialConversation(protocol, options.systemPrompt, options.messages || []);
  const toolLogs = [];

  for (let round = 0; round <= maxToolRounds; round += 1) {
    const remainingMs = Math.max(3000, deadline - Date.now());
    const allowToolsThisRound = round < maxToolRounds && Array.isArray(tools) && tools.length > 0;
    const roundToolChoice = round === 0 ? firstRoundToolChoice : 'auto';
    let res;
    try {
      res = await executeSingleRequest({
        ...options,
        protocol,
        stream: false,
        timeoutMs: remainingMs,
        rawConversation: conversation,
        tools: allowToolsThisRound ? tools : undefined,
        toolChoice: allowToolsThisRound ? roundToolChoice : undefined,
        includeRawData: true
      });
    } catch (error) {
      if (round === 0 && allowToolsThisRound && roundToolChoice !== 'auto' && error && [400, 422].includes(error.status) && /tool_choice|toolConfig/i.test(String(error.message || ''))) {
        res = await executeSingleRequest({
          ...options,
          protocol,
          stream: false,
          timeoutMs: Math.max(3000, deadline - Date.now()),
          rawConversation: conversation,
          tools,
          toolChoice: 'auto',
          includeRawData: true
        });
      } else {
        throw error;
      }
    }

    const calls = allowToolsThisRound ? extractToolCalls(protocol, res.rawData) : [];
    if (calls.length === 0 || typeof onToolCall !== 'function') {
      const { rawData, ...clean } = res;
      return { ...clean, toolCalls: toolLogs };
    }

    const toolResults = [];
    for (const call of calls.slice(0, 3)) {
      let output = '';
      try {
        output = await onToolCall(call.name, call.args);
      } catch (err) {
        output = `工具调用失败：${err && err.message ? err.message : String(err)}`;
      }
      toolLogs.push({ name: call.name, args: call.args });
      toolResults.push({ id: call.id, name: call.name, output: String(output || '') });
    }
    conversation = appendToolRound(protocol, conversation, res.rawData, toolResults);
  }

  throw new Error('AI API exceeded tool call rounds without final reply');
}

function shouldFallbackToChat(error) {
  if (!error) return false;
  if ([404, 405, 501].includes(error.status)) return true;
  if (error.status === 400 && /unsupported|unknown\s+endpoint|not\s+found|responses/i.test(String(error.message || ''))) {
    return true;
  }
  return false;
}

async function sendAiRequest(options) {
  const info = analyzeAiUrl(options.apiUrl);
  const requested = options.protocol && options.protocol !== 'auto'
    ? options.protocol
    : (info.detectedProtocol || 'openai_responses');

  const allowChatFallback = options.allowChatFallback !== undefined
    ? Boolean(options.allowChatFallback)
    : (options.protocol === 'auto' || !options.protocol || (requested === 'openai_responses' && info.kind !== 'full'));
  const useTools = !options.stream && Array.isArray(options.tools) && options.tools.length > 0 && typeof options.onToolCall === 'function';
  const forcedTool = useTools && Boolean(options.firstRoundToolChoice) && options.firstRoundToolChoice !== 'auto';
  const tryChatOnToolIssue = forcedTool && requested === 'openai_responses' && options.downgradeOnSilentToolIgnore !== false;
  const baseTimeoutMs = Number(options.timeoutMs) || 45000;
  const startedAt = Date.now();
  const remainingTimeout = () => Math.max(8000, baseTimeoutMs - (Date.now() - startedAt));

  const runner = (proto, extra = {}) => (
    useTools && !extra.disableTools
      ? executeWithTools({ ...options, ...extra, protocol: proto })
      : executeSingleRequest({ ...options, ...extra, protocol: proto, tools: undefined })
  );

  try {
    const res = await runner(requested);
    if (!res.reply) throw new Error('AI API 返回了空内容');

    const toolCallCount = Array.isArray(res.toolCalls) ? res.toolCalls.length : 0;
    if (tryChatOnToolIssue && toolCallCount === 0) {
      try {
        const chatRes = await runner('openai_chat', { timeoutMs: remainingTimeout() });
        const chatToolCount = Array.isArray(chatRes.toolCalls) ? chatRes.toolCalls.length : 0;
        if (chatRes.reply && chatToolCount > 0) {
          return {
            ...chatRes,
            fallbackUsed: 'openai_chat',
            toolDowngradedFrom: 'openai_responses',
            toolsUnsupported: false,
            toolsSilentIgnored: false
          };
        }
        return {
          ...res,
          fallbackUsed: null,
          toolsUnsupported: false,
          toolsSilentIgnored: true,
          toolDowngradeAttempted: true,
          toolDowngradeResult: 'silent_ignore'
        };
      } catch (chatErr) {
        return {
          ...res,
          fallbackUsed: null,
          toolsUnsupported: false,
          toolsSilentIgnored: true,
          toolDowngradeAttempted: true,
          toolDowngradeResult: isToolsUnsupportedError(chatErr) ? 'unsupported' : 'error',
          toolDowngradeError: chatErr && chatErr.message ? chatErr.message : String(chatErr)
        };
      }
    }

    return {
      ...res,
      fallbackUsed: null,
      toolsUnsupported: false,
      toolsSilentIgnored: forcedTool && toolCallCount === 0
    };
  } catch (error) {
    const canTryChatOnError = requested === 'openai_responses' && (
      (allowChatFallback && shouldFallbackToChat(error))
      || (tryChatOnToolIssue && isToolsUnsupportedError(error))
    );
    if (canTryChatOnError) {
      const downgradedForTools = useTools && isToolsUnsupportedError(error);
      try {
        const res = await runner('openai_chat', { timeoutMs: remainingTimeout() });
        if (!res.reply) throw new Error('AI API 返回了空内容');
        const chatToolCount = Array.isArray(res.toolCalls) ? res.toolCalls.length : 0;
        return {
          ...res,
          fallbackUsed: 'openai_chat',
          toolDowngradedFrom: downgradedForTools ? 'openai_responses' : null,
          toolsUnsupported: false,
          toolsSilentIgnored: forcedTool && chatToolCount === 0,
          toolDowngradeAttempted: downgradedForTools
        };
      } catch (chatErr) {
        if (useTools && isToolsUnsupportedError(chatErr)) {
          const err = new Error(chatErr.message);
          err.toolsUnsupported = true;
          err.protocol = 'openai_chat';
          throw err;
        }
        throw chatErr;
      }
    }
    if (useTools && isToolsUnsupportedError(error)) {
      const err = new Error(error.message);
      err.toolsUnsupported = true;
      err.protocol = requested;
      throw err;
    }
    throw error;
  }
}


function isValidPlayerName(name) {
  return /^\.?[A-Za-z0-9_]{2,16}$/.test(String(name || ''));
}

function extractPlayerNameFromSegment(segment) {
  const cleaned = String(segment || '')
    .replace(/\[[^\]]*\]/g, ' ')
    .replace(/\([^)]*\)/g, ' ')
    .replace(/[<>《》【】「」]/g, ' ')
    .trim();
  const tokens = cleaned.split(/\s+/).filter(Boolean);
  for (let i = tokens.length - 1; i >= 0; i -= 1) {
    const candidate = tokens[i].replace(/^[:：,，.]+|[:：,，.]+$/g, '');
    if (isValidPlayerName(candidate)) return candidate;
  }
  return null;
}

function parseIncomingWhisper(plainText, jsonMessage, botUsername, customRegex = null, extractChatTextFn = null) {
  const selfLower = String(botUsername || '').toLowerCase();
  const text = String(plainText || '').replace(/[\r\n]+/g, ' ').trim();
  if (!text && !jsonMessage) return null;

  const accept = (rawSender, rawContent) => {
    const sender = isValidPlayerName(rawSender) ? rawSender : extractPlayerNameFromSegment(rawSender);
    const content = String(rawContent || '').trim();
    if (!sender || !content) return null;
    if (selfLower && sender.toLowerCase() === selfLower) return null;
    if (/^(me|you|console|server|system|我|你|系统)$/i.test(sender)) return null;
    return { sender, content };
  };

  if (text && customRegex) {
    const re = customRegex instanceof RegExp ? customRegex : new RegExp(customRegex, 'i');
    const customMatch = text.match(re);
    if (customMatch && customMatch[1] && customMatch[2]) {
      const parsed = accept(customMatch[1], customMatch[2]);
      if (parsed) return parsed;
    }
  }

  if (jsonMessage && typeof jsonMessage === 'object') {
    const translateKey = jsonMessage.translate || (jsonMessage.json && jsonMessage.json.translate);
    const withArgs = jsonMessage.with || (jsonMessage.json && jsonMessage.json.with);
    if (translateKey === 'commands.message.display.outgoing') return null;
    if (translateKey === 'commands.message.display.incoming' && Array.isArray(withArgs) && withArgs.length >= 2) {
      const toText = (node) => (
        node && typeof node.toString === 'function' && node.toString() !== '[object Object]'
          ? node.toString()
          : (extractChatTextFn ? extractChatTextFn(node) : '')
      );
      const parsed = accept(toText(withArgs[0]), toText(withArgs[1]));
      if (parsed) return parsed;
    }
  }

  if (!text) return null;

  if (/^(?:you\s+whisper\s+to\s+|你悄悄地对|\[(?:me|you|我)\s*(?:->|→|»)\s*)/i.test(text)) {
    return null;
  }

  const targetAlternation = selfLower
    ? `(?:me|you|我|你|${escapeRegExp(botUsername)})`
    : '(?:me|you|我|你)';

  const patterns = [
    /^(.{1,48}?)\s+whispers(?:\s+to\s+you)?\s*[:：]\s*(.+)$/i,
    /^(.{1,48}?)\s*(?:悄悄地?对你说|对你悄悄说|私聊你|私信你)\s*[:：]\s*(.+)$/i,
    new RegExp(`^(?:\\[?(?:私聊|私信|密语|悄悄话|msg|pm|whisper)\\]?\\s*)?[\\[\\(]?(.{1,48}?)\\s*(?:->|→|»|-->)\\s*${targetAlternation}[\\]\\)]?\\s*[:：»>]?\\s*(.+)$`, 'i'),
    /^(?:\[?(?:私聊|私信|密语|msg|pm)\]?\s*)?(?:from|来自)\s+(.{1,48}?)\s*[:：»>]\s*(.+)$/i
  ];

  for (const pattern of patterns) {
    const match = text.match(pattern);
    if (match && match[1] && match[2]) {
      const parsed = accept(match[1], match[2]);
      if (parsed) return parsed;
    }
  }
  return null;
}

module.exports = {
  AI_PROTOCOLS,
  AI_REASONING_EFFORTS,
  AI_PROTOCOL_LABELS,
  maskSecret,
  normalizeUrlInput,
  analyzeAiUrl,
  buildEndpoint,
  detectAiProvider,
  executeWithTools,
  isToolsUnsupportedError,
  sendAiRequest,
  parseIncomingWhisper
};
