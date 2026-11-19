# Аудит Python-версии 1.0.5.0

Сделан 19.11.2026 на `feature/new-ui` @ `1531faa`. Инструменты: `vulture` (мёртвый код,
порог уверенности 60%), `pyflakes` (неиспользуемые импорты), ручной разбор бинарника
PyInstaller 1.0.4.4 под Linux, `grep` по всему дереву для проверки каждой находки.

Цель: понять, что из этого **не нужно переносить** и почему сборка такая тяжёлая.

## 1. Из чего состоит сборка (Linux, 93,4 МБ в сжатом виде)

| Что | МБ | Комментарий |
|---|---:|---|
| PyQt6 / Qt6 | 38,4 | Интерфейс |
| Системные библиотеки (GTK3, X11, cairo, harfbuzz, glib, freetype…) | ~10–12 | Тянет Qt-плагин платформы и стиля |
| PYZ (байткод Python всех пакетов) | 15,4 | Раздут `collect_all(...)`, см. ниже |
| cryptography + libcrypto + libssl | 7,4 | Для Fernet хватило бы пары примитивов |
| libpython | 3,0 | |
| pydantic + pydantic_core | 2,5 | Напрямую не используется |
| tiktoken | 1,2 | Внутри уже Rust |
| aiogram, aiohttp (C-расширения), regex, sqlite… | остальное | |

**Вывод.** Интерфейс занимает около половины, и ещё треть приходится на сам Python и
пакеты, которые собираются целиком на всякий случай. В Rust-версии всё это заменяют
один бинарник и системный WebView.

## 2. Лишние зависимости

| Зависимость | Что не так | В Rust |
|---|---|---|
| `python-dotenv` | Есть в `requirements.txt`, но **нигде не импортируется** | Не нужна |
| `httpx` | Импортируется в одном файле (`rich_message_sender.py`), при этом основной HTTP-клиент `aiohttp`. Два HTTP-стека на одну задачу | Один `reqwest` |
| `pydantic` | Напрямую не используется (его тянут aiogram и mcp), но в spec-файле `collect_all('pydantic')`, `pydantic_core`, `pydantic_settings` | `serde` |
| `mcp` | Нужен только клиент, а в сборку через `collect_submodules('mcp')` попадает и серверная часть | `rmcp` с features только для клиента |
| `qtawesome` | Целый шрифт иконок ради 55 иконок | Inline SVG-иконки в UI |
| `cryptography` | Нужен только Fernet (AES-128-CBC + HMAC-SHA256) | Крейт `fernet` |
| ffmpeg (`ffmpeg.exe` 97 МБ до сжатия, в сборке с Vosk) | Нужен только для конвертации под **локальный** Vosk. Облачные API (OpenAI, Groq) принимают OGG/Opus из Telegram напрямую | Стандартная сборка без ffmpeg; для Vosk декодировать Opus крейтами (проверить на этапе 5) |

Что в spec-файле собирается целиком через `collect_all`: `httpx`, `httpcore`, `h11`,
`certifi`, `anyio`, `aiogram`, `pydantic`, `pydantic_core`, `pydantic_settings`,
`httpx_sse`, `jsonschema`. Так обходили проблемы со скрытыми импортами в PyInstaller, но
это тащит в сборку весь код пакетов.

## 3. Мёртвый код: не переносим

Каждое имя проверено поиском по `bot/ utils/ config/ gui/ main.py tools/`: **0 вызовов**,
кроме самого определения.

**Бот**
- `menu_handlers.py`: `_format_mcp_server_details`, `_read_log_tail`,
  `_format_recent_actions`, `_actor_from_update`, `_chat_from_update`
- `secretary_runtime.py`: `handle_secretary_message`, `close_secretary_runtime`
- `secretary_response.py`: `handle_secretary_model_response`
- `context_manager.py`: `check_context_overflow_and_notify`
- `image_processor.py`: `ensure_image_available`; `redownload_image` только импортируется,
  но не вызывается
- `mcp_runtime.py`: `list_server_tools`, `call_server_tool` (живы только `*_async`-версии)
- `mcp_permissions.py`: `allowed_tool_keys_for_context`
- `menu_renderer.py`: `_state`
- `group_manager.py`: `get_status`
- `state_handlers.py`: `get_user_state`, `reset_user_state`, `get_history`, `remove_state`;
  атрибуты `last_active`, `in_queue` пишутся, но не читаются. Похоже, весь модуль —
  пережиток, проверить при переносе бота.

**Утилиты и БД**
- `message_db.py`: `get_user_messages`, `get_user_messages_by_telegram_id`,
  `delete_messages_by_user_id`, `delete_messages_older_than`, `get_oldest_active_messages`
- `voice_processor.py`: `transcribe_voice` (живой путь: `transcribe_media`)
- `llm_response.py`: класс `LLMResponse`
- `resource_manager.py`: `load_splash_image`, `ensure_assets_directory`
- `encryption.py`: импорты `hashes`, `PBKDF2HMAC` (PBKDF2 не используется, ключ хранится
  в файле как есть)
- `config/settings.py`: `get_model_settings`
- `main.py`: `check_token_changed`, `get_current_token`, флаг `_shutdown_requested`

**GUI** (переписывается целиком, приводится для полноты)
- `gui/admin_dashboard.py`: класс `AdminPanel`
- `settings_panel.py`: `open_placeholders_dialog`
- `stats_service.py`: `get_compact_stats_string`, `get_full_stats_text`
- `model_service.py`: `get_model_by_id`; `admin_panel_base.py`: `show_page`
- `design/widgets.py`: `set_value`, `is_open`; `design/dialogs.py`: `ask3` (1 упоминание,
  не вызов)
- `user_management.py`: атрибуты `current_chat_type`, `_last_message_count`, `entities_tab`
  пишутся, но не читаются

Кроме того, `pyflakes` находит **66** неиспользуемых импортов или переменных.

## 4. Что учесть при переносе

- **Схема БД без версии.** `PRAGMA user_version = 0`, миграции делаются вызовами `ALTER`
  при старте. В Rust вводим `user_version`-миграции: первая миграция признаёт текущую
  схему 1.0.5.0 как исходную и ничего не ломает.
- **GUI ходит в бэкенд напрямую.** Импорты `config.settings`, `database_manager`,
  `queue_manager`, `mcp_runtime`, `prompt_manager` и других прямо из виджетов. В Rust всё
  это пойдёт через команды и события Tauri.
- **Строки callback'ов меню.** Кнопки в уже отправленных сообщениях Telegram продолжат
  присылать старые callback-данные. Формат нужно сохранить или обработать старый вариант.
- **Портативный режим.** Если рядом с бинарником лежит `config.json`, данные хранятся там же.
