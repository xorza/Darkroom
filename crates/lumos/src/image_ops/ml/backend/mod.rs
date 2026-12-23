//! Shared `ort` (ONNX Runtime) backend for the display-domain ML filters: a caller-loaded
//! `512×512×3` NHWC [`OnnxModel`], run over an image in overlapping 512×512 tiles, blended by a Hann
//! window. Used by [`remove_stars`](crate::image_ops::ml::remove_stars) and
//! [`ml_denoise`](crate::image_ops::ml::ml_denoise).
//!
//! The tile loop is **sequential** and lets ONNX Runtime use its default (all-core) intra-op
//! threading. These nets are memory-bandwidth-bound (~125 MB of weights streamed per tile), so
//! running tiles concurrently (one `Session` per worker) was measured slower *and* exhausted RAM.
//! A full 24 MP frame takes ~60 s on a 10-core machine.

use std::f64::consts;
use std::path::Path;

use common::{CancelToken, Libm, fs};
use imaginarium::PlanarDesc;
use ort::session::Session;
use ort::value::TensorRef;

use crate::config_field::ConfigField;
use crate::error::{Cancelled, InvalidConfigField};
use crate::image::linear_image::LinearImage;
use crate::image_ops::error::MlError;
use glam::USizeVec2;

pub(crate) const WINDOW: usize = 512;
/// The widest stride at which every pixel, but those along the frame's own border, lies 64 px or
/// more inside some tile. Wider, a band between tiles takes its value only from their edges, where
/// the model sees least of what surrounds a pixel.
const MAX_STRIDE: usize = WINDOW - 2 * 64;

/// A loaded ONNX model of the shape these filters run: one NHWC `[1, 512, 512, 3]` tile in `[0, 1]`
/// in, one out. lumos ships **no model**: the caller loads a legally obtained `.onnx` once, at its
/// own edge.
#[derive(Debug)]
pub struct OnnxModel {
    session: Session,
    /// Tile stride in px (overlap = 512 − stride), in `1..=384`: a wider stride would leave bands
    /// that only the edges of tiles cover.
    pub stride: usize,
}

impl OnnxModel {
    pub const DEFAULT_STRIDE: usize = 256;

    /// The model at `path`, run at [`Self::DEFAULT_STRIDE`], its weights read now (about 125 MB for
    /// the nets these filters run).
    ///
    /// # Errors
    /// [`MlError::Read`] when the file cannot be read; [`MlError::Model`] when ONNX Runtime cannot
    /// start or parse the model.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, MlError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|source| MlError::Read {
            path: path.to_owned(),
            source,
        })?;
        let session = Session::builder()?.commit_from_memory(&bytes)?;
        Ok(Self {
            session,
            stride: Self::DEFAULT_STRIDE,
        })
    }

    /// The model over `image` in 512² tiles, blended into `image`'s planes, until `cancel` is
    /// set: see [`run_tiles`].
    pub(crate) fn run(
        &mut self,
        image: &mut LinearImage,
        cancel: &CancelToken,
    ) -> Result<(), MlError> {
        run_tiles(
            Planes::InPlace(image),
            self.stride,
            cancel,
            |input, output| self.infer(input, output),
        )
    }

    /// [`Self::run`] over `input`, written into `output`'s planes.
    pub(crate) fn run_into(
        &mut self,
        input: &LinearImage,
        output: &mut LinearImage,
        cancel: &CancelToken,
    ) -> Result<(), MlError> {
        debug_assert_eq!(output.desc(), input.desc());
        run_tiles(
            Planes::Apart { input, output },
            self.stride,
            cancel,
            |input, output| self.infer(input, output),
        )
    }

    fn infer(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), MlError> {
        let tensor = TensorRef::from_array_view(([1usize, WINDOW, WINDOW, 3], input))?;
        let outputs = self.session.run(ort::inputs![tensor])?;
        let (_shape, tile) = outputs[0].try_extract_tensor::<f32>()?;
        if tile.len() != output.len() {
            return Err(MlError::OutputLen { len: tile.len() });
        }
        output.copy_from_slice(tile);
        Ok(())
    }
}

/// Where a run reads its tiles and writes its blend: one image's planes read and then
/// overwritten, or another image's planes of the input's dimensions.
#[derive(Debug)]
enum Planes<'a> {
    InPlace(&'a mut LinearImage),
    Apart {
        input: &'a LinearImage,
        output: &'a mut LinearImage,
    },
}

impl Planes<'_> {
    const fn input(&self) -> &LinearImage {
        match self {
            Self::InPlace(image) => image,
            Self::Apart { input, .. } => input,
        }
    }

    const fn output(&mut self) -> &mut LinearImage {
        match self {
            Self::InPlace(image) => image,
            Self::Apart { output, .. } => output,
        }
    }
}

/// Run `infer` over `planes`' input in 512² tiles at `stride` (NHWC `[0,1]` in, NHWC out),
/// blending the overlaps into its output's planes; metadata and flags stay. Mono is replicated to
/// RGB for the model, then averaged back. Expects a display-domain `[0, 1]` master.
///
/// Tiles run a row at a time, and every row above the next tile row's start is then final, so the
/// blend gathers in a band of [`WINDOW`] rows and writes each final row as the tile row ends,
/// which an image read in place allows too. One input and one output buffer serve every tile.
///
/// `cancel` is polled before each tile, the unit ONNX Runtime runs without a return: about 0.17 s
/// on a 10-core machine (60 s over the 23 × 15 tiles of a 6000 × 4000 frame at the default
/// stride).
///
/// # Errors
/// [`MlError::Config`] for a stride that leaves pixels only on the edges of tiles, refused
/// before any tile runs; [`MlError::TooSmall`] for an image smaller than a tile;
/// [`MlError::Cancelled`] once `cancel` is set, the output's planes then partly written; and what
/// `infer` returns.
fn run_tiles(
    mut planes: Planes<'_>,
    stride: usize,
    cancel: &CancelToken,
    mut infer: impl FnMut(&[f32], &mut [f32]) -> Result<(), MlError>,
) -> Result<(), MlError> {
    validate_stride(stride)?;
    let desc = planes.input().desc();
    let size = desc.size();
    if size.width < WINDOW || size.height < WINDOW {
        return Err(MlError::TooSmall(size));
    }
    let mut blend = TileBlend::new(desc);
    let mut input = vec![0.0f32; WINDOW * WINDOW * 3];
    let mut output = vec![0.0f32; WINDOW * WINDOW * 3];
    let xs = tile_starts(size.width, stride);
    let ys = tile_starts(size.height, stride);
    for (row, &ty) in ys.iter().enumerate() {
        for &tx in &xs {
            Cancelled::check(cancel)?;
            let tile = USizeVec2::new(tx, ty);
            fill_tile_input(planes.input(), tile, &mut input);
            infer(&input, &mut output)?;
            blend.add(&output, tile);
        }
        let final_rows = ys.get(row + 1).copied().unwrap_or(size.height);
        blend.write_rows(planes.output(), final_rows);
    }
    Ok(())
}

fn validate_stride(stride: usize) -> Result<(), InvalidConfigField> {
    ConfigField::count("ML tile stride", stride)
        .must_be("between 1 and 384", (1..=MAX_STRIDE).contains(&stride))
}

/// Tile origins covering `dim` with 512-px windows at `stride`, the last one flush to the edge.
/// Only the first window that reaches the edge is clamped, so no origin repeats.
fn tile_starts(dim: usize, stride: usize) -> Vec<usize> {
    let mut v = Vec::new();
    let mut x = 0;
    loop {
        v.push(x.min(dim - WINDOW));
        if x + WINDOW >= dim {
            break;
        }
        x += stride;
    }
    v
}

/// Fill the reused NHWC `[1,512,512,3]` `input` buffer from the tile at `(tx, ty)`, clamped to
/// `[0,1]`. Mono replicates to R=G=B.
fn fill_tile_input(planar: &LinearImage, tile: USizeVec2, input: &mut [f32]) {
    let w = planar.width();
    let chans: [&[f32]; 3] = if planar.is_rgb() {
        [
            planar.channel(0).pixels(),
            planar.channel(1).pixels(),
            planar.channel(2).pixels(),
        ]
    } else {
        let c = planar.channel(0).pixels();
        [c, c, c]
    };
    for hh in 0..WINDOW {
        let row = (tile.y + hh) * w + tile.x;
        for ww in 0..WINDOW {
            let src = row + ww;
            let dst = (hh * WINDOW + ww) * 3;
            for c in 0..3 {
                input[dst + c] = chans[c][src].clamp(0.0, 1.0);
            }
        }
    }
}

/// The weight of each of a tile's positions along one axis: the Hann window
/// `sin²(π(i + ½)/WINDOW)`, as a net's error falls with the distance from the tile's edge all the
/// way in. Refused: the tile's centre alone, as StarNet and GraXpert keep it, which drops the
/// second look an overlap gives. No weight is 0, the least about 1e-5, so a border pixel only one
/// tile covers keeps its value.
fn hann_window() -> Vec<f32> {
    (0..WINDOW)
        .map(|i| {
            let sin = (consts::PI * (i as f64 + 0.5) / WINDOW as f64).libm_sin();
            (sin * sin) as f32
        })
        .collect()
}

/// The model's tiles over a band of [`WINDOW`] rows of a frame, each pixel weighted by its place in
/// its tile: the weighted sum of each output channel and the sum of the weights, row `y` in band row
/// `y mod WINDOW`. The rows a tile row spans are `WINDOW` consecutive ones, so none shares a band
/// row; a row is normalized into the frame's planes and cleared once final.
#[derive(Debug)]
struct TileBlend {
    desc: PlanarDesc,
    /// [`hann_window`], along both axes.
    window: Vec<f32>,
    channels: [Vec<f32>; 3],
    weight: Vec<f32>,
    /// The frame rows written so far: every row above this one.
    written: usize,
}

impl TileBlend {
    fn new(desc: PlanarDesc) -> Self {
        let band = WINDOW * desc.width();
        Self {
            desc,
            window: hann_window(),
            channels: [vec![0.0f32; band], vec![0.0; band], vec![0.0; band]],
            weight: vec![0.0f32; band],
            written: 0,
        }
    }

    fn add(&mut self, out: &[f32], tile: USizeVec2) {
        let width = self.desc.width();
        for hh in 0..WINDOW {
            let fy = self.window[hh];
            let row = (tile.y + hh) % WINDOW * width + tile.x;
            for ww in 0..WINDOW {
                let fw = self.window[ww] * fy;
                let idx = row + ww;
                let s = (hh * WINDOW + ww) * 3;
                for c in 0..3 {
                    self.channels[c][idx] += out[s + c] * fw;
                }
                self.weight[idx] += fw;
            }
        }
    }

    /// Write the normalized blend of every row above `end` not yet written over `image`'s rows
    /// and clear their band rows. A mono frame takes the mean of the model's three channels.
    fn write_rows(&mut self, image: &mut LinearImage, end: usize) {
        let Self {
            desc,
            channels,
            weight,
            written,
            ..
        } = self;
        debug_assert_eq!(image.desc(), *desc);
        let width = desc.width();
        for y in *written..end {
            let band = y % WINDOW * width..(y % WINDOW + 1) * width;
            let weight = &mut weight[band.clone()];
            if desc.is_rgb() {
                for (c, channel) in channels.iter_mut().enumerate() {
                    let sums = &mut channel[band.clone()];
                    let row = image.channel_mut(c).row_mut(y);
                    for ((out, &sum), &wt) in row.iter_mut().zip(&*sums).zip(&*weight) {
                        *out = (sum / wt).clamp(0.0, 1.0);
                    }
                    sums.fill(0.0);
                }
            } else {
                let [red, green, blue] = channels
                    .each_mut()
                    .map(|channel| &mut channel[band.clone()]);
                let row = image.channel_mut(0).row_mut(y);
                for (i, out) in row.iter_mut().enumerate() {
                    *out = ((red[i] + green[i] + blue[i]) / (3.0 * weight[i])).clamp(0.0, 1.0);
                }
                for sums in [red, green, blue] {
                    sums.fill(0.0);
                }
            }
            weight.fill(0.0);
        }
        *written = end;
    }
}

#[cfg(test)]
mod tests;
