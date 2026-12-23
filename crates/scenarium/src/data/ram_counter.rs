//! [`RamCounter`]: the RAM values hold, with what several of them share counted once.

use std::sync::Arc;

use hashbrown::HashSet;

use crate::data::ram_usage::RamUsage;

/// Adds up what values hold, each shared allocation once, as Servo's [`MallocConditionalSizeOf`]
/// measures an `Arc` it has not measured yet. An allocation is known by its address, so every value
/// counted lives until the count is read.
///
/// [`MallocConditionalSizeOf`]: https://doc.servo.org/servo_malloc_size_of/trait.MallocConditionalSizeOf.html
#[derive(Debug, Default)]
pub struct RamCounter {
    usage: RamUsage,
    seen: HashSet<usize>,
}

impl RamCounter {
    /// Add what the value counted holds alone.
    pub fn add(&mut self, usage: RamUsage) {
        self.usage += usage;
    }

    /// Add what `shared` holds, through `count`, unless this counter has met it.
    pub fn share<T: ?Sized>(&mut self, shared: &Arc<T>, count: impl FnOnce(&T, &mut Self)) {
        if self.seen.insert(Arc::as_ptr(shared).cast::<()>().addr()) {
            count(shared, self);
        }
    }

    pub const fn usage(&self) -> RamUsage {
        self.usage
    }

    /// Count from nothing again, in the same buffer.
    pub(crate) fn restart(&mut self) {
        self.usage = RamUsage::default();
        self.seen.clear();
    }
}
