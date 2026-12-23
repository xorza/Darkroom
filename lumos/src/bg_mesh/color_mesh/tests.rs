use super::*;
use crate::bit_buffer2::BitBuffer2;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::mosaic::Mosaic;
use crate::internals::test_rng::TestRng;
use crate::noise::QUANTIZATION_SIGMA_PER_STEP;
use common::USize2;

/// An RGGB mosaic of 128 × 128 with red at 1/8 + x/1024, green at 1/4 and blue at 3/8: each
/// color's mesh reads its own level, and red's gradient. Tiles of 64 are centred at 31.5 and
/// 95.5. A tile's sky is read about the plane fitted to its samples, so red's tiles read the
/// ramp at their centres, and the bilinear reading between and past the centres follows it to
/// any column: red(31) and red(63). Every value is dyadic.
#[test]
fn each_color_reads_its_own_level() {
    let size = 128;
    let cfa = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let red = |x: usize| 0.125 + x as f32 / 1024.0;
    let pixels = Buffer2::from_fn((size, size), |at| match cfa.slot_at(at) {
        0 => red(at.x),
        1 => 0.25,
        _ => 0.375,
    });
    let mesh = ColorMesh::measure(MaskedPlane::from(&pixels), &cfa, 64, 0.0);
    for pos in [
        USizeVec2::new(31, 31),
        USizeVec2::new(64, 10),
        USizeVec2::new(100, 90),
    ] {
        assert_eq!(mesh.at(1, pos).sky, 0.25, "{pos:?}");
        assert_eq!(mesh.at(2, pos).sky, 0.375, "{pos:?}");
        assert_eq!(mesh.at(1, pos).noise, 0.0, "{pos:?}");
    }
    assert_eq!(mesh.at(0, USizeVec2::new(31, 31)).sky, red(31));
    assert_eq!(mesh.at(0, USizeVec2::new(63, 31)).sky, red(63));
}

/// The mask counts against a color's half of a tile. An RGGB mosaic of 128 × 128 at 1/4, its
/// top-left 48 × 48 masked: the top-left 64-px tile keeps 1792 of its 4096 pixels, under half
/// for every color, and the halo of 1/2 its unmasked margin holds is not its sky — the good
/// tiles' 1/4 is, read at the tile's centre (31.5, 31.5) as it is everywhere. With the whole
/// frame masked no tile is good, and every tile is measured without the mask: 1/4 again.
#[test]
fn a_mostly_masked_tile_takes_its_neighbours_sky() {
    let size = USize2::new(128, 128);
    let cfa = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let pixels = Buffer2::from_fn(size, |at| match (at.x, at.y) {
        (0..48, 0..48) => 100.0,
        (0..64, 0..64) => 0.5,
        _ => 0.25,
    });
    let mut mask = BitBuffer2::new_default(size);
    for y in 0..48 {
        for x in 0..48 {
            mask.set_at(USizeVec2::new(x, y), true);
        }
    }
    let masked = MaskedPlane {
        pixels: &pixels,
        mask: Some(&mask),
    };
    let mesh = ColorMesh::measure(masked, &cfa, 64, 0.0);
    for color in 0..3 {
        assert_eq!(
            mesh.at(color, USizeVec2::new(31, 31)).sky,
            0.25,
            "color {color}"
        );
    }

    let flat = Buffer2::new_filled(size, 0.25);
    let everywhere = BitBuffer2::new_filled(size, true);
    let mesh = ColorMesh::measure(
        MaskedPlane {
            pixels: &flat,
            mask: Some(&everywhere),
        },
        &cfa,
        64,
        0.0,
    );
    for color in 0..3 {
        assert_eq!(
            mesh.at(color, USizeVec2::new(70, 20)).sky,
            0.25,
            "color {color}"
        );
    }
}

/// A frame of integers under a noise of half a step: most samples are the level, so the MAD and
/// with it every tile's noise is 0, and the floor stands in. A noise of 4 steps the floor leaves as
/// it is.
#[test]
fn a_noise_the_steps_hide_reads_the_floor() {
    let floor = QUANTIZATION_SIGMA_PER_STEP;
    let measured = |noise: f32, floor: f32| {
        let mut rng = TestRng::new(3);
        let pixels = Buffer2::from_fn((128, 128), |_| {
            (100.0 + noise * rng.next_gaussian_f32()).round()
        });
        ColorMesh::measure(MaskedPlane::from(&pixels), &CfaType::Mono, 64, floor)
            .at(0, USizeVec2::new(40, 70))
    };
    assert_eq!(measured(0.5, 0.0).noise, 0.0);
    assert_eq!(measured(0.5, floor).noise, floor);
    assert_eq!(measured(0.5, floor).sky, 100.0);
    assert_eq!(measured(4.0, floor), measured(4.0, 0.0));
}

/// The floor of a row is under every pixel's noise in it and, where the noise is least at a tile's
/// centre or at an end, within a rounding of it: noise that grows down and to the right of a frame
/// of 5 × 3 tiles, whose left end is read past the first centre, and the same mirrored.
#[test]
fn a_rows_noise_floor_is_its_least_noise() {
    for mirrored in [false, true] {
        let mut rng = TestRng::new(3);
        let pixels = Buffer2::from_fn((160, 96), |at| {
            let x = if mirrored { 159 - at.x } else { at.x };
            (1.0 + (x + at.y) as f32 / 32.0) * rng.next_gaussian_f32()
        });
        let mesh = ColorMesh::measure(MaskedPlane::from(&pixels), &CfaType::Mono, 32, 0.0);
        for y in 0..96 {
            let least = (0..160)
                .map(|x| mesh.at(0, USizeVec2::new(x, y)).noise)
                .fold(f32::INFINITY, f32::min);
            let floor = mesh.noise_floor(0, y);
            assert!(floor <= least, "row {y}: {floor} over {least}");
            assert!(least - floor <= 1e-4, "row {y}: {floor} under {least}");
        }
    }
}
