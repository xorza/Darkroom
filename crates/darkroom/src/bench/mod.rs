//! The criterion benches, which `benches/darkroom.rs` runs: `cargo bench-all`.
//!
//! The kinds, the id shape and the sampling are palantir's (`palantir::internals::bench::kind` and
//! `palantir::internals::bench::backends`), as darkroom's frame is palantir's through the editor's
//! widgets: an `integration` case times a whole editor frame, or one edit of the document, with id
//! `<kind>/<group>/<backend>/<scenario>`.

use criterion::Criterion;
use palantir::internals::bench::backends::Backends;

use crate::gui::app::session;

/// Every case. The host's adapters are listed once; no device opens.
pub fn run(c: &mut Criterion) {
    let backends = Backends::probe();
    session::bench::integration(c, &backends);
}
