<script lang="ts">
  // Чаты: слева люди или группы, справа переписка выбранного чата и действия с ним.
  import { onMount, tick } from "svelte";
  import { api, inApp, type ChatMessage, type ChatsView, type GroupRuleKey } from "./api";
  import { motionOn } from "./appearance.svelte";
  import { fadeOverflow } from "./clip";
  import { fadeScroll } from "./fade";
  import { ago } from "./format";
  import Switch from "./Switch.svelte";
  import { tip } from "./tooltip";
  import UnitField from "./UnitField.svelte";

  type Tab = "people" | "groups";
  const RULES: { key: GroupRuleKey; name: string; on: string; off: string }[] = [
    { key: "respond_only_on_mention", name: "Только по @", on: "Да", off: "Нет" },
    { key: "reject_empty_mentions", name: "Просить текст", on: "Да", off: "Нет" },
    { key: "group_parallel_mode", name: "Несколько сразу", on: "Да", off: "Нет" },
  ];

  let data = $state<ChatsView | null>(null);
  let loadError = $state<string | null>(null);
  let tab = $state<Tab>("people");
  let query = $state("");
  let selected = $state<number | null>(null);
  let messages = $state<ChatMessage[] | null>(null);
  let messagesError = $state<string | null>(null);
  let actionError = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let confirm = $state<null | "ban" | "conversation" | "wipe" | "person">(null);
  let priority = $state(0);
  let history = $state<HTMLOListElement | undefined>();
  let disposed = false;
  let listRequest = 0;
  let messageRequest = 0;
  let lastListRefresh = 0;

  const msg = (e: unknown) => String(e instanceof Error ? e.message : e);

  async function reload(): Promise<void> {
    const request = ++listRequest;
    lastListRefresh = performance.now();
    try {
      const next = await api.chats();
      if (disposed || request !== listRequest) return;
      data = next;
      loadError = null;
    } catch (e) {
      if (!disposed && request === listRequest) loadError = msg(e);
    }
  }

  onMount(() => {
    if (!inApp) return;
    let timer: number;
    async function follow(): Promise<void> {
      if (!document.hidden) {
        const id = selected;
        await Promise.all([
          performance.now() - lastListRefresh >= 3_000 ? reload() : undefined,
          id !== null ? refreshMessages(id) : undefined,
        ]);
      }
      if (!disposed) timer = window.setTimeout(follow, 1_000);
    }
    void reload();
    timer = window.setTimeout(follow, 1_000);
    return () => {
      disposed = true;
      window.clearTimeout(timer);
    };
  });

  const needle = $derived(query.trim().toLowerCase());
  const people = $derived(
    (data?.people ?? []).filter(
      (p) => !needle || [p.name, p.username ?? "", String(p.telegram_id)].some((x) => x.toLowerCase().includes(needle)),
    ),
  );
  const groups = $derived(
    (data?.groups ?? []).filter((g) => !needle || [g.title, String(g.chat_id)].some((x) => x.toLowerCase().includes(needle))),
  );
  const person = $derived(tab === "people" ? (data?.people.find((p) => p.telegram_id === selected) ?? null) : null);
  const group = $derived(tab === "groups" ? (data?.groups.find((g) => g.chat_id === selected) ?? null) : null);

  async function refreshMessages(id: number): Promise<void> {
    const request = ++messageRequest;
    try {
      const next = await api.chatMessages(id);
      if (disposed || request !== messageRequest || selected !== id) return;
      const list = history;
      const followsLatest = list && list.scrollHeight - list.clientHeight - list.scrollTop <= 48;
      const latestChanged = messages?.at(-1)?.id !== next.at(-1)?.id;
      messages = next;
      messagesError = null;
      if (followsLatest && latestChanged) {
        await tick();
        if (selected === id && history === list) list.scrollTo({ top: list.scrollHeight, behavior: "instant" });
      }
    } catch (e) {
      if (!disposed && request === messageRequest && selected === id) messagesError = msg(e);
    }
  }

  function open(id: number): void {
    selected = id;
    confirm = null;
    actionError = null;
    notice = null;
    messages = null;
    messagesError = null;
    const p = data?.people.find((x) => x.telegram_id === id);
    if (tab === "people" && p) priority = p.priority;
    void refreshMessages(id);
  }

  function switchTab(t: Tab): void {
    tab = t;
    selected = null;
    messages = null;
    confirm = null;
  }

  async function act(fn: () => Promise<unknown>, done?: string): Promise<void> {
    actionError = null;
    notice = null;
    try {
      const r = await fn();
      if (typeof r === "number") notice = `Удалено сообщений: ${r}.`;
      else if (done) notice = done;
      confirm = null;
      await reload();
      if (selected !== null) await refreshMessages(selected);
    } catch (e) {
      actionError = msg(e);
    }
  }

  // Приоритет сохраняется, когда поле теряет фокус или нажат Enter.
  function savePriority(): void {
    if (!person || priority === person.priority) return;
    const id = person.telegram_id;
    void act(() => api.setPriority(id, Math.round(priority)));
  }

  // Новые сообщения внизу: при открытии чата прокручиваем к ним.
  function toBottom(node: HTMLElement) {
    requestAnimationFrame(() => node.scrollTo({ top: node.scrollHeight }));
  }

  const kind = (m: ChatMessage) => (m.role === "assistant" ? "out" : "in");
</script>

<div class="chats screen fit">
  <header class="head">
    <h1>Чаты</h1>
    <div class="seg" role="group" aria-label="Что показать">
      <button type="button" aria-pressed={tab === "people"} onclick={() => switchTab("people")}>Люди{data ? ` · ${data.people.length}` : ""}</button>
      <button type="button" aria-pressed={tab === "groups"} onclick={() => switchTab("groups")}>Группы{data ? ` · ${data.groups.length}` : ""}</button>
    </div>
  </header>

  {#if !inApp}
    <p class="muted">Чаты доступны в окне SnapMatch.</p>
  {:else if loadError && !data}
    <p class="problem">Не удалось прочитать чаты: {loadError}</p>
  {:else if !data}
    <p class="muted">Загружаю чаты…</p>
  {:else}
    {#if loadError}<p class="problem" role="status">Не удалось обновить список чатов: {loadError}</p>{/if}
    {#if tab === "groups"}
      <section class="panel rules" aria-labelledby="rules-title">
        <h2 id="rules-title" use:tip={"chats.rules"}>Правила для всех групп</h2>
        <div class="cells">
          {#each RULES as r (r.key)}
            <div class="cell">
              <span class="label" id={`rule-${r.key}`}>{r.name}</span>
              <Switch
                checked={data.rules[r.key]}
                labelledby={`rule-${r.key}`}
                on={r.on}
                off={r.off}
                onchange={(v) => act(() => api.setGroupRule(r.key, v))}
              />
            </div>
          {/each}
        </div>
      </section>
    {/if}

    <div class="split fill">
      <section class="panel list-panel" aria-label={tab === "people" ? "Люди" : "Группы"}>
        <label class="sr-only" for="chat-search">Поиск</label>
        <input id="chat-search" class="search" placeholder={tab === "people" ? "Имя, @username или ID" : "Название или ID"} bind:value={query} autocomplete="off" />
        {#if (tab === "people" ? people : groups).length === 0}
          <p class="muted">
            {#if needle}Ничего не нашлось.{:else if tab === "people"}Бот пока ни с кем не общался.{:else}Бота пока не добавили ни в одну группу.{/if}
          </p>
        {:else}
          <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <ul class="list scroll" use:fadeScroll tabindex="0">
            {#if tab === "people"}
              {#each people as p (p.telegram_id)}
                <li>
                  <button type="button" class="pick" aria-current={selected === p.telegram_id ? "true" : undefined} onclick={() => open(p.telegram_id)}>
                    <span class="name" use:fadeOverflow>{p.name}</span>
                    <span class="meta" use:fadeOverflow>
                      {#if p.is_admin}администратор{:else if p.is_banned}заблокирован{:else}{p.messages} сообщ.{/if}
                    </span>
                    <span class="when">{ago(p.last_activity, false)}</span>
                  </button>
                </li>
              {/each}
            {:else}
              {#each groups as g (g.chat_id)}
                <li>
                  <button type="button" class="pick" aria-current={selected === g.chat_id ? "true" : undefined} onclick={() => open(g.chat_id)}>
                    <span class="name" use:fadeOverflow>{g.title}</span>
                    <span class="meta" use:fadeOverflow>{g.is_banned ? "заблокирована" : `${g.messages} сообщ.`}</span>
                    <span class="when">{ago(g.last_activity, false)}</span>
                  </button>
                </li>
              {/each}
            {/if}
          </ul>
        {/if}
      </section>

      <section class="panel chat-panel" aria-labelledby="chat-title">
        {#if !person && !group}
          <h2 id="chat-title">Переписка</h2>
          <p class="muted">Выбери {tab === "people" ? "человека" : "группу"} слева, чтобы увидеть переписку с ботом.</p>
        {:else}
          <div class="chat-head">
            <div class="who">
              <h2 id="chat-title" use:fadeOverflow>{person?.name ?? group?.title}</h2>
              <span class="mono muted">
                {#if person}{person.username ? `@${person.username}, ` : ""}{person.telegram_id}{:else if group}{group.chat_id}{/if}
              </span>
            </div>
            <div class="controls">
              {#if person}
                <div class="cell" use:tip={"chats.priority"}>
                  <label class="label" for="prio">Приоритет</label>
                  <span
                    role="presentation"
                    onfocusout={savePriority}
                    onkeydown={(e) => e.key === "Enter" && savePriority()}
                  ><UnitField id="prio" bind:value={priority} unit="" min={0} max={99} width="3ch" /></span>
                </div>
              {/if}
              {#if (person && !person.is_admin) || group}
                {#if (person?.is_banned ?? group?.is_banned)}
                  <button type="button" class="btn small" onclick={() => act(() => (person ? api.setUserBanned(person.telegram_id, false) : api.setGroupBanned(group!.chat_id, false)), "Разблокирован.")}>Разблокировать</button>
                {:else}
                  <button type="button" class="btn small ghost-danger" onclick={() => (confirm = "ban")}>Заблокировать</button>
                {/if}
              {/if}
              <button type="button" class="btn small" onclick={() => (confirm = person ? "person" : "conversation")} use:tip={"chats.clear"}>Очистить историю</button>
            </div>
          </div>

          {#if confirm}
            <div class="confirm" role="alertdialog" aria-label="Подтверждение">
              {#if confirm === "ban"}
                <p>{person ? "Бот перестанет отвечать этому человеку." : "Бот перестанет отвечать в этой группе и сохранять её сообщения."}</p>
                <button type="button" class="btn small danger" onclick={() => act(() => (person ? api.setUserBanned(person.telegram_id, true) : api.setGroupBanned(group!.chat_id, true)), "Заблокирован.")}>Заблокировать</button>
              {:else if confirm === "person"}
                <p>Бот забудет переписку с этим человеком в личке. Отменить нельзя.</p>
                <button type="button" class="btn small danger" onclick={() => act(() => api.clearChat(person!.telegram_id, "person"))}>Очистить</button>
              {:else}
                <p>Что забыть? Сообщения в Telegram останутся.</p>
                <button type="button" class="btn small" onclick={() => act(() => api.clearChat(group!.chat_id, "conversation"))}>Только разговор с ботом</button>
                <button type="button" class="btn small danger" onclick={() => act(() => api.clearChat(group!.chat_id, "wipe"))}>Всю историю группы</button>
              {/if}
              <button type="button" class="btn small" onclick={() => (confirm = null)}>Отмена</button>
            </div>
          {/if}
          {#if actionError}<p class="problem" role="alert">{actionError}</p>{/if}
          {#if notice}<p class="ok" role="status">{notice}</p>{/if}

          {#if messagesError}
            <p class="problem">Не удалось прочитать переписку: {messagesError}</p>
          {/if}
          {#if messages === null && !messagesError}
            <p class="muted">Загружаю переписку…</p>
          {:else if messages?.length === 0}
            <p class="muted">Сообщений нет: история пустая или очищена.</p>
          {:else if messages}
            <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <ol class="messages scroll" bind:this={history} use:fadeScroll use:toBottom tabindex="0" aria-label="Переписка" class:smooth={motionOn()}>
              {#each messages as m (m.id)}
                <li class={kind(m)} class:summary={m.is_summary}>
                  <span class="by">
                    {#if m.is_summary}Сводка истории{:else if m.role === "assistant"}Бот{:else}{m.author ?? "Пользователь"}{/if}
                    {#if m.secretary}, секретарь{/if}
                    <span class="when">{ago(m.at)}</span>
                  </span>
                  <div class="bubble">{m.content}</div>
                </li>
              {/each}
            </ol>
          {/if}
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .chats { gap: 16px; }
  .head { display: flex; flex-wrap: wrap; align-items: end; justify-content: space-between; gap: 12px 24px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; min-width: 0; }
  .label { font-size: 13px; color: var(--muted); }
  .problem { color: var(--error); }
  .ok { color: var(--ok); font-size: 14px; }

  .rules { display: grid; gap: 12px; }

  .list-panel, .chat-panel { display: grid; gap: 12px; align-content: start; min-height: 0; }

  .search {
    width: 100%; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 14px; outline: none; transition: border-color .15s var(--ease);
  }
  .search:focus { border-color: var(--accent); }
  .list { list-style: none; margin: 0; padding: 0; display: grid; align-content: start; gap: 2px; }
  .pick {
    width: 100%; display: grid; grid-template-columns: minmax(0, 1fr) auto; grid-template-areas: "name when" "meta when";
    gap: 0 12px; text-align: left; border: 0; background: none; padding: 8px 12px; border-radius: var(--r-panel);
    transition: background-color .15s var(--ease);
  }
  .pick:hover, .pick[aria-current="true"] { background: var(--raised); }
  .pick[aria-current="true"] { box-shadow: inset 0 0 0 1px var(--border); }
  .name { grid-area: name; font-size: 14px; }
  .meta { grid-area: meta; font-size: 12px; color: var(--muted); }
  .when { grid-area: when; font-size: 12px; color: var(--muted); align-self: center; white-space: nowrap; }

  .chat-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px; }
  .who { display: grid; gap: 2px; min-width: 0; }
  .controls { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; }
  .btn.danger { background: var(--error); border-color: var(--error); color: var(--on-error); }
  .btn.ghost-danger { background: none; border-color: transparent; color: var(--error); }
  .btn.ghost-danger:hover { border-color: var(--error); }
  .confirm { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 12px; border-radius: var(--r-panel); background: var(--raised); }
  .confirm p { flex-basis: 100%; font-size: 14px; }

  .messages { list-style: none; margin: 0; padding: 0; display: grid; align-content: start; gap: 12px; }
  .messages.smooth { scroll-behavior: smooth; }
  .messages li { display: grid; gap: 4px; }
  .messages li.out { justify-items: end; }
  .by { font-size: 12px; color: var(--muted); }
  .by .when { margin-left: 8px; }
  .bubble { padding: 10px 14px; font-size: 14px; line-height: 1.45; overflow-wrap: anywhere; white-space: pre-wrap; max-width: 88%; }
  .in .bubble { background: var(--raised); border-radius: var(--r-tail) var(--r-bubble) var(--r-bubble) var(--r-bubble); }
  .out .bubble {
    background: var(--accent-soft); border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
    border-radius: var(--r-bubble) var(--r-bubble) var(--r-tail) var(--r-bubble);
  }
  .summary .bubble { background: none; border: 1px dashed var(--border); color: var(--muted); font-size: 13px; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
