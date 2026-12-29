<script lang="ts">
  // Голос: слева настройки распознавания, справа расшифровки и их счётчики.
  import { onMount } from "svelte";
  import { api, inApp, type Transcription, type VoicePatch, type VoiceView } from "./api";
  import { fadeOverflow } from "./clip";
  import { fadeScroll } from "./fade";
  import { ago } from "./format";
  import Switch from "./Switch.svelte";
  import { tip } from "./tooltip";
  import UnitField from "./UnitField.svelte";

  const ENGINES = [
    { id: "custom", name: "Свой сервер" },
    { id: "openai", name: "OpenAI" },
    { id: "groq", name: "Groq" },
  ];

  let data = $state<VoiceView | null>(null);
  let loadError = $state<string | null>(null);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let key = $state("");
  let limit = $state(25);
  let filter = $state<"all" | "error">("all");
  let confirmClear = $state(false);

  const msg = (e: unknown) => String(e instanceof Error ? e.message : e);

  function take(v: VoiceView): void {
    data = v;
    limit = v.max_upload_mb;
  }

  onMount(async () => {
    if (!inApp) return;
    try {
      take(await api.voice());
    } catch (e) {
      loadError = msg(e);
    }
  });

  async function set(patch: VoicePatch, ok?: string): Promise<void> {
    error = null;
    notice = null;
    try {
      take(await api.setVoice(patch));
      if (ok) notice = ok;
    } catch (e) {
      error = msg(e);
    }
  }

  const ready = $derived(data ? ("Ok" in data.ready ? { ok: true, text: data.ready.Ok } : { ok: false, text: data.ready.Err }) : null);
  const shown = $derived((data?.recent ?? []).filter((t) => filter === "all" || t.status === "error"));
  const minutes = $derived(Math.round((data?.stats.duration_sec ?? 0) / 60));

  function label(t: Transcription): string {
    const who = t.author_username ? `@${t.author_username}` : t.author_telegram_id ? String(t.author_telegram_id) : "кто-то";
    return `${t.media_type === "video_note" ? "Кружочек" : "Голосовое"} от ${who}`;
  }
</script>

<div class="voice screen fit">
  <h1>Голос</h1>

  {#if !inApp}
    <p class="muted">Настройки голоса доступны в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось прочитать настройки голоса: {loadError}</p>
  {:else if !data}
    <p class="muted">Загружаю…</p>
  {:else}
    <div class="split fill">
      <section class="panel recognition" aria-labelledby="stt-title" use:fadeScroll>
        <h2 id="stt-title">Распознавание</h2>

        <div class="cells row-cells">
          <div class="cell">
            <span class="label" id="stt-on">Голосовые и кружочки</span>
            <Switch checked={data.enabled} labelledby="stt-on" on="Вкл" off="Выкл" onchange={(v) => set({ enabled: v })} />
          </div>
          <div class="cell" use:tip={"voice.annotate"}>
            <span class="label" id="stt-mark">Пометка</span>
            <Switch checked={data.annotate} labelledby="stt-mark" on="Есть" off="Нет" onchange={(v) => set({ annotate: v })} />
          </div>
          <div class="cell" use:tip={"voice.limit"}>
            <label class="label" for="stt-limit">Лимит файла</label>
            <UnitField id="stt-limit" bind:value={limit} unit="МБ" min={1} max={100} width="3ch" onchange={(v) => set({ max_upload_mb: Math.round(v) })} />
          </div>
        </div>

        <div class="row field">
          <span class="label" id="stt-engine" use:tip={"voice.engine"}>Движок</span>
          <div class="seg" role="group" aria-labelledby="stt-engine">
            {#each ENGINES as e (e.id)}
              <button type="button" aria-pressed={data.engine === e.id} onclick={() => set({ engine: e.id })}>{e.name}</button>
            {/each}
          </div>
        </div>

        {#if data.engine}
          {#if data.engine === "custom"}
            <div class="row field">
              <label class="label" for="stt-url">Адрес сервера</label>
              <input id="stt-url" class="mono" value={data.custom_base_url} placeholder="http://localhost:8000/v1" spellcheck="false" autocomplete="off" onchange={(e) => set({ base_url: (e.currentTarget as HTMLInputElement).value }, "Адрес сохранён.")} />
            </div>
          {/if}
          <div class="row field">
            <label class="label" for="stt-key">Ключ</label>
            <form class="inline" onsubmit={(e) => { e.preventDefault(); void set({ key }, key.trim() ? "Ключ сохранён." : "Ключ убран.").then(() => (key = "")); }}>
              <input
                id="stt-key"
                class="mono"
                type="password"
                bind:value={key}
                autocomplete="off"
                placeholder={data.key_masked ? `${data.key_masked}, оставить как есть` : data.engine === "custom" ? "обычно не нужен" : "ключ сервиса"}
              />
              {#if key.trim() || data.key_masked}
                <button type="submit" class="btn small">{key.trim() ? "Сохранить" : "Убрать ключ"}</button>
              {/if}
            </form>
          </div>
          <div class="row field">
            <label class="label" for="stt-model">Модель</label>
            <input id="stt-model" class="mono" value={data.model} spellcheck="false" autocomplete="off" onchange={(e) => set({ model: (e.currentTarget as HTMLInputElement).value }, "Модель сохранена.")} />
          </div>
        {/if}

        {#if ready}
          <p class="status" class:ok={ready.ok} class:warn={!ready.ok && !!data.engine}>
            {#if ready.ok}Готово: запросы пойдут на <span class="mono">{ready.text}</span>{:else}{ready.text}{/if}
          </p>
        {/if}
        {#if error}<p class="problem" role="alert">{error}</p>{/if}
        {#if notice}<p class="ok" role="status">{notice}</p>{/if}
      </section>

      <section class="panel list-panel" aria-labelledby="tr-title">
        <div class="list-head">
          <h2 id="tr-title">Расшифровки</h2>
          <div class="seg" role="group" aria-label="Какие показать">
            <button type="button" aria-pressed={filter === "all"} onclick={() => (filter = "all")}>Все</button>
            <button type="button" aria-pressed={filter === "error"} onclick={() => (filter = "error")}>Ошибки{data.stats.error ? ` · ${data.stats.error}` : ""}</button>
          </div>
        </div>
        {#if data.stats.total > 0}
          <p class="note">
            Распознано {data.stats.ok} из {data.stats.total}, без речи {data.stats.empty}, ошибок {data.stats.error}. Это {minutes} мин речи: {data.stats.voice} голосовых и {data.stats.video_note} кружочков.
          </p>
        {/if}
        {#if shown.length === 0}
          <p class="muted">{filter === "error" ? "Ошибок не было." : "Расшифровок пока нет. Они появятся, когда боту пришлют голосовое или кружочек."}</p>
        {:else}
          <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <ul class="list scroll" use:fadeScroll tabindex="0">
            {#each shown as t, i (i)}
              <li class:failed={t.status === "error"}>
                <span class="by"><span use:fadeOverflow>{label(t)}</span><span class="when">{ago(t.created_at)}</span></span>
                {#if t.status === "error"}
                  <p class="problem small">{t.error}</p>
                {:else if t.status === "empty"}
                  <p class="muted small">Речи не нашлось.</p>
                {:else}
                  <p class="text">{t.text}</p>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
        {#if data.stats.total > 0}
          <div class="clear">
            {#if confirmClear}
              <span class="small">Удалить всю историю расшифровок? Тексты в переписке останутся.</span>
              <button type="button" class="btn small danger" onclick={async () => { confirmClear = false; try { take(await api.clearTranscriptions()); } catch (e) { error = msg(e); } }}>Удалить</button>
              <button type="button" class="btn small" onclick={() => (confirmClear = false)}>Отмена</button>
            {:else}
              <button type="button" class="btn small ghost-danger" onclick={() => (confirmClear = true)}>Очистить историю</button>
            {/if}
          </div>
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .voice { gap: 16px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; }
  .label { font-size: 13px; color: var(--muted); min-width: 0; }
  .problem { color: var(--error); overflow-wrap: anywhere; }
  .ok { color: var(--ok); }
  .warn { color: var(--warn); }
  .small { font-size: 13px; }
  .note { font-size: 13px; color: var(--muted); }

  section { display: grid; gap: 4px; align-content: start; }
  .recognition { container-type: inline-size; }
  @media (min-width: 901px) {
    .recognition, .list-panel { overflow-y: auto; }
  }
  .list-panel { gap: 12px; }

  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; padding: 12px 0; border-top: 1px solid var(--border); }
  .field { display: grid; grid-template-columns: 112px minmax(0, 1fr); }
  @container (max-width: 406px) {
    .field { grid-template-columns: minmax(0, 1fr); }
    .row { padding: 8px 0; gap: 4px; }
    .row-cells { padding: 8px 0; gap: 6px; }
    .cell { grid-template-columns: minmax(0, 1fr) 122px; }
    .seg button { padding-inline: 6px; }
  }
  .inline { display: flex; flex-wrap: wrap; gap: 8px; min-width: 0; }
  .inline input { flex: 1 1 146px; }
  input:not([type="number"]) {
    width: 100%; min-width: 0; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 14px; outline: none; transition: border-color .15s var(--ease);
  }
  input.mono { font-family: var(--font-mono); font-size: 13px; }
  input:not([type="number"]):focus { border-color: var(--accent); }
  .status { font-size: 14px; padding-top: 8px; border-top: 1px solid var(--border); overflow-wrap: anywhere; }

  .list-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px; }
  .list { list-style: none; margin: 0; padding: 0; display: grid; align-content: start; gap: 12px; }
  .list li { display: grid; gap: 4px; padding: 10px 12px; border-radius: var(--r-tail) var(--r-bubble) var(--r-bubble) var(--r-bubble); background: var(--raised); }
  .list li.failed { background: none; border: 1px solid var(--border); }
  .by { display: flex; gap: 8px; font-size: 12px; color: var(--muted); }
  .by span:first-child { flex: 1; }
  .when { white-space: nowrap; }
  .text { font-size: 14px; line-height: 1.45; overflow-wrap: anywhere; }
  .clear { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; white-space: nowrap; }
  .btn.danger { background: var(--error); border-color: var(--error); color: var(--on-error); }
  .btn.ghost-danger { background: none; border-color: transparent; color: var(--error); }
  .btn.ghost-danger:hover { border-color: var(--error); }
</style>
