//! Small display formatters shared across the GUI. Every reader of a magnitude or a constant (the
//! status bar, a node's footer and fields, the inspector, a preview card's info strip) formats
//! through here, so the same value never renders two ways.

pub(crate) mod bytes;
pub(crate) mod elapsed;
pub(crate) mod gesture_keys;
pub(crate) mod path_preview;
pub(crate) mod percent;
pub(crate) mod pixel_size;
pub(crate) mod shown_value;
pub(crate) mod type_label;

use std::io::Cursor;
use std::str;

/// The integer part `value` prints with at `precision` decimals, read off the formatter itself so a
/// unit decision agrees with the digits the label then shows — including where they round up. A
/// stack buffer, because every caller formats once per frame.
fn printed_integer_part(value: f64, precision: usize) -> u64 {
    use std::io::Write as _;
    let mut buffer = [0u8; 48];
    let mut cursor = Cursor::new(&mut buffer[..]);
    write!(cursor, "{value:.precision$}").expect("48 bytes hold every magnitude formatted here");
    let len = usize::try_from(cursor.position()).expect("the cursor sits inside the buffer");
    let printed = &buffer[..len];
    let integer = printed
        .split(|&byte| byte == b'.')
        .next()
        .unwrap_or(printed);
    str::from_utf8(integer)
        .ok()
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(u64::MAX)
}

/// The most characters a name's inline editor takes, a node's title or a compound's tab.
pub(crate) const NAME_MAX_CHARS: usize = 32;

/// What a node is called on every surface that names it, given its title ([`Scope::title`], or
/// [`GhostNode::title`] for a ghost node): that title, or "Unnamed" for a blank one, so no surface
/// reads blank and none invents a word of its own.
///
/// [`Scope::title`]: scenarium::Scope::title
/// [`GhostNode::title`]: scenarium::GhostNode::title
pub(crate) const fn node_name(name: &str) -> &str {
    if name.is_empty() { "Unnamed" } else { name }
}

#[cfg(test)]
mod tests;
