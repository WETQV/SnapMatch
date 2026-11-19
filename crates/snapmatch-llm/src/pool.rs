//! Активные модели и выбор модели под запрос. Порт `init_model_clients` и
//! `select_model_for_request` с двумя исправлениями:
//! - выбор и учёт активного запроса — одна операция: [`ModelPool::select`] выдаёт
//!   [`Lease`], который сам освобождает место при завершении (в 1.0.x это были
//!   разные вызовы, между которыми два запроса могли занять одно место);
//! - стратегия применяется и к полностью свободным моделям (в 1.0.x при наличии
//!   свободной модели `random_weighted` и `least_used` молча брали первую).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use snapmatch_core::settings::{ModelConfig, Settings};

use crate::client::{LlmError, ModelClient};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    RoundRobin,
    RandomWeighted,
    LeastUsed,
}

impl Strategy {
    /// Неизвестное значение = round_robin (в 1.0.x оно приводило к «нет свободных моделей»).
    pub fn parse(s: &str) -> Self {
        match s {
            "random_weighted" => Self::RandomWeighted,
            "least_used" => Self::LeastUsed,
            _ => Self::RoundRobin,
        }
    }
}

/// Требования запроса к модели.
#[derive(Debug, Clone, Default)]
pub struct Requirements {
    pub vision: bool,
    /// Только из этих моделей (например, разрешённые секретарю).
    pub eligible: Option<Vec<String>>,
    pub min_context: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelStats {
    pub requests: u64,
    pub errors: u64,
    pub active: u32,
}

#[derive(Debug)]
struct Slot {
    config: ModelConfig,
    client: ModelClient,
    stats: ModelStats,
}

#[derive(Debug)]
struct State {
    /// Порядок обхода; round_robin переставляет выбранную модель в конец.
    order: Vec<String>,
    slots: HashMap<String, Slot>,
    strategy: Strategy,
    rng: u64,
}

#[derive(Debug, Clone)]
pub struct ModelPool {
    state: Arc<Mutex<State>>,
}

impl ModelPool {
    /// Клиенты для активных моделей с `id` и `base_url`. Ошибки отдельных моделей
    /// возвращаются списком, остальные модели работают.
    pub fn from_settings(
        settings: &Settings,
        http: &reqwest::Client,
    ) -> (Self, Vec<(String, LlmError)>) {
        let mut order = Vec::new();
        let mut slots = HashMap::new();
        let mut errors = Vec::new();
        for model in settings
            .models
            .iter()
            .filter(|m| m.active && !m.id.is_empty() && !m.base_url.trim().is_empty())
        {
            if slots.contains_key(&model.id) {
                continue;
            }
            match ModelClient::new(http.clone(), model) {
                Ok(client) => {
                    order.push(model.id.clone());
                    slots.insert(
                        model.id.clone(),
                        Slot {
                            config: model.clone(),
                            client,
                            stats: ModelStats::default(),
                        },
                    );
                }
                Err(e) => errors.push((model.id.clone(), e)),
            }
        }
        if order.is_empty() {
            tracing::warn!("нет активных моделей для обработки запросов");
        }
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64)
            | 1;
        let state = State {
            order,
            slots,
            strategy: Strategy::parse(&settings.load_balancing_strategy),
            rng: seed,
        };
        (
            Self {
                state: Arc::new(Mutex::new(state)),
            },
            errors,
        )
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Отравление мьютекса значит панику в другом потоке; данные пула при этом целы.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn model_ids(&self) -> Vec<String> {
        self.lock().order.clone()
    }

    pub fn has_vision_model(&self) -> bool {
        self.lock().slots.values().any(|s| s.config.supports_vision)
    }

    pub fn stats(&self) -> Vec<(String, ModelStats)> {
        let st = self.lock();
        st.order
            .iter()
            .filter_map(|id| st.slots.get(id).map(|s| (id.clone(), s.stats.clone())))
            .collect()
    }

    /// Модель под запрос или `None`, если все подходящие заняты (запрос ждёт в очереди).
    pub fn select(&self, req: &Requirements) -> Option<Lease> {
        let mut st = self.lock();
        let candidates: Vec<String> = st
            .order
            .iter()
            .filter(|id| {
                let Some(slot) = st.slots.get(*id) else {
                    return false;
                };
                (!req.vision || slot.config.supports_vision)
                    && req.eligible.as_ref().is_none_or(|e| e.contains(id))
                    && req
                        .min_context
                        .is_none_or(|min| slot.config.context_window_size >= min)
            })
            .cloned()
            .collect();
        let with_space: Vec<String> = candidates
            .into_iter()
            .filter(|id| {
                st.slots
                    .get(id)
                    .is_some_and(|s| s.stats.active < s.config.max_concurrent_requests)
            })
            .collect();
        let idle: Vec<String> = with_space
            .iter()
            .filter(|id| st.slots.get(*id).is_some_and(|s| s.stats.active == 0))
            .cloned()
            .collect();
        let pool = if idle.is_empty() { with_space } else { idle };
        if pool.is_empty() {
            return None;
        }

        let chosen = match st.strategy {
            Strategy::RoundRobin => pool[0].clone(),
            Strategy::RandomWeighted => {
                let weights: Vec<u64> = pool
                    .iter()
                    .map(|id| st.slots.get(id).map_or(0, |s| u64::from(s.config.weight)))
                    .collect();
                let total: u64 = weights.iter().sum();
                if total == 0 {
                    pool[0].clone()
                } else {
                    let mut pick = next_random(&mut st.rng) % total;
                    let mut chosen = pool[0].clone();
                    for (id, w) in pool.iter().zip(&weights) {
                        if pick < *w {
                            chosen = id.clone();
                            break;
                        }
                        pick -= w;
                    }
                    chosen
                }
            }
            Strategy::LeastUsed => pool
                .iter()
                .min_by(|a, b| load(&st, a).total_cmp(&load(&st, b)))
                .cloned()
                .unwrap_or_else(|| pool[0].clone()),
        };

        if let Some(pos) = st.order.iter().position(|id| *id == chosen) {
            let id = st.order.remove(pos);
            st.order.push(id);
        }
        let slot = st.slots.get_mut(&chosen)?;
        slot.stats.active += 1;
        slot.stats.requests += 1;
        Some(Lease {
            pool: self.clone(),
            model_id: chosen,
            client: slot.client.clone(),
            config: slot.config.clone(),
        })
    }
}

fn load(st: &State, id: &str) -> f64 {
    st.slots.get(id).map_or(f64::INFINITY, |s| {
        f64::from(s.stats.active) / f64::from(s.config.max_concurrent_requests.max(1))
    })
}

/// xorshift64: для взвешенного выбора криптостойкость не нужна.
fn next_random(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

/// Занятое место в модели. Освобождается при `drop`.
#[derive(Debug)]
pub struct Lease {
    pool: ModelPool,
    pub model_id: String,
    pub client: ModelClient,
    pub config: ModelConfig,
}

impl Lease {
    pub fn record_error(&self) {
        if let Some(slot) = self.pool.lock().slots.get_mut(&self.model_id) {
            slot.stats.errors += 1;
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(slot) = self.pool.lock().slots.get_mut(&self.model_id) {
            slot.stats.active = slot.stats.active.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(strategy: &str, models: &[(&str, u32, u32, bool)]) -> ModelPool {
        let settings = Settings {
            load_balancing_strategy: strategy.into(),
            models: models
                .iter()
                .map(|(id, max, weight, vision)| ModelConfig {
                    id: (*id).into(),
                    base_url: "http://localhost:1234/v1".into(),
                    max_concurrent_requests: *max,
                    weight: *weight,
                    supports_vision: *vision,
                    ..ModelConfig::default()
                })
                .collect(),
            ..Settings::default()
        };
        let (pool, errors) =
            ModelPool::from_settings(&settings, &crate::client::http_client().unwrap());
        assert!(errors.is_empty());
        pool
    }

    #[test]
    fn round_robin_rotates_and_lease_frees_slot() {
        let p = pool("round_robin", &[("a", 1, 1, false), ("b", 1, 1, false)]);
        let a = p.select(&Requirements::default()).unwrap();
        assert_eq!(a.model_id, "a");
        let b = p.select(&Requirements::default()).unwrap();
        assert_eq!(b.model_id, "b");
        assert!(p.select(&Requirements::default()).is_none(), "обе заняты");
        drop(a);
        assert_eq!(p.select(&Requirements::default()).unwrap().model_id, "a");
        assert_eq!(p.stats()[0].1.requests + p.stats()[1].1.requests, 3);
    }

    #[test]
    fn prefers_idle_then_space() {
        let p = pool(
            "round_robin",
            &[("big", 3, 1, false), ("small", 1, 1, false)],
        );
        let _big = p.select(&Requirements::default()).unwrap();
        let s = p.select(&Requirements::default()).unwrap();
        assert_eq!(
            s.model_id, "small",
            "свободная модель раньше частично занятой"
        );
        assert_eq!(p.select(&Requirements::default()).unwrap().model_id, "big");
    }

    #[test]
    fn filters_vision_eligible_and_context() {
        let p = pool("round_robin", &[("text", 1, 1, false), ("vlm", 1, 1, true)]);
        assert_eq!(
            p.select(&Requirements {
                vision: true,
                ..Default::default()
            })
            .unwrap()
            .model_id,
            "vlm"
        );
        let only_text = Requirements {
            eligible: Some(vec!["text".into()]),
            ..Default::default()
        };
        assert_eq!(p.select(&only_text).unwrap().model_id, "text");
        assert!(
            p.select(&Requirements {
                min_context: Some(10_000),
                ..Default::default()
            })
            .is_none()
        );
    }

    #[test]
    fn weighted_uses_weights_even_when_idle() {
        let p = pool(
            "random_weighted",
            &[("rare", 100, 1, false), ("often", 100, 9, false)],
        );
        let mut often = 0;
        for _ in 0..1000 {
            if p.select(&Requirements::default()).unwrap().model_id == "often" {
                often += 1;
            }
        }
        assert!((800..=980).contains(&often), "often={often}");
    }

    #[test]
    fn least_used_balances_by_ratio() {
        let p = pool("least_used", &[("a", 2, 1, false), ("b", 4, 1, false)]);
        let _a = p.select(&Requirements::default()).unwrap();
        let _b = p.select(&Requirements::default()).unwrap();
        // a: 1/2, b: 1/4 — следующий в b
        assert_eq!(p.select(&Requirements::default()).unwrap().model_id, "b");
    }

    #[test]
    fn broken_models_reported_others_work() {
        let settings = Settings {
            models: vec![
                ModelConfig {
                    id: "ok".into(),
                    base_url: "http://127.0.0.1:1/v1".into(),
                    ..ModelConfig::default()
                },
                ModelConfig {
                    id: "bad".into(),
                    base_url: "http://example.com/v1".into(),
                    ..ModelConfig::default()
                },
                ModelConfig {
                    id: "off".into(),
                    active: false,
                    ..ModelConfig::default()
                },
            ],
            ..Settings::default()
        };
        let (p, errors) =
            ModelPool::from_settings(&settings, &crate::client::http_client().unwrap());
        assert_eq!(p.model_ids(), vec!["ok"]);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, "bad");
    }
}
