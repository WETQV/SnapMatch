<script lang="ts">
  import { api, type SecretaryChat, type SecretaryChatOverride } from "./api";
  import Select from "./Select.svelte";

  let { owner, chats, modes, behaviors, onhistorycleared }: {
    owner: number;
    chats: number[];
    modes: { id: string; name: string }[];
    behaviors: { value: string; label: string }[];
    onhistorycleared: () => void;
  } = $props();

  const inherit = { value: "", label: "Из профиля" };
  const flags = [inherit, { value: "on", label: "Включено" }, { value: "off", label: "Выключено" }];
  const toggles = [
    { key: "history_enabled", label: "История" },
    { key: "close_after_reply", label: "Закрывать после ответа" },
    { key: "turn_based_replies", label: "Отвечать по очереди" },
    { key: "media_stt_enabled", label: "Голосовые" },
    { key: "media_images_enabled", label: "Картинки" },
  ] as const;
  const numbers = [
    { key: "delay_seconds", label: "Задержка, с", min: 0, max: 600, step: "any" },
    { key: "burst_window_seconds", label: "Окно объединения, с", min: 0, max: 600, step: "any" },
    { key: "max_batch_messages", label: "Сообщений в пачке", min: 1, max: 100, step: "1" },
    { key: "session_ttl_seconds", label: "Срок разговора, с (0 — без срока)", min: 0, max: undefined, step: "1" },
  ] as const;

  let chatText = $state("");
  let opened = $state<number | null>(null);
  let current = $state<SecretaryChat | null>(null);
  let form = $state<SecretaryChatOverride | null>(null);
  let busy = $state(false);
  let confirmClear = $state(false);
  let error = $state("");
  let notice = $state("");

  function take(data: SecretaryChat): void {
    current = data;
    form = data.settings ? { ...data.settings } : {
      response_mode: null, system_prompt: null, history_enabled: null, delay_seconds: null,
      burst_window_seconds: null, max_batch_messages: null, session_ttl_seconds: null,
      close_after_reply: null, owner_message_behavior: null, turn_based_replies: null,
      allowed_mcp: null, media_stt_enabled: null, media_images_enabled: null,
    };
  }

  async function run(action: () => Promise<SecretaryChat>, success = ""): Promise<boolean> {
    busy = true;
    error = "";
    notice = "";
    confirmClear = false;
    try {
      take(await action());
      notice = success;
      return true;
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
      return false;
    } finally {
      busy = false;
    }
  }

  async function open(chat: number): Promise<void> {
    if (!Number.isSafeInteger(chat) || chat === 0) {
      error = "Укажи целый Telegram ID чата.";
      return;
    }
    if (await run(() => api.secretaryChat(owner, chat))) {
      opened = chat;
      chatText = String(chat);
    }
  }

  function save(event: SubmitEvent): void {
    event.preventDefault();
    if (opened === null || !form) return;
    const chat = opened;
    const settings = { ...form };
    void run(() => api.setSecretaryChat(owner, chat, settings), "Настройки чата сохранены.");
  }
</script>

<details class="chat-overrides">
  <summary>Настройки отдельных чатов</summary>
  <form class="actions" onsubmit={(e) => { e.preventDefault(); void open(Number(chatText.trim())); }}>
    <label class="field">
      <span class="muted">Telegram ID чата</span>
      <input class="mono" bind:value={chatText} disabled={busy} autocomplete="off" inputmode="text" />
    </label>
    <button type="submit" class="btn small" disabled={busy}>Открыть</button>
  </form>
  {#if chats.length}
    <fieldset class="recent" disabled={busy}>
      <span class="meta" id="sec-recent-label">Недавние чаты</span>
      <Select id="sec-recent-chat" labelledby="sec-recent-label"
        options={[{ value: "", label: "Выбери чат" }, ...chats.map((id) => ({ value: String(id), label: String(id) }))]}
        value={opened === null ? "" : String(opened)} onchange={(value) => { if (value) void open(Number(value)); }} />
    </fieldset>
  {/if}

  {#if current && form && opened !== null}
    {@const chat = opened}
    <p class="meta">Чат <span class="mono">{chat}</span> · сообщений в истории: {current.message_count}</p>
    <form class="overrides" onsubmit={save}>
      <fieldset disabled={busy}>
        <div class="grid">
          <div class="field">
            <span class="muted" id="sec-chat-mode-label">Режим ответа</span>
            <Select id="sec-chat-mode" labelledby="sec-chat-mode-label" options={[inherit, ...modes.map((m) => ({ value: m.id, label: m.name }))]}
              value={form.response_mode ?? ""} onchange={(v) => { if (form) form.response_mode = v || null; }} />
          </div>
          <div class="field">
            <span class="muted" id="sec-chat-owner-label">Когда владелец пишет сам</span>
            <Select id="sec-chat-owner" labelledby="sec-chat-owner-label" options={[inherit, ...behaviors]}
              value={form.owner_message_behavior ?? ""} onchange={(v) => { if (form) form.owner_message_behavior = v || null; }} />
          </div>
          {#each toggles as toggle (toggle.key)}
            <div class="field">
              <span class="muted" id={`sec-chat-${toggle.key}-label`}>{toggle.label}</span>
              <Select id={`sec-chat-${toggle.key}`} labelledby={`sec-chat-${toggle.key}-label`} options={flags}
                value={form[toggle.key] === null ? "" : form[toggle.key] ? "on" : "off"}
                onchange={(v) => { if (form) form[toggle.key] = v ? v === "on" : null; }} />
            </div>
          {/each}
          {#each numbers as number (number.key)}
            <label class="field">
              <span class="muted">{number.label}</span>
              <input type="number" class="mono" min={number.min} max={number.max} step={number.step}
                value={form[number.key] ?? ""} placeholder="Из профиля" oninput={(e) => {
                  if (form) form[number.key] = Number.isNaN(e.currentTarget.valueAsNumber) ? null : e.currentTarget.valueAsNumber;
                }} />
            </label>
          {/each}
        </div>
        <label class="field">
          <span class="muted">Промпт чата</span>
          <textarea class="mono" rows="3" placeholder="Из профиля" value={form.system_prompt ?? ""}
            oninput={(e) => { if (form) form.system_prompt = e.currentTarget.value || null; }}></textarea>
        </label>
        <label class="field">
          <span class="muted">Разрешённые MCP-серверы</span>
          <input class="mono" placeholder="Имена через запятую" value={form.allowed_mcp ?? ""}
            oninput={(e) => { if (form) form.allowed_mcp = e.currentTarget.value || null; }} />
        </label>
        <div class="actions">
          <button type="submit" class="btn small primary">Сохранить для чата</button>
          {#if current.settings}
            <button type="button" class="btn small" onclick={() => run(() => api.setSecretaryChat(owner, chat, null), "Чат снова использует настройки профиля.")}>Вернуть настройки профиля</button>
          {/if}
          {#if current.message_count > 0 && !confirmClear}
            <button type="button" class="btn small ghost-danger" onclick={() => (confirmClear = true)}>Очистить историю чата</button>
          {:else if confirmClear}
            <span class="meta">Удалить историю только этого чата?</span>
            <button type="button" class="btn small danger" onclick={async () => {
              if (await run(() => api.clearSecretaryChat(owner, chat), "История чата очищена.")) onhistorycleared();
            }}>Удалить</button>
            <button type="button" class="btn small" onclick={() => (confirmClear = false)}>Отмена</button>
          {/if}
        </div>
      </fieldset>
    </form>
  {/if}
  {#if error}<p class="problem" role="alert">{error}</p>{/if}
  {#if notice}<p class="ok" role="status">{notice}</p>{/if}
</details>

<style>
  .chat-overrides { border-top: 1px solid var(--border); padding-top: 12px; min-width: 0; }
  summary { cursor: pointer; font-size: 14px; font-weight: 600; }
  details[open] > :not(summary) { margin-top: 10px; }
  .actions { display: flex; flex-wrap: wrap; align-items: end; gap: 8px; }
  .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 180px), 1fr)); gap: 8px 12px; }
  .field { display: grid; gap: 4px; font-size: 13px; min-width: 0; }
  input, textarea {
    width: 100%; min-width: 0; min-height: 36px; padding: 6px 12px;
    border: 1px solid var(--border); border-radius: var(--r-panel); background: var(--bg);
  }
  textarea { resize: vertical; line-height: 1.5; }
  input[type="number"] { appearance: textfield; }
  input[type="number"]::-webkit-inner-spin-button,
  input[type="number"]::-webkit-outer-spin-button { appearance: none; }
  .recent { max-width: 260px; gap: 4px; }
  fieldset { display: grid; gap: 12px; min-width: 0; border: 0; margin: 0; padding: 0; }
  .meta { color: var(--muted); font-size: 13px; }
  .problem { color: var(--error); }
  .ok { color: var(--ok); }
</style>
