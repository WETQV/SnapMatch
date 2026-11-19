//! Markdown ответа модели → HTML для Telegram и разбиение на сообщения.
//! Порт `utils/markdown_formatter.py` с исправлениями:
//! - текст экранируется ровно один раз (в 1.0.x блок кода отключал экранирование всего
//!   остального ответа, а инлайн-код без блоков экранировался дважды);
//! - всегда HTML (ветка MarkdownV2 в 1.0.x капризна к экранированию и выглядит так же);
//! - цитаты `> …` работают всегда и выглядят как `<blockquote>`;
//! - при разбиении на части теги закрываются в конце части и открываются в следующей.

use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};

#[expect(
    clippy::expect_used,
    reason = "шаблоны константные, ошибка видна в первом же тесте"
)]
fn re(p: &str) -> Regex {
    Regex::new(p).expect("шаблон")
}

static CODE_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| re(r"```([^\n]*)\n?([\s\S]*?)(?:```|(?=\n?\z))"));
static PROTECTED: LazyLock<Regex> =
    LazyLock::new(|| re(r"<(pre|code|b|i|u|s|a|tg-spoiler|blockquote)(?:\s[^>]*)?>[\s\S]*?</\1>"));
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(|| re(r"`([^`\n]+?)`"));
static BOLD: LazyLock<Regex> = LazyLock::new(|| re(r"\*\*([^*\n]+?)\*\*"));
static ITALIC_STAR: LazyLock<Regex> = LazyLock::new(|| re(r"(?<!\*)\*([^*\n]+?)\*(?!\*)"));
static UNDERLINE: LazyLock<Regex> = LazyLock::new(|| re(r"__([^_\n]+?)__"));
static ITALIC_UNDERSCORE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?<![\w_])_([^_\n]+?)_(?![\w_])"));
static STRIKE: LazyLock<Regex> = LazyLock::new(|| re(r"~~([^~\n]+?)~~"));
static LINK: LazyLock<Regex> = LazyLock::new(|| re(r"\[([^\]]+?)\]\(([^)]+?)\)"));
static HEADER: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^#{1,6}\s+(.+)$"));
static QUOTE: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^&gt;\s+(.+)$"));
static LIST: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^[-*+]\s+(.+)$"));
static HAS_MARKDOWN: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\*\*[^*\n]+?\*\*",
        r"(?<!\*)\*[^*\n]+?\*(?!\*)",
        r"`[^`\n]+?`",
        r"```[\s\S]*?```",
        r"\[[^\]]+\]\([^)]+\)",
        r"(?m)^#{1,6}\s+",
        r"(?m)^>\s+",
        r"(?m)^[-*+]\s+",
    ]
    .iter()
    .map(|p| re(p))
    .collect()
});
static STASH_MARK: LazyLock<Regex> = LazyLock::new(|| re(r"\u{E000}(\d+)\u{E001}"));
static ANY_TAG: LazyLock<Regex> = LazyLock::new(|| re(r"</?([a-zA-Z][a-zA-Z0-9-]*)[^>]*>"));

const HIDDEN: [(u32, u32); 9] = [
    (0x0000, 0x0008),
    (0x000B, 0x000C),
    (0x000E, 0x001F),
    (0x007F, 0x009F),
    (0x200B, 0x200F),
    (0x2028, 0x202E),
    (0x2060, 0x2064),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFC),
];

/// Невидимые символы → пробел (набор из `markdown_formatter.py`).
pub fn clean_hidden(text: &str) -> String {
    text.chars()
        .map(|c| {
            if HIDDEN.iter().any(|&(a, b)| (a..=b).contains(&u32::from(c))) {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// `html.escape(s, quote=True)`.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

fn replace(re: &Regex, text: &str, f: impl Fn(&Captures<'_, str>) -> String) -> String {
    re.replace_all(text, |c: &Captures<'_, str>| f(c))
        .into_owned()
}

fn group(c: &Captures<'_, str>, i: usize) -> String {
    c.get(i).map_or(String::new(), |m| m.as_str().to_owned())
}

/// Есть ли в тексте разметка, ради которой стоит включать HTML.
pub fn has_markdown(text: &str) -> bool {
    HAS_MARKDOWN
        .iter()
        .any(|r| r.is_match(text).unwrap_or(false))
}

/// Markdown → HTML Telegram. Блоки кода, разрешённые HTML-теги модели и инлайн-код
/// уходят в тайник (маркеры из приватной области Unicode), остальной текст
/// экранируется один раз и размечается.
pub fn markdown_to_html(text: &str) -> String {
    let stash = std::cell::RefCell::new(Vec::<String>::new());
    let put = |html: String| {
        let mut s = stash.borrow_mut();
        s.push(html);
        format!("\u{E000}{}\u{E001}", s.len() - 1)
    };
    let text = replace(&CODE_BLOCK, text, |c| {
        let code = group(c, 2)
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        put(format!("<pre><code>{code}</code></pre>"))
    });
    let text = replace(&PROTECTED, &text, |c| put(group(c, 0)));
    let text = escape(&text);
    let text = replace(&INLINE_CODE, &text, |c| {
        put(format!("<code>{}</code>", group(c, 1)))
    });
    let text = replace(&BOLD, &text, |c| format!("<b>{}</b>", group(c, 1)));
    let text = replace(&ITALIC_STAR, &text, |c| format!("<i>{}</i>", group(c, 1)));
    let text = replace(&UNDERLINE, &text, |c| format!("<u>{}</u>", group(c, 1)));
    let text = replace(&ITALIC_UNDERSCORE, &text, |c| {
        format!("<i>{}</i>", group(c, 1))
    });
    let text = replace(&STRIKE, &text, |c| format!("<s>{}</s>", group(c, 1)));
    let text = replace(&LINK, &text, |c| {
        format!("<a href=\"{}\">{}</a>", group(c, 2), group(c, 1))
    });
    let text = replace(&HEADER, &text, |c| format!("<b>{}</b>", group(c, 1)));
    let text = replace(&QUOTE, &text, |c| {
        format!("<blockquote>{}</blockquote>", group(c, 1))
    });
    let text = replace(&LIST, &text, |c| format!("• {}", group(c, 1)));
    // Тайник может ссылаться сам на себя (инлайн-код внутри уже размеченного текста нет,
    // но теги модели могут содержать маркеры) — раскрываем до неподвижной точки.
    let stash = stash.into_inner();
    let mut text = text;
    for _ in 0..3 {
        let next = replace(&STASH_MARK, &text, |c| {
            group(c, 1)
                .parse::<usize>()
                .ok()
                .and_then(|i| stash.get(i).cloned())
                .unwrap_or_default()
        });
        if next == text {
            break;
        }
        text = next;
    }
    text
}

/// Ответ модели → (текст, HTML ли это). Без разметки текст уходит как есть.
pub fn render(text: &str) -> (String, bool) {
    if text.trim().is_empty() {
        return ("Пустой ответ от модели.".into(), false);
    }
    let clean = clean_hidden(text);
    let html_needed = has_markdown(&clean)
        || clean.contains("```")
        || PROTECTED.is_match(&clean).unwrap_or(false);
    if html_needed {
        (markdown_to_html(&clean), true)
    } else {
        (clean, false)
    }
}

/// HTML → обычный текст (`html_to_plain_text`), для режима без форматирования.
pub fn html_to_plain(text: &str) -> String {
    let text = replace(&re(r"(?i)<br\s*/?>"), text, |_| "\n".into());
    let text = replace(&re(r"(?i)</p\s*>"), &text, |_| "\n".into());
    let text = replace(&re(r"<[^>]+>"), &text, |_| String::new());
    unescape(&text)
}

/// Основные HTML-сущности: `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&#x27;`, числовые.
pub fn unescape(text: &str) -> String {
    let ent = re(r"&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos|nbsp);");
    replace(&ent, text, |c| {
        let e = group(c, 1);
        match e.as_str() {
            "amp" => "&".into(),
            "lt" => "<".into(),
            "gt" => ">".into(),
            "quot" => "\"".into(),
            "apos" => "'".into(),
            "nbsp" => "\u{a0}".into(),
            n => {
                let code = n
                    .strip_prefix("#x")
                    .map_or_else(|| n[1..].parse().ok(), |h| u32::from_str_radix(h, 16).ok());
                code.and_then(char::from_u32)
                    .map_or_else(|| format!("&{e};"), String::from)
            }
        }
    })
}

/// Режет текст на части ≤ `max_chars`: по абзацу, строке, предложению, слову. Для HTML не
/// режет внутри тега и сущности, а открытые теги закрывает в конце части и открывает
/// заново в начале следующей.
pub fn split(text: &str, html: bool, max_chars: usize) -> Vec<String> {
    let budget = max_chars.saturating_sub(50).max(100);
    let mut parts = Vec::new();
    let mut rest = text.to_owned();
    let mut carry = String::new();
    while rest.chars().count() > budget {
        let cut_end = rest
            .char_indices()
            .nth(budget)
            .map_or(rest.len(), |(i, _)| i);
        let cut = &rest[..cut_end];
        let mut idx = cut
            .rfind("\n\n")
            .or_else(|| cut.rfind('\n'))
            .or_else(|| {
                [". ", "! ", "? "]
                    .iter()
                    .find_map(|p| cut.rfind(p).map(|i| i + 1))
            })
            .or_else(|| cut.rfind(' '))
            .unwrap_or(cut_end);
        if html {
            if let (Some(open), close) = (cut.rfind('<'), cut.rfind('>'))
                && close.is_none_or(|c| open > c)
            {
                idx = idx.min(open);
            }
            if let Some(amp) = cut[..idx].rfind('&')
                && !cut[amp..idx].contains(';')
            {
                idx = amp;
            }
        }
        if idx == 0 {
            idx = cut_end;
        }
        let chunk = rest[..idx].trim_end().to_owned();
        rest = rest[idx..].trim_start().to_owned();
        if html {
            let full = format!("{carry}{chunk}");
            let open = open_tags(&full);
            let closing: String = open
                .iter()
                .rev()
                .map(|(name, _)| format!("</{name}>"))
                .collect();
            parts.push(format!("{full}{closing}"));
            carry = open.iter().map(|(_, tag)| tag.clone()).collect();
        } else if !chunk.is_empty() {
            parts.push(chunk);
        }
    }
    let tail = format!("{carry}{rest}");
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts.retain(|p| !p.trim().is_empty());
    if parts.is_empty() {
        parts.push(String::new());
    }
    parts
}

/// Теги, открытые к концу HTML-фрагмента: (имя, исходный открывающий тег).
pub fn open_tags(html: &str) -> Vec<(String, String)> {
    let mut stack: Vec<(String, String)> = Vec::new();
    for m in ANY_TAG.captures_iter(html).flatten() {
        let whole = m.get(0).map_or("", |x| x.as_str());
        let name = group(&m, 1).to_lowercase();
        if matches!(name.as_str(), "br" | "hr" | "img" | "input") || whole.ends_with("/>") {
            continue;
        }
        if whole.starts_with("</") {
            if let Some(pos) = stack.iter().rposition(|(n, _)| *n == name) {
                stack.remove(pos);
            }
        } else {
            stack.push((name, whole.to_owned()));
        }
    }
    stack
}

/// Закрывает незакрытые теги в конце (для черновиков во время стриминга).
pub fn close_open_tags(html: &str) -> String {
    let closing: String = open_tags(html)
        .iter()
        .rev()
        .map(|(n, _)| format!("</{n}>"))
        .collect();
    format!("{html}{closing}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_once_everywhere() {
        let (html, is_html) = render("если a < b && c:\n```\nx<y\n```\nи `a<b`");
        assert!(is_html);
        assert_eq!(
            html,
            "если a &lt; b &amp;&amp; c:\n<pre><code>x&lt;y\n</code></pre>\nи <code>a&lt;b</code>"
        );
    }

    #[test]
    fn quotes_and_plain() {
        assert_eq!(
            render("> мысль\nтекст").0,
            "<blockquote>мысль</blockquote>\nтекст"
        );
        assert_eq!(
            render("просто текст a<b"),
            ("просто текст a<b".into(), false)
        );
        assert_eq!(render("  ").0, "Пустой ответ от модели.");
    }

    #[test]
    fn model_html_tags_survive() {
        assert_eq!(render("<b>жирно</b> и 1<2").0, "<b>жирно</b> и 1&lt;2");
    }

    #[test]
    fn split_reopens_tags() {
        let body = format!("<b>{}</b>", "слово ".repeat(400));
        let parts = split(&body, true, 500);
        assert!(parts.len() > 3);
        for p in &parts {
            assert!(p.starts_with("<b>") && p.ends_with("</b>"), "{p}");
            assert!(p.chars().count() <= 500 + 10);
            assert!(open_tags(p).is_empty());
        }
    }

    #[test]
    fn split_never_cuts_entity() {
        let body = format!("{}&amp;{}", "а".repeat(447), "б".repeat(300));
        for p in split(&body, true, 500) {
            assert!(!p.ends_with('&') && !p.starts_with("amp;"), "{p}");
        }
    }

    #[test]
    fn unescape_entities() {
        assert_eq!(
            html_to_plain("<b>x</b>&lt;&#x27;&#39;&amp;<br>y"),
            "x<''&\ny"
        );
    }
}
