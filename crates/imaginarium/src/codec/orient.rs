//! [`oriented`]: a decoded image turned the way its file says it is seen.

use image::metadata::Orientation;

use common::USize2;

use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;

/// The side of the square of pixels a quarter turn moves at a time, so both the rows it reads and
/// the columns it writes stay in the cache.
const TURN_BLOCK: usize = 64;

/// `image` as `orientation` shows it: a flip or a half turn in place, a quarter turn in a second
/// buffer.
pub(super) fn oriented(image: InterleavedImage, orientation: Orientation) -> InterleavedImage {
    match image.desc().color_format().byte_len() {
        1 => turned::<1>(image, orientation),
        2 => turned::<2>(image, orientation),
        3 => turned::<3>(image, orientation),
        4 => turned::<4>(image, orientation),
        6 => turned::<6>(image, orientation),
        8 => turned::<8>(image, orientation),
        12 => turned::<12>(image, orientation),
        16 => turned::<16>(image, orientation),
        byte_len => unreachable!("no color format has a pixel of {byte_len} bytes"),
    }
}

fn turned<const N: usize>(
    mut image: InterleavedImage,
    orientation: Orientation,
) -> InterleavedImage {
    let USize2 { width, height } = image.desc().size();
    let (pixels, _) = image.bytes_mut().as_chunks_mut::<N>();
    match orientation {
        Orientation::NoTransforms => {}
        Orientation::FlipHorizontal => pixels
            .chunks_exact_mut(width)
            .for_each(<[[u8; N]]>::reverse),
        Orientation::Rotate180 => pixels.reverse(),
        Orientation::FlipVertical => {
            let (top, rest) = pixels.split_at_mut(height / 2 * width);
            for (above, below) in top
                .chunks_exact_mut(width)
                .zip(rest.rchunks_exact_mut(width))
            {
                above.swap_with_slice(below);
            }
        }
        Orientation::Rotate90 => return quarter_turn::<N>(&image, |x, y| [height - 1 - y, x]),
        Orientation::Rotate270 => return quarter_turn::<N>(&image, |x, y| [y, width - 1 - x]),
        Orientation::Rotate90FlipH => return quarter_turn::<N>(&image, |x, y| [y, x]),
        Orientation::Rotate270FlipH => {
            return quarter_turn::<N>(&image, |x, y| [height - 1 - y, width - 1 - x]);
        }
    }
    image
}

/// `image` with its sides swapped, the pixel at `x, y` moved to the column and row `place` gives.
fn quarter_turn<const N: usize>(
    image: &InterleavedImage,
    place: impl Fn(usize, usize) -> [usize; 2],
) -> InterleavedImage {
    let desc = image.desc();
    let USize2 { width, height } = desc.size();
    let turned = InterleavedDesc::new(USize2::new(height, width), desc.color_format());
    let mut out = InterleavedImage::new_zeroed(turned);
    let (from, _) = image.bytes().as_chunks::<N>();
    let (to, _) = out.bytes_mut().as_chunks_mut::<N>();
    for top in (0..height).step_by(TURN_BLOCK) {
        for left in (0..width).step_by(TURN_BLOCK) {
            for y in top..height.min(top + TURN_BLOCK) {
                for x in left..width.min(left + TURN_BLOCK) {
                    let [column, row] = place(x, y);
                    to[row * height + column] = from[y * width + x];
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use image::metadata::Orientation;

    use crate::codec::orient::{TURN_BLOCK, oriented};
    use crate::color::color_format::ColorFormat;
    use crate::test_internals::create_test_image;

    /// Every format, over an image past one block and of odd sides: a turn and its opposite, or a
    /// flip twice, give the image back, and the four quarter turns swap its sides.
    #[test]
    fn a_turn_and_its_opposite_give_the_image_back() {
        let size = USize2::new(TURN_BLOCK + 5, 2 * TURN_BLOCK + 1);
        for format in ColorFormat::ALL {
            let image = create_test_image(format, size, 1);
            for (turn, back, swaps) in [
                (Orientation::NoTransforms, Orientation::NoTransforms, false),
                (
                    Orientation::FlipHorizontal,
                    Orientation::FlipHorizontal,
                    false,
                ),
                (Orientation::FlipVertical, Orientation::FlipVertical, false),
                (Orientation::Rotate180, Orientation::Rotate180, false),
                (Orientation::Rotate90, Orientation::Rotate270, true),
                (Orientation::Rotate270, Orientation::Rotate90, true),
                (Orientation::Rotate90FlipH, Orientation::Rotate90FlipH, true),
                (
                    Orientation::Rotate270FlipH,
                    Orientation::Rotate270FlipH,
                    true,
                ),
            ] {
                let turned = oriented(image.clone(), turn);
                let shown = if swaps {
                    USize2::new(size.height, size.width)
                } else {
                    size
                };
                assert_eq!(turned.desc().size(), shown, "{format} {turn:?}");
                if turn != Orientation::NoTransforms {
                    assert_ne!(turned.bytes(), image.bytes(), "{format} {turn:?}");
                }
                assert_eq!(
                    oriented(turned, back).bytes(),
                    image.bytes(),
                    "{format} {turn:?}"
                );
            }
        }
    }
}
