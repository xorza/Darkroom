//! [`Labeler`]: connected-component labeling that keeps its scratch from frame to frame.

use std::mem;
use std::ops::Range;

use common::par;
use rayon::prelude::*;

use crate::bit_buffer2::BitBuffer2;
use crate::star_detection::labeling::component_data::ComponentData;
use crate::star_detection::labeling::run::{Run, RunJoin, StripEdge};
use crate::star_detection::labeling::union_find::UnionFind;
use crate::star_detection::labeling::{LabelMap, LabelRun, run};
use crate::star_detection::star_detection_config::extraction_config::Connectivity;
use glam::USizeVec2;

/// Rows a strip must cover to be worth splitting off; an image under this height stays a single
/// strip.
const MIN_ROWS_PER_STRIP: usize = 64;

/// RLE-based connected-component labeling: strip the mask into horizontal bands, label each in
/// parallel in sets of its own, append those and stitch them across the band boundaries, then
/// gather each component's runs, and its box and area from them. Components are numbered in
/// raster order of their first pixel, whatever the strips: that pixel's run starts the component's
/// least label.
///
/// Every buffer lives here and is refilled, so a frame after the first allocates nothing.
#[derive(Debug, Default)]
pub(crate) struct Labeler {
    strips: Vec<Strip>,
    /// The strips' sets, one after another and stitched.
    union_find: UnionFind,
    /// The last mask's components, refilled by the next.
    map: LabelMap,
}

/// One horizontal band of the mask and the runs found in it.
#[derive(Debug, Default)]
struct Strip {
    /// The sets of the band's own labels.
    union_find: UnionFind,
    /// What the band's labels are moved by in [`Labeler::union_find`].
    first_label: u32,
    /// Every run in the band, with its row.
    runs: Vec<(u32, Run)>,
    /// Runs of the band's first row, for stitching to the band above.
    first_row_runs: Vec<Run>,
    /// Runs of the band's last row, for stitching to the band below.
    last_row_runs: Vec<Run>,
    prev_runs: Vec<Run>,
    cur_runs: Vec<Run>,
}

impl Labeler {
    /// Label the foreground of `mask`.
    ///
    /// One band for an image under [`MIN_ROWS_PER_STRIP`] rows, where the boundary stitch has
    /// nothing to do — small inputs take the same path as large ones.
    pub(crate) fn label(&mut self, mask: &BitBuffer2, connectivity: Connectivity) -> &LabelMap {
        let height = mask.size().height;
        let strip_count = (height / MIN_ROWS_PER_STRIP).clamp(1, par::threads());
        self.label_in_strips(mask, connectivity, strip_count)
    }

    /// [`Self::label`] cut into `strip_count` bands of `height / strip_count` rows, the last taking
    /// the remainder. At least one, and at most one per row.
    fn label_in_strips(
        &mut self,
        mask: &BitBuffer2,
        connectivity: Connectivity,
        strip_count: usize,
    ) -> &LabelMap {
        let width = mask.size().width;
        let height = mask.size().height;

        let Self {
            strips,
            union_find,
            map,
        } = self;
        map.size = mask.size();
        map.components.clear();
        map.runs.clear();
        map.run_starts.clear();
        map.run_starts.push(0);
        if width == 0 || height == 0 {
            return map;
        }

        debug_assert!(
            (1..=height).contains(&strip_count),
            "between one strip and one per row"
        );
        let rows_per_strip = height / strip_count;
        let strip_rows = |strip_idx: usize| {
            let end = if strip_idx == strip_count - 1 {
                height
            } else {
                (strip_idx + 1) * rows_per_strip
            };
            strip_idx * rows_per_strip..end
        };

        if strips.len() < strip_count {
            strips.resize_with(strip_count, Strip::default);
        }
        let strips = &mut strips[..strip_count];
        par::iter_mut(strips)
            .enumerate()
            .for_each(|(strip_idx, strip)| {
                strip.label_rows(mask, strip_rows(strip_idx), connectivity);
            });

        union_find.clear();
        for strip in strips.iter_mut() {
            strip.first_label = union_find.append(&strip.union_find);
        }
        let mut join = RunJoin {
            union_find,
            connectivity,
        };
        for pair in strips.windows(2) {
            join.stitch(pair[0].last_row(), pair[1].first_row());
        }
        let count = union_find.number();
        if count == 0 {
            return map;
        }
        let numbers = union_find.numbers();

        // Each component's runs counted, its slice placed after the ones before it, then filled
        // in the strips' raster order, which each slice keeps.
        let LabelMap {
            components,
            runs,
            run_starts,
            ..
        } = map;
        components.resize(count, ComponentData::default());
        run_starts.resize(count + 1, 0);
        for strip in strips.iter() {
            for &(y, run) in &strip.runs {
                let label = numbers[(strip.first_label + run.label) as usize];
                let component = &mut components[label as usize - 1];
                component.label = label;
                component
                    .bbox
                    .include(USizeVec2::new(run.start as usize, y as usize));
                component
                    .bbox
                    .include(USizeVec2::new(run.end as usize - 1, y as usize));
                component.area += (run.end - run.start) as usize;
                run_starts[label as usize] += 1;
            }
        }
        for idx in 1..=count {
            run_starts[idx] += run_starts[idx - 1];
        }
        let total = run_starts[count] as usize;
        runs.resize(total, LabelRun::default());
        // `cursor[i]` is where component `i`'s next run goes: its start, moving on.
        let cursor = &mut run_starts[..count];
        let mut placed = 0;
        for strip in strips.iter() {
            for &(y, run) in &strip.runs {
                let idx = numbers[(strip.first_label + run.label) as usize] as usize - 1;
                runs[cursor[idx] as usize] = LabelRun {
                    y,
                    start: run.start,
                    end: run.end,
                };
                cursor[idx] += 1;
                placed += 1;
            }
        }
        debug_assert_eq!(placed, total);
        // Each cursor now holds its component's end, the next one's start: shift them back.
        run_starts.copy_within(0..count, 1);
        run_starts[0] = 0;
        map
    }
}

impl Strip {
    fn first_row(&self) -> StripEdge<'_> {
        StripEdge {
            runs: &self.first_row_runs,
            first_label: self.first_label,
        }
    }

    fn last_row(&self) -> StripEdge<'_> {
        StripEdge {
            runs: &self.last_row_runs,
            first_label: self.first_label,
        }
    }

    /// Find the runs of `rows` of `mask`, joining each to the runs of the row above it.
    fn label_rows(&mut self, mask: &BitBuffer2, rows: Range<usize>, connectivity: Connectivity) {
        let Self {
            union_find,
            first_label: _,
            runs,
            first_row_runs,
            last_row_runs,
            prev_runs,
            cur_runs,
        } = self;
        union_find.clear();
        runs.clear();
        first_row_runs.clear();
        last_row_runs.clear();
        prev_runs.clear();

        let mut join = RunJoin {
            union_find,
            connectivity,
        };
        let first = rows.start;
        let last = rows.end - 1;
        for y in rows {
            cur_runs.clear();
            run::extract_runs_from_row(mask.row_words(y), mask.size().width, cur_runs);

            if cur_runs.is_empty() {
                prev_runs.clear();
                continue;
            }

            join.merge_with_prev(cur_runs, prev_runs);
            runs.extend(cur_runs.iter().map(|&run| (y as u32, run)));

            if y == first {
                first_row_runs.clone_from(cur_runs);
            }
            if y == last {
                last_row_runs.clone_from(cur_runs);
            }

            mem::swap(prev_runs, cur_runs);
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::star_detection::labeling::LabelMap;
    use crate::star_detection::labeling::labeler::Labeler;

    impl Labeler {
        pub(crate) fn into_map(self) -> LabelMap {
            self.map
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::bit_buffer2::BitBuffer2;
    use crate::star_detection::labeling::LabelMap;
    use crate::star_detection::labeling::labeler::Labeler;
    use crate::star_detection::star_detection_config::extraction_config::Connectivity;

    /// Label `mask` in exactly `strip_count` bands, whatever the thread count, so a test reaches
    /// the stitch across band boundaries on any machine.
    pub(crate) fn label_in_strips(
        mask: &BitBuffer2,
        connectivity: Connectivity,
        strip_count: usize,
    ) -> LabelMap {
        let mut labeler = Labeler::default();
        labeler.label_in_strips(mask, connectivity, strip_count);
        labeler.into_map()
    }
}
