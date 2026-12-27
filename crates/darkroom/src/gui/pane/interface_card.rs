//! The inspector's interface card: a compound's ports, each renamed, retyped, moved, removed
//! and, for an input, given a default, from an instance or a boundary node of it.
//!
//! - **The interface is edited where its ports show**, beside the node that shows them, as
//!   Blender edits a node group's sockets in the sidebar of the node that holds the group. Each
//!   edit is one [`CompoundIntent::SetInterface`], so it drops the wires the new interface does
//!   not hold, in every graph, as one history entry. Refused: a dialog of its own, a mode to
//!   enter and leave.

use crate::gui::ui_action::Ui;
use palantir::WidgetId;
use palantir::{
    Checkbox, ComboBox, Configure, Panel, SizeSpec, Sizing, Spacing, Text, TextEdit, VAlign,
};
use scenarium::{CompoundId, DataType, EventDecl, GraphSet, InputDecl, Library, Numbered, PortId};

use crate::core::document::compound_side::ReadOnly;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::port_edit::{InterfaceSide, PortEdit, Shift};
use crate::gui::frame::app_command::{AppCommand, PathPick, PathPickTarget};
use crate::gui::frame::requests::Requests;
use crate::gui::pane::graph_ui::node_ui::const_editor::{ConstEdit, ConstEditor, ConstField};
use crate::gui::path_type::PathType;
use crate::gui::theme::Theme;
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

/// What the interface card shows: one compound's interface, and whether the library shares it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct InterfaceCard<'a> {
    /// The card's own id, which every id in it derives from.
    pub(crate) wid: WidgetId,
    pub(crate) theme: &'a Theme,
    pub(crate) library: &'a Library,
    /// The set the compound is in, which names a type the library lacks as its file did.
    pub(crate) graphs: &'a GraphSet,
    pub(crate) compound: CompoundId,
    pub(crate) shared: bool,
    /// Whether the preferences name a library folder.
    pub(crate) has_library_folder: bool,
    pub(crate) read_only: Option<ReadOnly>,
}

pub(crate) fn show(ui: &mut Ui, card: InterfaceCard<'_>, out: &mut Requests) {
    let InterfaceCard {
        wid,
        theme,
        library,
        graphs,
        compound,
        shared,
        has_library_folder,
        read_only,
    } = card;
    let interface = &graphs
        .compound(compound)
        .expect("a card shows a compound the set holds")
        .decl
        .interface;
    let mut edit = None;
    Panel::vstack()
        .id(wid)
        .size(SizeSpec::FILL_W)
        .padding(Spacing::xy(theme.space.md, theme.space.sm))
        .gap(theme.space.xs)
        .chrome(theme.card_chrome())
        .show(ui, |ui| {
            Text::new("Interface")
                .style(&support::caption_text(ui, theme))
                .show(ui);
            let mut marked = shared;
            let checkbox = Checkbox::new(&mut marked)
                .id(shared_wid(wid))
                .label("Share through the library folder")
                .show(ui);
            let tooltip = if has_library_folder {
                "Listed once this document is saved in the library folder"
            } else {
                "No library folder is set in Preferences"
            };
            support::tooltip_after(ui, &checkbox.response, Some(tooltip));
            if checkbox.changed {
                out.push_compound(CompoundIntent::SetShared {
                    id: compound,
                    shared: marked,
                });
            }
            // A locked or library-following compound takes no interface edit: its ports show
            // disabled, as the gate would refuse each edit. Its library mark above is not its
            // interface and stays.
            Panel::vstack()
                .id_salt("ports")
                .size(SizeSpec::FILL_W)
                .gap(theme.space.xs)
                .disabled(read_only.is_some())
                .show(ui, |ui| {
                    let section = |side, caption| Section {
                        theme,
                        library,
                        wid,
                        side,
                        caption,
                    };
                    let row = |port, name, data_type, default| PortRow {
                        port,
                        name,
                        data: Some(RowData {
                            data_type,
                            type_name: graphs.type_name(library, data_type),
                            default,
                        }),
                    };
                    let inputs = interface.inputs().iter().map(|input| {
                        row(
                            input.id,
                            input.name.as_str(),
                            input.data_type,
                            RowDefault::Input(input),
                        )
                    });
                    let outputs = interface.outputs().iter().map(|output| {
                        row(
                            output.id,
                            output.name.as_str(),
                            output.data_type,
                            RowDefault::Output,
                        )
                    });
                    let events = interface.events();
                    let asks = [
                        section(InterfaceSide::Inputs, "Inputs").show(ui, inputs),
                        section(InterfaceSide::Outputs, "Outputs").show(ui, outputs),
                        section(InterfaceSide::Events, "Events")
                            .show(ui, events.iter().map(event_row)),
                        trigger_section(ui, theme, wid, interface.trigger()).map(RowAsk::Edit),
                    ];
                    for ask in asks.into_iter().flatten() {
                        match ask {
                            RowAsk::Edit(made) => edit = Some(made),
                            RowAsk::AddEvent => {
                                edit = Some(PortEdit::AddEvent {
                                    port: PortId::mint(|id| {
                                        events.iter().any(|event| event.id == id)
                                    }),
                                });
                            }
                            RowAsk::PickDefault { port, path_type } => {
                                let target = PathPickTarget::InterfaceDefault { compound, port };
                                out.push_app(AppCommand::PickPath(PathPick { target, path_type }));
                            }
                        }
                    }
                });
        });
    if let Some(edit) = edit {
        out.push_compound(CompoundIntent::SetInterface {
            id: compound,
            to: Box::new(edit.apply(interface, library)),
        });
    }
}

/// What a section asks for.
#[derive(Debug)]
enum RowAsk {
    Edit(PortEdit),
    AddEvent,
    /// A path for the port's default, from a dialog the shell runs.
    PickDefault {
        port: PortId,
        path_type: PathType,
    },
}

/// One side's caption and rows.
#[derive(Clone, Copy, Debug)]
struct Section<'a> {
    theme: &'a Theme,
    library: &'a Library,
    /// The card's id.
    wid: WidgetId,
    side: InterfaceSide,
    caption: &'static str,
}

impl Section<'_> {
    fn port_wid(self, port: PortId, part: &'static str) -> WidgetId {
        port_wid(self.wid, self.side, port, part)
    }

    fn show<'a>(
        self,
        ui: &mut Ui,
        rows: impl ExactSizeIterator<Item = PortRow<'a>>,
    ) -> Option<RowAsk> {
        let Self {
            theme,
            side,
            caption,
            ..
        } = self;
        let mut ask = None;
        let muted = support::muted_text(ui, theme, theme.font.caption);
        Panel::hstack()
            .id_salt(("caption", caption))
            .size(SizeSpec::FILL_W)
            .gap(theme.space.xs)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                Text::new(caption).style(&muted).show(ui);
                // A data port is made by a wire dropped on a boundary node; an event carries no
                // type for a wire to give, so it is added here.
                if side == InterfaceSide::Events
                    && Link::new(self.port_wid(PortId::MIN, "add"), "+")
                        .tooltip("Add one")
                        .show(ui, theme)
                {
                    ask = Some(RowAsk::AddEvent);
                }
            });
        let last = rows.len().saturating_sub(1);
        for (idx, row) in rows.enumerate() {
            let edge = Edge {
                first: idx == 0,
                last: idx == last,
            };
            ask = row.show(ui, self, edge).or(ask);
        }
        ask
    }
}

/// Whether a row is first or last in its list, where a move that way does nothing.
#[derive(Clone, Copy, Debug)]
struct Edge {
    first: bool,
    last: bool,
}

/// Whether a row's port takes a default: an input, which may hold one, or an output.
#[derive(Clone, Copy, Debug)]
enum RowDefault<'a> {
    Input(&'a InputDecl),
    Output,
}

/// One port's row: its name, a data port's type, its moves and its removal, and an input's
/// default.
#[derive(Debug)]
struct PortRow<'a> {
    port: PortId,
    name: &'a str,
    /// What a data port carries; `None` for an event, which carries no type.
    data: Option<RowData<'a>>,
}

/// A data port's type, and its default where it is an input.
#[derive(Debug)]
struct RowData<'a> {
    data_type: DataType,
    /// What the type reads where the picker lists no such choice: a type the library lacks.
    type_name: &'a str,
    default: RowDefault<'a>,
}

/// The trigger's caption, with its add while the interface has none, and its row: name and removal,
/// no moves, as an interface has one trigger at most.
fn trigger_section(
    ui: &mut Ui,
    theme: &Theme,
    wid: WidgetId,
    trigger: Option<&EventDecl>,
) -> Option<PortEdit> {
    let mut edit = None;
    let muted = support::muted_text(ui, theme, theme.font.caption);
    Panel::hstack()
        .id_salt(("caption", "Trigger"))
        .size(SizeSpec::FILL_W)
        .gap(theme.space.xs)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            Text::new("Trigger").style(&muted).show(ui);
            if trigger.is_none()
                && Link::new(trigger_wid(wid, "add"), "+")
                    .tooltip("Add the instance's trigger")
                    .show(ui, theme)
            {
                edit = Some(PortEdit::SetTrigger(Some(EventDecl::new("trigger"))));
            }
        });
    let Some(trigger) = trigger else {
        return edit;
    };
    let field = &theme.const_editor.rest;
    Panel::hstack()
        .id(trigger_wid(wid, "row"))
        .size(SizeSpec::FILL_W)
        .gap(theme.space.xs)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            if let Some(renamed) = TextEdit::buffered(&trigger.name)
                .id(trigger_wid(wid, "name"))
                .style(&field.field)
                .size((Sizing::fill(1.0), Sizing::HUG))
                .show(ui)
                .committed_text
                && renamed != trigger.name
            {
                edit = Some(PortEdit::SetTrigger(Some(EventDecl {
                    name: renamed,
                    ..trigger.clone()
                })));
            }
            if Link::new(trigger_wid(wid, "remove"), "\u{d7}")
                .tooltip("Remove the trigger, and every wire on it")
                .show(ui, theme)
            {
                edit = Some(PortEdit::SetTrigger(None));
            }
        });
    edit
}

fn event_row(event: &Numbered<EventDecl>) -> PortRow<'_> {
    PortRow {
        port: event.id,
        name: &event.name,
        data: None,
    }
}

impl PortRow<'_> {
    fn show(self, ui: &mut Ui, section: Section<'_>, edge: Edge) -> Option<RowAsk> {
        let Self { port, name, data } = self;
        let Section {
            theme,
            library,
            side,
            ..
        } = section;
        let wid = |part: &'static str| section.port_wid(port, part);
        let field = &theme.const_editor.rest;
        let mut edit = None;
        Panel::hstack()
            .id(wid("row"))
            .size(SizeSpec::FILL_W)
            .gap(theme.space.xs)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                if let Some(renamed) = TextEdit::buffered(name)
                    .id(wid("name"))
                    .style(&field.field)
                    .size((Sizing::fill(1.0), Sizing::HUG))
                    .show(ui)
                    .committed_text
                    && renamed != name
                {
                    edit = Some(RowAsk::Edit(PortEdit::Rename {
                        side,
                        port,
                        name: renamed,
                    }));
                }
                if let Some(data) = &data {
                    // The choices a port's type picks among: the scalars, then the library's types
                    // by name, walked where read rather than collected each frame.
                    let types = SCALARS
                        .into_iter()
                        .chain(library.data_types().iter().copied())
                        .map(|data_type| (data_type, library.type_name(data_type)));
                    let mut picked = types
                        .clone()
                        .find(|(option, _)| *option == data.data_type)
                        .unwrap_or((data.data_type, data.type_name));
                    if ComboBox::labeled(&mut picked, types, |option| option.1)
                        .id(wid("type"))
                        .button_style(&field.button)
                        .show(ui)
                        .changed
                    {
                        edit = Some(RowAsk::Edit(PortEdit::Retype {
                            side,
                            port,
                            data_type: picked.0,
                        }));
                    }
                }
                for (part, label, shift, at_edge) in [
                    ("earlier", "\u{2191}", Shift::Earlier, edge.first),
                    ("later", "\u{2193}", Shift::Later, edge.last),
                ] {
                    if !at_edge && Link::new(wid(part), label).show(ui, theme) {
                        edit = Some(RowAsk::Edit(PortEdit::Move { side, port, shift }));
                    }
                }
                if Link::new(wid("remove"), "\u{d7}")
                    .tooltip("Remove this port, and every wire on it")
                    .show(ui, theme)
                {
                    edit = Some(RowAsk::Edit(PortEdit::Remove { side, port }));
                }
            });
        if let Some(RowData {
            data_type,
            default: RowDefault::Input(input),
            ..
        }) = data
        {
            Panel::hstack()
                .id(wid("default_row"))
                .size(SizeSpec::FILL_W)
                .gap(theme.space.xs)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    let muted = support::muted_text(ui, theme, theme.font.caption);
                    Text::new("default").style(&muted).show(ui);
                    match &input.default_value {
                        Some(value) => {
                            let editor = ConstEditor {
                                field: ConstField {
                                    theme: field,
                                    wid: wid("default"),
                                },
                                library,
                                value,
                                data_type,
                                domain: &input.domain,
                            };
                            if let Some(to) = editor.show(ui) {
                                edit = Some(match to {
                                    ConstEdit::Set(to) => RowAsk::Edit(PortEdit::Default {
                                        port,
                                        value: Some(to),
                                    }),
                                    ConstEdit::PickPath(path_type) => {
                                        RowAsk::PickDefault { port, path_type }
                                    }
                                });
                            }
                            if Link::new(wid("clear_default"), "clear").show(ui, theme) {
                                edit = Some(RowAsk::Edit(PortEdit::Default { port, value: None }));
                            }
                        }
                        None => {
                            if let Some(seed) = library.default_const(input)
                                && Link::new(wid("set_default"), "set").show(ui, theme)
                            {
                                edit = Some(RowAsk::Edit(PortEdit::Default {
                                    port,
                                    value: Some(seed),
                                }));
                            }
                        }
                    }
                });
        }
        edit
    }
}

fn shared_wid(card: WidgetId) -> WidgetId {
    card.with("shared")
}

fn port_wid(card: WidgetId, side: InterfaceSide, port: PortId, part: &'static str) -> WidgetId {
    let side = match side {
        InterfaceSide::Inputs => "inputs",
        InterfaceSide::Outputs => "outputs",
        InterfaceSide::Events => "events",
    };
    card.with(("port", side, port, part))
}

fn trigger_wid(card: WidgetId, part: &'static str) -> WidgetId {
    card.with(("trigger", part))
}

#[cfg(test)]
mod tests {
    use palantir::{Key, Shortcut, ShortcutMods};
    use scenarium::{
        Binding, Compound, CompoundId, ConstValue, DataType, EventDecl, GraphId, InputDecl,
        InputPort, Interface, NodeAddr, Numbered, PortId, Ports,
    };

    use crate::core::document::inspect_target::InspectTarget;
    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tab_ref::TabRef;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::edit::port_edit::InterfaceSide;
    use crate::gui::app::session::test_internals::SessionHarness;
    use crate::gui::frame::app_command::{AppCommand, PathPick, PathPickTarget};
    use crate::gui::pane::inspector;
    use crate::gui::pane::interface_card::{port_wid, shared_wid, trigger_wid};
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
            PathPickTarget::InterfaceDefault { compound: id, port }
        );
        assert_eq!(
            picks(row),
            PathPickTarget::Input {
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
        let retyped = |h: &mut SessionHarness, field, text: &str| {
            h.ui.click(field);
            settle(h);
            h.ui.key(Shortcut::new(ShortcutMods::CTRL, Key::Char('a')));
            h.ui.type_text(text);
            h.ui.key(Key::Enter);
            settle(h);
        };

        retyped(&mut h, part("name"), "gain");
        expected[0].name = "gain".to_owned();
        assert_eq!(inputs(&h), expected);

        h.ui.click(part("later"));
        settle(&mut h);
        expected.swap(0, 1);
        assert_eq!(inputs(&h), expected);
        assert_eq!(h.ui.rect(part("later")), None, "last, it has nowhere to go");
        h.ui.click(part("earlier"));
        settle(&mut h);
        expected.swap(0, 1);
        assert_eq!(inputs(&h), expected);

        h.ui.click(part("set_default"));
        settle(&mut h);
        expected[0].default_value = Some(ConstValue::Int(0));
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
            .locked = true;
        h.prime(2);
        let disabled = |h: &SessionHarness, wid| {
            h.ui.widgets(None)
                .into_iter()
                .find(|widget| widget.id == wid)
                .map(|widget| widget.disabled)
        };
        assert_eq!(disabled(&h, remove), Some(true));
        assert_eq!(disabled(&h, trigger_wid(card, "add")), Some(true));
        assert_eq!(disabled(&h, shared_wid(card)), Some(false));
    }
}
