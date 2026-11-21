<script lang="ts">
  // Своя рамка окна: название слева, кнопки окна справа. Пустое место полосы
  // перетаскивает окно, двойной щелчок разворачивает (data-tauri-drag-region).
  import { onMount, type Snippet } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { tip } from "./tooltip";

  /** Своё содержимое перед кнопками окна (на узком окне — кнопка «Меню»). */
  let { extra }: { extra?: Snippet } = $props();

  const win = getCurrentWindow();
  let maximized = $state(false);

  onMount(() => {
    let unlisten: (() => void) | undefined;
    const sync = async () => {
      maximized = await win.isMaximized();
    };
    void sync();
    void win.onResized(sync).then((u) => (unlisten = u));
    return () => unlisten?.();
  });
</script>

<header class="bar" data-tauri-drag-region>
  <div class="wordmark" data-tauri-drag-region aria-label="SnapMatch">Snap<span data-tauri-drag-region>Match</span></div>
  <div class="controls">
    {#if extra}<div class="extra">{@render extra()}</div>{/if}
    <button type="button" aria-label="Свернуть" onclick={() => win.minimize()} use:tip={"window.minimize"}>
      <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 6h7" /></svg>
    </button>
    <button
      type="button"
      aria-label={maximized ? "Восстановить" : "Развернуть"}
      onclick={() => win.toggleMaximize()}
      use:tip={"window.maximize"}
    >
      {#if maximized}
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4 2.5h5.5V8M2.5 4h5.5v5.5H2.5z" /></svg>
      {:else}
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 2.5h7v7h-7z" /></svg>
      {/if}
    </button>
    <button type="button" class="close" aria-label="Закрыть" onclick={() => win.close()} use:tip={"window.close"}>
      <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" /></svg>
    </button>
  </div>
</header>

<style>
  .bar {
    height: 44px; display: flex; align-items: center; justify-content: space-between; gap: 16px;
    padding-inline: 16px 8px; background: var(--bg); border-bottom: 1px solid var(--border);
    user-select: none; -webkit-user-select: none;
  }
  .wordmark { font-size: 16px; font-weight: 600; letter-spacing: -0.02em; cursor: default; }
  .wordmark span { color: var(--accent); }
  .controls { display: flex; align-items: center; gap: 4px; }
  .extra { margin-right: 8px; display: flex; }
  .controls button {
    width: 36px; height: 28px; display: grid; place-items: center; border: 0; border-radius: 6px;
    background: transparent; color: var(--muted);
    transition: background-color .15s var(--ease), color .15s var(--ease);
  }
  .controls button:hover { background: var(--raised); color: var(--text); }
  .controls button.close:hover { background: var(--error); color: var(--on-error); }
  .controls button:active { transform: scale(.96); }
  svg { width: 12px; height: 12px; fill: none; stroke: currentColor; stroke-width: 1.3; stroke-linecap: round; stroke-linejoin: round; }
</style>
