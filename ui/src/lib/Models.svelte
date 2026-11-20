<script lang="ts">
  // Модели: слева список (вкл/выкл, нагрузка, расход), справа форма выбранной или новой модели.
  import { onMount } from "svelte";
  import { flip } from "svelte/animate";
  import { api, inApp, type ModelInput, type ModelView, type ModelsView, type ReasoningMode, type ReasoningProvider } from "./api";
  import { motionOn } from "./appearance.svelte";
  import { fadeScroll } from "./fade";
  import Switch from "./Switch.svelte";
  import { tip } from "./tooltip";
  import UnitField from "./UnitField.svelte";

  const STRATEGIES = [
    { id: "round_robin", name: "По очереди" },
    { id: "random_weighted", name: "Случайно, с весами" },
    { id: "least_used", name: "Наименее загруженная" },
  ];
  const MODES: { id: ReasoningMode; name: string }[] = [
    { id: "default", name: "Как у модели" },
    { id: "off", name: "Выкл" },
    { id: "minimal", name: "Минимум" },
    { id: "low", name: "Мало" },
    { id: "medium", name: "Средне" },
    { id: "high", name: "Много" },
    { id: "auto", name: "Сама решает" },
  ];
  const PROVIDERS: { id: ReasoningProvider; name: string }[] = [
    { id: "auto", name: "Определить по адресу" },
    { id: "openrouter", name: "OpenRouter" },
    { id: "openai_compatible", name: "OpenAI-совместимый" },
    { id: "anthropic_adaptive", name: "Anthropic, адаптивно" },
    { id: "anthropic_budget", name: "Anthropic, бюджет токенов" },
  ];

  let data = $state<ModelsView | null>(null);
  let loadError = $state<string | null>(null);
  let listError = $state<string | null>(null);

  /** null — ничего не выбрано; "" — новая модель; иначе id. */
  let selected = $state<string | null>(null);
  let form = $state<ModelInput | null>(null);
  let newKey = $state("");
  let formError = $state<string | null>(null);
  let saving = $state(false);
  let confirmDelete = $state(false);

  const msg = (e: unknown) => String(e instanceof Error ? e.message : e);
  const d = (ms: number) => (motionOn() ? ms : 0);

  onMount(async () => {
    if (!inApp) return;
    try {
      data = await api.models();
    } catch (e) {
      loadError = msg(e);
    }
  });

  function blank(): ModelInput {
    return {
      id: "", base_url: "https://", api_type: "openai", api_key: null, active: true, weight: 1, supports_vision: false,
      max_concurrent_requests: 1, context_window_size: 32768, reasoning_mode: "default", reasoning_provider: "auto",
      reasoning_budget_tokens: 1024, reasoning_hide_internal: true, disable_sampling_for_reasoning: false,
    };
  }

  function open(m: ModelView | null): void {
    selected = m ? m.id : "";
    const { key_masked: _k, live: _l, usage: _u, ...rest } = m ?? { ...blank(), key_masked: null, live: null, usage: null };
    form = { ...blank(), ...rest, api_key: null };
    newKey = "";
    formError = null;
    confirmDelete = false;
  }

  const current = $derived(data?.models.find((m) => m.id === selected) ?? null);

  async function run(p: Promise<ModelsView>, onError: (e: string) => void): Promise<boolean> {
    try {
      data = await p;
      return true;
    } catch (e) {
      onError(msg(e));
      return false;
    }
  }

  async function toggleActive(m: ModelView, v: boolean): Promise<void> {
    listError = null;
    if (!(await run(api.setModelActive(m.id, v), (e) => (listError = e)))) m.active = !v;
  }

  async function save(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (!form) return;
    saving = true;
    formError = null;
    const payload = { ...form, api_key: newKey.trim() ? newKey.trim() : selected === "" ? "" : null };
    const ok = await run(api.saveModel(selected || null, payload), (x) => (formError = x));
    saving = false;
    if (ok) {
      selected = form.id.trim();
      newKey = "";
    }
  }

  async function remove(): Promise<void> {
    if (!selected) return;
    if (await run(api.deleteModel(selected), (x) => (formError = x))) {
      selected = null;
      form = null;
    }
  }

  function host(url: string): string {
    try {
      return new URL(url).host;
    } catch {
      return url;
    }
  }

  function compact(n: number): string {
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1).replace(".", ",")} млн`;
    if (n >= 10_000) return `${Math.round(n / 1000)} тыс.`;
    return n.toLocaleString("ru-RU");
  }

  const thinks = $derived(form !== null && form.reasoning_mode !== "default" && form.reasoning_mode !== "off");
</script>

<div class="models">
  <header class="head">
    <h1>Модели</h1>
    {#if data}
      <div class="strategy">
        <span class="label" id="strategy-label" use:tip={"models.strategy"}>Выбор модели</span>
        <div class="seg" role="group" aria-labelledby="strategy-label">
          {#each STRATEGIES as s (s.id)}
            <button
              type="button"
              aria-pressed={data.strategy === s.id || (s.id === "round_robin" && !STRATEGIES.some((x) => x.id === data?.strategy))}
              onclick={() => run(api.setStrategy(s.id), (e) => (listError = e))}
            >{s.name}</button>
          {/each}
        </div>
      </div>
    {/if}
  </header>

  {#if !inApp}
    <p class="muted">Модели доступны в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось прочитать модели: {loadError}</p>
  {:else if !data}
    <p class="muted">Загружаю модели…</p>
  {:else}
    <div class="split">
      <section class="panel list-panel" aria-labelledby="list-title">
        <div class="list-head">
          <h2 id="list-title">Подключённые</h2>
          <button type="button" class="btn small primary" onclick={() => open(null)}>Добавить модель</button>
        </div>
        {#if listError}<p class="problem" role="alert">{listError}</p>{/if}
        {#if data.models.length === 0}
          <p class="muted">Моделей пока нет. Добавь первую: нужен адрес API, ключ и название модели.</p>
        {:else}
          <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <ul class="list" use:fadeScroll tabindex="0" aria-label="Модели">
            {#each data.models as m (m.id)}
              <li class="item" class:selected={selected === m.id} animate:flip={{ duration: d(220) }}>
                <Switch checked={m.active} labelledby={`m-${m.id}`} on="" off="" onchange={(v) => toggleActive(m, v)} />
                <button type="button" class="pick" id={`m-${m.id}`} aria-current={selected === m.id ? "true" : undefined} onclick={() => open(m)}>
                  <span class="name mono">{m.id}</span>
                  <span class="meta">
                    {host(m.base_url)}{#if m.supports_vision}, видит картинки{/if}
                  </span>
                </button>
                <span class="nums">
                  {#if m.live}
                    <span class="now" class:busy={m.live.active > 0}>{m.live.active} из {m.max_concurrent_requests}</span>
                  {/if}
                  <span class="muted">{compact(m.usage.input + m.usage.output)} ток.</span>
                </span>
              </li>
            {/each}
          </ul>
        {/if}
        {#if data.removed_usage.length > 0}
          <p class="note">Ещё расходовали токены удалённые модели: {data.removed_usage.map(([id, u]) => `${id} (${compact(u.input + u.output)})`).join(", ")}.</p>
        {/if}
      </section>

      <section class="panel form-panel" aria-labelledby="form-title">
        {#if form === null}
          <h2 id="form-title">Модель</h2>
          <p class="muted">Выбери модель слева, чтобы изменить её, или добавь новую.</p>
        {:else}
          <h2 id="form-title">{selected === "" ? "Новая модель" : selected}</h2>
          {#if current}
            <p class="note">
              {#if current.usage.requests > 0}
                За всё время: {current.usage.requests.toLocaleString("ru-RU")} запросов, {compact(current.usage.input)} токенов на вход и {compact(current.usage.output)} на выход.
              {:else}
                Запросов к этой модели ещё не было.
              {/if}
              {#if current.live && current.live.errors > 0} Ошибок в этом сеансе: {current.live.errors}.{/if}
            </p>
          {/if}
          <form onsubmit={save}>
            <div class="field">
              <label for="f-id">Название модели</label>
              <input id="f-id" class="mono" bind:value={form.id} placeholder="gpt-5.6-terra" spellcheck="false" autocomplete="off" />
            </div>
            <div class="field">
              <label for="f-url">Адрес API</label>
              <input id="f-url" class="mono" bind:value={form.base_url} placeholder="https://api.openai.com/v1" spellcheck="false" autocomplete="off" />
            </div>
            <div class="field">
              <span class="flabel" id="f-type">Формат API</span>
              <div class="seg" role="group" aria-labelledby="f-type">
                <button type="button" aria-pressed={form.api_type === "openai"} onclick={() => form && (form.api_type = "openai")}>OpenAI-совместимый</button>
                <button type="button" aria-pressed={form.api_type === "anthropic"} onclick={() => form && (form.api_type = "anthropic")}>Anthropic</button>
              </div>
            </div>
            <div class="field">
              <label for="f-key">Ключ API</label>
              <input
                id="f-key"
                class="mono"
                type="password"
                bind:value={newKey}
                autocomplete="off"
                placeholder={current?.key_masked ? `${current.key_masked}, оставить как есть` : "без ключа (локальная модель)"}
              />
            </div>
            <div class="grid2">
              <div class="field">
                <label for="f-ctx" use:tip={"models.context"}>Окно контекста</label>
                <UnitField id="f-ctx" bind:value={form.context_window_size} unit="токенов" min={1024} step={1024} width="8ch" />
              </div>
              <div class="field">
                <label for="f-conc" use:tip={"models.concurrent"}>Одновременно</label>
                <UnitField id="f-conc" bind:value={form.max_concurrent_requests} unit="запросов" min={1} width="3ch" />
              </div>
              <div class="field">
                <label for="f-weight" use:tip={"models.weight"}>Вес</label>
                <UnitField id="f-weight" bind:value={form.weight} unit="" min={1} width="3ch" />
              </div>
              <div class="field">
                <span class="flabel" id="f-vision" use:tip={"models.vision"}>Видит картинки</span>
                <Switch bind:checked={form.supports_vision} labelledby="f-vision" on="Да" off="Нет" />
              </div>
            </div>
            <div class="field">
              <span class="flabel" id="f-reason" use:tip={"models.reasoning"}>Рассуждения</span>
              <div class="seg" role="group" aria-labelledby="f-reason">
                {#each MODES as mode (mode.id)}
                  <button type="button" aria-pressed={form.reasoning_mode === mode.id} onclick={() => form && (form.reasoning_mode = mode.id)}>{mode.name}</button>
                {/each}
              </div>
            </div>
            {#if thinks}
              <div class="grid2">
                <div class="field">
                  <label for="f-prov">Как передавать</label>
                  <select id="f-prov" bind:value={form.reasoning_provider}>
                    {#each PROVIDERS as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
                  </select>
                </div>
                {#if form.reasoning_provider === "anthropic_budget"}
                  <div class="field">
                    <label for="f-budget">Бюджет на размышления</label>
                    <UnitField id="f-budget" bind:value={form.reasoning_budget_tokens} unit="токенов" min={1024} step={256} width="6ch" />
                  </div>
                {/if}
                <div class="field">
                  <span class="flabel" id="f-hide">Показывать ход мыслей</span>
                  <Switch checked={!form.reasoning_hide_internal} labelledby="f-hide" on="Да" off="Нет" onchange={(v) => form && (form.reasoning_hide_internal = !v)} />
                </div>
                <div class="field">
                  <span class="flabel" id="f-sampling">Температура при рассуждениях</span>
                  <Switch checked={!form.disable_sampling_for_reasoning} labelledby="f-sampling" on="Передавать" off="Не передавать" onchange={(v) => form && (form.disable_sampling_for_reasoning = !v)} />
                </div>
              </div>
            {/if}

            {#if formError}<p class="problem" role="alert">{formError}</p>{/if}
            <div class="actions">
              <button type="submit" class="btn primary" disabled={saving}>{selected === "" ? "Добавить" : "Сохранить"}</button>
              <button type="button" class="btn" onclick={() => { form = null; selected = null; }}>Отмена</button>
              {#if selected}
                {#if confirmDelete}
                  <span class="confirm">Удалить «{selected}»?
                    <button type="button" class="btn danger" onclick={remove}>Да, удалить</button>
                    <button type="button" class="btn" onclick={() => (confirmDelete = false)}>Нет</button>
                  </span>
                {:else}
                  <button type="button" class="btn ghost-danger" onclick={() => (confirmDelete = true)}>Удалить модель</button>
                {/if}
              {/if}
            </div>
            {#if data.running}<p class="note">Бот работает: изменения применятся к следующему запросу.</p>{/if}
          </form>
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .models { display: grid; gap: 16px; }
  .head { display: flex; flex-wrap: wrap; align-items: end; justify-content: space-between; gap: 12px 24px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; }
  .strategy { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  .label, .flabel, label { font-size: 13px; color: var(--muted); }
  .problem { color: var(--error); }
  .note { font-size: 13px; color: var(--muted); }

  .split { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; align-items: stretch; }
  @media (max-width: 900px) { .split { grid-template-columns: 1fr; } }

  .list-panel, .form-panel { display: grid; gap: 12px; align-content: start; }
  .list-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; }
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; max-height: calc(100vh - 260px); overflow: auto; }
  .item { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 8px 12px; padding: 8px 12px; border-radius: var(--r-panel); transition: background-color .15s var(--ease); }
  .item:hover { background: var(--raised); }
  .item.selected { background: var(--raised); box-shadow: inset 0 0 0 1px var(--border); }
  .pick { display: grid; gap: 2px; text-align: left; border: 0; background: none; padding: 4px 0; min-width: 0; }
  .name { font-size: 14px; color: var(--text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .meta { font-size: 12px; color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .nums { display: grid; justify-items: end; gap: 2px; font-size: 12px; font-variant-numeric: tabular-nums; }
  .now { color: var(--muted); }
  .now.busy { color: var(--accent); }

  form { display: grid; gap: 12px; }
  .field { display: grid; gap: 4px; min-width: 0; }
  .grid2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px 16px; }
  @media (max-width: 520px) { .grid2 { grid-template-columns: 1fr; } }
  input:not([type="number"]), select {
    width: 100%; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 14px; outline: none; transition: border-color .15s var(--ease);
  }
  input.mono { font-family: var(--font-mono); font-size: 13px; }
  input:not([type="number"]):focus, select:focus { border-color: var(--accent); }
  .seg { justify-self: start; }

  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding-top: 4px; }
  .confirm { display: inline-flex; flex-wrap: wrap; align-items: center; gap: 8px; font-size: 14px; }
  .btn.danger { background: var(--error); border-color: var(--error); color: var(--on-error); }
  .btn.ghost-danger { background: none; border-color: transparent; color: var(--error); }
  .btn.ghost-danger:hover { border-color: var(--error); }
</style>
