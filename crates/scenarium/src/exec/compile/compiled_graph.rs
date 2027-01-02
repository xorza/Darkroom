//! The compile artifact: the lowered graph, topology plus code, and every question a host asks of
//! one.
//!
//! Built once by the [`Compiler`](crate::exec::compile::Compiler)'s walk, with no mutators, then
//! installed as runtime state; deliberately not a persistence format. Self-contained: everything
//! a run needs was copied out of the [`Library`](crate::library::Library) at compile.
//!
//! **One program node, one execution node, one [`ProgramId`].** An authored node outside every
//! instance is one program node; one inside a compound is one per instance, each under its own
//! path. Resolving a program id against the artifact is a search of its own id column.

use std::mem;
use std::ops::{Index, Range};
use std::sync::Arc;

use crate::containers::col::{Col, Idx, Span};
use crate::data::codec::Codecs;
use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::decl::cache_mode::CacheMode;
use crate::decl::func::FuncBehavior;
use crate::decl::func::event_lambda::EventLambda;
use crate::decl::func::func_lambda::FuncLambda;
use crate::decl::func::func_signature::FuncRef;
use crate::exec::idx::{EventIdx, InputIdx, NodeIdx, OutputAddr, OutputIdx, SubscriberIdx};
use crate::exec::program_event::ProgramEvent;
use crate::graph::node::special::SpecialNode;
use crate::identity::instance_path::InstancePath;
use crate::identity::program_id::ProgramId;
use crate::identity::{FuncId, PortId};

#[derive(Clone, Debug, Default)]
pub(crate) enum ExecBinding {
    #[default]
    None,
    Const(ConstValue),
    Wire(OutputAddr),
}

#[derive(Debug, Clone)]
pub(crate) struct ExecInput {
    /// The id the declaration gives the port, by which a report names it.
    pub(crate) port: PortId,
    pub(crate) required: bool,
    /// The type the port declares. Of a path one, a bound value's filesystem referent contributes to
    /// this input's digest, and a run refuses a value this system cannot read as written; of an
    /// `Int` one, a run refuses a float with no integer.
    pub(crate) data_type: DataType,
    pub(crate) binding: ExecBinding,
}

#[derive(Debug)]
pub(crate) struct ExecEvent {
    /// This event's run in [`CompiledGraph::subscribers`].
    pub(crate) subscribers: Span<SubscriberIdx>,
    pub(crate) lambda: EventLambda,
}

/// Topology + code for one lowered node. Immutable across runs; per-run state lives in
/// `NodeIdx`-aligned columns, and cross-run cache slots are keyed by program id.
///
/// Everything here is `Copy` but the lambda, an `Arc`, so taking one off a declaration is a
/// refcount bump, which is what `Clone` is for. Refused: a hot and a cold half, the constants in
/// a side column: at the 65 536-node bound the columns are about 12 MiB, and no pass is bound by
/// them.
#[derive(Debug, Clone)]
pub(crate) struct ExecNode {
    pub(crate) sink: bool,
    /// The authoring node is disabled. Ambient planning excludes it; an explicit node seed
    /// overrides it for that run.
    pub(crate) disabled: bool,
    /// Copied from the node's func. Only `Pure` is content-cacheable; the digest of an `Impure`
    /// node, or any node downstream of one, is `None`.
    pub(crate) behavior: FuncBehavior,

    /// The authoring node's cache mode: [`CacheMode::caches_in_ram`] gates RAM retention and
    /// [`CacheMode::disk`] the disk load/store; disk is honored only when the node has a content
    /// digest and a disk root is configured.
    pub(crate) cache: CacheMode,

    /// `Some` for a built-in [`SpecialNode`] (lowered from a
    /// [`BodySource::Special`](crate::graph::node::BodySource::Special) node). The planner
    /// recognizes the kind, so a subscribed `RunSinks` promotes a fired event into a full sinks
    /// run, and the node's interface comes from the hardcoded spec, not the library.
    pub(crate) special: Option<SpecialNode>,

    pub(crate) inputs: Span<InputIdx>,
    pub(crate) outputs: Span<OutputIdx>,
    pub(crate) events: Span<EventIdx>,

    pub(crate) func_ref: FuncRef,

    pub(crate) lambda: FuncLambda,
}

/// The name each input's declaration gives it, one text after another. Apart from the inputs, as a
/// run reads one only to refuse the value it holds.
#[derive(Debug, Default)]
pub(crate) struct InputNames {
    text: String,
    ranges: Col<InputIdx, Range<u32>>,
}

impl InputNames {
    pub(crate) fn push(&mut self, name: &str) {
        let start = self.end();
        self.text.push_str(name);
        self.ranges.push(start..self.end());
    }

    fn end(&self) -> u32 {
        u32::try_from(self.text.len()).expect("a program's input names fit in 4 GiB")
    }
}

impl Index<InputIdx> for InputNames {
    type Output = str;

    fn index(&self, idx: InputIdx) -> &str {
        let Range { start, end } = self.ranges[idx];
        &self.text[start as usize..end as usize]
    }
}

/// One node of a program, as a host reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramNode {
    pub id: ProgramId,
    /// A built-in's too.
    pub func: FuncId,
    /// It is off, or lies inside an instance that is: no run reaches it but one that names it.
    pub disabled: bool,
}

/// The compile artifact: the lowered, immutable program. Self-contained: executing it needs
/// neither the authoring graph nor the library.
///
/// [`Default`] is the empty artifact an engine holds before anything is installed.
#[derive(Debug, Default)]
pub struct CompiledGraph {
    /// The dense node column, which every per-run column and set aligns to. Ordered by
    /// `ProgramId`, so artifacts are deterministic however the authoring graphs were walked.
    pub(crate) e_nodes: Col<NodeIdx, ExecNode>,
    /// `NodeIdx` to program id, for the host boundary. **Sorted**, so it answers the reverse
    /// direction too; see [`node`](Self::node).
    pub(crate) program_ids: Col<NodeIdx, ProgramId>,
    pub(crate) inputs: Col<InputIdx, ExecInput>,
    pub(crate) input_names: InputNames,
    pub(crate) events: Col<EventIdx, ExecEvent>,
    /// Every event's subscribers, one event's run after another.
    pub(crate) subscribers: Col<SubscriberIdx, NodeIdx>,
    /// Each output port's declared type, every node's run after another, which each node's
    /// `outputs` addresses: what a run holds a lambda's values to, and the length of each
    /// per-run output column.
    pub(crate) output_types: Col<OutputIdx, DataType>,
    /// The library's disk codecs when this was compiled, used to encode and decode its values.
    pub(crate) codecs: Arc<Codecs>,
}

impl Index<NodeIdx> for CompiledGraph {
    type Output = ExecNode;

    fn index(&self, idx: NodeIdx) -> &ExecNode {
        &self.e_nodes[idx]
    }
}

impl CompiledGraph {
    /// Where a program node landed, or `None` if this artifact holds no compiled work for it.
    ///
    /// The one place the host's ids cross into the dense space. A binary search, as the compile
    /// places nodes in id order.
    pub(crate) fn node(&self, program_id: ProgramId) -> Option<NodeIdx> {
        self.program_ids.search_sorted(&program_id)
    }

    /// Whether this artifact holds compiled work for a program node: whether it can seed a run and
    /// whether a report naming it belongs to this install.
    pub fn contains(&self, program_id: ProgramId) -> bool {
        self.node(program_id).is_some()
    }

    /// Every node of the program, in id order.
    pub fn nodes(&self) -> impl Iterator<Item = ProgramNode> {
        self.program_ids.iter_indexed().map(|(node_idx, &id)| {
            let e_node = &self[node_idx];
            ProgramNode {
                id,
                func: e_node.func_ref.id(),
                disabled: e_node.disabled,
            }
        })
    }

    /// The func `program_id` runs, a built-in's included; `None` where [`Self::contains`] is false.
    pub fn func_id(&self, program_id: ProgramId) -> Option<FuncId> {
        self.node(program_id)
            .map(|node_idx| self[node_idx].func_ref.id())
    }

    /// Each program node inside the instances `path` names, nested instances included, in id
    /// order: one contiguous run of the sorted ids, as every id beginning with the path sorts
    /// after it and before any id past it.
    pub fn program_ids_within(&self, path: InstancePath) -> impl Iterator<Item = ProgramId> {
        let ids = self.program_ids.iter().as_slice();
        let prefix = path.ids();
        let start = ids.partition_point(|id| id.ids() < prefix);
        let len = ids[start..].partition_point(|id| id.ids().starts_with(prefix));
        ids[start..start + len].iter().copied()
    }

    /// Whether `event`, fired over `prev`, is one a loop over this program would fire too: both hold
    /// the emitter, with one `func_ref`, as a replaced node keeps its id, and here the event has a
    /// subscriber, which one of a disabled emitter has not.
    pub(crate) fn keeps_event(&self, prev: &Self, event: ProgramEvent) -> bool {
        let emitters = self.node(event.program_id).zip(prev.node(event.program_id));
        emitters.is_some_and(|(here, there)| {
            self[here].func_ref == prev[there].func_ref
                && self.events[self[here].events]
                    .get(event.event_idx)
                    .is_some_and(|e_event| !e_event.subscribers.is_empty())
        })
    }

    /// Move `col`, aligned to `prev`, onto this program's dense node space, pairing entries by
    /// stable id: an entry whose node both programs hold moves to its new index through `carry`,
    /// one whose node this program dropped is dropped, and a node this program adds gets `fresh`.
    ///
    /// A merge walk rather than a map: both id columns are sorted, and a map would allocate for a
    /// walk of microseconds per install.
    pub(crate) fn realign<T>(
        &self,
        prev: &Self,
        col: &mut Col<NodeIdx, T>,
        mut carry: impl FnMut(NodeIdx, T) -> T,
        mut fresh: impl FnMut(NodeIdx) -> T,
    ) {
        debug_assert_eq!(
            col.len(),
            prev.program_ids.len(),
            "the column spans the program it is moving from"
        );
        let mut old = mem::replace(col, Col::with_capacity(self.program_ids.len()));
        let mut old = prev.program_ids.iter().copied().zip(old.drain()).peekable();
        for (node_idx, &program_id) in self.program_ids.iter_indexed() {
            while old.next_if(|(old_id, _)| *old_id < program_id).is_some() {}
            let entry = match old.next_if(|(old_id, _)| *old_id == program_id) {
                Some((_, value)) => carry(node_idx, value),
                None => fresh(node_idx),
            };
            col.push(entry);
        }
    }

    /// Each output `node_idx`'s inputs are wired to, in input order; a constant or unbound input
    /// is none.
    pub(crate) fn wires(&self, node_idx: NodeIdx) -> impl Iterator<Item = OutputAddr> + '_ {
        self.inputs[self[node_idx].inputs]
            .iter()
            .filter_map(|input| match input.binding {
                ExecBinding::Wire(address) => Some(address),
                ExecBinding::Const(_) | ExecBinding::None => None,
            })
    }

    /// The name the editor shows for input `idx` of `node_idx`.
    ///
    /// # Panics
    /// If the node has no such input.
    pub(crate) fn input_name(&self, node_idx: NodeIdx, idx: usize) -> &str {
        let inputs = self[node_idx].inputs;
        assert!(idx < inputs.len(), "a func names an input it declares");
        &self.input_names[InputIdx::from_idx(inputs.range().start + idx)]
    }

    pub(crate) fn output_idx(&self, address: OutputAddr) -> OutputIdx {
        self[address.node_idx].outputs.nth(address.port_idx)
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::containers::col::{Idx, Span};
    use crate::decl::cache_mode::CacheMode;
    use crate::decl::func::FuncBehavior;
    use crate::decl::func::func_lambda::FuncLambda;
    use crate::exec::compile::compiled_graph::{CompiledGraph, ExecNode};
    use crate::exec::idx::NodeIdx;
    use crate::identity::FuncId;
    use crate::identity::program_id::ProgramId;
    use crate::internals::portless_func_ref;

    impl ExecNode {
        /// An enabled, impure, uncached node with no ports, no func id yet and a no-op body: a
        /// hand-built fixture's start.
        pub(crate) fn bare() -> Self {
            Self {
                sink: false,
                disabled: false,
                behavior: FuncBehavior::Impure,
                cache: CacheMode::NEVER,
                special: None,
                inputs: Span::default(),
                outputs: Span::default(),
                events: Span::default(),
                func_ref: portless_func_ref(FuncId::nil()),
                lambda: FuncLambda::stub(),
            }
        }
    }

    impl CompiledGraph {
        /// Append one node, assigning the next dense index. Ids ascend, because
        /// [`node`](CompiledGraph::node) binary-searches `program_ids`; ascending also means
        /// unique.
        pub(crate) fn push(&mut self, id: ProgramId, e_node: ExecNode) -> NodeIdx {
            assert!(
                self.program_ids.iter().last().is_none_or(|last| *last < id),
                "a program's nodes are placed in ascending id order"
            );
            let node_idx = NodeIdx::from_idx(self.e_nodes.len());
            self.program_ids.push(id);
            self.e_nodes.push(e_node);
            node_idx
        }

        /// A program of portless `nodes`, each with the func it runs, sorted on the way in like
        /// the real walk.
        pub fn bare(nodes: impl IntoIterator<Item = (ProgramId, FuncId)>) -> Self {
            let mut nodes: Vec<(ProgramId, FuncId)> = nodes.into_iter().collect();
            nodes.sort_unstable();
            let mut compiled = Self::default();
            for (program_id, func_id) in nodes {
                let e_node = ExecNode {
                    func_ref: portless_func_ref(func_id),
                    ..ExecNode::bare()
                };
                compiled.push(program_id, e_node);
            }
            compiled
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::exec::compile::compiled_graph::{CompiledGraph, ExecNode};
    use crate::identity::program_id::ProgramId;

    /// Id lookups for a unit test that stood a program up by hand. Production carries `NodeIdx`.
    impl CompiledGraph {
        pub(crate) fn by_id(&self, id: ProgramId) -> &ExecNode {
            &self[self.node(id).expect("the fixture placed this node")]
        }

        pub(crate) fn by_id_mut(&mut self, id: ProgramId) -> &mut ExecNode {
            let node_idx = self.node(id).expect("the fixture placed this node");
            &mut self.e_nodes[node_idx]
        }
    }
}
