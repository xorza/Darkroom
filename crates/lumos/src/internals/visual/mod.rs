//! Debug image output for visual tests: PNG writers, tone mapping, and annotated overlays.
//!
//! These write to `test_output/` for a human to look at, only when `DARKROOM_TEST_OUTPUT` is set;
//! nothing here is asserted on. What a test asserts lives in [`report`] and
//! [`metrics`](crate::internals::synthetic::metrics).

pub(crate) mod comparison;
pub(crate) mod drawing;
pub(crate) mod report;

use common::Libm;
use std::path::{Path, PathBuf};

use common::{Buffer2, internals};
use imaginarium::{ColorFormat, InterleavedDesc, InterleavedImage};

#[cfg(feature = "real-data")]
use crate::bit_buffer2::BitBuffer2;
#[cfg(feature = "real-data")]
use crate::image::linear_image::LinearImage;
use crate::io::raster;

const TEST_OUTPUT_IMAGE_EXT: &str = "png";

/// How an f32 plane is mapped into `[0, 1]` before being written as 8-bit.
/// Named `ToneMap`, not `Stretch`, as [`crate::Stretch`] is a published pipeline type.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ToneMap {
    /// Clamp `[0,1]`; shows true pixel levels.
    Clamp,
    /// Rescale min..max onto `[0,1]`; reveals structure inside a narrow range.
    AutoRange,
    /// asinh over min..max; reveals faint structure without flattening the highlights.
    Asinh,
}

/// The minimum and a non-zero span.
#[derive(Debug)]
struct Range {
    lo: f32,
    span: f32,
}

impl ToneMap {
    fn apply(self, pixels: &[f32]) -> Vec<f32> {
        match self {
            Self::Clamp => pixels.iter().map(|&p| p.clamp(0.0, 1.0)).collect(),
            Self::AutoRange => {
                let Range { lo, span } = Self::range(pixels);
                pixels.iter().map(|&p| (p - lo) / span).collect()
            }
            Self::Asinh => {
                let Range { lo, span } = Self::range(pixels);
                // astropy-style AsinhStretch: y = asinh(x/a) / asinh(1/a), a = soft knee.
                let a = 0.1f32;
                let denom = (1.0 / a).libm_asinh();
                pixels
                    .iter()
                    .map(|&p| {
                        let x = ((p - lo) / span).clamp(0.0, 1.0);
                        ((x / a).libm_asinh() / denom).clamp(0.0, 1.0)
                    })
                    .collect()
            }
        }
    }

    /// Minimum and a non-zero span, for the two mappings that normalise against the data.
    fn range(pixels: &[f32]) -> Range {
        let lo = pixels.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = pixels.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        Range {
            lo,
            span: (hi - lo).max(1e-10),
        }
    }
}

/// Where the debug image `name` goes, with the configured extension, or `None` when debug output
/// is off ([`common::internals::debug_output_path`]).
///
/// # Panics
/// When `name` carries an extension of its own, which the configured format would replace.
pub(crate) fn debug_file(name: &str) -> Option<PathBuf> {
    assert!(
        Path::new(name).extension().is_none(),
        "debug image {name:?} names an extension; the output format ({TEST_OUTPUT_IMAGE_EXT}) sets it"
    );
    internals::debug_output_path(name).map(|path| path.with_extension(TEST_OUTPUT_IMAGE_EXT))
}

/// An f32 mono plane as an `RGB_F32` image under `tone`.
pub(crate) fn mono_to_rgb(pixels: &Buffer2<f32>, tone: ToneMap) -> InterleavedImage {
    let desc = InterleavedDesc::new(pixels.size(), ColorFormat::RGB_F32);
    let rgb: Vec<f32> = tone
        .apply(pixels)
        .into_iter()
        .flat_map(|v| [v, v, v])
        .collect();
    InterleavedImage::new_with_data(desc, bytemuck::cast_slice(&rgb).to_vec()).unwrap()
}

/// Save `image` as 8-bit RGB: the output formats do not take float samples.
pub(crate) fn save_image(image: InterleavedImage, name: &str) {
    let Some(out) = debug_file(name) else {
        return;
    };
    let image_u8 = if image.desc().color_format().sample_type.is_float() {
        image.convert(ColorFormat::RGB_U8)
    } else {
        image
    };
    raster::write_image(&out, &image_u8).expect("Failed to save image");
}

/// Each label in its own color, label 0 black, as an `RGB_U8` image.
#[cfg(feature = "real-data")]
pub(crate) fn labels_to_rgb(labels: &Buffer2<u32>) -> InterleavedImage {
    // Hues a golden-ratio step apart keep consecutive labels distinct.
    let label_to_color = |label: u32| {
        if label == 0 {
            return [0; 3];
        }
        let hue = ((label as f32) * 0.618_034) % 1.0;
        hsv_to_rgb(hue, 0.8, 0.9)
    };
    let pixels: Vec<u8> = labels.iter().flat_map(|&l| label_to_color(l)).collect();
    let desc = InterleavedDesc::new(labels.size(), ColorFormat::RGB_U8);
    InterleavedImage::new_with_data(desc, pixels).unwrap()
}

#[cfg(feature = "real-data")]
#[expect(
    clippy::cast_sign_loss,
    reason = "hue, saturation and value lie in [0, 1]"
)]
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
    let m = v - c;

    let (r, g, b) = match (h * 6.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    [r, g, b].map(|channel| ((channel + m) * 255.0) as u8)
}

/// Writes a whole `LinearImage` under `test_output/<name>`, letting imaginarium convert the
/// channels; the multi-channel counterpart to [`save`].
#[cfg(feature = "real-data")]
pub(crate) fn save_linear(image: &LinearImage, name: &str) {
    let Some(path) = debug_file(name) else {
        return;
    };
    raster::write_image(
        &path,
        &image.to_interleaved_samples().convert(ColorFormat::RGB_U8),
    )
    .expect("save png");
    eprintln!("wrote {}", path.display());
}

/// Save a plane as 8-bit RGB under `tone`, mapped only when debug output is on.
pub(crate) fn save(pixels: &Buffer2<f32>, name: &str, tone: ToneMap) {
    if debug_file(name).is_some() {
        save_image(mono_to_rgb(pixels, tone), name);
    }
}

/// Save `mask` as 8-bit mono, its set bits white.
#[cfg(feature = "real-data")]
pub(crate) fn save_mask(mask: &BitBuffer2, name: &str) {
    if debug_file(name).is_some() {
        let desc = InterleavedDesc::new(mask.size(), ColorFormat::MONO_U8);
        let pixels = mask.iter().map(|b| if b { 255 } else { 0 }).collect();
        save_image(InterleavedImage::new_with_data(desc, pixels).unwrap(), name);
    }
}

mod tests {
    use crate::internals::assertions::assert_close;
    use crate::internals::visual::*;

    /// Each mapping over the same plane, so the three rules are pinned against one another. The
    /// values 0.2 to 0.8 sit at 0, 1/3, 2/3 and 1 of their range, and the asinh knee of 0.1 lifts
    /// the two inside it to asinh(10/3)/asinh(10) = 1.918896/2.998223 and
    /// asinh(20/3)/asinh(10) = 2.595845/2.998223.
    #[test]
    fn tone_maps_differ_on_the_same_plane() {
        let plane = [0.2, 0.4, 0.6, 0.8];
        for (tone, expected) in [
            (ToneMap::Clamp, plane),
            (ToneMap::AutoRange, [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0]),
            (ToneMap::Asinh, [0.0, 0.640_011, 0.865_795, 1.0]),
        ] {
            let mapped = tone.apply(&plane);
            assert_eq!(mapped.len(), expected.len());
            for (mapped, expected) in mapped.into_iter().zip(expected) {
                assert_close!(mapped, expected, 1e-5, "{tone:?}");
            }
        }
        assert_eq!(ToneMap::Clamp.apply(&[-0.5, 1.5]), [0.0, 1.0]);
    }

    /// A flat plane has no range to stretch; the guarded span must not divide by zero.
    #[test]
    fn auto_range_survives_a_flat_plane() {
        assert_eq!(ToneMap::AutoRange.apply(&[0.5; 4]), [0.0; 4]);
    }
}
