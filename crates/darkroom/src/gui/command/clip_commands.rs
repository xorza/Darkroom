//! Copy and Paste between the active graph and the system clipboard, as the canvas's chords and
//! the Edit menu raise them.

use std::collections::BTreeSet;

use common::ErrorChain;
use glam::Vec2;
use palantir::UiCommands;
use scenarium::{GraphId, Library};

use crate::core::clip::Clip;
use crate::core::document::Document;
use crate::core::document::item_id::ItemId;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::requests::Requests;
use crate::gui::graph_ctx::GraphCtx;

/// Put the graph nodes of `selection` in `graph` on the clipboard as a clip, and hand back the
/// nodes and ties it took, which a cut removes; nothing for a selection of no graph node.
pub(crate) fn copy(
    commands: &mut UiCommands,
    document: &Document,
    graph: GraphId,
    library: &Library,
    selection: &BTreeSet<ItemId>,
) -> BTreeSet<ItemId> {
    let Some(clip) = Clip::copy(document, graph, library, selection) else {
        return BTreeSet::new();
    };
    commands.copy_text(clip.to_text());
    clip.items()
}

/// Queue a paste of the clip `text` holds into the graph, centered on `at` ([`Clip::paste`]); nothing
/// when it holds none, and a warning naming why for a clip that does not fit the document.
pub(crate) fn paste(text: &str, ctx: GraphCtx<'_>, at: Vec2, out: &mut Requests) {
    let Some(clip) = Clip::parse(text) else {
        return;
    };
    match clip.paste(ctx.document(), ctx.graph(), ctx.library(), at) {
        Ok(plan) => out.push_plan(ctx.graph(), plan),
        Err(error) => out.push_app(AppCommand::Warn(ErrorChain::new(&error).to_string())),
    }
}
