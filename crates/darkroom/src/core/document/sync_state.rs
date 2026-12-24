//! [`SyncState`]: where a copy of a library compound stands against the library.
//!
//! - **A copy remembers both digests of its last share** ([`Synced`]): the library's definition and
//!   the copy's, which differ from the start, as entering a document takes out the output paths and
//!   fills in this library's defaults. Each is read against its own side's current digest, so
//!   neither form passes for an edit. Refused: one digest for both, by which a copy nobody edited
//!   reads changed here and stops following; version numbers, which order two copies and say
//!   nothing of a third made beside them.
//! - **The library's half holds the definition's own digest beside the whole one**
//!   ([`LibraryDigest`]), so a definition that moved only by a compound it places is told from one
//!   that changed itself, whichever of the two copies was updated since. Refused: working it out
//!   from the whole digests of the last shares, which are of different moments once one compound
//!   updates alone.
//! - **A change of form that is no edit settles the copy**: a load, a save and a reconcile rewrite
//!   paths, defaults and ghosts, and each takes the copies untouched before it for untouched after
//!   it ([`Document::settle`](crate::core::document::Document::settle)). So a file holds the digest
//!   of the form it writes.

use scenarium::{CompoundDigest, CompoundId, GraphSet};
use serde::{Deserialize, Serialize};

/// What a library definition was, as a file of the library held it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LibraryDigest {
    /// Over the definition and each one it places.
    pub(crate) whole: CompoundDigest,
    /// Over the definition alone ([`GraphSet::own_digest`]).
    pub(crate) own: CompoundDigest,
}

impl LibraryDigest {
    /// The digest of compound `id` of `graphs`, a library file's, which holds it.
    pub(crate) fn of(graphs: &GraphSet, id: CompoundId) -> Self {
        Self {
            whole: graphs.digest(id),
            own: graphs.own_digest(id),
        }
    }
}

/// The last share of a copy with the library, by a place, an update, a follow or a publish: each
/// side's digest then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Synced {
    pub(crate) library: LibraryDigest,
    pub(crate) local: CompoundDigest,
}

/// Where a copy of a library compound stands against the library. A two-way comparison cannot tell
/// changed in both from either other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncState {
    InSync,
    /// The library changed since the copy last shared with it; the copy did not.
    UpdateAvailable,
    /// The copy changed since; the library did not.
    ChangedHere,
    ChangedInBoth,
}

impl SyncState {
    /// Where a copy whose digest is `local`, last shared at `synced`, stands against a library
    /// holding `library`: in sync when the two definitions are equal, whatever the last share. A
    /// copy that never shared and differs reads changed in both.
    pub(crate) fn of(
        synced: Option<Synced>,
        local: CompoundDigest,
        library: CompoundDigest,
    ) -> Self {
        if local == library {
            return Self::InSync;
        }
        let Some(synced) = synced else {
            return Self::ChangedInBoth;
        };
        match (local == synced.local, library == synced.library.whole) {
            (true, true) => Self::InSync,
            (true, false) => Self::UpdateAvailable,
            (false, true) => Self::ChangedHere,
            (false, false) => Self::ChangedInBoth,
        }
    }

    /// The words the pane header shows it as.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::InSync => "in sync with the library",
            Self::UpdateAvailable => "update available",
            Self::ChangedHere => "changed here",
            Self::ChangedInBoth => "changed here and in the library",
        }
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{Compound, CompoundDigest, CompoundId, GraphSet, Interface};

    use crate::core::document::sync_state::{LibraryDigest, SyncState, Synced};

    /// Each side is read against its own half of the last share, whose halves may differ; equal
    /// definitions are in sync whatever was last shared.
    #[test]
    fn a_copys_standing_reads_each_side_against_its_own_half() {
        let digest = |name: &str| {
            let mut graphs = GraphSet::default();
            graphs.insert_compound(
                CompoundId::from_u128(1),
                Compound::new(name, Interface::default()),
            );
            graphs.digest(CompoundId::from_u128(1))
        };
        let [theirs, own, ours, theirs_moved, ours_moved]: [CompoundDigest; 5] =
            ["theirs", "own", "ours", "theirs, moved", "ours, moved"].map(digest);
        let library = LibraryDigest { whole: theirs, own };
        let level = Some(Synced {
            library,
            local: theirs,
        });
        let formed = Some(Synced {
            library,
            local: ours,
        });
        let cases = [
            (level, theirs, theirs, SyncState::InSync),
            (level, theirs, theirs_moved, SyncState::UpdateAvailable),
            (level, ours, theirs, SyncState::ChangedHere),
            (level, ours, theirs_moved, SyncState::ChangedInBoth),
            (level, ours, ours, SyncState::InSync),
            (level, theirs, own, SyncState::UpdateAvailable),
            (formed, ours, theirs, SyncState::InSync),
            (formed, ours, theirs_moved, SyncState::UpdateAvailable),
            (formed, ours_moved, theirs, SyncState::ChangedHere),
            (formed, ours_moved, theirs_moved, SyncState::ChangedInBoth),
            (formed, theirs_moved, theirs_moved, SyncState::InSync),
            (None, ours, theirs, SyncState::ChangedInBoth),
            (None, ours, ours, SyncState::InSync),
        ];
        for (synced, local, library, state) in cases {
            assert_eq!(
                SyncState::of(synced, local, library),
                state,
                "{synced:?} {local:?} {library:?}"
            );
        }
    }
}
