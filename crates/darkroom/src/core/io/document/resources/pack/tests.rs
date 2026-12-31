use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use common::{CancelToken, TempDir, fs};
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, DataType, FileKindId, FileMode, FuncId, GraphId,
    InputDecl, InputPort, Interface, Library, Node, Numbered, PortId, Ports, internals,
};

use crate::core::document::Document;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::io::document::job_progress::JobProgress;
use crate::core::io::document::resources::pack::{
    PackError, Repointed, copy_all, repointed, sources,
};

/// The whole of a pack, as one step.
fn pack(document: &Document, library: &Library, root: &Path) -> Result<Vec<Repointed>, PackError> {
    let copies = copy_all(
        &sources(document, library, root),
        root,
        &JobProgress::default(),
    )?;
    Ok(repointed(document, library, &copies))
}

/// A token set once the first of two files is copied: the pack stops with `Cancelled` before the
/// second, and leaves the first's folder and no temporary file.
#[test]
fn a_cancelled_pack_stops_and_leaves_no_temporary_file() {
    let dir = TempDir::new("darkroom-pack-cancelled");
    let paths = [("a.png", b"aaaa"), ("b.png", b"bbbb")].map(|(name, bytes)| {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    });
    let root = dir.join("doc.darkroom-resources");
    let copy_until = |wakes: usize| {
        let token = Arc::new(OnceLock::<CancelToken>::new());
        let left = AtomicUsize::new(wakes);
        let progress = JobProgress::watched({
            let token = Arc::clone(&token);
            Arc::new(move || {
                if left.fetch_sub(1, Ordering::Relaxed) == 1 {
                    token.get().unwrap().cancel();
                }
            })
        });
        token.set(progress.cancel.clone()).unwrap();
        copy_all(&BTreeSet::from(paths.clone()), &root, &progress)
    };
    // The pack wakes as it begins, and after each file.
    for (wakes, folders) in [(1, 0), (2, 1)] {
        assert!(matches!(copy_until(wakes), Err(PackError::Cancelled)));
        assert_eq!(fs::read_dir(&root).unwrap().count(), folders);
    }
}

/// A node reading one file on input 1 and several on 2, writing one on 3, and reading a folder on
/// 4: a pack copies `a.png` and `b.png` once each into `<digest>/<name>`, read-only, and names the
/// copies on the two reading inputs alone, and `c.png` the default of an interface input that reads
/// it, none in a locked compound; a second pack finds every
/// file in the folder and changes nothing.
#[test]
fn a_pack_copies_each_file_an_input_reads_once_and_names_the_copies() {
    let dir = TempDir::new("darkroom-pack");
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let (a, b) = (file("a.png", b"aaaa"), file("b.png", b"bb"));
    let out = dir.path().join("out.png").to_str().unwrap().to_owned();
    let kind = |mode| DataType::File {
        kind: FileKindId::from_u128(1),
        mode,
    };
    let reader = internals::stub_func(FuncId::unique(), "reader")
        .input(1, InputDecl::optional("one", kind(FileMode::Open)))
        .input(2, InputDecl::optional("many", kind(FileMode::OpenMany)))
        .input(3, InputDecl::optional("write", kind(FileMode::Save)))
        .input(4, InputDecl::optional("folder", DataType::Dir))
        .build();
    let mut fixture = DocumentFixture::default();
    let node = fixture.add(&reader);
    let port = |id| InputPort::new(node, PortId::new(id));
    let graph = fixture.document.graphs.main_mut();
    let bound: Vec<InputPort> = graph.wiring().bindings().map(|(port, _)| port).collect();
    for port in bound {
        graph.set_input_binding(port, None);
    }
    graph.set_input_binding(port(1), Binding::Const(ConstValue::FsPath(a.clone())));
    graph.set_input_binding(
        port(2),
        Binding::Const(ConstValue::FsPaths(vec![a, b.clone()])),
    );
    graph.set_input_binding(port(3), Binding::Const(ConstValue::FsPath(out)));
    graph.set_input_binding(
        port(4),
        Binding::Const(ConstValue::FsPath(dir.path().to_str().unwrap().to_owned())),
    );
    // A locked compound reading `b.png` too, which takes no edit, so the pack leaves it.
    let locked = CompoundId::from_u128(9);
    let default = |id, mode, path: &str| {
        let value = ConstValue::FsPath(path.to_owned());
        let decl = InputDecl::optional("default", kind(mode)).default(value);
        Numbered::new(PortId::new(id), decl)
    };
    let interface = |inputs| {
        Interface::new(Ports {
            inputs,
            outputs: Vec::new(),
        })
    };
    let dark = file("dark.png", b"dark");
    let reads_dark = interface(vec![default(1, FileMode::Open, &dark)]);
    let mut inner = Compound::new("locked", reads_dark);
    let inner_node = inner.graph.add(Node::from(&reader));
    inner.graph.set_input_binding(
        InputPort::new(inner_node, PortId::new(1)),
        Binding::Const(ConstValue::FsPath(b)),
    );
    insert_compound(&mut fixture.document, locked, inner);
    fixture
        .document
        .sides
        .get_mut(&locked)
        .unwrap()
        .marks
        .locked = true;
    // An open one whose interface reads `c.png` by default and writes the same file.
    let c = file("c.png", b"ccc");
    let opened = CompoundId::from_u128(10);
    let defaults = |read: &str| {
        interface(vec![
            default(1, FileMode::Open, read),
            default(2, FileMode::Save, &c),
        ])
    };
    insert_compound(
        &mut fixture.document,
        opened,
        Compound::new("open", defaults(&c)),
    );
    let root = dir.path().join("doc.darkroom-resources");

    let packed = pack(&fixture.document, &fixture.library, &root).unwrap();
    let copy = |bytes: &[u8], name: &str| {
        root.join(blake3::hash(bytes).to_hex().as_str())
            .join(name)
            .to_str()
            .unwrap()
            .to_owned()
    };
    let (a_copy, b_copy) = (copy(b"aaaa", "a.png"), copy(b"bb", "b.png"));
    assert_eq!(
        packed,
        [
            Repointed::Input {
                graph: GraphId::Main,
                port: port(1),
                value: ConstValue::FsPath(a_copy.clone()),
            },
            Repointed::Input {
                graph: GraphId::Main,
                port: port(2),
                value: ConstValue::FsPaths(vec![a_copy.clone(), b_copy]),
            },
            Repointed::Interface {
                compound: opened,
                to: Box::new(defaults(&copy(b"ccc", "c.png"))),
            },
        ]
    );
    assert_eq!(fs::read(&a_copy).unwrap(), b"aaaa");
    assert!(fs::metadata(&a_copy).unwrap().permissions().readonly());
    let digests = fs::read_dir(&root).unwrap().count();
    assert_eq!(digests, 3, "one folder for each content, no staging left");

    let mut moved = fixture.document.clone();
    for repointed in packed {
        match repointed {
            Repointed::Input { graph, port, value } => moved
                .graphs
                .graph_mut(graph)
                .set_input_binding(port, Binding::Const(value)),
            Repointed::Interface { compound, to } => {
                CompoundIntent::SetInterface { id: compound, to }
                    .commit(&mut moved, &fixture.library, &mut Vec::new())
                    .unwrap();
            }
        }
    }
    assert_eq!(
        pack(&moved, &fixture.library, &root).unwrap(),
        [],
        "a packed document packs nothing more"
    );

    // Another document's resources folder is that document's to lose, so its file is copied.
    let other = dir.path().join("other.darkroomz-resources");
    fs::rename(&root, &other).unwrap();
    let there = |copy: &str| copy.replace("doc.darkroom-resources", "other.darkroomz-resources");
    moved
        .graphs
        .main_mut()
        .set_input_binding(port(1), Binding::Const(ConstValue::FsPath(there(&a_copy))));
    moved.graphs.main_mut().set_input_binding(port(2), None);
    assert_eq!(
        pack(&moved, &fixture.library, &root).unwrap(),
        [Repointed::Input {
            graph: GraphId::Main,
            port: port(1),
            value: ConstValue::FsPath(a_copy.clone()),
        }]
    );
    assert_eq!(fs::read(&a_copy).unwrap(), b"aaaa");
}
