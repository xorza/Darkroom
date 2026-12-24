//! The order darkroom's layers import in, held.

use std::path::Path;

use common::internals::module_order::ModuleOrder;

#[test]
fn no_module_imports_against_the_order() {
    ModuleOrder {
        tiers: &[&["platform"], &["core"], &["gui"], &["driver"]],
        outside: &["bench", "internals"],
        kept: &[],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
