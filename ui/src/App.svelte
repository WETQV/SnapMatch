<script lang="ts">
  // Оболочка: навигация (сбоку на ПК, снизу на телефоне) и текущий раздел.
  import { onMount } from "svelte";
  import { fly, fade } from "svelte/transition";
  import { api, inApp, type Status } from "./lib/api";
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
  import Settings from "./lib/Settings.svelte";

  type Section = "home" | "chats" | "models" | "prompt" | "voice" | "mcp" | "secretaries" | "journal" | "settings";
  const SECTIONS: { id: Section; name: string }[] = [
    { id: "home", name: "Главная" },
    { id: "chats", name: "Чаты" },
    { id: "models", name: "Модели" },
    { id: "prompt", name: "Промпт" },
    { id: "voice", name: "Голос" },
    { id: "mcp", name: "MCP" },
    { id: "secretaries", name: "Секретари" },
    { id: "journal", name: "Журнал" },
    { id: "settings", name: "Настройки" },
  ];

  let section = $state<Section>("home");
  let direction = $state(1);
  let status = $state<Status | null>(null);
  let statusError = $state<string | null>(null);

  function go(next: Section): void {
    if (next === section) return;
    direction = SECTIONS.findIndex((s) => s.id === next) > SECTIONS.findIndex((s) => s.id === section) ? 1 : -1;
    section = next;
  }

  onMount(() => {
    let unlisten: (() => void) | undefined;
    api.status().then((s) => (status = s), (e) => (statusError = String(e instanceof Error ? e.message : e)));
    void api.onStatus((s) => {
      status = s;
      statusError = null;
    }).then((u) => (unlisten = u));
    return () => unlisten?.();
  });

  const d = (ms: number) => (motionOn() ? ms : 0);
</script>

<div class="window" class:framed={inApp && look.frameless}>
{#if inApp && look.frameless}<Titlebar />{/if}
<div class="shell">
  <nav class="nav" aria-label="Разделы">
    {#if !(inApp && look.frameless)}<div class="wordmark" aria-label="SnapMatch">Snap<span>Match</span></div>{/if}
    <ul>
      {#each SECTIONS as s (s.id)}
        <li>
          <button type="button" aria-current={section === s.id ? "page" : undefined} onclick={() => go(s.id)}>{s.name}</button>
        </li>
      {/each}
    </ul>
  </nav>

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
        {:else if section === "journal"}
          <Journal />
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
  .content { overflow: auto; padding: 24px max(16px, env(safe-area-inset-right, 0px)) 32px 24px; }
  .page { max-width: 1200px; }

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
    .content { grid-row: 1; padding: 16px max(16px, env(safe-area-inset-right, 0px)) 24px max(16px, env(safe-area-inset-left, 0px)); }
  }
</style>
