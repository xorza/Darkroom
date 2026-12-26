use scenarium::DynamicValue;
use scenarium::internals::func_invoker::FuncInvoker;

use crate::random::{random_library, scale_random};

#[test]
fn registers_random_func_and_scales_unit_values() {
    let library = random_library().build();
    let function = library.by_name("Random").unwrap();
    assert_eq!(function.inputs().len(), 2);
    assert_eq!(function.inputs()[0].name, "Min");
    assert_eq!(function.inputs()[1].name, "Max");
    assert_eq!(function.outputs().len(), 1);
    assert_eq!(function.outputs()[0].name, "Value");

    let lower_quarter = scale_random(0.25, 2.0, 6.0);
    let shifted = scale_random(0.25, 6.0, 10.0);
    let upper_quarter = scale_random(0.75, 2.0, 6.0);
    assert_eq!(lower_quarter, 3.0);
    assert_eq!(shifted, 7.0);
    assert_eq!(upper_quarter, 5.0);
    assert_ne!(lower_quarter, shifted);
    assert_ne!(lower_quarter, upper_quarter);
}

/// The largest unit, 1 − 2⁻⁵³, mixes 1 and 2 to 2 − 2⁻⁵³, which rounds to 2, and is held to the
/// float before it, from either side. Bounds whose span no `f64` holds mix as any others, and a
/// unit of 0 is the first bound.
#[test]
fn a_random_number_stays_short_of_its_upper_bound() {
    let largest = 1.0_f64.next_down();
    assert_eq!(scale_random(largest, 1.0, 2.0), 2.0_f64.next_down());
    assert_eq!(scale_random(largest, 2.0, 1.0), 1.0_f64.next_up());
    assert_eq!(scale_random(0.5, -1e308, 1e308), 0.0);
    for (min, max) in [(1.0, 2.0), (2.0, 1.0), (f64::MIN, f64::MAX)] {
        assert_eq!(scale_random(0.0, min, max), min, "{min} {max}");
    }
}

/// A bound that is no finite number is refused by its input.
#[tokio::test]
async fn a_bound_that_is_not_finite_is_refused() {
    let library = random_library().build();
    let function = library.by_name("Random").unwrap();
    for (min, max, refused) in [
        (
            f64::INFINITY,
            1.0,
            "input 0 must be a finite number, got inf",
        ),
        (0.0, f64::NAN, "input 1 must be a finite number, got NaN"),
    ] {
        let error = FuncInvoker::default()
            .call(function, [min, max].map(DynamicValue::from))
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), refused);
    }
}

#[tokio::test]
async fn equal_bounds_produce_that_exact_value() {
    let library = random_library().build();
    let function = library.by_name("Random").unwrap();
    let outputs = FuncInvoker::default()
        .call(
            function,
            [DynamicValue::from(4.25), DynamicValue::from(4.25)],
        )
        .await
        .unwrap();
    assert_eq!(outputs[0].as_f64(), Some(4.25));
}
