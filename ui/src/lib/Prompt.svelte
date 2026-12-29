<script lang="ts">
  // Промпт: слева текст промпта, справа шаблоны и параметры генерации.
  import { onMount, tick } from "svelte";
  import { api, inApp, type PromptView } from "./api";
  import { fadeOverflow } from "./clip";
  import { fadeScroll } from "./fade";
  import { caretXY } from "./caret";
  import { ago } from "./format";
  import { tip } from "./tooltip";
  import UnitField from "./UnitField.svelte";

  type Side = "templates" | "generation";

  let data = $state<PromptView | null>(null);
  let loadError = $state<string | null>(null);
  let draft = $state("");
  let side = $state<Side>("templates");
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let saving = $state(false);
  let templateName = $state("");
  let confirmClear = $state(false);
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
    await run(api.savePrompt(draft), "Промпт сохранён.");
    saving = false;
  }

  function editCopy(text: string): void {
    draft = text;
    notice = "Текст в редакторе. Чтобы применить его, нажми «Сохранить».";
    editor?.focus();
  }

  // ── Плейсхолдеры: кнопка со списком и автодополнение после «{{» ──
  let menuOpen = $state(false);
  let menuButton: HTMLButtonElement | undefined = $state();
  let menuQuery = $state("");
  let menuActive = $state(0);
  /** Автодополнение: позиция «{{» в тексте, фильтр, координаты под курсором. */
  let ac = $state<{ start: number; filter: string; x: number; y: number } | null>(null);
  let acActive = $state(0);

  const all = $derived(data?.placeholders ?? []);
  const menuItems = $derived(all.filter((p) => !menuQuery.trim() || `${p.key} ${p.description}`.toLowerCase().includes(menuQuery.trim().toLowerCase())));
  const acItems = $derived(ac ? all.filter((p) => p.key.startsWith(ac!.filter.toLowerCase())) : []);

  function detect(): void {
    const el = editor;
    if (!el) return;
    const pos = el.selectionStart;
    const m = el.value.slice(0, pos).match(/\{\{\s*(\w*)$/);
    if (!m || el.selectionEnd !== pos) {
      ac = null;
      return;
    }
    const { x, y, line } = caretXY(el, pos);
    const next = { start: pos - m[0].length, filter: m[1], x: Math.min(x, el.clientWidth - Math.min(260, el.clientWidth - 16) - 8), y: y + line + 4 };
    if (!ac || ac.filter !== next.filter) acActive = 0;
    ac = next;
  }

  function pickAc(key: string): void {
    const el = editor;
    if (!el || !ac) return;
    const token = `{{${key}}}`;
    const end = el.selectionStart;
    draft = draft.slice(0, ac.start) + token + draft.slice(end);
    const caret = ac.start + token.length;
    ac = null;
    requestAnimationFrame(() => {
      el.focus();
      el.setSelectionRange(caret, caret);
    });
  }

  function editorKey(e: KeyboardEvent): void {
    if (!ac || acItems.length === 0) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      acActive = (acActive + (e.key === "ArrowDown" ? 1 : -1) + acItems.length) % acItems.length;
    } else if (e.key === "Enter" || e.key === "Tab") {
      e.preventDefault();
      pickAc(acItems[acActive].key);
    } else if (e.key === "Escape") {
      e.preventDefault();
      ac = null;
    }
  }

  function menuKey(e: KeyboardEvent): void {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!menuItems.length) return;
      menuActive = (menuActive + (e.key === "ArrowDown" ? 1 : -1) + menuItems.length) % menuItems.length;
      void tick().then(() => document.getElementById(`ph-option-${menuActive}`)?.scrollIntoView({ block: "nearest" }));
    } else if (e.key === "Enter") {
      e.preventDefault();
      const it = menuItems[menuActive];
      if (it) {
        menuOpen = false;
        insert(it.key);
      }
    } else if (e.key === "Escape") {
      e.preventDefault();
      menuOpen = false;
      menuButton?.focus();
    }
  }

  function outside(node: HTMLElement) {
    const h = (e: PointerEvent) => {
      if (menuOpen && !node.contains(e.target as Node)) menuOpen = false;
    };
    document.addEventListener("pointerdown", h, true);
    return { destroy: () => document.removeEventListener("pointerdown", h, true) };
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

<div class="prompt screen fit">
  <h1>Промпт</h1>

  {#if !inApp}
    <p class="muted">Промпт доступен в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось прочитать промпт: {loadError}</p>
  {:else if !data}
    <p class="muted">Загружаю промпт…</p>
  {:else}
    <div class="split fill">
      <section class="panel editor-panel" aria-labelledby="editor-title">
        <div class="editor-head">
          <div class="title">
            <h2 id="editor-title">Системный промпт</h2>
            <span class="muted small">
              {draft.length.toLocaleString("ru-RU")} симв.{#if data.updated_at}, сохранён {ago(data.updated_at, false)}{/if}
            </span>
          </div>
          <div class="ph-menu" use:outside>
            <button
              type="button"
              class="btn small"
              aria-haspopup="dialog"
              aria-expanded={menuOpen}
              bind:this={menuButton}
              onclick={() => {
                menuOpen = !menuOpen; menuQuery = ""; menuActive = 0;
              }}
            >Вставить плейсхолдер</button>
            {#if menuOpen}
              <div class="ph-pop" role="dialog" aria-label="Плейсхолдеры">
                <label class="sr-only" for="ph-search">Поиск плейсхолдера</label>
                <!-- svelte-ignore a11y_autofocus -->
                <input id="ph-search" class="ph-search" role="combobox" aria-expanded="true" aria-controls="ph-list" aria-activedescendant={menuItems.length ? `ph-option-${menuActive}` : undefined} placeholder="Поиск" bind:value={menuQuery} oninput={() => (menuActive = 0)} onkeydown={menuKey} autofocus autocomplete="off" />
                <ul id="ph-list" class="ph-list" role="listbox" aria-label="Плейсхолдеры">
                  {#each menuItems as ph, i (ph.key)}
                    <!-- svelte-ignore a11y_click_events_have_key_events -->
                    <li id={`ph-option-${i}`} role="option" aria-selected={i === menuActive} class:active={i === menuActive} onpointermove={() => (menuActive = i)} onclick={() => { menuOpen = false; insert(ph.key); }}>
                      <span class="mono">{`{{${ph.key}}}`}</span>
                      <span class="desc">{ph.description}</span>
                    </li>
                  {:else}
                    <li class="desc empty">Ничего не нашлось.</li>
                  {/each}
                </ul>
              </div>
            {/if}
          </div>
        </div>
        <label class="sr-only" for="prompt-text">Текст системного промпта</label>
        <div class="editor-wrap scroll">
          <textarea
            id="prompt-text"
            bind:this={editor}
            bind:value={draft}
            use:fadeScroll
            spellcheck="false"
            placeholder="Например: Ты помощник {'{{bot_name}}'}. Отвечай коротко и по делу. Набери {'{{'}, чтобы вставить плейсхолдер."
            oninput={detect}
            onclick={detect}
            onkeyup={(e) => { if (!["ArrowDown", "ArrowUp", "Enter", "Tab", "Escape"].includes(e.key)) detect(); }}
            onkeydown={editorKey}
            onblur={() => setTimeout(() => (ac = null), 150)}
            onscroll={() => ac && detect()}
            aria-autocomplete="list"
            aria-controls="ph-ac"
          ></textarea>
          {#if ac && acItems.length > 0}
            <ul id="ph-ac" class="ph-ac" role="listbox" aria-label="Подходящие плейсхолдеры" style:left={`${Math.max(ac.x, 8)}px`} style:top={`${ac.y}px`}>
              {#each acItems as ph, i (ph.key)}
                <!-- svelte-ignore a11y_click_events_have_key_events -->
                <li role="option" aria-selected={i === acActive} class:active={i === acActive} onpointerdown={(e) => { e.preventDefault(); pickAc(ph.key); }}>
                  <span class="mono">{`{{${ph.key}}}`}</span>
                  <span class="desc">{ph.description}</span>
                </li>
              {/each}
            </ul>
          {/if}
        </div>
        {#if unknown.length > 0}
          <p class="warn">Бот не знает {unknown.length === 1 ? "плейсхолдер" : "плейсхолдеры"} {unknown.map((k) => `{{${k}}}`).join(", ")}: {unknown.length === 1 ? "он останется" : "они останутся"} в тексте как есть.</p>
        {/if}
        {#if error}<p class="problem" role="alert">{error}</p>{/if}
        {#if notice}<p class="ok" role="status">{notice}</p>{/if}
        <div class="actions">
          <button type="button" class="btn primary" disabled={!dirty || saving} onclick={save}>Сохранить</button>
          <button type="button" class="btn" disabled={!dirty} onclick={() => (draft = data?.text ?? "")}>Отменить правки</button>
        </div>
      </section>

      <section class="panel side-panel" aria-label="Шаблоны и генерация">
        <div class="seg" role="group" aria-label="Что показать">
          <button type="button" aria-pressed={side === "templates"} onclick={() => (side = "templates")}>Шаблоны</button>
          <button type="button" aria-pressed={side === "generation"} onclick={() => { side = "generation"; confirmClear = false; }}>Генерация</button>
        </div>

        {#if side === "templates"}
          <form class="inline" onsubmit={saveTemplate}>
            <label class="sr-only" for="tpl-name">Название шаблона</label>
            <input id="tpl-name" placeholder="Название шаблона" bind:value={templateName} maxlength="64" autocomplete="off" />
            <button type="submit" class="btn small" disabled={!templateName.trim() || !draft.trim()}>В шаблоны</button>
          </form>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div class="library scroll" role="region" aria-label="Сохранённые промпты" use:fadeScroll tabindex="0">
            {#if data.templates.length === 0}
              <p class="muted">Шаблонов нет. Сохрани текущий промпт как шаблон, чтобы вернуться к нему позже.</p>
            {:else}
              <ul class="entries">
                {#each data.templates as t (t.name)}
                  <li>
                    <div class="entry-text">
                      <span class="entry-name" use:fadeOverflow>{t.name}</span>
                      <span class="entry-preview" use:fadeOverflow>{oneLine(t.text)}</span>
                    </div>
                    <button type="button" class="btn small" onclick={() => editCopy(t.text)}>В редактор</button>
                    <button type="button" class="icon-btn" aria-label={`Удалить шаблон ${t.name}`} onclick={() => run(api.deleteTemplate(t.name ?? ""), undefined, true)}>
                      <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" /></svg>
                    </button>
                  </li>
                {/each}
              </ul>
            {/if}
            {#if data.history.length}
              <details ontoggle={(e) => { if (!e.currentTarget.open) confirmClear = false; }}>
                <summary>Архив промптов · {data.history.length}</summary>
                <p class="muted">Новые версии сюда не попадают. Нужный текст можно открыть в редакторе и сохранить как шаблон.</p>
                <ul class="entries">
                  {#each data.history as h, i (i)}
                    <li>
                      <div class="entry-text">
                        <span class="entry-name">{h.saved_at ? ago(h.saved_at, false) : "Без даты"}</span>
                        <span class="entry-preview" use:fadeOverflow>{oneLine(h.text)}</span>
                      </div>
                      <button type="button" class="btn small" onclick={() => editCopy(h.text)}>В редактор</button>
                    </li>
                  {/each}
                </ul>
                {#if confirmClear}
                  <p>Удалить весь архив? Текущий промпт и шаблоны останутся.</p>
                  <div class="actions">
                    <button type="button" class="btn small danger" onclick={() => { confirmClear = false; void run(api.clearPromptHistory(), "Архив очищен.", true); }}>Удалить архив</button>
                    <button type="button" class="btn small" onclick={() => (confirmClear = false)}>Отмена</button>
                  </div>
                {:else}
                  <button type="button" class="btn small danger" onclick={() => (confirmClear = true)}>Очистить архив</button>
                {/if}
              </details>
            {/if}
          </div>
        {:else}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div class="params scroll" role="region" aria-label="Параметры генерации" tabindex="0" use:fadeScroll>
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
            <div class="param placeholder">
              <label for="ph-model">Имя модели для {"{{model_name}}"}</label>
              <input id="ph-model" value={data.model_name} placeholder="как в настройках модели" onchange={(e) => run(api.setPlaceholderDefault("model_name", (e.currentTarget as HTMLInputElement).value), "Сохранено.", true)} />
            </div>
            <div class="param placeholder">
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
  .prompt { gap: 16px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; }
  .small { font-size: 12px; }
  .problem { color: var(--error); }
  .warn { color: var(--warn); font-size: 13px; }
  .ok { color: var(--ok); font-size: 14px; }

  .editor-panel { display: grid; gap: 12px; align-content: start; overflow-wrap: anywhere; }
  @media (min-width: 901px) {
    .editor-panel { overflow-y: auto; }
    .editor-panel .editor-wrap { min-height: 120px; }
    .editor-wrap textarea { min-height: 0; }
  }
  .editor-head { position: relative; display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 8px; }
  textarea {
    width: 100%; min-height: 240px; resize: none; padding: 12px;
    border: 1px solid var(--border); border-radius: var(--r-panel); background: var(--bg);
    font-family: var(--font-mono); font-size: 13px; line-height: 1.55; outline: none;
    transition: border-color .15s var(--ease);
  }
  textarea:focus { border-color: var(--accent); }
  .editor-head .title { display: grid; gap: 2px; }
  .ph-pop {
    position: absolute; right: 0; top: calc(100% + 6px); z-index: 40; width: min(340px, 100%); display: grid; gap: 8px; padding: 8px;
    background: var(--surface); border: 1px solid var(--border); box-shadow: var(--shadow-tip);
    border-radius: var(--r-bubble) var(--r-tail) var(--r-bubble) var(--r-bubble);
  }
  .ph-search {
    width: 100%; min-height: 32px; padding: 4px 10px; border: 1px solid var(--border); border-radius: 6px; background: var(--bg); font-size: 13px; outline: none;
  }
  .ph-search:focus { border-color: var(--accent); }
  .ph-list, .ph-ac { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; max-height: 280px; overflow: auto; }
  .ph-list { max-height: min(240px, 28vh); }
  .ph-list li, .ph-ac li { display: grid; gap: 2px; padding: 6px 8px; border-radius: 6px; cursor: pointer; }
  .ph-list li.active, .ph-ac li.active { background: var(--raised); }
  .ph-list .mono, .ph-ac .mono { font-size: 12px; color: var(--text); }
  .desc { font-size: 12px; color: var(--muted); }
  .empty { padding: 6px 8px; }
  .editor-wrap { position: relative; display: flex; flex-direction: column; }
  .editor-wrap textarea { flex: 1; }
  .ph-ac {
    position: absolute; z-index: 40; width: min(260px, calc(100% - 16px)); padding: 4px;
    background: var(--surface); border: 1px solid var(--border); box-shadow: var(--shadow-tip);
    border-radius: var(--r-tail) var(--r-bubble) var(--r-bubble) var(--r-bubble);
  }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .editor-panel .actions button { flex: 1 1 auto; padding-inline: 10px; }

  .side-panel { display: grid; gap: 12px; align-content: start; }
  .seg { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .inline { display: flex; flex-wrap: wrap; gap: 8px; }
  .inline input { flex: 1 1 164px; min-width: 0; }
  .inline button { flex: 1 0 auto; }
  .library { display: grid; gap: 12px; }
  details { border-top: 1px solid var(--border); font-size: 14px; }
  summary { padding: 12px 0; cursor: pointer; }
  details p, details .entries { margin-bottom: 12px; }
  .btn.danger { color: var(--error); }
  input {
    width: 100%; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 14px; outline: none; transition: border-color .15s var(--ease);
  }
  input:focus { border-color: var(--accent); }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; white-space: nowrap; }
  .entries { list-style: none; margin: 0; padding: 0; display: grid; align-content: start; gap: 4px; }
  .entries li { display: flex; align-items: center; gap: 8px; padding: 8px 12px; border-radius: var(--r-panel); transition: background-color .15s var(--ease); }
  .entries li:hover { background: var(--raised); }
  .entry-text { display: grid; gap: 2px; flex: 1; min-width: 0; }
  .entry-name { font-size: 14px; }
  .entry-preview { font-size: 12px; color: var(--muted); }
  .icon-btn { width: 32px; height: 32px; display: grid; place-items: center; border: 0; border-radius: 6px; background: none; color: var(--muted); }
  .icon-btn:hover { color: var(--error); background: var(--bg); }
  .icon-btn svg { width: 10px; height: 10px; fill: none; stroke: currentColor; stroke-width: 1.4; stroke-linecap: round; }

  .params { display: grid; align-content: start; gap: 4px; }
  .param { display: grid; grid-template-columns: minmax(0, 1fr) auto; grid-template-areas: "label field" "hint hint"; gap: 4px 12px; align-items: center; padding: 10px 0; border-top: 1px solid var(--border); }
  .param:first-child { border-top: 0; }
  .param label { grid-area: label; font-size: 14px; overflow-wrap: anywhere; }
  .param :global(.unit-field), .param input { grid-area: field; }
  .param.placeholder { grid-template-columns: minmax(0, 1fr) minmax(0, min(220px, 52%)); }
  .param input { width: 100%; min-width: 0; }
  @media (max-width: 900px) {
    .library, .params { max-height: none; overflow: visible; }
  }
  @media (max-width: 520px) {
    .param.placeholder { grid-template-columns: minmax(0, 1fr); grid-template-areas: "label" "field"; }
  }
  .hint { grid-area: hint; font-size: 12px; color: var(--muted); }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
