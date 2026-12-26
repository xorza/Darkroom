use std::io::{self, Write as _};
use std::path::{MAIN_SEPARATOR, MAIN_SEPARATOR_STR};
use std::time::Duration;
use std::{slice, thread};

use common::internals::non_unicode_name;
use common::{CancelToken, FileIdentity, FileSystem, TempDir, Unreadable, fs};

use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::exec::cache::digest::{Digest, DigestHasher, InputTag};
use crate::exec::cache::runtime_cache::RuntimeCache;
use crate::exec::cache::stamp_job::error::StampError;
use crate::exec::cache::stamp_job::{FsPathId, StampJob};
use crate::identity::FuncId;
use crate::internals::program::ProgramBuilder;

fn fingerprint_with(job: &mut StampJob, path: &str) -> Digest {
    let Ok(identity) = job.stamp(path, &CancelToken::never()) else {
        panic!("{path} has no determinate identity");
    };
    let mut hasher = DigestHasher::new();
    identity.hash(&mut hasher);
    hasher.finish()
}

fn fingerprint(path: &str) -> Digest {
    fingerprint_with(&mut StampJob::default(), path)
}

#[test]
fn directory_identity_tracks_entry_changes() {
    let dir = TempDir::new("dir");
    let path = dir.path().to_string_lossy().into_owned();

    // A directory that will not list is deliberately *not* handed a marker identity: it would be
    // stable, so the node would go on reusing a result while the contents it cannot see changed.
    // Skipped where no path can be made unreadable.
    let empty = fingerprint(&path);
    if let Some(locked) = Unreadable::new(dir.path()) {
        let unreadable = StampJob::default().stamp(&path, &CancelToken::never());
        drop(locked);
        assert!(
            matches!(&unreadable, Err(StampError::Io { path, .. }) if path == dir.path()),
            "an unlistable directory surfaces its error, naming it: {unreadable:?}",
        );
        assert_eq!(
            fingerprint(&path),
            empty,
            "and it stamps again once readable"
        );
    }

    fs::write(dir.join("a.fits"), b"one").unwrap();
    let base = fingerprint(&path);
    assert_eq!(fingerprint(&path), base);

    fs::write(dir.join("b.fits"), b"two").unwrap();
    let after_add = fingerprint(&path);
    assert_ne!(after_add, base);

    fs::write(dir.join("a.fits"), b"one-plus-more").unwrap();
    let after_edit = fingerprint(&path);
    assert_ne!(after_edit, after_add);

    fs::remove_file(dir.join("b.fits")).unwrap();
    assert_ne!(fingerprint(&path), after_edit);
}

/// A path that will not read must cost its own node's digest and nothing else: aborting on the
/// first failure would leave every path behind it unstamped.
#[test]
fn one_unreadable_path_does_not_cost_the_pass() {
    let dir = TempDir::new("survivors");
    let in_dir = |name: String| dir.join(name).to_string_lossy().into_owned();
    // The queue is a `HashSet`, so drain order is the hasher's, reseeded per process: one
    // readable path beside one failure would only catch an abort on runs that drew the failure
    // first. Twelve against three: an abort keeps every readable path only when all three
    // failures draw last, one arrangement of `C(15, 3)`.
    let present_paths = (0..12)
        .map(|i| {
            let path = in_dir(format!("present-{i}.bin"));
            fs::write(&path, b"x").unwrap();
            path
        })
        .collect::<Vec<_>>();
    let missing_paths = (0..3)
        .map(|i| in_dir(format!("missing-{i}.bin")))
        .collect::<Vec<_>>();
    let stamped_paths = |job: &StampJob| {
        let mut paths = job
            .stamped
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        paths.sort();
        paths
    };

    let mut job = StampJob::default();
    for path in present_paths.iter().chain(&missing_paths) {
        job.request(path.clone());
    }
    let resolved = job.run(&CancelToken::never());
    let Err(StampError::Io { path, source }) = &resolved else {
        panic!("a path that would not read is still reported: {resolved:?}");
    };
    assert!(
        missing_paths
            .iter()
            .any(|missing| path.as_os_str() == missing.as_str()),
        "the report names a path that would not read: {path:?}",
    );
    assert_eq!(source.kind(), io::ErrorKind::NotFound);
    let mut expected = present_paths.clone();
    expected.sort();
    assert_eq!(
        stamped_paths(&job),
        expected,
        "and every readable path still lands, wherever the failures fell",
    );
    // The pass drains as it walks, so nothing sits behind a failure.
    assert!(
        !job.is_queued(),
        "the pass drains whatever it reports, so nothing is left queued",
    );

    // Nothing records that a path was tried: it may read at the node's turn once an upstream
    // producer has written it.
    let written_late = in_dir("missing-0.bin".to_string());
    fs::write(&written_late, b"now here").unwrap();
    let mut job = StampJob::default();
    job.request(written_late.clone());
    assert!(
        job.run(&CancelToken::never()).is_ok(),
        "a failure is reported, not remembered",
    );
    assert_eq!(stamped_paths(&job), slice::from_ref(&written_late));

    // Cancellation still stops the walk where it stands, rather than raising once per path.
    let mut job = StampJob::default();
    for path in &present_paths {
        job.request(path.clone());
    }
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(
        matches!(job.run(&cancel), Err(StampError::Cancelled)),
        "a cancelled pass reports the cancellation",
    );
    assert!(
        job.stamped.is_empty(),
        "and identifies nothing after it is raised",
    );
}

/// A directory's identity covers the whole subtree: stamping one level deep would let everything
/// below change under a fingerprint that never moved.
#[test]
fn directory_identity_tracks_nested_changes() {
    let dir = TempDir::new("nested");
    let path = dir.path().to_string_lossy().into_owned();
    let sub = dir.join("sub");
    fs::create_dir_all(sub.join("deeper")).unwrap();
    fs::write(sub.join("file.bin"), b"one").unwrap();
    let base = fingerprint(&path);
    assert_eq!(fingerprint(&path), base, "a still tree stamps stably");

    // A nested edit that does not touch any immediate child of the root.
    fs::write(sub.join("file.bin"), b"one-plus").unwrap();
    let after_nested_edit = fingerprint(&path);
    assert_ne!(after_nested_edit, base, "nested edit must move the root");

    // Depth is not special-cased: the deepest level counts too.
    fs::write(sub.join("deeper").join("leaf.bin"), b"x").unwrap();
    let after_deep_add = fingerprint(&path);
    assert_ne!(after_deep_add, after_nested_edit);

    // Only files are folded, so an empty directory is an absence.
    fs::create_dir(sub.join("deeper").join("empty")).unwrap();
    assert_eq!(
        fingerprint(&path),
        after_deep_add,
        "an empty directory is not part of the identity"
    );
    // ...and stops being one the moment it holds something.
    fs::write(sub.join("deeper").join("empty").join("c.bin"), b"c").unwrap();
    assert_ne!(fingerprint(&path), after_deep_add);
}

/// A link to a file is that file, so an edit behind it moves the directory; a link to a directory
/// is a leaf, so the walk ends; and one whose target is gone still stamps. Skipped where the system
/// makes no link.
#[test]
fn directory_identity_follows_a_link_to_a_file() {
    let outside = TempDir::new("link-target");
    let dir = TempDir::new("links");
    if !FileSystem::symlinks_allowed(dir.path()) {
        return;
    }
    let path = dir.path().to_string_lossy().into_owned();
    let target = outside.join("frame.bin");
    fs::write(&target, b"1").unwrap();
    fs::symlink(&target, dir.join("a")).unwrap();

    let one_byte = fingerprint(&path);
    assert_eq!(fingerprint(&path), one_byte);
    fs::write(&target, b"123").unwrap();
    let three_bytes = fingerprint(&path);
    assert_ne!(three_bytes, one_byte);

    fs::symlink_dir(dir.path(), dir.join("loop")).unwrap();
    let with_loop = fingerprint(&path);
    assert_ne!(with_loop, three_bytes);
    assert_eq!(fingerprint(&path), with_loop);

    fs::remove_file(&target).unwrap();
    assert_ne!(fingerprint(&path), with_loop);
}

/// A walk must leave nothing of itself behind: a stale entry would fold into the next
/// directory's identity.
#[test]
fn a_reused_stamper_stamps_like_a_fresh_one() {
    let dir = TempDir::new("reuse");
    let deep = dir.join("deep");
    let shallow = dir.join("shallow");
    fs::create_dir_all(deep.join("nested")).unwrap();
    fs::create_dir(&shallow).unwrap();
    fs::write(deep.join("nested").join("a.bin"), b"one").unwrap();
    fs::write(shallow.join("b.bin"), b"two").unwrap();
    let deep_path = deep.to_string_lossy().into_owned();
    let shallow_path = shallow.to_string_lossy().into_owned();

    let mut job = StampJob::default();
    let expected = fingerprint_with(&mut job, &shallow_path);
    // The buffer is retained, which is what makes a leak possible. `deep` holds one file,
    // `nested/a.bin`; `nested` itself is not listed.
    fingerprint_with(&mut job, &deep_path);
    assert_eq!(job.files.len(), 1, "the walked files are retained");
    assert_eq!(
        job.names,
        format!("nested{MAIN_SEPARATOR}a.bin").as_bytes(),
        "a file's relative path, joined as `Path::join` joins it"
    );

    assert_eq!(
        fingerprint_with(&mut job, &shallow_path),
        expected,
        "a reused job must fold only the tree it was handed",
    );
    assert_eq!(
        fingerprint_with(&mut job, &shallow_path),
        fingerprint(&shallow_path),
        "and agree with a job that never walked anything else",
    );
}

/// Entry names are folded as raw bytes. `to_string_lossy` collapses every non-UTF-8 name onto one
/// replacement string, a rename a pure node's cache key could not see.
#[test]
fn directory_identity_separates_non_utf8_names() {
    let dir = TempDir::new("bytes");
    let path = dir.path().to_string_lossy().into_owned();
    // Both lossy-convert to the same U+FFFD replacement character.
    let first = dir.join(non_unicode_name(0));
    let second = dir.join(non_unicode_name(1));

    // APFS refuses a non-UTF-8 name (`EILSEQ`), so on macOS the input cannot be created.
    if fs::write(&first, b"same").is_err() {
        return;
    }
    let with_first = fingerprint(&path);
    fs::rename(&first, &second).unwrap();
    // Same length, and the rename preserves mtime, so only the *name* moved.
    assert_ne!(
        fingerprint(&path),
        with_first,
        "a rename between two non-UTF-8 names must move the fingerprint",
    );
}

/// A file identity folds every field `common::FileIdentity` states: identities differing in one
/// field alone (an mtime before, at or after the epoch, a change time) digest apart.
#[test]
fn file_identity_folds_every_field() {
    let base = FileIdentity {
        len: 4,
        mtime_ns: 0,
        changed_ns: None,
    };
    let digest_of = |file: FileIdentity| {
        let mut hasher = DigestHasher::new();
        FsPathId::File(file).hash(&mut hasher);
        hasher.finish()
    };

    // The file-path tag, then `write_to`'s layout: len (u64 LE), mtime (i128 LE), and a 0 byte
    // for the change time the system did not state.
    let layout = [
        vec![InputTag::FilePath as u8],
        4u64.to_le_bytes().to_vec(),
        0i128.to_le_bytes().to_vec(),
        vec![0],
    ]
    .concat();
    assert_eq!(digest_of(base).0, *blake3::hash(&layout).as_bytes());

    let all = [
        ("epoch", digest_of(base)),
        (
            "1s before epoch",
            digest_of(FileIdentity {
                mtime_ns: -1_000_000_000,
                ..base
            }),
        ),
        (
            "2s before epoch",
            digest_of(FileIdentity {
                mtime_ns: -2_000_000_000,
                ..base
            }),
        ),
        (
            "1s after epoch",
            digest_of(FileIdentity {
                mtime_ns: 1_000_000_000,
                ..base
            }),
        ),
        (
            "change time",
            digest_of(FileIdentity {
                changed_ns: Some(0),
                ..base
            }),
        ),
    ];
    for (i, (left_name, left)) in all.iter().enumerate() {
        for (right_name, right) in &all[i + 1..] {
            assert_ne!(left, right, "{left_name} must not alias {right_name}");
        }
    }
}

/// A same-length edit whose modification time is put back moves the identity of the file, of a
/// folder that holds it, and of a folder that links to it, on every system. 20 ms outlast a clock
/// as coarse as the 15.6 ms Windows tick.
#[test]
fn an_edit_that_restores_the_mtime_moves_the_identity() {
    let dir = TempDir::new("restored-mtime");
    let links = TempDir::new("restored-mtime-links");
    let file = dir.join("frame.bin");
    fs::write(&file, b"aaaa").unwrap();
    let modified = fs::metadata(&file).unwrap().modified().unwrap();
    let mut paths = vec![file.as_path(), dir.path()];
    if FileSystem::symlinks_allowed(links.path()) {
        fs::symlink(&file, links.join("frame")).unwrap();
        paths.push(links.path());
    }
    let identities = || -> Vec<Digest> {
        paths
            .iter()
            .map(|path| fingerprint(&path.to_string_lossy()))
            .collect()
    };
    let before = identities();
    assert_eq!(identities(), before);

    thread::sleep(Duration::from_millis(20));
    let mut edit = fs::create(&file).unwrap();
    edit.write_all(b"bbbb").unwrap();
    edit.set_modified(modified).unwrap();
    drop(edit);
    for ((path, before), after) in paths.iter().zip(before).zip(identities()) {
        assert_ne!(after, before, "{}", path.display());
    }
}

/// Two content-cacheable nodes of one func, each declaring the same const path: their digests
/// agree within a run and move between them.
#[tokio::test]
async fn same_path_uses_one_identity_until_the_next_run() {
    let dir = TempDir::new("snapshot");
    let file = dir.join("data.bin");
    fs::write(&file, b"x").unwrap();
    let path = ConstValue::FsPath(file.to_string_lossy().into_owned());

    let mut prog = ProgramBuilder::default();
    let shared_func = FuncId::from_u128(10);
    let const_path_node = |prog: &mut ProgramBuilder| {
        prog.node()
            .pure()
            .func(shared_func)
            .const_input(path.clone())
            .output_types([DataType::Int])
            .add()
    };
    let first = const_path_node(&mut prog);
    let second = const_path_node(&mut prog);
    let schedule = prog.planned();
    let program = prog.program();

    let mut cache = RuntimeCache::default();
    cache.install_for_test(program);

    cache
        .prepare(program, schedule.executing(), CancelToken::never())
        .await;
    cache.stamp_digest(program, &schedule, first.node_idx);

    fs::write(&file, b"longer").unwrap();
    cache.stamp_digest(program, &schedule, second.node_idx);
    assert_eq!(
        cache[first.node_idx].stamp(),
        cache[second.node_idx].stamp(),
        "both consumers fold the run's one coherent resource identity"
    );

    let first_run = cache[first.node_idx].stamp();
    // A key only the memo has: a copy of the path would be the path's length.
    let path_text = file.to_string_lossy().into_owned();
    cache.widen_path_key(&path_text, 4096);
    cache
        .prepare(program, schedule.executing(), CancelToken::never())
        .await;
    cache.stamp_digest(program, &schedule, first.node_idx);
    assert_ne!(
        cache[first.node_idx].stamp(),
        first_run,
        "the next run refreshes resource identity"
    );
    assert!(
        cache.path_key(&path_text).unwrap().capacity() >= 4096,
        "and identifies the path under the key the last run held"
    );
}

/// The files are folded by name, whatever order the file system lists them in: one of 9! = 362 880
/// orders would come sorted by itself.
#[test]
fn a_folder_is_folded_in_name_order() {
    let dir = TempDir::new("name-order");
    fs::create_dir(dir.join("sub")).unwrap();
    for name in ["h", "c", "f", "a", "e", "b", "g", "d", "sub/d"] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    let mut job = StampJob::default();
    job.stamp_dir(dir.path(), &CancelToken::never()).unwrap();
    let names: Vec<&[u8]> = job
        .files
        .iter()
        .map(|file| &job.names[file.name.clone()])
        .collect();
    let nested = format!("sub{MAIN_SEPARATOR_STR}d");
    assert_eq!(
        names,
        ["a", "b", "c", "d", "e", "f", "g", "h", &nested].map(str::as_bytes)
    );
}
