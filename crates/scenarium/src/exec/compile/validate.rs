//! Compile-owned validation of the finished artifact, while the authoring [`Library`] is still in
//! hand. Keeping that dependency here means the installed [`CompiledGraph`] knows neither the
//! compiler nor the library.

use common::is_debug;

use crate::containers::col::Idx;
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::compile::compiled_graph::ExecBinding;
use crate::exec::compile::error::{CompiledGraphValidationError, PortPool};
use crate::exec::compile::output_tap::OutputTap;
use crate::graph::node::special::SpecialNode;
use crate::library::Library;

/// Self-consistency of a freshly linked artifact against the library and the taps it was compiled from:
/// each execution node against its function, plus the linked ranges and addresses.
pub(super) fn validate(
    compiled: &CompiledGraph,
    library: &Library,
    taps: &[OutputTap<'_>],
) -> Result<(), CompiledGraphValidationError> {
    assert_eq!(
        compiled.program_ids.len(),
        compiled.e_nodes.len(),
        "a program id names each node"
    );
    assert!(
        compiled.program_ids.is_strictly_ascending(),
        "a program's ids are ascending, each once"
    );
    for (program_id, e_node) in compiled.program_ids.iter().zip(compiled.e_nodes.iter()) {
        let func_id = e_node.func_ref.id();
        if func_id.is_nil() {
            return Err(CompiledGraphValidationError::NilFuncId {
                program_id: *program_id,
            });
        }
        // A special node's interface is its hardcoded spec, and a tap's func its own: neither is in the
        // library.
        let func = e_node
            .special
            .map(SpecialNode::func)
            .or_else(|| {
                let tap = taps.iter().find(|tap| tap.id == *program_id)?;
                Some(tap.func)
            })
            .or_else(|| library.by_id(func_id))
            .ok_or(CompiledGraphValidationError::MissingFunc {
                program_id: *program_id,
                func_id,
            })?;
        let arity = |pool| CompiledGraphValidationError::Arity {
            program_id: *program_id,
            pool,
        };
        let range = |pool| CompiledGraphValidationError::Range {
            program_id: *program_id,
            pool,
        };
        if e_node.inputs.len() != func.inputs().len() {
            return Err(arity(PortPool::Input));
        }
        if e_node.outputs.len() != func.outputs().len() {
            return Err(arity(PortPool::Output));
        }
        if e_node.events.len() != func.events().len() {
            return Err(arity(PortPool::Event));
        }
        let inputs = compiled
            .inputs
            .get_span(e_node.inputs)
            .ok_or_else(|| range(PortPool::Input))?;
        if e_node.outputs.range().end > compiled.output_types.len() {
            return Err(range(PortPool::Output));
        }
        let events = compiled
            .events
            .get_span(e_node.events)
            .ok_or_else(|| range(PortPool::Event))?;

        // Unreachable while the walk mints every subscriber from a successful placement lookup.
        for e_event in events {
            let subscribers = compiled
                .subscribers
                .get_span(e_event.subscribers)
                .ok_or_else(|| range(PortPool::Event))?;
            if let Some(&subscriber) = subscribers
                .iter()
                .find(|s| s.idx() >= compiled.e_nodes.len())
            {
                return Err(CompiledGraphValidationError::MissingEventSubscriber {
                    program_id: *program_id,
                    subscriber,
                });
            }
        }

        for e_input in inputs {
            if let ExecBinding::Wire(e_addr) = &e_input.binding {
                // Unreachable while the lowering mints every address from a successful placement
                // lookup.
                let target_e_node = compiled.e_nodes.get(e_addr.node_idx).ok_or(
                    CompiledGraphValidationError::MissingBindingTarget {
                        program_id: *program_id,
                        target: *e_addr,
                    },
                )?;
                if !target_e_node.outputs.offsets().contains(&e_addr.port_idx) {
                    return Err(CompiledGraphValidationError::BindingOutputOutOfRange {
                        program_id: *program_id,
                        target: *e_addr,
                    });
                }
            }
        }
    }
    Ok(())
}

/// Debug-only assert form of [`validate`].
pub(super) fn validate_debug(compiled: &CompiledGraph, library: &Library, taps: &[OutputTap<'_>]) {
    if !is_debug() {
        return;
    }
    validate(compiled, library, taps).expect("compiled graph invariant violated");
}
