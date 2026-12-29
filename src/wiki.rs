use crate::config::{normalize_wiki_base_url, DEFAULT_WIKI_BASE_URL};
use anyhow::{anyhow, bail, Result};
use futures_util::stream::{FuturesUnordered, StreamExt};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const WIKI_USER_AGENT: &str =
    "minecraft-mineflayer-bot/2.0 (https://github.com/JamesHardene/minecraft-mineflayer-bot)";
const WIKI_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const WIKI_CACHE_MAX_SIZE: usize = 120;

pub fn wiki_mode_label(mode: &str) -> &'static str {
    match mode {
        "auto" => "自动（优先模型 Tool Calling 查 Wiki，不支持时自动降级/回退前置检索）",
        "pre_search" => "智能前置检索（仅 MC 问题直接查 Wiki，跳过 Tool Calling，推荐中转站使用）",
        "always" => "总是查询（每条私信均尝试检索 Wiki）",
        "prefix" => "仅前缀触发（私信以 wiki 开头，如 wiki 信标）",
        "off" => "关闭",
        _ => "自动",
    }
}

pub fn mc_wiki_tool_def() -> Value {
    json!({
        "name": "search_minecraft_wiki",
        "description": "检索中文 Minecraft Wiki (zh.minecraft.wiki) 获取准确的 Minecraft 游戏机制、方块、物品、生物、合成、版本改动等资料。遇到 MC 机制或俗称（如小黑=末影人、半砖=台阶、小白=骷髅）时，请转为官方中文词条名调用此工具核实后再回答。",
        "parameters": {
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "要搜索的中文 Minecraft Wiki 关键词或官方词条名，例如 \"末影人\"、\"地毯\"、\"台阶\"、\"含水\"、\"信标\""
                }
            },
            "required": ["query"]
        }
    })
}

const MC_SLANG_ALIASES: &[(&str, &str)] = &[
    ("下半砖", "台阶"),
    ("上半砖", "台阶"),
    ("半砖", "台阶"),
    ("僵尸猪人", "僵尸猪灵"),
    ("猪人", "猪灵"),
    ("苦力怕", "爬行者"),
    ("jj怪", "爬行者"),
    ("小黑", "末影人"),
    ("小白", "骷髅"),
    ("地狱门", "下界传送门"),
    ("地狱岩", "下界岩"),
    ("地狱疣", "下界疣"),
    ("地狱", "下界"),
    ("铁巨人", "铁傀儡"),
    ("雪傀儡", "雪傀儡"),
    ("附魔台", "附魔台"),
    ("刷怪笼", "刷怪笼"),
    ("末影龙", "末影龙"),
    ("凋灵", "凋灵"),
    ("凋零", "凋灵"),
    ("红石块", "红石块"),
    ("红石粉", "红石粉"),
    ("红石火把", "红石火把"),
    ("红石中继器", "红石中继器"),
    ("红石比较器", "红石比较器"),
    ("粘性活塞", "黏性活塞"),
    ("黏性活塞", "黏性活塞"),
    ("灵魂沙", "灵魂沙"),
    ("灵魂土", "灵魂土"),
    ("岩浆块", "岩浆块"),
    ("黑曜石", "黑曜石"),
    ("萤石", "萤石"),
    ("海晶灯", "海晶灯"),
    ("潜影盒", "潜影盒"),
    ("潜影贝", "潜影贝"),
    ("下界合金", "下界合金"),
    ("锻造模板", "锻造模板"),
    ("试炼密室", "试炼密室"),
    ("不祥宝库", "宝库"),
    ("含水方块", "含水"),
    ("水方块", "含水"),
];

const MC_KNOWN_TERMS: &[&str] = &[
    "下界传送门", "红石中继器", "红石比较器", "黏性活塞", "锻造模板", "试炼密室",
    "僵尸猪灵", "下界合金", "末影人", "爬行者", "铁傀儡", "雪傀儡", "附魔台",
    "刷怪笼", "末影龙", "黑曜石", "海晶灯", "潜影盒", "潜影贝", "侦测器",
    "灵魂沙", "灵魂土", "岩浆块", "三叉戟", "下界岩", "下界疣", "红石块",
    "红石粉", "红石火把", "地毯", "台阶", "树叶", "含水", "信标", "鞘翅",
    "重锤", "宝库", "骷髅", "僵尸", "猪灵", "村民", "凋灵", "活塞",
    "漏斗", "红石", "钻石", "铁锭", "金锭", "绿宝石", "岩浆", "熔岩",
    "萤石", "火把", "水", "下界", "末地", "主世界", "附魔", "药水",
    "酿造", "交易", "神殿", "要塞", "遗迹", "群系", "光照", "亮度",
    "区块", "刷怪",
];

const MC_FOCUS_KEYWORDS: &[&str] = &[
    "瞬移", "传送", "合成", "配方", "获取", "获得", "掉落", "用途", "行为",
    "生成", "刷新", "繁殖", "驯服", "交易", "修复", "附魔", "魔咒", "激活",
    "放置", "破坏", "燃烧", "燃料", "伤害", "血量", "耐久", "红石", "光照",
    "亮度", "含水", "水", "地毯", "台阶", "树叶", "机制", "免疫", "弱点",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WikiPage {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub extract: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiSearchResult {
    pub ok: bool,
    pub query: String,
    pub terms: Vec<String>,
    pub focus_keywords: Vec<String>,
    pub pages: Vec<WikiPage>,
    pub context_text: String,
    pub cached: bool,
}

#[derive(Debug, Clone)]
pub struct WikiIntent {
    pub query: String,
    pub raw_query: String,
    pub reason: &'static str,
}

struct CacheEntry {
    cached_at: Instant,
    data: WikiSearchResult,
}

fn wiki_cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn shared_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(WIKI_USER_AGENT)
            .pool_max_idle_per_host(4)
            .build()
            .expect("failed to build reqwest client")
    })
}

pub fn apply_mc_aliases(text: &str) -> String {
    let mut out = text.to_string();
    static RULES: OnceLock<Vec<(Regex, String)>> = OnceLock::new();
    for (re, replacement) in RULES.get_or_init(|| MC_SLANG_ALIASES.iter().map(|(slang, official)| {
        (Regex::new(&format!("(?i){}", regex::escape(slang))).unwrap(), format!(" {} ", official))
    }).collect()) {
        if let std::borrow::Cow::Owned(updated) = re.replace_all(&out, replacement.as_str()) {
            out = updated;
        }
    }
    collapse_spaces(&out)
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn clean_search_query(raw: &str) -> String {
    let original = collapse_spaces(&raw.replace(['\r', '\n', '\t'], " "));
    if original.is_empty() {
        return String::new();
    }
    static RE_LEAD: OnceLock<Regex> = OnceLock::new();
    static RE_MC: OnceLock<Regex> = OnceLock::new();
    static RE_NOISE: OnceLock<Regex> = OnceLock::new();
    static RE_PUNCT: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL: OnceLock<Regex> = OnceLock::new();

    let re_lead = RE_LEAD.get_or_init(|| {
        Regex::new(r"^(?:请问|问一下|帮我查(?:一下|查)?|查(?:一下|查)?|我想知道|想知道|告诉我)\s*")
            .unwrap()
    });
    let re_mc = RE_MC.get_or_init(|| Regex::new(r"(?i)\b(?:minecraft|mc)\b").unwrap());
    let re_noise = RE_NOISE.get_or_init(|| {
        Regex::new(r"(?:怎么合成|如何合成|的?合成表|的?合成配方|怎么做|怎么获得|如何获得|怎么获取|如何获取|怎么制作|怎么用|怎么使用|怎么打|怎么找|怎么刷|怎么激活|怎么避免|能不能避免|能避免|可以避免|可以吗|行不行|能不能|有用吗|会不会|会吗|是什么|有什么用|有什么作用|在哪里|在哪|哪里有|多少钱|好不好用|上面吗|下面吗|铺一层|铺两层|铺双层|单层|双层|一层|两层)").unwrap()
    });
    let re_punct = RE_PUNCT.get_or_init(|| {
        Regex::new(r#"[？?！!。，,、；;：:"'“”‘’()（）\[\]【】]"#).unwrap()
    });
    let re_trail = RE_TRAIL.get_or_init(|| Regex::new(r"(?:啊|呢|吗|呀|吧|嘛|的)+$").unwrap());

    let aliased = apply_mc_aliases(&original);
    let s = re_lead.replace_all(&aliased, "");
    let s = re_mc.replace_all(&s, " ");
    let s = re_noise.replace_all(&s, " ");
    let s = re_punct.replace_all(&s, " ");
    let s = re_trail.replace_all(&s, "");
    let mut cleaned = collapse_spaces(&s);
    if cleaned.is_empty() {
        cleaned = aliased;
    }
    cleaned.chars().take(64).collect()
}

pub fn extract_focus_keywords(raw_text: &str) -> Vec<String> {
    let normalized = apply_mc_aliases(raw_text);
    let mut found = Vec::new();
    for &kw in MC_FOCUS_KEYWORDS {
        if normalized.contains(kw) && !found.iter().any(|x| x == kw) {
            found.push(kw.to_string());
        }
    }
    if found.iter().any(|x| x == "瞬移") && !found.iter().any(|x| x == "传送") {
        found.push("传送".to_string());
    }
    if found.iter().any(|x| x == "传送") && !found.iter().any(|x| x == "瞬移") {
        found.push("瞬移".to_string());
    }
    found
}

pub fn extract_search_terms(raw_text: &str) -> Vec<String> {
    let normalized = apply_mc_aliases(raw_text);
    let mut sorted_known: Vec<&str> = MC_KNOWN_TERMS.to_vec();
    sorted_known.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));

    let mut remaining = normalized;
    let mut hits: Vec<String> = Vec::new();
    for term in sorted_known {
        if term.chars().count() < 2 {
            continue;
        }
        if remaining.contains(term) {
            if !hits.iter().any(|h| h == term) {
                hits.push(term.to_string());
            }
            remaining = remaining.replace(term, " ");
        }
    }

    if !hits.is_empty() {
        const PRIORITY: &[&str] = &[
            "末影人", "爬行者", "骷髅", "僵尸", "猪灵", "铁傀儡", "村民", "末影龙", "凋灵",
            "信标", "鞘翅", "重锤", "三叉戟", "含水", "地毯", "台阶", "树叶",
        ];
        hits.sort_by(|a, b| {
            let ia = PRIORITY.iter().position(|&x| x == a.as_str());
            let ib = PRIORITY.iter().position(|&x| x == b.as_str());
            match (ia, ib) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => b.chars().count().cmp(&a.chars().count()),
            }
        });
        hits.truncate(3);
        return hits;
    }

    let cleaned = clean_search_query(raw_text);
    if cleaned.is_empty() {
        Vec::new()
    } else {
        vec![cleaned]
    }
}

pub fn extract_wiki_query(raw_message: &str, mode: &str) -> Option<WikiIntent> {
    let norm_mode = mode.trim().to_ascii_lowercase();
    if norm_mode == "off" {
        return None;
    }
    let text = collapse_spaces(&raw_message.replace(['\r', '\n'], " "));
    if text.is_empty() {
        return None;
    }

    static RE_PREFIX: OnceLock<Regex> = OnceLock::new();
    static RE_CASUAL: OnceLock<Regex> = OnceLock::new();
    static RE_AUTO: OnceLock<Regex> = OnceLock::new();

    let re_prefix = RE_PREFIX.get_or_init(|| {
        Regex::new(r"(?i)^(?:查(?:一下|查)?\s*)?(?:mc\s*)?wiki[\s:：]+(.+)$").unwrap()
    });
    if let Some(cap) = re_prefix.captures(&text) {
        let raw_q = cap.get(1)?.as_str().trim().to_string();
        let q = clean_search_query(&raw_q);
        if !q.is_empty() {
            return Some(WikiIntent {
                query: q,
                raw_query: raw_q,
                reason: "prefix",
            });
        }
        return None;
    }

    if norm_mode == "prefix" {
        return None;
    }
    if norm_mode == "always" {
        let q = clean_search_query(&text);
        if !q.is_empty() {
            return Some(WikiIntent {
                query: q,
                raw_query: text,
                reason: "always",
            });
        }
        return None;
    }

    let re_casual = RE_CASUAL.get_or_init(|| {
        Regex::new(r"(?i)^(?:你好|您好|嗨|哈喽|早安?|晚安|午安|在吗|在不在|谢谢|感谢|好的|好呀|嗯+|哦+|哈哈+|嘿嘿|ok|hi|hello|hey|thanks|thx|gg|666)[!！?？。.~～\s]*$").unwrap()
    });
    if re_casual.is_match(&text) {
        return None;
    }

    let re_auto = RE_AUTO.get_or_init(|| {
        Regex::new(r"(?i)(?:wiki|minecraft|mc\b|怎么(?:合成|做|获得|获取|用|打|找|刷|去|激活|繁殖|驯服|修复|附魔|酿造|防|避免)|如何(?:合成|获得|获取|制作|使用|激活|防|避免)|合成(?:表|配方)?|配方|掉落|附魔|魔咒|药水|红石|指令|命令|生物|方块|物品|矿石?|村民|交易|遗迹|神殿|要塞|群系|下界|地狱|末地|信标|鞘翅|三叉戟|重锤|试炼|宝库|锻造|模板|刷怪|农场|伤害|血量|耐久|机制|版本|树叶|地毯|半砖|台阶|含水|小黑|小白|末影|爬行者|苦力怕|骷髅|僵尸|猪灵|傀儡|瞬移|传送|活塞|漏斗|侦测器|比较器|中继器|岩浆|熔岩|光照|亮度|区块|生成|刷新|可以吗|行不行|能不能|有用吗|会吗|避免|挡住|是什么|有什么用|作用|在哪|哪里|多少|java版?|基岩版?|1\.\d{1,2}|26\.\d)").unwrap()
    });

    if re_auto.is_match(&text) {
        let q = clean_search_query(&text);
        if !q.is_empty() {
            let reason = if norm_mode == "pre_search" {
                "pre_search"
            } else {
                "auto"
            };
            return Some(WikiIntent {
                query: q,
                raw_query: text,
                reason,
            });
        }
    }
    None
}

fn strip_html(text: &str) -> String {
    static RE_TAG: OnceLock<Regex> = OnceLock::new();
    let re = RE_TAG.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
    let no_tags = re.replace_all(text, "");
    let unescaped = no_tags
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    collapse_spaces(&unescaped)
}

struct WikiSection {
    heading: String,
    body: String,
}

fn split_wiki_sections(raw_extract: &str) -> Vec<WikiSection> {
    static RE_HEADING: OnceLock<Regex> = OnceLock::new();
    static RE_SKIP: OnceLock<Regex> = OnceLock::new();
    static RE_H2: OnceLock<Regex> = OnceLock::new();
    static RE_EDITION: OnceLock<Regex> = OnceLock::new();

    let re_heading = RE_HEADING.get_or_init(|| Regex::new(r"^={2,}.+={2,}$").unwrap());
    let re_skip = RE_SKIP.get_or_init(|| {
        Regex::new(r"^={2,}\s*(?:历史|画廊|参考|参见|注释|外部链接|视频|成就|进度|导航|其他媒体|音效|数据值|你知道吗)\s*={2,}$").unwrap()
    });
    let re_h2 = RE_H2.get_or_init(|| Regex::new(r"^==[^=]").unwrap());
    let re_edition =
        RE_EDITION.get_or_init(|| Regex::new(r"^(?:Java版|基岩版|Java版与基岩版)[:：]?$").unwrap());

    let mut sections: Vec<WikiSection> = Vec::new();
    let mut heading = String::new();
    let mut body_lines: Vec<String> = Vec::new();
    let mut skip = false;

    for raw_line in raw_extract.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if re_heading.is_match(line) {
            if !skip && !body_lines.is_empty() {
                sections.push(WikiSection {
                    heading: heading.clone(),
                    body: body_lines.join("\n").trim().to_string(),
                });
            }
            if re_skip.is_match(line) {
                if re_h2.is_match(line) {
                    heading.clear();
                    body_lines.clear();
                    skip = true;
                    break;
                }
                heading.clear();
                body_lines.clear();
                skip = true;
                continue;
            }
            heading = line.to_string();
            body_lines.clear();
            skip = false;
            continue;
        }
        if skip || re_edition.is_match(line) {
            continue;
        }
        body_lines.push(line.to_string());
    }
    if !skip && !body_lines.is_empty() {
        sections.push(WikiSection {
            heading,
            body: body_lines.join("\n").trim().to_string(),
        });
    }
    sections
        .into_iter()
        .filter(|s| !s.body.is_empty())
        .collect()
}

fn clip_chars(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        let prefix: String = chars[..max_chars].iter().collect();
        format!("{}…", prefix.trim())
    }
}

pub fn extract_relevant_wiki_text(
    raw_extract: &str,
    focus_keywords: &[String],
    max_chars: usize,
) -> String {
    let sections = split_wiki_sections(raw_extract);
    if sections.is_empty() {
        return String::new();
    }

    let (intro, body_sections) = if sections[0].heading.is_empty() {
        (Some(&sections[0]), &sections[1..])
    } else {
        (None, &sections[..])
    };

    let mut picked: Vec<String> = Vec::new();
    let mut used: usize = 0;

    if let Some(intro_sec) = intro {
        let intro_budget = if !focus_keywords.is_empty() && !body_sections.is_empty() {
            240.min((max_chars * 3) / 10)
        } else {
            max_chars
        };
        let text = clip_chars(&intro_sec.body, intro_budget);
        used += text.chars().count() + 2;
        picked.push(text);
    }

    if !body_sections.is_empty() && used + 80 < max_chars {
        let mut scored: Vec<(usize, i32, &WikiSection)> = body_sections
            .iter()
            .enumerate()
            .map(|(idx, sec)| {
                let mut score = 0i32;
                for kw in focus_keywords {
                    if kw.is_empty() {
                        continue;
                    }
                    if sec.heading.contains(kw.as_str()) {
                        score += 30;
                    }
                    if sec.body.contains(kw.as_str()) {
                        score += 10;
                    }
                }
                (idx, score, sec)
            })
            .collect();

        let has_matches = scored.iter().any(|(_, sc, _)| *sc > 0);
        if has_matches {
            scored.retain(|(_, sc, _)| *sc > 0);
            scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        }

        for (_, _, sec) in scored {
            let block = if sec.heading.is_empty() {
                sec.body.clone()
            } else {
                format!("{}\n{}", sec.heading, sec.body)
            };
            let remaining = max_chars.saturating_sub(used);
            if remaining < 80 {
                break;
            }
            let block_len = block.chars().count();
            if block_len <= remaining {
                used += block_len + 2;
                picked.push(block);
            } else {
                picked.push(clip_chars(&block, remaining));
                break;
            }
        }
    }

    picked.join("\n\n").trim().to_string()
}

fn rank_search_results<'a>(results: &'a [Value], query: &str) -> Vec<&'a Value> {
    let q_lower = query.to_lowercase();
    static RE_VER_Q: OnceLock<Regex> = OnceLock::new();
    static RE_TUT_Q: OnceLock<Regex> = OnceLock::new();
    static RE_VER_T: OnceLock<Regex> = OnceLock::new();

    let wants_version = RE_VER_Q
        .get_or_init(|| Regex::new(r"(?i)(?:版本|更新|java|基岩|1\.\d|26\.\d)").unwrap())
        .is_match(&q_lower);
    let wants_tutorial = RE_TUT_Q
        .get_or_init(|| Regex::new(r"教程|攻略|农场|刷怪塔").unwrap())
        .is_match(&q_lower);
    let re_ver_title = RE_VER_T.get_or_init(|| {
        Regex::new(r"(?i)(?:版本概览|Java版|基岩版|携带版|原主机版|3DS版|Indev|Infdev|Alpha|Beta|\d+\.\d+)").unwrap()
    });

    let mut scored: Vec<(i32, &Value)> = results
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let title = item.get("title").and_then(Value::as_str).unwrap_or("");
            let t_lower = title.to_lowercase();
            let mut score = 100 - (idx as i32) * 5;
            if t_lower == q_lower {
                score += 150;
            } else if t_lower.starts_with(&q_lower) || q_lower.contains(&t_lower) {
                score += 60;
            }
            if !wants_version && re_ver_title.is_match(title) {
                score -= 90;
            }
            if !wants_tutorial && title.starts_with("教程/") {
                score -= 30;
            }
            if title.contains('/') {
                score -= 15;
            }
            (score, item)
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().map(|(_, item)| item).collect()
}

// Cache the source response before selecting excerpts for a specific question.
type SourceCell = Arc<tokio::sync::OnceCell<(Instant, Result<Arc<Value>, String>)>>;
static SOURCE_HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SOURCE_FETCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn cache_counts() -> (u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (SOURCE_HITS.load(Relaxed), SOURCE_FETCHES.load(Relaxed))
}

async fn wiki_api_fetch(base_url: &str, params: &[(&str, &str)], timeout_ms: u64) -> Result<Arc<Value>> {
    let mut url = url::Url::parse(&format!("{}/api.php", base_url))
        .map_err(|e| anyhow!("invalid wiki base url: {}", e))?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("format", "json");
        qp.append_pair("formatversion", "2");
        for &(k, v) in params {
            qp.append_pair(k, v);
        }
    }
    static SOURCES: OnceLock<Mutex<HashMap<String, SourceCell>>> = OnceLock::new();
    let key = url.to_string();
    let cell = {
        let mut entries = SOURCES.get_or_init(Default::default).lock().unwrap();
        entries.retain(|_, cell| match cell.get() {
            None => Arc::strong_count(cell) > 1,
            Some((at, result)) => at.elapsed() < if result.is_ok() { WIKI_CACHE_TTL } else { Duration::from_secs(5) },
        });
        if entries.len() >= 32 && !entries.contains_key(&key) {
            if let Some(oldest) = entries.iter().filter_map(|(k,c)| c.get().map(|v| (k.clone(),v.0))).min_by_key(|v| v.1) {
                entries.remove(&oldest.0);
            }
        }
        if entries.len() >= 32 && !entries.contains_key(&key) {
            SourceCell::default()
        } else {
            entries.entry(key).or_default().clone()
        }
    };
    let mut fetched = false;
    let (_, result) = cell.get_or_init(|| async {
        fetched = true;
        SOURCE_FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let value = fetch_source(url, timeout_ms).await.map(Arc::new).map_err(|e| e.to_string());
        (Instant::now(), value)
    }).await;
    if !fetched { SOURCE_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
    result.clone().map_err(|e| anyhow!(e))
}

async fn fetch_source(url: url::Url, timeout_ms: u64) -> Result<Value> {
    let res = shared_http_client()
        .get(url)
        .header("Accept", "application/json")
        .timeout(Duration::from_millis(timeout_ms))
        .send()
        .await.map_err(|e| anyhow!("Wiki API {}", crate::ai::transport_reason(&e)))?;
    let status = res.status();
    let payload = res.json::<Value>().await;
    let error = payload.as_ref().ok().and_then(|data| data.get("error")).filter(|value| !value.is_null());
    if let Some(error) = error {
        let detail = ["info", "message", "code"].iter()
            .filter_map(|field| error.get(field).and_then(Value::as_str))
            .map(str::trim).find(|text| !text.is_empty())
            .map(|text| if text.len() <= 8192 { text } else { "服务商说明过长，已省略。" });
        bail!("Wiki API HTTP {}，MediaWiki 返回错误{}", status.as_u16(),
            detail.map(|detail| format!("：{detail}")).unwrap_or_default());
    }
    if !status.is_success() {
        bail!("Wiki API HTTP {status}");
    }
    payload.map_err(|e| anyhow!("Wiki API {}", crate::ai::transport_reason(&e)))
}

fn encode_wiki_title_url(base_url: &str, title: &str) -> String {
    let replaced = title.replace(' ', "_");
    let encoded: String = url::form_urlencoded::byte_serialize(replaced.as_bytes()).collect();
    format!("{}/w/{}", base_url, encoded)
}

pub(crate) async fn fetch_single_term_page(
    base_url: &str,
    term: &str,
    focus_keywords: &[String],
    max_chars: usize,
    timeout_ms: u64,
) -> Result<Option<WikiPage>> {
    // 1. Direct exact title lookup
    if let Ok(direct) = wiki_api_fetch(
        base_url,
        &[
            ("action", "query"),
            ("prop", "extracts|info"),
            ("inprop", "url"),
            ("explaintext", "1"),
            ("redirects", "1"),
            ("titles", term),
        ],
        timeout_ms,
    )
    .await
    {
        if let Some(page_obj) = direct
            .get("query")
            .and_then(|q| q.get("pages"))
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
        {
            let missing = page_obj
                .get("missing")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let extract = page_obj
                .get("extract")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !missing && extract.trim().chars().count() > 20 {
                let title = page_obj
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(term)
                    .to_string();
                let full_url = page_obj
                    .get("fullurl")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or_else(|| encode_wiki_title_url(base_url, &title));
                return Ok(Some(WikiPage {
                    title,
                    url: full_url,
                    snippet: String::new(),
                    extract: extract_relevant_wiki_text(extract, focus_keywords, max_chars),
                }));
            }
        }
    }

    // 2. MediaWiki search fallback
    let search_data = wiki_api_fetch(
        base_url,
        &[
            ("action", "query"),
            ("list", "search"),
            ("srnamespace", "0"),
            ("srlimit", "6"),
            ("srsearch", term),
        ],
        timeout_ms,
    )
    .await?;

    let raw_results = search_data
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if raw_results.is_empty() {
        return Ok(None);
    }

    let ranked = rank_search_results(&raw_results, term);
    let best = ranked[0];
    let best_title = best
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(term)
        .to_string();
    let snippet = strip_html(best.get("snippet").and_then(Value::as_str).unwrap_or(""));

    let mut page_entry = WikiPage {
        title: best_title.clone(),
        url: encode_wiki_title_url(base_url, &best_title),
        snippet,
        extract: String::new(),
    };

    if let Ok(detail) = wiki_api_fetch(
        base_url,
        &[
            ("action", "query"),
            ("prop", "extracts|info"),
            ("inprop", "url"),
            ("explaintext", "1"),
            ("redirects", "1"),
            ("titles", &best_title),
        ],
        timeout_ms,
    )
    .await
    {
        if let Some(page_obj) = detail
            .get("query")
            .and_then(|q| q.get("pages"))
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
        {
            if let Some(t) = page_obj.get("title").and_then(Value::as_str) {
                page_entry.title = t.to_string();
            }
            if let Some(u) = page_obj.get("fullurl").and_then(Value::as_str) {
                page_entry.url = u.to_string();
            }
            if let Some(ex) = page_obj.get("extract").and_then(Value::as_str) {
                page_entry.extract = extract_relevant_wiki_text(ex, focus_keywords, max_chars);
            }
        }
    }

    Ok(Some(page_entry))
}

fn format_wiki_context(pages: &[WikiPage], max_total_chars: usize) -> String {
    if pages.is_empty() {
        return String::new();
    }
    let mut blocks = Vec::new();
    let mut used = 0usize;
    for page in pages {
        let body = if !page.extract.is_empty() {
            page.extract.as_str()
        } else {
            page.snippet.as_str()
        };
        if body.is_empty() {
            continue;
        }
        let header = format!("【Wiki词条：{}】", page.title);
        let overhead = used + header.chars().count() + 4;
        if overhead + 80 > max_total_chars {
            break;
        }
        let budget = max_total_chars - overhead;
        let clipped = clip_chars(body, budget);
        let block = format!("{}\n{}", header, clipped);
        used += block.chars().count() + 2;
        blocks.push(block);
    }
    blocks.join("\n\n")
}

pub struct WikiSearchOptions<'a> {
    pub base_url: &'a str,
    pub timeout_ms: u64,
    pub focus_keywords: Option<Vec<String>>,
    pub max_pages: Option<usize>,
    pub max_chars: Option<usize>,
}

impl<'a> Default for WikiSearchOptions<'a> {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_WIKI_BASE_URL,
            timeout_ms: 5000,
            focus_keywords: None,
            max_pages: None,
            max_chars: None,
        }
    }
}

/// Search Chinese Minecraft Wiki concurrently across extracted terms, with 10-minute TTL cache.
pub async fn search_minecraft_wiki<F>(
    raw_query: &str,
    opts: WikiSearchOptions<'_>,
    mut on_lookup: F,
) -> WikiSearchResult
where
    F: FnMut(&str, bool),
{
    let raw = raw_query.trim();
    if raw.is_empty() {
        return WikiSearchResult {
            ok: false,
            query: String::new(),
            terms: Vec::new(),
            focus_keywords: Vec::new(),
            pages: Vec::new(),
            context_text: String::new(),
            cached: false,
        };
    }

    let terms = extract_search_terms(raw);
    let query = if !terms.is_empty() {
        terms.join(" ")
    } else {
        clean_search_query(raw)
    };
    if query.is_empty() {
        return WikiSearchResult {
            ok: false,
            query: String::new(),
            terms: Vec::new(),
            focus_keywords: Vec::new(),
            pages: Vec::new(),
            context_text: String::new(),
            cached: false,
        };
    }

    let focus_keywords = opts
        .focus_keywords
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| extract_focus_keywords(raw));
    let base_url = normalize_wiki_base_url(opts.base_url);
    let timeout_ms = opts.timeout_ms.clamp(1500, 15_000);
    let max_pages = opts
        .max_pages
        .unwrap_or_else(|| terms.len().clamp(1, 3))
        .clamp(1, 3);
    let max_chars = opts.max_chars.unwrap_or(1600).clamp(400, 2600);

    let cache_key = format!("{:?}", (&base_url, &terms, &focus_keywords, max_pages, max_chars));

    // Check cache
    {
        let mut guard = wiki_cache().lock().unwrap();
        let now = Instant::now();
        guard.retain(|_, v| now.duration_since(v.cached_at) <= WIKI_CACHE_TTL);
        if let Some(hit) = guard.get(&cache_key) {
            let mut data = hit.data.clone();
            data.cached = true;
            drop(guard);
            on_lookup(&query, true);
            return data;
        }
    }

    let target_terms: Vec<String> = terms.into_iter().take(max_pages).collect();
    let per_page_chars = match target_terms.len() {
        1 => max_chars.min(1200),
        2 => (max_chars * 55) / 100,
        _ => (max_chars * 42) / 100,
    };

    for term in &target_terms {
        on_lookup(term, false);
    }

    // Concurrent multi-term fetch!
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let mut futs: FuturesUnordered<_> = target_terms.iter().enumerate().map(|(idx, term)| {
        let budget = if idx == 0 {
            per_page_chars.max(650)
        } else {
            ((per_page_chars * 75) / 100).max(320)
        };
        let base_ref = base_url.clone();
        let term_owned = term.clone();
        let focus_owned = focus_keywords.clone();
        async move {
            let page = fetch_single_term_page(&base_ref, &term_owned, &focus_owned, budget, timeout_ms)
                .await.ok().flatten();
            (idx, page)
        }
    }).collect();

    // Preserve term order and give secondary terms a grace period after a primary hit.
    let mut fetched = vec![None; target_terms.len()];
    let mut until = deadline;
    while let Ok(Some((idx, page))) = tokio::time::timeout_at(until, futs.next()).await {
        if idx == 0 && page.as_ref().is_some_and(|p| !p.extract.is_empty()) {
            until = deadline.min(tokio::time::Instant::now() + Duration::from_millis(900));
        }
        fetched[idx] = page;
    }
    drop(futs);
    let mut pages = Vec::new();
    let mut seen_titles = HashSet::new();
    for maybe_page in fetched {
        if let Some(page) = maybe_page {
            if !page.title.is_empty() && seen_titles.insert(page.title.clone()) {
                pages.push(page);
            }
        }
    }

    let context_text = format_wiki_context(&pages, max_chars);
    let result = WikiSearchResult {
        ok: true,
        query,
        terms: target_terms,
        focus_keywords,
        pages,
        context_text,
        cached: false,
    };

    if !result.pages.is_empty() && result.pages.len() == result.terms.len() && result.pages.iter().all(|p| !p.extract.is_empty()) {
        let mut guard = wiki_cache().lock().unwrap();
        if guard.len() >= WIKI_CACHE_MAX_SIZE {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, v)| v.cached_at)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(
            cache_key,
            CacheEntry {
                cached_at: Instant::now(),
                data: result.clone(),
            },
        );
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn source_cache_coalesces_and_reuses_across_questions() {
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket,_) = listener.accept().await.unwrap();
            let mut buf = [0;4096];
            socket.read(&mut buf).await.unwrap();
            let body = json!({"query":{"pages":[{"title":"信标","extract":"信标是一种特殊的功能型方块，它可以向天空发射光柱。"}]}}).to_string();
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).as_bytes()).await.unwrap();
        });
        let fetch = |size| fetch_single_term_page(&base,"信标",&[],size,1500);
        let (a,b) = tokio::join!(fetch(400),fetch(600));
        server.await.unwrap();
        for result in [a,b,fetch(800).await] {
            assert_eq!(result.unwrap().unwrap().title,"信标");
        }
    }

    #[tokio::test]
    async fn slow_secondary_does_not_hold_primary_until_timeout() {
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let query = "下半砖铺一层地毯能避免小黑瞬移上面吗？";
        let terms = extract_search_terms(query);
        assert!(terms.len() > 1);
        let key = url::form_urlencoded::byte_serialize(terms[0].as_bytes()).collect::<String>();
        let server = tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                let (mut socket,_) = listener.accept().await.unwrap();
                let mut buf = [0;4096];
                let n = socket.read(&mut buf).await.unwrap();
                if String::from_utf8_lossy(&buf[..n]).contains(&key) {
                    let body = json!({"query":{"pages":[{"title":"主条目","extract":"这是一个供测试使用的主条目，它包含超过二十个汉字的正文内容。"}]}}).to_string();
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).as_bytes()).await.unwrap();
                } else { held.push(socket); }
            }
        });
        let result = tokio::time::timeout(Duration::from_secs(3),search_minecraft_wiki(query,
            WikiSearchOptions {base_url:&base,timeout_ms:6000,..Default::default()},|_,_|{})).await.unwrap();
        server.abort();
        assert_eq!(result.pages.len(),1);
        assert_eq!(result.pages[0].title,"主条目");
    }

    #[test]
    fn test_slang_and_term_extraction() {
        let terms = extract_search_terms("下半砖铺一层地毯能避免小黑瞬移上面吗？");
        assert!(terms.contains(&"末影人".to_string()));
        assert!(terms.contains(&"台阶".to_string()));
        assert!(terms.contains(&"地毯".to_string()));
        let focus = extract_focus_keywords("下半砖铺一层地毯能避免小黑瞬移上面吗？");
        assert!(focus.contains(&"瞬移".to_string()));
        assert!(focus.contains(&"传送".to_string()));
    }

    #[test]
    fn test_extract_wiki_query_modes() {
        assert!(extract_wiki_query("你好", "auto").is_none());
        assert!(extract_wiki_query("下半砖铺一层地毯能避免小黑瞬移上面吗", "auto").is_some());
        assert_eq!(
            extract_wiki_query("wiki 信标", "prefix").unwrap().query,
            "信标"
        );
        assert!(extract_wiki_query("信标怎么激活", "prefix").is_none());
        assert!(extract_wiki_query("信标怎么激活", "off").is_none());
    }
}
