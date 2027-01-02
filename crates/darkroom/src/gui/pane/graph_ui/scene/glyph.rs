//! [`Glyph`]: what a wire ends on.

use scenarium::{EventPort, GraphId, InputPort, NodeId, OutputPort, TriggerPort};

use palantir::WidgetId;

use crate::core::document::port_ref::PortRef;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::wid;

/// A glyph of a node that a wire ends on. A typed end converts into its live glyph, as a held wire
/// starts on and lands on no other.
///
/// One key for one table of all of them, as there is one pointer and so one hover. Refused: a table
/// for each kind, which the compiler tells apart, but which each reader then picks among.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Glyph {
    Port(PortRef),
    /// The white triangle under a node's outputs.
    Event(EventPort),
    /// A node's own, the arrow on the header of a sink and of an instance with a trigger, or a row of
    /// the `Outputs` node.
    Trigger(TriggerPort),
    /// The hollow dot of a port its node does not declare, where a ghost wire ends.
    GhostPort(PortRef),
    GhostEvent(EventPort),
    GhostTrigger(TriggerPort),
}

impl From<PortRef> for Glyph {
    fn from(port: PortRef) -> Self {
        Self::Port(port)
    }
}

impl From<InputPort> for Glyph {
    fn from(port: InputPort) -> Self {
        Self::Port(PortRef::from(port))
    }
}

impl From<OutputPort> for Glyph {
    fn from(port: OutputPort) -> Self {
        Self::Port(PortRef::from(port))
    }
}

impl From<EventPort> for Glyph {
    fn from(event: EventPort) -> Self {
        Self::Event(event)
    }
}

impl From<TriggerPort> for Glyph {
    fn from(trigger: TriggerPort) -> Self {
        Self::Trigger(trigger)
    }
}

impl Glyph {
    pub(crate) const fn node(self) -> NodeId {
        match self {
            Self::Port(port) | Self::GhostPort(port) => port.node_id(),
            Self::Event(event) | Self::GhostEvent(event) => event.node_id,
            Self::Trigger(trigger) | Self::GhostTrigger(trigger) => trigger.node_id,
        }
    }

    pub(crate) fn wid(self, graph: GraphId) -> WidgetId {
        match self {
            Self::Port(port) => wid::port_circle(graph, port),
            Self::Event(event) => wid::event_glyph(graph, event),
            Self::Trigger(trigger) => wid::trigger_glyph(graph, trigger),
            Self::GhostPort(port) => wid::ghost_port(graph, port),
            Self::GhostEvent(event) => wid::ghost_event(graph, event),
            Self::GhostTrigger(trigger) => wid::ghost_trigger_glyph(graph, trigger),
        }
    }

    /// The ghost its node shows in its place once it no longer declares it.
    pub(crate) const fn ghost(self) -> Self {
        match self {
            Self::Port(port) | Self::GhostPort(port) => Self::GhostPort(port),
            Self::Event(event) | Self::GhostEvent(event) => Self::GhostEvent(event),
            Self::Trigger(trigger) | Self::GhostTrigger(trigger) => Self::GhostTrigger(trigger),
        }
    }

    /// Whether its node declares what it stands for, as no ghost's does.
    pub(crate) fn is_declared(self, graph_ctx: GraphCtx<'_>) -> bool {
        graph_ctx.node(self.node()).is_some_and(|node| match self {
            Self::Port(PortRef::Input(port)) => node.input(port.port).is_some(),
            Self::Port(PortRef::Output(port)) => node.output(port.port).is_some(),
            Self::Event(event) => node.event(event.event).is_some(),
            Self::Trigger(trigger) => node.has_trigger(trigger.trigger),
            Self::GhostPort(_) | Self::GhostEvent(_) | Self::GhostTrigger(_) => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use scenarium::{EventPort, GraphId, NodeId, PortId, TriggerPort};

    use crate::core::document::port_ref::PortRef;
    use crate::gui::pane::graph_ui::scene::glyph::Glyph;

    /// Each glyph names its node, and its ghost is the same end under a widget of its own: the two
    /// sides, the three kinds and their ghosts share the port id 1 here, and no two an id.
    #[test]
    fn every_glyph_of_a_node_has_a_widget_of_its_own() {
        let (node, one) = (NodeId::from_u128(7), PortId::new(1));
        let live = [
            Glyph::from(PortRef::input(node, one)),
            Glyph::from(PortRef::output(node, one)),
            Glyph::from(EventPort::new(node, one)),
            Glyph::from(TriggerPort::new(node, one)),
        ];
        let all: Vec<Glyph> = live
            .into_iter()
            .flat_map(|glyph| [glyph, glyph.ghost()])
            .collect();
        let wids: HashSet<_> = all.iter().map(|glyph| glyph.wid(GraphId::Main)).collect();
        assert_eq!(wids.len(), 8);
        for glyph in all {
            assert_eq!(glyph.node(), node);
            assert_eq!(glyph.ghost().ghost(), glyph.ghost());
        }
    }
}
