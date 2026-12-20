//! Which state of a graph's node set a cache was swept at.

/// Changes whenever a graph's node set changes. Revisions are per graph, so a cache that uses
/// one must not outlive its graph's pane.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GraphRevision(u64);

impl GraphRevision {
    pub(crate) const fn next(self) -> Self {
        Self(self.0 + 1)
    }
}
