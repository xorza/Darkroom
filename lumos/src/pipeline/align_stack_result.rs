//! [`AlignStackResult`]: what a registered stack produced, and what became of each light.

use crate::pipeline::frame_registration::FrameRegistration;
use crate::stack_product::StackProduct;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// Outcome of a registered stack: the product, and what became of each light, of which one is the
/// reference and stacked — the pipeline alone builds one.
#[derive(Debug)]
pub struct AlignStackResult {
    pub product: StackProduct,
    /// The drizzle of the same lights, when [`AlignStackConfig::drizzle`](crate::AlignStackConfig)
    /// asks for one.
    pub drizzled: Option<StackProduct>,
    lights: Vec<LightOutcome>,
    reference: usize,
}

/// What became of one light: its stars' detection funnel, and how it registered.
#[derive(Debug, Clone)]
pub struct LightOutcome {
    pub detection: DetectionDiagnostics,
    pub registration: FrameRegistration,
}

impl AlignStackResult {
    pub(crate) fn new(
        product: StackProduct,
        drizzled: Option<StackProduct>,
        lights: Vec<LightOutcome>,
        reference: usize,
    ) -> Self {
        assert!(
            lights[reference].registration.is_stacked(),
            "the reference is stacked"
        );
        Self {
            product,
            drizzled,
            lights,
            reference,
        }
    }

    /// What became of each light, in input order, those left out among them.
    pub fn lights(&self) -> &[LightOutcome] {
        &self.lights
    }

    /// The light the others' scales and backgrounds are matched to, whose grid the master takes too
    /// unless the run had an [`Anchor`](crate::Anchor).
    pub const fn reference(&self) -> usize {
        self.reference
    }

    pub fn stacked_count(&self) -> usize {
        self.lights
            .iter()
            .filter(|light| light.registration.is_stacked())
            .count()
    }

    pub fn dropped(&self) -> impl Iterator<Item = usize> + '_ {
        self.lights
            .iter()
            .enumerate()
            .filter(|(_, light)| !light.registration.is_stacked())
            .map(|(idx, _)| idx)
    }
}
