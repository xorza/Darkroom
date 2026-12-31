use std::fs;
use std::fs::File;
use std::io;
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::sync::Barrier;
use std::thread;
use std::time::{Duration, SystemTime};

use crate::fs::{
    AtomicFile, PublicationMode, is_stale_temporary, publish, publish_bytes, rename_dir, symlink,
    symlink_dir, temporary_destination,
};
use crate::{FileSystem, TempDir};
use crate::{internals, platform};

#[test]
fn publication_replaces_complete_files_and_cleans_up_failures() {
    let dir = TempDir::new("common-publication");
    let path = dir.join("state.bin");
    fs::write(&path, b"previous").unwrap();

    let uncommon = platform::test_internals::set_uncommon_permissions(&path);

    // A handle open on the destination does not refuse the replace, and still reads the file it
    // opened. Windows' `MoveFileExW` refuses here, so this reaches the POSIX rename.
    let held = File::open(&path).unwrap();
    publish_bytes(&path, b"durable", PublicationMode::Durable).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"durable");
    assert_eq!(io::read_to_string(held).unwrap(), "previous");

    if let Some(uncommon) = uncommon {
        assert_eq!(fs::metadata(&path).unwrap().permissions(), uncommon);
    }

    let error = publish(&path, PublicationMode::Cache, |file| {
        file.write_all(b"incomplete")?;
        Err(io::Error::other("injected write failure"))
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(
        fs::read(&path).unwrap(),
        b"durable",
        "a failed write preserves the prior complete file"
    );
    assert!(
        internals::publication_temp_files(&path).is_empty(),
        "failed writes do not leave sibling temporary files"
    );

    let dir_target = dir.join("nonempty-directory");
    fs::create_dir_all(&dir_target).unwrap();
    fs::write(dir_target.join("keep"), b"old").unwrap();
    assert!(
        publish_bytes(&dir_target, b"new", PublicationMode::Cache).is_err(),
        "a file cannot replace a nonempty directory"
    );
    assert_eq!(fs::read(dir_target.join("keep")).unwrap(), b"old");
    assert!(
        internals::publication_temp_files(&dir_target).is_empty(),
        "failed replacement does not leave a sibling temporary file"
    );

    let missing_parent = dir.join("missing-parent");
    let missing_target = missing_parent.join("state.bin");
    let error = publish_bytes(&missing_target, b"new", PublicationMode::Durable).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(
        !missing_parent.exists(),
        "publication does not silently create a missing destination directory"
    );

    let seek_target = dir.join("seek.bin");
    let mut file = AtomicFile::new(&seek_target, PublicationMode::Cache).unwrap();
    file.write_all(b"header____body").unwrap();
    assert_eq!(file.seek(SeekFrom::Start(6)).unwrap(), 6);
    file.write_all(b"data").unwrap();
    file.commit().unwrap();
    assert_eq!(fs::read(seek_target).unwrap(), b"headerdatabody");
}

/// A renamed folder takes a free name with all it holds, and neither a file's place nor that of a
/// folder that holds something: both stay as they were, and so does the folder.
#[test]
fn a_renamed_folder_takes_the_place_of_nothing() {
    let dir = TempDir::new("common-rename-dir");
    let from = dir.join("from");
    fs::create_dir(&from).unwrap();
    fs::write(from.join("held"), b"held").unwrap();

    let file = dir.join("file");
    fs::write(&file, b"a file").unwrap();
    let full = dir.join("full");
    fs::create_dir(&full).unwrap();
    fs::write(full.join("kept"), b"kept").unwrap();
    for taken in [&file, &full] {
        assert!(rename_dir(&from, taken).is_err(), "{}", taken.display());
        assert_eq!(fs::read(from.join("held")).unwrap(), b"held");
    }
    assert_eq!(fs::read(&file).unwrap(), b"a file");
    assert_eq!(fs::read(full.join("kept")).unwrap(), b"kept");
    assert!(!full.join("held").exists());

    let free = dir.join("free");
    rename_dir(&from, &free).unwrap();
    assert_eq!(fs::read(free.join("held")).unwrap(), b"held");
    assert!(!from.exists());
}

#[test]
fn two_phase_publication_commits_or_cleans_up() {
    let dir = TempDir::new("common-publication");
    let path = dir.join("two-phase.bin");
    fs::write(&path, b"previous").unwrap();

    let mut file = AtomicFile::new(&path, PublicationMode::Cache).unwrap();
    file.write_all(b"complete").unwrap();
    file.commit().unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"complete");
    assert!(internals::publication_temp_files(&path).is_empty());

    let mut file = AtomicFile::new(&path, PublicationMode::Cache).unwrap();
    file.write_all(b"incomplete").unwrap();
    let temporaries = internals::publication_temp_files(&path);
    assert_eq!(temporaries.len(), 1);
    let temporary = temporaries[0].file_name().unwrap().to_str().unwrap();
    assert_eq!(temporary_destination(temporary), Some("two-phase.bin"));
    drop(file);
    assert_eq!(fs::read(&path).unwrap(), b"complete");
    assert!(internals::publication_temp_files(&path).is_empty());

    // Sealed, the file is whole beside its destination, which stands until the replace.
    let mut file = AtomicFile::new(&path, PublicationMode::Durable).unwrap();
    file.write_all(b"sealed").unwrap();
    let sealed = file.seal().unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"complete");
    let temporaries = internals::publication_temp_files(&path);
    assert_eq!(temporaries.len(), 1);
    assert_eq!(fs::read(&temporaries[0]).unwrap(), b"sealed");
    sealed.replace().unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"sealed");
    assert!(internals::publication_temp_files(&path).is_empty());

    let mut file = AtomicFile::new(&path, PublicationMode::Durable).unwrap();
    file.write_all(b"dropped").unwrap();
    drop(file.seal().unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"sealed");
    assert!(internals::publication_temp_files(&path).is_empty());

    // Under another name, in another folder, and nothing at the one it was made for.
    let named = dir.join("named");
    fs::create_dir(&named).unwrap();
    let first = dir.join("unnamed");
    let mut file = AtomicFile::new(&first, PublicationMode::Durable).unwrap();
    file.write_all(b"content").unwrap();
    file.commit_as(named.join("content.bin")).unwrap();
    assert_eq!(fs::read(named.join("content.bin")).unwrap(), b"content");
    assert!(!first.exists());
    assert!(internals::publication_temp_files(&first).is_empty());
}

/// A durable publication keeps what the file held beside its bytes, an attribute and the creation
/// time, where the system holds them, and not its modification time.
#[test]
fn a_durable_publication_keeps_what_a_file_holds_beside_its_bytes() {
    let dir = TempDir::new("common-publication-metadata");
    let path = dir.join("state.bin");
    let after_epoch = |secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
    let (created, modified) = (after_epoch(1_000_000_000), after_epoch(1_100_000_000));
    fs::write(&path, b"old").unwrap();
    internals::open_write(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let name = c"user.darkroom-test";
    let has_created = platform::test_internals::set_created(&path, created);
    let has_attribute = platform::test_internals::set_attribute(&path, name, b"red");

    publish_bytes(&path, b"new", PublicationMode::Durable).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    let metadata = fs::metadata(&path).unwrap();
    if has_created {
        assert_eq!(metadata.created().unwrap(), created);
    }
    if has_attribute {
        assert_eq!(platform::test_internals::attribute(&path, name), b"red");
    }
    assert!(metadata.modified().unwrap() > modified);
}

/// A temporary written over a day ago is one a killed process left; one written just under a day
/// ago may be a write in progress; a file of any other name is none, whatever its age.
#[test]
fn a_temporary_is_stale_after_a_day() {
    let dir = TempDir::new("common-stale");
    let now = SystemTime::now();
    let day = Duration::from_hours(24);
    let second = Duration::from_secs(1);
    let rows = [
        ("a.bin.1.0.tmp", day + second, true),
        ("a.bin.1.1.tmp", day - second, false),
        ("notes.tmp", 2 * day, false),
        ("a.bin", 2 * day, false),
    ];
    for (name, age, _) in rows {
        let path = dir.join(name);
        fs::write(&path, b"x").unwrap();
        internals::open_write(&path)
            .unwrap()
            .set_modified(now - age)
            .unwrap();
    }
    let mut stale: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| is_stale_temporary(entry, now))
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    stale.sort_unstable();
    let expected: Vec<_> = rows
        .iter()
        .filter(|(_, _, stale)| *stale)
        .map(|(name, _, _)| *name)
        .collect();
    assert_eq!(stale, expected);
}

/// A temporary's name gives its destination back; a name of any other shape gives none.
#[test]
fn a_temporary_names_its_destination() {
    assert_eq!(temporary_destination("blob.12.0.tmp"), Some("blob"));
    assert_eq!(temporary_destination("a.b.12.0.tmp"), Some("a.b"));
    for name in [
        "blob",
        "blob.tmp",
        "blob.12.tmp",
        "blob.x.0.tmp",
        "blob.12.0.bak",
        ".12.0.tmp",
    ] {
        assert_eq!(temporary_destination(name), None, "{name}");
    }
}

#[test]
fn concurrent_publications_never_interleave() {
    let dir = TempDir::new("common-publication");
    let path = dir.join("concurrent.bin");
    let payloads = (0..8)
        .map(|value| vec![b'0' + value; 32 * 1024])
        .collect::<Vec<_>>();
    let barrier = Barrier::new(payloads.len());
    thread::scope(|scope| {
        for payload in &payloads {
            let (path, barrier) = (&path, &barrier);
            scope.spawn(move || {
                barrier.wait();
                publish_bytes(path, payload, PublicationMode::Cache).unwrap();
            });
        }
    });

    let published = fs::read(&path).unwrap();
    assert!(
        payloads.contains(&published),
        "the final file is exactly one writer's complete payload"
    );
    assert!(internals::publication_temp_files(&path).is_empty());
}

/// A folder link opens as the folder it names, and reads as a link itself; a file link opens as
/// its file. Both need the right to make links, which Windows grants only in Developer Mode or to
/// an elevated process.
#[test]
fn a_folder_link_opens_as_its_folder_and_a_file_link_as_its_file() {
    let dir = TempDir::new("common-links");
    if !FileSystem::symlinks_allowed(dir.path()) {
        return;
    }
    let folder = dir.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("inside.txt"), b"x").unwrap();
    symlink_dir(&folder, dir.join("folder-link")).unwrap();
    symlink(folder.join("inside.txt"), dir.join("file-link")).unwrap();

    let linked = dir.join("folder-link");
    assert!(fs::metadata(&linked).unwrap().is_dir());
    assert!(
        fs::symlink_metadata(&linked)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(linked.join("inside.txt")).unwrap(), b"x");
    assert_eq!(fs::read(dir.join("file-link")).unwrap(), b"x");
}

/// Two durable publications over a link write the file it names, made or not yet, through a
/// relative link; two links that name each other name no file and stay as they are.
#[test]
fn a_publication_writes_the_file_a_link_names() {
    let dir = TempDir::new("common-publication-link");
    if !FileSystem::symlinks_allowed(dir.path()) {
        return;
    }
    let is_link = |path: &Path| fs::symlink_metadata(path).unwrap().is_symlink();
    let names = |folder: &Path| {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_unstable();
        names
    };
    let real = dir.join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("state.bin"), b"old").unwrap();
    for (link, target) in [("link.bin", "state.bin"), ("dangling.bin", "new.bin")] {
        let link = dir.join(link);
        symlink(Path::new("real").join(target), &link).unwrap();
        publish_bytes(&link, b"new", PublicationMode::Durable).unwrap();
        assert!(is_link(&link), "{target}");
        assert_eq!(fs::read(real.join(target)).unwrap(), b"new", "{target}");
    }
    assert_eq!(names(&real), ["new.bin", "state.bin"]);

    let (a, b) = (dir.join("a.bin"), dir.join("b.bin"));
    symlink("b.bin", &a).unwrap();
    symlink("a.bin", &b).unwrap();
    let error = publish_bytes(&a, b"new", PublicationMode::Durable).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(is_link(&a));
    assert!(is_link(&b));
    assert_eq!(
        names(dir.path()),
        ["a.bin", "b.bin", "dangling.bin", "link.bin", "real"]
    );
}

/// The longest names a system takes, 255 one-byte letters and 85 three-byte ones, leave no room
/// for the temporary's suffix and publish all the same.
#[test]
fn a_name_as_long_as_a_system_takes_publishes() {
    let dir = TempDir::new("common-publication-long");
    for name in ["n".repeat(255), "\u{6c49}".repeat(85)] {
        assert_eq!(name.len(), 255);
        let path = dir.join(&name);
        publish_bytes(&path, name.as_bytes(), PublicationMode::Cache).unwrap();
        assert_eq!(fs::read(&path).unwrap(), name.as_bytes());
        fs::remove_file(&path).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0, "{name}");
    }
}
