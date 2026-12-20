//! Cosmic-ray rejection on a Bayer mosaic, by way of the mono detector.
//!
//! A Bayer mosaic is 2×2-periodic, so the pixels sharing a `(x % 2, y % 2)` phase form a dense
//! same-color plane, and deinterleaving turns the problem into four mono detections. Phase alone
//! fixes the color, so no `BayerPattern` is needed.

use common::Buffer2;

use crate::bit_buffer2::BitBuffer2;
use crate::calibration::cosmic_ray::cosmic_ray_config::CosmicRayConfig;
use crate::calibration::cosmic_ray::kept_out::KeptOut;
use crate::calibration::cosmic_ray::mono::{Detection, MonoDetector};
use crate::calibration::cosmic_ray::noise_model::{NoiseModel, PixelBgSource, PixelBgs};
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::bayer_phase::BayerPhase;
use common::USize2;

/// Phase-sized masks a phase's detection holds beside the mono detector's: the frame's [`KeptOut`]
/// sampled to the phase, two.
const PHASE_MASKS: usize = 2;

/// What a detection reads beside the mosaic: its configuration, the frame's noise model, each
/// photosite's background and the photosites kept out.
#[derive(Debug, Clone, Copy)]
pub(super) struct BayerDetection<'a> {
    pub(super) config: &'a CosmicRayConfig,
    pub(super) noise: NoiseModel,
    pub(super) bgs: PixelBgs<'a>,
    pub(super) kept_out: Option<&'a KeptOut>,
}

/// The Bayer detector: a mono detector, the buffers each phase is deinterleaved and kept out in,
/// and the mask of the photosites the four repaired. All are reused across the four phases;
/// `(0, 0)` is the largest and runs first, so no later one grows an allocation.
#[derive(Debug)]
pub(super) struct BayerDetector {
    mono: MonoDetector,
    plane: Buffer2<f32>,
    plane_kept_out: KeptOut,
    found: BitBuffer2,
}

impl BayerDetector {
    pub(super) fn new() -> Self {
        Self {
            mono: MonoDetector::new(),
            plane: Buffer2::default(),
            plane_kept_out: KeptOut::empty(),
            found: BitBuffer2::empty(),
        }
    }

    /// The bytes a detection on a `size` mosaic allocates beside it: the mask of what it repaired,
    /// and the largest phase plane, the mono detector's scratch over it and the phase's
    /// [`PHASE_MASKS`]; nothing of the latter when even that phase is too small to scan.
    pub(super) const fn heap_bytes(size: USize2) -> usize {
        let [first, ..] = BayerPhase::ALL;
        let phase = first.size(size);
        let scanned = if MonoDetector::scans(phase) {
            phase.pixel_count() * size_of::<f32>()
                + MonoDetector::heap_bytes(phase)
                + PHASE_MASKS * BitBuffer2::heap_bytes(phase)
        } else {
            0
        };
        BitBuffer2::heap_bytes(size) + scanned
    }

    pub(super) const fn mono(&mut self) -> &mut MonoDetector {
        &mut self.mono
    }

    /// Clean every phase of `data` in place; returns the mask of every photosite in-painted,
    /// which the detector holds until its next detection.
    pub(super) fn reject(
        &mut self,
        data: &mut Buffer2<f32>,
        pattern: BayerPattern,
        detection: BayerDetection<'_>,
    ) -> &BitBuffer2 {
        let size = data.size();
        let BayerDetection {
            config,
            noise,
            bgs,
            kept_out,
        } = detection;
        let Self {
            mono,
            plane,
            plane_kept_out,
            found,
        } = self;
        found.clear_to(size);
        for phase in BayerPhase::ALL {
            let plane_size = phase.size(size);
            if !MonoDetector::scans(plane_size) {
                continue;
            }
            phase.deinterleave(data, plane);
            let color = pattern.color_at(phase.origin()).idx();
            let phase_kept_out = kept_out.map(|kept_out| {
                kept_out.sample_into(plane_kept_out, phase);
                &*plane_kept_out
            });
            let detection = Detection {
                config,
                noise,
                local: PixelBgSource::Phase {
                    bgs,
                    color,
                    phase,
                    size: plane_size,
                },
                kept_out: phase_kept_out,
            };
            mono.reject(plane, detection)
                .for_each_set(|pos| found.set_at(phase.to_mosaic(pos), true));
            phase.interleave(plane, data);
        }
        found
    }
}
