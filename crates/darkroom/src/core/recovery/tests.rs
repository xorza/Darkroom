use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{FileLock, TempDir, fs};
use scenarium::Library;

use crate::core::document::internals::DocumentFixture;
use crate::core::document_file::error::{DocumentSaveError, SaveCause};
use crate::core::off_frame::OffFrame;
use crate::core::open_document::{LoadedDocument, OpenDocument};
use crate::core::recovery::recovery_file::RecoveryFile;
use crate::core::recovery::test_internals::leave_behind;
use crate::core::recovery::{FOLDER_LOCK, INTERVAL, OpenedRecovery, Recovery, UnreadCopyError};
use crate::core::wake;
use crate::core::wake::internals::noop;

fn opened(folder: &Path) -> Recovery {
    let OpenedRecovery { recovery, left, .. } = Recovery::open(folder, noop()).unwrap();
    assert!(left.is_empty(), "{left:?}");
    recovery
}

const fn at(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

/// Tick `recovery` over `open`, and how long until the next has something to do.
fn tick(
    recovery: &mut Recovery,
    open: &OpenDocument,
    library: &Library,
    now: Duration,
) -> Option<Duration> {
    let _ = recovery.tick(open, library, now);
    recovery.due(open, now)
}

/// The first unsaved edit is written at once, the next 30 s after that write and not at 29, and
/// no edit writes nothing. A write that failed is tried again, and a saved document leaves no copy.
#[test]
fn an_edit_is_written_within_the_interval_and_a_save_removes_it() {
    let dir = TempDir::new("darkroom-recovery-interval");
    let folder = dir.join("made").join("recovery");
    let DocumentFixture { document, library } = DocumentFixture::sample();
    let mut recovery = opened(&folder);
    let file = recovery.file().to_path_buf();
    let mut open = OpenDocument::over(document);
    assert_eq!(INTERVAL, at(30));

    assert_eq!(
        tick(&mut recovery, &open, &library, at(5)),
        None,
        "nothing unsaved"
    );
    open.set_dirty(true);
    assert_eq!(tick(&mut recovery, &open, &library, at(10)), None);
    recovery.finish_write();
    assert_eq!(tick(&mut recovery, &open, &library, at(11)), None);
    let written = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    assert_eq!(tick(&mut recovery, &open, &library, at(100)), None);
    assert!(!fs::exists(&file), "no edit since");

    open.touch_definition();
    assert_eq!(tick(&mut recovery, &open, &library, at(100)), None);
    recovery.finish_write();
    open.touch_definition();
    assert_eq!(tick(&mut recovery, &open, &library, at(101)), Some(at(29)));
    assert_eq!(tick(&mut recovery, &open, &library, at(129)), Some(at(1)));
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(tick(&mut recovery, &open, &library, at(130)), None);
    recovery.finish_write();
    assert_eq!(
        tick(&mut recovery, &open, &library, at(131)),
        Some(at(29)),
        "the write failed, and waits its turn"
    );
    fs::remove_dir(&file).unwrap();
    assert_eq!(tick(&mut recovery, &open, &library, at(160)), None);
    recovery.finish_write();
    assert_eq!(tick(&mut recovery, &open, &library, at(161)), None);
    assert_eq!(fs::read(&file).unwrap(), written, "the same document");

    open.set_dirty(false);
    assert_eq!(tick(&mut recovery, &open, &library, at(162)), None);
    assert!(!fs::exists(&file));
    drop(recovery);
    assert_eq!(
        fs::read_dir(&folder).unwrap().count(),
        1,
        "the folder's lock"
    );
}

/// A copy is offered once its session is gone and to one launch at a time, and what it restores is
/// the document, unsaved, under its path.
#[test]
fn a_copy_is_offered_to_one_launch_and_restores_the_document() {
    let dir = TempDir::new("darkroom-recovery-offer");
    let folder = dir.path();
    let DocumentFixture { document, library } = DocumentFixture::sample();
    let mut open = OpenDocument::over(document);
    open.set_path(dir.join("scene.darkroom"));
    open.set_dirty(true);

    let mut live = opened(folder);
    let _ = live.tick(&open, &library, at(0));
    live.finish_write();
    assert!(fs::exists(live.file()));
    drop(opened(folder));
    let lost = live.file().to_path_buf();
    // Work neither saved nor discarded, as after a crash.
    drop(live);

    let OpenedRecovery {
        mut recovery, left, ..
    } = Recovery::open(folder, noop()).unwrap();
    let [left] = left.try_into().expect("the one copy");
    assert_eq!(left.file_name(), Some("scene.darkroom"));
    drop(opened(folder));

    let RecoveryFile {
        on_disk,
        manifest,
        document,
    } = recovery.restore(left);
    let LoadedDocument { open: restored, .. } =
        OpenDocument::restored(on_disk, document, &manifest, &library);
    assert_eq!(restored.document(), open.document());
    assert_eq!(restored.path(), open.path());
    assert!(restored.is_dirty());
    assert!(fs::exists(&lost), "until this session's own is written");
    // A write that fails keeps it too.
    let own = recovery.file().to_path_buf();
    fs::create_dir(&own).unwrap();
    let _ = recovery.tick(&restored, &library, at(0));
    recovery.finish_write();
    assert!(recovery.holds_restored());
    assert!(fs::exists(&lost));
    fs::remove_dir(&own).unwrap();
    assert_eq!(
        tick(&mut recovery, &restored, &library, INTERVAL),
        None,
        "its turn"
    );
    recovery.finish_write();
    let _ = recovery.tick(&restored, &library, INTERVAL + at(1));
    assert!(!fs::exists(&lost));
    assert!(fs::exists(recovery.file()));
}

/// Of eleven copies the oldest goes, one that does not load stays and is not offered, and what a
/// crash left with no copy is swept, while a file of another name is let be.
#[test]
fn the_ten_newest_copies_are_kept_and_a_broken_one_is_not_offered() {
    let dir = TempDir::new("darkroom-recovery-count");
    let folder = dir.path();
    let copies = || {
        fs::read_dir(folder)
            .unwrap()
            .filter(|entry| {
                let path = entry.as_ref().unwrap().path();
                path.extension().is_some_and(|extension| extension == "ron")
            })
            .count()
    };
    for age in 0..11 {
        let mut open = OpenDocument::default();
        open.set_path(dir.join(format!("{age}.darkroom")));
        open.set_dirty(true);
        leave_behind(folder, &open, at(1000 - age));
    }
    assert_eq!(copies(), 11);
    let id = "00000000-0000-4000-8000-000000000001";
    fs::write(dir.join(format!("{id}.lock")), b"").unwrap();
    fs::write(dir.join(format!("{id}.ron.12.3.tmp")), b"half").unwrap();
    fs::write(dir.join("notes.ron.12.3.tmp"), b"a person's").unwrap();

    let OpenedRecovery { recovery, left, .. } = Recovery::open(folder, noop()).unwrap();
    let names: Vec<_> = left.iter().map(|left| left.file_name().unwrap()).collect();
    assert_eq!(
        names,
        [
            "0.darkroom",
            "1.darkroom",
            "2.darkroom",
            "3.darkroom",
            "4.darkroom",
            "5.darkroom",
            "6.darkroom",
            "7.darkroom",
            "8.darkroom",
            "9.darkroom"
        ]
    );
    drop(left);
    drop(recovery);
    assert_eq!(copies(), 10);
    assert!(!fs::exists(dir.join(format!("{id}.lock"))));
    assert!(!fs::exists(dir.join(format!("{id}.ron.12.3.tmp"))));
    assert!(fs::exists(dir.join("notes.ron.12.3.tmp")));

    let broken = dir.join(format!("{id}.ron"));
    fs::write(&broken, b"no copy").unwrap();
    let OpenedRecovery { left, unread, .. } = Recovery::open(folder, noop()).unwrap();
    assert_eq!(left.len(), 9, "the newest is the broken one");
    let [unread] = unread.try_into().expect("the broken one");
    assert_eq!(unread.path, broken);
    assert!(matches!(unread.error, UnreadCopyError::Load(_)));
    assert!(fs::exists(&broken));
}

/// A session's file that does not claim, here a folder where its lock belongs, costs its own copy
/// alone: the good one beside it is offered. With the folder held by a launch that is stuck, none
/// is offered and none is lost, and the session still has a copy of its own.
#[test]
fn a_bad_file_or_a_stuck_launch_costs_no_other_copy() {
    let dir = TempDir::new("darkroom-recovery-stuck");
    let folder = dir.path();
    let mut open = OpenDocument::default();
    open.set_dirty(true);
    leave_behind(folder, &open, at(1000));
    let id = "00000000-0000-4000-8000-000000000001";
    fs::create_dir(folder.join(format!("{id}.lock"))).unwrap();

    let OpenedRecovery {
        recovery,
        left,
        unread,
    } = Recovery::open(folder, noop()).unwrap();
    let [left] = left.try_into().expect("the good copy");
    let good = left.copy.file.clone();
    let [unread] = unread.try_into().expect("the folder");
    assert_eq!(unread.path, folder.join(format!("{id}.ron")));
    assert!(matches!(unread.error, UnreadCopyError::Claim(_)));
    drop(left);
    drop(recovery);

    let stuck = FileLock::try_lock(folder.join(FOLDER_LOCK))
        .unwrap()
        .unwrap();
    let OpenedRecovery {
        mut recovery,
        left,
        unread,
    } = Recovery::open_within(folder, noop(), Duration::ZERO).unwrap();
    assert!(left.is_empty());
    assert!(unread.is_empty());
    assert!(fs::exists(&good));
    let _ = recovery.tick(&open, &Library::default(), at(0));
    recovery.finish_write();
    assert!(fs::exists(recovery.file()));
    drop(stuck);
}

/// The end of a write wakes the window, whose tick then says it failed: no frame looks for it in
/// between. A write that panics takes the session down where a tick takes it, and is let go where
/// the session ends.
#[test]
fn the_end_of_a_write_wakes_the_window() {
    // The bound is for a hang alone.
    let patience = at(10);
    let dir = TempDir::new("darkroom-recovery-wake");
    let (wake, woken) = wake::test_internals::channel();
    let OpenedRecovery { mut recovery, .. } =
        Recovery::open(dir.path(), Arc::clone(&wake)).unwrap();
    fs::create_dir(recovery.file()).unwrap();
    let mut open = OpenDocument::default();
    open.set_dirty(true);
    let library = Library::default();
    assert!(recovery.tick(&open, &library, at(0)).is_none());
    assert_eq!(recovery.due(&open, at(0)), None);
    woken.recv_timeout(patience).unwrap();
    assert!(matches!(
        recovery.tick(&open, &library, at(1)),
        Some(Err(DocumentSaveError {
            cause: SaveCause::Write(_),
            ..
        }))
    ));
    assert_eq!(recovery.due(&open, at(1)), Some(at(29)));

    recovery.writing = Some(OffFrame::spawn("recovery-write", wake, || {
        panic!("in the write")
    }));
    drop(recovery);
}
