//! The tab kinds a dock pane can show: one module per
//! [`TabRef`](crate::core::document::tab_ref::TabRef) arm, and one arm of the match in the dock's
//! `DockPanes::content`. Adding a pane kind is a directory here and an arm there.

pub(crate) mod fill_chip;
pub(crate) mod graph_ui;
pub(crate) mod image_viewer;
pub(crate) mod inspector;
pub(crate) mod interface_table;
pub(crate) mod port_dot;
pub(crate) mod preferences;
pub(crate) mod reference;
