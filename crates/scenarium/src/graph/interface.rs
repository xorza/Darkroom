//! [`Interface`]: the ports a compound shows, on its instances and its boundary nodes.
//!
//! # Decisions
//!
//! - **A const-only input takes a wire from a const-only `Inputs` port, and from nothing else.**
//!   An instance holds only a constant there, so the compile lowers the wire to that constant.
//! - **An interface declares the events an instance fires and at most one trigger**
//!   ([`EventPorts`]), as Unreal's macro tunnels carry exec pins both ways. The trigger is the
//!   instance's own, as a sink has its own, so every node is triggered at one place and draws it
//!   one way. Inside, the `Inputs` node fires the trigger as its one event, under
//!   [`Interface::TRIGGER_EVENT`], and the `Outputs` node shows each event as a trigger, mirrored
//!   as the data ports are, so an event crosses the boundary as a wire does. Refused: a list of
//!   triggers, each a row on the instance, which draws an instance's triggers apart from every
//!   other node's.

use std::borrow::Cow;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::decl::ports::error::{PortList, PortsError};
use crate::decl::ports::{EventDecl, InputDecl, Numbered, OutputDecl, Ports, check_ids};
use crate::graph::node::Boundary;
use crate::identity::PortId;
use crate::library::Library;

/// The ports a compound shows, each a declaration under its id. A port keeps the declaration of
/// the port that made it, so a const-only input, a span and an enum are exposed as they are and
/// no edit inside the compound retypes the wires on its instances.
///
/// Held to the rules a func's ports pass ([`Ports::check`]), apart from an output never being
/// `Any`: a port made from an `Any` input is an `Any` output of the `Inputs` node. Built by
/// [`Self::checked`] alone, and only its inputs' defaults change after, which the ports its boundary
/// nodes derive hold none of, so those are never stale; the file and equality hold the ports alone.
#[derive(Clone, Debug)]
pub struct Interface {
    ports: Ports,
    event_ports: EventPorts,
    /// The `Inputs` node's ports: each interface input as an output of its type.
    inputs_node: Ports,
    /// The `Outputs` node's ports: each interface output as an optional input, so an unwired one
    /// leaves the instance's output unbound.
    outputs_node: Ports,
    /// The events the `Inputs` node fires: the trigger under [`Self::TRIGGER_EVENT`], or none.
    inputs_node_events: Option<Numbered<EventDecl>>,
}

/// The events an interface fires, each under a unique id, and its one trigger, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventPorts {
    /// What an instance fires, shown as triggers on the `Outputs` node.
    pub events: Vec<Numbered<EventDecl>>,
    /// The instance's own trigger, which the `Inputs` node fires as an event inside.
    pub trigger: Option<EventDecl>,
}

impl EventPorts {
    fn check(&self) -> Result<(), PortsError> {
        check_ids(self.events.iter().map(|event| event.id), PortList::Events)
    }
}

/// An interface as a file holds it: borrowed to write, owned once read.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InterfaceRepr<'a> {
    ports: Cow<'a, Ports>,
    event_ports: Cow<'a, EventPorts>,
}

impl Interface {
    /// The id the `Inputs` node fires the trigger under; the trigger needs no id of its own.
    pub const TRIGGER_EVENT: PortId = PortId::new(1);

    /// # Panics
    /// If `ports` are no interface's: see [`Self::checked`].
    pub fn new(ports: Ports) -> Self {
        match Self::checked(ports) {
            Ok(interface) => interface,
            Err(error) => panic!("{error}"),
        }
    }

    /// Refuses what [`Ports::check`] refuses.
    pub fn checked(ports: Ports) -> Result<Self, PortsError> {
        ports.check()?;
        let inputs_node = Ports {
            inputs: Vec::new(),
            outputs: ports
                .inputs
                .iter()
                .map(|input| {
                    Numbered::new(
                        input.id,
                        OutputDecl {
                            description: input.description.clone(),
                            ..OutputDecl::new(input.name.clone(), input.data_type)
                        },
                    )
                })
                .collect(),
        };
        let outputs_node = Ports {
            inputs: ports
                .outputs
                .iter()
                .map(|output| {
                    Numbered::new(
                        output.id,
                        InputDecl {
                            description: output.description.clone(),
                            ..InputDecl::optional(output.name.clone(), output.data_type)
                        },
                    )
                })
                .collect(),
            outputs: Vec::new(),
        };
        Ok(Self {
            ports,
            event_ports: EventPorts::default(),
            inputs_node,
            outputs_node,
            inputs_node_events: None,
        })
    }

    /// Clears each input's default `library` refuses, and hands back what it cleared.
    pub(super) fn clear_refused_defaults(
        &mut self,
        library: &Library,
    ) -> Vec<(PortId, ConstValue)> {
        // The boundary ports derived from an input hold no default.
        self.ports
            .inputs
            .iter_mut()
            .filter(|input| !library.admits_default(input))
            .filter_map(|input| Some((input.id, input.default_value.take()?)))
            .collect()
    }

    /// Hands each input's type and default to `keep`, to rewrite, and takes out each it answers
    /// `false` for.
    ///
    /// # Panics
    /// If one it keeps is no longer a constant its input declares.
    pub fn retain_defaults(&mut self, mut keep: impl FnMut(DataType, &mut ConstValue) -> bool) {
        // The boundary ports derived from an input hold no default.
        for input in &mut self.ports.inputs {
            let data_type = input.data_type;
            input.default_value.take_if(|value| !keep(data_type, value));
        }
        self.ports
            .check()
            .expect("a default stays one its input declares");
    }

    /// This interface with `event_ports`, refused for an event id twice.
    pub fn with_event_ports(self, event_ports: EventPorts) -> Result<Self, PortsError> {
        event_ports.check()?;
        let inputs_node_events = event_ports
            .trigger
            .clone()
            .map(|trigger| Numbered::new(Self::TRIGGER_EVENT, trigger));
        Ok(Self {
            event_ports,
            inputs_node_events,
            ..self
        })
    }

    pub const fn event_ports(&self) -> &EventPorts {
        &self.event_ports
    }

    pub fn events(&self) -> &[Numbered<EventDecl>] {
        &self.event_ports.events
    }

    pub const fn trigger(&self) -> Option<&EventDecl> {
        self.event_ports.trigger.as_ref()
    }

    /// The events the `Inputs` node fires: the trigger under [`Self::TRIGGER_EVENT`], or none.
    pub(crate) const fn inputs_node_events(&self) -> &[Numbered<EventDecl>] {
        self.inputs_node_events.as_slice()
    }

    pub const fn ports(&self) -> &Ports {
        &self.ports
    }

    pub fn inputs(&self) -> &[Numbered<InputDecl>] {
        &self.ports.inputs
    }

    pub fn outputs(&self) -> &[Numbered<OutputDecl>] {
        &self.ports.outputs
    }

    /// The ports the boundary node on `side` shows, the interface from inside the compound.
    pub(crate) const fn boundary_ports(&self, side: Boundary) -> &Ports {
        match side {
            Boundary::Inputs => &self.inputs_node,
            Boundary::Outputs => &self.outputs_node,
        }
    }
}

impl Default for Interface {
    fn default() -> Self {
        Self::new(Ports::default())
    }
}

impl PartialEq for Interface {
    /// What the interface derives is left out, as the ports decide it.
    fn eq(&self, other: &Self) -> bool {
        self.ports == other.ports && self.event_ports == other.event_ports
    }
}

impl Eq for Interface {}

impl Serialize for Interface {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        InterfaceRepr {
            ports: Cow::Borrowed(&self.ports),
            event_ports: Cow::Borrowed(&self.event_ports),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Interface {
    /// Checked as [`Self::checked`] checks, so a file cannot give two ports one id.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let InterfaceRepr { ports, event_ports } = InterfaceRepr::deserialize(deserializer)?;
        Self::checked(ports.into_owned())
            .and_then(|interface| interface.with_event_ports(event_ports.into_owned()))
            .map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use common::SerdeFormat;

    use crate::data::const_value::ConstValue;
    use crate::data::data_type::file_kind::FileKindId;
    use crate::data::data_type::{DataType, FileMode};
    use crate::decl::ports::error::{PortList, PortsError};
    use crate::decl::ports::{InputDecl, Numbered, OutputDecl, Ports};
    use crate::graph::interface::Interface;
    use crate::graph::node::Boundary;
    use crate::identity::PortId;

    fn input(id: u32) -> Numbered<InputDecl> {
        Numbered::new(
            PortId::new(id),
            InputDecl::optional("in", DataType::Float)
                .default(0.5)
                .description("gain"),
        )
    }

    fn output(id: u32) -> Numbered<OutputDecl> {
        Numbered::new(
            PortId::new(id),
            OutputDecl::new("out", DataType::Int).description("count"),
        )
    }

    fn ports(inputs: Vec<Numbered<InputDecl>>, outputs: Vec<Numbered<OutputDecl>>) -> Ports {
        Ports { inputs, outputs }
    }

    /// The rules a func's ports pass: an id unique on its side, and a default its input takes. An
    /// input and an output may share an id, as a func's input 1 and output 1 do.
    #[test]
    fn checked_refuses_what_a_func_refuses() {
        assert_eq!(
            Interface::checked(ports(vec![input(1), input(1)], vec![])).err(),
            Some(PortsError::DuplicateId {
                list: PortList::Inputs,
                idx: 1,
                port_id: PortId::new(1)
            })
        );
        let mut wrong_default = input(1);
        wrong_default.default_value = Some(ConstValue::String("loud".into()));
        assert_eq!(
            Interface::checked(ports(vec![wrong_default], vec![])).err(),
            Some(PortsError::InvalidDefault { idx: 0 })
        );
        let interface = Interface::new(ports(vec![input(1)], vec![output(1)]));
        assert_eq!(interface.inputs(), [input(1)]);
        assert_eq!(interface.outputs(), [output(1)]);
    }

    /// Each default is handed with its type, once; one kept holds what was written into it, one not
    /// kept goes, and an input with none is not asked about.
    #[test]
    fn the_defaults_are_rewritten_or_taken_out() {
        let path = |id: u32, default: Option<&str>| {
            let mut input = InputDecl::optional("path", DataType::Dir);
            input.default_value = default.map(|path| ConstValue::FsPath(path.into()));
            Numbered::new(PortId::new(id), input)
        };
        let mut interface = Interface::new(ports(
            vec![input(1), path(2, Some("a")), path(3, None)],
            vec![output(1)],
        ));
        let mut asked = Vec::new();
        interface.retain_defaults(|data_type, value| {
            asked.push(data_type);
            if let Some([path]) = value.as_fs_paths_mut() {
                path.push('b');
            }
            data_type == DataType::Dir
        });
        assert_eq!(asked, [DataType::Float, DataType::Dir]);
        let mut bare = input(1);
        bare.default_value = None;
        assert_eq!(
            interface.inputs(),
            [bare, path(2, Some("ab")), path(3, None)]
        );
    }

    /// The `Inputs` node shows each interface input as an output of its id, name, type and
    /// description; the `Outputs` node each interface output as an optional input, no default.
    #[test]
    fn each_boundary_node_mirrors_the_ports() {
        let required = Numbered::new(
            PortId::new(2),
            InputDecl::required("path", DataType::Dir).const_only(),
        );
        let interface = Interface::new(ports(vec![input(1), required], vec![output(3)]));
        assert_eq!(
            *interface.boundary_ports(Boundary::Inputs),
            ports(
                vec![],
                vec![
                    Numbered::new(
                        PortId::new(1),
                        OutputDecl::new("in", DataType::Float).description("gain")
                    ),
                    Numbered::new(PortId::new(2), OutputDecl::new("path", DataType::Dir)),
                ],
            )
        );
        assert_eq!(
            *interface.boundary_ports(Boundary::Outputs),
            ports(
                vec![Numbered::new(
                    PortId::new(3),
                    InputDecl::optional("out", DataType::Int).description("count")
                )],
                vec![],
            )
        );
    }

    /// A round trip keeps every port, a file input's kind and mode included, and a document
    /// repeating a port id is refused at decode.
    #[test]
    fn an_interface_round_trips_and_a_shared_id_is_refused() {
        let image = Numbered::new(
            PortId::new(2),
            InputDecl::required(
                "image",
                DataType::File {
                    kind: FileKindId::from_u128(9),
                    mode: FileMode::OpenMany,
                },
            ),
        );
        let interface = Interface::new(ports(vec![input(1), image], vec![output(3)]));
        let ron = SerdeFormat::Ron.serialize(&interface).unwrap();
        assert_eq!(
            SerdeFormat::Ron.deserialize::<Interface>(&ron).unwrap(),
            interface
        );

        let ron = String::from_utf8(ron).unwrap();
        assert_eq!(ron.matches("id: 2,").count(), 1, "{ron}");
        let shared = ron.replace("id: 2,", "id: 1,");
        assert!(
            SerdeFormat::Ron
                .deserialize::<Interface>(shared.as_bytes())
                .is_err(),
            "{shared}"
        );
    }

    /// Events hold one id each, round-trip with the ports and trigger, and count in equality; the
    /// `Inputs` node fires the trigger under the one id it takes.
    #[test]
    fn events_and_the_trigger_round_trip_and_events_hold_their_ids_apart() {
        use crate::decl::ports::EventDecl;
        use crate::graph::interface::EventPorts;

        let event = |id: u32, name: &str| Numbered::new(PortId::new(id), EventDecl::new(name));
        let base = Interface::new(ports(vec![input(1)], vec![]));
        assert_eq!(
            base.clone()
                .with_event_ports(EventPorts {
                    events: vec![event(1, "a"), event(1, "b")],
                    trigger: None,
                })
                .err(),
            Some(PortsError::DuplicateId {
                list: PortList::Events,
                idx: 1,
                port_id: PortId::new(1),
            })
        );
        let with = base
            .clone()
            .with_event_ports(EventPorts {
                events: vec![event(1, "done")],
                trigger: Some(EventDecl::new("go")),
            })
            .unwrap();
        assert_ne!(with, base, "the events count");
        assert_eq!(with.events()[0].name, "done");
        assert_eq!(with.trigger(), Some(&EventDecl::new("go")));
        assert_eq!(
            with.inputs_node_events(),
            [Numbered::new(
                Interface::TRIGGER_EVENT,
                EventDecl::new("go")
            )]
        );
        assert_eq!(base.trigger(), None);
        assert_eq!(base.inputs_node_events(), []);
        let ron = SerdeFormat::Ron.serialize(&with).unwrap();
        assert_eq!(
            SerdeFormat::Ron.deserialize::<Interface>(&ron).unwrap(),
            with
        );
    }
}
