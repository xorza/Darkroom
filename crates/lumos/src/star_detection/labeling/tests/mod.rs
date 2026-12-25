//! Tests for connected component labeling.
//!
//! Every mask runs through [`check`]: both connectivities, and every band count in
//! [`STRIP_COUNTS`] the height allows, each held to a flood-fill reference label for label.
//! Components are numbered in raster order of their first pixel whatever the bands, so the label
//! maps must be equal outright, and the boxes and areas collected from the runs must equal a scan
//! of the labels.

#![expect(
    clippy::cast_sign_loss,
    reason = "test fixtures are small images, with non-negative coordinates and offsets of a few dozen pixels"
)]

use std::collections::VecDeque;

use common::Buffer2;

use crate::bit_buffer2::BitBuffer2;
use crate::star_detection::labeling::LabelMap;
use crate::star_detection::labeling::labeler::Labeler;
use crate::star_detection::labeling::labeler::test_internals::label_in_strips;
use crate::star_detection::star_detection_config::extraction_config::Connectivity;
use common::USize2;
use glam::USizeVec2;

mod parallel;
mod property_based;
mod runs;
mod shapes;

impl LabelMap {
    /// Label `mask` with a fresh labeler instead of the detector's.
    fn from_mask(mask: &BitBuffer2, connectivity: Connectivity) -> Self {
        let mut labeler = Labeler::default();
        labeler.label(mask, connectivity);
        labeler.into_map()
    }
}

/// Band counts every mask is labelled in: one band, and several, so a mask more than a few rows
/// tall crosses band boundaries whatever the machine's thread count.
const STRIP_COUNTS: [usize; 5] = [1, 2, 3, 5, 8];

/// A binary mask.
#[derive(Debug)]
struct Mask {
    data: Buffer2<bool>,
}

impl Mask {
    /// One string per row, `#` set and `.` clear.
    fn ascii(rows: &[&str]) -> Self {
        let width = rows.first().map_or(0, |row| row.len());
        assert!(rows.iter().all(|row| row.len() == width), "ragged mask");
        let data = rows
            .iter()
            .flat_map(|row| row.bytes().map(|b| b == b'#'))
            .collect();
        Self {
            data: Buffer2::new((width, rows.len()), data),
        }
    }

    /// The pixels for which `set` holds.
    fn from_fn(size: USize2, set: impl FnMut(USizeVec2) -> bool) -> Self {
        Self {
            data: Buffer2::from_fn(size, set),
        }
    }

    fn bits(&self) -> BitBuffer2 {
        BitBuffer2::from_plane(&self.data)
    }
}

/// The 4- and 8-connected labelings of a mask, as the production path computes them.
#[derive(Debug)]
struct Labelings {
    four: LabelMap,
    eight: LabelMap,
}

fn neighbours(connectivity: Connectivity) -> &'static [(isize, isize)] {
    match connectivity {
        Connectivity::Four => &[(0, -1), (-1, 0), (1, 0), (0, 1)],
        Connectivity::Eight => &[
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ],
    }
}

/// Flood fill from each unlabelled foreground pixel in raster order: naive, slow and obviously
/// correct, and numbered the way the labeler numbers.
fn reference(mask: &Mask, connectivity: Connectivity) -> Vec<u32> {
    let USize2 { width, height } = mask.data.size();
    let mut labels = vec![0u32; mask.data.len()];
    let mut next = 0u32;
    let mut queue = VecDeque::new();
    for start in 0..mask.data.len() {
        if !mask.data[start] || labels[start] != 0 {
            continue;
        }
        next += 1;
        labels[start] = next;
        queue.push_back(start);
        while let Some(idx) = queue.pop_front() {
            let (x, y) = ((idx % width) as isize, (idx / width) as isize);
            for &(dx, dy) in neighbours(connectivity) {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= width as isize || ny >= height as isize {
                    continue;
                }
                let neighbour = ny as usize * width + nx as usize;
                if mask.data[neighbour] && labels[neighbour] == 0 {
                    labels[neighbour] = next;
                    queue.push_back(neighbour);
                }
            }
        }
    }
    labels
}

/// The box and area the labeling collected from its runs against a scan of every labelled pixel.
fn verify_components(label_map: &LabelMap) {
    let size = label_map.size();
    let scanned = LabelMap::from_raw(
        &Buffer2::new(size, label_map.labels()),
        label_map.label_count(),
    );
    assert_eq!(label_map.components().len(), scanned.components().len());
    for (from_runs, from_scan) in label_map.components().iter().zip(scanned.components()) {
        assert_eq!(
            (from_runs.label, from_runs.area, from_runs.bbox),
            (from_scan.label, from_scan.area, from_scan.bbox)
        );
    }
}

/// Label `mask` both ways, at every band count, against [`reference`]; see the module docs.
fn check(mask: &Mask) -> Labelings {
    let bits = mask.bits();
    let label = |connectivity: Connectivity| {
        let expected = reference(mask, connectivity);
        let count = expected.iter().copied().max().unwrap_or(0) as usize;
        let strips = STRIP_COUNTS
            .iter()
            .copied()
            .filter(|&strips| strips <= mask.data.height());
        for strips in strips {
            let map = label_in_strips(&bits, connectivity, strips);
            assert_eq!(
                map.labels(),
                expected,
                "{connectivity:?} in {strips} bands differs from the reference"
            );
            assert_eq!(map.label_count(), count);
            verify_components(&map);
        }
        let map = LabelMap::from_mask(&bits, connectivity);
        assert_eq!(
            map.labels(),
            expected,
            "{connectivity:?} at the default bands"
        );
        verify_components(&map);
        map
    };
    Labelings {
        four: label(Connectivity::Four),
        eight: label(Connectivity::Eight),
    }
}

/// A labeler that keeps its map relabels into it as into fresh buffers: two masks of different
/// foregrounds in turn, each held to a fresh labeler's map, the second refilling the buffers the
/// first filled.
#[test]
fn a_reused_map_relabels_as_a_fresh_one() {
    let size = USize2::new(40, 30);
    let mut labeler = Labeler::default();
    let masks = [
        Mask::from_fn(size, |at| (at.x + at.y) % 7 < 3).bits(),
        Mask::from_fn(size, |at| (at.x * at.y) % 5 == 0).bits(),
    ];
    for (idx, mask) in masks.iter().enumerate() {
        let reused = labeler.label(mask, Connectivity::Eight);
        let fresh = LabelMap::from_mask(mask, Connectivity::Eight);
        assert!(fresh.label_count() > 0);
        assert_eq!(reused.labels(), fresh.labels(), "mask {idx}");
        assert_eq!(reused.label_count(), fresh.label_count(), "mask {idx}");
    }
}
