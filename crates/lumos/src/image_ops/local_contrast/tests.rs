use common::Buffer2;
use common::Libm;

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::intensity::Intensity;
use crate::image_ops::error::OpError;
use crate::image_ops::local_contrast::{
    BIN_COUNT, LocalContrast, TileAxis, TileGrid, clip_histogram,
};
use crate::internals::assertions::bits;
use crate::internals::images::{mono_image, rgb_image};
use crate::internals::synthetic::metrics::pixel_stats;
use crate::internals::synthetic::patterns;
use common::USize2;

/// A low-contrast horizontal gradient, intensity 0.45 to 0.55.
fn low_contrast(size: USize2) -> Vec<f32> {
    patterns::horizontal_gradient(size, 0.45, 0.55).into_vec()
}

#[test]
fn clahe_strength_zero_is_identity() {
    let px = low_contrast(USize2::new(64, 64));
    let mut img = mono_image(USize2::new(64, 64), px.clone());
    LocalContrast {
        strength: 0.0,
        ..Default::default()
    }
    .apply(&mut img)
    .unwrap();
    assert_eq!(
        img.channel(0).to_vec(),
        px,
        "strength 0 leaves the image untouched"
    );
}

/// On color the enhancement stays in display range on its own (the remap divides by a channel past
/// white rather than clipping it), on a field whose red runs twice its intensity.
#[test]
fn clahe_keeps_color_in_range() {
    let size = USize2::new(96, 96);
    let i: Vec<f32> = (0..size.pixel_count())
        .map(|i| ((i as f32 * 0.013).libm_sin() * 0.5 + 0.5).clamp(0.0, 1.0))
        .collect();
    let r: Vec<f32> = i.iter().map(|&v| (2.0 * v).min(1.0)).collect();
    let mut img = rgb_image(size, [r, i.clone(), i]);
    LocalContrast::default().apply(&mut img).unwrap();
    for channel in 0..3 {
        for &v in img.channel(channel).pixels() {
            assert!((0.0..=1.0).contains(&v), "channel {channel}: {v}");
        }
    }
}

/// A flat field is held exactly. 64 × 64 caps the grid at 2 × 2 tiles of 1024 pixels, all in bin
/// 128: clipped at 2 · 1024/256 = 8, the 1016 freed give every bin 3 and bins 0..248 one more, so
/// 128 bins below put the bin's lower edge at 128 · 4 / 1024 = 0.5, where 0.5 maps, exactly.
#[test]
fn clahe_flat_region_not_blown_up() {
    let mut img = mono_image(USize2::new(64, 64), vec![0.5; 64 * 64]);
    LocalContrast::default().apply(&mut img).unwrap();
    assert!(img.channel(0).pixels().iter().all(|&v| v == 0.5));
}

/// A low-contrast gradient comes out with a wider spread, and both knobs reach the result. 128 ×
/// 128 holds `√(16384 / (4 · 256))` = 4 tiles a side before the cap, so 4 and 2 both stand.
#[test]
fn clahe_increases_low_contrast_and_every_knob_matters() {
    let size = USize2::new(128, 128);
    let px = low_contrast(size);
    let in_std = pixel_stats(&px).std;
    let run = |tiles, clip_limit| {
        let mut img = mono_image(size, px.clone());
        LocalContrast {
            tiles,
            clip_limit,
            strength: 1.0,
        }
        .apply(&mut img)
        .unwrap();
        img.channel(0).to_vec()
    };
    let base = run(4, 4.0);
    let clip = run(4, 2.0);
    let tiles = run(2, 4.0);
    for (name, out) in [("base", &base), ("clip", &clip), ("tiles", &tiles)] {
        let out_std = pixel_stats(out).std;
        assert!(out_std > in_std, "{name}: {out_std} > {in_std}");
    }
    assert_ne!(base, clip, "clip_limit matters");
    assert_ne!(base, tiles, "tiles matters");
}

#[test]
fn clahe_tile_mappings_are_monotonic() {
    let intensity = Buffer2::from_fn((80, 80), |at| {
        f32::midpoint(at.x as f32 / 79.0, at.y as f32 / 79.0)
    });
    let grid = TileGrid {
        cols: TileAxis::new(80, 4),
        rows: TileAxis::new(80, 4),
    };
    let luts = grid
        .luts(Intensity::mono(intensity.size(), intensity.pixels()), 2.0)
        .unwrap();
    for lut in &luts {
        for w in lut.windows(2) {
            assert!(
                w[1] >= w[0],
                "LUT must be non-decreasing: {} -> {}",
                w[0],
                w[1]
            );
        }
    }
}

/// A tile's mapping is that of its data: half of a 4×4 tile at 0.25 beside fills flagged `NO_DATA`
/// maps alike whether the fills hold 0.9 or 0.1, and unflagged the 0.9 moves it. With under half of
/// the only tile left, or fills alone, there is nothing to measure.
#[test]
fn clahe_tiles_map_their_data_alone() {
    let size = USize2::new(4, 4);
    let grid = TileGrid {
        cols: TileAxis::new(4, 1),
        rows: TileAxis::new(4, 1),
    };
    let halves = |fill: f32| -> Vec<f32> {
        (0..16)
            .map(|idx| if idx < 8 { 0.25 } else { fill })
            .collect()
    };
    let fills = PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &(8..16).collect::<Vec<_>>());
    let luts = |values: &[f32], flags: Option<&PixelFlags>| {
        grid.luts(Intensity::mono(size, values).with_flags(flags), 2.0)
    };
    let data = luts(&halves(0.9), fills.as_ref()).unwrap();
    assert_eq!(luts(&halves(0.1), fills.as_ref()).unwrap(), data);
    assert_ne!(luts(&halves(0.9), None).unwrap(), data);

    for first in [7, 0] {
        let fills: Vec<usize> = (first..16).collect();
        let flags = PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &fills);
        let refused = luts(&halves(0.9), flags.as_ref());
        assert!(matches!(refused, Err(OpError::NoData)), "from {first}");
    }
}

/// A tile with too little data takes its neighbour's mapping. Of two tiles of 64 × 64 the right one
/// holds fills alone, or 20 pixels of data, and each pixel of the left comes out as a grid of the
/// left alone gives it, bit for bit. Between two measured tiles, the mapping is their mean.
#[test]
fn a_tile_of_fills_takes_the_mapping_of_the_nearest_data() {
    let size = USize2::new(128, 64);
    let ramp = |idx: usize| ((idx % 64) as f32 / 63.0).libm_powi(2);
    let values: Vec<f32> = (0..size.pixel_count())
        .map(|idx| if idx % 128 < 64 { ramp(idx) } else { 0.0 })
        .collect();
    let axis = |extent, tiles| TileAxis::new(extent, tiles);
    let pair = TileGrid {
        cols: axis(128, 2),
        rows: axis(64, 1),
    };
    let left = USize2::new(64, 64);
    let alone = TileGrid {
        cols: axis(64, 1),
        rows: axis(64, 1),
    };
    let left_values: Vec<f32> = (0..left.pixel_count()).map(ramp).collect();
    let left_plane = Intensity::mono(left, &left_values);
    let left_luts = alone.luts(left_plane, 2.0).unwrap();
    let expected = alone.apply(left_plane, &left_luts, 0.8);
    for data in [0, 20] {
        let fills: Vec<usize> = (0..size.pixel_count())
            .filter(|idx| idx % 128 >= 64)
            .skip(data)
            .collect();
        let flags = PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &fills);
        let intensity = Intensity::mono(size, &values).with_flags(flags.as_ref());
        let luts = pair.luts(intensity, 2.0).unwrap();
        assert_eq!(luts[1], left_luts[0], "{data} pixels of data");
        let out = pair.apply(intensity, &luts, 0.8);
        for y in 0..64 {
            assert_eq!(bits(&out.row(y)[..64]), bits(expected.row(y)), "row {y}");
        }
    }

    let size = USize2::new(192, 64);
    let values: Vec<f32> = (0..size.pixel_count())
        .map(|idx| match idx % 192 / 64 {
            0 => ramp(idx),
            _ => 1.0 - ramp(idx),
        })
        .collect();
    let middle: Vec<usize> = (0..size.pixel_count())
        .filter(|idx| idx % 192 / 64 == 1)
        .collect();
    let flags = PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &middle);
    let three = TileGrid {
        cols: axis(192, 3),
        rows: axis(64, 1),
    };
    let luts = three
        .luts(
            Intensity::mono(size, &values).with_flags(flags.as_ref()),
            2.0,
        )
        .unwrap();
    assert_ne!(luts[0], luts[2]);
    for node in 0..=BIN_COUNT {
        let mean = f32::midpoint(luts[0][node], luts[2][node]);
        assert_eq!(luts[1][node], mean, "node {node}");
    }
}

/// A 2:1:1 field keeps its hue exactly: every channel of a pixel is scaled by one factor, and
/// doubling commutes with rounding.
#[test]
fn clahe_is_color_preserving() {
    let size = USize2::new(64, 64);
    let i = low_contrast(size);
    let r: Vec<f32> = i.iter().map(|&v| (2.0 * v).min(1.0)).collect();
    let mut img = rgb_image(size, [r.clone(), i.clone(), i]);
    LocalContrast::default().apply(&mut img).unwrap();
    let (ro, go, bo) = (img.channel(0), img.channel(1), img.channel(2));
    assert_eq!(go.pixels(), bo.pixels(), "G and B stay equal");
    let mut checked = 0;
    for k in 0..ro.len() {
        if r[k] < 1.0 {
            assert_eq!(ro[k], 2.0 * go[k], "R:G at {k}");
            checked += 1;
        }
    }
    assert!(checked > 0);
}

/// Clipping hands the excess back evenly. 1000 in bin 0 clipped at 10 frees 990: 3 to every bin
/// (768), and the remaining 222 one apiece at a stride of ⌊256/222⌋ = 1, so bin 0 ends at
/// 10 + 3 + 1. A remainder of 100 strides by 2: bins 0, 2, …, 198. The count is kept.
#[test]
fn clipping_spreads_the_excess_across_the_range() {
    let mut hist = [0u32; BIN_COUNT];
    hist[0] = 1000;
    clip_histogram(&mut hist, 10);
    let mut expected = [3u32; BIN_COUNT];
    for bin in &mut expected[..222] {
        *bin += 1;
    }
    expected[0] += 10;
    assert_eq!(hist, expected);
    assert_eq!(hist.iter().sum::<u32>(), 1000);

    let mut hist = [0u32; BIN_COUNT];
    hist[100] = 10 + 100;
    clip_histogram(&mut hist, 10);
    let mut expected = [0u32; BIN_COUNT];
    expected[100] = 10;
    for bin in (0..200).step_by(2) {
        expected[bin] += 1;
    }
    assert_eq!(hist, expected);
}

/// A tile whose histogram is already flat maps every value to itself: 4096 values `(i + ½)/4096`
/// put 16 in each bin, under the clip of 2 · 16, so the mapping is the identity to the rounding of
/// the interpolation (4ε).
#[test]
fn a_flat_histogram_maps_to_the_identity() {
    let size = USize2::new(64, 64);
    let px: Vec<f32> = (0..4096).map(|i| (i as f32 + 0.5) / 4096.0).collect();
    let mut img = mono_image(size, px.clone());
    LocalContrast {
        tiles: 1,
        clip_limit: 2.0,
        strength: 1.0,
    }
    .apply(&mut img)
    .unwrap();
    for (&out, &v) in img.channel(0).pixels().iter().zip(&px) {
        assert!((out - v).abs() <= 4.0 * f32::EPSILON, "{v} → {out}");
    }
}

/// The mapping is continuous, not one level per bin: 4096 distinct values of a skewed ramp come
/// out strictly increasing.
#[test]
fn distinct_values_stay_distinct() {
    let size = USize2::new(64, 64);
    let px: Vec<f32> = (0..4096)
        .map(|i| (i as f32 / 4095.0).libm_powi(2))
        .collect();
    let mut img = mono_image(size, px);
    LocalContrast {
        tiles: 1,
        clip_limit: 3.0,
        strength: 1.0,
    }
    .apply(&mut img)
    .unwrap();
    for pair in img.channel(0).pixels().windows(2) {
        assert!(pair[1] > pair[0], "{} then {}", pair[0], pair[1]);
    }
}

/// Tiles split an axis evenly and are never empty: 9 px in 4 tiles have edges 0, 2, 4, 6, 9 and
/// centres 0.5, 2.5, 4.5, 7. A pixel blends the two tiles whose centres bracket it (x = 1 lies a
/// quarter of the way from 0.5 to 2.5) and past the outer centres takes the edge tile alone.
#[test]
fn tiles_split_evenly_and_blend_between_centres() {
    let axis = TileAxis::new(9, 4);
    assert_eq!(axis.bounds, [0, 2, 4, 6, 9]);
    assert_eq!(axis.centres, [0.5, 2.5, 4.5, 7.0]);
    for (x, lower, upper, weight) in [
        (0, 0, 0, 0.0),
        (1, 0, 1, 0.25),
        (5, 2, 3, 0.2),
        (7, 3, 3, 0.0),
        (8, 3, 3, 0.0),
    ] {
        let blend = axis.blend(x);
        assert_eq!(
            (blend.lower, blend.upper, blend.weight),
            (lower, upper, weight),
            "x = {x}"
        );
    }
    assert_eq!(
        TileAxis::new(3, 8).bounds,
        [0, 1, 2, 3],
        "at most one tile per pixel"
    );
}
