//! Связь между Rust-ботом и foreground service. Храним контекст приложения, не Activity.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, bail};
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{Global, JClass, JObject};
use jni::sys::{JNI_TRUE, jboolean, jlong};
use jni::{EnvUnowned, JavaVM, jni_sig, jni_str};
use tauri::{AppHandle, Manager as _, WebviewWindowBuilder};
use tokio::sync::{Notify, oneshot};
use tokio_util::sync::CancellationToken;

struct Bridge {
    vm: JavaVM,
    service: Global<JClass<'static>>,
    context: Global<JObject<'static>>,
}

static BRIDGE: OnceLock<Bridge> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();
static WINDOW_VISIBLE: AtomicBool = AtomicBool::new(false);
static WINDOW_SHOWN: Notify = Notify::const_new();

struct Session {
    id: i64,
    cancel: CancellationToken,
    ready: Option<oneshot::Sender<bool>>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn session() -> std::sync::MutexGuard<'static, Option<Session>> {
    SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[jni::jni_mangle("dev.snapmatch.app.MainActivity")]
pub fn initAndroid<'local>(
    mut env: EnvUnowned<'local>,
    _activity: JObject<'local>,
    context: JObject<'local>,
    service: JClass<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        if BRIDGE.get().is_none() {
            let app_context = env.new_global_ref(&context)?;
            rustls_platform_verifier::android::init_with_env(env, context)?;
            let _ = BRIDGE.set(Bridge {
                vm: env.get_java_vm()?,
                service: env.new_global_ref(service)?,
                context: app_context,
            });
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

pub fn set_app(handle: AppHandle) {
    let _ = APP.set(handle);
}

#[jni::jni_mangle("dev.snapmatch.app.MainActivity")]
pub fn attachWindow<'local>(_env: EnvUnowned<'local>, _activity: JObject<'local>) {
    let Some(app) = APP.get() else { return }; // Первое окно создаёт Tauri при запуске.
    let _ = app.run_on_main_thread(move || {
        if app.get_webview_window("main").is_some() {
            return;
        }
        let result = WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])
            .and_then(WebviewWindowBuilder::build);
        if let Err(e) = result {
            tracing::error!(error = %e, "не удалось восстановить Android-окно");
        }
    });
}

#[jni::jni_mangle("dev.snapmatch.app.MainActivity")]
pub fn setWindowVisible<'local>(
    _env: EnvUnowned<'local>,
    _activity: JObject<'local>,
    visible: jboolean,
) {
    let visible = visible == JNI_TRUE;
    WINDOW_VISIBLE.store(visible, Relaxed);
    if visible {
        WINDOW_SHOWN.notify_one();
    }
}

pub fn window_visible() -> bool {
    WINDOW_VISIBLE.load(Relaxed)
}

/// Возвращает true при пробуждении после скрытия окна, чтобы отправить свежий снимок.
pub async fn wait_for_window() -> bool {
    if window_visible() {
        return false;
    }
    while !window_visible() {
        WINDOW_SHOWN.notified().await;
    }
    true
}

fn service_call(method: &'static jni::strings::JNIStr, id: i64) -> anyhow::Result<()> {
    let bridge = BRIDGE.get().context("Android-сервис не инициализирован")?;
    bridge.vm.attach_current_thread_for_scope(|env| {
        env.call_static_method(
            &bridge.service,
            method,
            jni_sig!("(Landroid/content/Context;J)V"),
            &[(&bridge.context).into(), id.into()],
        )?;
        Ok(())
    })
}

/// Только одна сессия на процесс. Идентификатор защищает новый запуск от запоздалой
/// остановки предыдущего сервиса или нажатия на старое уведомление.
pub struct Background {
    id: i64,
    ready: oneshot::Receiver<bool>,
}

impl Background {
    pub fn new(cancel: CancellationToken) -> Self {
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let id = NEXT.fetch_add(1, Relaxed);
        let (tx, ready) = oneshot::channel();
        *session() = Some(Session {
            id,
            cancel,
            ready: Some(tx),
        });
        Self { id, ready }
    }

    pub async fn start(&mut self) -> anyhow::Result<()> {
        service_call(jni_str!("start"), self.id)?;
        if !matches!(
            tokio::time::timeout(Duration::from_secs(8), &mut self.ready).await,
            Ok(Ok(true))
        ) {
            bail!("Android не запустил фоновый сервис. Открой SnapMatch и попробуй снова.");
        }
        Ok(())
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        *session() = None;
        if let Err(e) = service_call(jni_str!("finish"), self.id) {
            tracing::warn!(error = %e, "не удалось завершить Android-сервис");
        }
    }
}

#[jni::jni_mangle("dev.snapmatch.app.BotService")]
pub fn nativeReady<'local>(
    _env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    ok: jboolean,
) {
    if let Some(active) = session().as_mut().filter(|s| s.id == id)
        && let Some(ready) = active.ready.take()
    {
        let _ = ready.send(ok == JNI_TRUE);
    }
}

#[jni::jni_mangle("dev.snapmatch.app.BotService")]
pub fn nativeStop<'local>(_env: EnvUnowned<'local>, _class: JClass<'local>, id: jlong) {
    if let Some(active) = session().as_ref().filter(|s| s.id == id) {
        active.cancel.cancel();
    }
}
