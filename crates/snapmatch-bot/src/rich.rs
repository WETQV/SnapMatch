//! Rich-сообщения Telegram (Bot API 10.1+): подготовка Markdown, формулы и таблицы.
//! Порт помощников из `rich_message_sender.py`.

use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};
use serde_json::{Value, json};
use snapmatch_core::settings::RichMessages;

/// Предел текста rich-сообщения.
pub const RICH_TEXT_LIMIT: usize = 32_768;

#[expect(clippy::expect_used, reason = "шаблоны константные")]
fn re(p: &str) -> Regex {
    Regex::new(p).expect("шаблон")
}

static LATEX_BLOCK: LazyLock<Regex> = LazyLock::new(|| re(r"\\\[\s*([\s\S]*?)\s*\\\]"));
static LATEX_INLINE: LazyLock<Regex> = LazyLock::new(|| re(r"\\\(\s*([\s\S]*?)\s*\\\)"));
static BLOCK_MATH: LazyLock<Regex> = LazyLock::new(|| re(r"\$\$\s*([\s\S]*?)\s*\$\$"));
static INLINE_MATH: LazyLock<Regex> = LazyLock::new(|| re(r"(?<!\$)\$([^$\n]+)\$(?!\$)"));
static SINGLE_DOLLAR: LazyLock<Regex> = LazyLock::new(|| re(r"(?<!\$)\$(?!\$)"));
static SEPARATOR_CELL: LazyLock<regex::Regex> = LazyLock::new(|| {
    #[expect(clippy::expect_used, reason = "константный шаблон")]
    regex::Regex::new(r"^:?-{3,}:?$").expect("шаблон")
});

fn replace(re: &Regex, text: &str, f: impl Fn(&Captures<'_, str>) -> String) -> String {
    re.replace_all(text, |c: &Captures<'_, str>| f(c))
        .into_owned()
}

fn group(c: &Captures<'_, str>, i: usize) -> String {
    c.get(i).map_or(String::new(), |m| m.as_str().to_owned())
}

/// `\[…\]` → `$$…$$`, `\(…\)` → `$…$` (Telegram понимает только доллары).
fn normalize_latex(text: &str) -> String {
    let text = replace(&LATEX_BLOCK, text, |c| {
        format!("$${}$$", group(c, 1).trim())
    });
    replace(&LATEX_INLINE, &text, |c| {
        format!("${}$", group(c, 1).trim())
    })
}

fn is_table_row(line: &str) -> bool {
    let s = line.trim();
    s.starts_with('|') && s.ends_with('|') && s.matches('|').count() >= 2
}

fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|c| c.trim().to_owned())
        .collect()
}

fn is_table_separator(line: &str) -> bool {
    is_table_row(line) && cells(line).iter().all(|c| SEPARATOR_CELL.is_match(c))
}

/// Строка-разделитель таблицы с числом колонок как у заголовка.
fn normalize_tables(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
    for i in 0..lines.len().saturating_sub(1) {
        if is_table_row(lines[i]) && is_table_separator(lines[i + 1]) {
            let n = cells(lines[i]).len();
            if n > 0 && cells(lines[i + 1]).len() != n {
                out[i + 1] = format!("| {} |", vec!["---"; n].join(" | "));
            }
        }
    }
    out.join("\n")
}

/// Markdown для `sendRichMessage`.
pub fn normalize_markdown(text: &str) -> String {
    normalize_tables(&normalize_latex(text))
}

/// Markdown для черновика: незакрытые ```, $$ и $ закрываются, чтобы превью не ломалось.
pub fn normalize_draft_markdown(text: &str) -> String {
    let mut text = normalize_markdown(text);
    if text.matches("```").count() % 2 == 1 {
        text.push_str("\n```");
    }
    if text.matches("$$").count() % 2 == 1 {
        text.push_str("\n$$");
    }
    if SINGLE_DOLLAR.find_iter(&text).flatten().count() % 2 == 1 {
        text.push('$');
    }
    text
}

/// Текст для обычного сообщения, если rich не получилось: формулы — в код или без
/// долларов, таблицы — моноширинным блоком с выравниванием.
pub fn legacy_fallback(text: &str) -> String {
    let text = normalize_markdown(text);
    let text = replace(&BLOCK_MATH, &text, |c| {
        format!("```\n{}\n```", group(c, 1).trim())
    });
    let text = replace(&INLINE_MATH, &text, |c| group(c, 1).trim().to_owned());
    tables_to_code(&text)
}

fn tables_to_code(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if i + 1 < lines.len() && is_table_row(lines[i]) && is_table_separator(lines[i + 1]) {
            let mut rows = vec![cells(lines[i])];
            i += 2;
            while i < lines.len() && is_table_row(lines[i]) {
                rows.push(cells(lines[i]));
                i += 1;
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
            for r in &mut rows {
                r.resize(cols, String::new());
            }
            let widths: Vec<usize> = (0..cols)
                .map(|c| rows.iter().map(|r| r[c].chars().count()).max().unwrap_or(0))
                .collect();
            out.push("```".to_owned());
            for (n, r) in rows.iter().enumerate() {
                out.push(
                    r.iter()
                        .zip(&widths)
                        .map(|(cell, w)| format!("{cell:<w$}"))
                        .collect::<Vec<_>>()
                        .join(" | ")
                        .trim_end()
                        .to_owned(),
                );
                if n == 0 {
                    out.push(
                        widths
                            .iter()
                            .map(|w| "-".repeat(*w))
                            .collect::<Vec<_>>()
                            .join("-+-"),
                    );
                }
            }
            out.push("```".to_owned());
        } else {
            out.push(lines[i].to_owned());
            i += 1;
        }
    }
    out.join("\n")
}

/// `InputRichMessage` (`{"markdown": …}` или `{"html": …}`), `None` — слишком длинно.
pub fn input_message(text: &str, settings: &RichMessages, draft: bool) -> Option<Value> {
    let html = settings.format == "html";
    let text = if html {
        text.to_owned()
    } else if draft {
        normalize_draft_markdown(text)
    } else {
        normalize_markdown(text)
    };
    if text.chars().count() > RICH_TEXT_LIMIT {
        return None;
    }
    let mut msg = json!({ if html { "html" } else { "markdown" }: text });
    if settings.skip_entity_detection {
        msg["skip_entity_detection"] = json!(true);
    }
    Some(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latex_and_tables() {
        assert_eq!(normalize_markdown(r"\[ x^2 \] и \(y\)"), "$$x^2$$ и $y$");
        assert_eq!(
            normalize_markdown("| a | b | c |\n|---|---|\n| 1 | 2 | 3 |"),
            "| a | b | c |\n| --- | --- | --- |\n| 1 | 2 | 3 |"
        );
    }

    #[test]
    fn draft_closes_unfinished_blocks() {
        assert_eq!(
            normalize_draft_markdown("```py\nx = 1"),
            "```py\nx = 1\n```"
        );
        assert_eq!(normalize_draft_markdown("цена $5"), "цена $5$");
    }

    #[test]
    fn legacy_turns_tables_into_code() {
        let out =
            legacy_fallback("Итог:\n| Имя | Балл |\n|---|---|\n| Аня | 10 |\n$$E=mc^2$$ и $x$");
        assert_eq!(
            out,
            "Итог:\n```\nИмя | Балл\n----+-----\nАня | 10\n```\n```\nE=mc^2\n``` и x"
        );
    }

    #[test]
    fn input_message_shape() {
        let s = RichMessages {
            skip_entity_detection: true,
            ..RichMessages::default()
        };
        assert_eq!(
            input_message("**a**", &s, false).unwrap(),
            json!({"markdown": "**a**", "skip_entity_detection": true})
        );
        assert!(input_message(&"x".repeat(RICH_TEXT_LIMIT + 1), &s, false).is_none());
    }
}
