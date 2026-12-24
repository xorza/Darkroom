//! Text of a source as a FITS header can state it.

/// `text` as a FITS header can state it: up to its first NUL, trimmed, every other character outside
/// 0x20 to 0x7e a `?`; `None` when nothing is left. A source holds what a capture program padded or
/// encoded wrong, which a header written from it would refuse, and the finished stack with it.
pub(crate) fn header_text(text: &str) -> Option<String> {
    let text = text.split('\0').next().unwrap_or_default().trim();
    (!text.is_empty()).then(|| {
        text.chars()
            .map(|char| if matches!(char, ' '..='~') { char } else { '?' })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use crate::io::header_text::header_text;

    #[test]
    fn text_is_held_to_what_a_header_states() {
        for (text, expected) in [
            ("M31", Some("M31")),
            (" M 31 \t", Some("M 31")),
            ("M31\0\0", Some("M31")),
            ("M31\0junk", Some("M31")),
            ("M\t31", Some("M?31")),
            ("Canon\u{fffd}", Some("Canon?")),
            ("~\u{7f}", Some("~?")),
            ("\0", None),
            ("  ", None),
            ("", None),
        ] {
            assert_eq!(header_text(text).as_deref(), expected, "{text:?}");
        }
    }
}
