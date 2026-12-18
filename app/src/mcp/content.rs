//! [`Content`]: what a tool answers with, in the protocol's JSON.

use std::{fmt, str};

use serde::ser::SerializeMap as _;
use serde::{Serialize, Serializer};

/// One block of a tool's answer.
#[derive(Debug, PartialEq)]
pub(crate) enum Content {
    Text(String),
    /// A picture, as the bytes of a PNG file.
    Png(Vec<u8>),
}

/// A finished call's answer, or the words that tell the agent what went wrong.
#[derive(Debug, PartialEq)]
pub(crate) struct ToolAnswer {
    pub(crate) content: Vec<Content>,
    pub(crate) is_error: bool,
}

/// Bytes as base64 text, in the standard alphabet with padding
/// ([RFC 4648](https://www.rfc-editor.org/rfc/rfc4648#section-4)), made as it is written.
#[derive(Debug)]
struct Base64<'a>(&'a [u8]);

impl ToolAnswer {
    pub(crate) fn error(message: String) -> Self {
        Self {
            content: vec![Content::Text(message)],
            is_error: true,
        }
    }
}

impl Serialize for Content {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        match self {
            Self::Text(text) => {
                map.serialize_entry("type", "text")?;
                map.serialize_entry("text", text)?;
            }
            Self::Png(bytes) => {
                map.serialize_entry("type", "image")?;
                map.serialize_entry("mimeType", "image/png")?;
                map.serialize_entry("data", &format_args!("{}", Base64(bytes)))?;
            }
        }
        map.end()
    }
}

impl fmt::Display for Base64<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        /// The digits made before each write: one write for each group of four costs more than
        /// making it.
        const DIGITS: usize = 1024;
        let mut digits = [0u8; DIGITS];
        for run in self.0.chunks(DIGITS / 4 * 3) {
            for (group, out) in run.chunks(3).zip(digits.as_chunks_mut::<4>().0) {
                let byte = |idx: usize| group.get(idx).copied().unwrap_or(0);
                let bits = u32::from_be_bytes([0, byte(0), byte(1), byte(2)]);
                for (idx, digit) in out.iter_mut().enumerate() {
                    // A group of `n` bytes fills `n + 1` digits; the rest is padding.
                    *digit = if idx <= group.len() {
                        ALPHABET[(bits >> (18 - 6 * idx)) as usize & 0x3F]
                    } else {
                        b'='
                    };
                }
            }
            let made = &digits[..run.len().div_ceil(3) * 4];
            f.write_str(str::from_utf8(made).expect("base64 digits are ASCII"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::mcp::content::{Base64, Content};

    /// The test vectors of RFC 4648, section 10, and a run past one write: 768 bytes fill 1024
    /// digits, and the 769th starts a second write of two digits and two of padding. 0xFB, 0xFF is
    /// 111110 111111 1111(00): `+`, `/`, `8`.
    #[test]
    fn base64_is_rfc_4648s() {
        for (bytes, text) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(Base64(bytes.as_bytes()).to_string(), text);
        }
        assert_eq!(Base64(&[0xFB, 0xFF]).to_string(), "+/8=");
        let long = Base64(&[0; 769]).to_string();
        assert_eq!(long, format!("{}AA==", "A".repeat(1024)));
    }

    #[test]
    fn a_block_is_typed_text_or_a_png() {
        let blocks = [Content::Text("a \"b\"".into()), Content::Png(b"foo".into())];
        assert_eq!(
            serde_json::to_value(blocks).unwrap(),
            json!([
                { "type": "text", "text": "a \"b\"" },
                { "type": "image", "mimeType": "image/png", "data": "Zm9v" },
            ])
        );
    }
}
