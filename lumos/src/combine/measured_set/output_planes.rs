//! [`OutputPlanes`]: the planes a combine writes beside its pixels.

use common::Buffer2;
use imaginarium::{ChannelLayout, PlanarDesc, PlanarImage};

use crate::combine::frame_read::pixel_group::PixelGroup;
use crate::combine::measured_set::trail_masks::TrailRow;
use crate::combine::reducer::combined_sample::CombinedSample;
use crate::stack_product::quality_planes::QualityPlanes;

/// The planes beside the combined pixels, each present when the combine writes it.
#[derive(Debug)]
pub(super) struct OutputPlanes {
    /// One plane, or one per channel when a frame is gathered by each channel's own rule.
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
    /// The planes `planes` asks for of an output of `desc`, zeroed, the coverage in the `coverage`
    /// layout, and a flag plane when `flags`.
    pub(super) fn new(
        planes: QualityPlanes,
        coverage: Option<ChannelLayout>,
        flags: bool,
        desc: PlanarDesc,
    ) -> Self {
        let plane = |asked: bool| asked.then(|| PlanarImage::new_zeroed(desc));
        Self {
            coverage: coverage
                .map(|layout| PlanarImage::new_zeroed(PlanarDesc::new(desc.size(), layout))),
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
        // A coverage plane shared by the channels is their one gate, so the first channel's gather
        // writes it; one per channel is written by its own.
        if let Some(coverage) = self
            .coverage
            .as_mut()
            .filter(|coverage| coverage.layout() == ChannelLayout::Rgb || channel == 0)
        {
            attach_rows(rows, coverage.channel_mut(channel), first_row, |row| {
                &mut row.coverage
            });
        }
        if let Some(weight) = &mut self.weight {
            attach_rows(rows, weight.channel_mut(channel), first_row, |row| {
                &mut row.weight
            });
        }
        if let Some(inverse_variance) = &mut self.inverse_variance {
            attach_rows(
                rows,
                inverse_variance.channel_mut(channel),
                first_row,
                |row| &mut row.inverse_variance,
            );
        }
        if let Some(dispersion) = &mut self.dispersion {
            attach_rows(rows, dispersion.channel_mut(channel), first_row, |row| {
                &mut row.dispersion
            });
        }
        // One plane for every channel: a pixel is flagged when any of its channels is.
        if let Some(flags) = &mut self.flags {
            attach_rows(rows, flags, first_row, |row| &mut row.flags);
        }
    }
}

impl QualityRows<'_> {
    /// Write what pixel `x` was reduced to.
    pub(super) fn write(&mut self, x: usize, sample: CombinedSample) {
        self.value[x] = sample.value;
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

/// Hand each of `rows` its row of `plane`, from `first_row` on, through the slot `field` names.
fn attach_rows<'a, T>(
    rows: &mut [QualityRows<'a>],
    plane: &'a mut Buffer2<T>,
    first_row: usize,
    field: impl for<'r> Fn(&'r mut QualityRows<'a>) -> &'r mut Option<&'a mut [T]>,
) {
    let width = plane.width();
    let chunk = &mut plane.pixels_mut()[first_row * width..][..rows.len() * width];
    for (row, pixels) in rows.iter_mut().zip(chunk.chunks_mut(width)) {
        *field(row) = Some(pixels);
    }
}
