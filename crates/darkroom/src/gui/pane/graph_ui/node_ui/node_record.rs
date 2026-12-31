//! [`NodeRecord`]: one node body's record pass.

use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::theme::hover::Hover;

/// One node body as the record pass draws it: the node, the canvas pass it sits in, and whether the
/// pointer is over it.
///
/// `Ui` stays outside: palantir hands each nested panel's body its own `Ui`, so a context holding
/// one could not ride into the closures recording the children.
#[derive(Debug)]
pub(super) struct NodeRecord<'a> {
    pub(super) node: NodeCtx<'a>,
    pub(super) draw_ctx: DrawCtx<'a>,
    /// Asked once a pass, before the subtree that reads it records.
    pub(super) hover: Hover,
}

impl NodeRecord<'_> {
    /// Whether the pointer is over the node. The port tooltips, composed per port per frame, are
    /// built under it alone.
    pub(super) const fn hovered(&self) -> bool {
        matches!(self.hover, Hover::Over)
    }
}
