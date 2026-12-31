//! The inspector's interface table: a compound's ports, one row a port, each renamed, retyped, moved,
//! removed and, for an input, given a default, from an instance or a boundary node of it.
//!
//! - **The interface is edited where its ports show**, beside the node that shows them, as
//!   Blender edits a node group's sockets in the sidebar of the node that holds the group. Each
//!   edit is one [`CompoundIntent::SetInterface`], so it drops the wires the new interface does
//!   not hold, in every graph, as one history entry. Refused: a dialog of its own, a mode to
//!   enter and leave.

use palantir::{
    Block, Checkbox, ComboBox, Configure, Panel, Response, Scroll, Sense, SizeSpec, Sizing, Text,
    TextEdit, TextEvent, VAlign, Visibility, WidgetId,
};
use scenarium::{CompoundId, DataType, EventDecl, GraphId, InputDecl, Interface, PortId};

use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::const_target::ConstTarget;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::port_edit::{InterfaceSide, PortEdit, Shift};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::node_parts::const_editor::{ConstEditor, ConstField};
use crate::gui::pane::port_dot::PortDot;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::icon_button::IconButton;
use crate::gui::widgets::link::Link;
use crate::gui::widgets::support;

/// The scalar types a port can take, beside the library's own.
const SCALARS: [DataType; 6] = [
    DataType::Any,
    DataType::Bool,
    DataType::Int,
    DataType::Float,
    DataType::String,
    DataType::Dir,
];

/// The type column's width: room for the longest built-in type and the picker's arrow.
const TYPE_WIDTH: f32 = 116.0;

/// The width under which the table scrolls: its fixed columns, and a name of about ten letters.
const TABLE_WIDTH_MIN: f32 = 420.0;

/// One compound's interface, and whether the library shares it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct InterfaceTable<'a> {
    /// The table's own id, which every id in it derives from.
    pub(crate) wid: WidgetId,
    pub(crate) graph_ctx: GraphCtx<'a>,
    /// One the document holds.
    pub(crate) compound: CompoundId,
}

/// One port's row.
#[derive(Clone, Copy, Debug)]
struct PortRow<'a> {
    port: PortId,
    name: &'a str,
    side: InterfaceSide,
    /// What a data port carries; `None` for an event.
    data_type: Option<DataType>,
    /// The declaration of an input, which takes a default.
    input: Option<&'a InputDecl>,
    /// Whether it is first or last in its list, where a move that way does nothing.
    first: bool,
    last: bool,
}

impl<'a> InterfaceTable<'a> {
    pub(crate) fn show(self, ui: &mut Ui) {
        let Self { wid, compound, .. } = self;
        let held = self.graph_ctx.document().graphs.compound(compound);
        let interface = &held.expect("a table shows a held compound").decl.interface;
        // A pane narrower than the columns scrolls the table alone, and keeps its other rows whole.
        let scroll = Scroll::horizontal().id(wid.with("scroll"));
        scroll
            .size(SizeSpec::FILL_W)
            .show(ui, |ui| self.body(ui, interface));
    }

    fn body(self, ui: &mut Ui, interface: &Interface) {
        let Self {
            wid,
            graph_ctx,
            compound,
        } = self;
        let (theme, document) = (graph_ctx.theme(), graph_ctx.document());
        Panel::vstack()
            .id(wid)
            .size(SizeSpec::FILL_W)
            .min_size((TABLE_WIDTH_MIN, 0.0))
            .gap(theme.space.sm)
            .show(ui, |ui| {
                self.heading(ui);
                // A locked or library-following compound takes no interface edit: its ports show
                // disabled, as the gate would refuse each edit. Its library mark above is not its
                // interface and stays.
                let read_only = document.read_only(GraphId::Compound(compound));
                Panel::vstack()
                    .id_salt("ports")
                    .size(SizeSpec::FILL_W)
                    .gap(theme.space.sm)
                    .disabled(read_only.is_some())
                    .show(ui, |ui| {
                        let inputs = interface.inputs().iter().map(|input| PortRow {
                            data_type: Some(input.data_type),
                            input: Some(input),
                            ..PortRow::new(InterfaceSide::Inputs, input.id, &input.name)
                        });
                        let outputs = interface.outputs().iter().map(|output| PortRow {
                            data_type: Some(output.data_type),
                            ..PortRow::new(InterfaceSide::Outputs, output.id, &output.name)
                        });
                        let events = interface.events().iter().map(|event| {
                            PortRow::new(InterfaceSide::Events, event.id, &event.name)
                        });
                        self.side(ui, InterfaceSide::Inputs, inputs);
                        self.side(ui, InterfaceSide::Outputs, outputs);
                        self.side(ui, InterfaceSide::Events, events);
                        self.trigger(ui, interface.trigger());
                    });
            });
    }

    fn heading(self, ui: &mut Ui) {
        let (theme, id) = (self.graph_ctx.theme(), self.compound);
        Panel::hstack()
            .id_salt("heading")
            .size(SizeSpec::FILL_W)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                Text::new("Interface")
                    .style(&support::heading_text(ui, theme))
                    .show(ui);
                support::hspacer(ui, "heading_spacer");
                let shared = self.graph_ctx.document().sides[&id].marks.shared;
                let checkbox = Checkbox::new(shared)
                    .id(shared_wid(self.wid))
                    .label("Share through the library folder")
                    .show(ui);
                let tooltip = if self.graph_ctx.shared().has_folder() {
                    "Listed once this document is saved in the library folder"
                } else {
                    "No library folder is set in Preferences"
                };
                support::tooltip_after(ui, &checkbox, Some(tooltip));
                checkbox.on_change(ui, move |shared| {
                    let intent = CompoundIntent::SetShared { id, shared };
                    UiAction::Document(DocumentRequest::Compound(intent))
                });
            });
    }

    /// The rows of `side` under the names of their columns, then what adds one. A side with none is
    /// that alone.
    fn side(
        self,
        ui: &mut Ui,
        side: InterfaceSide,
        rows: impl ExactSizeIterator<Item = PortRow<'a>>,
    ) {
        let (theme, compound) = (self.graph_ctx.theme(), self.compound);
        let (caption, add) = match side {
            InterfaceSide::Inputs => ("Inputs", "+ Input"),
            InterfaceSide::Outputs => ("Outputs", "+ Output"),
            InterfaceSide::Events => ("Events", "+ Event"),
        };
        Panel::vstack()
            .id_salt(caption)
            .size(SizeSpec::FILL_W)
            .gap(theme.space.xs)
            .show(ui, |ui| {
                let count = rows.len();
                if count > 0 {
                    captions(ui, theme, side, caption);
                }
                for (idx, row) in rows.enumerate() {
                    let row = PortRow {
                        first: idx == 0,
                        last: idx + 1 == count,
                        ..row
                    };
                    self.port(ui, row);
                }
                Link::new(add_wid(self.wid, side), add)
                    .show(ui, theme)
                    .on_click(ui, move |_| UiAction::AddPort { compound, side });
            });
    }

    fn port(self, ui: &mut Ui, row: PortRow<'_>) {
        let PortRow {
            port, name, side, ..
        } = row;
        let (theme, compound) = (self.graph_ctx.theme(), self.compound);
        let wid = |part| port_wid(self.wid, side, port, part);
        let tools = row_visibility(ui, wid("row"));
        row_panel(theme, wid("row")).show(ui, |ui| {
            let dot = row.data_type.map_or(PortDot::BLANK, |data_type| {
                PortDot::of(self.graph_ctx, data_type)
            });
            dot.show(ui, theme, wid("dot"));
            name_field(ui, theme, wid("name"), name).on_commit(ui, move |name| {
                UiAction::Interface {
                    compound,
                    edit: PortEdit::Rename { side, port, name },
                }
            });
            if let Some(data_type) = row.data_type {
                self.type_picker(ui, row, data_type);
            } else {
                blank(ui, "type", TYPE_WIDTH);
            }
            if let Some(input) = row.input {
                Panel::hstack()
                    .id_salt("default_cell")
                    .size((default_width(theme), Sizing::FILL))
                    .gap(theme.space.xs)
                    .child_align(VAlign::Center)
                    .show(ui, |ui| self.default(ui, row, input, tools));
            } else {
                blank(ui, "default", default_width(theme));
            }
            for (icon, part, tooltip, shift, at_end) in [
                (Icon::Up, "earlier", "Move up", Shift::Earlier, row.first),
                (Icon::Down, "later", "Move down", Shift::Later, row.last),
            ] {
                let shown = if at_end { Visibility::Hidden } else { tools };
                IconButton::press(icon, wid(part), theme.ink.text, tooltip)
                    .visibility(shown)
                    .show(ui, theme)
                    .on_click(ui, move |_| UiAction::Interface {
                        compound,
                        edit: PortEdit::Move { side, port, shift },
                    });
            }
            let tooltip = "Remove this port, and every wire on it";
            IconButton::press(Icon::Bin, wid("remove"), theme.ink.text, tooltip)
                .visibility(tools)
                .show(ui, theme)
                .on_click(ui, move |_| UiAction::Interface {
                    compound,
                    edit: PortEdit::Remove { side, port },
                });
        });
    }

    fn type_picker(self, ui: &mut Ui, row: PortRow<'_>, cur: DataType) {
        let (library, compound) = (self.graph_ctx.library(), self.compound);
        let graphs = &self.graph_ctx.document().graphs;
        let PortRow { side, port, .. } = row;
        // The choices a port's type picks among: the scalars, then the library's types by name,
        // walked where read rather than collected each frame.
        let types = SCALARS
            .into_iter()
            .chain(library.data_types().iter().copied());
        // The current type may be one the library lacks, which its file names.
        let label = |&data_type: &DataType| {
            if data_type == cur {
                graphs.type_name(library, data_type)
            } else {
                library.type_name(data_type)
            }
        };
        ComboBox::new(&cur, types, label)
            .id(port_wid(self.wid, side, port, "type"))
            .button_style(&self.graph_ctx.theme().const_editor.button)
            .size((TYPE_WIDTH, Sizing::FILL))
            .show(ui)
            .on_change(ui, move |data_type| UiAction::Interface {
                compound,
                edit: PortEdit::Retype {
                    side,
                    port,
                    data_type,
                },
            });
    }

    /// An input's default in its editor with what clears it, or what sets one where its type has a
    /// constant.
    fn default(self, ui: &mut Ui, row: PortRow<'_>, input: &InputDecl, tools: Visibility) {
        let (theme, library) = (self.graph_ctx.theme(), self.graph_ctx.library());
        let (compound, port) = (self.compound, row.port);
        let wid = |part| port_wid(self.wid, row.side, port, part);
        let target = ConstTarget::InterfaceDefault { compound, port };
        if let Some(value) = &input.default_value {
            Panel::hstack()
                .id_salt("editor_cell")
                .size(SizeSpec::FILL)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    let editor = ConstEditor {
                        field: ConstField {
                            theme: &theme.const_editor,
                            wid: wid("default"),
                        },
                        library,
                        value,
                        data_type: input.data_type,
                        domain: &input.domain,
                        target,
                    };
                    editor.show(ui);
                });
            let clear = wid("clear_default");
            IconButton::press(Icon::Cross, clear, theme.ink.text, "Clear the default")
                .visibility(tools)
                .show(ui, theme)
                .on_click(ui, move |_| UiAction::Interface {
                    compound,
                    edit: PortEdit::Default { port, value: None },
                });
        } else if let Some(seed) = library.default_const(input) {
            let set = wid("set_default");
            IconButton::press(Icon::Plus, set, theme.ink.text, "Set a default")
                .visibility(tools)
                .show(ui, theme)
                .on_click(ui, move |_| UiAction::SetConst {
                    target,
                    value: seed.clone(),
                });
        }
    }

    /// The trigger's row under its caption, or what adds it.
    fn trigger(self, ui: &mut Ui, trigger: Option<&EventDecl>) {
        let (theme, compound) = (self.graph_ctx.theme(), self.compound);
        let edit = move |edit| UiAction::Interface { compound, edit };
        let wid = |part| trigger_wid(self.wid, part);
        let Some(trigger) = trigger else {
            Link::new(wid("add"), "+ Trigger")
                .show(ui, theme)
                .on_click(ui, move |_| {
                    edit(PortEdit::SetTrigger(Some(EventDecl::new("trigger"))))
                });
            return;
        };
        Panel::vstack()
            .id_salt("Trigger")
            .size(SizeSpec::FILL_W)
            .gap(theme.space.xs)
            .show(ui, |ui| {
                Text::new("Trigger")
                    .style(&support::caption_text(ui, theme))
                    .show(ui);
                let tools = row_visibility(ui, wid("row"));
                row_panel(theme, wid("row")).show(ui, |ui| {
                    PortDot::BLANK.show(ui, theme, wid("dot"));
                    name_field(ui, theme, wid("name"), &trigger.name)
                        .on_commit(ui, move |name| edit(PortEdit::RenameTrigger(name)));
                    blank(ui, "type", TYPE_WIDTH);
                    blank(ui, "default", default_width(theme));
                    // No moves, as an interface has one trigger at most.
                    for salt in ["earlier", "later"] {
                        blank(ui, salt, theme.icon.control.side());
                    }
                    let tooltip = "Remove the trigger, and every wire on it";
                    IconButton::press(Icon::Bin, wid("remove"), theme.ink.text, tooltip)
                        .visibility(tools)
                        .show(ui, theme)
                        .on_click(ui, move |_| edit(PortEdit::SetTrigger(None)));
                });
            });
    }
}

impl<'a> PortRow<'a> {
    /// A row of `side` that carries nothing.
    const fn new(side: InterfaceSide, port: PortId, name: &'a str) -> Self {
        Self {
            port,
            name,
            side,
            data_type: None,
            input: None,
            first: false,
            last: false,
        }
    }
}

/// Whether the buttons of the row `wid` show: while the pointer is over it. They keep their places
/// meanwhile, so the columns stay put.
fn row_visibility(ui: &Ui, wid: WidgetId) -> Visibility {
    if ui.is_hover_within(wid) {
        Visibility::Visible
    } else {
        Visibility::Hidden
    }
}

fn row_panel(theme: &Theme, wid: WidgetId) -> Panel {
    Panel::hstack()
        .id(wid)
        .size((Sizing::FILL, theme.row_height()))
        .gap(theme.space.xs)
        .child_align(VAlign::Center)
        .sense(Sense::HOVER)
}

fn name_field(ui: &mut Ui, theme: &Theme, wid: WidgetId, name: &str) -> Response<TextEvent> {
    TextEdit::new(name)
        .id(wid)
        .style(&theme.const_editor.field)
        .size(SizeSpec::FILL)
        .show(ui)
}

/// A column's room in a row that has nothing there, so each column has one edge down the table.
fn blank(ui: &mut Ui, salt: &'static str, width: f32) {
    Block::new()
        .id_salt(salt)
        .size((width, Sizing::HUG))
        .show(ui);
}

/// The names of the columns `side` has, over them.
fn captions(ui: &mut Ui, theme: &Theme, side: InterfaceSide, caption: &'static str) {
    let style = support::caption_text(ui, theme);
    let (type_caption, default_caption) = match side {
        InterfaceSide::Inputs => ("Type", "Default"),
        InterfaceSide::Outputs => ("Type", ""),
        InterfaceSide::Events => ("", ""),
    };
    let tools = 3.0 * theme.icon.control.side() + 2.0 * theme.space.xs;
    Panel::hstack()
        .id_salt("captions")
        .size(SizeSpec::FILL_W)
        .gap(theme.space.xs)
        .show(ui, |ui| {
            for (salt, text, width) in [
                ("name", caption, Sizing::FILL),
                ("type", type_caption, TYPE_WIDTH.into()),
                ("default", default_caption, default_width(theme).into()),
                ("tools", "", tools.into()),
            ] {
                Text::new(text)
                    .id_salt(salt)
                    .style(&style)
                    .size((width, Sizing::HUG))
                    .show(ui);
            }
        });
}

/// The default column's width: a value field and the button beside it.
fn default_width(theme: &Theme) -> f32 {
    theme.const_editor.width + theme.space.xs + theme.icon.control.side()
}

fn shared_wid(table: WidgetId) -> WidgetId {
    table.with("shared")
}

fn add_wid(table: WidgetId, side: InterfaceSide) -> WidgetId {
    table.with(("add", side_name(side)))
}

fn port_wid(table: WidgetId, side: InterfaceSide, port: PortId, part: &'static str) -> WidgetId {
    table.with(("port", side_name(side), port, part))
}

const fn side_name(side: InterfaceSide) -> &'static str {
    match side {
        InterfaceSide::Inputs => "inputs",
        InterfaceSide::Outputs => "outputs",
        InterfaceSide::Events => "events",
    }
}

fn trigger_wid(table: WidgetId, part: &'static str) -> WidgetId {
    table.with(("trigger", part))
}

#[cfg(test)]
mod tests {
    use glam::UVec2;
    use palantir::{Key, Shortcut, ShortcutMods};
    use scenarium::{
        Binding, Compound, CompoundId, ConstValue, DataType, EventDecl, GraphId, InputDecl,
        InputPort, Interface, NodeAddr, Numbered, PortId, Ports,
    };

    use crate::core::document::inspect_target::InspectTarget;
    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tab_ref::TabRef;
    use crate::core::edit::const_target::ConstTarget;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::edit::port_edit::InterfaceSide;
    use crate::gui::app::session::test_internals::SessionHarness;
    use crate::gui::frame::app_command::{AppCommand, PathPick};
    use crate::gui::pane::inspector;
    use crate::gui::pane::interface_table::{
        TABLE_WIDTH_MIN, add_wid, port_wid, shared_wid, trigger_wid,
    };
    use crate::gui::path_type::PathType;

    /// The pick button of a path default asks for a dialog for that default, as the button of a
    /// node's path input asks for one for the input.
    #[test]
    fn a_path_defaults_button_asks_for_its_dialog() {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let port = PortId::new(1);
        let interface = Interface::new(Ports {
            inputs: vec![Numbered::new(
                port,
                InputDecl::optional("folder", DataType::Dir)
                    .default(ConstValue::FsPath("/data".to_owned())),
            )],
            outputs: vec![],
        });
        insert_compound(&mut fixture.document, id, Compound::new("inner", interface));
        let instance = fixture.add_instance(id);
        let input = InputPort::new(instance, port);
        fixture.document.graphs.main_mut().set_input_binding(
            input,
            Some(Binding::Const(ConstValue::FsPath("/other".to_owned()))),
        );
        let node = NodeAddr::new(GraphId::Main, instance);
        let target = InspectTarget::Node {
            addr: node,
            through: None,
        };
        let card = inspector::inspector_wid(target, node).with(id);
        let mut h = SessionHarness::new(fixture.with_tab(TabRef::Inspector(target)));
        h.prime(3);
        let row =
            h.ui.widgets(None)
                .into_iter()
                .find(|widget| widget.text.contains("other"))
                .expect("the inspector's row shows the input's folder")
                .id;
        let mut picks = |wid| {
            h.ui.click(wid);
            let commands = h.frame();
            match commands[..] {
                [
                    AppCommand::PickPath(PathPick {
                        target,
                        path_type: PathType::Dir,
                    }),
                ] => target,
                _ => panic!("{commands:?}"),
            }
        };
        assert_eq!(
            picks(port_wid(card, InterfaceSide::Inputs, port, "default")),
            ConstTarget::InterfaceDefault { compound: id, port }
        );
        assert_eq!(
            picks(row),
            ConstTarget::Input {
                graph: GraphId::Main,
                port: input
            }
        );
    }

    /// Each control of an input's row makes its one edit of the interface: the name typed and
    /// entered, a type picked from the list, a move past the neighbor below and back, a default set
    /// from the type's own, typed and cleared.
    #[test]
    fn each_control_of_a_port_makes_its_edit() {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let (a, b) = (PortId::new(1), PortId::new(2));
        let interface = Interface::new(Ports {
            inputs: [(a, "a"), (b, "b")]
                .map(|(id, name)| Numbered::new(id, InputDecl::optional(name, DataType::Int)))
                .into(),
            outputs: vec![],
        });
        insert_compound(&mut fixture.document, id, Compound::new("inner", interface));
        let instance = fixture.add_instance(id);
        let node = NodeAddr::new(GraphId::Main, instance);
        let target = InspectTarget::Node {
            addr: node,
            through: None,
        };
        let card = inspector::inspector_wid(target, node).with(id);
        let mut h = SessionHarness::new(fixture.with_tab(TabRef::Inspector(target)));
        h.prime(3);
        let part = |part| port_wid(card, InterfaceSide::Inputs, a, part);
        let inputs = |h: &SessionHarness| -> Vec<Numbered<InputDecl>> {
            let graphs = &h.session.open.document().graphs;
            let interface = &graphs.compound(id).unwrap().decl.interface;
            interface.inputs().to_vec()
        };
        let mut expected = inputs(&h);
        let settle = |h: &mut SessionHarness| {
            h.frame();
            h.drain();
            h.prime(2);
        };
        let shows = |h: &SessionHarness, wid| h.ui.widgets(None).iter().any(|it| it.id == wid);
        let retyped = |h: &mut SessionHarness, field, text: &str| {
            h.ui.click(field);
            settle(h);
            h.ui.key(Shortcut::new(ShortcutMods::CTRL, Key::Char('a')));
            h.ui.type_text(text);
            h.ui.key(Key::Enter);
            settle(h);
        };

        // A row's buttons show under the pointer alone, in the places they keep.
        assert!(!shows(&h, part("later")));
        let place = h.ui.rect(part("later"));
        h.ui.hover(h.ui.rect(part("row")).unwrap().center());
        h.prime(2);
        assert!(shows(&h, part("later")));
        assert_eq!(h.ui.rect(part("later")), place);
        assert!(!shows(&h, part("earlier")), "first, it has nowhere to go");

        retyped(&mut h, part("name"), "gain");
        expected[0].name = "gain".to_owned();
        assert_eq!(inputs(&h), expected);

        h.ui.click(part("later"));
        settle(&mut h);
        expected.swap(0, 1);
        assert_eq!(inputs(&h), expected);
        h.ui.hover(h.ui.rect(part("row")).unwrap().center());
        h.prime(2);
        assert!(!shows(&h, part("later")), "last, it has nowhere to go");
        h.ui.click(part("earlier"));
        settle(&mut h);
        expected.swap(0, 1);
        assert_eq!(inputs(&h), expected);

        h.ui.hover(h.ui.rect(part("row")).unwrap().center());
        h.prime(2);
        h.ui.click(part("set_default"));
        settle(&mut h);
        expected[0].default_value = Some(ConstValue::Int(0));
        assert_eq!(inputs(&h), expected);
        retyped(&mut h, part("default"), "7");
        expected[0].default_value = Some(ConstValue::Int(7));
        assert_eq!(inputs(&h), expected);
        h.ui.click(part("clear_default"));
        settle(&mut h);
        expected[0].default_value = None;
        assert_eq!(inputs(&h), expected);

        h.ui.click(part("type"));
        settle(&mut h);
        let row = h.ui.widgets(Some("Boolean"));
        assert_eq!(row.len(), 1, "the open list: {row:?}");
        h.ui.click(row[0].id);
        settle(&mut h);
        expected[0].data_type = DataType::Bool;
        assert_eq!(inputs(&h), expected);
    }

    /// A pane too narrow for the columns scrolls the table alone: the node's own rows still end at the
    /// pane's padding, and the table keeps its floor.
    #[test]
    fn a_narrow_pane_scrolls_the_table_alone() {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let input = InputDecl::optional("a", DataType::Int);
        let interface = Interface::new(Ports {
            inputs: vec![Numbered::new(PortId::new(1), input)],
            outputs: vec![],
        });
        insert_compound(&mut fixture.document, id, Compound::new("inner", interface));
        let node = NodeAddr::new(GraphId::Main, fixture.add_instance(id));
        let target = InspectTarget::Node {
            addr: node,
            through: None,
        };
        let base = inspector::inspector_wid(target, node);
        let fixture = fixture.with_tab_beside(TabRef::Inspector(target));
        let mut h = SessionHarness::new(fixture);
        // The rects are of what shows, so the table's width is read off the one column that takes
        // what the others leave, in view at either width.
        let mut show = |width: u16| {
            h.ui.resize(UVec2::new(width.into(), 800));
            h.prime(4);
            let name = port_wid(base.with(id), InterfaceSide::Inputs, PortId::new(1), "name");
            let [title, name] = [base.with("title"), name].map(|wid| h.ui.rect(wid).unwrap());
            assert!(title.max().x < f32::from(width));
            (title.size.w, name.size.w)
        };
        let (table, name) = show(1600);
        let columns = table - name;
        let (pane, name) = show(600);
        assert!(pane < TABLE_WIDTH_MIN, "premise: {pane} is narrow");
        assert_eq!(name + columns, TABLE_WIDTH_MIN);
    }

    /// Each side's add gives a new port at the end of its list, named for the side with the next
    /// free number, of any type and with no default. The rows' columns line up over every side.
    #[test]
    fn each_side_adds_a_port_of_its_own() {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let compound = Compound::new("inner", Interface::default());
        insert_compound(&mut fixture.document, id, compound);
        let node = NodeAddr::new(GraphId::Main, fixture.add_instance(id));
        let target = InspectTarget::Node {
            addr: node,
            through: None,
        };
        let table = inspector::inspector_wid(target, node).with(id);
        let mut h = SessionHarness::new(fixture.with_tab(TabRef::Inspector(target)));
        h.prime(3);
        let sides = [
            InterfaceSide::Inputs,
            InterfaceSide::Outputs,
            InterfaceSide::Events,
        ];
        for side in sides.into_iter().chain(sides) {
            h.ui.click(add_wid(table, side));
            h.frame();
            h.drain();
            h.prime(2);
        }
        let graphs = &h.session.open.document().graphs;
        let interface = &graphs.compound(id).unwrap().decl.interface;
        let inputs: Vec<&InputDecl> = interface.inputs().iter().map(|input| &**input).collect();
        let any = |name| InputDecl::optional(name, DataType::Any);
        assert_eq!(inputs, [&any("input"), &any("input 2")]);
        let outputs: Vec<_> = interface
            .outputs()
            .iter()
            .map(|output| (&*output.name, output.data_type))
            .collect();
        assert_eq!(
            outputs,
            [("output", DataType::Any), ("output 2", DataType::Any)]
        );
        let events: Vec<_> = interface
            .events()
            .iter()
            .map(|event| &*event.name)
            .collect();
        assert_eq!(events, ["event", "event 2"]);

        let ports = [
            interface.inputs()[1].id,
            interface.outputs()[0].id,
            interface.events()[0].id,
        ];
        let edges = |part| {
            let of = |(side, port)| h.ui.rect(port_wid(table, side, port, part)).unwrap();
            sides.into_iter().zip(ports).map(of).collect::<Vec<_>>()
        };
        for part in ["name", "remove"] {
            let edges = edges(part);
            for rect in &edges {
                assert_eq!((rect.min.x, rect.size.w), (edges[0].min.x, edges[0].size.w));
            }
        }
    }

    /// An instance's inspector shows its compound's ports, and a click on a port's removal takes it
    /// out as one history entry. The trigger's add gives the interface its one trigger and goes;
    /// its removal takes it away. A locked compound's ports show disabled.
    #[test]
    fn the_inspector_removes_an_interface_port() {
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        let (a, b) = (PortId::new(1), PortId::new(2));
        let interface = Interface::new(Ports {
            inputs: [(a, "a"), (b, "b")]
                .map(|(id, name)| Numbered::new(id, InputDecl::optional(name, DataType::Int)))
                .into(),
            outputs: vec![],
        });
        insert_compound(&mut fixture.document, id, Compound::new("inner", interface));
        let instance = fixture.add_instance(id);
        let mut h =
            SessionHarness::new(fixture.with_tab(TabRef::Inspector(InspectTarget::Selection)));
        h.apply(GraphIntent::SetSelection {
            to: [ItemId::Node(instance)].into(),
        });
        h.prime(3);
        let node = NodeAddr::new(GraphId::Main, instance);
        let card = inspector::inspector_wid(InspectTarget::Selection, node).with(id);
        let remove = port_wid(card, InterfaceSide::Inputs, a, "remove");
        assert!(
            h.ui.rect(remove).is_some(),
            "premise: the card shows the port"
        );

        let row = h.ui.rect(port_wid(card, InterfaceSide::Inputs, a, "row"));
        h.ui.hover(row.unwrap().center());
        h.prime(2);
        h.ui.click(remove);
        h.frame();
        h.drain();
        let held = &h
            .session
            .open
            .document()
            .graphs
            .compound(id)
            .unwrap()
            .decl
            .interface;
        assert_eq!(
            held.inputs()
                .iter()
                .map(|input| input.id)
                .collect::<Vec<_>>(),
            [b]
        );
        assert!(h.undo(), "the edit is one entry");
        let held = &h
            .session
            .open
            .document()
            .graphs
            .compound(id)
            .unwrap()
            .decl
            .interface;
        assert_eq!(held.inputs().len(), 2);

        let trigger = |h: &SessionHarness| {
            h.session
                .open
                .document()
                .graphs
                .compound(id)
                .unwrap()
                .decl
                .interface
                .trigger()
                .cloned()
        };
        assert_eq!(trigger(&h), None, "premise: no trigger");
        h.frame();
        h.ui.click(trigger_wid(card, "add"));
        h.frame();
        h.drain();
        assert_eq!(trigger(&h), Some(EventDecl::new("trigger")));
        h.frame();
        assert!(
            h.ui.rect(trigger_wid(card, "add")).is_none(),
            "one trigger at most"
        );
        h.ui.hover(h.ui.rect(trigger_wid(card, "row")).unwrap().center());
        h.prime(2);
        h.ui.click(trigger_wid(card, "remove"));
        h.frame();
        h.drain();
        assert_eq!(trigger(&h), None);

        // Locked, its ports take no edit and show disabled; its library mark is no interface
        // edit and stays enabled.
        h.session
            .open
            .document_mut()
            .sides
            .get_mut(&id)
            .unwrap()
            .marks
            .locked = true;
        h.prime(2);
        let disabled = |h: &SessionHarness, wid| {
            h.ui.widgets(None)
                .into_iter()
                .find(|widget| widget.id == wid)
                .map(|widget| widget.disabled)
        };
        let name = port_wid(card, InterfaceSide::Inputs, a, "name");
        assert_eq!(disabled(&h, name), Some(true));
        assert_eq!(disabled(&h, trigger_wid(card, "add")), Some(true));
        assert_eq!(disabled(&h, shared_wid(card)), Some(false));
    }
}
