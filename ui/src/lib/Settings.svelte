<script lang="ts">
  // Настройки. Пока здесь только оформление; остальные группы приедут со своими экранами.
  import { BRAND, PRESETS, isHex } from "./accent";
  import { inApp } from "./api";
  import { THEMES, look, update } from "./appearance.svelte";
  import BotGroup from "./BotGroup.svelte";
  import { tip } from "./tooltip";

  let saveError = $state<string | null>(null);

  const current = $derived(look.accent === "brand" ? BRAND : look.accent);
  const isPreset = $derived(PRESETS.some((p) => p.hex.toLowerCase() === current.toLowerCase()));
  const custom = $derived(isHex(current) && !isPreset ? current : null);

  async function set(patch: Parameters<typeof update>[0]): Promise<void> {
    saveError = await update(patch);
  }

  function pickPreset(hex: string): void {
    void set({ accent: hex === BRAND ? "brand" : hex });
  }
</script>

<div class="settings">
  <h1>Настройки</h1>

  <BotGroup />

  <section class="panel group" aria-labelledby="look-title">
    <h2 id="look-title">Оформление</h2>

    <div class="row">
      <span class="label" id="theme-label">Тема</span>
      <div class="seg" role="group" aria-labelledby="theme-label" use:tip={"look.theme"}>
        {#each THEMES as t (t.id)}
          <button type="button" aria-pressed={look.theme === t.id} onclick={() => set({ theme: t.id })}>{t.name}</button>
        {/each}
      </div>
    </div>

    <div class="row">
      <span class="label" id="accent-label">Акцент</span>
      <div class="swatches" role="group" aria-labelledby="accent-label">
        <button
          type="button"
          class="system"
          aria-pressed={look.accent === "system"}
          onclick={() => set({ accent: "system" })}
          use:tip={"look.accent"}
        >Как в системе</button>
        {#each PRESETS as p (p.hex)}
          <button
            type="button"
            class="swatch"
            style:--c={p.hex}
            aria-label={p.name}
            aria-pressed={look.accent !== "system" && current.toLowerCase() === p.hex.toLowerCase()}
            onclick={() => pickPreset(p.hex)}
          ></button>
        {/each}
        <label class="custom" for="custom-accent">
          <span class="custom-swatch" data-active={look.accent !== "system" && custom !== null} style:--c={custom ?? "transparent"}>
            <svg viewBox="0 0 14 14" aria-hidden="true"><path d="M7 2v10M2 7h10" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" /></svg>
            <input
              type="color"
              id="custom-accent"
              value={custom ?? BRAND}
              aria-label="Свой цвет акцента"
              oninput={(e) => set({ accent: (e.currentTarget as HTMLInputElement).value })}
            />
          </span>
          Свой
        </label>
      </div>
    </div>

    <div class="row">
      <span class="label" id="motion-label">Анимации</span>
      <button
        type="button"
        class="switch"
        role="switch"
        aria-checked={look.animations}
        aria-labelledby="motion-label"
        onclick={() => set({ animations: !look.animations })}
        use:tip={"look.animations"}
      ><span class="track" aria-hidden="true"></span>{look.animations ? "Включены" : "Выключены"}</button>
    </div>

    {#if inApp}
      <div class="row">
        <span class="label" id="frame-label">Рамка окна</span>
        <button
          type="button"
          class="switch"
          role="switch"
          aria-checked={look.frameless}
          aria-labelledby="frame-label"
          onclick={() => set({ frameless: !look.frameless })}
          use:tip={"look.frameless"}
        ><span class="track" aria-hidden="true"></span>{look.frameless ? "Своя" : "Системная"}</button>
      </div>
    {/if}

    {#if saveError}<p class="problem" role="alert">{saveError}</p>{/if}
  </section>
</div>

<style>
  .settings { display: grid; gap: 16px; }
  h1 { font-size: 28px; }
  .group { display: grid; gap: 4px; }
  .group h2 { font-size: 17px; margin-bottom: 8px; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; padding: 12px 0; border-top: 1px solid var(--border); }
  .label { min-width: 96px; font-size: 14px; }
  .problem { color: var(--error); }

  .swatches { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .system {
    border: 1px solid var(--border); background: var(--raised); border-radius: 6px; padding: 4px 10px; min-height: 32px;
    font-size: 13px; color: var(--muted); transition: color .15s var(--ease), border-color .15s var(--ease);
  }
  .system[aria-pressed="true"] { color: var(--text); border-color: var(--text); }
  .swatch {
    width: 28px; height: 28px; border-radius: 50%; border: 2px solid var(--surface); padding: 0;
    box-shadow: 0 0 0 1px var(--border); background: var(--c);
    transition: transform .15s var(--ease), box-shadow .15s var(--ease);
  }
  .swatch:hover { transform: scale(1.08); }
  .swatch[aria-pressed="true"] { box-shadow: 0 0 0 2px var(--text); }

  .custom { display: inline-flex; align-items: center; gap: 6px; font-size: 13px; color: var(--muted); }
  .custom-swatch {
    position: relative; width: 28px; height: 28px; border-radius: 50%;
    border: 1.5px dashed var(--muted); display: grid; place-items: center; color: var(--muted);
    transition: background-color .15s var(--ease), border-color .15s var(--ease), transform .15s var(--ease);
  }
  .custom:hover .custom-swatch { transform: scale(1.08); color: var(--text); border-color: var(--text); }
  .custom-swatch svg { width: 14px; height: 14px; }
  .custom-swatch[data-active="true"] { background: var(--c); border: 2px solid var(--surface); box-shadow: 0 0 0 2px var(--text); }
  .custom-swatch[data-active="true"] svg { display: none; }
  .custom-swatch input { position: absolute; inset: 0; width: 100%; height: 100%; opacity: 0; border: 0; padding: 0; cursor: pointer; }
  .custom:focus-within .custom-swatch { outline: 2px solid var(--accent); outline-offset: 2px; }

  .switch { display: inline-flex; align-items: center; gap: 8px; border: 0; background: none; padding: 4px 0; font-size: 14px; color: var(--muted); min-height: 32px; }
  .track { width: 34px; height: 20px; border-radius: 10px; background: var(--border); position: relative; transition: background-color .15s var(--ease); }
  .track::after {
    content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%;
    background: var(--surface); box-shadow: var(--shadow-knob); transition: transform .18s var(--ease);
  }
  .switch[aria-checked="true"] .track { background: var(--accent); }
  .switch[aria-checked="true"] .track::after { transform: translateX(14px); }
</style>
