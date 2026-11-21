//! Типизированные настройки. Значения по умолчанию взяты из `config/settings.py`.
//!
//! В каждой структуре есть `extra`: ключи, которых Rust-версия пока не знает,
//! читаются и записываются обратно без изменений.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::secret::Secret;

pub type Extra = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub telegram_token: Secret,
    pub database_path: String,
    pub log_file: String,
    pub temperature: f64,
    pub max_tokens: i64,
    pub presence_penalty: f64,
    pub frequency_penalty: f64,
    pub top_p: f64,
    pub top_k: i64,
    pub repeat_penalty: f64,
    pub seed: i64,
    pub system_prompt: String,
    pub default_context_length: u32,
    pub chat_system_notifications: bool,
    pub format_markdown: bool,
    pub format_html: bool,
    /// Ответ по кускам по мере генерации (в 1.0.x ключ был вне описанных настроек).
    pub stream_mode: bool,
    pub rich_messages: RichMessages,
    /// Разбор прикреплённых файлов (новое в 2.0).
    pub documents: Documents,
    pub admin_telegram_ids: Vec<i64>,
    pub telegram_menu: TelegramMenu,
    pub mcp: McpSettings,
    pub audit_retention: AuditRetention,
    pub placeholder_defaults: PlaceholderDefaults,
    pub load_balancing_strategy: String,
    pub group_parallel_mode: bool,
    pub accept_bot_messages: bool,
    pub bot_access_policy: BotAccessPolicy,
    pub history_summary_enabled: bool,
    pub summary_trigger_ratio: f64,
    pub summary_max_lines: u32,
    pub summary_max_chars_per_line: u32,
    pub summary_min_messages: u32,
    pub max_summaries_in_prompt: u32,
    pub respond_only_on_mention: bool,
    pub reject_empty_mentions: bool,
    pub secretary_mode: SecretaryMode,
    /// Устарел: источник правды — `ui_theme`. Хранится, чтобы 1.0.x продолжала работать.
    pub oled_mode: bool,
    pub ui_theme: UiTheme,
    pub ui_accent: String,
    pub ui_frameless: bool,
    pub ui_animations: bool,
    pub stt_enabled: bool,
    pub stt_engine: String,
    pub stt_model_path: String,
    pub stt_annotate: bool,
    pub stt_openai_key: Secret,
    pub stt_openai_model: String,
    pub stt_groq_key: Secret,
    pub stt_groq_model: String,
    pub stt_custom_key: Secret,
    pub stt_custom_model: String,
    pub stt_custom_base_url: String,
    pub stt_max_upload_mb: u32,
    pub models: Vec<ModelConfig>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            telegram_token: Secret::default(),
            database_path: "database.db".into(),
            log_file: "app.log".into(),
            temperature: 0.7,
            max_tokens: 0,
            presence_penalty: 0.0,
            frequency_penalty: 0.0,
            top_p: 0.95,
            top_k: 40,
            repeat_penalty: 1.1,
            seed: -1,
            system_prompt: String::new(),
            default_context_length: 4096,
            chat_system_notifications: true,
            format_markdown: true,
            format_html: true,
            stream_mode: false,
            rich_messages: RichMessages::default(),
            documents: Documents::default(),
            admin_telegram_ids: Vec::new(),
            telegram_menu: TelegramMenu::default(),
            mcp: McpSettings::default(),
            audit_retention: AuditRetention::default(),
            placeholder_defaults: PlaceholderDefaults::default(),
            load_balancing_strategy: "round_robin".into(),
            group_parallel_mode: false,
            accept_bot_messages: true,
            bot_access_policy: BotAccessPolicy::default(),
            history_summary_enabled: true,
            summary_trigger_ratio: 0.85,
            summary_max_lines: 8,
            summary_max_chars_per_line: 80,
            summary_min_messages: 6,
            max_summaries_in_prompt: 5,
            respond_only_on_mention: false,
            reject_empty_mentions: true,
            secretary_mode: SecretaryMode::default(),
            oled_mode: false,
            ui_theme: UiTheme::Dark,
            ui_accent: "brand".into(),
            ui_frameless: true, // 2.0: своя рамка везде (в 1.0.x — только на Linux)
            ui_animations: true,
            stt_enabled: false,
            stt_engine: "custom".into(),
            stt_model_path: "assets/models/stt/vosk".into(),
            stt_annotate: false,
            stt_openai_key: Secret::default(),
            stt_openai_model: "gpt-transcribe".into(),
            stt_groq_key: Secret::default(),
            stt_groq_model: "whisper-large-v3".into(),
            stt_custom_key: Secret::default(),
            stt_custom_model: "whisper-1".into(),
            stt_custom_base_url: "http://localhost:8000/v1".into(),
            stt_max_upload_mb: 25,
            models: vec![ModelConfig {
                id: "gpt-5.6-terra".into(),
                ..ModelConfig::default()
            }],
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichMessages {
    pub enabled: bool,
    pub format: String,
    pub fallback_to_legacy: bool,
    pub skip_entity_detection: bool,
    pub streaming_enabled: bool,
    pub stream_draft_interval_seconds: f64,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for RichMessages {
    fn default() -> Self {
        Self {
            enabled: false,
            format: "markdown".into(),
            fallback_to_legacy: true,
            skip_entity_detection: false,
            streaming_enabled: true,
            stream_draft_interval_seconds: 0.8,
            extra: Extra::new(),
        }
    }
}

/// Текст из прикреплённых файлов (txt, md, csv, json, код, docx, odt, pdf) идёт модели.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Documents {
    pub enabled: bool,
    /// Файлы больше этого не скачиваются.
    pub max_file_kb: u32,
    /// Сколько символов текста отдавать модели; остальное обрезается с пометкой.
    pub max_chars: u32,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Documents {
    fn default() -> Self {
        Self {
            enabled: true,
            max_file_kb: 2048,
            max_chars: 20_000,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramMenu {
    pub enabled: bool,
    pub allow_group_menu: bool,
    pub colored_buttons_enabled: bool,
    pub custom_emoji_ids: Map<String, Value>,
    pub delete_menu_after_seconds: u32,
    pub require_confirm_for_dangerous_actions: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for TelegramMenu {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_group_menu: true,
            colored_buttons_enabled: true,
            custom_emoji_ids: Map::new(),
            delete_menu_after_seconds: 300,
            require_confirm_for_dangerous_actions: true,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpSettings {
    pub enabled: bool,
    pub limits: McpLimits,
    /// Описания серверов разберём типами на этапе 4, пока храним как есть.
    pub servers: Vec<Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpLimits {
    pub tool_timeout_seconds: u32,
    pub max_tool_calls_per_request: u32,
    pub max_tool_result_chars: u32,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for McpLimits {
    fn default() -> Self {
        Self {
            tool_timeout_seconds: 30,
            max_tool_calls_per_request: 5,
            max_tool_result_chars: 12000,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditRetention {
    pub secretary_events_days: u32,
    pub secretary_events_max_per_owner: u32,
    pub mcp_tool_calls_days: u32,
    pub mcp_tool_calls_max: u32,
    pub mcp_access_audit_days: u32,
    pub mcp_access_audit_max: u32,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for AuditRetention {
    fn default() -> Self {
        Self {
            secretary_events_days: 90,
            secretary_events_max_per_owner: 2000,
            mcp_tool_calls_days: 90,
            mcp_tool_calls_max: 10000,
            mcp_access_audit_days: 90,
            mcp_access_audit_max: 10000,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaceholderDefaults {
    pub model_name: String,
    pub user_name: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccessMode {
    #[default]
    All,
    Off,
    Allowlist,
    Denylist,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BotAccessPolicy {
    pub mode: AccessMode,
    pub allow_bot_ids: Vec<i64>,
    pub deny_bot_ids: Vec<i64>,
    pub apply_in_private: bool,
    pub apply_in_groups: bool,
    pub apply_in_secretary: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for BotAccessPolicy {
    fn default() -> Self {
        Self {
            mode: AccessMode::All,
            allow_bot_ids: Vec::new(),
            deny_bot_ids: Vec::new(),
            apply_in_private: true,
            apply_in_groups: true,
            apply_in_secretary: false,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretaryMode {
    pub enabled: bool,
    pub default_delay_seconds: f64,
    pub default_burst_window_seconds: f64,
    pub default_max_batch_messages: u32,
    pub default_session_ttl_seconds: u32,
    pub allow_infinite_sessions: bool,
    pub suppress_model_unavailable_notice: bool,
    /// Разберём типами на этапе 6.
    pub owners: Vec<Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for SecretaryMode {
    fn default() -> Self {
        Self {
            enabled: false,
            default_delay_seconds: 2.0,
            default_burst_window_seconds: 2.0,
            default_max_batch_messages: 10,
            default_session_ttl_seconds: 3600,
            allow_infinite_sessions: true,
            suppress_model_unavailable_notice: true,
            owners: Vec::new(),
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiTheme {
    System,
    #[default]
    Dark,
    Light,
    Oled,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiType {
    #[default]
    Openai,
    Anthropic,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningMode {
    #[default]
    Default,
    Auto,
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningProvider {
    #[default]
    Auto,
    Openrouter,
    OpenaiCompatible,
    AnthropicAdaptive,
    AnthropicBudget,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelConfig {
    pub id: String,
    pub api_key: Secret,
    pub base_url: String,
    /// Целое: Python-версия кладёт его в QSpinBox, дробное там не пройдёт.
    pub weight: u32,
    pub active: bool,
    pub supports_vision: bool,
    pub reasoning_mode: ReasoningMode,
    pub reasoning_provider: ReasoningProvider,
    pub reasoning_budget_tokens: u32,
    pub reasoning_hide_internal: bool,
    pub disable_sampling_for_reasoning: bool,
    pub api_type: ApiType,
    pub max_concurrent_requests: u32,
    pub context_window_size: u32,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            api_key: Secret::default(),
            base_url: "https://api.openai.com/v1".into(),
            weight: 1,
            active: true,
            supports_vision: false,
            reasoning_mode: ReasoningMode::Default,
            reasoning_provider: ReasoningProvider::Auto,
            reasoning_budget_tokens: 0,
            reasoning_hide_internal: true,
            disable_sampling_for_reasoning: true,
            api_type: ApiType::Openai,
            max_concurrent_requests: 1,
            context_window_size: 4096,
            extra: Extra::new(),
        }
    }
}
