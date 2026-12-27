'use strict';

const MC_WIKI_MODES = ['auto', 'always', 'prefix', 'off'];
const MC_WIKI_MODE_LABELS = {
  auto: '自动（优先模型 Tool Calling 查 Wiki，不支持时回退前置检索）',
  always: '总是查询（每条私信均尝试检索 Wiki）',
  prefix: '仅前缀触发（私信以 wiki 开头，如 wiki 信标）',
  off: '关闭'
};

const DEFAULT_WIKI_BASE_URL = 'https://zh.minecraft.wiki';
const WIKI_USER_AGENT = 'minecraft-mineflayer-bot/1.0 (https://github.com/JamesHardene/minecraft-mineflayer-bot)';
const WIKI_CACHE_TTL_MS = 10 * 60 * 1000;
const WIKI_CACHE_MAX_SIZE = 100;
const wikiCache = new Map();

const MC_SLANG_ALIASES = [
  ['小黑', '末影人'],
  ['小白', '骷髅'],
  ['苦力怕', '爬行者'],
  ['jj怪', '爬行者'],
  ['半砖', '台阶'],
  ['僵尸猪人', '僵尸猪灵'],
  ['猪人', '猪灵'],
  ['地狱门', '下界传送门'],
  ['地狱岩', '下界岩'],
  ['地狱疣', '下界疣'],
  ['地狱', '下界'],
  ['附魔台', '附魔台'],
  ['刷怪笼', '刷怪笼'],
  ['铁巨人', '铁傀儡'],
  ['瞬移', '传送']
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
    if (slang === official) continue;
    const re = new RegExp(slang.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'gi');
    out = out.replace(re, official);
  }
  return out;
}

function cleanSearchQuery(raw) {
  const original = String(raw || '').replace(/[\r\n\t]+/g, ' ').trim();
  if (!original) return '';
  let cleaned = applyMcAliases(original)
    .replace(/^(?:请问|问一下|帮我查(?:一下|查)?|查(?:一下|查)?|我想知道|想知道|告诉我)\s*/g, '')
    .replace(/\b(?:minecraft|mc)\b/gi, ' ')
    .replace(/(?:怎么合成|如何合成|的?合成表|的?合成配方|怎么做|怎么获得|如何获得|怎么获取|如何获取|怎么制作|怎么用|怎么使用|怎么打|怎么找|怎么刷|怎么激活|怎么避免|能不能避免|能避免|可以吗|行不行|能不能|有用吗|是什么|有什么用|有什么作用|在哪里|在哪|哪里有|多少钱|好不好用|上面吗|铺一层)/g, ' ')
    .replace(/[？?！!。，,、；;：:"'“”‘’()（）\[\]【】]/g, ' ')
    .replace(/(?:啊|呢|吗|呀|吧|嘛|的)+$/g, '')
    .replace(/\s{2,}/g, ' ')
    .trim();
  if (!cleaned || cleaned.length < 1) cleaned = applyMcAliases(original);
  return cleaned.slice(0, 64);
}

function extractWikiQuery(rawMessage, mode = 'auto') {
  const normalizedMode = String(mode || 'auto').trim().toLowerCase();
  if (normalizedMode === 'off') return null;

  const text = String(rawMessage || '').replace(/[\r\n]+/g, ' ').trim();
  if (!text) return null;

  const prefixMatch = text.match(/^(?:查(?:一下|查)?\s*)?(?:mc\s*)?wiki[\s:：]+(.+)$/i);
  if (prefixMatch && prefixMatch[1]) {
    const q = cleanSearchQuery(prefixMatch[1]);
    return q ? { query: q, reason: 'prefix' } : null;
  }

  if (normalizedMode === 'prefix') return null;
  if (normalizedMode === 'always') {
    const q = cleanSearchQuery(text);
    return q ? { query: q, reason: 'always' } : null;
  }

  if (CASUAL_ONLY_RE.test(text)) return null;
  if (MC_AUTO_TRIGGER_RE.test(text)) {
    const q = cleanSearchQuery(text);
    return q ? { query: q, reason: 'auto' } : null;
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

function cleanWikiExtract(rawExtract, maxChars = 900) {
  const lines = String(rawExtract || '').split(/\r?\n/);
  const filtered = [];
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i].trim();
    if (!line) continue;
    if (/^={2,}\s*(?:历史|画廊|参考|参见|注释|外部链接|视频|成就|进度|导航|其他媒体)\s*={2,}$/.test(line)) {
      break;
    }
    filtered.push(line);
  }
  const compact = [];
  for (let i = 0; i < filtered.length; i += 1) {
    const cur = filtered[i];
    const isHeading = /^={2,}.+={2,}$/.test(cur);
    if (isHeading) {
      let hasBody = false;
      for (let j = i + 1; j < filtered.length; j += 1) {
        if (/^={2,}.+={2,}$/.test(filtered[j])) break;
        if (!/^(?:Java版|基岩版|Java版与基岩版)[:：]?$/.test(filtered[j])) {
          hasBody = true;
          break;
        }
      }
      if (!hasBody) continue;
    }
    compact.push(cur);
  }
  const joined = compact.join('\n').trim();
  if (joined.length <= maxChars) return joined;
  return `${joined.slice(0, maxChars).trim()}…`;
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
      if (tLower === qLower) score += 120;
      else if (tLower.startsWith(qLower) || qLower.includes(tLower)) score += 60;
      if (!wantsVersion && /(?:版本概览|Java版|基岩版|携带版|原主机版|3DS版|Indev|Infdev|Alpha|Beta)/i.test(title)) {
        score -= 70;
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

function formatWikiContext(pages, maxTotalChars = 1500) {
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

async function searchMinecraftWiki(rawQuery, options = {}) {
  const query = cleanSearchQuery(rawQuery);
  if (!query) return { ok: false, query: '', pages: [], contextText: '', cached: false };

  const baseUrl = normalizeWikiBaseUrl(options.baseUrl || DEFAULT_WIKI_BASE_URL);
  const timeoutMs = Math.max(1500, Math.min(15000, Number(options.timeoutMs) || 5000));
  const maxPages = Math.max(1, Math.min(3, Number(options.maxPages) || 2));
  const maxChars = Math.max(300, Math.min(2400, Number(options.maxChars) || 1400));

  const now = Date.now();
  pruneCache(now);
  const cacheKey = `${baseUrl}|${query.toLowerCase()}|${maxPages}`;
  const hit = wikiCache.get(cacheKey);
  if (hit && now - hit.cachedAt <= WIKI_CACHE_TTL_MS) {
    return { ...hit.data, cached: true };
  }

  const searchData = await wikiApiFetch(baseUrl, {
    action: 'query',
    list: 'search',
    srnamespace: '0',
    srlimit: '6',
    srsearch: query
  }, timeoutMs);

  let rawResults = (searchData && searchData.query && Array.isArray(searchData.query.search))
    ? searchData.query.search
    : [];

  if (rawResults.length === 0 && query.includes(' ')) {
    const tokens = Array.from(new Set(query.split(/\s+/).filter((t) => t.length >= 2)))
      .sort((a, b) => b.length - a.length)
      .slice(0, 3);
    for (const token of tokens) {
      if (token === query) continue;
      const retryData = await wikiApiFetch(baseUrl, {
        action: 'query',
        list: 'search',
        srnamespace: '0',
        srlimit: '6',
        srsearch: token
      }, timeoutMs);
      const found = (retryData && retryData.query && Array.isArray(retryData.query.search))
        ? retryData.query.search
        : [];
      if (found.length > 0) {
        rawResults = found;
        break;
      }
    }
  }

  if (rawResults.length === 0) {
    const emptyRes = { ok: true, query, pages: [], contextText: '', cached: false };
    wikiCache.set(cacheKey, { cachedAt: Date.now(), data: emptyRes });
    return emptyRes;
  }

  const ranked = rankSearchResults(rawResults, query).slice(0, maxPages);
  const pages = [];

  for (let i = 0; i < ranked.length; i += 1) {
    const item = ranked[i];
    const snippet = stripHtml(item.snippet || '');
    const pageEntry = {
      title: item.title,
      url: `${baseUrl}/w/${encodeURIComponent(String(item.title).replace(/ /g, '_'))}`,
      snippet,
      extract: ''
    };
    try {
      const extractParams = {
        action: 'query',
        prop: 'extracts|info',
        inprop: 'url',
        explaintext: '1',
        redirects: '1',
        titles: item.title,
        exchars: i === 0 ? '1200' : '500'
      };
      if (i > 0) extractParams.exintro = '1';
      const detail = await wikiApiFetch(baseUrl, extractParams, timeoutMs);
      const pageObj = detail && detail.query && Array.isArray(detail.query.pages)
        ? detail.query.pages[0]
        : null;
      if (pageObj) {
        if (pageObj.title) pageEntry.title = pageObj.title;
        if (pageObj.fullurl) pageEntry.url = pageObj.fullurl;
        if (pageObj.extract) {
          pageEntry.extract = cleanWikiExtract(pageObj.extract, i === 0 ? 950 : 420);
        }
      }
    } catch {
      // Fall back to search snippet if extract fetch fails
    }
    pages.push(pageEntry);
  }

  const contextText = formatWikiContext(pages, maxChars);
  const result = { ok: true, query, pages, contextText, cached: false };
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
  extractWikiQuery,
  searchMinecraftWiki
};
