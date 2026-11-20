<script lang="ts">
  // Число без стрелок, единица прямо в поле (DESIGN.md). Колесо и стрелки клавиатуры меняют значение.
  let {
    id,
    value = $bindable(),
    unit,
    min = 0,
    max,
    step = 1,
    width = "6ch",
    decimal = false,
    onchange,
  }: {
    id: string; value: number; unit: string; min?: number; max?: number; step?: number; width?: string;
    decimal?: boolean; onchange?: (v: number) => void;
  } = $props();
</script>

<span class="unit-field">
  <input {id} type="number" inputmode={decimal ? "decimal" : "numeric"} {min} {max} {step} bind:value style:width={width} onchange={() => onchange?.(value)} />
  <span aria-hidden="true">{unit}</span>
</span>

<style>
  .unit-field {
    display: inline-flex; align-items: center; gap: 4px; padding: 0 12px; min-height: 36px;
    border: 1px solid var(--border); border-radius: var(--r-panel); background: var(--bg);
    transition: border-color .15s var(--ease);
  }
  .unit-field:hover { border-color: var(--muted); }
  .unit-field:focus-within { border-color: var(--accent); }
  input { border: 0; background: transparent; padding: 0; text-align: right; font-variant-numeric: tabular-nums; outline: none; -moz-appearance: textfield; appearance: textfield; }
  input::-webkit-inner-spin-button, input::-webkit-outer-spin-button { -webkit-appearance: none; margin: 0; }
  span[aria-hidden] { color: var(--muted); font-size: 13px; }
</style>
