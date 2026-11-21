<script lang="ts">
  // Настройки: Бот, Доступ, Сообщения, Меню в Telegram, Оформление, Данные.
  import { BRAND, PRESETS, applyAccent, isHex } from "./accent";
  import ColorPicker from "./ColorPicker.svelte";
  import { inApp, onPhone } from "./api";
  import { THEMES, apply, look, update } from "./appearance.svelte";
  import BotGroup from "./BotGroup.svelte";
  import SettingsGroups from "./SettingsGroups.svelte";
  import Switch from "./Switch.svelte";
  import { tip } from "./tooltip";

  let saveError = $state<string | null>(null);

  const current = $derived(look.accent === "brand" ? BRAND : look.accent);
  const isPreset = $derived(PRESETS.some((p) => p.hex.toLowerCase() === current.toLowerCase()));
  const custom = $derived(isHex(current) && !isPreset ? current : null);

  async function set(patch: Parameters<typeof update>[0]): Promise<void> {
    saveError = await update(patch);
  }

  let picking = $state(false);
  let pickerRight = $state(false);

  /** Щелчок мимо панели выбора цвета — как «Отмена». */
  function outside(node: HTMLElement) {
    const handler = (e: PointerEvent) => {
      if (picking && !node.contains(e.target as Node)) {
        picking = false;
        apply();
      }
    };
    document.addEventListener("pointerdown", handler, true);
    return { destroy: () => document.removeEventListener("pointerdown", handler, true) };
  }

  function pickPreset(hex: string): void {
    void set({ accent: hex === BRAND ? "brand" : hex });
  }
</script>

<div class="settings">
  <h1>Настройки</h1>

  <BotGroup />
  <SettingsGroups part="main" />

  <section class="panel group" aria-labelledby="look-title">
    <h2 id="look-title">Оформление</h2>

    <!-- Короткие настройки — ячейками в одну строку (DESIGN.md). -->
    <div class="cells row-cells">
      <div class="cell wide">
        <span class="label" id="theme-label">Тема</span>
        <div class="seg" role="group" aria-labelledby="theme-label" use:tip={"look.theme"}>
          {#each THEMES as t (t.id)}
            <button type="button" aria-pressed={look.theme === t.id} onclick={() => set({ theme: t.id })}>{t.name}</button>
          {/each}
        </div>
      </div>
      <div class="cell" use:tip={"look.animations"}>
        <span class="label" id="motion-label">Анимации</span>
        <Switch checked={look.animations} labelledby="motion-label" on="Включены" off="Выключены" onchange={(v) => set({ animations: v })} />
      </div>
      {#if inApp && !onPhone}
        <div class="cell" use:tip={"look.frameless"}>
          <span class="label" id="frame-label">Рамка окна</span>
          <Switch checked={look.frameless} labelledby="frame-label" on="Своя" off="Системная" onchange={(v) => set({ frameless: v })} />
        </div>
      {/if}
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
        <div class="custom-wrap" use:outside>
          <button
            type="button"
            class="custom"
            aria-haspopup="dialog"
            aria-expanded={picking}
            aria-label="Свой цвет акцента"
            onclick={(e) => {
              // Палитра 272px: если справа от кнопки не помещается, раскрываем влево.
              const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
              pickerRight = r.left + 280 > window.innerWidth - 8;
              picking = !picking;
            }}
          >
            <span class="custom-swatch" data-active={look.accent !== "system" && custom !== null} style:--c={custom ?? "transparent"}>
              <svg viewBox="0 0 14 14" aria-hidden="true"><path d="M7 2v10M2 7h10" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" /></svg>
            </span>
            Свой
          </button>
          {#if picking}
            <div class="picker-pop" class:right={pickerRight}>
              <ColorPicker
                value={custom ?? current}
                onpreview={(hex) => applyAccent(hex)}
                oncommit={(hex) => {
                  picking = false;
                  void set({ accent: hex });
                }}
                oncancel={() => {
                  picking = false;
                  apply();
                }}
              />
            </div>
          {/if}
        </div>
      </div>
    </div>

    {#if saveError}<p class="problem" role="alert">{saveError}</p>{/if}
  </section>
  <SettingsGroups part="data" />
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

  .custom { display: inline-flex; align-items: center; gap: 6px; border: 0; background: none; padding: 0; font: inherit; font-size: 13px; color: var(--muted); }
  .custom-swatch {
    position: relative; width: 28px; height: 28px; border-radius: 50%;
    border: 1.5px dashed var(--muted); display: grid; place-items: center; color: var(--muted);
    transition: background-color .15s var(--ease), border-color .15s var(--ease), transform .15s var(--ease);
  }
  .custom:hover .custom-swatch { transform: scale(1.08); color: var(--text); border-color: var(--text); }
  .custom-swatch svg { width: 14px; height: 14px; }
  .custom-swatch[data-active="true"] { background: var(--c); border: 2px solid var(--surface); box-shadow: 0 0 0 2px var(--text); }
  .custom-swatch[data-active="true"] svg { display: none; }
  .custom:focus-visible { outline: none; }
  .custom:focus-visible .custom-swatch { outline: 2px solid var(--accent); outline-offset: 2px; }
  .custom-wrap { position: relative; }
  .picker-pop { position: absolute; left: 0; top: calc(100% + 8px); z-index: 45; }
  .picker-pop.right { left: auto; right: 0; }

</style>
