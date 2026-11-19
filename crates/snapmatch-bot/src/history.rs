//! История чата → записи контекста, сводки старых сообщений, снимок контекста группы.
//! Порт части `process_request`, `utils/history_manager.py`, `context_snapshot.py`.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use snapmatch_core::settings::Settings;
use snapmatch_core::store::messages::Message;
use snapmatch_llm::tokens::{TokenCounter, count_message_tokens};

use crate::context::IMAGE_PLACEHOLDER;

#[expect(clippy::expect_used, reason = "константные шаблоны")]
fn re(p: &str) -> Regex {
    Regex::new(p).expect("шаблон")
}

static IMPORTANT: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(итог|результ|решил|решен|важн|план|договор|сделаем|делаем|ошибк|проблем|вопрос)\b")
});
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));

/// Как автор подписан в истории группы: `@username`, имя, `user_<id>`.
pub fn author_display(m: &Message) -> String {
    let author = m
        .author_username
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| m.author_full_name.clone().filter(|s| !s.is_empty()))
        .or_else(|| m.author_telegram_id.map(|id| format!("user_{id}")))
        .unwrap_or_else(|| "Пользователь".into());
    if m.author_is_bot {
        if m.author_username.as_deref().is_some_and(|u| !u.is_empty()) {
            format!("Bot @{author}")
        } else {
            format!("Bot {author}")
        }
    } else {
        author
    }
}

/// История группы для модели: ответы бота и обращённые к нему сообщения
/// (если таких нет — последние 20 сообщений чата).
pub fn select_group_history(rows: Vec<Message>) -> Vec<Message> {
    let has_dialog = rows.iter().any(|m| m.role == "assistant" || m.is_addressed);
    if has_dialog {
        rows.into_iter()
            .filter(|m| m.role == "assistant" || m.is_addressed)
            .collect()
    } else {
        let skip = rows.len().saturating_sub(20);
        rows.into_iter().skip(skip).collect()
    }
}

/// Записи контекста из строк базы. В группе к репликам людей добавляется «Автор: ».
/// Картинки старых сообщений (не текущего и не того, на которое ответили) не грузятся —
/// вместо них текстовый плейсхолдер.
pub fn entries(
    rows: &[Message],
    is_group: bool,
    relevant: &HashSet<i64>,
    skip: &HashSet<i64>,
) -> Vec<Value> {
    rows.iter()
        .filter(|m| !m.telegram_message_id.is_some_and(|id| skip.contains(&id)))
        .map(|m| {
            let author = (is_group && m.role == "user").then(|| author_display(m));
            let mut content = match &author {
                Some(a) if !m.content.is_empty() => format!("{a}: {}", m.content),
                _ => m.content.clone(),
            };
            let mut content_type = m.content_type.clone().unwrap_or_else(|| "text".into());
            let mut image_path = m.image_path.clone();
            let mut image_mime = m.image_mime.clone();
            let is_relevant = m
                .telegram_message_id
                .is_some_and(|id| relevant.contains(&id));
            if matches!(content_type.as_str(), "image" | "image_ref") && !is_relevant {
                image_path = None;
                image_mime = None;
                content_type = "image_ref".into();
                if content.trim().is_empty() {
                    content = match &author {
                        Some(a) => format!("{a}: {IMAGE_PLACEHOLDER}"),
                        None => IMAGE_PLACEHOLDER.into(),
                    };
                }
            }
            json!({
                "role": m.role,
                "content": content,
                // Текст без «Автор: » — для сводок (иначе имя повторялось дважды).
                "raw_content": m.content,
                "id": m.id,
                "is_summary": m.is_summary,
                "is_addressed": m.is_addressed,
                "content_type": content_type,
                "image_path": image_path,
                "image_mime": image_mime,
                "telegram_message_id": m.telegram_message_id,
                "author_full_name": m.author_full_name,
                "author_username": m.author_username,
                "author_telegram_id": m.author_telegram_id,
                "author_is_bot": m.author_is_bot,
            })
        })
        .collect()
}

// ── сводки ──────────────────────────────────────────────────────────────

/// Новая сводка: что записать в базу и что отдать в контекст.
#[derive(Debug, Clone, PartialEq)]
pub struct SummaryPlan {
    /// Текст с заголовком «[Сводка истории]».
    pub content: String,
    /// Сообщения, которые уходят в архив.
    pub archive_ids: Vec<i64>,
    /// Контекст после замены старых сообщений сводкой (сводка — с `id: null`, его
    /// проставит вызывающий после записи).
    pub messages: Vec<Value>,
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key)
        .is_some_and(|x| x.as_bool().unwrap_or(false) || x.as_i64().unwrap_or(0) != 0)
}

/// Текст сообщения без «Автор: ».
fn raw_text(v: &Value) -> String {
    v.get("raw_content")
        .and_then(Value::as_str)
        .map_or_else(|| s(v, "content"), str::to_owned)
}

struct Params {
    max_lines: usize,
    max_chars: usize,
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "int(x * k) как в Python"
)]
fn adaptive(settings: &Settings, available: usize) -> (Params, f64) {
    let lines = settings.summary_max_lines as usize;
    let chars = settings.summary_max_chars_per_line as usize;
    if available < 2048 {
        return (
            Params {
                max_lines: lines,
                max_chars: chars,
            },
            settings.summary_trigger_ratio,
        );
    }
    let scale = available as f64 / 4096.0;
    let max_lines = lines.max(((lines as f64 * scale) as usize).min(lines * 2));
    let max_chars = chars.max(((chars as f64 * scale) as usize).min((chars as f64 * 1.5) as usize));
    let ratio = if scale >= 2.0 {
        0.75
    } else if scale >= 1.5 {
        0.78
    } else if scale >= 1.2 {
        0.80
    } else {
        settings.summary_trigger_ratio
    };
    (
        Params {
            max_lines,
            max_chars,
        },
        ratio,
    )
}

fn score(v: &Value, counter: &dyn TokenCounter) -> usize {
    if flag(v, "is_summary") || flag(v, "is_placeholder") {
        return 0;
    }
    let content = raw_text(v);
    let content = content.trim();
    if content.is_empty() {
        return 0;
    }
    let mut score = match s(v, "role").to_lowercase().as_str() {
        "assistant" => 4,
        "user" => 1,
        _ => 0,
    };
    score += 2 * usize::from(flag(v, "is_addressed"));
    score += ['@', '?', '!']
        .iter()
        .filter(|c| content.contains(**c))
        .count();
    score += 2 * usize::from(IMPORTANT.is_match(content));
    score + (counter.count(content) / 40).min(3)
}

fn summary_line(v: &Value, max_chars: usize) -> Option<String> {
    let content = raw_text(v);
    let content = SPACES.replace_all(content.trim(), " ");
    if content.is_empty() {
        return None;
    }
    let preview = if content.chars().count() <= max_chars {
        content.into_owned()
    } else {
        let cut: String = content.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{}...", cut.trim_end())
    };
    let prefix = if s(v, "role").eq_ignore_ascii_case("assistant") {
        "Бот".to_owned()
    } else {
        let author = Some(s(v, "author_full_name"))
            .filter(|a| !a.is_empty())
            .or_else(|| Some(s(v, "author_username")).filter(|a| !a.is_empty()))
            .or_else(|| {
                v.get("author_telegram_id")
                    .and_then(Value::as_i64)
                    .map(|id| format!("user_{id}"))
            })
            .unwrap_or_else(|| "Участник".into());
        if flag(v, "author_is_bot") {
            format!("Bot {author}")
        } else {
            author
        }
    };
    Some(format!("- {prefix}: {preview}"))
}

/// Строки сводки: самые «важные» сообщения в хронологическом порядке, в пределах
/// ~48 токенов на строку.
fn build_summary(messages: &[Value], p: &Params, counter: &dyn TokenCounter) -> String {
    let mut scored: Vec<(usize, usize)> = messages
        .iter()
        .enumerate()
        .map(|(i, m)| (score(m, counter), i))
        .filter(|(s, _)| *s > 0)
        .collect();
    let max_lines = p.max_lines.max(1);
    let picked: Vec<usize> = if scored.is_empty() {
        messages
            .iter()
            .enumerate()
            .filter(|(_, m)| !flag(m, "is_summary") && !raw_text(m).trim().is_empty())
            .map(|(i, _)| i)
            .take(max_lines)
            .collect()
    } else {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut top: Vec<usize> = scored.into_iter().take(max_lines).map(|(_, i)| i).collect();
        top.sort_unstable();
        top
    };
    let budget = max_lines * 48;
    let mut lines = Vec::new();
    let mut used = 0;
    for i in picked {
        let Some(line) = summary_line(&messages[i], p.max_chars) else {
            continue;
        };
        let cost = counter.count(&line);
        if !lines.is_empty() && used + cost > budget {
            break;
        }
        used += cost;
        lines.push(line);
        if lines.len() >= p.max_lines {
            break;
        }
    }
    lines.join("\n")
}

/// Нужна ли сводка и какая (`ensure_context_fits`). Ничего не пишет в базу.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "int(x * k) как в Python"
)]
pub fn plan_summary(
    messages: &[Value],
    available: usize,
    settings: &Settings,
    counter: &dyn TokenCounter,
) -> Option<SummaryPlan> {
    let total = count_message_tokens(messages, None, counter);
    if total <= available || !settings.history_summary_enabled {
        return None;
    }
    let (params, trigger) = adaptive(settings, available);
    if available == 0 || (total as f64 / available as f64) < trigger {
        return None;
    }
    let dialog = messages
        .iter()
        .filter(|m| !flag(m, "is_summary") && matches!(s(m, "role").as_str(), "user" | "assistant"))
        .count();
    if dialog < settings.summary_min_messages as usize {
        return None;
    }
    let (system, body) = match messages.first() {
        Some(m) if s(m, "role") == "system" => (Some(m.clone()), &messages[1..]),
        _ => (None, messages),
    };
    let ratio = if available >= 8192 {
        0.5
    } else if available >= 4096 {
        0.4
    } else {
        0.33
    };
    let threshold = ((body.len() as f64 * ratio) as usize)
        .max(3)
        .min(body.len());
    let window = &body[..threshold];
    let mut to_archive: Vec<&Value> = window
        .iter()
        .filter(|m| !flag(m, "is_summary") && m.get("id").and_then(Value::as_i64).is_some())
        .collect();
    // Если всё окно — ответы бота, последний оставляем в контексте.
    let mut kept_assistant = None;
    if to_archive.len() > 1 && to_archive.iter().all(|m| s(m, "role") == "assistant") {
        kept_assistant = to_archive.pop().cloned();
    }
    if to_archive.is_empty() {
        return None;
    }
    let archived: Vec<Value> = to_archive.iter().map(|v| (*v).clone()).collect();
    let text = build_summary(&archived, &params, counter);
    if text.is_empty() {
        return None;
    }
    let content = format!("[Сводка истории]\n{text}");
    // В 1.0.x старые сводки и «оставленный» ответ бота из окна просто пропадали из
    // контекста этого запроса; теперь они остаются.
    let old_summaries = window.iter().filter(|m| flag(m, "is_summary")).cloned();
    let mut out: Vec<Value> = system.into_iter().collect();
    out.extend(old_summaries);
    out.push(json!({"role": "assistant", "content": content, "id": null, "is_summary": true, "content_type": "text"}));
    out.extend(kept_assistant);
    out.extend(body[threshold..].iter().cloned());
    Some(SummaryPlan {
        content,
        archive_ids: archived
            .iter()
            .filter_map(|m| m.get("id").and_then(Value::as_i64))
            .collect(),
        messages: out,
    })
}

/// Сводки уходят в системный промпт, а не в ход диалога. Возвращает (сводки, остальное).
pub fn split_summaries(messages: Vec<Value>) -> (Vec<String>, Vec<Value>) {
    let (summaries, rest): (Vec<Value>, Vec<Value>) =
        messages.into_iter().partition(|m| flag(m, "is_summary"));
    (summaries.iter().map(|m| s(m, "content")).collect(), rest)
}

// ── снимок группы ───────────────────────────────────────────────────────

/// «Краткий контекст последних сообщений» группы для системного промпта
/// (`build_group_context_snapshot`). `recent` — последние сообщения чата по возрастанию.
pub fn group_snapshot(recent: &[Message], bot_name: &str, limit: usize) -> String {
    let mut relevant = std::collections::BTreeSet::new();
    for (i, m) in recent.iter().enumerate() {
        if m.role == "assistant" || m.is_addressed {
            relevant.extend(i.saturating_sub(4)..(i + 5).min(recent.len()));
        }
    }
    let selected: Vec<&Message> = if relevant.is_empty() {
        recent
            .iter()
            .skip(recent.len().saturating_sub(limit))
            .collect()
    } else {
        relevant.into_iter().map(|i| &recent[i]).collect()
    };
    let selected = &selected[selected.len().saturating_sub(limit)..];
    let lines: Vec<String> = selected
        .iter()
        .filter(|m| !m.is_deleted)
        .filter_map(|m| {
            let author = if m.role == "assistant" {
                if bot_name.is_empty() {
                    "Бот".into()
                } else {
                    bot_name.to_owned()
                }
            } else if let Some(u) = m.author_username.as_deref().filter(|u| !u.is_empty()) {
                format!("@{u}")
            } else if let Some(n) = m
                .author_full_name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
            {
                n.to_owned()
            } else if let Some(id) = m.author_telegram_id {
                format!("user_{id}")
            } else {
                "Участник чата".into()
            };
            let raw = snapmatch_llm::text::clean_hidden_characters(&m.content).replace('\n', " ");
            let raw = raw.trim();
            let text = match m
                .content_type
                .as_deref()
                .unwrap_or("text")
                .to_lowercase()
                .as_str()
            {
                "image" | "image_ref" if !raw.is_empty() => raw.to_owned(),
                "image" | "image_ref" => m.image_mime.as_deref().map_or_else(
                    || "изображение".into(),
                    |mime| format!("изображение ({mime})"),
                ),
                _ if raw.is_empty() => return None,
                _ if raw.chars().count() > 160 => format!(
                    "{}...",
                    raw.chars().take(157).collect::<String>().trim_end()
                ),
                _ => raw.to_owned(),
            };
            let prefix = if m.role == "assistant" { "🤖" } else { "•" };
            Some(format!("{prefix} {author}: {text}"))
        })
        .collect();
    if lines.is_empty() {
        String::new()
    } else {
        format!(
            "Краткий контекст последних сообщений:\n{}",
            lines.join("\n")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapmatch_llm::tokens::Heuristic;

    fn row(id: i64, role: &str, text: &str, author: &str) -> Message {
        Message {
            id,
            role: role.into(),
            content: text.into(),
            author_full_name: (!author.is_empty()).then(|| author.into()),
            telegram_message_id: Some(id),
            is_addressed: role == "user",
            ..Message::default()
        }
    }

    #[test]
    fn group_entries_have_author_once_in_summary() {
        let rows: Vec<Message> = (1..=30)
            .map(|i| {
                row(
                    i,
                    if i % 2 == 0 { "assistant" } else { "user" },
                    &format!("важный план номер {i} ").repeat(6),
                    "Аня",
                )
            })
            .collect();
        let es = entries(&rows, true, &HashSet::new(), &HashSet::new());
        assert!(
            es[0]["content"]
                .as_str()
                .unwrap()
                .starts_with("Аня: важный")
        );
        let settings = Settings::default();
        let plan = plan_summary(&es, 600, &settings, &Heuristic).expect("нужна сводка");
        assert!(plan.content.starts_with("[Сводка истории]\n- "));
        assert!(!plan.content.contains("Аня: Аня:"), "{}", plan.content);
        assert!(!plan.archive_ids.is_empty());
        let after = count_message_tokens(&plan.messages, None, &Heuristic);
        assert!(after < count_message_tokens(&es, None, &Heuristic));
    }

    #[test]
    fn old_summary_survives_new_summary() {
        let mut rows = vec![Message {
            is_summary: true,
            ..row(1, "assistant", "[Сводка истории]\n- старое", "")
        }];
        rows.extend((2..=30).map(|i| {
            row(
                i,
                if i % 2 == 0 { "user" } else { "assistant" },
                &"текст ".repeat(30),
                "Б",
            )
        }));
        let es = entries(&rows, false, &HashSet::new(), &HashSet::new());
        let plan = plan_summary(&es, 500, &Settings::default(), &Heuristic).unwrap();
        let (summaries, _) = split_summaries(plan.messages);
        assert_eq!(summaries.len(), 2, "старая сводка не пропала");
        assert!(!plan.archive_ids.contains(&1));
    }

    #[test]
    fn no_summary_when_fits_or_disabled() {
        let es = entries(
            &[row(1, "user", "привет", "")],
            false,
            &HashSet::new(),
            &HashSet::new(),
        );
        assert!(plan_summary(&es, 4000, &Settings::default(), &Heuristic).is_none());
        let s = Settings {
            history_summary_enabled: false,
            ..Settings::default()
        };
        let big: Vec<Value> = (0..50)
            .map(|i| json!({"role": "user", "content": "x ".repeat(100), "id": i}))
            .collect();
        assert!(plan_summary(&big, 300, &s, &Heuristic).is_none());
    }

    #[test]
    fn old_images_become_placeholders() {
        let mut img = row(5, "user", "", "Аня");
        img.content_type = Some("image".into());
        img.image_path = Some("uploads/x.jpg".into());
        let es = entries(&[img.clone()], true, &HashSet::new(), &HashSet::new());
        assert_eq!(es[0]["content"], "Аня: [изображение пользователя]");
        assert!(es[0]["image_path"].is_null());
        let current = entries(&[img], true, &HashSet::from([5]), &HashSet::new());
        assert_eq!(current[0]["image_path"], "uploads/x.jpg");
    }

    #[test]
    fn snapshot_lines() {
        let mut bot = row(2, "assistant", "ответ", "");
        bot.is_addressed = false;
        let mut u = row(1, "user", "вопрос\nс переносом", "");
        u.author_username = Some("anya".into());
        let text = group_snapshot(&[u, bot], "Снап", 40);
        assert_eq!(
            text,
            "Краткий контекст последних сообщений:\n• @anya: вопрос с переносом\n🤖 Снап: ответ"
        );
    }
}
