//! What a drag over the canvas does while it is held, and the menus over it.
//!
//! Each gesture owns the state one drag keeps from step to step and emits intents rather than
//! editing the document. [`gestures`] holds the one in flight and hands it each step. The shared
//! halves: [`group_drag`], behind every node drag; [`glyph_drag`], a drag from one glyph to another;
//! and [`item_menu`] over [`anchored_menu`], the popups.

pub(crate) mod aim;
pub(crate) mod anchored_menu;
pub(crate) mod breaker_ui;
pub(crate) mod gestures;
pub(crate) mod glyph_drag;
pub(crate) mod group_drag;
pub(crate) mod item_menu;
pub(crate) mod new_node_ui;
pub(crate) mod node_menu_ui;
pub(crate) mod pan_zoom;
pub(crate) mod preview_drag;
pub(crate) mod selection_ui;
pub(crate) mod subscription_ui;
pub(crate) mod tie_ui;
pub(crate) mod wire_ui;
