//! The accessors `shim/internal.cpp` compiles beside LibRaw, for state its C API does not expose.

use crate::sensor_data::SensorData;
use crate::sys::libraw_data_t;

unsafe extern "C" {
    /// Set the OpenMP thread count of the calling thread's next tiled decodes. A no-op when LibRaw
    /// was built without OpenMP.
    pub(crate) fn libraw_lumos_set_decode_threads(threads: core::ffi::c_int);

    /// Whether LibRaw was built with OpenMP, and so decodes tiled formats in parallel.
    #[cfg(test)]
    pub(crate) fn libraw_lumos_openmp() -> core::ffi::c_uint;

    /// The width of a Fuji SuperCCD's 45° layout, 0 for any other sensor: its
    /// `internal_output_params.fuji_width`, set by `libraw_open_*`.
    pub(crate) fn libraw_lumos_fuji_width(lr: *mut libraw_data_t) -> core::ffi::c_uint;

    /// Whether the file's samples are floating-point — a float DNG, which `libraw_unpack`
    /// converts to integers by default. Valid after `libraw_open_*`.
    pub(crate) fn libraw_lumos_is_floating_point(lr: *mut libraw_data_t) -> core::ffi::c_uint;

    /// Whether a compressed Fuji RAF is lossless: its `unpacker_data.fuji_lossless`, which its
    /// header sets at `libraw_open_*`. Meaningless for any other file.
    pub(crate) fn libraw_lumos_fuji_lossless(lr: *mut libraw_data_t) -> core::ffi::c_int;

    /// The camera's clock at capture, `YYYY-MM-DDTHH:MM:SS`, written NUL-terminated into the
    /// `capacity` bytes at `text`: LibRaw's `other.timestamp` read back in the zone it was made
    /// in. Returns 0, writing nothing usable, when the file states no time or `capacity` is under
    /// 20.
    pub(crate) fn libraw_lumos_camera_clock(
        lr: *mut libraw_data_t,
        text: *mut core::ffi::c_char,
        capacity: usize,
    ) -> core::ffi::c_uint;

    /// `libraw_unpack` with the handle's input replaced for the call by one over the `len` bytes at
    /// `file`, the ones it was opened on, that counts the bytes asked past them into `missing`.
    pub(crate) fn libraw_lumos_unpack(
        lr: *mut libraw_data_t,
        file: *const core::ffi::c_void,
        len: usize,
        missing: *mut u64,
    ) -> core::ffi::c_int;

    /// Where the file's sensor data lies and how it is coded. Valid after `libraw_open_*`.
    pub(crate) fn libraw_lumos_sensor_data(lr: *mut libraw_data_t, out: *mut SensorData);

    /// The origin of a DNG's `ActiveArea` in the raw buffer, from the directory whose offset is the
    /// sensor data's; 0, 0 where none is. Valid after `libraw_open_*`.
    pub(crate) fn libraw_lumos_active_origin(
        lr: *mut libraw_data_t,
        top: *mut core::ffi::c_int,
        left: *mut core::ffi::c_int,
    );

    /// Whether the header of every tile a lossless-JPEG decoder (DNG, Sony, Canon) read is one: 0
    /// when it stopped at a tile whose is not. 1 for a file of any other decoder. Valid after
    /// `libraw_unpack`, while the file is open; it moves the file's read position.
    pub(crate) fn libraw_lumos_tiles_readable(lr: *mut libraw_data_t) -> core::ffi::c_int;

    /// The coding of a Canon CR3's selected track: its CMP1 header's `encType` and
    /// `imageLevels`, written through the pointers. Returns 0, writing nothing, when no track of
    /// those the file holds is selected — any file but a CR3. Valid after `libraw_open_*`.
    pub(crate) fn libraw_lumos_crx_coding(
        lr: *mut libraw_data_t,
        enc_type: *mut core::ffi::c_int,
        image_levels: *mut core::ffi::c_int,
    ) -> core::ffi::c_uint;
}

#[cfg(test)]
mod tests;
