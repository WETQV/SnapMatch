<script lang="ts">
  // Справка (на телефоне вместо всплывающих подсказок): те же тексты, по разделам.
  // У каждой записи сначала «что» — как элемент выглядит в приложении, потом пояснение.
  import { HELP, type Help } from "./help";

  let query = $state("");

  const needle = $derived(query.trim().toLowerCase());
  const groups = $derived.by(() => {
    const out = new Map<string, Help[]>();
    for (const h of Object.values(HELP) as Help[]) {
      if (needle && !`${h.title} ${h.text}`.toLowerCase().includes(needle)) continue;
      out.set(h.section, [...(out.get(h.section) ?? []), h]);
    }
    return [...out.entries()];
  });
</script>

<div class="help">
  <h1>Справка</h1>
  <label class="sr-only" for="help-search">Поиск по справке</label>
  <input id="help-search" class="search" placeholder="Что ищешь?" bind:value={query} autocomplete="off" />

  {#if groups.length === 0}
    <p class="muted">Ничего не нашлось.</p>
  {/if}
  {#each groups as [section, items] (section)}
    <section class="panel" aria-labelledby={`help-${section}`}>
      <h2 id={`help-${section}`}>{section}</h2>
      <ul>
        {#each items as h (h.title)}
          <li>
            <span class="what" aria-hidden="true">{h.title}</span>
            <strong class="sr-only">{h.title}</strong>
            <p>{h.text}</p>
          </li>
        {/each}
      </ul>
    </section>
  {/each}
</div>

<style>
  .help { display: grid; gap: 16px; }
  h1 { font-size: 28px; }
  h2 { font-size: 17px; }
  .search {
    width: 100%; min-height: 44px; padding: 8px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-size: 15px; outline: none;
  }
  .search:focus { border-color: var(--accent); }
  section { display: grid; gap: 8px; }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 12px; }
  li { display: grid; gap: 6px; padding: 12px; border-radius: var(--r-panel); background: var(--bg); }
  /* «Что»: подпись элемента в том виде, в каком её видно в приложении. */
  .what {
    justify-self: start; padding: 4px 10px; border-radius: 6px; border: 1px solid var(--border);
    background: var(--raised); font-size: 13px; font-weight: 500;
  }
  li p { font-size: 14px; color: var(--muted); line-height: 1.5; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
