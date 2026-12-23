//! The cosmic-ray scratch the pipeline's decode budget charges, against what the detector
//! allocates; that a run holds no more than its budget is the `memory_budget` integration test's.

use common::USize2;

use crate::calibration::cosmic_ray;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;

/// What the decode budget charges for a cosmic-ray pass: masks of the frame, one bit a pixel, and
/// each worker's figures over a band of 32 rows and the rows its hits reach. A mask row pads to 128
/// bits, two words, so a 64 × 64 mask is 1024 B; the detector holds two, and two say what is kept
/// out: 4096 B. A mono band reaches 4 rows either way, 40 in all: three planes of 40 × 64 `f32`,
/// 30 720 B, two `bool`s for each of its 8 blocks a row, 640 B, and a row of 256 B: 31 616 B. A
/// mosaic's reaches 8, 48 rows: 36 864 + 768 + 256 = 37 888 B. Two workers and the thread outside the
/// pool hold three. A frame shorter than a band holds its own rows: 8 of 8 pixels are 768 + 16 + 32 =
/// 816 B, over masks of 8 rows of 16 B. No plane is of the frame's size: a 6144² frame's masks and
/// eleven bands are 56 MiB, where one `f32` plane is 144.
#[test]
fn cosmic_ray_heap_bytes_count_masks_and_bands() {
    let bayer = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    for (cfa, side, workers, expected) in [
        (CfaType::Mono, 64, 2, 4_096 + 3 * 31_616),
        (bayer, 64, 2, 4_096 + 3 * 37_888),
        (CfaType::Mono, 8, 1, 4 * 8 * 16 + 2 * 816),
    ] {
        assert_eq!(
            cosmic_ray::heap_bytes(&cfa, USize2::new(side, side), workers),
            Ok(expected),
            "{cfa:?} {side}²"
        );
    }
    let frame = cosmic_ray::heap_bytes(&bayer, USize2::new(6144, 6144), 10).unwrap();
    assert_eq!(frame >> 20, 56);
}
