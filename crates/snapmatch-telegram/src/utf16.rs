//! Смещения сущностей Telegram заданы в кодовых единицах UTF-16. 1.0.x резал строку
//! по символам Python, и при эмодзи перед упоминанием вырезал не то.

/// Байтовый индекс в `text`, соответствующий смещению `units` UTF-16. За концом строки — длина.
pub fn byte_index(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
    }
    text.len()
}

/// Подстрока сущности.
pub fn slice(text: &str, offset: usize, length: usize) -> &str {
    let start = byte_index(text, offset);
    let end = byte_index(text, offset + length).max(start);
    &text[start..end]
}

/// Текст без указанных диапазонов (UTF-16), диапазоны могут пересекаться.
pub fn strip_spans(text: &str, spans: &[(usize, usize)]) -> String {
    let mut spans: Vec<(usize, usize)> = spans
        .iter()
        .map(|&(s, e)| (byte_index(text, s), byte_index(text, e)))
        .collect();
    spans.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (start, end) in spans {
        if start > last {
            out.push_str(&text[last..start]);
        }
        last = last.max(end);
    }
    out.push_str(&text[last.min(text.len())..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_before_mention() {
        // 😀 = 2 единицы UTF-16, поэтому @bot начинается со смещения 3, а не 2.
        let text = "😀 @bot привет";
        assert_eq!(slice(text, 3, 4), "@bot");
        assert_eq!(strip_spans(text, &[(3, 7)]), "😀  привет");
    }

    #[test]
    fn out_of_range_is_safe() {
        assert_eq!(slice("abc", 2, 10), "c");
        assert_eq!(slice("abc", 10, 1), "");
        assert_eq!(strip_spans("abc", &[(1, 2), (0, 1)]), "c");
    }
}
