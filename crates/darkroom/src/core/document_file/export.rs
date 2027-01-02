//! Export: a compound and those it places written as a library document, each path it holds
//! bundled into the archive or stripped.
//!
//! - **An export lists every path the definition holds, and each is bundled or stripped**, with
//!   its size; stripped is the default, as an absolute path names the author's system and
//!   nothing on the receiver's. An output path and a folder are always stripped, as neither names a
//!   file to bundle; a path one input writes and another reads is the file the other reads.
//! - **An export is a library document**: the definitions, the exported one marked shared, and a
//!   main graph holding one instance of it, where its author may wire it to sample inputs. As
//!   Blender's asset library file, an ordinary blend-file. With a file bundled it is one
//!   `.darkroomz`, as Blender packs external files into the blend-file
//!   ([packed data](https://docs.blender.org/manual/en/latest/files/blend/packed_data.html));
//!   with none, a document of either form. Refused: a folder of the document and its files, as
//!   Unreal's Migrate writes, which is two things to send.
//! - **A path the receiver must choose is an interface input.** Its value sits on the instance,
//!   outside the definition, and an export has nothing to strip.
//! - **Export is a Graph menu command on the selected instance, else the compound the pane
//!   shows**, beside Make Unique and Remove Unused, and asks in a modal dialog, as Save does.

use std::collections::{BTreeMap, BTreeSet};

use glam::Vec2;
use scenarium::{
    Binding, CompoundId, ConstValue, Graph, GraphId, GraphSet, InputPort, Library, Node, Scope,
};

use common::fs;

use crate::core::document::Document;
use crate::core::document::carried::CarriedSet;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::path_use::{self, PathUse};

/// One path the definitions an export writes hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExportPath {
    pub(crate) path: String,
    pub(crate) kind: ExportPathKind,
}

/// Whether an export can carry what a path names; each but [`Self::Input`] is always stripped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportPathKind {
    Input {
        /// `None` for a file that is not there to read.
        size: Option<u64>,
    },
    Folder,
    /// A path only written to.
    Output,
}

impl ExportPathKind {
    /// Of `path`, which is held where `path_use` says. A constant of an `Any` input is one it may
    /// read.
    fn read(path: &str, path_use: Option<PathUse>) -> Self {
        match path_use {
            Some(PathUse::Writes) => Self::Output,
            Some(PathUse::Folder) => Self::Folder,
            Some(PathUse::Reads) | None => match fs::metadata(path) {
                Ok(metadata) if metadata.is_dir() => Self::Folder,
                Ok(metadata) => Self::Input {
                    size: Some(metadata.len()),
                },
                Err(_) => Self::Input { size: None },
            },
        }
    }
}

/// Each path compound `id` of `document` and each compound it places hold, as a constant or an
/// interface input's default, each once, sorted, with its size read off the disk: what the export
/// dialog lists.
pub(crate) fn export_paths(
    document: &Document,
    id: CompoundId,
    library: &Library,
) -> Vec<ExportPath> {
    let mut values: Vec<(&ConstValue, Option<PathUse>)> = Vec::new();
    for placed in document.graphs.placed_first([id]) {
        let graph_id = GraphId::Compound(placed);
        let scope = document.graphs.scope(library, graph_id);
        let graph = document.graphs.graph(graph_id);
        for (port, binding) in graph.wiring().bindings() {
            if let Binding::Const(value) = binding {
                values.push((value, PathUse::of_input(scope, graph, port)));
            }
        }
        let compound = document.graphs.compound(placed);
        let interface = &compound.expect("a placed compound is held").decl.interface;
        for input in interface.inputs() {
            if let Some(value) = &input.default_value {
                values.push((value, PathUse::of_type(input.data_type)));
            }
        }
    }
    let mut paths: BTreeMap<&str, ExportPathKind> = BTreeMap::new();
    for (value, path_use) in values {
        for path in value.as_fs_paths().into_iter().flatten() {
            let held = paths.get(path.as_str());
            if !path.is_empty() && !matches!(held, Some(ExportPathKind::Input { .. })) {
                paths.insert(path, ExportPathKind::read(path, path_use));
            }
        }
    }
    paths
        .into_iter()
        .map(|(path, kind)| ExportPath {
            path: path.to_owned(),
            kind,
        })
        .collect()
}

/// The library document an export of `document`'s compound `id` writes: it and each compound it
/// places, with their views and locks, `id` marked shared, each path stripped but those of
/// `bundled` that are not written to, and a main graph holding one instance of `id`.
pub(crate) fn exported(
    document: &Document,
    id: CompoundId,
    library: &Library,
    bundled: &BTreeSet<String>,
) -> Document {
    let CarriedSet {
        definitions,
        manifest,
    } = CarriedSet::of(document, [id], library);
    let mut graphs = GraphSet::default();
    graphs.learn_type_names(manifest.types(), library);
    let mut sides = BTreeMap::new();
    for carried in definitions {
        let held = carried.id;
        let (mut compound, mut side) = carried.into_parts();
        let scope = document.graphs.scope(library, GraphId::Compound(held));
        strip(&mut compound.graph, scope, bundled);
        compound.decl.interface.retain_defaults(|data_type, value| {
            keep_bundled(value, PathUse::of_type(data_type), bundled)
        });
        graphs.insert_compound(held, compound);
        side.marks.shared = held == id;
        sides.insert(held, side);
    }
    let instance = Node::instance(id);
    let node_id = graphs.main_mut().add(instance);
    let mut exported = Document::from(graphs);
    exported.main_view.node_placements.insert(
        node_id,
        NodePlacement {
            pos: Vec2::ZERO,
            z: 0,
        },
    );
    exported.sides = sides;
    exported
}

/// Take out of `graph`, whose nodes `scope` declares, each path constant [`keep_bundled`] does not
/// keep, and each ghost constant that holds a path, as the dialog lists none of them.
fn strip(graph: &mut Graph, scope: Scope<'_>, bundled: &BTreeSet<String>) {
    path_use::take_ghost_paths(graph);
    let ports: Vec<InputPort> = graph.wiring().bindings().map(|(port, _)| port).collect();
    for port in ports {
        let Some(Binding::Const(value)) = graph.wiring().binding(port) else {
            continue;
        };
        let mut kept = value.clone();
        let keeps = keep_bundled(&mut kept, PathUse::of_input(scope, graph, port), bundled);
        if !keeps || kept != *value {
            graph.set_input_binding(port, keeps.then_some(Binding::Const(kept)));
        }
    }
}

/// Take out of `value`, held where `path_use` says, each path not in `bundled`, and each one
/// written to. Whether it stays: a path or a list left with none does not, and what holds no path,
/// an unset one among it, does.
fn keep_bundled(
    value: &mut ConstValue,
    path_use: Option<PathUse>,
    bundled: &BTreeSet<String>,
) -> bool {
    let keeps = |path: &String| path_use != Some(PathUse::Writes) && bundled.contains(path);
    match value {
        ConstValue::FsPath(path) => path.is_empty() || keeps(path),
        ConstValue::FsPaths(paths) => {
            paths.retain(keeps);
            !paths.is_empty()
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use common::{TempDir, fs};
    use scenarium::{
        Binding, Compound, CompoundId, ConstValue, DataType, FileKindId, FileMode, FuncId,
        GhostBinding, GraphId, InputDecl, InputPort, InputState, Interface, Library, Node,
        Numbered, PortId, Ports, TypeNames, TypeRef, internals,
    };

    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::document_file::export::{ExportPath, ExportPathKind, export_paths, exported};

    /// The dialog lists each path of the definition once with its size, a constant's and an
    /// interface default's, an output and a folder marked; the export keeps a bundled input's path,
    /// strips an unbundled one, every output, an instance's too, and every path a ghost holds, marks
    /// the definition shared and places one instance of it.
    #[test]
    fn an_export_lists_each_path_and_strips_what_it_does_not_bundle() {
        let dir = TempDir::new("darkroom-export");
        let (kept, dropped) = (dir.join("kept.fits"), dir.join("dropped.fits"));
        fs::write(&kept, b"12345").unwrap();
        fs::write(&dropped, b"12").unwrap();
        let file = |mode| DataType::File {
            kind: FileKindId::from_u128(1),
            mode,
        };
        let func = internals::stub_func(FuncId::unique(), "io")
            .input(1, InputDecl::optional("read", file(FileMode::Open)))
            .input(2, InputDecl::optional("also", file(FileMode::Open)))
            .input(3, InputDecl::optional("write", file(FileMode::Save)))
            .input(6, InputDecl::optional("folder", DataType::Dir))
            .input(7, InputDecl::optional("some", file(FileMode::OpenMany)))
            .input(8, InputDecl::optional("none", file(FileMode::OpenMany)))
            .input(9, InputDecl::optional("unset", file(FileMode::Open)))
            .build();
        let mut library = Library::default();
        library.add(func.clone());
        // A compound the exported one places, whose one input writes and declares where.
        let default = |id, name, mode, path: &str| {
            let value = ConstValue::FsPath(path.to_string());
            Numbered::new(
                PortId::new(id),
                InputDecl::optional(name, file(mode)).default(value),
            )
        };
        let interface = |inputs| {
            Interface::new(Ports {
                inputs,
                outputs: Vec::new(),
            })
        };
        let writer = CompoundId::from_u128(2);
        let write_default = interface(vec![default(1, "to", FileMode::Save, "/out/default.fits")]);
        let folder = dir.path().to_str().unwrap().to_string();
        let mut compound = Compound::new(
            "Calibrate",
            interface(vec![
                default(1, "dark", FileMode::Open, kept.to_str().unwrap()),
                default(2, "flat", FileMode::Open, "/flat.fits"),
            ]),
        );
        let instance = compound.graph.add(Node::instance(writer));
        let written_inside = InputPort::new(instance, PortId::new(1));
        compound.graph.set_input_binding(
            written_inside,
            // Also read below, which wins the list.
            Binding::Const(ConstValue::FsPath(kept.to_str().unwrap().to_string())),
        );
        let node = compound.graph.add(Node::from(&func));
        let path = |p: &Path| p.to_str().unwrap().to_string();
        let port = |n| InputPort::new(node, PortId::new(n));
        for (n, value) in [
            (1, path(&kept)),
            (2, path(&dropped)),
            (3, "/out/x.fits".to_string()),
            (6, folder.clone()),
        ] {
            compound
                .graph
                .set_input_binding(port(n), Binding::Const(ConstValue::FsPath(value)));
        }
        for (n, value) in [
            (7, ConstValue::FsPaths(vec![path(&kept), path(&dropped)])),
            (8, ConstValue::FsPaths(vec![path(&dropped)])),
            (9, ConstValue::FsPath(String::new())),
        ] {
            compound
                .graph
                .set_input_binding(port(n), Binding::Const(value));
        }
        let ghost = |value| InputState::Ghost(GhostBinding::from(Binding::Const(value)));
        compound.graph.set_input_state(
            port(4),
            ghost(ConstValue::FsPath("/home/me/lost.fits".to_string())),
        );
        compound
            .graph
            .set_input_state(port(5), ghost(ConstValue::Int(7)));
        let id = CompoundId::from_u128(1);
        let mut fixture = DocumentFixture::default();
        let written_to = Compound::new("Write", write_default);
        insert_compound(&mut fixture.document, writer, written_to);
        insert_compound(&mut fixture.document, id, compound);
        let mut document = fixture.document;
        document.sides.get_mut(&writer).unwrap().marks.locked = true;
        let kind = TypeRef::of(file(FileMode::Open)).unwrap();
        let names = TypeNames::from_iter([(kind, "Frame")]);
        document.graphs.learn_type_names(&names, &library);

        let listed = |path: &str, kind| ExportPath {
            path: path.to_string(),
            kind,
        };
        let input = |size| ExportPathKind::Input { size };
        let mut expected = [
            listed("/flat.fits", input(None)),
            listed("/out/default.fits", ExportPathKind::Output),
            listed("/out/x.fits", ExportPathKind::Output),
            listed(&folder, ExportPathKind::Folder),
            listed(&path(&dropped), input(Some(2))),
            listed(&path(&kept), input(Some(5))),
        ];
        expected.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(export_paths(&document, id, &library), expected);
        let bundled = BTreeSet::from([path(&kept), "/out/x.fits".to_string()]);
        let written = exported(&document, id, &library, &bundled);
        let bindings = written.graphs.graph(GraphId::Compound(id)).wiring();
        assert_eq!(
            bindings.binding(port(1)),
            Some(&Binding::Const(ConstValue::FsPath(path(&kept))))
        );
        assert_eq!(bindings.binding(port(2)), None, "unbundled, stripped");
        assert_eq!(
            bindings.binding(port(3)),
            None,
            "an output is always stripped"
        );
        assert_eq!(bindings.binding(port(6)), None, "a folder is no file");
        assert_eq!(
            bindings.binding(port(7)),
            Some(&Binding::Const(ConstValue::FsPaths(vec![path(&kept)]))),
            "a list keeps what is bundled"
        );
        assert_eq!(bindings.binding(port(8)), None, "a list left empty");
        assert_eq!(
            bindings.binding(port(9)),
            Some(&Binding::Const(ConstValue::FsPath(String::new()))),
            "an unset path names no file"
        );
        assert_eq!(
            bindings.binding(written_inside),
            None,
            "an instance's output, though another input reads the file"
        );
        let defaults = |id| {
            let compound = written.graphs.compound(id).unwrap();
            let inputs = compound.decl.interface.inputs().iter();
            inputs
                .map(|input| input.default_value.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            defaults(id),
            [Some(ConstValue::FsPath(path(&kept))), None],
            "a default is bundled or stripped as a constant is"
        );
        assert_eq!(defaults(writer), [None]);
        let written_graph = written.graphs.graph(GraphId::Compound(id));
        assert_eq!(
            written_graph.input_state(port(4)),
            InputState::Unbound,
            "a ghost's path is always stripped"
        );
        assert_eq!(
            written_graph.input_state(port(5)),
            ghost(ConstValue::Int(7)),
            "a ghost that names no file stays"
        );
        let marks = [id, writer].map(|held| &written.sides[&held].marks);
        assert_eq!(marks.map(|marks| marks.shared), [true, false]);
        assert_eq!(
            marks.map(|marks| marks.locked),
            [false, true],
            "the author's lock travels"
        );
        assert_eq!(
            written.graphs.type_name(&library, file(FileMode::Open)),
            "Frame",
            "a type this build lacks keeps its name"
        );
        assert_eq!(
            written
                .graphs
                .main()
                .iter()
                .filter(|n| n.compound() == Some(id))
                .count(),
            1
        );
        written.validate().unwrap();
    }
}
