//! [`PathUse`]: what an input does with the path it holds.

use scenarium::{DataType, FileMode, Graph, InputPort, Scope};

/// The one answer a pack, an export and a definition that enters read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathUse {
    /// It reads the files it names.
    Reads,
    /// It writes the file it names.
    Writes,
    Folder,
}

impl PathUse {
    /// `None` for a type that holds no path, and for `Any`, which says nothing of one it holds.
    pub(crate) const fn of_type(data_type: DataType) -> Option<Self> {
        match data_type {
            DataType::File {
                mode: FileMode::Open | FileMode::OpenMany,
                ..
            } => Some(Self::Reads),
            DataType::File {
                mode: FileMode::Save,
                ..
            } => Some(Self::Writes),
            DataType::Dir => Some(Self::Folder),
            DataType::Any
            | DataType::Float
            | DataType::Int
            | DataType::Bool
            | DataType::String
            | DataType::Custom(_)
            | DataType::Enum(_) => None,
        }
    }

    /// Of the input at `port`, which `graph` binds, as `scope` declares its node: a func, an
    /// instance or a boundary node alike.
    pub(crate) fn of_input(scope: Scope<'_>, graph: &Graph, port: InputPort) -> Option<Self> {
        let node = graph
            .find(port.node_id)
            .expect("a bound input's node is in the graph");
        let input = scope
            .decl(node)
            .ports()
            .input(port.port)
            .expect("a bound input is declared");
        Self::of_type(input.data_type)
    }
}
