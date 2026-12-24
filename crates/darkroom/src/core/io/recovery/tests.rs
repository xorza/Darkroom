use std::path::Path;
use std::time::Duration;

use common::{TempDir, fs};

use crate::core::document::internals::DocumentFixture;
use crate::core::io::recovery::internals::leave_behind;
use crate::core::io::recovery::{INTERVAL, OpenedRecovery, Recovery, WRITE_POLL};
use crate::core::open_document::{Loaded, OpenDocument};

fn opened(folder: &Path) -> Recovery {
    let OpenedRecovery { recovery, left } = Recovery::open(folder).unwrap();
    assert!(left.is_empty(), "{left:?}");
    recovery
}

const fn at(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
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
        recovery.tick(&open, &library, at(5)),
        None,
        "nothing unsaved"
    );
    open.set_dirty(true);
    assert_eq!(recovery.tick(&open, &library, at(10)), Some(WRITE_POLL));
    recovery.finish_write();
    assert_eq!(recovery.tick(&open, &library, at(11)), None);
    let written = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    assert_eq!(recovery.tick(&open, &library, at(100)), None);
    assert!(!fs::exists(&file), "no edit since");

    open.touch_definition();
    assert_eq!(recovery.tick(&open, &library, at(100)), Some(WRITE_POLL));
    recovery.finish_write();
    open.touch_definition();
    assert_eq!(recovery.tick(&open, &library, at(101)), Some(at(29)));
    assert_eq!(recovery.tick(&open, &library, at(129)), Some(at(1)));
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(recovery.tick(&open, &library, at(130)), Some(WRITE_POLL));
    recovery.finish_write();
    assert_eq!(
        recovery.tick(&open, &library, at(131)),
        Some(at(29)),
        "the write failed, and waits its turn"
    );
    fs::remove_dir(&file).unwrap();
    assert_eq!(recovery.tick(&open, &library, at(160)), Some(WRITE_POLL));
    recovery.finish_write();
    assert_eq!(recovery.tick(&open, &library, at(161)), None);
    assert_eq!(fs::read(&file).unwrap(), written, "the same document");

    open.set_dirty(false);
    assert_eq!(recovery.tick(&open, &library, at(162)), None);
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
    live.tick(&open, &library, at(0));
    live.finish_write();
    assert!(fs::exists(live.file()));
    drop(opened(folder));
    let lost = live.file().to_path_buf();
    // Work neither saved nor discarded, as after a crash.
    drop(live);

    let OpenedRecovery { mut recovery, left } = Recovery::open(folder).unwrap();
    let [left] = left.try_into().expect("the one copy");
    assert_eq!(left.file_name(), Some("scene.darkroom"));
    drop(opened(folder));

    let Loaded { open: restored, .. } = OpenDocument::restored(recovery.restore(left), &library);
    assert_eq!(restored.document(), open.document());
    assert_eq!(restored.path(), open.path());
    assert!(restored.is_dirty());
    assert!(fs::exists(&lost), "until this session's own is written");
    // A write that fails keeps it too.
    let own = recovery.file().to_path_buf();
    fs::create_dir(&own).unwrap();
    recovery.tick(&restored, &library, at(0));
    recovery.finish_write();
    assert!(recovery.holds_restored());
    assert!(fs::exists(&lost));
    fs::remove_dir(&own).unwrap();
    assert_eq!(
        recovery.tick(&restored, &library, INTERVAL),
        Some(WRITE_POLL),
        "its turn"
    );
    recovery.finish_write();
    recovery.tick(&restored, &library, INTERVAL + at(1));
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

    let OpenedRecovery { recovery, left } = Recovery::open(folder).unwrap();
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
    let OpenedRecovery { left, .. } = Recovery::open(folder).unwrap();
    assert_eq!(left.len(), 9, "the newest is the broken one");
    assert!(fs::exists(&broken));
}
