use crate::exec::compile::compiled_graph::ExecInput;
use crate::exec::engine::ExecEngine;
use std::sync::Arc;

use super::*;
use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::data::dynamic_value::DynamicValue;
use crate::decl::cache_mode::CacheMode;
use crate::decl::func::FuncBehavior;
use crate::decl::func::error::InvokeError;
use crate::decl::func::func_lambda::{Invocation, OutputDemand};
use crate::exec::error::{ExecError, RunError};
use crate::exec::idx::NodeIdx;
use crate::exec::seeds::RunSeeds;
use crate::identity::program_id::ProgramId;
use crate::identity::{FuncId, NodeId, PortId};
use crate::internals::calls::Calls;
use crate::internals::engine::{ReportedRun, RunRecord, TestEngine};
use crate::internals::test_graph::{NodeSpec, TestGraph};
use common::CancelToken;

use crate::async_lambda;
use crate::internals::blob::{BLOB_TYPE, Blob};

mod argument_values;
mod behavior;
mod cache_persistence;
mod compile_regressions;
mod const_bindings;
mod disabled_nodes;
mod error_propagation;
mod events;
mod exec;
mod graph_structure;
mod installation;
mod mid_run_release;
mod missing_inputs;
mod node_seeds;
mod output_demand;
mod resource_binds;
mod topology;
mod twins;

impl ExecEngine {
    fn node_inputs(&self, program_id: ProgramId) -> &[ExecInput] {
        let program = self.compiled();
        &program.inputs[program.by_id(program_id).inputs]
    }

    /// Read the allocatable memory from `memory`, a test's fixed figure.
    const fn set_memory_probe(&mut self, memory: fn() -> u64) {
        self.memory = MemoryProbe(memory);
    }
}

/// The bytes of a node's first input, a [`Blob`], or none.
pub(super) fn blob(inputs: &[DynamicValue]) -> Vec<u8> {
    inputs
        .first()
        .and_then(|value| value.as_custom::<Blob>())
        .map_or_else(Vec::new, |blob| blob.0.clone())
}

/// A pure node kept as `cache` says that outputs its blob input, or none, with 64 bytes more.
pub(super) fn grows(cache: CacheMode) -> impl FnOnce(NodeSpec) -> NodeSpec {
    move |n| {
        n.pure()
            .optional(DataType::Custom(BLOB_TYPE))
            .output(DataType::Custom(BLOB_TYPE))
            .cache(cache)
            .lambda(async_lambda!(move |Invocation {
                                            inputs, outputs, ..
                                        }| {
                let mut bytes = blob(inputs);
                bytes.extend([0; 64]);
                outputs[0] = DynamicValue::Custom(Arc::new(Blob(bytes)));
                Ok(())
            }))
    }
}
