//! [`RamCounter`]: the RAM values hold, with what several of them share counted once.

use std::sync::Arc;

use hashbrown::HashSet;

/// Adds up what values hold, each shared allocation once, as Servo's [`MallocConditionalSizeOf`]
/// measures an `Arc` it has not measured yet. An allocation is known by its address, so every value
/// counted lives until the count is read.
///
/// [`MallocConditionalSizeOf`]: https://doc.servo.org/servo_malloc_size_of/trait.MallocConditionalSizeOf.html
#[derive(Debug, Default)]
pub struct RamCounter {
    bytes: usize,
    seen: HashSet<usize>,
}

impl RamCounter {
    /// Add the bytes the value counted holds alone.
    pub const fn add(&mut self, bytes: usize) {
        self.bytes += bytes;
    }

    /// Add what `shared` holds, through `count`, unless this counter has met it.
    pub fn share<T: ?Sized>(&mut self, shared: &Arc<T>, count: impl FnOnce(&T, &mut Self)) {
        if self.seen.insert(Arc::as_ptr(shared).cast::<()>().addr()) {
            count(shared, self);
        }
    }

    /// The bytes counted.
    pub const fn usage(&self) -> usize {
        self.bytes
    }

    /// Count from nothing again, in the same buffer.
    pub(crate) fn restart(&mut self) {
        self.bytes = 0;
        self.seen.clear();
    }
}
