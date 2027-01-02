use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use common::{CancelToken, TempDir, fs};

use crate::core::document_file::job_progress::JobProgress;
use crate::core::document_file::resources::MAX_RESOURCE_BYTES;
use crate::core::document_file::resources::pack::{PackError, copy_all, copy_in};
use crate::core::document_file::resources::staged::Staging;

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

/// A file gone since it was listed stops the pack by its path, and a folder that cannot be made by
/// the folder's.
#[test]
fn a_pack_names_what_it_could_not_read_or_write() {
    let dir = TempDir::new("darkroom-pack-fails");
    let source = dir.join("a.png");
    let taken = dir.join("taken");
    fs::write(&source, b"aaaa").unwrap();
    fs::write(&taken, b"a file").unwrap();
    let gone = dir.join("gone.png");
    let cancel = CancelToken::default();
    assert!(matches!(
        copy_in(&gone, &Staging::new(&dir.join("resources")), &cancel),
        Err(PackError::Read { path, source }) if path == gone && source.kind() == ErrorKind::NotFound
    ));
    let root = taken.join("resources");
    assert!(matches!(
        copy_in(&source, &Staging::new(&root), &cancel),
        Err(PackError::Write { path, .. }) if path == root
    ));
}

/// A file that is not there, a folder and a file one byte over the limit are left out and named, in
/// the order of their paths, and the file among them is copied.
#[test]
fn a_pack_names_each_file_it_leaves_out() {
    let dir = TempDir::new("darkroom-pack-left-out");
    let [folder, gone, good, large] = ["a_folder", "b_gone.png", "c_good.png", "d_large.fits"]
        .map(|name| dir.join(name).to_str().unwrap().to_owned());
    fs::create_dir(&folder).unwrap();
    fs::write(&good, b"good").unwrap();
    // Sparse where the file system has it.
    let file = fs::create(&large).unwrap();
    file.set_len(MAX_RESOURCE_BYTES + 1).unwrap();
    let root = dir.join("doc.darkroom-resources");
    let pack = |sources: &[&String]| {
        let sources = sources.iter().copied().cloned().collect();
        copy_all(&sources, &root, &JobProgress::default()).unwrap()
    };

    let packed = pack(&[&folder, &gone, &good, &large]);
    let copied: Vec<&String> = packed.copies.keys().collect();
    assert_eq!(copied, [&good]);
    let lines: Vec<String> = packed.left_out.iter().map(ToString::to_string).collect();
    assert_eq!(
        lines,
        [
            format!("{folder} is not a file"),
            format!("{gone} is missing"),
            format!("{large} is over 4 GiB"),
        ]
    );
    assert_eq!(
        packed.left_out_line(),
        Some(format!(
            "3 files were not packed, the first: {folder} is not a file"
        ))
    );
    assert_eq!(
        pack(&[&gone]).left_out_line(),
        Some(format!("1 file was not packed: {gone} is missing"))
    );
    assert_eq!(pack(&[&good]).left_out_line(), None);
}
