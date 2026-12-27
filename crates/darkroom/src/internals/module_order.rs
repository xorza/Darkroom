//! The order darkroom's layers import in, and the modules of its core, held.

use std::path::Path;

use common::internals::module_order::ModuleOrder;

#[test]
fn no_module_imports_against_the_order() {
    ModuleOrder {
        within: "",
        tiers: &[&["platform"], &["core"], &["gui"], &["driver"]],
        outside: &["bench", "internals"],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}

/// Refused: trust, under which four of the modules came to import each other in a ring.
#[test]
fn no_module_of_core_imports_against_the_order() {
    ModuleOrder {
        within: "core",
        tiers: &[
            &["status_log", "wake", "worker_outbox"],
            &["off_frame", "preview_func", "worker_bridge"],
            &["document", "runtime_library"],
            &["edit", "io"],
            &["clip", "open_document", "runtime_host", "shared_library"],
            &["recovery"],
        ],
        outside: &[],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}

#[test]
fn no_module_of_gui_imports_against_the_order() {
    ModuleOrder {
        within: "gui",
        tiers: &[
            &["dialogs", "node_key", "path_type", "state", "ui_action"],
            &["format", "port_ref"],
            &["theme"],
            &["frame"],
            &["graph_ctx"],
            &["command"],
            &["widgets"],
            &["pane"],
            &["main_window"],
            &["app"],
        ],
        outside: &[],
        // A chord held until the open field commits is a command, told apart from the other asks
        // held beside it. Refused: a queue of chords of its own, which loses their order among
        // those.
        kept: &[("frame", "command")],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}

#[test]
fn no_module_of_the_graph_pane_imports_against_the_order() {
    ModuleOrder {
        within: "gui::pane::graph_ui",
        tiers: &[
            &["canvas", "canvas_input", "selection", "wid"],
            &["canvas_bg", "empty_hint", "scene"],
            &["draw_ctx", "unsettled_ctx"],
            &["canvas_ctx"],
            &["probe"],
            &["draw"],
            &["gesture"],
            &["node_ui"],
            &["pane_header"],
        ],
        outside: &["test_internals"],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
