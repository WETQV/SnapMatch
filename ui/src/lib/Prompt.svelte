<script lang="ts">
  // Промпт: слева текст промпта, справа шаблоны, прошлые версии и параметры генерации.
  import { onMount } from "svelte";
  import { api, inApp, type PromptEntry, type PromptView } from "./api";
  import { fadeOverflow } from "./clip";
  import { fadeScroll } from "./fade";
  import { ago } from "./format";
  import { tip } from "./tooltip";
  import UnitField from "./UnitField.svelte";

  type Side = "templates" | "history" | "generation";

  let data = $state<PromptView | null>(null);
  let loadError = $state<string | null>(null);
  let draft = $state("");
  let side = $state<Side>("templates");
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let saving = $state(false);
  let templateName = $state("");
  let editor: HTMLTextAreaElement | undefined = $state();
  let paramValues = $state<Record<string, number>>({});

  const msg = (e: unknown) => String(e instanceof Error ? e.message : e);

  function take(v: PromptView, keepDraft = false): void {
    data = v;
    if (!keepDraft) draft = v.text;
    paramValues = Object.fromEntries(v.params.map((p) => [p.key, p.value]));
  }

  onMount(async () => {
    if (!inApp) return;
    try {
      take(await api.prompt());
    } catch (e) {
      loadError = msg(e);
    }
  });

  const dirty = $derived(data !== null && draft.trim() !== data.text.trim());
  // Неизвестные плейсхолдеры считаем по черновику, чтобы опечатка была видна до сохранения.
  const known = $derived(new Set([...(data?.placeholders ?? []).map((p) => p.key), "owner_name", "owner_id", "counterparty_name", "counterparty_id", "secretary_chat_id"]));
  const unknown = $derived([...new Set([...draft.matchAll(/\{\{\s*(\w+)\s*\}\}/g)].map((m) => m[1]))].filter((k) => !known.has(k)));

  async function run(p: Promise<PromptView>, ok?: string, keepDraft = false): Promise<boolean> {
    error = null;
    notice = null;
    try {
      take(await p, keepDraft);
      if (ok) notice = ok;
      return true;
    } catch (e) {
      error = msg(e);
      return false;
    }
  }

  async function save(): Promise<void> {
    saving = true;
    await run(api.savePrompt(draft), "Промпт сохранён, прежний перенесён в «Прошлые версии».");
    saving = false;
  }

  function apply(e: PromptEntry, what: string): void {
    void run(api.savePrompt(e.text), `${what} применён, прежний промпт перенесён в «Прошлые версии».`);
  }

  function insert(key: string): void {
    const token = `{{${key}}}`;
    const el = editor;
    if (!el) {
      draft += token;
      return;
    }
    const [a, b] = [el.selectionStart, el.selectionEnd];
    draft = draft.slice(0, a) + token + draft.slice(b);
    requestAnimationFrame(() => {
      el.focus();
      el.setSelectionRange(a + token.length, a + token.length);
    });
  }

  async function saveTemplate(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (await run(api.saveTemplate(templateName, draft), `Шаблон «${templateName.trim()}» сохранён.`, true)) templateName = "";
  }

  function oneLine(t: string): string {
    return t.replace(/\s+/g, " ").trim();
  }
</script>

<div class="prompt">
  <h1>Промпт</h1>

  {#if !inApp}
    <p class="muted">Промпт доступен в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось прочитать промпт: {loadError}</p>
  {:else if !data}
    <p class="muted">Загружаю промпт…</p>
  {:else}
    <div class="split">
      <section class="panel editor-panel" aria-labelledby="editor-title">
        <div class="editor-head">
          <h2 id="editor-title">Системный промпт</h2>
          <span class="muted small">
            {draft.length.toLocaleString("ru-RU")} симв.{#if data.updated_at}, сохранён {ago(data.updated_at, false)}{/if}
          </span>
        </div>
        <label class="sr-only" for="prompt-text">Текст системного промпта</label>
        <textarea
          id="prompt-text"
          bind:this={editor}
          bind:value={draft}
          use:fadeScroll
          spellcheck="false"
          placeholder="Например: Ты помощник {'{{bot_name}}'}. Отвечай коротко и по делу."
        ></textarea>
        {#if unknown.length > 0}
          <p class="warn">Бот не знает {unknown.length === 1 ? "плейсхолдер" : "плейсхолдеры"} {unknown.map((k) => `{{${k}}}`).join(", ")}: {unknown.length === 1 ? "он останется" : "они останутся"} в тексте как есть.</p>
        {/if}
        <div class="chips" aria-label="Вставить плейсхолдер">
          {#each data.placeholders as ph (ph.key)}
            <button type="button" class="chip mono" use:tip={{ title: `{{${ph.key}}}`, text: ph.description }} onclick={() => insert(ph.key)}>{`{{${ph.key}}}`}</button>
          {/each}
        </div>
        {#if error}<p class="problem" role="alert">{error}</p>{/if}
        {#if notice}<p class="ok" role="status">{notice}</p>{/if}
        <div class="actions">
          <button type="button" class="btn primary" disabled={!dirty || saving} onclick={save}>Сохранить</button>
          <button type="button" class="btn" disabled={!dirty} onclick={() => (draft = data?.text ?? "")}>Вернуть сохранённый</button>
        </div>
      </section>

      <section class="panel side-panel" aria-label="Шаблоны, версии и генерация">
        <div class="seg" role="group" aria-label="Что показать">
          <button type="button" aria-pressed={side === "templates"} onclick={() => (side = "templates")}>Шаблоны</button>
          <button type="button" aria-pressed={side === "history"} onclick={() => (side = "history")}>Прошлые версии</button>
          <button type="button" aria-pressed={side === "generation"} onclick={() => (side = "generation")}>Генерация</button>
        </div>

        {#if side === "templates"}
          <form class="inline" onsubmit={saveTemplate}>
            <label class="sr-only" for="tpl-name">Название шаблона</label>
            <input id="tpl-name" placeholder="Название шаблона" bind:value={templateName} maxlength="64" autocomplete="off" />
            <button type="submit" class="btn small" disabled={!templateName.trim() || !draft.trim()}>Сохранить текущий</button>
          </form>
          {#if data.templates.length === 0}
            <p class="muted">Шаблонов нет. Сохрани текущий промпт как шаблон, чтобы вернуться к нему позже.</p>
          {:else}
            <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <ul class="entries" use:fadeScroll tabindex="0">
              {#each data.templates as t (t.name)}
                <li>
                  <div class="entry-text">
                    <span class="entry-name" use:fadeOverflow>{t.name}</span>
                    <span class="entry-preview" use:fadeOverflow>{oneLine(t.text)}</span>
                  </div>
                  <button type="button" class="btn small" onclick={() => apply(t, "Шаблон")}>Применить</button>
                  <button type="button" class="icon-btn" aria-label={`Удалить шаблон ${t.name}`} onclick={() => run(api.deleteTemplate(t.name ?? ""), undefined, true)}>
                    <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" /></svg>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        {:else if side === "history"}
          {#if data.history.length === 0}
            <p class="muted">Прошлых версий нет. Они появятся после первой смены промпта.</p>
          {:else}
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <ul class="entries" use:fadeScroll tabindex="0">
              {#each data.history as h, i (i)}
                <li>
                  <div class="entry-text">
                    <span class="entry-name">{h.saved_at ? ago(h.saved_at, false) : "без даты"}</span>
                    <span class="entry-preview" use:fadeOverflow>{oneLine(h.text)}</span>
                  </div>
                  <button type="button" class="btn small" onclick={() => (draft = h.text)}>В редактор</button>
                  <button type="button" class="btn small" onclick={() => apply(h, "Прошлый промпт")}>Вернуть</button>
                </li>
              {/each}
            </ul>
          {/if}
        {:else}
          <div class="params">
            {#each data.params as prm (prm.key)}
              <div class="param">
                <label for={`p-${prm.key}`}>{prm.label}</label>
                <UnitField
                  id={`p-${prm.key}`}
                  bind:value={paramValues[prm.key]}
                  unit={prm.key === "max_tokens" || prm.key === "default_context_length" ? "токенов" : ""}
                  min={prm.min}
                  max={prm.max}
                  step={prm.integer ? 1 : 0.05}
                  decimal={!prm.integer}
                  width={prm.integer ? "8ch" : "5ch"}
                  onchange={(v) => run(api.setParam(prm.key, v), `${prm.label}: сохранено.`, true)}
                />
                <span class="hint">{prm.hint}</span>
              </div>
            {/each}
            <div class="param">
              <label for="ph-model">Имя модели для {"{{model_name}}"}</label>
              <input id="ph-model" value={data.model_name} placeholder="как в настройках модели" onchange={(e) => run(api.setPlaceholderDefault("model_name", (e.currentTarget as HTMLInputElement).value), "Сохранено.", true)} />
            </div>
            <div class="param">
              <label for="ph-user">Имя собеседника, если его нет в Telegram</label>
              <input id="ph-user" value={data.user_name} placeholder="User" onchange={(e) => run(api.setPlaceholderDefault("user_name", (e.currentTarget as HTMLInputElement).value), "Сохранено.", true)} />
            </div>
          </div>
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .prompt { display: grid; gap: 16px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; }
  .small { font-size: 12px; }
  .problem { color: var(--error); }
  .warn { color: var(--warn); font-size: 13px; }
  .ok { color: var(--ok); font-size: 14px; }

  .split { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; align-items: stretch; }
  @media (max-width: 900px) { .split { grid-template-columns: 1fr; } }
  .editor-panel { display: grid; gap: 12px; align-content: start; }
  .editor-head { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 8px; }
  textarea {
    width: 100%; min-height: 320px; height: calc(100vh - 420px); resize: none; padding: 12px;
    border: 1px solid var(--border); border-radius: var(--r-panel); background: var(--bg);
    font-family: var(--font-mono); font-size: 13px; line-height: 1.55; outline: none;
    transition: border-color .15s var(--ease);
  }
  textarea:focus { border-color: var(--accent); }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .chip {
    border: 1px solid var(--border); background: var(--raised); border-radius: 6px; padding: 2px 8px;
    font-size: 12px; color: var(--muted); min-height: 28px; transition: color .15s var(--ease), border-color .15s var(--ease);
  }
  .chip:hover { color: var(--text); border-color: var(--muted); }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }

  .side-panel { display: grid; gap: 12px; align-content: start; }
  .seg { justify-self: start; }
  .inline { display: flex; gap: 8px; }
  input {
    width: 100%; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 14px; outline: none; transition: border-color .15s var(--ease);
  }
  input:focus { border-color: var(--accent); }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; white-space: nowrap; }
  .entries { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; max-height: calc(100vh - 340px); overflow: auto; }
  .entries li { display: flex; align-items: center; gap: 8px; padding: 8px 12px; border-radius: var(--r-panel); transition: background-color .15s var(--ease); }
  .entries li:hover { background: var(--raised); }
  .entry-text { display: grid; gap: 2px; flex: 1; min-width: 0; }
  .entry-name { font-size: 14px; }
  .entry-preview { font-size: 12px; color: var(--muted); }
  .icon-btn { width: 32px; height: 32px; display: grid; place-items: center; border: 0; border-radius: 6px; background: none; color: var(--muted); }
  .icon-btn:hover { color: var(--error); background: var(--bg); }
  .icon-btn svg { width: 10px; height: 10px; fill: none; stroke: currentColor; stroke-width: 1.4; stroke-linecap: round; }

  .params { display: grid; gap: 4px; }
  .param { display: grid; grid-template-columns: minmax(0, 1fr) auto; grid-template-areas: "label field" "hint hint"; gap: 4px 12px; align-items: center; padding: 10px 0; border-top: 1px solid var(--border); }
  .param:first-child { border-top: 0; }
  .param label { grid-area: label; font-size: 14px; }
  .param :global(.unit-field), .param input { grid-area: field; }
  .param input { width: 220px; }
  .hint { grid-area: hint; font-size: 12px; color: var(--muted); }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
