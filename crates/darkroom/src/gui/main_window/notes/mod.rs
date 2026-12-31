//! The notes at the window's lower left: what the status log keeps standing, one glass note a
//! message, the latest nearest the corner.
//!
//! - **A note is closed by its cross, or by what it tells of coming right**, as the log's module doc
//!   says. Refused: Esc, which drops the selection and what is held, so one press would mean two
//!   things.
//! - **At most three show**, the latest: the notes lie over the graph, and one behind them shows as
//!   one of them goes.

use std::collections::BTreeSet;

use palantir::{
    Align, Configure, DockOperation, Panel, Response, SizeSpec, Text, TextWrap, VAlign, WidgetId,
    Window, fmt,
};
use scenarium::{GraphId, ProgramId};

use crate::core::document::item_id::ItemId;
use crate::core::document::tab_ref::TabRef;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::status_log::{Severity, StatusFamily, StatusLog, StatusMessage};
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::view_framing::ViewFraming;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::icon_button::IconButton;
use crate::gui::widgets::link::Link;
use crate::gui::widgets::{pill, support};

/// The most notes on screen.
const NOTE_COUNT_MAX: usize = 3;

/// A note's text wraps past this width, in logical px: about seventy characters, the line length
/// that reads well.
const TEXT_W_MAX: f32 = 440.0;

/// The notes that show, the latest last.
fn shown(status: &StatusLog) -> impl Iterator<Item = StatusMessage<'_>> {
    let standing = status.standing();
    let hidden_count = standing.len().saturating_sub(NOTE_COUNT_MAX);
    standing.skip(hidden_count)
}

/// Whether the pointer is over a note, as the last frame laid them out.
pub(crate) fn are_held(window: &Window, status: &StatusLog) -> bool {
    shown(status).any(|message| window.response_for(note_wid(message.family)).is_hovered())
}

/// Record the notes over the lower left of the stack being recorded.
pub(crate) fn show(ui: &mut Ui, ctx: DocCtx<'_>, status: &StatusLog) {
    let theme = ctx.theme();
    Panel::vstack()
        .id_salt("notes")
        .size(SizeSpec::HUG)
        .align(Align::BOTTOM_LEFT)
        .padding(theme.space.md)
        .gap(theme.space.sm)
        .show(ui, |ui| {
            for message in shown(status) {
                note(ui, ctx, message);
            }
        });
}

fn note(ui: &mut Ui, ctx: DocCtx<'_>, message: StatusMessage<'_>) {
    let theme = ctx.theme();
    let StatusMessage {
        family,
        severity,
        line,
        cause,
    } = message;
    let hue = match severity {
        Severity::Error => theme.status.error,
        Severity::Warning => theme.status.warning,
    };
    let place = Panel::zstack().id(note_wid(family));
    let row = Panel::hstack().id_salt("row").child_align(VAlign::Center);
    pill::show(ui, theme, place, row, |ui| {
        Panel::hstack()
            .id_salt("text")
            .size(SizeSpec::HUG)
            .padding((theme.space.sm, theme.space.xs))
            .gap(theme.space.sm)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                support::dot_cell(ui, "severity", theme, hue);
                let style = support::body_text(ui, theme);
                Text::new(line)
                    .style(&style)
                    .text_wrap(TextWrap::Wrap)
                    .max_size((TEXT_W_MAX, f32::INFINITY))
                    .show(ui);
                if let Some(cause) = cause {
                    cause_link(ui, ctx, cause);
                }
            });
        close_button(ui, ctx, family);
    });
}

fn close_button(ui: &mut Ui, ctx: DocCtx<'_>, family: StatusFamily) -> Response {
    let theme = ctx.theme();
    IconButton::press(Icon::Cross, close_wid(family), theme.ink.text, "Close")
        .show(ui, theme)
        .on_click(ui, move |_| UiAction::App(AppCommand::CloseNote(family)))
}

/// Selects the node a run's note is about and frames it. The note is a record of that run, so the
/// node may be gone from the graph since. The link shows it in its own graph's pane, entered
/// through the instance it ran in.
fn cause_link(ui: &mut Ui, ctx: DocCtx<'_>, cause: ProgramId) {
    let document = ctx.document();
    let Some(graph) = document.graphs.graph_at(cause.path()) else {
        return;
    };
    let Some(name) = document.node_name(ctx.library(), graph, cause.node_id()) else {
        return;
    };
    let text = fmt!(ui, "Show {name}");
    let (path, node_id) = (cause.path(), cause.node_id());
    Link::new(cause_link_wid(), text)
        .show(ui, ctx.theme())
        .on_click(ui, move |_| {
            UiAction::Document(match graph {
                GraphId::Compound(compound) => DocumentRequest::Enter {
                    compound,
                    through: Some(path),
                },
                // Its tab is pinned, so there is one to bring to the front.
                GraphId::Main => DocumentRequest::View(DockOperation::ActivateTab {
                    tab: TabRef::Graph(GraphId::Main),
                }),
            })
        })
        .on_click(ui, move |_| {
            UiAction::edit(
                graph,
                GraphIntent::SetSelection {
                    to: BTreeSet::from([ItemId::Node(node_id)]),
                },
            )
        })
        .on_click(ui, move |_| UiAction::Canvas {
            graph,
            action: CanvasAction::Frame(ViewFraming::Selection),
        });
}

fn note_wid(family: StatusFamily) -> WidgetId {
    WidgetId::from_hash(("darkroom.notes.note", family))
}

fn close_wid(family: StatusFamily) -> WidgetId {
    WidgetId::from_hash(("darkroom.notes.close", family))
}

/// One id, as a run's message alone has a cause and the log keeps one of a family.
fn cause_link_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.notes.cause")
}

#[cfg(test)]
mod tests;
