//! [`MedianRows`]: how much the image itself changes around each pixel of a band of rows.

use arrayvec::ArrayVec;
use imaginarium::PlanarDesc;

/// The rows of a band for each worker: enough that the workers end it together, and few enough that
/// the medians stay small beside the output.
const BAND_ROWS_PER_WORKER: usize = 16;

/// The medians of the samples at each pixel of a band of rows and of the row either side, and the
/// band's pixels whose clip waits for them.
#[derive(Debug)]
pub(crate) struct MedianRows {
    width: usize,
    pub(super) band_rows: usize,
    /// The row above the band, the band's rows, and the row below, NaN where the image has no row
    /// or the pixel no sample.
    medians: Vec<f32>,
    /// By the pixels of the band and of the row below, the σ its first pass held the least noisy
    /// sample to; NaN where the pixel waits for nothing.
    units: Vec<f32>,
    /// Each channel's last row of medians in the band before, the row above the next.
    above: ArrayVec<Vec<f32>, 3>,
}

/// One row of [`MedianRows`] as its task writes it.
#[derive(Debug)]
pub(super) struct MedianRow<'a> {
    pub(super) medians: &'a mut [f32],
    pub(super) units: &'a mut [f32],
}

/// A pixel whose clip waited for its neighbours, as [`ClipStart`](crate::combine::rejection::batch::ClipStart)
/// takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Waiting {
    pub(super) x: usize,
    pub(super) median: f32,
    pub(super) unit: f32,
    /// What the medians of the 3 × 3 pixels around range over.
    pub(super) range: f32,
}

impl MedianRows {
    /// The bytes [`Self::new`] holds at most.
    pub(crate) const fn heap_bytes(desc: PlanarDesc, workers: usize) -> usize {
        let band_rows = band_rows(desc.height(), workers);
        (2 * band_rows + 3 + desc.channel_count())
            .saturating_mul(desc.width())
            .saturating_mul(size_of::<f32>())
    }

    /// For the chunks of `chunk_rows` rows of an output of `desc`, each reduced on `workers`.
    pub(super) fn new(chunk_rows: usize, desc: PlanarDesc, workers: usize) -> Self {
        let (width, channels) = (desc.width(), desc.channel_count());
        let band_rows = band_rows(chunk_rows, workers);
        Self {
            width,
            band_rows,
            medians: vec![f32::NAN; (band_rows + 2) * width],
            units: vec![f32::NAN; (band_rows + 1) * width],
            above: (0..channels).map(|_| vec![f32::NAN; width]).collect(),
        }
    }

    /// Begin the next band of `channel`, `band_rows` rows, with the row above it as the band before
    /// left it and no row below until one is written.
    pub(super) fn begin(&mut self, channel: usize, band_rows: usize) {
        self.medians[..self.width].copy_from_slice(&self.above[channel]);
        self.medians[(band_rows + 1) * self.width..].fill(f32::NAN);
    }

    /// The planes the band's rows and the row below are written into: the medians, and the
    /// units, both from the band's first row on.
    pub(super) fn rows_mut(&mut self) -> [&mut [f32]; 2] {
        [&mut self.medians[self.width..], &mut self.units]
    }

    /// The pixels of row `row_idx` of the band that wait.
    pub(super) fn waiting(&self, row_idx: usize) -> impl Iterator<Item = Waiting> {
        let width = self.width;
        let rows = [0, 1, 2].map(|row| &self.medians[(row_idx + row) * width..][..width]);
        self.units[row_idx * width..][..width]
            .iter()
            .enumerate()
            .filter(|(_, unit)| !unit.is_nan())
            .map(move |(x, &unit)| {
                let around = x.saturating_sub(1)..(x + 2).min(width);
                let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
                // `min` and `max` leave out the NaN of a pixel with no median.
                for &median in rows.iter().flat_map(|row| &row[around.clone()]) {
                    low = low.min(median);
                    high = high.max(median);
                }
                Waiting {
                    x,
                    median: rows[1][x],
                    unit,
                    range: high - low,
                }
            })
    }

    /// End a band of `channel`, `band_rows` rows: its last is the row above the next.
    pub(super) fn end(&mut self, channel: usize, band_rows: usize) {
        self.above[channel].copy_from_slice(&self.medians[band_rows * self.width..][..self.width]);
    }
}

/// The rows of a band of a chunk of `chunk_rows` rows.
const fn band_rows(chunk_rows: usize, workers: usize) -> usize {
    let rows = BAND_ROWS_PER_WORKER * workers;
    if rows < chunk_rows { rows } else { chunk_rows }
}

impl MedianRow<'_> {
    /// Pixel `x` has `median`, and waits for its neighbours when it has a `unit` to be clipped by.
    pub(super) fn write(&mut self, x: usize, median: f32, unit: Option<f32>) {
        self.medians[x] = median;
        self.units[x] = unit.unwrap_or(f32::NAN);
    }
}

#[cfg(test)]
mod tests {
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::combine::measured_set::median_rows::{MedianRow, MedianRows, Waiting};

    /// Two rows of four pixels a band, one worker, in an image of three rows whose medians are
    /// `rows`: each waiting pixel's range is that of the 3 × 3 medians around it, those past the
    /// image and those of no sample left out. The first band ends with the row below it known and
    /// the second begins with the row above it.
    #[test]
    fn a_waiting_pixel_reads_the_medians_around() {
        let nan = f32::NAN;
        let rows = [
            [1.0, 1.0, 1.0, 5.0],
            [1.0, 1.0, nan, 1.0],
            [9.0, 1.0, 1.0, 1.0],
        ];
        // Each unit names its pixel. The pixel at (3, 0) has its result already.
        let unit = |x: usize, y: usize| (10 * y + x) as f32;
        let desc = PlanarDesc::new((4, 3), ChannelLayout::Mono);
        let mut medians = MedianRows::new(2, desc, 1);
        assert_eq!(medians.band_rows, 2);
        let mut found = Vec::new();
        for band in [0..2usize, 2..3] {
            medians.begin(0, band.len());
            let below = usize::from(band.end < 3);
            let [median_rows, unit_rows] = medians.rows_mut();
            for ((y, medians), units) in (band.start..band.end + below)
                .zip(median_rows.chunks_mut(4))
                .zip(unit_rows.chunks_mut(4))
            {
                let mut row = MedianRow { medians, units };
                for (x, &median) in rows[y].iter().enumerate() {
                    let waits = !median.is_nan() && (x, y) != (3, 0);
                    row.write(x, median, waits.then(|| unit(x, y)));
                }
            }
            for row_idx in 0..band.len() {
                found.extend(
                    medians
                        .waiting(row_idx)
                        .map(|pixel| (band.start + row_idx, pixel)),
                );
            }
            medians.end(0, band.len());
        }
        let expected = [
            (0, 0, 0.0),
            (1, 0, 0.0),
            (2, 0, 4.0),
            (0, 1, 8.0),
            (1, 1, 8.0),
            (3, 1, 4.0),
            (0, 2, 8.0),
            (1, 2, 8.0),
            (2, 2, 0.0),
            (3, 2, 0.0),
        ]
        .map(|(x, y, range)| {
            let pixel = Waiting {
                x,
                median: rows[y][x],
                unit: unit(x, y),
                range,
            };
            (y, pixel)
        });
        assert_eq!(found, expected);
    }
}
