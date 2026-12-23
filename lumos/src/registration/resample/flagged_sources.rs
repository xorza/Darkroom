//! [`FlaggedSources`]: a frame whose source flags pixels, as the warp reads it.
//!
//! An output pixel draws on a whole kernel footprint of source pixels, so one flagged value under
//! it reaches every output pixel whose window covers it, up to 8×8 for Lanczos4, at whatever
//! weight its tap has. What the warp does with it depends on what the flag says of the value.
//!
//! - A fill, a hit, a defect or its repair ([`QualityFlags::RESAMPLE_EXCLUDED`]) is no measurement
//!   at all. Its tap takes the value the pixels around it interpolate, as LSST interpolates over
//!   its masks before a warp; see [`FilledWindow`]. The share of the kernel's magnitude the other
//!   taps hold is the pixel's coverage. The value under an excluded pixel, a NaN fill among them,
//!   never enters a sum.
//! - A bound, at saturation or the flat's floor ([`QualityFlags::RESAMPLE_CARRIED`]), is still
//!   the best figure for its pixel, and where every frame clips a star's core the only one. The
//!   warp samples it like any other and carries its flag to every output pixel whose sample gave
//!   it weight, for the combine to leave out while enough clean samples remain.
//!
//! [`FilledWindow`]: crate::registration::resample::filled_window::FilledWindow

use common::Buffer2;

use crate::image::flags::flag_counts::FlagCounts;
use crate::image::flags::pixel_flags::{DilationScratch, DilationSpec, PixelFlags, Reach};
use crate::image::flags::quality_flags::QualityFlags;
use crate::registration::resample::WarpSizes;
use crate::registration::resample::source_pos::SourcePos;
use crate::scratch_pool::Shapeless;
use common::USize2;
use simd::{F32_LANES, F32x8, Isa, Mask};

/// A flagged frame's sources as the warp samples them, prepared once per frame in a
/// [`FlagScratch`].
#[derive(Debug)]
pub(crate) struct FlaggedSources<'a> {
    flags: &'a PixelFlags,
    /// The flags grown by the kernel's window: a source cell holds every flag a window sampling
    /// from it can read. `None` for the nearest pixel, which reads its own flags.
    near: Option<&'a Buffer2<u8>>,
}

/// The planes a flagged frame's warp prepares beside the frame, kept in a pool from one frame to
/// the next, since every calibrated light flags pixels and a new set each frame would pay their
/// whole area in allocation and first-touch page faults.
#[derive(Debug, Default)]
pub(crate) struct FlagScratch {
    near: Option<Buffer2<u8>>,
    dilation: DilationScratch,
    /// A plane for the warped flags, kept from a frame that carried none.
    output: Option<Buffer2<u8>>,
}

impl FlagScratch {
    /// The bytes the scratch holds beside a warp of `sizes` on at most `workers`: its source's
    /// flags grown by the kernel's window, that growth's block ORs, and the plane for the warped
    /// flags.
    pub(crate) const fn heap_bytes(sizes: WarpSizes, workers: usize) -> usize {
        let WarpSizes { source, output } = sizes;
        (source.pixel_count() + output.pixel_count()) * size_of::<u8>()
            + DilationScratch::heap_bytes(source, workers)
    }

    /// `flags`' sources prepared in this scratch, for windows that read `reach` around their
    /// cell, or for the nearest pixel when `reach` is `None`.
    pub(crate) fn prepare<'a>(
        &'a mut self,
        flags: &'a PixelFlags,
        reach: Option<Reach>,
    ) -> FlaggedSources<'a> {
        if let Some(reach) = reach {
            flags.dilated_into(
                DilationSpec {
                    reach,
                    fixed: QualityFlags::default(),
                },
                sized(&mut self.near, flags.size()),
                &self.dilation,
            );
        }
        FlaggedSources {
            flags,
            near: self.near.as_ref().filter(|_| reach.is_some()),
        }
    }

    pub(crate) fn keep(&mut self, flags: Option<PixelFlags>) {
        if let Some(flags) = flags {
            self.output = Some(flags.into_buffer());
        }
    }

    /// A plane for the warped flags of a frame of `size`: the one kept here, or a new one. Every
    /// pixel is written, so none is cleared.
    pub(crate) fn output(&mut self, size: USize2) -> Buffer2<u8> {
        match self.output.take() {
            Some(plane) if plane.size() == size => plane,
            _ => Buffer2::new_default(size),
        }
    }

    /// The warped flags in `plane`; the plane kept here when it holds none.
    pub(crate) fn finish(&mut self, plane: Buffer2<u8>) -> Option<PixelFlags> {
        let counts = FlagCounts::of(plane.pixels());
        if counts.any() {
            PixelFlags::from_counted(plane, counts)
        } else {
            self.output = Some(plane);
            None
        }
    }
}

impl Shapeless for FlagScratch {}

fn sized(slot: &mut Option<Buffer2<u8>>, size: USize2) -> &mut Buffer2<u8> {
    if slot.as_ref().is_none_or(|plane| plane.size() != size) {
        *slot = Some(Buffer2::new_default(size));
    }
    slot.as_mut().expect("the slot was filled above")
}

impl FlaggedSources<'_> {
    pub(super) fn validity(&self) -> Option<Validity<'_>> {
        self.flags
            .contains(QualityFlags::RESAMPLE_EXCLUDED)
            .then(|| Validity {
                flags: self.flags.bytes(),
                size: self.flags.size(),
            })
    }

    /// The flags a window sampling `pos` can read. A position in the footprint's rim takes the edge
    /// cell, whose grown flags cover every in-bounds tap such a window reads.
    #[expect(
        clippy::cast_sign_loss,
        reason = "each cell is clamped to the image before the conversion"
    )]
    pub(crate) fn near(&self, pos: SourcePos) -> QualityFlags {
        let near = self
            .near
            .expect("a filter's sources are grown by its window");
        let x = (pos.cell_x.max(0) as usize).min(near.width() - 1);
        let y = (pos.cell_y.max(0) as usize).min(near.height() - 1);
        QualityFlags::from_byte(near.pixels()[y * near.width() + x])
    }

    /// The carried flags of source pixel `idx`; none when it is excluded, as an excluded pixel is
    /// never sampled.
    pub(super) fn carried_at(&self, idx: usize) -> QualityFlags {
        carried(self.flags.at(idx))
    }

    pub(super) const fn width(&self) -> usize {
        self.flags.size().width
    }
}

fn carried(flags: QualityFlags) -> QualityFlags {
    if flags.intersects(QualityFlags::RESAMPLE_EXCLUDED) {
        QualityFlags::default()
    } else {
        flags.intersection(QualityFlags::RESAMPLE_CARRIED)
    }
}

/// Which source pixels hold a measurement, read off their flag bytes: none of
/// [`QualityFlags::RESAMPLE_EXCLUDED`].
#[derive(Debug, Clone, Copy)]
pub(super) struct Validity<'a> {
    flags: &'a [u8],
    pub(super) size: USize2,
}

impl Validity<'_> {
    #[inline]
    pub(super) const fn holds(self, idx: usize) -> bool {
        !QualityFlags::from_byte(self.flags[idx]).intersects(QualityFlags::RESAMPLE_EXCLUDED)
    }

    /// Which of the `count` source pixels from `idx`, at most a vector's, hold a measurement.
    #[inline(always)]
    pub(super) fn lanes<S: Isa>(self, isa: S, idx: usize, count: usize) -> Mask<S> {
        debug_assert!(count <= F32_LANES, "{count} pixels in a vector");
        let mut lanes = [0.0; F32_LANES];
        for (lane, offset) in lanes.iter_mut().zip(0..count) {
            if self.holds(idx + offset) {
                *lane = 1.0;
            }
        }
        isa.load_f32(&lanes).lanes_gt(isa.splat_f32(0.0))
    }
}
