//! The gathers: which lanes read inside the table, their loads, and the transposes that turn each
//! lane's samples into a vector a sample.

#![warn(
    clippy::undocumented_unsafe_blocks,
    reason = "a read here rests on its place in the table, not on an array's width as the \
              backend's other blocks do"
)]

use std::arch::aarch64::*;

use crate::backend::neon::Neon;
use crate::backend::neon::f32x8::NeonF32;
use crate::backend::neon::i32x8::NeonI32;
use crate::backend::neon::mask8::NeonMask;
use crate::i32x8::{I32_LANES, I32x8};
use crate::isa::{Isa, pair_lanes, u32_le_lanes};
use crate::mask8::Mask8;

/// Eight scalar loads, each lane's four bytes from its offset or, in a lane not read, from
/// the first byte, then the lanes not read cleared: NEON has no gather. A lane whose four
/// bytes run past the end, rare, sends the vector lane by lane.
#[inline(always)]
pub(super) fn u32_le(isa: Neon, bytes: &[u8], offset: NeonI32, valid: NeonMask) -> NeonI32 {
    let reads = Reads::new(bytes.len(), 4, offset, valid);
    if reads.partial {
        return isa.load_i32(
            &u32_le_lanes(bytes, offset.to_array(), valid.to_bitmask()).map(u32::cast_signed),
        );
    }
    let offsets = reads.starts(offset);
    let mut words = [0; I32_LANES];
    for (word, offset) in words.iter_mut().zip(offsets) {
        // SAFETY: the gather is whole, so `bytes` holds at least four and `Reads::starts` gives
        // offsets whose four bytes lie in it.
        let read = unsafe { bytes.as_ptr().add(offset).cast::<i32>().read_unaligned() };
        *word = i32::from_le(read);
    }
    reads.keep(isa.load_i32(&words))
}

/// Sixteen loads, a lane's eight samples each from its start or, in a lane not read, from
/// the table's first, then four 4 × 4 transposes.
#[inline(always)]
pub(super) fn pair_f32<const SPLIT: usize>(
    isa: Neon,
    table: &[f32],
    start: NeonI32,
    first: NeonMask,
    second: NeonMask,
) -> [NeonF32; 8] {
    let reads = Reads::new(table.len(), 8, start, first.or(second));
    if reads.partial {
        let bits = [first.to_bitmask(), second.to_bitmask()];
        return pair_lanes::<f32, SPLIT>(table, start.to_array(), bits)
            .map(|lanes| isa.load_f32(&lanes));
    }
    let starts = reads.starts(start);
    let lanes = [
        f32_pair_at(table, starts[0]),
        f32_pair_at(table, starts[1]),
        f32_pair_at(table, starts[2]),
        f32_pair_at(table, starts[3]),
        f32_pair_at(table, starts[4]),
        f32_pair_at(table, starts[5]),
        f32_pair_at(table, starts[6]),
        f32_pair_at(table, starts[7]),
    ];
    let [s0, s1, s2, s3, s4, s5, s6, s7] =
        pair_transposed::<SPLIT>(lanes, reads.whole, first, second);
    [
        s0.as_f32(),
        s1.as_f32(),
        s2.as_f32(),
        s3.as_f32(),
        s4.as_f32(),
        s5.as_f32(),
        s6.as_f32(),
        s7.as_f32(),
    ]
}

/// [`pair_f32`]'s loads and transposes, each lane's eight words widened first.
#[inline(always)]
pub(super) fn pair_u16<const SPLIT: usize>(
    isa: Neon,
    table: &[u16],
    start: NeonI32,
    first: NeonMask,
    second: NeonMask,
) -> [NeonI32; 8] {
    let reads = Reads::new(table.len(), 8, start, first.or(second));
    if reads.partial {
        let bits = [first.to_bitmask(), second.to_bitmask()];
        return pair_lanes::<u16, SPLIT>(table, start.to_array(), bits)
            .map(|lanes| isa.load_i32(&lanes.map(i32::from)));
    }
    let starts = reads.starts(start);
    let lanes = [
        u16_pair_at(table, starts[0]),
        u16_pair_at(table, starts[1]),
        u16_pair_at(table, starts[2]),
        u16_pair_at(table, starts[3]),
        u16_pair_at(table, starts[4]),
        u16_pair_at(table, starts[5]),
        u16_pair_at(table, starts[6]),
        u16_pair_at(table, starts[7]),
    ];
    pair_transposed::<SPLIT>(lanes, reads.whole, first, second)
}

/// The lanes a gather of `width` elements a lane from a table of `len` loads whole: `whole`,
/// those `valid` sets whose elements all lie in the table; `partial`, whether a lane `valid` sets
/// has an element outside it, or the table is shorter than one lane's read, which sends the
/// gather lane by lane. Only an image's first and last pixels run so.
#[derive(Debug, Clone, Copy)]
struct Reads {
    whole: NeonMask,
    partial: bool,
}

impl Reads {
    #[inline(always)]
    fn new(len: usize, width: usize, start: NeonI32, valid: NeonMask) -> Self {
        let whole = in_range(len.saturating_sub(width - 1), start, valid);
        // SAFETY: every aarch64 CPU has NEON, and the block touches no memory.
        let outside = unsafe {
            vmaxvq_u32(vorrq_u32(
                vbicq_u32(valid.low, whole.low),
                vbicq_u32(valid.high, whole.high),
            ))
        };
        Self {
            whole,
            partial: len < width || outside != 0,
        }
    }

    /// Each lane's start where it reads whole, and the table's first element elsewhere: a
    /// start whose `width` elements lie in the table, as [`Self::new`] found them.
    #[inline(always)]
    fn starts(self, start: NeonI32) -> [usize; I32_LANES] {
        let starts = self.keep(start).to_array();
        let mut lanes = [0; I32_LANES];
        for (lane, start) in lanes.iter_mut().zip(starts) {
            *lane = start.cast_unsigned() as usize;
        }
        lanes
    }

    /// `ints` in the lanes read whole, 0 elsewhere.
    #[inline(always)]
    fn keep(self, ints: NeonI32) -> NeonI32 {
        keep(self.whole, ints)
    }
}

/// The lanes `valid` sets whose index is in `[0, end)`. An `end` past `i32::MAX` holds every index
/// below `i32::MAX`.
#[inline(always)]
fn in_range(end: usize, idx: NeonI32, valid: NeonMask) -> NeonMask {
    // SAFETY: every aarch64 CPU has NEON, and the block touches no memory.
    let end = unsafe { vdupq_n_s32(i32::try_from(end).unwrap_or(i32::MAX)) };
    NeonMask {
        low: in_range4(end, idx.low, valid.low),
        high: in_range4(end, idx.high, valid.high),
    }
}

#[inline(always)]
fn in_range4(end: int32x4_t, idx: int32x4_t, valid: uint32x4_t) -> uint32x4_t {
    // SAFETY: every aarch64 CPU has NEON, and the block touches no memory.
    unsafe {
        let below_end = vcltq_s32(idx, end);
        let non_negative = vcgezq_s32(idx);
        vandq_u32(valid, vandq_u32(below_end, non_negative))
    }
}

/// The eight samples of `table` from `start`, a lane of a gather [`Reads`] admitted whole.
#[inline(always)]
fn f32_pair_at(table: &[f32], start: usize) -> [uint32x4_t; 2] {
    debug_assert!(start + 8 <= table.len(), "a whole lane's eight samples");
    // SAFETY: `start` is one of `Reads::starts` of a whole gather of eight elements, so the eight
    // from it lie in `table`.
    unsafe {
        let pair = vld1q_f32_x2(table.as_ptr().add(start));
        [vreinterpretq_u32_f32(pair.0), vreinterpretq_u32_f32(pair.1)]
    }
}

/// The eight words of `table` from `start`, widened, a lane of a gather [`Reads`] admitted whole.
#[inline(always)]
fn u16_pair_at(table: &[u16], start: usize) -> [uint32x4_t; 2] {
    debug_assert!(start + 8 <= table.len(), "a whole lane's eight words");
    // SAFETY: `start` is one of `Reads::starts` of a whole gather of eight elements, so the eight
    // from it lie in `table`.
    unsafe {
        let words = vld1q_u16(table.as_ptr().add(start));
        [vmovl_u16(vget_low_u16(words)), vmovl_high_u16(words)]
    }
}

/// Eight lanes' four samples, pixels 0–3 then 4–7, as four channels of eight lanes: each half a
/// 4 × 4 transpose.
#[inline(always)]
fn transposed(pixels: [uint32x4_t; I32_LANES]) -> [NeonI32; 4] {
    let [l0, l1, l2, l3] = transposed4([pixels[0], pixels[1], pixels[2], pixels[3]]);
    let [h0, h1, h2, h3] = transposed4([pixels[4], pixels[5], pixels[6], pixels[7]]);
    [
        NeonI32 { low: l0, high: h0 },
        NeonI32 { low: l1, high: h1 },
        NeonI32 { low: l2, high: h2 },
        NeonI32 { low: l3, high: h3 },
    ]
}

/// Eight lanes' eight samples, two quads each, as eight vectors of a sample each. Sample `k` is
/// kept where `whole` and, for `k < SPLIT`, `first`, else `second`, are set.
#[inline(always)]
fn pair_transposed<const SPLIT: usize>(
    lanes: [[uint32x4_t; 2]; I32_LANES],
    whole: NeonMask,
    first: NeonMask,
    second: NeonMask,
) -> [NeonI32; 8] {
    let [s0, s1, s2, s3] = transposed([
        lanes[0][0],
        lanes[1][0],
        lanes[2][0],
        lanes[3][0],
        lanes[4][0],
        lanes[5][0],
        lanes[6][0],
        lanes[7][0],
    ]);
    let [s4, s5, s6, s7] = transposed([
        lanes[0][1],
        lanes[1][1],
        lanes[2][1],
        lanes[3][1],
        lanes[4][1],
        lanes[5][1],
        lanes[6][1],
        lanes[7][1],
    ]);
    let masks = [whole.and(first), whole.and(second)];
    let samples = [s0, s1, s2, s3, s4, s5, s6, s7];
    let mut kept = samples;
    for (k, kept) in kept.iter_mut().enumerate() {
        *kept = keep(masks[usize::from(k >= SPLIT)], samples[k]);
    }
    kept
}

#[inline(always)]
fn keep(mask: NeonMask, ints: NeonI32) -> NeonI32 {
    // SAFETY: every aarch64 CPU has NEON, and the block touches no memory.
    unsafe {
        NeonI32 {
            low: vandq_s32(vreinterpretq_s32_u32(mask.low), ints.low),
            high: vandq_s32(vreinterpretq_s32_u32(mask.high), ints.high),
        }
    }
}

/// Four rows of four lanes as four columns: `trn1`/`trn2` of the 32-bit pairs, then of the
/// 64-bit halves.
#[inline(always)]
fn transposed4(rows: [uint32x4_t; 4]) -> [int32x4_t; 4] {
    // SAFETY: every aarch64 CPU has NEON, and the block touches no memory.
    unsafe {
        let even01 = vreinterpretq_u64_u32(vtrn1q_u32(rows[0], rows[1]));
        let odd01 = vreinterpretq_u64_u32(vtrn2q_u32(rows[0], rows[1]));
        let even23 = vreinterpretq_u64_u32(vtrn1q_u32(rows[2], rows[3]));
        let odd23 = vreinterpretq_u64_u32(vtrn2q_u32(rows[2], rows[3]));
        [
            vreinterpretq_s32_u64(vtrn1q_u64(even01, even23)),
            vreinterpretq_s32_u64(vtrn1q_u64(odd01, odd23)),
            vreinterpretq_s32_u64(vtrn2q_u64(even01, even23)),
            vreinterpretq_s32_u64(vtrn2q_u64(odd01, odd23)),
        ]
    }
}
