//! [`NodeBuilder`]: one node of a hand-built program, under construction.

use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::decl::cache_mode::CacheMode;
use crate::decl::func::FuncBehavior;
use crate::decl::func::func_lambda::FuncLambda;
use crate::decl::func::func_signature::FuncRef;
use crate::decl::func::func_signature::FuncSignature;
use crate::decl::ports::{Numbered, OutputDecl, Ports};
use crate::exec::compile::compiled_graph::{ExecBinding, ExecEvent, ExecInput, ExecNode};
use crate::identity::program_id::ProgramId;
use crate::identity::{FuncId, NodeId, PortId};
use crate::internals;
use crate::internals::program::{Placed, ProgramBuilder};

/// One node under construction; [`add`](Self::add) packs its ports into the program's columns,
/// contiguous as a compile leaves them, each named `in` or `out` and its position.
#[derive(Debug)]
pub(crate) struct NodeBuilder<'a> {
    owner: &'a mut ProgramBuilder,
    e_node: ExecNode,
    inputs: Vec<ExecInput>,
    outputs: Vec<OutputDecl>,
    events: Vec<ExecEvent>,
    func_id: Option<FuncId>,
    program_id: Option<ProgramId>,
}

impl<'a> NodeBuilder<'a> {
    pub(super) fn new(owner: &'a mut ProgramBuilder) -> Self {
        Self {
            owner,
            e_node: ExecNode::bare(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            events: Vec::new(),
            func_id: None,
            program_id: None,
        }
    }

    pub(crate) fn sink(mut self) -> Self {
        self.e_node.sink = true;
        self
    }

    pub(crate) fn pure(mut self) -> Self {
        self.e_node.behavior = FuncBehavior::Pure;
        self
    }

    pub(crate) fn cache(mut self, mode: CacheMode) -> Self {
        self.e_node.cache = mode;
        self
    }

    /// Override the implementation this node's slot is owned by. Placement gives each node a
    /// distinct one; reinstalling a node under the *same* one keeps its state.
    pub(crate) fn func(mut self, func_id: FuncId) -> Self {
        self.func_id = Some(func_id);
        self
    }

    /// Override the stable id this node is placed under, for a fixture that reinstalls a
    /// *different* set of nodes, where surviving ids keep their slots while the index space
    /// shifts. Ids must still ascend, since `program_ids` is binary-searched.
    pub(crate) fn id(mut self, program_id: ProgramId) -> Self {
        self.program_id = Some(program_id);
        self
    }

    pub(crate) fn lambda(mut self, lambda: FuncLambda) -> Self {
        self.e_node.lambda = lambda;
        self
    }

    /// An optional input of any type reading `binding`.
    pub(crate) fn input(self, binding: ExecBinding) -> Self {
        self.typed_input(DataType::Any, binding)
    }

    /// A required input reading `binding` — [`ExecBinding::None`] for the
    /// unbound case the planner verdicts `MissingInputs`.
    pub(crate) fn required(self, binding: ExecBinding) -> Self {
        self.push_input(true, DataType::Any, binding)
    }

    /// An optional input carrying a literal.
    pub(crate) fn const_input(self, value: impl Into<ConstValue>) -> Self {
        self.input(ExecBinding::Const(value.into()))
    }

    /// An optional input declared `data_type`, for what a run reads off the declaration.
    pub(crate) fn typed_input(self, data_type: DataType, binding: ExecBinding) -> Self {
        self.push_input(false, data_type, binding)
    }

    /// One more input, its port numbered from 1 as a func's builder numbers them.
    fn push_input(mut self, required: bool, data_type: DataType, binding: ExecBinding) -> Self {
        let number = u32::try_from(self.inputs.len() + 1).expect("a fixture has few inputs");
        self.inputs.push(ExecInput {
            port: PortId::new(number),
            required,
            data_type,
            binding,
        });
        self
    }

    /// `count` outputs, each `Int`.
    pub(crate) fn outputs(self, count: u32) -> Self {
        self.output_types((0..count).map(|_| DataType::Int))
    }

    /// One output per type, declared in the node's signature as a func's are,
    /// which is where an output type reaches the digest.
    pub(crate) fn output_types(mut self, types: impl IntoIterator<Item = DataType>) -> Self {
        for data_type in types {
            let name = format!("out{}", self.outputs.len());
            self.outputs.push(OutputDecl::new(name, data_type));
        }
        self
    }

    /// Declare one event whose subscribers are `subscribers`, in order.
    pub(crate) fn event(mut self, subscribers: impl IntoIterator<Item = Placed>) -> Self {
        let subscribers = self
            .owner
            .program
            .subscribers
            .append(subscribers.into_iter().map(|node| node.node_idx));
        self.events.push(ExecEvent {
            subscribers,
            lambda: internals::stub_event(),
        });
        self
    }

    /// Place the node and hand back where it landed.
    pub(crate) fn add(self) -> Placed {
        let NodeBuilder {
            owner,
            mut e_node,
            inputs,
            outputs,
            events,
            func_id,
            program_id,
        } = self;
        let pos = owner.placed.len();
        // Ids ascend from 1 with the placement, so `program_ids` stays sorted (which
        // `CompiledGraph::node` binary-searches) and index 0 is not the nil id.
        let program_id =
            program_id.unwrap_or_else(|| ProgramId::from(NodeId::from_u128(pos as u128 + 1)));
        // Keyed to the node's id, not its position: a func id that moved with the position would
        // read as a changed implementation across a reinstall and drop the node's state.
        let func_id = func_id.unwrap_or_else(|| FuncId::from_u128(program_id.node_id().as_u128()));
        let ports = Ports {
            inputs: Vec::new(),
            outputs: outputs
                .into_iter()
                .zip(1..)
                .map(|(output, number)| Numbered::new(PortId::new(number), output))
                .collect(),
        };
        e_node.func_ref = FuncRef::new(func_id, 0, FuncSignature::of(&ports, &[]));
        for idx in 0..inputs.len() {
            owner.program.input_names.push(&format!("in{idx}"));
        }
        e_node.inputs = owner.program.inputs.append(inputs);
        e_node.outputs = owner
            .program
            .output_types
            .append(ports.outputs.iter().map(|output| output.data_type));
        e_node.events = owner.program.events.append(events);
        let node_idx = owner.program.push(program_id, e_node);
        let placed = Placed {
            program_id,
            node_idx,
        };
        owner.placed.push(placed);
        placed
    }
}
