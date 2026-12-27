//! Node header: the title and the node's controls (run, kind mark, disable, cache menu and inspect)
//! in one row, drawn as the first child of each node body by
//! [`crate::gui::pane::graph_ui::node_ui::NodeUi`] over a rule that divides it from the ports. What
//! each control does is this module's business; how one looks belongs to [`IconButton`].

use std::collections::BTreeSet;

use crate::gui::ui_action::Ui;
use palantir::{
    Configure, EditableLabel, Menu, MenuItem, MenuSeparator, Modifiers, Panel, Separator, SizeSpec,
    VAlign, WidgetId,
};

use scenarium::{CacheMode, GraphId, Keep, NodeId, TriggerPort};

use crate::core::document::compound_side::ReadOnly;
use crate::core::document::item_id::ItemId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::core::edit::graph_intent::node_property::NodeProperty;
use crate::gui::command::pane_kind::PaneKind;
use crate::gui::format;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::app_command::RunCommand;
use crate::gui::frame::requests::Requests;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::node_ui::card;
use crate::gui::pane::graph_ui::node_ui::node_record::NodeRecord;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::PortKind;
use crate::gui::theme::color;
use crate::gui::theme::hover::Hover;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::icon_button::IconButton;
use crate::gui::widgets::port_glyph::PortGlyph;
use crate::gui::widgets::support;

/// The title's width floor, so a short name stays an easy double-click target and the editor
/// doesn't collapse when the draft is emptied.
const NODE_NAME_MIN_WIDTH: f32 = 40.0;

/// A node's own trigger, the first item of its header row: an event-colored arrow into the node,
/// hung on its left edge at the header's middle as an input port's circle hangs on its row. It is a
/// drop target and drag source for an event wire (see `SubscriptionUi`); `hover` tints it as drop
/// feedback. A node that lost its trigger to a ghost subscription shows its ghost there instead,
/// dimmed, where nothing starts or lands.
fn own_trigger(ui: &mut Ui, record: &NodeRecord<'_, '_>) {
    let node = record.node;
    let (theme, graph, own) = (
        node.theme(),
        node.graph_ctx.graph(),
        TriggerPort::from(node.node_id),
    );
    let geometry = record.stage.ctx.geometry();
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
            node.tooltips().then_some(
                "A subscription kept as a ghost ends here: this node no longer has a trigger",
            ),
        )
    } else {
        return;
    };
    PortGlyph::arrow(
        wid,
        theme.port.size,
        theme.port.paint(Hover::from(hovered), ink),
    )
    .margin(theme.port_margin(PortKind::Input, theme.port.radius()))
    .tooltip(tooltip)
    .show(ui, theme);
}

/// The header row: the node's own trigger, the run button, the title and its kind or compound mark,
/// then, pinned right by a `FILL` spacer, the disable, cache and inspect buttons.
pub(super) fn show(ui: &mut Ui, record: &mut NodeRecord<'_, '_>) {
    let (theme, node) = (record.node.theme(), record.node);
    Panel::hstack()
        .id_salt("header")
        .visibility(record.stage.ctx.words())
        .size(SizeSpec::FILL_W)
        .padding(card::band_padding(theme))
        .gap(theme.space.xs)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            own_trigger(ui, record);
            if let Some(program_id) = node.runnable()
                && run_button(ui, node)
            {
                record
                    .stage
                    .out
                    .push_app(AppCommand::Run(RunCommand::Node(program_id)));
            }
            title(ui, record);
            kind_mark(
                ui,
                node,
                wid::of_node("kind_mark", node.graph_ctx.graph(), node.node_id),
            );
            compound_mark(
                ui,
                node,
                wid::of_node("compound_mark", node.graph_ctx.graph(), node.node_id),
                record.stage.out,
            );
            support::hspacer(ui, "header_spacer");
            if node.can_disable() {
                disable_button(ui, record);
            }
            if node.cacheable() {
                cache_button(ui, record);
            }
            if IconButton::press(
                Icon::Inspect,
                wid::inspect_button(node.graph_ctx.graph(), node.node_id),
                theme.colors.accent,
                "Inspect — values, status, log",
            )
            .show(ui, theme)
            {
                // Select this node alone, and show the inspector.
                record.stage.out.push_graph(
                    record.node.graph_ctx.graph(),
                    GraphIntent::SetSelection {
                        to: BTreeSet::from([ItemId::Node(node.node_id)]),
                    },
                );
                record.stage.out.push_show(PaneKind::Inspector.tab());
            }
        });
    // The rule goes with the words: a node at the title level reads as one face.
    Separator::horizontal()
        .visibility(record.stage.ctx.words())
        .show(ui);
}

/// The one mark saying what kind of node this is, after its title on the node and in the inspector:
/// the sink icon for a sink, else the impure icon; the tooltip names every kind. Nothing for a node
/// of neither.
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

/// An instance's compound mark, after its title where a func's kind mark goes: the glyph alone says
/// whether the compound takes edits (small graph), is locked by its author (padlock) or follows the
/// library (chain). A press opens the compound, as a double-click on the body does, as Blender's
/// group node enters its group from the icon in its header. The rest of the card stays a node's: a
/// lock guards what lies inside the compound, while the instance's wiring, constants and cache live
/// in the graph that holds it.
pub(crate) fn compound_mark(ui: &mut Ui, node: NodeCtx<'_>, wid: WidgetId, out: &mut Requests) {
    let Some(compound) = node.compound() else {
        return;
    };
    let graph_ctx = node.graph_ctx;
    let (icon, tooltip) = compound_look(graph_ctx.document().sides[&compound].read_only());
    let theme = node.theme();
    if IconButton::press(icon, wid, theme.badge.kind, tooltip).show(ui, theme) {
        let through = graph_ctx.through().map(|path| path.child(node.node_id));
        out.push_enter(compound, through);
    }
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

/// Run to this node: muted at rest, the success ink under the pointer, as the press runs it.
fn run_button(ui: &mut Ui, node: NodeCtx<'_>) -> bool {
    let tooltip = if node.disabled() {
        "Run to this node once — temporarily override its disabled flag"
    } else {
        "Run to this node — execute its upstream cone and keep the output for preview"
    };
    let theme = node.theme();
    IconButton::press(
        Icon::Run,
        wid::of_node("run_button", node.graph_ctx.graph(), node.node_id),
        theme.status.success,
        tooltip,
    )
    .show(ui, theme)
}

/// Exclude a sink from graph runs: on while the node is disabled.
fn disable_button(ui: &mut Ui, record: &mut NodeRecord<'_, '_>) {
    let node = record.node;
    let theme = node.theme();
    if IconButton::press(
        Icon::Disable,
        wid::of_node("disable_button", node.graph_ctx.graph(), node.node_id),
        theme.ink.muted,
        "Disable — exclude this sink from graph runs",
    )
    .selected(node.disabled())
    .disabled(node.read_only())
    .show(ui, theme)
    {
        record.stage.out.push_graph(
            record.node.graph_ctx.graph(),
            GraphIntent::SetNodeProperty {
                node_id: node.node_id,
                to: NodeProperty::Disabled(!node.disabled()),
            },
        );
    }
}

/// The cache button and its menu: how long RAM keeps the output (a row per choice, current picked),
/// whether disk saves it, and clearing what the node and the nodes after it hold. On while the node
/// keeps its output otherwise than by default.
fn cache_button(ui: &mut Ui, record: &mut NodeRecord<'_, '_>) {
    let node = record.node;
    let theme = node.theme();
    let wid = cache_button_wid(node.graph_ctx.graph(), node.node_id);
    let cache = node
        .cache()
        .expect("a header shows the cache button of a node with a body");
    IconButton::press(
        Icon::Cache,
        wid,
        theme.badge.cache,
        "Cache — how this node's output is kept across runs",
    )
    .selected(cache != CacheMode::AUTO)
    .show(ui, theme);
    let trigger = ui.response_for(wid);
    let read_only = node.read_only();
    let graph = record.node.graph_ctx.graph();
    let set = |out: &mut Requests, to: CacheMode| {
        out.push_graph(
            graph,
            GraphIntent::SetNodeProperty {
                node_id: node.node_id,
                to: NodeProperty::RuntimeCache(to),
            },
        );
    };
    Menu::below(&trigger).show(ui, |ui| {
        for (keep, label) in KEEP_ROWS {
            if MenuItem::new(label)
                .selected(cache.ram == keep)
                .disabled(read_only)
                .show(ui)
                .clicked()
                && cache.ram != keep
            {
                set(record.stage.out, CacheMode { ram: keep, ..cache });
            }
        }
        MenuSeparator::new().show(ui);
        if MenuItem::new("Save to disk")
            .checked(cache.disk)
            .disabled(read_only)
            .show(ui)
            .clicked()
        {
            let save_disk = !cache.disk;
            set(
                record.stage.out,
                CacheMode {
                    disk: save_disk,
                    ..cache
                },
            );
            // Turning the disk bit on publishes what the node already holds in RAM, without
            // which the value would reach disk only when the node next recomputed.
            if save_disk {
                record
                    .stage
                    .out
                    .push_app(AppCommand::Run(RunCommand::FlushCache(node.addr())));
            }
        }
        MenuSeparator::new().show(ui);
        if MenuItem::new("Clear cache").show(ui).clicked() {
            record
                .stage
                .out
                .push_app(AppCommand::Run(RunCommand::EvictCache(node.addr())));
        }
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
fn title(ui: &mut Ui, record: &mut NodeRecord<'_, '_>) {
    let node = record.node;
    let mode = ClickMode::with_shift(ui.modifiers().contains(Modifiers::SHIFT));
    let title = EditableLabel::new(node.name())
        .id(wid::rename(node.graph_ctx.graph(), node.node_id))
        .style(&node.theme().flat_text_edit)
        .bold()
        .max_chars(format::NAME_MAX_CHARS)
        .editable(!node.ghost() && !node.read_only())
        .min_size((NODE_NAME_MIN_WIDTH, 0.0))
        .show(ui);
    if let Some(to) = title.committed_text {
        record.stage.out.push_graph(
            record.node.graph_ctx.graph(),
            GraphIntent::RenameNode {
                node_id: node.node_id,
                to,
            },
        );
    } else if !title.editing && title.response.clicked() {
        record.stage.out.extend_graph(
            record.node.graph_ctx.graph(),
            GraphIntent::click(mode, node.graph_ctx.selected(), ItemId::Node(node.node_id)),
        );
    }
}

#[cfg(test)]
mod tests;
