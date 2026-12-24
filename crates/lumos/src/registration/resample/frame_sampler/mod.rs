//! [`FrameSampler`]: one frame's warp from a source position to every channel's sample and the
//! pixel's quality.
//!
//! Each output pixel's window is built once (taps, weights and weight sums) and every channel
//! samples through it, so the coefficients a channel uses are the ones its quality describes.
//! Coverage is the share of the kernel's magnitude `Σ |L|` the window's taps with data hold: 1
//! where the whole kernel lands on data, falling across the source edge and around flagged pixels.
//! Confidence is the Kish effective sample size of the coefficients the sample was taken with. The
//! flags are the carried flags of the source pixels the sample gave weight; see `FlaggedSources`.
//!
//! Both are zero together, exactly where the sample has no data: outside the source footprint, or
//! over excluded pixels alone. The combine gates on coverage alone and divides the noise by
//! confidence, so a covered pixel at zero confidence would enter its statistics with no finite
//! noise; see `PixelCoverage`, and `FrameCheck::quality_pair`, which holds caller-supplied planes
//! to the same pairing.
//!
//! **Where the ringing floor acts, confidence describes the kernel's coefficients.** The sample is
//! then one source pixel, chosen per channel, whose effective size is 1.

use arrayvec::ArrayVec;

use crate::image::flags::pixel_flags::Reach;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::registration::resample::cut_window::{CutWindow, WindowScratch};
use crate::registration::resample::flagged_sources::FlaggedSources;
use crate::registration::resample::interior_window::InteriorWindow;
use crate::registration::resample::ringing_floor::RingingFloor;
use crate::registration::resample::source_pos::{SourceAt, SourcePos};
use crate::registration::resample::tap_window::SourcePlane;
use crate::registration::resample::warp_config::{Ringing, WarpConfig};
use crate::registration::resample::warp_extent::WarpExtent;
use crate::registration::resample::warp_kernel::phase_table::PhaseTable;
use crate::registration::resample::warp_kernel::{Filter, WarpKernel};
use crate::registration::warp_transform::WarpTransform;
use common::USize2;
use simd::{Isa, Kernel};

#[derive(Debug, Clone, Copy)]
pub(crate) enum SampleMethod {
    /// The pixel nearest the position, whole: coverage and confidence are 1 where it holds data.
    Nearest,
    /// A separable kernel over a window.
    Filter(FilterSampling),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FilterSampling {
    kernel: WarpKernel,
    ringing: Ringing,
}

impl SampleMethod {
    pub(super) fn for_frame(params: WarpConfig, warp: &WarpTransform, extent: &WarpExtent) -> Self {
        match Filter::of(params.method) {
            None => Self::Nearest,
            Some(filter) => Self::Filter(FilterSampling {
                kernel: WarpKernel::for_frame(filter, warp, extent),
                ringing: params.ringing,
            }),
        }
    }

    pub(crate) const fn interpolates(self) -> bool {
        matches!(self, Self::Filter(_))
    }

    /// The source pixels around a sample's cell a filter's windows read; `None` for the nearest
    /// pixel, which reads its own flags.
    pub(super) const fn window_reach(self) -> Option<Reach> {
        match self {
            Self::Nearest => None,
            Self::Filter(filter) => Some(filter.kernel.window_reach()),
        }
    }
}

#[derive(Debug)]
pub(crate) struct FrameSampler<'a> {
    method: SampleMethod,
    phases: Option<PhaseTable>,
    sources: ArrayVec<SourcePlane<'a>, 3>,
    flagged: Option<&'a FlaggedSources<'a>>,
    size: USize2,
}

#[derive(Debug)]
pub(crate) struct RowOutput<'o, 'r> {
    pub(crate) channels: &'o mut [&'r mut [f32]],
    pub(crate) coverage: &'o mut [f32],
    pub(crate) confidence: &'o mut [f32],
    pub(crate) flags: Option<&'o mut [u8]>,
}

#[derive(Debug, Clone, Copy, Default)]
struct PixelQuality {
    coverage: f32,
    confidence: f32,
    flags: QualityFlags,
}

impl<'a> FrameSampler<'a> {
    pub(crate) fn new(
        method: SampleMethod,
        image: &'a LinearImage,
        flagged: Option<&'a FlaggedSources<'a>>,
    ) -> Self {
        Self {
            method,
            phases: match method {
                SampleMethod::Nearest => None,
                SampleMethod::Filter(filter) => PhaseTable::of(&filter.kernel),
            },
            sources: (0..image.channel_count())
                .map(|channel| SourcePlane {
                    pixels: image.channel(channel).pixels(),
                    width: image.width(),
                })
                .collect(),
            flagged,
            size: image.size(),
        }
    }

    pub(super) const fn channel_count(&self) -> usize {
        self.sources.len()
    }

    /// Every channel and the quality of one output row at its source `poss`, `None` outside the
    /// source footprint.
    pub(crate) fn sample_row(
        &self,
        poss: &[Option<SourcePos>],
        window: &mut WindowScratch,
        output: RowOutput<'_, '_>,
    ) {
        debug_assert_eq!(output.channels.len(), self.sources.len());
        #[expect(
            clippy::debug_assert_with_mut_call,
            reason = "`iter` only reads the rows, which are mutable for the caller"
        )]
        {
            debug_assert!(output.channels.iter().all(|row| row.len() == poss.len()));
        }
        SampleRow {
            sampler: self,
            poss,
            window,
            output,
        }
        .dispatch();
    }

    fn nearest(&self, pos: SourcePos, out: &mut PixelOut<'_, '_>) -> PixelQuality {
        let idx = pos.nearest_idx(self.size);
        if self
            .flagged
            .and_then(FlaggedSources::validity)
            .is_some_and(|validity| !validity.holds(idx))
        {
            return Self::no_data(out);
        }
        for (row, source) in out.channels.iter_mut().zip(&self.sources) {
            row[out.x] = source.pixels[idx];
        }
        PixelQuality {
            coverage: 1.0,
            confidence: 1.0,
            flags: self
                .flagged
                .map_or_else(QualityFlags::default, |flagged| flagged.carried_at(idx)),
        }
    }

    /// 0 in every channel with no quality: a pixel outside the source footprint measures nothing.
    fn no_data(out: &mut PixelOut<'_, '_>) -> PixelQuality {
        for row in out.channels.iter_mut() {
            row[out.x] = 0.0;
        }
        PixelQuality::default()
    }
}

#[derive(Debug)]
struct PixelOut<'c, 'r> {
    channels: &'c mut [&'r mut [f32]],
    x: usize,
}

/// A [`FrameSampler`] at work on one row: the Isa it samples on, and the window of the pixel at
/// hand.
#[derive(Debug)]
struct RowSampler<'s, 'a, S> {
    sampler: &'s FrameSampler<'a>,
    isa: S,
    window: &'s mut WindowScratch,
}

impl<S: Isa> RowSampler<'_, '_, S> {
    #[inline(always)]
    fn pixel(&mut self, pos: SourcePos, out: &mut PixelOut<'_, '_>) -> PixelQuality {
        match self.sampler.method {
            SampleMethod::Nearest => self.sampler.nearest(pos, out),
            SampleMethod::Filter(filter) => self.filtered(filter, pos, out),
        }
    }

    /// The filter's kernel over the window at `pos`: the whole kernel where it lands on data, and
    /// where the source edge or a flagged pixel cut it, what is left with the flagged taps filled
    /// from around them, normalized, when that is [well conditioned]. Otherwise Bilinear at the
    /// same stretch, likewise filled: its taps are positive and each filled one samples no noisier
    /// than a pixel, so it always averages.
    ///
    /// [well conditioned]: crate::registration::resample::tap_window::WindowWeights::well_conditioned
    #[inline(always)]
    fn filtered(
        &mut self,
        FilterSampling { kernel, ringing }: FilterSampling,
        pos: SourcePos,
        out: &mut PixelOut<'_, '_>,
    ) -> PixelQuality {
        let (sampler, isa) = (self.sampler, self.isa);
        let at = SourceAt {
            pos,
            size: sampler.size,
        };
        let near = sampler
            .flagged
            .map_or_else(QualityFlags::default, |flagged| flagged.near(pos));
        if near == QualityFlags::default()
            && let Some(window) = InteriorWindow::new(isa, &kernel, sampler.phases.as_ref(), at)
        {
            let weights = window.weights();
            let floor = (ringing == Ringing::Floored && kernel.undershoots())
                .then(|| RingingFloor::of(&kernel, at));
            for (row, &source) in out.channels.iter_mut().zip(&sampler.sources) {
                let value = window.total(isa, source) / weights.total;
                row[out.x] = floor.map_or(value, |floor| floor.hold(isa, source, None, value));
            }
            return PixelQuality {
                coverage: 1.0,
                confidence: weights.confidence(),
                flags: QualityFlags::default(),
            };
        }

        let validity = sampler
            .flagged
            .filter(|_| near.intersects(QualityFlags::RESAMPLE_EXCLUDED))
            .and_then(FlaggedSources::validity);
        let Some(mut window) = CutWindow::new(isa, &kernel, at, validity, self.window) else {
            return FrameSampler::no_data(out);
        };
        let coverage = window.coverage();
        if coverage <= 0.0 {
            return FrameSampler::no_data(out);
        }
        if !window.weights().well_conditioned() {
            let bilinear = CutWindow::new(isa, &kernel.bilinear(), at, validity, self.window);
            match bilinear.filter(|window| window.weights().total > 0.0) {
                Some(bilinear) => window = bilinear,
                None => return FrameSampler::no_data(out),
            }
        }
        let weights = window.weights();
        // Any window here can undershoot: a filled tap takes from its neighbours at both signs.
        let floor = (ringing == Ringing::Floored).then(|| RingingFloor::of(&kernel, at));
        for (row, &source) in out.channels.iter_mut().zip(&sampler.sources) {
            let value = window.total(isa, source) / weights.total;
            row[out.x] = floor.map_or(value, |floor| floor.hold(isa, source, validity, value));
        }
        PixelQuality {
            coverage,
            confidence: weights.confidence(),
            flags: sampler
                .flagged
                .filter(|_| near != QualityFlags::default())
                .map_or_else(QualityFlags::default, |flagged| window.carried(flagged)),
        }
    }
}

#[derive(Debug)]
struct SampleRow<'s, 'a, 'o, 'r> {
    sampler: &'s FrameSampler<'a>,
    poss: &'s [Option<SourcePos>],
    window: &'s mut WindowScratch,
    output: RowOutput<'o, 'r>,
}

impl Kernel for SampleRow<'_, '_, '_, '_> {
    type Output = ();

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) {
        let RowOutput {
            channels,
            coverage,
            confidence,
            mut flags,
        } = self.output;
        let mut row = RowSampler {
            sampler: self.sampler,
            isa,
            window: self.window,
        };
        for (x, pos) in self.poss.iter().enumerate() {
            let out = &mut PixelOut {
                channels: &mut *channels,
                x,
            };
            let quality = match *pos {
                Some(pos) => row.pixel(pos, out),
                None => FrameSampler::no_data(out),
            };
            coverage[x] = quality.coverage;
            confidence[x] = quality.confidence;
            if let Some(flags) = flags.as_deref_mut() {
                flags[x] = quality.flags.byte();
            }
        }
    }
}

#[cfg(test)]
mod tests;
