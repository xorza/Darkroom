use std::io::Write as _;

use common::internals::non_unicode_name;
use common::internals::with_unknown_field::{UNKNOWN_FIELD, WithUnknownField};
use common::{DeserializeError, ErrorChain, TempDir};
use glam::Vec2;
use palantir::{DockDrop, DockOperation, SplitSide, SplitSize};
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, DataType, EventPort, InputDecl, InputPort,
    Interface, Node, NodeId, Numbered, OutputPort, PortId, Ports, ProgramId,
};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::*;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::route::Route;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::tie::TieAngle;
use crate::core::document::view_target::ViewTarget;
use crate::core::document_file;
use crate::core::document_file::document_format::DOCUMENT_ENTRY;
use crate::core::document_file::internals::save;
use crate::core::preview_func;
use crate::core::runtime_library::RuntimeLibrary;

/// A document round-trips in each format its extension names, and a load reads the form the
/// bytes show, so a misnamed file still opens. The plain file is the document's pretty RON text;
/// the zipped one holds that text as its one deflated entry. The document holds every kind of
/// view state: placements keyed by `NodeId`, a wire and a subscription through two ties in route
/// order, a pinned angle, a selection of a node and a tie, and a dock split in two groups.
#[test]
fn document_round_trips_in_either_format() {
    let dir = TempDir::new("darkroom-document-roundtrip");
    let mut fixture = DocumentFixture::sample();
    let [a, b] = [0.0, 220.0].map(|x| fixture.node_at(Vec2::new(x, 300.0)));
    let data = fixture.wire(
        OutputPort::new(a, PortId::new(1)),
        InputPort::new(b, PortId::new(1)),
    );
    let event = fixture.subscribe(EventPort::new(a, PortId::new(1)), b);
    let first = fixture.tie(Vec2::new(80.0, 310.0), [data, event]);
    let second = fixture.tie(Vec2::new(140.0, 310.0), [data]);
    let viewer = fixture.add(&preview_func::func());
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    document.main_view.ties.get_mut(&second).unwrap().angle = TieAngle::Pinned(45.0);
    document.main_view.selected = BTreeSet::from([ItemId::Node(a), ItemId::Tie(first)]);
    let primary = document.workspace().layout().primary().id();
    for tab in [
        TabRef::Viewer(ViewTarget::Active),
        TabRef::Viewer(ViewTarget::Node(ProgramId::from(viewer))),
    ] {
        document.navigate(Navigation::Arrange(DockOperation::OpenTab { tab }));
    }
    document.navigate(Navigation::Arrange(DockOperation::MoveTab {
        tab: TabRef::Viewer(ViewTarget::Node(ProgramId::from(viewer))),
        to: DockDrop::Split {
            group: primary,
            side: SplitSide::Right,
            size: SplitSize::HALF,
        },
    }));
    document.validate().unwrap();
    assert_eq!(
        document.main_view.routes[&data],
        Route::new([first, second]),
        "the data wire runs through both ties, in order"
    );

    let plain = dir.join("plain.darkroom");
    let zipped = dir.join("zipped.darkroomz");
    for path in [&plain, &zipped] {
        save(&document, &library, path);
        assert_eq!(
            load(path).expect("load document").document.document,
            document
        );
    }
    let misnamed = dir.join("misnamed.darkroom");
    fs::copy(&zipped, &misnamed).unwrap();
    assert_eq!(load(&misnamed).unwrap().document.document, document);

    let text = fs::read_to_string(&plain).unwrap();
    let written: FileOwned = ron::from_str(&text).unwrap();
    assert_eq!(written.document.document, document);
    assert_eq!(written.manifest, document.graphs.manifest(&library));
    let mut declared: Vec<&str> = written
        .manifest
        .iter()
        .map(|(_, saved)| saved.name.as_str())
        .collect();
    declared.sort_unstable();
    assert_eq!(
        declared,
        ["Preview", "Print", "get_a", "get_b", "mult", "plain", "sum"],
        "each func once, `plain` of two nodes too"
    );
    assert!(
        text.lines().count() > 1,
        "pretty, so a diff shows the line that changed"
    );

    let mut archive = ZipArchive::new(fs::open(&zipped).unwrap()).unwrap();
    assert_eq!(
        archive.len(),
        1,
        "the archive holds only the document entry"
    );
    let mut entry = archive.by_name(DOCUMENT_ENTRY).unwrap();
    assert_eq!(entry.compression(), CompressionMethod::Deflated);
    let mut zipped_text = String::new();
    entry.read_to_string(&mut zipped_text).unwrap();
    assert_eq!(zipped_text, text, "the entry is the plain file's text");
}

#[test]
fn document_extension_is_required_case_insensitively() {
    let document = Document::default();
    let dir = TempDir::new("darkroom-document-extension");
    let wrong = dir.join("wrong.json");
    assert!(matches!(
        SaveTarget::new(&wrong).unwrap_err(),
        DocumentSaveError { path, cause: SaveCause::InvalidExtension } if path == wrong
    ));
    assert!(
        matches!(
            load(&wrong).unwrap_err(),
            DocumentLoadError { path, cause: LoadCause::InvalidExtension } if path == wrong
        ),
        "load reports the exact rejected path"
    );

    let uppercase = dir.join("uppercase.DARKROOM");
    save(&document, &Library::default(), &uppercase);
    assert_eq!(load(&uppercase).unwrap().document.document, document);
    let uppercase_zipped = dir.join("uppercase.DARKROOMZ");
    save(&document, &Library::default(), &uppercase_zipped);
    assert!(
        fs::read(&uppercase_zipped).unwrap().starts_with(b"PK"),
        "the extension names the format without regard to case"
    );
    assert!(
        !fs::read(&uppercase).unwrap().starts_with(b"PK"),
        "a .darkroom file is plain RON"
    );
}

/// A file that is not a document's RON, and one that is missing, report their exact path, as do
/// the archives a zipped save never writes: one that is no ZIP past its signature, one with no
/// document entry, and one whose entry is not a document's RON.
#[test]
fn load_rejects_malformed_documents_and_archives() {
    let dir = TempDir::new("darkroom-document-rejects");
    let malformed = dir.join("malformed.darkroom");
    fs::write(&malformed, b"{").unwrap();
    assert!(
        matches!(
            load(&malformed).unwrap_err(),
            DocumentLoadError { path, cause: LoadCause::Deserialize(_) } if path == malformed
        ),
        "malformed RON reports its file"
    );

    let missing = dir.join("missing.darkroom");
    assert!(matches!(
        load(&missing).unwrap_err(),
        DocumentLoadError { path, cause: LoadCause::Open(_) } if path == missing
    ));

    let corrupt = dir.join("corrupt.darkroomz");
    fs::write(&corrupt, b"PK not a zip archive").unwrap();
    assert!(matches!(
        load(&corrupt).unwrap_err(),
        DocumentLoadError { path, cause: LoadCause::InvalidArchive(_) } if path == corrupt
    ));

    let other = dir.join("other.darkroomz");
    write_test_archive(&other, "other.ron", b"()");
    let error = load(&other).unwrap_err();
    assert_eq!(
        ErrorChain::new(&error).to_string(),
        format!("{}: the archive has no document.ron", other.display())
    );
    assert!(matches!(
        error,
        DocumentLoadError { path, cause: LoadCause::NoDocumentEntry } if path == other
    ));

    // The writer refuses a name twice, so one of another name is renamed in the bytes.
    let twice = dir.join("twice.darkroomz");
    let mut archive = ZipWriter::new(fs::create(&twice).unwrap());
    for name in [DOCUMENT_ENTRY, "document.rom"] {
        archive
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
    }
    archive.finish().unwrap();
    let mut bytes = fs::read(&twice).unwrap();
    for at in 0..bytes.len() {
        if bytes[at..].starts_with(b"document.rom") {
            bytes[at..at + DOCUMENT_ENTRY.len()].copy_from_slice(DOCUMENT_ENTRY.as_bytes());
        }
    }
    fs::write(&twice, bytes).unwrap();
    assert!(matches!(
        load(&twice).unwrap_err(),
        DocumentLoadError { path, cause: LoadCause::DuplicateEntries } if path == twice
    ));

    let linked = dir.join("linked.darkroomz");
    let mut archive = ZipWriter::new(fs::create(&linked).unwrap());
    archive
        .add_symlink(DOCUMENT_ENTRY, "other.ron", SimpleFileOptions::default())
        .unwrap();
    archive.finish().unwrap();
    assert!(matches!(
        load(&linked).unwrap_err(),
        DocumentLoadError { path, cause: LoadCause::NonFileDocumentEntry } if path == linked
    ));

    let zipped_malformed = dir.join("zipped-malformed.darkroomz");
    write_test_archive(&zipped_malformed, DOCUMENT_ENTRY, b"{");
    assert!(matches!(
        load(&zipped_malformed).unwrap_err(),
        DocumentLoadError { path, cause: LoadCause::Deserialize(_) } if path == zipped_malformed
    ));
}

/// A load refuses a field no type of the file holds, wherever it stands: each checked-in document
/// loads, then each of its structs takes such a field in turn, and each load fails on it, at its
/// line.
#[test]
fn a_field_the_file_does_not_hold_fails_the_load() {
    const DOCUMENTS: [&str; 3] = [
        include_str!("../../../sample/sample.darkroom"),
        include_str!("../../../sample/library/stretch.darkroom"),
        include_str!("../../gui/app/session/bench.darkroom"),
    ];
    for document in DOCUMENTS {
        SerdeFormat::Ron
            .deserialize::<FileOwned>(document.as_bytes())
            .expect("a checked-in document loads");

        let variants = WithUnknownField::each_struct(document);
        assert_eq!(
            variants.first().map(|variant| variant.line),
            Some(2),
            "the file's own struct opens on line 1"
        );
        for variant in variants {
            let error = SerdeFormat::Ron
                .deserialize::<FileOwned>(variant.text.as_bytes())
                .expect_err("an unknown field fails the load");
            let DeserializeError::Ron(error) = error else {
                panic!("RON text fails as RON: {error}");
            };
            assert_eq!(error.span.start.line, variant.line, "{error}");
            assert!(
                matches!(&error.code, ron::Error::NoSuchStructField { found, .. } if found == UNKNOWN_FIELD),
                "{error}"
            );
        }
    }
}

fn write_test_archive(path: &Path, name: &str, contents: &[u8]) {
    let mut archive = ZipWriter::new(fs::create(path).unwrap());
    archive
        .start_file(name, SimpleFileOptions::default())
        .unwrap();
    archive.write_all(contents).unwrap();
    archive.finish().unwrap();
}

/// The one size predicate a load and a save share admits the limit itself and refuses the first
/// byte over it.
#[test]
fn document_size_limit_rejects_the_first_byte_over_the_boundary() {
    assert!(fits(MAX_DOCUMENT_BYTES));
    assert!(!fits(MAX_DOCUMENT_BYTES + 1));
    assert_eq!(read_within(&b"12345678"[..], 8).unwrap(), b"12345678");
    assert!(matches!(
        read_within(&b"1234567890"[..], 8).unwrap_err(),
        LoadCause::DocumentTooLarge { size: 9 }
    ));
}

/// A relative path in a folder whose name is no Unicode has no form memory can hold, so the load
/// fails; a document of none loads.
#[test]
fn a_folder_that_is_no_unicode_refuses_relative_paths() {
    let dir = TempDir::new("darkroom-document-folder");
    let folder = dir.join(non_unicode_name(0));
    // A system that takes no such name has none to refuse.
    if fs::create_dir(&folder).is_err() {
        return;
    }
    let path = folder.join("scene.darkroom");
    test_internals::write_unchecked(&Document::default(), &path);
    load(&path).unwrap();
    let (fixture, _) = paths_document("a.tiff", &[], "", "");
    test_internals::write_unchecked(&fixture.document, &path);
    assert!(matches!(
        load(&path).unwrap_err(),
        DocumentLoadError { path: named, cause: LoadCause::NonUnicodeFolder } if named == path
    ));
}

/// A path is written relative only where a load reads it back as the same file.
/// `resources/<digest>/` beside an archive is a folder a person made, whose file an archive would
/// read as an entry of its own: it stays absolute there, and is relative in plain text, which has
/// no entries. On Unix a folder may be called `C:`, and what lies in it reads as another system's
/// path.
#[test]
fn a_path_whose_relative_form_reads_as_another_stays_absolute() {
    let dir = TempDir::new("darkroom-document-ambiguous");
    let digest = "ab".repeat(32);
    let entry = dir.join("resources").join(&digest).join("a.fits");
    let drive = dir.join("C:").join("x.fits");
    let [entry, drive] = [entry, drive].map(|path| path.display().to_string());
    let (DocumentFixture { document, library }, nodes) = paths_document(&entry, &[&drive], "", "");

    let zipped = dir.join("scene.darkroomz");
    save(&document, &library, &zipped);
    let loaded = load(&zipped).unwrap();
    assert!(loaded.refused.is_empty(), "{:?}", loaded.refused);
    assert_eq!(loaded.document.document, document);

    let plain = dir.join("scene.darkroom");
    save(&document, &library, &plain);
    assert_eq!(
        stored(&plain, nodes),
        [&format!("resources/{digest}/a.fits"), &drive, "", "", ""]
    );
    assert_eq!(load(&plain).unwrap().document.document, document);
}

/// A document of path inputs: a Load Image node at `one`, a Stack Lights node at `many`, an
/// unset Load Image node, a ghost node whose record binds `ghost node`, and a compound whose Load
/// Image node is at `inner`. Its main graph's node ids, in that order.
fn paths_document(
    one: &str,
    many: &[&str],
    ghost: &str,
    inner: &str,
) -> (DocumentFixture, [NodeId; 4]) {
    let library = RuntimeLibrary::stock();
    let func = |name: &str| library.cur().by_name(name).unwrap().clone();
    let mut fixture = DocumentFixture::default();
    let load = fixture.add(&func("Load Image"));
    let stack = fixture.add(&func("Stack Lights"));
    let unset = fixture.add(&func("Load Image"));
    let ghosted = fixture.ghost_node_at(Vec2::ZERO);
    fixture.bind_ghost_node(ghosted, ConstValue::FsPath(ghost.to_string()));
    let document = &mut fixture.document;
    let bind = |document: &mut Document, node_id, value| {
        document.graphs.main_mut().set_input_binding(
            InputPort::new(node_id, PortId::new(1)),
            Binding::Const(value),
        );
    };
    bind(document, load, ConstValue::FsPath(one.to_string()));
    bind(
        document,
        stack,
        ConstValue::FsPaths(many.iter().map(ToString::to_string).collect()),
    );
    bind(document, unset, ConstValue::FsPath(String::new()));
    let mut compound = Compound::new("inner", Interface::default());
    let nested = NodeId::unique();
    compound
        .graph
        .insert(nested, Node::from(&func("Load Image")));
    compound.graph.set_input_binding(
        InputPort::new(nested, PortId::new(1)),
        Binding::Const(ConstValue::FsPath(inner.to_string())),
    );
    insert_compound(document, CompoundId::unique(), compound);
    (fixture, [load, stack, unset, ghosted])
}

/// Every path `document` holds, the ghost node's and then the compound's last, in the order
/// [`paths_document`] binds them.
fn paths_of(document: &Document, nodes: [NodeId; 4]) -> Vec<String> {
    let mut paths = Vec::new();
    for node_id in &nodes[..3] {
        let Binding::Const(value) = &document
            .graphs
            .main()
            .wiring()
            .binding(InputPort::new(*node_id, PortId::new(1)))
            .unwrap()
        else {
            panic!("a const binding");
        };
        paths.extend(value.as_fs_paths().unwrap().iter().cloned());
    }
    let kept = document
        .graphs
        .main()
        .ghost_wiring()
        .binding(InputPort::new(nodes[3], PortId::new(1)))
        .unwrap();
    let Binding::Const(value) = &kept.binding() else {
        panic!("a const binding");
    };
    paths.extend(value.as_fs_paths().unwrap().iter().cloned());
    let (_, compound) = document.graphs.compounds().next().unwrap();
    let Some(Binding::Const(value)) = compound
        .graph
        .wiring()
        .bindings()
        .map(|(_, binding)| binding)
        .next()
    else {
        panic!("a const binding");
    };
    paths.extend(value.as_fs_paths().unwrap().iter().cloned());
    paths
}

/// The paths the file at `path` stores, as its RON text holds them.
fn stored(path: &Path, nodes: [NodeId; 4]) -> Vec<String> {
    let file: FileOwned = ron::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    paths_of(&file.document.document, nodes)
}

/// A save writes each path inside the document's folder relative to it, `/` between its parts,
/// and the folder itself as `.`; a path outside, one reached through `..`, and an unset one stay
/// as they are, and a ghost node's path and a compound's are written as the main graph's are. A
/// load reads them against the folder of the file it reads: a copy in another folder names the
/// copy's files. Saved absolute, the file holds the document's own paths; a save to a folder
/// below leaves the old folder's paths absolute.
#[test]
fn paths_inside_the_folder_are_saved_relative_and_move_with_it() {
    let dir = TempDir::new("darkroom-document-paths");
    let (first, second) = (dir.join("first"), dir.join("second"));
    fs::create_dir_all(first.join("below")).unwrap();
    fs::create_dir_all(&second).unwrap();
    let inside = |folder: &Path, name: &str| folder.join("inputs").join(name).display().to_string();
    let outside = dir.join("elsewhere").join("c.fit").display().to_string();
    let folder = first.display().to_string();
    // Through `..`, one out of the folder and one back into it: both stay absolute.
    let climbs_out = first.join("..").join("x.tiff").display().to_string();
    let climbs_back = first
        .join("below")
        .join("..")
        .join("y.tiff")
        .display()
        .to_string();
    let (DocumentFixture { document, library }, nodes) = paths_document(
        &inside(&first, "a.tiff"),
        &[
            &inside(&first, "b.fit"),
            &outside,
            &folder,
            &climbs_out,
            &climbs_back,
        ],
        &inside(&first, "s.tiff"),
        &inside(&first, "i.tiff"),
    );

    let saved = first.join("scene.darkroom");
    save(&document, &library, &saved);
    assert_eq!(
        stored(&saved, nodes),
        [
            "inputs/a.tiff",
            "inputs/b.fit",
            outside.as_str(),
            ".",
            climbs_out.as_str(),
            climbs_back.as_str(),
            "",
            "inputs/s.tiff",
            "inputs/i.tiff"
        ]
    );
    assert_eq!(
        load(&saved).unwrap().document.document,
        document,
        "read back where it was written"
    );

    let copy = second.join("scene.darkroom");
    fs::copy(&saved, &copy).unwrap();
    assert_eq!(
        paths_of(&load(&copy).unwrap().document.document, nodes),
        [
            inside(&second, "a.tiff"),
            inside(&second, "b.fit"),
            outside,
            second.display().to_string(),
            climbs_out,
            climbs_back,
            String::new(),
            inside(&second, "s.tiff"),
            inside(&second, "i.tiff"),
        ]
    );

    let absolute = first.join("absolute.darkroom");
    let target = SaveTarget {
        paths: SavedPaths::Absolute,
        ..SaveTarget::new(&absolute).unwrap()
    };
    document_file::save(&document, &library, target).unwrap();
    assert_eq!(stored(&absolute, nodes), paths_of(&document, nodes));

    let below = first.join("below").join("scene.darkroom");
    save(&document, &library, &below);
    assert_eq!(
        stored(&below, nodes),
        paths_of(&document, nodes),
        "none inside `below`"
    );
}

/// The default of an interface input is saved and moved as a constant is.
#[test]
fn an_interface_default_inside_the_folder_is_saved_relative_and_moves_with_it() {
    let dir = TempDir::new("darkroom-document-default");
    let folders = ["first", "second"].map(|name| dir.join(name));
    for folder in &folders {
        fs::create_dir_all(folder).unwrap();
    }
    let compound = CompoundId::unique();
    let dark = folders[0].join("dark.fit").display().to_string();
    let input = InputDecl::optional("dark", DataType::Dir).default(ConstValue::FsPath(dark));
    let interface = Interface::new(Ports {
        inputs: vec![Numbered::new(PortId::new(1), input)],
        outputs: Vec::new(),
    });
    let mut document = Document::default();
    insert_compound(&mut document, compound, Compound::new("inner", interface));
    let default = |document: &Document| {
        let held = document.graphs.compound(compound).unwrap();
        held.decl.interface.inputs()[0].default_value.clone()
    };

    let [first, second] = folders.map(|folder| folder.join("scene.darkroom"));
    save(&document, &Library::default(), &first);
    let file: FileOwned = ron::from_str(&fs::read_to_string(&first).unwrap()).unwrap();
    assert_eq!(
        default(&file.document.document),
        Some(ConstValue::FsPath("dark.fit".to_string()))
    );
    assert_eq!(load(&first).unwrap().document.document, document);
    fs::copy(&first, &second).unwrap();
    let moved = second.with_file_name("dark.fit").display().to_string();
    assert_eq!(
        default(&load(&second).unwrap().document.document),
        Some(ConstValue::FsPath(moved))
    );
}

/// A path in either system's absolute form stays byte for byte through a save and a load and
/// another save, on either system: a join would make `/data/a.fit` into `C:\data\a.fit` on Windows,
/// and `C:\data\b.fit` into one file name under the folder on Unix.
#[test]
fn paths_of_another_system_stay_as_they_are() {
    let dir = TempDir::new("darkroom-document-foreign");
    let (DocumentFixture { document, library }, nodes) = paths_document(
        "/data/a.fit",
        &[r"C:\data\b.fit", "C:/data/c.fit"],
        r"\\server\share\d.fit",
        "/data/e.fit",
    );
    let want = [
        "/data/a.fit",
        r"C:\data\b.fit",
        "C:/data/c.fit",
        "",
        r"\\server\share\d.fit",
        "/data/e.fit",
    ];

    let first = dir.join("first.darkroom");
    save(&document, &library, &first);
    assert_eq!(stored(&first, nodes), want);

    let loaded = load(&first).unwrap().document.document;
    assert_eq!(paths_of(&loaded, nodes), want);

    let second = dir.join("second.darkroom");
    save(&loaded, &library, &second);
    assert_eq!(stored(&second, nodes), want);
}

/// A relative path that climbs out of the folder is listed, sorted, as `../x.tiff`,
/// `a/../../y.tiff` and the compound's `../i.tiff` do; one that climbs back in before leaving,
/// `a/../b.tiff`, is not, nor is an absolute one.
#[test]
fn relative_paths_that_leave_the_folder_are_listed() {
    let dir = TempDir::new("darkroom-document-leaving");
    let absolute = dir.join("z.tiff").display().to_string();
    let (fixture, _) = paths_document(
        "../x.tiff",
        &["a/../b.tiff", "a/../../y.tiff", &absolute],
        "inputs/s.tiff",
        "../i.tiff",
    );
    let path = dir.join("scene.darkroom");
    test_internals::write_unchecked(&fixture.document, &path);
    assert_eq!(
        paths_leaving_folder(&path).unwrap(),
        ["../i.tiff", "../x.tiff", "a/../../y.tiff"]
    );
}

/// Each folder beside a document takes the file's whole name, so a plain document and an archive of
/// one stem share none, and a relative path keeps its empty parent.
#[test]
fn the_folders_of_a_document_lie_beside_it_under_its_name() {
    for (document, cache, resources) in [
        (
            "/p/scene.darkroom",
            "/p/scene.darkroom-cache",
            "/p/scene.darkroom-resources",
        ),
        (
            "/p/scene.darkroomz",
            "/p/scene.darkroomz-cache",
            "/p/scene.darkroomz-resources",
        ),
        (
            "scene.DARKROOM",
            "scene.DARKROOM-cache",
            "scene.DARKROOM-resources",
        ),
    ] {
        let document = Path::new(document);
        assert_eq!(cache_folder(document), Path::new(cache));
        assert_eq!(resources::folder(document), Path::new(resources));
    }
}
