//! The inspector pane: one node — its identity, run status, inputs, outputs and log — at UI
//! scale, in a dock tab ([`crate::core::document::tab_ref::TabRef::Inspector`]).
//!
//! The `Selection` tab follows the selection and the node header's inspect button opens it; its
//! pin holds that tab on the one node, with which it closes. Outputs show only their
//! label. Nothing here reads a runtime value — a preview node is how you look at one.
//!
//! - **The inspector edits.** An input's row records the node's own field, through
//!   [`input_field`], so a value is set at the interface's size at any zoom; a wired input names
//!   its producer. As Blender's Sidebar holds the properties of the selected node
//!   ([nodes](https://docs.blender.org/manual/en/latest/interface/controls/nodes/introduction.html)),
//!   and Houdini's parameter pane and Nuke's Properties do. Refused: a summary beside the node's
//!   fields, which left a 16 px field as the one place a value changed; a second set of
//!   editors, which would drift from the node's.

use palantir::{
    Block, Chrome, ClipMode, Configure, Panel, RgbaF32, Scroll, Sense, SizeSpec, Sizing, Spacing,
    Text, TextInput, TextStyle, TextWrap, VAlign, WidgetId, fmt,
};
use scenarium::{LogLevel, NodeAddr};

use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::tab_ref::TabRef;
use crate::core::worker_record::ExecStatus;
use crate::gui::format::shown_value::{ShownValue, UNSET};
use crate::gui::format::type_label::TypeLabel;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::input_ctx::InputCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::interface_table::InterfaceTable;
use crate::gui::pane::node_parts::compound_mark;
use crate::gui::pane::node_parts::const_editor::ConstField;
use crate::gui::pane::node_parts::input_field::{self, InputField};
use crate::gui::pane::node_parts::run_status::RunStatus;
use crate::gui::pane::port_dot::PortDot;
use crate::gui::port_ref::PortRef;
use crate::gui::theme::Theme;
use crate::gui::theme::color;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::icon_button::IconButton;
use crate::gui::widgets::support;

/// Most recent log lines shown per node, so the pane stays bounded.
const LOG_LINE_CAP: usize = 20;

/// Record the inspector tab showing `target`. Its pin holds the tab on the node.
pub(crate) fn show(ui: &mut Ui, ctx: GraphCtx<'_>, target: InspectTarget) {
    let theme = ctx.theme();
    Scroll::vertical()
        .id(scroll_wid(target))
        .size(SizeSpec::FILL)
        .show(ui, |ui| {
            Panel::vstack()
                .id_salt("inspector_body")
                .size(SizeSpec::FILL_W)
                .padding(theme.pane_padding())
                .gap(theme.space.lg)
                .show(ui, |ui| {
                    if let Some(node) = inspected(ctx, target) {
                        body(ui, node, target);
                    } else {
                        let style = support::muted_text(ui, theme, theme.font.body);
                        Text::new("Select one node to inspect it.")
                            .style(&style)
                            .show(ui);
                    }
                });
        });
}

/// The node `target` shows: the pinned one, or the selection's only node.
fn inspected(ctx: GraphCtx<'_>, target: InspectTarget) -> Option<NodeCtx<'_>> {
    let node_id = match target {
        InspectTarget::Node { addr, .. } => addr.node_id,
        InspectTarget::Selection => ctx.view().only_selected_node()?,
    };
    ctx.node(node_id)
}

fn body(ui: &mut Ui, node: NodeCtx<'_>, target: InspectTarget) {
    let theme = node.theme();
    let logs = node.logs();
    let error = error_message(node.exec_status());
    let base = inspector_wid(target, node.addr());
    Panel::vstack()
        .id_salt("inspector_header")
        .size(SizeSpec::FILL_W)
        .gap(theme.space.xxs)
        .show(ui, |ui| {
            // One row as tall as a port row, its chip and pin centered on the title, the kind
            // mark after the title as on the node.
            Panel::hstack()
                .id(base.with("title"))
                .size((Sizing::FILL, theme.row_height()))
                .gap(theme.space.xs)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    Text::new(node.name())
                        .id(base.with("title_text"))
                        .style(&support::title_text(ui, theme))
                        .text_wrap(TextWrap::Ellipsis)
                        .show(ui);
                    kind_mark(ui, node, base.with("kind_mark"));
                    compound_mark::show(ui, node, base.with("compound_mark"));
                    support::hspacer(ui, "inspector_title_spacer");
                    status_chip(ui, theme, base.with("status"), node.exec_status());
                    if target == InspectTarget::Selection && !node.ghost() {
                        let held = TabRef::Inspector(InspectTarget::Node {
                            addr: node.addr(),
                            through: node.graph_ctx.through(),
                        });
                        IconButton::press(
                            Icon::Pin,
                            base.with("pin"),
                            theme.ink.text,
                            "Pin — keep this tab on this node",
                        )
                        .show(ui, theme)
                        .on_click(ui, move |_| UiAction::Pin(held));
                    }
                });
            // The kind line earns its row only when it says something the title doesn't: an
            // unrenamed node repeats its func name.
            if !node.kind_label().eq_ignore_ascii_case(node.name()) {
                line(
                    ui,
                    node.kind_label(),
                    support::muted_text(ui, theme, theme.font.caption),
                );
            }
            // What a ghost node was, where a save kept it: its func's name and category, to find
            // the build or the plugin that has it.
            if let Some(saved) = node.saved() {
                let was = if saved.category.is_empty() {
                    fmt!(ui, "was {}", saved.name)
                } else {
                    fmt!(ui, "was {} \u{b7} {}", saved.name, saved.category)
                };
                line(ui, was, support::muted_text(ui, theme, theme.font.caption));
            }
        });
    // The failure's cause under the header turns a generic status into an actionable message (e.g.
    // "no light frames provided").
    if let Some(message) = error {
        error_callout(ui, theme, base.with("error"), message);
    }
    if !node.description().is_empty() {
        line(
            ui,
            node.description(),
            TextStyle {
                color: theme.port.label,
                ..support::body_text(ui, theme)
            },
        );
    }

    let (library, graphs) = (node.graph_ctx.library(), &node.graph_ctx.document().graphs);
    let type_label = |data_type| TypeLabel {
        graphs,
        library,
        data_type,
    };
    let inputs = node.inputs();
    if inputs.len() > 0 {
        section(ui, theme, "Inputs", None, |ui| {
            for input in inputs {
                let wid = port_wid(base, PortRef::from(input.port()));
                InspectedPort {
                    wid,
                    name: input.name(),
                    dot: if input.const_only() {
                        PortDot::BLANK
                    } else {
                        PortDot::of(node.graph_ctx, input.data_type())
                    },
                    type_label: type_label(input.data_type()),
                }
                .show(ui, theme, |ui| {
                    input_value(ui, input, wid.with("value"));
                });
            }
        });
    }
    let outputs = node.outputs();
    if outputs.len() > 0 {
        section(ui, theme, "Outputs", None, |ui| {
            for output in outputs {
                let wid = port_wid(base, PortRef::from(output.port()));
                let type_label = type_label(output.data_type());
                InspectedPort {
                    wid,
                    name: output.name(),
                    dot: PortDot::of(node.graph_ctx, output.data_type()),
                    type_label,
                }
                .show(ui, theme, |ui| {
                    let text = fmt!(ui, "{type_label}");
                    value_text(ui, theme, wid.with("value"), text);
                });
            }
        });
    }
    if let Some(compound) = node.shows_interface() {
        let table = InterfaceTable {
            wid: base.with(compound),
            graph_ctx: node.graph_ctx,
            compound,
        };
        table.show(ui);
    }
    // This node's lines from the last run, level-colored, capped to the most recent few, under a
    // heading of their own so they read as the run's record, not as the node's fields.
    if !logs.is_empty() {
        let shown = &logs[logs.len().saturating_sub(LOG_LINE_CAP)..];
        let cut = (shown.len() < logs.len()).then_some((shown.len(), logs.len()));
        section(ui, theme, "Log", cut, |ui| {
            for entry in shown {
                line(
                    ui,
                    &entry.message,
                    TextStyle {
                        color: log_color(theme, entry.level),
                        ..support::figure_text(ui, theme)
                    },
                );
            }
        });
    }
}

/// One group of the pane: its heading, how many of its rows show where that is not all, then the
/// rows.
fn section(
    ui: &mut Ui,
    theme: &Theme,
    heading: &'static str,
    cut: Option<(usize, usize)>,
    rows: impl FnOnce(&mut Ui),
) {
    Panel::vstack()
        .id_salt(heading)
        .size(SizeSpec::FILL_W)
        .gap(theme.space.xs)
        .show(ui, |ui| {
            Panel::hstack()
                .id_salt("heading")
                .size(SizeSpec::FILL_W)
                .gap(theme.space.sm)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    Text::new(heading)
                        .style(&support::heading_text(ui, theme))
                        .show(ui);
                    if let Some((shown, all)) = cut {
                        Text::new(fmt!(ui, "last {shown} of {all}"))
                            .style(&support::muted_text(ui, theme, theme.font.caption))
                            .show(ui);
                    }
                });
            rows(ui);
        });
}

/// The scroll of the inspector tab showing `target`.
pub(crate) fn scroll_wid(target: InspectTarget) -> WidgetId {
    WidgetId::from_hash(("darkroom.inspector.scroll", target))
}

/// The base every widget id of one inspector tab derives from, while it shows `node`: ids are
/// global, two tabs can show one node, and a field's draft lives under its id, so it goes with the
/// node it was typed for.
pub(super) fn inspector_wid(target: InspectTarget, node: NodeAddr) -> WidgetId {
    WidgetId::from_hash(("darkroom.inspector", target, node))
}

fn port_wid(base: WidgetId, port: PortRef) -> WidgetId {
    base.with(("port", port.kind, port.port))
}

fn error_message(status: &ExecStatus) -> Option<&str> {
    match status {
        ExecStatus::Errored(message) => message.as_deref(),
        _ => None,
    }
}

/// The last run's word on the node as a chip: the node footer's own [`RunStatus`] on a soft wash
/// of its ink.
fn status_chip(ui: &mut Ui, theme: &Theme, wid: WidgetId, status: &ExecStatus) {
    Panel::hstack()
        .id(wid)
        .size(SizeSpec::HUG)
        .padding((theme.space.sm, theme.space.xxs))
        .chrome(Chrome::rounded(
            color::wash(theme.exec_ink(status), theme.tint.soft, theme.canvas.bg),
            theme.radius.control,
        ))
        .show(ui, |ui| RunStatus::new(status).show(ui, theme));
}

/// A failure's message in the body ink on a wash of the error ink, a bar of it at the left: the
/// cause reads as an alert, not as the loudest text in the window. It wraps anywhere, so a path
/// does not push the pane wide.
fn error_callout(ui: &mut Ui, theme: &Theme, wid: WidgetId, message: &str) {
    let error = theme.status.error;
    let pad = theme.space.sm;
    Panel::hstack()
        .id(wid)
        .size(SizeSpec::FILL_W)
        .padding(Spacing::new(0.0, 0.0, pad, 0.0))
        .gap(pad)
        .chrome(Chrome::rounded(
            color::wash(error, theme.tint.faint, theme.canvas.bg),
            theme.radius.card,
        ))
        // The bar runs the callout's height, and its rounded clip curves the bar's ends with it.
        .clip(ClipMode::Rounded)
        .show(ui, |ui| {
            Block::new()
                .id_salt("inspector_error_bar")
                .size((theme.stroke.line, Sizing::FILL))
                .chrome(Chrome::new(error))
                .show(ui);
            Text::new(message)
                .id(wid.with("message"))
                .style(&support::body_text(ui, theme))
                .text_wrap(TextWrap::Wrap)
                .margin(Spacing::new(0.0, pad, 0.0, pad))
                .show(ui);
        });
}

/// A log line's ink by level: info in the body ink, warn and error in their status inks.
const fn log_color(theme: &Theme, level: LogLevel) -> RgbaF32 {
    match level {
        LogLevel::Info => theme.ink.text,
        LogLevel::Warn => theme.status.warning,
        LogLevel::Error => theme.status.error,
    }
}

fn line<'a>(ui: &mut Ui, text: impl Into<TextInput<'a>>, style: TextStyle) {
    Text::new(text)
        .style(&style)
        .text_wrap(TextWrap::Wrap)
        .show(ui);
}

/// The name's and the value's shares of a port row, so every row of the pane reads in two columns.
const NAME_SHARE: f32 = 2.0;
const VALUE_SHARE: f32 = 3.0;

/// One port row on one line: the port's dot, the name in the muted ink, its type the name's
/// tooltip, and in the wider column at the right what the caller records there: an input's value,
/// an output's type.
#[derive(Debug)]
struct InspectedPort<'a> {
    wid: WidgetId,
    name: &'a str,
    dot: PortDot,
    type_label: TypeLabel<'a>,
}

impl InspectedPort<'_> {
    fn show(self, ui: &mut Ui, theme: &Theme, value: impl FnOnce(&mut Ui)) {
        let Self {
            wid,
            name,
            dot,
            type_label,
        } = self;
        Panel::hstack()
            .id(wid)
            .size((Sizing::FILL, theme.row_height()))
            .gap(theme.space.sm)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                dot.show(ui, theme, wid.with("dot"));
                let name = Text::new(name)
                    .style(&TextStyle {
                        color: theme.port.label,
                        ..support::body_text(ui, theme)
                    })
                    .text_wrap(TextWrap::Ellipsis)
                    .size((Sizing::fill(NAME_SHARE), Sizing::HUG))
                    .sense(Sense::HOVER)
                    .show(ui);
                let shown_type = fmt!(ui, "{type_label}");
                support::tooltip_after(ui, &name, Some(shown_type));
                Panel::hstack()
                    .id_salt("value_column")
                    .size((Sizing::fill(VALUE_SHARE), Sizing::FILL))
                    .child_align(VAlign::Center)
                    .show(ui, value);
            });
    }
}

/// What a value column says where it takes no edit, its text on the fields' own left edge.
fn value_text<'a>(ui: &mut Ui, theme: &Theme, wid: WidgetId, text: impl Into<TextInput<'a>>) {
    let inset = theme.const_editor.field.defaults.padding.left();
    Text::new(text)
        .id(wid)
        .style(&support::muted_text(ui, theme, theme.font.body))
        .text_wrap(TextWrap::EllipsisMiddle)
        .margin(Spacing::new(inset, 0.0, 0.0, 0.0))
        .show(ui);
}

/// An input's value in its row: a constant in the node's own field, which edits it,
/// the empty field where one could sit, the producer a wire reads from, and a kept ghost's value
/// dimmed. An input that takes no edit records its field disabled, its face kept.
fn input_value(ui: &mut Ui, input: InputCtx<'_>, wid: WidgetId) {
    let theme = input.node().theme();
    let field = ConstField {
        theme: &theme.const_editor,
        wid: wid.with("editor"),
    };
    let value = match InputField::of(input) {
        InputField::Const(value) => Some(value),
        InputField::Empty => None,
        InputField::Wired(source) => {
            let document = input.node().graph_ctx.document();
            let producer = document
                .node_name(input.library(), input.graph(), source.node_id)
                .expect("a wire's source is a node its graph holds");
            let text = fmt!(ui, "\u{2190} {producer}");
            value_text(ui, theme, wid, text);
            return;
        }
        InputField::KeptConst(value) => {
            let text = fmt!(ui, "kept {}", ShownValue(value));
            value_text(ui, theme, wid, text);
            return;
        }
        InputField::Unwired | InputField::KeptWire => {
            value_text(ui, theme, wid, UNSET);
            return;
        }
    };
    Panel::hstack()
        .id(wid)
        .size(SizeSpec::FILL)
        .disabled(input.node().read_only())
        .child_align(VAlign::Center)
        .show(ui, |ui| input_field::record(ui, input, value, field));
}

/// The one mark saying what kind of node this is, after its title in the inspector: the sink icon
/// for a sink, else the impure icon; the tooltip names every kind. Nothing for a node of neither.
fn kind_mark(ui: &mut Ui, node: NodeCtx<'_>, wid: WidgetId) {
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

#[cfg(test)]
pub(crate) mod test_internals {
    use palantir::WidgetId;
    use scenarium::{GraphId, InputPort, NodeAddr};

    use crate::core::document::inspect_target::InspectTarget;
    use crate::gui::pane::inspector::{inspector_wid, port_wid};
    use crate::gui::port_ref::PortRef;

    /// The row of `port`, an input of the selected node of the main graph.
    pub(crate) fn input_wid(port: InputPort) -> WidgetId {
        let node = NodeAddr::new(GraphId::Main, port.node_id);
        port_wid(
            inspector_wid(InspectTarget::Selection, node),
            PortRef::from(port),
        )
    }

    /// The field that edits the constant of `port`, in [`input_wid`]'s row.
    pub(crate) fn input_editor(port: InputPort) -> WidgetId {
        input_wid(port).with("value").with("editor")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use palantir::ColorScheme;
    use scenarium::{DataType, GraphId, InputPort, NodeId, PortId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::navigation::Navigation;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::worker_record::SkipCause;
    use crate::gui::app::session::test_internals::SessionHarness;

    /// The base of the selection's tab while it shows `node` of the main graph.
    fn selection_wid(node: NodeId) -> WidgetId {
        inspector_wid(InspectTarget::Selection, NodeAddr::new(GraphId::Main, node))
    }

    fn input_wid(node: NodeId) -> WidgetId {
        test_internals::input_wid(InputPort::new(node, PortId::new(1)))
    }

    /// Two inspectors side by side on one node share no widget id: on a func's node, and on an
    /// instance, whose interface table shows its fields twice.
    #[test]
    fn two_inspectors_of_one_node_share_no_id() {
        use scenarium::{Compound, CompoundId, InputDecl, Interface, Numbered, Ports};

        use crate::core::document::internals::insert_compound;

        for instance in [false, true] {
            let mut fixture = DocumentFixture::probes(1);
            let node = if instance {
                let id = CompoundId::from_u128(1);
                let input = InputDecl::optional("a", DataType::Int);
                let interface = Interface::new(Ports {
                    inputs: vec![Numbered::new(PortId::new(1), input)],
                    outputs: vec![],
                });
                let compound = Compound::new("inner", interface);
                insert_compound(&mut fixture.document, id, compound);
                fixture.add_instance(id)
            } else {
                fixture.node(0)
            };
            let addr = NodeAddr::new(GraphId::Main, node);
            let pinned = InspectTarget::Node {
                addr,
                through: None,
            };
            let mut h = SessionHarness::new(
                fixture
                    .with_tab(TabRef::Inspector(InspectTarget::Selection))
                    .with_tab_beside(TabRef::Inspector(pinned)),
            );
            h.apply(GraphIntent::SetSelection {
                to: [ItemId::Node(node)].into(),
            });
            h.prime(3);
            for target in [InspectTarget::Selection, pinned] {
                let title = inspector_wid(target, addr).with("title");
                assert!(h.ui.rect(title).is_some(), "premise: {target:?} shows");
            }
            assert_eq!(h.ui.shown().explicit_id_collision_count(), 0, "{instance}");
        }
    }

    /// A value typed in one node's field and not entered is that node's: the selection moves to
    /// another by a key, which ends the edit on the first, and Enter then commits nothing on the
    /// second.
    #[test]
    fn a_draft_does_not_pass_to_the_node_the_tab_shows_next() {
        use palantir::Key;
        use scenarium::{Binding, ConstValue, InputState};

        let fixture =
            DocumentFixture::probes(2).with_tab(TabRef::Inspector(InspectTarget::Selection));
        let nodes = [0, 1].map(|idx| fixture.node(idx));
        let mut h = SessionHarness::new(fixture);
        let three = || Binding::Const(ConstValue::Int(3));
        let ports = nodes.map(|node| InputPort::new(node, PortId::new(1)));
        for port in ports {
            h.apply(GraphIntent::set_input(port, three()));
        }
        let select = |h: &mut SessionHarness, node| {
            h.apply(GraphIntent::SetSelection {
                to: [ItemId::Node(node)].into(),
            });
            h.prime(3);
        };
        select(&mut h, nodes[0]);
        h.ui.click(input_wid(nodes[0]).with("value").with("editor"));
        h.frame();
        h.ui.type_text("7");
        h.frame();
        select(&mut h, nodes[1]);
        h.ui.key(Key::Enter);
        h.frame();
        h.drain();
        let states = ports.map(|port| {
            let main = h.session.open.document().graphs.main();
            main.input_state(port)
        });
        let live = |int| InputState::Live(Binding::Const(ConstValue::Int(int)));
        assert_eq!(states, [live(7), live(3)]);
    }

    /// A pin and an unpin leave the pane as it was: scrolled where it was, and a value typed and not
    /// entered is taken, as wherever a press leaves a field.
    #[test]
    fn a_turned_inspector_keeps_its_scroll_and_its_draft() {
        use glam::Vec2;
        use palantir::WheelDelta;
        use scenarium::{
            Binding, Compound, CompoundId, ConstValue, InputDecl, InputState, InstancePath,
            Interface, Numbered, Ports,
        };

        use crate::core::document::internals::insert_compound;
        use crate::gui::main_window::dock_panes;

        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let inputs = (1..=60).map(|port| {
            let input = InputDecl::optional("a", DataType::Int);
            Numbered::new(PortId::new(port), input)
        });
        let interface = Interface::new(Ports {
            inputs: inputs.collect(),
            outputs: vec![],
        });
        insert_compound(&mut fixture.document, id, Compound::new("inner", interface));
        let node = fixture.add_instance(id);
        let addr = NodeAddr::new(GraphId::Main, node);
        let pinned = InspectTarget::Node {
            addr,
            through: Some(InstancePath::MAIN),
        };
        let mut h =
            SessionHarness::new(fixture.with_tab(TabRef::Inspector(InspectTarget::Selection)));
        let port = InputPort::new(node, PortId::new(1));
        h.apply(GraphIntent::set_input(
            port,
            Binding::Const(ConstValue::Int(3)),
        ));
        h.apply(GraphIntent::SetSelection {
            to: [ItemId::Node(node)].into(),
        });
        h.prime(3);
        let base = |target| inspector_wid(target, addr);
        let top = |h: &SessionHarness, target| {
            let title = h.ui.rect(base(target).with("title"));
            title.expect("the inspector shows").min.y
        };
        let scroll = |h: &mut SessionHarness, target, by| {
            let at = h.ui.rect(base(target).with("title")).unwrap().center();
            h.ui.scroll(at, WheelDelta::pixels(Vec2::new(0.0, by)));
            h.prime(3);
        };
        let start = top(&h, InspectTarget::Selection);
        scroll(&mut h, InspectTarget::Selection, 12.0);
        let scrolled = top(&h, InspectTarget::Selection);
        assert!(scrolled < start, "premise: {scrolled} {start}");

        h.ui.click(test_internals::input_editor(port));
        h.frame();
        h.ui.type_text("7");
        h.frame();
        h.ui.click(base(InspectTarget::Selection).with("pin"));
        h.prime(3);
        let main = h.session.open.document().graphs.main();
        let typed = InputState::Live(Binding::Const(ConstValue::Int(7)));
        assert_eq!(main.input_state(port), typed);
        assert_eq!(top(&h, pinned), scrolled);

        scroll(&mut h, pinned, 20.0);
        let scrolled = top(&h, pinned);
        h.ui.click(dock_panes::unpin_wid(TabRef::Inspector(pinned)));
        h.prime(3);
        assert_eq!(top(&h, InspectTarget::Selection), scrolled);
    }

    /// A port row is 28 px high and as wide as the pane's padding leaves, its name and its value in
    /// columns of 2 : 3 past the dot and two gaps: a probe node's input.
    #[test]
    fn a_port_row_is_one_line_in_two_columns() {
        let fixture =
            DocumentFixture::probes(1).with_tab(TabRef::Inspector(InspectTarget::Selection));
        let node_id = fixture.node(0);
        let mut h = SessionHarness::new(fixture);
        h.apply(GraphIntent::SetSelection {
            to: [ItemId::Node(node_id)].into(),
        });
        h.prime(3);
        let rect = |wid| h.ui.rect(wid).expect("recorded");
        let row = rect(input_wid(node_id));
        let value = rect(input_wid(node_id).with("value"));
        let dot = rect(input_wid(node_id).with("dot"));
        let title = rect(selection_wid(node_id).with("title"));
        let theme = Theme::new(ColorScheme::Dark);
        assert_eq!(row.size.h, theme.row_height());
        assert_eq!((row.min.x, row.size.w), (title.min.x, title.size.w));
        assert_eq!(
            (value.size.h, value.max().x),
            (row.size.h, row.max().x),
            "the field fills the row's height and ends it"
        );
        assert_eq!(
            (dot.size.w, dot.size.h, dot.min.x - row.min.x),
            (theme.port.row_dot, theme.port.row_dot, 0.0),
            "the dot opens the row"
        );
        let columns = row.size.w - theme.port.row_dot - 2.0 * theme.space.sm;
        assert!(
            (value.size.w - columns * 3.0 / 5.0).abs() < 1.0,
            "{value:?}"
        );
    }

    /// An input's field in the inspector edits its constant as the node's does: a typed value
    /// lands one `SetInput`, which the node's own field then shows. A wired input names its
    /// producer instead of a field.
    #[test]
    fn the_inspector_edits_a_constant_as_the_node_does() {
        use palantir::{Key, Modifiers};
        use scenarium::{Binding, ConstValue, InputState};

        use crate::gui::pane::graph_ui::wid;

        let mut h = SessionHarness::new(DocumentFixture::probes(2));
        h.requests
            .document
            .navigate(Navigation::Show(TabRef::Inspector(
                InspectTarget::Selection,
            )));
        h.drain();
        let nodes: Vec<NodeId> = h
            .session
            .open
            .document()
            .graphs
            .main()
            .iter()
            .map(|node| node.node_id)
            .collect();
        let port = InputPort::new(nodes[1], PortId::new(1));
        h.apply(GraphIntent::set_input(
            port,
            Binding::Const(ConstValue::Int(3)),
        ));
        h.apply(GraphIntent::SetSelection {
            to: [ItemId::Node(nodes[1])].into(),
        });
        h.prime(3);
        let editor = input_wid(nodes[1]).with("value").with("editor");
        h.ui.click(h.ui.rect(editor).expect("the field records").center());
        h.frame();
        h.ui.hold_modifiers(Modifiers::CTRL);
        h.ui.key(Key::Char('a'));
        h.ui.hold_modifiers(Modifiers::NONE);
        h.ui.type_text("7");
        h.ui.key(Key::Enter);
        h.frame();
        h.drain();
        let state = h.session.open.document().graphs.main().input_state(port);
        assert_eq!(
            format!("{state:?}"),
            format!("{:?}", InputState::Live(Binding::Const(ConstValue::Int(7))))
        );
        h.prime(2);
        let on_node: Vec<String> =
            h.ui.widgets(None)
                .into_iter()
                .filter(|widget| widget.id == wid::const_editor(GraphId::Main, port))
                .map(|widget| widget.text)
                .collect();
        assert_eq!(
            on_node,
            ["7"],
            "the node's field shows the inspector's edit"
        );

        h.apply(GraphIntent::set_input(
            port,
            Binding::wire(nodes[0], PortId::new(1)),
        ));
        h.prime(2);
        let wired = h.ui.widgets(Some("\u{2190} probe"));
        assert!(!wired.is_empty(), "a wired input names its producer");
    }

    /// The title row is a port row's height, its chip and pin centered on the title; an impure
    /// node's kind mark follows the title, at the node header's gap, and a pure node shows none.
    #[test]
    fn the_title_row_centers_its_chip_and_pin_and_marks_the_kind() {
        use scenarium::internals::stub_func;
        use scenarium::{FuncId, InputDecl};

        let inspect = |fixture: DocumentFixture| {
            let mut h =
                SessionHarness::new(fixture.with_tab(TabRef::Inspector(InspectTarget::Selection)));
            let node_id = h
                .session
                .open
                .document()
                .graphs
                .main()
                .iter()
                .next()
                .unwrap()
                .node_id;
            h.apply(GraphIntent::SetSelection {
                to: [ItemId::Node(node_id)].into(),
            });
            h.prime(3);
            (h, selection_wid(node_id))
        };
        let theme = Theme::new(ColorScheme::Dark);
        let impure = stub_func(FuncId::unique(), "probe")
            .input(1, InputDecl::optional("a", DataType::Int))
            .build();
        let mut fixture = DocumentFixture::default();
        fixture.add(&impure);
        let (h, base) = inspect(fixture);
        let rect = |wid: WidgetId| h.ui.rect(wid).expect("recorded");
        let row = rect(base.with("title"));
        assert_eq!(row.size.h, theme.row_height());
        let title = rect(base.with("title_text"));
        let mark = rect(base.with("kind_mark"));
        assert_eq!(
            mark.min.x,
            title.max().x + theme.space.xs,
            "the mark follows the title"
        );
        for (what, wid) in [
            ("title", base.with("title_text")),
            ("chip", base.with("status")),
            ("pin", base.with("pin")),
            ("mark", base.with("kind_mark")),
        ] {
            assert_eq!(
                rect(wid).center().y,
                row.center().y,
                "the {what} centers in the row"
            );
        }

        let (pure, base) = inspect(DocumentFixture::probes(1));
        assert_eq!(
            pure.ui.rect(base.with("kind_mark")),
            None,
            "a pure node shows no mark"
        );
    }

    /// An instance's inspector wears its compound mark after the title, as the node does; a
    /// func's node wears none.
    #[test]
    fn an_instances_inspector_wears_its_compound_mark() {
        use scenarium::{Compound, CompoundId, Interface};

        use crate::core::document::internals::insert_compound;

        let mut fixture = DocumentFixture::probes(1);
        let probe = fixture.node(0);
        let id = CompoundId::from_u128(1);
        insert_compound(
            &mut fixture.document,
            id,
            Compound::new("inner", Interface::default()),
        );
        let instance = fixture.add_instance(id);
        let mut h =
            SessionHarness::new(fixture.with_tab(TabRef::Inspector(InspectTarget::Selection)));
        let shows_mark = |h: &mut SessionHarness, node| {
            h.apply(GraphIntent::SetSelection {
                to: [ItemId::Node(node)].into(),
            });
            h.prime(3);
            h.ui.rect(selection_wid(node).with("compound_mark"))
                .is_some()
        };
        assert!(shows_mark(&mut h, instance));
        assert!(!shows_mark(&mut h, probe));
    }

    /// The callout shows a failure's message, and nothing for a failure without one or any
    /// other status; the chip's ink is `Theme::exec_ink`'s.
    #[test]
    fn the_callout_shows_a_failures_message_alone() {
        let failed = ExecStatus::Errored(Some("no light frames".to_owned()));
        let cases = [
            (ExecStatus::None, None),
            (ExecStatus::Cached, None),
            (ExecStatus::Executed(0.5), None),
            (
                ExecStatus::Running {
                    since: std::time::Instant::now(),
                    step: None,
                },
                None,
            ),
            (ExecStatus::MissingInputs(Vec::new()), None),
            (ExecStatus::Errored(None), None),
            (failed, Some("no light frames")),
            (ExecStatus::Skipped(SkipCause::Upstream), None),
        ];
        for (status, message) in &cases {
            assert_eq!(error_message(status), *message, "{status:?}");
        }
    }
}
