//! Matched-filter stage tests: the production filter on the residual of a rendered star field.
//! The output is in units of the input noise, so a response over the robust floor is its SNR.

#![expect(
    clippy::cast_sign_loss,
    reason = "test fixtures are small images, with non-negative coordinates and offsets of a few dozen pixels"
)]

use common::Buffer2;

use crate::internals::synthetic::bg_map;
use crate::internals::visual::{ToneMap, save};
use crate::math::statistics::median_mad::MedianMad;
use crate::star_detection::convolution::filter_kernels::MatchedFilter;
use crate::star_detection::convolution::test_internals::matched_filter_fresh;
use crate::star_detection::star_detection_config::bg_config::BgConfig;
use crate::star_detection::tests::Scenario;

/// One rendered field, matched-filtered at `kernel_fwhm`: each true star's response inside a 10 px
/// border, and the robust floor (median and MAD) of the filtered image, which stars barely touch.
#[derive(Debug)]
struct Filtered {
    responses: Vec<f32>,
    floor: MedianMad,
}

impl Filtered {
    fn of(frame: &Scenario, kernel_fwhm: f32, name: Option<&str>) -> Self {
        let frame = frame.frame();
        let pixels = frame.image.channel(0).clone();
        let (width, height) = (pixels.width(), pixels.height());
        let residual = bg_map::estimate(&pixels, &BgConfig::default()).residual_of(&pixels);

        let mut output = Buffer2::new_default((width, height));
        let mut temp = Buffer2::new_default((width, height));
        output.pixels_mut().copy_from_slice(residual.pixels());
        matched_filter_fresh(
            &mut output,
            MatchedFilter {
                fwhm: kernel_fwhm,
                axis_ratio: 1.0,
                angle: 0.0,
            },
            &mut temp,
        );
        if let Some(name) = name {
            save(
                &output,
                &format!("synthetic_starfield/stage_conv_{name}_filtered"),
                ToneMap::AutoRange,
            );
        }

        let responses = frame
            .truth
            .sources
            .iter()
            .filter_map(|s| {
                let (x, y) = (s.pos.x.round() as usize, s.pos.y.round() as usize);
                (x > 10 && x < width - 10 && y > 10 && y < height - 10).then(|| output[(x, y)])
            })
            .collect();
        let floor = MedianMad::of_mut(&mut output.pixels().to_vec());
        Self { responses, floor }
    }

    fn snr(&self, response: f32) -> f32 {
        (response - self.floor.median) / self.floor.sigma()
    }

    fn mean_snr(&self) -> f32 {
        let mean = self.responses.iter().sum::<f32>() / self.responses.len() as f32;
        self.snr(mean)
    }
}

#[test]
fn matched_filter_lifts_every_star() {
    let filtered = Filtered::of(
        &Scenario {
            star_count: 25,
            fwhm: 3.5,
            ..Default::default()
        },
        3.5,
        Some("sparse"),
    );
    assert!(!filtered.responses.is_empty());
    let faintest = filtered
        .responses
        .iter()
        .copied()
        .fold(f32::INFINITY, f32::min);
    assert!(
        filtered.snr(faintest) > 5.0,
        "faintest star at {:.1}σ over the floor",
        filtered.snr(faintest)
    );
}

/// The kernel matched to the stars' 4 px FWHM gives a higher SNR than a narrower or a wider one:
/// against white noise a Gaussian of σ `k` reads one of σ `s` at `2sk/(s² + k²)` of what the matched
/// one does, 0.90 at 2.5 px and 0.95 at 5.5. The noise is that of the same sky without its stars,
/// whose wings a robust floor takes for noise, the wider kernel's the most.
#[test]
fn matched_kernel_maximises_snr() {
    let frame = Scenario {
        star_count: 30,
        ..Default::default()
    };
    let sky = Scenario {
        star_count: 0,
        ..Default::default()
    };
    let snr = |kernel_fwhm: f32| {
        let floor = Filtered::of(&sky, kernel_fwhm, None).floor;
        let responses = Filtered::of(&frame, kernel_fwhm, None).responses;
        Filtered { responses, floor }.mean_snr()
    };
    let (narrow, matched, wide) = (snr(2.5), snr(4.0), snr(5.5));
    assert!(
        matched > narrow && matched > wide,
        "narrow {narrow:.2}, matched {matched:.2}, wide {wide:.2}"
    );
}

#[test]
fn matched_filter_keeps_noisy_stars_detectable() {
    let filtered = Filtered::of(
        &Scenario {
            star_count: 20,
            fwhm: 3.5,
            full_well_e: 4_000.0,
            read_noise_e: 150.0,
            ..Default::default()
        },
        3.5,
        Some("noise"),
    );
    assert!(
        filtered.mean_snr() > 3.0,
        "mean star SNR {:.1}",
        filtered.mean_snr()
    );
}
