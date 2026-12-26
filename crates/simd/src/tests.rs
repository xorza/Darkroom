use std::any;
use std::f32::consts::FRAC_1_SQRT_2;
use std::f64::consts::PI;

use crate::backend::portable::Portable;
use crate::f32x8::{F32_LANES, F32x8};
use crate::f64x4::{F64_LANES, F64x4};
use crate::full_scale::FullScale;
use crate::halves::Halves;
use crate::i32x8::I32x8;
use crate::isa::Isa;
use crate::isa_tier::IsaTier;
use crate::kernel::Kernel;
use crate::mask8::Mask8;
use crate::math::{ASINH_LOG_FROM, Math};
use crate::u8x32::U8x32;
use crate::u16x16::U16x16;

/// Rows that put every special value against every other: signed zeros, NaN, infinities,
/// subnormals, and ordinary values of both signs and many magnitudes.
const ROWS: [[f32; F32_LANES]; 4] = [
    [
        1.5,
        -2.25,
        0.0,
        -0.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1e-40,
    ],
    [-0.0, 0.0, f32::NAN, 3.0, 1.0, f32::INFINITY, 7.5, -1e-40],
    [1e30, -1e-30, 0.1, 0.2, 0.3, 1.0e7, -3.0, 6.0],
    [1.0, 1.0, 1.0, -1.0, f32::NAN, 0.5, 2.0, 1e-38],
];

/// f64 lanes past what an f32 widens to: subnormals and the far normal range of both signs, both
/// infinities and both zeros.
const F64_ROWS: [[f64; F64_LANES]; 2] = [
    [1e-310, -1e-310, 1e300, -1e300],
    [f64::INFINITY, f64::NEG_INFINITY, -0.0, 0.0],
];

/// Bytes at both ends and the middle of the range, in every lane position.
const BYTES: [u8; 32] = [
    0, 1, 2, 127, 128, 129, 254, 255, 3, 64, 200, 17, 250, 251, 8, 99, 255, 0, 128, 7, 1, 254, 33,
    44, 55, 66, 77, 88, 99, 111, 222, 233,
];

/// Words at both ends, at the byte boundary, at the sign boundary, and at the products that carry
/// into the high half.
const WORDS: [[u16; 16]; 2] = [
    [
        0, 1, 255, 256, 257, 32767, 32768, 65535, 65280, 65281, 4096, 1000, 12345, 54321, 2, 40000,
    ],
    [
        65535, 65535, 2, 255, 65281, 2, 2, 65535, 257, 65281, 16, 64, 7, 3, 32768, 40000,
    ],
];

/// f32 lanes that round across ties, below zero, about 255, past every full scale, and NaN.
const ROUNDED_F32: [f32; 8] = [0.5, 1.5, -0.5, f32::NAN, 254.5, 255.4, 1e30, 65534.5];

/// f64 lanes that round across ties, below zero, about both full scales and past them, and NaN.
const ROUNDED: [[f64; 4]; 2] = [[0.5, 1.5, 2.5, -0.5], [f64::NAN, 254.5, 65535.4, 1e30]];

/// `i32` lanes past the `u16` range both ways, at `i32`'s ends, and beside the luma weights.
const INTS: [[i32; 8]; 2] = [
    [0, -1, 65535, 65536, i32::MAX, i32::MIN, 16_777_217, -70],
    [13_933, 46_871, 4_732, 255, 256, -65536, 70_000, 3],
];

/// Indices before, inside and past a sixteen-entry table, at `i32`'s ends; as byte offsets into
/// [`GATHER_BYTES`], 15 reads its last four bytes and 16 its last three.
const GATHER_IDX: [i32; 8] = [0, 15, 16, -1, 7, i32::MIN, i32::MAX, 3];

const GATHER_BYTES: [u8; 19] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x10,
    0xF1, 0xF2, 0xF3,
];

const TABLE: [f32; 16] = [
    10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 20.0, 21.0, 22.0, 23.0, 24.0, 25.0,
];

/// Starts of eight elements in a table of twelve: lane 4 reads its last eight, and lane 7 one past
/// its end.
const WINDOW_STARTS: [i32; 8] = [0, 1, 2, 3, 4, 0, 1, 5];

/// Offsets of four bytes in a table of twelve: lane 6 reads its last four, and lane 7 one past its
/// end.
const WINDOW_OFFSETS: [i32; 8] = [0, 1, 2, 3, 4, 5, 8, 9];

/// The luma weights, whose sums over [`TIED`] land halfway between two bytes.
const LUMA: [u16; 3] = [13_933, 46_871, 4_732];

/// Three pixels under [`LUMA`]: `252 · 46871 + 73 · 4732 = 185.5 · 2¹⁶` goes to the even 186, and
/// one more in each channel, 186.5, to the same; white is 255.
const TIED: [[u8; 3]; 3] = [[0, 252, 73], [1, 253, 74], [255, 255, 255]];

/// Thirty-two pixels of `N` bytes, [`TIED`] in turn, a fourth byte 9.
fn tied_pixels<const N: usize, const G: usize>() -> [u8; G] {
    std::array::from_fn(|idx| TIED[idx / N % 3].get(idx % N).copied().unwrap_or(9))
}

/// What one op produced, every lane widened to f64 (exactly, NaN to NaN).
#[derive(Debug)]
struct Outcome {
    op: String,
    lanes: Vec<f64>,
}

/// Every op of the vector traits, and every [`Math`] function, over every pair of [`ROWS`].
#[derive(Debug)]
struct Battery;

impl Kernel for Battery {
    type Output = Vec<Outcome>;

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) -> Vec<Outcome> {
        let mut out = Vec::new();
        let mut f32s = |op: String, v: S::F32| {
            out.push(Outcome {
                op,
                lanes: v.to_array().map(f64::from).to_vec(),
            });
        };
        let mut f64s = Vec::new();
        let mut u16s = Vec::new();
        let mut i32s = Vec::new();
        let mut scalars = Vec::new();

        for (i, a) in ROWS.iter().enumerate() {
            let va = isa.load_f32(a);
            f32s(format!("sqrt {i}"), va.sqrt());
            f32s(format!("floor {i}"), va.floor());
            f32s(format!("abs {i}"), va.abs());
            let split = va.frexp();
            f32s(format!("frexp mantissa {i}"), split.mantissa);
            f32s(format!("frexp exponent {i}"), split.exponent);
            f32s(format!("ln {i}"), isa.ln_f32(va));
            let bounds = isa.load_f32(&[1.0, 0.5, 2.0, f32::INFINITY, 1e-40, 3.0, 1e30, 0.25]);
            f32s(format!("min positive {i}"), va.min_positive(bounds));
            f32s(format!("spread fourth {i}"), va.spread_fourth());
            f32s(format!("asinh {i}"), isa.asinh_f32(va));
            f32s(format!("exp {i}"), isa.exp_f32(va));
            f32s(format!("exp_m1 {i}"), isa.exp_m1_f32(va));
            f32s(format!("ln_1p {i}"), isa.ln_1p_f32(va));
            f32s(format!("lookup {i}"), isa.lookup_f32(&TABLE, va));
            f32s(
                format!("lookup scaled {i}"),
                isa.lookup_f32(&TABLE, va * isa.splat_f32(5.3)),
            );
            f32s(format!("partial load {i}"), isa.load_f32_partial(&a[..5]));
            let mut stored = [7.0f32; 3];
            va.store_partial(&mut stored);
            f32s(format!("partial store {i}"), isa.load_f32_partial(&stored));
            scalars.push((format!("reduce {i}"), f64::from(va.reduce_sum())));

            let halves = va.widen();
            for (half, v) in [("low", halves.low), ("high", halves.high)] {
                f64s.push((format!("widen {half} {i}"), v));
                f64s.push((format!("sqrt {half} {i}"), v.sqrt()));
                f64s.push((format!("floor {half} {i}"), v.floor()));
                f64s.push((format!("exp {half} {i}"), isa.exp_f64(v)));
                f64s.push((format!("ln {half} {i}"), isa.ln_f64(v)));
                let split = v.frexp();
                f64s.push((format!("frexp mantissa {half} {i}"), split.mantissa));
                f64s.push((format!("frexp exponent {half} {i}"), split.exponent));
                scalars.push((format!("reduce {half} {i}"), v.reduce_sum()));
            }

            for (j, b) in ROWS.iter().enumerate() {
                let vb = isa.load_f32(b);
                let vc = isa.load_f32(&ROWS[(i + j + 1) % ROWS.len()]);
                f32s(format!("{i} + {j}"), va + vb);
                f32s(format!("{i} - {j}"), va - vb);
                f32s(format!("{i} * {j}"), va * vb);
                f32s(format!("{i} / {j}"), va / vb);
                f32s(format!("{i} mul_add {j}"), va.mul_add(vb, vc));
                f32s(format!("{i} max {j}"), va.max(vb));
                f32s(format!("{i} copysign {j}"), va.copysign(vb));
                f32s(format!("{i} min {j}"), va.min(vb));
                f32s(format!("{i} gt {j}"), va.lanes_gt(vb).select(va, vb));
                f32s(format!("{i} lt {j}"), va.lanes_lt(vb).select(va, vb));
                f32s(format!("{i} eq {j}"), va.lanes_eq(vb).select(va, vb));
                f32s(format!("{i} keep {j}"), va.lanes_gt(vb).keep(va));
                f32s(
                    format!("{i} and {j}"),
                    va.lanes_gt(vb).and(vc.lanes_lt(va)).select(va, vc),
                );
                f32s(
                    format!("{i} or {j}"),
                    va.lanes_gt(vb).or(vc.lanes_lt(va)).select(va, vc),
                );
                for (name, mask) in [
                    ("gt", va.lanes_gt(vb)),
                    ("lt", va.lanes_lt(vb)),
                    ("eq", va.lanes_eq(vb)),
                ] {
                    scalars.push((format!("{i} {name} {j} bits"), f64::from(mask.to_bitmask())));
                }

                let (wa, wb, wc) = (va.widen().high, vb.widen().low, vc.widen().high);
                f64s.push((format!("{i} + {j} f64"), wa + wb));
                f64s.push((format!("{i} - {j} f64"), wa - wb));
                f64s.push((format!("{i} * {j} f64"), wa * wb));
                f64s.push((format!("{i} / {j} f64"), wa / wb));
                f64s.push((format!("{i} mul_add {j} f64"), wa.mul_add(wb, wc)));
                f64s.push((format!("{i} max {j} f64"), wa.max(wb)));
                f64s.push((format!("{i} min {j} f64"), wa.min(wb)));
            }
        }

        // Values f64 holds and no f32 does — subnormals, the far normal range — beside both
        // infinities and both zeros, which the widened rows above never reach.
        for (i, row) in F64_ROWS.iter().enumerate() {
            let v = isa.load_f64(row);
            f64s.push((format!("f64 row sqrt {i}"), v.sqrt()));
            f64s.push((format!("f64 row floor {i}"), v.floor()));
            f64s.push((format!("f64 row exp {i}"), isa.exp_f64(v)));
            f64s.push((format!("f64 row ln {i}"), isa.ln_f64(v)));
            let split = v.frexp();
            f64s.push((format!("f64 row frexp mantissa {i}"), split.mantissa));
            f64s.push((format!("f64 row frexp exponent {i}"), split.exponent));
            scalars.push((format!("f64 row reduce {i}"), v.reduce_sum()));
            for (j, other) in F64_ROWS.iter().enumerate() {
                let w = isa.load_f64(other);
                f64s.push((format!("f64 row {i} max {j}"), v.max(w)));
                f64s.push((format!("f64 row {i} min {j}"), v.min(w)));
                f64s.push((format!("f64 row {i} mul_add {j}"), v.mul_add(w, v)));
                f64s.push((format!("f64 row {i} / {j}"), v / w));
            }
        }

        let concatenated: Vec<f32> = ROWS.concat();
        for start in [0, 3, concatenated.len() - F32_LANES] {
            f32s(
                format!("load at {start}"),
                isa.load_f32_at(&concatenated, start),
            );
        }
        let pixels: [u8; 128] = std::array::from_fn(|i| (i * 7 + i / 3) as u8);
        let rgb: &[u8; 96] = pixels[..96].try_into().unwrap();
        let mut out3 = [0u8; 96];
        isa.drop_fourth_u8(&pixels, &mut out3);
        scalars.extend(out3.map(|byte| ("drop fourth".to_string(), f64::from(byte))));
        let mut out4 = [0u8; 128];
        isa.append_fourth_u8(rgb, 77, &mut out4);
        scalars.extend(out4.map(|byte| ("append fourth".to_string(), f64::from(byte))));
        for weights in [LUMA, [32_767, 0, 32_767], [0, 65_534, 2], [1, 1, 1]] {
            for (name, sums) in [
                ("weighted sum3", isa.weighted_sum3_u8(rgb, weights)),
                (
                    "weighted sum3 of4",
                    isa.weighted_sum3_of4_u8(&pixels, weights),
                ),
            ] {
                let mut lanes = [0u8; 32];
                sums.store(&mut lanes);
                scalars.extend(lanes.map(|byte| (format!("{name} {weights:?}"), f64::from(byte))));
            }
        }
        for sums in [
            isa.weighted_sum3_u8(&tied_pixels::<3, 96>(), LUMA),
            isa.weighted_sum3_of4_u8(&tied_pixels::<4, 128>(), LUMA),
        ] {
            let mut lanes = [0u8; 32];
            sums.store(&mut lanes);
            scalars.extend(lanes.map(|byte| ("weighted tie".to_string(), f64::from(byte))));
        }
        let channels = [
            isa.load_u8(&BYTES),
            isa.splat_u8(9),
            isa.load_u8(&pixels[32..64].try_into().unwrap()),
        ];
        isa.store_interleaved_u8(channels, &mut out3);
        scalars.extend(out3.map(|byte| ("rgb store".to_string(), f64::from(byte))));
        isa.store_interleaved_u8(
            [channels[2], channels[0], isa.splat_u8(255), channels[1]],
            &mut out4,
        );
        scalars.extend(out4.map(|byte| ("rgba store".to_string(), f64::from(byte))));

        let bytes = isa.load_u8(&BYTES);
        let mut stored = [0u8; 32];
        bytes.store(&mut stored);
        scalars.extend(stored.map(|byte| ("u8 store".to_string(), f64::from(byte))));
        let words = bytes.widen();
        for (half, v) in [("low", words.low), ("high", words.high)] {
            u16s.push((format!("u8 widen {half}"), v));
        }
        let [a, b] = WORDS.map(|words| isa.load_u16(&words));
        u16s.push(("u16 add".to_string(), a + b));
        u16s.push(("u16 mul_low".to_string(), a.mul_low(b)));
        u16s.push(("u16 mul_high".to_string(), a.mul_high(b)));
        u16s.push(("u16 shift 1".to_string(), a.shift_right::<1>()));
        u16s.push(("u16 shift 8".to_string(), a.shift_right::<8>()));
        u16s.push(("u16 shift 15".to_string(), a.shift_right::<15>()));
        u16s.push(("u16 splat".to_string(), isa.splat_u16(40_000)));
        let mut narrowed = [0u8; 32];
        a.shift_right::<8>()
            .narrow_u8(b.shift_right::<8>())
            .store(&mut narrowed);
        scalars.extend(narrowed.map(|byte| ("u16 narrow_u8".to_string(), f64::from(byte))));
        let ints = a.widen();
        let loaded = INTS.map(|lanes| isa.load_i32(&lanes));
        let ties = isa.load_f32(&ROUNDED_F32);
        // The extremes a round meets: both infinities, both zeros, and ties below the top.
        let extremes = isa.load_f32(&[
            f32::INFINITY,
            f32::NEG_INFINITY,
            -0.0,
            2.5,
            3.5,
            16_777_216.0,
            -1e30,
            0.5,
        ]);
        let to_words = isa.round_clamped_f32_to_i32(ties, FullScale::U16);
        for (name, v) in [
            ("u16 widen low", ints.low),
            ("u16 widen high", ints.high),
            (
                "round f32 to a byte",
                isa.round_clamped_f32_to_i32(ties, FullScale::U8),
            ),
            ("round f32 to a word", to_words),
            (
                "round f32 extremes to a byte",
                isa.round_clamped_f32_to_i32(extremes, FullScale::U8),
            ),
            (
                "round f32 extremes to a word",
                isa.round_clamped_f32_to_i32(extremes, FullScale::U16),
            ),
            ("loaded", loaded[0]),
            ("loaded weights", loaded[1]),
        ] {
            i32s.push((name.to_string(), v));
            f32s(format!("{name} to_f32"), v.to_f32());
        }
        u16s.push(("i32 narrow_u16".to_string(), ints.high.narrow_u16(to_words)));
        let [x, y] = loaded;
        i32s.push(("i32 add".to_string(), x + y));
        i32s.push(("i32 mul".to_string(), x * y));
        i32s.push(("i32 and".to_string(), x & y));
        i32s.push(("i32 shift 1".to_string(), x.shift_right::<1>()));
        i32s.push(("i32 shift 8".to_string(), x.shift_right::<8>()));
        i32s.push(("i32 shift 31".to_string(), x.shift_right::<31>()));
        i32s.push(("i32 splat".to_string(), isa.splat_i32(-7)));
        // Integers f32 holds exactly, at both ends of `i32`'s range and around zero.
        let end = -(i32::MIN as f32);
        let integral = [
            -end,
            -16_777_216.0,
            -1.0,
            -0.0,
            0.0,
            1.0,
            16_777_216.0,
            end - 128.0,
        ];
        i32s.push(("f32 to_i32".to_string(), isa.load_f32(&integral).to_i32()));
        let gather_idx = isa.load_i32(&GATHER_IDX);
        // Every lane's eight elements in each table, so the hardware Isas take their fast path.
        let whole_starts = isa.load_i32(&[0, 8, 4, 6, 1, 2, 3, 5]);
        let second = isa.load_f32(&ROWS[3]).lanes_gt(isa.splat_f32(0.75));
        for (name, valid) in [
            ("all", isa.splat_f32(0.0).lanes_eq(isa.splat_f32(0.0))),
            ("some", isa.load_f32(&ROWS[2]).lanes_gt(isa.splat_f32(0.15))),
            ("none", isa.splat_f32(0.0).lanes_gt(isa.splat_f32(0.0))),
        ] {
            i32s.push((
                format!("gather u32 {name}"),
                isa.gather_u32_le(&GATHER_BYTES, gather_idx, valid),
            ));
            for (starts, idx) in [("edges", gather_idx), ("whole", whole_starts)] {
                let pairs = [
                    isa.gather_pair_f32::<4>(&TABLE, idx, valid, second),
                    isa.gather_pair_f32::<3>(&TABLE, idx, second, valid),
                ];
                for (split, samples) in pairs.into_iter().enumerate() {
                    for (k, sample) in samples.into_iter().enumerate() {
                        f32s(format!("pair f32 {split} {starts} {name} {k}"), sample);
                    }
                }
                let pairs = [
                    isa.gather_pair_u16::<4>(&WORDS[0], idx, valid, second),
                    isa.gather_pair_u16::<3>(&WORDS[0], idx, second, valid),
                ];
                for (split, samples) in pairs.into_iter().enumerate() {
                    for (k, sample) in samples.into_iter().enumerate() {
                        i32s.push((format!("pair u16 {split} {starts} {name} {k}"), sample));
                    }
                }
                i32s.push((
                    format!("gather u32 {starts} {name}"),
                    isa.gather_u32_le(&GATHER_BYTES, idx, valid),
                ));
            }
            i32s.push((
                format!("gather u32 empty {name}"),
                isa.gather_u32_le(&[], gather_idx, valid),
            ));
        }
        // Every lane valid over a window of a longer table, so a read past the window's end is a
        // wrong value inside the allocation.
        let every = isa.splat_f32(0.0).lanes_eq(isa.splat_f32(0.0));
        let starts = isa.load_i32(&WINDOW_STARTS);
        for (k, sample) in isa
            .gather_pair_f32::<4>(&TABLE[..12], starts, every, every)
            .into_iter()
            .enumerate()
        {
            f32s(format!("pair f32 window {k}"), sample);
        }
        for (k, sample) in isa
            .gather_pair_f32::<4>(&TABLE[..7], isa.splat_i32(0), every, every)
            .into_iter()
            .enumerate()
        {
            f32s(format!("pair f32 short {k}"), sample);
        }
        for (k, sample) in isa
            .gather_pair_u16::<4>(&WORDS[0][..12], starts, every, every)
            .into_iter()
            .enumerate()
        {
            i32s.push((format!("pair u16 window {k}"), sample));
        }
        i32s.push((
            "gather u32 window".to_string(),
            isa.gather_u32_le(&GATHER_BYTES[..12], isa.load_i32(&WINDOW_OFFSETS), every),
        ));
        let [c0, c1, c2] = [&ROWS[0], &ROWS[1], &ROWS[2]].map(|row| isa.load_f32(row));
        let mut rgba = [0.0f32; 32];
        isa.store_interleaved_f32::<4, 32>([c0, c1, c2, isa.splat_f32(-3.5)], &mut rgba);
        scalars.extend(rgba.map(|sample| ("rgba f32 store".to_string(), f64::from(sample))));
        let mut rgb = [0.0f32; 24];
        isa.store_interleaved_f32::<3, 24>([c2, c0, c1], &mut rgb);
        scalars.extend(rgb.map(|sample| ("rgb f32 store".to_string(), f64::from(sample))));
        let [w0, w1] = [ints.low, ints.high];
        let w2 = isa.load_i32(&[0, 65535, 1, 32768, 7, 255, 256, 40000]);
        let mut rgba = [0u16; 32];
        isa.store_interleaved_u16::<4, 32>([w2, w0, w1, isa.splat_i32(9)], &mut rgba);
        scalars.extend(rgba.map(|word| ("rgba u16 store".to_string(), f64::from(word))));
        let mut rgb = [0u16; 24];
        isa.store_interleaved_u16::<3, 24>([w1, w2, w0], &mut rgb);
        scalars.extend(rgb.map(|word| ("rgb u16 store".to_string(), f64::from(word))));
        for (scale, values) in [
            (FullScale::U8, BYTES.map(f32::from).to_vec()),
            (
                FullScale::U16,
                WORDS.concat().into_iter().map(f32::from).collect(),
            ),
        ] {
            for chunk in values.chunks(F32_LANES) {
                f32s(
                    "div full scale".to_string(),
                    isa.div_full_scale(isa.load_f32_partial(chunk), scale),
                );
            }
        }
        i32s.push((
            "u8 as i32".to_string(),
            isa.load_u8_as_i32(BYTES[20..28].try_into().unwrap()),
        ));
        u16s.push((
            "i32 narrow_u16 widened".to_string(),
            ints.low.narrow_u16(ints.high),
        ));
        let quads = ROUNDED.map(|lanes| isa.load_f64(&lanes));
        let (ordered, swapped) = (
            Halves {
                low: quads[0],
                high: quads[1],
            },
            Halves {
                low: quads[1],
                high: quads[0],
            },
        );
        // The extremes a round meets: both infinities and both zeros, and ties at the top.
        let extremes = Halves {
            low: isa.load_f64(&[f64::INFINITY, f64::NEG_INFINITY, -0.0, 0.0]),
            high: isa.load_f64(&[65535.5, 65534.5, 3.5, 2.5]),
        };
        u16s.push((
            "round u16".to_string(),
            isa.round_clamped_f64_to_u16([ordered, swapped]),
        ));
        u16s.push((
            "round u16 extremes".to_string(),
            isa.round_clamped_f64_to_u16([extremes, ordered]),
        ));
        let mut narrowed = [0u8; 32];
        isa.round_clamped_f64_to_u8([ordered, swapped, extremes, ordered])
            .store(&mut narrowed);
        scalars.extend(narrowed.map(|byte| ("round u8".to_string(), f64::from(byte))));
        let mut narrowed = [0u8; 32];
        isa.narrow_i32_to_u8([
            words.low.widen().low,
            words.high.widen().high,
            words.low.widen().high,
            words.high.widen().low,
        ])
        .store(&mut narrowed);
        scalars.extend(narrowed.map(|byte| ("i32 narrow_u8".to_string(), f64::from(byte))));

        let integers = isa.load_f64(&[-1022.0, -1.0, 0.0, 1023.0]);
        f64s.push(("pow2i".to_string(), integers.pow2i()));
        f64s.push((
            "f64 partial load".to_string(),
            isa.load_f64_partial(&[1.0, -2.0, 3.0]),
        ));

        out.extend(f64s.into_iter().map(|(op, v)| Outcome {
            op,
            lanes: v.to_array().to_vec(),
        }));
        out.extend(u16s.into_iter().map(|(op, v): (String, S::U16)| Outcome {
            op,
            lanes: v.to_array().map(f64::from).to_vec(),
        }));
        out.extend(i32s.into_iter().map(|(op, v): (String, S::I32)| Outcome {
            op,
            lanes: v.to_array().map(f64::from).to_vec(),
        }));
        out.extend(scalars.into_iter().map(|(op, value)| Outcome {
            op,
            lanes: vec![value],
        }));
        out
    }
}

/// Each lane the same value: the same bits, or NaN on both sides. Rust, like IEEE 754, leaves a
/// NaN's sign and payload to the hardware, so they are not part of any op's result.
fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

/// Every hardware tier computes what `Portable` computes, op by op and lane by lane; with the
/// `Portable` semantics pinned below, a kernel's output is the same on every CPU.
#[test]
fn every_tier_matches_portable_lane_for_lane() {
    let reference = Battery.run(Portable::new());
    for tier in IsaTier::supported() {
        let outcomes = tier.run(Battery);
        assert_eq!(outcomes.len(), reference.len(), "{tier}");
        for (got, want) in outcomes.iter().zip(&reference) {
            assert_eq!(got.op, want.op);
            assert!(
                got.lanes.len() == want.lanes.len()
                    && got.lanes.iter().zip(&want.lanes).all(|(&g, &w)| same(g, w)),
                "{tier} {}: {:?} vs Portable {:?}",
                got.op,
                got.lanes,
                want.lanes
            );
        }
    }
}

/// `max` and `min` are one compare-swap, `a > b ? (b, a) : (a, b)`: an unordered pair or two
/// zeros leave both where they are, so `max` takes the second operand and `min` the first.
#[test]
fn max_and_min_are_a_compare_swap() {
    let isa = Portable::new();
    let pair = |a: f32, b: f32| {
        let (va, vb) = (isa.splat_f32(a), isa.splat_f32(b));
        [va.max(vb).to_array()[0], va.min(vb).to_array()[0]]
    };
    assert_eq!(pair(2.0, 1.0), [2.0, 1.0]);
    assert_eq!(pair(1.0, 2.0), [2.0, 1.0]);
    let [max, min] = pair(f32::NAN, 1.0);
    assert!(max == 1.0 && min.is_nan());
    let [max, min] = pair(1.0, f32::NAN);
    assert!(max.is_nan() && min == 1.0);
    let [max, min] = pair(-0.0, 0.0);
    assert_eq!(
        [max.to_bits(), min.to_bits()],
        [0.0f32.to_bits(), (-0.0f32).to_bits()]
    );
    let [max, min] = pair(0.0, -0.0);
    assert_eq!(
        [max.to_bits(), min.to_bits()],
        [(-0.0f32).to_bits(), 0.0f32.to_bits()]
    );
}

/// The folds pair lanes in their stated order, which these witnesses tell apart from any other.
///
/// f32: lanes `i` and `i + 4` first, `(1e8 − 1e8) + (1 + 1)` and twice `1 + 1`, so 6 exactly; a
/// left-to-right sum loses each 1 against 1e8 (whose ULP is 8) and ends at 3. f64:
/// `(1e17 − 1e17) + (1 + 1)` is 2; pairing lanes 0 and 2 instead loses the 1 against 1e17 (ULP 16)
/// and gives 0.
#[test]
fn reductions_fold_in_their_stated_order() {
    let isa = Portable::new();
    let lanes = [1e8, 1.0, 1.0, 1.0, -1e8, 1.0, 1.0, 1.0];
    assert_eq!(isa.load_f32(&lanes).reduce_sum(), 6.0);
    assert_eq!(lanes.iter().sum::<f32>(), 3.0);
    let lanes = [1e17, -1e17, 1.0, 1.0];
    assert_eq!(isa.load_f64(&lanes).reduce_sum(), 2.0);
    assert_eq!((lanes[0] + lanes[2]) + (lanes[1] + lanes[3]), 0.0);
}

/// A lookup clamps before it truncates: below the table and NaN read entry 0, past it the last
/// entry, and a fraction its floor.
#[test]
fn lookup_clamps_into_the_table() {
    let isa = Portable::new();
    let idx = isa.load_f32(&[-5.0, f32::NAN, 2.7, 15.0, 15.99, 16.0, 1e9, f32::INFINITY]);
    assert_eq!(
        isa.lookup_f32(&TABLE, idx).to_array(),
        [10.0, 10.0, 12.0, 25.0, 25.0, 25.0, 25.0, 25.0]
    );
}

#[test]
#[should_panic(expected = "a lookup table holds 1 to 2^24 entries, not 0")]
fn lookup_rejects_an_empty_table() {
    let isa = Portable::new();
    let _ = isa.lookup_f32(&[], isa.splat_f32(0.0));
}

/// A gather reads the lanes its mask sets, and 0 in every other and outside the table: lane 7's
/// mask is clear, and `i32::MIN` and `i32::MAX` lie far outside both tables. The byte
/// gather reads four bytes little-endian at offsets 0, 15 and 7, and at 16 the last three, zero
/// above them. The pair gather of sixteen reads entries 0–7 and 7–14, from 15 the last alone,
/// from −1 the first three after the one before the table, and from 16 nothing, each lane's
/// samples transposed into the eight vectors; its second mask holds lane 4 alone, so lanes 0 and
/// 3 read their first four.
#[test]
fn gather_reads_only_valid_lanes_inside_the_table() {
    let isa = Portable::new();
    let valid = isa
        .load_f32(&[1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0])
        .lanes_gt(isa.splat_f32(0.0));
    let mut lanes = [0; 8];
    isa.gather_u32_le(&GATHER_BYTES, isa.load_i32(&GATHER_IDX), valid)
        .store(&mut lanes);
    assert_eq!(
        lanes.map(i32::cast_unsigned),
        [
            0x0403_0201,
            0xF3F2_F110,
            0x00F3_F2F1,
            0,
            0x0B0A_0908,
            0,
            0,
            0
        ]
    );
    let second = isa
        .load_f32(&[0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
        .lanes_gt(isa.splat_f32(0.0));
    let samples = isa
        .gather_pair_f32::<4>(&TABLE, isa.load_i32(&GATHER_IDX), valid, second)
        .map(F32x8::to_array);
    let expected: [[f32; 8]; 8] = std::array::from_fn(|k| {
        let first = if k < 4 { 10.0 + k as f32 } else { 0.0 };
        let past_first = if k == 0 { 25.0 } else { 0.0 };
        let before_first = if (1..4).contains(&k) {
            9.0 + k as f32
        } else {
            0.0
        };
        [
            first,
            past_first,
            0.0,
            before_first,
            17.0 + k as f32,
            0.0,
            0.0,
            0.0,
        ]
    });
    assert_eq!(samples, expected);
}

/// A gather stops at its table's end, though the allocation goes on: each table is a window of a
/// longer array, whose next element a read past the end would give. Lane 4 of the pairs holds the
/// window's last eight, and lane 7 its last seven and a 0, where the f32s go on with 22 and the
/// words with 12345. The bytes from offset 9 are three and a 0, where the array goes on with 0x0D.
/// A table of seven gives its seven, with 17 past it.
#[test]
fn a_gather_stops_at_the_end_of_a_window() {
    let isa = Portable::new();
    let every = isa.splat_f32(0.0).lanes_eq(isa.splat_f32(0.0));
    let starts = isa.load_i32(&WINDOW_STARTS);
    let pairs = isa
        .gather_pair_f32::<4>(&TABLE[..12], starts, every, every)
        .map(F32x8::to_array);
    assert_eq!(
        pairs.map(|sample| sample[4]),
        [14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 20.0, 21.0]
    );
    assert_eq!(
        pairs.map(|sample| sample[7]),
        [15.0, 16.0, 17.0, 18.0, 19.0, 20.0, 21.0, 0.0]
    );
    let words = isa
        .gather_pair_u16::<4>(&WORDS[0][..12], starts, every, every)
        .map(I32x8::to_array);
    assert_eq!(
        words.map(|sample| sample[4]),
        [257, 32767, 32768, 65535, 65280, 65281, 4096, 1000]
    );
    assert_eq!(
        words.map(|sample| sample[7]),
        [32767, 32768, 65535, 65280, 65281, 4096, 1000, 0]
    );
    let bytes = isa
        .gather_u32_le(&GATHER_BYTES[..12], isa.load_i32(&WINDOW_OFFSETS), every)
        .to_array();
    assert_eq!([bytes[6], bytes[7]], [0x0C0B_0A09, 0x000C_0B0A]);
    let short = isa
        .gather_pair_f32::<4>(&TABLE[..7], isa.splat_i32(0), every, every)
        .map(F32x8::to_array);
    assert_eq!(
        short.map(|sample| sample[0]),
        [10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 0.0]
    );
}

/// A weighted sum halfway between two bytes goes to the even one, of three bytes a pixel and of
/// four; every tier then matches these through [`Battery`].
#[test]
fn a_tied_weighted_sum_goes_to_the_even_byte() {
    let isa = Portable::new();
    let expected: [u8; 32] = std::array::from_fn(|pixel| [186, 186, 255][pixel % 3]);
    for sums in [
        isa.weighted_sum3_u8(&tied_pixels::<3, 96>(), LUMA),
        isa.weighted_sum3_of4_u8(&tied_pixels::<4, 128>(), LUMA),
    ] {
        let mut lanes = [0u8; 32];
        sums.store(&mut lanes);
        assert_eq!(lanes, expected);
    }
}

/// The scale divide is the divide, bit for bit, for every integer of `[0, 255]` over 255 and of
/// `[0, 65535]` over 65535, on every tier: the reciprocal's product alone errs on 126 and 512 of
/// them.
#[test]
fn scale_divide_is_the_divide_for_every_byte_and_word() {
    #[derive(Debug)]
    struct Quotients(FullScale);

    impl Kernel for Quotients {
        type Output = usize;

        #[inline(always)]
        fn run<S: Isa>(self, isa: S) -> usize {
            let divisor = self.0.divisor();
            let top = match self.0 {
                FullScale::U8 => u16::from(u8::MAX),
                FullScale::U16 => u16::MAX,
            };
            let values: Vec<f32> = (0..=top).map(f32::from).collect();
            let mut mismatches = 0;
            for chunk in values.chunks(F32_LANES) {
                let got = isa.div_full_scale(isa.load_f32_partial(chunk), self.0);
                mismatches += chunk
                    .iter()
                    .zip(got.to_array())
                    .filter(|&(&v, got)| got.to_bits() != (v / divisor).to_bits())
                    .count();
            }
            mismatches
        }
    }

    for tier in IsaTier::supported() {
        for scale in [FullScale::U8, FullScale::U16] {
            assert_eq!(tier.run(Quotients(scale)), 0, "{tier}, {scale:?}");
        }
    }
}

/// Lane `i` lands at bit `i`: lanes 2 and 7 set are `0b1000_0100`.
#[test]
fn bitmask_puts_lane_i_at_bit_i() {
    let isa = Portable::new();
    let lanes = isa.load_f32(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    assert_eq!(lanes.lanes_gt(isa.splat_f32(0.5)).to_bitmask(), 0b1000_0100);
}

/// `exp` is within 2ε relative over the whole range it takes, −708 to 709, on every tier.
#[test]
fn exp_is_accurate_across_the_normal_range() {
    #[derive(Debug)]
    struct Exp<'a>(&'a [f64]);

    impl Kernel for Exp<'_> {
        type Output = Vec<f64>;

        #[inline(always)]
        fn run<S: Isa>(self, isa: S) -> Vec<f64> {
            let (chunks, []) = self.0.as_chunks::<F64_LANES>() else {
                unreachable!("the sweep is whole vectors")
            };
            chunks
                .iter()
                .flat_map(|chunk| isa.exp_f64(isa.load_f64(chunk)).to_array())
                .collect()
        }
    }

    let mut xs: Vec<f64> = (-1416..=1418).map(|i| f64::from(i) * 0.5).collect();
    xs.extend([0.001, -0.001, 0.1, -0.1, PI, -PI]);
    xs.resize(xs.len().next_multiple_of(F64_LANES), 0.0);
    for tier in IsaTier::supported() {
        for (&x, got) in xs.iter().zip(tier.run(Exp(&xs))) {
            let want = libm::exp(x);
            let error = (got - want).abs() / want;
            assert!(
                error <= 2.0 * f64::EPSILON,
                "{tier} exp({x}) = {got}, {error:e} off"
            );
        }
    }
}

#[derive(Debug)]
struct IsaName;

impl Kernel for IsaName {
    type Output = &'static str;

    #[inline(always)]
    fn run<S: Isa>(self, _: S) -> &'static str {
        any::type_name::<S>()
    }
}

/// Dispatch runs on the widest tier: the last of the supported ones, which come narrowest first.
#[test]
fn dispatch_runs_on_the_widest_supported_tier() {
    let widest = IsaTier::supported()
        .last()
        .expect("Portable is always supported");
    assert_eq!(IsaName.dispatch(), widest.run(IsaName));
    assert_eq!(IsaTier::widest().run(IsaName), widest.run(IsaName));
}

/// `6 = 0.75 · 2³`, `1 = 0.5 · 2¹`, `0.1 = 0.8 · 2⁻³` in f32 lanes and in f64 ones, with the
/// smallest normal `0.5 · 2⁻¹⁰²¹` in f64; `2^n` is exact at both ends of the normal range, in f32
/// lanes and in f64 ones. On every tier.
#[test]
fn frexp_and_pow2i_split_and_build_powers_of_two() {
    #[derive(Debug)]
    struct Split;

    impl Kernel for Split {
        type Output = ([[f32; 3]; 2], [f32; F32_LANES], [[f64; F64_LANES]; 3]);

        #[inline(always)]
        fn run<S: Isa>(self, isa: S) -> Self::Output {
            let f32s = isa
                .load_f32(&[6.0, 1.0, 0.1, 1.0, 1.0, 1.0, 1.0, 1.0])
                .frexp();
            let f64s = isa.load_f64(&[6.0, 1.0, 0.1, f64::MIN_POSITIVE]).frexp();
            let first = |lanes: [f32; F32_LANES]| [lanes[0], lanes[1], lanes[2]];
            (
                [
                    first(f32s.mantissa.to_array()),
                    first(f32s.exponent.to_array()),
                ],
                isa.load_f32(&[-126.0, -1.0, 0.0, 127.0, 1.0, 2.0, -2.0, 23.0])
                    .pow2i()
                    .to_array(),
                [
                    f64s.mantissa.to_array(),
                    f64s.exponent.to_array(),
                    isa.load_f64(&[-1022.0, -1.0, 0.0, 1023.0])
                        .pow2i()
                        .to_array(),
                ],
            )
        }
    }

    for tier in IsaTier::supported() {
        assert_eq!(
            tier.run(Split),
            (
                [[0.75, 0.5, 0.1 / 0.125], [3.0, 1.0, -3.0]],
                [
                    f32::MIN_POSITIVE,
                    0.5,
                    1.0,
                    libm::ldexpf(1.0, 127),
                    2.0,
                    4.0,
                    0.25,
                    8_388_608.0
                ],
                [
                    [0.75, 0.5, 0.1 / 0.125, 0.5],
                    [3.0, 1.0, -3.0, -1021.0],
                    [f64::MIN_POSITIVE, 0.5, 1.0, libm::ldexp(1.0, 1023)],
                ]
            ),
            "{tier}"
        );
    }
}

/// `ln` holds 4e-16 relative, a few ulp, from the smallest normal to the largest finite value and
/// across the mantissa's switch at √½, on every tier; at 1 it is exactly 0.
#[test]
fn ln_f64_is_accurate_at_every_magnitude() {
    #[derive(Debug)]
    struct Ln<'a>(&'a [f64]);

    impl Kernel for Ln<'_> {
        type Output = Vec<f64>;

        #[inline(always)]
        fn run<S: Isa>(self, isa: S) -> Vec<f64> {
            let (chunks, []) = self.0.as_chunks::<F64_LANES>() else {
                unreachable!("the sweep is whole vectors")
            };
            chunks
                .iter()
                .flat_map(|chunk| isa.ln_f64(isa.load_f64(chunk)).to_array())
                .collect()
        }
    }

    let mut xs: Vec<f64> = (-1020..1020).map(|e| 1.37 * libm::ldexp(1.0, e)).collect();
    xs.extend((0..1000).map(|i| 0.5 + f64::from(i) * 5e-4));
    xs.extend([
        f64::MIN_POSITIVE,
        f64::MAX,
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2.next_up(),
        std::f64::consts::FRAC_1_SQRT_2.next_down(),
        1.0 + 1e-12,
        1.0 - 1e-12,
        PI,
    ]);
    xs.resize(xs.len().next_multiple_of(F64_LANES), 1.0);
    for tier in IsaTier::supported() {
        for (&x, got) in xs.iter().zip(tier.run(Ln(&xs))) {
            let want = libm::log(x);
            if want == 0.0 {
                assert_eq!(got, 0.0, "{tier} ln({x})");
            } else {
                let error = (got - want).abs() / want.abs();
                assert!(error < 4e-16, "{tier} ln({x}) = {got}, {error:e} off");
            }
        }
    }
}

/// `ln` holds ε relative from the smallest normal to the largest finite value, and `asinh` 2ε
/// at every magnitude from the smallest subnormal up — through `x → 0`, where the textbook
/// `ln(x + √(x² + 1))` loses its relative accuracy as `ε/x`, and past [`ASINH_LOG_FROM`] — on
/// every tier. A sweep of every positive finite f32 measured the worst at 0.68ε for `ln`, at
/// 2.797, and 1.91ε for `asinh`, at 1.26e-4, both in the sweep here. At 1 `ln` is exactly 0, and
/// at 0 `asinh`.
#[test]
fn ln_f32_and_asinh_f32_are_accurate_at_every_magnitude() {
    #[derive(Debug)]
    struct LnAsinh<'a>(&'a [f32]);

    impl Kernel for LnAsinh<'_> {
        type Output = Vec<[f32; 2]>;

        #[inline(always)]
        fn run<S: Isa>(self, isa: S) -> Vec<[f32; 2]> {
            let (chunks, []) = self.0.as_chunks::<F32_LANES>() else {
                unreachable!("the sweep is whole vectors")
            };
            chunks
                .iter()
                .flat_map(|chunk| {
                    let x = isa.load_f32(chunk);
                    let ln = isa.ln_f32(x).to_array();
                    let asinh = isa.asinh_f32(x).to_array();
                    (0..F32_LANES).map(move |lane| [ln[lane], asinh[lane]])
                })
                .collect()
        }
    }

    let mut xs: Vec<f32> = (-126..128).map(|e| 1.37 * libm::ldexpf(1.0, e)).collect();
    for exponent in -30..=30 {
        xs.extend(
            [1.0f32, 1.7, 3.3, 7.9].map(|mantissa| mantissa * libm::powf(10.0, exponent as f32)),
        );
    }
    xs.extend((0..1000).map(|i| 0.5 + i as f32 * 5e-4));
    xs.extend([
        f32::MIN_POSITIVE,
        f32::MAX,
        FRAC_1_SQRT_2,
        FRAC_1_SQRT_2.next_up(),
        FRAC_1_SQRT_2.next_down(),
        1.0f32.next_up(),
        1.0f32.next_down(),
        ASINH_LOG_FROM,
        ASINH_LOG_FROM.next_up(),
        2.797_423_4,
        0.000_126_115_72,
        0.0,
        1e-45,
    ]);
    xs.resize(xs.len().next_multiple_of(F32_LANES), 1.0);
    let relative = |got: f32, want: f64| {
        if want == 0.0 {
            if got == 0.0 { 0.0 } else { f64::INFINITY }
        } else {
            (f64::from(got) - want).abs() / want.abs()
        }
    };
    for tier in IsaTier::supported() {
        for (&x, [ln, asinh]) in xs.iter().zip(tier.run(LnAsinh(&xs))) {
            if x >= f32::MIN_POSITIVE {
                let error = relative(ln, libm::log(f64::from(x)));
                assert!(
                    error <= f64::from(f32::EPSILON),
                    "{tier} ln({x}) = {ln}, {error:e} off"
                );
            }
            let error = relative(asinh, libm::asinh(f64::from(x)));
            assert!(
                error <= 2.0 * f64::from(f32::EPSILON),
                "{tier} asinh({x}) = {asinh}, {error:e} off"
            );
        }
    }
}

/// `exp` holds ε relative from the bottom of its range, where the result is the smallest normal,
/// to 88, and `exp_m1` and `ln_1p` 2ε through `x → 0`, where `exp(x) − 1` and `ln(1 + x)` lose
/// their relative accuracy as `ε/x`, on every tier. A sweep of every f32 in each domain measured
/// the worst at 0.71ε for `exp`, at 26.690403, 1.49ε for `exp_m1`, at −1.5318747e-5, and 1.52ε for
/// `ln_1p`, at 511.49112, all three in the sweep here. Each is exact at its anchor, `exp(0) = 1`
/// and `exp_m1(0) = ln_1p(0) = 0`.
#[test]
fn exp_f32_exp_m1_f32_and_ln_1p_f32_are_accurate_across_their_range() {
    #[derive(Debug)]
    struct ExpLn<'a>(&'a [f32]);

    impl Kernel for ExpLn<'_> {
        type Output = Vec<[f32; 3]>;

        #[inline(always)]
        fn run<S: Isa>(self, isa: S) -> Vec<[f32; 3]> {
            let (chunks, []) = self.0.as_chunks::<F32_LANES>() else {
                unreachable!("the sweep is whole vectors")
            };
            chunks
                .iter()
                .flat_map(|chunk| {
                    let x = isa.load_f32(chunk);
                    let exp = isa.exp_f32(x).to_array();
                    let exp_m1 = isa.exp_m1_f32(x).to_array();
                    let ln_1p = isa.ln_1p_f32(x).to_array();
                    (0..F32_LANES).map(move |lane| [exp[lane], exp_m1[lane], ln_1p[lane]])
                })
                .collect()
        }
    }

    let mut xs: Vec<f32> = (0..35_000).map(|i| i as f32 * 0.005 - 87.3).collect();
    for exponent in -40..=1 {
        xs.extend(
            [1.0f32, -1.0, 1.7, -1.7, 3.3, -3.3, 7.9, -7.9]
                .map(|mantissa| mantissa * libm::powf(10.0, exponent as f32)),
        );
    }
    xs.extend((0..2000).map(|i| -0.999 + i as f32 * 1e-3));
    xs.extend([
        0.0,
        -87.336_54,
        88.0,
        f32::EPSILON,
        -f32::EPSILON,
        1e30,
        f32::MAX,
        -0.999_999_9,
        26.690_403,
        -1.531_874_7e-5,
        511.491_12,
    ]);
    xs.resize(xs.len().next_multiple_of(F32_LANES), 0.0);
    let relative = |got: f32, want: f64| {
        if want == 0.0 {
            if got == 0.0 { 0.0 } else { f64::INFINITY }
        } else {
            (f64::from(got) - want).abs() / want.abs()
        }
    };
    let epsilon = f64::from(f32::EPSILON);
    for tier in IsaTier::supported() {
        for (&x, [exp, exp_m1, ln_1p]) in xs.iter().zip(tier.run(ExpLn(&xs))) {
            let wide = f64::from(x);
            if (-87.336_54..=88.0).contains(&x) {
                let error = relative(exp, libm::exp(wide));
                assert!(error <= epsilon, "{tier} exp({x}) = {exp}, {error:e} off");
                let error = relative(exp_m1, libm::expm1(wide));
                assert!(
                    error <= 2.0 * epsilon,
                    "{tier} exp_m1({x}) = {exp_m1}, {error:e} off"
                );
            }
            if x > -1.0 && (1.0 + x).is_normal() {
                let error = relative(ln_1p, libm::log1p(wide));
                assert!(
                    error <= 2.0 * epsilon,
                    "{tier} ln_1p({x}) = {ln_1p}, {error:e} off"
                );
            }
            if x == 0.0 {
                assert_eq!([exp, exp_m1, ln_1p], [1.0, 0.0, 0.0], "{tier}");
            }
        }
    }
}

/// The integer ops on `Portable`, the model: a widen zero-extends, a narrow keeps each lane in
/// range, `mul_high` keeps the high half of the 32-bit product, and a round clamps and ties to
/// even.
#[test]
fn integer_ops_widen_narrow_and_round_as_specified() {
    let isa = Portable::new();
    let mut input = [0u8; 32];
    input[0] = 255;
    input[17] = 7;
    let widened = isa.load_u8(&input).widen();
    assert_eq!(
        [widened.low.to_array()[0], widened.high.to_array()[1]],
        [255, 7]
    );

    let mut lanes = [0u16; 16];
    lanes[..4].copy_from_slice(&[255, 1, 128, 7]);
    let narrowed = isa
        .load_u16(&lanes)
        .narrow_u8(isa.splat_u16(200))
        .to_array();
    assert_eq!(narrowed[..5], [255, 1, 128, 7, 0]);
    assert_eq!(narrowed[16..], [200; 16]);
    // 65535 · 65281 = 0xFF00_00FF: the high half is 0xFF00, the low 0x00FF.
    let (max, factor) = (isa.splat_u16(65535), isa.splat_u16(65281));
    assert_eq!(max.mul_high(factor).to_array()[0], 0xFF00);
    assert_eq!(max.mul_low(factor).to_array()[0], 0x00FF);
    assert_eq!((max + isa.splat_u16(2)).to_array()[0], 1);

    let quads = Halves {
        low: isa.load_f64(&ROUNDED[0]),
        high: isa.load_f64(&ROUNDED[1]),
    };
    let reversed = Halves {
        low: quads.high,
        high: quads.low,
    };
    let ties = isa.load_f32(&ROUNDED_F32);
    assert_eq!(
        isa.round_clamped_f32_to_i32(ties, FullScale::U8).to_array(),
        [0, 2, 0, 0, 254, 255, 255, 255]
    );
    assert_eq!(
        isa.round_clamped_f32_to_i32(ties, FullScale::U16)
            .to_array(),
        [0, 2, 0, 0, 254, 255, 65535, 65534]
    );
    assert_eq!(
        isa.round_clamped_f64_to_u16([quads, reversed]).to_array(),
        [
            0, 2, 2, 0, 0, 254, 65535, 65535, 0, 254, 65535, 65535, 0, 2, 2, 0
        ]
    );
    assert_eq!(
        isa.round_clamped_f64_to_u8([reversed, quads, quads, reversed])
            .to_array()[..16],
        [0, 254, 255, 255, 0, 2, 2, 0, 0, 2, 2, 0, 0, 254, 255, 255]
    );
    let mixed = isa.load_i32(&[2, 70, 40_000, 3, 0, 1, 65535, 255]);
    assert_eq!(
        mixed.narrow_u16(mixed).to_array()[..8],
        [2, 70, 40_000, 3, 0, 1, 65535, 255]
    );
    // 2²⁴ + 1 is no f32: it rounds to the even 2²⁴.
    let big = isa.load_i32(&[16_777_217; 8]);
    assert_eq!(big.to_f32().to_array()[0], 16_777_216.0);
}

/// The layout ops on `Portable`, the model: a dropped fourth byte leaves each pixel's first three,
/// an appended one follows them, and a weighted sum rounds out of Q16 with ties to even.
#[test]
fn layout_ops_move_and_weigh_bytes_as_specified() {
    let isa = Portable::new();
    let pixels: [u8; 128] = std::array::from_fn(|i| i as u8);
    let mut rgb = [0u8; 96];
    isa.drop_fourth_u8(&pixels, &mut rgb);
    assert_eq!(rgb[..6], [0, 1, 2, 4, 5, 6]);
    let mut rgba = [0u8; 128];
    isa.append_fourth_u8(&rgb, 255, &mut rgba);
    assert_eq!(rgba[..8], [0, 1, 2, 255, 4, 5, 6, 255]);
    let mut channels = [0u8; 96];
    isa.store_interleaved_u8(
        [isa.splat_u8(1), isa.splat_u8(2), isa.splat_u8(3)],
        &mut channels,
    );
    assert_eq!(channels[..6], [1, 2, 3, 1, 2, 3]);
    let mut halves = [0u8; 96];
    halves[..3].copy_from_slice(&[255, 0, 0]);
    halves[3..6].copy_from_slice(&[1, 0, 1]);
    halves[6..9].copy_from_slice(&[3, 0, 3]);
    let mut sums = [0u8; 32];
    isa.weighted_sum3_u8(&halves, [32_767, 0, 1])
        .store(&mut sums);
    // 255 · 32767 = 8 355 585, over 2¹⁶ 127.496 → 127. 1 · 32767 + 1 = 2¹⁵ is ½ exactly, a tie
    // to the even 0; 3 · 32767 + 3 = 3 · 2¹⁵ is 1.5, a tie to the even 2.
    assert_eq!(sums[..3], [127, 0, 2]);
}

/// A weight past the weighted sum's bounds breaks its contract, which the default asserts.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "past the weighted sum's bounds")]
fn a_weight_past_its_bound_is_refused() {
    let _ = Portable::new().weighted_sum3_u8(&[0; 96], [32_768, 0, 0]);
}
