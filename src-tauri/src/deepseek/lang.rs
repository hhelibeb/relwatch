//! 本地字符集判语：用 Unicode 脚本占比，在 LLM 语言检测之前做一次零依赖的预判，
//! 目的是省掉一次 `call_detect_language` 请求与其完整的串行 RTT。
//!
//! 只给出两种高置信结论：`SameAsTarget`（正文主体就是目标语言，连翻译一起省掉）、
//! `Different`（主体确定不是目标语言，省掉检测直接翻译），其余一律 `Unknown` 交回 LLM。
//! 偏置是刻意的：`SameAsTarget` 判错会把原文当译文静默写库，用户拿到的是一份看不出
//! 破绽的「译文」，代价远高于多花一次请求，因此该结论的阈值比 `Different` 严格得多。

/// 本地判语结论。`Unknown` 表示必须走 LLM 检测（既有行为）。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum LocalVerdict {
    SameAsTarget,
    Different,
    Unknown,
}

/// 低于该字母数不改写结论：太短的正文（"Fixed a bug"）统计噪声太大。
const MIN_LETTERS: usize = 40;
/// 判 `SameAsTarget` 所需的单一脚本占比 + 字母数：中英混排里夹几段英文/中文
/// 是常态，这类文本该由 LLM 判断主体，本地不抢答。
const SAME_PCT: usize = 92;
const SAME_MIN_LETTERS: usize = 60;
/// 判 `Different` 所需的主体脚本占比（只是省掉一次检测，误判代价小得多）。
const DIFFERENT_PCT: usize = 80;
/// 判 `Different` 时目标语言脚本的占比上限：中文技术文里未加围栏的英文日志/配置
/// 很常见，正文已有可观的目标语言字符时交给 LLM 决定「是否本就无需翻译」。
const DIFFERENT_MAX_TARGET_PCT: usize = 10;
/// 其他脚本（西里尔/希腊/阿拉伯/天城文等）超过该百分比即视为混合文本。
const OTHER_SCRIPT_PCT: usize = 2;
/// 带变音符的拉丁字母超过拉丁字母的该百分比：目标语言是 English 时更可能是
/// 法语/德语/西语等，不能当作「已是英文」。
const ACCENTED_PCT: usize = 2;

/// 判语入口：`target_lang` 取自 `read_translate_config`（本地快速判语仅覆盖 `中文` / `English`，
/// 其余目标语言返回 `Unknown` 交由 LLM 检测）。
pub(super) fn judge(text: &str, target_lang: &str) -> LocalVerdict {
    let target_is_zh = match target_lang {
        "中文" => true,
        "English" => false,
        _ => return LocalVerdict::Unknown,
    };
    let n = scan_scripts(text);
    let letters = n.cjk + n.kana + n.hangul + n.latin + n.latin_accented + n.other;
    if letters < MIN_LETTERS {
        return LocalVerdict::Unknown;
    }
    // 假名/谚文 = 日文/韩文：这两类正文常夹大量汉字或拉丁词，按占比硬判会算成
    // 中文/英文，主体归属交回 LLM。
    if n.kana > 0 || n.hangul > 0 {
        return LocalVerdict::Unknown;
    }
    if n.other * 100 > letters * OTHER_SCRIPT_PCT {
        return LocalVerdict::Unknown;
    }
    let latinish = n.latin + n.latin_accented;
    let total = n.cjk + latinish;
    if total == 0 {
        return LocalVerdict::Unknown;
    }
    let (target_n, other_n) = if target_is_zh {
        (n.cjk, latinish)
    } else {
        (latinish, n.cjk)
    };
    if letters >= SAME_MIN_LETTERS && target_n * 100 >= total * SAME_PCT {
        if !target_is_zh && n.latin_accented * 100 > latinish * ACCENTED_PCT {
            return LocalVerdict::Unknown;
        }
        return LocalVerdict::SameAsTarget;
    }
    if other_n * 100 >= total * DIFFERENT_PCT && target_n * 100 <= total * DIFFERENT_MAX_TARGET_PCT {
        return LocalVerdict::Different;
    }
    LocalVerdict::Unknown
}

/// 比对 LLM 语言检测返回结果与目标语言名称，兼容前后标点、大小写与常见中英文别称。
pub(super) fn detected_matches_target(detected: &str, target_lang: &str) -> bool {
    let cleaned = detected
        .trim()
        .trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '`' | '.' | '。' | '!' | '！' | ',' | '，' | ';' | '；' | ':' | '：'
            )
        })
        .trim();
    if cleaned.is_empty() {
        return false;
    }
    if cleaned.eq_ignore_ascii_case(target_lang) {
        return true;
    }
    let lower = cleaned.to_lowercase();
    match target_lang {
        "中文" => matches!(
            lower.as_str(),
            "中文" | "简体中文" | "汉语" | "chinese" | "simplified chinese" | "zh" | "zh-cn"
        ),
        "繁體中文" => matches!(
            lower.as_str(),
            "繁體中文" | "繁体中文" | "正體中文" | "traditional chinese" | "zh-tw" | "zh-hk"
        ),
        "English" => matches!(lower.as_str(), "english" | "英文" | "英语" | "en" | "en-us"),
        "日本語" => matches!(
            lower.as_str(),
            "日本語" | "日语" | "日文" | "japanese" | "ja" | "ja-jp"
        ),
        "한국어" => matches!(
            lower.as_str(),
            "한국어" | "韩语" | "韩文" | "朝鲜语" | "korean" | "ko" | "ko-kr"
        ),
        "Français" => matches!(
            lower.as_str(),
            "français" | "francais" | "法语" | "法文" | "french" | "fr" | "fr-fr"
        ),
        "Deutsch" => matches!(
            lower.as_str(),
            "deutsch" | "德语" | "德文" | "german" | "de" | "de-de"
        ),
        "Español" => matches!(
            lower.as_str(),
            "español" | "espanol" | "西班牙语" | "西语" | "spanish" | "es" | "es-es"
        ),
        _ => false,
    }
}

#[derive(Default)]
struct ScriptCounts {
    cjk: usize,
    kana: usize,
    hangul: usize,
    latin: usize,
    latin_accented: usize,
    other: usize,
}

/// 统计各脚本的有效字母数。先剔除围栏代码块、行内代码与 URL：release note 里的
/// 代码/链接是拉丁字母的最大来源，不剔会把中文动态判成「混合文本」而失去短路机会。
fn scan_scripts(text: &str) -> ScriptCounts {
    let mut counts = ScriptCounts::default();
    let mut fence: Option<(char, usize)> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        match fence {
            Some((ch, len)) => {
                if is_fence_close(trimmed, ch, len) {
                    fence = None;
                }
                continue;
            }
            None => {
                if let Some((ch, len)) = leading_run(trimmed) {
                    if len >= 3 {
                        fence = Some((ch, len));
                        continue;
                    }
                }
            }
        }
        for c in strip_markup(line).chars() {
            tally(c, &mut counts);
        }
    }
    counts
}

fn tally(c: char, n: &mut ScriptCounts) {
    match c as u32 {
        0x3040..=0x309F | 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9D => n.kana += 1,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF | 0xD7B0..=0xD7FF => {
            n.hangul += 1
        }
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F => n.cjk += 1,
        0xC0..=0x24F | 0x1E00..=0x1EFF => {
            if c.is_alphabetic() {
                n.latin_accented += 1;
            }
        }
        _ => {
            if c.is_ascii_alphabetic() {
                n.latin += 1;
            } else if c.is_alphabetic() {
                n.other += 1;
            }
        }
    }
}

/// 去掉行内的 `代码`（任意条数反引号围成的跨度）、裸 URL 与 Markdown 链接目标
/// `](...)`；链接的显示文本是自然语言，保留。
///
/// 落单的反引号/括号按普通字符处理：宁可不剔，也不能因为一个未闭合的反引号吞掉
/// 整行英文——那会把中英混排推向 `SameAsTarget`，正是最危险的误判方向。
fn strip_markup(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            let run = run_len(&chars, i, '`');
            match closing_run(&chars, i + run, run) {
                Some(after) => i = after,
                None => i += run,
            }
            continue;
        }
        if starts_with_at(&chars, i, "http://") || starts_with_at(&chars, i, "https://") {
            while i < chars.len()
                && !chars[i].is_whitespace()
                && !matches!(chars[i], ')' | ']' | '>')
            {
                i += 1;
            }
            continue;
        }
        if c == ']' && i + 1 < chars.len() && chars[i + 1] == '(' {
            if let Some(off) = chars[i + 2..].iter().position(|&x| x == ')') {
                i = i + 2 + off + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// 从 `at` 起连续 `ch` 的个数。
fn run_len(chars: &[char], at: usize, ch: char) -> usize {
    chars[at.min(chars.len())..]
        .iter()
        .take_while(|&&c| c == ch)
        .count()
}

/// 从 `from` 起找长度恰为 `len` 的反引号串，返回闭合串之后的位置。
fn closing_run(chars: &[char], from: usize, len: usize) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        if chars[i] == '`' {
            let run = run_len(chars, i, '`');
            if run == len {
                return Some(i + run);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// 行首连续的 ``` 或 ~~~，返回 (字符, 长度)。
fn leading_run(trimmed: &str) -> Option<(char, usize)> {
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    Some((ch, trimmed.chars().take_while(|&c| c == ch).count()))
}

/// 闭合围栏 = 同类字符不少于开启长度，且其后只剩空白（` ```rust ` 开、` ``` ` 关）。
fn is_fence_close(trimmed: &str, ch: char, len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    count >= len && trimmed.chars().skip(count).all(|c| c.is_whitespace())
}

fn starts_with_at(chars: &[char], at: usize, pat: &str) -> bool {
    let mut rest = chars[at.min(chars.len())..].iter();
    pat.chars().all(|pc| rest.next() == Some(&pc))
}
