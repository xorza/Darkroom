//! [`Manifest`]: the saved declaration of each func a file's graphs name.
//!
//! # Decisions
//!
//! - **The file carries a manifest, and memory holds none.** A save derives it from the library
//!   ([`GraphSet::manifest`](crate::GraphSet::manifest)) and a load spends it
//!   ([`GraphSet::reconcile`](crate::GraphSet::reconcile)), so a load whose library lost a func,
//!   or a port of one, still knows what the func showed. As `Cargo.lock` records what a build
//!   resolved, and as ComfyUI writes each node's inputs and outputs into the workflow
//!   ([workflow JSON](https://docs.comfy.org/specs/workflow_json)). Refused: the declaration on
//!   every node, as ComfyUI, Blender and Unreal write it; a table kept in memory for live
//!   funcs, a copy of the library that each edit and undo has to keep in step.
//! - **What a load learns from it, it moves onto what needs it**: a ghost node's saved
//!   declaration, a ghost's saved port. So a definition with its ghosts is one value in a clip,
//!   an undo step and a library file. Refused: missing funcs' declarations in a table of the
//!   set, which a compound travels without. The names of types are the exception
//!   ([`TypeNames`]): an id names one type for good, so the set keeps them aside.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::decl::saved_decl::SavedDecl;
use crate::graph::type_names::TypeNames;
use crate::identity::FuncId;

/// The saved declaration of each func a file's graphs name, and the name of each type its ports
/// name, as the library gave them at the save.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(deserialize_with = "crate::graph::serde::deserialize_manifest_funcs")]
    funcs: BTreeMap<FuncId, SavedDecl>,
    types: TypeNames,
}

impl Manifest {
    pub const fn types(&self) -> &TypeNames {
        &self.types
    }

    /// This manifest with `types` in place of the names it holds.
    #[must_use]
    pub fn with_types(self, types: TypeNames) -> Self {
        Self { types, ..self }
    }

    pub fn func(&self, id: FuncId) -> Option<&SavedDecl> {
        self.funcs.get(&id)
    }

    /// Keeps the declaration of each func `named` holds of.
    pub fn retain_funcs(&mut self, named: impl Fn(FuncId) -> bool) {
        self.funcs.retain(|&id, _| named(id));
    }

    /// Iterates in func-id order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (FuncId, &SavedDecl)> {
        self.funcs.iter().map(|(id, saved)| (*id, saved))
    }
}

impl FromIterator<(FuncId, SavedDecl)> for Manifest {
    /// Keeps the first declaration given for an id.
    fn from_iter<I: IntoIterator<Item = (FuncId, SavedDecl)>>(funcs: I) -> Self {
        let mut held = BTreeMap::new();
        for (id, saved) in funcs {
            held.entry(id).or_insert(saved);
        }
        Self {
            funcs: held,
            types: TypeNames::default(),
        }
    }
}
