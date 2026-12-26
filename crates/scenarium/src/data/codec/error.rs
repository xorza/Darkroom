//! What a custom-value codec hands back when it fails.

use std::error;

/// The failure a [`CustomValueCodec`](crate::data::codec::CustomValueCodec) hands back. Codecs
/// are written outside this crate, so the error stays the implementor's to name; this only asks
/// that it can cross a thread and be reported.
pub type ValueCodecError = Box<dyn error::Error + Send + Sync>;
