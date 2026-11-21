//! Очередь запросов к моделям. Замена `queue_processor.py`.
//!
//! В 1.0.x заблокированный запрос возвращался в очередь, и весь диспетчер засыпал
//! на 0,2–3 с — ответы остальным тоже ждали. Здесь планировщик за один проход запускает
//! всё, что можно запустить, и спит до события: новый запрос, завершённая задача или
//! срок уведомления.
//!
//! Правила те же, что в 1.0.x:
//! - запросы одного пользователя выполняются по очереди;
//! - в группе без параллельного режима — по одному ответу за раз;
//! - выше приоритет пользователя — раньше в очереди, при равном — кто раньше пришёл;
//! - если все модели заняты: через 60 с одно уведомление, через 180 с запрос снимается.
//!   (В 1.0.x запрос снимался уже через ~16 с ожидания модели, а уведомление не успевало.)

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use snapmatch_llm::pool::{Lease, ModelPool, Requirements};
use tokio::sync::Notify;

pub const NOTICE_AFTER: Duration = Duration::from_secs(60);
pub const DROP_AFTER: Duration = Duration::from_secs(180);

/// Запрос в очереди.
#[derive(Debug)]
pub struct Job<T> {
    /// Приоритет пользователя: больше — раньше.
    pub priority: i64,
    /// Внутренний id пользователя: его запросы идут по одному.
    pub user_id: i64,
    pub chat_id: i64,
    /// Группа без параллельного режима: по одному ответу на чат.
    pub sequential_chat: bool,
    pub requires_vision: bool,
    pub payload: T,
    seq: u64,
    enqueued: Instant,
    notice_sent: bool,
}

impl<T> Job<T> {
    /// Сколько запрос ждал в очереди.
    pub fn waited(&self) -> std::time::Duration {
        self.enqueued.elapsed()
    }
}

/// Что сообщить пользователю о запросе.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueNotice {
    /// Ждёт своей очереди в группе дольше минуты.
    WaitingForChat,
    /// Все модели заняты дольше минуты.
    WaitingForModel,
    /// Модель так и не освободилась за 3 минуты — запрос снят.
    Dropped,
}

/// Реакции планировщика: запуск задачи и уведомления пользователю.
pub trait Handler<T>: Send + Sync + 'static {
    /// Запустить обработку. `ticket` держит место пользователя и чата, пока жив.
    fn start(&self, job: Job<T>, lease: Lease, ticket: Ticket);
    fn notice(&self, job: &Job<T>, notice: QueueNotice);
    /// Есть ли хоть одна vision-модель (иначе запрос с картинкой идёт как текстовый).
    fn has_vision(&self) -> bool;
    /// Актуальный пул моделей (после «перезагрузить модели» он новый).
    fn pool(&self) -> ModelPool;
}

struct State<T> {
    pending: Vec<Job<T>>,
    busy_users: HashSet<i64>,
    busy_chats: HashSet<i64>,
    next_seq: u64,
    running: usize,
}

pub struct Scheduler<T> {
    state: Mutex<State<T>>,
    wake: Notify,
}

impl<T> std::fmt::Debug for Scheduler<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let st = self.lock();
        f.debug_struct("Scheduler")
            .field("pending", &st.pending.len())
            .field("running", &st.running)
            .finish()
    }
}

/// Место пользователя (и чата) занято, пока билет жив.
pub struct Ticket {
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ticket")
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

impl<T> Scheduler<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl<T: Send + 'static> Scheduler<T> {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                pending: Vec::new(),
                busy_users: HashSet::new(),
                busy_chats: HashSet::new(),
                next_seq: 0,
                running: 0,
            }),
            wake: Notify::new(),
        })
    }

    pub fn submit(
        &self,
        priority: i64,
        user_id: i64,
        chat_id: i64,
        sequential_chat: bool,
        requires_vision: bool,
        payload: T,
    ) {
        let mut st = self.lock();
        let seq = st.next_seq;
        st.next_seq += 1;
        st.pending.push(Job {
            priority,
            user_id,
            chat_id,
            sequential_chat,
            requires_vision,
            payload,
            seq,
            enqueued: Instant::now(),
            notice_sent: false,
        });
        drop(st);
        self.wake.notify_one();
    }

    /// (ожидают, выполняются)
    pub fn counts(&self) -> (usize, usize) {
        let st = self.lock();
        (st.pending.len(), st.running)
    }

    /// Один проход: запускает всё, что можно. Возвращает, через сколько проснуться
    /// для уведомлений (если есть ожидающие).
    pub fn dispatch(
        self: &Arc<Self>,
        pool: &ModelPool,
        handler: &dyn Handler<T>,
    ) -> Option<Duration> {
        let now = Instant::now();
        let mut st = self.lock();
        st.pending
            .sort_by(|a, b| b.priority.cmp(&a.priority).then(a.seq.cmp(&b.seq)));
        let has_vision = st.pending.iter().any(|j| j.requires_vision) && handler.has_vision();
        let mut i = 0;
        let mut next_wake: Option<Duration> = None;
        let mut started = Vec::new();
        let mut notices = Vec::new();
        while i < st.pending.len() {
            let job = &st.pending[i];
            let age = now.duration_since(job.enqueued);
            let blocked_user = st.busy_users.contains(&job.user_id);
            let blocked_chat = job.sequential_chat && st.busy_chats.contains(&job.chat_id);
            if blocked_user || blocked_chat {
                if blocked_chat && !job.notice_sent && age >= NOTICE_AFTER {
                    st.pending[i].notice_sent = true;
                    notices.push((i, QueueNotice::WaitingForChat));
                }
                i += 1;
                continue;
            }
            let req = Requirements {
                vision: job.requires_vision && has_vision,
                ..Requirements::default()
            };
            if let Some(lease) = pool.select(&req) {
                let job = st.pending.remove(i);
                st.busy_users.insert(job.user_id);
                if job.sequential_chat {
                    st.busy_chats.insert(job.chat_id);
                }
                st.running += 1;
                started.push((job, lease));
                continue;
            }
            if age >= DROP_AFTER {
                notices.push((i, QueueNotice::Dropped));
            } else {
                if !job.notice_sent && age >= NOTICE_AFTER {
                    st.pending[i].notice_sent = true;
                    notices.push((i, QueueNotice::WaitingForModel));
                }
                let until = if age < NOTICE_AFTER {
                    NOTICE_AFTER - age
                } else {
                    DROP_AFTER - age
                };
                next_wake = Some(next_wake.map_or(until, |w| w.min(until)));
            }
            i += 1;
        }
        for (idx, notice) in &notices {
            handler.notice(&st.pending[*idx], *notice);
        }
        let mut dropped: Vec<usize> = notices
            .iter()
            .filter(|(_, n)| *n == QueueNotice::Dropped)
            .map(|(i, _)| *i)
            .collect();
        dropped.sort_unstable_by(|a, b| b.cmp(a));
        for idx in dropped {
            st.pending.remove(idx);
        }
        drop(st);

        for (job, lease) in started {
            let me = Arc::clone(self);
            let (user, chat, seq_chat) = (job.user_id, job.chat_id, job.sequential_chat);
            let ticket = Ticket {
                release: Some(Box::new(move || {
                    let mut st = me.lock();
                    st.busy_users.remove(&user);
                    if seq_chat {
                        st.busy_chats.remove(&chat);
                    }
                    st.running = st.running.saturating_sub(1);
                    drop(st);
                    me.wake.notify_one();
                })),
            };
            handler.start(job, lease, ticket);
        }
        next_wake
    }

    /// Разбудить планировщик (например, освободилась модель вне очереди).
    pub fn kick(&self) {
        self.wake.notify_one();
    }

    /// Бесконечный цикл; завершается вместе с задачей tokio.
    pub async fn run(self: Arc<Self>, handler: Arc<dyn Handler<T>>) {
        loop {
            let wake_in = self.dispatch(&handler.pool(), handler.as_ref());
            // Модели освобождаются вне планировщика (бронь падает при drop), поэтому при
            // ожидающих запросах заглядываем и по таймеру.
            let poll = if self.lock().pending.is_empty() {
                Duration::from_secs(3600)
            } else {
                Duration::from_millis(500)
            };
            let timeout = wake_in.map_or(poll, |w| w.min(poll));
            let _ = tokio::time::timeout(timeout, self.wake.notified()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapmatch_core::settings::{ModelConfig, Settings};

    struct Rec {
        started: Mutex<Vec<(&'static str, Lease, Ticket)>>,
        notices: Mutex<Vec<(&'static str, QueueNotice)>>,
    }

    impl Handler<&'static str> for Rec {
        fn start(&self, job: Job<&'static str>, lease: Lease, ticket: Ticket) {
            self.started
                .lock()
                .unwrap()
                .push((job.payload, lease, ticket));
        }
        fn notice(&self, job: &Job<&'static str>, notice: QueueNotice) {
            self.notices.lock().unwrap().push((job.payload, notice));
        }
        fn has_vision(&self) -> bool {
            false
        }
        fn pool(&self) -> ModelPool {
            unreachable!("в тестах dispatch получает пул напрямую")
        }
    }

    fn setup(max: u32) -> (Arc<Scheduler<&'static str>>, ModelPool, Rec) {
        let settings = Settings {
            models: vec![ModelConfig {
                id: "m".into(),
                base_url: "http://localhost:1234/v1".into(),
                max_concurrent_requests: max,
                ..ModelConfig::default()
            }],
            ..Settings::default()
        };
        let (pool, _) =
            ModelPool::from_settings(&settings, &snapmatch_llm::client::http_client().unwrap());
        (
            Scheduler::new(),
            pool,
            Rec {
                started: Mutex::new(Vec::new()),
                notices: Mutex::new(Vec::new()),
            },
        )
    }

    fn started(r: &Rec) -> Vec<&'static str> {
        r.started
            .lock()
            .unwrap()
            .iter()
            .map(|(p, _, _)| *p)
            .collect()
    }

    #[test]
    fn blocked_user_does_not_block_others() {
        let (s, pool, rec) = setup(10);
        s.submit(0, 1, 100, false, false, "a1");
        s.submit(0, 1, 100, false, false, "a2");
        s.submit(0, 2, 200, false, false, "b1");
        s.dispatch(&pool, &rec);
        assert_eq!(
            started(&rec),
            ["a1", "b1"],
            "второй запрос пользователя 1 ждёт, пользователь 2 — нет"
        );
        rec.started.lock().unwrap().retain(|(p, _, _)| *p != "a1");
        s.dispatch(&pool, &rec);
        assert_eq!(started(&rec), ["b1", "a2"]);
    }

    #[test]
    fn priority_then_arrival_and_sequential_group() {
        let (s, pool, rec) = setup(10);
        s.submit(0, 1, -5, true, false, "low");
        s.submit(5, 2, -5, true, false, "vip");
        s.submit(0, 3, -6, true, false, "other_chat");
        s.dispatch(&pool, &rec);
        assert_eq!(
            started(&rec),
            ["vip", "other_chat"],
            "в группе -5 по одному, VIP первым"
        );
        assert_eq!(s.counts(), (1, 2));
    }

    #[test]
    fn waits_for_model_and_notices() {
        let (s, pool, rec) = setup(1);
        s.submit(0, 1, 1, false, false, "first");
        s.submit(0, 2, 2, false, false, "second");
        let wake = s.dispatch(&pool, &rec);
        assert_eq!(started(&rec), ["first"]);
        assert!(wake.is_some_and(|w| w <= NOTICE_AFTER));
        {
            let mut st = s.lock();
            st.pending[0].enqueued = Instant::now() - NOTICE_AFTER - Duration::from_secs(1);
        }
        s.dispatch(&pool, &rec);
        assert_eq!(
            *rec.notices.lock().unwrap(),
            [("second", QueueNotice::WaitingForModel)]
        );
        s.dispatch(&pool, &rec);
        assert_eq!(rec.notices.lock().unwrap().len(), 1, "уведомление одно");
        {
            let mut st = s.lock();
            st.pending[0].enqueued = Instant::now() - DROP_AFTER;
        }
        s.dispatch(&pool, &rec);
        assert_eq!(
            rec.notices.lock().unwrap().last(),
            Some(&("second", QueueNotice::Dropped))
        );
        assert_eq!(s.counts(), (0, 1));
    }

    #[test]
    fn freed_model_lets_next_run() {
        let (s, pool, rec) = setup(1);
        s.submit(0, 1, 1, false, false, "first");
        s.submit(0, 2, 2, false, false, "second");
        s.dispatch(&pool, &rec);
        rec.started.lock().unwrap().clear(); // бронь и билет первого освобождены
        s.dispatch(&pool, &rec);
        assert_eq!(started(&rec), ["second"]);
    }
}
