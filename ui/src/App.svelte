<script lang="ts">
  // Оболочка: навигация (сбоку на ПК, снизу на телефоне) и текущий раздел.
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
  /** На телефоне внизу только эти; остальные и «Справка» — в «Ещё». */
  const MAIN: Section[] = ["home", "chats", "models", "settings"];
  const MORE: { id: Section; name: string }[] = [
    ...SECTIONS.filter((s) => !MAIN.includes(s.id)),
    { id: "help", name: "Справка" },
  ];

  let narrow = $state(false);
  let moreOpen = $state(false);

  let section = $state<Section>("home");
  let direction = $state(1);
  let status = $state<Status | null>(null);
  let statusError = $state<string | null>(null);

  function go(next: Section): void {
    moreOpen = false;
    if (next === section) return;
    direction = SECTIONS.findIndex((s) => s.id === next) > SECTIONS.findIndex((s) => s.id === section) ? 1 : -1;
    section = next;
  }

  onMount(() => {
    const mq = matchMedia("(max-width: 760px)");
    const sync = () => {
      narrow = mq.matches;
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

  const inMore = $derived(MORE.some((m) => m.id === section));

  /** Открытое «Ещё» сразу принимает фокус клавиатуры. */
  function focusFirst(node: HTMLElement) {
    node.querySelector<HTMLElement>("button")?.focus();
  }

  const d = (ms: number) => (motionOn() ? ms : 0);
</script>

<div class="window" class:framed={inApp && !onPhone && look.frameless}>
{#if inApp && !onPhone && look.frameless}<Titlebar />{/if}
<div class="shell">
  <nav class="nav" aria-label="Разделы">
    {#if !(inApp && !onPhone && look.frameless)}<div class="wordmark" aria-label="SnapMatch">Snap<span>Match</span></div>{/if}
    <ul>
      {#each narrow ? SECTIONS.filter((s) => MAIN.includes(s.id)) : SECTIONS as s (s.id)}
        <li>
          <button type="button" aria-current={section === s.id ? "page" : undefined} onclick={() => go(s.id)}>{s.name}</button>
        </li>
      {/each}
      {#if narrow}
        <li>
          <button type="button" aria-expanded={moreOpen} aria-current={inMore ? "page" : undefined} onclick={() => (moreOpen = !moreOpen)}>Ещё</button>
        </li>
      {/if}
    </ul>
  </nav>

  {#if narrow && moreOpen}
    <!-- Подложка закрывает «Ещё» касанием мимо; с клавиатуры — Esc. -->
    <div class="scrim" role="presentation" onclick={() => (moreOpen = false)} transition:fade={{ duration: d(120) }}></div>
    <div class="more" use:focusFirst role="dialog" aria-label="Ещё разделы" tabindex="-1" onkeydown={(e) => e.key === "Escape" && (moreOpen = false)} transition:fly={{ y: 16, duration: d(180) }}>
      {#each MORE as m (m.id)}
        <button type="button" aria-current={section === m.id ? "page" : undefined} onclick={() => go(m.id)}>{m.name}</button>
      {/each}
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
  .window.framed { grid-template-rows: auto minmax(0, 1fr); }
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
  .page { flex: 1 0 auto; display: flex; flex-direction: column; padding-bottom: 24px; }
  /* Раздел «на всю высоту» (списки со своей прокруткой) зажат окном; остальные растут и прокручиваются целиком. */
  @media (min-width: 901px) { .page:has(> :global(.screen.fit)) { flex: 1 1 0; min-height: 0; } }

  /* Телефон: навигация снизу, крупные цели касания. */
  @media (max-width: 760px) {
    .shell { grid-template-columns: 1fr; grid-template-rows: minmax(0, 1fr) auto; }
    .nav {
      grid-row: 2; flex-direction: row; align-items: center; gap: 0; padding: 4px 8px;
      padding-bottom: max(4px, env(safe-area-inset-bottom, 0px));
      border-right: 0; border-top: 1px solid var(--border); background: var(--surface);
    }
    .wordmark { display: none; }
    .nav ul { grid-auto-flow: column; grid-auto-columns: 1fr; width: 100%; }
    .nav button { text-align: center; }
    .content { grid-row: 1; padding: 16px max(16px, env(safe-area-inset-right, 0px)) 0 max(16px, env(safe-area-inset-left, 0px)); }
  }
  .scrim { position: fixed; inset: 0; z-index: 30; background: var(--scrim); }
  .more {
    position: fixed; z-index: 31; left: 8px; right: 8px; bottom: calc(64px + env(safe-area-inset-bottom, 0px));
    display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 4px; padding: 8px; outline: none;
    background: var(--surface); border: 1px solid var(--border); box-shadow: var(--shadow-tip);
    border-radius: var(--r-bubble) var(--r-bubble) var(--r-tail) var(--r-bubble);
  }
  .more button {
    min-height: 48px; border: 0; border-radius: var(--r-panel); background: none; color: var(--text); font-size: 15px; text-align: left; padding: 8px 14px;
  }
  .more button:hover, .more button[aria-current="page"] { background: var(--raised); }
</style>
