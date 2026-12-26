//! [`OutputPlanes`]: the planes a combine writes beside its pixels.

use common::Buffer2;
use imaginarium::{ChannelLayout, PlanarDesc, PlanarImage};

use crate::combine::frame_read::pixel_group::PixelGroup;
use crate::combine::measured_set::trail_masks::TrailRow;
use crate::combine::reducer::combined_sample::CombinedSample;
use crate::image::flags::quality_flags::QualityFlags;
use crate::stack_product::quality_planes::QualityPlanes;

/// The planes beside the combined pixels, each present when the combine writes it.
#[derive(Debug)]
pub(super) struct OutputPlanes {
    /// One plane, which the channels share.
    pub(super) coverage: Option<PlanarImage>,
    pub(super) weight: Option<PlanarImage>,
    pub(super) inverse_variance: Option<PlanarImage>,
    pub(super) dispersion: Option<PlanarImage>,
    pub(super) flags: Option<Buffer2<u8>>,
}

/// The output rows one combine row-task writes: the combined value, plus whichever ancillary
/// planes were requested.
#[derive(Debug)]
pub(super) struct QualityRows<'a> {
    pub(super) value: &'a mut [f32],
    pub(super) coverage: Option<&'a mut [f32]>,
    pub(super) weight: Option<&'a mut [f32]>,
    pub(super) inverse_variance: Option<&'a mut [f32]>,
    pub(super) dispersion: Option<&'a mut [f32]>,
    pub(super) flags: Option<&'a mut [u8]>,
    /// Where the samples the rejection cut above its band are marked, when their trails grow.
    pub(super) trails: Option<TrailRow<'a>>,
}

impl OutputPlanes {
    /// The planes `planes` asks for of an output of `desc`, zeroed, and a flag plane when
    /// `flags`.
    pub(super) fn new(planes: QualityPlanes, flags: bool, desc: PlanarDesc) -> Self {
        let plane = |asked: bool| asked.then(|| PlanarImage::new_zeroed(desc));
        Self {
            coverage: planes.coverage.then(|| {
                PlanarImage::new_zeroed(PlanarDesc::new(desc.size(), ChannelLayout::Mono))
            }),
            weight: plane(planes.weight),
            inverse_variance: plane(planes.inverse_variance),
            dispersion: plane(planes.dispersion),
            flags: flags.then(|| Buffer2::new_default(desc.size())),
        }
    }

    /// Give each of `rows`, consecutive rows of `channel` from `first_row` on, its row of every
    /// plane present.
    pub(super) fn attach<'a>(
        &'a mut self,
        rows: &mut [QualityRows<'a>],
        channel: usize,
        first_row: usize,
    ) {
        // The channels share one gate, so the first channel's gather writes the coverage.
        if let Some(coverage) = self.coverage.as_mut().filter(|_| channel == 0) {
            let plane = coverage.channel_mut(0).into_pixels();
            attach_rows(rows, plane, first_row, |row| &mut row.coverage);
        }
        if let Some(weight) = &mut self.weight {
            let plane = weight.channel_mut(channel).into_pixels();
            attach_rows(rows, plane, first_row, |row| &mut row.weight);
        }
        if let Some(inverse_variance) = &mut self.inverse_variance {
            let plane = inverse_variance.channel_mut(channel).into_pixels();
            attach_rows(rows, plane, first_row, |row| &mut row.inverse_variance);
        }
        if let Some(dispersion) = &mut self.dispersion {
            let plane = dispersion.channel_mut(channel).into_pixels();
            attach_rows(rows, plane, first_row, |row| &mut row.dispersion);
        }
        // One plane for every channel: a pixel is flagged when any of its channels is.
        if let Some(flags) = &mut self.flags {
            attach_rows(rows, flags.pixels_mut(), first_row, |row| &mut row.flags);
        }
    }
}

impl QualityRows<'_> {
    /// Write what pixel `x` was reduced to, `bounded` where that is made of a saturated sample.
    pub(super) fn write(&mut self, x: usize, sample: CombinedSample, bounded: bool) {
        self.value[x] = sample.value;
        if let Some(flags) = self.flags.as_deref_mut().filter(|_| bounded) {
            flags[x] |= QualityFlags::SATURATED.byte();
        }
        if let Some(weight) = self.weight.as_deref_mut() {
            weight[x] = sample.weight;
        }
        if let Some(inverse_variance) = self.inverse_variance.as_deref_mut() {
            inverse_variance[x] = sample.inverse_variance;
        }
        if let Some(dispersion) = self.dispersion.as_deref_mut() {
            dispersion[x] = sample.dispersion;
        }
    }

    /// Mark the samples of `group` that `cut_high` names, by frame a bit a lane, where the cuts are
    /// kept.
    pub(super) fn mark_cuts(&mut self, group: &PixelGroup, cut_high: &[u8]) {
        let Some(trails) = &mut self.trails else {
            return;
        };
        for (frame, &cut) in cut_high.iter().enumerate().filter(|&(_, &cut)| cut != 0) {
            for (_, x) in group.pixels().filter(|&(lane, _)| (cut >> lane) & 1 == 1) {
                trails.mark(frame, x);
            }
        }
    }
}

impl<'a> QualityRows<'a> {
    /// The row of combined values alone, no plane attached.
    pub(super) const fn of_values(value: &'a mut [f32]) -> Self {
        Self {
            value,
            coverage: None,
            weight: None,
            inverse_variance: None,
            dispersion: None,
            flags: None,
            trails: None,
        }
    }
}

/// Hand each of `rows` its row of `plane`, from `first_row` on and as wide as its values, through
/// the slot `field` names.
fn attach_rows<'a, T>(
    rows: &mut [QualityRows<'a>],
    plane: &'a mut [T],
    first_row: usize,
    field: impl for<'r> Fn(&'r mut QualityRows<'a>) -> &'r mut Option<&'a mut [T]>,
) {
    let Some(width) = rows.first().map(|row| row.value.len()) else {
        return;
    };
    let chunk = &mut plane[first_row * width..][..rows.len() * width];
    for (row, pixels) in rows.iter_mut().zip(chunk.chunks_mut(width)) {
        *field(row) = Some(pixels);
    }
}
