//! Android передаёт TLS-верификатору контекст приложения до запуска Tauri.

use jni::EnvUnowned;
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::JObject;

#[jni::jni_mangle("dev.snapmatch.app.MainActivity")]
pub fn initCertificateVerifier<'local>(
    mut env: EnvUnowned<'local>,
    _activity: JObject<'local>,
    context: JObject<'local>,
) {
    env.with_env(|env| rustls_platform_verifier::android::init_with_env(env, context))
        .resolve::<ThrowRuntimeExAndDefault>();
}
