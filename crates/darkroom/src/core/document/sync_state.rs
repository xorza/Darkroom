//! [`SyncState`]: where a copy of a library compound stands against the library.
//!
//! - **A copy remembers both digests of its last share** ([`Synced`]): the library's definition and
//!   the copy's, which differ from the start, as entering a document takes out the output paths and
//!   fills in this library's defaults. Each is read against its own side's current digest, so
//!   neither form passes for an edit. Refused: one digest for both, by which a copy nobody edited
//!   reads changed here and stops following; version numbers, which order two copies and say
//!   nothing of a third made beside them.
//! - **Each half holds the definition's own digest beside the whole one** ([`DefinitionDigest`]),
//!   and a copy stands where its own definition and each compound it places stand ([`SyncState::of`]):
//!   one that moved only by a compound since shared on its own did not change. Refused: the whole
//!   digests alone, by which a publish or an update of a placed compound leaves each copy around it
//!   reading changed here, and a follower among them stops following; recording a new share on every
//!   copy around a compound that shares, which each way to share must remember to do, and which
//!   passes an edit of the outer copy for shared.
//! - **A change of form that is no edit settles the copy**: a load, a save and a reconcile rewrite
//!   paths, defaults and ghosts, and each takes what was untouched before it for untouched after
//!   it ([`Document::settle`](crate::core::document::Document::settle)). So a file holds the digest
//!   of the form it writes.

use std::collections::HashMap;

use scenarium::{CompoundDigest, CompoundId, GraphSet};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;

/// What one side's definition was at a share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DefinitionDigest {
    /// Over the definition and each one it places.
    pub(crate) whole: CompoundDigest,
    /// Over the definition alone ([`GraphSet::own_digest`]).
    pub(crate) own: CompoundDigest,
}

impl DefinitionDigest {
    /// The digest of compound `id`, which `graphs` holds.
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
    pub(crate) library: DefinitionDigest,
    pub(crate) local: DefinitionDigest,
}

/// The compounds whose digest, whole and own each, is as at their last share: what a change of form
/// that is no edit settles ([`Document::settle`]).
#[derive(Debug, Default)]
pub(crate) struct UntouchedDigests {
    pub(crate) whole: Vec<CompoundId>,
    pub(crate) own: Vec<CompoundId>,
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
    /// Where `document`'s compound `id` stands against the one `library`, a library file's graphs,
    /// holds under that id: in sync when the two definitions are equal, whatever the last share. A
    /// copy that never shared and differs reads changed in both.
    pub(crate) fn of(document: &Document, id: CompoundId, library: &GraphSet) -> Self {
        assert!(
            library.compound(id).is_some(),
            "a copy stands against a definition the library holds"
        );
        let theirs: HashMap<CompoundId, CompoundDigest> = library.digests(id).into_iter().collect();
        let mut known = HashMap::new();
        for (placed, local) in document.graphs.digests(id) {
            // One the library's definition does not place may still be in its file.
            let theirs = theirs.get(&placed).copied().or_else(|| {
                let held = library.compound(placed).is_some();
                held.then(|| library.digest(placed))
            });
            let state = if theirs == Some(local) {
                Self::InSync
            } else if let Some(synced) = document.sides[&placed].synced {
                Self::new(
                    local != synced.local.whole
                        && edited(&document.graphs, placed, synced.local.own, |inner| {
                            known
                                .get(&inner)
                                .is_none_or(|state: &Self| state.changed_here())
                        }),
                    theirs.is_some_and(|theirs| theirs != synced.library.whole)
                        && edited(library, placed, synced.library.own, |inner| {
                            // One this copy does not place is held here under another id, if at
                            // all, so what it last shared is not known.
                            !places(&document.graphs, placed, inner)
                                || known.get(&inner).is_none_or(|state| state.changed_there())
                        }),
                )
            } else {
                // A definition the library lacks did not change there.
                Self::new(true, theirs.is_some())
            };
            known.insert(placed, state);
        }
        known[&id]
    }

    const fn new(here: bool, there: bool) -> Self {
        match (here, there) {
            (false, false) => Self::InSync,
            (false, true) => Self::UpdateAvailable,
            (true, false) => Self::ChangedHere,
            (true, true) => Self::ChangedInBoth,
        }
    }

    const fn changed_here(self) -> bool {
        matches!(self, Self::ChangedHere | Self::ChangedInBoth)
    }

    pub(crate) const fn changed_there(self) -> bool {
        matches!(self, Self::UpdateAvailable | Self::ChangedInBoth)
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

/// Whether compound `id` of `graphs` is another definition than the one of own digest `own`, or places
/// one that `changed`.
fn edited(
    graphs: &GraphSet,
    id: CompoundId,
    own: CompoundDigest,
    changed: impl Fn(CompoundId) -> bool,
) -> bool {
    graphs.own_digest(id) != own || placed(graphs, id).any(changed)
}

fn places(graphs: &GraphSet, id: CompoundId, inner: CompoundId) -> bool {
    placed(graphs, id).any(|placed| placed == inner)
}

/// The compounds the instances of compound `id`, which `graphs` holds, place.
fn placed(graphs: &GraphSet, id: CompoundId) -> impl Iterator<Item = CompoundId> {
    let compound = graphs.compound(id).expect("the caller found it");
    compound.graph.placed().map(|(_, placed)| placed)
}

#[cfg(test)]
mod tests {
    use scenarium::{Boundary, Compound, CompoundId, Graph, GraphSet, Interface, Node, NodeId};

    use crate::core::document::Document;
    use crate::core::document::internals::insert_compound;
    use crate::core::document::sync_state::{DefinitionDigest, SyncState, Synced};

    const OUTER: CompoundId = CompoundId::from_u128(1);
    const INNER: CompoundId = CompoundId::from_u128(2);
    const BESIDE: CompoundId = CompoundId::from_u128(3);

    /// A compound that is the same at each call but for `name`, its boundary nodes under fixed ids.
    fn leaf(name: &str) -> Compound {
        let mut compound = Compound::new(name, Interface::default());
        compound.graph = Graph::default();
        for (id, boundary) in [(7, Boundary::Inputs), (8, Boundary::Outputs)] {
            compound
                .graph
                .insert(NodeId::from_u128(id), Node::from(boundary));
        }
        compound
    }

    /// Outer named `name` with one instance, of `placed`.
    fn placing(name: &str, placed: CompoundId) -> Compound {
        let mut compound = leaf(name);
        compound
            .graph
            .insert(NodeId::from_u128(9), Node::instance(placed));
        compound
    }

    fn set(compounds: &[(CompoundId, &Compound)]) -> GraphSet {
        let mut graphs = GraphSet::default();
        for &(id, compound) in compounds {
            graphs.insert_compound(id, compound.clone());
        }
        graphs
    }

    /// Each side is read against its own half of the last share, whose halves may differ; equal
    /// definitions are in sync whatever was last shared.
    #[test]
    fn a_copys_standing_reads_each_side_against_its_own_half() {
        let level = Some(("theirs", "theirs"));
        let formed = Some(("theirs", "ours"));
        let cases = [
            (level, "theirs", "theirs", SyncState::InSync),
            (level, "theirs", "theirs, moved", SyncState::UpdateAvailable),
            (level, "ours", "theirs", SyncState::ChangedHere),
            (level, "ours", "theirs, moved", SyncState::ChangedInBoth),
            (level, "ours", "ours", SyncState::InSync),
            (formed, "ours", "theirs", SyncState::InSync),
            (formed, "ours", "theirs, moved", SyncState::UpdateAvailable),
            (formed, "ours, moved", "theirs", SyncState::ChangedHere),
            (
                formed,
                "ours, moved",
                "theirs, moved",
                SyncState::ChangedInBoth,
            ),
            (formed, "theirs, moved", "theirs, moved", SyncState::InSync),
            (None, "ours", "theirs", SyncState::ChangedInBoth),
            (None, "ours", "ours", SyncState::InSync),
        ];
        let digest = |name| DefinitionDigest::of(&set(&[(OUTER, &leaf(name))]), OUTER);
        for (shared, local, library, state) in cases {
            let mut document = Document::default();
            insert_compound(&mut document, OUTER, leaf(local));
            document.sides.get_mut(&OUTER).unwrap().synced =
                shared.map(|(library, local)| Synced {
                    library: digest(library),
                    local: digest(local),
                });
            assert_eq!(
                SyncState::of(&document, OUTER, &set(&[(OUTER, &leaf(library))])),
                state,
                "{shared:?} {local} {library}"
            );
        }
    }

    /// A copy that places another stands where both do: a share of the inner one alone, by a publish
    /// or an update, is no change of the outer one on either side. The two outer definitions differ
    /// in form from the start, so none reads in sync by equality.
    #[test]
    fn a_copy_stands_where_it_and_what_it_places_stand() {
        let shared = |theirs: &str, ours: &str| {
            let digest = |name: &str| DefinitionDigest::of(&set(&[(INNER, &leaf(name))]), INNER);
            Some(Synced {
                library: digest(theirs),
                local: digest(ours),
            })
        };
        let base = shared("a", "a");
        // The names here of the outer and the inner copy, the inner one's last share, and the names
        // in the library.
        let cases = [
            ("ours", "a", base, "theirs", "a", SyncState::InSync),
            ("ours", "b", base, "theirs", "a", SyncState::ChangedHere),
            ("ours", "a", base, "theirs", "b", SyncState::UpdateAvailable),
            ("ours", "b", base, "theirs", "c", SyncState::ChangedInBoth),
            ("ours", "b", base, "theirs", "b", SyncState::InSync),
            (
                "ours",
                "b",
                shared("b", "b"),
                "theirs",
                "b",
                SyncState::InSync,
            ),
            (
                "ours",
                "b",
                shared("b2", "b"),
                "theirs",
                "b2",
                SyncState::InSync,
            ),
            (
                "ours",
                "b",
                shared("b", "b"),
                "theirs, moved",
                "b",
                SyncState::UpdateAvailable,
            ),
            (
                "ours, moved",
                "b",
                shared("b", "b"),
                "theirs",
                "b",
                SyncState::ChangedHere,
            ),
            (
                "ours",
                "b",
                shared("b", "b"),
                "theirs",
                "c",
                SyncState::UpdateAvailable,
            ),
            ("ours", "a", None, "theirs", "a", SyncState::InSync),
            ("ours", "a", None, "theirs", "b", SyncState::UpdateAvailable),
            ("ours", "b", None, "theirs", "a", SyncState::ChangedHere),
        ];
        let nested = |outer: &str, inner: &str| {
            set(&[(INNER, &leaf(inner)), (OUTER, &placing(outer, INNER))])
        };
        let outer_synced = Some(Synced {
            library: DefinitionDigest::of(&nested("theirs", "a"), OUTER),
            local: DefinitionDigest::of(&nested("ours", "a"), OUTER),
        });
        for (outer, inner, inner_synced, their_outer, their_inner, state) in cases {
            let mut document = Document::default();
            insert_compound(&mut document, INNER, leaf(inner));
            insert_compound(&mut document, OUTER, placing(outer, INNER));
            document.sides.get_mut(&INNER).unwrap().synced = inner_synced;
            document.sides.get_mut(&OUTER).unwrap().synced = outer_synced;
            assert_eq!(
                SyncState::of(&document, OUTER, &nested(their_outer, their_inner)),
                state,
                "{outer} {inner} {inner_synced:?} {their_outer} {their_inner}"
            );
        }

        // The outer copy places the inner one under an id of the document's own, so an update of the
        // one held under the library's id is none of what it places.
        let mut document = Document::default();
        insert_compound(&mut document, INNER, leaf("b"));
        insert_compound(&mut document, BESIDE, leaf("a"));
        insert_compound(&mut document, OUTER, placing("ours", BESIDE));
        document.sides.get_mut(&INNER).unwrap().synced = shared("b", "b");
        document.sides.get_mut(&BESIDE).unwrap().synced = base;
        document.sides.get_mut(&OUTER).unwrap().synced = Some(Synced {
            library: DefinitionDigest::of(&nested("theirs", "a"), OUTER),
            local: DefinitionDigest::of(&document.graphs, OUTER),
        });
        for (their_inner, state) in [("a", SyncState::InSync), ("b", SyncState::UpdateAvailable)] {
            let library = nested("theirs", their_inner);
            assert_eq!(SyncState::of(&document, OUTER, &library), state);
        }
    }

    /// A change of form settles the outer copy's own digest though its whole one moved with an inner
    /// one shared since, and an edit of either stays an edit.
    #[test]
    fn a_change_of_form_settles_each_digest_that_was_untouched() {
        let library = set(&[(INNER, &leaf("b")), (OUTER, &placing("theirs", INNER))]);
        for (edited, state) in [(false, SyncState::InSync), (true, SyncState::ChangedHere)] {
            let mut document = Document::default();
            insert_compound(&mut document, INNER, leaf("a"));
            insert_compound(&mut document, OUTER, placing("ours", INNER));
            document.sides.get_mut(&OUTER).unwrap().synced = Some(Synced {
                library: DefinitionDigest::of(&library, OUTER),
                local: DefinitionDigest::of(&document.graphs, OUTER),
            });
            document.graphs.put_compound(INNER, leaf("b"));
            document.sides.get_mut(&INNER).unwrap().synced = Some(Synced {
                library: DefinitionDigest::of(&library, INNER),
                local: DefinitionDigest::of(&document.graphs, INNER),
            });
            if edited {
                document.graphs.put_compound(OUTER, placing("mine", INNER));
            }
            let untouched = document.untouched();
            document
                .graphs
                .put_compound(OUTER, placing("another form", INNER));
            document.settle(&untouched);
            assert_eq!(SyncState::of(&document, OUTER, &library), state, "{edited}");
        }

        // An inner copy that never shared says nothing of an edit, so the outer one's whole digest
        // has to hold through the change of form for the library's next change to read as an update.
        let mut document = Document::default();
        insert_compound(&mut document, INNER, leaf("b"));
        insert_compound(&mut document, OUTER, placing("ours", INNER));
        document.sides.get_mut(&OUTER).unwrap().synced = Some(Synced {
            library: DefinitionDigest::of(&library, OUTER),
            local: DefinitionDigest::of(&document.graphs, OUTER),
        });
        let untouched = document.untouched();
        document
            .graphs
            .put_compound(OUTER, placing("another form", INNER));
        document.settle(&untouched);
        let moved = set(&[(INNER, &leaf("c")), (OUTER, &placing("theirs", INNER))]);
        assert_eq!(
            SyncState::of(&document, OUTER, &moved),
            SyncState::UpdateAvailable
        );
    }
}
