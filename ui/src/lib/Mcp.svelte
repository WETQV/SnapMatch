<script lang="ts">
  // MCP: сверху выключатель и лимиты, ниже серверы (список | форма и инструменты),
  // внизу вызовы и отказы.
  import { onMount } from "svelte";
  import { api, inApp, type McpServer, type McpServerInput, type McpView } from "./api";
  import { fadeOverflow } from "./clip";
  import { fadeScroll } from "./fade";
  import { ago } from "./format";
  import Switch from "./Switch.svelte";
  import { tip } from "./tooltip";
  import UnitField from "./UnitField.svelte";

  type EnvRow = { name: string; value: string; secret: boolean; set: boolean; touched: boolean };
  type Form = Omit<McpServerInput, "env" | "args"> & { args: string; env: EnvRow[] };

  const ACCESS: { key: "admin" | "private" | "group" | "secretary"; name: string }[] = [
    { key: "admin", name: "Админам" },
    { key: "private", name: "В личке" },
    { key: "group", name: "В группах" },
    { key: "secretary", name: "Секретарю" },
  ];

  let data = $state<McpView | null>(null);
  let loadError = $state<string | null>(null);
  let topError = $state<string | null>(null);
  let selected = $state<number | null>(null); // -1 — новый сервер
  let form = $state<Form | null>(null);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let busy = $state(false);
  let confirmDelete = $state(false);
  let limits = $state({ timeout: 30, max_calls: 5, max_chars: 12000 });

  const msg = (e: unknown) => String(e instanceof Error ? e.message : e);

  function take(v: McpView): void {
    data = v;
    limits = { timeout: v.timeout, max_calls: v.max_calls, max_chars: v.max_chars };
  }

  onMount(async () => {
    if (!inApp) return;
    try {
      take(await api.mcp());
    } catch (e) {
      loadError = msg(e);
    }
  });

  const current = $derived(selected !== null && selected >= 0 ? (data?.servers.find((s) => s.index === selected) ?? null) : null);

  function open(s: McpServer | null): void {
    selected = s ? s.index : -1;
    error = null;
    notice = null;
    confirmDelete = false;
    form = s
      ? {
          name: s.name, enabled: s.enabled, transport: s.transport === "streamable_http" ? "streamable_http" : "stdio",
          command: s.command, args: s.args.join("\n"), cwd: s.cwd, url: s.url, auto_start: s.auto_start,
          admin: s.access.admin, private: s.access.private, group: s.access.group, secretary: s.access.secretary,
          description: s.description, env: s.env.map((e) => ({ ...e, touched: false })),
        }
      : {
          name: "", enabled: true, transport: "stdio", command: "", args: "", cwd: "", url: "", auto_start: false,
          admin: true, private: false, group: false, secretary: false, description: "", env: [],
        };
  }

  async function run(p: Promise<McpView>, ok?: string, onErr: (e: string) => void = (e) => (error = e)): Promise<boolean> {
    try {
      take(await p);
      if (ok) notice = ok;
      return true;
    } catch (e) {
      onErr(msg(e));
      return false;
    }
  }

  async function addExample(): Promise<void> {
    error = null;
    notice = null;
    if (await run(api.addCalcExample(), undefined, (e) => (topError = e))) {
      const added = data?.servers.at(-1);
      if (added) open(added);
      notice = "Калькулятор добавлен. Нажми «Подключить», чтобы увидеть его инструмент.";
    }
  }

  async function save(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (!form) return;
    busy = true;
    error = null;
    notice = null;
    const input: McpServerInput = {
      ...form,
      args: form.args.split("\n").map((a) => a.trim()).filter(Boolean),
      env: form.env.map((r) => ({ name: r.name, value: r.secret && !r.touched ? null : r.value })),
    };
    const name = form.name.trim();
    const ok = await run(api.saveServer(selected === -1 ? null : selected, input), "Сохранено.");
    busy = false;
    if (ok && selected === -1) selected = data?.servers.find((s) => s.name === name)?.index ?? null;
  }

  async function connect(): Promise<void> {
    if (selected === null || selected < 0) return;
    busy = true;
    error = null;
    notice = null;
    const ok = await run(api.connectServer(selected));
    busy = false;
    if (ok && current) notice = `Подключён, инструментов: ${current.tools.length}.`;
  }

  function stateOf(s: McpServer): { text: string; kind: "ok" | "warn" | "err" | "off" } {
    if (!s.enabled) return { text: "выключен", kind: "off" };
    if (s.connected) return { text: "подключён", kind: "ok" };
    if (s.status?.status === "failed") return { text: "ошибка", kind: "err" };
    return { text: s.tools.length ? "подключится при вызове" : "ещё не подключали", kind: "warn" };
  }

  const reasonText: Record<string, string> = {
    "max_tool_calls_per_request exceeded": "лимит вызовов на ответ",
    "tool not allowed or ambiguous for request": "не разрешён в этом чате",
    "tool requires explicit user confirmation": "нужно подтверждение",
  };
</script>

<div class="mcp screen">
  <header class="head">
    <h1>MCP</h1>
  </header>

  {#if !inApp}
    <p class="muted">MCP доступен в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось прочитать настройки MCP: {loadError}</p>
  {:else if !data}
    <p class="muted">Загружаю…</p>
  {:else}
    <section class="panel top" aria-label="Общие настройки MCP">
      <div class="cells">
        <div class="cell">
          <span class="label" id="mcp-on">Инструменты для модели</span>
          <Switch checked={data.enabled} labelledby="mcp-on" on="Включены" off="Выключены" onchange={(v) => run(api.setMcp({ enabled: v }), undefined, (e) => (topError = e))} />
        </div>
        <div class="cell" use:tip={"mcp.limits"}>
          <label class="label" for="lim-t">Ждать ответа</label>
          <UnitField id="lim-t" bind:value={limits.timeout} unit="с" min={1} max={600} width="4ch" onchange={(v) => run(api.setMcp({ timeout: Math.round(v) }), undefined, (e) => (topError = e))} />
        </div>
        <div class="cell" use:tip={"mcp.limits"}>
          <label class="label" for="lim-c">Вызовов на ответ</label>
          <UnitField id="lim-c" bind:value={limits.max_calls} unit="" min={1} max={50} width="3ch" onchange={(v) => run(api.setMcp({ maxCalls: Math.round(v) }), undefined, (e) => (topError = e))} />
        </div>
        <div class="cell" use:tip={"mcp.limits"}>
          <label class="label" for="lim-s">Результат до</label>
          <UnitField id="lim-s" bind:value={limits.max_chars} unit="символов" min={500} max={200000} step={500} width="7ch" onchange={(v) => run(api.setMcp({ maxChars: Math.round(v) }), undefined, (e) => (topError = e))} />
        </div>
      </div>
      {#if topError}<p class="problem" role="alert">{topError}</p>{/if}
    </section>

    <div class="split">
      <section class="panel" aria-labelledby="srv-title">
        <div class="list-head">
          <h2 id="srv-title">Серверы</h2>
          <div class="head-actions">
            <button type="button" class="btn small" use:tip={{ title: "Пример: калькулятор", text: "Добавляет готовый сервер из комплекта SnapMatch с одним инструментом: считает выражения вроде (2 + 3) * 4. Удобно проверить, как бот работает с MCP, и посмотреть настройки на живом примере." }} onclick={addExample}>Пример: калькулятор</button>
            <button type="button" class="btn small primary" onclick={() => open(null)}>Добавить сервер</button>
          </div>
        </div>
        {#if data.servers.length === 0}
          <p class="muted">Серверов нет. Добавь первый: для запуска процессом нужна команда (node, python, npx), для удалённого нужен адрес.</p>
        {:else}
          <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <ul class="list scroll" use:fadeScroll tabindex="0">
            {#each data.servers as s (s.index)}
              {@const st = stateOf(s)}
              <li>
                <button type="button" class="pick" aria-current={selected === s.index ? "true" : undefined} onclick={() => open(s)}>
                  <span class="dot {st.kind}" aria-hidden="true"></span>
                  <span class="name mono" use:fadeOverflow>{s.name || "без названия"}</span>
                  <span class="meta" use:fadeOverflow>{st.text}, инструментов {s.tools.length}</span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      <section class="panel" aria-labelledby="form-title">
        {#if form === null}
          <h2 id="form-title">Сервер</h2>
          <p class="muted">Выбери сервер слева или добавь новый.</p>
        {:else}
          <h2 id="form-title">{selected === -1 ? "Новый сервер" : current?.name}</h2>
          {#if current?.status?.status === "failed" && current.status.details}
            <details class="failure">
              <summary>Последняя ошибка {ago(current.status.updated_at)}</summary>
              <pre>{current.status.details}</pre>
            </details>
          {/if}
          <form onsubmit={save}>
            <div class="grid2">
              <div class="field">
                <label for="s-name">Название</label>
                <input id="s-name" class="mono" bind:value={form.name} placeholder="weather" spellcheck="false" autocomplete="off" />
              </div>
              <div class="field">
                <span class="flabel" id="s-tr">Как подключаться</span>
                <div class="seg" role="group" aria-labelledby="s-tr">
                  <button type="button" aria-pressed={form.transport === "stdio"} onclick={() => form && (form.transport = "stdio")}>Процессом</button>
                  <button type="button" aria-pressed={form.transport === "streamable_http"} onclick={() => form && (form.transport = "streamable_http")}>По адресу</button>
                </div>
              </div>
            </div>
            {#if form.transport === "stdio"}
              <div class="grid2">
                <div class="field">
                  <label for="s-cmd">Команда</label>
                  <input id="s-cmd" class="mono" bind:value={form.command} placeholder="npx" spellcheck="false" autocomplete="off" />
                </div>
                <div class="field">
                  <label for="s-cwd">Рабочая папка</label>
                  <input id="s-cwd" class="mono" bind:value={form.cwd} placeholder="папка данных SnapMatch" spellcheck="false" autocomplete="off" />
                </div>
              </div>
              <div class="field">
                <label for="s-args">Аргументы, по одному в строке</label>
                <textarea id="s-args" class="mono" rows="3" bind:value={form.args} placeholder={"-y\n@modelcontextprotocol/server-filesystem"} spellcheck="false"></textarea>
              </div>
            {:else}
              <div class="field">
                <label for="s-url">Адрес</label>
                <input id="s-url" class="mono" bind:value={form.url} placeholder="https://example.com/mcp" spellcheck="false" autocomplete="off" />
              </div>
            {/if}
            <div class="field">
              <span class="flabel">Переменные окружения</span>
              {#each form.env as row, i (i)}
                <div class="env">
                  <input class="mono" aria-label="Имя переменной" bind:value={row.name} placeholder="API_KEY" spellcheck="false" autocomplete="off" />
                  <input
                    class="mono"
                    aria-label={`Значение ${row.name}`}
                    type={row.secret ? "password" : "text"}
                    bind:value={row.value}
                    oninput={() => (row.touched = true)}
                    placeholder={row.secret && row.set ? "задано, оставить как есть" : "значение"}
                    spellcheck="false"
                    autocomplete="off"
                  />
                  <button type="button" class="icon-btn" aria-label={`Убрать ${row.name || "переменную"}`} onclick={() => form?.env.splice(i, 1)}>
                    <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" /></svg>
                  </button>
                </div>
              {/each}
              <button type="button" class="btn small add" onclick={() => form?.env.push({ name: "", value: "", secret: false, set: false, touched: true })}>Добавить переменную</button>
            </div>
            <div class="field">
              <label for="s-desc">Описание</label>
              <input id="s-desc" bind:value={form.description} placeholder="для себя: что умеет сервер" autocomplete="off" />
            </div>
            <div class="cells">
              <div class="cell">
                <span class="flabel" id="s-on">Сервер</span>
                <Switch bind:checked={form.enabled} labelledby="s-on" on="Включён" off="Выключен" />
              </div>
              <div class="cell">
                <span class="flabel" id="s-auto">При запуске бота</span>
                <Switch bind:checked={form.auto_start} labelledby="s-auto" on="Подключать" off="По первому вызову" />
              </div>
            </div>
            <div class="cells" role="group" aria-label="Кому доступен" use:tip={"mcp.access"}>
              {#each ACCESS as a (a.key)}
                <div class="cell">
                  <span class="flabel" id={`acc-${a.key}`}>{a.name}</span>
                  <Switch bind:checked={form[a.key]} labelledby={`acc-${a.key}`} on="Да" off="Нет" />
                </div>
              {/each}
            </div>

            {#if error}<p class="problem" role="alert">{error}</p>{/if}
            {#if notice}<p class="ok" role="status">{notice}</p>{/if}
            <div class="actions">
              <button type="submit" class="btn primary" disabled={busy}>{selected === -1 ? "Добавить" : "Сохранить"}</button>
              {#if current}
                <button type="button" class="btn" disabled={busy || !current.enabled} onclick={connect} use:tip={"mcp.connect"}>
                  {busy ? "Подключаю…" : current.connected ? "Перезапустить" : "Подключить"}
                </button>
                {#if current.connected}
                  <button type="button" class="btn" disabled={busy} onclick={() => current && run(api.stopServer(current.index), "Остановлен.")}>Остановить</button>
                {/if}
                {#if confirmDelete}
                  <span class="confirm">Удалить «{current.name}»?
                    <button type="button" class="btn danger" onclick={async () => { if (current && (await run(api.deleteServer(current.index)))) { form = null; selected = null; } }}>Да, удалить</button>
                    <button type="button" class="btn" onclick={() => (confirmDelete = false)}>Нет</button>
                  </span>
                {:else}
                  <button type="button" class="btn ghost-danger" onclick={() => (confirmDelete = true)}>Удалить</button>
                {/if}
              {/if}
            </div>
          </form>

          {#if current && current.tools.length > 0}
            <div class="tools">
              <h3 use:tip={"mcp.confirm"}>Инструменты · {current.tools.length}</h3>
              <ul>
                {#each current.tools as t (t.name)}
                  <li>
                    <div class="tool-text">
                      <span class="mono" id={`tool-${t.name}`} use:fadeOverflow>{t.name}</span>
                      {#if t.description}<span class="meta" use:fadeOverflow>{t.description}</span>{/if}
                    </div>
                    <Switch checked={t.confirm} labelledby={`tool-${t.name}`} on="С подтверждением" off="Сам" onchange={(v) => current && run(api.setToolConfirm(current.index, t.name, v))} />
                  </li>
                {/each}
              </ul>
            </div>
          {/if}
          {#if current}
            {#each [
              { label: "Ресурсы", items: current.resources },
              { label: "Шаблоны ресурсов", items: current.resource_templates },
              { label: "Промпты", items: current.prompts },
            ] as section (section.label)}
              {#if section.items.length}
                <details class="catalog">
                  <summary>{section.label} <span class="meta mono">{section.items.length}</span></summary>
                  <ul>
                    {#each section.items as item}
                      <li>
                        <strong>{item.title || item.name}</strong>
                        {#if item.uri || item.uri_template}<span class="mono meta">{item.uri || item.uri_template}</span>{/if}
                        {#if item.description}<span class="meta">{item.description}</span>{/if}
                        {#if item.mime_type}<span class="mono meta">{item.mime_type}</span>{/if}
                        {#each item.arguments ?? [] as arg}
                          <span class="meta"><span class="mono">{arg.name}</span>{arg.required ? " (обязательный)" : ""}{arg.description ? ` · ${arg.description}` : ""}</span>
                        {/each}
                      </li>
                    {/each}
                  </ul>
                </details>
              {/if}
            {/each}
          {/if}
        {/if}
      </section>
    </div>

    <div class="split">
      <section class="panel" aria-labelledby="calls-title">
        <h2 id="calls-title">Последние вызовы</h2>
        {#if data.calls.length === 0}
          <p class="muted">Модель ещё не вызывала инструменты.</p>
        {:else}
          <ul class="log">
            {#each data.calls as c, i (i)}
              <li>
                <span class="dot {c.status === 'completed' ? 'ok' : c.status === 'rejected' ? 'warn' : 'err'}" aria-hidden="true"></span>
                <span class="mono" use:fadeOverflow>{c.server}__{c.tool}</span>
                <span class="meta">{c.duration_ms !== null ? `${c.duration_ms} мс, ` : ""}{ago(c.created_at)}</span>
                {#if c.error && c.status !== "completed"}<span class="err-text" use:fadeOverflow>{c.error}</span>{/if}
              </li>
            {/each}
          </ul>
        {/if}
      </section>
      <section class="panel" aria-labelledby="den-title">
        <h2 id="den-title">Отказы</h2>
        {#if data.denials.length === 0}
          <p class="muted">Отказов не было.</p>
        {:else}
          <ul class="log">
            {#each data.denials as d, i (i)}
              <li>
                <span class="dot warn" aria-hidden="true"></span>
                <span class="mono" use:fadeOverflow>{d.server ? `${d.server}__${d.tool}` : d.tool}</span>
                <span class="meta">{reasonText[d.reason] ?? d.reason}, {ago(d.created_at)}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .mcp { gap: 16px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; }
  h3 { font-size: 14px; font-weight: 600; }
  .label, .flabel, label { font-size: 13px; color: var(--muted); }
  .problem { color: var(--error); }
  .ok { color: var(--ok); }

  .top { display: grid; gap: 8px; }
  .catalog { border-top: 1px solid var(--border); padding-top: 10px; }
  .catalog summary { cursor: pointer; font-size: 14px; font-weight: 600; }
  .catalog summary .meta { margin-inline-start: 6px; }
  .catalog ul { display: grid; gap: 10px; margin: 10px 0 0; padding: 0; list-style: none; }
  .catalog li { display: grid; gap: 2px; min-width: 0; overflow-wrap: anywhere; }

  section { display: grid; gap: 12px; align-content: start; min-width: 0; }
  .head-actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .list-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; max-height: 420px; overflow: auto; }
  .pick {
    width: 100%; display: grid; grid-template-columns: auto minmax(0, 1fr); grid-template-areas: "dot name" "dot meta";
    gap: 0 10px; align-items: center; text-align: left; border: 0; background: none; padding: 8px 12px; border-radius: var(--r-panel);
    transition: background-color .15s var(--ease);
  }
  .pick:hover, .pick[aria-current="true"] { background: var(--raised); }
  .pick[aria-current="true"] { box-shadow: inset 0 0 0 1px var(--border); }
  .pick .dot { grid-area: dot; }
  .name { grid-area: name; font-size: 14px; }
  .meta { font-size: 12px; color: var(--muted); }
  .pick .meta { grid-area: meta; }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--muted); flex: none; }
  .dot.ok { background: var(--ok); }
  .dot.warn { background: var(--warn); }
  .dot.err { background: var(--error); }

  form { display: grid; gap: 12px; }
  .field { display: grid; gap: 4px; min-width: 0; }
  .grid2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px 16px; }
  @media (max-width: 520px) { .grid2 { grid-template-columns: 1fr; } }
  input, textarea {
    width: 100%; min-width: 0; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 14px; outline: none; transition: border-color .15s var(--ease);
  }
  textarea { resize: vertical; line-height: 1.5; }
  .mono { font-family: var(--font-mono); font-size: 13px; }
  input:focus, textarea:focus { border-color: var(--accent); }
  .seg { justify-self: start; }
  .env { display: grid; grid-template-columns: minmax(0, 2fr) minmax(0, 3fr) auto; gap: 8px; }
  .add { justify-self: start; }
  .icon-btn { width: 36px; height: 36px; display: grid; place-items: center; border: 0; border-radius: 6px; background: none; color: var(--muted); }
  .icon-btn:hover { color: var(--error); background: var(--raised); }
  .icon-btn svg { width: 10px; height: 10px; fill: none; stroke: currentColor; stroke-width: 1.4; stroke-linecap: round; }

  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .confirm { display: inline-flex; flex-wrap: wrap; align-items: center; gap: 8px; font-size: 14px; }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; white-space: nowrap; }
  .btn.danger { background: var(--error); border-color: var(--error); color: var(--on-error); }
  .btn.ghost-danger { background: none; border-color: transparent; color: var(--error); }
  .btn.ghost-danger:hover { border-color: var(--error); }

  .failure { border: 1px solid var(--border); border-radius: var(--r-panel); padding: 8px 12px; }
  .failure summary { color: var(--error); font-size: 13px; cursor: pointer; }
  .failure pre { margin: 8px 0 0; white-space: pre-wrap; overflow-wrap: anywhere; font-family: var(--font-mono); font-size: 12px; color: var(--muted); max-height: 200px; overflow: auto; }

  .tools { display: grid; gap: 8px; padding-top: 12px; border-top: 1px solid var(--border); }
  .tools ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; }
  .tools li { display: flex; align-items: center; gap: 12px; padding: 6px 0; }
  .tool-text { display: grid; gap: 2px; flex: 1; min-width: 0; }

  .log { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .log li { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; grid-template-areas: "dot name meta" ". err err"; gap: 2px 10px; align-items: center; font-size: 13px; }
  .log .dot { grid-area: dot; }
  .log .mono { grid-area: name; }
  .log .meta { grid-area: meta; white-space: nowrap; }
  .err-text { grid-area: err; font-size: 12px; color: var(--error); }
</style>
