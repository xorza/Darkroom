//! [`PreviewSpawn`]: a new preview node that reads an output.

use glam::Vec2;
use scenarium::{Binding, Func, GraphId, InputPort, Library, NodeId, OutputPort, Wiring};

use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;
use crate::core::preview_func;

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewSpawn {
    pub(crate) port: OutputPort,
    pub(crate) pos: Vec2,
    pub(crate) node_id: NodeId,
}

impl PreviewSpawn {
    /// A new preview of `port` at `pos` in `graph`; `None` where the library holds no preview func.
    pub(crate) fn plan(
        library: &Library,
        graph: GraphId,
        port: OutputPort,
        pos: Vec2,
    ) -> Option<Plan> {
        let func = preview_func::registered(library)?;
        let node_id = NodeId::unique();
        let mut plan = Plan::default();
        plan.graph(graph, Self { port, pos, node_id }.intents(func));
        Some(plan)
    }

    /// The two intents that spawn the preview `func` declares, together so one undo removes node
    /// and wire.
    pub(crate) fn intents(self, func: &Func) -> [GraphIntent; 2] {
        let Self { port, pos, node_id } = self;
        [
            GraphIntent::AddNode {
                pos,
                node_id,
                node: func.into(),
                bindings: Wiring::defaults(node_id, func.ports()),
            },
            GraphIntent::SetInput {
                input: InputPort::new(
                    node_id,
                    func.inputs()
                        .first()
                        .expect("a preview func takes the previewed value first")
                        .id,
                ),
                to: Some(Binding::Wire(port)),
            },
        ]
    }
}
