//! [`StretchHome`]: where the stretch a program node's picture shows through is kept, and the edit
//! that sets it.

use lens::{Choice, DisplayStretch};
use scenarium::{Binding, GraphId, InputPort, ProgramId};

use crate::core::document::Document;
use crate::core::document::navigation::Navigation;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::preview_func;

/// The place [`Document::preview_stretch`] reads, so a set shows wherever the picture does.
#[derive(Debug, Clone, Copy)]
pub(crate) enum StretchHome {
    /// The input that holds a preview node's Display: its own, or the one of an instance around it
    /// that passes its own in.
    Input { graph: GraphId, input: InputPort },
    /// The document's view state, for a node with no Display.
    View(ProgramId),
}

impl StretchHome {
    /// `None` where a person may not set it: the graph that holds it takes no edit, which need not
    /// be the preview's own, or a node computes it.
    pub(crate) fn of(document: &Document, program_id: ProgramId) -> Option<Self> {
        if !document.holds_preview_node(program_id) {
            return Some(Self::View(program_id));
        }
        let display = InputPort::new(program_id.node_id(), preview_func::DISPLAY_PORT);
        let home = document.graphs.constant_home(program_id.path(), display)?;
        let graph = document.graphs.graph_at(home.path)?;
        document.read_only(graph).is_none().then_some(Self::Input {
            graph,
            input: home.input,
        })
    }

    pub(crate) fn set(self, to: DisplayStretch) -> DocumentRequest {
        match self {
            Self::Input { graph, input } => {
                let to = Binding::Const(to.to_const());
                DocumentRequest::edit(graph, GraphIntent::set_input(input, to))
            }
            Self::View(program_id) => DocumentRequest::Navigate(Navigation::StretchView {
                program_id,
                stretch: to,
            }),
        }
    }
}
