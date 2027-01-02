//! Copy and Paste between the active graph and the system clipboard, as the canvas's chords and
//! the Edit menu raise them.

use std::collections::BTreeSet;

use common::ErrorChain;
use glam::Vec2;
use palantir::{ClipboardError, UiCommands};

use crate::core::clip::Clip;
use crate::core::document::item_id::ItemId;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::requests::Requests;
use crate::gui::graph_ctx::GraphCtx;

/// Put the selected graph nodes of `ctx`'s graph on the clipboard as a clip, and hand back the
/// nodes and ties it took, which a cut removes; nothing for a selection of no graph node.
pub(crate) fn copy(ctx: GraphCtx<'_>, commands: &mut UiCommands) -> BTreeSet<ItemId> {
    let Some(clip) = Clip::copy(ctx.document(), ctx.graph(), ctx.library(), ctx.selected()) else {
        return BTreeSet::new();
    };
    commands.copy_text(clip.to_text());
    clip.items()
}

/// Queue a paste of the clip that `text` holds, what the clipboard gave, into the graph, centered on
/// `at` ([`Clip::paste`]); nothing when it holds none, and a warning naming why for a clipboard that
/// refused the read or a clip that does not fit the document.
pub(crate) fn paste(
    text: Result<Option<String>, ClipboardError>,
    ctx: GraphCtx<'_>,
    at: Vec2,
    out: &mut Requests,
) {
    let clip = match text {
        Ok(text) => text.and_then(|text| Clip::parse(&text)),
        Err(error) => {
            out.push_app(AppCommand::Warn(ErrorChain::new(&error).to_string()));
            return;
        }
    };
    let Some(clip) = clip else {
        return;
    };
    match clip.paste(ctx.document(), ctx.graph(), ctx.library(), at) {
        Ok(plan) => out.document.push_plan(ctx.graph(), plan),
        Err(error) => out.push_app(AppCommand::Warn(ErrorChain::new(&error).to_string())),
    }
}
