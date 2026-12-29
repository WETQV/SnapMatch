// Связь с Rust-частью приложения (команды и событие `status`).
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type BotState = "stopped" | "starting" | "running" | "stopping";

export interface Status {
  state: BotState;
  error: string | null;
  uptime_secs: number;
  requests: number;
  errors: number;
  tokens: number;
  queue_pending: number;
  queue_running: number;
  models_active: number;
  models_total: number;
  bot_username: string | null;
  token_set: boolean;
}

export interface Exchange {
  id: number;
  chat_id: number | null;
  chat_title: string | null;
  chat_type: string | null;
  author: string | null;
  question: string | null;
  answer: string;
  at: string | null;
  secretary: boolean;
}

export type Theme = "system" | "dark" | "light" | "oled";

export interface Appearance {
  theme: Theme;
  /** "brand", "system" или #rrggbb */
  accent: string;
  animations: boolean;
  /** Своя рамка окна вместо системной. */
  frameless: boolean;
}

export interface BotSettings {
  /** «123456789:…wxyz» или null, если токена нет */
  token_masked: string | null;
  admins: number[];
  running: boolean;
}

export type ApiType = "openai" | "anthropic";
export type ReasoningMode = "default" | "auto" | "off" | "minimal" | "low" | "medium" | "high";
export type ReasoningProvider = "auto" | "openrouter" | "openai_compatible" | "anthropic_adaptive" | "anthropic_budget";

export interface Usage { requests: number; input: number; output: number; since: string | null }

export interface ModelView {
  id: string;
  base_url: string;
  api_type: ApiType;
  key_masked: string | null;
  active: boolean;
  weight: number;
  supports_vision: boolean;
  max_concurrent_requests: number;
  context_window_size: number;
  reasoning_mode: ReasoningMode;
  reasoning_provider: ReasoningProvider;
  reasoning_budget_tokens: number;
  reasoning_hide_internal: boolean;
  disable_sampling_for_reasoning: boolean;
  live: { active: number; requests: number; errors: number } | null;
  usage: Usage;
}

export interface ModelsView {
  strategy: string;
  running: boolean;
  models: ModelView[];
  removed_usage: [string, Usage][];
}

/** Из формы; api_key: null — оставить прежний. */
export type ModelInput = Omit<ModelView, "key_masked" | "live" | "usage"> & { api_key: string | null };

export interface Person {
  telegram_id: number;
  name: string;
  username: string | null;
  priority: number;
  is_banned: boolean;
  is_admin: boolean;
  last_activity: string | null;
  messages: number;
}

export interface Group {
  chat_id: number;
  title: string;
  supergroup: boolean;
  is_banned: boolean;
  last_activity: string | null;
  messages: number;
}

export type GroupRuleKey = "respond_only_on_mention" | "reject_empty_mentions" | "group_parallel_mode";

export interface ChatsView {
  people: Person[];
  groups: Group[];
  rules: Record<GroupRuleKey, boolean>;
}

export interface ChatMessage {
  id: number;
  role: "user" | "assistant" | string;
  author: string | null;
  content: string;
  content_type: string | null;
  is_summary: boolean;
  secretary: boolean;
  at: string | null;
}

export interface PromptEntry { name: string | null; text: string; saved_at: string | null }
export interface PromptParam { key: string; label: string; hint: string; min: number; max: number; integer: boolean; value: number }
export interface PromptView {
  text: string;
  updated_at: string | null;
  unknown: string[];
  templates: PromptEntry[];
  history: PromptEntry[];
  placeholders: { key: string; description: string }[];
  model_name: string;
  user_name: string;
  params: PromptParam[];
}

export interface Transcription {
  chat_id: number | null;
  chat_type: string | null;
  author_telegram_id: number | null;
  author_username: string | null;
  media_type: string;
  engine: string | null;
  duration_sec: number | null;
  status: "ok" | "empty" | "error" | string;
  text: string;
  error: string;
  created_at: string | null;
}

export interface VoiceView {
  enabled: boolean;
  engine: string;
  annotate: boolean;
  ready: { Ok: string } | { Err: string };
  key_masked: string | null;
  custom_base_url: string;
  model: string;
  max_upload_mb: number;
  stats: { total: number; ok: number; empty: number; error: number; voice: number; video_note: number; duration_sec: number; engines: [string, number][]; since: string | null };
  recent: Transcription[];
}

export interface VoicePatch {
  enabled?: boolean; engine?: string; annotate?: boolean; key?: string; base_url?: string; model?: string; max_upload_mb?: number;
}

export interface McpEnvVar { name: string; value: string; secret: boolean; set: boolean }
export interface McpTool { name: string; description: string; confirm: boolean }
export interface McpCatalogItem {
  name: string;
  title?: string | null;
  description?: string | null;
  uri?: string;
  uri_template?: string;
  mime_type?: string | null;
  arguments?: { name: string; description?: string | null; required?: boolean | null }[];
}
export interface McpServer {
  index: number;
  name: string;
  enabled: boolean;
  transport: string;
  command: string;
  args: string[];
  cwd: string;
  url: string;
  env: McpEnvVar[];
  auto_start: boolean;
  access: { admin: boolean; private: boolean; group: boolean; secretary: boolean };
  description: string;
  tools: McpTool[];
  resources: McpCatalogItem[];
  resource_templates: McpCatalogItem[];
  prompts: McpCatalogItem[];
  connected: boolean;
  status: { server: string; status: string; details: string; tools: number; updated_at: string | null } | null;
}
export interface McpView {
  enabled: boolean;
  timeout: number;
  max_calls: number;
  max_chars: number;
  servers: McpServer[];
  calls: { server: string; tool: string; status: string; error: string; duration_ms: number | null; created_at: string | null }[];
  denials: { server: string; tool: string; actor: number | null; reason: string; created_at: string | null }[];
  running: boolean;
}
export interface McpServerInput {
  name: string; enabled: boolean; transport: string; command: string; args: string[]; cwd: string; url: string;
  env: { name: string; value: string | null }[]; auto_start: boolean;
  admin: boolean; private: boolean; group: boolean; secretary: boolean; description: string;
}

export interface SecretaryProfile {
  owner_telegram_id: number;
  business_connection_id: string | null;
  owner_display_name: string | null;
  enabled: boolean;
  response_mode: "off" | "draft" | "confirm" | "auto" | string;
  system_prompt: string;
  save_history: boolean;
  ignore_bot_messages: boolean;
  media_stt_enabled: boolean;
  media_images_enabled: boolean;
  allowed_chats: string;
  blocked_chats: string;
  default_delay_seconds: number;
  burst_window_seconds: number;
  max_batch_messages: number;
  default_session_ttl_seconds: number;
  close_after_reply: boolean;
  owner_message_behavior: string;
  turn_based_replies: boolean;
  last_activity: string | null;
}
export interface SecretaryOwnerView {
  profile: SecretaryProfile;
  sessions: { id: number; chat_id: number; counterparty_id: number | null; created_at: number; updated_at: number; expires_at: number | null }[];
  pending: { id: number; chat_id: number; text: string; status: string }[];
  events: { owner: number | null; chat_id: number | null; status: string; details: string; created_at: string | null }[];
  chats: number[];
  prompt_history: { id: number; text: string; updated_at: string | null }[];
  prompt_templates: SecretaryTemplate[];
}

export interface SecretaryTemplate { id: number; name: string; text: string }

export interface SecretaryChatOverride {
  response_mode: string | null;
  system_prompt: string | null;
  history_enabled: boolean | null;
  delay_seconds: number | null;
  burst_window_seconds: number | null;
  max_batch_messages: number | null;
  session_ttl_seconds: number | null;
  close_after_reply: boolean | null;
  owner_message_behavior: string | null;
  turn_based_replies: boolean | null;
  allowed_mcp: string | null;
  media_stt_enabled: boolean | null;
  media_images_enabled: boolean | null;
}

export interface SecretaryChat {
  settings: SecretaryChatOverride | null;
  message_count: number;
}

export interface JournalView {
  entries: { date: string; time: string; level: "error" | "warn" | "info"; text: string }[];
  errors: number;
  warnings: number;
}

export interface AppSettings {
  access: {
    accept_bot_messages: boolean; mode: "all" | "off" | "allowlist" | "denylist";
    allow_bot_ids: number[]; deny_bot_ids: number[];
    apply_in_private: boolean; apply_in_groups: boolean; apply_in_secretary: boolean;
  };
  messages: {
    format_markdown: boolean; format_html: boolean; stream_mode: boolean; chat_system_notifications: boolean;
    rich_enabled: boolean; rich_fallback: boolean; history_summary_enabled: boolean; max_summaries_in_prompt: number;
    documents_enabled: boolean; documents_max_kb: number; documents_max_chars: number;
  };
  menu: { enabled: boolean; allow_group_menu: boolean; colored_buttons_enabled: boolean; delete_menu_after_seconds: number; require_confirm: boolean; custom_emoji: number };
  data: { data_dir: string; database: string; version: string };
}

/** Окно открыто в обычном браузере (разработка интерфейса), а не в приложении. */
export const inApp = isTauri();
/** Телефон (Android/iOS): нет оконной рамки, папок и наведения мышью. */
export const onPhone = /Android|iPhone|iPad/i.test(navigator.userAgent);

const NOT_IN_APP = "Интерфейс открыт вне приложения: данные бота доступны только в окне SnapMatch.";

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!inApp) throw new Error(NOT_IN_APP);
  return invoke<T>(cmd, args);
}

export const api = {
  status: () => call<Status>("status"),
  startBot: () => call<void>("start_bot"),
  stopBot: () => call<void>("stop_bot"),
  recentAnswers: (limit = 20) => call<Exchange[]>("recent_answers", { limit }),
  appearance: () => call<Appearance>("appearance"),
  setAppearance: (value: Appearance) => call<void>("set_appearance", { value }),
  botSettings: () => call<BotSettings>("bot_settings"),
  checkToken: (token: string) => call<string>("check_token", { token }),
  saveToken: (token: string) => call<BotSettings>("save_token", { token }),
  setAdmins: (admins: number[]) => call<BotSettings>("set_admins", { admins }),
  models: () => call<ModelsView>("models"),
  setModelActive: (id: string, active: boolean) => call<ModelsView>("set_model_active", { id, active }),
  setStrategy: (strategy: string) => call<ModelsView>("set_strategy", { strategy }),
  saveModel: (original: string | null, model: ModelInput) => call<ModelsView>("save_model", { original, model }),
  deleteModel: (id: string) => call<ModelsView>("delete_model", { id }),
  chats: () => call<ChatsView>("chats"),
  chatMessages: (chatId: number) => call<ChatMessage[]>("chat_messages", { chatId }),
  setPriority: (telegramId: number, priority: number) => call<void>("set_priority", { telegramId, priority }),
  setUserBanned: (telegramId: number, banned: boolean) => call<void>("set_user_banned", { telegramId, banned }),
  setGroupBanned: (chatId: number, banned: boolean) => call<void>("set_group_banned", { chatId, banned }),
  clearChat: (chatId: number, mode: "person" | "conversation" | "wipe") => call<number>("clear_chat", { chatId, mode }),
  setGroupRule: (key: GroupRuleKey, value: boolean) => call<void>("set_group_rule", { key, value }),
  prompt: () => call<PromptView>("prompt"),
  clearPromptHistory: () => call<PromptView>("clear_prompt_history"),
  savePrompt: (text: string) => call<PromptView>("save_prompt", { text }),
  saveTemplate: (name: string, text: string) => call<PromptView>("save_template", { name, text }),
  deleteTemplate: (name: string) => call<PromptView>("delete_template", { name }),
  setParam: (key: string, value: number) => call<PromptView>("set_param", { key, value }),
  setPlaceholderDefault: (key: "model_name" | "user_name", value: string) => call<PromptView>("set_placeholder_default", { key, value }),
  voice: () => call<VoiceView>("voice"),
  setVoice: (patch: VoicePatch) => call<VoiceView>("set_voice", { patch }),
  clearTranscriptions: () => call<VoiceView>("clear_transcriptions"),
  mcp: () => call<McpView>("mcp"),
  setMcp: (p: { enabled?: boolean; timeout?: number; maxCalls?: number; maxChars?: number }) => call<McpView>("set_mcp", p),
  saveServer: (index: number | null, server: McpServerInput) => call<McpView>("save_server", { index, server }),
  addCalcExample: () => call<McpView>("add_calc_example"),
  deleteServer: (index: number) => call<McpView>("delete_server", { index }),
  connectServer: (index: number) => call<McpView>("connect_server", { index }),
  stopServer: (index: number) => call<McpView>("stop_server", { index }),
  setToolConfirm: (index: number, tool: string, confirm: boolean) => call<McpView>("set_tool_confirm", { index, tool, confirm }),
  secretaries: () => call<{ owners: SecretaryProfile[]; running: boolean }>("secretaries"),
  secretary: (owner: number) => call<SecretaryOwnerView>("secretary", { owner }),
  addSecretary: (owner: number) => call<{ owners: SecretaryProfile[]; running: boolean }>("add_secretary", { owner }),
  saveSecretary: (profile: SecretaryProfile) => call<SecretaryOwnerView>("save_secretary", { profile }),
  saveSecretaryTemplate: (owner: number, name: string, text: string) => call<SecretaryTemplate[]>("save_secretary_template", { owner, name, text }),
  deleteSecretaryTemplate: (owner: number, id: number) => call<SecretaryTemplate[]>("delete_secretary_template", { owner, id }),
  secretaryChat: (owner: number, chat: number) => call<SecretaryChat>("secretary_chat", { owner, chat }),
  setSecretaryChat: (owner: number, chat: number, settings: SecretaryChatOverride | null) => call<SecretaryChat>("set_secretary_chat", { owner, chat, settings }),
  clearSecretaryChat: (owner: number, chat: number) => call<SecretaryChat>("clear_secretary_chat", { owner, chat }),
  deleteSecretary: (owner: number) => call<{ owners: SecretaryProfile[]; running: boolean }>("delete_secretary", { owner }),
  closeSecretarySessions: (owner: number) => call<SecretaryOwnerView>("close_secretary_sessions", { owner }),
  clearSecretaryHistory: (owner: number) => call<SecretaryOwnerView>("clear_secretary_history", { owner }),
  resolvePending: (owner: number, id: number, send: boolean) => call<SecretaryOwnerView>("resolve_pending", { owner, id, send }),
  journal: (all: boolean) => call<JournalView>("journal", { all }),
  logsDir: () => call<string>("logs_dir"),
  statistics: () => call<Statistics>("statistics"),
  openLogsDir: () => call<void>("open_logs_dir"),
  appSettings: () => call<AppSettings>("app_settings"),
  setSetting: (key: string, value: unknown) => call<AppSettings>("set_setting", { key, value }),
  onStatus: (cb: (s: Status) => void): Promise<UnlistenFn> =>
    inApp ? listen<Status>("status", (e) => cb(e.payload)) : Promise.resolve(() => {}),
};

export type StatCount = { key: string; count: number };
export type SessionRecord = {
  started: string; ended: string; duration_secs: number; requests: number;
  avg_wait_secs: number; avg_response_secs: number; input_tokens: number; output_tokens: number;
};
export type Statistics = {
  live: { avg_wait_secs: number; avg_response_secs: number; responses: number; truncated: number } | null;
  totals: { sessions: number; duration_secs: number; requests: number; avg_response_secs: number };
  sessions: SessionRecord[];
  tools: { server: string; tool: string; calls: number; errors: number; avg_ms: number | null }[];
  secretary: StatCount[];
  sources: StatCount[];
};
