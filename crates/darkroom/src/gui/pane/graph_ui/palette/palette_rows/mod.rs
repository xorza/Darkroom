//! [`PaletteRows`]: the rows the palette's query matched, kept between the frames that record
//! them.

use std::cmp::Ordering;
use std::ops::Range;

use scenarium::{CompoundDigest, CompoundId, FuncId, GraphSet, Library, SpecialNode};

use crate::core::shared_library::SharedLibrary;

use crate::gui::pane::graph_ui::palette::landing::{DroppedEnd, Landing};
use crate::gui::pane::graph_ui::palette::node_palette::PaletteEntry;

/// One palette row by identity, so the list outlives the borrow of the library that filled it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaletteRow {
    Func(FuncId),
    Special(SpecialNode),
    /// `used` as the refilter found it: a scan of the whole graph set.
    Compound {
        id: CompoundId,
        used: bool,
    },
    Library {
        id: CompoundId,
        digest: CompoundDigest,
    },
    Inputs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Listed {
    pub(super) row: PaletteRow,
    pub(super) landing: Option<Landing>,
    rank: Rank,
}

/// What the palette's rows are read from: the library's funcs, the document's compounds and the
/// library folder's shared ones.
#[derive(Clone, Copy, Debug)]
pub(super) struct PaletteSources<'a> {
    pub(super) library: &'a Library,
    pub(super) graphs: &'a GraphSet,
    pub(super) shared: &'a SharedLibrary,
}

impl PaletteRow {
    /// The row's entry, or `None` for a func or compound that is no longer held.
    pub(super) fn entry(self, sources: PaletteSources<'_>) -> Option<PaletteEntry<'_>> {
        match self {
            Self::Func(id) => sources.library.by_id(id).map(PaletteEntry::Func),
            Self::Special(special) => Some(PaletteEntry::Special(special)),
            Self::Compound { id, used } => {
                let compound = sources.graphs.compound(id)?;
                Some(PaletteEntry::Compound {
                    id,
                    compound: compound.decl,
                    used,
                })
            }
            Self::Library { id, digest } => sources
                .shared
                .entries()
                .iter()
                .find(|entry| entry.id == id && entry.digest == digest)
                .map(|entry| PaletteEntry::Library {
                    entry,
                    shared: sources.shared,
                }),
            Self::Inputs => Some(PaletteEntry::Inputs),
        }
    }

    /// Whether `other` lists the same thing, whatever changed in it since.
    fn lists(self, other: Self) -> bool {
        match (self, other) {
            (Self::Compound { id, .. }, Self::Compound { id: other, .. })
            | (Self::Library { id, .. }, Self::Library { id: other, .. }) => id == other,
            _ => self == other,
        }
    }
}

/// How the kept rows list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Listing {
    /// Every row, category-major then name, one run a category under its caption.
    #[default]
    Grouped,
    /// The matches of a query over every category, one run ranked by [`Rank`], then category and
    /// name: the best match leads, where the focus starts. Each row names its category.
    Ranked,
    /// The rows of one category, one run, ranked where there is a query.
    OneCategory,
}

/// The rows the palette's query matched, in the order they list, the runs a caption heads, and the
/// categories the matches fall in.
///
/// Filtered and sorted only when the palette opens, its query changes or a definition does; the
/// frames between record straight off the kept rows with no allocation. Both buffers keep their
/// capacity.
#[derive(Debug, Default)]
pub(super) struct PaletteRows {
    rows: Vec<Listed>,
    runs: Vec<Range<usize>>,
    /// One matched row of each category, in the categories' order, the ones a picked category
    /// leaves out included.
    categories: Vec<PaletteRow>,
    listing: Listing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Rank {
    /// The name starts with the query: "stre" in "Stretch".
    NameStart,
    /// A word of the name starts with it: "stre" in "Auto Stretch".
    WordStart,
    /// The name holds it elsewhere.
    Name,
    Category,
    Description,
}

impl Rank {
    pub(super) fn of(entry: PaletteEntry<'_>, query_lc: &str) -> Option<Self> {
        let name = entry.name();
        let mentions = |text: Option<&str>| text.is_some_and(|text| name_matches(text, query_lc));
        if folded_starts_with(name, query_lc) {
            Some(Self::NameStart)
        } else if word_starts(name).any(|start| folded_starts_with(&name[start..], query_lc)) {
            Some(Self::WordStart)
        } else if name_matches(name, query_lc) {
            Some(Self::Name)
        } else if name_matches(entry.category(), query_lc) {
            Some(Self::Category)
        } else if mentions(entry.description()) || mentions(entry.note()) {
            Some(Self::Description)
        } else {
            None
        }
    }
}

impl PaletteRows {
    /// Keeps the `entries` that `query_lc` matches, in the order the palette lists them. For a
    /// `dropped` wire, one row for each port of an entry that takes it, in declared order, and
    /// none for an entry with no such port, as Blender's link-drag search lists sockets rather
    /// than nodes. A `category` keeps its rows alone, or every row where no match falls in it.
    pub(super) fn refilter<'a>(
        &mut self,
        sources: PaletteSources<'a>,
        entries: impl Iterator<Item = PaletteEntry<'a>>,
        query_lc: &str,
        category: Option<&str>,
        dropped: Option<DroppedEnd<'_>>,
    ) {
        self.rows.clear();
        self.runs.clear();
        self.categories.clear();
        for entry in entries {
            let Some(rank) = Rank::of(entry, query_lc) else {
                continue;
            };
            let row = entry.row();
            match dropped {
                None => self.rows.push(Listed {
                    row,
                    landing: None,
                    rank,
                }),
                Some(dropped) => {
                    let landings = dropped.landings(sources.library, entry.ports());
                    self.rows.extend(landings.map(|landing| Listed {
                        row,
                        landing: Some(landing),
                        rank,
                    }));
                }
            }
        }
        let entry = |listed: &Listed| {
            listed
                .row
                .entry(sources)
                .expect("a row just filtered from its sources resolves in them")
        };
        // Case-insensitive by comparison, not by key: a folded key per row would allocate. The
        // raw-order fallback keeps two categories that fold alike in runs of their own.
        self.rows.sort_by(|a, b| {
            a.rank.cmp(&b.rank).then_with(|| {
                let (a, b) = (entry(a), entry(b));
                lowercase_cmp(a.category(), b.category())
                    .then_with(|| lowercase_cmp(a.name(), b.name()))
            })
        });
        let category_of = |row: PaletteRow| {
            let entry = row.entry(sources);
            entry.expect("a row just filtered resolves").category()
        };
        for listed in &self.rows {
            let name = entry(listed).category();
            // A dozen categories at most, so a scan beats a set.
            if !self.categories.iter().any(|&row| category_of(row) == name) {
                self.categories.push(listed.row);
            }
        }
        self.categories
            .sort_by(|&a, &b| lowercase_cmp(category_of(a), category_of(b)));
        let picked =
            category.filter(|&name| self.categories.iter().any(|&row| category_of(row) == name));
        self.listing = match picked {
            Some(name) => {
                self.rows.retain(|listed| entry(listed).category() == name);
                Listing::OneCategory
            }
            None if query_lc.is_empty() => Listing::Grouped,
            None => Listing::Ranked,
        };
        if self.listing != Listing::Grouped {
            if !self.rows.is_empty() {
                self.runs.push(0..self.rows.len());
            }
            return;
        }
        let mut start = 0;
        for end in 1..=self.rows.len() {
            if end == self.rows.len()
                || entry(&self.rows[end]).category() != entry(&self.rows[start]).category()
            {
                self.runs.push(start..end);
                start = end;
            }
        }
    }

    pub(super) fn runs(&self) -> impl Iterator<Item = (usize, &[Listed])> {
        self.runs
            .iter()
            .map(|run| (run.start, &self.rows[run.clone()]))
    }

    pub(super) const fn listing(&self) -> Listing {
        self.listing
    }

    /// One row of each category the query matched, in the order the categories list.
    pub(super) fn categories(&self) -> &[PaletteRow] {
        &self.categories
    }

    pub(super) const fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn get(&self, idx: usize) -> Option<Listed> {
        self.rows.get(idx).copied()
    }

    /// Where the row that `listed` was, before a refilter, is now.
    pub(super) fn pos(&self, listed: Listed) -> Option<usize> {
        self.rows
            .iter()
            .position(|now| now.row.lists(listed.row) && now.landing == listed.landing)
    }
}

/// Where each word of `name` starts, past its first: after a space, a slash, a hyphen, an
/// underscore or an opening bracket.
fn word_starts(name: &str) -> impl Iterator<Item = usize> + '_ {
    name.char_indices()
        .zip(name.chars().skip(1))
        .filter(|((_, sep), _)| matches!(sep, ' ' | '/' | '-' | '_' | '('))
        .map(|((at, sep), _)| at + sep.len_utf8())
}

fn folded_starts_with(name: &str, query_lc: &str) -> bool {
    let mut folded = name.chars().flat_map(char::to_lowercase);
    query_lc.chars().all(|wanted| folded.next() == Some(wanted))
}

/// Case-insensitive ordering of two palette row names without a folded copy. Falls back to the
/// raw order for names that fold alike, so the sort stays total.
fn lowercase_cmp(a: &str, b: &str) -> Ordering {
    let folded = a
        .chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase));
    folded.then_with(|| a.cmp(b))
}

/// Case-insensitive substring match used by the palette search; an empty (already-lowercased)
/// query matches everything. Folds `char` by `char`, as the query was, so nothing is allocated;
/// ASCII names, every built-in one, compare bytes.
fn name_matches(name: &str, query_lc: &str) -> bool {
    if query_lc.is_empty() {
        return true;
    }
    if !name.is_ascii() {
        return name.char_indices().any(|(start, _)| {
            let mut folded = name[start..].chars().flat_map(char::to_lowercase);
            query_lc.chars().all(|wanted| folded.next() == Some(wanted))
        });
    }
    // Only the name folds: folding the query too would quietly accept a caller that forgot to,
    // which the non-ASCII branch above can't.
    let (name, query) = (name.as_bytes(), query_lc.as_bytes());
    name.windows(query.len()).any(|window| {
        window
            .iter()
            .zip(query)
            .all(|(byte, folded)| byte.to_ascii_lowercase() == *folded)
    })
}

#[cfg(test)]
mod tests;
