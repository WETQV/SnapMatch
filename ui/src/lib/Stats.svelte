<script lang="ts">
  // Статистика: скорость ответов, прошлые сеансы и сводки. Запросы, ошибки и токены
  // текущего сеанса — на «Главной», токены по моделям — в «Моделях»; здесь их нет.
  import { onMount } from "svelte";
  import { api, inApp, type Statistics, type StatCount } from "./api";
  import { fadeOverflow } from "./clip";
  import { fadeScroll } from "./fade";
  import { compact, duration } from "./format";
  import { tip } from "./tooltip";

  let data = $state<Statistics | null>(null);
  let loadError = $state<string | null>(null);

  async function load(): Promise<void> {
    try {
      data = await api.statistics();
      loadError = null;
    } catch (e) {
      loadError = String(e instanceof Error ? e.message : e);
    }
  }

  onMount(() => {
    if (!inApp) return;
    void load();
    const timer = setInterval(load, 5000);
    return () => clearInterval(timer);
  });

  const SECRETARY: Record<string, string> = {
    received: "Получено", queued: "В очереди", draft: "Черновик", pending_confirmation: "Ждёт подтверждения",
    sent: "Отправлено", skipped: "Пропущено", cancelled: "Отменено", error: "Ошибка", read: "Прочитано",
    read_failed: "Не прочитано", session_closed: "Сеанс закрыт", close_after_reply: "Закрыто после ответа",
    context_added: "Контекст добавлен", context_reset: "Контекст сброшен", history_clear: "История очищена",
    updated: "Настройки изменены", unknown_owner: "Неизвестный владелец",
  };
  const SOURCES: Record<string, string> = { normal: "Обычные чаты", secretary: "Секретарь" };

  const secs = (v: number) => (v === 0 ? "нет данных" : `${v.toFixed(1).replace(".", ",")} с`);
  const max = (xs: StatCount[]) => Math.max(1, ...xs.map((x) => x.count));
  const toolMax = $derived(Math.max(1, ...(data?.tools ?? []).map((t) => t.calls)));

  /** «21 ноября, 10:00» из «2026-11-21 10:00:00» (локальное время). */
  function when(at: string): string {
    const t = Date.parse(at.replace(" ", "T"));
    if (Number.isNaN(t)) return at;
    return new Date(t).toLocaleString("ru-RU", { day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" });
  }
</script>

{#snippet bars(items: StatCount[], names: Record<string, string>, label: string)}
  {@const top = max(items)}
  <ul class="bars" aria-label={label}>
    {#each items as it (it.key)}
      <li>
        <span class="name" use:fadeOverflow>{names[it.key] ?? it.key}</span>
        <span class="track" aria-hidden="true"><span class="bar" style:transform={`scaleX(${it.count / top})`}></span></span>
        <span class="n">{compact(it.count)}</span>
      </li>
    {/each}
  </ul>
{/snippet}

<div class="stats screen fit">
  <h1>Статистика</h1>

  {#if !inApp}
    <p class="muted">Статистика доступна в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось собрать статистику: {loadError}</p>
  {:else if !data}
    <p class="muted">Считаю…</p>
  {:else}
    <section class="panel tiles" aria-label="Скорость">
      <div class="tile" use:tip={{ title: "Ожидание", text: "Сколько запрос в среднем стоит в очереди, прежде чем бот возьмётся за ответ. Растёт, когда все модели заняты." }}>
        <span class="k">Ожидание</span>
        <span class="v">{data.live ? secs(data.live.avg_wait_secs) : "бот не запущен"}</span>
        <span class="sub">сейчас, в среднем</span>
      </div>
      <div class="tile" use:tip={{ title: "Ответ", text: "Время от начала работы над запросом до готового ответа, включая вызовы инструментов." }}>
        <span class="k">Ответ</span>
        <span class="v">{data.live ? secs(data.live.avg_response_secs) : "бот не запущен"}</span>
        <span class="sub">сейчас, в среднем</span>
      </div>
      <div class="tile" use:tip={{ title: "Урезанная история", text: "Сколько раз переписка не влезла в окно модели и старые сообщения пришлось отбросить. Если часто, стоит включить сводки истории или взять модель с большим окном." }}>
        <span class="k">История урезана</span>
        <span class="v">{data.live ? `${data.live.truncated} раз` : "бот не запущен"}</span>
        <span class="sub">из {data.live?.responses ?? 0} ответов</span>
      </div>
      <div class="tile">
        <span class="k">За всё время</span>
        <span class="v">{compact(data.totals.requests)} запр.</span>
        <span class="sub">{data.totals.sessions} сеансов, {duration(data.totals.duration_secs)}, ответ {secs(data.totals.avg_response_secs)}</span>
      </div>
    </section>

    <div class="split fill">
      <section class="panel" aria-labelledby="sess-title">
        <h2 id="sess-title">Сеансы</h2>
        {#if data.sessions.length === 0}
          <p class="muted">Сеансов пока нет. Итог записывается, когда бот останавливается.</p>
        {:else}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <ol class="sessions scroll" use:fadeScroll tabindex="0">
            {#each data.sessions as s, i (i)}
              <li>
                <span class="when">{when(s.started)}</span>
                <span class="dur">{duration(s.duration_secs)}</span>
                <span class="meta">
                  <span>{s.requests} запр.</span>
                  <span>ответ {secs(s.avg_response_secs)}</span>
                  {#if s.input_tokens + s.output_tokens > 0}<span>{compact(s.input_tokens + s.output_tokens)} ток.</span>{/if}
                </span>
              </li>
            {/each}
          </ol>
        {/if}
      </section>

      <section class="panel side scroll" aria-label="Сводки">
        <div class="block">
          <h2>Инструменты MCP</h2>
          {#if data.tools.length === 0}
            <p class="muted">Инструменты ещё не вызывались.</p>
          {:else}
            <ul class="bars" aria-label="Вызовы инструментов">
              {#each data.tools as t (`${t.server}/${t.tool}`)}
                <li>
                  <span class="name" use:fadeOverflow><span class="mono">{t.tool}</span> <span class="muted">{t.server}</span></span>
                  <span class="track" aria-hidden="true"><span class="bar" style:transform={`scaleX(${t.calls / toolMax})`}></span></span>
                  <span class="n">{t.calls}{#if t.errors > 0}<span class="err">, {t.errors} ош.</span>{/if}</span>
                </li>
              {/each}
            </ul>
          {/if}
        </div>
        <div class="block">
          <h2>Секретарь</h2>
          {#if data.secretary.length === 0}
            <p class="muted">Событий секретаря нет.</p>
          {:else}
            {@render bars(data.secretary, SECRETARY, "События секретаря")}
          {/if}
        </div>
        <div class="block">
          <h2>Сообщения</h2>
          {#if data.sources.length === 0}
            <p class="muted">Сообщений пока нет.</p>
          {:else}
            {@render bars(data.sources, SOURCES, "Откуда сообщения")}
          {/if}
        </div>
      </section>
    </div>
  {/if}
</div>

<style>
  .stats { gap: 16px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; }
  .problem { color: var(--error); }
  section { display: grid; gap: 12px; align-content: start; }

  .tiles { grid-template-columns: repeat(auto-fit, minmax(min(100%, 200px), 1fr)); gap: 16px 24px; }
  .tile { display: grid; gap: 2px; min-width: 0; }
  .k { font-size: 13px; color: var(--muted); }
  .v { font-size: 22px; font-weight: 600; font-variant-numeric: tabular-nums; }
  .sub { font-size: 12px; color: var(--muted); }

  .sessions { list-style: none; margin: 0; padding: 0; display: grid; align-content: start; gap: 2px; }
  .sessions li {
    display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 2px 12px; padding: 8px 12px; border-radius: 6px;
  }
  .sessions li:nth-child(odd) { background: var(--raised); }
  .when { font-size: 14px; }
  .dur { font-size: 13px; color: var(--muted); font-variant-numeric: tabular-nums; }
  .meta { grid-column: 1 / -1; display: flex; flex-wrap: wrap; gap: 0 16px; font-size: 12px; color: var(--muted); font-variant-numeric: tabular-nums; }

  .side { gap: 20px; }
  .block { display: grid; gap: 8px; }
  .bars { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .bars li { display: grid; grid-template-columns: minmax(0, 11rem) minmax(40px, 1fr) auto; gap: 12px; align-items: center; font-size: 13px; }
  .name { min-width: 0; white-space: nowrap; overflow: hidden; }
  .track { height: 8px; border-radius: 4px; background: var(--raised); overflow: hidden; }
  .bar { display: block; height: 100%; border-radius: 4px; background: var(--accent); opacity: .75; transform-origin: left; transition: transform .3s var(--ease); }
  h1, h2 { text-wrap: balance; }
  @media (prefers-reduced-motion: reduce) { .bar { transition: none; } }
  .n { font-variant-numeric: tabular-nums; white-space: nowrap; }
  .err { color: var(--error); }
  .mono { font-family: var(--font-mono); font-size: 12px; }
</style>
