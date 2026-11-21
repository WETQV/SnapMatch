<script lang="ts">
  // Настройки → Бот: токен и администраторы.
  import { onMount } from "svelte";
  import { api, inApp, type BotSettings } from "./api";
  import IdList from "./IdList.svelte";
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
      <IdList
        id="admins"
        ids={data.admins}
        labelledby="admins-label"
        empty="Никого. Без администраторов меню /menu в Telegram доступно только пользователям с приоритетом 100 и выше."
        onchange={(list) => setAdmins(list)}
      />
      {#if adminError}<p class="note problem" role="alert">{adminError}</p>{/if}
    </div>
  {/if}
</section>

<style>
  .group { display: grid; gap: 4px; }
  .group h2 { font-size: 17px; margin-bottom: 8px; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; padding: 12px 0; border-top: 1px solid var(--border); }
  .label { min-width: 96px; font-size: 14px; }
  /* Узко: подпись над содержимым, иначе поля и кнопки вылезают за край. */
  @media (max-width: 520px) { .row { flex-direction: column; align-items: stretch; } .label { min-width: 0; } }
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

</style>
