//! A compound pane's actions, and its standing against the library.
//!
//! - **A compound's actions are icon chips at the right, its path links at the left**: a link goes
//!   somewhere, a chip acts, and the actions keep their places however long the path runs. A state
//!   an action toggles shows as its chip's on state, as the event loop's does, and in words on the
//!   path. Refused: text buttons beside the run chips, two looks of a control on one pill.
//! - **Publish asks in the band**, naming the file it writes and each compound, the published one
//!   or one it places, whose changes in the library it overwrites: one click arms it, a second
//!   writes. The question goes with the document and the scan it was asked of, so a click never
//!   answers one that changed under it. Refused: a modal dialog for one yes or no.

use std::fmt;
use std::path::Path;

use palantir::{Configure, Spacing, Text, TextWrap, Ui, WidgetId, fmt};
use scenarium::{CompoundId, GraphId};

use crate::core::document::compound_side::ReadOnly;
use crate::core::document::sync_state::{DefinitionDigest, SyncState};
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::make_unique::MakeUnique;
use crate::core::edit::plan::Plan;
use crate::core::shared_library::{LibraryEntry, publish};
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::read_at::ReadAt;
use crate::gui::pane::graph_ui::node_ui::header::read_only_icon;
use crate::gui::pane::graph_ui::pane_header::PaneHeader;
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::support;

/// A compound's standing against the library: a digest walks the whole definition, so it is not
/// worked out each frame.
#[derive(Debug)]
pub(super) struct SyncCache {
    compound: CompoundId,
    at: ReadAt,
    state: Option<SyncState>,
    /// The compounds whose changes in the library a publish overwrites
    /// ([`publish::overwritten`]), while one waits on its confirmation.
    publish_asked: Option<Vec<String>>,
}

/// Names in one run of words, the first two and how many more.
pub(super) struct Names<'a>(pub(super) &'a [String]);

impl fmt::Display for Names<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            [] => Ok(()),
            [only] => f.write_str(only),
            [first, second] => write!(f, "{first} and {second}"),
            [first, second, rest @ ..] => write!(f, "{first}, {second} and {} more", rest.len()),
        }
    }
}

impl PaneHeader {
    /// Where `compound` of the pane's document stands against the library, reusing the last
    /// answer while neither changed; `None` when the library lists no one entry under its id.
    pub(super) fn sync(
        &mut self,
        graph_ctx: GraphCtx<'_>,
        compound: CompoundId,
    ) -> Option<SyncState> {
        let at = graph_ctx.read_at();
        if let Some(cache) = &self.sync
            && (cache.compound, cache.at) == (compound, at)
        {
            return cache.state;
        }
        let document = graph_ctx.document();
        let shared = graph_ctx.shared();
        let state = shared
            .entry(compound)
            .map(|entry| SyncState::of(document, compound, &shared.document(entry).graphs));
        self.sync = Some(SyncCache {
            compound,
            at,
            state,
            publish_asked: None,
        });
        state
    }

    /// A compound pane's actions, standing against the library: Make Unique once another
    /// instance places it; Update, then Publish, which asks before it writes, while it differs from the
    /// library and follows it not; following the library; and the lock.
    pub(super) fn compound_actions(
        &mut self,
        ui: &mut Ui,
        stage: &mut Stage<'_, GraphCtx<'_>>,
        compound: CompoundId,
    ) {
        let sync = self.sync(stage.ctx, compound);
        let graph_ctx = stage.ctx;
        let theme = graph_ctx.theme();
        let document = graph_ctx.document();
        let shared = graph_ctx.shared();
        // The instance the pane is shown through takes a copy of its own, and the pane goes on showing
        // it through that instance. Planned on the click alone, as a plan copies the whole definition.
        if document.graphs.uses(compound).count() > 1
            && let Some(&through) = document.through(GraphId::Compound(compound))
            && let (Some(instance), Some(parent)) = (through.instance(), through.parent())
            && let Some(holder) = document.graphs.graph_at(parent)
            && Chip::new(
                make_unique_wid(compound),
                "Make Unique \u{2014} give this instance a copy of its own",
            )
            .show_icon(ui, theme, Icon::MakeUnique)
            && let Some(unique) = MakeUnique::plan(document, holder, &[instance])
        {
            stage.out.push_plan(graph_ctx.graph(), unique.plan);
            stage.out.push_enter(unique.copy, Some(through));
        }
        let side = &document.sides[&compound];
        let entry = shared.entry(compound);
        match (side.follows, sync, entry) {
            (false, Some(state), Some(entry)) if state != SyncState::InSync => {
                if Chip::new(
                    library_wid(compound, "update"),
                    "Update \u{2014} put the library's definition in place of this one",
                )
                .show_icon(ui, theme, Icon::Update)
                {
                    let mut plan = Plan::default();
                    plan.compound(CompoundIntent::Update(Box::new(shared.update(entry))));
                    stage.out.push_plan(graph_ctx.graph(), plan);
                }
                if state != SyncState::UpdateAvailable {
                    self.publish(ui, stage, entry);
                }
            }
            _ => {}
        }
        let follows = side.follows;
        let can_follow = matches!(sync, Some(SyncState::InSync | SyncState::UpdateAvailable));
        if follows || can_follow {
            let tooltip = if follows {
                "Follows the library \u{2014} click to make this copy local and edit it"
            } else {
                "Follow the library \u{2014} keep this copy as the library's, read-only, updated as it changes"
            };
            if Chip::new(library_wid(compound, "follow"), tooltip)
                .selected(follows)
                .show_icon(ui, theme, read_only_icon(ReadOnly::Follows))
            {
                // A copy that starts to follow comes to the library's definition with it, as one
                // edit: the next scan alone would bring it there, and none may come.
                let mut plan = Plan::default();
                if !follows && let Some(entry) = entry {
                    plan.compound(if sync == Some(SyncState::UpdateAvailable) {
                        CompoundIntent::Update(Box::new(shared.update(entry)))
                    } else {
                        // Level by equality alone, as a copy pasted from another document, it would
                        // read changed in both at the library's next change.
                        CompoundIntent::Synced {
                            id: compound,
                            library: DefinitionDigest::of(&shared.document(entry).graphs, compound),
                        }
                    });
                }
                plan.compound(CompoundIntent::SetFollows {
                    id: compound,
                    follows: !follows,
                });
                stage.out.push_plan(graph_ctx.graph(), plan);
            }
        }
        let tooltip = if side.locked {
            "Locked \u{2014} click to allow edits of this compound again"
        } else {
            "Lock \u{2014} refuse edits of this compound, in every copy, until it is unlocked"
        };
        if Chip::new(library_wid(compound, "lock"), tooltip)
            .selected(side.locked)
            .show_icon(ui, theme, read_only_icon(ReadOnly::Locked))
        {
            stage.out.push_compound(CompoundIntent::SetLocked {
                id: compound,
                locked: !side.locked,
            });
        }
    }

    /// Publish, which a first click arms and a second confirms: armed, the chip shows its on state
    /// beside the question, naming the library file and each compound whose changes there the write
    /// overwrites, with a check and a cross that answer it.
    fn publish(&mut self, ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>, entry: &LibraryEntry) {
        let (graph_ctx, out) = (stage.ctx, &mut *stage.out);
        let compound = entry.id;
        let publish_asked = &mut self
            .sync
            .as_mut()
            .expect("the standing was read this frame")
            .publish_asked;
        let theme = graph_ctx.theme();
        if Chip::new(
            library_wid(compound, "publish"),
            "Publish \u{2014} write this definition into the library file",
        )
        .selected(publish_asked.is_some())
        .show_icon(ui, theme, Icon::Publish)
        {
            *publish_asked = publish_asked.is_none().then(|| {
                let scanned = graph_ctx.shared().document(entry);
                publish::overwritten(graph_ctx.document(), compound, scanned)
            });
        }
        let Some(overwritten) = publish_asked else {
            return;
        };
        let path = graph_ctx.shared().path(entry);
        // Formatted into the frame's arena, so an armed Publish builds no `String` a frame.
        let file = Path::new(path.file_name().unwrap_or(path.as_os_str())).display();
        let question = if overwritten.is_empty() {
            fmt!(ui, "write it into {file}?")
        } else {
            let names = Names(overwritten);
            fmt!(ui, "overwrite the library's changes to {names} in {file}?")
        };
        // Cut where the band runs short, so the answers beside it stay in reach.
        Text::new(question)
            .style(&support::muted_text(ui, theme, theme.font.body))
            .text_wrap(TextWrap::Ellipsis)
            .padding(Spacing::xy(theme.space.xs, 0.0))
            .show(ui);
        if Chip::new(library_wid(compound, "publish_yes"), "Publish").show_icon(
            ui,
            theme,
            Icon::Check,
        ) {
            out.push_app(AppCommand::Publish { compound });
            *publish_asked = None;
        }
        if Chip::new(library_wid(compound, "publish_no"), "Cancel").show_icon(
            ui,
            theme,
            Icon::Cross,
        ) {
            *publish_asked = None;
        }
    }
}

pub(super) fn library_wid(compound: CompoundId, part: &'static str) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.pane_header.library", compound, part))
}

pub(super) fn make_unique_wid(compound: CompoundId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.pane_header.make_unique", compound))
}
