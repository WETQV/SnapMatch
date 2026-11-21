//! Текст из прикреплённых файлов: простой текст и код, docx, odt, pdf.
//! Результат идёт модели вместе с подписью к файлу.

use std::io::Read as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Docx,
    Odt,
    Pdf,
}

const TEXT_EXT: &[&str] = &[
    "txt",
    "text",
    "md",
    "markdown",
    "rst",
    "csv",
    "tsv",
    "json",
    "jsonl",
    "ndjson",
    "xml",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "log",
    "sql",
    "html",
    "htm",
    "css",
    "scss",
    "js",
    "mjs",
    "ts",
    "tsx",
    "jsx",
    "svelte",
    "vue",
    "py",
    "rs",
    "go",
    "java",
    "kt",
    "kts",
    "c",
    "h",
    "cpp",
    "cc",
    "hpp",
    "cs",
    "php",
    "rb",
    "sh",
    "bash",
    "zsh",
    "ps1",
    "bat",
    "cmd",
    "swift",
    "lua",
    "r",
    "dart",
    "scala",
    "tex",
    "srt",
    "vtt",
    "env",
    "properties",
    "gradle",
    "proto",
    "graphql",
];
const TEXT_NAMES: &[&str] = &[
    "dockerfile",
    "makefile",
    "readme",
    "license",
    ".gitignore",
    ".editorconfig",
];
const TEXT_MIME: &[&str] = &[
    "application/json",
    "application/xml",
    "application/x-yaml",
    "application/yaml",
    "application/sql",
    "application/javascript",
    "application/x-sh",
    "application/toml",
    "application/x-subrip",
];

/// Что за файл, по имени и MIME. `None` — такой файл бот не читает.
pub fn kind(name: Option<&str>, mime: Option<&str>) -> Option<Kind> {
    let name = name.unwrap_or_default().to_lowercase();
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();
    let mime = mime.unwrap_or_default().to_lowercase();
    match ext {
        "docx" => return Some(Kind::Docx),
        "odt" => return Some(Kind::Odt),
        "pdf" => return Some(Kind::Pdf),
        _ => {}
    }
    match mime.as_str() {
        "application/pdf" => return Some(Kind::Pdf),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
            return Some(Kind::Docx);
        }
        "application/vnd.oasis.opendocument.text" => return Some(Kind::Odt),
        _ => {}
    }
    let text = TEXT_EXT.contains(&ext)
        || TEXT_NAMES.contains(&name.as_str())
        || mime.starts_with("text/")
        || TEXT_MIME.contains(&mime.as_str());
    text.then_some(Kind::Text)
}

/// Текст файла и признак обрезки.
pub fn extract(kind: Kind, bytes: &[u8], max_chars: usize) -> Result<(String, bool), String> {
    let text = match kind {
        Kind::Text => decode_text(bytes)?,
        Kind::Docx => xml_text(
            &zip_entry(bytes, "word/document.xml")?,
            Some("w:t"),
            &["w:p"],
            &["w:tab"],
            &["w:br", "w:cr"],
        ),
        Kind::Odt => xml_text(
            &zip_entry(bytes, "content.xml")?,
            None,
            &["text:p", "text:h"],
            &["text:tab"],
            &["text:line-break"],
        ),
        Kind::Pdf => pdf_text(bytes)?,
    };
    let text = tidy(&text);
    if text.trim().is_empty() {
        return Err("в файле не нашлось текста".into());
    }
    Ok(cut(text, max_chars))
}

/// Как файл показывается модели (и хранится в истории).
pub fn for_model(name: &str, text: &str, truncated: bool) -> String {
    let note = if truncated {
        "\n[Файл обрезан: показано начало]"
    } else {
        ""
    };
    format!("[Файл {name}]\n{text}{note}\n[Конец файла {name}]")
}

fn cut(text: String, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        Some((i, _)) => (text[..i].to_owned(), true),
        None => (text, false),
    }
}

/// Лишние пустые строки и пробелы в конце строк.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines().map(str::trim_end) {
        if line.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_owned()
}

fn decode_text(bytes: &[u8]) -> Result<String, String> {
    let (enc, bom) = encoding_rs::Encoding::for_bom(bytes).unwrap_or((encoding_rs::UTF_8, 0));
    let body = &bytes[bom..];
    if enc == encoding_rs::UTF_8 {
        if body.iter().take(8192).any(|b| *b == 0) {
            return Err("файл похож на двоичный, а не на текст".into());
        }
        if let Ok(s) = std::str::from_utf8(body) {
            return Ok(s.to_owned());
        }
        // Не UTF-8: чаще всего старые русские файлы из Windows.
        let (s, _, bad) = encoding_rs::WINDOWS_1251.decode(body);
        return if bad {
            Err("не удалось определить кодировку".into())
        } else {
            Ok(s.into_owned())
        };
    }
    let (s, _, _) = enc.decode(body);
    Ok(s.into_owned())
}

/// Распакованная часть офисного файла; не больше 32 МБ, чтобы «zip-бомба» не съела память.
fn zip_entry(bytes: &[u8], name: &str) -> Result<String, String> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|_| "файл повреждён или это не документ".to_owned())?;
    let entry = archive
        .by_name(name)
        .map_err(|_| "в документе нет текста".to_owned())?;
    let mut out = String::new();
    entry
        .take(LIMIT)
        .read_to_string(&mut out)
        .map_err(|_| "не удалось прочитать документ".to_owned())?;
    Ok(out)
}

/// Текст из XML офисного документа. `only` — брать текст только внутри этого тега (docx: `w:t`).
fn xml_text(
    xml: &str,
    only: Option<&str>,
    paragraphs: &[&str],
    tabs: &[&str],
    breaks: &[&str],
) -> String {
    let mut out = String::new();
    let mut inside = only.is_none();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        if inside {
            out.push_str(&unescape(&rest[..lt]));
        }
        let Some(gt) = rest[lt..].find('>') else {
            break;
        };
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or_default();
        if let Some(t) = only
            && name == t
        {
            inside = !closing && !tag.ends_with('/');
            continue;
        }
        if closing && paragraphs.contains(&name) {
            out.push('\n');
        } else if !closing && tabs.contains(&name) {
            out.push('\t');
        } else if !closing && breaks.contains(&name) {
            out.push('\n');
        } else if !closing && name == "text:s" {
            out.push(' ');
        }
    }
    out
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let Some(semi) = tail.find(';').filter(|i| *i <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn pdf_text(bytes: &[u8]) -> Result<String, String> {
    // Разборщик PDF может паниковать на кривых файлах: ловим, чтобы не уронить обработку.
    let data = bytes.to_vec();
    match std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&data)) {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(_)) | Err(_) => {
            Err("не удалось прочитать PDF (возможно, он зашифрован или это скан)".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn zip_with(name: &str, body: &str) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(body.as_bytes()).unwrap();
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn detects_kinds() {
        assert_eq!(kind(Some("notes.TXT"), None), Some(Kind::Text));
        assert_eq!(
            kind(Some("main.rs"), Some("application/octet-stream")),
            Some(Kind::Text)
        );
        assert_eq!(kind(Some("Dockerfile"), None), Some(Kind::Text));
        assert_eq!(kind(Some("x"), Some("text/plain")), Some(Kind::Text));
        assert_eq!(kind(Some("отчёт.docx"), None), Some(Kind::Docx));
        assert_eq!(kind(None, Some("application/pdf")), Some(Kind::Pdf));
        assert_eq!(kind(Some("song.mp3"), Some("audio/mpeg")), None);
        assert_eq!(kind(Some("app.exe"), None), None);
    }

    #[test]
    fn text_encodings() {
        assert_eq!(
            extract(Kind::Text, "\u{feff}привет\n\n\n\nмир  ".as_bytes(), 100)
                .unwrap()
                .0,
            "привет\n\nмир"
        );
        let cp1251 = encoding_rs::WINDOWS_1251.encode("Привет, мир").0;
        assert_eq!(extract(Kind::Text, &cp1251, 100).unwrap().0, "Привет, мир");
        assert!(extract(Kind::Text, b"\x00\x01\x02bin", 100).is_err());
        assert!(extract(Kind::Text, b"   \n ", 100).is_err());
        assert_eq!(
            extract(Kind::Text, "абвгд".as_bytes(), 3).unwrap(),
            ("абв".into(), true)
        );
    }

    #[test]
    fn docx_and_odt() {
        let docx = zip_with(
            "word/document.xml",
            r#"<w:document><w:body><w:p><w:r><w:t>Привет</w:t></w:r><w:r><w:tab/><w:t xml:space="preserve"> &amp; пока</w:t></w:r></w:p><w:p><w:r><w:instrText>PAGE</w:instrText><w:t>Второй</w:t></w:r></w:p></w:body></w:document>"#,
        );
        assert_eq!(
            extract(Kind::Docx, &docx, 1000).unwrap().0,
            "Привет\t & пока\nВторой"
        );
        let odt = zip_with(
            "content.xml",
            r#"<office:text><text:h>Заголовок</text:h><text:p>Строка<text:s/>один &#x2014; два</text:p></office:text>"#,
        );
        assert_eq!(
            extract(Kind::Odt, &odt, 1000).unwrap().0,
            "Заголовок\nСтрока один \u{2014} два"
        );
        assert!(extract(Kind::Docx, b"not a zip", 1000).is_err());
    }

    #[test]
    fn reads_pdf() {
        let pdf = include_bytes!("../tests/fixtures/hello.pdf");
        assert_eq!(extract(Kind::Pdf, pdf, 1000).unwrap().0, "Hello PDF 42");
    }

    #[test]
    fn broken_pdf_is_an_error_not_a_panic() {
        assert!(extract(Kind::Pdf, b"%PDF-1.4 garbage", 1000).is_err());
    }

    #[test]
    fn model_wrapper() {
        assert_eq!(
            for_model("a.txt", "x", false),
            "[Файл a.txt]\nx\n[Конец файла a.txt]"
        );
        assert!(for_model("a.txt", "x", true).contains("обрезан"));
    }
}
