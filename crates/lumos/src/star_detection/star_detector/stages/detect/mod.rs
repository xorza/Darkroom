//! Detection stage: thresholds the detection plane, labels its connected components and deblends
//! them into the regions measurement reads.

use std::{iter, mem};

use common::par;
use rayon::prelude::*;

use crate::bit_buffer2::BitBuffer2;
use crate::star_detection::deblend::component::Component;
use crate::star_detection::deblend::deblend_buffers::DeblendBuffers;
use crate::star_detection::deblend::deblenders::Deblenders;
use crate::star_detection::deblend::local_maxima::LocalMaximaParams;
use crate::star_detection::deblend::multi_threshold::MultiThresholdParams;
use crate::star_detection::deblend::region::Region;
use crate::star_detection::detection_plane::DetectionPlane;
use crate::star_detection::labeling::LabelMap;
use crate::star_detection::resources::DetectionResources;
use crate::star_detection::star_detection_config::extraction_config::{Deblend, ExtractionConfig};

/// The candidate regions of a detection plane and the counts behind them. The regions' buffer is
/// the detector's, handed back with [`Self::release`].
#[derive(Debug)]
pub(crate) struct Candidates {
    /// Detected regions after filtering.
    pub(crate) regions: Vec<Region>,
    /// Number of pixels above the detection threshold.
    pub(crate) pixels_above_threshold: usize,
    /// Number of connected components found.
    pub(crate) connected_components: usize,
    /// Number of components that were deblended into multiple regions.
    pub(crate) deblended_components: usize,
}

/// The plane a detection runs on, and its pixels with no data, which join no component.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DetectionInput<'a> {
    pub(crate) plane: &'a DetectionPlane,
    pub(crate) no_data: Option<&'a BitBuffer2>,
}

/// A detection plane, and the connected components labelled on its threshold mask.
#[derive(Debug, Clone, Copy)]
struct LabelledPlane<'a> {
    plane: &'a DetectionPlane,
    labels: &'a LabelMap,
}

impl Candidates {
    /// Detect star candidate regions on `plane`: threshold against its own noise, label and deblend
    /// the components, and keep the regions the configuration's size and edge margin allow.
    pub(crate) fn detect(
        input: DetectionInput<'_>,
        config: &ExtractionConfig,
        resources: &mut DetectionResources,
    ) -> Self {
        let DetectionInput { plane, no_data } = input;
        let mut mask = resources.acquire_bit();
        plane.threshold(config.sigma_threshold, &mut mask);
        // A pixel with no data holds a fill, not a measurement, and must not join a component.
        if let Some(no_data) = no_data {
            mask.and_not(no_data);
        }
        let pixels_above_threshold = mask.count_ones();

        let mut regions = mem::take(&mut resources.regions);
        regions.clear();
        let label_map = resources.labeler.label(&mask, config.connectivity);
        let connected_components = label_map.label_count();
        let labelled = LabelledPlane {
            plane,
            labels: label_map,
        };
        let deblended_components =
            extract_candidates(labelled, config, &mut resources.deblend, &mut regions);

        Self {
            regions,
            pixels_above_threshold,
            connected_components,
            deblended_components,
        }
    }

    pub(crate) fn release(self, resources: &mut DetectionResources) {
        resources.regions = self.regions;
    }
}

/// The components one task deblends in turn: enough that its noise reader's last solved row serves
/// the next component, few enough that the tasks spread over the workers.
const COMPONENTS_PER_TASK: usize = 64;

/// Deblend every labelled component on `plane` into `regions`, keep those within the configured
/// area and edge margin, and return the count of components split.
fn extract_candidates(
    labelled: LabelledPlane<'_>,
    config: &ExtractionConfig,
    deblenders: &mut Deblenders,
    regions: &mut Vec<Region>,
) -> usize {
    let LabelledPlane {
        plane,
        labels: label_map,
    } = labelled;
    let values = &plane.values;
    let size = values.size();
    // `validate()` doesn't know the image size, so a margin that swallows the image is caught only
    // here (no peak survives once `2 * edge_margin >= dim`). Warn so the empty result isn't read
    // as "no stars in the image".
    if config.edge_margin >= size.width.min(size.height).div_ceil(2) {
        tracing::warn!(
            "edge_margin ({}) leaves no valid interior in a {}x{} image \
             (needs 2 * edge_margin < the smallest dimension); every detected region \
             will be filtered out",
            config.edge_margin,
            size.width,
            size.height,
        );
    }
    if label_map.label_count() == 0 {
        return 0;
    }

    tracing::debug!(
        total_components = label_map.label_count(),
        max_area = ?config.max_area,
        deblend = ?config.deblend,
        "Processing components for candidate extraction"
    );

    // Each task deblends into its worker's set through one noise reader that keeps its last solved
    // row; the regions are gathered back in component order.
    let deblended_components = par::chunks(label_map.components(), COMPONENTS_PER_TASK)
        .enumerate()
        .map(|(task, components)| {
            let mut buffers = deblenders.set();
            let mut noise = plane.noise.noise.reader();
            let first = task * COMPONENTS_PER_TASK;
            let mut split_components = 0usize;
            // A component smaller than `min_area` holds no region that large. One larger than
            // `max_area` is still deblended: a crowded group splits into regions within it.
            let large = components.iter().enumerate();
            for (offset, data) in large.filter(|(_, data)| data.area >= config.min_area) {
                let component = Component::new(data, values, label_map);
                let mut split = mem::take(&mut buffers.regions);
                let pushed = match config.deblend {
                    Deblend::MultiThreshold {
                        threshold_count,
                        min_contrast,
                    } => MultiThresholdParams {
                        threshold_count,
                        min_contrast,
                        min_separation: config.deblend_min_separation,
                        min_area: config.min_area,
                        connectivity: config.connectivity,
                        floor: {
                            let peak = component.peak().pos();
                            plane
                                .threshold_params(config.sigma_threshold)
                                .level(noise.at(peak))
                        },
                    }
                    .deblend(&component, &mut buffers, &mut split),
                    Deblend::LocalMaxima {
                        min_relative_height,
                    } => LocalMaximaParams {
                        min_separation: config.deblend_min_separation,
                        min_relative_height,
                    }
                    .deblend(&component, &mut buffers, &mut split),
                };
                buffers.regions = split;
                buffers
                    .components
                    .extend(iter::repeat_n(first + offset, pushed));
                if data.area > DeblendBuffers::KEPT_PIXELS {
                    buffers.release();
                }
                split_components += usize::from(pushed > 1);
            }
            split_components
        })
        .sum();
    deblenders.gather_into(regions);

    tracing::debug!(
        regions = regions.len(),
        deblended = deblended_components,
        "Candidate extraction complete"
    );

    let inside = |at: usize, len: usize| {
        (config.edge_margin..len.saturating_sub(config.edge_margin)).contains(&at)
    };
    regions.retain(|c| {
        c.area >= config.min_area
            && config.max_area.is_none_or(|max_area| c.area <= max_area)
            && inside(c.peak.x, size.width)
            && inside(c.peak.y, size.height)
    });
    deblended_components
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::scratch_pool::Pooled;
    use crate::star_detection::bg::sky_noise::SkyNoise;
    use crate::star_detection::deblend::region::Region;
    use crate::star_detection::detection_plane::DetectionPlane;
    use crate::star_detection::resources::DetectionResources;
    use crate::star_detection::star_detection_config::extraction_config::ExtractionConfig;
    use crate::star_detection::star_detector::stages::detect::{Candidates, DetectionInput};
    use common::Buffer2;

    /// Detect stars in `residual` taken as the detection plane, its noise `sky`, with a throwaway
    /// [`DetectionResources`] per call.
    pub(crate) fn detect_stars_test(
        residual: &Buffer2<f32>,
        sky: &SkyNoise,
        config: &ExtractionConfig,
    ) -> Vec<Region> {
        detect_test(residual, sky, config).regions
    }

    /// [`detect_stars_test`] with the stage's whole result.
    pub(crate) fn detect_test(
        residual: &Buffer2<f32>,
        sky: &SkyNoise,
        config: &ExtractionConfig,
    ) -> Candidates {
        let size = residual.size();
        let mut resources = DetectionResources::new(size);
        let plane = DetectionPlane {
            values: Pooled::loose(residual.clone(), size),
            noise: SkyNoise {
                noise: Pooled::loose(sky.noise.duplicate(), ()),
                median: sky.median,
                floor: sky.floor,
            },
        };
        Candidates::detect(
            DetectionInput {
                plane: &plane,
                no_data: None,
            },
            config,
            &mut resources,
        )
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
