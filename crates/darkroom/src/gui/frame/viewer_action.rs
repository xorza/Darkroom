//! [`ViewerAction`]: what a row over an image viewer asks of it.

use palantir::{Drag, PointerButton, ScrollInput};

/// What only the viewer can do, as it holds its framing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ViewerAction {
    /// Fit the image to the pane.
    Fit,
    /// One source pixel a display pixel, about the pane's center.
    Actual,
    /// A step of a drag by `button`, which pans.
    Drag {
        button: PointerButton,
        drag: Drag,
    },
    Scroll(ScrollInput),
}
