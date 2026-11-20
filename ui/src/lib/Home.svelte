<script lang="ts">
  // Главная: работает ли бот и что он сейчас отвечает.
  import { flip } from "svelte/animate";
  import { fly } from "svelte/transition";
  import { api, inApp, type Exchange, type Status } from "./api";
  import { motionOn } from "./appearance.svelte";
  import Count from "./Count.svelte";
  import { fadeScroll } from "./fade";
  import { tip } from "./tooltip";

  let { status, statusError, onOpen }: { status: Status | null; statusError: string | null; onOpen: (section: "models" | "settings") => void } = $props();

  const LABEL = { running: "Бот работает", starting: "Запускается", stopping: "Останавливается", stopped: "Бот остановлен" };

  let feed = $state<Exchange[] | null>(null);
  let feedError = $state<string | null>(null);
  let actionError = $state<string | null>(null);
  let expanded = $state<Record<number, boolean>>({});

  const botState = $derived(status?.state ?? "stopped");
  const busy = $derived(botState === "starting" || botState === "stopping");
  // Отдельное значение: обновляется только когда число запросов действительно изменилось.
  const requests = $derived(status?.requests ?? 0);

  function uptime(secs: number): string {
    const h = Math.floor(secs / 3600), m = Math.floor((secs % 3600) / 60);
    if (h > 0) return `${h} ч ${m} мин`;
    if (m > 0) return `${m} мин`;
    return "меньше минуты";
  }

  function compact(n: number): string {
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1).replace(".", ",")} млн`;
    if (n >= 10_000) return `${Math.round(n / 1000)} тыс.`;
    return n.toLocaleString("ru-RU");
  }

  function ago(at: string | null): string {
    if (!at) return "";
    const t = Date.parse(at.replace(" ", "T") + "Z");
    if (Number.isNaN(t)) return "";
    const s = Math.max(0, Math.round((Date.now() - t) / 1000));
    if (s < 60) return "только что";
    if (s < 3600) return `${Math.floor(s / 60)} мин назад`;
    if (s < 86400) return `${Math.floor(s / 3600)} ч назад`;
    return new Date(t).toLocaleDateString("ru-RU", { day: "numeric", month: "long" });
  }

  function where(e: Exchange): string {
    const who = e.author ?? "Кто-то";
    if (e.secretary) return `${who}, секретарь`;
    if (e.chat_type === "group" || e.chat_type === "supergroup") return `${who} в «${e.chat_title ?? "группе"}»`;
    return `${who}, личка`;
  }

  async function loadFeed(): Promise<void> {
    try {
      feed = await api.recentAnswers(20);
      feedError = null;
    } catch (e) {
      feedError = String(e instanceof Error ? e.message : e);
    }
  }

  // Лента обновляется, когда меняется число запросов или состояние бота.
  $effect(() => {
    void requests;
    void botState;
    void loadFeed();
  });

  async function toggle(): Promise<void> {
    actionError = null;
    try {
      if (botState === "running") await api.stopBot();
      else if (botState === "stopped") await api.startBot();
    } catch (e) {
      actionError = String(e instanceof Error ? e.message : e);
    }
  }

  const d = (ms: number) => (motionOn() ? ms : 0);
</script>

<div class="home">
  <section class="panel status" aria-labelledby="state-title">
    <div class="state" data-state={botState}>
      <span class="dot" aria-hidden="true"></span>
      <h1 id="state-title" aria-live="polite">{LABEL[botState]}</h1>
    </div>

    {#if statusError}
      <p class="problem">{statusError}</p>
    {:else if botState === "running" && status}
      <p class="muted">
        {#if status.bot_username}<span class="mono">@{status.bot_username}</span>, работает{:else}Работает{/if}
        {uptime(status.uptime_secs)}
      </p>
    {:else if botState === "stopped" && status?.error}
      <p class="problem">{status.error}</p>
    {:else if botState === "stopped" && status && !status.token_set}
      <p class="muted">Токен бота не задан. Без него бот не подключится к Telegram.</p>
    {/if}

    <div class="actions">
      <button
        type="button"
        class="btn"
        class:primary={botState !== "running" && !(status && !status.token_set)}
        disabled={busy || !status || (botState === "stopped" && !status.token_set)}
        onclick={toggle}
        use:tip={"home.toggle"}
      >
        {botState === "running" ? "Остановить бота" : botState === "stopped" ? "Запустить бота" : LABEL[botState]}
      </button>
      {#if botState === "stopped" && status && !status.token_set}
        <button type="button" class="btn primary" onclick={() => onOpen("settings")}>Указать токен</button>
      {/if}
    </div>
    {#if actionError}<p class="problem" role="alert">{actionError}</p>{/if}

    {#if status}
      <dl class="facts">
        <div use:tip={"home.requests"}>
          <dt>Запросов за сеанс</dt>
          <dd><Count value={status.requests} /></dd>
        </div>
        <div use:tip={"home.queue"}>
          <dt>Очередь</dt>
          <dd>
            {#if status.queue_pending + status.queue_running === 0}пусто{:else}
              <Count value={status.queue_pending} /> <span class="unit">ждут</span>
              <Count value={status.queue_running} /> <span class="unit">в работе</span>
            {/if}
          </dd>
        </div>
        <div>
          <dt>Моделей</dt>
          <dd>
            <button type="button" class="link" onclick={() => onOpen("models")} use:tip={"home.models"}>
              <Count value={status.models_active} /> <span class="unit">из {status.models_total}</span>
            </button>
          </dd>
        </div>
        <div use:tip={"home.tokens"}>
          <dt>Токенов за сеанс</dt>
          <dd class="num">{compact(status.tokens)}</dd>
        </div>
      </dl>
    {/if}
  </section>

  <section class="panel answers" aria-labelledby="feed-title">
    <h2 id="feed-title">Последние ответы</h2>
    {#if feedError}
      <p class="problem">{inApp ? `Не удалось прочитать историю: ${feedError}` : feedError}</p>
    {:else if feed === null}
      <p class="muted">Загружаю ответы…</p>
    {:else if feed.length === 0}
      <p class="muted">Ответов пока нет. Запусти бота и напиши ему в Telegram: ответы появятся здесь.</p>
    {:else}
      <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <ul class="feed" use:fadeScroll tabindex="0" aria-label="Последние ответы бота">
        {#each feed as e (e.id)}
          <li animate:flip={{ duration: d(220) }} in:fly={{ y: -8, duration: d(220) }}>
            <span class="who">{where(e)} <span class="when">{ago(e.at)}</span></span>
            {#if e.question}<div class="bubble in">{e.question}</div>{/if}
            <div class="bubble out" class:clamped={!expanded[e.id] && e.answer.length > 400}>{e.answer}</div>
            {#if e.answer.length > 400}
              <button type="button" class="more" onclick={() => (expanded[e.id] = !expanded[e.id])}>
                {expanded[e.id] ? "Свернуть" : "Показать целиком"}
              </button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </section>
</div>

<style>
  .home { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; align-items: stretch; }
  @media (max-width: 900px) { .home { grid-template-columns: 1fr; } }

  .status { display: grid; gap: 16px; align-content: start; }
  .state { display: flex; align-items: center; gap: 12px; }
  .state h1 { font-size: 28px; line-height: 1.2; }
  .dot { width: 12px; height: 12px; border-radius: 50%; background: var(--muted); flex: none; transition: background-color .2s var(--ease); }
  .state[data-state="running"] .dot { background: var(--ok); }
  .state[data-state="starting"] .dot, .state[data-state="stopping"] .dot { background: var(--warn); }
  .problem { color: var(--error); }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }

  .facts { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px 16px; margin: 0; padding-top: 16px; border-top: 1px solid var(--border); }
  .facts div { display: grid; gap: 2px; border-radius: 6px; }
  .facts dt { font-size: 13px; color: var(--muted); }
  .facts dd { margin: 0; font-size: 22px; font-weight: 500; font-variant-numeric: tabular-nums; }
  .unit { font-size: 14px; color: var(--muted); font-weight: 400; }
  .link {
    border: 0; background: none; padding: 0; font: inherit; color: inherit; text-align: left;
    text-decoration: underline; text-decoration-color: var(--border); text-underline-offset: 4px;
    transition: text-decoration-color .15s var(--ease);
  }
  .link:hover { text-decoration-color: var(--accent); }

  .answers { display: grid; gap: 12px; grid-template-rows: auto minmax(0, 1fr); align-content: start; }
  .answers h2 { font-size: 17px; }
  .feed { list-style: none; margin: 0; padding: 0; display: grid; gap: 16px; max-height: calc(100vh - 220px); overflow: auto; }
  .feed li { display: grid; gap: 4px; }
  .who { font-size: 12px; color: var(--muted); }
  .when { margin-left: 8px; }
  .bubble { padding: 10px 14px; font-size: 14px; line-height: 1.45; overflow-wrap: anywhere; white-space: pre-wrap; max-width: 88%; }
  .bubble.in { background: var(--raised); border-radius: var(--r-tail) var(--r-bubble) var(--r-bubble) var(--r-bubble); justify-self: start; }
  .bubble.out {
    background: var(--accent-soft); border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
    border-radius: var(--r-bubble) var(--r-bubble) var(--r-tail) var(--r-bubble); justify-self: end;
  }
  .bubble.clamped { display: -webkit-box; -webkit-line-clamp: 6; line-clamp: 6; -webkit-box-orient: vertical; overflow: hidden; }
  .more { justify-self: end; border: 0; background: none; color: var(--muted); font-size: 13px; padding: 4px 0; min-height: 32px; }
  .more:hover { color: var(--text); }
</style>
