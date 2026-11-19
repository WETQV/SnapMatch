//! Админка и личное меню в Telegram (`/menu`). Новая версия по `docs/rust/TG_ADMIN_PANEL.md`:
//! цвет по смыслу, человеческие тексты, кастомные эмодзи. Callback-данные совместимы с 1.0.x
//! (`menu:<раздел>:<действие>[:арг]`), так что кнопки в старых сообщениях продолжают работать.

pub mod theme;

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use snapmatch_core::settings::Settings;
use snapmatch_core::store::users::{self, User};
use snapmatch_telegram::types::{
    CallbackQuery, ChatType, InlineKeyboardButton, InlineKeyboardMarkup, Message,
};
use snapmatch_telegram::{SendMessage, TgError};

use crate::access::{self, Role};
use crate::format::escape;
use crate::runtime::Runtime;
use theme::{Kind, Theme, bar, compact, duration};

// ── сессии ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
struct Session {
    message_id: i64,
    touched: Instant,
}

/// Чего меню ждёт от пользователя текстом.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pending {
    EmojiPack,
}

#[derive(Debug, Default)]
pub struct MenuState {
    sessions: Mutex<HashMap<(i64, i64), Session>>,
    pending: Mutex<HashMap<(i64, i64), Pending>>,
}

impl MenuState {
    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Сколько живёт неактивное меню. В 1.0.x отсчёт шёл от открытия меню, и активно
/// используемое меню «устаревало» посреди работы; здесь — от последнего нажатия.
fn ttl(settings: &Settings, group: bool) -> Duration {
    let secs = u64::from(settings.telegram_menu.delete_menu_after_seconds.max(30));
    Duration::from_secs(if group { secs.min(120) } else { secs })
}

// ── экран ───────────────────────────────────────────────────────────────

struct Screen {
    text: String,
    rows: Vec<Vec<InlineKeyboardButton>>,
}

impl Screen {
    fn markup(&self) -> InlineKeyboardMarkup {
        InlineKeyboardMarkup {
            inline_keyboard: self.rows.clone(),
        }
    }
}

/// Всё, что нужно экранам.
struct Ctx<'a> {
    rt: &'a Arc<Runtime>,
    settings: Arc<Settings>,
    role: Role,
    user: User,
    group: bool,
}

impl Ctx<'_> {
    fn admin(&self) -> bool {
        self.role == Role::Admin
    }
}

fn nav(t: &Theme, back: &str) -> Vec<InlineKeyboardButton> {
    let mut row = vec![t.button("back", "Назад", back, Kind::Plain)];
    if back != "menu:root:open" {
        row.push(t.button("home", "Главное", "menu:root:open", Kind::Plain));
    }
    row
}

fn on_off(t: &Theme, v: bool) -> String {
    if v { t.icon("on") } else { t.icon("off") }
}

fn main_screen(c: &Ctx<'_>, t: &Theme) -> Screen {
    let name = c
        .user
        .first_name
        .clone()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| c.user.display_name());
    let (pending, running) = c.rt.scheduler.counts();
    let queue = match (pending, running) {
        (0, 0) => "в очереди пусто".to_owned(),
        (0, r) => format!("отвечаю на {r}"),
        (p, r) => format!("отвечаю на {r}, ждут {p}"),
    };
    let mut lines = vec![format!(
        "{} <b>Привет, {}!</b>",
        t.icon("greet"),
        escape(&name)
    )];
    let paused = c.rt.paused.load(Ordering::Relaxed);
    if c.admin() {
        let state = if paused {
            "на паузе".to_owned()
        } else {
            format!("работает {}", duration(c.rt.started_at.elapsed().as_secs()))
        };
        lines.push(format!("Бот {state} · {queue}"));
        let s = &c.rt.stats;
        lines.push(format!(
            "За сеанс: {} запросов · {} токенов",
            s.requests.load(Ordering::Relaxed),
            compact(
                s.input_tokens.load(Ordering::Relaxed) + s.output_tokens.load(Ordering::Relaxed)
            )
        ));
    } else {
        lines.push(if paused {
            "Бот сейчас на паузе.".into()
        } else {
            format!("Бот на связи · {queue}")
        });
    }

    let mut rows = Vec::new();
    if c.admin() {
        rows.push(vec![
            t.button("status", "Сводка", "menu:status:view", Kind::Primary),
            t.button("models", "Модели", "menu:models:open", Kind::Plain),
        ]);
        rows.push(vec![
            t.button("users", "Пользователи", "menu:users:open", Kind::Plain),
            t.button("mcp", "MCP", "menu:mcp:open", Kind::Plain),
        ]);
        rows.push(vec![
            t.button(
                "secretaries",
                "Секретари",
                "menu:admin_secretaries:open",
                Kind::Plain,
            ),
            t.button("logs", "Журнал", "menu:logs:open", Kind::Plain),
        ]);
        rows.push(vec![
            t.button(
                "appearance",
                "Оформление",
                "menu:appearance:open",
                Kind::Plain,
            ),
            t.button("settings", "Настройки", "menu:settings:open", Kind::Plain),
        ]);
        rows.push(vec![if paused {
            t.button(
                "resume",
                "Продолжить отвечать",
                "menu:server:resume",
                Kind::Positive,
            )
        } else {
            t.button("pause", "Пауза", "menu:server:pause", Kind::Danger)
        }]);
    } else {
        rows.push(vec![
            t.button("history", "История", "menu:history:open", Kind::Plain),
            t.button(
                "settings",
                "Мои настройки",
                "menu:user_settings:open",
                Kind::Plain,
            ),
        ]);
    }
    if c.admin() && c.group {
        rows.push(vec![t.button(
            "history",
            "История группы",
            "menu:history:open",
            Kind::Plain,
        )]);
    }
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn summary_screen(c: &Ctx<'_>, t: &Theme) -> Screen {
    let s = &c.rt.stats;
    let (pending, running) = c.rt.scheduler.counts();
    let mut lines = vec![
        format!("{} <b>Сводка</b>", t.icon("status")),
        String::new(),
        format!(
            "Работает: {}",
            duration(c.rt.started_at.elapsed().as_secs())
        ),
        format!(
            "Запросов: {} · ошибок: {}",
            s.requests.load(Ordering::Relaxed),
            s.errors.load(Ordering::Relaxed)
        ),
        format!(
            "Токены: {} вход · {} выход",
            compact(s.input_tokens.load(Ordering::Relaxed)),
            compact(s.output_tokens.load(Ordering::Relaxed))
        ),
        format!("Очередь: отвечаю на {running}, ждут {pending}"),
        String::new(),
        "<b>Модели</b>".into(),
    ];
    let configs: HashMap<&str, u32> = c
        .settings
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.max_concurrent_requests))
        .collect();
    let stats = c.rt.pool().stats();
    if stats.is_empty() {
        lines.push(format!("{} Нет подключённых моделей", t.icon("warning")));
    }
    for (id, st) in stats {
        let max = configs.get(id.as_str()).copied().unwrap_or(1);
        lines.push(format!(
            "<code>{}</code> {} {}/{max} · {} запр.",
            escape(&id),
            bar(st.active, max, 4),
            st.active,
            st.requests
        ));
    }
    Screen {
        text: lines.join("\n"),
        rows: vec![
            vec![t.button("reload", "Обновить", "menu:status:view", Kind::Primary)],
            nav(t, "menu:root:open"),
        ],
    }
}

fn strategy_name(s: &str) -> &'static str {
    match s {
        "random_weighted" => "случайно по весам",
        "least_used" => "наименее загруженная",
        _ => "по очереди",
    }
}

fn models_screen(c: &Ctx<'_>, t: &Theme) -> Screen {
    let models = &c.settings.models;
    let active = models.iter().filter(|m| m.active).count();
    let stats: HashMap<String, snapmatch_llm::pool::ModelStats> =
        c.rt.pool().stats().into_iter().collect();
    let mut lines = vec![
        format!(
            "{} <b>Модели</b> · включено {active} из {}",
            t.icon("models"),
            models.len()
        ),
        String::new(),
    ];
    for m in models {
        let state = if !m.active {
            "выключена".to_owned()
        } else {
            let st = stats.get(&m.id).cloned().unwrap_or_default();
            format!(
                "{} {}/{}",
                bar(st.active, m.max_concurrent_requests, 4),
                st.active,
                m.max_concurrent_requests
            )
        };
        let vision = if m.supports_vision {
            " · видит картинки"
        } else {
            ""
        };
        lines.push(format!(
            "{} <code>{}</code>\n    {state}{vision}",
            on_off(t, m.active),
            escape(&m.id)
        ));
    }
    lines.push(String::new());
    lines.push(format!(
        "Распределение: {}",
        strategy_name(&c.settings.load_balancing_strategy)
    ));

    let mut rows: Vec<Vec<InlineKeyboardButton>> = models
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let short: String = m.id.chars().take(28).collect();
            vec![t.button(
                if m.active { "on" } else { "off" },
                &short,
                format!("menu:models:toggle:{i}"),
                if m.active {
                    Kind::Positive
                } else {
                    Kind::Plain
                },
            )]
        })
        .collect();
    let busy = c.rt.scheduler.counts().1;
    let mut reload = t.button(
        "reload",
        "Перезагрузить модели",
        "menu:models:reload",
        Kind::Primary,
    );
    if busy > 0 {
        reload = reload.disabled();
        lines.push(format!(
            "\n{} Перезагрузка недоступна, пока идёт {busy} запрос(ов).",
            t.icon("warning")
        ));
    }
    rows.push(vec![t.button(
        "",
        &format!(
            "Распределение: {}",
            strategy_name(&c.settings.load_balancing_strategy)
        ),
        "menu:models:strategy",
        Kind::Plain,
    )]);
    rows.push(vec![reload]);
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

/// Глобальные переключатели (ключи — как в 1.0.x).
const TOGGLES: &[(&str, &str)] = &[
    ("accept_bot_messages", "Отвечать другим ботам"),
    ("respond_only_on_mention", "В группах только по @"),
    ("reject_empty_mentions", "Просить текст к пустому @"),
    ("group_parallel_mode", "Группы параллельно"),
    ("stream_mode", "Печатать ответ по ходу"),
    ("format_markdown", "Форматирование"),
    ("telegram_menu_enabled", "Меню /menu"),
    ("colored_buttons_enabled", "Цветные кнопки и эмодзи"),
];

fn toggle_value(s: &Settings, key: &str) -> Option<bool> {
    Some(match key {
        "accept_bot_messages" => s.accept_bot_messages,
        "respond_only_on_mention" => s.respond_only_on_mention,
        "reject_empty_mentions" => s.reject_empty_mentions,
        "group_parallel_mode" => s.group_parallel_mode,
        "stream_mode" => s.stream_mode,
        "format_markdown" | "format_html" => s.format_markdown || s.format_html,
        "telegram_menu_enabled" => s.telegram_menu.enabled,
        "colored_buttons_enabled" => s.telegram_menu.colored_buttons_enabled,
        _ => return None,
    })
}

fn flip(s: &mut Settings, key: &str) {
    match key {
        "accept_bot_messages" => s.accept_bot_messages ^= true,
        "respond_only_on_mention" => s.respond_only_on_mention ^= true,
        "reject_empty_mentions" => s.reject_empty_mentions ^= true,
        "group_parallel_mode" => s.group_parallel_mode ^= true,
        "stream_mode" => s.stream_mode ^= true,
        "format_markdown" | "format_html" => {
            let v = !(s.format_markdown || s.format_html);
            s.format_markdown = v;
            s.format_html = v;
        }
        "telegram_menu_enabled" => s.telegram_menu.enabled ^= true,
        "colored_buttons_enabled" => s.telegram_menu.colored_buttons_enabled ^= true,
        _ => {}
    }
}

fn settings_screen(c: &Ctx<'_>, t: &Theme) -> Screen {
    let rows = TOGGLES
        .iter()
        .map(|(key, label)| {
            let v = toggle_value(&c.settings, key).unwrap_or(false);
            vec![t.button(
                if v { "on" } else { "off" },
                label,
                format!("menu:settings:toggle:{key}"),
                if v { Kind::Positive } else { Kind::Plain },
            )]
        })
        .chain(std::iter::once(nav(t, "menu:root:open")))
        .collect();
    Screen {
        text: format!(
            "{} <b>Настройки</b>\nНажми, чтобы включить или выключить. Действует сразу.",
            t.icon("settings")
        ),
        rows,
    }
}

fn user_settings_screen(c: &Ctx<'_>, t: &Theme) -> Screen {
    let prefs = c.user.preferences_map();
    let value = |key: &str, global: bool| {
        prefs
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(global)
    };
    let stream = value("stream_mode", c.settings.stream_mode);
    let fmt = value("format_markdown", c.settings.format_markdown);
    let rows = vec![
        vec![t.button(
            if stream { "on" } else { "off" },
            "Печатать ответ по ходу",
            "menu:user_settings:toggle:stream_mode",
            if stream { Kind::Positive } else { Kind::Plain },
        )],
        vec![t.button(
            if fmt { "on" } else { "off" },
            "Форматирование",
            "menu:user_settings:toggle:format_markdown",
            if fmt { Kind::Positive } else { Kind::Plain },
        )],
        nav(t, "menu:root:open"),
    ];
    Screen {
        text: format!(
            "{} <b>Мои настройки</b>\nТолько для тебя, остальных не касается.",
            t.icon("settings")
        ),
        rows,
    }
}

fn history_screen(c: &Ctx<'_>, t: &Theme) -> Screen {
    let what = if c.group {
        "Удалю обращения к боту и его ответы в этой группе. Остальная переписка останется."
    } else {
        "Удалю нашу переписку в этом чате — я забуду, о чём мы говорили."
    };
    Screen {
        text: format!("{} <b>История</b>\n{what}", t.icon("history")),
        rows: vec![
            vec![t.button(
                "trash",
                "Очистить историю",
                "menu:history:clear_confirm",
                Kind::Danger,
            )],
            nav(t, "menu:root:open"),
        ],
    }
}

fn confirm_screen(t: &Theme, question: &str, yes: &str, back: &str) -> Screen {
    Screen {
        text: format!(
            "{} <b>{}</b>\nОтменить это будет нельзя.",
            t.icon("warning"),
            escape(question)
        ),
        rows: vec![vec![
            t.button("", "Да, удалить", yes, Kind::Danger),
            t.button("", "Отмена", back, Kind::Plain),
        ]],
    }
}

fn appearance_screen(c: &Ctx<'_>, t: &Theme) -> Screen {
    let custom = c.settings.telegram_menu.custom_emoji_ids.len();
    let broken = c.rt.custom_emoji_broken.load(Ordering::Relaxed);
    let mut lines = vec![
        format!("{} <b>Оформление</b>", t.icon("appearance")),
        String::new(),
        format!(
            "Цветные кнопки: {}",
            if c.settings.telegram_menu.colored_buttons_enabled {
                "включены"
            } else {
                "выключены"
            }
        ),
        format!("Своих эмодзи: {custom} из {}", theme::SLOTS.len()),
    ];
    if broken {
        lines.push(format!("{} Telegram сейчас не принимает кастомные эмодзи (нужен Premium у владельца бота) — показываю обычные.", t.icon("warning")));
    }
    lines.push(String::new());
    lines.push("Чтобы поставить анимированные эмодзи, нажми «Загрузить пак» и пришли ссылку вида <code>t.me/addemoji/имя</code>. Я сам разложу эмодзи по местам.".into());
    let mut rows = vec![vec![t.button(
        "appearance",
        "Загрузить пак",
        "menu:appearance:pack",
        Kind::Primary,
    )]];
    if custom > 0 {
        rows.push(vec![t.button(
            "trash",
            "Вернуть обычные",
            "menu:appearance:reset",
            Kind::Danger,
        )]);
    }
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn soon_screen(t: &Theme, section: &str) -> Screen {
    Screen {
        text: format!(
            "{} <b>{}</b>\nЭтот раздел переезжает в новую админку и скоро появится.",
            t.icon("warning"),
            escape(section)
        ),
        rows: vec![nav(t, "menu:root:open")],
    }
}

// ── показ ───────────────────────────────────────────────────────────────

fn theme_for(rt: &Runtime, settings: &Settings) -> Theme {
    Theme::from_settings(
        &settings.telegram_menu,
        !rt.custom_emoji_broken.load(Ordering::Relaxed),
    )
}

/// Показать экран: правкой меню или новым сообщением. Если Telegram отверг кастомные
/// эмодзи, повторяем без них и запоминаем до перезапуска.
async fn show(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    reply_to: Option<i64>,
    render: impl Fn(&Ctx<'_>, &Theme) -> Screen,
) -> Result<Option<i64>, TgError> {
    let theme = theme_for(c.rt, &c.settings);
    let attempt = |t: &Theme| {
        let s = render(c, t);
        async move {
            match edit {
                Some(id) => {
                    c.rt.bot
                        .edit_message_text(chat_id, id, &s.text, Some("HTML"), Some(&s.markup()))
                        .await
                        .map(|()| Some(id))
                }
                None => {
                    let mut m = SendMessage::new(chat_id, s.text.clone());
                    m.parse_mode = Some("HTML".into());
                    m.reply_markup = Some(s.markup());
                    if let Some(r) = reply_to {
                        m = m.reply_to(r);
                    }
                    c.rt.bot
                        .send_message(&m)
                        .await
                        .map(|sent| Some(sent.message_id))
                }
            }
        }
    };
    match attempt(&theme).await {
        Err(e) if theme.has_custom() => {
            tracing::warn!(error = %e, "кастомные эмодзи не приняты, показываю обычные");
            c.rt.custom_emoji_broken.store(true, Ordering::Relaxed);
            attempt(&theme.plain()).await
        }
        other => other,
    }
}

async fn context<'a>(
    rt: &'a Arc<Runtime>,
    from: &snapmatch_telegram::types::User,
    chat_kind: ChatType,
) -> anyhow::Result<Ctx<'a>> {
    let (id, username, first, last) = (
        from.id,
        from.username.clone(),
        from.first_name.clone(),
        from.last_name.clone(),
    );
    let user = rt
        .db
        .run(move |c| users::ensure(c, id, username.as_deref(), Some(&first), last.as_deref()))
        .await?;
    let settings = rt.settings();
    let role = access::role(&settings, Some(&user), from.id, None);
    Ok(Ctx {
        rt,
        settings,
        role,
        user,
        group: chat_kind.is_group(),
    })
}

/// `/menu`: новое меню; предыдущее меню этого человека в этом чате убирается.
pub async fn open(rt: &Arc<Runtime>, m: &Message) -> anyhow::Result<()> {
    let Some(from) = m.from.as_ref() else {
        return Ok(());
    };
    let c = context(rt, from, m.chat.kind).await?;
    if !c.settings.telegram_menu.enabled {
        rt.bot
            .send_message(
                &SendMessage::new(m.chat.id, "Меню отключено в настройках.").reply_to(m.message_id),
            )
            .await?;
        return Ok(());
    }
    if c.group && !c.settings.telegram_menu.allow_group_menu {
        rt.bot
            .send_message(
                &SendMessage::new(
                    m.chat.id,
                    "Меню в группах отключено. Открой /menu в личке со мной.",
                )
                .reply_to(m.message_id),
            )
            .await?;
        return Ok(());
    }
    let key = (from.id, m.chat.id);
    let previous = MenuState::lock(&rt.menu.sessions).remove(&key);
    if let Some(prev) = previous {
        let _ = rt.bot.delete_message(m.chat.id, prev.message_id).await;
    }
    if let Some(id) = show(&c, m.chat.id, None, Some(m.message_id), main_screen).await? {
        MenuState::lock(&rt.menu.sessions).insert(
            key,
            Session {
                message_id: id,
                touched: Instant::now(),
            },
        );
    }
    Ok(())
}

/// Нажатие кнопки меню.
pub async fn on_callback(rt: &Arc<Runtime>, q: CallbackQuery) -> anyhow::Result<()> {
    let data = q.data.clone().unwrap_or_default();
    let Some((chat_id, message_id)) = q.origin() else {
        rt.bot
            .answer_callback_query(&q.id, Some("Меню устарело, открой /menu заново."), false)
            .await?;
        return Ok(());
    };
    if !data.starts_with("menu:") || q.from.is_bot {
        rt.bot.answer_callback_query(&q.id, None, false).await?;
        return Ok(());
    }
    let chat_kind = q
        .message
        .as_ref()
        .and_then(|m| m.pointer("/chat/type"))
        .and_then(|v| serde_json::from_value::<ChatType>(v.clone()).ok())
        .unwrap_or(ChatType::Private);
    let c = context(rt, &q.from, chat_kind).await?;

    // Устаревание: меню этого человека — только последнее, и только пока им пользуются.
    let key = (q.from.id, chat_id);
    let expired = {
        let mut sessions = MenuState::lock(&rt.menu.sessions);
        match sessions.get_mut(&key) {
            Some(s)
                if s.message_id == message_id
                    && s.touched.elapsed() <= ttl(&c.settings, c.group) =>
            {
                s.touched = Instant::now();
                false
            }
            Some(s) if s.message_id == message_id => true,
            Some(_) => true,
            None => {
                sessions.insert(
                    key,
                    Session {
                        message_id,
                        touched: Instant::now(),
                    },
                );
                false
            }
        }
    };
    if expired {
        rt.bot
            .answer_callback_query(&q.id, Some("Меню устарело, открой /menu заново."), false)
            .await?;
        let _ = rt.bot.delete_message(chat_id, message_id).await;
        return Ok(());
    }

    let mut toast: Option<String> = None;
    let parts: Vec<&str> = data.split(':').collect();
    let section = parts.get(1).copied().unwrap_or("");
    let action = parts.get(2).copied().unwrap_or("");
    let arg = parts.get(3).copied().unwrap_or("");
    let admin_only = !matches!(section, "root" | "history" | "user_settings" | "status");
    if admin_only && !c.admin() {
        rt.bot
            .answer_callback_query(&q.id, Some("Это только для администраторов."), true)
            .await?;
        return Ok(());
    }

    let edit = Some(message_id);
    let shown = match (section, action) {
        ("root", _) => show(&c, chat_id, edit, None, main_screen).await,
        ("status", _) if c.admin() => show(&c, chat_id, edit, None, summary_screen).await,
        ("status", _) => show(&c, chat_id, edit, None, main_screen).await,
        ("server", "pause" | "resume") => {
            let pause = action == "pause";
            rt.paused.store(pause, Ordering::Relaxed);
            tracing::info!(by = q.from.id, pause, "пауза бота из меню");
            toast = Some(
                if pause {
                    "Бот на паузе: сообщения сохраняются, но я не отвечаю."
                } else {
                    "Снова отвечаю."
                }
                .into(),
            );
            show(&c, chat_id, edit, None, main_screen).await
        }
        ("history", "open") => show(&c, chat_id, edit, None, history_screen).await,
        ("history", "clear_confirm") => {
            let q_text = if c.group {
                "Очистить историю бота в этой группе?"
            } else {
                "Очистить нашу историю?"
            };
            show(&c, chat_id, edit, None, |_, t| {
                confirm_screen(t, q_text, "menu:history:clear", "menu:history:open")
            })
            .await
        }
        ("history", "clear") => {
            let deleted = rt.clear_history(chat_id, c.group, c.user.id).await?;
            toast = Some(format!("Готово, удалено сообщений: {deleted}"));
            show(&c, chat_id, edit, None, main_screen).await
        }
        ("user_settings", "toggle") if users::PREFERENCE_KEYS.contains(&arg) => {
            let current = c
                .user
                .preferences_map()
                .get(arg)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(match arg {
                    "stream_mode" => c.settings.stream_mode,
                    _ => c.settings.format_markdown,
                });
            let (uid, key) = (c.user.id, arg.to_owned());
            rt.db
                .run(move |db| {
                    let mut changes = vec![(key.as_str(), !current)];
                    if key == "format_markdown" {
                        changes.push(("format_html", !current));
                    }
                    users::update_preferences(db, uid, &changes)
                })
                .await?;
            let c = context(rt, &q.from, chat_kind).await?;
            show(&c, chat_id, edit, None, user_settings_screen).await
        }
        ("user_settings", _) => show(&c, chat_id, edit, None, user_settings_screen).await,
        ("models", "toggle") => {
            if let Ok(i) = arg.parse::<usize>() {
                rt.update_settings(|s| {
                    if let Some(m) = s.models.get_mut(i) {
                        m.active ^= true;
                    }
                })?;
                rt.reload()?;
            }
            let c = context(rt, &q.from, chat_kind).await?;
            show(&c, chat_id, edit, None, models_screen).await
        }
        ("models", "strategy") => {
            rt.update_settings(|s| {
                s.load_balancing_strategy = match s.load_balancing_strategy.as_str() {
                    "round_robin" => "random_weighted",
                    "random_weighted" => "least_used",
                    _ => "round_robin",
                }
                .into();
            })?;
            rt.reload()?;
            let c = context(rt, &q.from, chat_kind).await?;
            show(&c, chat_id, edit, None, models_screen).await
        }
        ("models", "reload") => {
            let ids = rt.reload()?;
            toast = Some(format!("Модели перезагружены: {}", ids.len()));
            show(&c, chat_id, edit, None, models_screen).await
        }
        ("models", _) => show(&c, chat_id, edit, None, models_screen).await,
        ("settings", "toggle") if toggle_value(&c.settings, arg).is_some() => {
            let key = arg.to_owned();
            rt.update_settings(move |s| flip(s, &key))?;
            let c = context(rt, &q.from, chat_kind).await?;
            show(&c, chat_id, edit, None, settings_screen).await
        }
        ("settings", _) => show(&c, chat_id, edit, None, settings_screen).await,
        ("appearance", "pack") => {
            MenuState::lock(&rt.menu.pending).insert((q.from.id, chat_id), Pending::EmojiPack);
            toast = Some("Пришли ссылку t.me/addemoji/… следующим сообщением".into());
            show(&c, chat_id, edit, None, appearance_screen).await
        }
        ("appearance", "reset") => {
            rt.update_settings(|s| s.telegram_menu.custom_emoji_ids.clear())?;
            rt.custom_emoji_broken.store(false, Ordering::Relaxed);
            let c = context(rt, &q.from, chat_kind).await?;
            show(&c, chat_id, edit, None, appearance_screen).await
        }
        ("appearance", _) => show(&c, chat_id, edit, None, appearance_screen).await,
        (other, _) => {
            let name = match other {
                "users" => "Пользователи",
                "mcp" => "MCP",
                "admin_secretaries" | "secretary" => "Секретари",
                "logs" | "actions" => "Журнал",
                "group" => "Группа",
                _ => "Раздел",
            };
            show(&c, chat_id, edit, None, |_, t| soon_screen(t, name)).await
        }
    };
    rt.bot
        .answer_callback_query(&q.id, toast.as_deref(), false)
        .await?;
    shown?;
    Ok(())
}

/// Текст, который меню ждало (ссылка на пак эмодзи). `true` — сообщение съедено меню.
pub async fn consume_input(rt: &Arc<Runtime>, m: &Message) -> anyhow::Result<bool> {
    let Some(from) = m.from.as_ref() else {
        return Ok(false);
    };
    let key = (from.id, m.chat.id);
    let pending = MenuState::lock(&rt.menu.pending).remove(&key);
    let Some(Pending::EmojiPack) = pending else {
        return Ok(false);
    };
    let text = m.text.clone().unwrap_or_default();
    let name = text
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned();
    let reply = |t: String| SendMessage::new(m.chat.id, t).reply_to(m.message_id);
    if name.is_empty() || !text.contains("addemoji") {
        rt.bot.send_message(&reply("Это не похоже на ссылку на пак эмодзи. Нужна ссылка вида t.me/addemoji/имя — нажми «Загрузить пак» ещё раз.".into())).await?;
        return Ok(true);
    }
    let set = match rt.bot.get_sticker_set(&name).await {
        Ok(set) => set,
        Err(e) => {
            rt.bot
                .send_message(&reply(format!("Не получилось открыть пак «{name}»: {e}")))
                .await?;
            return Ok(true);
        }
    };
    let pairs: Vec<(String, String)> = set
        .stickers
        .iter()
        .filter_map(|s| Some((s.emoji.clone()?, s.custom_emoji_id.clone()?)))
        .collect();
    let mapped = theme::match_pack(&pairs);
    if mapped.is_empty() {
        rt.bot
            .send_message(&reply(format!(
                "В паке «{}» не нашлось эмодзи, похожих на значки меню.",
                set.title
            )))
            .await?;
        return Ok(true);
    }
    let count = mapped.len();
    rt.update_settings(move |s| {
        for (slot, id) in mapped {
            s.telegram_menu
                .custom_emoji_ids
                .insert(slot, serde_json::Value::String(id));
        }
    })?;
    rt.custom_emoji_broken.store(false, Ordering::Relaxed);
    rt.bot
        .send_message(&reply(format!(
            "Готово! Из пака «{}» поставил {count} эмодзи. Открой /menu, чтобы посмотреть.",
            set.title
        )))
        .await?;
    Ok(true)
}
