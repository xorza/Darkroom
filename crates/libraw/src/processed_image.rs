//! [`ProcessedImage`]: an image LibRaw's own processing made.

use std::marker::PhantomData;
use std::ptr::NonNull;
use std::{fmt, slice};

use common::USize2;

use crate::error::LibrawError;
use crate::libraw::Libraw;
use crate::sys;

/// An image LibRaw's own processing made, freed when dropped. It borrows the [`Libraw`] that made
/// it, which LibRaw requires to outlive it.
pub struct ProcessedImage<'a> {
    pub(crate) image: NonNull<sys::libraw_processed_image_t>,
    pub(crate) _libraw: PhantomData<&'a mut Libraw>,
}

/// A [`ProcessedImage`]'s samples, interleaved by color, and the shape they fill.
#[derive(Debug)]
pub struct ProcessedSamples<'a> {
    pub samples: &'a [u16],
    pub size: USize2,
    pub colors: usize,
}

impl ProcessedImage<'_> {
    /// The samples, checked against the shape LibRaw states and the bytes it allocated: pixels of
    /// 16-bit samples, as the processing was asked for.
    ///
    /// # Errors
    ///
    /// [`LibrawError::ProcessedShape`] for no pixels or samples of other than 16 bits,
    /// [`LibrawError::ProcessedSize`] when the image holds fewer bytes than its shape needs.
    pub fn samples(&self) -> Result<ProcessedSamples<'_>, LibrawError> {
        // SAFETY: `image` is LibRaw's live allocation until `drop` frees it.
        let header = unsafe { self.image.as_ref() };
        let len = sample_count(header)?;
        // The samples run past the one-byte `data` field the header declares, so they are reached
        // through a pointer to the allocation rather than a reference to the field.
        #[expect(
            clippy::cast_ptr_alignment,
            reason = "LibRaw aligns its 16-bit samples, as the assert below checks"
        )]
        // SAFETY: `image` is LibRaw's live allocation.
        let data = unsafe { (&raw const (*self.image.as_ptr()).data).cast::<u16>() };
        debug_assert!(data.is_aligned(), "LibRaw aligns its 16-bit samples");
        // SAFETY: LibRaw wrote `data_size` bytes from `data`, which the check above holds to at
        // least `len` samples, and frees them only in `drop`.
        let samples = unsafe { slice::from_raw_parts(data, len) };
        Ok(ProcessedSamples {
            samples,
            size: USize2::new(usize::from(header.width), usize::from(header.height)),
            colors: usize::from(header.colors),
        })
    }
}

/// The samples `header` states, checked against the bytes it states.
fn sample_count(header: &sys::libraw_processed_image_t) -> Result<usize, LibrawError> {
    let (width, height) = (usize::from(header.width), usize::from(header.height));
    let (colors, bits) = (usize::from(header.colors), usize::from(header.bits));
    let shape = LibrawError::ProcessedShape {
        width,
        height,
        colors,
        bits,
    };
    if width == 0 || height == 0 || colors == 0 || bits != 16 {
        return Err(shape);
    }
    let len = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(colors))
        .ok_or(shape)?;
    let expected = len * size_of::<u16>();
    let actual = header.data_size as usize;
    if actual < expected {
        return Err(LibrawError::ProcessedSize { actual, expected });
    }
    Ok(len)
}

impl Drop for ProcessedImage<'_> {
    fn drop(&mut self) {
        // SAFETY: `image` came from `libraw_dcraw_make_mem_image` and is freed once.
        unsafe { sys::libraw_dcraw_clear_mem(self.image.as_ptr()) };
    }
}

impl fmt::Debug for ProcessedImage<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessedImage").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use crate::error::LibrawError;
    use crate::processed_image::sample_count;
    use crate::sys;

    /// 2 × 3 pixels of 3 colors at 16 bits are 18 samples in 36 bytes.
    #[test]
    fn the_samples_stay_inside_the_bytes_libraw_states() {
        let header = |colors, bits, data_size| sys::libraw_processed_image_t {
            type_: sys::LibRaw_image_formats_LIBRAW_IMAGE_BITMAP,
            height: 3,
            width: 2,
            colors,
            bits,
            data_size,
            data: [0],
        };
        assert_eq!(sample_count(&header(3, 16, 36)).unwrap(), 18);
        assert!(matches!(
            sample_count(&header(3, 16, 35)),
            Err(LibrawError::ProcessedSize {
                actual: 35,
                expected: 36
            })
        ));
        for (colors, bits) in [(3, 8), (0, 16)] {
            assert!(matches!(
                sample_count(&header(colors, bits, 36)),
                Err(LibrawError::ProcessedShape { .. })
            ));
        }
    }
}
