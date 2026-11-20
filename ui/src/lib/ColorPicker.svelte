<script lang="ts">
  // Свой выбор цвета вместо системного окна. Пока выбираешь — цвет виден во всём окне
  // (onpreview); в настройки он попадает только по «Готово». Esc и «Отмена» возвращают прежний.
  import { onMount } from "svelte";
  import { isHex } from "./accent";

  let {
    value,
    onpreview,
    oncommit,
    oncancel,
  }: { value: string; onpreview: (hex: string) => void; oncommit: (hex: string) => void; oncancel: () => void } = $props();

  type Hsv = { h: number; s: number; v: number };

  function hexToHsv(hex: string): Hsv {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
    const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min;
    let h = 0;
    if (d) h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
    return { h: (h * 60 + 360) % 360, s: max ? d / max : 0, v: max };
  }

  function hsvToHex({ h, s, v }: Hsv): string {
    const f = (n: number) => {
      const k = (n + h / 60) % 6;
      return v - v * s * Math.max(0, Math.min(k, 4 - k, 1));
    };
    return "#" + [f(5), f(3), f(1)].map((x) => Math.round(x * 255).toString(16).padStart(2, "0")).join("").toUpperCase();
  }

  // Начальное значение берём один раз: дальше пикер управляет цветом сам.
  // svelte-ignore state_referenced_locally
  let hsv = $state<Hsv>(hexToHsv(isHex(value) ? value : "#E8643F"));
  const hex = $derived(hsvToHex(hsv));
  let hexText = $state("");
  let panel: HTMLDivElement | undefined = $state();

  $effect(() => {
    hexText = hex;
    onpreview(hex);
  });

  onMount(() => panel?.querySelector<HTMLElement>(".sv")?.focus());

  const clamp = (x: number, a = 0, b = 1) => Math.min(Math.max(x, a), b);

  function drag(node: HTMLElement, onMove: (x: number, y: number) => void) {
    const at = (e: PointerEvent) => {
      const r = node.getBoundingClientRect();
      onMove(clamp((e.clientX - r.left) / r.width), clamp((e.clientY - r.top) / r.height));
    };
    const down = (e: PointerEvent) => {
      node.setPointerCapture(e.pointerId);
      at(e);
    };
    const move = (e: PointerEvent) => {
      if (node.hasPointerCapture(e.pointerId)) at(e);
    };
    node.addEventListener("pointerdown", down);
    node.addEventListener("pointermove", move);
    return {
      destroy() {
        node.removeEventListener("pointerdown", down);
        node.removeEventListener("pointermove", move);
      },
    };
  }

  function svKey(e: KeyboardEvent): void {
    const step = e.shiftKey ? 0.1 : 0.01;
    const m: Record<string, () => void> = {
      ArrowLeft: () => (hsv.s = clamp(hsv.s - step)),
      ArrowRight: () => (hsv.s = clamp(hsv.s + step)),
      ArrowUp: () => (hsv.v = clamp(hsv.v + step)),
      ArrowDown: () => (hsv.v = clamp(hsv.v - step)),
    };
    if (m[e.key]) {
      e.preventDefault();
      m[e.key]();
    }
  }

  function hueKey(e: KeyboardEvent): void {
    const step = e.shiftKey ? 10 : 1;
    const m: Record<string, number> = { ArrowLeft: -step, ArrowDown: -step, ArrowRight: step, ArrowUp: step };
    if (e.key in m) {
      e.preventDefault();
      hsv.h = (hsv.h + m[e.key] + 360) % 360;
    } else if (e.key === "Home" || e.key === "End") {
      e.preventDefault();
      hsv.h = e.key === "Home" ? 0 : 359;
    }
  }

  function typedHex(): void {
    const t = hexText.trim();
    const full = t.startsWith("#") ? t : `#${t}`;
    if (isHex(full)) hsv = hexToHsv(full);
  }

  function panelKey(e: KeyboardEvent): void {
    if (e.key === "Escape") {
      e.stopPropagation();
      oncancel();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="picker" bind:this={panel} role="dialog" aria-label="Свой цвет акцента" tabindex="-1" onkeydown={panelKey}>
  <div
    class="sv"
    style:--hue={hsv.h}
    role="slider"
    tabindex="0"
    aria-label="Насыщенность и яркость"
    aria-valuetext={`насыщенность ${Math.round(hsv.s * 100)}%, яркость ${Math.round(hsv.v * 100)}%`}
    aria-valuenow={Math.round(hsv.s * 100)}
    onkeydown={svKey}
    use:drag={(x, y) => {
      hsv.s = x;
      hsv.v = 1 - y;
    }}
  >
    <span class="knob" style:left={`${hsv.s * 100}%`} style:top={`${(1 - hsv.v) * 100}%`} style:background={hex}></span>
  </div>

  <div
    class="hue"
    role="slider"
    tabindex="0"
    aria-label="Оттенок"
    aria-valuemin={0}
    aria-valuemax={359}
    aria-valuenow={Math.round(hsv.h)}
    onkeydown={hueKey}
    use:drag={(x) => (hsv.h = Math.min(x * 360, 359))}
  >
    <span class="knob" style:left={`${(hsv.h / 360) * 100}%`} style:background={`hsl(${hsv.h} 100% 50%)`}></span>
  </div>

  <div class="hexrow">
    <span class="preview" style:background={hex} aria-hidden="true"></span>
    <label class="sr-only" for="picker-hex">Цвет в HEX</label>
    <input id="picker-hex" class="mono" bind:value={hexText} oninput={typedHex} spellcheck="false" maxlength="7" autocomplete="off" />
  </div>
  <div class="foot">
    <button type="button" class="btn small" onclick={oncancel}>Отмена</button>
    <button type="button" class="btn small primary" onclick={() => oncommit(hex)}>Готово</button>
  </div>
</div>

<style>
  .picker {
    width: 272px; display: grid; gap: 12px; padding: 12px; outline: none;
    background: var(--surface); border: 1px solid var(--border); box-shadow: var(--shadow-tip);
    border-radius: var(--r-tail) var(--r-bubble) var(--r-bubble) var(--r-bubble);
  }
  /* Градиенты здесь — сама палитра выбора, а не украшение. */
  .sv {
    position: relative; height: 150px; border-radius: 6px; cursor: crosshair; touch-action: none;
    background:
      linear-gradient(to top, #000, transparent),
      linear-gradient(to right, #fff, hsl(var(--hue) 100% 50%));
  }
  .hue {
    position: relative; height: 14px; border-radius: 7px; cursor: pointer; touch-action: none;
    background: linear-gradient(to right, #f00, #ff0, #0f0, #0ff, #00f, #f0f, #f00);
  }
  .knob {
    position: absolute; width: 16px; height: 16px; border-radius: 50%; transform: translate(-50%, -50%);
    border: 2px solid #fff; box-shadow: 0 0 0 1px rgb(0 0 0 / 0.35); pointer-events: none;
  }
  .hue .knob { top: 50%; }
  .sv:focus-visible, .hue:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .hexrow { display: flex; align-items: center; gap: 8px; }
  .foot { display: flex; justify-content: flex-end; gap: 8px; }
  .preview { width: 28px; height: 28px; border-radius: 50%; flex: none; box-shadow: 0 0 0 1px var(--border); }
  input {
    width: 0; flex: 1; min-height: 32px; padding: 4px 8px; border: 1px solid var(--border); border-radius: 6px;
    background: var(--bg); font-size: 13px; outline: none;
  }
  input:focus { border-color: var(--accent); }
  .btn.small { min-height: 32px; padding: 4px 10px; font-size: 13px; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
