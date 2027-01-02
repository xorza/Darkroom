use std::sync::{Arc, Mutex};

use super::*;
use common::MutexExt;
use scenarium::internals::func_invoker::FuncInvoker;
use scenarium::{
    AnyState, ConstValue, CtxManager, DynamicValue, NodeId, ProgramId, SharedAnyState,
};

#[test]
fn the_declaration_is_a_sink_that_produces_nothing() {
    let func = func();
    assert!(func.sink(), "an ambient sinks run must reach it");
    assert!(func.outputs().is_empty());
    assert!(func.events().is_empty());
    assert_eq!(func.inputs().len(), 2);
    assert!(
        !func.inputs()[0].required,
        "an unwired preview must not read as a missing input"
    );
    assert!(
        !func.inputs()[0].const_only,
        "a preview exists to watch an upstream wire"
    );
    assert_eq!(func.inputs()[0].data_type, DataType::Any);
    // Display is a choice of the picture, set where the node sits, never wired.
    let display = &func.inputs()[1];
    assert_eq!(display.name, "Display");
    assert_eq!(display.data_type, DisplayStretch::DATA_TYPE);
    assert!(display.const_only);
    assert!(!display.required);
    assert_eq!(
        display.default_value,
        Some(ConstValue::Enum("linear".to_owned()))
    );
    assert!(is_func(func.id()));
}

/// The lambda publishes what it reads, under the node it was invoked as, and takes it, so the slot
/// is left empty.
#[tokio::test]
async fn invoking_publishes_what_the_node_reads() {
    let node = ProgramId::from(NodeId::from_u128(1));
    let published = Arc::new(Mutex::new(Vec::new()));
    let mut ctx = CtxManager::default();
    let sink = Arc::clone(&published);
    ctx.set_value_sink(move |program_id, value| {
        sink.lock_unpoisoned().push((program_id, value.as_i64()));
    });
    ctx.set_cur_program(node);
    // Built by hand, not through `FuncInvoker`, which does not hand out the input slot read back
    // after the call.
    let mut inputs = [DynamicValue::Static(ConstValue::Int(7))];
    func()
        .lambda()
        .invoke(Invocation {
            ctx: &mut ctx,
            state: &mut AnyState::default(),
            event_state: &SharedAnyState::default(),
            inputs: &mut inputs,
            demand: &[],
            outputs: &mut [],
        })
        .await
        .unwrap();
    assert!(matches!(inputs[0], DynamicValue::Unbound));
    assert_eq!(*published.lock_unpoisoned(), [(node, Some(7))]);
}

/// An invoke with no attribution is an executor bug, so it trips scenarium's own invariant
/// rather than silently showing nothing.
#[tokio::test]
#[should_panic(expected = "only readable inside a lambda invoke")]
async fn an_unattributed_invoke_is_a_bug_not_a_silent_no_op() {
    let func = func();
    FuncInvoker::default()
        .call(&func, [DynamicValue::Static(ConstValue::Int(1))])
        .await
        .unwrap();
}
