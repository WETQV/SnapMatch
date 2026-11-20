# SnapMatch 2.0: переписываем на Rust

Ветка `rust/rewrite`, папка `SnapMatch-rust/` (git worktree общего репозитория).
Начато 19.11.2026. Отправная точка: `feature/new-ui` @ `1531faa` (SnapMatch 1.0.5.0).

## Зачем

| | 1.0.x (Python + PyQt6) | 2.0 (цель) |
|---|---|---|
| Размер сборки Linux | 93 МБ (из них Qt около 50 МБ) | 15–20 МБ |
| Интерфейс | PyQt6, 11 тыс. строк | Tauri 2 + Svelte 5, системный WebView |
| Запуск | распаковка PyInstaller, секунды | почти мгновенный |
| HTTP-стеки | два (aiohttp и httpx) | один (reqwest) |

Подробный разбор того, что тянет Python-версия: [PYTHON_AUDIT.md](PYTHON_AUDIT.md).

## Главные правила

1. **Python-версия остаётся эталоном.** Её код лежит в этом же дереве (`bot/`, `utils/`,
   `config/`, `gui/`, `main.py`), пока Rust-версия не догонит её по возможностям. Удаляем
   на этапе 8.
2. **Данные пользователя переходят сами.** Тот же `config.json` (с секретами `ENC:`),
   тот же `.encryption_key`, тот же `database.db`, те же каталоги данных.
   См. [COMPAT.md](COMPAT.md).
3. **Не переносим мёртвый код.** Список в аудите.
4. **Каждый этап заканчивается рабочим результатом**, который можно запустить и проверить.
5. **Логику проверяем против Python.** Чистые функции переносим через
   [rust-anything](https://github.com/erkamyaman/rust-anything): он записывает поведение
   Python и сверяет с ним Rust-версию (`record`, затем `diff`, затем `gate`). Сам
   инструмент не обязателен: те же записанные кейсы можно гонять как обычные тесты.
6. **Код пишем на Rust 1.100, edition 2024.** Приёмы описаны в [RUST_NOTES.md](RUST_NOTES.md).

## Устройство

```
SnapMatch-rust/
├── Cargo.toml              workspace, общие версии, линты, release-профиль
├── rust-toolchain.toml     Rust 1.100 закреплён
├── .cargo/config.toml      карантин для свежих версий крейтов (7 дней)
├── crates/
│   ├── snapmatch-core/     пути, настройки + Fernet, SQLite, общие типы, события
│   ├── snapmatch-llm/      клиенты моделей, стриминг, стратегии, токены
│   ├── snapmatch-mcp/      MCP-клиент (rmcp), права, аудит
│   ├── snapmatch-voice/    STT: облако; Vosk за feature `local-stt`
│   ├── snapmatch-telegram/ свой клиент Bot API 10.4 (типы, методы, UTF-16)
│   ├── snapmatch-bot/      команды, меню, очередь, группы, секретарь
│   └── snapmatch-cli/      `snapmatch-headless`: запуск без окна
├── app/                    (этап 7) Tauri 2: src-tauri, команды IPC, трей
├── ui/                     (этап 7) Svelte 5 + Vite + TypeScript
└── docs/rust/              этот план и заметки
```

Зависимости между крейтами идут в одну сторону: `core` ← `llm`, `mcp`, `voice` ← `bot` ←
`cli` / `app`. Интерфейс общается с ядром только через команды Tauri (запрос и ответ) и
события (поток: логи, статус сервера, новые сообщения, счётчики). Прямых вызовов «из окна
в базу», как сейчас в `gui/`, больше нет.

## Стек

| Задача | Крейт | Версия на 19.11.2026 |
|---|---|---|
| Async-рантайм | tokio | 1.54 |
| Telegram Bot API (+ Business) | свой крейт `snapmatch-telegram` (reqwest + serde) | Bot API 10.4; teloxide отстаёт (9.0), см. TELEGRAM_API.md |
| HTTP, SSE-стриминг | reqwest | 0.13 |
| MCP | rmcp | 3.11 |
| SQLite | rusqlite (`bundled`) | 0.42 (0.43 не прошёл 7-дневный карантин) |
| Fernet | fernet | 0.2 |
| Токены | tiktoken-rs | 0.12 |
| Сериализация | serde, serde_json | 1.0 |
| Ошибки | thiserror (библиотеки), anyhow (бинарники) | 2.0 / 1.0 |
| Логи | tracing, tracing-subscriber | 0.1 |
| GUI | tauri | **2.12** (не 3.0-alpha) |
| Плагины Tauri | single-instance 2.5, window-state 2.5, dialog 2.8, opener 2.7, log 2.10 | |
| Фронтенд | Svelte 5.58, Vite 8.3, @tauri-apps/api 2.12 | |
| Локальный STT | vosk (необязательно) | 0.3 |

Версии сверены через `cargo info` и `npm view`. Обращаем внимание: у Tauri и его плагинов
`cargo info` по умолчанию показывает 3.0-alpha, поэтому указываем `tauri = "2"`.

## Этапы

Отметки: `[ ]` не начато, `[~]` в работе, `[x]` готово.

### 0. Каркас `[x]`
- [x] Worktree `SnapMatch-rust/`, ветка `rust/rewrite`
- [x] Workspace, edition 2024, Rust 1.100 закреплён
- [x] Линты: `unsafe_code = deny`, clippy (`unwrap_used`, `expect_used`, …),
      `cargo::unused_dependencies = deny`
- [x] Карантин для свежих версий: `registry.global-min-publish-age = "7 days"`
- [x] Аудит Python-версии, план, заметки о совместимости
- [x] CI: `cargo fmt --check`, `cargo clippy`, `cargo test` на Linux и Windows (`.github/workflows/rust.yml`, `CARGO_BUILD_WARNINGS=deny`)

### 1. Основа (`snapmatch-core`) `[x]`
- [x] Каталог данных: `SNAPMATCH_DATA_DIR` → `config.json` в текущей папке (портативный
      режим) → `%LOCALAPPDATA%\SnapMatch` / `$XDG_DATA_HOME/snapmatch` (`paths.rs`)
- [x] Fernet и формат `ENC:` (двойной base64), поиск и создание `.encryption_key` (`crypto.rs`),
      без OpenSSL (feature `rustcrypto`)
- [x] Типизированные настройки + `extra` на каждом уровне: неизвестные ключи не теряются
      (`settings/model.rs`)
- [x] Нормализация как в `SettingsManager.__init__` + поле с неверным типом сбрасывается к
      умолчанию поштучно и попадает в отчёт (`settings/normalize.rs`)
- [x] Атомарная запись `config.json` с `config.json.bak`, чтение `.bak` при повреждении,
      перенос старых списков промптов в `system_prompt_*.json` (`settings/store.rs`)
- [x] Режим «только чтение» без побочных эффектов (`open_existing` + `read`)
- [x] SQLite: WAL, миграция №1 = `create_tables()` из 1.0.5.0 слово в слово, `user_version = 1`,
      `inspect` без изменений (`db.rs`)
- [x] Сверка с эталонами, снятыми с Python-кода: Fernet-вектор и `PRAGMA table_info` пустой базы
      совпадают полностью (`tests/python_compat.rs`)
- [x] Тесты на копиях настоящих файлов из `testdata/private/` (`tests/real_data.rs`)
- [x] `snapmatch-headless check` (только чтение) и `upgrade`

**Проверено 19.11.2026:** на копии старых данных (`legacy`: 3 модели, `ENC:`-секреты, база из 4
таблиц, 677 сообщений) Rust сделал `upgrade`, после чего Python 1.0.5.0 прочитал конфиг
(`validate_settings` = ok, все секреты расшифрованы, `weight` остался `int`), списки промптов и
базу (677 сообщений, 4 пользователя) без ошибок.

Отложено: секреты в системном хранилище (`keyring`) — см. «Открытые вопросы».

### 2. Модели (`snapmatch-llm`) `[x]`
- [x] Клиент OpenAI-совместимых API (OpenAI, OpenRouter, Groq, Chutes, Ollama, LM Studio, свой URL)
      и Anthropic Messages; один HTTP-пул, TLS через rustls + ring, сертификаты из системы
- [x] SSE-стриминг для **обоих** API (в 1.0.x Anthropic не стримился), usage из стрима
- [x] Повторы: сеть, 429, 5xx; у Chutes до 12 попыток и «No matching cord»
- [x] Reasoning: все провайдеры и режимы; откат без reasoning, если сервер не понял, с
      запоминанием до перезагрузки
- [x] Пул моделей: round_robin / random_weighted / least_used, vision, eligible, min_context;
      выбор = бронь (`Lease`)
- [x] Движок: цикл MCP-инструментов (OpenAI и Anthropic), лимит вызовов, «сырые» tool_call в
      тексте, повтор на пустой ответ и плейсхолдер, учёт токенов (API или локальная оценка)
- [x] Сверка с Python: 2128 эталонных случаев (`tests/fixtures/python_golden.json`)
- [x] `token_usage` в базе с подрезкой до 50 000 строк
- [x] `snapmatch-headless ask [--model ID] [--no-stream] "вопрос"`
- [ ] Точный подсчёт токенов (tiktoken-rs) — решить вместе с размером сборки, см. вопросы

Отличия от 1.0.x (исправленные ошибки) — в [BEHAVIOR_CHANGES.md](BEHAVIOR_CHANGES.md).

### 3. Бот (`snapmatch-bot`) `[ ]`
- [x] `snapmatch-telegram`: свой клиент Bot API 10.4 (типы апдейтов, ~15 методов, черновики с `can_stop`,
      стили и `disabled` у кнопок, flood control, токен не попадает в ошибки)
- [ ] Long polling; команды `/start`, сброс истории и контекста, перезагрузка моделей
- [ ] Меню (`menu_handlers` + `menu_renderer`) — callback-данные совместимы со старыми кнопками
- [ ] Очередь запросов, приоритеты пользователей, параллельный режим групп
- [ ] Контекст и сводки истории (`context_manager`, `history_manager`)
- [ ] Доступ: политика бота, баны, админы, роли
- [ ] Rich-сообщения, HTML/Markdown-форматирование, картинки
- [ ] Свой слой «сырых» вызовов Bot API для всего новее 9.0 (teloxide-core 0.13 знает только 9.0),
      см. [TELEGRAM_API.md](TELEGRAM_API.md)
- [ ] Стриминг ответа через `sendMessageDraft` / `sendRichMessageDraft`
- [ ] **Новое:** кнопка «Стоп» генерации (`can_stop`, апдейт `stopped_message_generation`) →
      отмена запроса к модели
- [~] **Новое:** админ-панель `/menu` заново — цвет по смыслу, человеческие тексты, кастомные
      (анимированные) эмодзи владельца с Premium, `disabled`-кнопки, **паритет с десктопной
      админкой**, см. [TG_ADMIN_PANEL.md](TG_ADMIN_PANEL.md).
      Готово: тема, главный экран, сводка, пауза, модели, настройки, история, личные настройки,
      оформление (пак эмодзи по ссылке), пользователи, промпт (шаблоны, история, плейсхолдеры),
      генерация, группы, доступ, журнал (последние 500 событий в памяти).
      Дальше: голос, MCP и секретари — вместе со своими этапами.
- [ ] Эфемерные сообщения для меню в группах (оценить)
- [x] `snapmatch-headless run`: бот работает без окна (сквозные тесты на фальшивых Telegram и модели)

### 4. MCP (`snapmatch-mcp`) `[ ]`
- [ ] Транспорты stdio / SSE / streamable HTTP через rmcp
- [ ] Реестр серверов, discovery инструментов, статусы в БД
- [ ] Права на инструменты по контексту, аудит вызовов
- [ ] Корректная остановка дочерних процессов (Windows: Job Object; Linux: группа процессов)

### 5. Голос (`snapmatch-voice`) `[ ]`
- [ ] OpenAI / Groq / свой endpoint: отправляем OGG/Opus из Telegram как есть, без ffmpeg
- [ ] История расшифровок в БД
- [ ] Vosk за feature `local-stt`: декодирование Opus без ffmpeg (крейты `ogg` + декодер Opus)
      — проверить на этапе, это может убрать ffmpeg из сборки совсем

### 6. Секретарь `[ ]`
- [ ] Business-подключения, входящие, debounce, ожидающие ответы, блокировки
- [ ] Профили, шаблоны промптов, история промптов, сессии

### 7. Интерфейс (Tauri 2 + Svelte 5) `[ ]`
- [ ] **Перед началом на Linux:**
      `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev librsvg2-dev libayatana-appindicator3-dev`
- [ ] Каркас `app/` + `ui/`, capabilities (только нужные разрешения для окна)
- [ ] Типизированный IPC: команды с `serde` и TS-типы из Rust (выбрать ts-rs или
      tauri-specta, на 19.11.2026 tauri-specta всё ещё в rc)
- [ ] Своя рамка окна (`decorations: false`), трей, одна копия приложения
      (`tauri-plugin-single-instance`), позиция и размер окна (`window-state`)
- [ ] Дизайн-токены из `gui/design/tokens.py` → CSS-переменные; темы светлая / тёмная /
      OLED / системная, акцентный цвет
- [ ] Экраны: Пользователи, Настройки, Голос, Расшифровки, Доп. настройки, MCP, Секретарь,
      Статистика, логи
- [ ] Доступность: клавиатура, фокус, `prefers-reduced-motion`, контраст
- [ ] Дизайн можно переделывать (решение от 19.11.2026). Прогнать тексты и декор через правила
      скилла **unslop-ui** (`~/.agents/skills/unslop-ui`, U1–U20 + `references/tokens.md`);
      сам скилл запускается только командой `/unslop-ui` от пользователя.
      **НАПОМНИТЬ пользователю запустить `/unslop-ui` в начале этапа и после первых экранов.**

### 8. Сборка и выпуск `[ ]`
- [ ] Windows: NSIS или MSI от Tauri, либо текущий Inno Setup поверх exe
- [ ] Linux: `.deb` (Tauri bundler), зависимость от `libwebkit2gtk-4.1-0`
- [ ] GitHub Actions: сборка, тесты, релиз
- [ ] Удалить Python-код, `snapmatch.spec`, `requirements*.txt`; обновить README и CHANGELOG
- [ ] Версия 2.0.0

### 9. Мобильная версия (Android, iOS) `[ ]`

Решение пользователя (20.11.2026): функционал десктопа должен быть и на телефоне, меняется
только интерфейс. Пример, на который он ориентируется, — PocketPal (локальные модели на телефоне).

- [ ] Сборка Tauri 2 под Android (затем iOS) из того же проекта; ядро (`snapmatch-core`,
      `-llm`, `-bot`, `-telegram`) уже собирается без изменений: SQLite `bundled`,
      rustls + ring, reqwest
- [ ] Мобильная раскладка тех же экранов (интерфейс этапа 7 с самого начала адаптивный)
- [ ] Бот на телефоне: Android — foreground service с уведомлением «SnapMatch работает»;
      iOS долгую фоновую работу не разрешает — там режим «пока приложение открыто» и пульт
- [ ] Режим «пульт»: телефон управляет ботом, запущенным на компьютере/сервере
      (те же команды, что у интерфейса, но по сети с авторизацией)
- [ ] Локальные модели на телефоне: если PocketPal или похожее приложение отдаёт
      OpenAI-совместимый адрес, SnapMatch подключится к нему как к обычной модели —
      проверить на практике; иначе — встроенный движок (оценить отдельно)
- [ ] Ограничения: MCP-серверы (дочерние процессы) на телефоне не запускаются — только
      удалённые MCP по HTTP; локальный Vosk — по возможности

Чтобы не закрыть дорогу уже сейчас:
- интерфейс общается с ядром только через команды/события — их можно отдать и по сети;
- интерфейс адаптивный с первого экрана;
- платформенные вещи (MCP-процессы, Vosk, трей) — отдельными feature-флагами.

## Открытые вопросы

- tiktoken-rs добавляет в бинарник словари (несколько МБ). Собранная 1.0.x на деле считала
  эвристикой (tiktoken качает словари из сети). Оставить эвристику или взять точный подсчёт?

- Хранить секреты в системном хранилище (Windows Credential Manager, Secret Service)
  через `keyring` вместо `ENC:` в файле? Удобно и безопаснее, но нужна миграция в обе
  стороны. Решить к концу этапа 1.
- Генерация TS-типов: ts-rs (стабильный) или tauri-specta (rc). Решить в начале этапа 7.
- Нужен ли вообще локальный Vosk, или достаточно облачного STT? От этого зависит,
  останется ли ffmpeg.
