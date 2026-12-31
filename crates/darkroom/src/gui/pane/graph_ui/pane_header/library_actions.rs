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

use palantir::{Configure, Text, TextWrap, WidgetId, fmt};
use scenarium::{CompoundId, GraphId, InstancePath, NodeId};

use crate::core::document::compound_side::ReadOnly;
use crate::core::document::navigation::Navigation;
use crate::core::document::sync_state::{DefinitionDigest, SyncState};
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::make_unique::MakeUnique;
use crate::core::edit::plan::Plan;
use crate::core::shared_library::{LibraryEntry, Listing, publish};
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::library_action::LibraryAction;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::read_at::ReadAt;
use crate::gui::pane::node_parts::compound_mark;
use crate::gui::stage::Stage;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::support;

/// What a compound pane keeps of the library across frames.
#[derive(Debug, Default)]
pub(crate) struct LibraryActions {
    standing: Option<Standing>,
    publish_ask: Option<PublishAsk>,
}

/// The compound's standing against the one definition the library lists: a digest walks the whole
/// definition, so it is not worked out each frame.
#[derive(Debug)]
struct Standing {
    at: ReadAt,
    state: SyncState,
}

/// A publish that waits on its confirmation. It holds while the definitions it was asked of stand.
#[derive(Debug)]
struct PublishAsk {
    at: ReadAt,
    /// The compounds whose changes in the library it overwrites ([`publish::overwritten`]).
    overwritten: Vec<String>,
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

/// What the library has under `compound`, as the pane's document meets it.
pub(super) fn listing(graph_ctx: GraphCtx<'_>, compound: CompoundId) -> Listing<'_> {
    let open = graph_ctx.open().canonical_path();
    graph_ctx.shared().listing(compound, open)
}

impl LibraryActions {
    /// Reads where the pane's compound stands against the definition the library lists under its id,
    /// once either side changed, and drops a question asked of what changed.
    pub(crate) fn settle(&mut self, graph_ctx: GraphCtx<'_>, compound: CompoundId) {
        let at = graph_ctx.read_at();
        self.publish_ask.take_if(|ask| ask.at != at);
        self.standing.take_if(|standing| standing.at != at);
        if self.standing.is_none()
            && let Listing::One(entry) = listing(graph_ctx, compound)
        {
            let theirs = graph_ctx.shared().graphs(entry);
            let state = SyncState::of(graph_ctx.document(), entry.id, theirs);
            self.standing = Some(Standing { at, state });
        }
    }

    /// Where the pane's compound stands against the one definition the library lists under its id,
    /// as [`Self::settle`] read it.
    pub(super) const fn state(&self) -> SyncState {
        let standing = self.standing.as_ref();
        standing.expect("a listed compound is settled").state
    }

    /// A compound pane's actions, standing against the library: Make Unique once another
    /// instance places it; Update, then Publish, which asks before it writes, while it differs from the
    /// library and follows it not; following the library; and the lock.
    pub(super) fn show(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>, compound: CompoundId) {
        let theme = graph_ctx.theme();
        let document = graph_ctx.document();
        let ask = move |action| UiAction::Library { compound, action };
        if unique_instance(graph_ctx, compound).is_some() {
            Chip::new(
                make_unique_wid(compound),
                "Make Unique \u{2014} give this instance a copy of its own",
            )
            .show_icon(ui, theme, Icon::MakeUnique)
            .on_click(ui, move |_| ask(LibraryAction::MakeUnique));
        }
        let side = &document.sides[&compound];
        let listed = self.listed(graph_ctx, compound);
        let follows = side.marks.follows;
        if !follows
            && let Some(Listed { entry, state }) = listed
            && state != SyncState::InSync
        {
            Chip::new(
                library_wid(compound, "update"),
                "Update \u{2014} put the library's definition in place of this one",
            )
            .show_icon(ui, theme, Icon::Update)
            .on_click(ui, move |_| ask(LibraryAction::Update));
            if state != SyncState::UpdateAvailable {
                self.publish(ui, graph_ctx, entry);
            }
        }
        if follows || listed.is_some_and(Listed::followable) {
            let tooltip = if follows {
                "Follows the library \u{2014} click to make this copy local and edit it"
            } else {
                "Follow the library \u{2014} keep this copy as the library's, read-only, updated as it changes"
            };
            Chip::new(library_wid(compound, "follow"), tooltip)
                .selected(follows)
                .show_icon(ui, theme, compound_mark::read_only_icon(ReadOnly::Follows))
                .on_click(ui, move |_| ask(LibraryAction::SetFollows(!follows)));
        }
        let locked = side.marks.locked;
        let tooltip = if locked {
            "Locked \u{2014} click to allow edits of this compound again"
        } else {
            "Lock \u{2014} refuse edits of this compound, in every copy, until it is unlocked"
        };
        Chip::new(library_wid(compound, "lock"), tooltip)
            .selected(locked)
            .show_icon(ui, theme, compound_mark::read_only_icon(ReadOnly::Locked))
            .on_click(ui, move |_| {
                UiAction::Document(DocumentRequest::Compound(CompoundIntent::SetLocked {
                    id: compound,
                    locked: !locked,
                }))
            });
    }

    /// Publish, which a first click arms and a second confirms: armed, the chip shows its on state
    /// beside the question, naming the library file and each compound whose changes there the write
    /// overwrites, with a check and a cross that answer it.
    fn publish(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>, entry: &LibraryEntry) {
        let compound = entry.id;
        let ask = move |action| UiAction::Library { compound, action };
        let theme = graph_ctx.theme();
        Chip::new(
            library_wid(compound, "publish"),
            "Publish \u{2014} write this definition into the library file",
        )
        .selected(self.publish_ask.is_some())
        .show_icon(ui, theme, Icon::Publish)
        .on_click(ui, move |_| ask(LibraryAction::AskPublish));
        let Some(PublishAsk { overwritten, .. }) = &self.publish_ask else {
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
            .padding((theme.space.xs, 0.0))
            .show(ui);
        Chip::new(library_wid(compound, "publish_yes"), "Publish")
            .show_icon(ui, theme, Icon::Check)
            .on_click(ui, move |_| ask(LibraryAction::Publish));
        Chip::new(library_wid(compound, "publish_no"), "Cancel")
            .show_icon(ui, theme, Icon::Cross)
            .on_click(ui, move |_| ask(LibraryAction::CancelPublish));
    }

    /// Do what a chip of the band asked, against the document and the library as they are now: a
    /// plan copies the whole definition, so it is made on the click alone, and one whose chip would
    /// not show any more does nothing.
    pub(crate) fn answer(
        &mut self,
        compound: CompoundId,
        action: LibraryAction,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        let (graph_ctx, out) = (stage.ctx, &mut *stage.out);
        self.settle(graph_ctx, compound);
        let (document, shared) = (graph_ctx.document(), graph_ctx.shared());
        match action {
            // The instance the pane is shown through takes a copy of its own, and the pane goes on
            // showing it through that instance.
            LibraryAction::MakeUnique => {
                if let Some(UniqueInstance {
                    holder,
                    instance,
                    through,
                }) = unique_instance(graph_ctx, compound)
                    && let Some(unique) = MakeUnique::plan(document, holder, &[instance])
                {
                    out.document.push_plan(graph_ctx.graph(), unique.plan);
                    out.document.navigate(Navigation::Enter {
                        compound: unique.copy,
                        through: Some(through),
                    });
                }
            }
            LibraryAction::Update => {
                if let Some(Listed { entry, .. }) = self.listed(graph_ctx, compound) {
                    let mut plan = Plan::default();
                    plan.compound(CompoundIntent::Update(Box::new(shared.update(entry))));
                    out.document.push_plan(graph_ctx.graph(), plan);
                }
            }
            LibraryAction::SetFollows(follows) => {
                // A copy that starts to follow comes to the library's definition with it, as one
                // edit: the next scan alone would bring it there, and none may come.
                let mut plan = Plan::default();
                if follows {
                    let listed = self.listed(graph_ctx, compound);
                    let Some(Listed { entry, state }) = listed.filter(|listed| listed.followable())
                    else {
                        return;
                    };
                    plan.compound(if state == SyncState::UpdateAvailable {
                        CompoundIntent::Update(Box::new(shared.update(entry)))
                    } else {
                        // Level by equality alone, as a copy pasted from another document, it would
                        // read changed in both at the library's next change.
                        CompoundIntent::Synced {
                            id: compound,
                            library: DefinitionDigest::of(shared.graphs(entry), compound),
                        }
                    });
                }
                plan.compound(CompoundIntent::SetFollows {
                    id: compound,
                    follows,
                });
                out.document.push_plan(graph_ctx.graph(), plan);
            }
            LibraryAction::AskPublish => {
                let listed = self.listed(graph_ctx, compound);
                self.publish_ask = match (&self.publish_ask, listed) {
                    (None, Some(Listed { entry, .. })) => Some(PublishAsk {
                        at: graph_ctx.read_at(),
                        overwritten: publish::overwritten(document, compound, shared.graphs(entry)),
                    }),
                    _ => None,
                };
            }
            LibraryAction::Publish => {
                if self.publish_ask.take().is_some() {
                    out.push_app(AppCommand::Publish { compound });
                }
            }
            LibraryAction::CancelPublish => self.publish_ask = None,
        }
    }

    /// The one definition the library lists under `compound`, and how the pane's stands against it.
    fn listed<'a>(&self, graph_ctx: GraphCtx<'a>, compound: CompoundId) -> Option<Listed<'a>> {
        match listing(graph_ctx, compound) {
            Listing::One(entry) => Some(Listed {
                entry,
                state: self.state(),
            }),
            Listing::Absent | Listing::OpenFile | Listing::Several | Listing::Outdated => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Listed<'a> {
    entry: &'a LibraryEntry,
    state: SyncState,
}

impl Listed<'_> {
    const fn followable(self) -> bool {
        matches!(self.state, SyncState::InSync | SyncState::UpdateAvailable)
    }
}

/// The instance a compound's pane is shown through, where another places the compound too.
#[derive(Clone, Copy, Debug)]
struct UniqueInstance {
    /// The graph that holds it.
    holder: GraphId,
    instance: NodeId,
    through: InstancePath,
}

fn unique_instance(graph_ctx: GraphCtx<'_>, compound: CompoundId) -> Option<UniqueInstance> {
    let document = graph_ctx.document();
    let &through = document.through(GraphId::Compound(compound))?;
    (document.graphs.uses(compound).count() > 1).then_some(())?;
    Some(UniqueInstance {
        holder: document.graphs.graph_at(through.parent()?)?,
        instance: through.instance()?,
        through,
    })
}

pub(super) fn library_wid(compound: CompoundId, part: &'static str) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.pane_header.library", compound, part))
}

pub(super) fn make_unique_wid(compound: CompoundId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.pane_header.make_unique", compound))
}
