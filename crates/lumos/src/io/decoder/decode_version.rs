//! [`DECODE_VERSION`]: the version of every decode a frame cache can hold.

use crate::fnv1a;

/// Raised with each change of what a decode accepts, or of the samples, flags or facts it states, in
/// lumos, libraw, imaginarium or fits-well.
const DECODE_REVISION: &str = "6";

/// The decode version every cache key carries, so a cache written by an older decoder is never
/// reused: [`DECODE_REVISION`], raised by hand, and the reference of each decode a frame cache can
/// hold and of its kept statistics (see `internals::characterization`). A decode that moves fails
/// its test until its reference is rewritten, which moves this version too: the references catch
/// who forgot, but hold no refused file, and RAW only under `cargo real-data`.
pub(crate) const DECODE_VERSION: u64 = fnv1a::fingerprint(&[
    DECODE_REVISION.as_bytes(),
    include_bytes!("../../../snapshots/fits_linear.ron"),
    include_bytes!("../../../snapshots/float_tiff.ron"),
    include_bytes!("../../../snapshots/fits_cfa.ron"),
    include_bytes!("../../../snapshots/raw_cfa.ron"),
    include_bytes!("../../../snapshots/demosaic.ron"),
    include_bytes!("../../../snapshots/frame_stats.ron"),
]);
