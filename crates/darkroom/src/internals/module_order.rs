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
            &["document"],
            &["view_tap"],
            &["runtime_library", "worker_record"],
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
            &["dialogs", "path_type", "state"],
            &["format", "port_ref"],
            &["theme"],
            &["frame"],
            &["graph_ctx"],
            &["command"],
            &["ui_action"],
            &["command_menu", "stage"],
            &["widgets"],
            &["pane"],
            &["main_window"],
            &["app"],
        ],
        outside: &[],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}

#[test]
fn no_module_of_the_graph_pane_imports_against_the_order() {
    ModuleOrder {
        within: "gui::pane::graph_ui",
        tiers: &[
            &["canvas", "canvas_input", "handle", "selection", "wid"],
            &["canvas_bg", "scene"],
            &["draw_ctx", "probe"],
            &["draw", "node_ui"],
            &["canvas_scene"],
            &["canvas_ctx"],
            &["aim"],
            &["palette"],
            &["gesture"],
            &["pane_header", "zoom_bar"],
        ],
        outside: &["test_internals"],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}

/// The parts panes share stand below them, so no pane reaches into another.
#[test]
fn no_module_of_the_panes_imports_against_the_order() {
    ModuleOrder {
        within: "gui::pane",
        tiers: &[
            &["fill_chip", "node_parts", "port_dot"],
            &["interface_table"],
            &["graph_ui", "image_viewer", "inspector"],
        ],
        outside: &[],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
