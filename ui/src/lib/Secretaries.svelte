<script lang="ts">
  // Секретари: слева владельцы, справа карточка выбранного (правила, промпт, черновики, события).
  import { onMount } from "svelte";
  import { api, inApp, type SecretaryOwnerView, type SecretaryProfile } from "./api";
  import { fadeOverflow } from "./clip";
  import { fadeScroll } from "./fade";
  import { ago } from "./format";
  import Select from "./Select.svelte";
  import Switch from "./Switch.svelte";
  import { tip } from "./tooltip";
  import UnitField from "./UnitField.svelte";

  const MODES = [
    { id: "off", name: "Выкл" },
    { id: "draft", name: "Черновики" },
    { id: "confirm", name: "С подтверждением" },
    { id: "auto", name: "Автоответ" },
  ];
  const OWNER = [
    { value: "takeover", label: "Перехват разговора" },
    { value: "add_to_context", label: "В контекст" },
    { value: "ignore", label: "Ничего не делать" },
    { value: "close_session", label: "Закрыть разговор" },
  ];
  type Flag = "save_history" | "ignore_bot_messages" | "turn_based_replies" | "close_after_reply" | "media_stt_enabled" | "media_images_enabled";
  const TOGGLES: { key: Flag; name: string; text: string }[] = [
    { key: "save_history", name: "История", text: "Помнить переписку разговора и отвечать с учётом сказанного." },
    { key: "ignore_bot_messages", name: "Игнорировать ботов", text: "Не отвечать, если собеседник сам Telegram-бот." },
    { key: "turn_based_replies", name: "По очереди", text: "Отвечать только на сообщения собеседника, свои и сообщения других ботов владельца пропускать." },
    { key: "close_after_reply", name: "Закрывать после ответа", text: "В режиме автоответа после ответа разговор закрывается, следующий начнётся с чистой историей." },
    { key: "media_stt_enabled", name: "Голосовые", text: "Распознавать голосовые и кружочки собеседника (как распознавать, задаётся в разделе «Голос»)." },
    { key: "media_images_enabled", name: "Картинки", text: "Передавать фото собеседника модели, которая видит картинки." },
  ];
  const TTL = [
    { value: "900", label: "15 мин" },
    { value: "3600", label: "1 ч" },
    { value: "86400", label: "1 д" },
    { value: "0", label: "Без срока" },
  ];

  let owners = $state<SecretaryProfile[] | null>(null);
  let running = $state(false);
  let loadError = $state<string | null>(null);
  let listError = $state<string | null>(null);
  let newId = $state("");
  let selected = $state<number | null>(null);
  let view = $state<SecretaryOwnerView | null>(null);
  let form = $state<SecretaryProfile | null>(null);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let confirm = $state<null | "clear" | "delete">(null);
  let ttl = $state("3600");

  const msg = (e: unknown) => String(e instanceof Error ? e.message : e);

  async function loadList(): Promise<void> {
    try {
      const r = await api.secretaries();
      owners = r.owners;
      running = r.running;
    } catch (e) {
      loadError = msg(e);
    }
  }

  onMount(() => {
    if (inApp) void loadList();
  });

  function take(v: SecretaryOwnerView): void {
    view = v;
    form = { ...v.profile };
    ttl = String(v.profile.default_session_ttl_seconds);
  }

  async function open(owner: number): Promise<void> {
    selected = owner;
    error = null;
    notice = null;
    confirm = null;
    try {
      take(await api.secretary(owner));
    } catch (e) {
      error = msg(e);
    }
  }

  async function add(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    listError = null;
    const id = Number(newId.trim());
    if (!Number.isSafeInteger(id) || id <= 0) {
      listError = "Нужен числовой Telegram ID владельца.";
      return;
    }
    try {
      owners = (await api.addSecretary(id)).owners;
      newId = "";
      await open(id);
    } catch (err) {
      listError = msg(err);
    }
  }

  async function act(p: Promise<SecretaryOwnerView>, ok?: string): Promise<void> {
    error = null;
    notice = null;
    try {
      take(await p);
      if (ok) notice = ok;
      await loadList();
    } catch (e) {
      error = msg(e);
    }
  }

  const dirty = $derived(form !== null && view !== null && JSON.stringify(form) !== JSON.stringify(view.profile));
  const ttlOptions = $derived(TTL.some((x) => x.value === ttl) ? TTL : [...TTL, { value: ttl, label: `${ttl} с` }]);
  const name = (p: SecretaryProfile) => p.owner_display_name || String(p.owner_telegram_id);
</script>

<div class="sec">
  <h1>Секретари</h1>

  {#if !inApp}
    <p class="muted">Секретари доступны в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось прочитать секретарей: {loadError}</p>
  {:else if !owners}
    <p class="muted">Загружаю…</p>
  {:else}
    <div class="split">
      <section class="panel" aria-labelledby="own-title">
        <h2 id="own-title">Владельцы</h2>
        <p class="note">Бот отвечает в личных чатах владельца, когда тот подключит его в Telegram: Настройки → Telegram для бизнеса → Чат-боты.</p>
        <form class="inline" onsubmit={add}>
          <label class="sr-only" for="own-new">Telegram ID нового владельца</label>
          <input id="own-new" class="mono" inputmode="numeric" placeholder="Telegram ID владельца" bind:value={newId} autocomplete="off" />
          <button type="submit" class="btn small primary" disabled={!newId.trim()}>Добавить</button>
        </form>
        {#if listError}<p class="problem" role="alert">{listError}</p>{/if}
        {#if owners.length === 0}
          <p class="muted">Владельцев пока нет.</p>
        {:else}
          <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <ul class="list" use:fadeScroll tabindex="0">
            {#each owners as o (o.owner_telegram_id)}
              <li>
                <button type="button" class="pick" aria-current={selected === o.owner_telegram_id ? "true" : undefined} onclick={() => open(o.owner_telegram_id)}>
                  <span class="dot {!o.enabled ? 'off' : o.business_connection_id ? 'ok' : 'warn'}" aria-hidden="true"></span>
                  <span class="name" use:fadeOverflow>{name(o)}</span>
                  <span class="meta" use:fadeOverflow>
                    {!o.enabled ? "выключен" : o.business_connection_id ? MODES.find((m) => m.id === o.response_mode)?.name.toLowerCase() : "Business не подключён"}
                  </span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      <section class="panel" aria-labelledby="card-title">
        {#if !form || !view}
          <h2 id="card-title">Секретарь</h2>
          {#if error}<p class="problem">{error}</p>{:else}<p class="muted">Выбери владельца слева или добавь нового по Telegram ID.</p>{/if}
        {:else}
          <div class="card-head">
            <div class="who">
              <h2 id="card-title" use:fadeOverflow>{name(form)}</h2>
              <span class="mono muted small">{form.owner_telegram_id}{form.business_connection_id ? ", Business подключён" : ", Business не подключён"}</span>
            </div>
            <Switch bind:checked={form.enabled} labelledby="card-title" on="Работает" off="Выключен" />
          </div>

          <div class="row" use:tip={"sec.mode"}>
            <span class="label" id="sec-mode">Режим ответа</span>
            <div class="seg" role="group" aria-labelledby="sec-mode">
              {#each MODES as m (m.id)}
                <button type="button" aria-pressed={form.response_mode === m.id} onclick={() => form && (form.response_mode = m.id)}>{m.name}</button>
              {/each}
            </div>
          </div>
          <div class="row">
            <span class="label" id="sec-owner" use:tip={"sec.owner"}>Когда владелец пишет сам</span>
            <div class="grow"><Select id="sec-owner-sel" labelledby="sec-owner" options={OWNER} bind:value={form.owner_message_behavior} /></div>
          </div>
          <div class="row cells">
            {#each TOGGLES as t (t.key)}
              <div class="cell" use:tip={{ title: t.name, text: t.text }}>
                <span class="label" id={`sec-${t.key}`}>{t.name}</span>
                <Switch checked={form[t.key]} labelledby={`sec-${t.key}`} on="Да" off="Нет" onchange={(v) => form && (form[t.key] = v)} />
              </div>
            {/each}
          </div>
          <div class="row cells">
            <div class="cell">
              <label class="label" for="sec-delay">Задержка</label>
              <UnitField id="sec-delay" bind:value={form.default_delay_seconds} unit="с" min={0} max={600} step={0.5} decimal width="4ch" />
            </div>
            <div class="cell" use:tip={"sec.burst"}>
              <label class="label" for="sec-burst">Окно объединения</label>
              <UnitField id="sec-burst" bind:value={form.burst_window_seconds} unit="с" min={0} max={600} step={0.5} decimal width="4ch" />
            </div>
            <div class="cell">
              <label class="label" for="sec-batch">До</label>
              <UnitField id="sec-batch" bind:value={form.max_batch_messages} unit="сообщ. в пачке" min={1} max={100} width="3ch" />
            </div>
            <div class="cell">
              <span class="label" id="sec-ttl">Разговор живёт</span>
              <div class="ttl"><Select id="sec-ttl-sel" labelledby="sec-ttl" options={ttlOptions} bind:value={ttl} onchange={(v) => form && (form.default_session_ttl_seconds = Number(v))} /></div>
            </div>
          </div>
          <div class="row grid2" use:tip={"sec.chats"}>
            <div class="field">
              <label class="label" for="sec-allow">Только в чатах</label>
              <input id="sec-allow" class="mono" bind:value={form.allowed_chats} placeholder="все чаты" autocomplete="off" />
            </div>
            <div class="field">
              <label class="label" for="sec-block">Кроме чатов</label>
              <input id="sec-block" class="mono" bind:value={form.blocked_chats} placeholder="нет исключений" autocomplete="off" />
            </div>
          </div>
          <div class="row field">
            <label class="label" for="sec-prompt">Промпт секретаря</label>
            <textarea id="sec-prompt" class="mono" rows="5" bind:value={form.system_prompt} placeholder="Пусто: общий промпт бота. Плейсхолдеры: {'{{owner_name}}'}, {'{{counterparty_name}}'}"></textarea>
          </div>
          {#if error}<p class="problem" role="alert">{error}</p>{/if}
          {#if notice}<p class="ok" role="status">{notice}</p>{/if}
          <div class="actions">
            <button type="button" class="btn primary" disabled={!dirty} onclick={() => form && act(api.saveSecretary(form), "Сохранено.")}>Сохранить</button>
            <button type="button" class="btn" disabled={!dirty} onclick={() => view && (form = { ...view.profile })}>Отменить правки</button>
          </div>

          {#if view.pending.length > 0}
            <div class="block">
              <h3>Ждут подтверждения · {view.pending.length}</h3>
              {#each view.pending as d (d.id)}
                <div class="draft">
                  <p class="bubble">{d.text}</p>
                  <span class="meta">чат <span class="mono">{d.chat_id}</span></span>
                  <div class="actions">
                    <button type="button" class="btn small primary" disabled={!running} onclick={() => act(api.resolvePending(form!.owner_telegram_id, d.id, true), "Ответ отправлен.")}>Отправить</button>
                    <button type="button" class="btn small" onclick={() => act(api.resolvePending(form!.owner_telegram_id, d.id, false), "Черновик отменён.")}>Отменить</button>
                    {#if !running}<span class="meta">Отправить можно, когда бот работает.</span>{/if}
                  </div>
                </div>
              {/each}
            </div>
          {/if}

          <div class="block">
            <div class="block-head">
              <h3>Разговоры сейчас · {view.sessions.length}</h3>
              {#if view.sessions.length > 0}
                <button type="button" class="btn small" onclick={() => act(api.closeSecretarySessions(form!.owner_telegram_id), "Разговоры закрыты.")}>Закрыть все</button>
              {/if}
            </div>
          </div>

          <div class="block">
            <h3>События</h3>
            {#if view.events.length === 0}
              <p class="muted small">Событий пока нет.</p>
            {:else}
              <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
              <ul class="events" use:fadeScroll tabindex="0">
                {#each view.events as ev, i (i)}
                  <li>
                    <span class="mono">{ev.status}</span>
                    <span class="meta" use:fadeOverflow>{ev.details}</span>
                    <span class="meta when">{ago(ev.created_at)}</span>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>

          <div class="block danger-zone">
            {#if confirm === "clear"}
              <span class="small">Бот забудет все разговоры этого владельца. Отменить нельзя.</span>
              <button type="button" class="btn small danger" onclick={() => { confirm = null; void act(api.clearSecretaryHistory(form!.owner_telegram_id), "История очищена."); }}>Очистить</button>
              <button type="button" class="btn small" onclick={() => (confirm = null)}>Отмена</button>
            {:else if confirm === "delete"}
              <span class="small">Удалить профиль? Бот перестанет отвечать за этого владельца. История останется.</span>
              <button type="button" class="btn small danger" onclick={async () => { confirm = null; try { owners = (await api.deleteSecretary(form!.owner_telegram_id)).owners; form = null; view = null; selected = null; } catch (e) { error = msg(e); } }}>Удалить</button>
              <button type="button" class="btn small" onclick={() => (confirm = null)}>Отмена</button>
            {:else}
              <button type="button" class="btn small ghost-danger" onclick={() => (confirm = "clear")}>Очистить историю</button>
              <button type="button" class="btn small ghost-danger" onclick={() => (confirm = "delete")}>Удалить профиль</button>
            {/if}
          </div>
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .sec { display: grid; gap: 16px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; min-width: 0; }
  h3 { font-size: 14px; font-weight: 600; }
  .label { font-size: 13px; color: var(--muted); }
  .note { font-size: 13px; color: var(--muted); }
  .small { font-size: 13px; }
  .problem { color: var(--error); }
  .ok { color: var(--ok); }

  .split { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1.4fr); gap: 16px; align-items: stretch; }
  @media (max-width: 900px) { .split { grid-template-columns: 1fr; } }
  section { display: grid; gap: 12px; align-content: start; min-width: 0; }

  .inline { display: flex; gap: 8px; }
  input, textarea {
    width: 100%; min-width: 0; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 14px; outline: none; transition: border-color .15s var(--ease);
  }
  textarea { resize: vertical; line-height: 1.5; }
  .mono { font-family: var(--font-mono); font-size: 13px; }
  input:focus, textarea:focus { border-color: var(--accent); }

  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; max-height: calc(100vh - 340px); overflow: auto; }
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
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--muted); }
  .dot.ok { background: var(--ok); }
  .dot.warn { background: var(--warn); }

  .card-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .who { display: grid; gap: 2px; min-width: 0; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; padding: 12px 0; border-top: 1px solid var(--border); }
  .cells { gap: 12px 28px; }
  .cell { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  .grow { flex: 1; min-width: 200px; max-width: 320px; }
  .ttl { width: 150px; }
  .grid2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px 16px; }
  .field { display: grid; gap: 4px; min-width: 0; }
  .row.field { display: grid; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }

  .block { display: grid; gap: 8px; padding-top: 12px; border-top: 1px solid var(--border); }
  .block-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .draft { display: grid; gap: 6px; }
  .bubble {
    padding: 10px 14px; font-size: 14px; white-space: pre-wrap; overflow-wrap: anywhere; justify-self: end; max-width: 92%;
    background: var(--accent-soft); border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
    border-radius: var(--r-bubble) var(--r-bubble) var(--r-tail) var(--r-bubble);
  }
  .events { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; max-height: 240px; overflow: auto; }
  .events li { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; gap: 10px; align-items: center; font-size: 13px; }
  .when { white-space: nowrap; }
  .danger-zone { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; white-space: nowrap; }
  .btn.danger { background: var(--error); border-color: var(--error); color: var(--on-error); }
  .btn.ghost-danger { background: none; border-color: transparent; color: var(--error); }
  .btn.ghost-danger:hover { border-color: var(--error); }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
