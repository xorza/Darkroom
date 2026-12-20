//! The install-local **dense index space**: `NodeIdx`, `OutputIdx`,
//! `OutputAddr`, and the `…Idx` positions in the packed port columns. The
//! containers keyed by them are [`Col`](crate::containers::col::Col) and
//! [`IdxSet`](crate::containers::idx_set::IdxSet).
//!
//! This is an *index* space, not an identity space. The stable names are a node's
//! [`ProgramId`](crate::identity::program_id::ProgramId) and a port's index on it: they survive
//! installs, cross the host boundary, and may enter digests.
//!
//! Indices shift between compiles, so none may enter a digest, a persisted byte, or a
//! host-facing report.

use crate::containers::col::idx_type;

idx_type!(
    /// A node's position in the installed program's dense node vector.
    pub(crate) struct NodeIdx,
    "node index"
);

idx_type!(
    /// A position in the program's flat output pool.
    pub(crate) struct OutputIdx,
    "output pool index"
);

idx_type!(
    /// A position in the program's flat input column, packed one node's ports after another. A
    /// node owns a [`Span<InputIdx>`](crate::containers::col::Span); this names one port in it.
    pub(crate) struct InputIdx,
    "input column index"
);

idx_type!(
    /// A position in the program's flat event column, [`InputIdx`]'s counterpart for events.
    pub(crate) struct EventIdx,
    "event column index"
);

idx_type!(
    /// A position in the program's flat subscriber column, packed one event's subscribers after
    /// another.
    pub(crate) struct SubscriberIdx,
    "subscriber column index"
);

/// A program node's output interned into the dense index space: the hash-free form every per-run
/// edge walk uses, resolved once at compile across every compound boundary. Install-local like
/// [`NodeIdx`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct OutputAddr {
    pub(crate) node_idx: NodeIdx,
    pub(crate) port_idx: u32,
}
