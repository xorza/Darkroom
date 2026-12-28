use std::array;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::sys;

/// The static library links, and both it and the headers it was bound from are the pinned tag.
#[test]
fn linked_library_matches_bindings() {
    // LIBRAW_MAKE_VERSION: (major << 16) | (minor << 8) | patch.
    let expected = (sys::LIBRAW_MAJOR_VERSION << 16)
        | (sys::LIBRAW_MINOR_VERSION << 8)
        | sys::LIBRAW_PATCH_VERSION;
    // SAFETY: `libraw_versionNumber` takes no argument.
    let linked = unsafe { sys::libraw_versionNumber() };
    assert_eq!(u32::try_from(linked).unwrap(), expected);
    assert_eq!(expected, 0x00_16_03, "0.22.3");
}

/// A plain Bayer dump is no SuperCCD, no float file and no CR3, and states no capture time: the
/// shims say so, write nothing past what they report, and free nothing they do not own.
#[test]
fn the_shims_read_a_sensor_dump_as_plain() {
    const SIDE: u16 = 24;
    let mut bytes = vec![0x10u8; usize::from(SIDE) * usize::from(SIDE) * 2];
    // SAFETY: the handle is checked non-null, `bytes` outlives it, and every output is a local the
    // call writes.
    unsafe {
        let raw = sys::libraw_init(0);
        assert!(!raw.is_null());
        let opened = sys::libraw_open_bayer(
            raw,
            bytes.as_mut_ptr(),
            u32::try_from(bytes.len()).unwrap(),
            SIDE,
            SIDE,
            0,
            0,
            0,
            0,
            0,
            0x94,
            0,
            0,
            0,
        );
        assert_eq!(opened, 0);
        assert_eq!(libraw_lumos_fuji_width(raw), 0);
        assert_eq!(libraw_lumos_is_floating_point(raw), 0);
        let (mut enc_type, mut image_levels) = (-1, -1);
        assert_eq!(
            libraw_lumos_crx_coding(raw, &raw mut enc_type, &raw mut image_levels),
            0
        );
        assert_eq!((enc_type, image_levels), (-1, -1), "nothing written");
        let mut clock: [c_char; 20] = [0; 20];
        assert_eq!(
            libraw_lumos_camera_clock(raw, clock.as_mut_ptr(), clock.len()),
            0,
            "a sensor dump states no time"
        );
        sys::libraw_close(raw);
    }
}

/// Every index below the count runs once, none for a count of 0.
#[test]
fn a_loop_runs_each_index_once() {
    unsafe extern "C" fn count_run(context: *mut c_void, idx: c_int) {
        // SAFETY: `context` is the `runs` below, which outlives the loop and is only read.
        let runs = unsafe { &*context.cast::<[AtomicUsize; 100]>() };
        runs[usize::try_from(idx).unwrap()].fetch_add(1, Ordering::Relaxed);
    }
    for count in [0, 1, 100] {
        let runs: [AtomicUsize; 100] = array::from_fn(|_| AtomicUsize::new(0));
        let context = (&raw const runs).cast_mut().cast::<c_void>();
        // SAFETY: `count_run` reads `runs` through atomics alone, and every index is within it.
        unsafe { for_each(count, count_run, context) };
        for (idx, runs) in runs.iter().enumerate() {
            let expected = usize::from(idx < usize::try_from(count).unwrap());
            assert_eq!(runs.load(Ordering::Relaxed), expected, "{idx} of {count}");
        }
    }
}
