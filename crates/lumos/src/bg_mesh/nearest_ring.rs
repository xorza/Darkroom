//! Where a grid's unmeasured tiles take their values from.

use std::mem;

use common::USize2;

/// For each tile of a grid, the measured tiles on the nearest square ring around it that holds any.
///
/// The ring's radius is the tile's Chebyshev distance to the nearest measured tile, from one
/// breadth-first pass, so an unmeasured tile reads only its ring's perimeter: `O(tiles + Σr)`
/// against `O(r³)` a tile for a search ring by ring.
#[derive(Debug)]
pub(crate) struct NearestRing<'a> {
    size: USize2,
    measured: &'a [bool],
    radii: Vec<usize>,
}

impl<'a> NearestRing<'a> {
    /// `measured` holds a tile a place, row by row, and some tile is measured.
    pub(crate) fn new(size: USize2, measured: &'a [bool]) -> Self {
        debug_assert_eq!(measured.len(), size.pixel_count());
        Self {
            size,
            measured,
            radii: distances_to_measured(size, measured),
        }
    }

    /// The idxs of the measured tiles on the ring of the unmeasured tile `idx`, never none.
    pub(crate) fn tiles(&self, idx: usize) -> Vec<usize> {
        let Self {
            size,
            measured,
            radii,
        } = self;
        debug_assert!(!measured[idx], "tile {idx} is measured");
        let (tiles_x, tiles_y) = (size.width, size.height);
        let (tx, ty) = (idx % tiles_x, idx / tiles_x);
        let radius = radii[idx];
        let (x0, x1) = (tx.saturating_sub(radius), (tx + radius).min(tiles_x - 1));
        let (y0, y1) = (ty.saturating_sub(radius), (ty + radius).min(tiles_y - 1));
        let mut ring = Vec::with_capacity(8 * radius);
        let mut take = |x: usize, y: usize| {
            let tile = y * tiles_x + x;
            if measured[tile] {
                ring.push(tile);
            }
        };
        for x in x0..=x1 {
            if ty >= radius {
                take(x, ty - radius);
            }
            if ty + radius < tiles_y {
                take(x, ty + radius);
            }
        }
        for y in y0.max(ty.saturating_sub(radius - 1))..=y1.min(ty + radius - 1) {
            if tx >= radius {
                take(tx - radius, y);
            }
            if tx + radius < tiles_x {
                take(tx + radius, y);
            }
        }
        debug_assert!(!ring.is_empty(), "a measured tile lies on the ring");
        ring
    }
}

/// Each tile's Chebyshev distance to the nearest measured tile, by one breadth-first pass over
/// the eight neighbours.
fn distances_to_measured(size: USize2, measured: &[bool]) -> Vec<usize> {
    let (tiles_x, tiles_y) = (size.width, size.height);
    let mut distance = vec![usize::MAX; measured.len()];
    let mut frontier: Vec<usize> = Vec::new();
    for (idx, &measured) in measured.iter().enumerate() {
        if measured {
            distance[idx] = 0;
            frontier.push(idx);
        }
    }
    debug_assert!(!frontier.is_empty(), "some tile is measured");
    let mut next = Vec::new();
    let mut radius = 0;
    while !frontier.is_empty() {
        radius += 1;
        for &idx in &frontier {
            let (tx, ty) = (idx % tiles_x, idx / tiles_x);
            for y in ty.saturating_sub(1)..=(ty + 1).min(tiles_y - 1) {
                for x in tx.saturating_sub(1)..=(tx + 1).min(tiles_x - 1) {
                    let neighbour = y * tiles_x + x;
                    if distance[neighbour] == usize::MAX {
                        distance[neighbour] = radius;
                        next.push(neighbour);
                    }
                }
            }
        }
        mem::swap(&mut frontier, &mut next);
        next.clear();
    }
    distance
}
