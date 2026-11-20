<script lang="ts">
  // Поле числа: значение по центру, ширина по содержимому, «−» и «+» по краям
  // (удержание повторяет шаг), колесо мыши в фокусе, ↑↓ (Shift ×10), Enter, Esc.
  // onchange вызывается, когда изменение «устоялось»: после паузы, Enter или ухода из поля.
  let {
    id,
    value = $bindable(),
    unit,
    min = 0,
    max = Number.MAX_SAFE_INTEGER,
    step = 1,
    decimal = false,
    onchange,
  }: {
    id: string; value: number; unit: string; min?: number; max?: number; step?: number;
    /** Устарело: ширина теперь по содержимому. */
    width?: string;
    decimal?: boolean; onchange?: (v: number) => void;
  } = $props();

  const digits = $derived(decimal ? Math.max(0, (String(step).split(".")[1] ?? "").length) : 0);
  const fmt = (v: number) => (decimal ? v.toFixed(digits).replace(".", ",") : String(Math.round(v)));

  let text = $state("");
  let editing = $state(false);
  let committed = 0;
  let pending = 0;
  let hold = 0;
  let repeat = 0;

  // Значение пришло снаружи (загрузка, сохранение): показываем и считаем сохранённым.
  $effect(() => {
    if (!editing && !pending) {
      text = fmt(value);
      committed = value;
    }
  });

  function clamp(v: number): number {
    const r = decimal ? Number(v.toFixed(digits)) : Math.round(v);
    return Math.min(max, Math.max(min, r));
  }

  function commitSoon(delay = 500): void {
    clearTimeout(pending);
    pending = window.setTimeout(commitNow, delay);
  }

  function commitNow(): void {
    clearTimeout(pending);
    pending = 0;
    if (value !== committed) {
      committed = value;
      onchange?.(value);
    }
  }

  function nudge(dir: number, mult = 1): void {
    value = clamp(value + dir * step * mult);
    text = fmt(value);
    commitSoon();
  }

  function startHold(dir: number): void {
    nudge(dir);
    hold = window.setTimeout(() => (repeat = window.setInterval(() => nudge(dir), 70)), 400);
  }

  function stopHold(): void {
    clearTimeout(hold);
    clearInterval(repeat);
  }

  function typed(): void {
    const v = Number(text.trim().replace(",", ".").replace(/\s/g, ""));
    if (Number.isFinite(v) && text.trim() !== "") value = clamp(v);
  }

  function key(e: KeyboardEvent): void {
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      nudge(e.key === "ArrowUp" ? 1 : -1, e.shiftKey ? 10 : 1);
    } else if (e.key === "Enter") {
      typed();
      text = fmt(value);
      commitNow();
    } else if (e.key === "Escape") {
      value = committed;
      text = fmt(value);
      (e.currentTarget as HTMLInputElement).blur();
    }
  }

  function wheel(e: WheelEvent): void {
    if (document.activeElement !== e.currentTarget) return;
    e.preventDefault();
    nudge(e.deltaY < 0 ? 1 : -1, e.shiftKey ? 10 : 1);
  }
</script>

<span class="num-field">
  <button
    type="button"
    class="step"
    tabindex="-1"
    aria-label="Меньше"
    disabled={value <= min}
    onpointerdown={() => startHold(-1)}
    onpointerup={stopHold}
    onpointerleave={stopHold}
  ><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 6h6" /></svg></button>
  <span class="value">
    <input
      {id}
      type="text"
      inputmode={decimal ? "decimal" : "numeric"}
      role="spinbutton"
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      aria-valuetext={`${fmt(value)} ${unit}`.trim()}
      bind:value={text}
      style:width={`${Math.max(text.length, 1) + 0.5}ch`}
      onfocus={() => (editing = true)}
      onblur={() => {
        editing = false;
        typed();
        text = fmt(value);
        commitNow();
      }}
      oninput={typed}
      onkeydown={key}
      onwheel={wheel}
    />
    {#if unit}<span class="unit" aria-hidden="true">{unit}</span>{/if}
  </span>
  <button
    type="button"
    class="step"
    tabindex="-1"
    aria-label="Больше"
    disabled={value >= max}
    onpointerdown={() => startHold(1)}
    onpointerup={stopHold}
    onpointerleave={stopHold}
  ><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 6h6M6 3v6" /></svg></button>
</span>

<style>
  .num-field {
    display: inline-flex; align-items: center; gap: 2px; padding: 2px; min-height: 36px;
    border: 1px solid var(--border); border-radius: var(--r-panel); background: var(--bg);
    transition: border-color .15s var(--ease);
  }
  .num-field:hover { border-color: var(--muted); }
  .num-field:focus-within { border-color: var(--accent); }
  .value { display: inline-flex; align-items: baseline; justify-content: center; gap: 4px; padding: 0 4px; min-width: 40px; }
  input {
    border: 0; background: transparent; padding: 0; text-align: center; font: inherit; font-size: 14px;
    font-variant-numeric: tabular-nums; outline: none; min-width: 1ch;
  }
  .unit { color: var(--muted); font-size: 13px; white-space: nowrap; }
  .step {
    width: 28px; height: 28px; display: grid; place-items: center; flex: none; border: 0; border-radius: 6px;
    background: transparent; color: var(--muted); touch-action: manipulation;
    transition: background-color .12s var(--ease), color .12s var(--ease);
  }
  .step:hover:not(:disabled) { background: var(--raised); color: var(--text); }
  .step:active:not(:disabled) { transform: scale(.94); }
  .step:disabled { opacity: .35; cursor: not-allowed; }
  .step svg { width: 12px; height: 12px; fill: none; stroke: currentColor; stroke-width: 1.5; stroke-linecap: round; }
</style>
