use std::error::Error as _;
use std::sync::Mutex;
use std::{io, mem};

use common::MutexExt;

use super::*;
use crate::async_lambda;
use crate::data::data_type::FileMode;
use crate::data::data_type::file_kind::{FileKind, FileKindId};
use crate::decl::func::Func;
use crate::decl::ports::InputDecl;
use crate::library::library_builder::LibraryBuilder;

/// A lambda's failure with a cause of its own.
#[derive(Debug, thiserror::Error)]
#[error("could not read the frame")]
struct ReadFailed(#[source] io::Error);

#[tokio::test]
async fn node_error_propagates_to_dependents() {
    let mut g = TestGraph::sample_values(1, 42);
    g.fails("get_a", "Intentional failure in get_a");
    let mut e = TestEngine::over(g);

    let run = e.run_sinks().await;

    // The failure and the three consumers that inherit it: errors are reported through the run,
    // not the cross-run cache.
    assert_eq!(run.errored(), ["Print", "get_a", "mult", "sum"]);
    assert!(matches!(
        run.error("get_a"),
        Some(RunError::Invoke(error)) if error.to_string() == "Intentional failure in get_a"
    ));
    for name in ["sum", "mult", "Print"] {
        assert!(
            matches!(run.error(name), Some(RunError::SkippedUpstream)),
            "{name} should report an upstream error",
        );
        assert!(e.outputs(name).is_empty(), "{name} should have no output");
    }

    // The one node off the failing cone keeps its value.
    assert!(e.outputs("get_a").is_empty());
    assert!(run.error("get_b").is_none());
    assert_eq!(e.output_i64("get_b", 0), Some(42));

    // The lambda's error reaches the row whole: its own message, and its own cause behind it.
    e.edit(|g| {
        g.edit_func("get_a", |func| {
            func.lambda = async_lambda!(|_| {
                Err(InvokeError::external(ReadFailed(io::Error::other(
                    "disk gone",
                ))))
            });
        });
    });
    let run = e.run_sinks().await;
    let error = run.error("get_a").expect("the failing node reports");
    assert!(matches!(error, RunError::Invoke(_)));
    assert_eq!(error.to_string(), "could not read the frame");
    assert_eq!(
        error.source().map(ToString::to_string).as_deref(),
        Some("disk gone")
    );
    assert!(matches!(run.error("sum"), Some(RunError::SkippedUpstream)));
}

/// A run refuses an input whose value its lambda cannot take, naming it as its declaration does: a
/// float with no integer, before the lambda runs, and a value the lambda refuses itself. A float
/// with a fraction is read cut to its integer.
#[tokio::test]
async fn a_refused_input_is_named_as_its_declaration_names_it() {
    let counts = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&counts);
    let blend = Func::builder(
        FuncId::from_u128(0xb1e7d),
        "Blend",
        async_lambda!(move |Invocation { inputs, .. }| { record = Arc::clone(&record) } => {
            record.lock_unpoisoned().push(inputs[1].required_i64());
            let alpha = inputs[2].required_f64();
            if alpha > 1.0 {
                return Err(InvokeError::invalid_input(2, "an alpha in [0, 1]", alpha));
            }
            Ok(())
        }),
    )
    .sink()
    .input(1, InputDecl::required("Base", DataType::Float))
    .input(2, InputDecl::required("Count", DataType::Int))
    .input(3, InputDecl::required("Alpha", DataType::Float))
    .build();

    let not_an_integer = |value: &str| Some(format!("\"Count\" must be an integer, got {value}"));
    let alpha = "\"Alpha\" must be an alpha in [0, 1], got 1.5";
    for (count, alpha, read, refused) in [
        (2.7, 0.5, Some(2), None),
        (-2.7, 0.5, Some(-2), None),
        (f64::NAN, 0.5, None, not_an_integer("NaN")),
        (f64::INFINITY, 0.5, None, not_an_integer("inf")),
        (1e300, 0.5, None, not_an_integer("1e300")),
        (3.0, 1.5, Some(3), Some(alpha.to_owned())),
    ] {
        let mut library = LibraryBuilder::default();
        library.add(blend.clone());
        let mut g = TestGraph::over(library.build());
        g.add_declared("Blend");
        g.add("count", |n| n.returns(count));
        g.constant("Blend", 0, 0.25);
        g.wire("count", ("Blend", 1));
        g.constant("Blend", 2, alpha);
        let run = TestEngine::over(g).run_sinks().await;
        assert_eq!(
            run.error("Blend").map(ToString::to_string),
            refused,
            "{count}"
        );
        let reads = mem::take(&mut *counts.lock_unpoisoned());
        assert_eq!(reads, Vec::from_iter(read), "{count}");
    }
}

/// A required input of one file that holds no path fails its node by the input's name, before the
/// lambda runs. A directory, a list and an optional file may name nothing.
#[tokio::test]
async fn a_required_file_that_is_not_set_is_refused_by_name() {
    let kind = FileKindId::from_u128(0xf11e);
    let file = |mode| DataType::File { kind, mode };
    let unset = ConstValue::FsPath(String::new());
    let refused = Some("\"Path\" names no file yet".to_owned());
    for (input, value, expected) in [
        (
            InputDecl::required("Path", file(FileMode::Open)),
            unset.clone(),
            refused.clone(),
        ),
        (
            InputDecl::required("Path", file(FileMode::Save)),
            unset.clone(),
            refused,
        ),
        (
            InputDecl::required("Path", file(FileMode::OpenMany)),
            ConstValue::FsPaths(Vec::new()),
            None,
        ),
        (
            InputDecl::optional("Path", file(FileMode::Open)),
            unset.clone(),
            None,
        ),
        (InputDecl::required("Path", DataType::Dir), unset, None),
    ] {
        let calls = Calls::default();
        let counted = calls.clone();
        let read = Func::builder(
            FuncId::from_u128(0x4ead),
            "Read",
            async_lambda!(move |_| { counted = counted.clone() } => {
                counted.bump();
                Ok(())
            }),
        )
        .sink()
        .input(1, input.clone())
        .build();
        let mut library = LibraryBuilder::default();
        library.add_file_kind(kind, FileKind::new("Text", ["txt"]));
        library.add(read);
        let mut g = TestGraph::over(library.build());
        g.add_declared("Read");
        g.constant("Read", 0, value);
        let run = TestEngine::over(g).run_sinks().await;
        assert_eq!(
            run.error("Read").map(ToString::to_string),
            expected,
            "{input:?}"
        );
        assert_eq!(calls.count(), usize::from(expected.is_none()), "{input:?}");
    }
}
