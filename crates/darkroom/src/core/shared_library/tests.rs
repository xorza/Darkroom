use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use common::internals::folder_watch_error;
use common::{CancelToken, TempDir, fs};
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, DataType, FileKindId, FileMode, Func, FuncId,
    GhostBinding, GhostSource, GraphId, InputDecl, InputPort, InputState, Interface, Library,
    Manifest, Node, NodeId, Numbered, PlacementRejection, PortId, Ports, SavedPort, internals,
};

use crate::core::document::Document;
use crate::core::document::carried::{Carried, CarriedSet};
use crate::core::document::graph_view::{GraphView, NodePlacement};
use crate::core::document::internals::{
    DocumentFixture, add_instance, holding, insert_compound, library_file,
};
use crate::core::document::navigation::Navigation;
use crate::core::document::sync_state::{DefinitionDigest, SyncState, Synced, UntouchedDigests};
use crate::core::document_file;
use crate::core::document_file::error::LoadCause;
use crate::core::document_file::internals::save;
use crate::core::document_file::job_progress::JobProgress;
use crate::core::document_file::resources::RefusedEntry;
use crate::core::document_file::saved_paths::SavedPaths;
use crate::core::edit::bring_in::Entered;
use crate::core::edit::compound_intent::{CompoundIntent, Mark, Update};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::error::EditRefusal;
use crate::core::edit::landing::{Landing, Losses};
use crate::core::edit::plan::Plan;
use crate::core::open_document::{OpenDocument, Overwrite};
use crate::core::shared_library::publish::{self, Publish, PublishError, Published, Unlisted};
use crate::core::shared_library::test_internals::scan;
use crate::core::shared_library::{Listing, ScanProblem, SharedLibrary, problems_line};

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
        ("a.darkroom", library_file(id, denoise.clone())),
        ("b.darkroom", library_file(id, denoise)),
        ("c.darkroomz", library_file(id, changed)),
        (
            "d.darkroom",
            holding(hidden, Compound::new("Hidden", Interface::default())),
        ),
    ];
    for (name, held) in &files {
        save(held, &Library::default(), &dir.join(name));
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
    let equal: Vec<_> = library.paths(&library.entries()[0]).collect();
    assert_eq!(equal, [dir.join("a.darkroom"), dir.join("b.darkroom")]);
    assert!(matches!(library.listing(id, None), Listing::Several));
    assert!(matches!(library.listing(hidden, None), Listing::Absent));
    assert!(
        matches!(
            library.problems(),
            [ScanProblem::File(error)] if error.path == dir.join("broken.darkroom")
        ),
        "{:?}",
        library.problems()
    );
    let carried = library.carried(&library.entries()[0]);
    assert_eq!(carried.definitions.len(), 1);
    let entered = Entered::from_library(carried, &Library::default());
    assert_eq!(
        entered.library_digest(id),
        Some(DefinitionDigest::of(&files[0].1.graphs, id)),
        "a place remembers the digest it copied"
    );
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
/// as shared, and one undo takes it all back.
#[test]
fn an_update_takes_the_librarys_definition() {
    let dir = TempDir::new("darkroom-library-update");
    let id = CompoundId::from_u128(1);
    let mut original = Compound::new("Denoise", inputs(&[1, 2]));
    let mut theirs = original.clone();
    let mut fixture = DocumentFixture::default();
    // A wire off the input that goes, which the library's definition replaces with the graph.
    let inside = original.graph.add(fixture.plain_node());
    let within = Binding::wire(original.graph.inputs_node(), PortId::new(1));
    original
        .graph
        .set_input_binding(InputPort::new(inside, PortId::new(1)), within);
    theirs.decl.name = "Denoise, theirs".to_string();
    theirs.decl.interface = inputs(&[2]);
    let file = library_file(id, theirs.clone());
    save(&file, &Library::default(), &dir.join("lib.darkroom"));
    let shared = scan(dir.path());
    let entry = shared.entry(id).unwrap().clone();

    insert_compound(&mut fixture.document, id, original);
    let instance = fixture.add_instance(id);
    let port = InputPort::new(instance, PortId::new(1));
    fixture
        .document
        .graphs
        .main_mut()
        .set_input_binding(port, Binding::Const(ConstValue::Int(5)));
    let synced = Synced::level(&fixture.document.graphs, id);
    fixture.document.sides.get_mut(&id).unwrap().marks.synced = Some(synced);
    let DocumentFixture { document, library } = fixture;
    let before = document.clone();
    let mut open = OpenDocument::over(document);
    assert_eq!(
        standing(open.document(), id, &shared),
        SyncState::UpdateAvailable
    );

    let mut queue = DocumentQueue::default();
    queue.push_compound(CompoundIntent::Update(Box::new(shared.update(&entry))));
    let report = open.drain_requests(&mut queue, &library);
    assert_eq!((report.losses.dropped, report.losses.ghosted), (0, 1));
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
    assert_eq!(
        updated.sides[&id].marks.synced,
        Some(Synced::level(shared.graphs(&entry), id))
    );
    updated.validate().unwrap();
    let undone = open.undo().report;
    assert_eq!(undone.losses, Losses::default(), "an undo loses none");
    assert_eq!(open.document(), &before, "one entry takes the update back");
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
    let file = library_file(id, theirs);
    save(&file, &their_library, &dir.join("lib.darkroom"));
    let shared = scan(dir.path());
    let entry = shared.entry(id).unwrap().clone();
    assert_eq!(
        shared
            .carried(&entry)
            .manifest
            .func(theirs_only.id())
            .map(|saved| saved.name.as_str()),
        Some("sharpen")
    );

    let mut fixture = DocumentFixture::default();
    insert_compound(&mut fixture.document, id, original);
    let DocumentFixture { document, library } = fixture;
    let mut open = OpenDocument::over(document);
    let mut queue = DocumentQueue::default();
    queue.push_compound(CompoundIntent::Update(Box::new(shared.update(&entry))));
    let report = open.drain_requests(&mut queue, &library);
    assert_eq!(report.losses.entered_ghosts, 1);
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
/// lists the shared one alone, and placing it copies both in, the sideless one's nodes at the origin.
#[test]
fn a_compound_with_no_side_in_a_library_file_is_carried_at_the_origin() {
    let dir = TempDir::new("darkroom-library-sideless");
    let [outer, inner] = [1, 2].map(CompoundId::from_u128);
    let mut file = holding(inner, Compound::new("Inner", Interface::default()));
    let mut enclosing = Compound::new("Outer", Interface::default());
    enclosing.graph.add(Node::instance(inner));
    insert_compound(&mut file, outer, enclosing);
    file.sides.get_mut(&outer).unwrap().marks.shared = true;
    file.sides.remove(&inner);
    // Written by hand, as a save refuses a document with a compound and no side.
    document_file::test_internals::write_unchecked(&file, &dir.join("a.darkroom"));

    let library = scan(dir.path());
    let ids: Vec<CompoundId> = library.entries().iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [outer]);
    let carried = library.carried(&library.entries()[0]).definitions;
    let order: Vec<CompoundId> = carried.iter().map(|definition| definition.id).collect();
    assert_eq!(order, [inner, outer], "each after those it places");
    assert_eq!(
        carried[0].view,
        GraphView::new(&carried[0].compound.graph),
        "a compound with no side shows at the origin"
    );
}

/// A copy that follows the library is read-only: an edit of its graph or interface is refused
/// with the reason, a view edit is not, and a scan whose library copy moved updates it; a copy
/// that does not follow, or that changed here, is not updated. Make Local lifts the refusal. A
/// lock refuses edits likewise, and travels with the copy a library place makes.
#[test]
fn a_followed_copy_is_read_only_and_a_scan_updates_it() {
    use crate::core::document::compound_side::ReadOnly;
    use crate::core::document::item_id::ItemId;
    use crate::core::edit::error::{EditRefusal, IntentError};
    use crate::core::edit::graph_intent::GraphIntent;

    let dir = TempDir::new("darkroom-library-follow");
    let [followed, still, mine] = [1, 2, 3].map(CompoundId::from_u128);
    let original = Compound::new("Denoise", inputs(&[1]));
    let mut theirs = original.clone();
    theirs.decl.name = "Denoise, theirs".to_string();
    let mut file = library_file(followed, theirs.clone());
    for id in [still, mine] {
        insert_compound(&mut file, id, theirs.clone());
        file.sides.get_mut(&id).unwrap().marks.shared = true;
    }
    file.sides.get_mut(&still).unwrap().marks.locked = true;
    save(&file, &Library::default(), &dir.join("lib.darkroom"));
    let shared = scan(dir.path());

    let mut fixture = DocumentFixture::default();
    for id in [followed, still, mine] {
        insert_compound(&mut fixture.document, id, original.clone());
        let synced = Synced::level(&fixture.document.graphs, id);
        let side = fixture.document.sides.get_mut(&id).unwrap();
        side.marks.synced = Some(synced);
        side.marks.follows = id != still;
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

    let updates = shared.follower_updates(&document, None);
    assert_eq!(
        updates.iter().map(|update| update.id).collect::<Vec<_>>(),
        [followed]
    );

    let commit = |document: &mut Document, graph, intent: GraphIntent| {
        intent.commit(document, graph, &library, &mut Landing::default())
    };
    let inside = GraphId::Compound(followed);
    let add = GraphIntent::add_node(
        glam::Vec2::ZERO,
        NodeId::unique(),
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
    let mut landing = Landing::default();
    CompoundIntent::SetMark {
        id: followed,
        to: Mark::Follows(false),
    }
    .commit(&mut document, &library, &mut landing)
    .unwrap();
    commit(&mut document, inside, add).unwrap();

    CompoundIntent::SetMark {
        id: followed,
        to: Mark::Locked(true),
    }
    .commit(&mut document, &library, &mut landing)
    .unwrap();
    assert_eq!(
        CompoundIntent::Rename {
            id: followed,
            to: "Mine".to_string(),
        }
        .commit(&mut document, &library, &mut landing),
        Err(IntentError::Refused(EditRefusal::ReadOnly {
            why: ReadOnly::Locked
        }))
    );

    let entry = shared.entry(still).unwrap();
    let placed = Entered::from_library(shared.carried(entry), &library)
        .bring_into(&Document::default(), [still]);
    assert!(
        placed.compounds.iter().all(|new| new.side.marks.locked),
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
    save(&library_file(id, compound), &library, &path);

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
    let unwatched = || ScanProblem::Unwatched(folder_watch_error());
    let not_watched = "the library folder is not watched: its files are read at launch alone";
    assert_eq!(problems_line(&[unwatched()]).as_deref(), Some(not_watched));

    fs::write(dir.join("broken.darkroom"), b"no document").unwrap();
    let broken = dir.join("broken.darkroom");
    // What macOS writes beside `a.darkroomz` on a share: hidden, so no library file.
    fs::write(dir.join("._a.darkroomz"), b"no document").unwrap();
    assert_eq!(
        problems_line(scan(dir.path()).problems()),
        Some(format!(
            "the library file {} did not load; 1 bundled file(s) of the library were not unpacked",
            broken.display()
        ))
    );
    let unread = || ScanProblem::File(LoadCause::NoDocumentEntry.at(&broken));
    assert_eq!(
        problems_line(&[unwatched(), unread()]),
        Some(format!(
            "the library file {} did not load; {not_watched}",
            broken.display()
        ))
    );
}

/// A scan stopped as it unpacks gives no library, and one stopped before its first file opens none.
#[test]
fn a_scan_told_to_stop_gives_no_library() {
    let dir = TempDir::new("darkroom-library-stopped");
    fs::write(dir.join("broken.darkroom"), b"no document").unwrap();
    let cancel = CancelToken::new();
    let scanned = SharedLibrary::scan(dir.path(), &cancel).unwrap();
    assert_eq!(scanned.problems().len(), 1);
    cancel.cancel();
    assert!(SharedLibrary::scan(dir.path(), &cancel).is_none());
}

/// A folder with one library file sharing `compound` under `id`, as a scan reads it.
fn share(dir: &TempDir, id: CompoundId, compound: Compound, library: &Library) -> SharedLibrary {
    save(
        &library_file(id, compound),
        library,
        &dir.join("lib.darkroom"),
    );
    scan(dir.path())
}

fn standing(document: &Document, id: CompoundId, shared: &SharedLibrary) -> SyncState {
    let entry = shared.entry(id).unwrap();
    SyncState::of(document, id, shared.graphs(entry))
}

fn place(document: &mut Document, id: CompoundId, shared: &SharedLibrary, library: &Library) {
    let entry = shared.entry(id).unwrap();
    let brought = Entered::from_library(shared.carried(entry), library).bring_into(document, [id]);
    assert_eq!(brought.id(id), id);
    let mut plan = Plan::default();
    plan.bring(brought);
    plan.commit(document, library, &mut Landing::default())
        .unwrap();
}

fn follow(document: &mut Document, shared: &SharedLibrary, library: &Library) -> usize {
    let updates = shared.follower_updates(document, None);
    let count = updates.len();
    for update in updates {
        CompoundIntent::Update(Box::new(update))
            .commit(document, library, &mut Landing::default())
            .unwrap();
    }
    count
}

fn path_func(mode: FileMode) -> Func {
    let kind = FileKindId::from_u128(1);
    internals::stub_func(FuncId::from_u128(0xf11e), "file")
        .input(
            1,
            InputDecl::optional("file", DataType::File { kind, mode }),
        )
        .build()
}

/// A func that gains an input between versions: one of default 9 for each of `ids`.
fn gainer(ids: &[u32]) -> Func {
    ids.iter()
        .fold(
            internals::stub_func(FuncId::from_u128(0x6a1), "gainer"),
            |func, &id| {
                let input = InputDecl::optional(format!("in {id}"), DataType::Int);
                func.input(id, input.default(9))
            },
        )
        .build()
}

/// A definition that writes a file loses its path as it enters, which is no edit: the copy is in
/// sync, a second place takes the one held, and a follower takes one change after another.
#[test]
fn a_copy_that_lost_its_output_path_is_in_sync() {
    let dir = TempDir::new("darkroom-library-export");
    let id = CompoundId::from_u128(1);
    let writer = path_func(FileMode::Save);
    let mut library = Library::default();
    library.add(writer.clone());
    let mut export = Compound::new("Export", Interface::default());
    let node = export.graph.add(Node::from(&writer));
    let port = InputPort::new(node, PortId::new(1));
    export.graph.set_input_binding(
        port,
        Binding::Const(ConstValue::FsPath("/data/out.tif".to_owned())),
    );
    let shared = share(&dir, id, export.clone(), &library);
    let mut document = Document::default();
    for _ in 0..2 {
        place(&mut document, id, &shared, &library);
        assert_eq!(document.graphs.compounds().len(), 1);
        assert_eq!(standing(&document, id, &shared), SyncState::InSync);
    }
    let held = document.graphs.compound(id).unwrap();
    assert!(
        held.graph.wiring().binding(port).is_none(),
        "premise: the copy differs from the library's"
    );

    document.sides.get_mut(&id).unwrap().marks.follows = true;
    for name in ["Export 2", "Export 3"] {
        export.decl.name = name.to_owned();
        let shared = share(&dir, id, export.clone(), &library);
        assert_eq!(standing(&document, id, &shared), SyncState::UpdateAvailable);
        assert_eq!(follow(&mut document, &shared, &library), 1);
        assert_eq!(document.graphs.compound(id).unwrap().decl.name, name);
        assert_eq!(follow(&mut document, &shared, &library), 0);
    }
}

/// A follower is untouched by what a save and an open change in it: the path of a file its archive
/// bundles, and the default of an input its func gained. The library's next change is an update.
#[test]
fn a_follower_survives_a_save_and_an_open() {
    let dir = TempDir::new("darkroom-library-reopened");
    let folder = dir.join("library");
    fs::create_dir(&folder).unwrap();
    let id = CompoundId::from_u128(1);
    let reader = path_func(FileMode::Open);
    let library = |gainer: Func| {
        let mut library = Library::default();
        library.add(reader.clone());
        library.add(gainer);
        library
    };
    let older = library(gainer(&[1]));
    let mut compound = Compound::new("Reads", Interface::default());
    let read = InputPort::new(compound.graph.add(Node::from(&reader)), PortId::new(1));
    let gains = compound.graph.add(Node::from(&gainer(&[1])));
    let picked = dir.join("model.onnx");
    fs::write(&picked, b"model").unwrap();
    compound.graph.set_input_binding(
        read,
        Binding::Const(ConstValue::FsPath(picked.to_str().unwrap().to_owned())),
    );
    let share = |compound: &Compound| {
        save(
            &library_file(id, compound.clone()),
            &older,
            &folder.join("lib.darkroom"),
        );
        scan(&folder)
    };
    let shared = share(&compound);
    let mut document = Document::default();
    place(&mut document, id, &shared, &older);
    document.sides.get_mut(&id).unwrap().marks.follows = true;

    let archive = dir.join("project.darkroomz");
    document_file::save_bundling(
        &document,
        &document.graphs.manifest(&older),
        &archive,
        &BTreeSet::from([picked.to_str().unwrap().to_owned()]),
        &JobProgress::default(),
    )
    .unwrap();
    let newer = library(gainer(&[1, 2]));
    let mut reopened = OpenDocument::load(archive, &newer).unwrap();
    let document = reopened.open.document_mut();
    let wiring = document.graphs.compound(id).unwrap().graph.wiring();
    assert_ne!(
        wiring.binding(read),
        compound.graph.wiring().binding(read),
        "premise: the file unpacked beside the archive"
    );
    assert_eq!(
        wiring.binding(InputPort::new(gains, PortId::new(2))),
        Some(&Binding::Const(ConstValue::Int(9))),
        "premise: the open seeded the input"
    );
    assert_eq!(standing(document, id, &shared), SyncState::InSync);
    assert_eq!(follow(document, &shared, &newer), 0);

    compound.decl.name = "Reads more".to_owned();
    assert_eq!(follow(document, &share(&compound), &newer), 1);
    assert_eq!(
        document.graphs.compound(id).unwrap().decl.name,
        "Reads more"
    );
}

/// Outer, which loses its output path as it enters and so never equals the library's, follows and
/// places Inner. A publish of Inner alone leaves Outer in sync: a second place takes the one held, and
/// the library's next change to Outer comes to it, Inner staying the one copy. Where both follow, a
/// change to Inner comes to both, Inner first, so Outer finds it and brings in no second one.
#[test]
fn a_follower_goes_on_following_once_what_it_places_was_shared_alone() {
    let dir = TempDir::new("darkroom-library-follow-nested");
    let writer = path_func(FileMode::Save);
    let mut library = Library::default();
    library.add(writer.clone());
    let path = dir.join("lib.darkroom");
    // Outer's id is the lower, so an order by id would update it first.
    let [outer, inner] = [1, 2].map(CompoundId::from_u128);
    let base = Compound::new("Inner", Interface::default());
    let leaf = |name: &str| {
        let mut compound = base.clone();
        compound.decl.name = name.to_owned();
        compound
    };
    let mut nesting = Compound::new("Outer", Interface::default());
    nesting.graph.add(Node::instance(inner));
    let output = InputPort::new(nesting.graph.add(Node::from(&writer)), PortId::new(1));
    nesting.graph.set_input_binding(
        output,
        Binding::Const(ConstValue::FsPath("/data/out.tif".to_owned())),
    );
    let write = |outer_name: &str, inner_name: &str| {
        let mut outer_as = nesting.clone();
        outer_as.decl.name = outer_name.to_owned();
        let mut file = library_file(inner, leaf(inner_name));
        insert_compound(&mut file, outer, outer_as);
        file.sides.get_mut(&outer).unwrap().marks.shared = true;
        save(&file, &library, &path);
        scan(dir.path())
    };
    let name = |document: &Document, id| {
        let held = document.graphs.compound(id).unwrap();
        held.decl.name.clone()
    };
    let first = write("Outer", "Inner");
    let mut document = Document::default();
    place(&mut document, outer, &first, &library);
    document.sides.get_mut(&outer).unwrap().marks.follows = true;

    let mine = leaf("Inner, mine");
    document.graphs.put_compound(inner, mine);
    assert_eq!(standing(&document, outer, &first), SyncState::ChangedHere);
    let published = publish(&document, inner, &first, &library).unwrap();
    record(&mut document, published, &library);
    let published = scan(dir.path());
    assert_eq!(standing(&document, outer, &published), SyncState::InSync);
    assert_eq!(follow(&mut document, &published, &library), 0);
    // As a load does to the path of a file an archive bundles, so the held copy equals neither the
    // library's nor what a place brings.
    let untouched = UntouchedDigests::of(&document);
    let held = document.graphs.graph_mut(GraphId::Compound(outer));
    held.set_input_binding(
        output,
        Binding::Const(ConstValue::FsPath("/unpacked/out.tif".to_owned())),
    );
    untouched.settle(&mut document);
    place(&mut document, outer, &published, &library);
    assert_eq!(document.graphs.compounds().len(), 2);

    let renamed = write("Outer 2", "Inner, mine");
    assert_eq!(follow(&mut document, &renamed, &library), 1);
    assert_eq!(name(&document, outer), "Outer 2");
    assert_eq!(document.graphs.compounds().len(), 2);

    document.sides.get_mut(&inner).unwrap().marks.follows = true;
    let both = write("Outer 2", "Inner 2");
    assert_eq!(follow(&mut document, &both, &library), 2);
    assert_eq!(name(&document, inner), "Inner 2");
    assert_eq!(document.graphs.compounds().len(), 2);
    for id in [outer, inner] {
        assert_eq!(standing(&document, id, &both), SyncState::InSync);
    }
}

/// An update is held to the bound an add is: a definition that would nest past it writes nothing
/// and names why.
#[test]
fn an_update_past_a_bound_is_refused_whole() {
    let library = Library::default();
    let ids: Vec<CompoundId> = (1..=8).map(CompoundId::from_u128).collect();
    // The main graph places 1, each of 1 to 6 the next, and 7 holds nothing: 8 graphs deep, the
    // most. An update of 7 that places 8 makes them 9.
    let mut fixture = DocumentFixture::default();
    for at in (0..7).rev() {
        let mut compound = Compound::new(format!("level {}", at + 1), Interface::default());
        if at < 6 {
            compound.graph.add(Node::instance(ids[at + 1]));
        }
        insert_compound(&mut fixture.document, ids[at], compound);
    }
    let _ = fixture.add_instance(ids[0]);
    let before = fixture.document.clone();
    let mut open = OpenDocument::over(fixture.document);
    let update = {
        let mut compound = Compound::new("level 7, moved", Interface::default());
        compound.graph.add(Node::instance(ids[7]));
        let deeper = Compound::new("level 8", Interface::default());
        let carried = CarriedSet {
            definitions: vec![carry(ids[7], deeper), carry(ids[6], compound)],
            manifest: Manifest::default(),
        };
        Update {
            id: ids[6],
            carried,
        }
    };
    let mut queue = DocumentQueue::default();
    queue.push_compound(CompoundIntent::Update(Box::new(update)));
    let report = open.drain_requests(&mut queue, &library);
    assert_eq!(open.document(), &before);
    assert!(!open.can_undo());
    assert_eq!(
        report.refused,
        Some(EditRefusal::Update(PlacementRejection::TooDeep {
            graph: GraphId::Main,
            levels: 9,
        }))
    );
}

fn carry(id: CompoundId, compound: Compound) -> Carried {
    Carried {
        id,
        view: GraphView::new(&compound.graph),
        compound,
        locked: false,
    }
}

/// Publish `document`'s compound `id`, of a file outside the library, as the app does.
fn publish(
    document: &Document,
    id: CompoundId,
    shared: &SharedLibrary,
    library: &Library,
) -> Result<Published, PublishError> {
    publish::publish(
        Publish {
            shared,
            compound: id,
            document,
            open: None,
        },
        library,
    )
}

/// A publish with no one library file to write, or into the open one, says which it met and writes
/// nothing.
#[test]
fn a_publish_with_no_file_of_its_own_says_why() {
    let dir = TempDir::new("darkroom-library-unlisted");
    let [twice, once, absent] = [1, 2, 3].map(CompoundId::from_u128);
    let library = Library::default();
    let paths = ["a", "b", "c"].map(|name| dir.join(format!("{name}.darkroom")));
    for (path, id, name) in [
        (&paths[0], twice, "Denoise"),
        (&paths[1], twice, "Denoise, changed"),
        (&paths[2], once, "Sharpen"),
    ] {
        save(&library_file(id, named(name)), &library, path);
    }
    let shared = scan(dir.path());
    let mut outdated = scan(dir.path());
    outdated.outdated = true;
    let canonical = fs::canonicalize(&paths[2]).unwrap();
    let before = paths.each_ref().map(|path| fs::read(path).unwrap());
    for (shared, compound, open, why) in [
        (&shared, absent, None, Unlisted::Absent),
        (&shared, twice, None, Unlisted::Several),
        (&shared, once, Some(&*canonical), Unlisted::OpenFile),
        (&outdated, once, None, Unlisted::Outdated),
    ] {
        let document = holding(compound, named("Mine"));
        let publish = Publish {
            shared,
            compound,
            document: &document,
            open,
        };
        let error = publish::publish(publish, &library).unwrap_err();
        assert!(
            matches!(error, PublishError::Unlisted(met) if met == why),
            "{why:?}: {error:?}"
        );
    }
    let after = paths.each_ref().map(|path| fs::read(path).unwrap());
    assert_eq!(after, before);
}

/// A func that gained input 2, default 9, since the library file was saved. An author's cleared
/// input 2 is written cleared, another node of the file takes the 9, and the file's own instance
/// keeps the 7 on the input the author's interface dropped, as a ghost under its old name.
#[test]
fn a_publish_writes_the_authors_definition_as_it_is() {
    let dir = TempDir::new("darkroom-library-publish");
    let id = CompoundId::from_u128(1);
    let [one, two] = [1, 2].map(PortId::new);
    let [older, newer] = [gainer(&[1]), gainer(&[1, 2])].map(|func| {
        let mut library = Library::default();
        library.add(func.clone());
        (func, library)
    });
    let mut file = library_file(id, Compound::new("Denoise", inputs(&[1])));
    let beside = file.graphs.main_mut().add(Node::from(&older.0));
    file.main_view
        .node_placements
        .insert(beside, NodePlacement::default());
    let instance = add_instance(&mut file, id);
    let seven = Binding::Const(ConstValue::Int(7));
    file.graphs
        .main_mut()
        .set_input_binding(InputPort::new(instance, one), seven);
    save(&file, &older.1, &dir.join("lib.darkroom"));
    let shared = scan(dir.path());

    let mut mine = Compound::new("Denoise, mine", inputs(&[2]));
    let cleared = InputPort::new(mine.graph.add(Node::from(&newer.0)), two);
    let document = holding(id, mine.clone());
    publish(&document, id, &shared, &newer.1).unwrap();

    let written = document_file::load(&dir.join("lib.darkroom"))
        .unwrap()
        .document
        .document;
    assert_eq!(written.graphs.compound(id), Some(mine.as_ref()));
    assert_eq!(
        written
            .graphs
            .graph(GraphId::Compound(id))
            .input_state(cleared),
        InputState::Unbound
    );
    assert!(written.sides[&id].marks.shared);
    let main = written.graphs.main();
    assert_eq!(
        main.input_state(InputPort::new(beside, two)),
        InputState::Live(Binding::Const(ConstValue::Int(9)))
    );
    assert_eq!(
        main.input_state(InputPort::new(instance, one)),
        InputState::Ghost(GhostBinding {
            input: Some(SavedPort {
                name: "in 1".to_owned(),
                data_type: DataType::Int,
            }),
            source: GhostSource::Const(ConstValue::Int(7)),
        })
    );
    written.validate().unwrap();
    written.graphs.validate_with(&newer.1).unwrap();
}

/// A publish counts what it repaired in the library file: a node of a func this library lacks, kept
/// as a ghost node; the next, into a file that holds it as one, repairs nothing.
#[test]
fn a_publish_counts_the_repairs_it_made_to_the_file() {
    let dir = TempDir::new("darkroom-library-publish-repairs");
    let id = CompoundId::from_u128(1);
    let func = gainer(&[]);
    let mut theirs = Library::default();
    theirs.add(func.clone());
    let named = |name: &str| Compound::new(name, Interface::default());
    let mut file = library_file(id, named("Denoise"));
    let node = file.graphs.main_mut().add(Node::from(&func));
    file.main_view
        .node_placements
        .insert(node, NodePlacement::default());
    save(&file, &theirs, &dir.join("lib.darkroom"));
    for (name, repairs) in [("Denoise, mine", 1), ("Denoise, again", 0)] {
        let published = publish(
            &holding(id, named(name)),
            id,
            &scan(dir.path()),
            &Library::default(),
        );
        assert_eq!(published.unwrap().repairs, repairs, "{name}");
    }
}

/// What a scan has not seen survives a publish: a compound shared beside the published one since.
/// The published one itself changed since is another question than the one asked, so nothing is
/// written; nor is it where the file would nest past the bound.
#[test]
fn a_publish_merges_into_the_file_as_it_is_now() {
    let dir = TempDir::new("darkroom-library-publish-moved");
    let library = Library::default();
    let path = dir.join("lib.darkroom");
    let [id, second] = [1, 2].map(CompoundId::from_u128);
    let named = |name: &str| Compound::new(name, Interface::default());
    let mut file = library_file(id, named("Denoise"));
    save(&file, &library, &path);
    let shared = scan(dir.path());
    insert_compound(&mut file, second, named("Sharpen"));
    file.sides.get_mut(&second).unwrap().marks.shared = true;
    save(&file, &library, &path);

    let document = holding(id, named("Denoise, mine"));
    publish(&document, id, &shared, &library).unwrap();
    let names = || {
        let library = scan(dir.path());
        let mut names: Vec<String> = library
            .entries()
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        names.sort_unstable();
        names
    };
    assert_eq!(names(), ["Denoise, mine", "Sharpen"]);

    let before = fs::read(&path).unwrap();
    let error = publish(&document, id, &shared, &library).unwrap_err();
    assert!(
        matches!(&error, PublishError::Moved { path: moved } if *moved == path),
        "{error:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    // The file's main graph is the first of 8 levels and 1 the last; the author's 1 places 3 in it.
    let mut deep = library_file(id, named("last"));
    let mut inner = id;
    for at in 11..17 {
        let mut outer = named("level");
        outer.graph.add(Node::instance(inner));
        inner = CompoundId::from_u128(at);
        insert_compound(&mut deep, inner, outer);
    }
    add_instance(&mut deep, inner);
    save(&deep, &library, &path);
    let before = fs::read(&path).unwrap();
    let third = CompoundId::from_u128(3);
    let mut document = holding(third, named("deeper"));
    let mut placing = named("last");
    placing.graph.add(Node::instance(third));
    insert_compound(&mut document, id, placing);
    let error = publish(&document, id, &scan(dir.path()), &library).unwrap_err();
    assert!(
        matches!(
            error,
            PublishError::Placement(PlacementRejection::TooDeep {
                graph: GraphId::Main,
                levels: 9
            })
        ),
        "{error:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

/// Outer comes to place Inner, a compound beside it in the library file, and is published over a
/// file whose Inner changed. A scan that saw the change names Inner, under the library's name, as
/// overwritten, and the publish writes the author's; one that did not is no answer, so nothing is
/// written, nor where the file came to hold Inner at all. An Inner changed here alone overwrites
/// nothing, and an Outer changed on both sides is named before it. Where the library's Outer places
/// Inner too, its digest moves with Inner's, and it is named only once it changed itself, whether or
/// not the author updated Inner alone since.
#[test]
fn a_publish_asks_about_each_nested_compound_it_overwrites() {
    let dir = TempDir::new("darkroom-library-publish-nested");
    let library = Library::default();
    let path = dir.join("lib.darkroom");
    let [outer, inner] = [1, 2].map(CompoundId::from_u128);
    let of = |name: &str| Compound::new(name, Interface::default());
    let (base_outer, base_inner) = (of("Outer"), of("Inner"));
    let renamed = |base: &Compound, name: &str| {
        let mut compound = base.clone();
        compound.decl.name = name.to_owned();
        compound
    };
    let write = |outer_as: &Compound, inner_as: Option<&Compound>| {
        let mut file = library_file(outer, outer_as.clone());
        if let Some(held) = inner_as {
            insert_compound(&mut file, inner, held.clone());
            file.sides.get_mut(&inner).unwrap().marks.shared = true;
        }
        save(&file, &library, &path);
        scan(dir.path())
    };
    let level = write(&base_outer, Some(&base_inner));
    let mut document = Document::default();
    for id in [inner, outer] {
        place(&mut document, id, &level, &library);
    }
    let mut placing = base_outer.clone();
    placing.graph.add(Node::instance(inner));
    document.graphs.put_compound(outer, placing);
    let overwritten = |document: &Document, shared: &SharedLibrary| {
        let scanned = shared.graphs(shared.entry(outer).unwrap());
        publish::overwritten(document, outer, scanned)
    };
    let written_inner = || {
        let written = document_file::load(&path).unwrap().document.document;
        written
            .graphs
            .compound(inner)
            .map(|held| held.decl.name.clone())
    };
    assert_eq!(standing(&document, outer, &level), SyncState::ChangedHere);
    assert!(overwritten(&document, &level).is_empty());
    let mut changed_here = document.clone();
    let mine = renamed(&base_inner, "Inner, mine");
    changed_here.graphs.put_compound(inner, mine);
    assert!(overwritten(&changed_here, &level).is_empty());

    let newer = renamed(&base_inner, "Inner 2");
    let moved = write(&base_outer, Some(&newer));
    assert_eq!(standing(&document, outer, &moved), SyncState::ChangedHere);
    assert_eq!(overwritten(&document, &moved), ["Inner 2"]);
    assert_eq!(overwritten(&changed_here, &moved), ["Inner 2"]);
    let refused = |shared: &SharedLibrary| {
        let error = publish(&document, outer, shared, &library).unwrap_err();
        matches!(&error, PublishError::Moved { path: moved } if *moved == path)
    };
    assert!(refused(&level));
    assert_eq!(written_inner().as_deref(), Some("Inner 2"));
    publish(&document, outer, &moved, &library).unwrap();
    assert_eq!(written_inner().as_deref(), Some("Inner"));

    let both = write(&renamed(&base_outer, "Outer 2"), Some(&newer));
    assert_eq!(overwritten(&document, &both), ["Outer 2", "Inner 2"]);

    let without = write(&base_outer, None);
    assert!(overwritten(&document, &without).is_empty());
    write(&base_outer, Some(&newer));
    assert!(refused(&without));
    assert_eq!(written_inner().as_deref(), Some("Inner 2"));

    let mut nesting = base_outer;
    nesting.graph.add(Node::instance(inner));
    let level = write(&nesting, Some(&base_inner));
    let mut document = Document::default();
    place(&mut document, outer, &level, &library);
    let mine = renamed(&nesting, "Outer, mine");
    document.graphs.put_compound(outer, mine);
    let moved = write(&nesting, Some(&newer));
    assert_eq!(standing(&document, outer, &moved), SyncState::ChangedInBoth);
    assert_eq!(overwritten(&document, &moved), ["Inner 2"]);
    let both = write(&renamed(&nesting, "Outer 2"), Some(&newer));
    assert_eq!(overwritten(&document, &both), ["Outer 2", "Inner 2"]);

    let update = moved.update(moved.entry(inner).unwrap());
    CompoundIntent::Update(Box::new(update))
        .commit(&mut document, &library, &mut Landing::default())
        .unwrap();
    assert_eq!(standing(&document, inner, &moved), SyncState::InSync);
    assert_eq!(standing(&document, outer, &moved), SyncState::ChangedHere);
    assert_eq!(standing(&document, outer, &both), SyncState::ChangedInBoth);
    assert!(overwritten(&document, &moved).is_empty());
    assert_eq!(overwritten(&document, &both), ["Outer 2"]);
}

/// The digest a publish answers for each compound it wrote is the one the next scan reads, so the
/// author's copies are in sync: of a compound that reads a file bundled in the author's archive,
/// which unpacks beside the library's, and of the one that places it. A plain file names both
/// paths as they are.
#[test]
fn a_published_copy_is_in_sync_with_the_next_scan() {
    let dir = TempDir::new("darkroom-library-publish-digest");
    let folder = dir.join("library");
    fs::create_dir(&folder).unwrap();
    let [outer, inner] = [1, 2].map(CompoundId::from_u128);
    let reader = path_func(FileMode::Open);
    let mut library = Library::default();
    library.add(reader.clone());
    let picked = dir.join("model.onnx");
    fs::write(&picked, b"model").unwrap();
    let picked = picked.to_str().unwrap().to_owned();

    let mut reads = Compound::new("Reads", Interface::default());
    let file = InputPort::new(reads.graph.add(Node::from(&reader)), PortId::new(1));
    reads
        .graph
        .set_input_binding(file, Binding::Const(ConstValue::FsPath(picked.clone())));
    let mut places = Compound::new("Places", Interface::default());
    places.graph.add(Node::instance(inner));
    let mut document = holding(inner, reads);
    insert_compound(&mut document, outer, places);
    let archive = dir.join("project.darkroomz");
    document_file::save_bundling(
        &document,
        &document.graphs.manifest(&library),
        &archive,
        &BTreeSet::from([picked]),
        &JobProgress::default(),
    )
    .unwrap();
    let document = OpenDocument::load(archive, &library).unwrap().open;
    let document = document.document();

    for name in ["lib.darkroomz", "lib.darkroom"] {
        let path = folder.join(name);
        let old = library_file(outer, Compound::new("Old", Interface::default()));
        save(&old, &library, &path);
        let Published { plan, report, .. } =
            publish(document, outer, &scan(&folder), &library).unwrap();
        assert_eq!(report.missing, []);

        let scanned = scan(&folder);
        assert!(scanned.problems().is_empty(), "{:?}", scanned.problems());
        let written = scanned.file(scanned.entry(outer).unwrap());
        let mut marked = document.clone();
        let shares = shares(&plan);
        plan.commit(&mut marked, &Library::default(), &mut Landing::default())
            .unwrap();
        assert_eq!(
            shares,
            [outer, inner]
                .map(|id| (id, DefinitionDigest::of(&written.graphs, id)))
                .into(),
            "{name}"
        );
        for id in [outer, inner] {
            assert_eq!(
                written.sides[&id].marks.synced,
                Some(Synced::level(&written.graphs, id)),
                "{name}"
            );
            assert_eq!(written.sides[&id].marks.shared, id == outer);
            let state = SyncState::of(&marked, id, &written.graphs);
            assert_eq!(state, SyncState::InSync);
        }
        fs::remove_file(&path).unwrap();
    }
}

fn named(name: &str) -> Compound {
    Compound::new(name, Interface::default())
}

fn renamed(base: &Compound, name: &str) -> Compound {
    let mut compound = base.clone();
    compound.decl.name = name.to_owned();
    compound
}

/// `base`, a file that shares some compounds, with `compound` beside them under `id`.
fn beside(mut base: Document, id: CompoundId, compound: Compound, shared: bool) -> Document {
    insert_compound(&mut base, id, compound);
    base.sides.get_mut(&id).unwrap().marks.shared = shared;
    base
}

/// Record what a publish wrote as shared, as the app does.
fn record(document: &mut Document, published: Published, library: &Library) {
    published
        .plan
        .commit(document, library, &mut Landing::default())
        .unwrap();
}

/// Each share `plan` records, of the library's definition of which digest.
fn shares(plan: &Plan) -> BTreeMap<CompoundId, DefinitionDigest> {
    plan.compound_edits()
        .map(|edit| match edit {
            CompoundIntent::SetMark {
                id,
                to: Mark::Synced(library),
            } => (*id, library.clone()),
            other => panic!("a publish records shares alone, not {other:?}"),
        })
        .collect()
}

/// Outer and Inner are shared by a file each, and Outer's holds an Inner of its own unshared. A publish
/// of Outer writes the author's Inner there, which is no share of it with the file that lists it: it
/// stays changed here, so no update takes the change back. Where no file lists Inner, the write is.
#[test]
fn a_publish_shares_only_what_its_file_lists() {
    let library = Library::default();
    let [outer, inner] = [1, 2].map(CompoundId::from_u128);
    let base_inner = named("Inner");
    let mut base_outer = named("Outer");
    base_outer.graph.add(Node::instance(inner));
    for listed in [true, false] {
        let dir = TempDir::new("darkroom-library-publish-two");
        let first = holding(inner, base_inner.clone());
        let first = beside(first, outer, base_outer.clone(), true);
        save(&first, &library, &dir.join("a.darkroom"));
        if listed {
            let second = library_file(inner, base_inner.clone());
            save(&second, &library, &dir.join("b.darkroom"));
        }
        let shared = scan(dir.path());
        let mut document = Document::default();
        place(&mut document, outer, &shared, &library);
        let mine = renamed(&base_inner, "Inner, mine");
        document.graphs.put_compound(inner, mine);

        let published = publish(&document, outer, &shared, &library).unwrap();
        let written: Vec<CompoundId> = shares(&published.plan).into_keys().collect();
        let shares: &[CompoundId] = if listed { &[outer] } else { &[outer, inner] };
        assert_eq!(written, shares);
        record(&mut document, published, &library);
        let next = scan(dir.path());
        assert_eq!(standing(&document, outer, &next), SyncState::InSync);
        let file = next.file(next.entry(outer).unwrap());
        assert_eq!(
            file.graphs.compound(inner).unwrap().decl.name,
            "Inner, mine"
        );
        assert_eq!(file.sides[&inner].marks.synced.is_some(), !listed);
        if listed {
            assert_eq!(standing(&document, inner, &next), SyncState::ChangedHere);
        }
    }
}

/// A definition two files hold alike is one entry; a publish that would part them is refused, naming
/// both, and writes nothing, whether it is the published one or one it places.
#[test]
fn a_publish_that_would_part_two_equal_files_is_refused() {
    let dir = TempDir::new("darkroom-library-publish-twice");
    let library = Library::default();
    let [outer, inner] = [1, 2].map(CompoundId::from_u128);
    let base_inner = named("Inner");
    let mut base_outer = named("Outer");
    base_outer.graph.add(Node::instance(inner));
    let [a, b] = ["a.darkroom", "b.darkroom"].map(|name| dir.join(name));
    let twin = library_file(inner, base_inner.clone());
    save(&twin, &library, &b);
    save(&beside(twin, outer, base_outer.clone(), true), &library, &a);
    let shared = scan(dir.path());
    let mut document = Document::default();
    place(&mut document, outer, &shared, &library);
    let before = [&a, &b].map(|path| fs::read(path).unwrap());

    let outer_alone = {
        let mut document = document.clone();
        let mine = renamed(&base_outer, "Outer, mine");
        document.graphs.put_compound(outer, mine);
        document
    };
    document
        .graphs
        .put_compound(inner, renamed(&base_inner, "Inner, mine"));
    for published in [inner, outer] {
        let error = publish(&document, published, &shared, &library).unwrap_err();
        assert!(
            matches!(
                &error,
                PublishError::HeldTwice { name, paths }
                    if name == "Inner" && *paths == [a.clone(), b.clone()]
            ),
            "{error:?}"
        );
        assert!(error.to_string().contains("a.darkroom, "), "{error}");
        assert_eq!([&a, &b].map(|path| fs::read(path).unwrap()), before);
    }
    // One that leaves Inner as both files hold it parts nothing.
    publish(&outer_alone, outer, &shared, &library).unwrap();
}

/// A library file open in the editor is not compared with itself, by whatever path it was opened, and
/// updates no follower of its own; another document is.
#[test]
fn an_open_library_file_is_no_copy_of_itself() {
    let dir = TempDir::new("darkroom-library-open-file");
    let id = CompoundId::from_u128(1);
    let library = Library::default();
    let mut shared = share(&dir, id, named("Denoise"), &library);
    let folder = dir.path().file_name().unwrap();
    let path = dir.path().join("..").join(folder).join("lib.darkroom");
    let mut open = OpenDocument::load(path, &library).unwrap().open;
    let resolved = open.canonical_path().unwrap().to_path_buf();
    assert!(matches!(
        shared.listing(id, Some(&resolved)),
        Listing::OpenFile
    ));
    let other = dir.join("other.darkroom");
    assert!(matches!(
        shared.listing(id, Some(&other)),
        Listing::One(entry) if entry.id == id
    ));

    // The file moves on in another window while its own copy follows.
    let synced = Synced::level(&open.document().graphs, id);
    let side = open.document_mut().sides.get_mut(&id).unwrap();
    (side.marks.follows, side.marks.synced) = (true, Some(synced));
    shared = share(&dir, id, named("Denoise 2"), &library);
    let updates =
        |open: Option<&Path>, document: &Document| shared.follower_updates(document, open).len();
    assert_eq!(updates(Some(&resolved), open.document()), 0);
    assert_eq!(updates(None, open.document()), 1);

    // Saved elsewhere, it is a copy as any other document.
    open.save_to(&library, &other, SavedPaths::Relative, Overwrite::Always)
        .unwrap();
    assert!(matches!(
        shared.listing(id, open.canonical_path()),
        Listing::One(_)
    ));
}

/// Outer follows and Inner, which it places, does not, so each change to Inner in the library comes in
/// beside the held copy, which goes once nothing places it. One the author edited stays, as does one
/// the main graph places, one locked and one a tab shows. One undo takes an update back whole.
#[test]
fn an_update_takes_out_the_inner_copies_it_leaves_unused() {
    type Keep = fn(&mut Document, CompoundId);

    let library = Library::default();
    let dir = TempDir::new("darkroom-library-update-inner");
    let [outer, inner, deep] = [1, 2, 3].map(CompoundId::from_u128);
    let mut base_outer = named("Outer");
    base_outer.graph.add(Node::instance(inner));
    let mut base_inner = named("Inner");
    base_inner.graph.add(Node::instance(deep));
    let base_deep = named("Deep");
    let write = |inner_name: &str| {
        let file = holding(deep, base_deep.clone());
        let file = beside(file, inner, renamed(&base_inner, inner_name), false);
        let file = beside(file, outer, base_outer.clone(), true);
        save(&file, &library, &dir.join("lib.darkroom"));
        scan(dir.path())
    };
    let names = |document: &Document| {
        let mut names: Vec<String> = document
            .graphs
            .compounds()
            .map(|(_, compound)| compound.decl.name.clone())
            .collect();
        names.sort_unstable();
        names
    };
    let level = write("Inner");
    let held = {
        let mut document = Document::default();
        place(&mut document, outer, &level, &library);
        document.sides.get_mut(&outer).unwrap().marks.follows = true;
        document
    };
    assert_eq!(names(&held), ["Deep", "Inner", "Outer"]);

    let mut document = held.clone();
    for name in ["Inner 2", "Inner 3"] {
        assert_eq!(follow(&mut document, &write(name), &library), 1);
        assert_eq!(names(&document), ["Deep", name, "Outer"]);
        document.validate().unwrap();
    }

    let next = write("Inner 2");
    let kept: [(&str, Keep); 4] = [
        ("placed", |document, inner| {
            let _ = add_instance(document, inner);
        }),
        ("locked", |document, inner| {
            document.sides.get_mut(&inner).unwrap().marks.locked = true;
        }),
        ("shared", |document, inner| {
            document.sides.get_mut(&inner).unwrap().marks.shared = true;
        }),
        ("shown", |document, inner| {
            document.navigate(Navigation::Enter {
                compound: inner,
                through: None,
            });
        }),
    ];
    for (why, keep) in kept {
        let mut document = held.clone();
        keep(&mut document, inner);
        assert_eq!(follow(&mut document, &next, &library), 1, "{why}");
        assert_eq!(
            names(&document),
            ["Deep", "Inner", "Inner 2", "Outer"],
            "{why}"
        );
    }

    // An edit of Inner stops the follower, so the author asks for the update.
    let mut document = held.clone();
    let mine = renamed(&base_inner, "Inner, mine");
    document.graphs.put_compound(inner, mine);
    assert_eq!(follow(&mut document, &next, &library), 0);
    let update = next.update(next.entry(outer).unwrap());
    CompoundIntent::Update(Box::new(update))
        .commit(&mut document, &library, &mut Landing::default())
        .unwrap();
    assert_eq!(
        names(&document),
        ["Deep", "Inner 2", "Inner, mine", "Outer"]
    );

    let mut open = OpenDocument::over(held.clone());
    let mut queue = DocumentQueue::default();
    let update = next.update(next.entry(outer).unwrap());
    queue.push_compound(CompoundIntent::Update(Box::new(update)));
    let _ = open.drain_requests(&mut queue, &library);
    assert_eq!(names(open.document()), ["Deep", "Inner 2", "Outer"]);
    let _ = open.undo();
    assert_eq!(open.document(), &held);
}
