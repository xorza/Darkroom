use common::Rng;
use scenarium::FuncId;
use scenarium::Invocation;
use scenarium::async_lambda;
use scenarium::{DataType, Func, InputDecl, LibraryBuilder, OutputDecl};

use crate::inputs;

const RANDOM_FUNC_ID: FuncId = FuncId::literal("01897928-66cd-52cb-abeb-a5bfd7f3763e");

/// The point `unit` of the way from `min`, which it reaches, to `max`, which it does not: the mix
/// can round to `max`, so it is held one float short. A mix rather than `min + (max − min) · unit`,
/// whose span overflows for bounds each finite. Equal bounds are their one value.
fn scale_random(unit: f64, min: f64, max: f64) -> f64 {
    let mixed = min * (1.0 - unit) + max * unit;
    if min == max {
        min
    } else if min < max {
        mixed.clamp(min, max.next_down())
    } else {
        mixed.clamp(max.next_up(), min)
    }
}

fn random_func() -> Func {
    Func::builder(
        RANDOM_FUNC_ID,
        "Random",
        async_lambda!(move |Invocation {
                                state: cache,
                                inputs,
                                outputs,
                                ..
                            }| {
            debug_assert_eq!(inputs.len(), 2);
            debug_assert_eq!(outputs.len(), 1);
            let min = inputs::finite_f64(inputs, 0)?;
            let max = inputs::finite_f64(inputs, 1)?;
            let rng = cache.get_or_insert_with(Rng::from_entropy);
            outputs[0] = scale_random(rng.unit_f64(), min, max).into();
            Ok(())
        }),
    )
    .description("Generates a random float between min and max values.")
    .category("Math")
    .input(
        1,
        InputDecl::required("Min", DataType::Float)
            .description("Lower bound (inclusive).")
            .default(0.0),
    )
    .input(
        2,
        InputDecl::required("Max", DataType::Float)
            .description("Upper bound (exclusive).")
            .default(1.0),
    )
    .output(
        1,
        OutputDecl::new("Value", DataType::Float).description("A random number in [Min, Max)."),
    )
    .build()
}

pub fn random_library() -> LibraryBuilder {
    let mut library = LibraryBuilder::default();
    library.add(random_func());
    library
}

#[cfg(test)]
mod tests;
