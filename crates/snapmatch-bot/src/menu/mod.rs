//! Админка и личное меню в Telegram (`/menu`). Новая версия по `docs/rust/TG_ADMIN_PANEL.md`:
//! цвет по смыслу, человеческие тексты, кастомные эмодзи. Callback-данные совместимы с 1.0.x
//! (`menu:<раздел>:<действие>[:арг]`), так что кнопки в старых сообщениях продолжают работать.

mod access_section;
mod groups;
mod journal_section;
mod mcp_section;
pub mod prompt;
mod secretary_section;
pub mod theme;
mod voice_section;

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use snapmatch_core::settings::{Settings, SettingsStore};
use snapmatch_core::store::users::{self, User};
use snapmatch_telegram::types::{
    CallbackQuery, ChatType, InlineKeyboardButton, InlineKeyboardMarkup, Message,
};
use snapmatch_telegram::{SendMessage, TgError};

use crate::access::{self, Role};
use crate::format::escape;
use crate::runtime::Runtime;
use theme::{Kind, Theme, ago, bar, compact, duration};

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
    UserFind,
    PromptText,
    TemplateName,
    Param(&'static str),
    Access(access_section::Input),
    Voice(voice_section::Input),
    Secretary(secretary_section::Input),
}

#[derive(Debug, Default)]
pub struct MenuState {
    sessions: Mutex<HashMap<(i64, i64), Session>>,
    pending: Mutex<HashMap<(i64, i64), Pending>>,
    /// Поиск в списке пользователей: админ → строка.
    user_filters: Mutex<HashMap<i64, String>>,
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

impl<'a> Ctx<'a> {
    /// Тот же контекст с настройками, перечитанными после изменения.
    fn fresh(&self) -> Ctx<'a> {
        Ctx {
            rt: self.rt,
            settings: self.rt.settings(),
            role: self.role,
            user: self.user.clone(),
            group: self.group,
        }
    }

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
            t.button("users", "Группы", "menu:groups:open", Kind::Plain),
        ]);
        rows.push(vec![
            t.button("mcp", "MCP", "menu:mcp:open", Kind::Plain),
            t.button("voice", "Голос", "menu:voice:open", Kind::Plain),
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
        rows.push(vec![
            t.button("", "Промпт", "menu:prompt:open", Kind::Plain),
            t.button("", "Генерация", "menu:gen:open", Kind::Plain),
        ]);
        rows.push(vec![t.button(
            "settings",
            "Доступ",
            "menu:access:open",
            Kind::Plain,
        )]);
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
        if c.role == Role::SecretaryOwner {
            rows.push(vec![t.button(
                "secretaries",
                "Мой секретарь",
                "menu:secretary:view:0",
                Kind::Plain,
            )]);
        }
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
        {
            let (errors, warnings) = crate::journal::JOURNAL.counts();
            if errors + warnings == 0 {
                "Журнал: без проблем".to_owned()
            } else {
                format!("Журнал: ошибок {errors}, предупреждений {warnings}")
            }
        },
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
        "Удалю нашу переписку в этом чате. Я забуду, о чём мы говорили."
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
    let broken = !c.rt.custom_emoji_allowed();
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
        lines.push(format!("{} Telegram сейчас не принимает кастомные эмодзи (нужен Premium у владельца бота). Показываю обычные, через полчаса попробую снова.", t.icon("warning")));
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

const USERS_PER_PAGE: usize = 5;
/// Приоритет ≥ 100 делает пользователя админом (так в 1.0.x), поэтому кнопками его
/// можно поднять максимум до 99. В 1.0.x кнопка доводила до 100 и случайно выдавала админку.
pub const MAX_MENU_PRIORITY: i64 = 99;

fn users_screen(t: &Theme, users: &[User], page: usize, sort: users::Sort, query: &str) -> Screen {
    let pages = users.len().div_ceil(USERS_PER_PAGE).max(1);
    let page = page.min(pages - 1);
    let mut lines = vec![format!(
        "{} <b>Пользователи</b> · {}",
        t.icon("users"),
        users.len()
    )];
    if !query.is_empty() {
        lines.push(format!("Поиск: «{}»", escape(query)));
    }
    if users.is_empty() {
        lines.push(String::new());
        lines.push("Никого не нашлось.".into());
    }
    let mut rows: Vec<Vec<InlineKeyboardButton>> = users
        .iter()
        .skip(page * USERS_PER_PAGE)
        .take(USERS_PER_PAGE)
        .map(|u| {
            let mark = if u.is_banned { "🚫 " } else { "" };
            let prio = if u.priority > 0 {
                format!(" · ★{}", u.priority)
            } else {
                String::new()
            };
            let name: String = u.display_name().chars().take(26).collect();
            vec![t.button(
                "user",
                &format!("{mark}{name}{prio}"),
                format!("menu:users:view:{}", u.telegram_id),
                Kind::Plain,
            )]
        })
        .collect();
    if pages > 1 {
        lines.push(format!("Страница {} из {pages}", page + 1));
        let mut nav_row = Vec::new();
        if page > 0 {
            nav_row.push(t.button(
                "back",
                "Назад",
                format!("menu:users:page:{}:{}", page - 1, sort.as_str()),
                Kind::Plain,
            ));
        }
        if page + 1 < pages {
            nav_row.push(t.button(
                "next",
                "Дальше",
                format!("menu:users:page:{}:{}", page + 1, sort.as_str()),
                Kind::Plain,
            ));
        }
        rows.push(nav_row);
    }
    let sort_button = |s: users::Sort, label: &str| {
        t.button(
            "",
            label,
            format!("menu:users:sort:{}", s.as_str()),
            if s == sort {
                Kind::Primary
            } else {
                Kind::Plain
            },
        )
    };
    rows.push(vec![
        sort_button(users::Sort::Activity, "Недавние"),
        sort_button(users::Sort::Priority, "Приоритет"),
        sort_button(users::Sort::Name, "По имени"),
    ]);
    rows.push(vec![if query.is_empty() {
        t.button("search", "Найти", "menu:users:find", Kind::Plain)
    } else {
        t.button(
            "search",
            "Сбросить поиск",
            "menu:users:find_cancel",
            Kind::Plain,
        )
    }]);
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

#[derive(Clone)]
struct UserCard {
    user: User,
    messages: i64,
    first_seen: Option<String>,
    is_admin: bool,
}

fn user_card_screen(t: &Theme, card: &UserCard) -> Screen {
    let u = &card.user;
    let mut head = format!("{} <b>{}</b>", t.icon("user"), escape(&u.display_name()));
    if let Some(name) = u.username.as_deref().filter(|n| !n.is_empty()) {
        head.push_str(&format!(" · @{}", escape(name)));
    }
    let mut lines = vec![head];
    let since = card.first_seen.as_deref().map_or_else(
        || "ещё не писал".to_owned(),
        |f| format!("первое сообщение {}", ago(Some(f), false)),
    );
    lines.push(format!(
        "{since} · заходил {}",
        ago(u.last_activity.as_deref(), true)
    ));
    lines.push(format!(
        "Сообщений: {} · приоритет {}",
        card.messages, u.priority
    ));
    lines.push(format!("ID: <code>{}</code>", u.telegram_id));
    if card.is_admin {
        lines.push("Администратор.".into());
    }
    if u.is_banned {
        lines.push(format!(
            "{} Заблокирован: бот ему не отвечает.",
            t.icon("ban")
        ));
    }
    let id = u.telegram_id;
    let mut up = t.button(
        "up",
        "Приоритет",
        format!("menu:users:prio_up:{id}"),
        Kind::Plain,
    );
    if u.priority >= MAX_MENU_PRIORITY {
        up = up.disabled();
    }
    let mut down = t.button(
        "down",
        "Приоритет",
        format!("menu:users:prio_down:{id}"),
        Kind::Plain,
    );
    if u.priority <= 0 {
        down = down.disabled();
    }
    let ban = if u.is_banned {
        t.button(
            "on",
            "Разблокировать",
            format!("menu:users:ban:{id}"),
            Kind::Positive,
        )
    } else if card.is_admin {
        t.button(
            "ban",
            "Заблокировать",
            format!("menu:users:ban_confirm:{id}"),
            Kind::Danger,
        )
        .disabled()
    } else {
        t.button(
            "ban",
            "Заблокировать",
            format!("menu:users:ban_confirm:{id}"),
            Kind::Danger,
        )
    };
    Screen {
        text: lines.join("\n"),
        rows: vec![
            vec![up, down],
            vec![t.button(
                "history",
                "Последние сообщения",
                format!("menu:users:msgs:{id}"),
                Kind::Plain,
            )],
            vec![ban],
            nav(t, "menu:users:open"),
        ],
    }
}

fn user_messages_screen(
    t: &Theme,
    u: &User,
    recent: &[snapmatch_core::store::messages::Message],
) -> Screen {
    let mut lines = vec![
        format!(
            "{} <b>{}</b> · последние сообщения",
            t.icon("history"),
            escape(&u.display_name())
        ),
        String::new(),
    ];
    if recent.is_empty() {
        lines.push("Сообщений нет.".into());
    }
    for m in recent {
        let who = if m.role == "assistant" {
            "🤖"
        } else {
            "💬"
        };
        let text: String = m.content.replace('\n', " ").chars().take(120).collect();
        lines.push(format!(
            "{who} <i>{}</i>\n{}",
            ago(m.timestamp.as_deref(), false),
            escape(&text)
        ));
    }
    Screen {
        text: lines.join("\n"),
        rows: vec![nav(t, &format!("menu:users:view:{}", u.telegram_id))],
    }
}

fn ban_confirm_screen(t: &Theme, name: &str, target: i64) -> Screen {
    Screen {
        text: format!(
            "{} <b>Заблокировать {}?</b>\nБот перестанет ему отвечать. Разблокировать можно в любой момент.",
            t.icon("warning"),
            escape(name)
        ),
        rows: vec![vec![
            t.button(
                "ban",
                "Да, заблокировать",
                format!("menu:users:ban:{target}"),
                Kind::Danger,
            ),
            t.button(
                "",
                "Отмена",
                format!("menu:users:view:{target}"),
                Kind::Plain,
            ),
        ]],
    }
}

fn find_screen(t: &Theme) -> Screen {
    Screen {
        text: format!(
            "{} <b>Поиск</b>\nПришли следующим сообщением Telegram ID, @username или часть имени.",
            t.icon("search")
        ),
        rows: vec![vec![t.button(
            "",
            "Отмена",
            "menu:users:find_cancel",
            Kind::Plain,
        )]],
    }
}

// ── данные для экранов ──────────────────────────────────────────────────

async fn load_users(
    rt: &Arc<Runtime>,
    sort: users::Sort,
    query: String,
) -> anyhow::Result<Vec<User>> {
    rt.db.run(move |c| users::list(c, sort, &query)).await
}

async fn load_card(
    rt: &Arc<Runtime>,
    settings: &Settings,
    telegram_id: i64,
) -> anyhow::Result<Option<UserCard>> {
    let Some(user) = rt
        .db
        .run(move |c| users::by_telegram_id(c, telegram_id))
        .await?
    else {
        return Ok(None);
    };
    let uid = user.id;
    let (messages, first_seen) = rt.db.run(move |c| users::message_stats(c, uid)).await?;
    let is_admin = access::is_admin(settings, Some(&user), user.telegram_id);
    Ok(Some(UserCard {
        user,
        messages,
        first_seen,
        is_admin,
    }))
}

fn user_filter(rt: &Runtime, admin: i64) -> String {
    MenuState::lock(&rt.menu.user_filters)
        .get(&admin)
        .cloned()
        .unwrap_or_default()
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
    Theme::from_settings(&settings.telegram_menu, rt.custom_emoji_allowed())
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
            c.rt.set_custom_emoji_failed(true);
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
    // Владелец секретаря видит свою карточку, даже если он не админ.
    let owner = rt
        .db
        .run(move |c| snapmatch_core::store::secretary::profile(c, id))
        .await?
        .map(|_| id);
    let role = access::role(&settings, Some(&user), from.id, owner);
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
    let admin_only = !matches!(section, "root" | "history" | "user_settings" | "status")
        && !(section == "secretary" && c.role == Role::SecretaryOwner);
    if admin_only && !c.admin() {
        rt.bot
            .answer_callback_query(&q.id, Some("Это только для администраторов."), true)
            .await?;
        return Ok(());
    }
    if section == "history"
        && matches!(action, "clear_confirm" | "clear")
        && !rt
            .can_clear_history(chat_id, c.group, q.from.id, c.admin())
            .await
    {
        rt.bot
            .answer_callback_query(
                &q.id,
                Some("Очищать общую историю могут только администраторы группы."),
                true,
            )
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
        ("models", "toggle")
            if arg
                .parse::<usize>()
                .ok()
                .and_then(|i| c.settings.models.get(i))
                .is_some_and(|m| m.active)
                && c.settings.models.iter().filter(|m| m.active).count() <= 1 =>
        {
            rt.bot
                .answer_callback_query(
                    &q.id,
                    Some("Нельзя выключить последнюю включённую модель."),
                    true,
                )
                .await?;
            return Ok(());
        }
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
            rt.set_custom_emoji_failed(false);
            let c = context(rt, &q.from, chat_kind).await?;
            show(&c, chat_id, edit, None, appearance_screen).await
        }
        ("appearance", _) => show(&c, chat_id, edit, None, appearance_screen).await,
        ("prompt", "edit") => {
            MenuState::lock(&rt.menu.pending).insert(key, Pending::PromptText);
            show(&c, chat_id, edit, None, |_, t| prompt::edit_screen(t)).await
        }
        ("prompt", "templates" | "tpl_apply" | "tpl_del" | "history" | "restore" | "clear") => {
            let store = SettingsStore::open(rt.data_dir.clone())?;
            let idx: Option<usize> = arg.parse().ok();
            match action {
                "tpl_apply" | "restore" => {
                    let list = if action == "tpl_apply" { store.load_prompt_templates() } else { store.load_prompt_history() };
                    if let Some(text) = idx.and_then(|i| list.get(i)).and_then(|x| x.get("text")).and_then(serde_json::Value::as_str) {
                        prompt::save_prompt(&store, text)?;
                        rt.refresh_settings()?;
                        toast = Some(if action == "restore" { "Версия возвращена" } else { "Шаблон применён" }.into());
                    }
                }
                "tpl_del" => {
                    let mut list = store.load_prompt_templates();
                    if let Some(i) = idx.filter(|i| *i < list.len()) {
                        list.remove(i);
                        store.save_prompt_templates(&list)?;
                        toast = Some("Шаблон удалён".into());
                    }
                }
                "clear" => {
                    prompt::save_prompt(&store, "")?;
                    rt.refresh_settings()?;
                    toast = Some("Промпт выключен, прошлый сохранён в истории".into());
                }
                _ => {}
            }
            let c = context(rt, &q.from, chat_kind).await?;
            match action {
                "history" | "restore" => {
                    let history = store.load_prompt_history();
                    show(&c, chat_id, edit, None, |_, t| prompt::history_screen(t, &history)).await
                }
                "clear" => show(&c, chat_id, edit, None, |c, t| prompt::prompt_screen(t, &c.settings)).await,
                _ => {
                    let templates = store.load_prompt_templates();
                    let current = c.settings.system_prompt.clone();
                    show(&c, chat_id, edit, None, |_, t| prompt::templates_screen(t, &templates, &current)).await
                }
            }
        }
        ("prompt", "tpl_save") => {
            MenuState::lock(&rt.menu.pending).insert(key, Pending::TemplateName);
            show(&c, chat_id, edit, None, |_, t| prompt::template_name_screen(t)).await
        }
        ("prompt", "tpl_del_confirm") => {
            let name = SettingsStore::open(rt.data_dir.clone())?
                .load_prompt_templates()
                .get(arg.parse::<usize>().unwrap_or(usize::MAX))
                .and_then(|x| x.get("name"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("шаблон")
                .to_owned();
            let question = format!("Удалить шаблон «{name}»?");
            let yes = format!("menu:prompt:tpl_del:{arg}");
            show(&c, chat_id, edit, None, |_, t| confirm_screen(t, &question, &yes, "menu:prompt:templates")).await
        }
        ("prompt", "clear_confirm") => {
            show(&c, chat_id, edit, None, |_, t| {
                let mut s = confirm_screen(t, "Выключить системный промпт?", "menu:prompt:clear", "menu:prompt:open");
                s.text = format!("{} <b>Выключить системный промпт?</b>\nМодель будет отвечать без инструкций. Текущий текст сохранится в «Прошлых версиях».", t.icon("warning"));
                s.rows = vec![vec![t.button("off", "Выключить", "menu:prompt:clear", Kind::Danger), t.button("", "Отмена", "menu:prompt:open", Kind::Plain)]];
                s
            })
            .await
        }
        ("prompt", "placeholders") => show(&c, chat_id, edit, None, |_, t| prompt::placeholders_screen(t)).await,
        ("prompt", _) => {
            MenuState::lock(&rt.menu.pending).remove(&key);
            show(&c, chat_id, edit, None, |c, t| prompt::prompt_screen(t, &c.settings)).await
        }
        ("gen", "set") if prompt::param(arg).is_some() => {
            let p = prompt::param(arg).unwrap_or(&prompt::PARAMS[0]);
            MenuState::lock(&rt.menu.pending).insert(key, Pending::Param(p.key));
            let current = prompt::param_value(&c.settings, p.key);
            show(&c, chat_id, edit, None, |_, t| prompt::param_input_screen(t, p, current)).await
        }
        ("gen", _) => {
            MenuState::lock(&rt.menu.pending).remove(&key);
            show(&c, chat_id, edit, None, |c, t| prompt::generation_screen(t, &c.settings)).await
        }
        ("logs" | "actions", _) => {
            // 1.0.x: menu:logs:open, menu:logs:page:N, menu:actions:open
            let all = action == "all" || section == "actions";
            let page = arg.parse().unwrap_or(0);
            show(&c, chat_id, edit, None, |_, t| journal_section::screen(t, all, page)).await
        }
        ("secretary" | "admin_secretaries", _) => {
            // 1.0.x: menu:admin_secretaries:{open,view,events,reset_confirm,reset}:ID
            let action = match (section, action) {
                ("admin_secretaries", "reset_confirm" | "reset") => "clear_confirm",
                (_, a) => a,
            };
            let (t, input) = secretary_section::route(&c, chat_id, edit, action, arg).await?;
            toast = t;
            if let Some(what) = input {
                MenuState::lock(&rt.menu.pending).insert(key, Pending::Secretary(what));
            }
            Ok(None)
        }
        ("voice", _) => {
            let (t, input) = voice_section::route(&c, chat_id, edit, action, arg).await?;
            toast = t;
            if let Some(what) = input {
                MenuState::lock(&rt.menu.pending).insert(key, Pending::Voice(what));
            }
            Ok(None)
        }
        ("mcp", _) => {
            toast = mcp_section::route(&c, chat_id, edit, action, arg).await?;
            Ok(None)
        }
        ("groups" | "group", _) => {
            toast = groups::route(&c, chat_id, edit, section, action, arg).await?;
            Ok(None)
        }
        ("access", _) => {
            let (t, input) = access_section::route(&c, chat_id, edit, action, arg).await?;
            toast = t;
            if let Some(what) = input {
                MenuState::lock(&rt.menu.pending).insert(key, Pending::Access(what));
            }
            Ok(None)
        }
        ("users", "open" | "find_cancel") => {
            MenuState::lock(&rt.menu.user_filters).remove(&q.from.id);
            MenuState::lock(&rt.menu.pending).remove(&key);
            let list = load_users(rt, users::Sort::Activity, String::new()).await?;
            show(&c, chat_id, edit, None, |_, t| {
                users_screen(t, &list, 0, users::Sort::Activity, "")
            })
            .await
        }
        ("users", "page" | "sort") => {
            let (page, sort) = if action == "page" {
                (
                    arg.parse().unwrap_or(0),
                    users::Sort::parse(parts.get(4).copied().unwrap_or("")),
                )
            } else {
                (0, users::Sort::parse(arg))
            };
            let filter = user_filter(rt, q.from.id);
            let list = load_users(rt, sort, filter.clone()).await?;
            show(&c, chat_id, edit, None, |_, t| {
                users_screen(t, &list, page, sort, &filter)
            })
            .await
        }
        ("users", "find") => {
            MenuState::lock(&rt.menu.pending).insert(key, Pending::UserFind);
            show(&c, chat_id, edit, None, |_, t| find_screen(t)).await
        }
        ("users", "view" | "msgs" | "ban_confirm" | "ban" | "prio_up" | "prio_down") => {
            let Ok(target) = arg.parse::<i64>() else {
                rt.bot
                    .answer_callback_query(&q.id, Some("Некорректный ID."), true)
                    .await?;
                return Ok(());
            };
            let Some(card) = load_card(rt, &c.settings, target).await? else {
                rt.bot
                    .answer_callback_query(&q.id, Some("Пользователь не найден."), true)
                    .await?;
                return Ok(());
            };
            let uid = card.user.id;
            match action {
                "msgs" => {
                    let filter = snapmatch_core::store::messages::HistoryFilter {
                        user_id: Some(uid),
                        ..Default::default()
                    };
                    let recent = rt
                        .db
                        .run(move |db| snapmatch_core::store::messages::active(db, &filter, 6))
                        .await?;
                    let user = card.user.clone();
                    show(&c, chat_id, edit, None, |_, t| {
                        user_messages_screen(t, &user, &recent)
                    })
                    .await
                }
                "ban_confirm" => {
                    let name = card.user.display_name();
                    show(&c, chat_id, edit, None, |_, t| {
                        ban_confirm_screen(t, &name, target)
                    })
                    .await
                }
                "ban" | "prio_up" | "prio_down" => {
                    let banning = action == "ban" && !card.user.is_banned;
                    if banning && (target == q.from.id || card.is_admin) {
                        rt.bot
                            .answer_callback_query(
                                &q.id,
                                Some("Себя и администраторов заблокировать нельзя."),
                                true,
                            )
                            .await?;
                        return Ok(());
                    }
                    let (banned, priority) = (card.user.is_banned, card.user.priority);
                    let act = action.to_owned();
                    rt.db
                        .run(move |db| match act.as_str() {
                            "ban" => users::set_banned(db, uid, !banned),
                            "prio_up" => users::set_priority(
                                db,
                                uid,
                                (priority + 1).clamp(0, MAX_MENU_PRIORITY),
                            ),
                            _ => users::set_priority(
                                db,
                                uid,
                                (priority - 1).clamp(0, MAX_MENU_PRIORITY),
                            ),
                        })
                        .await?;
                    tracing::info!(
                        by = q.from.id,
                        target,
                        action,
                        "пользователь изменён из меню"
                    );
                    toast = Some(match action {
                        "ban" if banning => "Заблокирован".into(),
                        "ban" => "Разблокирован".into(),
                        _ => "Приоритет изменён".into(),
                    });
                    let fresh = load_card(rt, &c.settings, target).await?.unwrap_or(card);
                    show(&c, chat_id, edit, None, |_, t| user_card_screen(t, &fresh)).await
                }
                _ => show(&c, chat_id, edit, None, |_, t| user_card_screen(t, &card)).await,
            }
        }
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
    match pending {
        Some(Pending::EmojiPack) => {}
        Some(Pending::UserFind) => return find_user_input(rt, m, from).await.map(|()| true),
        Some(p @ (Pending::PromptText | Pending::TemplateName | Pending::Param(_))) => {
            return prompt_input(rt, m, from, p).await.map(|()| true);
        }
        Some(Pending::Access(what)) => return access_input(rt, m, from, what).await.map(|()| true),
        Some(Pending::Voice(what)) => return voice_input(rt, m, from, what).await.map(|()| true),
        Some(Pending::Secretary(what)) => {
            return secretary_input(rt, m, from, what).await.map(|()| true);
        }
        None => return Ok(false),
    }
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
        rt.bot.send_message(&reply("Это не похоже на ссылку на пак эмодзи. Нужна ссылка вида t.me/addemoji/имя. Нажми «Загрузить пак» ещё раз.".into())).await?;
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
    rt.set_custom_emoji_failed(false);
    rt.bot
        .send_message(&reply(format!(
            "Из пака «{}» поставил {count} эмодзи. Открой /menu, чтобы посмотреть.",
            set.title
        )))
        .await?;
    Ok(true)
}

/// Ответ на «Найти»: ID — сразу карточка, иначе — отфильтрованный список. Новое меню
/// отправляется сообщением и становится текущим.
async fn find_user_input(
    rt: &Arc<Runtime>,
    m: &Message,
    from: &snapmatch_telegram::types::User,
) -> anyhow::Result<()> {
    let c = context(rt, from, m.chat.kind).await?;
    if !c.admin() {
        return Ok(());
    }
    let query = m
        .text
        .as_deref()
        .unwrap_or("")
        .trim()
        .trim_start_matches('@')
        .to_owned();
    let card = match query.parse::<i64>() {
        Ok(id) => load_card(rt, &c.settings, id).await?,
        Err(_) => None,
    };
    let sent = if let Some(card) = card {
        show(&c, m.chat.id, None, Some(m.message_id), |_, t| {
            user_card_screen(t, &card)
        })
        .await?
    } else {
        MenuState::lock(&rt.menu.user_filters).insert(from.id, query.clone());
        let list = load_users(rt, users::Sort::Activity, query.clone()).await?;
        show(&c, m.chat.id, None, Some(m.message_id), |_, t| {
            users_screen(t, &list, 0, users::Sort::Activity, &query)
        })
        .await?
    };
    if let Some(id) = sent {
        let previous = MenuState::lock(&rt.menu.sessions).insert(
            (from.id, m.chat.id),
            Session {
                message_id: id,
                touched: Instant::now(),
            },
        );
        if let Some(prev) = previous {
            let _ = rt.bot.delete_message(m.chat.id, prev.message_id).await;
        }
    }
    Ok(())
}

/// Отправить экран новым сообщением и сделать его текущим меню (после ввода текстом).
async fn show_new(
    c: &Ctx<'_>,
    m: &Message,
    from: i64,
    render: impl Fn(&Ctx<'_>, &Theme) -> Screen,
) -> anyhow::Result<()> {
    if let Some(id) = show(c, m.chat.id, None, Some(m.message_id), render).await? {
        let previous = MenuState::lock(&c.rt.menu.sessions).insert(
            (from, m.chat.id),
            Session {
                message_id: id,
                touched: Instant::now(),
            },
        );
        if let Some(prev) = previous {
            let _ = c.rt.bot.delete_message(m.chat.id, prev.message_id).await;
        }
    }
    Ok(())
}

/// Ввод для разделов «Промпт» и «Генерация».
async fn prompt_input(
    rt: &Arc<Runtime>,
    m: &Message,
    from: &snapmatch_telegram::types::User,
    pending: Pending,
) -> anyhow::Result<()> {
    let c = context(rt, from, m.chat.kind).await?;
    if !c.admin() {
        return Ok(());
    }
    let text = m.text.clone().unwrap_or_default();
    let store = SettingsStore::open(rt.data_dir.clone())?;
    match pending {
        Pending::PromptText => {
            prompt::save_prompt(&store, &text)?;
            rt.refresh_settings()?;
            tracing::info!(
                by = from.id,
                chars = text.chars().count(),
                "системный промпт изменён из Telegram"
            );
            let c = context(rt, from, m.chat.kind).await?;
            show_new(&c, m, from.id, |c, t| prompt::prompt_screen(t, &c.settings)).await
        }
        Pending::TemplateName => {
            let name: String = text.trim().chars().take(64).collect();
            let name = if name.is_empty() {
                "Без имени".to_owned()
            } else {
                name
            };
            let mut list = store.load_prompt_templates();
            list.retain(|x| {
                x.get("name").and_then(serde_json::Value::as_str) != Some(name.as_str())
            });
            list.push(serde_json::json!({"name": name, "text": c.settings.system_prompt}));
            store.save_prompt_templates(&list)?;
            let current = c.settings.system_prompt.clone();
            show_new(&c, m, from.id, |_, t| {
                prompt::templates_screen(t, &list, &current)
            })
            .await
        }
        Pending::Param(key) => {
            let Some(p) = prompt::param(key) else {
                return Ok(());
            };
            match prompt::parse_param(p, &text) {
                Ok(v) => {
                    rt.update_settings(|s| prompt::set_param(s, key, v))?;
                    let c = context(rt, from, m.chat.kind).await?;
                    show_new(&c, m, from.id, |c, t| {
                        prompt::generation_screen(t, &c.settings)
                    })
                    .await
                }
                Err(e) => {
                    MenuState::lock(&rt.menu.pending)
                        .insert((from.id, m.chat.id), Pending::Param(key));
                    rt.bot
                        .send_message(
                            &SendMessage::new(m.chat.id, format!("{e} Попробуй ещё раз."))
                                .reply_to(m.message_id),
                        )
                        .await?;
                    Ok(())
                }
            }
        }
        Pending::EmojiPack
        | Pending::UserFind
        | Pending::Access(_)
        | Pending::Voice(_)
        | Pending::Secretary(_) => Ok(()),
    }
}

/// Хуки для сквозных тестов: поставить ожидание ввода без нажатия кнопки.
#[doc(hidden)]
pub mod test_hooks {
    use super::{MenuState, Pending};
    use crate::runtime::Runtime;

    pub fn set_pending_admin_add(rt: &Runtime, user: i64, chat: i64) -> bool {
        MenuState::lock(&rt.menu.pending)
            .insert(
                (user, chat),
                Pending::Access(super::access_section::Input::Admin),
            )
            .is_none()
    }

    pub fn set_pending_template_name(rt: &Runtime, user: i64, chat: i64) -> bool {
        MenuState::lock(&rt.menu.pending)
            .insert((user, chat), Pending::TemplateName)
            .is_none()
    }
}

/// Ввод для раздела «Секретари»: промпт или ID нового владельца.
async fn secretary_input(
    rt: &Arc<Runtime>,
    m: &Message,
    from: &snapmatch_telegram::types::User,
    what: secretary_section::Input,
) -> anyhow::Result<()> {
    let c = context(rt, from, m.chat.kind).await?;
    if !c.admin() && c.role != Role::SecretaryOwner {
        return Ok(());
    }
    match secretary_section::apply_input(&c, what, m.text.as_deref().unwrap_or("")).await {
        Ok((owner, note)) => {
            rt.bot
                .send_message(&SendMessage::new(m.chat.id, note).reply_to(m.message_id))
                .await?;
            let c = c.fresh();
            if let Some(id) = secretary_section::show_card(&c, m.chat.id, None, None, owner).await?
            {
                let previous = MenuState::lock(&rt.menu.sessions).insert(
                    (from.id, m.chat.id),
                    Session {
                        message_id: id,
                        touched: Instant::now(),
                    },
                );
                if let Some(prev) = previous {
                    let _ = rt.bot.delete_message(m.chat.id, prev.message_id).await;
                }
            }
        }
        Err(e) => {
            MenuState::lock(&rt.menu.pending)
                .insert((from.id, m.chat.id), Pending::Secretary(what));
            rt.bot
                .send_message(
                    &SendMessage::new(m.chat.id, format!("{e} Попробуй ещё раз."))
                        .reply_to(m.message_id),
                )
                .await?;
        }
    }
    Ok(())
}

/// Ввод для раздела «Голос». Сообщение с ключом удаляется сразу, до любых проверок.
async fn voice_input(
    rt: &Arc<Runtime>,
    m: &Message,
    from: &snapmatch_telegram::types::User,
    what: voice_section::Input,
) -> anyhow::Result<()> {
    let secret = what == voice_section::Input::Key;
    if secret && let Err(e) = rt.bot.delete_message(m.chat.id, m.message_id).await {
        tracing::warn!(error = %e, "не удалось удалить сообщение с ключом");
    }
    let c = context(rt, from, m.chat.kind).await?;
    if !c.admin() {
        return Ok(());
    }
    if secret && c.group {
        rt.bot
            .send_message(&SendMessage::new(
                m.chat.id,
                "Ключи вводятся только в личке с ботом. Сообщение удалено. На всякий случай смени ключ.",
            ))
            .await?;
        return Ok(());
    }
    // На удалённое сообщение нельзя ответить — новое меню без reply.
    let reply_to = (!secret).then_some(m.message_id);
    match voice_section::apply_input(&c, what, m.text.as_deref().unwrap_or("")) {
        Ok(note) => {
            let c = c.fresh();
            rt.bot
                .send_message(&SendMessage::new(m.chat.id, note))
                .await?;
            if let Some(id) = voice_section::show_main(&c, m.chat.id, None, reply_to).await? {
                let previous = MenuState::lock(&rt.menu.sessions).insert(
                    (from.id, m.chat.id),
                    Session {
                        message_id: id,
                        touched: Instant::now(),
                    },
                );
                if let Some(prev) = previous {
                    let _ = rt.bot.delete_message(m.chat.id, prev.message_id).await;
                }
            }
        }
        Err(e) => {
            MenuState::lock(&rt.menu.pending).insert((from.id, m.chat.id), Pending::Voice(what));
            let mut msg = SendMessage::new(m.chat.id, format!("{e} Попробуй ещё раз."));
            if let Some(id) = reply_to {
                msg = msg.reply_to(id);
            }
            rt.bot.send_message(&msg).await?;
        }
    }
    Ok(())
}

/// ID для раздела «Доступ», присланный текстом.
async fn access_input(
    rt: &Arc<Runtime>,
    m: &Message,
    from: &snapmatch_telegram::types::User,
    what: access_section::Input,
) -> anyhow::Result<()> {
    let c = context(rt, from, m.chat.kind).await?;
    if !c.admin() {
        return Ok(());
    }
    match access_section::apply_input(&c, what, m.text.as_deref().unwrap_or("")) {
        Ok(()) => {
            let c = c.fresh();
            let names = access_section::names(&c).await;
            show_new(&c, m, from.id, |c, t| access_section::screen(c, t, &names)).await
        }
        Err(e) => {
            MenuState::lock(&rt.menu.pending).insert((from.id, m.chat.id), Pending::Access(what));
            rt.bot
                .send_message(
                    &SendMessage::new(m.chat.id, format!("{e} Попробуй ещё раз."))
                        .reply_to(m.message_id),
                )
                .await?;
            Ok(())
        }
    }
}
