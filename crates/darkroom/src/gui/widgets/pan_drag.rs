//! A pan drag measured from where it latched.

use glam::Vec2;

use crate::core::document::viewport::Viewport;

/// Pans `v` by a drag of total `delta` from the pan `anchor` latched, then folds this frame's
/// `scroll` onto it.
///
/// Measured from the latch rather than integrated, so a dropped frame cannot drift; the anchor
/// moves by what the scroll changed, so the next frame measures from the scrolled pan.
pub(crate) fn fold(
    anchor: &mut Vec2,
    delta: Vec2,
    v: &mut Viewport,
    scroll: impl FnOnce(&mut Viewport),
) {
    let dragged = *anchor + delta;
    v.pan = dragged;
    scroll(v);
    *anchor += v.pan - dragged;
}
