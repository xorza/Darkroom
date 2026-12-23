//! [`KeptImage`]: a kept frame read back into RAM.

use crate::frame_store::stored_frame::StoredFrame;

/// A kept frame read back into RAM, and its planes where the decode cache maps them.
#[derive(Debug)]
pub(crate) struct KeptImage<I> {
    pub(crate) image: I,
    pub(crate) stored: StoredFrame,
}
