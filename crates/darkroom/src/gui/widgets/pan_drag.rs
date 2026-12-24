//! A pan drag measured from where it latched.

use glam::Vec2;

use crate::core::document::viewport::Viewport;

/// Pans `v` by a drag of total `delta` from the pan `anchor` latched, then folds this frame's
/// `scroll` onto it. A `None` delta, the drag's release, ends the drag; an idle anchor drives
/// nothing.
///
/// Measured from the latch rather than integrated, so a dropped frame cannot drift; the anchor
/// moves by what the scroll changed, so the next frame measures from the scrolled pan.
pub(crate) fn fold(
    anchor: &mut Option<Vec2>,
    delta: Option<Vec2>,
    v: &mut Viewport,
    scroll: impl FnOnce(&mut Viewport),
) {
    match (&anchor, delta) {
        (Some(start), Some(delta)) => v.pan = *start + delta,
        (_, None) => *anchor = None,
        (None, Some(_)) => {}
    }
    let dragged = v.pan;
    scroll(v);
    if let Some(start) = anchor {
        *start += v.pan - dragged;
    }
}
