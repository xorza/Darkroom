//! Which configs get a builder node, and the projections for the ones the
//! editor cannot edit in their own shape. See [`processing`] for the split.

pub(crate) mod fits_full_scale;
pub(crate) mod preset;
pub(crate) mod processing;
pub(crate) mod sensor;
pub(crate) mod stacking;

use common::Introspect;
use lumos::{AutoStretch, BgMode, ScnrProtection};
use scenarium::{CustomType, FuncId, LibraryBuilder};

use crate::astro::config::preset::Preset;
use crate::astro::config::stacking::{CombineMethodChoice, DetectionPreset, RegistrationPreset};
use crate::config_node::ConfigValue;
use crate::node_listing::NodeListing;

const BUILD_BG_CONFIG_FUNC_ID: FuncId = FuncId::literal("9cda0462-1b8e-4c50-83d6-4db470df22d9");
const BUILD_DETECTION_CONFIG_FUNC_ID: FuncId =
    FuncId::literal("6c6f92e7-0f74-454c-acc4-68691cb8462f");
const BUILD_REGISTRATION_CONFIG_FUNC_ID: FuncId =
    FuncId::literal("adf216fe-baa9-4abd-8c4a-bfb98bb60fbc");
const BUILD_COMBINE_CONFIG_FUNC_ID: FuncId =
    FuncId::literal("05313ceb-a3b2-4488-92af-c9e228bb1789");
const BUILD_STRETCH_CONFIG_FUNC_ID: FuncId =
    FuncId::literal("82f271d4-d047-459a-83aa-0bf8288787cf");
const BUILD_SCNR_CONFIG_FUNC_ID: FuncId = FuncId::literal("d07742d1-4469-4739-b2ff-78b4dcf64132");

pub(crate) fn register_builders(library: &mut LibraryBuilder) {
    add_builder::<BgMode>(
        library,
        NodeListing {
            id: BUILD_BG_CONFIG_FUNC_ID,
            name: "Build Background Config",
            description: "Builds a detailed background-extraction config",
        },
    );
    add_builder::<DetectionPreset>(
        library,
        NodeListing {
            id: BUILD_DETECTION_CONFIG_FUNC_ID,
            name: "Build Detection Config",
            description: "Builds a detailed star-detection config",
        },
    );
    add_builder::<RegistrationPreset>(
        library,
        NodeListing {
            id: BUILD_REGISTRATION_CONFIG_FUNC_ID,
            name: "Build Registration Config",
            description: "Builds a detailed registration config",
        },
    );
    add_builder::<CombineMethodChoice>(
        library,
        NodeListing {
            id: BUILD_COMBINE_CONFIG_FUNC_ID,
            name: "Build Combine Config",
            description: "Builds a detailed frame-combination config",
        },
    );
    add_builder::<AutoStretch>(
        library,
        NodeListing {
            id: BUILD_STRETCH_CONFIG_FUNC_ID,
            name: "Build Stretch Config",
            description: "Builds a detailed display-stretch config",
        },
    );
    add_builder::<ScnrProtection>(
        library,
        NodeListing {
            id: BUILD_SCNR_CONFIG_FUNC_ID,
            name: "Build SCNR Config",
            description: "Builds a detailed SCNR (green-removal) config",
        },
    );
}

/// The node that builds `P`'s detailed config, whose type takes the picks as constants.
fn add_builder<P: Preset>(library: &mut LibraryBuilder, spec: NodeListing) {
    let config = CustomType::new(P::Knobs::DISPLAY_NAME).picks(P::picks());
    let func = ConfigValue::<P::Knobs>::builder(library, spec, config)
        .category("Astro")
        .build();
    library.add(func);
}

#[cfg(test)]
mod tests {
    use common::{FieldSpan, FieldValue, Introspect};
    use imaginarium::{ChannelLayout, PlanarDesc};
    use lumos::{
        Denoise, ExtractBg, Hdr, LinearImage, LocalContrast, OpError, Registrar, Scnr,
        StarDetector, Stretch,
    };

    use crate::astro::config::processing::StretchKnobs;
    use crate::astro::config::stacking::{DetectionKnobs, RegistrationKnobs};

    /// Each end a field states is the last value lumos takes, as `takes` says: one past it is
    /// refused, so the editor offers no value a run refuses and withholds none it takes.
    fn assert_ends_are_lumos<T: Introspect>(takes: impl Fn(T) -> bool) {
        let fields = T::fields();
        let holds = |idx: usize, value: FieldValue| {
            let mut values: Vec<_> = fields.iter().map(|field| field.default.clone()).collect();
            values[idx] = value;
            T::from_fields(&values).is_ok_and(&takes)
        };
        for (idx, field) in fields.iter().enumerate() {
            let (inside, past) = match field.span {
                None => continue,
                Some(FieldSpan::Int { min, max }) => {
                    let inside = [Some(min), max];
                    let past = [Some(min - 1), max.map(|max| max + 1)];
                    let int = |end: Option<i64>| end.map(FieldValue::Int);
                    (inside.map(int), past.map(int))
                }
                Some(FieldSpan::Float { min, max }) => {
                    let inside = [Some(min), max].map(|end| end.map(FieldValue::Float));
                    let past = [Some(min - 0.125), max.map(|max| max + 0.125)];
                    (inside, past.map(|end| end.map(FieldValue::Float)))
                }
            };
            for value in inside.into_iter().flatten() {
                assert!(holds(idx, value.clone()), "{} {value:?}", field.name);
            }
            for value in past.into_iter().flatten() {
                assert!(!holds(idx, value.clone()), "{} {value:?}", field.name);
            }
        }
    }

    #[test]
    fn each_span_ends_where_lumos_ends() {
        let takes = |op: &dyn Fn(&mut LinearImage) -> Result<(), OpError>| {
            let desc = PlanarDesc::new((32, 32), ChannelLayout::Rgb);
            let plane: Vec<f32> = (0..32 * 32).map(|idx| (idx % 7) as f32 / 8.0).collect();
            let mut image =
                LinearImage::from_planar_channels(desc, [plane.clone(), plane.clone(), plane]);
            !matches!(op(&mut image), Err(OpError::Config(_)))
        };
        assert_ends_are_lumos(|op: ExtractBg| takes(&|image| op.apply(image)));
        assert_ends_are_lumos(|op: Scnr| takes(&|image| op.apply(image)));
        assert_ends_are_lumos(|op: Hdr| takes(&|image| op.apply(image)));
        assert_ends_are_lumos(|op: LocalContrast| takes(&|image| op.apply(image)));
        assert_ends_are_lumos(|op: Denoise| takes(&|image| op.apply(image)));
        assert_ends_are_lumos(|knobs: StretchKnobs| {
            let op = Stretch::from(knobs);
            takes(&|image| op.apply(image))
        });
        assert_ends_are_lumos(|knobs: DetectionKnobs| StarDetector::checked(knobs.into()).is_ok());
        assert_ends_are_lumos(|knobs: RegistrationKnobs| Registrar::checked(knobs.into()).is_ok());
    }
}
