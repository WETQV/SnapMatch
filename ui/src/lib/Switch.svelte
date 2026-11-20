<script lang="ts">
  // Переключатель. Подпись рядом — текущее состояние словами.
  let {
    checked = $bindable(),
    labelledby,
    on = "Включено",
    off = "Выключено",
    disabled = false,
    onchange,
  }: { checked: boolean; labelledby: string; on?: string; off?: string; disabled?: boolean; onchange?: (v: boolean) => void } = $props();

  function toggle(): void {
    checked = !checked;
    onchange?.(checked);
  }
</script>

<button type="button" class="switch" role="switch" aria-checked={checked} aria-labelledby={labelledby} {disabled} onclick={toggle}>
  <span class="track" aria-hidden="true"></span>{checked ? on : off}
</button>

<style>
  .switch { display: inline-flex; align-items: center; gap: 8px; border: 0; background: none; padding: 4px 0; font-size: 14px; color: var(--muted); min-height: 32px; }
  .switch:disabled { opacity: .55; }
  .track { width: 34px; height: 20px; border-radius: 10px; background: var(--border); position: relative; transition: background-color .15s var(--ease); flex: none; }
  .track::after {
    content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%;
    background: var(--surface); box-shadow: var(--shadow-knob); transition: transform .18s var(--ease);
  }
  .switch[aria-checked="true"] .track { background: var(--accent); }
  .switch[aria-checked="true"] .track::after { transform: translateX(14px); }
</style>
