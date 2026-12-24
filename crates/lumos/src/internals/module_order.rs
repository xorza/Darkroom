//! The order `AGENTS.md` draws lumos's modules in, held.

use std::path::Path;

use common::internals::module_order::ModuleOrder;

#[test]
fn no_module_imports_against_the_order() {
    ModuleOrder {
        within: "",
        tiers: &[
            &[
                "error",
                "fnv1a",
                "math",
                "memory",
                "progress",
                "recycled",
                "scratch_pool",
                "unsafe_send_ptr",
            ],
            &["bit_buffer2", "config_field"],
            &["image"],
            &["noise"],
            &["frame"],
            &["io"],
            &["bg_mesh", "frame_store", "stack_product"],
            &["image_ops", "ingest", "star_detection"],
            &["registration"],
            &["combine"],
            &["calibration", "drizzle"],
            &["pipeline"],
        ],
        outside: &["bench", "internals"],
        kept: &[("image", "io")],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
