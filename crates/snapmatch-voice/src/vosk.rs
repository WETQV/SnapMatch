//! Локальный Vosk. Библиотека `libvosk` загружается при первом использовании,
//! а не линкуется при сборке: сборке ничего не нужно, а без библиотеки бот
//! просто объясняет, куда её положить.
//!
//! Единственное место с `unsafe` в проекте: вызовы C API Vosk.
#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use libloading::Library;

#[cfg(target_os = "windows")]
pub const LIB_NAME: &str = "libvosk.dll";
#[cfg(target_os = "macos")]
pub const LIB_NAME: &str = "libvosk.dylib";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const LIB_NAME: &str = "libvosk.so";

type ModelNew = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type Free = unsafe extern "C" fn(*mut c_void);
type RecNew = unsafe extern "C" fn(*mut c_void, f32) -> *mut c_void;
type Accept = unsafe extern "C" fn(*mut c_void, *const i16, i32) -> i32;
type Final = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type LogLevel = unsafe extern "C" fn(i32);

struct Api {
    model_new: ModelNew,
    model_free: Free,
    rec_new: RecNew,
    rec_free: Free,
    accept: Accept,
    final_result: Final,
    /// Держим библиотеку, пока живы указатели на её функции.
    _lib: Library,
    path: PathBuf,
}

impl Api {
    fn load(path: &Path) -> Result<Self, String> {
        // SAFETY: загружаем libvosk; её инициализация не имеет побочных эффектов кроме своих.
        let lib = unsafe { open(path) }.map_err(|e| e.to_string())?;
        // SAFETY: сигнатуры совпадают с vosk_api.h.
        unsafe {
            let api = Self {
                model_new: *lib
                    .get::<ModelNew>(b"vosk_model_new\0")
                    .map_err(|e| e.to_string())?,
                model_free: *lib
                    .get::<Free>(b"vosk_model_free\0")
                    .map_err(|e| e.to_string())?,
                rec_new: *lib
                    .get::<RecNew>(b"vosk_recognizer_new\0")
                    .map_err(|e| e.to_string())?,
                rec_free: *lib
                    .get::<Free>(b"vosk_recognizer_free\0")
                    .map_err(|e| e.to_string())?,
                accept: *lib
                    .get::<Accept>(b"vosk_recognizer_accept_waveform_s\0")
                    .map_err(|e| e.to_string())?,
                final_result: *lib
                    .get::<Final>(b"vosk_recognizer_final_result\0")
                    .map_err(|e| e.to_string())?,
                path: path.to_path_buf(),
                _lib: lib,
            };
            // Тише: Kaldi по умолчанию пишет в stderr много служебного.
            if let Ok(f) = api._lib.get::<LogLevel>(b"vosk_set_log_level\0") {
                f(-1);
            }
            Ok(api)
        }
    }
}

/// # Safety
/// Загрузка динамической библиотеки выполняет её конструкторы.
unsafe fn open(path: &Path) -> Result<Library, libloading::Error> {
    #[cfg(windows)]
    {
        // Зависимости libvosk.dll (libstdc++ и др.) лежат рядом с ней.
        // SAFETY: см. выше.
        unsafe {
            libloading::os::windows::Library::load_with_flags(
                path,
                libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH,
            )
            .map(Into::into)
        }
    }
    #[cfg(not(windows))]
    {
        // SAFETY: см. выше.
        unsafe { Library::new(path) }
    }
}

struct Model {
    api: Arc<Api>,
    ptr: *mut c_void,
    path: PathBuf,
}

// SAFETY: модель Vosk неизменяема после загрузки и рассчитана на общий доступ из
// нескольких распознавателей в разных потоках (так её использует vosk-server).
unsafe impl Send for Model {}
// SAFETY: см. выше.
unsafe impl Sync for Model {}

impl Drop for Model {
    fn drop(&mut self) {
        // SAFETY: ptr получен из vosk_model_new и освобождается один раз.
        unsafe { (self.api.model_free)(self.ptr) }
    }
}

/// Где искать библиотеку: рядом с программой, в данных SnapMatch, рядом с моделями, затем системные пути.
pub fn candidates(base_dir: &Path, model_path: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        v.push(dir.join(LIB_NAME));
        v.push(dir.join("vosk").join(LIB_NAME));
    }
    v.push(base_dir.join("assets").join("vosk").join(LIB_NAME));
    v.push(base_dir.join(LIB_NAME));
    if let Some(parent) = model_path.parent() {
        v.push(parent.join(LIB_NAME));
    }
    v
}

#[derive(Default)]
pub struct Vosk {
    api: Mutex<Option<Arc<Api>>>,
    model: Mutex<Option<Arc<Model>>>,
}

impl std::fmt::Debug for Vosk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vosk").finish_non_exhaustive()
    }
}

impl Vosk {
    fn api(&self, base_dir: &Path, model_path: &Path) -> Result<Arc<Api>, String> {
        let mut guard = self
            .api
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(api) = guard.as_ref() {
            return Ok(Arc::clone(api));
        }
        let mut errors = Vec::new();
        let found = candidates(base_dir, model_path)
            .into_iter()
            .filter(|p| p.exists())
            .collect::<Vec<_>>();
        // Последняя попытка — по имени, через системные пути (LD_LIBRARY_PATH, PATH, /usr/lib).
        for path in found
            .iter()
            .map(PathBuf::as_path)
            .chain(std::iter::once(Path::new(LIB_NAME)))
        {
            match Api::load(path) {
                Ok(api) => {
                    tracing::info!(path = %api.path.display(), "Vosk загружен");
                    let api = Arc::new(api);
                    *guard = Some(Arc::clone(&api));
                    return Ok(api);
                }
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
        tracing::debug!(?errors, "libvosk не загрузилась");
        Err(format!(
            "библиотека Vosk ({LIB_NAME}) не найдена. Положите её рядом с программой или в {}",
            base_dir.join("assets").join("vosk").display()
        ))
    }

    /// Найдена ли библиотека (для меню; загружает её, если ещё нет).
    pub fn library(&self, base_dir: &Path, model_path: &Path) -> Result<PathBuf, String> {
        self.api(base_dir, model_path).map(|a| a.path.clone())
    }

    fn model(&self, base_dir: &Path, model_path: &Path) -> Result<Arc<Model>, String> {
        let api = self.api(base_dir, model_path)?;
        let mut guard = self
            .model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(m) = guard.as_ref()
            && m.path == model_path
        {
            return Ok(Arc::clone(m));
        }
        if !model_path.is_dir() {
            return Err(format!("модель Vosk не найдена: {}", model_path.display()));
        }
        let c_path = CString::new(model_path.to_string_lossy().as_bytes())
            .map_err(|_| "путь к модели содержит нулевой байт".to_owned())?;
        // SAFETY: c_path живёт до конца вызова; функция возвращает NULL при ошибке.
        let ptr = unsafe { (api.model_new)(c_path.as_ptr()) };
        if ptr.is_null() {
            return Err(format!(
                "Vosk не смог загрузить модель из {}",
                model_path.display()
            ));
        }
        tracing::info!(path = %model_path.display(), "модель Vosk загружена");
        let model = Arc::new(Model {
            api,
            ptr,
            path: model_path.to_path_buf(),
        });
        *guard = Some(Arc::clone(&model));
        Ok(model)
    }

    /// Распознать PCM 16 кГц моно. Блокирующий вызов: запускать в `spawn_blocking`.
    pub fn transcribe(
        &self,
        base_dir: &Path,
        model_path: &Path,
        pcm: &[i16],
    ) -> Result<String, String> {
        let model = self.model(base_dir, model_path)?;
        let api = &model.api;
        // SAFETY: model.ptr жив (Arc), распознаватель освобождается ниже ровно один раз.
        let rec = unsafe { (api.rec_new)(model.ptr, crate::audio::SAMPLE_RATE as f32) };
        if rec.is_null() {
            return Err("Vosk не создал распознаватель".into());
        }
        struct Rec<'a>(&'a Api, *mut c_void);
        impl Drop for Rec<'_> {
            fn drop(&mut self) {
                // SAFETY: указатель из vosk_recognizer_new.
                unsafe { (self.0.rec_free)(self.1) }
            }
        }
        let rec = Rec(api, rec);
        for chunk in pcm.chunks(8000) {
            let len = i32::try_from(chunk.len()).unwrap_or(i32::MAX);
            // SAFETY: chunk — валидный срез i16 длиной len.
            unsafe { (api.accept)(rec.1, chunk.as_ptr(), len) };
        }
        // SAFETY: строка принадлежит распознавателю и валидна до его освобождения; копируем сразу.
        let json = unsafe {
            let p = (api.final_result)(rec.1);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        drop(rec);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
        Ok(v["text"].as_str().unwrap_or_default().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_library_is_a_clear_error() {
        let v = Vosk::default();
        let dir = std::env::temp_dir().join("snapmatch-no-vosk-here");
        // В CI libvosk нет; если вдруг есть в системе — тест ничего не утверждает.
        if let Err(e) = v.library(&dir, &dir.join("model")) {
            assert!(e.contains(LIB_NAME), "{e}");
        }
    }
}
