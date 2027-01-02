//! [`PathUse`]: what an input does with the path it holds.

use scenarium::{DataType, FileMode, GhostSource, Graph, InputPort, InputState, Scope};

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

/// Take each ghost constant that holds a path out of `graph`, and return its input. It goes whole
/// as its definition leaves or enters a file: no declaration says what the path was for, so it may
/// be its author's output, and nothing shows it.
pub(crate) fn take_ghost_paths(graph: &mut Graph) -> Vec<InputPort> {
    let taken: Vec<InputPort> = graph
        .ghost_wiring()
        .bindings()
        .filter(|(_, ghost)| match &ghost.source {
            GhostSource::Const(value) => value
                .as_fs_paths()
                .is_some_and(|paths| paths.iter().any(|path| !path.is_empty())),
            GhostSource::Wire { .. } => false,
        })
        .map(|(port, _)| port)
        .collect();
    for &port in &taken {
        graph.set_input_state(port, InputState::Unbound);
    }
    taken
}
