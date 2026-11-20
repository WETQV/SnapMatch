<script lang="ts">
  // Настройки → Бот: токен и администраторы.
  import { onMount } from "svelte";
  import { api, inApp, type BotSettings } from "./api";
  import { tip } from "./tooltip";

  let data = $state<BotSettings | null>(null);
  let loadError = $state<string | null>(null);

  let editing = $state(false);
  let token = $state("");
  let reveal = $state(false);
  let checking = $state(false);
  let checked = $state<{ ok: boolean; text: string } | null>(null);
  let saving = $state(false);
  let saved = $state<string | null>(null);

  let newAdmin = $state("");
  let adminError = $state<string | null>(null);

  const msg = (e: unknown) => String(e instanceof Error ? e.message : e);

  onMount(async () => {
    if (!inApp) return;
    try {
      data = await api.botSettings();
    } catch (e) {
      loadError = msg(e);
    }
  });

  function startEdit(): void {
    editing = true;
    token = "";
    checked = null;
    saved = null;
  }

  async function check(): Promise<void> {
    checking = true;
    checked = null;
    try {
      checked = { ok: true, text: `Это ${await api.checkToken(token)}` };
    } catch (e) {
      checked = { ok: false, text: msg(e) };
    } finally {
      checking = false;
    }
  }

  async function save(): Promise<void> {
    saving = true;
    try {
      data = await api.saveToken(token);
      editing = false;
      token = "";
      saved = data.running ? "Токен сохранён. Перезапусти бота на главной, чтобы он заработал." : "Токен сохранён.";
    } catch (e) {
      checked = { ok: false, text: msg(e) };
    } finally {
      saving = false;
    }
  }

  async function setAdmins(list: number[]): Promise<void> {
    adminError = null;
    try {
      data = await api.setAdmins(list);
    } catch (e) {
      adminError = msg(e);
    }
  }

  function addAdmin(event: SubmitEvent): void {
    event.preventDefault();
    const id = Number(newAdmin.trim());
    if (!Number.isSafeInteger(id) || id <= 0) {
      adminError = "Нужен числовой Telegram ID, например 123456789.";
      return;
    }
    newAdmin = "";
    void setAdmins([...(data?.admins ?? []), id]);
  }
</script>

<section class="panel group" aria-labelledby="bot-title">
  <h2 id="bot-title">Бот</h2>

  {#if !inApp}
    <p class="muted">Настройки бота доступны в окне SnapMatch.</p>
  {:else if loadError}
    <p class="problem">Не удалось прочитать настройки: {loadError}</p>
  {:else if !data}
    <p class="muted">Загружаю…</p>
  {:else}
    <div class="row">
      <span class="label" id="token-label">Токен</span>
      {#if !editing}
        <span class="value" use:tip={"bot.token"}>
          {#if data.token_masked}<span class="mono">{data.token_masked}</span>{:else}<span class="muted">не задан</span>{/if}
        </span>
        <button type="button" class="btn small" class:primary={!data.token_masked} onclick={startEdit}>
          {data.token_masked ? "Заменить" : "Указать токен"}
        </button>
        {#if saved}<p class="note ok" role="status">{saved}</p>{/if}
      {:else}
        <form class="token-form" onsubmit={(e) => { e.preventDefault(); void save(); }}>
          <span class="field">
            <input
              id="token-input"
              type={reveal ? "text" : "password"}
              autocomplete="off"
              spellcheck="false"
              placeholder="123456789:AAE…"
              aria-labelledby="token-label"
              bind:value={token}
              oninput={() => (checked = null)}
            />
            <button type="button" class="reveal" onclick={() => (reveal = !reveal)} aria-pressed={reveal}>
              {reveal ? "Скрыть" : "Показать"}
            </button>
          </span>
          <button type="button" class="btn small" disabled={!token.trim() || checking} onclick={check} use:tip={"bot.check"}>
            {checking ? "Проверяю…" : "Проверить"}
          </button>
          <button type="submit" class="btn small primary" disabled={!token.trim() || saving}>Сохранить</button>
          <button type="button" class="btn small" onclick={() => (editing = false)}>Отмена</button>
          {#if checked}<p class="note" class:ok={checked.ok} class:problem={!checked.ok} role="status">{checked.text}</p>{/if}
        </form>
      {/if}
    </div>

    <div class="row">
      <span class="label" id="admins-label" use:tip={"bot.admins"}>Администраторы</span>
      <ul class="chips" aria-labelledby="admins-label">
        {#each data.admins as id (id)}
          <li class="chip">
            <span class="mono">{id}</span>
            <button type="button" aria-label={`Убрать администратора ${id}`} onclick={() => setAdmins(data!.admins.filter((x) => x !== id))}>
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" /></svg>
            </button>
          </li>
        {:else}
          <li class="muted empty">Никого. Без администраторов меню /menu в Telegram доступно только пользователям с приоритетом 100 и выше.</li>
        {/each}
      </ul>
      <form class="add" onsubmit={addAdmin}>
        <label class="sr-only" for="admin-input">Telegram ID нового администратора</label>
        <input id="admin-input" inputmode="numeric" placeholder="Telegram ID" bind:value={newAdmin} />
        <button type="submit" class="btn small" disabled={!newAdmin.trim()}>Добавить</button>
      </form>
      {#if adminError}<p class="note problem" role="alert">{adminError}</p>{/if}
    </div>
  {/if}
</section>

<style>
  .group { display: grid; gap: 4px; }
  .group h2 { font-size: 17px; margin-bottom: 8px; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; padding: 12px 0; border-top: 1px solid var(--border); }
  .label { min-width: 96px; font-size: 14px; }
  .value { min-width: 0; }
  .note { flex-basis: 100%; font-size: 13px; }
  .ok { color: var(--ok); }
  .problem { color: var(--error); }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; }

  .token-form { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; flex: 1; min-width: 0; }
  .field {
    display: inline-flex; align-items: center; flex: 1 1 280px; min-width: 0; min-height: 36px;
    border: 1px solid var(--border); border-radius: var(--r-panel); background: var(--bg);
    transition: border-color .15s var(--ease);
  }
  .field:focus-within { border-color: var(--accent); }
  .field input { flex: 1; min-width: 0; border: 0; background: transparent; padding: 6px 12px; font-family: var(--font-mono); font-size: 13px; outline: none; }
  .reveal { border: 0; background: none; color: var(--muted); font-size: 12px; padding: 6px 12px; }
  .reveal:hover { color: var(--text); }

  .chips { list-style: none; margin: 0; padding: 0; display: flex; flex-wrap: wrap; gap: 8px; flex: 1; min-width: 0; }
  .chip { display: inline-flex; align-items: center; gap: 4px; padding: 2px 4px 2px 10px; border-radius: 6px; background: var(--raised); }
  .chip button { width: 24px; height: 24px; display: grid; place-items: center; border: 0; border-radius: 4px; background: none; color: var(--muted); }
  .chip button:hover { color: var(--error); background: var(--bg); }
  .chip svg { width: 10px; height: 10px; fill: none; stroke: currentColor; stroke-width: 1.4; stroke-linecap: round; }
  .empty { font-size: 13px; }
  .add { display: flex; gap: 8px; }
  .add input {
    width: 140px; min-height: 36px; padding: 6px 12px; border: 1px solid var(--border); border-radius: var(--r-panel);
    background: var(--bg); font-family: var(--font-mono); font-size: 13px; outline: none;
  }
  .add input:focus { border-color: var(--accent); }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
