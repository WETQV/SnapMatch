<script lang="ts">
  // Группы настроек: Доступ, Сообщения, Меню в Telegram (part="main") и Данные (part="data").
  import { onMount } from "svelte";
  import { api, inApp, type AppSettings } from "./api";
  import IdList from "./IdList.svelte";
  import Switch from "./Switch.svelte";
  import { tip } from "./tooltip";
  import UnitField from "./UnitField.svelte";

  let { part }: { part: "main" | "data" } = $props();

  const MODES = [
    { id: "all", name: "Всем" },
    { id: "allowlist", name: "Только из списка" },
    { id: "denylist", name: "Всем, кроме списка" },
    { id: "off", name: "Никаким" },
  ] as const;

  let s = $state<AppSettings | null>(null);
  let error = $state<string | null>(null);
  let menuTtl = $state(300);
  let summaries = $state(5);
  let docKb = $state(2048);
  let docChars = $state(20000);

  onMount(async () => {
    if (!inApp) return;
    try {
      take(await api.appSettings());
    } catch (e) {
      error = String(e instanceof Error ? e.message : e);
    }
  });

  function take(v: AppSettings): void {
    s = v;
    menuTtl = v.menu.delete_menu_after_seconds;
    summaries = v.messages.max_summaries_in_prompt;
    docKb = v.messages.documents_max_kb;
    docChars = v.messages.documents_max_chars;
  }

  async function set(key: string, value: unknown): Promise<void> {
    error = null;
    try {
      take(await api.setSetting(key, value));
    } catch (e) {
      error = String(e instanceof Error ? e.message : e);
    }
  }

  function copy(text: string): void {
    navigator.clipboard?.writeText(text).catch(() => {});
  }
</script>

{#if inApp && s}
  {#if part === "main"}
    <section class="panel group" aria-labelledby="acc-title">
      <h2 id="acc-title">Доступ</h2>
      <div class="cells row-cells">
        <div class="cell" use:tip={"access.bots"}>
          <span class="label" id="acc-bots">Другим ботам</span>
          <Switch checked={s.access.accept_bot_messages} labelledby="acc-bots" on="Отвечать" off="Не отвечать" onchange={(v) => set("accept_bot_messages", v)} />
        </div>
        {#if s.access.accept_bot_messages}
          <div class="cell wide">
            <span class="label" id="acc-mode">Каким</span>
            <div class="seg" role="group" aria-labelledby="acc-mode">
              {#each MODES as m (m.id)}
                <button type="button" aria-pressed={s.access.mode === m.id} onclick={() => set("access.mode", m.id)}>{m.name}</button>
              {/each}
            </div>
          </div>
        {/if}
      </div>
      {#if s.access.accept_bot_messages && (s.access.mode === "allowlist" || s.access.mode === "denylist")}
        <div class="row">
          <span class="label" id="acc-list">{s.access.mode === "allowlist" ? "Разрешённые боты" : "Запрещённые боты"}</span>
          <IdList
            id="acc-ids"
            ids={s.access.mode === "allowlist" ? s.access.allow_bot_ids : s.access.deny_bot_ids}
            labelledby="acc-list"
            placeholder="ID бота"
            empty={s.access.mode === "allowlist" ? "Список пуст: ни один бот не получит ответа." : "Список пуст: отвечаем всем ботам."}
            onchange={(ids) => set(s?.access.mode === "allowlist" ? "access.allow" : "access.deny", ids)}
          />
        </div>
        <div class="cells row-cells">
          <span class="label">Правило действует</span>
          <div class="cell">
            <span class="label" id="acc-p">В личке</span>
            <Switch checked={s.access.apply_in_private} labelledby="acc-p" on="Да" off="Нет" onchange={(v) => set("access.private", v)} />
          </div>
          <div class="cell">
            <span class="label" id="acc-g">В группах</span>
            <Switch checked={s.access.apply_in_groups} labelledby="acc-g" on="Да" off="Нет" onchange={(v) => set("access.groups", v)} />
          </div>
          <div class="cell">
            <span class="label" id="acc-s">У секретаря</span>
            <Switch checked={s.access.apply_in_secretary} labelledby="acc-s" on="Да" off="Нет" onchange={(v) => set("access.secretary", v)} />
          </div>
        </div>
      {/if}
    </section>

    <section class="panel group" aria-labelledby="msg-title">
      <h2 id="msg-title">Сообщения</h2>
      <div class="cells row-cells">
        <div class="cell" use:tip={"msg.format"}>
          <span class="label" id="msg-fmt">Форматирование</span>
          <Switch checked={s.messages.format_markdown || s.messages.format_html} labelledby="msg-fmt" on="Есть" off="Простой текст" onchange={async (v) => { await set("format_markdown", v); await set("format_html", v); }} />
        </div>
        <div class="cell" use:tip={"msg.stream"}>
          <span class="label" id="msg-stream">По мере генерации</span>
          <Switch checked={s.messages.stream_mode} labelledby="msg-stream" on="Да" off="Целиком" onchange={(v) => set("stream_mode", v)} />
        </div>
        <div class="cell" use:tip={"msg.notify"}>
          <span class="label" id="msg-notify">Служебные уведомления</span>
          <Switch checked={s.messages.chat_system_notifications} labelledby="msg-notify" on="Показывать" off="Скрывать" onchange={(v) => set("chat_system_notifications", v)} />
        </div>
      </div>
      <div class="cells row-cells">
        <div class="cell" use:tip={"msg.rich"}>
          <span class="label" id="msg-rich">Rich Messages</span>
          <Switch checked={s.messages.rich_enabled} labelledby="msg-rich" on="Включены" off="Выключены" onchange={(v) => set("rich.enabled", v)} />
        </div>
        {#if s.messages.rich_enabled}
          <div class="cell">
            <span class="label" id="msg-fb">Если Telegram не примет</span>
            <Switch checked={s.messages.rich_fallback} labelledby="msg-fb" on="Обычным сообщением" off="Не отправлять" onchange={(v) => set("rich.fallback", v)} />
          </div>
        {/if}
      </div>
      <div class="cells row-cells">
        <div class="cell" use:tip={"msg.summary"}>
          <span class="label" id="msg-sum">Сводки истории в группах</span>
          <Switch checked={s.messages.history_summary_enabled} labelledby="msg-sum" on="Делать" off="Нет" onchange={(v) => set("history_summary_enabled", v)} />
        </div>
        {#if s.messages.history_summary_enabled}
          <div class="cell">
            <label class="label" for="msg-sum-n">В промпт до</label>
            <UnitField id="msg-sum-n" bind:value={summaries} unit="сводок" min={1} max={20} width="3ch" onchange={(v) => set("max_summaries_in_prompt", Math.round(v))} />
          </div>
        {/if}
      </div>
      <div class="cells row-cells">
        <div class="cell" use:tip={"msg.files"}>
          <span class="label" id="msg-files">Прикреплённые файлы</span>
          <Switch checked={s.messages.documents_enabled} labelledby="msg-files" on="Читать" off="Не читать" onchange={(v) => set("documents.enabled", v)} />
        </div>
        {#if s.messages.documents_enabled}
          <div class="cell">
            <label class="label" for="msg-files-kb">Файл до</label>
            <UnitField id="msg-files-kb" bind:value={docKb} unit="КБ" min={16} max={20480} step={64} onchange={(v) => set("documents.max_kb", Math.round(v))} />
          </div>
          <div class="cell" use:tip={"msg.files_chars"}>
            <label class="label" for="msg-files-chars">Модели до</label>
            <UnitField id="msg-files-chars" bind:value={docChars} unit="симв." min={1000} max={500000} step={1000} onchange={(v) => set("documents.max_chars", Math.round(v))} />
          </div>
        {/if}
      </div>
    </section>

    <section class="panel group" aria-labelledby="menu-title">
      <h2 id="menu-title">Меню в Telegram</h2>
      <div class="cells row-cells">
        <div class="cell">
          <span class="label" id="menu-on">/menu</span>
          <Switch checked={s.menu.enabled} labelledby="menu-on" on="Работает" off="Выключено" onchange={(v) => set("menu.enabled", v)} />
        </div>
        <div class="cell">
          <span class="label" id="menu-groups">В группах</span>
          <Switch checked={s.menu.allow_group_menu} labelledby="menu-groups" on="Можно" off="Только в личке" onchange={(v) => set("menu.groups", v)} />
        </div>
        <div class="cell">
          <span class="label" id="menu-color">Цветные кнопки</span>
          <Switch checked={s.menu.colored_buttons_enabled} labelledby="menu-color" on="Да" off="Нет" onchange={(v) => set("menu.colored", v)} />
        </div>
        <div class="cell">
          <span class="label" id="menu-confirm">Опасные действия</span>
          <Switch checked={s.menu.require_confirm} labelledby="menu-confirm" on="С подтверждением" off="Сразу" onchange={(v) => set("menu.confirm", v)} />
        </div>
        <div class="cell" use:tip={"menu.ttl"}>
          <label class="label" for="menu-ttl">Исчезает через</label>
          <UnitField id="menu-ttl" bind:value={menuTtl} unit="с" min={30} max={86400} step={30} width="5ch" onchange={(v) => set("menu.ttl", Math.round(v))} />
        </div>
      </div>
      {#if s.menu.custom_emoji > 0}
        <div class="row">
          <span class="label">Свои эмодзи в меню: {s.menu.custom_emoji}. Пак загружается в самом меню: «Оформление» → «Загрузить пак».</span>
          <button type="button" class="btn small" onclick={() => set("menu.reset_emoji", true)}>Вернуть обычные</button>
        </div>
      {/if}
    </section>
  {:else}
    <section class="panel group" aria-labelledby="data-title">
      <h2 id="data-title">Данные</h2>
      <div class="row path">
        <span class="label">Папка данных</span>
        <span class="mono value">{s.data.data_dir}</span>
        <button type="button" class="btn small" onclick={() => copy(s?.data.data_dir ?? "")}>Копировать</button>
      </div>
      <div class="row path">
        <span class="label">База</span>
        <span class="mono value">{s.data.database}</span>
        <button type="button" class="btn small" onclick={() => copy(s?.data.database ?? "")}>Копировать</button>
      </div>
      <div class="row">
        <span class="label">Версия</span>
        <span class="mono">SnapMatch {s.data.version}</span>
      </div>
    </section>
  {/if}
  {#if error}<p class="problem" role="alert">{error}</p>{/if}
{/if}

<style>
  .group { display: grid; gap: 4px; }
  .group h2 { font-size: 17px; margin-bottom: 8px; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; padding: 12px 0; border-top: 1px solid var(--border); }
  .label { font-size: 13px; color: var(--muted); }
  .problem { color: var(--error); }
  .mono { font-family: var(--font-mono); font-size: 13px; }
  .path { display: grid; grid-template-columns: 112px minmax(0, 1fr) auto; }
  /* Узко: подпись и «Копировать» в строку, путь — под ними на всю ширину. */
  @media (max-width: 520px) { .path { grid-template-columns: minmax(0, 1fr) auto; } .path .value { grid-column: 1 / -1; grid-row: 2; overflow-wrap: anywhere; } }
  .value { overflow-wrap: anywhere; }
  .btn.small { min-height: 36px; padding: 6px 14px; font-size: 13px; }
</style>
