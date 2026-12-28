//! [`Libraw`]: one open LibRaw instance, the file it parses in place, and its callback state.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{fmt, mem, slice};

use common::glam::USizeVec2;
use common::{CancelToken, USize2, par};

use crate::capture::Capture;
use crate::codec_facts::{CodecFacts, CrxCoding};
use crate::color_data::ColorData;
use crate::error::{LibrawCode, LibrawError};
use crate::image_data::{self, ImageData};
use crate::process_params::ProcessParams;
use crate::processed_image::ProcessedImage;
use crate::sensor_data::{self, SensorData};
use crate::sensor_layout::SensorLayout;
use crate::{shim, sys};

/// One open LibRaw instance, the file bytes it parses in place, and the state its callbacks
/// write.
///
/// The one owner of the handle, so a caller reads LibRaw's state as plain Rust values. The file is
/// read whole and opened from memory on every system, so one datastream serves every file.
pub struct Libraw {
    handle: NonNull<sys::libraw_data_t>,
    /// The file LibRaw parses in place, read until the handle is closed.
    file: Vec<u8>,
    /// What LibRaw's callbacks read and write, on the heap: LibRaw holds its address.
    /// A pointer rather than a `Box`, whose move would leave LibRaw's stale. Freed in `drop`.
    hooks: NonNull<Hooks>,
}

/// The state LibRaw's callbacks reach through their user data. LibRaw calls them from the pool's
/// workers as well as from the calling thread, so the state is shared across threads.
#[derive(Debug)]
struct Hooks {
    /// Polled at each stage LibRaw reports; set, it stops the decode with
    /// [`LibrawCode::Cancelled`].
    cancel: CancelToken,
    /// Whether LibRaw met a value its format cannot hold and decoded on past it. LibRaw reports the
    /// first such value of a file alone.
    corrupt: AtomicBool,
}

impl Libraw {
    /// Open the camera RAW file `file`; setting `cancel` stops the decode at the next stage.
    ///
    /// # Errors
    ///
    /// [`LibrawError::Init`] when LibRaw cannot allocate its state, [`LibrawError::Open`] when it
    /// refuses the file.
    pub fn open(file: Vec<u8>, cancel: &CancelToken) -> Result<Self, LibrawError> {
        let libraw = Self::init(file, cancel)?;
        // SAFETY: the handle is live, and `file` outlives it: the handle closes in `drop`, before
        // the fields drop.
        let code = unsafe {
            sys::libraw_open_buffer(
                libraw.handle.as_ptr(),
                libraw.file.as_ptr().cast(),
                libraw.file.len(),
            )
        };
        LibrawCode::of(code).map_or(Ok(libraw), |code| Err(LibrawError::Open(code)))
    }

    fn init(file: Vec<u8>, cancel: &CancelToken) -> Result<Self, LibrawError> {
        // SAFETY: `for_each` upholds what the shim asks of it, and a null result is handled.
        let handle = NonNull::new(unsafe { shim::libraw_lumos_init(shim::for_each) })
            .ok_or(LibrawError::Init)?;
        let hooks = NonNull::from(Box::leak(Box::new(Hooks {
            cancel: cancel.clone(),
            corrupt: AtomicBool::new(false),
        })));
        let user_data = hooks.as_ptr().cast::<c_void>();
        // SAFETY: the handle is live, and `user_data` points at the `Hooks` that `drop` frees once
        // it has closed the handle.
        unsafe {
            sys::libraw_set_dataerror_handler(handle.as_ptr(), Some(record_data_error), user_data);
            sys::libraw_set_progress_handler(handle.as_ptr(), Some(poll_cancel), user_data);
        }
        Ok(Self {
            handle,
            file,
            hooks,
        })
    }

    /// The file's bytes, the handle closed, so a header read hands them to the load unread again.
    pub fn into_file(mut self) -> Vec<u8> {
        mem::take(&mut self.file)
    }

    pub const fn file_len(&self) -> usize {
        self.file.len()
    }

    /// Free the file once `unpack` read the sensor data out of it; the state and raw buffer a
    /// mosaic is read from live in LibRaw's own memory. LibRaw's own processing reads the file
    /// again, so it refuses a handle whose file is gone.
    pub fn release_file(&mut self) {
        // SAFETY: the handle is live, and LibRaw lets go of `file` before the buffer is freed.
        unsafe { sys::libraw_recycle_datastream(self.handle.as_ptr()) };
        self.file = Vec::new();
    }

    const fn hooks(&self) -> &Hooks {
        // SAFETY: `hooks` is live until `drop` frees it, and is only read, here and in the
        // callbacks.
        unsafe { self.hooks.as_ref() }
    }

    const fn data(&self) -> &sys::libraw_data_t {
        // SAFETY: the handle points at LibRaw's state, live until `drop`, and no call through
        // `&self` writes it.
        unsafe { self.handle.as_ref() }
    }

    /// Where the visible window sits in the raw buffer.
    ///
    /// # Errors
    ///
    /// [`LibrawError::Geometry`] when the window does not lie inside the buffer.
    pub fn layout(&self) -> Result<SensorLayout, LibrawError> {
        SensorLayout::of(&self.data().sizes)
    }

    /// Where a DNG's `ActiveArea` starts in the raw buffer, which its black pattern counts from. Of
    /// no meaning for any other file.
    pub fn active_origin(&self) -> USizeVec2 {
        let (mut top, mut left) = (0, 0);
        // SAFETY: the handle is live, and the outputs are locals the shim writes.
        unsafe {
            shim::libraw_lumos_active_origin(self.handle.as_ptr(), &raw mut top, &raw mut left);
        }
        USizeVec2::new(
            usize::try_from(left).unwrap_or(0),
            usize::try_from(top).unwrap_or(0),
        )
    }

    pub const fn raw_pitch(&self) -> usize {
        self.data().sizes.raw_pitch as usize
    }

    pub fn image_data(&self) -> ImageData {
        let idata = &self.data().idata;
        let [c0, c1, c2, c3, _] = image_data::bytes(idata.cdesc);
        ImageData {
            filters: idata.filters,
            colors: idata.colors,
            cdesc: [c0, c1, c2, c3],
            xtrans: idata.xtrans.map(image_data::bytes),
            make: image_data::text(idata.normalized_make),
            model: image_data::text(idata.normalized_model),
            dng_version: idata.dng_version,
        }
    }

    /// The levels, the linearization and the white balance LibRaw read, settled by `unpack`.
    pub const fn color(&self) -> ColorData<'_> {
        let color = &self.data().color;
        ColorData {
            black: color.black,
            cblack: &color.cblack,
            maximum: color.maximum,
            linear_max: color.linear_max,
            cam_mul: color.cam_mul,
            as_shot_wb_applied: color.as_shot_wb_applied & 1 != 0,
            dng_black: color.dng_levels.dng_fblack,
            dng_cblack: &color.dng_levels.dng_fcblack,
            black_stat: color.black_stat,
            curve: &color.curve,
        }
    }

    pub const fn capture(&self) -> Capture {
        let data = self.data();
        Capture {
            iso_speed: data.other.iso_speed,
            shutter: data.other.shutter,
            focal_length_mm: data.other.focal_len,
            sensor_temperature: data.makernotes.common.SensorTemperature,
            camera_temperature: data.makernotes.common.CameraTemperature,
        }
    }

    /// LibRaw's `zero_is_bad`: a raw zero is a dead photosite, set for Panasonic and some cameras
    /// its size table identifies. `unpack` settles it.
    pub const fn zero_is_bad(&self) -> bool {
        self.data().rawdata.ioparams.zero_is_bad != 0
    }

    pub fn codec_facts(&self) -> CodecFacts<'_> {
        let handle = self.handle.as_ptr();
        let mut info = sys::libraw_decoder_info_t::default();
        let (mut enc_type, mut image_levels) = (0, 0);
        // SAFETY: the handle is live, the outputs are locals LibRaw writes, and a non-null decoder
        // name is a C string LibRaw holds as long as the handle.
        let (name, floating_point, fuji_lossless, crx) = unsafe {
            sys::libraw_get_decoder_info(handle, &raw mut info);
            let name = if info.decoder_name.is_null() {
                &[][..]
            } else {
                CStr::from_ptr(info.decoder_name).to_bytes()
            };
            (
                name,
                shim::libraw_lumos_is_floating_point(handle) != 0,
                shim::libraw_lumos_fuji_lossless(handle) != 0,
                shim::libraw_lumos_crx_coding(handle, &raw mut enc_type, &raw mut image_levels)
                    != 0,
            )
        };
        CodecFacts {
            name,
            floating_point,
            fuji_lossless,
            panasonic_encoding: self.sensor_data().panasonic_encoding,
            crx: crx.then_some(CrxCoding {
                enc_type,
                image_levels,
            }),
        }
    }

    fn sensor_data(&self) -> SensorData {
        let mut data = SensorData::default();
        // SAFETY: the handle is live, and `data` is a local of the layout the shim writes.
        unsafe { shim::libraw_lumos_sensor_data(self.handle.as_ptr(), &raw mut data) };
        data
    }

    /// The camera's clock at capture as ISO 8601 text with no zone, or `None` when the file states
    /// no time. LibRaw reads it as a local time of this machine, so read back in the same zone it
    /// is the camera's own clock. A time inside this machine's spring gap does not exist, so
    /// `mktime` moves it. Accepted: a fix needs a parse of each format, for metadata no pixel
    /// reads.
    pub fn camera_clock(&self) -> Option<String> {
        let mut text: [c_char; 20] = [0; 20];
        // SAFETY: the handle is live, and the shim writes at most `text.len()` bytes into `text`.
        let written = unsafe {
            shim::libraw_lumos_camera_clock(self.handle.as_ptr(), text.as_mut_ptr(), text.len())
        };
        (written != 0).then(|| {
            // SAFETY: a nonzero `written` means the shim wrote a nul-terminated string into `text`.
            unsafe { CStr::from_ptr(text.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        })
    }

    /// Whether the sensor is a Fuji SuperCCD, its photosites 45° to the rows.
    pub fn super_ccd(&self) -> bool {
        // SAFETY: the handle is live.
        unsafe { shim::libraw_lumos_fuji_width(self.handle.as_ptr()) != 0 }
    }

    /// Decode the sensor data, compressed Fuji, Canon CR3 and Panasonic v8 on `common::par`'s pool.
    ///
    /// # Errors
    ///
    /// [`LibrawError::Truncated`] when the file ends before its sensor data,
    /// [`LibrawError::Unpack`] when LibRaw fails, and [`LibrawError::CorruptData`] when it decoded
    /// past values the format cannot hold, or left tiles out.
    ///
    /// # Panics
    ///
    /// In a parallel loop's body, whatever the format.
    pub fn unpack(&mut self) -> Result<(), LibrawError> {
        par::enter();
        let sizes = &self.data().sizes;
        let raw = USize2::new(usize::from(sizes.raw_width), usize::from(sizes.raw_height));
        let stated_end = self.sensor_data().stated_end(self.codec_facts().name, raw);
        if stated_end.is_some_and(|end| end > self.file.len() as u64) {
            return Err(LibrawError::Truncated);
        }
        let mut missing = 0;
        // SAFETY: the handle is live, `&mut self` keeps any other call off it, and `file` holds
        // `len` bytes, those the handle was opened on.
        let code = unsafe {
            shim::libraw_lumos_unpack(
                self.handle.as_ptr(),
                self.file.as_ptr().cast(),
                self.file.len(),
                &raw mut missing,
            )
        };
        if let Some(code) = LibrawCode::of(code) {
            return Err(LibrawError::Unpack(code));
        }
        if stated_end.is_none() && sensor_data::cut(missing) {
            return Err(LibrawError::Truncated);
        }
        // SAFETY: the handle is live and unpacked, and `&mut self` keeps any other call off it.
        let readable = unsafe { shim::libraw_lumos_tiles_readable(self.handle.as_ptr()) } != 0;
        if !readable || self.hooks().corrupt.load(Ordering::Relaxed) {
            return Err(LibrawError::CorruptData);
        }
        Ok(())
    }

    /// The unpacked raw buffer, its rows of [`Self::raw_pitch`] bytes, or `None` when LibRaw
    /// unpacked none — a sensor it delivers already processed.
    pub fn raw_image(&self) -> Option<&[u16]> {
        let data = self.data();
        let image = NonNull::new(data.rawdata.raw_image)?;
        let len = usize::from(data.sizes.raw_height) * self.raw_pitch() / 2;
        // SAFETY: a non-null `raw_image` is LibRaw's buffer of `raw_height` rows of `raw_pitch`
        // bytes, unchanged while `self` is borrowed.
        Some(unsafe { slice::from_raw_parts(image.as_ptr(), len) })
    }

    /// Run LibRaw's own processing under `params` and take the image it makes.
    ///
    /// # Errors
    ///
    /// [`LibrawError::Process`] when either step fails.
    pub fn process(&mut self, params: &ProcessParams) -> Result<ProcessedImage<'_>, LibrawError> {
        assert!(
            !self.file.is_empty(),
            "LibRaw's processing reads the file, which was released"
        );
        // SAFETY: the handle is live, and `&mut self` makes this the one reference into LibRaw's
        // state.
        let output = unsafe { &mut self.handle.as_mut().params };
        output.gamm[0] = params.gamma[0];
        output.gamm[1] = params.gamma[1];
        output.bright = params.bright;
        output.no_auto_bright = c_int::from(!params.auto_bright);
        output.user_mul = params.user_mul;
        output.use_auto_wb = c_int::from(params.auto_wb);
        output.use_camera_wb = c_int::from(params.camera_wb);
        output.output_bps = params.output_bps;
        output.output_color = params.output_color;
        output.adjust_maximum_thr = params.adjust_maximum_thr;
        output.user_flip = params.user_flip;
        output.use_fuji_rotate = c_int::from(params.fuji_rotate);
        if let Some(quality) = params.quality {
            output.user_qual = quality;
        }
        // SAFETY: the handle is live, and it still holds the file, as the assert above checks.
        let code = unsafe { sys::libraw_dcraw_process(self.handle.as_ptr()) };
        if let Some(code) = LibrawCode::of(code) {
            return Err(LibrawError::Process(code));
        }
        let mut code = 0;
        let image =
            // SAFETY: the handle is live, and `code` is a local LibRaw writes.
            unsafe { sys::libraw_dcraw_make_mem_image(self.handle.as_ptr(), &raw mut code) };
        let image = NonNull::new(image).map(|image| ProcessedImage {
            image,
            _libraw: PhantomData,
        });
        match (image, LibrawCode::of(code)) {
            (Some(image), None) => Ok(image),
            (_, code) => Err(LibrawError::Process(
                code.unwrap_or(LibrawCode::Unspecified),
            )),
        }
    }
}

impl Drop for Libraw {
    fn drop(&mut self) {
        // SAFETY: the handle is live and closes once, ahead of what LibRaw may still point into:
        // `file`, a field, and `hooks`, freed here once and made by `Box::leak`.
        unsafe {
            sys::libraw_close(self.handle.as_ptr());
            drop(Box::from_raw(self.hooks.as_ptr()));
        }
    }
}

impl fmt::Debug for Libraw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Libraw")
            .field("file_bytes", &self.file.len())
            .field("hooks", self.hooks())
            .finish_non_exhaustive()
    }
}

/// LibRaw's data-error callback: records the error in the [`Hooks`] `user_data` points at, and
/// writes nothing to stderr, unlike LibRaw's default.
unsafe extern "C" fn record_data_error(user_data: *mut c_void, _file: *const c_char, _offset: i64) {
    // SAFETY: LibRaw passes back the `user_data` `init` set, the `Hooks` live while the
    // handle is open and only read here, through atomics.
    let hooks = unsafe { &*user_data.cast::<Hooks>() };
    hooks.corrupt.store(true, Ordering::Relaxed);
}

/// LibRaw's progress callback: a nonzero answer stops the decode with `LIBRAW_CANCELLED_BY_CALLBACK`.
unsafe extern "C" fn poll_cancel(
    user_data: *mut c_void,
    _stage: sys::LibRaw_progress,
    _iteration: c_int,
    _expected: c_int,
) -> c_int {
    // SAFETY: LibRaw passes back the `user_data` `init` set, the `Hooks` live while the
    // handle is open and only read here.
    let hooks = unsafe { &*user_data.cast::<Hooks>() };
    c_int::from(hooks.cancel.is_cancelled())
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use common::{Buffer2, CancelToken};

    use crate::error::{LibrawCode, LibrawError};
    use crate::libraw::Libraw;
    use crate::sys;

    /// What LibRaw's `open_bayer` reads a synthetic sensor dump as, beside its samples.
    #[derive(Debug, Clone, Copy, Default)]
    pub struct BayerDump {
        /// `procflags`: 2 marks zeros dead.
        pub procflags: u8,
        pub black: u32,
        /// `otherflags`: its high nibble narrows the 16 bits a sample is read as.
        pub otherflags: u8,
        /// The raw area `[top, left, bottom, right)` LibRaw measures the black on, as a camera's
        /// table names its masked pixels.
        pub mask: Option<[i32; 4]>,
    }

    impl Libraw {
        /// Set the orientation LibRaw saved at unpack, which its processing turns by.
        pub const fn set_saved_flip(&mut self, flip: i32) {
            // SAFETY: the handle is live, and `&mut self` makes this the one reference into
            // LibRaw's state.
            unsafe { self.handle.as_mut().rawdata.sizes.flip = flip };
        }

        /// `samples` as LibRaw's `open_bayer` reads a sensor dump: 16-bit little-endian, square
        /// under one-pixel margins, RGGB, maximum 65535, polling `cancel`.
        pub fn open_bayer(
            samples: &Buffer2<u16>,
            dump: BayerDump,
            cancel: &CancelToken,
        ) -> Result<Self, LibrawError> {
            assert_eq!(samples.width(), samples.height(), "a square dump");
            let side = u16::try_from(samples.width()).expect("a side LibRaw's call can state");
            let file = samples
                .iter()
                .flat_map(|sample| sample.to_le_bytes())
                .collect();
            let mut libraw = Self::init(file, cancel)?;
            let len = libraw.file.len() as u32;
            // SAFETY: the handle is live, and `file` holds `len` bytes and outlives the handle.
            let code = unsafe {
                sys::libraw_open_bayer(
                    libraw.handle.as_ptr(),
                    libraw.file.as_mut_ptr(),
                    len,
                    side,
                    side,
                    1,
                    1,
                    1,
                    1,
                    dump.procflags,
                    0x94, // RGGB in LibRaw's filter byte
                    0,
                    u32::from(dump.otherflags),
                    dump.black,
                )
            };
            if let Some(code) = LibrawCode::of(code) {
                return Err(LibrawError::Open(code));
            }
            if let Some(mask) = dump.mask {
                // SAFETY: the handle is live, and `&mut self` makes this the one reference into
                // LibRaw's state.
                unsafe { libraw.handle.as_mut().sizes.mask[0] = mask };
            }
            Ok(libraw)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{c_int, c_void};
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::{iter, slice};

    use common::{CancelToken, USize2};

    use crate::error::{LibrawCode, LibrawError};
    use crate::internals::synthetic_split::Cr3Encoding;
    use crate::internals::{synthetic_dng, synthetic_split};
    use crate::libraw::Libraw;
    use crate::{shim, sys};

    /// Two 32 × 32 tiles of 1000 and 50000, and one strip of 40000, decode to those values. With the
    /// first two bytes of a stream zeroed, as a copy that stopped leaves them, LibRaw decodes up to
    /// it and reports success; the file is refused.
    #[test]
    fn a_lossless_jpeg_tile_that_does_not_read_is_corrupt_data() {
        for values in [&[1000u16, 50_000][..], &[40_000]] {
            let file = synthetic_dng::lossless_jpeg(USize2::new(32, 32), values);
            let unpacked = |file: Vec<u8>| {
                let mut libraw = Libraw::open(file, &CancelToken::never()).unwrap();
                libraw.unpack().map(|()| libraw)
            };
            let libraw = unpacked(file.clone()).unwrap();
            assert_eq!(libraw.codec_facts().name, b"lossless_dng_load_raw()");
            let width = 32 * values.len();
            assert_eq!(libraw.raw_pitch(), 2 * width);
            for (idx, &sample) in libraw.raw_image().unwrap().iter().enumerate() {
                assert_eq!(sample, values[idx % width / 32], "{idx}");
            }

            let starts: Vec<_> = file
                .windows(4)
                .enumerate()
                .filter(|(_, window)| *window == [0xff, 0xd8, 0xff, 0xc4])
                .map(|(at, _)| at)
                .collect();
            assert_eq!(starts.len(), values.len());
            for start in starts {
                let mut damaged = file.clone();
                damaged[start..start + 2].fill(0);
                assert!(matches!(unpacked(damaged), Err(LibrawError::CorruptData)));
            }
        }
    }

    /// The first tile stands last in the file, cut by its end mark: its reader looks past the end of
    /// the file for bits it does not need, and the second tile decodes after it all the same.
    #[test]
    fn a_tile_after_a_look_past_the_end_decodes() {
        let mut file = synthetic_dng::lossless_jpeg(USize2::new(32, 32), &[1000, 50_000]);
        let positions = |file: &[u8], bytes: &[u8]| -> Vec<usize> {
            file.windows(bytes.len())
                .enumerate()
                .filter(|(_, window)| *window == bytes)
                .map(|(at, _)| at)
                .collect()
        };
        let starts = positions(&file, &[0xff, 0xd8, 0xff, 0xc4]);
        let [first, second] = starts[..] else {
            panic!("two tiles: {starts:?}")
        };
        let offsets = |tiles: [usize; 2]| tiles.map(|at| (at as u32).to_le_bytes()).concat();
        let tables = positions(&file, &offsets([first, second]));
        assert_eq!(tables.len(), 1);
        file[tables[0]..tables[0] + 8].copy_from_slice(&offsets([second, first]));
        assert_eq!(file.split_off(file.len() - 2), [0xff, 0xd9]);

        let mut libraw = Libraw::open(file, &CancelToken::never()).unwrap();
        libraw.unpack().unwrap();
        for (idx, &sample) in libraw.raw_image().unwrap().iter().enumerate() {
            assert_eq!(sample, [50_000, 1000][idx % 64 / 32], "{idx}");
        }
    }

    /// A file cut short is refused, though LibRaw reports success for it. A packed dump of 24 × 24
    /// photosites of 12 bits takes 36 bytes a row, 864 in all: cut by 30 bytes it still holds the
    /// start of its last row, at 828, the one place LibRaw looks for the end; cut by 24 it is within
    /// what a decoder may look ahead. A Sony ARW 2 of 64 × 64 takes a byte a photosite, 4096.
    #[test]
    fn a_file_cut_short_is_truncated() {
        const SIDE: u16 = 24;
        let packed = |cut: usize| {
            let mut libraw = Libraw::init(vec![0; 864], &CancelToken::never()).unwrap();
            // SAFETY: the handle is live, and `file` holds the 864 bytes and outlives the handle.
            let opened = unsafe {
                sys::libraw_open_bayer(
                    libraw.handle.as_ptr(),
                    libraw.file.as_mut_ptr(),
                    864,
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
                )
            };
            assert_eq!(opened, 0);
            assert_eq!(libraw.codec_facts().name, b"packed_load_raw()");
            libraw.file.truncate(864 - cut);
            libraw.unpack()
        };
        assert!(packed(0).is_ok());
        assert!(packed(24).is_ok());
        assert!(matches!(packed(30), Err(LibrawError::Truncated)));

        let sony = |cut: usize| {
            let mut file = synthetic_dng::sony_arw2(USize2::new(64, 64));
            file.truncate(file.len() - cut);
            let mut libraw = Libraw::open(file, &CancelToken::never()).unwrap();
            assert_eq!(libraw.codec_facts().name, b"sony_arw2_load_raw()");
            libraw.unpack()
        };
        assert!(sony(0).is_ok());
        assert!(matches!(sony(1024), Err(LibrawError::Truncated)));
    }

    /// `file` as a handle of LibRaw's own decodes it, its loops in order on one thread: the raw
    /// buffer, or the code it fails with.
    fn decoded_in_order(file: &[u8]) -> Result<Vec<u16>, LibrawCode> {
        // SAFETY: `libraw_init` takes no pointer, and the handle is given away.
        unsafe { decoded_by(sys::libraw_init(0), file) }
    }

    /// `file` decoded by the handle `raw`, which is closed.
    ///
    /// # Safety
    /// `raw` is null or a live handle no one else holds.
    unsafe fn decoded_by(
        raw: *mut sys::libraw_data_t,
        file: &[u8],
    ) -> Result<Vec<u16>, LibrawCode> {
        assert!(!raw.is_null());
        // SAFETY: the handle is live and closed once, `file` outlives it, and the raw buffer holds
        // `raw_height` rows of `raw_pitch` bytes once unpacked.
        unsafe {
            let opened = sys::libraw_open_buffer(raw, file.as_ptr().cast(), file.len());
            assert_eq!(opened, 0);
            let code = LibrawCode::of(sys::libraw_unpack(raw));
            let samples = code.map_or_else(
                || {
                    let sizes = &(*raw).sizes;
                    let len = usize::from(sizes.raw_height) * sizes.raw_pitch as usize / 2;
                    Ok(slice::from_raw_parts((*raw).rawdata.raw_image, len).to_vec())
                },
                Err,
            );
            sys::libraw_close(raw);
            samples
        }
    }

    /// The jobs [`backwards`] ran: a static, as LibRaw hands a loop no state of the caller's. One
    /// test alone runs it.
    static JOBS: AtomicI32 = AtomicI32::new(0);

    /// The loop from its last index to its first, on the calling thread.
    unsafe extern "C" fn backwards(count: c_int, job: shim::Job, context: *mut c_void) {
        JOBS.fetch_add(count, Ordering::Relaxed);
        for idx in (0..count).rev() {
            // SAFETY: the caller's contract, `job` for each index below `count`.
            unsafe { job(context, idx) };
        }
    }

    /// Every decoder LibRaw splits gives on the pool the samples its own loop gives in order, and
    /// each strip counts: with two neighbors exchanged, the samples differ. It hands a job for each
    /// strip to the handle's loop, and a mixed CR3 one for each of its 32 rows after.
    ///
    /// The third strip damaged, or all four, fails the file with one error, whichever worker reads
    /// last: noise holds codes a RAF has none of, which its workers report; 0x3f throughout makes a
    /// run longer than a CR3's row; 8 bytes are under the 9 a v8 stripe takes.
    #[test]
    fn split_decoders_decode_on_the_pool_as_in_order() {
        /// Mostly ones, short codes to a RAF.
        fn ones(seed: u8, len: usize) -> Vec<u8> {
            (0..len)
                .map(|at| {
                    if at % 7 < usize::from(seed) {
                        0xfb
                    } else {
                        0xff
                    }
                })
                .collect()
        }
        /// The high bytes of a linear congruential generator, Numerical Recipes' constants.
        fn noise(seed: u8, len: usize) -> Vec<u8> {
            iter::successors(Some(u32::from(seed)), |state| {
                Some(state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223))
            })
            .skip(1)
            .map(|state| (state >> 24) as u8)
            .take(len)
            .collect()
        }
        #[derive(Debug)]
        struct Case {
            name: &'static [u8],
            file: fn(&[Vec<u8>; 4]) -> Vec<u8>,
            strip: fn(u8, usize) -> Vec<u8>,
            strip_bytes: usize,
            sample_count: usize,
            jobs: c_int,
            damaged: Vec<u8>,
            error: LibrawError,
        }
        let cases = [
            Case {
                name: b"fuji_compressed_load_raw()",
                file: |strips| synthetic_split::fuji_raf(strips),
                strip: ones,
                strip_bytes: 1 << 17,
                sample_count: 4 * 768 * 48,
                jobs: 4,
                damaged: noise(3, 1 << 17),
                error: LibrawError::CorruptData,
            },
            Case {
                name: b"crxLoadRaw()",
                file: |strips| synthetic_split::canon_cr3(Cr3Encoding::Direct, strips),
                strip: noise,
                strip_bytes: 1 << 13,
                sample_count: 96 * 64,
                jobs: 4,
                damaged: vec![0x3f; 1 << 13],
                error: LibrawError::CorruptData,
            },
            Case {
                name: b"crxLoadRaw()",
                file: |strips| synthetic_split::canon_cr3(Cr3Encoding::Mixed, strips),
                strip: noise,
                strip_bytes: 1 << 13,
                sample_count: 96 * 64,
                jobs: 4 + 32,
                damaged: vec![0x3f; 1 << 13],
                error: LibrawError::CorruptData,
            },
            Case {
                name: b"panasonicC8_load_raw()",
                file: |strips| synthetic_split::panasonic_rw2(strips),
                strip: noise,
                strip_bytes: 1 << 13,
                sample_count: 4 * 64 * 32,
                jobs: 4,
                damaged: vec![0xff; 8],
                error: LibrawError::Unpack(LibrawCode::IoError),
            },
        ];
        let unpacked = |file: Vec<u8>| {
            let mut libraw = Libraw::open(file, &CancelToken::never()).unwrap();
            libraw.unpack().map(|()| libraw)
        };
        for (idx, case) in cases.into_iter().enumerate() {
            let mut strips = [1, 2, 3, 4].map(|seed| (case.strip)(seed, case.strip_bytes));
            let file = (case.file)(&strips);
            let libraw = unpacked(file.clone()).unwrap();
            assert_eq!(libraw.codec_facts().name, case.name, "{idx}");
            let samples = libraw.raw_image().unwrap();
            assert_eq!(samples.len(), case.sample_count, "{idx}");
            assert_eq!(samples, decoded_in_order(&file).unwrap(), "{idx}");
            JOBS.store(0, Ordering::Relaxed);
            // SAFETY: `backwards` runs each job once, and the handle is given away.
            let last_first = unsafe { decoded_by(shim::libraw_lumos_init(backwards), &file) };
            assert_eq!(samples, last_first.unwrap(), "{idx}");
            assert_eq!(JOBS.load(Ordering::Relaxed), case.jobs, "{idx}");
            for at in 1..4 {
                strips.swap(at - 1, at);
                let exchanged = decoded_in_order(&(case.file)(&strips)).unwrap();
                assert_ne!(samples, exchanged, "{idx}, {at}");
                strips.swap(at - 1, at);
            }

            strips[2].clone_from(&case.damaged);
            let one = (case.file)(&strips);
            strips.fill(case.damaged);
            let all = (case.file)(&strips);
            for (damaged, file) in [(1, one), (4, all)] {
                for _ in 0..20 {
                    let result = format!("{:?}", unpacked(file.clone()).map(|_| ()));
                    let expected = format!("Err({:?})", case.error);
                    assert_eq!(result, expected, "{idx}, {damaged} damaged");
                }
            }
        }
    }
}
