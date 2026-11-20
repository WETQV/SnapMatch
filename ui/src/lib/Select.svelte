<script lang="ts" generics="T extends string">
  // Выпадающий список в стиле SnapMatch (шаблон ARIA «listbox»).
  // Клавиатура: ↑↓ выбор, Enter/Пробел подтвердить, Esc закрыть, Home/End, первые буквы — переход.
  import { tick } from "svelte";
  import { fadeOverflow } from "./clip";
  import { motionOn } from "./appearance.svelte";

  let {
    id,
    options,
    value = $bindable(),
    labelledby,
    onchange,
  }: { id: string; options: { value: T; label: string }[]; value: T; labelledby: string; onchange?: (v: T) => void } = $props();

  let open = $state(false);
  let active = $state(0);
  let above = $state(false);
  let button: HTMLButtonElement | undefined = $state();
  let list: HTMLUListElement | undefined = $state();
  let typed = "";
  let typedAt = 0;

  const current = $derived(options.find((o) => o.value === value) ?? options[0]);

  async function show(): Promise<void> {
    active = Math.max(0, options.findIndex((o) => o.value === value));
    if (button) {
      const r = button.getBoundingClientRect();
      const need = Math.min(options.length * 40 + 8, 320);
      above = innerHeight - r.bottom < need + 16 && r.top > need + 16;
    }
    open = true;
    await tick();
    list?.focus();
    list?.querySelector(`[data-i="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }

  function close(focusButton = true): void {
    open = false;
    if (focusButton) button?.focus();
  }

  function choose(i: number): void {
    const o = options[i];
    if (!o) return;
    if (o.value !== value) {
      value = o.value;
      onchange?.(o.value);
    }
    close();
  }

  function move(i: number): void {
    active = Math.min(Math.max(i, 0), options.length - 1);
    list?.querySelector(`[data-i="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }

  function onListKey(e: KeyboardEvent): void {
    const keys: Record<string, () => void> = {
      ArrowDown: () => move(active + 1),
      ArrowUp: () => move(active - 1),
      Home: () => move(0),
      End: () => move(options.length - 1),
      Enter: () => choose(active),
      " ": () => choose(active),
      Escape: () => close(),
      Tab: () => close(false),
    };
    const k = keys[e.key];
    if (k) {
      if (e.key !== "Tab") e.preventDefault();
      k();
      return;
    }
    if (e.key.length === 1) {
      const now = performance.now();
      typed = now - typedAt > 700 ? e.key.toLowerCase() : typed + e.key.toLowerCase();
      typedAt = now;
      const i = options.findIndex((o) => o.label.toLowerCase().startsWith(typed));
      if (i >= 0) move(i);
    }
  }

  function onButtonKey(e: KeyboardEvent): void {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      void show();
    }
  }

  function outside(node: HTMLElement) {
    const handler = (e: PointerEvent) => {
      if (open && !node.contains(e.target as Node)) close(false);
    };
    document.addEventListener("pointerdown", handler, true);
    return { destroy: () => document.removeEventListener("pointerdown", handler, true) };
  }
</script>

<div class="select" use:outside>
  <button
    bind:this={button}
    {id}
    type="button"
    class="trigger"
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-labelledby={`${labelledby} ${id}`}
    onclick={() => (open ? close() : show())}
    onkeydown={onButtonKey}
  >
    <span class="value" use:fadeOverflow>{current?.label}</span>
    <svg class="chev" class:up={open} viewBox="0 0 12 12" aria-hidden="true"><path d="M3 4.5l3 3 3-3" /></svg>
  </button>
  {#if open}
    <ul
      bind:this={list}
      class="list"
      class:above
      class:anim={motionOn()}
      role="listbox"
      tabindex="-1"
      aria-labelledby={labelledby}
      aria-activedescendant={`${id}-o${active}`}
      onkeydown={onListKey}
    >
      {#each options as o, i (o.value)}
        <!-- Клавиатура обрабатывается на списке (aria-activedescendant), у пунктов только мышь. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li
          id={`${id}-o${i}`}
          data-i={i}
          role="option"
          aria-selected={o.value === value}
          class:active={i === active}
          onpointermove={() => (active = i)}
          onclick={() => choose(i)}
        >
          <span use:fadeOverflow>{o.label}</span>
          {#if o.value === value}
            <svg class="check" viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 6.5l2.5 2.5 4.5-5.5" /></svg>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .select { position: relative; min-width: 0; }
  .trigger {
    width: 100%; display: flex; align-items: center; gap: 8px; min-height: 36px; padding: 6px 12px;
    border: 1px solid var(--border); border-radius: var(--r-panel); background: var(--bg); text-align: left; font-size: 14px;
    transition: border-color .15s var(--ease);
  }
  .trigger:hover { border-color: var(--muted); }
  .trigger[aria-expanded="true"], .trigger:focus-visible { border-color: var(--accent); }
  .value { flex: 1; }
  svg { fill: none; stroke: currentColor; stroke-width: 1.4; stroke-linecap: round; stroke-linejoin: round; }
  .chev { width: 12px; height: 12px; color: var(--muted); flex: none; transition: transform .15s var(--ease); }
  .chev.up { transform: rotate(180deg); }

  .list {
    position: absolute; left: 0; right: 0; top: calc(100% + 4px); z-index: 40; margin: 0; padding: 4px; list-style: none;
    max-height: 320px; overflow: auto; outline: none;
    background: var(--surface); border: 1px solid var(--border); border-radius: var(--r-panel); box-shadow: var(--shadow-tip);
  }
  .list.above { top: auto; bottom: calc(100% + 4px); }
  .list.anim { animation: pop .12s var(--ease); }
  .list.above.anim { animation-name: pop-up; }
  @keyframes pop { from { opacity: 0; transform: translateY(-4px); } }
  @keyframes pop-up { from { opacity: 0; transform: translateY(4px); } }
  li {
    display: flex; align-items: center; gap: 8px; min-height: 36px; padding: 6px 10px; border-radius: 6px;
    font-size: 14px; cursor: pointer; transition: background-color .1s var(--ease);
  }
  li span { flex: 1; }
  li.active { background: var(--raised); }
  li[aria-selected="true"] { color: var(--accent); font-weight: 500; }
  .check { width: 12px; height: 12px; flex: none; }
</style>
