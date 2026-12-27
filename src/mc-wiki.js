'use strict';

const MC_WIKI_MODES = ['auto', 'pre_search', 'always', 'prefix', 'off'];
const MC_WIKI_MODE_LABELS = {
  auto: '自动（优先模型 Tool Calling 查 Wiki，不支持时自动降级/回退前置检索）',
  pre_search: '智能前置检索（仅 MC 问题直接查 Wiki，跳过 Tool Calling，推荐中转站使用）',
  always: '总是查询（每条私信均尝试检索 Wiki）',
  prefix: '仅前缀触发（私信以 wiki 开头，如 wiki 信标）',
  off: '关闭'
};

const DEFAULT_WIKI_BASE_URL = 'https://zh.minecraft.wiki';
const WIKI_USER_AGENT = 'minecraft-mineflayer-bot/1.0 (https://github.com/JamesHardene/minecraft-mineflayer-bot)';
const WIKI_CACHE_TTL_MS = 10 * 60 * 1000;
const WIKI_CACHE_MAX_SIZE = 120;
const wikiCache = new Map();

// Longer phrases first so e.g. "下半砖" matches before "半砖"
const MC_SLANG_ALIASES = [
  ['下半砖', '台阶'],
  ['上半砖', '台阶'],
  ['半砖', '台阶'],
  ['僵尸猪人', '僵尸猪灵'],
  ['猪人', '猪灵'],
  ['苦力怕', '爬行者'],
  ['jj怪', '爬行者'],
  ['小黑', '末影人'],
  ['小白', '骷髅'],
  ['地狱门', '下界传送门'],
  ['地狱岩', '下界岩'],
  ['地狱疣', '下界疣'],
  ['地狱', '下界'],
  ['铁巨人', '铁傀儡'],
  ['雪傀儡', '雪傀儡'],
  ['附魔台', '附魔台'],
  ['刷怪笼', '刷怪笼'],
  ['末影龙', '末影龙'],
  ['凋灵', '凋灵'],
  ['凋零', '凋灵'],
  ['红石块', '红石块'],
  ['红石粉', '红石粉'],
  ['红石火把', '红石火把'],
  ['红石中继器', '红石中继器'],
  ['红石比较器', '红石比较器'],
  ['粘性活塞', '黏性活塞'],
  ['黏性活塞', '黏性活塞'],
  ['灵魂沙', '灵魂沙'],
  ['灵魂土', '灵魂土'],
  ['岩浆块', '岩浆块'],
  ['黑曜石', '黑曜石'],
  ['萤石', '萤石'],
  ['海晶灯', '海晶灯'],
  ['潜影盒', '潜影盒'],
  ['潜影贝', '潜影贝'],
  ['下界合金', '下界合金'],
  ['锻造模板', '锻造模板'],
  ['试炼密室', '试炼密室'],
  ['不祥宝库', '宝库'],
  ['含水方块', '含水'],
  ['水方块', '含水']
];

// High-value MC terms used to pull discrete official Wiki titles out of natural Chinese sentences
const MC_KNOWN_TERMS = [
  '下界传送门', '红石中继器', '红石比较器', '黏性活塞', '锻造模板', '试炼密室',
  '僵尸猪灵', '下界合金', '末影人', '爬行者', '铁傀儡', '雪傀儡', '附魔台',
  '刷怪笼', '末影龙', '黑曜石', '海晶灯', '潜影盒', '潜影贝', '侦测器',
  '灵魂沙', '灵魂土', '岩浆块', '三叉戟', '下界岩', '下界疣', '红石块',
  '红石粉', '红石火把', '地毯', '台阶', '树叶', '含水', '信标', '鞘翅',
  '重锤', '宝库', '骷髅', '僵尸', '猪灵', '村民', '凋灵', '活塞',
  '漏斗', '红石', '钻石', '铁锭', '金锭', '绿宝石', '岩浆', '熔岩',
  '萤石', '火把', '水', '下界', '末地', '主世界', '附魔', '药水',
  '酿造', '交易', '神殿', '要塞', '遗迹', '群系', '光照', '亮度',
  '区块', '刷怪'
];

// Section focus keywords (kept separate from article title extraction so we jump to the right section)
const MC_FOCUS_KEYWORDS = [
  '瞬移', '传送', '合成', '配方', '获取', '获得', '掉落', '用途', '行为',
  '生成', '刷新', '繁殖', '驯服', '交易', '修复', '附魔', '魔咒', '激活',
  '放置', '破坏', '燃烧', '燃料', '伤害', '血量', '耐久', '红石', '光照',
  '亮度', '含水', '水', '地毯', '台阶', '树叶', '机制', '免疫', '弱点'
];

const CASUAL_ONLY_RE = /^(?:你好|您好|嗨|哈喽|早安?|晚安|午安|在吗|在不在|谢谢|感谢|好的|好呀|嗯+|哦+|哈哈+|嘿嘿|ok|hi|hello|hey|thanks|thx|gg|666)[!！?？。.~～\s]*$/i;
const MC_AUTO_TRIGGER_RE = /(?:wiki|minecraft|mc\b|怎么(?:合成|做|获得|获取|用|打|找|刷|去|激活|繁殖|驯服|修复|附魔|酿造|防|避免)|如何(?:合成|获得|获取|制作|使用|激活|防|避免)|合成(?:表|配方)?|配方|掉落|附魔|魔咒|药水|红石|指令|命令|生物|方块|物品|矿石?|村民|交易|遗迹|神殿|要塞|群系|下界|地狱|末地|信标|鞘翅|三叉戟|重锤|试炼|宝库|锻造|模板|刷怪|农场|伤害|血量|耐久|机制|版本|树叶|地毯|半砖|台阶|含水|小黑|小白|末影|爬行者|苦力怕|骷髅|僵尸|猪灵|傀儡|瞬移|传送|活塞|漏斗|侦测器|比较器|中继器|岩浆|熔岩|光照|亮度|区块|生成|刷新|可以吗|行不行|能不能|有用吗|会吗|避免|挡住|是什么|有什么用|作用|在哪|哪里|多少|java版?|基岩版?|1\.\d{1,2}|26\.\d)/i;

const MC_WIKI_TOOL_DEF = {
  name: 'search_minecraft_wiki',
  description: '检索中文 Minecraft Wiki (zh.minecraft.wiki) 获取准确的 Minecraft 游戏机制、方块、物品、生物、合成、版本改动等资料。遇到 MC 机制或俗称（如小黑=末影人、半砖=台阶、小白=骷髅）时，请转为官方中文词条名调用此工具核实后再回答。',
  parameters: {
    type: 'object',
    properties: {
      query: {
        type: 'string',
        description: '要搜索的中文 Minecraft Wiki 关键词或官方词条名，例如 "末影人"、"地毯"、"台阶"、"含水"、"信标"'
      }
    },
    required: ['query']
  }
};

function normalizeWikiBaseUrl(rawUrl) {
  let url = String(rawUrl || DEFAULT_WIKI_BASE_URL).trim();
  if (!url) url = DEFAULT_WIKI_BASE_URL;
  if (!/^https?:\/\//i.test(url)) url = `https://${url}`;
  return url.replace(/\/+$/, '').replace(/\/api\.php$/i, '');
}

function applyMcAliases(text) {
  let out = String(text || '');
  for (const [slang, official] of MC_SLANG_ALIASES) {
    const re = new RegExp(slang.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'gi');
    out = out.replace(re, ` ${official} `);
  }
  return out.replace(/\s{2,}/g, ' ').trim();
}

function cleanSearchQuery(raw) {
  const original = String(raw || '').replace(/[\r\n\t]+/g, ' ').trim();
  if (!original) return '';
  let cleaned = applyMcAliases(original)
    .replace(/^(?:请问|问一下|帮我查(?:一下|查)?|查(?:一下|查)?|我想知道|想知道|告诉我)\s*/g, '')
    .replace(/\b(?:minecraft|mc)\b/gi, ' ')
    .replace(/(?:怎么合成|如何合成|的?合成表|的?合成配方|怎么做|怎么获得|如何获得|怎么获取|如何获取|怎么制作|怎么用|怎么使用|怎么打|怎么找|怎么刷|怎么激活|怎么避免|能不能避免|能避免|可以避免|可以吗|行不行|能不能|有用吗|会不会|会吗|是什么|有什么用|有什么作用|在哪里|在哪|哪里有|多少钱|好不好用|上面吗|下面吗|铺一层|铺两层|铺双层|单层|双层|一层|两层)/g, ' ')
    .replace(/[？?！!。，,、；;：:"'“”‘’()（）\[\]【】]/g, ' ')
    .replace(/(?:啊|呢|吗|呀|吧|嘛|的)+$/g, '')
    .replace(/\s{2,}/g, ' ')
    .trim();
  if (!cleaned || cleaned.length < 1) cleaned = applyMcAliases(original);
  return cleaned.slice(0, 64);
}

function extractFocusKeywords(rawText) {
  const normalized = applyMcAliases(rawText);
  const found = [];
  for (const kw of MC_FOCUS_KEYWORDS) {
    if (normalized.includes(kw) && !found.includes(kw)) {
      found.push(kw);
    }
  }
  if (found.includes('瞬移') && !found.includes('传送')) found.push('传送');
  if (found.includes('传送') && !found.includes('瞬移')) found.push('瞬移');
  return found;
}

function extractSearchTerms(rawText) {
  const normalized = applyMcAliases(rawText);
  const hits = [];
  const sortedKnown = [...MC_KNOWN_TERMS].sort((a, b) => b.length - a.length);
  let remaining = normalized;
  for (const term of sortedKnown) {
    if (term.length < 2) continue;
    if (remaining.includes(term)) {
      hits.push(term);
      remaining = remaining.split(term).join(' ');
    }
  }

  const uniqueHits = Array.from(new Set(hits));
  if (uniqueHits.length > 0) {
    const priorityOrder = ['末影人', '爬行者', '骷髅', '僵尸', '猪灵', '铁傀儡', '村民', '末影龙', '凋灵', '信标', '鞘翅', '重锤', '三叉戟', '含水', '地毯', '台阶', '树叶'];
    uniqueHits.sort((a, b) => {
      const ia = priorityOrder.indexOf(a);
      const ib = priorityOrder.indexOf(b);
      if (ia !== -1 && ib !== -1) return ia - ib;
      if (ia !== -1) return -1;
      if (ib !== -1) return 1;
      return b.length - a.length;
    });
    return uniqueHits.slice(0, 3);
  }

  const cleaned = cleanSearchQuery(rawText);
  if (!cleaned) return [];
  return [cleaned];
}

function extractWikiQuery(rawMessage, mode = 'auto') {
  const normalizedMode = String(mode || 'auto').trim().toLowerCase();
  if (normalizedMode === 'off') return null;

  const text = String(rawMessage || '').replace(/[\r\n]+/g, ' ').trim();
  if (!text) return null;

  const prefixMatch = text.match(/^(?:查(?:一下|查)?\s*)?(?:mc\s*)?wiki[\s:：]+(.+)$/i);
  if (prefixMatch && prefixMatch[1]) {
    const q = cleanSearchQuery(prefixMatch[1]);
    return q ? { query: q, rawQuery: prefixMatch[1].trim(), reason: 'prefix' } : null;
  }

  if (normalizedMode === 'prefix') return null;
  if (normalizedMode === 'always') {
    const q = cleanSearchQuery(text);
    return q ? { query: q, rawQuery: text, reason: 'always' } : null;
  }

  if (CASUAL_ONLY_RE.test(text)) return null;
  if (MC_AUTO_TRIGGER_RE.test(text)) {
    const q = cleanSearchQuery(text);
    const reason = normalizedMode === 'pre_search' ? 'pre_search' : 'auto';
    return q ? { query: q, rawQuery: text, reason } : null;
  }
  return null;
}

function stripHtml(text) {
  return String(text || '')
    .replace(/<[^>]+>/g, '')
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/\s+/g, ' ')
    .trim();
}

function splitWikiSections(rawExtract) {
  const lines = String(rawExtract || '').split(/\r?\n/);
  const sections = [];
  let current = { heading: '', bodyLines: [] };
  const skipHeadingRe = /^={2,}\s*(?:历史|画廊|参考|参见|注释|外部链接|视频|成就|进度|导航|其他媒体|音效|数据值|你知道吗)\s*={2,}$/;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i].trim();
    if (!line) continue;
    if (/^={2,}.+={2,}$/.test(line)) {
      if (current.bodyLines.length > 0) sections.push(current);
      if (skipHeadingRe.test(line)) {
        if (/^==[^=]/.test(line)) {
          current = { heading: '', bodyLines: [] };
          break;
        }
        current = { heading: '', bodyLines: [], skip: true };
        continue;
      }
      current = { heading: line, bodyLines: [], skip: false };
      continue;
    }
    if (current.skip) continue;
    if (/^(?:Java版|基岩版|Java版与基岩版)[:：]?$/.test(line)) continue;
    current.bodyLines.push(line);
  }
  if (!current.skip && current.bodyLines.length > 0) {
    sections.push(current);
  }
  return sections.map((s) => ({
    heading: s.heading,
    body: s.bodyLines.join('\n').trim()
  })).filter((s) => s.body);
}

function extractRelevantWikiText(rawExtract, focusKeywords = [], maxChars = 950) {
  const sections = splitWikiSections(rawExtract);
  if (sections.length === 0) return '';

  const keywords = Array.isArray(focusKeywords) ? focusKeywords.filter(Boolean) : [];
  const intro = !sections[0].heading ? sections[0] : null;
  const bodySections = intro ? sections.slice(1) : sections;

  const picked = [];
  let used = 0;

  if (intro) {
    const introBudget = keywords.length > 0 && bodySections.length > 0
      ? Math.min(240, Math.floor(maxChars * 0.3))
      : maxChars;
    const text = intro.body.length > introBudget
      ? `${intro.body.slice(0, introBudget).trim()}…`
      : intro.body;
    picked.push(text);
    used += text.length + 2;
  }

  if (bodySections.length > 0 && used < maxChars - 80) {
    const scored = bodySections.map((sec, idx) => {
      let score = 0;
      const h = sec.heading || '';
      const b = sec.body || '';
      for (const kw of keywords) {
        if (h.includes(kw)) score += 30;
        if (b.includes(kw)) score += 10;
      }
      return { sec, idx, score };
    });

    const hasMatches = scored.some((s) => s.score > 0);
    const ordered = hasMatches
      ? scored.filter((s) => s.score > 0).sort((a, b) => (b.score - a.score) || (a.idx - b.idx))
      : scored;

    for (const entry of ordered) {
      const block = entry.sec.heading
        ? `${entry.sec.heading}\n${entry.sec.body}`
        : entry.sec.body;
      const remaining = maxChars - used;
      if (remaining < 80) break;
      if (block.length <= remaining) {
        picked.push(block);
        used += block.length + 2;
      } else {
        picked.push(`${block.slice(0, remaining).trim()}…`);
        used = maxChars;
        break;
      }
    }
  }

  return picked.join('\n\n').trim();
}

function rankSearchResults(results, query) {
  const qLower = String(query || '').toLowerCase();
  const wantsVersion = /(?:版本|更新|java|基岩|1\.\d|26\.\d)/i.test(qLower);
  const wantsTutorial = /教程|攻略|农场|刷怪塔/i.test(qLower);

  return results
    .map((item, idx) => {
      const title = String(item.title || '');
      const tLower = title.toLowerCase();
      let score = 100 - idx * 5;
      if (tLower === qLower) score += 150;
      else if (tLower.startsWith(qLower) || qLower.includes(tLower)) score += 60;
      if (!wantsVersion && /(?:版本概览|Java版|基岩版|携带版|原主机版|3DS版|Indev|Infdev|Alpha|Beta|\d+\.\d+)/i.test(title)) {
        score -= 90;
      }
      if (!wantsTutorial && /^教程\//.test(title)) {
        score -= 30;
      }
      if (title.includes('/')) score -= 15;
      return { item, score };
    })
    .sort((a, b) => b.score - a.score)
    .map((entry) => entry.item);
}

async function wikiApiFetch(baseUrl, params, timeoutMs = 5000) {
  const qs = new URLSearchParams({ format: 'json', formatversion: '2', ...params });
  const url = `${baseUrl}/api.php?${qs.toString()}`;
  const res = await fetch(url, {
    method: 'GET',
    headers: {
      Accept: 'application/json',
      'User-Agent': WIKI_USER_AGENT
    },
    signal: AbortSignal.timeout(timeoutMs)
  });
  if (!res.ok) {
    throw new Error(`Wiki API HTTP ${res.status}`);
  }
  return res.json();
}

function pruneCache(now) {
  for (const [k, v] of wikiCache.entries()) {
    if (now - v.cachedAt > WIKI_CACHE_TTL_MS) wikiCache.delete(k);
  }
  while (wikiCache.size > WIKI_CACHE_MAX_SIZE) {
    const firstKey = wikiCache.keys().next().value;
    if (firstKey !== undefined) wikiCache.delete(firstKey);
    else break;
  }
}

function formatWikiContext(pages, maxTotalChars = 1600) {
  if (!Array.isArray(pages) || pages.length === 0) return '';
  const blocks = [];
  let used = 0;
  for (const page of pages) {
    const body = page.extract || page.snippet || '';
    if (!body) continue;
    const header = `【Wiki词条：${page.title}】`;
    const budget = maxTotalChars - used - header.length - 4;
    if (budget < 80) break;
    const clipped = body.length > budget ? `${body.slice(0, budget).trim()}…` : body;
    const block = `${header}\n${clipped}`;
    blocks.push(block);
    used += block.length + 2;
  }
  return blocks.join('\n\n');
}

async function fetchSingleTermPage(baseUrl, term, focusKeywords, maxChars, timeoutMs) {
  try {
    const direct = await wikiApiFetch(baseUrl, {
      action: 'query',
      prop: 'extracts|info',
      inprop: 'url',
      explaintext: '1',
      redirects: '1',
      titles: term
    }, timeoutMs);
    const pageObj = direct && direct.query && Array.isArray(direct.query.pages)
      ? direct.query.pages[0]
      : null;
    if (pageObj && !pageObj.missing && pageObj.extract && pageObj.extract.trim().length > 20) {
      return {
        title: pageObj.title || term,
        url: pageObj.fullurl || `${baseUrl}/w/${encodeURIComponent(String(pageObj.title || term).replace(/ /g, '_'))}`,
        snippet: '',
        extract: extractRelevantWikiText(pageObj.extract, focusKeywords, maxChars)
      };
    }
  } catch {
    // Fall through to MediaWiki search
  }

  const searchData = await wikiApiFetch(baseUrl, {
    action: 'query',
    list: 'search',
    srnamespace: '0',
    srlimit: '6',
    srsearch: term
  }, timeoutMs);

  const rawResults = (searchData && searchData.query && Array.isArray(searchData.query.search))
    ? searchData.query.search
    : [];
  if (rawResults.length === 0) return null;

  const best = rankSearchResults(rawResults, term)[0];
  const snippet = stripHtml(best.snippet || '');
  const pageEntry = {
    title: best.title,
    url: `${baseUrl}/w/${encodeURIComponent(String(best.title).replace(/ /g, '_'))}`,
    snippet,
    extract: ''
  };
  try {
    const detail = await wikiApiFetch(baseUrl, {
      action: 'query',
      prop: 'extracts|info',
      inprop: 'url',
      explaintext: '1',
      redirects: '1',
      titles: best.title
    }, timeoutMs);
    const pageObj = detail && detail.query && Array.isArray(detail.query.pages)
      ? detail.query.pages[0]
      : null;
    if (pageObj) {
      if (pageObj.title) pageEntry.title = pageObj.title;
      if (pageObj.fullurl) pageEntry.url = pageObj.fullurl;
      if (pageObj.extract) {
        pageEntry.extract = extractRelevantWikiText(pageObj.extract, focusKeywords, maxChars);
      }
    }
  } catch {
    // Keep snippet fallback
  }
  return pageEntry;
}

async function searchMinecraftWiki(rawQuery, options = {}) {
  const raw = String(rawQuery || '').trim();
  if (!raw) return { ok: false, query: '', terms: [], pages: [], contextText: '', cached: false };

  const terms = extractSearchTerms(raw);
  const query = terms.join(' ') || cleanSearchQuery(raw);
  if (!query) return { ok: false, query: '', terms: [], pages: [], contextText: '', cached: false };

  const focusKeywords = Array.isArray(options.focusKeywords) && options.focusKeywords.length > 0
    ? options.focusKeywords
    : extractFocusKeywords(raw);
  const baseUrl = normalizeWikiBaseUrl(options.baseUrl || DEFAULT_WIKI_BASE_URL);
  const timeoutMs = Math.max(1500, Math.min(15000, Number(options.timeoutMs) || 5000));
  const maxPages = Math.max(1, Math.min(3, Number(options.maxPages) || Math.min(3, Math.max(1, terms.length))));
  const maxChars = Math.max(400, Math.min(2600, Number(options.maxChars) || 1600));

  const now = Date.now();
  pruneCache(now);
  const cacheKey = `${baseUrl}|${terms.join('|').toLowerCase()}|${focusKeywords.slice(0, 4).join(',')}|${maxPages}`;
  const hit = wikiCache.get(cacheKey);
  if (hit && now - hit.cachedAt <= WIKI_CACHE_TTL_MS) {
    if (typeof options.onLookup === 'function') options.onLookup(query, true);
    return { ...hit.data, cached: true };
  }

  const pages = [];
  const seenTitles = new Set();
  const targetTerms = terms.slice(0, maxPages);
  const perPageChars = targetTerms.length === 1
    ? Math.min(1200, maxChars)
    : (targetTerms.length === 2 ? Math.floor(maxChars * 0.55) : Math.floor(maxChars * 0.42));

  for (let i = 0; i < targetTerms.length; i += 1) {
    const term = targetTerms[i];
    if (typeof options.onLookup === 'function') options.onLookup(term, false);
    const budget = i === 0 ? Math.max(perPageChars, 650) : Math.max(320, Math.floor(perPageChars * 0.75));
    try {
      const page = await fetchSingleTermPage(baseUrl, term, focusKeywords, budget, timeoutMs);
      if (page && page.title && !seenTitles.has(page.title)) {
        seenTitles.add(page.title);
        pages.push(page);
      }
    } catch {
      // Continue trying remaining terms
    }
  }

  const contextText = formatWikiContext(pages, maxChars);
  const result = { ok: true, query, terms: targetTerms, focusKeywords, pages, contextText, cached: false };
  wikiCache.set(cacheKey, { cachedAt: Date.now(), data: result });
  return result;
}

module.exports = {
  MC_WIKI_MODES,
  MC_WIKI_MODE_LABELS,
  MC_WIKI_TOOL_DEF,
  DEFAULT_WIKI_BASE_URL,
  normalizeWikiBaseUrl,
  applyMcAliases,
  cleanSearchQuery,
  extractFocusKeywords,
  extractSearchTerms,
  extractRelevantWikiText,
  extractWikiQuery,
  searchMinecraftWiki
};
