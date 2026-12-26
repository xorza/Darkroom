//! [`PlaneMut`]: one plane of an image, borrowed to be written.

use std::ops::{Deref, DerefMut};

use common::Buffer2;

/// One plane's samples to write, in row-major order. It holds a slice, so the plane keeps its size,
/// which the image's other planes share. Refused: `&mut Buffer2<f32>`, which lets a caller put a
/// buffer of another size in the plane's place.
#[derive(Debug)]
pub struct PlaneMut<'a> {
    width: usize,
    pixels: &'a mut [f32],
}

impl<'a> PlaneMut<'a> {
    pub const fn width(&self) -> usize {
        self.width
    }

    pub fn row_mut(&mut self, y: usize) -> &mut [f32] {
        &mut self.pixels[y * self.width..][..self.width]
    }

    /// The samples for as long as the plane is borrowed.
    pub const fn into_pixels(self) -> &'a mut [f32] {
        self.pixels
    }
}

impl Deref for PlaneMut<'_> {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        self.pixels
    }
}

impl DerefMut for PlaneMut<'_> {
    fn deref_mut(&mut self) -> &mut [f32] {
        self.pixels
    }
}

impl<'a> From<&'a mut Buffer2<f32>> for PlaneMut<'a> {
    fn from(plane: &'a mut Buffer2<f32>) -> Self {
        Self {
            width: plane.width(),
            pixels: plane.pixels_mut(),
        }
    }
}
