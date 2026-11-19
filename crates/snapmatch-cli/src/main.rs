//! Запуск SnapMatch без окна. Нужен на этапах 1–6, пока нет интерфейса на Tauri,
//! а потом для серверов без графики.

use std::io::Write as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut out = std::io::stdout().lock();
    match writeln!(
        out,
        "SnapMatch {} (headless, каркас)",
        snapmatch_core::APP_VERSION
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
