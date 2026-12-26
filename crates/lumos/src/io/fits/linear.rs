//! A [`LinearImage`] as one FITS image HDU, a plane or an RGB cube, and the file that holds it with
//! its flags and flat gain beside it.

use std::io::{Seek, Write};
use std::path::Path;

use arrayvec::ArrayVec;
use common::fs;
use fits_well::header::Header;

use crate::image::cfa::cfa_type::CfaType;
use crate::image::linear_image::LinearImage;
use crate::io::error::WriteError;
use crate::io::fits::frame_file;
use crate::io::fits::lumos_format::LumosFormat;
use crate::io::fits::metadata;
use crate::io::fits::metadata::{demosaic_keywords, domain_keywords};
use crate::io::fits::plane_hdu::{FloatPlanes, PlaneHdu};

/// 2: the scale stated in `LUMSCALE` beside `BSCALE`, which another program may rewrite, and the
/// demosaic with its mosaic's noise. 1: the samples normalized with the domain's scale as `BSCALE`,
/// an RGB image as a cube of three planes, `NO_DATA` as NaN in every channel.
pub(crate) const LINEAR_FITS_FORMAT: LumosFormat = LumosFormat {
    name: "LINIMAGE",
    version: 2,
};

/// The HDU of `linear`, the `cfa_type` mosaic when it is a stack of undemosaiced sensor frames:
/// its channels, `NO_DATA` as NaN in every one, as the CFA writer backs one out.
pub(crate) fn hdu(
    linear: &LinearImage,
    cfa_type: Option<CfaType>,
) -> Result<PlaneHdu<FloatPlanes<'_>>, WriteError> {
    let mut header = Header::new();
    LINEAR_FITS_FORMAT.stamp(&mut header)?;
    metadata::write_image(&mut header, &linear.metadata, None)?;
    demosaic_keywords::write(&mut header, &linear.metadata.derived)?;
    metadata::write_row_order(&mut header, &linear.metadata)?;
    if let Some(cfa_type) = cfa_type {
        metadata::write_cfa(&mut header, &linear.metadata, cfa_type, linear.height())?;
    }
    let mut shape: ArrayVec<usize, 3> = [linear.width(), linear.height()].into_iter().collect();
    if linear.is_rgb() {
        shape.push(linear.channel_count());
    }
    Ok(PlaneHdu {
        header,
        shape,
        scaling: domain_keywords::scaling(&linear.metadata),
        source: FloatPlanes::blanking(
            (0..linear.channel_count())
                .map(|channel| linear.channel(channel).pixels())
                .collect(),
            linear.flags(),
        ),
    })
}

/// Write `image` to `path` as a checksummed floating-point FITS file — see [`write`](fn@write).
pub(crate) fn save(path: &Path, image: &LinearImage) -> Result<(), WriteError> {
    fs::publish(path, fs::PublicationMode::Durable, |file| {
        write(image, file)
    })
}

/// Write `image` to `out` as a checksummed floating-point FITS file: the primary HDU, then its
/// flags and its flat gain when it has them.
pub(crate) fn write(image: &LinearImage, out: impl Write + Seek) -> Result<(), WriteError> {
    let primary = hdu(image, None)?;
    frame_file::write(&primary, image, out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use common::{Buffer2, USize2};
    use fits_well::FitsReader;
    use fits_well::header::Header;
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::cfa_type::CfaType;
    use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::image::linear_image::LinearImage;
    use crate::image::metadata::derived_facts::Edit;
    use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
    use crate::internals::cfa::make_cfa;
    use crate::internals::fits::{fits_refusal, load_cfa, load_linear, rewritten_fits};
    use crate::io::fits::error::FitsRefusal;
    use crate::io::fits::{cfa, linear};
    use crate::io::load_ctx::LoadCtx;

    fn written(image: &LinearImage) -> Vec<u8> {
        let mut file = Cursor::new(Vec::new());
        linear::write(image, &mut file).unwrap();
        file.into_inner()
    }

    /// An image a curve mapped states no scale: no `LUMSCALE`, `LUMSORIG`, `BUNIT` or `EGAIN` goes out,
    /// and its samples come back as they are, a unit of them worth nothing known.
    #[test]
    fn an_image_of_no_scale_states_none() {
        let mut image = LinearImage::from(imaginarium::PlanarImage::new_mono(Buffer2::new(
            (1, 1),
            vec![0.0],
        )));
        image.metadata.header.egain = Some(2.0);
        image.metadata.derived.set_domain(Some(SampleDomain {
            scale: 65_535.0,
            origin: ScaleOrigin::Declared,
            pedestal: Pedestal::Removed,
            unit: Some("ADU".to_owned()),
        }));
        image.channel_mut(0, Edit::Rescales).fill(0.25);
        let file = written(&image);
        let reader = FitsReader::from_bytes(&file).unwrap();
        let header = &reader.hdus()[0].header;
        for keyword in ["LUMSCALE", "LUMSORIG", "LUMPED", "BUNIT", "EGAIN"] {
            assert!(!header.contains(keyword).unwrap(), "{keyword}");
        }
        let loaded = load_linear(&file, &LoadCtx::default()).unwrap();
        assert_eq!(loaded.channel(0).pixels(), [0.25]);
        assert_eq!(
            loaded.metadata.derived.domain(),
            Some(&SampleDomain {
                scale: 1.0,
                origin: ScaleOrigin::Assumed,
                pedestal: Pedestal::Unknown,
                unit: None,
            })
        );
    }

    /// An RGB image keeps its camera's white balance.
    #[test]
    fn an_rgb_image_keeps_its_white_balance() {
        let desc = PlanarDesc::new((1, 1), ChannelLayout::Rgb);
        let mut image = LinearImage::from_interleaved(desc, vec![0.25, 0.5, 0.75]);
        let balance = Some([2.0, 1.0, 1.5, 1.0]);
        image.metadata.header.camera_white_balance = balance;
        let loaded = load_linear(&written(&image), &LoadCtx::default()).unwrap();
        assert_eq!(loaded.metadata.header.camera_white_balance, balance);
    }

    /// A frame lumos demosaiced comes back as one, with the noise its mosaic was measured to hold. A
    /// noise stated in part, a share past the whole and a demosaic of no name are refused.
    #[test]
    fn a_demosaiced_frame_keeps_its_demosaic_and_its_mosaics_noise() {
        let size = USize2::new(8, 8);
        let samples = (0..64).map(|idx| (idx * 37 % 64) as f32 / 256.0).collect();
        let mosaic = make_cfa(
            size,
            samples,
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
        );
        // A frame read from a file, as one made in code has no provenance to name a demosaic in.
        let mut file = Cursor::new(Vec::new());
        cfa::write(&mosaic, &mut file).unwrap();
        let ctx = LoadCtx::default();
        let image = load_cfa(file.get_ref(), &ctx)
            .unwrap()
            .demosaic_measured(MarkesteijnPasses::One);
        let noise = image.metadata.derived.mosaic_noise();
        assert!(noise.is_some());
        assert!(image.metadata.derived.is_demosaiced());

        let file = written(&image);
        let loaded = load_linear(&file, &ctx).unwrap();
        assert_eq!(loaded.metadata.derived.mosaic_noise(), noise);
        assert_eq!(
            loaded.metadata.derived.provenance().unwrap().demosaic,
            image.metadata.derived.provenance().unwrap().demosaic
        );

        let refused = |edit: &dyn Fn(&mut Header)| {
            let edited = rewritten_fits(&file, |_, header, _| {
                edit(header);
                true
            });
            fits_refusal(load_linear(&edited, &ctx).unwrap_err())
        };
        let out_of_range = |keyword: &str| FitsRefusal::KeywordOutOfRange {
            keyword: keyword.to_owned(),
        };
        assert_eq!(
            refused(&|header| {
                header.remove("LUMMNS2").unwrap();
            }),
            FitsRefusal::MissingKeyword {
                keyword: "LUMMNS2".to_owned()
            }
        );
        assert_eq!(
            refused(&|header| {
                header.set("LUMMNP3", 1.5).unwrap();
            }),
            out_of_range("LUMMNP3")
        );
        assert_eq!(
            refused(&|header| {
                header.set("LUMDEMOS", "VNG").unwrap();
            }),
            out_of_range("LUMDEMOS")
        );
    }
}
