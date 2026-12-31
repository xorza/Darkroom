//! The Preview node: an ordinary library func whose lambda hands its input to the GUI instead of
//! producing an output.
//!
//! Declared here, not in `gui/`, because every frontend shares
//! [`RuntimeLibrary`](crate::core::runtime_library::RuntimeLibrary): a document holding a preview
//! node must still compile. The value crosses threads through the [`WorkerOutbox`], which the
//! closure captures at library-composition time.

use std::mem;
use std::sync::Arc;

use lens::{Choice, DisplayStretch};
use scenarium::{
    DataType, Func, FuncId, InputDecl, Invocation, Library, LibraryBuilder, PortId, async_lambda,
};

use crate::core::worker_outbox::WorkerOutbox;

/// Stable `FuncId` for the preview node. Persisted in documents, so it must never change.
const PREVIEW_FUNC_ID: FuncId = FuncId::literal("7d08e8c7-fd22-46d4-bb86-c0bd3c9e76fe");

pub(crate) const VALUE_PORT: PortId = PortId::new(1);

/// The port of how a preview's picture maps an image to the screen.
pub(crate) const DISPLAY_PORT: PortId = PortId::new(2);

/// Register the preview func, publishing into `outbox`, and the enum type its Display port takes.
pub(crate) fn register(library: &mut LibraryBuilder, outbox: Arc<WorkerOutbox>) {
    library.add(func(outbox));
    DisplayStretch::register(library);
}

/// The preview func, whose lambda publishes into `outbox`.
///
/// `sink()` so an ambient run reaches it and refreshes a preview without a seed. `pure()`, so a
/// run whose inputs fold to the digest it last published under skips it and pulls nothing
/// upstream: an edit runs the previews it reaches alone.
pub(crate) fn func(outbox: Arc<WorkerOutbox>) -> Func {
    Func::builder(
        PREVIEW_FUNC_ID,
        "Preview",
        async_lambda!(
            move |Invocation { ctx, inputs, .. }| { outbox = Arc::clone(&outbox) } => {
                // The only thing in the invocation that says *which* preview this is.
                outbox.publish(ctx.cur_program_id(), mem::take(&mut inputs[0]));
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
        InputDecl::optional("Display", DisplayStretch::DATA_TYPE)
            .const_only()
            .default(DisplayStretch::default_const())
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
