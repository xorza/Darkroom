//! [`PortEdit`]: one change of a compound's interface, as the inspector and the boundary nodes
//! raise it.
//!
//! # Decisions
//!
//! - **A port is declared as what it feeds when it is made, then held as that declaration**
//!   ([`exposed_input`]): the first wire gives the type, the name, the default, the span and the
//!   need; a collapse reads them off each crossing wire; the inspector changes one on request. As Blender's hollow socket. Refused: a type derived
//!   from the inner wiring on every edit, where removing the last inner wire breaks wires on
//!   instances in other graphs; a type picked by hand first, as Unreal's Function Input ([material
//!   function
//!   expressions](https://dev.epicgames.com/documentation/unreal-engine/material-function-expressions-in-unreal-engine)),
//!   two picks where a drag is one.
//! - **A wire from `Inputs` to `Outputs` is an ordinary wire**, as the port it leaves has a type
//!   already. Refused: a blank last row on each boundary node as the drop target, a placeholder
//!   that could be wired to another and name no type.

use std::mem;

use scenarium::{
    CompoundId, ConstValue, DataType, EventDecl, GraphSet, InputDecl, Interface, Library, Numbered,
    OutputDecl, PortId, ValueDomain,
};

use crate::core::document::free_name::free_name;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;

/// Which list of an interface a port is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InterfaceSide {
    Inputs,
    Outputs,
    /// What an instance fires.
    Events,
}

/// Which way a [`PortEdit::Move`] moves a port in its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shift {
    Earlier,
    Later,
}

/// One change of an interface's ports. [`Self::apply`] gives the interface it leaves, which a
/// [`CompoundIntent::SetInterface`](crate::core::edit::compound_intent::CompoundIntent) lands
/// with each binding the new one does not hold dropped.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PortEdit {
    /// Name a port `name`, trimmed; a blank one keeps the port's own.
    Rename {
        side: InterfaceSide,
        port: PortId,
        name: String,
    },
    /// Retype a port. An input's default goes over as a run reads it under the new type
    /// ([`ConstValue::to_kind`]), `Int(3)` as `Float(3.0)`; a default its new type cannot take goes
    /// with the old type. Refused: clearing it, by which each instance on the default changes.
    Retype {
        side: InterfaceSide,
        port: PortId,
        data_type: DataType,
    },
    /// Move a port one place in its list; at the end of the list, nothing.
    Move {
        side: InterfaceSide,
        port: PortId,
        shift: Shift,
    },
    Remove {
        side: InterfaceSide,
        port: PortId,
    },
    /// Set an input's default, the constant a new instance's input starts with, or clear it.
    Default {
        port: PortId,
        value: Option<ConstValue>,
    },
    /// Add an input at the end of its list, under `port`, a fresh id.
    AddInput {
        port: PortId,
        decl: InputDecl,
    },
    /// Add an output at the end of its list, under `port`, a fresh id.
    AddOutput {
        port: PortId,
        decl: OutputDecl,
    },
    /// Add an event at the end of its list, under `port`, a fresh id.
    AddEvent {
        port: PortId,
        decl: EventDecl,
    },
    /// Give the interface the trigger an instance hears on its pin, or take it away.
    SetTrigger(Option<EventDecl>),
    /// Name the trigger, trimmed; a blank name keeps its own.
    RenameTrigger(String),
}

impl PortEdit {
    /// The edit that adds a port to `side` of `interface` with nothing to take after: under a fresh
    /// id, named for its side with the next free number, and a data port of any type, till one is
    /// picked.
    pub(crate) fn add(side: InterfaceSide, interface: &Interface) -> Self {
        fn fresh<'a>(
            noun: &str,
            held: impl Iterator<Item = (PortId, &'a str)> + Clone,
        ) -> (PortId, String) {
            let port = PortId::mint(|id| held.clone().any(|(taken, _)| taken == id));
            (port, free_name(noun, held.map(|(_, name)| name)))
        }
        match side {
            InterfaceSide::Inputs => {
                let held = interface.inputs().iter();
                let (port, name) = fresh("input", held.map(|input| (input.id, &*input.name)));
                let decl = InputDecl::optional(name, DataType::Any);
                Self::AddInput { port, decl }
            }
            InterfaceSide::Outputs => {
                let held = interface.outputs().iter();
                let (port, name) = fresh("output", held.map(|output| (output.id, &*output.name)));
                let decl = OutputDecl::new(name, DataType::Any);
                Self::AddOutput { port, decl }
            }
            InterfaceSide::Events => {
                let held = interface.events().iter();
                let (port, name) = fresh("event", held.map(|event| (event.id, &*event.name)));
                let decl = EventDecl::new(name);
                Self::AddEvent { port, decl }
            }
        }
    }

    /// The request to change the interface of `compound` so; `None` where `graphs` lacks it.
    pub(crate) fn of(
        self,
        compound: CompoundId,
        graphs: &GraphSet,
        library: &Library,
    ) -> Option<DocumentRequest> {
        let held = graphs.compound(compound)?;
        Some(DocumentRequest::Compound(CompoundIntent::SetInterface {
            id: compound,
            to: Box::new(self.apply(&held.decl.interface, library)),
        }))
    }

    /// The interface this edit leaves of `interface`: the same one for an edit of a stale port or
    /// a default its port's type does not take, an enum's by the variants `library` registers.
    pub(crate) fn apply(self, interface: &Interface, library: &Library) -> Interface {
        let mut ports = interface.ports().clone();
        let mut events = interface.event_ports().clone();
        match self {
            Self::Rename { name, .. } if name.trim().is_empty() => {}
            Self::Rename { side, port, name } => match side {
                InterfaceSide::Inputs => {
                    if let Some(input) = ports.inputs.iter_mut().find(|input| input.id == port) {
                        name.trim().clone_into(&mut input.name);
                    }
                }
                InterfaceSide::Outputs => {
                    if let Some(output) = ports.outputs.iter_mut().find(|output| output.id == port)
                    {
                        name.trim().clone_into(&mut output.name);
                    }
                }
                InterfaceSide::Events => {
                    if let Some(event) = events.events.iter_mut().find(|event| event.id == port) {
                        name.trim().clone_into(&mut event.name);
                    }
                }
            },
            Self::Retype {
                side,
                port,
                data_type,
            } => match side {
                InterfaceSide::Inputs => {
                    if let Some(input) = ports.inputs.iter_mut().find(|input| input.id == port) {
                        input.data_type = data_type;
                        input.domain = ValueDomain::Any;
                        let held = input.default_value.take();
                        input.default_value = held.and_then(|value| value.to_kind(data_type));
                        if !library.admits_default(input) {
                            input.default_value = None;
                        }
                    }
                }
                InterfaceSide::Outputs => {
                    if let Some(output) = ports.outputs.iter_mut().find(|output| output.id == port)
                    {
                        output.data_type = data_type;
                    }
                }
                InterfaceSide::Events => {}
            },
            Self::Move { side, port, shift } => match side {
                InterfaceSide::Inputs => {
                    shift_port(&mut ports.inputs, |input| input.id == port, shift);
                }
                InterfaceSide::Outputs => {
                    shift_port(&mut ports.outputs, |output| output.id == port, shift);
                }
                InterfaceSide::Events => {
                    shift_port(&mut events.events, |event| event.id == port, shift);
                }
            },
            Self::Remove { side, port } => match side {
                InterfaceSide::Inputs => ports.inputs.retain(|input| input.id != port),
                InterfaceSide::Outputs => ports.outputs.retain(|output| output.id != port),
                InterfaceSide::Events => events.events.retain(|event| event.id != port),
            },
            Self::Default { port, value } => {
                if let Some(input) = ports.inputs.iter_mut().find(|input| input.id == port) {
                    let held = mem::replace(&mut input.default_value, value);
                    if !library.admits_default(input) {
                        input.default_value = held;
                    }
                }
            }
            Self::AddInput { port, decl } => ports.inputs.push(Numbered::new(port, decl)),
            Self::AddOutput { port, decl } => ports.outputs.push(Numbered::new(port, decl)),
            Self::AddEvent { port, decl } => events.events.push(Numbered::new(port, decl)),
            Self::SetTrigger(trigger) => events.trigger = trigger,
            Self::RenameTrigger(name) => {
                let name = name.trim();
                if let Some(trigger) = events.trigger.as_mut().filter(|_| !name.is_empty()) {
                    name.clone_into(&mut trigger.name);
                }
            }
        }
        // The events go with the data ports, so an edit of one list keeps the others.
        Interface::checked(ports)
            .and_then(|edited| edited.with_event_ports(events))
            .expect("an edit of a valid interface, under a fresh id and an admitted default, holds")
    }
}

/// The declaration an interface input of `data_type` takes from the inputs it feeds, at least one:
/// the first one's whole where all are of that type and admit the same constants, else its name
/// alone. It is required, or takes only a constant, where any of them is or does. A path default
/// stays out, as it names a place on this machine.
pub(crate) fn exposed_input(data_type: DataType, consumers: &[&InputDecl]) -> InputDecl {
    let first = consumers[0];
    let alike = consumers
        .iter()
        .all(|consumer| consumer.data_type == data_type && consumer.domain == first.domain);
    let mut decl = if alike {
        first.clone()
    } else {
        InputDecl::optional(first.name.clone(), data_type)
    };
    decl.required = consumers.iter().any(|consumer| consumer.required);
    decl.const_only = consumers.iter().any(|consumer| consumer.const_only);
    let path = matches!(data_type, DataType::Dir | DataType::File { .. });
    if path {
        decl.default_value = None;
    }
    decl
}

/// Move the item `is` names one place in `items` by `shift`; nothing at the end of the list or
/// for an item `items` lacks.
fn shift_port<T>(items: &mut [T], is: impl Fn(&T) -> bool, shift: Shift) {
    let Some(idx) = items.iter().position(is) else {
        return;
    };
    let to = match shift {
        Shift::Earlier => idx.checked_sub(1),
        Shift::Later => (idx + 1 < items.len()).then_some(idx + 1),
    };
    if let Some(to) = to {
        items.swap(idx, to);
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{
        ConstValue, DataType, EnumId, EnumType, FloatSpan, InputDecl, Interface, Library, Numbered,
        OutputDecl, PortId, Ports,
    };

    use crate::core::edit::port_edit::{InterfaceSide, PortEdit, Shift, exposed_input};

    fn interface() -> Interface {
        Interface::new(Ports {
            inputs: ["a", "b", "c"]
                .into_iter()
                .zip(1..)
                .map(|(name, id)| {
                    Numbered::new(
                        PortId::new(id),
                        InputDecl::optional(name, DataType::Int)
                            .default(ConstValue::Int(i64::from(id))),
                    )
                })
                .collect(),
            outputs: vec![Numbered::new(
                PortId::new(9),
                OutputDecl::new("out", DataType::Float),
            )],
        })
    }

    fn names(interface: &Interface) -> Vec<&str> {
        interface
            .inputs()
            .iter()
            .map(|input| input.name.as_str())
            .collect()
    }

    /// Each edit by exact result: a move swaps one place and stops at the ends, a retype drops a
    /// default its type refuses and keeps one it takes, an edit of a port the interface lacks
    /// changes nothing.
    #[test]
    fn each_edit_leaves_the_interface_it_names() {
        let base = interface();
        let id = PortId::new;
        let inputs = InterfaceSide::Inputs;
        let moved = |port, shift| {
            PortEdit::Move {
                side: inputs,
                port: id(port),
                shift,
            }
            .apply(&base, &Library::default())
        };
        assert_eq!(names(&moved(2, Shift::Earlier)), ["b", "a", "c"]);
        assert_eq!(names(&moved(2, Shift::Later)), ["a", "c", "b"]);
        assert_eq!(
            names(&moved(1, Shift::Earlier)),
            ["a", "b", "c"],
            "the first stays first"
        );
        assert_eq!(
            names(&moved(3, Shift::Later)),
            ["a", "b", "c"],
            "the last stays last"
        );

        let renamed = PortEdit::Rename {
            side: inputs,
            port: id(2),
            name: "gain".to_string(),
        }
        .apply(&base, &Library::default());
        assert_eq!(names(&renamed), ["a", "gain", "c"]);
        let removed = PortEdit::Remove {
            side: inputs,
            port: id(1),
        }
        .apply(&base, &Library::default());
        assert_eq!(names(&removed), ["b", "c"]);

        let retyped = |data_type| {
            PortEdit::Retype {
                side: inputs,
                port: id(1),
                data_type,
            }
            .apply(&base, &Library::default())
            .inputs()[0]
                .port
                .clone()
        };
        let to_any = retyped(DataType::Any);
        assert_eq!(
            (to_any.data_type, to_any.default_value),
            (DataType::Any, Some(ConstValue::Int(1))),
            "an untyped port takes any default"
        );
        let to_float = retyped(DataType::Float);
        assert_eq!(
            (to_float.data_type, to_float.default_value),
            (DataType::Float, Some(ConstValue::Float(1.0))),
            "a scalar goes over as a run reads it"
        );
        let to_string = retyped(DataType::String);
        assert_eq!(
            (to_string.data_type, to_string.default_value),
            (DataType::String, None)
        );

        let cleared = PortEdit::Default {
            port: id(3),
            value: None,
        }
        .apply(&base, &Library::default());
        assert_eq!(cleared.inputs()[2].default_value, None);
        let set = PortEdit::Default {
            port: id(3),
            value: Some(ConstValue::Int(7)),
        }
        .apply(&base, &Library::default());
        assert_eq!(set.inputs()[2].default_value, Some(ConstValue::Int(7)));

        let added = PortEdit::AddOutput {
            port: id(10),
            decl: OutputDecl::new("more", DataType::Bool),
        }
        .apply(&base, &Library::default());
        assert_eq!(
            added.outputs().iter().map(|o| o.id).collect::<Vec<_>>(),
            [id(9), id(10)]
        );
        assert_eq!(
            PortEdit::Remove {
                side: inputs,
                port: id(99)
            }
            .apply(&base, &Library::default()),
            base
        );
    }

    /// An input alone in feeding a port declares it whole, but for a path default. Two of one type
    /// and span do so by the first, the need of either kept; of two spans, or of another type than
    /// the wire's, only the name goes over.
    #[test]
    fn an_exposed_input_is_declared_as_what_it_feeds() {
        let spanned = |name: &str, max| {
            InputDecl::required(name, DataType::Float)
                .float_span(FloatSpan::between(0.0, max))
                .default(1.0)
                .description("how much")
        };
        let gain = spanned("gain", 1.0);
        assert_eq!(exposed_input(DataType::Float, &[&gain]), gain);
        let bias = InputDecl {
            required: false,
            const_only: true,
            ..spanned("bias", 1.0)
        };
        assert_eq!(
            exposed_input(DataType::Float, &[&bias, &gain]),
            InputDecl {
                required: true,
                ..bias.clone()
            }
        );
        let plain = |name: &str, data_type| InputDecl::required(name, data_type);
        let wide = spanned("wide", 10.0);
        assert_eq!(
            exposed_input(DataType::Float, &[&gain, &wide]),
            plain("gain", DataType::Float)
        );
        assert_eq!(
            exposed_input(DataType::Int, &[&gain]),
            plain("gain", DataType::Int)
        );

        let folder = InputDecl::optional("folder", DataType::Dir);
        let here = folder
            .clone()
            .default(ConstValue::FsPath("/data".to_owned()));
        assert_eq!(exposed_input(DataType::Dir, &[&here]), folder);
        let seed = InputDecl::optional("seed", DataType::Int);
        let needed = InputDecl::required("seed", DataType::Int);
        assert_eq!(exposed_input(DataType::Int, &[&seed]), seed);
        assert_eq!(exposed_input(DataType::Int, &[&seed, &needed]), needed);
    }

    /// A default is an enum's own variant: a retype keeps the one the new enum has too and clears
    /// one it lacks, and a default no variant names is not taken.
    #[test]
    fn an_enum_default_is_held_to_the_variants_of_its_enum() {
        let [a, b, both] = [1, 2, 3].map(EnumId::from_u128);
        let mut library = Library::default();
        library.add_enum(a, EnumType::new("A", ["x"]));
        library.add_enum(b, EnumType::new("B", ["y"]));
        library.add_enum(both, EnumType::new("Both", ["x", "y"]));
        let port = PortId::new(1);
        let variant = |name: &str| Some(ConstValue::Enum(name.to_owned()));
        let base = Interface::new(Ports {
            inputs: vec![Numbered::new(
                port,
                InputDecl::optional("mode", DataType::Enum(a)).default(variant("x").unwrap()),
            )],
            outputs: vec![],
        });
        let default = |edit: PortEdit| {
            edit.apply(&base, &library).inputs()[0]
                .default_value
                .clone()
        };
        for (to, kept) in [(b, None), (both, variant("x"))] {
            let data_type = DataType::Enum(to);
            let side = InterfaceSide::Inputs;
            assert_eq!(
                default(PortEdit::Retype {
                    side,
                    port,
                    data_type
                }),
                kept
            );
        }
        let value = variant("y");
        assert_eq!(default(PortEdit::Default { port, value }), variant("x"));
    }

    /// Events are added, renamed, moved and removed as data ports are; the trigger is set,
    /// renamed and taken away; an edit of the data ports keeps them.
    #[test]
    fn events_and_the_trigger_take_their_edits() {
        use scenarium::EventDecl;

        let id = PortId::new;
        let events = |interface: &Interface| {
            interface
                .events()
                .iter()
                .map(|event| event.name.clone())
                .collect::<Vec<_>>()
        };
        let add = |interface: &Interface| {
            PortEdit::add(InterfaceSide::Events, interface).apply(interface, &Library::default())
        };
        let name = |interface: &Interface, port, name: &str| {
            PortEdit::Rename {
                side: InterfaceSide::Events,
                port: id(port),
                name: name.to_string(),
            }
            .apply(interface, &Library::default())
        };
        let strings = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        let two = add(&add(&interface()));
        let [one, other] = [0, 1].map(|idx: usize| two.events()[idx].id.get());
        assert_eq!(events(&two), strings(&["event", "event 2"]));
        let second = PortEdit::Remove {
            side: InterfaceSide::Events,
            port: id(one),
        }
        .apply(&two, &Library::default());
        assert_eq!(
            events(&add(&second)),
            strings(&["event 2", "event"]),
            "the free name, and not one more than the count"
        );
        let with = name(&two, one, "done");
        let with = name(&with, other, " failed ");
        let with =
            PortEdit::SetTrigger(Some(EventDecl::new("go"))).apply(&with, &Library::default());
        assert_eq!(events(&with), strings(&["done", "failed"]));
        assert_eq!(with.trigger(), Some(&EventDecl::new("go")));
        let moved = PortEdit::Move {
            side: InterfaceSide::Events,
            port: id(other),
            shift: Shift::Earlier,
        }
        .apply(&with, &Library::default());
        assert_eq!(events(&moved), strings(&["failed", "done"]));
        let renamed = PortEdit::Rename {
            side: InterfaceSide::Events,
            port: id(one),
            name: "finished".to_string(),
        }
        .apply(&with, &Library::default());
        assert_eq!(events(&renamed), strings(&["finished", "failed"]));
        let removed = PortEdit::Remove {
            side: InterfaceSide::Events,
            port: id(one),
        }
        .apply(&with, &Library::default());
        assert_eq!(events(&removed), strings(&["failed"]));
        let retriggered =
            PortEdit::RenameTrigger(" start ".to_owned()).apply(&with, &Library::default());
        assert_eq!(retriggered.trigger(), Some(&EventDecl::new("start")));
        assert_eq!(events(&retriggered), events(&with), "the events stay");
        for blank in ["", "  "] {
            for side in [InterfaceSide::Inputs, InterfaceSide::Events] {
                let port = if side == InterfaceSide::Events {
                    one
                } else {
                    1
                };
                let name = blank.to_owned();
                let port = id(port);
                let cleared =
                    PortEdit::Rename { side, port, name }.apply(&with, &Library::default());
                assert_eq!(cleared, with, "a blank name on {side:?} changes nothing");
            }
            assert_eq!(
                PortEdit::RenameTrigger(blank.to_owned()).apply(&with, &Library::default()),
                with,
                "a blank name keeps the trigger's own"
            );
        }
        let untriggered = PortEdit::SetTrigger(None).apply(&with, &Library::default());
        assert_eq!(untriggered.trigger(), None);
        assert_eq!(events(&untriggered), events(&with), "the events stay");
        let data = PortEdit::Rename {
            side: InterfaceSide::Inputs,
            port: id(1),
            name: " first ".to_string(),
        }
        .apply(&with, &Library::default());
        assert_eq!(
            data.event_ports(),
            with.event_ports(),
            "a data edit keeps the events"
        );
        assert_eq!(names(&data)[0], "first");
    }
}
