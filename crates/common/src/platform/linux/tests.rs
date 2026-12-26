use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::TempDir;
use crate::fs::{PublicationMode, publish_bytes};
use crate::platform::linux::ACL;
use crate::platform::linux::internals::first_on_disk;
use crate::platform::linux::mount_table::MountTable;
use crate::platform::linux::test_internals::{attribute, set_attribute};
use crate::platform::linux::{memory_backed_in, size_in};
use crate::platform::{FileSystem, UserCache};

/// A directory on tmpfs or ramfs is memory-backed, one on ext4 is not, and a directory below the
/// mount point is held to it, with `/data` mounted as each in turn.
#[test]
fn a_directory_on_tmpfs_or_ramfs_is_memory_backed() {
    let mounts = |filesystem: &str| {
        MountTable::parse(&format!(
            "22 1 8:2 / / rw - ext4 /dev/sda2 rw\n30 22 0:40 / /data rw - {filesystem} none rw\n"
        ))
    };
    for (filesystem, expected) in [
        ("tmpfs", Some("tmpfs")),
        ("ramfs", Some("ramfs")),
        ("ext4", None),
    ] {
        assert_eq!(
            memory_backed_in(&mounts(filesystem), Path::new("/data/cache/lumos")).as_deref(),
            expected,
            "{filesystem}"
        );
    }
    assert_eq!(
        memory_backed_in(&mounts("tmpfs"), Path::new("/home/u")),
        None
    );
}

/// A temporary directory on tmpfs gives way to `/var/tmp`, and one on disk stays; none when
/// `/var/tmp` is tmpfs as well.
#[test]
fn the_disk_temp_dir_leaves_a_memory_backed_tmp() {
    let mounts = |tmp: &str, var_tmp: &str| {
        MountTable::parse(&format!(
            "22 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
             30 22 0:40 / /tmp rw - {tmp} none rw\n\
             31 22 0:41 / /var/tmp rw - {var_tmp} none rw\n"
        ))
    };
    let first = |mounts: &MountTable, temp: &str| {
        first_on_disk(mounts, [PathBuf::from(temp), PathBuf::from("/var/tmp")])
    };
    let path = |path: &str| Some(PathBuf::from(path));
    assert_eq!(first(&mounts("tmpfs", "ext4"), "/tmp"), path("/var/tmp"));
    assert_eq!(first(&mounts("ext4", "ext4"), "/tmp"), path("/tmp"));
    assert_eq!(
        first(&mounts("tmpfs", "ext4"), "/home/u/tmp"),
        path("/home/u/tmp")
    );
    assert_eq!(first(&mounts("tmpfs", "tmpfs"), "/tmp"), None);
}

/// `XDG_CACHE_HOME` when absolute, then `~/.cache`, then `/var/tmp`, each with `lumos` below.
#[test]
fn the_cache_root_follows_xdg() {
    let root = |vars: &[(&str, &str)]| {
        UserCache::root(
            &|name| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| OsString::from(value))
            },
            "lumos",
        )
    };
    assert_eq!(
        root(&[("XDG_CACHE_HOME", "/data/cache"), ("HOME", "/home/u")]),
        PathBuf::from("/data/cache/lumos")
    );
    assert_eq!(
        root(&[("XDG_CACHE_HOME", "relative"), ("HOME", "/home/u")]),
        PathBuf::from("/home/u/.cache/lumos")
    );
    assert_eq!(root(&[]), PathBuf::from("/var/tmp/lumos"));
}

#[test]
fn a_file_system_of_no_blocks_has_no_free_space() {
    assert_eq!(FileSystem::free_space(Path::new("/proc")), None);
}

/// A key is the whole word before the colon, and its count is of 1024 bytes: 2048 kB is 2097152.
/// A key not there, one that starts another and a line with no count give none.
#[test]
fn a_proc_line_states_a_size_in_kib() {
    let text =
        "MemTotal:       16384 kB\nMemAvailable:    2048 kB\nVmSwap:\t       0 kB\nThreads:\t4\n";
    assert_eq!(size_in(text, "MemAvailable"), Some(2_097_152));
    assert_eq!(size_in(text, "VmSwap"), Some(0));
    for absent in ["RssAnon", "Mem", "Threads"] {
        assert_eq!(size_in(text, absent), None, "{absent}");
    }
}

/// A durable publication keeps the access list `user::rw-, user:1:rw-, group::r--, mask::rw-,
/// other::r--` byte for byte, so the mode's group bits, the mask, stay with what bounds the group.
/// As the kernel lays it out: version 2, then a tag, a permission and an id for each entry
/// (`linux/posix_acl_xattr.h`).
#[test]
fn a_durable_publication_keeps_the_access_list() {
    let mut list = 2_u32.to_le_bytes().to_vec();
    for (tag, permission, id) in [
        (0x01_u16, 6_u16, u32::MAX),
        (0x02, 6, 1),
        (0x04, 4, u32::MAX),
        (0x10, 6, u32::MAX),
        (0x20, 4, u32::MAX),
    ] {
        list.extend(tag.to_le_bytes());
        list.extend(permission.to_le_bytes());
        list.extend(id.to_le_bytes());
    }
    let dir = TempDir::new("common-publication-acl");
    let path = dir.join("state.bin");
    fs::write(&path, b"old").unwrap();
    // Where the file system holds no list, there is none to keep.
    if !set_attribute(&path, ACL, &list) {
        return;
    }
    publish_bytes(&path, b"new", PublicationMode::Durable).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(attribute(&path, ACL), list);
}
