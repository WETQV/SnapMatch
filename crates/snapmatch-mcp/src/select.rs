//! Какие инструменты показать модели в этом запросе. Порт `mcp_permissions.py` с двумя
//! изменениями (см. BEHAVIOR_CHANGES.md):
//! - инструменты без известной категории (не погода/поиск/документация/калькулятор)
//!   доступны всегда — в 1.0.x модель их никогда не видела;
//! - «опасность» по имени проверяется по целым словам (`write_file`, `deleteItem`),
//!   а не подстрокой (`get_current_runtime` из-за «run»).

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};
use snapmatch_llm::engine::RequestContext;

use crate::config::ServerConfig;

/// Инструмент, разрешённый для запроса.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolRef {
    pub server: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub requires_confirmation: bool,
}

impl ToolRef {
    /// Имя функции для модели: `сервер__инструмент`, только буквы/цифры/`_`/`-`, до 64 символов.
    pub fn function_name(&self) -> String {
        function_name(&self.server, &self.name)
    }

    pub fn openai_schema(&self) -> Value {
        let params = if self.input_schema.as_object().is_some_and(|o| !o.is_empty()) {
            self.input_schema.clone()
        } else {
            json!({"type": "object", "properties": {}})
        };
        json!({"type": "function", "function": {
            "name": self.function_name(),
            "description": self.description.chars().take(1024).collect::<String>(),
            "parameters": params,
        }})
    }

    pub fn anthropic_schema(&self) -> Value {
        let o = self.openai_schema();
        json!({"name": o["function"]["name"], "description": o["function"]["description"], "input_schema": o["function"]["parameters"]})
    }
}

pub fn function_name(server: &str, tool: &str) -> String {
    let raw = if server.is_empty() {
        tool.to_owned()
    } else {
        format!("{server}__{tool}")
    };
    raw.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}

const DANGEROUS: &[&str] = &[
    "delete", "remove", "drop", "clear", "purge", "write", "update", "edit", "create", "send",
    "post", "publish", "execute", "run", "restart", "stop", "kill", "install", "purchase", "buy",
    "charge", "grant", "revoke",
];

/// Слова имени: `deleteItem` → [delete, item], `write_file` → [write, file].
fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Нужно ли подтверждение: явная отметка в настройках или «опасное» слово в имени.
pub fn requires_confirmation(name: &str, explicit: Option<bool>) -> bool {
    if let Some(v) = explicit {
        return v;
    }
    words(name).iter().any(|w| {
        DANGEROUS.iter().any(|d| {
            w == d
                || w.strip_prefix(d)
                    .is_some_and(|rest| matches!(rest, "s" | "d" | "ed" | "es"))
        })
    })
}

/// Серверы, доступные в этом контексте (роль, тип чата, режим).
pub fn allowed_servers<'a>(
    servers: &'a [ServerConfig],
    ctx: &RequestContext,
) -> Vec<&'a ServerConfig> {
    let chat_type = ctx.chat_type.as_deref().unwrap_or("private");
    servers
        .iter()
        .filter(|s| s.enabled)
        .filter(|s| {
            (ctx.is_admin && s.access.admin)
                || (ctx.source_mode == "secretary" && s.access.secretary)
                || (matches!(chat_type, "group" | "supergroup") && s.access.group)
                || (chat_type == "private" && s.access.private)
        })
        .collect()
}

struct Category {
    query: &'static [&'static str],
    tool: &'static [&'static str],
}

const WEATHER: Category = Category {
    query: &[
        "погода",
        "погод",
        "температур",
        "прогноз",
        "осадки",
        "дожд",
        "снег",
        "ветер",
        "влажност",
        "weather",
        "forecast",
        "temperature",
        "rain",
        "wind",
        "humidity",
    ],
    tool: &[
        "weather",
        "meteo",
        "forecast",
        "temperature",
        "погода",
        "прогноз",
    ],
};
const SEARCH: Category = Category {
    query: &[
        "найди",
        "поищи",
        "загугли",
        "в интернете",
        "из интернета",
        "актуальн",
        "свеж",
        "новост",
        "сейчас",
        "latest",
        "current",
        "news",
        "internet",
        "web",
        "search",
        "look up",
        "browse",
    ],
    tool: &["web", "search", "searx", "internet", "поиск"],
};
const DOCS: Category = Category {
    query: &[
        "документац",
        "api",
        "sdk",
        "context7",
        "docs",
        "documentation",
        "library",
        "framework",
        "библиотек",
        "фреймворк",
    ],
    tool: &["context7", "docs", "documentation"],
};
const CALC: Category = Category {
    query: &[
        "посчитай",
        "калькулятор",
        "сколько будет",
        "calculate",
        "calculator",
        "compute",
    ],
    tool: &["calculator", "calc", "math"],
};
const FOLLOWUP: &[&str] = &[
    "а сейчас",
    "а сегодня",
    "а завтра",
    "посмотри",
    "проверь",
    "попробуй ещё",
    "попробуй еще",
    "узнай",
    "тогда пожалуйста",
    "а там",
];

fn has(text: &str, markers: &[&str]) -> bool {
    markers.iter().any(|m| text.contains(m))
}

fn haystack(t: &ToolRef) -> String {
    format!("{} {} {}", t.server, t.name, t.description).to_lowercase()
}

fn intent(cat: &Category, query: &str, recent: &str) -> bool {
    has(query, cat.query) || (has(query, FOLLOWUP) && has(recent, cat.query))
}

fn is_math(query: &str) -> bool {
    static RE: std::sync::LazyLock<Option<regex::Regex>> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\d+(?:[.,]\d+)?\s*[+\-*/%]\s*\d+").ok());
    RE.as_ref().is_some_and(|r| r.is_match(query))
}

/// Инструменты для запроса. С явным `allowed_mcp` — все разрешённые; иначе по смыслу вопроса.
pub fn allowed_tools(servers: &[ServerConfig], ctx: &RequestContext) -> Vec<ToolRef> {
    let explicit: HashSet<&str> = ctx
        .allowed_mcp
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let accessible = allowed_servers(servers, ctx);
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for s in &accessible {
        for t in &s.tools {
            *counts.entry(t.name.as_str()).or_default() += 1;
        }
    }
    let mut tools = Vec::new();
    for s in &accessible {
        for t in &s.tools {
            if !explicit.is_empty() && !explicit.contains(s.name.as_str()) {
                let full = format!("{}__{}", s.name, t.name);
                let short_ok =
                    explicit.contains(t.name.as_str()) && counts.get(t.name.as_str()) == Some(&1);
                if !explicit.contains(full.as_str()) && !short_ok {
                    continue;
                }
            }
            tools.push(ToolRef {
                server: s.name.clone(),
                name: t.name.clone(),
                description: t.description.clone(),
                input_schema: t.input_schema.clone(),
                requires_confirmation: requires_confirmation(&t.name, t.requires_confirmation),
            });
        }
    }
    // Если есть open-websearch, нестабильный duckduckgo из сервера «web» не нужен.
    if tools
        .iter()
        .any(|t| t.server.eq_ignore_ascii_case("open-websearch"))
    {
        tools.retain(|t| {
            !(t.server.eq_ignore_ascii_case("web")
                && t.name.eq_ignore_ascii_case("duckduckgo_web_search"))
        });
    }
    if !explicit.is_empty() {
        return tools;
    }
    prioritize(tools, ctx)
}

fn prioritize(tools: Vec<ToolRef>, ctx: &RequestContext) -> Vec<ToolRef> {
    let query = ctx.query_text.to_lowercase();
    if query.trim().is_empty() {
        return Vec::new();
    }
    let recent = ctx.recent_context.to_lowercase();
    let categories = [&WEATHER, &SEARCH, &DOCS, &CALC];
    let in_category = |t: &ToolRef, c: &Category| has(&haystack(t), c.tool);
    // Инструменты вне категорий — всегда (их не подобрать по словам).
    let uncategorized: Vec<ToolRef> = tools
        .iter()
        .filter(|t| !categories.iter().any(|c| in_category(t, c)))
        .cloned()
        .collect();

    let mut selected: Vec<ToolRef> = if intent(&WEATHER, &query, &recent) {
        let weather: Vec<ToolRef> = tools
            .iter()
            .filter(|t| in_category(t, &WEATHER))
            .cloned()
            .collect();
        let mut preferred: HashSet<&str> = HashSet::from(["geocoding", "weather_forecast"]);
        if query.contains("качество воздуха") || query.contains("air quality") {
            preferred.insert("air_quality");
        }
        if has(&query, &["море", "волны", "marine", "wave"]) {
            preferred.insert("marine_weather");
        }
        let pref: Vec<ToolRef> = weather
            .iter()
            .filter(|t| preferred.contains(t.name.to_lowercase().as_str()))
            .cloned()
            .collect();
        if pref.is_empty() { weather } else { pref }
    } else {
        let mut v = Vec::new();
        if intent(&SEARCH, &query, &recent) {
            v.extend(tools.iter().filter(|t| in_category(t, &SEARCH)).cloned());
        }
        if intent(&DOCS, &query, &recent) {
            v.extend(tools.iter().filter(|t| in_category(t, &DOCS)).cloned());
        }
        if has(&query, CALC.query) || is_math(&query) {
            v.extend(tools.iter().filter(|t| in_category(t, &CALC)).cloned());
        }
        v
    };
    selected.extend(uncategorized);
    let mut seen = HashSet::new();
    selected.retain(|t| seen.insert((t.server.clone(), t.name.clone())));
    selected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Access, ToolInfo, Transport};

    fn server(name: &str, tools: &[&str], access: Access) -> ServerConfig {
        ServerConfig {
            name: name.into(),
            enabled: true,
            transport: Transport::Stdio,
            command: "x".into(),
            args: vec![],
            cwd: String::new(),
            url: String::new(),
            env: vec![],
            auto_start: false,
            access,
            description: String::new(),
            tools: tools
                .iter()
                .map(|t| ToolInfo {
                    name: (*t).into(),
                    description: String::new(),
                    input_schema: json!({}),
                    requires_confirmation: None,
                })
                .collect(),
        }
    }

    fn admin() -> Access {
        Access {
            admin: true,
            ..Access::default()
        }
    }

    fn ctx(q: &str) -> RequestContext {
        RequestContext {
            is_admin: true,
            query_text: q.into(),
            chat_type: Some("private".into()),
            source_mode: "normal".into(),
            ..Default::default()
        }
    }

    fn names(v: &[ToolRef]) -> Vec<String> {
        v.iter().map(ToolRef::function_name).collect()
    }

    #[test]
    fn dangerous_by_words_not_substrings() {
        assert!(requires_confirmation("write_file", None));
        assert!(requires_confirmation("deleteItem", None));
        assert!(requires_confirmation("sends_email", None));
        assert!(!requires_confirmation("get_current_runtime", None));
        assert!(!requires_confirmation("brunch_menu", None));
        assert!(
            !requires_confirmation("write_file", Some(false)),
            "явная отметка важнее"
        );
    }

    #[test]
    fn function_names_sanitized() {
        assert_eq!(
            function_name("weather-open-meteo", "weather.forecast"),
            "weather-open-meteo__weather_forecast"
        );
        assert_eq!(function_name("s", &"x".repeat(100)).chars().count(), 64);
    }

    #[test]
    fn access_by_role_and_chat() {
        let servers = vec![
            server("a", &["t"], admin()),
            server(
                "p",
                &["t"],
                Access {
                    private: true,
                    admin: false,
                    ..Access::default()
                },
            ),
        ];
        let mut c = ctx("q");
        c.is_admin = false;
        assert_eq!(
            allowed_servers(&servers, &c)
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["p"]
        );
        c.chat_type = Some("group".into());
        assert!(allowed_servers(&servers, &c).is_empty());
    }

    #[test]
    fn weather_query_gets_weather_tools_only_plus_uncategorized() {
        let servers = vec![
            server(
                "weather-open-meteo",
                &["geocoding", "weather_forecast", "air_quality"],
                admin(),
            ),
            server("searx", &["web_search"], admin()),
            server("notes", &["list_notes"], admin()),
        ];
        let t = allowed_tools(&servers, &ctx("какая погода в Москве?"));
        assert_eq!(
            names(&t),
            [
                "weather-open-meteo__geocoding",
                "weather-open-meteo__weather_forecast",
                "notes__list_notes"
            ]
        );
        let t = allowed_tools(&servers, &ctx("привет, как дела?"));
        assert_eq!(
            names(&t),
            ["notes__list_notes"],
            "в 1.0.x здесь было пусто — заметки модель не видела никогда"
        );
        let t = allowed_tools(&servers, &ctx("найди свежие новости"));
        assert!(names(&t).contains(&"searx__web_search".to_owned()));
    }

    #[test]
    fn followup_inherits_intent() {
        let servers = vec![server("weather-open-meteo", &["weather_forecast"], admin())];
        let mut c = ctx("а завтра?");
        c.recent_context = "какая сейчас погода".into();
        assert_eq!(allowed_tools(&servers, &c).len(), 1);
    }

    #[test]
    fn explicit_list_and_math() {
        let servers = vec![
            server("calc", &["evaluate"], admin()),
            server("fs", &["read_file", "write_file"], admin()),
        ];
        let mut c = ctx("2 + 2 * 3");
        assert!(names(&allowed_tools(&servers, &c)).contains(&"fs__read_file".to_owned()));
        c.allowed_mcp = vec!["fs__read_file".into()];
        assert_eq!(names(&allowed_tools(&servers, &c)), ["fs__read_file"]);
        let w = allowed_tools(
            &servers,
            &RequestContext {
                allowed_mcp: vec!["fs".into()],
                ..ctx("")
            },
        );
        assert!(
            w.iter()
                .find(|t| t.name == "write_file")
                .unwrap()
                .requires_confirmation
        );
    }
}
