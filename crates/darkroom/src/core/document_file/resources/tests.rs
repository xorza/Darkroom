use std::collections::BTreeSet;
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use common::{CancelToken, TempDir, fs};
use glam::Vec2;
use scenarium::{
    Binding, ConstValue, DataType, FileKindId, FileMode, FuncId, InputDecl, InputPort, Library,
    PortId, internals,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::core::document::Document;
use crate::core::document::internals::DocumentFixture;
use crate::core::document_file::document_format::DOCUMENT_ENTRY;
use crate::core::document_file::error::{DocumentSaveError, LoadCause, SaveCause};
use crate::core::document_file::internals::save;
use crate::core::document_file::job_progress::JobProgress;
use crate::core::document_file::resources::resource_name::ResourceName;
use crate::core::document_file::resources::{
    MAX_RESOURCE_BYTES, RefusedEntry, folder, needs_unpack, unpack, unpack_within,
};
use crate::core::document_file::saved_paths::SavedPaths;
use crate::core::document_file::test_internals::write_unchecked;
use crate::core::document_file::{self, SaveReport, SaveTarget, decode, load};
use crate::core::open_document::{OpenDocument, Overwrite};

fn save_bundling(
    document: &Document,
    library: &Library,
    path: &Path,
    extra: &BTreeSet<String>,
) -> Result<SaveReport, DocumentSaveError> {
    let manifest = document.graphs.manifest(library);
    document_file::save_bundling(document, &manifest, path, extra, &JobProgress::default())
}

/// A document whose one node holds `path` on an input that reads a file; that input.
fn reading(path: &str) -> (DocumentFixture, InputPort) {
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
    let mut fixture = DocumentFixture::default();
    let node = fixture.add(&reader);
    let port = InputPort::new(node, PortId::new(1));
    fixture
        .document
        .graphs
        .main_mut()
        .set_input_binding(port, Binding::Const(ConstValue::FsPath(path.to_string())));
    (fixture, port)
}

fn path_of(document: &Document, port: InputPort) -> String {
    match document.graphs.main().wiring().binding(port) {
        Some(Binding::Const(ConstValue::FsPath(path))) => path.clone(),
        other => panic!("{other:?} is no path"),
    }
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// A file an export bundles goes into the archive under its digest; the open unpacks it beside
/// the archive, read-only, and the document names the unpacked file; a Save As to another
/// archive bundles it again, so the new archive opens alone; a plain text file bundles nothing.
#[test]
fn a_bundled_file_travels_in_the_archive_and_unpacks_beside_it() {
    let dir = TempDir::new("darkroom-resources");
    let source = dir.join("frame.fits");
    fs::write(&source, b"pixels").unwrap();
    let (DocumentFixture { document, library }, port) = reading(source.to_str().unwrap());
    let bundle = BTreeSet::from([source.to_str().unwrap().to_string()]);
    let archive = dir.join("export").join("scene.darkroomz");
    fs::create_dir_all(archive.parent().unwrap()).unwrap();
    save_bundling(&document, &library, &archive, &bundle).unwrap();
    // While the source is there, so nothing else refuses it.
    let plain = dir.join("plain.darkroom");
    assert!(matches!(
        save_bundling(&document, &library, &plain, &bundle),
        Err(DocumentSaveError { path, cause: SaveCause::BundleInPlainText }) if path == plain
    ));

    let loaded = load(&archive).unwrap();
    assert!(loaded.refused.is_empty(), "{:?}", loaded.refused);
    let unpacked = path_of(&loaded.document.document, port);
    // blake3 of "pixels" names the folder: the file's content, not its name.
    assert_eq!(
        Path::new(&unpacked),
        folder(&archive).join(digest(b"pixels")).join("frame.fits")
    );
    assert_eq!(fs::read(&unpacked).unwrap(), b"pixels");
    assert!(fs::metadata(&unpacked).unwrap().permissions().readonly());

    let again = dir.join("elsewhere.darkroomz");
    save(&loaded.document.document, &library, &again);
    fs::remove_file(&source).unwrap();
    fs::remove_dir_all(folder(&archive)).unwrap();
    let reloaded = load(&again).unwrap();
    assert!(reloaded.refused.is_empty(), "{:?}", reloaded.refused);
    let moved = path_of(&reloaded.document.document, port);
    assert_eq!(
        Path::new(&moved),
        folder(&again).join(digest(b"pixels")).join("frame.fits")
    );
    assert_eq!(fs::read(moved).unwrap(), b"pixels");
}

/// An archive at `path` holding `entries`, whatever each name says of its bytes.
fn archive_of_entries(path: &Path, entries: &[(&str, &[u8])]) {
    archive_with_links(path, entries, &[]);
}

/// [`archive_of_entries`], and each of `links` as a symbolic link to the target it names.
fn archive_with_links(path: &Path, entries: &[(&str, &[u8])], links: &[(&str, &str)]) {
    let mut zip = ZipWriter::new(fs::create(path).unwrap());
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    for (name, target) in links {
        zip.add_symlink(*name, *target, SimpleFileOptions::default())
            .unwrap();
    }
    zip.finish().unwrap();
}

/// An entry an archive holds is unpacked only when it is a whole, regular file whose bytes match
/// the digest its name gives: a mismatch, a link named by the digest of its target, which is what
/// its entry holds, and a missing entry are refused, and their paths name the place each would
/// unpack to. A path not of the digest form names no entry, so it stays and is
/// no refusal. An open deletes nothing in the folder.
#[test]
fn an_entry_that_is_not_what_its_name_says_is_refused() {
    let dir = TempDir::new("darkroom-resources-refused");
    let archive = dir.join("scene.darkroomz");
    let good = format!("resources/{}/a.fits", digest(b"good"));
    let lying = format!("resources/{}/b.fits", digest(b"other"));
    let missing = format!("resources/{}/c.fits", digest(b"absent"));
    let link = format!("resources/{}/d.fits", digest(b"target"));
    archive_with_links(
        &archive,
        &[(&good, b"good"), (&lying, b"actual")],
        &[(&link, "target")],
    );
    let stale = folder(&archive).join(digest(b"stale"));
    fs::create_dir_all(&stale).unwrap();

    let unpacked = |name: &str| {
        let (DocumentFixture { mut document, .. }, port) = reading(name);
        let mut opened = ZipArchive::new(fs::open(&archive).unwrap()).unwrap();
        let refused = unpack(
            &mut opened,
            &archive,
            &mut document,
            &JobProgress::default(),
        )
        .unwrap();
        (path_of(&document, port), refused)
    };
    let place = |bytes: &[u8], file: &str| {
        let place = folder(&archive).join(digest(bytes)).join(file);
        place.to_str().unwrap().to_owned()
    };
    let (path, refused) = unpacked(&good);
    assert_eq!(path, place(b"good", "a.fits"));
    assert!(refused.is_empty(), "{refused:?}");
    let (path, refused) = unpacked(&lying);
    assert_eq!(path, place(b"other", "b.fits"));
    assert!(matches!(
        refused.as_slice(),
        [RefusedEntry::DigestMismatch { name }] if *name == lying
    ));
    assert!(!fs::exists(folder(&archive).join(digest(b"other"))));
    let (path, refused) = unpacked(&link);
    assert_eq!(path, place(b"target", "d.fits"));
    assert!(matches!(
        refused.as_slice(),
        [RefusedEntry::NotAFile { name }] if *name == link
    ));
    assert!(!fs::exists(folder(&archive).join(digest(b"target"))));
    let (path, refused) = unpacked(&missing);
    assert_eq!(path, place(b"absent", "c.fits"));
    assert!(matches!(
        refused.as_slice(),
        [RefusedEntry::Missing { name }] if *name == missing
    ));
    for ordinary in [
        "resources/../escape".to_owned(),
        "resources/logo.png".to_owned(),
        format!("resources/{}/a.fits", digest(b"good").to_uppercase()),
    ] {
        let (path, refused) = unpacked(&ordinary);
        assert_eq!(path, ordinary);
        assert!(refused.is_empty(), "{ordinary}: {refused:?}");
    }
    assert!(fs::exists(&stale), "another document may name it");
}

/// An entry whose header or bytes were changed in place is refused before it lands: one that states
/// more than the limit, one that is shorter than it states, and one whose bytes miss their
/// checksum.
#[test]
fn an_entry_that_is_not_what_its_header_says_is_refused() {
    let dir = TempDir::new("darkroom-resources-header");
    let archive = dir.join("scene.darkroomz");
    let name = format!("resources/{}/a.fits", digest(b"12345678"));
    let refused = |size: u64, bytes: &[u8; 8]| {
        let mut zip = ZipWriter::new(fs::create(&archive).unwrap());
        let stored = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .large_file(true);
        zip.start_file(&name, stored).unwrap();
        zip.write_all(b"12345678").unwrap();
        zip.finish().unwrap();
        let mut written = fs::read(&archive).unwrap();
        let at = |needle: &[u8]| {
            let mut windows = written.windows(needle.len());
            windows.position(|window| window == needle).unwrap()
        };
        let data = at(b"12345678");
        // The size the central directory states: the first value of the ZIP64 field that follows
        // the name, behind the field's id and length.
        let stated = at(b"PK\x01\x02") + 46 + name.len() + 4;
        written[data..data + 8].copy_from_slice(bytes);
        written[stated..stated + 8].copy_from_slice(&size.to_le_bytes());
        fs::write(&archive, &written).unwrap();
        let (DocumentFixture { mut document, .. }, _) = reading(&name);
        let mut opened = ZipArchive::new(fs::open(&archive).unwrap()).unwrap();
        let refused = unpack_within(
            None,
            &mut opened,
            &archive,
            &mut document,
            &JobProgress::default(),
        )
        .unwrap();
        assert!(!fs::exists(folder(&archive).join(digest(b"12345678"))));
        refused
    };
    let over = MAX_RESOURCE_BYTES + 1;
    assert!(matches!(
        refused(over, b"12345678").as_slice(),
        [RefusedEntry::TooLarge { name: refused, size }] if *refused == name && *size == over
    ));
    assert!(matches!(
        refused(9, b"12345678").as_slice(),
        [RefusedEntry::WrongLength { name: refused }] if *refused == name
    ));
    assert!(matches!(
        refused(8, b"12345679").as_slice(),
        [RefusedEntry::Read { name: refused, .. }] if *refused == name
    ));
}

/// What is not unpacked yet is held to the free space by the sizes its entries state, before any
/// of it is written: 4 + 6 bytes do not fit in 9 and fit in 10, and one there already counts for
/// nothing. Its paths name the place each would unpack to all the same.
#[test]
fn an_archive_larger_than_the_free_space_unpacks_nothing() {
    let dir = TempDir::new("darkroom-resources-space");
    let archive = dir.join("scene.darkroomz");
    let [first, second] =
        [b"four".as_slice(), b"sixsix"].map(|bytes| format!("resources/{}/a.fits", digest(bytes)));
    archive_of_entries(&archive, &[(&first, b"four"), (&second, b"sixsix")]);
    let mut fixture = DocumentFixture::default();
    let ghost = fixture.ghost_node_at(Vec2::ZERO);
    fixture.bind_ghost_node(ghost, ConstValue::FsPaths(vec![first, second]));
    let root = folder(&archive);
    let places =
        [b"four".as_slice(), b"sixsix"].map(|bytes| root.join(digest(bytes)).join("a.fits"));
    let unpacked = |free| {
        let mut document = fixture.document.clone();
        let mut opened = ZipArchive::new(fs::open(&archive).unwrap()).unwrap();
        let refused = unpack_within(
            free,
            &mut opened,
            &archive,
            &mut document,
            &JobProgress::default(),
        )
        .unwrap();
        let named: Vec<PathBuf> = document
            .paths()
            .map(|(_, path)| PathBuf::from(path))
            .collect();
        assert_eq!(named, places);
        refused
    };

    assert!(matches!(
        unpacked(Some(9)).as_slice(),
        [RefusedEntry::NoSpace { path, count: 2, size: 10, free: 9 }] if *path == root
    ));
    assert!(!fs::exists(&root));
    assert!(unpacked(Some(10)).is_empty());
    assert_eq!(fs::read(&places[0]).unwrap(), b"four");
    assert!(unpacked(Some(0)).is_empty(), "both are there");
    fs::remove_dir_all(&root).unwrap();
    assert!(unpacked(None).is_empty(), "no figure is no limit");
    assert_eq!(fs::read(&places[1]).unwrap(), b"sixsix");
}

/// An unpack told to stop after its first file writes no other and leaves no temporary: the file
/// that landed stays, so the next one writes the rest alone, and then nothing is left to unpack. An
/// entry the archive lacks is none to unpack.
#[test]
fn an_unpack_stops_between_two_files_and_the_next_takes_up_from_there() {
    let dir = TempDir::new("darkroom-resources-cancel");
    let archive = dir.join("scene.darkroomz");
    let [first, second, absent] = [b"first".as_slice(), b"second", b"absent"]
        .map(|bytes| format!("resources/{}/a.fits", digest(bytes)));
    archive_of_entries(&archive, &[(&first, b"first"), (&second, b"second")]);
    let mut fixture = DocumentFixture::default();
    let ghost = fixture.ghost_node_at(Vec2::ZERO);
    fixture.bind_ghost_node(ghost, ConstValue::FsPaths(vec![first, second, absent]));
    let mut opened = ZipArchive::new(fs::open(&archive).unwrap()).unwrap();
    let mut unpack = |progress: &JobProgress| {
        let mut document = fixture.document.clone();
        let refused = unpack(&mut opened, &archive, &mut document, progress);
        let left = needs_unpack(&opened, &archive, &fixture.document);
        let mut files: Vec<_> = fs::read_dir(folder(&archive))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort_unstable();
        (refused, left, files)
    };

    // The wake comes with the count, then with each file that is done.
    let cancel = Arc::new(OnceLock::<CancelToken>::new());
    let wakes = AtomicUsize::new(0);
    let progress = JobProgress::watched(Arc::new({
        let cancel = Arc::clone(&cancel);
        move || {
            if wakes.fetch_add(1, Ordering::Relaxed) == 1 {
                cancel.get().unwrap().cancel();
            }
        }
    }));
    cancel.set(progress.cancel.clone()).unwrap();
    let mut both = [digest(b"first"), digest(b"second")];
    both.sort_unstable();
    let (refused, left, files) = unpack(&progress);
    assert!(matches!(refused, Err(LoadCause::Cancelled)));
    assert!(left);
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(both.contains(&files[0]));

    let (refused, left, files) = unpack(&JobProgress::default());
    assert!(matches!(
        refused.unwrap().as_slice(),
        [RefusedEntry::Missing { .. }]
    ));
    assert!(!left);
    assert_eq!(files, both);
}

/// A file where the resources folder would go: nothing unpacks, yet a save keeps the bytes, in
/// place and as another archive, and the next open that can unpacks them.
#[test]
fn a_save_keeps_what_the_open_could_not_unpack() {
    let dir = TempDir::new("darkroom-resources-blocked");
    let source = dir.join("a.fits");
    fs::write(&source, b"good").unwrap();
    let source = source.to_str().unwrap();
    let (DocumentFixture { document, library }, port) = reading(source);
    let blocked = dir.join("blocked.darkroomz");
    let extra = BTreeSet::from([source.to_owned()]);
    save_bundling(&document, &library, &blocked, &extra).unwrap();
    fs::write(folder(&blocked), b"in the way").unwrap();

    let place = folder(&blocked).join(digest(b"good")).join("a.fits");
    let loaded = load(&blocked).unwrap();
    assert!(
        matches!(loaded.refused.as_slice(), [RefusedEntry::Write { path, .. }] if *path == place),
        "{:?}",
        loaded.refused
    );
    assert_eq!(Path::new(&path_of(&loaded.document.document, port)), place);

    let other = dir.join("other.darkroomz");
    for path in [&blocked, &other] {
        let report = save(&loaded.document.document, &library, path);
        assert_eq!(report.missing, []);
    }
    fs::remove_file(folder(&blocked)).unwrap();
    for path in [&blocked, &other] {
        let again = load(path).unwrap();
        assert!(again.refused.is_empty(), "{:?}", again.refused);
        assert_eq!(
            fs::read(path_of(&again.document.document, port)).unwrap(),
            b"good"
        );
        // The person deletes the folder while the project is open.
        fs::remove_dir_all(folder(path)).unwrap();
        save(&again.document.document, &library, path);
        let again = load(path).unwrap();
        assert_eq!(
            fs::read(path_of(&again.document.document, port)).unwrap(),
            b"good"
        );
    }
}

/// A bundled file no archive and no folder holds is reported, and its name is written as it was.
#[test]
fn a_file_held_nowhere_is_missing_and_keeps_its_name() {
    let dir = TempDir::new("darkroom-resources-missing");
    let path = dir.join("scene.darkroomz");
    let name = format!("resources/{}/c.fits", digest(b"absent"));
    let gone = folder(&path).join(digest(b"absent")).join("c.fits");
    let (DocumentFixture { document, library }, port) = reading(gone.to_str().unwrap());
    let report = save(&document, &library, &path);
    assert_eq!(report.missing, [ResourceName::parse(&name).unwrap()]);
    assert_eq!(
        report.missing_line("saved").as_deref(),
        Some("saved; 1 bundled file is missing: c.fits")
    );
    let decoded = decode(&path).unwrap();
    assert_eq!(path_of(&decoded.file.document.document, port), name);
}

/// An entry of the archive being replaced is copied as it lies: stored stays stored, which a
/// deflate from the disk would change, and an unpacked copy a person edited does not displace it.
/// With no archive left, the edited file is refused rather than bundled under a digest it lost.
#[test]
fn an_entry_is_copied_from_its_archive_and_an_edited_copy_is_not_bundled() {
    let dir = TempDir::new("darkroom-resources-raw");
    let path = dir.join("scene.darkroomz");
    let name = format!("resources/{}/a.fits", digest(b"pixels"));
    let (DocumentFixture { document, library }, port) = reading(&name);
    let plain = dir.join("plain.darkroom");
    write_unchecked(&document, &plain);
    let mut zip = ZipWriter::new(fs::create(&path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, bytes) in [
        (DOCUMENT_ENTRY, fs::read(&plain).unwrap()),
        (&name, b"pixels".to_vec()),
    ] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();

    let loaded = load(&path).unwrap().document.document;
    let unpacked = path_of(&loaded, port);
    let mut permissions = fs::metadata(&unpacked).unwrap().permissions();
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "a test's own file, in a folder of its own"
    )]
    permissions.set_readonly(false);
    fs::set_permissions(&unpacked, permissions).unwrap();
    fs::write(&unpacked, b"edited").unwrap();

    save(&loaded, &library, &path);
    let mut archive = ZipArchive::new(fs::open(&path).unwrap()).unwrap();
    let mut entry = archive.by_name(&name).unwrap();
    assert_eq!(entry.compression(), CompressionMethod::Stored);
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"pixels");
    drop(entry);

    fs::remove_file(&path).unwrap();
    let other = dir.join("other.darkroomz");
    let target = SaveTarget::new(&other).unwrap();
    let error = document_file::save(&loaded, &library, target).unwrap_err();
    assert!(
        matches!(&error.cause, SaveCause::ResourceChanged { path } if *path == Path::new(&unpacked)),
        "{error:?}"
    );
    assert!(!fs::exists(&other));
}

/// An archive named as plain text opens as the archive it is, and a save in place keeps it one with
/// the file it bundles; a save to another plain name is text.
#[test]
fn a_misnamed_archive_stays_an_archive() {
    let dir = TempDir::new("darkroom-resources-misnamed");
    let source = dir.join("a.fits");
    fs::write(&source, b"pixels").unwrap();
    let source = source.to_str().unwrap().to_string();
    let (DocumentFixture { document, library }, port) = reading(&source);
    let archive = dir.join("scene.darkroomz");
    save_bundling(&document, &library, &archive, &BTreeSet::from([source])).unwrap();
    let misnamed = dir.join("scene.darkroom");
    fs::rename(&archive, &misnamed).unwrap();

    let mut open = OpenDocument::load(misnamed.clone(), &library).unwrap().open;
    fs::remove_dir_all(folder(&misnamed)).unwrap();
    let save = |open: &mut OpenDocument, path: &Path| {
        open.save_to(&library, path, SavedPaths::Relative, Overwrite::IfUnchanged)
            .unwrap()
    };
    assert!(save(&mut open, &misnamed).missing.is_empty());
    assert!(fs::read(&misnamed).unwrap().starts_with(b"PK"));
    let loaded = load(&misnamed).unwrap();
    assert!(loaded.refused.is_empty(), "{:?}", loaded.refused);
    let unpacked = path_of(&loaded.document.document, port);
    assert_eq!(fs::read(unpacked).unwrap(), b"pixels");

    let plain = dir.join("other.darkroom");
    save(&mut open, &plain);
    assert!(fs::read(&plain).unwrap().starts_with(b"("));
}

/// A picked file one byte over 4 GiB is refused before it is read, and one that is not there is
/// an error, as the person picked it.
#[test]
fn a_picked_file_that_cannot_be_bundled_is_an_error() {
    let dir = TempDir::new("darkroom-resources-large");
    let large = dir.join("large.fits");
    // Sparse where the file system has it.
    fs::create(&large).unwrap().set_len((1 << 32) + 1).unwrap();
    let export = dir.join("export.darkroomz");
    let bundling = |path: &Path| {
        let path = path.to_str().unwrap();
        let (DocumentFixture { document, library }, _) = reading(path);
        let extra = BTreeSet::from([path.to_owned()]);
        save_bundling(&document, &library, &export, &extra).unwrap_err()
    };
    assert!(matches!(
        bundling(&large).cause,
        SaveCause::ResourceTooLarge { path, size: 4_294_967_297 } if path == large
    ));
    let absent = dir.join("absent.fits");
    assert!(matches!(
        bundling(&absent).cause,
        SaveCause::Resource { path, source }
            if path == absent && source.kind() == ErrorKind::NotFound
    ));
    assert!(!fs::exists(&export));
}
