//! The Preview node: an ordinary library func whose lambda hands its input to the GUI instead of
//! producing an output.
//!
//! Declared here, not in `gui/`, because every frontend shares
//! [`RuntimeLibrary`](crate::core::runtime_library::RuntimeLibrary): a document holding a preview
//! node must still compile. The value crosses threads through [`PreviewSink`], which the closure
//! captures at library-composition time.

use common::MutexExt;
use std::collections::HashMap;
use std::mem;
use std::sync::{Arc, Mutex};

use lens::{DISPLAY_STRETCH_DATA_TYPE, DISPLAY_STRETCH_TYPE_ID, DisplayStretch};
use scenarium::{
    ConstValue, DataType, DynamicValue, EnumType, Func, FuncId, InputDecl, Invocation, Library,
    LibraryBuilder, PortId, ProgramId, async_lambda,
};

/// Stable `FuncId` for the preview node. Persisted in documents, so it must never change.
const PREVIEW_FUNC_ID: FuncId = FuncId::literal("7d08e8c7-fd22-46d4-bb86-c0bd3c9e76fe");

/// Where a preview node's value waits between the worker thread that produced it and the frame
/// that draws it.
///
/// A map keyed by the publishing program node, not a queue: a preview shows the current value, so
/// latest-wins bounds the sink at one value per preview however fast runs arrive, which matters
/// for full-resolution images. A preview in a compound is one program node per instance.
#[derive(Debug, Default)]
pub(crate) struct PreviewSink {
    latest: Mutex<HashMap<ProgramId, DynamicValue>>,
}

impl PreviewSink {
    /// Worker side: publish `value` as `program_id`'s current one, dropping the previous.
    fn publish(&self, program_id: ProgramId, value: DynamicValue) {
        self.latest.lock_unpoisoned().insert(program_id, value);
    }

    /// GUI side: swap everything published since the last drain into the empty `buffer`. The maps
    /// trade places, so a drain allocates nothing.
    pub(crate) fn drain_into(&self, buffer: &mut HashMap<ProgramId, DynamicValue>) {
        debug_assert!(buffer.is_empty(), "the last drain's values were not taken");
        mem::swap(&mut *self.latest.lock_unpoisoned(), buffer);
    }
}

const VALUE_PORT: PortId = PortId::new(1);

/// The port of how a preview's picture maps an image to the screen.
pub(crate) const DISPLAY_PORT: PortId = PortId::new(2);

/// Register the preview func, bound to `sink`, and the enum type its Display port takes.
pub(crate) fn register(library: &mut LibraryBuilder, sink: Arc<PreviewSink>) {
    library.add(func(sink));
    library.add_enum(
        DISPLAY_STRETCH_TYPE_ID,
        EnumType::new(
            "Display Stretch",
            DisplayStretch::ALL.map(DisplayStretch::name),
        ),
    );
}

/// The preview func, bound to the sink its lambda publishes into.
///
/// `sink()` so an ambient run reaches it and refreshes a preview without a seed. `pure()`, so a
/// run whose inputs fold to the digest it last published under skips it and pulls nothing
/// upstream: an edit runs the previews it reaches alone.
pub(crate) fn func(sink: Arc<PreviewSink>) -> Func {
    Func::builder(
        PREVIEW_FUNC_ID,
        "Preview",
        async_lambda!(
            move |Invocation { ctx, inputs, .. }| { sink = Arc::clone(&sink) } => {
                // The only thing in the invocation that says *which* preview this is.
                sink.publish(ctx.cur_program_id(), mem::take(&mut inputs[0]));
                Ok(())
            }
        ),
    )
    .category("System")
    .sink()
    .pure()
    .description(
        "Shows the value wired into it. The value goes to the editor \
         rather than to a consumer, so watching one never changes what the \
         rest of the graph computes.",
    )
    .input(
        VALUE_PORT.get(),
        InputDecl::optional("Value", DataType::Any)
            .description("The value to show. Anything can be wired here."),
    )
    // Read by the editor's picture of the value alone, never by the lambda, so it changes nothing
    // a run computes.
    .input(
        DISPLAY_PORT.get(),
        InputDecl::optional("Display", DISPLAY_STRETCH_DATA_TYPE)
            .const_only()
            .default(ConstValue::Enum(
                DisplayStretch::default().name().to_owned(),
            ))
            .description(
                "How the picture maps an image to the screen: Linear as it is, Auto through \
                 a screen stretch. The image itself stays as it is.",
            ),
    )
    .build()
}

/// The preview func as the current library registered it, or `None` when the library lost it.
pub(crate) fn registered(library: &Library) -> Option<&Func> {
    library.by_id(PREVIEW_FUNC_ID)
}

pub(crate) fn is_func(func_id: FuncId) -> bool {
    func_id == PREVIEW_FUNC_ID
}

#[cfg(test)]
mod tests;
