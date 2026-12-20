//! One authored node. A [`Node`] keeps its id in the graph key; its [`NodeKind`] says whether it
//! is a body, a compound instance or a boundary node. What it declares resolves through a
//! [`Scope`](crate::Scope) into a [`NodeDecl`](crate::NodeDecl); the built-in [`special`] nodes
//! are below.

pub(crate) mod special;

use crate::decl::cache_mode::CacheMode;
use crate::decl::func::Func;
use crate::graph::node::special::SpecialNode;
use crate::identity::{CompoundId, FuncId};
use ::serde::{Deserialize, Serialize};

/// What a node *is*. Every kind resolves to a [`NodeDecl`](crate::NodeDecl) through a
/// [`Scope`](crate::Scope); only a node with a body runs, and it and an instance carry a
/// [`CacheMode`].
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) enum NodeKind {
    /// A node that runs: a library func or a built-in special, cached as `cache` says.
    Body {
        source: BodySource,
        cache: CacheMode,
    },
    /// An instance of `compound`. Its `cache` caches the values that leave it: the compile joins it
    /// into each program node the compound's `Outputs` node reads, at this instance's path.
    Instance {
        compound: CompoundId,
        cache: CacheMode,
    },
    /// One of a compound's two boundary nodes, which show its interface from inside.
    Boundary(Boundary),
}

/// What a node with a body runs.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum BodySource {
    Func(FuncId),
    /// A built-in special node, whose declaration is [`SpecialNode::func`].
    Special(SpecialNode),
}

/// Which of a compound's two boundary nodes.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Boundary {
    /// The node whose outputs are the interface's inputs.
    Inputs,
    /// The node whose inputs are the interface's outputs.
    Outputs,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub(crate) kind: NodeKind,
    /// The node's own name; `None` shows its declaration's
    /// ([`Scope::title`](crate::Scope::title)).
    pub name: Option<String>,

    /// Disabled nodes stay in the compiled program but ambient planning excludes them. A binding
    /// from one acts as unbound unless that producer is in the run's node seeds. A disabled
    /// instance disables every node inside it.
    pub disabled: bool,
}

impl Node {
    /// The id of the func this node instantiates, or `None` for any other kind.
    pub const fn func_id(&self) -> Option<FuncId> {
        match self.kind {
            NodeKind::Body {
                source: BodySource::Func(func_id),
                ..
            } => Some(func_id),
            _ => None,
        }
    }

    /// The id of the func this node's declaration is, a built-in's included; `None` for a node
    /// with no body.
    pub(crate) fn declared_func(&self) -> Option<FuncId> {
        match self.kind {
            NodeKind::Body {
                source: BodySource::Func(func_id),
                ..
            } => Some(func_id),
            NodeKind::Body {
                source: BodySource::Special(special),
                ..
            } => Some(special.func().id()),
            NodeKind::Instance { .. } | NodeKind::Boundary(_) => None,
        }
    }

    /// This node as a node of func `to`, keeping its name, cache mode and disabled flag.
    ///
    /// # Panics
    /// If this node runs no library func.
    pub(crate) fn redirected(&self, to: FuncId) -> Self {
        let NodeKind::Body {
            source: BodySource::Func(_),
            cache,
        } = self.kind
        else {
            panic!("only a func node is redirected");
        };
        Self {
            kind: NodeKind::Body {
                source: BodySource::Func(to),
                cache,
            },
            ..self.clone()
        }
    }

    /// Whether the node runs, so the compile emits a program node for it.
    pub const fn has_body(&self) -> bool {
        matches!(self.kind, NodeKind::Body { .. })
    }

    pub const fn special(&self) -> Option<SpecialNode> {
        match self.kind {
            NodeKind::Body {
                source: BodySource::Special(special),
                ..
            } => Some(special),
            _ => None,
        }
    }

    pub const fn compound(&self) -> Option<CompoundId> {
        match self.kind {
            NodeKind::Instance { compound, .. } => Some(compound),
            _ => None,
        }
    }

    /// Point this instance at compound `id`.
    ///
    /// # Panics
    /// If this node is no instance.
    pub fn set_compound(&mut self, id: CompoundId) {
        let NodeKind::Instance {
            compound: placed, ..
        } = &mut self.kind
        else {
            panic!("only an instance places a compound");
        };
        *placed = id;
    }

    pub const fn boundary(&self) -> Option<Boundary> {
        match self.kind {
            NodeKind::Boundary(boundary) => Some(boundary),
            _ => None,
        }
    }

    /// Where this node's output is cached, or an instance's outputs; `None` for a boundary node.
    /// A fresh func or special node copies its func's `default_cache_mode`.
    pub const fn cache(&self) -> Option<CacheMode> {
        match self.kind {
            NodeKind::Body { cache, .. } | NodeKind::Instance { cache, .. } => Some(cache),
            NodeKind::Boundary(_) => None,
        }
    }

    pub const fn cache_mut(&mut self) -> Option<&mut CacheMode> {
        match &mut self.kind {
            NodeKind::Body { cache, .. } | NodeKind::Instance { cache, .. } => Some(cache),
            NodeKind::Boundary(_) => None,
        }
    }

    /// An instance of the compound held under `id`, with no name of its own.
    pub const fn instance(id: CompoundId) -> Self {
        Self {
            kind: NodeKind::Instance {
                compound: id,
                cache: CacheMode::AUTO,
            },
            name: None,
            disabled: false,
        }
    }
}

impl From<&Func> for Node {
    /// A node of `func` with no name of its own, cached as the func's `default_cache_mode`;
    /// `Graph::add_func_node` seeds the default input bindings.
    fn from(func: &Func) -> Self {
        Self {
            kind: NodeKind::Body {
                source: BodySource::Func(func.id()),
                cache: func.default_cache_mode(),
            },
            name: None,
            disabled: false,
        }
    }
}

impl From<SpecialNode> for Node {
    /// A built-in with no name of its own, cached as its hardcoded declaration says.
    fn from(special: SpecialNode) -> Self {
        Self {
            kind: NodeKind::Body {
                source: BodySource::Special(special),
                cache: special.func().default_cache_mode(),
            },
            name: None,
            disabled: false,
        }
    }
}

impl From<Boundary> for Node {
    /// A compound's boundary node, which shows its side's name.
    fn from(boundary: Boundary) -> Self {
        Self {
            kind: NodeKind::Boundary(boundary),
            name: None,
            disabled: false,
        }
    }
}

impl Boundary {
    /// The name a boundary node shows on its side.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Inputs => "Inputs",
            Self::Outputs => "Outputs",
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::decl::cache_mode::CacheMode;
    use crate::graph::node::{BodySource, Node, NodeKind};
    use crate::identity::FuncId;

    impl Node {
        /// A node of func `func_id` with no wiring, before anything resolved its
        /// func: unnamed and on the default `CacheMode`, as a document saved against a
        /// library that later dropped the func leaves it.
        pub(crate) const fn unresolved(func_id: FuncId) -> Self {
            Self {
                kind: NodeKind::Body {
                    source: BodySource::Func(func_id),
                    cache: CacheMode::AUTO,
                },
                name: None,
                disabled: false,
            }
        }
    }
}
