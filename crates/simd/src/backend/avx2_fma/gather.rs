//! The gathers and the lookup: which lanes read inside the table, their loads, and the transposes
//! that turn each lane's samples into a vector a sample.

#![warn(
    clippy::undocumented_unsafe_blocks,
    reason = "a read here rests on its place in the table, not on an array's width as the \
              backend's other blocks do"
)]

use std::arch::x86_64::*;

use crate::backend::avx2_fma::f32x8::Avx2F32;
use crate::backend::avx2_fma::i32x8::Avx2I32;
use crate::backend::avx2_fma::mask8::Avx2Mask;
use crate::backend::avx2_fma::{Avx2Fma, transpose4};
use crate::f32x8::F32x8;
use crate::i32x8::{I32_LANES, I32x8};
use crate::isa::{Isa, lookup_last, pair_lanes, u32_le_lanes};
use crate::mask8::Mask8;

/// A masked gather reads nothing in a lane its mask clears, so it reads the lanes whose four
/// bytes lie in `bytes`. A lane whose four bytes run past the end, rare, sends the vector lane
/// by lane.
#[inline(always)]
pub(super) fn u32_le(isa: Avx2Fma, bytes: &[u8], offset: Avx2I32, valid: Avx2Mask) -> Avx2I32 {
    let reads = Reads::new(bytes.len(), 4, offset, valid);
    if reads.partial {
        return isa.load_i32(
            &u32_le_lanes(bytes, offset.to_array(), valid.to_bitmask()).map(u32::cast_signed),
        );
    }
    // SAFETY: the build requires AVX2, and the gather reads only the lanes `reads.whole` sets,
    // whose four bytes lie in `bytes`.
    Avx2I32(unsafe {
        _mm256_mask_i32gather_epi32::<1>(
            _mm256_setzero_si256(),
            bytes.as_ptr().cast(),
            offset.0,
            reads.whole,
        )
    })
}

/// Eight 256-bit loads, a lane's eight samples each from its start or, in a lane not read,
/// from the table's first, then two in-lane 4 × 4 transposes of their halves.
#[inline(always)]
pub(super) fn pair_f32<const SPLIT: usize>(
    isa: Avx2Fma,
    table: &[f32],
    start: Avx2I32,
    first: Avx2Mask,
    second: Avx2Mask,
) -> [Avx2F32; 8] {
    let reads = Reads::new(table.len(), 8, start, first.or(second));
    if reads.partial {
        let bits = [first.to_bitmask(), second.to_bitmask()];
        return pair_lanes::<f32, SPLIT>(table, start.to_array(), bits)
            .map(|lanes| isa.load_f32(&lanes));
    }
    let starts = reads.starts(start);
    let lanes = [
        f32_octet_at(table, starts[0]),
        f32_octet_at(table, starts[1]),
        f32_octet_at(table, starts[2]),
        f32_octet_at(table, starts[3]),
        f32_octet_at(table, starts[4]),
        f32_octet_at(table, starts[5]),
        f32_octet_at(table, starts[6]),
        f32_octet_at(table, starts[7]),
    ];
    pair_transposed::<SPLIT>(lanes, reads.whole, first, second).map(Avx2F32)
}

/// [`pair_f32`]'s loads and transposes, each lane's eight words widened first.
#[inline(always)]
pub(super) fn pair_u16<const SPLIT: usize>(
    isa: Avx2Fma,
    table: &[u16],
    start: Avx2I32,
    first: Avx2Mask,
    second: Avx2Mask,
) -> [Avx2I32; 8] {
    let reads = Reads::new(table.len(), 8, start, first.or(second));
    if reads.partial {
        let bits = [first.to_bitmask(), second.to_bitmask()];
        return pair_lanes::<u16, SPLIT>(table, start.to_array(), bits)
            .map(|lanes| isa.load_i32(&lanes.map(i32::from)));
    }
    let starts = reads.starts(start);
    let lanes = [
        widened_at(table, starts[0]),
        widened_at(table, starts[1]),
        widened_at(table, starts[2]),
        widened_at(table, starts[3]),
        widened_at(table, starts[4]),
        widened_at(table, starts[5]),
        widened_at(table, starts[6]),
        widened_at(table, starts[7]),
    ];
    pair_transposed::<SPLIT>(lanes, reads.whole, first, second)
        // SAFETY: the build requires AVX2, and the block touches no memory.
        .map(|samples| Avx2I32(unsafe { _mm256_castps_si256(samples) }))
}

#[inline(always)]
pub(super) fn lookup_f32(isa: Avx2Fma, table: &[f32], idx: Avx2F32) -> Avx2F32 {
    let clamped = idx
        .min(isa.splat_f32(lookup_last(table)))
        .max(isa.splat_f32(0.0));
    // SAFETY: the build requires AVX2. `lookup_last` asserts that the table holds an entry and that
    // its last index is exact in f32, and `clamped` lies in `[0, last]`, no lane NaN.
    Avx2F32(unsafe { _mm256_i32gather_ps::<4>(table.as_ptr(), _mm256_cvttps_epi32(clamped.0)) })
}

/// The lanes a gather of `width` elements a lane from a table of `len` reads in one instruction
/// each: `whole`, those `valid` sets whose elements all lie in the table; `partial`, whether a
/// lane `valid` sets has an element outside it, or the table is shorter than one lane's read,
/// which sends the gather lane by lane. Only an image's first and last pixels run so.
#[derive(Debug, Clone, Copy)]
struct Reads {
    whole: __m256i,
    partial: bool,
}

impl Reads {
    #[inline(always)]
    fn new(len: usize, width: usize, start: Avx2I32, valid: Avx2Mask) -> Self {
        let whole = in_range(len.saturating_sub(width - 1), start, valid);
        // SAFETY: the build requires AVX2, and the block touches no memory.
        let outside = unsafe { _mm256_andnot_si256(whole, _mm256_castps_si256(valid.0)) };
        // SAFETY: the build requires AVX2, and the block touches no memory.
        let all_whole = unsafe { _mm256_testz_si256(outside, outside) } != 0;
        Self {
            whole,
            partial: len < width || !all_whole,
        }
    }

    /// Each lane's start where it reads whole, and the table's first element elsewhere: a
    /// start whose `width` elements lie in the table, as [`Self::new`] found them.
    #[inline(always)]
    fn starts(self, start: Avx2I32) -> [usize; I32_LANES] {
        // SAFETY: the build requires AVX2, and the block touches no memory.
        let starts = Avx2I32(unsafe { _mm256_and_si256(start.0, self.whole) }).to_array();
        let mut lanes = [0; I32_LANES];
        for (lane, start) in lanes.iter_mut().zip(starts) {
            *lane = start.cast_unsigned() as usize;
        }
        lanes
    }
}

/// The lanes `valid` sets whose index is in `[0, end)`. An `end` past `i32::MAX` holds every index
/// below `i32::MAX`.
#[inline(always)]
fn in_range(end: usize, idx: Avx2I32, valid: Avx2Mask) -> __m256i {
    let end = i32::try_from(end).unwrap_or(i32::MAX);
    // SAFETY: the build requires AVX2, and the block touches no memory.
    unsafe {
        let below_end = _mm256_cmpgt_epi32(_mm256_set1_epi32(end), idx.0);
        let negative = _mm256_cmpgt_epi32(_mm256_setzero_si256(), idx.0);
        _mm256_and_si256(
            _mm256_castps_si256(valid.0),
            _mm256_andnot_si256(negative, below_end),
        )
    }
}

/// The eight samples of `table` from `start`, a lane of a gather [`Reads`] admitted whole: a
/// function, not a closure, so the load stays in line however many lanes call it.
#[inline(always)]
fn f32_octet_at(table: &[f32], start: usize) -> __m256 {
    debug_assert!(start + 8 <= table.len(), "a whole lane's eight samples");
    // SAFETY: the build requires AVX2. `start` is one of `Reads::starts` of a whole gather of eight
    // elements, so the eight from it lie in `table`.
    unsafe { _mm256_loadu_ps(table.as_ptr().add(start)) }
}

/// The eight words of `table` from `start`, widened, as [`f32_octet_at`] reads samples.
#[inline(always)]
fn widened_at(table: &[u16], start: usize) -> __m256 {
    debug_assert!(start + 8 <= table.len(), "a whole lane's eight words");
    // SAFETY: the build requires AVX2. `start` is one of `Reads::starts` of a whole gather of eight
    // elements, so the eight from it lie in `table`.
    unsafe {
        let words = _mm_loadu_si128(table.as_ptr().add(start).cast());
        _mm256_castsi256_ps(_mm256_cvtepu16_epi32(words))
    }
}

/// Eight lanes' eight samples, `[samples 0–3 | samples 4–7]` each, as eight vectors of a
/// sample each: the halves paired across lanes `i` and `i + 4`, then each set of four
/// transposed. Sample `k` is kept where `whole` and, for `k < SPLIT`, `first`, else `second`,
/// are set.
#[inline(always)]
fn pair_transposed<const SPLIT: usize>(
    lanes: [__m256; I32_LANES],
    whole: __m256i,
    first: Avx2Mask,
    second: Avx2Mask,
) -> [__m256; 8] {
    // SAFETY: the build requires AVX2, and the block touches no memory.
    unsafe {
        let [s0, s1, s2, s3] = transpose4([
            _mm256_permute2f128_ps::<0x20>(lanes[0], lanes[4]),
            _mm256_permute2f128_ps::<0x20>(lanes[1], lanes[5]),
            _mm256_permute2f128_ps::<0x20>(lanes[2], lanes[6]),
            _mm256_permute2f128_ps::<0x20>(lanes[3], lanes[7]),
        ]);
        let [s4, s5, s6, s7] = transpose4([
            _mm256_permute2f128_ps::<0x31>(lanes[0], lanes[4]),
            _mm256_permute2f128_ps::<0x31>(lanes[1], lanes[5]),
            _mm256_permute2f128_ps::<0x31>(lanes[2], lanes[6]),
            _mm256_permute2f128_ps::<0x31>(lanes[3], lanes[7]),
        ]);
        let whole = _mm256_castsi256_ps(whole);
        let masks = [
            _mm256_and_ps(whole, first.0),
            _mm256_and_ps(whole, second.0),
        ];
        let samples = [s0, s1, s2, s3, s4, s5, s6, s7];
        let mut kept = samples;
        for (k, kept) in kept.iter_mut().enumerate() {
            *kept = _mm256_and_ps(samples[k], masks[usize::from(k >= SPLIT)]);
        }
        kept
    }
}
