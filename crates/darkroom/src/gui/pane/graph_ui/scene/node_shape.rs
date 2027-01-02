//! [`NodeShape`]: what a node's card is laid out from.

use std::hash::{DefaultHasher, Hash, Hasher};

use scenarium::{Binding, ConstValue, Func, GhostBinding, GhostSource};

use crate::gui::graph_ctx::input_ctx::InputCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;

/// A digest of what sizes a node's card and places its ports, never saved. It does not see a change
/// of an input's [`ValueDomain`](scenarium::ValueDomain) alone, which can move only the width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeShape(u64);

/// What an input's row shows in its value column.
#[derive(Debug, Hash)]
enum Held<'a> {
    Nothing,
    Wire,
    Const(&'a ConstValue),
    GhostWire,
    GhostConst(&'a ConstValue),
}

impl<'a> Held<'a> {
    fn of(input: InputCtx<'a>) -> Self {
        match (input.binding(), input.ghost()) {
            (Some(Binding::Wire(_)), _) => Self::Wire,
            (Some(Binding::Const(value)), _) => Self::Const(value),
            (None, ghost) => Self::ghost(ghost),
        }
    }

    const fn ghost(held: Option<&'a GhostBinding>) -> Self {
        match held {
            None => Self::Nothing,
            Some(ghost) => match &ghost.source {
                GhostSource::Wire { .. } => Self::GhostWire,
                GhostSource::Const(value) => Self::GhostConst(value),
            },
        }
    }
}

impl NodeShape {
    pub(crate) fn of(node: NodeCtx<'_>) -> Self {
        let state = &mut DefaultHasher::new();
        node.name().hash(state);
        node.func().map(Func::id).hash(state);
        node.compound().hash(state);
        node.preview().hash(state);
        each(state, node.inputs(), |input| {
            (
                input.port().port,
                input.name(),
                input.data_type(),
                input.const_only(),
                input.takes_const(),
                Held::of(input),
            )
        });
        each(state, node.outputs(), |output| {
            (output.port().port, output.name())
        });
        each(state, node.events(), |event| (event.id, &event.name));
        each(state, node.trigger_rows(), |row| (row.id, &row.name));
        node.has_own_trigger().hash(state);
        each(state, node.ghost_inputs(), |ghost| {
            (ghost.port.port(), ghost.label, Held::ghost(ghost.held))
        });
        each(state, node.ghost_outputs(), |ghost| {
            (ghost.port.port(), ghost.label)
        });
        each(state, node.ghost_events(), |ghost| {
            (ghost.event.event, ghost.label)
        });
        each(state, node.ghost_triggers(), |ghost| {
            (ghost.trigger.trigger, ghost.label)
        });
        node.ghost_triggered().hash(state);
        node.ghost_count().hash(state);
        Self(state.finish())
    }
}

/// Hash what `key` reads of each of `items`, and where they end, so no two lists run together.
fn each<T, K: Hash>(
    state: &mut DefaultHasher,
    items: impl IntoIterator<Item = T>,
    key: impl Fn(T) -> K,
) {
    for item in items {
        Some(key(item)).hash(state);
    }
    None::<K>.hash(state);
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use scenarium::{
        Binding, ConstValue, DataType, FuncId, GhostBinding, GraphId, InputDecl, InputPort,
        InputState, OutputDecl, OutputPort, PortId, internals,
    };

    use crate::core::document::internals::DocumentFixture;
    use crate::gui::graph_ctx::test_internals::GraphCtxFixture;
    use crate::gui::pane::graph_ui::scene::node_shape::NodeShape;

    /// The shape follows what the card shows, a constant by its bits, and neither where the card is
    /// nor which node a wire comes from.
    #[test]
    fn a_shape_changes_with_what_the_card_shows() {
        let func = internals::stub_func(FuncId::unique(), "node")
            .pure()
            .input(1, InputDecl::optional("in", DataType::Float))
            .output(1, OutputDecl::new("out", DataType::Float))
            .build();
        let mut fixture = DocumentFixture::default();
        let [node, one, other] = [0; 3].map(|_| fixture.add(&func));
        let mut ctx = GraphCtxFixture::over(fixture);
        let input = InputPort::new(node, PortId::new(1));
        let shape = |ctx: &GraphCtxFixture| NodeShape::of(ctx.graph_ctx().node(node).unwrap());
        let mut holding = |state: InputState| {
            let main = ctx.open.document_mut().graphs.main_mut();
            main.set_input_state(input, state);
            shape(&ctx)
        };
        let port = PortId::new(1);
        let wired = |from| InputState::Live(Binding::Wire(OutputPort::new(from, port)));
        let constant = |value| InputState::Live(Binding::Const(ConstValue::Float(value)));

        let wire = holding(wired(one));
        assert_eq!(holding(wired(other)), wire, "a wire from another source");
        let shapes = [
            wire,
            holding(InputState::Unbound),
            holding(constant(1.0)),
            holding(constant(2.0)),
            holding(constant(0.0)),
            holding(constant(-0.0)),
            holding(InputState::Ghost(GhostBinding::from(Binding::Wire(
                OutputPort::new(one, port),
            )))),
            holding(InputState::Ghost(GhostBinding::from(Binding::Const(
                ConstValue::Float(1.0),
            )))),
        ];
        for (idx, shape) in shapes.iter().enumerate() {
            assert!(!shapes[..idx].contains(shape), "{idx} reads as another");
        }

        let rest = holding(InputState::Unbound);
        let document = ctx.open.document_mut();
        document
            .main_view
            .node_placements
            .get_mut(&node)
            .unwrap()
            .pos = Vec2::splat(500.0);
        assert_eq!(shape(&ctx), rest, "moved");
        let ghost = InputPort::new(node, PortId::new(9));
        let state =
            |held: Option<GhostBinding>| held.map_or(InputState::Unbound, InputState::Ghost);
        for held in [
            Some(GhostBinding::from(Binding::Wire(OutputPort::new(
                one, port,
            )))),
            None,
        ] {
            let shows = held.is_some();
            let document = ctx.open.document_mut();
            let main = document.graphs.main_mut();
            main.set_input_state(ghost, state(held));
            assert_eq!(shape(&ctx) != rest, shows, "a ghost port {shows}");
        }
        let document = ctx.open.document_mut();
        let main = document.graphs.graph(GraphId::Main).find(node).unwrap();
        assert_eq!(main.name, None);
        let main = document.graphs.main_mut();
        main.find_mut(node).unwrap().name = Some("other".to_owned());
        assert_ne!(shape(&ctx), rest, "renamed");
    }
}
