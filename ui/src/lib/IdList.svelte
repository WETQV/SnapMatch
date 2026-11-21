<script lang="ts">
  // Список Telegram ID: плашки с крестиком и поле «Добавить».
  let {
    id,
    ids,
    labelledby,
    empty,
    placeholder = "Telegram ID",
    onchange,
  }: { id: string; ids: number[]; labelledby: string; empty: string; placeholder?: string; onchange: (ids: number[]) => void } = $props();

  let input = $state("");
  let error = $state<string | null>(null);

  function add(e: SubmitEvent): void {
    e.preventDefault();
    const v = Number(input.trim());
    if (!Number.isSafeInteger(v) || v <= 0) {
      error = "Нужен числовой ID, например 123456789.";
      return;
    }
    error = null;
    input = "";
    if (!ids.includes(v)) onchange([...ids, v]);
  }
</script>

<div class="idlist">
  <ul class="chips" aria-labelledby={labelledby}>
    {#each ids as x (x)}
      <li class="chip">
        <span class="mono">{x}</span>
        <button type="button" aria-label={`Убрать ${x}`} onclick={() => onchange(ids.filter((y) => y !== x))}>
          <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" /></svg>
        </button>
      </li>
    {:else}
      <li class="empty">{empty}</li>
    {/each}
  </ul>
  <form class="add" onsubmit={add}>
    <label class="sr-only" for={`${id}-input`}>Добавить ID</label>
    <input id={`${id}-input`} inputmode="numeric" {placeholder} bind:value={input} autocomplete="off" />
    <button type="submit" class="btn small" disabled={!input.trim()}>Добавить</button>
  </form>
  {#if error}<p class="problem" role="alert">{error}</p>{/if}
</div>

<style>
  .idlist { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; flex: 1; min-width: 0; }
  /* Список и поле делят строку, пока каждому хватает места; иначе поле уходит под список. */
  .chips { list-style: none; margin: 0; padding: 0; display: flex; flex-wrap: wrap; gap: 8px; flex: 1 1 240px; min-width: 0; }
  .chip { display: inline-flex; align-items: center; gap: 4px; padding: 2px 4px 2px 10px; border-radius: 6px; background: var(--raised); }
  .chip button { width: 24px; height: 24px; display: grid; place-items: center; border: 0; border-radius: 4px; background: none; color: var(--muted); }
  .chip button:hover { color: var(--error); background: var(--bg); }
  .chip svg { width: 10px; height: 10px; fill: none; stroke: currentColor; stroke-width: 1.4; stroke-linecap: round; }
  .mono { font-family: var(--font-mono); font-size: 13px; }
  .empty { font-size: 13px; color: var(--muted); }
  .add { display: flex; gap: 8px; min-width: 0; max-width: 100%; }
  .add input {
    flex: 0 1 140px; width: 140px; min-width: 0; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-family: var(--font-mono); font-size: 13px; outline: none;
  }
  .add input:focus { border-color: var(--accent); }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; }
  .problem { flex-basis: 100%; color: var(--error); font-size: 13px; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
