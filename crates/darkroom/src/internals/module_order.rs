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
            &["document_file", "edit"],
            &["clip", "open_document", "runtime_host", "shared_library"],
            &["preferences", "recovery"],
        ],
        outside: &[],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}

/// The model itself, `Document`, stands over them all and is read by a few: the order holds the
/// parts.
#[test]
fn no_module_of_the_document_imports_against_the_order() {
    ModuleOrder {
        within: "core::document",
        tiers: &[
            &[
                "free_name",
                "inspect_target",
                "path_holder",
                "path_use",
                "port_ref",
                "reach",
                "sync_state",
                "tie",
                "touched",
                "view_target",
                "wire_key",
            ],
            &["item_id", "tab_ref", "viewport"],
            &["navigation", "reconciled"],
            &["error", "workspace"],
            &["route"],
            &["graph_view"],
            &["compound_side"],
            &["carried", "read_document"],
        ],
        outside: &["internals", "tests"],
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
            &["format"],
            &["theme"],
            &["widgets"],
            &["frame"],
            &["graph_ctx"],
            &["command"],
            &["ui_action"],
            &["command_menu", "stage"],
            &["pane"],
            &["main_window", "sheet"],
            &["app"],
        ],
        outside: &[],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}

#[test]
fn no_module_of_the_window_imports_against_the_order() {
    ModuleOrder {
        within: "gui::main_window",
        tiers: &[
            &["menu_bar", "notes", "run_controls", "start"],
            &["dock_panes", "top_bar"],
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
            &["canvas_input", "canvas_place", "handle", "selection", "wid"],
            &["canvas_bg", "scene"],
            &["draw_ctx", "probe"],
            &["draw", "node_ui"],
            &["canvas_scene"],
            &["canvas_ctx"],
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
            &["fill_chip", "node_parts", "port_dot", "zoom_range"],
            &["interface_table"],
            &["graph_ui", "image_viewer", "inspector"],
        ],
        outside: &[],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
