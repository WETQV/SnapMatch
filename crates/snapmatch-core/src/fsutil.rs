//! Атомарная запись файлов: временный файл в той же папке, `fsync`, затем rename.

use std::io::Write as _;
use std::path::Path;

/// Записывает `bytes` в `path` так, что при сбое остаётся либо старый, либо новый файл.
/// Если `backup` и файл уже есть, перед заменой его копия кладётся в `<path>.bak`.
pub fn write_atomic(path: &Path, bytes: &[u8], backup: bool) -> std::io::Result<()> {
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".snapmatch-")
        .suffix(".tmp")
        .tempfile_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if backup && path.exists() {
        let mut bak = path.as_os_str().to_owned();
        bak.push(".bak");
        std::fs::copy(path, bak)?;
    }
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// JSON с отступом в 4 пробела и без экранирования не-ASCII, как `json.dump(indent=4, ensure_ascii=False)`.
pub fn to_python_json(value: &serde_json::Value) -> serde_json::Result<Vec<u8>> {
    let mut out = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    serde::Serialize::serialize(value, &mut ser)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_and_backs_up() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        write_atomic(&p, b"one", true).unwrap();
        assert!(!dir.path().join("config.json.bak").exists());
        write_atomic(&p, b"two", true).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        assert_eq!(
            std::fs::read(dir.path().join("config.json.bak")).unwrap(),
            b"one"
        );
    }

    #[test]
    fn python_style_json() {
        let v = serde_json::json!({"a": [1, {"b": "ключ"}], "c": []});
        let s = String::from_utf8(to_python_json(&v).unwrap()).unwrap();
        assert_eq!(
            s,
            "{\n    \"a\": [\n        1,\n        {\n            \"b\": \"ключ\"\n        }\n    ],\n    \"c\": []\n}"
        );
    }
}
