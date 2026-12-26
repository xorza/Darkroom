use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use crate::TempDir;
use crate::fs::file_identity::{FileIdentity, epoch_offset_ns};

/// Hand-computed against the epoch: signed, so the two sides of it are ordered rather than
/// folded together, below the microsecond on both. 100 ns is the finest time every system holds:
/// Windows counts 100 ns ticks.
#[test]
fn epoch_offset_is_signed_nanoseconds() {
    for (time, expected) in [
        (UNIX_EPOCH, 0),
        (UNIX_EPOCH + Duration::from_secs(1), 1_000_000_000),
        (UNIX_EPOCH - Duration::from_secs(1), -1_000_000_000),
        (UNIX_EPOCH - Duration::from_nanos(100), -100),
    ] {
        assert_eq!(epoch_offset_ns(time), expected, "{time:?}");
    }
}

#[test]
fn identity_reads_length_and_mtime() {
    let dir = TempDir::new("file_identity");
    let path = dir.path().join("frame.fits");
    fs::write(&path, b"1234").unwrap();
    let identity = FileIdentity::of(&path).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(
        (identity.len, identity.mtime_ns),
        (4, epoch_offset_ns(modified))
    );

    fs::write(&path, b"12345").unwrap();
    assert_eq!(FileIdentity::of(&path).unwrap().len, 5);
    assert!(FileIdentity::of(&dir.path().join("missing")).is_err());
}

/// The layout a digest folds, byte by byte: the length and the mtime, then a `0` for a change time
/// not stated, 8 + 16 + 1 = 25 bytes, or a `1` and its 16 bytes, 41.
#[test]
fn write_to_folds_every_field_in_a_fixed_layout() {
    let mut identity = FileIdentity {
        len: 4,
        mtime_ns: -3,
        changed_ns: None,
    };
    let folded = |identity: &FileIdentity| {
        let mut bytes = Vec::new();
        identity.write_to(|part| bytes.extend_from_slice(part));
        bytes
    };
    let mut expected = Vec::new();
    expected.extend_from_slice(&4u64.to_le_bytes());
    expected.extend_from_slice(&(-3i128).to_le_bytes());
    expected.push(0);
    assert_eq!(expected.len(), 25);
    assert_eq!(folded(&identity), expected);

    identity.changed_ns = Some(7);
    expected.pop();
    expected.push(1);
    expected.extend_from_slice(&7i128.to_le_bytes());
    assert_eq!(expected.len(), 41);
    assert_eq!(folded(&identity), expected);
}

/// Allow 20 ms between changes for clocks as coarse as the 15.6 ms Windows tick.
#[test]
fn a_rewrite_that_restores_the_mtime_moves_the_identity() {
    use std::fs::File;
    use std::path::Path;
    use std::thread;

    let dir = TempDir::new("file_identity_rewrite");
    let path = dir.path().join("frame.fits");
    fs::write(&path, b"1234").unwrap();
    let original = FileIdentity::of(&path).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    assert!(original.changed_ns.is_some());
    let settle = || thread::sleep(Duration::from_millis(20));
    let restore = |path: &Path| {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    };

    settle();
    fs::write(&path, b"5678").unwrap();
    restore(&path);
    let rewritten = FileIdentity::of(&path).unwrap();
    assert_eq!(
        (rewritten.len, rewritten.mtime_ns),
        (original.len, original.mtime_ns)
    );
    assert_ne!(rewritten.changed_ns, original.changed_ns);

    settle();
    let writable = fs::metadata(&path).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).unwrap();
    let chmodded = FileIdentity::of(&path).unwrap();
    assert_ne!(chmodded.changed_ns, rewritten.changed_ns);
    // Windows refuses to rename over a read-only file.
    fs::set_permissions(&path, writable).unwrap();

    settle();
    let replacement = dir.path().join("frame.tmp");
    fs::write(&replacement, b"5678").unwrap();
    restore(&replacement);
    fs::rename(&replacement, &path).unwrap();
    let replaced = FileIdentity::of(&path).unwrap();
    assert_eq!(
        (replaced.len, replaced.mtime_ns),
        (original.len, original.mtime_ns)
    );
    assert_ne!(replaced.changed_ns, chmodded.changed_ns);
}
