# Lumos: the module order

What is left of the lumos review: batches 1 to 6 are done and their lasting decisions are in
`lumos/AGENTS.md`. The import order below holds in the shipped code. When this lands, its decision
folds into `lumos/AGENTS.md` and `scenarium/AGENTS.md`, and this file goes.

## Plan

Files: `common/src/internals/{mod,module_order}.rs`,
`lumos/src/internals/{mod,module_order}.rs`, `scenarium/src/internals/{mod,module_order}.rs`, `AGENTS.md` of
lumos and scenarium.

- [ ] `common/src/internals/module_order.rs`: `ModuleOrder`, its scan taken from
      `palantir/src/internals/module_order.rs`. Tests: each fault `assert_held` names, on a source tree
      in a temporary folder; an edge to an earlier tier, a comment, a gated tail and a bench pass.
- [ ] `lumos/src/internals/module_order.rs`: the tiers below, `internals` and `bench`
      outside, `("image", "io")` kept. Draw the order in lumos's `AGENTS.md`, beside the kept cycle.
- [ ] `scenarium/src/internals/module_order.rs`: `{containers, data} → identity → runtime → decl → library →
      {graph, builtin} → exec → worker`, `internals` outside, `("identity", "decl")` and
      `("identity", "graph")` kept, the id aliases. Its `AGENTS.md` names the test.

## Target

```rust
// common/src/internals/module_order.rs
/// The order a crate's top-level modules keep, held against the shipped code's `crate::` paths.
#[derive(Debug, Clone, Copy)]
pub struct ModuleOrder {
    /// Each tier imports only the tiers before it, and no other module of its own.
    pub tiers: &'static [&'static [&'static str]],
    /// Modules that do not ship and may import any other.
    pub outside: &'static [&'static str],
    /// The edges kept against the order: importer, imported.
    pub kept: &'static [(&'static str, &'static str)],
}
impl ModuleOrder {
    /// # Panics
    /// Naming every fault at once: a file and the import it holds against the order, a grouped
    /// `crate::{…}` path, a module with no place, a listed module with no file, a kept edge no file holds.
    pub fn assert_held(&self, src: &Path);
}
// lumos/src/internals/module_order.rs, scenarium/src/internals/module_order.rs: `#[cfg(test)]`
#[test] fn no_module_imports_against_the_order();     // ModuleOrder { … }.assert_held(<manifest>/src)
```

The scan is palantir's: files by `common::fs::read_dir`, the gated tails, tests and benches left out,
by lines so CRLF reads the same. A scan that reads nothing fails, as each listed module needs a file.

Top-level tiers, each importing only the ones before it:

```
error, math, scratch_pool, recycled, unsafe_send_ptr, fnv1a, memory, progress
→ config_field, bit_buffer2
→ image → noise → frame → io        `image` → `io` alone returns, the kept codec cycle
→ frame_store, stack_product, bg_mesh
→ ingest, star_detection, image_ops
→ registration
→ combine
→ calibration, drizzle
→ pipeline
```

Cycles left inside a module, each one concept in two files: a config and its run (`StackConfig` and
`Combiner`, `DrizzleConfig` and `DrizzleRun`, `AlignStackConfig` and `AlignStackRun`),
`CalibrationMasters` with its bundle and its build, `Registrar` with `ReferenceCatalog` and
`PreparedPair`, `CfaType` with `ColorRaster`, `TriangleConfig` with `ReferenceTriangles`, the
normalization fit with its estimates, and the FITS codec.

## Decision

- **A test holds the module order, for lumos and scenarium alike.** Both state one, as matklad asks
  for the absence of a dependency to be called out
  ([ARCHITECTURE.md](https://matklad.github.io/2021/02/06/ARCHITECTURE.md.html)), and nothing checks
  either. One scanner in `common`'s `internals` serves both; `palantir` keeps its own, as a submodule
  stays standalone. Refused: a scanner in lumos alone, which leaves scenarium's order untested; the
  order in prose only, which let the `ingest` edge in; `cargo modules --acyclic`
  ([cargo-modules](https://github.com/regexident/cargo-modules)), which takes no list of layers and
  refuses the kept cycles too.
