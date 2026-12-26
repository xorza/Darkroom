//! What a stroke in flight crosses: the breaker's scribble and the tie line, each handed to the
//! draws as a probe, which test it against the geometry they paint. Below both [`draw`] and
//! [`gesture`], which import it.
//!
//! [`draw`]: crate::gui::pane::graph_ui::draw
//! [`gesture`]: crate::gui::pane::graph_ui::gesture

pub(crate) mod breaker_probe;
pub(crate) mod scribble;
pub(crate) mod segments;
pub(crate) mod tie_line;
pub(crate) mod tie_probe;
