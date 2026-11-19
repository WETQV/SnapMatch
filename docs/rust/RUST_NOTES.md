# Как пишем на Rust 1.100

Заметки собраны по официальному [RELEASES.md](https://github.com/rust-lang/rust/blob/stable/RELEASES.md)
(1.85 → 1.100, 19.11.2026) и документации Cargo. Всё, что отмечено ✅, проверено
компиляцией на `rustc 1.100.0 (0ef1bc386 2026-11-09)`.

Проект: **edition 2024**, `rust-version = "1.100"`, тулчейн закреплён в `rust-toolchain.toml`.

## Язык: что использовать

### Never type `!` стабилен (1.100) ✅
Функции, которые не возвращаются, пишем как `-> !`. `Infallible` теперь просто псевдоним
`!`, поэтому `Result<T, Infallible>` разбирается без `match`:

```rust
let Ok(v) = parse_infallible(x);   // ветки Err не существует
```

Важно: never-type fallback теперь `!` во всех редакциях. Старые хитрости с выводом
типа `()` из `panic!()` или `return` могут вести себя иначе.

### let chains (1.88, edition 2024) ✅
Вместо вложенных `if let`:

```rust
if let Some(user) = db.user(id)? && !user.banned && let Some(chat) = msg.chat() {
    // …
}
```

### `if let` guards в `match` (1.95) ✅
Очень пригодится в роутинге апдейтов Telegram:

```rust
match update {
    Cmd::Text(t) if let Some(cmd) = t.strip_prefix('/') && cmd == "start" => start(),
    Cmd::Text(_) => text(),
    Cmd::Voice(secs) if *secs > 60 => long_voice(),
    Cmd::Voice(_) => voice(),
}
```

### Async-замыкания (1.85) ✅
`async |x| { … }` вместо `|x| async move { … }`. Замыкание может заимствовать своё
окружение, и есть трейты `AsyncFn`, `AsyncFnMut`, `AsyncFnOnce` для параметров:

```rust
async fn with_retry<F: AsyncFnMut() -> Result<T, E>, T, E>(mut f: F) -> Result<T, E> { … }
```

### `async fn` в трейтах
Стабильны давно (1.75), но **не dyn-совместимы**. Для провайдеров моделей, где нужен
`Box<dyn Provider>`, используем enum провайдеров (провайдеров немного, они известны
заранее) или возвращаем `Pin<Box<dyn Future + Send>>` вручную. Крейт `async-trait`
не берём.

### Upcasting трейт-объектов (1.86)
`&dyn Sub` → `&dyn Super` теперь работает сам по себе, без методов `as_super()`.

### Точный захват `use<..>` в `impl Trait` (1.82/1.87)
В edition 2024 возвращаемый `impl Trait` захватывает **все** параметры в области
видимости, включая лайфтаймы. Если захватывать лишнее не нужно, пишем `+ use<'a, T>`.
Это частая причина неожиданных ошибок «borrow lives too long».

### Edition 2024: на что наступают
- Временные значения в хвостовом выражении блока и в `if let` теперь уничтожаются
  раньше. Охранники мьютекса в `if let Some(x) = lock().get()` больше не живут до конца
  `else`, и это хорошо.
- `extern` блоки пишутся как `unsafe extern "C" { … }`, атрибуты вроде `#[no_mangle]` как
  `#[unsafe(no_mangle)]`. Нам это нужно только в Vosk-FFI, если будем писать его сами.
- `gen` — зарезервированное слово, переменные с этим именем называть нельзя.
- `std::env::set_var` / `remove_var` теперь `unsafe`. Переменные окружения для дочерних
  MCP-процессов задаём через `Command::env`, а не через глобальное окружение.

## Стандартная библиотека: вместо лишних крейтов

| Было (крейт) | Теперь в std | С версии |
|---|---|---|
| `once_cell`, `lazy_static` | `std::sync::LazyLock`, `OnceLock`; `LazyLock::get` | 1.80 / 1.94 ✅ |
| `scopeguard` | `core::mem::DropGuard` | 1.100 ✅ |
| `cfg-if` | `cfg_select!` | 1.95 |
| `assert_matches` | `std::assert_matches!` | 1.96 ✅ |
| `async-trait` (в большинстве мест) | нативный `async fn` в трейтах | 1.75 |
| самописный `Display`-адаптер | `std::fmt::from_fn(|f| …)` | 1.93 ✅ |

Мелкие полезные API:
- `str::trim_prefix` / `trim_suffix` (1.100) ✅: как `strip_*`, но возвращают строку как
  есть, если префикса нет. Удобно для `@botname` в группах.
- `bool::ok_or` / `ok_or_else` (1.98) ✅: `flag.ok_or(Error::Forbidden)?`.
- `Option::map_or_default`, `Result::map_or_default` (1.98).
- `Box::map`, `Arc::map`, `Rc::map`, `Box::take` (1.100).
- `Vec::push_mut` (1.95): возвращает `&mut` на только что добавленный элемент.
- `String::from_utf8_lossy_owned` (1.99): без лишней копии при «грязном» UTF-8 от
  внешних процессов.
- `Vec::from_fn` (1.100), `<[T]>::array_windows` (1.94).
- Атомики: `AtomicBool::update`, `AtomicUsize::update` и т. п. (1.95) вместо циклов с
  `compare_exchange`. Подходят для счётчиков статистики.
- `#[expect(lint)]` вместо `#[allow(lint)]`: если предупреждение пропадёт, компилятор
  напомнит убрать атрибут.

## Cargo: что включено в проекте

### Встроенные линты Cargo (1.100) ✅
```toml
[workspace.lints.cargo]
unused_dependencies = "deny"          # лишняя зависимость = ошибка сборки
unused_workspace_dependencies = "warn"
```
Проверено: добавили неиспользуемую зависимость → `error: unused dependency`.
Ограничение: `[dev-dependencies]` не проверяются.

### Карантин для свежих версий крейтов (1.100) ✅
`.cargo/config.toml`:
```toml
[registry]
global-min-publish-age = "7 days"
```
Резолвер не берёт версии моложе 7 дней, если их ещё нет в `Cargo.lock`. Так мы
защищены от скомпрометированного релиза, который обычно отзывают в первые дни.
Проверено: ключ распознаётся (опечатка в ключе даёт `unused config key`). И сработал в деле:
`rusqlite 0.43` вышел меньше недели назад, Cargo отказался его брать и предложил `0.42`.

### Прочее
- `build.warnings = "deny"` (1.97) ✅: в CI через `CARGO_BUILD_WARNINGS=deny` вместо
  `RUSTFLAGS=-Dwarnings`, не сбрасывает кэш сборки.
- `cargo info <crate>`: версия, MSRV, features прямо из терминала. Для Tauri пишем
  `cargo info tauri@2`, иначе покажет 3.0-alpha.
- Новый профиль `debug` (1.99) — подготовка к тому, чтобы `dev` стал быстрее за счёт
  отладочной информации. Пока совпадает с `dev`.
- В CI инкрементальная компиляция теперь выключается сама (по переменной `CI`, 1.99).
- Новая раскладка `target/` (1.100): инструменты, которые ищут артефакты по путям, должны
  брать их из JSON-сообщений Cargo. Учесть в скриптах сборки.
- `cargo install` теперь всегда использует lockfile из пакета (1.100), `--locked` не нужен.

## Наши соглашения

- **Ошибки:** в библиотечных крейтах `thiserror` (типизированные enum'ы), в бинарниках
  и на верхнем уровне `anyhow` с `.context("…")`. Никаких `unwrap()` / `expect()` вне
  тестов (линты `clippy::unwrap_used` и `expect_used`).
- **Async:** tokio. Долгие задачи — с `CancellationToken` (tokio-util), чтобы «Остановить
  сервер» в UI останавливал всё чисто. Блокирующий SQLite — через `spawn_blocking` или
  отдельный поток-владелец соединения.
- **Логи:** `tracing`, без `println!` (линт `print_stdout`). UI получает логи событием
  через свой `tracing`-слой.
- **unsafe:** запрещён в workspace (`unsafe_code = "deny"`). Исключение потребует
  отдельного крейта и `#[expect(unsafe_code)]` с пояснением.
- **Секреты:** тип-обёртка с `Debug`, который печатает `***`, чтобы токен не утёк в логи.
- **Release-профиль:** `lto = "fat"`, `codegen-units = 1`, `opt-level = "s"`,
  `strip = "symbols"`. `panic = "abort"` **не** ставим: паника в одной задаче tokio не
  должна ронять весь бот.
