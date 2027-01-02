//! [`PaletteRow`]: one thing the palette offers, by identity, and what it shows and adds.

use scenarium::{
    Boundary, CompoundDecl, CompoundDigest, CompoundId, Func, FuncId, GraphSet, Library, Node,
    Ports, SpecialNode,
};

use crate::core::document::Document;
use crate::core::edit::bring_in::{BroughtIn, Entered};
use crate::core::shared_library::{LibraryEntry, SharedLibrary};

/// One row of the palette: a func of the library, a built-in special node, a compound of the
/// document or of the library folder, or another `Inputs` node, which a compound's pane alone
/// lists. By identity, so the list outlives the borrow of the sources that filled it.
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

/// What the palette's rows are read from: the library's funcs, the document's compounds and the
/// library folder's shared ones.
#[derive(Clone, Copy, Debug)]
pub(super) struct PaletteSources<'a> {
    pub(super) library: &'a Library,
    pub(super) graphs: &'a GraphSet,
    pub(super) shared: &'a SharedLibrary,
}

/// What a row says of itself.
#[derive(Clone, Copy, Debug)]
pub(super) struct PaletteEntry<'a> {
    pub(super) name: &'a str,
    pub(super) category: &'a str,
    pub(super) description: Option<&'a str>,
    /// Beside the name: that no node places a compound, and the file of a library entry, which
    /// tells it from an entry of another file under the same id.
    pub(super) note: Option<&'a str>,
    pub(super) ports: &'a Ports,
}

impl<'a> PaletteEntry<'a> {
    fn of_func(func: &'a Func) -> Self {
        Self {
            name: func.name(),
            category: func.category(),
            description: func.description(),
            note: None,
            ports: func.ports(),
        }
    }

    fn of_compound(decl: &'a CompoundDecl, category: &'a str) -> Self {
        Self {
            name: &decl.name,
            category,
            description: decl.description.as_deref(),
            note: None,
            ports: decl.interface.ports(),
        }
    }
}

/// What a pick puts in the document: the node, which declares `ports`, and for a library entry the
/// definitions it copies in first.
#[derive(Debug)]
pub(super) struct Placed<'a> {
    pub(super) brought: BroughtIn,
    pub(super) node: Node,
    pub(super) ports: &'a Ports,
}

static NO_PORTS: Ports = Ports {
    inputs: Vec::new(),
    outputs: Vec::new(),
};

impl PaletteRow {
    /// What the row says, or `None` for a func or a compound that is no longer held.
    pub(super) fn entry(self, sources: PaletteSources<'_>) -> Option<PaletteEntry<'_>> {
        Some(match self {
            Self::Func(id) => PaletteEntry::of_func(sources.library.by_id(id)?),
            // Hardcoded rather than registered in the library.
            Self::Special(special) => PaletteEntry::of_func(special.func()),
            Self::Compound { id, used } => PaletteEntry {
                note: (!used).then_some("unused"),
                ..PaletteEntry::of_compound(sources.graphs.compound(id)?.decl, "Compounds")
            },
            Self::Library { id, digest } => {
                let entry = sources.library_entry(id, digest)?;
                let held = sources.shared.graphs(entry).compound(id);
                let decl = held.expect("an entry names a compound of its file").decl;
                let file = sources.shared.path(entry).file_name();
                PaletteEntry {
                    note: file.and_then(|name| name.to_str()),
                    ..PaletteEntry::of_compound(decl, "Library")
                }
            }
            Self::Inputs => PaletteEntry {
                name: "Inputs",
                category: "Interface",
                description: Some("The compound's inputs, read again where they are used."),
                note: None,
                ports: &NO_PORTS,
            },
        })
    }

    /// What a pick of the row puts in `document`; `None` where what it lists is gone.
    pub(super) fn placed<'a>(
        self,
        sources: PaletteSources<'a>,
        document: &Document,
    ) -> Option<Placed<'a>> {
        let ports = self.entry(sources)?.ports;
        let mut brought = BroughtIn::default();
        let node = match self {
            Self::Func(id) => sources.library.by_id(id)?.into(),
            Self::Special(special) => special.into(),
            Self::Compound { id, .. } => Node::instance(id),
            Self::Library { id, digest } => {
                let entry = sources.library_entry(id, digest)?;
                let entered = Entered::from_library(sources.shared.carried(entry), sources.library);
                brought = entered.bring_into(document, [id]);
                Node::instance(brought.id(id))
            }
            Self::Inputs => Boundary::Inputs.into(),
        };
        Some(Placed {
            brought,
            node,
            ports,
        })
    }

    /// Whether `other` lists the same thing, whatever changed in it since.
    pub(super) fn lists(self, other: Self) -> bool {
        match (self, other) {
            (Self::Compound { id, .. }, Self::Compound { id: other, .. })
            | (Self::Library { id, .. }, Self::Library { id: other, .. }) => id == other,
            _ => self == other,
        }
    }
}

impl<'a> PaletteSources<'a> {
    fn library_entry(self, id: CompoundId, digest: CompoundDigest) -> Option<&'a LibraryEntry> {
        let mut entries = self.shared.entries().iter();
        entries.find(|entry| entry.id == id && entry.digest == digest)
    }
}
