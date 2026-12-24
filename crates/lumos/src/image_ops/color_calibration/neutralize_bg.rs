//! [`NeutralizeBg`]: each channel's sky shifted to one level, so the sky is neutral grey.

use crate::bg_mesh::mesh_workspace::{
    DEFAULT_SIGMA_CLIP_MAX_ITERATIONS, MedianFilter, MeshParams, MeshWorkspace,
};
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image::rgb::Rgb;
use crate::image_ops::error::OpError;
use crate::math::statistics;

/// The side in pixels of the tiles the sky is looked for in: far wider than a star, and narrower
/// than the free sky beside an object.
const TILE_SIZE: usize = 128;

/// One tile in this many is taken for sky.
const DARKEST_SHARE: usize = 4;

/// Neutralize the per-channel sky background so it is neutral gray (R=G=B).
///
/// Reads each channel's sky off the image's darkest tiles, then additively shifts every channel to
/// the darkest channel's level: `IN_x = I_x − BI_x + min(BI_R, BI_G, BI_B)`.
/// Linear-domain: run after background extraction and before the stretch. Additive, so it
/// preserves signal above the background (faint pixels may go slightly negative, which the
/// stretch's black point absorbs). No-op on mono.
#[derive(Debug, Clone, Copy, Default)]
pub struct NeutralizeBg;

impl NeutralizeBg {
    /// Neutralize `image`'s background in place. A no-op on mono.
    ///
    /// # Errors
    /// [`OpError::NoData`] when over half of every tile holds a fill.
    pub fn apply(self, image: &mut LinearImage) -> Result<(), OpError> {
        if !image.is_rgb() {
            return Ok(());
        }
        let bg = channel_bgs(image)?;
        let target = bg.r.min(bg.g).min(bg.b);
        let (dr, dg, db) = (target - bg.r, target - bg.g, target - bg.b);
        image.map_rgb(Edit::Shifts, move |px| Rgb {
            r: px.r + dr,
            g: px.g + dg,
            b: px.b + db,
        });
        Ok(())
    }
}

/// The sky of each channel of an RGB image: the median of its level over the darkest quarter of the
/// image's tiles, the same tiles for every channel.
///
/// Refused: each channel's own level over the whole frame. A nebula of one color raises that
/// channel's alone, and the shift then takes the color out of the sky beside it. PixInsight's
/// BackgroundNeutralization has its user mark a free sky for the same reason; the darkest tiles are
/// it, while the frame holds any.
pub(super) fn channel_bgs(image: &LinearImage) -> Result<Rgb, OpError> {
    let fills = image.fills();
    let mut workspace = MeshWorkspace::default();
    let mut tiles: Vec<[f32; 3]> = Vec::new();
    for channel in 0..3 {
        let grid = workspace.measure(
            image.channel(channel),
            fills.as_ref(),
            None,
            MeshParams {
                tile_size: TILE_SIZE,
                sigma_clip_max_iterations: DEFAULT_SIGMA_CLIP_MAX_ITERATIONS,
                median_filter: MedianFilter::Skip,
                noise_floor: 0.0,
            },
        );
        // The channels share the mask, so each measures the same tiles.
        let skies = grid.measured_stats().map(|stats| stats.sky);
        if channel == 0 {
            tiles.extend(skies.map(|sky| [sky, 0.0, 0.0]));
        } else {
            for (tile, sky) in tiles.iter_mut().zip(skies) {
                tile[channel] = sky;
            }
        }
    }
    if tiles.is_empty() {
        return Err(OpError::NoData);
    }
    let darkest = tiles.len().div_ceil(DARKEST_SHARE);
    let level = |tile: &[f32; 3]| tile.iter().sum::<f32>();
    tiles.select_nth_unstable_by(darkest - 1, |a, b| level(a).total_cmp(&level(b)));
    let mut skies = Vec::with_capacity(darkest);
    let mut sky = |channel: usize| {
        skies.clear();
        skies.extend(tiles[..darkest].iter().map(|tile| tile[channel]));
        statistics::median_mut(&mut skies)
    };
    Ok(Rgb {
        r: sky(0),
        g: sky(1),
        b: sky(2),
    })
}
