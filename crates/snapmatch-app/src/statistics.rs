//! «Статистика»: скорость текущего сеанса, прошлые сеансы (session_stats.txt) и сводки из базы.
//! Счётчики, которые уже есть на «Главной» (запросы, ошибки, токены), здесь не повторяются.

use std::sync::atomic::Ordering::Relaxed;

use rusqlite::Connection;
use serde::Serialize;
use snapmatch_bot::sessions::{self, Session};
use tauri::State;

use super::{App, Bot, lock};

#[derive(Debug, Serialize)]
pub struct Live {
    avg_wait_secs: f64,
    avg_response_secs: f64,
    responses: u64,
    truncated: u64,
}

#[derive(Debug, Serialize)]
pub struct Totals {
    sessions: usize,
    duration_secs: u64,
    requests: u64,
    /// Среднее время ответа по всем сеансам, взвешенное по числу запросов.
    avg_response_secs: f64,
}

#[derive(Debug, Serialize)]
pub struct ToolUse {
    server: String,
    tool: String,
    calls: i64,
    errors: i64,
    avg_ms: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Count {
    key: String,
    count: i64,
}

#[derive(Debug, Serialize)]
pub struct Statistics {
    live: Option<Live>,
    totals: Totals,
    /// Новые первыми, не больше 50.
    sessions: Vec<Session>,
    tools: Vec<ToolUse>,
    secretary: Vec<Count>,
    sources: Vec<Count>,
}

fn counts(c: &Connection, sql: &str) -> rusqlite::Result<Vec<Count>> {
    c.prepare(sql)?
        .query_map([], |r| {
            Ok(Count {
                key: r.get(0)?,
                count: r.get(1)?,
            })
        })?
        .collect()
}

fn usage(c: &Connection) -> rusqlite::Result<(Vec<ToolUse>, Vec<Count>, Vec<Count>)> {
    let tools = c
        .prepare(
            "SELECT server_name, tool_name, COUNT(*), COALESCE(SUM(status <> 'completed'), 0), AVG(duration_ms)
             FROM mcp_tool_calls GROUP BY 1, 2 ORDER BY COUNT(*) DESC, 1, 2 LIMIT 10",
        )?
        .query_map([], |r| {
            Ok(ToolUse { server: r.get(0)?, tool: r.get(1)?, calls: r.get(2)?, errors: r.get(3)?, avg_ms: r.get(4)? })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let secretary = counts(
        c,
        "SELECT status, COUNT(*) FROM secretary_events GROUP BY 1 ORDER BY 2 DESC",
    )?;
    let sources = counts(
        c,
        "SELECT COALESCE(source_mode, 'normal'), COUNT(*) FROM messages
         WHERE COALESCE(is_summary, 0) = 0 GROUP BY 1 ORDER BY 2 DESC",
    )?;
    Ok((tools, secretary, sources))
}

#[tauri::command]
pub async fn statistics(app: State<'_, App>) -> Result<Statistics, String> {
    let rt = match &*lock(&app) {
        Bot::Running(rt) => Some(std::sync::Arc::clone(rt)),
        _ => None,
    };
    let live = match rt {
        Some(rt) => {
            let s = &rt.stats;
            Some(Live {
                avg_wait_secs: s.avg_wait_secs(),
                avg_response_secs: s.avg_response_secs(),
                responses: s.responses.load(Relaxed),
                truncated: s.truncated.load(Relaxed),
            })
        }
        None => None,
    };
    let mut all = sessions::read(app.dir.root());
    let requests: u64 = all.iter().map(|s| s.requests).sum();
    let weighted: f64 = all
        .iter()
        .map(|s| s.avg_response_secs * s.requests as f64)
        .sum();
    let totals = Totals {
        sessions: all.len(),
        duration_secs: all.iter().map(|s| s.duration_secs).sum(),
        requests,
        avg_response_secs: if requests == 0 {
            0.0
        } else {
            weighted / requests as f64
        },
    };
    all.reverse();
    all.truncate(50);
    let (tools, secretary, sources) = super::chats::with_db(&app, |c| usage(c)).await?;
    Ok(Statistics {
        live,
        totals,
        sessions: all,
        tools,
        secretary,
        sources,
    })
}
