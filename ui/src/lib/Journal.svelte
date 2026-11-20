<script lang="ts">
  // Журнал: что происходило с ботом, ошибки и предупреждения по умолчанию, новые сверху.
  import { onMount } from "svelte";
  import { api, inApp, type JournalView } from "./api";
  import { fadeScroll } from "./fade";

  let data = $state<JournalView | null>(null);
  let loadError = $state<string | null>(null);
  let all = $state(false);
  let query = $state("");

  async function load(): Promise<void> {
    try {
      data = await api.journal(all);
      loadError = null;
    } catch (e) {
      loadError = String(e instanceof Error ? e.message : e);
    }
  }

  onMount(() => {
    if (!inApp) return;
    void load();
    // Журнал живой, пока раздел открыт.
    const timer = setInterval(load, 3000);
    return () => clearInterval(timer);
  });

  const needle = $derived(query.trim().toLowerCase());
  const shown = $derived((data?.entries ?? []).filter((e) => !needle || e.text.toLowerCase().includes(needle)));
  const LEVEL = { error: "Ошибка", warn: "Предупреждение", info: "Событие" };
</script>

<div class="journal">
  <header class="head">
    <h1>Журнал</h1>
    <div class="tools">
      <div class="seg" role="group" aria-label="Что показать">
        <button type="button" aria-pressed={!all} onclick={() => { all = false; void load(); }}>
          Проблемы{data && data.errors + data.warnings > 0 ? ` · ${data.errors + data.warnings}` : ""}
        </button>
        <button type="button" aria-pressed={all} onclick={() => { all = true; void load(); }}>Всё</button>
      </div>
      <label class="sr-only" for="j-search">Поиск по журналу</label>
      <input id="j-search" class="search" placeholder="Поиск по тексту" bind:value={query} autocomplete="off" />
    </div>
  </header>

  {#if !inApp}
    <p class="muted">Журнал доступен в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось прочитать журнал: {loadError}</p>
  {:else if !data}
    <p class="muted">Загружаю журнал…</p>
  {:else}
    <section class="panel">
      <p class="note">В памяти последние 500 событий с момента запуска приложения: ошибок {data.errors}, предупреждений {data.warnings}.</p>
      {#if shown.length === 0}
        <p class="muted">{needle ? "Ничего не нашлось." : all ? "Событий пока нет." : "Проблем нет."}</p>
      {:else}
        <!-- Прокручиваемый блок должен получать фокус, иначе с клавиатуры его не прокрутить (WCAG 2.1.1). -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <ol class="entries" use:fadeScroll tabindex="0" aria-label="События">
          {#each shown as e, i (i)}
            <li class={e.level}>
              <span class="dot" aria-hidden="true"></span>
              <span class="when mono">{e.date} {e.time}</span>
              <span class="sr-only">{LEVEL[e.level]}:</span>
              <span class="text">{e.text}</span>
            </li>
          {/each}
        </ol>
      {/if}
    </section>
  {/if}
</div>

<style>
  .journal { display: grid; gap: 16px; }
  .head { display: flex; flex-wrap: wrap; align-items: end; justify-content: space-between; gap: 12px 24px; }
  h1 { font-size: 28px; }
  .tools { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  .search {
    width: 240px; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 14px; outline: none; transition: border-color .15s var(--ease);
  }
  .search:focus { border-color: var(--accent); }
  .problem { color: var(--error); }
  .note { font-size: 13px; color: var(--muted); }
  section { display: grid; gap: 12px; }
  .entries { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; max-height: calc(100vh - 260px); overflow: auto; }
  .entries li { display: grid; grid-template-columns: auto auto minmax(0, 1fr); gap: 10px; align-items: baseline; padding: 6px 8px; border-radius: 6px; font-size: 13px; }
  .entries li:hover { background: var(--raised); }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--muted); align-self: center; }
  .error .dot { background: var(--error); }
  .warn .dot { background: var(--warn); }
  .when { font-size: 12px; color: var(--muted); white-space: nowrap; }
  .text { overflow-wrap: anywhere; white-space: pre-wrap; }
  .mono { font-family: var(--font-mono); }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
