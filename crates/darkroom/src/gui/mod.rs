pub(crate) mod app;
pub(crate) mod command;
pub(crate) mod command_menu;
pub(crate) mod dialogs;
pub(crate) mod format;
pub(crate) mod frame;
pub(crate) mod graph_ctx;
pub(crate) mod main_window;
pub(crate) mod node_key;
pub(crate) mod pane;
pub(crate) mod path_type;
pub(crate) mod port_ref;
pub(crate) mod stage;
pub(crate) mod state;
pub(crate) mod theme;
pub(crate) mod ui_action;
pub(crate) mod widgets;

use palantir::WindowToken;

/// The token of darkroom's one OS window, which `WinitHost::builder` opens and a quit closes.
pub(crate) const MAIN_WINDOW: WindowToken = WindowToken(0);
