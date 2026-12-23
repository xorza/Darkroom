//! Tests that read the calibration image set rather than synthetic pixels, kept apart so the
//! decoder-facing imports they need are gated once, at the module.

use common::internals;

use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::internals::real_data::raw_frames;
use crate::io::decoder::Decoder;
use crate::io::decoder::cfa_decoder::CfaDecoder;
use crate::io::load_ctx::LoadCtx;
use crate::io::raster;

/// The first RAW light loads through the CFA entry point at the size its header declares, and
/// demosaics to three channels of that size.
#[test]
fn the_first_raw_light_loads_at_its_declared_size_and_demosaics() {
    let path = &raw_frames("Lights")[0];
    let ctx = LoadCtx::default();
    let declared = CfaDecoder::peek(path, &ctx).unwrap().info.desc;
    let cfa = ctx.cfa(path).unwrap();
    assert_eq!(cfa.data().size(), declared.size());
    let image = cfa.demosaic_measured(MarkesteijnPasses::One);
    assert_eq!(image.desc().size(), declared.size());
    assert_eq!(image.channel_count(), 3);

    if let Some(path) = internals::debug_output_path("light_from_raw.tiff") {
        raster::write_image(&path, &imaginarium::InterleavedImage::from(image)).unwrap();
    }
}
