//! How far from the origin a node, a tie and a camera go.

use glam::Vec2;

/// The farthest a position or a camera's pan lies from the origin on an axis: 2²⁴, past which an
/// `f32` no longer holds each whole pixel. Far under it the canvas's arithmetic overflows nothing.
const POS_MAX: f32 = 16_777_216.0;

/// `pos`, each axis held within [`POS_MAX`]. Each edit and each move of a camera writes what this
/// gives, and a load resets what it would move, so no place the editor took is lost at the next
/// open.
pub(crate) fn reachable(pos: Vec2) -> Vec2 {
    pos.clamp(Vec2::splat(-POS_MAX), Vec2::splat(POS_MAX))
}

pub(crate) fn is_reachable(pos: Vec2) -> bool {
    reachable(pos) == pos
}
