//! Раздел «MCP»: серверы, права, подтверждение опасных инструментов, аудит.
//!
//! Добавлять серверы и менять команды запуска из Telegram нельзя: это запуск
//! программ на компьютере с ботом. Это делается в настройках приложения.

use std::collections::HashMap;

use serde_json::{Map, Value};
use snapmatch_core::store::mcp::{self as store, CallRow, DenialRow, ServerStatus};
use snapmatch_mcp::config::{ServerConfig, Transport};
use snapmatch_mcp::select::requires_confirmation;
use snapmatch_telegram::types::InlineKeyboardButton;

use super::theme::{Kind, Theme, ago};
use super::{Ctx, Screen, nav, on_off, show};
use crate::format::escape;

const ACCESS: &[(&str, &str)] = &[
    ("admin", "Админам"),
    ("private", "В личке"),
    ("group", "В группах"),
    ("secretary", "Секретарю"),
];

/// Серверы из настроек с их местом в списке (оно же адрес в кнопках).
fn servers(c: &Ctx<'_>) -> Vec<(usize, ServerConfig)> {
    c.settings
        .mcp
        .servers
        .iter()
        .enumerate()
        .filter_map(|(i, v)| ServerConfig::from_value(v).map(|s| (i, s)))
        .collect()
}

fn server_at(c: &Ctx<'_>, i: usize) -> Option<ServerConfig> {
    c.settings
        .mcp
        .servers
        .get(i)
        .and_then(ServerConfig::from_value)
}

fn display_name(s: &ServerConfig) -> String {
    if s.name.is_empty() {
        "без имени".into()
    } else {
        s.name.clone()
    }
}

/// Значок состояния: выключен / подключён / ошибка / ждёт первого вызова.
fn state_icon(s: &ServerConfig, connected: bool, status: Option<&ServerStatus>) -> &'static str {
    if !s.enabled {
        "⚫"
    } else if connected {
        "🟢"
    } else if status.is_some_and(|st| st.status == "failed") {
        "🔴"
    } else {
        "⚪"
    }
}

fn transport_name(t: Transport) -> &'static str {
    match t {
        Transport::Stdio => "stdio (процесс)",
        Transport::StreamableHttp => "streamable HTTP",
        Transport::Sse => "SSE (устарел, не поддерживается)",
        Transport::Other => "неизвестный",
    }
}

async fn statuses(c: &Ctx<'_>) -> anyhow::Result<HashMap<String, ServerStatus>> {
    let list = c.rt.db.run(|db| store::server_statuses(db)).await?;
    Ok(list.into_iter().map(|s| (s.server.clone(), s)).collect())
}

fn list_screen(
    c: &Ctx<'_>,
    t: &Theme,
    list: &[(usize, ServerConfig, bool)],
    st: &HashMap<String, ServerStatus>,
) -> Screen {
    let mcp = &c.settings.mcp;
    let l = snapmatch_mcp::config::Limits::from_settings(mcp);
    let mut lines = vec![
        format!("{} <b>MCP</b> · {}", t.icon("mcp"), on_off(t, mcp.enabled)),
        "Внешние инструменты для модели: поиск, погода, файлы и другое.".into(),
        format!(
            "Лимиты: {} вызовов на ответ · {} с на вызов · {} симв. результата",
            l.max_tool_calls_per_request, l.tool_timeout_seconds, l.max_tool_result_chars
        ),
        String::new(),
    ];
    if list.is_empty() {
        lines.push("Серверов нет. Добавить их можно в настройках приложения.".into());
    } else {
        lines.push("🟢 подключён · ⚪ ждёт · 🔴 ошибка · ⚫ выключен".into());
    }
    let mut rows: Vec<Vec<InlineKeyboardButton>> = vec![vec![t.button(
        if mcp.enabled { "on" } else { "off" },
        if mcp.enabled {
            "MCP включён"
        } else {
            "MCP выключен"
        },
        "menu:mcp:toggle",
        if mcp.enabled {
            Kind::Positive
        } else {
            Kind::Plain
        },
    )]];
    for (i, s, connected) in list {
        let icon = state_icon(s, *connected, st.get(&s.name));
        let name: String = display_name(s).chars().take(28).collect();
        rows.push(vec![t.button(
            "",
            &format!("{icon} {name} · {}", s.tools.len()),
            format!("menu:mcp:view:{i}"),
            Kind::Plain,
        )]);
    }
    rows.push(vec![t.button(
        "logs",
        "Вызовы и отказы",
        "menu:mcp:audit",
        Kind::Plain,
    )]);
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn card_screen(
    t: &Theme,
    i: usize,
    s: &ServerConfig,
    connected: bool,
    status: Option<&ServerStatus>,
) -> Screen {
    let mut lines = vec![format!(
        "{} <b>{}</b> {}",
        t.icon("mcp"),
        escape(&display_name(s)),
        state_icon(s, connected, status)
    )];
    if !s.description.is_empty() {
        lines.push(format!("<i>{}</i>", escape(&s.description)));
    }
    lines.push(format!("Транспорт: {}", transport_name(s.transport)));
    match s.transport {
        Transport::Stdio => {
            let cmd = std::iter::once(s.command.as_str())
                .chain(s.args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            let cmd: String = cmd.chars().take(300).collect();
            lines.push(format!("Команда: <code>{}</code>", escape(&cmd)));
        }
        _ => lines.push(format!("Адрес: <code>{}</code>", escape(&s.url))),
    }
    let env = s.masked_env();
    if !env.is_empty() {
        let env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        lines.push(format!(
            "Окружение: <code>{}</code>",
            escape(&env.join(" "))
        ));
    }
    lines.push(String::new());
    let state = if !s.enabled {
        "выключен".to_owned()
    } else if connected {
        "подключён".to_owned()
    } else {
        "не подключён (подключится при первом вызове)".to_owned()
    };
    lines.push(format!("Сейчас: {state}"));
    if let Some(st) = status {
        let when = ago(st.updated_at.as_deref(), false);
        let details: String = st.details.chars().take(400).collect();
        let status_name = match st.status.as_str() {
            "discovered" => "инструменты получены",
            "failed" => "ошибка",
            "stopped" => "остановлен",
            other => other,
        };
        lines.push(format!("Последнее событие: {status_name}, {when}"));
        if st.status == "failed" && !details.is_empty() {
            lines.push(format!(
                "<blockquote expandable>{}</blockquote>",
                escape(&details)
            ));
        }
    }
    let dangerous = s
        .tools
        .iter()
        .filter(|tl| requires_confirmation(&tl.name, tl.requires_confirmation))
        .count();
    lines.push(format!(
        "Инструментов: {}{}",
        s.tools.len(),
        if dangerous > 0 {
            format!(", из них {dangerous} только с подтверждением")
        } else {
            String::new()
        }
    ));
    let who: Vec<&str> = ACCESS
        .iter()
        .filter(|(k, _)| access_flag(s, k))
        .map(|(_, label)| *label)
        .collect();
    lines.push(format!(
        "Доступен: {}",
        if who.is_empty() {
            "никому".to_owned()
        } else {
            who.join(", ").to_lowercase()
        }
    ));

    let mut rows = vec![vec![t.button(
        if s.enabled { "on" } else { "off" },
        if s.enabled {
            "Включён"
        } else {
            "Выключен"
        },
        format!("menu:mcp:enable:{i}"),
        if s.enabled {
            Kind::Positive
        } else {
            Kind::Plain
        },
    )]];
    if s.enabled {
        rows.push(vec![
            t.button(
                "reload",
                if connected {
                    "Перезапустить"
                } else {
                    "Подключить"
                },
                format!("menu:mcp:refresh:{i}"),
                Kind::Primary,
            ),
            t.button(
                "pause",
                "Остановить",
                format!("menu:mcp:stop:{i}"),
                Kind::Plain,
            ),
        ]);
    }
    for pair in ACCESS.chunks(2) {
        rows.push(
            pair.iter()
                .map(|(k, label)| {
                    let v = access_flag(s, k);
                    t.button(
                        if v { "on" } else { "off" },
                        label,
                        format!("menu:mcp:access:{i}.{k}"),
                        if v { Kind::Positive } else { Kind::Plain },
                    )
                })
                .collect(),
        );
    }
    if !s.tools.is_empty() {
        rows.push(vec![t.button(
            "settings",
            "Инструменты",
            format!("menu:mcp:tools:{i}"),
            Kind::Plain,
        )]);
    }
    rows.push(nav(t, "menu:mcp:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn access_flag(s: &ServerConfig, key: &str) -> bool {
    match key {
        "admin" => s.access.admin,
        "private" => s.access.private,
        "group" => s.access.group,
        "secretary" => s.access.secretary,
        _ => false,
    }
}

fn tools_screen(t: &Theme, i: usize, s: &ServerConfig) -> Screen {
    let mut lines = vec![
        format!(
            "{} <b>Инструменты · {}</b>",
            t.icon("mcp"),
            escape(&display_name(s))
        ),
        "⚠️ — модель не сможет вызвать сама: нужно подтверждение. Нажмите, чтобы переключить."
            .into(),
        String::new(),
    ];
    let mut rows = Vec::new();
    for (j, tool) in s.tools.iter().enumerate().take(40) {
        let confirm = requires_confirmation(&tool.name, tool.requires_confirmation);
        let desc: String = tool.description.chars().take(120).collect();
        lines.push(format!(
            "{} <code>{}</code>{}",
            if confirm { "⚠️" } else { "✅" },
            escape(&tool.name),
            if desc.is_empty() {
                String::new()
            } else {
                format!(" — {}", escape(&desc))
            }
        ));
        let name: String = tool.name.chars().take(30).collect();
        rows.push(vec![t.button(
            "",
            &format!("{} {name}", if confirm { "⚠️" } else { "✅" }),
            format!("menu:mcp:confirm:{i}.{j}"),
            if confirm { Kind::Danger } else { Kind::Plain },
        )]);
    }
    if s.tools.len() > 40 {
        lines.push(format!("…и ещё {}", s.tools.len() - 40));
    }
    rows.push(nav(t, &format!("menu:mcp:view:{i}")));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn audit_screen(t: &Theme, calls: &[CallRow], denials: &[DenialRow]) -> Screen {
    let mut lines = vec![format!("{} <b>MCP · вызовы и отказы</b>", t.icon("logs"))];
    lines.push(String::new());
    lines.push("<b>Последние вызовы</b>".into());
    if calls.is_empty() {
        lines.push("Пока не было.".into());
    }
    for call in calls {
        let icon = match call.status.as_str() {
            "completed" => "✅",
            "rejected" => "⛔",
            _ => "❌",
        };
        let ms = call
            .duration_ms
            .map(|d| format!(" · {d} мс"))
            .unwrap_or_default();
        let mut line = format!(
            "{icon} <code>{}__{}</code> · {}{ms}",
            escape(&call.server),
            escape(&call.tool),
            ago(call.created_at.as_deref(), false)
        );
        if !call.error.is_empty() && call.status != "completed" {
            let e: String = call.error.chars().take(120).collect();
            line.push_str(&format!("\n   {}", escape(&e)));
        }
        lines.push(line);
    }
    lines.push(String::new());
    lines.push("<b>Отказы в доступе</b>".into());
    if denials.is_empty() {
        lines.push("Не было.".into());
    }
    for d in denials {
        let what = if d.server.is_empty() {
            d.tool.clone()
        } else {
            format!("{}__{}", d.server, d.tool)
        };
        let reason = match d.reason.as_str() {
            "max_tool_calls_per_request exceeded" => "лимит вызовов на ответ",
            "tool not allowed or ambiguous for request" => "не разрешён в этом чате",
            "tool requires explicit user confirmation" => "нужно подтверждение",
            other => other,
        };
        let who = d.actor.map(|a| format!(" · от {a}")).unwrap_or_default();
        lines.push(format!(
            "⛔ <code>{}</code> · {}{who} · {}",
            escape(&what),
            escape(reason),
            ago(d.created_at.as_deref(), false)
        ));
    }
    Screen {
        text: lines.join("\n"),
        rows: vec![
            vec![t.button("reload", "Обновить", "menu:mcp:audit", Kind::Plain)],
            nav(t, "menu:mcp:open"),
        ],
    }
}

/// Изменить запись сервера в настройках.
fn edit_server(
    c: &Ctx<'_>,
    i: usize,
    f: impl FnOnce(&mut Map<String, Value>) + Send,
) -> anyhow::Result<()> {
    c.rt.update_settings(move |s| {
        if let Some(m) = s.mcp.servers.get_mut(i).and_then(Value::as_object_mut) {
            f(m);
        }
    })?;
    Ok(())
}

fn flip_bool(m: &mut Map<String, Value>, key: &str, default: bool) {
    let v = m.get(key).and_then(Value::as_bool).unwrap_or(default);
    m.insert(key.into(), Value::Bool(!v));
}

async fn show_card(c: &Ctx<'_>, chat_id: i64, edit: Option<i64>, i: usize) -> anyhow::Result<()> {
    let Some(s) = server_at(c, i) else {
        return show_list(c, chat_id, edit).await;
    };
    let connected = c.rt.mcp.is_connected(&s.name).await;
    let st = statuses(c).await?;
    show(c, chat_id, edit, None, |_, t| {
        card_screen(t, i, &s, connected, st.get(&s.name))
    })
    .await?;
    Ok(())
}

async fn show_list(c: &Ctx<'_>, chat_id: i64, edit: Option<i64>) -> anyhow::Result<()> {
    let mut list = Vec::new();
    for (i, s) in servers(c) {
        let connected = c.rt.mcp.is_connected(&s.name).await;
        list.push((i, s, connected));
    }
    let st = statuses(c).await?;
    show(c, chat_id, edit, None, |c, t| list_screen(c, t, &list, &st)).await?;
    Ok(())
}

/// Кнопки раздела. Возвращает текст всплывашки.
pub(super) async fn route(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    action: &str,
    arg: &str,
) -> anyhow::Result<Option<String>> {
    let (index, sub) = match arg.split_once('.') {
        Some((a, b)) => (a.parse::<usize>().ok(), b),
        None => (arg.parse::<usize>().ok(), ""),
    };
    match (action, index) {
        ("toggle", _) => {
            c.rt.update_settings(|s| s.mcp.enabled = !s.mcp.enabled)?;
            let c = c.fresh();
            tracing::info!(
                enabled = c.settings.mcp.enabled,
                by = c.user.telegram_id,
                "MCP переключён из меню"
            );
            show_list(&c, chat_id, edit).await?;
            Ok(Some(
                if c.settings.mcp.enabled {
                    "MCP включён"
                } else {
                    "MCP выключен"
                }
                .into(),
            ))
        }
        ("audit", _) => {
            let calls = c.rt.db.run(|db| store::recent_calls(db, 8)).await?;
            let denials = c.rt.db.run(|db| store::recent_denials(db, 6)).await?;
            show(c, chat_id, edit, None, |_, t| {
                audit_screen(t, &calls, &denials)
            })
            .await?;
            Ok(None)
        }
        (_, None) => {
            show_list(c, chat_id, edit).await?;
            Ok(None)
        }
        (action, Some(i)) => {
            let Some(server) = server_at(c, i) else {
                show_list(c, chat_id, edit).await?;
                return Ok(Some("Сервер не найден — список обновлён.".into()));
            };
            let name = server.name.clone();
            let toast = match action {
                "enable" => {
                    edit_server(c, i, |m| flip_bool(m, "enabled", false))?;
                    tracing::info!(server = %name, by = c.user.telegram_id, "MCP-сервер переключён из меню");
                    Some(
                        if server.enabled {
                            "Сервер выключен"
                        } else {
                            "Сервер включён"
                        }
                        .to_owned(),
                    )
                }
                "access" if ACCESS.iter().any(|(k, _)| *k == sub) => {
                    let key = sub.to_owned();
                    edit_server(c, i, move |m| {
                        let acc = m
                            .entry("access")
                            .or_insert_with(|| Value::Object(Map::new()));
                        if !acc.is_object() {
                            *acc = Value::Object(Map::new());
                        }
                        if let Some(acc) = acc.as_object_mut() {
                            flip_bool(acc, &key, key == "admin");
                        }
                    })?;
                    Some("Права изменены".to_owned())
                }
                "confirm" => {
                    let Some(tool) = sub.parse::<usize>().ok().and_then(|j| server.tools.get(j))
                    else {
                        return Ok(Some("Инструмент не найден.".into()));
                    };
                    let tool_name = tool.name.clone();
                    let now = requires_confirmation(&tool.name, tool.requires_confirmation);
                    edit_server(c, i, move |m| {
                        if let Some(list) = m.get_mut("tools").and_then(Value::as_array_mut)
                            && let Some(entry) =
                                list.iter_mut().filter_map(Value::as_object_mut).find(|t| {
                                    t.get("name").and_then(Value::as_str).map(str::trim)
                                        == Some(tool_name.as_str())
                                })
                        {
                            entry.insert("requires_confirmation".into(), Value::Bool(!now));
                        }
                    })?;
                    let c = c.fresh();
                    if let Some(s) = server_at(&c, i) {
                        show(&c, chat_id, edit, None, |_, t| tools_screen(t, i, &s)).await?;
                    }
                    return Ok(Some(
                        if now {
                            "Можно вызывать без подтверждения"
                        } else {
                            "Только с подтверждением"
                        }
                        .into(),
                    ));
                }
                "tools" => {
                    show(c, chat_id, edit, None, |_, t| tools_screen(t, i, &server)).await?;
                    return Ok(None);
                }
                "stop" => {
                    let stopped = c.rt.mcp.stop(&name).await;
                    Some(
                        if stopped {
                            "Остановлен"
                        } else {
                            "Он и не был запущен"
                        }
                        .to_owned(),
                    )
                }
                "refresh" => {
                    show(c, chat_id, edit, None, |_, t| Screen {
                        text: format!(
                            "{} <b>{}</b>\nПодключаюсь и запрашиваю инструменты… Это может занять до 20 секунд.",
                            t.icon("mcp"),
                            escape(&display_name(&server))
                        ),
                        rows: vec![],
                    })
                    .await?;
                    c.rt.mcp.stop(&name).await;
                    // Подключение берёт настройки из рантайма: включённость могла поменяться только что.
                    c.rt.mcp.reload(&c.settings);
                    match c.rt.mcp.discover(&name).await {
                        Ok(d) => {
                            let tools = d.tools.clone();
                            let n = tools.len();
                            let key = name.clone();
                            c.rt.update_settings(move |s| {
                                snapmatch_mcp::runtime::store_tools(
                                    &mut s.mcp.servers,
                                    &key,
                                    &tools,
                                );
                            })?;
                            tracing::info!(server = %name, tools = n, "MCP-сервер подключён из меню");
                            Some(format!("Подключён, инструментов: {n}"))
                        }
                        Err(e) => {
                            tracing::warn!(server = %name, "MCP-сервер не подключился: {e}");
                            Some("Не удалось подключиться — подробности в карточке".to_owned())
                        }
                    }
                }
                _ => None,
            };
            let c = c.fresh();
            show_card(&c, chat_id, edit, i).await?;
            Ok(toast)
        }
    }
}
