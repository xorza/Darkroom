//! The order `AGENTS.md` draws scenarium's modules in, held.

use std::path::Path;

use common::internals::module_order::ModuleOrder;

#[test]
fn no_module_imports_against_the_order() {
    ModuleOrder {
        within: "",
        tiers: &[
            &["containers", "data"],
            &["identity"],
            &["runtime"],
            &["decl"],
            &["library"],
            &["builtin", "graph"],
            &["exec"],
            &["worker"],
        ],
        outside: &["internals"],
        // The id aliases.
        kept: &[("identity", "decl"), ("identity", "graph")],
    }
    .assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
