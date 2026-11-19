# Telegram Bot API после 9.0: что нужно SnapMatch 2.0

Собрано 19.11.2026 по https://core.telegram.org/bots/api-changelog и
https://core.telegram.org/bots/api (разбор делал Haiku, ключевое сверено с кодом 1.0.5.0).
Формулировки пересказаны: перед реализацией метода сверяться с самой страницей API.

## Главный вывод для стека

**teloxide-core 0.13 знает Bot API только до 9.0** (июль 2025). Последняя версия API — **10.4**
(09.11.2026). Всё новое ниже teloxide не умеет. Поэтому в `snapmatch-bot` нужен свой тонкий
слой «сырых» вызовов Bot API (reqwest + serde) для методов и полей новее 9.0, а teloxide
используем для апдейтов, диспетчеризации и старых методов. Python-версия делает так же:
`rich_message_sender.py` ходит в API напрямую через httpx.

## Что нужно SnapMatch

| Версия | Что | Как используем | Есть в 1.0.5.0 |
|---|---|---|---|
| 9.3, 9.5, 10.0 | `sendMessageDraft(chat_id, draft_id, text, parse_mode, entities, message_thread_id)` — стриминг ответа «по мере генерации», черновик живёт ~30 с, в конце обязателен `sendMessage`. С 9.5 доступен всем ботам, с 10.0 пустой `text` показывает «Thinking…» | Стриминг ответа LLM в личке | нет (только rich-вариант) |
| 10.1 | `sendRichMessage`, `sendRichMessageDraft(chat_id, draft_id, rich_message, …)`, `editMessageText(rich_message)` | Форматированные ответы и их стриминг | да |
| 10.3 | `can_stop`, `keep_on_stop` у `sendMessageDraft` / `sendRichMessageDraft`; апдейт `stopped_message_generation` / `MessageGenerationStopped` | **Кнопка «Стоп» генерации**: отмена запроса к модели через `CancellationToken` | нет — новая фича |
| 9.4 | `style` и `icon_custom_emoji_id` у `InlineKeyboardButton` / `KeyboardButton` | Цветные кнопки меню, эмодзи на кнопках | да (`menu_renderer.py`) |
| 10.3 | `disabled` у `InlineKeyboardButton` (`DisabledButton`) | Неактивные пункты меню вместо скрытия | нет — новая фича |
| 10.2, 10.3 | Эфемерные сообщения: `EphemeralMessageParameters`, `editEphemeralMessage*`, `deleteEphemeralMessage`, `is_ephemeral` у `BotCommand` | Меню и служебные уведомления, которые видит только нажавший и которые не засоряют группу | нет — кандидат |
| 10.3 | `RichMessageButton`, `RichBlockButtons`, раскрывающиеся цитаты, компактные таблицы | Кнопки внутри rich-ответа, свёрнутые длинные цитаты | нет — кандидат |
| 10.0 | Бизнес-боты работают без Premium у владельца, `BotAccessSettings` | Секретарь доступен большему числу людей | — |
| 10.4 | `TextQuote.rich_texts`, `ReplyParameters.quote_rich_texts` | Цитирование при ответе с форматированием | нет |

Изменений во входящих голосовых, видеосообщениях и фото, а также в `business_message` и
`deleted_business_messages` за 9.1–10.4 не найдено.

## Не нужно

Чек-листы (9.1–9.6), suggested posts (9.2), подарки и звёзды, виджеты и TON (10.4),
Community (10.2), managed bots (9.6), теги участников (9.5), join requests (10.1), Mini Apps,
guest mode (10.0), live photo (10.0).

## Проверено в коде 1.0.5.0

- `try_send_rich_message_draft` шлёт `{"chat_id", "draft_id", "rich_message"}` — совпадает с
  API. (Haiku заподозрил параметр `format`, но это только строка лога.)
- `can_stop` / `keep_on_stop` нигде не передаются.
- `sendMessageDraft` (обычный, не rich) не используется.
- Цветные кнопки: `menu_renderer.py` передаёт `style` и `icon_custom_emoji_id`.

## Что прочитать отдельно перед этапом 3

Полные таблицы `InputRichMessage`, `InputRichBlock*`, `RichText*`, `EphemeralMessageParameters`
и точные значения `style` для кнопок: в отчёте были только заголовки этих разделов.
