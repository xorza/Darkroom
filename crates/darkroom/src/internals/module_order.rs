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
            &["preview_func", "worker_bridge"],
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
