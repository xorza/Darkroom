//! The bundle the update hands down.

use crate::gui::frame::requests::Requests;

/// What one level of the update takes: what it reads, and where it puts what it asks for. A level
/// adds to `ctx` and hands the rest down through [`Self::with`]. The record asks for nothing but
/// through its rows, so it takes the context alone.
///
/// A stage lasts until a drain, which needs the document its context reads. The fields are public so a function borrows them apart. Refused:
/// `out` inside the `Copy` context chain, which takes `Copy` from every context.
#[derive(Debug)]
pub(crate) struct Stage<'a, C> {
    pub(crate) ctx: C,
    pub(crate) out: &'a mut Requests,
}

impl<C> Stage<'_, C> {
    /// This stage for the level below, which reads `ctx`.
    pub(crate) const fn with<N>(&mut self, ctx: N) -> Stage<'_, N> {
        Stage {
            ctx,
            out: &mut *self.out,
        }
    }
}
