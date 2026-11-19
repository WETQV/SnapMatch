# Совместимость с данными 1.0.x

Rust-версия должна подхватить данные Python-версии без каких-либо действий со стороны
пользователя. Всё ниже взято из кода `feature/new-ui` @ `1531faa`.

## Каталог данных (`utils/app_paths.py`)

Выбирается при старте в таком порядке:
1. `SNAPMATCH_DATA_DIR`, если задан;
2. текущая папка, если в ней есть `config.json` (портативный режим);
3. при запуске из исходников — корень проекта, если там есть `config.json`;
4. иначе пользовательский каталог:
   - Windows: `%LOCALAPPDATA%\SnapMatch` (если `LOCALAPPDATA` нет — домашняя папка);
   - Linux: `$XDG_DATA_HOME/snapmatch`, по умолчанию `~/.local/share/snapmatch`.

Python-версия делает этот каталог **текущей рабочей папкой** (`os.chdir`), и все
относительные пути (`config.json`, `database.db`, `app.log`, загрузки) считаются от
неё. В Rust не делаем `chdir`, а передаём явный `DataDir` и строим пути от него.

Lock-файл единственного экземпляра: `%LOCALAPPDATA%\SnapMatch` /
`$XDG_RUNTIME_DIR/snapmatch` (если доступен на запись), иначе `~/.cache/snapmatch`.

## `.encryption_key` (`utils/encryption.py`)

Где искать, по порядку:
1. `.encryption_key` в текущей папке (наследие старых версий);
2. `$SNAPMATCH_DATA_DIR/.encryption_key`;
3. Windows: `%LOCALAPPDATA%\SnapMatch\.encryption_key`;
   Linux: `$XDG_DATA_HOME/snapmatch/.encryption_key`.

Содержимое: ключ Fernet как есть (44 байта, url-safe base64), без перевода строки.
Если ключа нет, создаётся новый (на Linux с правами `0600`, открытие с флагом `x`).

## Секреты в `config.json`

Шифруемые поля верхнего уровня: `telegram_token`, `api_key`, `openai_api_key`,
`stt_openai_key`, `stt_groq_key`, `stt_custom_key`. Плюс `models[].api_key` у каждой
модели.

Формат значения:

```
"ENC:" + base64_standard( fernet_token )
```

Fernet-токен **уже** в url-safe base64, а поверх него ещё раз применяется обычный base64.
То есть кодирование двойное. Rust-версия обязана:
- при чтении: снять `ENC:` → `base64::STANDARD.decode` → `Fernet::decrypt` (токен как
  ASCII-строка);
- значения без префикса `ENC:` считать открытым текстом (старые конфиги);
- при записи использовать ровно этот же формат, чтобы Python-версия могла прочитать
  конфиг обратно (на время перехода).

Пустые значения не шифруются.

## Ключи `config.json`

По `config.example.json`:

```
accept_bot_messages, admin_telegram_ids, bot_access_policy, chat_system_notifications,
database_path, default_context_length, format_html, format_markdown, frequency_penalty,
group_parallel_mode, history_summary_enabled, load_balancing_strategy, log_file,
max_summaries_in_prompt, max_tokens, mcp, models, oled_mode, presence_penalty,
reject_empty_mentions, repeat_penalty, respond_only_on_mention, rich_messages,
secretary_mode, seed, stt_annotate, stt_enabled, stt_engine, stt_groq_key, stt_groq_model,
stt_model_path, stt_openai_key, stt_openai_model, summary_max_chars_per_line,
summary_max_lines, summary_min_messages, summary_trigger_ratio, system_prompt,
telegram_menu, telegram_token, temperature, top_k, top_p
```

Настоящий конфиг может содержать и другие ключи (тема, акцент, настройки окна и т. п.).
Поэтому структура настроек в Rust хранит всё неизвестное в
`#[serde(flatten)] extra: serde_json::Map<…>` и записывает обратно без потерь.

## База `database.db`

`PRAGMA user_version = 0`, миграции делаются вызовами `ALTER` при старте.

Таблицы (16): `users`, `messages`, `group_chats`, `voice_transcriptions`,
`mcp_server_status`, `mcp_tool_calls`, `mcp_access_audit`,
`secretary_business_connections`, `secretary_chat_settings`, `secretary_events`,
`secretary_pending_responses`, `secretary_profiles`, `secretary_prompt_history`,
`secretary_prompt_templates`, `secretary_response_locks`, `secretary_sessions`.

Индексы: `idx_messages_chat_tgid`, `idx_messages_chat_ts`,
`idx_messages_secretary_context`, `idx_messages_secretary_source_chat`,
`idx_messages_user_chat_ts`, `idx_secretary_business_connections_owner`,
`idx_secretary_events_owner`, `idx_secretary_response_locks_key`,
`idx_secretary_sessions_active`, `idx_voice_transcriptions_created`.

План для Rust:
- миграция №1 приводит базу к схеме 1.0.5.0 (повторяет `CREATE … IF NOT EXISTS` и
  `ALTER` из `base_db.py` и соседних модулей) и ставит `user_version = 1`;
- дальше только последовательные миграции;
- пока идёт переход, новые колонки добавляем так, чтобы Python-версия их просто
  игнорировала (nullable, без переименований).

Полные `CREATE TABLE` снимаем на этапе 1 командой `sqlite3 database.db .schema` с копии
настоящей базы в `testdata/private/`.

## Тестовые данные

`testdata/private/` в `.gitignore`. Туда кладём **копии** (не оригиналы) `config.json`,
`.encryption_key`, `database.db`. Тесты совместимости ищут их там и пропускаются, если
файлов нет (например, в CI).

## Время в базе

- `users.last_activity`: **локальное** время, `YYYY-MM-DD HH:MM:SS.ffffff` (Python `datetime.now()`).
- `messages.timestamp`, `edited_at`, `created_at` и другие поля по умолчанию: **UTC**, `YYYY-MM-DD HH:MM:SS` (`CURRENT_TIMESTAMP`).
- Rust пишет те же форматы в тех же поясах; сравнения «онлайн за 2 минуты» идут по локальному времени, как в 1.0.x.
