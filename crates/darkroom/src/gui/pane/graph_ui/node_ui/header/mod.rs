//! Node header: the title and the node's controls (inspect, disable, the viewer's eye and the cache
//! menu) in one row over the line of a run's progress, drawn as the first child of each node body
//! by [`crate::gui::pane::graph_ui::node_ui::NodeUi`]. What each control does is this module's
//! business; how one looks belongs to [`IconButton`].
//!
//! - **A control shows while the pointer is over the node or it is selected**, and stands at rest
//!   only as a mark, where it is on: the node is off, keeps its result otherwise than by default,
//!   or a viewer shows it. A hidden one keeps its place, so nothing in the row moves, and those
//!   that can stand end the row.

use std::collections::BTreeSet;

use palantir::{
    Configure, EditableLabel, Menu, MenuItem, MenuSeparator, Modifiers, Panel, ProgressBar,
    SizeSpec, Sizing, Spacing, VAlign, Visibility, WidgetId,
};
use scenarium::{CacheMode, GraphId, Keep, NodeId, NodeStep, ProgramId, TriggerPort};

use crate::core::document::compound_side::ReadOnly;
use crate::core::document::item_id::ItemId;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::core::edit::graph_intent::node_property::NodeProperty;
use crate::gui::command::pane_kind::PaneKind;
use crate::gui::format;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::app_command::RunCommand;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::handle;
use crate::gui::pane::graph_ui::node_ui::card;
use crate::gui::pane::graph_ui::node_ui::node_record::NodeRecord;
use crate::gui::pane::graph_ui::node_ui::port_row;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::PortKind;
use crate::gui::state::run_state::ExecStatus;
use crate::gui::theme::color;
use crate::gui::theme::hover::Hover;
use crate::gui::theme::palantir_bridge::PROGRESS_LINE_THICKNESS;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::icon_button::IconButton;
use crate::gui::widgets::port_glyph::PortGlyph;
use crate::gui::widgets::support;

/// The title's width floor, so a short name stays an easy double-click target and the editor
/// doesn't collapse when the draft is emptied.
const NODE_NAME_MIN_WIDTH: f32 = 40.0;

/// A node's own trigger, the first item of its header row, or of a preview's footer row, whose title
/// row holds the input: an event-colored arrow into the node, hung on its left edge at the row's
/// middle as an input port's circle hangs on its row. It is a drop target and drag source for an
/// event wire (see `SubscriptionUi`); `hover` tints it as drop feedback. A node that lost its trigger to a ghost subscription shows its ghost there instead,
/// dimmed, where nothing starts or lands.
pub(super) fn own_trigger(ui: &mut Ui, record: &NodeRecord<'_>) {
    let node = record.node;
    let (theme, graph, own) = (
        node.theme(),
        node.graph_ctx.graph(),
        TriggerPort::from(node.node_id),
    );
    let geometry = record.draw_ctx.geometry();
    let (wid, ink, hovered, tooltip) = if node.has_own_trigger() {
        (
            wid::trigger_glyph(graph, own),
            theme.port.event,
            geometry.triggers.is_hovered(own),
            Some("Trigger — drag to an event, or drop an event wire here"),
        )
    } else if node.ghost_triggered() {
        (
            wid::ghost_trigger_glyph(graph, own),
            color::wash(theme.port.event, theme.tint.ghost, theme.canvas.bg),
            geometry.ghost_triggers.is_hovered(own),
            node.hovered().then_some(
                "A subscription kept as a ghost ends here: this node no longer has a trigger",
            ),
        )
    } else {
        return;
    };
    let glyph = PortGlyph::arrow(
        wid,
        theme.port.size,
        theme.port.paint(Hover::from(hovered), ink),
    )
    .margin(theme.port_margin(PortKind::Input, theme.port.radius()))
    .tooltip(tooltip)
    .show(ui, theme);
    if node.has_own_trigger() {
        handle::drags(ui, glyph, graph, Grip::Trigger(own));
    }
}

/// The header: the node's own trigger, or a preview's input, the title and an instance's compound
/// mark, then, pinned right by a `FILL` spacer, the controls; the progress line under them.
pub(super) fn show(ui: &mut Ui, record: &NodeRecord<'_>) {
    let (theme, node) = (record.node.theme(), record.node);
    let words = record.draw_ctx.words();
    Panel::hstack()
        .id_salt("header")
        .size(SizeSpec::FILL_W)
        .padding(card::band_padding(theme))
        .gap(theme.space.xs)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            if node.preview() {
                port_row::preview_input(ui, record);
            } else {
                own_trigger(ui, record);
            }
            Panel::hstack()
                .id_salt("header_words")
                .visibility(words)
                .size(SizeSpec::FILL_W)
                .gap(theme.space.xs)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    title(ui, record);
                    compound_mark(
                        ui,
                        node,
                        wid::of_node("compound_mark", node.graph_ctx.graph(), node.node_id),
                    );
                    support::hspacer(ui, "header_spacer");
                    controls(ui, record);
                });
        });
    progress_line(ui, node, words);
}

/// The node's controls, those at rest hidden in place. The cache menu holds them shown while it is
/// open, as the pointer is then over the menu.
fn controls(ui: &mut Ui, record: &NodeRecord<'_>) {
    let node = record.node;
    let (graph, node_id) = (node.graph_ctx.graph(), node.node_id);
    let reached = node.hovered()
        || record.draw_ctx.is_selected(ItemId::Node(node_id))
        || Menu::is_open(ui, cache_button_wid(graph, node_id));
    let shown = |on: bool| {
        if reached || on {
            Visibility::Visible
        } else {
            Visibility::Hidden
        }
    };
    inspect_button(ui, node, shown(false));
    if node.can_disable() {
        disable_button(ui, node, shown(node.disabled()));
    }
    if let Some(program_id) = node.viewable() {
        let document = node.graph_ctx.document();
        let viewed = document.viewed_nodes().any(|viewed| viewed == program_id);
        view_button(ui, node, program_id, viewed, shown(viewed));
    }
    if let Some(cache) = node.cache().filter(|_| node.cacheable()) {
        cache_button(ui, node, cache, shown(cache != CacheMode::AUTO));
    }
}

/// How far a running node is, a thin line under its name: its own steps, or the track alone where it
/// reports none. Its height is kept at rest, so a run moves nothing.
fn progress_line(ui: &mut Ui, node: NodeCtx<'_>, words: Visibility) {
    let inset = node.theme().space.md;
    Panel::hstack()
        .id_salt("progress_line")
        .visibility(words)
        .size((Sizing::FILL, PROGRESS_LINE_THICKNESS))
        .padding(Spacing::xy(inset, 0.0))
        .show(ui, |ui| {
            if let ExecStatus::Running { step, .. } = node.exec_status() {
                ProgressBar::new(step.map_or(0.0, fraction))
                    .id(wid::of_node(
                        "progress",
                        node.graph_ctx.graph(),
                        node.node_id,
                    ))
                    .size(SizeSpec::FILL)
                    .show(ui);
            }
        });
}

/// The one mark saying what kind of node this is, after its title in the inspector: the sink icon
/// for a sink, else the impure icon; the tooltip names every kind. Nothing for a node of neither.
pub(crate) fn kind_mark(ui: &mut Ui, node: NodeCtx<'_>, wid: WidgetId) {
    let (icon, tooltip) = match (node.sink(), node.impure()) {
        (true, true) => (
            Icon::Sink,
            "Sink \u{b7} impure — runs for its effect and recomputes every run",
        ),
        (true, false) => (
            Icon::Sink,
            "Sink — runs for its effect when what it reads changes",
        ),
        (false, true) => (Icon::Impure, "Impure — recomputes every run, never cached"),
        (false, false) => return,
    };
    let theme = node.theme();
    IconButton::mark(icon, wid, theme.badge.kind, tooltip).show(ui, theme);
}

/// An instance's compound mark, after its title: the glyph alone says
/// whether the compound takes edits (small graph), is locked by its author (padlock) or follows the
/// library (chain). A press opens the compound, as a double-click on the body does, as Blender's
/// group node enters its group from the icon in its header. The rest of the card stays a node's: a
/// lock guards what lies inside the compound, while the instance's wiring, constants and cache live
/// in the graph that holds it.
pub(crate) fn compound_mark(ui: &mut Ui, node: NodeCtx<'_>, wid: WidgetId) {
    let Some(compound) = node.compound() else {
        return;
    };
    let graph_ctx = node.graph_ctx;
    let (icon, tooltip) = compound_look(graph_ctx.document().sides[&compound].read_only());
    let theme = node.theme();
    let through = graph_ctx.through().map(|path| path.child(node.node_id));
    IconButton::press(icon, wid, theme.badge.kind, tooltip)
        .show(ui, theme)
        .on_click(ui, move |_| {
            UiAction::Document(DocumentRequest::Enter { compound, through })
        });
}

/// The glyph a compound's read-only state wears, on instance marks and in its pane's header.
pub(crate) const fn read_only_icon(why: ReadOnly) -> Icon {
    match why {
        ReadOnly::Locked => Icon::Lock,
        ReadOnly::Follows => Icon::Link,
    }
}

const fn compound_look(read_only: Option<ReadOnly>) -> (Icon, &'static str) {
    match read_only {
        None => (Icon::Compound, "Compound — open it"),
        Some(why @ ReadOnly::Locked) => (
            read_only_icon(why),
            "Locked compound — open it; Unlock from this node's menu or its pane",
        ),
        Some(why @ ReadOnly::Follows) => (
            read_only_icon(why),
            "Follows the library — open it; Make Local from this node's menu or its pane",
        ),
    }
}

/// The share of its steps the node has done; none of a stage with no steps.
fn fraction(step: NodeStep) -> f32 {
    let NodeStep { done, total, .. } = step;
    if total == 0 {
        return 0.0;
    }
    (done as f64 / total as f64) as f32
}

/// Select this node alone, and show the inspector.
fn inspect_button(ui: &mut Ui, node: NodeCtx<'_>, visibility: Visibility) {
    let theme = node.theme();
    let (graph, node_id) = (node.graph_ctx.graph(), node.node_id);
    IconButton::press(
        Icon::Inspect,
        wid::inspect_button(graph, node_id),
        theme.ink.text,
        "Inspect — values, status, log",
    )
    .visibility(visibility)
    .show(ui, theme)
    .on_click(ui, move |_| {
        UiAction::edit(
            graph,
            GraphIntent::SetSelection {
                to: BTreeSet::from([ItemId::Node(node_id)]),
            },
        )
    })
    .on_click(ui, |_| {
        UiAction::Document(DocumentRequest::Show(PaneKind::Inspector.tab()))
    });
}

/// Show this node's image in the viewer that follows, and run what it takes: on while an open viewer
/// shows it.
fn view_button(
    ui: &mut Ui,
    node: NodeCtx<'_>,
    program_id: ProgramId,
    viewed: bool,
    visibility: Visibility,
) {
    let theme = node.theme();
    IconButton::press(
        Icon::View,
        wid::view_button(node.graph_ctx.graph(), node.node_id),
        theme.ink.text,
        "Show in the viewer",
    )
    .visibility(visibility)
    .selected(viewed)
    .show(ui, theme)
    .on_click(ui, move |_| {
        UiAction::Document(DocumentRequest::ViewNode(program_id))
    })
    .on_click(ui, move |_| {
        UiAction::App(AppCommand::Run(RunCommand::View(program_id)))
    });
}

/// Exclude a sink from graph runs: on while the node is disabled.
fn disable_button(ui: &mut Ui, node: NodeCtx<'_>, visibility: Visibility) {
    let theme = node.theme();
    let (graph, node_id, disabled) = (node.graph_ctx.graph(), node.node_id, node.disabled());
    IconButton::press(
        Icon::Disable,
        wid::of_node("disable_button", node.graph_ctx.graph(), node.node_id),
        theme.ink.muted,
        "Disable — exclude this sink from graph runs",
    )
    .visibility(visibility)
    .selected(disabled)
    .disabled(node.read_only())
    .show(ui, theme)
    .on_click(ui, move |_| {
        UiAction::edit(
            graph,
            GraphIntent::SetNodeProperty {
                node_id,
                to: NodeProperty::Disabled(!disabled),
            },
        )
    });
}

/// The cache button and its menu: how long RAM keeps the output (a row per choice, current picked),
/// whether disk saves it, and clearing what the node and the nodes after it hold. On while the node
/// keeps its output otherwise than by default.
fn cache_button(ui: &mut Ui, node: NodeCtx<'_>, cache: CacheMode, visibility: Visibility) {
    let theme = node.theme();
    let wid = cache_button_wid(node.graph_ctx.graph(), node.node_id);
    let trigger = IconButton::press(
        Icon::Cache,
        wid,
        theme.badge.cache,
        "Cache — how this node's output is kept across runs",
    )
    .visibility(visibility)
    .selected(cache != CacheMode::AUTO)
    .show(ui, theme);
    let read_only = node.read_only();
    let addr = node.addr();
    let set = move |to| {
        UiAction::edit(
            addr.graph,
            GraphIntent::SetNodeProperty {
                node_id: addr.node_id,
                to: NodeProperty::RuntimeCache(to),
            },
        )
    };
    Menu::below(&trigger).show(ui, |ui| {
        for (keep, label) in KEEP_ROWS {
            let row = MenuItem::new(label)
                .selected(cache.ram == keep)
                .disabled(read_only)
                .show(ui);
            if cache.ram != keep {
                row.on_click(ui, move |_| set(CacheMode { ram: keep, ..cache }));
            }
        }
        MenuSeparator::new().show(ui);
        let disk = !cache.disk;
        let save = MenuItem::new("Save to disk")
            .checked(cache.disk)
            .disabled(read_only)
            .show(ui)
            .on_click(ui, move |_| set(CacheMode { disk, ..cache }));
        // Turning the disk bit on publishes what the node already holds in RAM, without which the
        // value would reach disk only when the node next recomputed.
        if disk {
            save.on_click(ui, move |_| {
                UiAction::App(AppCommand::Run(RunCommand::FlushCache(addr)))
            });
        }
        MenuSeparator::new().show(ui);
        MenuItem::new("Clear cache")
            .show(ui)
            .on_click(ui, move |_| {
                UiAction::App(AppCommand::Run(RunCommand::EvictCache(addr)))
            });
    });
}

/// The cache menu's rows for how long RAM keeps an output, in the order a person reads them: the
/// default first.
const KEEP_ROWS: [(Keep, &str); 3] = [
    (Keep::Auto, "Keep while memory allows"),
    (Keep::Always, "Always keep in RAM"),
    (Keep::Never, "Don't keep"),
];

fn cache_button_wid(graph: GraphId, node_id: NodeId) -> WidgetId {
    wid::of_node("cache_button", graph, node_id)
}

/// The node title, an inline-renamable label. Double-click swaps it for a `TextEdit`; commit emits
/// [`GraphIntent::RenameNode`]; a single click selects (the label would otherwise swallow the
/// body's click). Read-only on a ghost node, whose record is a frozen snapshot, and in a compound
/// that takes no edit.
fn title(ui: &mut Ui, record: &NodeRecord<'_>) {
    let node = record.node;
    let (graph, node_id) = (node.graph_ctx.graph(), node.node_id);
    let title = EditableLabel::new(node.name())
        .id(wid::rename(graph, node_id))
        .style(&node.theme().flat_text_edit)
        .bold()
        .max_chars(format::NAME_MAX_CHARS)
        .editable(!node.ghost() && !node.read_only())
        .min_size((NODE_NAME_MIN_WIDTH, 0.0))
        .show(ui)
        .on_commit(ui, move |to| {
            UiAction::edit(graph, GraphIntent::RenameNode { node_id, to })
        });
    if !EditableLabel::is_editing(ui, title.id) {
        let item = ItemId::Node(node_id);
        handle::drags(ui, title, graph, Grip::Item(item));
        title.on_click(ui, move |click| UiAction::Canvas {
            graph,
            action: CanvasAction::Select {
                item,
                mode: ClickMode::with_shift(click.mods.contains(Modifiers::SHIFT)),
            },
        });
    }
}

#[cfg(test)]
mod tests;
