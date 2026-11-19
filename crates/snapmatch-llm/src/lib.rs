//! Клиенты моделей: OpenAI-совместимые API (OpenAI, OpenRouter, Groq, Ollama,
//! свои endpoint'ы) и Anthropic Messages. Стриминг, стратегии распределения,
//! подсчёт токенов. Порт `bot/handlers/services/model_client_manager.py` и соседей.

pub mod anthropic_format;
pub mod client;
pub mod engine;
pub mod pool;
pub mod provider;
pub mod pyjson;
pub mod request;
pub mod text;
pub mod tokens;
pub mod usage;
