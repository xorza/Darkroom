//! The ports area of a node body, a grid: input port and label (col 0), the inline const editor
//! (col 1, so values line up regardless of label width), a fill spacer (col 2), and the output port
//! and label (col 3, right-aligned). Row `i` holds input `i` and output `i`. Drawn below the header
//! by [`crate::gui::pane::graph_ui::node_ui::NodeUi`]. The sensing glyph each cell terminates a
//! wire on is the shared [`PortGlyph`] widget's.

use std::iter;

use glam::Vec2;
use palantir::{
    Align, Configure, Grid, GridScope, InternedStr, Menu, MenuItem, Panel, Response, RgbaF32,
    Sense, Sizing, Spacing, Text, TextStyle, TextWrap, Track, VAlign, Visibility, WidgetId, fmt,
};
use scenarium::Binding;
use scenarium::{ConstValue, DataType, GraphId, InputPort};
use scenarium::{EventDecl, EventPort, Numbered, TriggerPort};
use scenarium::{GhostBinding, GhostSource, InputState};

use crate::core::document::port_ref::{PortKind, PortRef};
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;
use crate::core::preview_func;
use crate::gui::format::shown_value::ShownValue;
use crate::gui::format::type_label::TypeLabel;
use crate::gui::frame::canvas_action::{CanvasAction, PressAction};
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::ghost_port::{GhostEvent, GhostPort, GhostTrigger, PortLabel};
use crate::gui::graph_ctx::input_ctx::InputCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::graph_ctx::output_ctx::OutputCtx;
use crate::gui::pane::graph_ui::handle;
use crate::gui::pane::graph_ui::node_ui::card;
use crate::gui::pane::graph_ui::node_ui::node_record::NodeRecord;
use crate::gui::pane::graph_ui::node_ui::port_glyph;
use crate::gui::pane::graph_ui::node_ui::port_glyph::PortGlyph;
use crate::gui::pane::graph_ui::scene::glyph::Glyph;
use crate::gui::pane::graph_ui::wid;
use crate::gui::pane::node_parts::const_editor::ConstField;
use crate::gui::pane::node_parts::input_field::{self, InputField};
use crate::gui::theme::Theme;
use crate::gui::theme::color;
use crate::gui::theme::hover::Hover;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::support;

/// Grid columns: inputs (hug), input values (hug, capped at `max_width` so a very long editor
/// ellipsizes; every editor fills it), a fill spacer, then outputs (hug). Outputs sit in a hug
/// column because a `fill` column contributes 0 to a hug-sized grid and would collapse, spilling
/// them out of the node (palantir `grid_hug_grid_collapses_empty_fill_tracks`). The spacer claims
/// any width beyond the ports.
const COL_INPUT: u16 = 0;
const COL_VALUE: u16 = 1;
const COL_SPACER: u16 = 2;
const COL_OUTPUT: u16 = COL_SPACER + 1;

pub(super) fn show(ui: &mut Ui, record: &NodeRecord<'_>, row_tracks: &mut Vec<Track>) {
    let (theme, node) = (record.node.theme(), record.node);
    // Events list under the outputs in the same column, a row per output and per event; ghost ports
    // list under the declared ones on their side.
    let row_count = (input_rows(node)
        + node.trigger_rows().len()
        + node.ghost_inputs().count()
        + node.ghost_triggers().count())
    .max(
        node.outputs().len()
            + node.events().len()
            + node.ghost_outputs().count()
            + node.ghost_events().count(),
    );
    if row_count == 0 {
        return;
    }
    // Fixed-height rows keep ports uniform with or without an editor; every row takes the same
    // track, so the buffer is rebuilt only when a node needs more rows or the height moves.
    let track = Track::fixed(theme.row_height());
    if row_tracks.len() < row_count || row_tracks.first() != Some(&track) {
        row_tracks.clear();
        row_tracks.resize(row_count, track);
    }
    Grid::new()
        .width(Sizing::FILL)
        .cols(&[
            Track::HUG,
            Track::HUG.with_max(theme.const_editor.max_width),
            Track::FILL,
            Track::HUG,
        ])
        .rows(&row_tracks[..row_count])
        .line_gap(theme.port.gap)
        .gap(theme.port.cols_gap)
        .padding(Spacing::new(
            theme.port.col_pad_x,
            theme.port.gap,
            theme.port.col_pad_x,
            theme.port.gap,
        ))
        .show(ui, |grid| {
            input_cells(grid, record);
            output_cells(grid, record);
        });
}

/// The rows the declared inputs take: none on a preview, whose value enters on its title row and
/// whose Display lies over its picture.
fn input_rows(node: NodeCtx<'_>) -> usize {
    if node.preview() {
        0
    } else {
        node.inputs().len()
    }
}

/// A port's hover tooltip: its `description` (empty when the func declares none) above a dimmer
/// type line, else just the type.
#[derive(Debug, Clone, Copy)]
struct PortTooltip<'a> {
    description: &'a str,
    data_type: DataType,
}

impl PortTooltip<'_> {
    /// The tooltip for a port of `record`'s node, interned into this pass's text arena so no `String`
    /// sits between. Built only for the node under the pointer; `None` off it, which
    /// [`support::tooltip_after`] and [`LabelText`] take as "no tooltip".
    fn intern(self, ui: &mut Ui, record: &NodeRecord<'_>) -> Option<InternedStr> {
        let Self {
            description,
            data_type,
        } = self;
        if !record.hovered() {
            return None;
        }
        let node_ctx = record.node;
        let type_label = TypeLabel {
            graphs: &node_ctx.graph_ctx.document().graphs,
            library: node_ctx.graph_ctx.app.library,
            data_type,
        };
        Some(if description.is_empty() {
            fmt!(ui, "{type_label}")
        } else {
            fmt!(ui, "{description}\n{type_label}")
        })
    }
}

/// A port's label `name` with `tooltip` (its data type) as hover tooltip; `None` means none, as
/// [`PortTooltip::intern`] answers off the hovered node. `words` hides it at the title level.
#[derive(Debug, Clone, Copy)]
struct LabelText<'a> {
    name: &'a str,
    tooltip: Option<InternedStr>,
    words: Visibility,
}

impl LabelText<'_> {
    /// Opts into [`Sense::HOVER`] rather than capturing clicks: the label needs a tooltip anchor,
    /// but the node body below owns selection and drag. Muted ink.
    fn show(self, ui: &mut Ui, theme: &Theme) {
        let label = Text::new(self.name)
            .style(&label_style(theme))
            .visibility(self.words)
            .sense(Sense::HOVER)
            .show(ui);
        support::tooltip_after(ui, &label, self.tooltip);
    }
}

fn input_cells(grid: &mut GridScope<'_, Ui>, record: &NodeRecord<'_>) {
    let node = record.node;
    let input_count = input_rows(node);
    for input in node.inputs().take(input_count) {
        let row = grid_row(input.idx());
        grid.cell((row, COL_INPUT), |ui| {
            input_cell(ui, record, input, NamedBy::Label);
        });
        grid.cell((row, COL_VALUE), |ui| value_cell(ui, record, input));
    }
    for (idx, trigger) in node.trigger_rows().iter().enumerate() {
        let row = TriggerRow {
            trigger: TriggerPort::new(node.node_id, trigger.id),
            name: &trigger.name,
        };
        grid.cell((grid_row(input_count + idx), COL_INPUT), |ui| {
            row.show(ui, record);
        });
    }
    let declared = input_count + node.trigger_rows().len();
    let ghosts = node
        .ghost_inputs()
        .map(GhostRowPort::Data)
        .chain(node.ghost_triggers().map(GhostRowPort::Trigger));
    for (idx, ghost) in ghosts.enumerate() {
        GhostRow {
            row: declared + idx,
            ghost,
        }
        .show(grid, record);
    }
}

fn output_cells(grid: &mut GridScope<'_, Ui>, record: &NodeRecord<'_>) {
    let node = record.node;
    let output_count = node.outputs().len();
    for output in node.outputs() {
        grid.cell((grid_row(output.idx()), COL_OUTPUT), |ui| {
            output_cell(ui, record, output);
        });
    }
    for (idx, event) in node.events().iter().enumerate() {
        grid.cell((grid_row(output_count + idx), COL_OUTPUT), |ui| {
            EventRow { event }.show(ui, record);
        });
    }
    let declared = output_count + node.events().len();
    let ghosts = node
        .ghost_outputs()
        .map(GhostRowPort::Data)
        .chain(node.ghost_events().map(GhostRowPort::Event));
    for (idx, ghost) in ghosts.enumerate() {
        GhostRow {
            row: declared + idx,
            ghost,
        }
        .show(grid, record);
    }
}

fn grid_row(idx: usize) -> u16 {
    u16::try_from(idx).expect("a node's rows fit the grid's u16 index")
}

/// Opens `menu`'s context menu where `response` is secondary-clicked: the cell's or its port
/// circle's, as the glyph consumes hits over its rect and nothing bubbles to the cell.
fn opens_port_menu(ui: &mut Ui, response: Response, graph: GraphId, menu: WidgetId) {
    response.on_right_click(ui, move |click| UiAction::Canvas {
        graph,
        action: CanvasAction::Press(PressAction::OpenPortMenu { menu, at: click.at }),
    });
}

/// A double click on `response` toggles what `port` holds: clear it, a ghost included, or seed the
/// default constant when unbound.
fn toggles_binding(ui: &mut Ui, response: Response, graph: GraphId, port: InputPort) {
    response.on_double_click(ui, move |_| UiAction::Canvas {
        graph,
        action: CanvasAction::Press(PressAction::ToggleBinding(port)),
    });
}

const fn label_style(theme: &Theme) -> TextStyle {
    theme.text.body.with_color(theme.port.label)
}

/// What tells an input's circle from another's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NamedBy {
    /// The port's name beside it.
    Label,
    /// The node's title on its row, as a preview's one wired input.
    Title,
}

/// The input a preview shows, a circle on its title row: the card has no row of its own for it.
pub(super) fn preview_input(ui: &mut Ui, record: &NodeRecord<'_>) {
    let value = record
        .node
        .input(preview_func::VALUE_PORT)
        .expect("a preview declares the value it shows");
    input_cell(ui, record, value, NamedBy::Title);
}

/// An input's port circle and label, plus the right-click binding menu. The circle's `WidgetId` is
/// `wid::port_circle(port)`, so `CanvasGeometry`, snap and draw reconstruct it.
fn input_cell(ui: &mut Ui, record: &NodeRecord<'_>, input: InputCtx<'_>, named_by: NamedBy) {
    let (node_ctx, draw_ctx) = (record.node, record.draw_ctx);
    let theme = node_ctx.theme();
    let port = PortRef::from(input.port());
    let tooltip = PortTooltip {
        description: input.description(),
        data_type: input.data_type(),
    }
    .intern(ui, record);
    let label = (named_by == NamedBy::Label).then(|| LabelText {
        name: input.name(),
        tooltip,
        words: draw_ctx.words(),
    });
    // The glyph takes back its cell's gap to the label; with none, the cell takes back its row's.
    let gap = theme.space.xs;
    let title_gap = match named_by {
        NamedBy::Label => 0.0,
        NamedBy::Title => -gap,
    };
    let fill = node_ctx.theme().port.paint(
        Hover::from(draw_ctx.is_hovered(port)),
        node_ctx.graph_ctx.port_color(input.data_type()),
    );
    // Flag a port only once a run failed on it, so it doesn't flip as you bind/unbind: the run
    // named the exact ports it could not feed, and only while the node's status is that verdict. A
    // ring in the warning ink around the type's own hue keeps the type readable. A required input's
    // port reads bigger: a disc of the footprint an optional input's circle and ring take; an
    // optional one is the plain circle in a ring of the body's fill.
    let (diameter, outline) = if input.missing() {
        (theme.port.size, Some(theme.status.warning))
    } else if input.required() {
        (
            port_glyph::enlarged_diameter(theme.port.size, theme.stroke.line),
            None,
        )
    } else {
        (theme.port.size, Some(theme.card.fill))
    };
    let margin = card::port_margin(theme, PortKind::Input, diameter * 0.5);
    let wid = wid::port_circle(record.node.graph_ctx.graph(), port);
    // The label area answers a double-click of its own, as the circle has its own id; also the
    // context-menu anchor.
    let cell = Panel::hstack()
        .id(wid::input_cell(record.node.graph_ctx.graph(), port))
        .align(Align::LEFT)
        .margin(Spacing::ZERO.with_right(title_gap))
        .gap(gap)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            let show_label = |ui: &mut Ui| {
                if let Some(label) = label {
                    label.show(ui, theme);
                }
            };
            // A const-only input can't be wired, so it has no wire anchor: just the label.
            if input.const_only() {
                show_label(ui);
                None
            } else {
                let mut circle = PortGlyph::circle(wid, diameter, fill)
                    .margin(margin)
                    .tooltip(tooltip);
                if let Some(color) = outline {
                    circle = circle.outline(color);
                }
                if input.data_type() == DataType::Any {
                    circle = circle.hollow();
                }
                let glyph = circle.show(ui, theme);
                show_label(ui);
                Some(glyph)
            }
        });
    let glyph = cell.inner;
    let menu_wid = cell.id;
    let read_only = node_ctx.read_only();
    let graph = node_ctx.graph_ctx.graph();
    for response in iter::once(cell.making()).chain(glyph) {
        opens_port_menu(ui, response, graph, menu_wid);
        if !read_only {
            toggles_binding(ui, response, graph, input.port());
        }
    }
    if let Some(glyph) = glyph {
        handle::drags(ui, glyph, graph, Grip::Port(port));
    }
    Menu::for_id(menu_wid).show(ui, |ui| {
        let port = input.port();
        let set =
            move |to: Option<Binding>| UiAction::edit(graph, GraphIntent::set_input(port, to));
        let default = input.default();
        let can_set = !matches!(input.binding(), Some(Binding::Const(_))) && default.is_some();
        let row = MenuItem::new("Set constant")
            .disabled(read_only || !can_set)
            .show(ui);
        if let Some(value) = default {
            row.on_click(ui, move |_| set(Some(Binding::Const(value.clone()))));
        }
        // A ghost the graph can hold again, as its loop is gone, comes back as the wire or the
        // constant it was, through the gate as any bind.
        if let Some(ghost) = input.ghost() {
            let graph_ctx = node_ctx.graph_ctx;
            let restorable = graph_ctx
                .body()
                .admit_ghost(graph_ctx.scope(), input.port())
                .is_ok();
            let held = ghost.binding();
            MenuItem::new("Restore")
                .disabled(read_only || !restorable)
                .show(ui)
                .on_click(ui, move |_| set(Some(held.clone())));
        }
        MenuItem::new("Clear binding")
            .disabled(read_only || (input.binding().is_none() && input.ghost().is_none()))
            .show(ui)
            .on_click(ui, move |_| set(None));
    });
}

/// An input's value, column 1 of its row: the inline const editor for an input bound to a `Const`, the empty field for one bound
/// to nothing that could hold one, a ghost constant's kept value; a wired input's value is its
/// wire.
pub(super) fn value_cell(ui: &mut Ui, record: &NodeRecord<'_>, input: InputCtx<'_>) {
    let node_ctx = record.node;
    let value = match InputField::of(input) {
        InputField::Const(value) => Some(value),
        InputField::Empty => None,
        InputField::KeptConst(value) => {
            value_col(ui, record.draw_ctx.words(), input, |ui| {
                kept_value(ui, node_ctx.theme(), value);
            });
            return;
        }
        InputField::Wired(_) | InputField::Unwired | InputField::KeptWire => return,
    };
    let field = ConstField {
        theme: &node_ctx.theme().const_editor,
        wid: wid::const_editor(node_ctx.graph_ctx.graph(), input.port()),
    };
    let words = record.draw_ctx.words();
    value_col(ui, words, input, |ui| {
        input_field::record(ui, input, value, field);
    });
}

/// The value column's cell of `input`: filled, so every editor is the same width (the column hugs
/// the widest editor); `min_size` keeps a floor. Disabled on an input that takes no edit, so the
/// editor keeps its face and wears the disabled look, answering nothing, which the gate would
/// refuse.
fn value_col<R>(
    ui: &mut Ui,
    words: Visibility,
    input: InputCtx<'_>,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    Panel::hstack()
        .id_salt(("val", input.port().port))
        .visibility(words)
        .size(Sizing::FILL)
        .disabled(input.node().read_only())
        .child_align(VAlign::Center)
        .show(ui, body)
        .inner
}

/// Column 3: the output label and circle; the fill column pins it right and the circle overhangs
/// the edge.
fn output_cell(ui: &mut Ui, record: &NodeRecord<'_>, output: OutputCtx<'_>) {
    let (node_ctx, draw_ctx) = (record.node, record.draw_ctx);
    let theme = node_ctx.theme();
    let port = PortRef::from(output.port());
    let data_type = output.data_type();
    let fill = theme.port.paint(
        Hover::from(draw_ctx.is_hovered(port)),
        node_ctx.graph_ctx.port_color(data_type),
    );
    let tooltip = PortTooltip {
        description: output.description(),
        data_type,
    }
    .intern(ui, record);
    let wid = wid::port_circle(record.node.graph_ctx.graph(), port);
    let margin = card::port_margin(theme, PortKind::Output, theme.port.radius());
    let cell = Panel::hstack()
        .id_salt(("out", port.port()))
        .align(Align::RIGHT)
        .gap(theme.space.xs)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            LabelText {
                name: output.name(),
                tooltip,
                words: record.draw_ctx.words(),
            }
            .show(ui, theme);
            PortGlyph::circle(wid, theme.port.size, fill)
                .margin(margin)
                .tooltip(tooltip)
                .show(ui, theme)
        });
    let glyph = cell.inner;
    let menu_wid = cell.id;
    // An output may feed many inputs, so a double-click on its circle clears each consumer.
    let read_only = node_ctx.read_only();
    let (graph, output) = (node_ctx.graph_ctx.graph(), output.port());
    if !read_only {
        glyph.on_double_click(ui, move |_| UiAction::Canvas {
            graph,
            action: CanvasAction::Press(PressAction::ClearConsumers(output)),
        });
    }
    handle::drags(ui, glyph, graph, Grip::Port(port));
    opens_port_menu(ui, cell.making(), graph, menu_wid);
    opens_port_menu(ui, glyph, graph, menu_wid);
    // "Add preview" spawns an ordinary preview node already wired to this output. Hidden when
    // the library has no preview func.
    Menu::for_id(menu_wid).show(ui, |ui| {
        if preview_func::registered(node_ctx.graph_ctx.app.library).is_some() {
            // Off the port once its center is known (after the first frame); otherwise at the
            // origin.
            let pos = draw_ctx
                .geometry
                .center(node_ctx.graph_ctx.view(), port)
                .map_or(Vec2::ZERO, |center| center + PREVIEW_SPAWN_OFFSET);
            MenuItem::new("Add preview")
                .disabled(read_only)
                .show(ui)
                .on_click(ui, move |_| UiAction::AddPreview { graph, output, pos });
        }
    });
}

/// Where a preview lands relative to the port it was added from: clear of the node body and a
/// little above.
const PREVIEW_SPAWN_OFFSET: Vec2 = Vec2::new(80.0, -60.0);

/// One event (emitter) port row: the event name and an event-colored triangle glyph, right-aligned
/// and overhanging the node edge like a data output, in `COL_OUTPUT` below the data outputs. The
/// glyph senses drags so a wire can be pulled from it (see `SubscriptionUi`).
#[derive(Debug, Clone, Copy)]
struct EventRow<'a> {
    event: &'a Numbered<EventDecl>,
}

impl EventRow<'_> {
    fn show(self, ui: &mut Ui, record: &NodeRecord<'_>) {
        let Self { event } = self;
        let (node_ctx, draw_ctx) = (record.node, record.draw_ctx);
        let theme = node_ctx.theme();
        let node_id = node_ctx.node_id;
        let margin = card::port_margin(theme, PortKind::Output, theme.port.radius());
        let ev = EventPort::new(node_id, event.id);
        let wid = wid::event_glyph(node_ctx.graph_ctx.graph(), ev);
        let fill = theme
            .port
            .paint(Hover::from(draw_ctx.is_hovered(ev)), theme.port.event);
        let tooltip = record.hovered().then(|| fmt!(ui, "event: {}", event.name));
        Panel::hstack()
            .id_salt(("event", event.id))
            .align(Align::RIGHT)
            .gap(theme.space.xs)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                Text::new(event.name.as_str())
                    .style(&label_style(theme))
                    .visibility(draw_ctx.words())
                    .show(ui);
                let glyph = PortGlyph::arrow(wid, theme.port.size, fill)
                    .margin(margin)
                    .tooltip(tooltip)
                    .show(ui, theme);
                handle::drags(ui, glyph, node_ctx.graph_ctx.graph(), Grip::Event(ev));
            });
    }
}

/// One trigger an `Outputs` node hears, in the input column: the event arrow pointing in, where
/// a subscription inside the compound passes out as the interface event of its name.
#[derive(Debug)]
struct TriggerRow<'a> {
    trigger: TriggerPort,
    name: &'a str,
}

impl TriggerRow<'_> {
    fn show(self, ui: &mut Ui, record: &NodeRecord<'_>) {
        let Self { trigger, name } = self;
        let (node_ctx, draw_ctx) = (record.node, record.draw_ctx);
        let theme = node_ctx.theme();
        let margin = card::port_margin(theme, PortKind::Input, theme.port.radius());
        let wid = wid::trigger_glyph(node_ctx.graph_ctx.graph(), trigger);
        let fill = theme
            .port
            .paint(Hover::from(draw_ctx.is_hovered(trigger)), theme.port.event);
        let tooltip = record.hovered().then(|| fmt!(ui, "trigger: {name}"));
        Panel::hstack()
            .id_salt(("trigger", trigger.trigger))
            .align(Align::LEFT)
            .gap(theme.space.xs)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                let glyph = PortGlyph::arrow(wid, theme.port.size, fill)
                    .margin(margin)
                    .tooltip(tooltip)
                    .show(ui, theme);
                let graph = node_ctx.graph_ctx.graph();
                handle::drags(ui, glyph, graph, Grip::Trigger(trigger));
                Text::new(name)
                    .style(&label_style(theme))
                    .visibility(draw_ctx.words())
                    .show(ui);
            });
    }
}

#[derive(Debug, Clone, Copy)]
enum GhostRowPort<'a> {
    Data(GhostPort<'a>),
    Event(GhostEvent<'a>),
    Trigger(GhostTrigger<'a>),
}

/// What tells one ghost row from another.
#[derive(Debug, Clone, Copy)]
struct GhostLook<'a> {
    side: PortKind,
    glyph: Glyph,
    label: PortLabel<'a>,
    /// The hue of the type it had, or of an event.
    dot: RgbaF32,
    shape: fn(WidgetId, f32, RgbaF32) -> PortGlyph<'static>,
    /// The type a save kept of a data port.
    data_type: Option<DataType>,
    /// The input that holds something, and what.
    held: Option<(InputPort, &'a GhostBinding)>,
}

impl<'a> GhostRowPort<'a> {
    fn look(self, graph_ctx: GraphCtx<'_>) -> GhostLook<'a> {
        let event_dot = graph_ctx.app.theme.port.event;
        match self {
            Self::Data(GhostPort {
                port,
                label,
                data_type,
                held,
            }) => GhostLook {
                side: port.kind(),
                glyph: Glyph::GhostPort(port),
                label,
                dot: graph_ctx.ghost_color(data_type),
                shape: |wid, size, fill| PortGlyph::circle(wid, size, fill).hollow(),
                data_type,
                held: match port {
                    PortRef::Input(input) => held.map(|held| (input, held)),
                    PortRef::Output(_) => None,
                },
            },
            Self::Event(GhostEvent { event, label }) => GhostLook {
                side: PortKind::Output,
                glyph: Glyph::GhostEvent(event),
                label,
                dot: event_dot,
                shape: PortGlyph::arrow,
                data_type: None,
                held: None,
            },
            Self::Trigger(GhostTrigger { trigger, label }) => GhostLook {
                side: PortKind::Input,
                glyph: Glyph::GhostTrigger(trigger),
                label,
                dot: event_dot,
                shape: PortGlyph::arrow,
                data_type: None,
                held: None,
            },
        }
    }
}

/// One row for a port its node shows and its declaration does not: a hollow dot in the hue of
/// the type it had, where a ghost wire ends, and its name dimmed, or its number where no save
/// kept the name; an input's kept constant beside it. Nothing wires to it: a double-click on an
/// input's clears what it holds, as on a declared input.
#[derive(Debug, Clone, Copy)]
struct GhostRow<'a> {
    row: usize,
    ghost: GhostRowPort<'a>,
}

impl GhostRow<'_> {
    fn show(self, grid: &mut GridScope<'_, Ui>, record: &NodeRecord<'_>) {
        let Self { row, ghost } = self;
        let (node_ctx, draw_ctx) = (record.node, record.draw_ctx);
        let (graph_ctx, theme) = (node_ctx.graph_ctx, node_ctx.theme());
        let graph = graph_ctx.graph();
        let words = draw_ctx.words();
        let ink = color::wash(theme.port.label, theme.tint.ghost, theme.card.fill);
        let GhostLook {
            side,
            glyph,
            label: port_label,
            dot,
            shape,
            data_type,
            held,
        } = ghost.look(graph_ctx);
        let hover = Hover::from(draw_ctx.is_hovered(glyph));
        let fill = theme.port.paint(hover, dot);
        let ui = grid.ui();
        let tooltip = record
            .hovered()
            .then(|| match (data_type, node_ctx.ghost()) {
                (Some(data_type), _) => {
                    let type_label = TypeLabel {
                        graphs: &graph_ctx.document().graphs,
                        library: graph_ctx.app.library,
                        data_type,
                    };
                    fmt!(ui, "{type_label}\nkept as a ghost")
                }
                (None, true) => fmt!(ui, "kept while the node is a ghost"),
                (None, false) => fmt!(ui, "no longer a port of this node, kept as a ghost"),
            });
        let label = |ui: &mut Ui| {
            let style = theme.text.body.with_color(ink);
            Text::new(fmt!(ui, "{port_label}"))
                .style(&style)
                .visibility(words)
                .show(ui);
        };
        let margin = card::port_margin(theme, side, theme.port.radius());
        let dot = |ui: &mut Ui| {
            shape(glyph.wid(graph), theme.port.size, fill)
                .margin(margin)
                .tooltip(tooltip)
                .show(ui, theme)
        };
        let (col, align) = match side {
            PortKind::Input => (COL_INPUT, Align::LEFT),
            PortKind::Output => (COL_OUTPUT, Align::RIGHT),
        };
        let cell = grid.cell((grid_row(row), col), |ui| {
            Panel::hstack()
                .id_salt(("ghost", glyph))
                .align(align)
                .gap(theme.space.xs)
                .child_align(VAlign::Center)
                .show(ui, |ui| match side {
                    PortKind::Input => {
                        let dot = dot(ui);
                        label(ui);
                        dot
                    }
                    PortKind::Output => {
                        label(ui);
                        dot(ui)
                    }
                })
        });
        let Some((input, held)) = held else {
            return;
        };
        if let GhostSource::Const(value) = &held.source {
            grid.cell((grid_row(row), COL_VALUE), |ui| {
                Panel::hstack()
                    .id_salt(("ghost_value", glyph))
                    .visibility(words)
                    .size(Sizing::FILL)
                    .child_align(VAlign::Center)
                    .show(ui, |ui| kept_value(ui, theme, value))
            });
        }
        let read_only = node_ctx.read_only();
        let menu_wid = cell.id;
        let ui = grid.ui();
        for response in [cell.making(), cell.inner] {
            opens_port_menu(ui, response, graph, menu_wid);
            if !read_only {
                toggles_binding(ui, response, graph, input);
            }
        }
        Menu::for_id(menu_wid).show(ui, |ui| {
            // Re-home: what the ghost held moves to an input of the node that takes it, in one
            // entry. Only the inputs the gate admits it on are offered.
            for target in rehome_targets(node_ctx, held) {
                let (to, binding) = (target.port(), held.binding());
                MenuItem::new(fmt!(ui, "Move to {}", target.name()))
                    .disabled(read_only)
                    .show(ui)
                    .on_click(ui, move |_| {
                        let mut plan = Plan::default();
                        plan.graph(
                            graph,
                            [
                                GraphIntent::set_input(to, binding.clone()),
                                GraphIntent::set_input(input, None),
                            ],
                        );
                        UiAction::Document(DocumentRequest::Plan { graph, plan })
                    });
            }
            MenuItem::new("Clear")
                .disabled(read_only)
                .show(ui)
                .on_click(ui, move |_| {
                    UiAction::edit(graph, GraphIntent::set_input(input, None))
                });
        });
    }
}

/// The inputs of `node` that would take what `ghost` held, a wire or a constant: each declared
/// input that holds nothing and that the edit gate's admission passes. What a ghost port's menu
/// offers to move it to.
fn rehome_targets<'a>(
    node: NodeCtx<'a>,
    ghost: &'a GhostBinding,
) -> impl Iterator<Item = InputCtx<'a>> + 'a {
    let graph_ctx = node.graph_ctx;
    let (body, scope) = (graph_ctx.body(), graph_ctx.scope());
    let binding = ghost.binding();
    node.inputs().filter(move |target| {
        let port = target.port();
        body.input_state(port) == InputState::Unbound
            && body.admit_bind(scope, port, &binding).is_ok()
    })
}

/// A ghost constant as its row shows it, dimmed: what was set, which nothing reads now.
fn kept_value(ui: &mut Ui, theme: &Theme, value: &ConstValue) {
    let ink = color::wash(theme.port.label, theme.tint.ghost, theme.card.fill);
    let style = theme.text.body.with_color(ink);
    Text::new(fmt!(ui, "kept {}", ShownValue(value)))
        .style(&style)
        .text_wrap(TextWrap::Ellipsis)
        .show(ui);
}

#[cfg(test)]
mod tests;
