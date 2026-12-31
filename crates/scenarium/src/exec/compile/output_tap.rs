//! [`OutputTap`]: a sink a compile adds beside the nodes of its graphs.

use crate::decl::func::Func;
use crate::identity::PortId;
use crate::identity::program_id::ProgramId;

/// A sink of the program that reads one output and is in no graph: how a host watches a value with no
/// edit of what it compiles. It runs as any sink does, so also where an event runs the sinks.
///
/// As Blender hands the evaluation its viewers beside the node tree, as [side effect
/// nodes](https://github.com/blender/blender/blob/main/source/blender/nodes/NOD_geometry_nodes_lazy_function.hh).
/// Refused: a node added to a copy of the graphs, which every instance of a compound would get.
#[derive(Clone, Copy, Debug)]
pub struct OutputTap<'a> {
    /// The program node it becomes, by which it is asked for and reported. The host names it, as the
    /// cache knows it again by the same name in the next program. No node of the graphs has it, nor
    /// another tap.
    pub id: ProgramId,
    /// The node whose output it reads, an instance and an `Inputs` node among them.
    pub on: ProgramId,
    pub output: PortId,
    /// A sink of one input. It is in no library.
    pub func: &'a Func,
}
