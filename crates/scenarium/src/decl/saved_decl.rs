//! [`SavedDecl`]: what a document remembers of a declaration, enough to draw it and to tell what
//! changed, nothing to run.
//!
//! # Decisions
//!
//! - **The word is "saved"**, the form a thing has in the file, as darkroom's `SavedPaths`.
//!   Refused: "outline", which is a glyph's ring in the editor and a shape's edge in `palantir`.
//! - **A saved declaration holds a port's id, name, type and default, and no more.** Refused:
//!   the whole [`Ports`](crate::Ports) of a func, which writes every tooltip and span
//!   into each document that names it.

use serde::{Deserialize, Serialize};

use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::decl::ports;
use crate::decl::ports::Numbered;
use crate::decl::ports::error::{PortList, PortsError};
use crate::identity::PortId;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPort {
    pub name: String,
    pub data_type: DataType,
}

/// A port as the graph shows it, borrowed from wherever its name and type are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShownPort<'a> {
    pub name: &'a str,
    pub data_type: DataType,
}

impl<'a> From<&'a SavedPort> for ShownPort<'a> {
    fn from(saved: &'a SavedPort) -> Self {
        Self {
            name: &saved.name,
            data_type: saved.data_type,
        }
    }
}

/// What a trigger shows by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShownTrigger<'a> {
    /// Its node alone.
    Own,
    /// An event of the interface the node passes out.
    Event(&'a str),
}

/// An input as its declaration last showed it, with the default it gave a new node. Flat, as a
/// file writes one for each input of each func it names.
///
/// A path input saves no default: it is the machine's, not the func's, and a file that went to
/// another person would carry the folders of the one it was saved on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedInput {
    pub name: String,
    pub data_type: DataType,
    pub default_value: Option<ConstValue>,
}

impl SavedInput {
    pub fn port(&self) -> SavedPort {
        SavedPort {
            name: self.name.clone(),
            data_type: self.data_type,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedEvent {
    pub name: String,
}

/// A declaration as a document last saw it: its name, category, and ports and events in the order
/// it showed them. What a [`Manifest`](crate::Manifest) holds of each func and a
/// [`GhostNode`](crate::GhostNode) of the node it was.
///
/// Each side holds an id once, which a read of a file checks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SavedDeclRepr")]
pub struct SavedDecl {
    pub name: String,
    pub category: String,
    pub inputs: Vec<Numbered<SavedInput>>,
    pub outputs: Vec<Numbered<SavedPort>>,
    pub events: Vec<Numbered<SavedEvent>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename = "SavedDecl")]
struct SavedDeclRepr {
    name: String,
    category: String,
    inputs: Vec<Numbered<SavedInput>>,
    outputs: Vec<Numbered<SavedPort>>,
    events: Vec<Numbered<SavedEvent>>,
}

impl TryFrom<SavedDeclRepr> for SavedDecl {
    type Error = PortsError;

    fn try_from(repr: SavedDeclRepr) -> Result<Self, PortsError> {
        let SavedDeclRepr {
            name,
            category,
            inputs,
            outputs,
            events,
        } = repr;
        ports::check_ids(inputs.iter().map(|input| input.id), PortList::Inputs)?;
        ports::check_ids(outputs.iter().map(|output| output.id), PortList::Outputs)?;
        ports::check_ids(events.iter().map(|event| event.id), PortList::Events)?;
        Ok(Self {
            name,
            category,
            inputs,
            outputs,
            events,
        })
    }
}

impl SavedDecl {
    pub fn input(&self, id: PortId) -> Option<&SavedInput> {
        self.inputs
            .iter()
            .find(|input| input.id == id)
            .map(|input| &input.port)
    }

    pub fn output(&self, id: PortId) -> Option<&SavedPort> {
        self.outputs
            .iter()
            .find(|output| output.id == id)
            .map(|output| &output.port)
    }

    pub fn event(&self, id: PortId) -> Option<&SavedEvent> {
        self.events
            .iter()
            .find(|event| event.id == id)
            .map(|event| &event.port)
    }
}

#[cfg(test)]
mod tests {
    use common::{ErrorChain, SerdeFormat};

    use crate::data::data_type::DataType;
    use crate::decl::ports::Numbered;
    use crate::decl::ports::error::{PortList, PortsError};
    use crate::decl::saved_decl::{SavedDecl, SavedEvent, SavedInput, SavedPort};
    use crate::identity::PortId;

    fn input(id: u32, name: &str) -> Numbered<SavedInput> {
        Numbered::new(
            PortId::new(id),
            SavedInput {
                name: name.to_owned(),
                data_type: DataType::Int,
                default_value: None,
            },
        )
    }

    fn output(id: u32) -> Numbered<SavedPort> {
        Numbered::new(
            PortId::new(id),
            SavedPort {
                name: "out".to_owned(),
                data_type: DataType::Int,
            },
        )
    }

    fn event(id: u32) -> Numbered<SavedEvent> {
        Numbered::new(
            PortId::new(id),
            SavedEvent {
                name: "tick".to_owned(),
            },
        )
    }

    /// A file that gives two ports of one side one id is refused, naming the second; one id on each
    /// side is three ports.
    #[test]
    fn a_file_gives_each_port_of_a_side_its_own_id() {
        let valid = SavedDecl {
            name: "f".to_owned(),
            category: String::new(),
            inputs: vec![input(1, "a")],
            outputs: vec![output(1)],
            events: vec![event(1)],
        };
        let cases = [
            (valid.clone(), None),
            (
                SavedDecl {
                    inputs: vec![input(1, "a"), input(1, "b")],
                    ..valid.clone()
                },
                Some(PortList::Inputs),
            ),
            (
                SavedDecl {
                    outputs: vec![output(1), output(1)],
                    ..valid.clone()
                },
                Some(PortList::Outputs),
            ),
            (
                SavedDecl {
                    events: vec![event(1), event(1)],
                    ..valid
                },
                Some(PortList::Events),
            ),
        ];
        for (decl, repeated) in cases {
            let bytes = SerdeFormat::Ron.serialize(&decl).unwrap();
            let read = SerdeFormat::Ron.deserialize::<SavedDecl>(&bytes);
            let Some(list) = repeated else {
                assert_eq!(read.unwrap(), decl);
                continue;
            };
            let expected = PortsError::DuplicateId {
                list,
                idx: 1,
                port_id: PortId::new(1),
            };
            let message = ErrorChain::new(&read.unwrap_err()).to_string();
            assert!(message.contains(&expected.to_string()), "{message}");
        }
    }
}
