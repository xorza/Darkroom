//! An identifier's words, as a persisted name and as a label.

/// A word starts at a capital after a lowercase letter or a digit, and at the last capital of a
/// run before a lowercase letter, so an acronym stays whole.
fn words(ident: &str) -> Vec<&str> {
    let chars: Vec<(usize, char)> = ident.char_indices().collect();
    let mut words = Vec::new();
    let mut start = 0;
    for (idx, &(at, c)) in chars.iter().enumerate().skip(1) {
        let prev = chars[idx - 1].1;
        let next_lower = chars
            .get(idx + 1)
            .is_some_and(|(_, next)| next.is_lowercase());
        let starts_word = c.is_uppercase()
            && (prev.is_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_uppercase() && next_lower));
        if starts_word {
            words.push(&ident[start..at]);
            start = at;
        }
    }
    words.push(&ident[start..]);
    words
}

/// The words lowercase and joined by `_`, what a saved document names a variant.
pub(crate) fn snake_case(ident: &str) -> String {
    words(ident).join("_").to_lowercase()
}

/// The words as they stand and joined by spaces, what a person reads. `name` overrides one with a
/// mixed-case acronym, as `Hdr`.
pub(crate) fn title_case(ident: &str) -> String {
    words(ident).join(" ")
}

#[cfg(test)]
mod tests {
    use crate::words::{snake_case, title_case};

    #[test]
    fn an_identifier_splits_into_words_once_for_both_forms() {
        for (ident, snake, title) in [
            ("AutoStf", "auto_stf", "Auto Stf"),
            ("HTTPServer", "http_server", "HTTP Server"),
            ("ServeHTTP", "serve_http", "Serve HTTP"),
            ("Rgb8Bit", "rgb8_bit", "Rgb8 Bit"),
            (
                "CombineMethodChoice",
                "combine_method_choice",
                "Combine Method Choice",
            ),
            ("Mode", "mode", "Mode"),
            ("A", "a", "A"),
        ] {
            assert_eq!(snake_case(ident), snake, "{ident}");
            assert_eq!(title_case(ident), title, "{ident}");
        }
    }
}
