//! [`GatedProduct`]: a drizzle's planes as a stack product, the pixels too little landed on filled.

use arrayvec::ArrayVec;
use common::{Buffer2, par};
use imaginarium::PlanarImage;
use rayon::prelude::*;

use crate::bit_buffer2::BitBuffer2;
use crate::drizzle::accumulator::output_sums::DrizzledPlanes;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::frame::sealed::Planes;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image::quality_map::QualityMap;
use crate::stack_product::coverage::Coverage;
use crate::stack_product::quality_planes::QualityPlanes;
use crate::stack_product::run_report::RunReport;
use crate::stack_product::weight_plane::{WeightKind, WeightPlane};
use crate::stack_product::{PixelQuality, StackProduct};

#[derive(Debug)]
pub(super) struct GatedProduct<'a> {
    pub(super) geometry: DrizzleGeometry,
    pub(super) config: &'a DrizzleConfig,
    pub(super) planes: QualityPlanes,
    pub(super) weight_kind: WeightKind,
}

impl GatedProduct<'_> {
    /// `planes` as a product, with no metadata and an empty report: a pixel whose weight is below
    /// the config's share of its channel's deepest is held at the fill value.
    pub(super) fn of(self, planes: DrizzledPlanes) -> StackProduct {
        let Self {
            geometry: DrizzleGeometry {
                output, deposit, ..
            },
            config,
            planes: asked,
            weight_kind,
        } = self;
        let DrizzledPlanes {
            pixels,
            weight,
            inverse_variance,
            dispersion,
            coverage,
            flags,
        } = planes;
        // Floored at the smallest positive float, so "reached at all" and "reached enough" are one
        // comparison. A mosaic's green photosites outnumber its red and blue ones, so each channel
        // has its own depth.
        let thresholds: ArrayVec<f32, 3> = weight
            .iter()
            .map(|weight| {
                let deepest = weight.pixels().iter().copied().fold(0.0f32, f32::max);
                (config.min_weight_fraction * deepest).max(f32::MIN_POSITIVE)
            })
            .collect();
        let thin = |channel: usize, idx: usize| weight[channel][idx] < thresholds[channel];
        // A frame's pixel reaches every channel at once, so its channels fill together.
        let empty: ArrayVec<BitBuffer2, 3> = (0..deposit.coverage_planes())
            .map(|plane| {
                let mut empty = BitBuffer2::new_default(output.size());
                match deposit {
                    Deposit::Channels(_) => empty.fill_from_predicate(|idx| {
                        (0..output.channel_count()).any(|channel| thin(channel, idx))
                    }),
                    Deposit::Mosaic(_) => empty.fill_from_predicate(|idx| thin(plane, idx)),
                }
                empty
            })
            .collect();

        let mut image =
            LinearImage::from_planar_channels(output, pixels.into_iter().map(Buffer2::into_vec));
        image.set_flags(flags);
        let mut product = StackProduct {
            image,
            coverage: coverage.map(|planes| Coverage::PerPixel(map_of(planes))),
            weight: asked.weight.then(|| WeightPlane {
                map: map_of(weight),
                kind: weight_kind,
            }),
            inverse_variance: inverse_variance.map(map_of),
            dispersion: dispersion.map(map_of),
            cfa_type: None,
            report: RunReport::default(),
        };
        fill_where(
            &mut product,
            |channel, idx| empty[channel.min(empty.len() - 1)].get(idx),
            config.fill_value,
        );
        product
    }
}

/// Hold every pixel of each channel of `product` that `empty(channel, idx)` names at `fill_value`,
/// and each quality plane there at [`PixelQuality::UNMEASURED`]. A plane every channel shares holds
/// none only where no channel does. A pixel with any channel filled is flagged
/// [`QualityFlags::NO_DATA`], as the combine flags one any channel of which no frame reached (see
/// [`PixelFlags`](crate::image::flags::pixel_flags::PixelFlags)); one with every channel filled
/// keeps no [`QualityFlags::RESAMPLE_CARRIED`] flag, which bounded a value it no longer holds.
fn fill_where(
    product: &mut StackProduct,
    empty: impl Fn(usize, usize) -> bool + Sync,
    fill_value: f32,
) {
    let StackProduct {
        image,
        coverage,
        weight,
        inverse_variance,
        dispersion,
        ..
    } = product;
    let channels = image.channel_count();
    let filled = |idx: usize| (0..channels).any(|channel| empty(channel, idx));
    let all_filled = |idx: usize| (0..channels).all(|channel| empty(channel, idx));
    let fill = |plane: &mut [f32], channel: Option<usize>, value: f32| {
        par::iter_mut(plane).enumerate().for_each(|(idx, sample)| {
            if channel.map_or_else(|| all_filled(idx), |channel| empty(channel, idx)) {
                *sample = value;
            }
        });
    };
    for channel in 0..channels {
        fill(
            &mut image.channel_mut(channel, Edit::KeepsScale),
            Some(channel),
            fill_value,
        );
    }
    let coverage = coverage.as_mut().map(|coverage| match coverage {
        Coverage::PerPixel(map) => map,
        Coverage::Full => unreachable!("a drizzle counts what reached each pixel"),
    });
    let unmeasured = PixelQuality::UNMEASURED;
    let maps = [
        (coverage, unmeasured.coverage),
        (
            weight.as_mut().map(|weight| &mut weight.map),
            unmeasured.weight,
        ),
        (inverse_variance.as_mut(), unmeasured.inverse_variance),
        (dispersion.as_mut(), unmeasured.dispersion),
    ];
    for (map, value) in maps {
        match map {
            Some(QualityMap::Shared(plane)) => fill(plane.pixels_mut(), None, value),
            Some(QualityMap::PerChannel(planes)) => {
                for (channel, plane) in planes.iter_mut().enumerate() {
                    fill(plane.pixels_mut(), Some(channel), value);
                }
            }
            None => {}
        }
    }
    image.add_flags_where(QualityFlags::NO_DATA, filled);
    if let Some(mut flags) = image.take_flags() {
        flags.clear_where(QualityFlags::RESAMPLE_CARRIED, all_filled);
        image.set_flags(Some(flags));
    }
}

fn map_of(planes: ArrayVec<Buffer2<f32>, 3>) -> QualityMap {
    QualityMap::from(PlanarImage::from_planes(planes, ()))
}

#[cfg(test)]
mod tests {
    use common::Buffer2;
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::drizzle::gated_product;
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::image::linear_image::LinearImage;
    use crate::image::quality_map::QualityMap;
    use crate::stack_product::StackProduct;
    use crate::stack_product::coverage::Coverage;
    use crate::stack_product::run_report::RunReport;
    use crate::stack_product::weight_plane::{WeightKind, WeightPlane};

    /// A 2×1 RGB product whose channel `c` holds `2c` and `2c + 1`, each pixel flagged `flags`.
    fn product(flags: QualityFlags) -> StackProduct {
        let desc = PlanarDesc::new((2, 1), ChannelLayout::Rgb);
        let mut image = LinearImage::from_planar_channels(
            desc,
            [0.0, 2.0, 4.0].map(|first| vec![first, first + 1.0]),
        );
        image.set_flags(PixelFlags::from_fn(desc.size(), |_| flags));
        StackProduct {
            image,
            coverage: None,
            weight: None,
            inverse_variance: None,
            dispersion: None,
            cfa_type: None,
            report: RunReport::default(),
        }
    }

    /// Of a product whose pixel 1 is empty in every channel and pixel 0 in channel 0 alone, the
    /// image reads the fill value at each empty sample, the per-channel planes 0 or NaN there, the
    /// shared coverage only at pixel 1, and both pixels are flagged `NO_DATA`. A pixel empty in one
    /// channel is flagged and its neighbour is not.
    #[test]
    fn filling_holds_each_plane_at_its_empty_value() {
        let measured =
            || QualityMap::PerChannel([0, 1, 2].map(|_| Buffer2::new((2, 1), vec![5.0; 2])));
        let mut filled = StackProduct {
            coverage: Some(Coverage::PerPixel(QualityMap::Shared(Buffer2::new(
                (2, 1),
                vec![1.0; 2],
            )))),
            weight: Some(WeightPlane {
                map: measured(),
                kind: WeightKind::Count,
            }),
            inverse_variance: Some(measured()),
            dispersion: Some(measured()),
            ..product(QualityFlags::default())
        };
        gated_product::fill_where(&mut filled, |channel, idx| idx == 1 || channel == 0, -1.0);

        assert_eq!(filled.image.channel(0).pixels(), &[-1.0, -1.0]);
        assert_eq!(filled.image.channel(1).pixels(), &[2.0, -1.0]);
        let plane =
            |map: Option<&QualityMap>, channel| map.unwrap().channel(channel).pixels().to_vec();
        for channel in 0..3 {
            let kept = if channel == 0 { None } else { Some(5.0) };
            let expect = |empty: f32| [kept.unwrap_or(empty), empty];
            assert_eq!(
                plane(filled.weight.as_ref().map(|weight| &weight.map), channel),
                expect(0.0)
            );
            assert_eq!(
                plane(filled.inverse_variance.as_ref(), channel),
                expect(0.0)
            );
            let dispersion = plane(filled.dispersion.as_ref(), channel);
            assert_eq!(dispersion[0].is_nan(), channel == 0, "channel {channel}");
            assert!(dispersion[1].is_nan(), "channel {channel}");
        }
        let coverage = filled.coverage.as_ref().unwrap().per_pixel().unwrap();
        assert_eq!(coverage.channel(0).pixels(), &[1.0, 0.0]);
        let no_data = QualityFlags::NO_DATA.byte();
        assert_eq!(filled.image.flags().unwrap().bytes(), &[no_data, no_data]);

        let mut one_pixel = product(QualityFlags::default());
        gated_product::fill_where(
            &mut one_pixel,
            |channel, idx| idx == 1 && channel == 2,
            -1.0,
        );
        assert_eq!(one_pixel.image.flags().unwrap().bytes(), &[0, no_data]);
    }

    /// Of two saturated pixels, 2, the one filled in channel 0 alone still holds saturated samples
    /// in the others, `SATURATED | NO_DATA` = 3, and the one filled in every channel holds none, 1.
    #[test]
    fn a_pixel_filled_in_every_channel_is_bounded_by_nothing() {
        let mut filled = product(QualityFlags::SATURATED);
        gated_product::fill_where(&mut filled, |channel, idx| idx == 1 || channel == 0, 0.0);
        let flags = filled.image.flags().unwrap();
        assert_eq!(flags.bytes(), &[3, 1]);
        assert_eq!(flags.count(QualityFlags::SATURATED), 1);
        assert_eq!(flags.count(QualityFlags::NO_DATA), 2);
    }
}
