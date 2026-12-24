use common::{TempDir, fs};
use scenarium::{
    Binding, Compound, CompoundDigest, CompoundId, ConstValue, DataType, FileKindId, FileMode,
    FuncId, GhostBinding, GhostSource, GraphSet, InputDecl, InputPort, Interface, Library, Node,
    Numbered, PortId, Ports, SavedPort, internals,
};

use crate::core::document::Document;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::edit::compound_intent::{CompoundIntent, Update};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::io::document;
use crate::core::io::document::Replace;
use crate::core::io::document::resources::RefusedEntry;
use crate::core::io::document::saved_paths::SavedPaths;
use crate::core::open_document::OpenDocument;
use crate::core::shared_library::{ScanProblem, SyncState, problems_line, published, scan};

/// A document sharing `compound` under `id`, or holding it unshared.
fn library_file(id: CompoundId, compound: Compound, shared: bool) -> Document {
    let mut fixture = DocumentFixture::default();
    insert_compound(&mut fixture.document, id, compound);
    fixture.document.sides.get_mut(&id).unwrap().shared = shared;
    fixture.document
}

/// A scan lists each compound a file shares and not one it holds unshared; an id two files share
/// with equal digests is one entry, and with differing ones one per file; a file that does not
/// load is listed with its error, and the others still load.
#[test]
fn a_scan_lists_each_shared_definition_once_per_digest() {
    let dir = TempDir::new("darkroom-library-scan");
    let [id, hidden] = [1, 2].map(CompoundId::from_u128);
    let denoise = Compound::new("Denoise", Interface::default());
    let mut changed = denoise.clone();
    changed.decl.name = "Denoise, changed".to_string();
    let files = [
        ("a.darkroom", library_file(id, denoise.clone(), true)),
        ("b.darkroom", library_file(id, denoise, true)),
        ("c.darkroomz", library_file(id, changed, true)),
        (
            "d.darkroom",
            library_file(hidden, Compound::new("Hidden", Interface::default()), false),
        ),
    ];
    for (name, held) in &files {
        document::save(
            held,
            &Library::default(),
            &dir.join(name),
            SavedPaths::Relative,
            Replace::Any,
        )
        .unwrap();
    }
    fs::write(dir.join("broken.darkroom"), b"not a document").unwrap();
    fs::write(dir.join("notes.txt"), b"ignored").unwrap();

    let library = scan(dir.path());
    let listed: Vec<(CompoundId, &str, String)> = library
        .entries()
        .iter()
        .map(|entry| {
            let file = library
                .path(entry)
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            (entry.id, entry.name.as_str(), file)
        })
        .collect();
    assert_eq!(
        listed,
        [
            (id, "Denoise", "a.darkroom".to_string()),
            (id, "Denoise, changed", "c.darkroomz".to_string()),
        ]
    );
    assert!(
        library.entry(id).is_none(),
        "two digests under one id name no one entry"
    );
    assert!(
        matches!(
            library.problems(),
            [ScanProblem::File { path, .. }] if *path == dir.join("broken.darkroom")
        ),
        "{:?}",
        library.problems()
    );
    let carried = library.carried(&library.entries()[0]);
    assert_eq!(carried.len(), 1);
    assert_eq!(
        carried[0].synced,
        Some(files[0].1.graphs.digest(id)),
        "a place remembers the digest it copied"
    );
}

#[test]
fn a_copys_standing_reads_off_three_digests() {
    let digest = |name: &str| {
        let mut graphs = GraphSet::default();
        graphs.insert_compound(
            CompoundId::from_u128(1),
            Compound::new(name, Interface::default()),
        );
        graphs.digest(CompoundId::from_u128(1))
    };
    let [old, ours, theirs]: [CompoundDigest; 3] = ["old", "ours", "theirs"].map(digest);
    let cases = [
        (Some(old), old, old, SyncState::InSync),
        (Some(old), old, theirs, SyncState::UpdateAvailable),
        (Some(old), ours, old, SyncState::ChangedHere),
        (Some(old), ours, theirs, SyncState::ChangedInBoth),
        (Some(old), ours, ours, SyncState::InSync),
        (None, ours, theirs, SyncState::ChangedInBoth),
        (None, ours, ours, SyncState::InSync),
    ];
    for (synced, local, library, state) in cases {
        assert_eq!(
            SyncState::of(synced, local, library),
            state,
            "{synced:?} {local:?} {library:?}"
        );
    }
}

fn inputs(ids: &[u32]) -> Interface {
    Interface::new(Ports {
        inputs: ids
            .iter()
            .map(|&id| {
                Numbered::new(
                    PortId::new(id),
                    InputDecl::optional(format!("in {id}"), DataType::Int),
                )
            })
            .collect(),
        outputs: vec![],
    })
}

/// A local copy that last shared `original`, with an instance holding a constant on input 1, and
/// a library file sharing a changed definition under the same id, input 1 gone: an update puts
/// the library's definition in place, keeps the constant as a ghost, records the library's digest
/// as shared, and one undo takes it all back. A publish of the local copy writes it over the
/// file's, marked shared, and the file's own instance loses what the local interface lacks.
#[test]
fn an_update_takes_the_librarys_definition_and_a_publish_gives_ours() {
    let dir = TempDir::new("darkroom-library-update");
    let id = CompoundId::from_u128(1);
    let original = Compound::new("Denoise", inputs(&[1, 2]));
    let mut theirs = original.clone();
    theirs.decl.name = "Denoise, theirs".to_string();
    theirs.decl.interface = inputs(&[2]);
    let file = library_file(id, theirs.clone(), true);
    document::save(
        &file,
        &Library::default(),
        &dir.join("lib.darkroom"),
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();
    let shared = scan(dir.path());
    let entry = shared.entry(id).unwrap().clone();

    let mut fixture = DocumentFixture::default();
    insert_compound(&mut fixture.document, id, original);
    let instance = fixture.add_instance(id);
    let port = InputPort::new(instance, PortId::new(1));
    fixture
        .document
        .graphs
        .main_mut()
        .set_input_binding(port, Binding::Const(ConstValue::Int(5)));
    let synced = fixture.document.graphs.digest(id);
    fixture.document.sides.get_mut(&id).unwrap().synced = Some(synced);
    let DocumentFixture { document, library } = fixture;
    let before = document.clone();
    let mut open = OpenDocument::over(document);
    let local_state = SyncState::of(
        Some(synced),
        open.document().graphs.digest(id),
        entry.digest,
    );
    assert_eq!(local_state, SyncState::UpdateAvailable);

    let mut queue = DocumentQueue::default();
    queue.push_compound(CompoundIntent::Update(Box::new(Update {
        id,
        carried: shared.carried(&entry),
        manifest: shared.manifest(&entry).clone(),
    })));
    let facts = open.drain_requests(&mut queue, &library);
    assert_eq!((facts.dropped, facts.ghosted), (0, 1));
    let updated = open.document();
    assert_eq!(updated.graphs.compound(id), Some(theirs.as_ref()));
    assert!(updated.graphs.main().wiring().binding(port).is_none());
    assert_eq!(
        updated.graphs.main().ghost_wiring().binding(port),
        Some(&GhostBinding {
            input: Some(SavedPort {
                name: "in 1".to_owned(),
                data_type: DataType::Int,
            }),
            source: GhostSource::Const(ConstValue::Int(5)),
        }),
        "the update keeps what you set on the port it removed, under the port's name"
    );
    assert_eq!(updated.sides[&id].synced, Some(entry.digest));
    updated.validate().unwrap();
    let _ = open.undo();
    assert_eq!(open.document(), &before, "one entry takes the update back");

    let mut file_with_instance = shared.document(&entry).clone();
    let theirs_instance = Node::instance(id);
    let placed = file_with_instance.graphs.main_mut().add(theirs_instance);
    file_with_instance
        .main_view
        .node_placements
        .insert(placed, NodePlacement::default());
    let held_port = InputPort::new(placed, PortId::new(2));
    file_with_instance
        .graphs
        .main_mut()
        .set_input_binding(held_port, Binding::Const(ConstValue::Int(9)));
    let mut ours = before;
    let mut changed = Compound::from(ours.graphs.compound(id).unwrap());
    changed.decl.name = "Denoise, ours".to_string();
    changed.decl.interface = inputs(&[1]);
    ours.graphs.put_compound(id, changed.clone());
    let written = published(
        &file_with_instance,
        shared.manifest(&entry),
        &ours,
        id,
        &library,
    );
    assert_eq!(written.graphs.compound(id), Some(changed.as_ref()));
    assert!(written.sides[&id].shared);
    assert_eq!(written.sides[&id].synced, Some(ours.graphs.digest(id)));
    assert!(
        written.graphs.main().wiring().binding(held_port).is_none(),
        "the file's instance loses the port our interface does not hold"
    );
    written.validate().unwrap();
}

/// An update whose definition holds a node of a func this build lacks: the definition is parsed
/// against this library with its file's manifest, so the node is a ghost node that keeps what its
/// func declared and the document stays one a compile takes.
#[test]
fn an_update_keeps_a_node_this_library_lacks_as_a_ghost_node() {
    use scenarium::{DetachReason, FuncId, OutputDecl, Unresolved, internals};

    let dir = TempDir::new("darkroom-library-update-lacking");
    let id = CompoundId::from_u128(1);
    let original = Compound::new("Denoise", Interface::default());
    let theirs_only = internals::stub_func(FuncId::unique(), "sharpen")
        .output(1, OutputDecl::new("out", DataType::Int))
        .build();
    let mut their_library = Library::default();
    their_library.add(theirs_only.clone());
    let mut theirs = original.clone();
    let inside = theirs.graph.add(Node::from(&theirs_only));
    let file = library_file(id, theirs, true);
    document::save(
        &file,
        &their_library,
        &dir.join("lib.darkroom"),
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();
    let shared = scan(dir.path());
    let entry = shared.entry(id).unwrap().clone();
    assert_eq!(
        shared
            .manifest(&entry)
            .func(theirs_only.id())
            .map(|saved| saved.name.as_str()),
        Some("sharpen")
    );

    let mut fixture = DocumentFixture::default();
    insert_compound(&mut fixture.document, id, original);
    let DocumentFixture { document, library } = fixture;
    let mut open = OpenDocument::over(document);
    let mut queue = DocumentQueue::default();
    queue.push_compound(CompoundIntent::Update(Box::new(Update {
        id,
        carried: shared.carried(&entry),
        manifest: shared.manifest(&entry).clone(),
    })));
    let _ = open.drain_requests(&mut queue, &library);
    let updated = open.document();
    let held = &updated.graphs.compound(id).unwrap().graph;
    assert!(held.find(inside).is_none());
    let ghost = held.ghost_node(inside).expect("the node is kept");
    assert_eq!(
        ghost.reason,
        DetachReason::Unresolved(Unresolved::MissingFunc)
    );
    assert_eq!(
        ghost.saved.as_ref().map(|saved| saved.name.as_str()),
        Some("sharpen")
    );
    updated.validate().unwrap();
    updated.graphs.validate_with(&library).unwrap();
}

/// A library file is read as written, with no reconcile: a shared compound placing a sideless one
/// lists the shared one alone, and placing it copies both in, the sideless one laid out in a row.
#[test]
fn a_compound_with_no_side_in_a_library_file_is_carried_in_a_row() {
    use crate::core::document::graph_view::GraphView;

    let dir = TempDir::new("darkroom-library-sideless");
    let [outer, inner] = [1, 2].map(CompoundId::from_u128);
    let mut file = library_file(inner, Compound::new("Inner", Interface::default()), false);
    let mut enclosing = Compound::new("Outer", Interface::default());
    enclosing.graph.add(Node::instance(inner));
    insert_compound(&mut file, outer, enclosing);
    file.sides.get_mut(&outer).unwrap().shared = true;
    file.sides.remove(&inner);
    // Written by hand, as a save refuses a document with a compound and no side.
    document::internals::write_unchecked(&file, &dir.join("a.darkroom"));

    let library = scan(dir.path());
    let ids: Vec<CompoundId> = library.entries().iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [outer]);
    let carried = library.carried(&library.entries()[0]);
    let order: Vec<CompoundId> = carried.iter().map(|definition| definition.id).collect();
    assert_eq!(order, [inner, outer], "each after those it places");
    assert_eq!(
        carried[0].view,
        GraphView::new(&carried[0].compound.graph),
        "a compound with no side shows in a row"
    );
}

/// A copy that follows the library is read-only: an edit of its graph or interface is refused
/// with the reason, a view edit is not, and a scan whose library copy moved updates it; a copy
/// that does not follow, or that changed here, is not updated. Make Local lifts the refusal. A
/// lock refuses edits likewise, and travels with the copy a library place makes.
#[test]
fn a_followed_copy_is_read_only_and_a_scan_updates_it() {
    use scenarium::{GraphId, Node};

    use crate::core::document::compound_side::ReadOnly;
    use crate::core::document::item_id::ItemId;
    use crate::core::edit::bring_in::bring_in;
    use crate::core::edit::error::{EditRefusal, IntentError};
    use crate::core::edit::graph_intent::GraphIntent;

    let dir = TempDir::new("darkroom-library-follow");
    let [followed, still, mine] = [1, 2, 3].map(CompoundId::from_u128);
    let original = Compound::new("Denoise", inputs(&[1]));
    let mut theirs = original.clone();
    theirs.decl.name = "Denoise, theirs".to_string();
    let mut file = library_file(followed, theirs.clone(), true);
    for id in [still, mine] {
        insert_compound(&mut file, id, theirs.clone());
        file.sides.get_mut(&id).unwrap().shared = true;
    }
    file.sides.get_mut(&still).unwrap().locked = true;
    document::save(
        &file,
        &Library::default(),
        &dir.join("lib.darkroom"),
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();
    let shared = scan(dir.path());

    let mut fixture = DocumentFixture::default();
    for id in [followed, still, mine] {
        insert_compound(&mut fixture.document, id, original.clone());
        let synced = fixture.document.graphs.digest(id);
        let side = fixture.document.sides.get_mut(&id).unwrap();
        side.synced = Some(synced);
        side.follows = id != still;
    }
    // `mine` changed here since it last synced, so it is not the library's to update.
    fixture
        .document
        .graphs
        .graph_mut(GraphId::Compound(mine))
        .add(Node::from(scenarium::Boundary::Inputs));
    let DocumentFixture {
        mut document,
        library,
    } = fixture;

    let updates = shared.follower_updates(&document);
    assert_eq!(
        updates.iter().map(|update| update.id).collect::<Vec<_>>(),
        [followed]
    );

    let commit = |document: &mut Document, graph, intent: GraphIntent| {
        intent.commit(document, graph, &library, &mut Vec::new())
    };
    let inside = GraphId::Compound(followed);
    let add = GraphIntent::add_node(
        glam::Vec2::ZERO,
        scenarium::NodeId::unique(),
        Node::from(scenarium::Boundary::Inputs),
    );
    assert_eq!(
        commit(&mut document, inside, add.clone()),
        Err(IntentError::Refused(EditRefusal::ReadOnly {
            why: ReadOnly::Follows
        }))
    );
    let select = GraphIntent::SetSelection {
        to: [ItemId::Node(original.graph.inputs_node())]
            .into_iter()
            .collect(),
    };
    commit(&mut document, inside, select).unwrap();
    let mut steps = Vec::new();
    CompoundIntent::SetFollows {
        id: followed,
        follows: false,
    }
    .commit(&mut document, &library, &mut steps)
    .unwrap();
    commit(&mut document, inside, add).unwrap();

    CompoundIntent::SetLocked {
        id: followed,
        locked: true,
    }
    .commit(&mut document, &library, &mut steps)
    .unwrap();
    assert_eq!(
        CompoundIntent::Rename {
            id: followed,
            to: "Mine".to_string(),
        }
        .commit(&mut document, &library, &mut steps),
        Err(IntentError::Refused(EditRefusal::ReadOnly {
            why: ReadOnly::Locked
        }))
    );

    let entry = shared.entry(still).unwrap();
    let placed = bring_in(
        &Document::default(),
        &library,
        shared.carried(entry),
        shared.manifest(entry),
    );
    assert!(
        placed.compounds.iter().all(|new| new.side.locked),
        "the author's lock travels with the copy"
    );
}

/// A library archive that lacks a file it names still lists its compound, and the scan keeps the
/// refusal, which the status line counts apart from the files that did not load.
#[test]
fn a_scan_keeps_a_bundled_file_that_did_not_unpack() {
    let dir = TempDir::new("darkroom-library-refusal");
    let id = CompoundId::from_u128(1);
    let mut compound = Compound::new("Denoise", Interface::default());
    let reader = internals::stub_func(FuncId::unique(), "reader")
        .input(
            1,
            InputDecl::optional(
                "file",
                DataType::File {
                    kind: FileKindId::from_u128(1),
                    mode: FileMode::Open,
                },
            ),
        )
        .build();
    let node = compound.graph.add(Node::from(&reader));
    let path = dir.join("a.darkroomz");
    let gone = dir
        .join("a.darkroomz-resources")
        .join("0".repeat(64))
        .join("a.fits");
    compound.graph.set_input_binding(
        InputPort::new(node, PortId::new(1)),
        Binding::Const(ConstValue::FsPath(gone.to_str().unwrap().to_owned())),
    );
    let mut library = Library::default();
    library.add(reader);
    document::save(
        &library_file(id, compound, true),
        &library,
        &path,
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();

    let scanned = scan(dir.path());
    assert_eq!(scanned.entries().len(), 1);
    let [
        ScanProblem::Resource {
            path: named,
            refused,
        },
    ] = scanned.problems()
    else {
        panic!("{:?}", scanned.problems());
    };
    assert_eq!(*named, path);
    assert!(matches!(refused, RefusedEntry::Missing { .. }));
    assert_eq!(
        problems_line(scanned.problems()).as_deref(),
        Some("1 bundled file(s) of the library were not unpacked")
    );
    assert_eq!(problems_line(&[]), None);

    fs::write(dir.join("broken.darkroom"), b"no document").unwrap();
    let broken = dir.join("broken.darkroom");
    assert_eq!(
        problems_line(scan(dir.path()).problems()),
        Some(format!(
            "the library file {} did not load; 1 bundled file(s) of the library were not unpacked",
            broken.display()
        ))
    );
}
