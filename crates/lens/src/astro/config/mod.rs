//! Which configs get a builder node, and the projections for the ones the
//! editor cannot edit in their own shape. See [`processing`] for the split.

pub(crate) mod full_scale;
pub(crate) mod preset;
pub(crate) mod processing;
pub(crate) mod sensor;
pub(crate) mod stacking;

use std::fmt;

use common::Introspect;
use lumos::{ExtractBg, Scnr};
use scenarium::{FuncId, LibraryBuilder};

use crate::astro::config::processing::StretchKnobs;
use crate::astro::config::stacking::{CombineKnobs, DetectionKnobs, RegistrationKnobs};
use crate::config_node::ConfigValue;
use crate::node_spec::NodeSpec;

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
    add_builder::<ExtractBg>(
        library,
        NodeSpec {
            id: BUILD_BG_CONFIG_FUNC_ID,
            name: "Build Background Config",
            description: "Builds a detailed background-extraction config",
        },
    );
    add_builder::<DetectionKnobs>(
        library,
        NodeSpec {
            id: BUILD_DETECTION_CONFIG_FUNC_ID,
            name: "Build Detection Config",
            description: "Builds a detailed star-detection config",
        },
    );
    add_builder::<RegistrationKnobs>(
        library,
        NodeSpec {
            id: BUILD_REGISTRATION_CONFIG_FUNC_ID,
            name: "Build Registration Config",
            description: "Builds a detailed registration config",
        },
    );
    add_builder::<CombineKnobs>(
        library,
        NodeSpec {
            id: BUILD_COMBINE_CONFIG_FUNC_ID,
            name: "Build Combine Config",
            description: "Builds a detailed frame-combination config",
        },
    );
    add_builder::<StretchKnobs>(
        library,
        NodeSpec {
            id: BUILD_STRETCH_CONFIG_FUNC_ID,
            name: "Build Stretch Config",
            description: "Builds a detailed display-stretch config",
        },
    );
    add_builder::<Scnr>(
        library,
        NodeSpec {
            id: BUILD_SCNR_CONFIG_FUNC_ID,
            name: "Build SCNR Config",
            description: "Builds a detailed SCNR (green-removal) config",
        },
    );
}

fn add_builder<T: Introspect + Clone + fmt::Debug + Send + Sync + 'static>(
    library: &mut LibraryBuilder,
    spec: NodeSpec,
) {
    let func = ConfigValue::<T>::builder(library, spec)
        .category("Astro")
        .build();
    library.add(func);
}

#[cfg(test)]
mod tests {
    use common::{FieldSpan, FieldValue, IntegerValue, Introspect};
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
                    let int = |value: i64| FieldValue::Int(IntegerValue::from(value));
                    let inside = [Some(min), max].map(|end| end.map(int));
                    (inside, [Some(int(min - 1)), max.map(|max| int(max + 1))])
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
