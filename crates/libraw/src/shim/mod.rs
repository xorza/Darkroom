//! The accessors `shim/internal.cpp` compiles beside LibRaw, for state its C API does not expose,
//! and the threads its decoders run on.
//!
//! The decoders LibRaw can split run on `common::par`'s pool on every system, through the loops its
//! C++ class leaves virtual for it. Refused: OpenMP, the route LibRaw has built in. LibRaw leaves it
//! out on macOS under `-pthread` (`libraw_types.h`), Apple's Clang ships no runtime for it, Homebrew's
//! is built for the macOS it is installed on and not the oldest the app runs on, and its threads are
//! a second pool beside rayon's.

use core::ffi::{c_char, c_int, c_uint, c_void};

use common::par;
use rayon::iter::ParallelIterator;

use crate::sensor_data::SensorData;
use crate::sys::libraw_data_t;

/// What a loop of LibRaw's runs for one index, over the loop's own `context`.
pub(crate) type Job = unsafe extern "C" fn(context: *mut c_void, idx: c_int);

/// Runs a [`Job`] for each index below `count` and returns once all are done.
type ForEach = unsafe extern "C" fn(count: c_int, job: Job, context: *mut c_void);

/// The context of a loop, shared by the workers that run it.
#[derive(Debug, Clone, Copy)]
struct LoopContext(*mut c_void);

// SAFETY: a loop's context is state its jobs share, which the C++ side makes for several threads: its
// own fields are atomic or behind a mutex, and each index writes samples of its own.
unsafe impl Sync for LoopContext {}

impl LoopContext {
    /// A closure that names the field instead captures the bare pointer, which is not `Sync`.
    const fn get(&self) -> *mut c_void {
        self.0
    }
}

/// The [`ForEach`] of every handle: the pool of `common::par`.
///
/// # Safety
/// `job` may be called with `context` for each index below `count`, from several threads at once.
pub(crate) unsafe extern "C" fn for_each(count: c_int, job: Job, context: *mut c_void) {
    let context = LoopContext(context);
    par::into_iter(0..count).for_each(|idx| {
        // SAFETY: the caller's contract, and `context` lives until every job is done.
        unsafe { job(context.get(), idx) };
    });
}

unsafe extern "C" {
    /// `libraw_init`, its handle running LibRaw's loops over the strips of a compressed Fuji RAF, the
    /// planes of a Canon CR3 and the stripes of a Panasonic v8 RW2 through `for_each`. Null when
    /// LibRaw cannot allocate its state. `libraw_close` closes it.
    pub(crate) fn libraw_lumos_init(for_each: ForEach) -> *mut libraw_data_t;

    /// The width of a Fuji SuperCCD's 45° layout, 0 for any other sensor: its
    /// `internal_output_params.fuji_width`, set by `libraw_open_*`.
    pub(crate) fn libraw_lumos_fuji_width(lr: *mut libraw_data_t) -> c_uint;

    /// Whether the file's samples are floating-point — a float DNG, which `libraw_unpack`
    /// converts to integers by default. Valid after `libraw_open_*`.
    pub(crate) fn libraw_lumos_is_floating_point(lr: *mut libraw_data_t) -> c_uint;

    /// Whether a compressed Fuji RAF is lossless: its `unpacker_data.fuji_lossless`, which its
    /// header sets at `libraw_open_*`. Meaningless for any other file.
    pub(crate) fn libraw_lumos_fuji_lossless(lr: *mut libraw_data_t) -> c_int;

    /// The camera's clock at capture, `YYYY-MM-DDTHH:MM:SS`, written NUL-terminated into the
    /// `capacity` bytes at `text`: LibRaw's `other.timestamp` read back in the zone it was made
    /// in. Returns 0, writing nothing usable, when the file states no time or `capacity` is under
    /// 20.
    pub(crate) fn libraw_lumos_camera_clock(
        lr: *mut libraw_data_t,
        text: *mut c_char,
        capacity: usize,
    ) -> c_uint;

    /// `libraw_unpack` with the handle's input replaced for the call by one over the `len` bytes at
    /// `file`, the ones it was opened on, that counts the bytes asked past them into `missing`.
    pub(crate) fn libraw_lumos_unpack(
        lr: *mut libraw_data_t,
        file: *const c_void,
        len: usize,
        missing: *mut u64,
    ) -> c_int;

    /// Where the file's sensor data lies and how it is coded. Valid after `libraw_open_*`.
    pub(crate) fn libraw_lumos_sensor_data(lr: *mut libraw_data_t, out: *mut SensorData);

    /// The origin of a DNG's `ActiveArea` in the raw buffer, from the directory whose offset is the
    /// sensor data's; 0, 0 where none is. Valid after `libraw_open_*`.
    pub(crate) fn libraw_lumos_active_origin(
        lr: *mut libraw_data_t,
        top: *mut c_int,
        left: *mut c_int,
    );

    /// Whether the header of every tile a lossless-JPEG decoder (DNG, Sony, Canon) read is one: 0
    /// when it stopped at a tile whose is not. 1 for a file of any other decoder. Valid after
    /// `libraw_unpack`, while the file is open; it moves the file's read position.
    pub(crate) fn libraw_lumos_tiles_readable(lr: *mut libraw_data_t) -> c_int;

    /// The coding of a Canon CR3's selected track: its CMP1 header's `encType` and
    /// `imageLevels`, written through the pointers. Returns 0, writing nothing, when no track of
    /// those the file holds is selected — any file but a CR3. Valid after `libraw_open_*`.
    pub(crate) fn libraw_lumos_crx_coding(
        lr: *mut libraw_data_t,
        enc_type: *mut c_int,
        image_levels: *mut c_int,
    ) -> c_uint;
}

#[cfg(test)]
mod tests;
