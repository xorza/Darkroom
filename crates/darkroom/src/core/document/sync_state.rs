//! [`SyncState`]: where a copy of a library compound stands against the library.
//!
//! - **A copy remembers both digests of its last share** ([`Synced`]): the library's definition and
//!   the copy's, which differ from the start, as entering a document takes out the output paths and
//!   fills in this library's defaults. Each is read against its own side's current digest, so
//!   neither form passes for an edit. Refused: one digest for both, by which a copy nobody edited
//!   reads changed here and stops following; version numbers, which order two copies and say
//!   nothing of a third made beside them.
//! - **Each half holds the own digest of the definition and of each one it places**
//!   ([`DefinitionDigest`]), and a copy changed where one under it is as no share under it recorded
//!   ([`SyncState::of`]): one that moved only by a compound since shared on its own did not change.
//!   A share stands on its own, and asks nothing of the shares of the compounds it places, which
//!   may have none. Refused: the whole digests alone, by which a publish or an update of a placed
//!   compound leaves each copy around it reading changed here, and a follower among them stops
//!   following; recording a new share on every copy around a compound that shares, which each way
//!   to share must remember to do, and which passes an edit of the outer copy for shared.
//! - **A change of form that is no edit settles the copy**: a load, a save and a reconcile rewrite
//!   paths, defaults and ghosts, and each takes what was untouched before it for untouched after
//!   it ([`UntouchedDigests`]). So a file holds the digest
//!   of the form it writes.

use std::collections::{BTreeMap, HashMap, HashSet};

use scenarium::{CompoundDigest, CompoundId, GraphSet};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;

/// What one side's definition was at a share.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DefinitionDigest {
    /// Over the definition and each one it places.
    pub(crate) whole: CompoundDigest,
    /// Over the definition alone ([`GraphSet::own_digest`]), and so over each one it places, however
    /// deep, by the id this side holds it under.
    pub(crate) own: BTreeMap<CompoundId, CompoundDigest>,
}

impl DefinitionDigest {
    /// The digest of compound `id`, which `graphs` holds.
    pub(crate) fn of(graphs: &GraphSet, id: CompoundId) -> Self {
        Self {
            whole: graphs.digest(id),
            own: graphs
                .placed_first([id])
                .into_iter()
                .map(|placed| (placed, graphs.own_digest(placed)))
                .collect(),
        }
    }
}

/// The last share of a copy with the library, by a place, an update, a follow or a publish: each
/// side's digest then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Synced {
    pub(crate) library: DefinitionDigest,
    pub(crate) local: DefinitionDigest,
}

/// The digests of a document that are as at the last share that holds them: read before a change of
/// form that is no edit, and settled after it.
#[derive(Debug, Default)]
pub(crate) struct UntouchedDigests {
    /// The compounds whose whole digest is.
    whole: Vec<CompoundId>,
    own: Vec<OwnUntouched>,
}

impl UntouchedDigests {
    pub(crate) fn of(document: &Document) -> Self {
        let graphs = &document.graphs;
        let mut untouched = Self::default();
        for (&id, side) in &document.sides {
            let Some(synced) = &side.marks.synced else {
                continue;
            };
            if graphs.compound(id).is_none() {
                continue;
            }
            if graphs.digest(id) == synced.local.whole {
                untouched.whole.push(id);
            }
            let shared = synced.local.own.iter();
            let own = shared.filter(|&(&definition, &digest)| {
                graphs.compound(definition).is_some() && graphs.own_digest(definition) == digest
            });
            untouched
                .own
                .extend(own.map(|(&definition, _)| OwnUntouched {
                    holder: id,
                    definition,
                }));
        }
        untouched
    }

    /// Take each of these digests as it now stands in `document` for what its compound last synced.
    pub(crate) fn settle(self, document: &mut Document) {
        for id in self.whole {
            let whole = document.graphs.digest(id);
            last_local(document, id).whole = whole;
        }
        for OwnUntouched { holder, definition } in self.own {
            let own = document.graphs.own_digest(definition);
            last_local(document, holder).own.insert(definition, own);
        }
    }
}

/// The document's own half of what compound `id`, which has synced, last shared.
fn last_local(document: &mut Document, id: CompoundId) -> &mut DefinitionDigest {
    let side = document.sides.get_mut(&id);
    let marks = &mut side.expect("an untouched compound has a side").marks;
    let synced = marks.synced.as_mut();
    &mut synced.expect("an untouched compound has synced").local
}

/// The own digest of `definition` as the last share of `holder`, itself or a compound around it,
/// holds it.
#[derive(Debug)]
struct OwnUntouched {
    holder: CompoundId,
    definition: CompoundId,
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
        let (ours, theirs) = (Side::of(&document.graphs, id), Side::of(library, id));
        if ours.whole() == theirs.whole() {
            return Self::InSync;
        }
        let Some(synced) = &document.sides[&id].marks.synced else {
            return Self::ChangedInBoth;
        };
        let shares = || {
            let placed = ours.digests.keys();
            placed.filter_map(|placed| document.sides[placed].marks.synced.as_ref())
        };
        Self::new(
            ours.whole() != synced.local.whole
                && ours.changed(&theirs, |id, own| {
                    shares().any(|share| share.local.own.get(&id) == Some(&own))
                }),
            theirs.whole() != synced.library.whole
                && theirs.changed(&ours, |id, own| {
                    shares().any(|share| share.library.own.get(&id) == Some(&own))
                }),
        )
    }

    const fn new(here: bool, there: bool) -> Self {
        match (here, there) {
            (false, false) => Self::InSync,
            (false, true) => Self::UpdateAvailable,
            (true, false) => Self::ChangedHere,
            (true, true) => Self::ChangedInBoth,
        }
    }

    pub(crate) const fn changed_there(self) -> bool {
        matches!(self, Self::UpdateAvailable | Self::ChangedInBoth)
    }

    /// Whether a copy may start to follow the library: it has no change of its own to lose.
    pub(crate) const fn followable(self) -> bool {
        matches!(self, Self::InSync | Self::UpdateAvailable)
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

/// A definition on one side of a comparison, and each one it places.
struct Side<'a> {
    graphs: &'a GraphSet,
    id: CompoundId,
    /// The whole digest of each.
    digests: HashMap<CompoundId, CompoundDigest>,
}

impl<'a> Side<'a> {
    fn of(graphs: &'a GraphSet, id: CompoundId) -> Self {
        Self {
            graphs,
            id,
            digests: graphs.digests(id).into_iter().collect(),
        }
    }

    fn whole(&self) -> CompoundDigest {
        self.digests[&self.id]
    }

    /// Whether one of these definitions is another than each share `recorded`, by its own digest.
    /// One `other` holds too, under whatever id, did not change, nor did what it places.
    fn changed(&self, other: &Self, recorded: impl Fn(CompoundId, CompoundDigest) -> bool) -> bool {
        let level: HashSet<CompoundDigest> = other.digests.values().copied().collect();
        let mut seen = HashSet::from([self.id]);
        let mut left = vec![self.id];
        while let Some(id) = left.pop() {
            if level.contains(&self.digests[&id]) {
                continue;
            }
            if !recorded(id, self.graphs.own_digest(id)) {
                return true;
            }
            let compound = self.graphs.compound(id).expect("a digested compound");
            let placed = compound.graph.placed().map(|(_, placed)| placed);
            left.extend(placed.filter(|&placed| seen.insert(placed)));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{Boundary, Compound, CompoundId, Graph, GraphSet, Interface, Node, NodeId};

    use crate::core::document::Document;
    use crate::core::document::internals::insert_compound;
    use crate::core::document::sync_state::{
        DefinitionDigest, SyncState, Synced, UntouchedDigests,
    };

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
            document.sides.get_mut(&OUTER).unwrap().marks.synced =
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
            ("ours", "a", base.clone(), "theirs", "a", SyncState::InSync),
            (
                "ours",
                "b",
                base.clone(),
                "theirs",
                "a",
                SyncState::ChangedHere,
            ),
            (
                "ours",
                "a",
                base.clone(),
                "theirs",
                "b",
                SyncState::UpdateAvailable,
            ),
            (
                "ours",
                "b",
                base.clone(),
                "theirs",
                "c",
                SyncState::ChangedInBoth,
            ),
            ("ours", "b", base.clone(), "theirs", "b", SyncState::InSync),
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
            document.sides.get_mut(&INNER).unwrap().marks.synced = inner_synced.clone();
            document.sides.get_mut(&OUTER).unwrap().marks.synced = outer_synced.clone();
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
        document.sides.get_mut(&INNER).unwrap().marks.synced = shared("b", "b");
        document.sides.get_mut(&BESIDE).unwrap().marks.synced = base;
        document.sides.get_mut(&OUTER).unwrap().marks.synced = Some(Synced {
            library: DefinitionDigest::of(&nested("theirs", "a"), OUTER),
            local: DefinitionDigest::of(&document.graphs, OUTER),
        });
        for (their_inner, state) in [("a", SyncState::InSync), ("b", SyncState::UpdateAvailable)] {
            let library = nested("theirs", their_inner);
            assert_eq!(SyncState::of(&document, OUTER, &library), state);
        }
    }

    /// A share stands on its own: Outer's names each definition it places, so once Beside is published
    /// alone, a change to Inner reads as made on its side alone, though Inner has no share, as a pasted
    /// compound that starts to follow leaves it. So it does where the document holds Inner under an id
    /// of its own.
    #[test]
    fn a_placed_compound_with_no_share_reads_against_the_outer_ones() {
        let both = |name: &str, inner: CompoundId| {
            let mut outer = placing(name, inner);
            outer
                .graph
                .insert(NodeId::from_u128(10), Node::instance(BESIDE));
            outer
        };
        let library = |inner: &str, beside: &str| {
            set(&[
                (INNER, &leaf(inner)),
                (BESIDE, &leaf(beside)),
                (OUTER, &both("outer", INNER)),
            ])
        };
        for inner_id in [INNER, CompoundId::from_u128(4)] {
            let mut document = Document::default();
            insert_compound(&mut document, inner_id, leaf("inner"));
            insert_compound(&mut document, BESIDE, leaf("beside"));
            insert_compound(&mut document, OUTER, both("outer", inner_id));
            document.sides.get_mut(&OUTER).unwrap().marks.synced = Some(Synced {
                library: DefinitionDigest::of(&library("inner", "beside"), OUTER),
                local: DefinitionDigest::of(&document.graphs, OUTER),
            });
            document
                .graphs
                .put_compound(BESIDE, leaf("beside, published"));
            let published = Synced::level(&document.graphs, BESIDE);
            document.sides.get_mut(&BESIDE).unwrap().marks.synced = Some(published);
            let standing = |document: &Document, inner: &str| {
                let library = library(inner, "beside, published");
                SyncState::of(document, OUTER, &library)
            };
            assert_eq!(standing(&document, "inner"), SyncState::InSync);
            assert_eq!(standing(&document, "inner 2"), SyncState::UpdateAvailable);
            document.graphs.put_compound(inner_id, leaf("inner, mine"));
            assert_eq!(standing(&document, "inner"), SyncState::ChangedHere);
            assert_eq!(standing(&document, "inner 2"), SyncState::ChangedInBoth);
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
            document.sides.get_mut(&OUTER).unwrap().marks.synced = Some(Synced {
                library: DefinitionDigest::of(&library, OUTER),
                local: DefinitionDigest::of(&document.graphs, OUTER),
            });
            document.graphs.put_compound(INNER, leaf("b"));
            document.sides.get_mut(&INNER).unwrap().marks.synced = Some(Synced {
                library: DefinitionDigest::of(&library, INNER),
                local: DefinitionDigest::of(&document.graphs, INNER),
            });
            if edited {
                document.graphs.put_compound(OUTER, placing("mine", INNER));
            }
            let untouched = UntouchedDigests::of(&document);
            document
                .graphs
                .put_compound(OUTER, placing("another form", INNER));
            untouched.settle(&mut document);
            assert_eq!(SyncState::of(&document, OUTER, &library), state, "{edited}");
        }

        // An inner copy that never shared says nothing of an edit, so the outer one's whole digest
        // has to hold through the change of form for the library's next change to read as an update.
        let mut document = Document::default();
        insert_compound(&mut document, INNER, leaf("b"));
        insert_compound(&mut document, OUTER, placing("ours", INNER));
        document.sides.get_mut(&OUTER).unwrap().marks.synced = Some(Synced {
            library: DefinitionDigest::of(&library, OUTER),
            local: DefinitionDigest::of(&document.graphs, OUTER),
        });
        let untouched = UntouchedDigests::of(&document);
        document
            .graphs
            .put_compound(OUTER, placing("another form", INNER));
        untouched.settle(&mut document);
        let moved = set(&[(INNER, &leaf("c")), (OUTER, &placing("theirs", INNER))]);
        assert_eq!(
            SyncState::of(&document, OUTER, &moved),
            SyncState::UpdateAvailable
        );
    }
}
