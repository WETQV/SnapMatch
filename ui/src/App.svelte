<script lang="ts">
  // Оболочка: навигация (сбоку на широком окне, меню-шторка справа на узком и телефоне) и текущий раздел.
  import { onMount } from "svelte";
  import { fly, fade } from "svelte/transition";
  import { api, inApp, onPhone, type Status } from "./lib/api";
  import { look, motionOn } from "./lib/appearance.svelte";
  import Titlebar from "./lib/Titlebar.svelte";
  import { fadeScroll } from "./lib/fade";
  import Chats from "./lib/Chats.svelte";
  import Home from "./lib/Home.svelte";
  import Models from "./lib/Models.svelte";
  import Prompt from "./lib/Prompt.svelte";
  import Voice from "./lib/Voice.svelte";
  import Mcp from "./lib/Mcp.svelte";
  import Secretaries from "./lib/Secretaries.svelte";
  import Journal from "./lib/Journal.svelte";
  import Stats from "./lib/Stats.svelte";
  import Settings from "./lib/Settings.svelte";
  import Help from "./lib/Help.svelte";

  type Section = "home" | "chats" | "models" | "prompt" | "voice" | "mcp" | "secretaries" | "stats" | "journal" | "settings" | "help";
  const SECTIONS: { id: Section; name: string }[] = [
    { id: "home", name: "Главная" },
    { id: "chats", name: "Чаты" },
    { id: "models", name: "Модели" },
    { id: "prompt", name: "Промпт" },
    { id: "voice", name: "Голос" },
    { id: "mcp", name: "MCP" },
    { id: "secretaries", name: "Секретари" },
    { id: "stats", name: "Статистика" },
    { id: "journal", name: "Журнал" },
    { id: "settings", name: "Настройки" },
  ];
  /** В меню-шторке: все разделы и «Справка» (на узком окне подсказки при наведении не работают). */
  const MENU: { id: Section; name: string }[] = [...SECTIONS, { id: "help", name: "Справка" }];

  let narrow = $state(false);
  let menuOpen = $state(false);
  let trigger = $state<HTMLButtonElement | null>(null);

  let section = $state<Section>("home");
  let direction = $state(1);
  let status = $state<Status | null>(null);
  let statusError = $state<string | null>(null);

  function go(next: Section): void {
    menuOpen = false;
    if (next === section) return;
    direction = SECTIONS.findIndex((s) => s.id === next) > SECTIONS.findIndex((s) => s.id === section) ? 1 : -1;
    section = next;
  }

  onMount(() => {
    const mq = matchMedia("(max-width: 760px)");
    const sync = () => {
      narrow = mq.matches;
      if (!narrow) menuOpen = false;
      if (!narrow && section === "help") section = "home";
    };
    sync();
    mq.addEventListener("change", sync);
    let unlisten: (() => void) | undefined;
    api.status().then((s) => (status = s), (e) => (statusError = String(e instanceof Error ? e.message : e)));
    void api.onStatus((s) => {
      status = s;
      statusError = null;
    }).then((u) => (unlisten = u));
    return () => {
      unlisten?.();
      mq.removeEventListener("change", sync);
    };
  });

  /** Открытая шторка: фокус на текущем разделе, Esc закрывает, после закрытия фокус — на кнопку «Меню». */
  function drawer(node: HTMLElement) {
    requestAnimationFrame(() =>
      (node.querySelector<HTMLElement>("[aria-current='page']") ?? node.querySelector<HTMLElement>("button"))?.focus({ preventScroll: true }),
    );
    const esc = (e: KeyboardEvent) => e.key === "Escape" && (menuOpen = false);
    window.addEventListener("keydown", esc);
    const back = trigger;
    return {
      destroy() {
        window.removeEventListener("keydown", esc);
        back?.focus({ preventScroll: true });
      },
    };
  }

  const framed = $derived(inApp && !onPhone && look.frameless);

  const d = (ms: number) => (motionOn() ? ms : 0);
</script>

{#snippet menuButton(compact: boolean)}
  <button
    type="button"
    class="menu-trigger"
    class:compact
    bind:this={trigger}
    aria-expanded={menuOpen}
    aria-controls="app-menu"
    onclick={() => (menuOpen = true)}
  >
    <span>Меню</span>
    <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h10" /></svg>
  </button>
{/snippet}

{#snippet compactMenu()}{@render menuButton(true)}{/snippet}

<div class="window" class:topped={framed || narrow}>
{#if framed}
  {#if narrow}<Titlebar extra={compactMenu} />{:else}<Titlebar />{/if}
{:else if narrow}
  <header class="topbar">
    <div class="wordmark" aria-label="SnapMatch">Snap<span>Match</span></div>
    {@render menuButton(false)}
  </header>
{/if}
<div class="shell">
  {#if !narrow}
    <nav class="nav" aria-label="Разделы">
      {#if !framed}<div class="wordmark" aria-label="SnapMatch">Snap<span>Match</span></div>{/if}
      <ul>
        {#each SECTIONS as s (s.id)}
          <li>
            <button type="button" aria-current={section === s.id ? "page" : undefined} onclick={() => go(s.id)}>{s.name}</button>
          </li>
        {/each}
      </ul>
    </nav>
  {/if}

  {#if narrow && menuOpen}
    <div class="drawer" transition:fade={{ duration: d(200) }}>
      <!-- Подложка закрывает меню касанием мимо; с клавиатуры — Esc. -->
      <div class="backdrop" role="presentation" onclick={() => (menuOpen = false)}></div>
      <div id="app-menu" class="panel" role="dialog" aria-modal="true" aria-label="Меню" use:drawer transition:fly={{ x: 360, duration: d(280), opacity: 1 }}>
        <div class="panel-head">
          <div class="wordmark" aria-hidden="true">Snap<span>Match</span></div>
          <button type="button" class="close" aria-label="Закрыть меню" onclick={() => (menuOpen = false)}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
          </button>
        </div>
        <nav aria-label="Разделы">
          <ul class="menu" use:fadeScroll>
            {#each MENU as m (m.id)}
              <li>
                <button type="button" aria-current={section === m.id ? "page" : undefined} onclick={() => go(m.id)}>
                  {m.name}{#if section === m.id}<span class="here">вы здесь</span>{/if}
                </button>
              </li>
            {/each}
          </ul>
        </nav>
      </div>
    </div>
  {/if}

  <main class="content" use:fadeScroll>
    {#key section}
      <div class="page" in:fly={{ x: 8 * direction, duration: d(180), delay: d(60) }} out:fade={{ duration: d(60) }}>
        {#if section === "home"}
          <Home {status} {statusError} onOpen={(s) => go(s)} />
        {:else if section === "chats"}
          <Chats />
        {:else if section === "models"}
          <Models />
        {:else if section === "prompt"}
          <Prompt />
        {:else if section === "voice"}
          <Voice />
        {:else if section === "mcp"}
          <Mcp />
        {:else if section === "secretaries"}
          <Secretaries />
        {:else if section === "stats"}
          <Stats />
        {:else if section === "journal"}
          <Journal />
        {:else if section === "help"}
          <Help />
        {:else}
          <Settings />
        {/if}
      </div>
    {/key}
  </main>
</div>
</div>

<style>
  .window { height: 100%; display: grid; grid-template-rows: minmax(0, 1fr); }
  .window.topped { grid-template-rows: auto minmax(0, 1fr); }
  .shell { min-height: 0; display: grid; grid-template-columns: 220px minmax(0, 1fr); }
  .nav { border-right: 1px solid var(--border); padding: 20px 12px; display: flex; flex-direction: column; gap: 24px; background: var(--bg); }
  .wordmark { font-size: 20px; font-weight: 600; letter-spacing: -0.02em; padding-inline: 12px; }
  .wordmark span { color: var(--accent); }
  .nav ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
  .nav button {
    width: 100%; text-align: left; border: 0; background: transparent; color: var(--muted);
    padding: 10px 12px; border-radius: var(--r-panel); font-size: 14px; min-height: 44px;
    transition: background-color .15s var(--ease), color .15s var(--ease);
  }
  .nav button:hover { color: var(--text); background: var(--raised); }
  .nav button[aria-current="page"] { color: var(--text); background: var(--raised); font-weight: 500; }
  .content { overflow: auto; display: flex; flex-direction: column; padding: 24px max(16px, env(safe-area-inset-right, 0px)) 0 24px; }
  /* Раздел занимает всё окно: по ширине и по высоте (DESIGN.md). */
  /* Отступ снизу — у страницы, а не у прокручиваемого блока: WebKit теряет padding-bottom у overflow-контейнера. */
  .page { flex: 1 0 auto; display: flex; flex-direction: column; padding-bottom: max(24px, env(safe-area-inset-bottom, 0px)); }
  /* Раздел «на всю высоту» (списки со своей прокруткой) зажат окном; остальные растут и прокручиваются целиком. */
  @media (min-width: 901px) { .page:has(> :global(.screen.fit)) { flex: 1 1 0; min-height: 0; } }

  /* Узкое окно и телефон: одна шапка сверху (название и «Меню»), разделы — в шторке справа. */
  @media (max-width: 760px) {
    .shell { grid-template-columns: minmax(0, 1fr); }
    .content { padding: 16px max(16px, env(safe-area-inset-right, 0px)) 0 max(16px, env(safe-area-inset-left, 0px)); }
  }
  .topbar {
    display: flex; align-items: center; justify-content: space-between; gap: 12px; min-height: 60px;
    padding: calc(8px + env(safe-area-inset-top, 0px)) max(12px, env(safe-area-inset-right, 0px)) 8px max(16px, env(safe-area-inset-left, 0px));
    border-bottom: 1px solid var(--border); background: var(--bg);
  }
  .topbar .wordmark { padding: 0; }

  .menu-trigger {
    display: inline-flex; align-items: center; gap: 8px; min-height: 44px; padding: 0 12px 0 16px;
    border: 1px solid var(--border); border-radius: var(--r-panel); background: var(--surface); color: var(--text);
    font-size: 14px; font-weight: 500;
    transition: border-color .15s var(--ease), background-color .15s var(--ease);
  }
  .menu-trigger:hover, .menu-trigger[aria-expanded="true"] { border-color: var(--accent); }
  .menu-trigger:active { transform: translateY(1px); }
  .menu-trigger svg { width: 20px; height: 20px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; }
  /* В своей рамке окна: ниже, под кнопки окна. */
  .menu-trigger.compact { min-height: 30px; padding: 0 8px 0 12px; font-size: 13px; }
  .menu-trigger.compact svg { width: 16px; height: 16px; }

  .drawer { position: fixed; inset: 0; z-index: 50; overflow: hidden; }
  .backdrop { position: absolute; inset: 0; background: var(--scrim); }
  .panel {
    position: absolute; inset-block: 0; right: 0; width: min(320px, 86vw); display: flex; flex-direction: column; gap: 8px;
    padding: calc(12px + env(safe-area-inset-top, 0px)) 12px calc(16px + env(safe-area-inset-bottom, 0px));
    background: var(--surface); border-left: 1px solid var(--border); box-shadow: var(--shadow-tip);
    border-radius: var(--r-bubble) 0 0 var(--r-bubble); outline: none;
  }
  .panel-head {
    display: flex; align-items: center; justify-content: space-between; gap: 12px;
    padding: 0 0 12px 12px; border-bottom: 1px solid var(--border);
  }
  .panel-head .wordmark { padding: 0; }
  .close {
    width: 44px; height: 44px; display: grid; place-items: center; border: 0; border-radius: var(--r-panel);
    background: none; color: var(--muted); transition: background-color .15s var(--ease), color .15s var(--ease);
  }
  .close:hover { background: var(--raised); color: var(--text); }
  .close svg { width: 22px; height: 22px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; }
  .panel nav { min-height: 0; display: flex; flex-direction: column; }
  .menu { list-style: none; margin: 0; padding: 4px 0 0; display: grid; align-content: start; gap: 2px; overflow-y: auto; overscroll-behavior: contain; }
  .menu button {
    width: 100%; min-height: 48px; display: flex; align-items: center; gap: 12px; padding: 0 12px;
    border: 0; border-radius: var(--r-panel); background: none; color: var(--text); font-size: 15px; font-weight: 500; text-align: left;
    transition: background-color .15s var(--ease), color .15s var(--ease);
  }
  .menu button:hover { background: var(--raised); }
  /* Открытый раздел: тихо, цветом текста и подписью «вы здесь», без заливки. */
  .menu button[aria-current="page"] { color: var(--accent); }
  .here { margin-left: auto; font-size: 12px; font-weight: 400; color: var(--muted); white-space: nowrap; }
  @media (prefers-reduced-motion: reduce) { .menu-trigger:active { transform: none; } }
</style>
