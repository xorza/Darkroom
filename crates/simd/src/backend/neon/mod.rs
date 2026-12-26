//! AArch64 guarantees NEON, so these intrinsics need no runtime check or `#[target_feature]`
//! boundary. Loads and stores split one vector-sized array across two 128-bit registers.
//!
//! `vmaxq` and `vminq` propagate either NaN. Use compare and select for
//! [`F32x8::max`](crate::F32x8::max) semantics. Only
//! [`F32x8::min_positive`](crate::F32x8::min_positive) can use `vminq` because its bound cannot be
//! NaN.

#![expect(
    clippy::undocumented_unsafe_blocks,
    reason = "AArch64 guarantees NEON, and each load or store takes an array one vector wide: the \
              argument every block here rests on"
)]

pub(crate) mod f32x8;
pub(crate) mod f64x4;
mod gather;
pub(crate) mod i32x8;
pub(crate) mod mask8;
pub(crate) mod u16x16;
pub(crate) mod u8x32;

use std::arch::aarch64::*;

use crate::backend::neon::f32x8::NeonF32;
use crate::backend::neon::f64x4::NeonF64;
use crate::backend::neon::i32x8::NeonI32;
use crate::backend::neon::mask8::NeonMask;
use crate::backend::neon::u8x32::NeonU8;
use crate::backend::neon::u16x16::NeonU16;
use crate::f32x8::F32_LANES;
use crate::f64x4::F64_LANES;
use crate::full_scale::FullScale;
use crate::halves::Halves;
use crate::i32x8::{I32_LANES, I32x8};
use crate::isa::Isa;
use crate::u8x32::U8_LANES;
use crate::u16x16::U16_LANES;

/// NEON, which every aarch64 CPU has.
#[derive(Debug, Default, Clone, Copy)]
pub struct Neon {
    _private: (),
}

impl Neon {
    pub const fn new() -> Self {
        Self { _private: () }
    }
}

impl Isa for Neon {
    type F32 = NeonF32;
    type F64 = NeonF64;
    type U8 = NeonU8;
    type U16 = NeonU16;
    type I32 = NeonI32;

    #[inline(always)]
    fn splat_f32(self, value: f32) -> NeonF32 {
        let lanes = unsafe { vdupq_n_f32(value) };
        NeonF32 {
            low: lanes,
            high: lanes,
        }
    }

    #[inline(always)]
    fn splat_f64(self, value: f64) -> NeonF64 {
        let lanes = unsafe { vdupq_n_f64(value) };
        NeonF64 {
            low: lanes,
            high: lanes,
        }
    }

    #[inline(always)]
    fn load_f32(self, lanes: &[f32; F32_LANES]) -> NeonF32 {
        let (halves, []) = lanes.as_chunks::<4>() else {
            unreachable!("eight lanes are two halves of four")
        };
        unsafe {
            NeonF32 {
                low: vld1q_f32(halves[0].as_ptr()),
                high: vld1q_f32(halves[1].as_ptr()),
            }
        }
    }

    #[inline(always)]
    fn load_f64(self, lanes: &[f64; F64_LANES]) -> NeonF64 {
        let (halves, []) = lanes.as_chunks::<2>() else {
            unreachable!("four lanes are two halves of two")
        };
        unsafe {
            NeonF64 {
                low: vld1q_f64(halves[0].as_ptr()),
                high: vld1q_f64(halves[1].as_ptr()),
            }
        }
    }

    #[inline(always)]
    fn load_u8(self, lanes: &[u8; U8_LANES]) -> NeonU8 {
        let (halves, []) = lanes.as_chunks::<16>() else {
            unreachable!("thirty-two lanes are two halves of sixteen")
        };
        unsafe {
            NeonU8 {
                low: vld1q_u8(halves[0].as_ptr()),
                high: vld1q_u8(halves[1].as_ptr()),
            }
        }
    }

    #[inline(always)]
    fn load_u16(self, lanes: &[u16; U16_LANES]) -> NeonU16 {
        let (halves, []) = lanes.as_chunks::<8>() else {
            unreachable!("sixteen lanes are two halves of eight")
        };
        unsafe {
            NeonU16 {
                low: vld1q_u16(halves[0].as_ptr()),
                high: vld1q_u16(halves[1].as_ptr()),
            }
        }
    }

    #[inline(always)]
    fn splat_u8(self, value: u8) -> NeonU8 {
        let lanes = unsafe { vdupq_n_u8(value) };
        NeonU8 {
            low: lanes,
            high: lanes,
        }
    }

    /// `ld4` and `st3`, sixteen pixels at a time.
    #[inline(always)]
    fn drop_fourth_u8(self, pixels: &[u8; 4 * U8_LANES], out: &mut [u8; 3 * U8_LANES]) {
        let (sources, []) = pixels.as_chunks::<64>() else {
            unreachable!("thirty-two pixels are two halves of sixteen")
        };
        let (outs, []) = out.as_chunks_mut::<48>() else {
            unreachable!("thirty-two pixels are two halves of sixteen")
        };
        for (source, out) in sources.iter().zip(outs) {
            unsafe {
                let rgba = vld4q_u8(source.as_ptr());
                vst3q_u8(out.as_mut_ptr(), uint8x16x3_t(rgba.0, rgba.1, rgba.2));
            }
        }
    }

    #[inline(always)]
    fn append_fourth_u8(
        self,
        pixels: &[u8; 3 * U8_LANES],
        fourth: u8,
        out: &mut [u8; 4 * U8_LANES],
    ) {
        let (sources, []) = pixels.as_chunks::<48>() else {
            unreachable!("thirty-two pixels are two halves of sixteen")
        };
        let (low, high) = unsafe { (vld3q_u8(sources[0].as_ptr()), vld3q_u8(sources[1].as_ptr())) };
        let fourth = unsafe { vdupq_n_u8(fourth) };
        self.store_interleaved_u8(
            [
                NeonU8 {
                    low: low.0,
                    high: high.0,
                },
                NeonU8 {
                    low: low.1,
                    high: high.1,
                },
                NeonU8 {
                    low: low.2,
                    high: high.2,
                },
                NeonU8 {
                    low: fourth,
                    high: fourth,
                },
            ],
            out,
        );
    }

    /// `ld3`, then `umull`/`umlal`: the widening multiply-accumulate takes unsigned 16-bit
    /// weights whole, so no weight is split.
    #[inline(always)]
    fn weighted_sum3_u8(self, pixels: &[u8; 3 * U8_LANES], weights: [u16; 3]) -> NeonU8 {
        let (sources, []) = pixels.as_chunks::<48>() else {
            unreachable!("thirty-two pixels are two halves of sixteen")
        };
        NeonU8 {
            low: weighted_sum16_of3(&sources[0], weights),
            high: weighted_sum16_of3(&sources[1], weights),
        }
    }

    /// [`Self::weighted_sum3_u8`] through `ld4`, the fourth channel dropped.
    #[inline(always)]
    fn weighted_sum3_of4_u8(self, pixels: &[u8; 4 * U8_LANES], weights: [u16; 3]) -> NeonU8 {
        let (sources, []) = pixels.as_chunks::<64>() else {
            unreachable!("thirty-two pixels are two halves of sixteen")
        };
        NeonU8 {
            low: weighted_sum16_of4(&sources[0], weights),
            high: weighted_sum16_of4(&sources[1], weights),
        }
    }

    #[inline(always)]
    fn store_interleaved_u8<const C: usize, const G: usize>(
        self,
        channels: [NeonU8; C],
        bytes: &mut [u8; G],
    ) {
        const { assert!((C == 3 || C == 4) && G == C * U8_LANES) };
        let c = channels.as_slice();
        if C == 3 {
            let (halves, []) = bytes.as_chunks_mut::<48>() else {
                unreachable!("ninety-six bytes are two halves of forty-eight")
            };
            unsafe {
                vst3q_u8(
                    halves[0].as_mut_ptr(),
                    uint8x16x3_t(c[0].low, c[1].low, c[2].low),
                );
                vst3q_u8(
                    halves[1].as_mut_ptr(),
                    uint8x16x3_t(c[0].high, c[1].high, c[2].high),
                );
            }
        } else {
            let (halves, []) = bytes.as_chunks_mut::<64>() else {
                unreachable!("a hundred and twenty-eight bytes are two halves of sixty-four")
            };
            interleave4([c[0].low, c[1].low, c[2].low, c[3].low], &mut halves[0]);
            interleave4([c[0].high, c[1].high, c[2].high, c[3].high], &mut halves[1]);
        }
    }

    /// `fcvtnu` rounds to nearest, ties to even, and saturates a negative or NaN lane to 0.
    #[inline(always)]
    fn round_clamped_f32_to_i32(self, values: NeonF32, scale: FullScale) -> NeonI32 {
        let high = self.splat_f32(scale.divisor());
        NeonI32 {
            low: round_clamped_f32_to_i32(values.low, high.low),
            high: round_clamped_f32_to_i32(values.high, high.high),
        }
    }

    #[inline(always)]
    fn load_i32(self, lanes: &[i32; I32_LANES]) -> NeonI32 {
        let (halves, []) = lanes.as_chunks::<4>() else {
            unreachable!("eight lanes are two halves of four")
        };
        unsafe {
            NeonI32 {
                low: vld1q_s32(halves[0].as_ptr()),
                high: vld1q_s32(halves[1].as_ptr()),
            }
        }
    }

    #[inline(always)]
    fn splat_u16(self, value: u16) -> NeonU16 {
        let lanes = unsafe { vdupq_n_u16(value) };
        NeonU16 {
            low: lanes,
            high: lanes,
        }
    }

    #[inline(always)]
    fn splat_i32(self, value: i32) -> NeonI32 {
        let lanes = unsafe { vdupq_n_s32(value) };
        NeonI32 {
            low: lanes,
            high: lanes,
        }
    }

    /// `st4` and `st3` interleave four or three registers into memory in one instruction, once
    /// for each half.
    #[inline(always)]
    fn store_interleaved_f32<const C: usize, const G: usize>(
        self,
        channels: [NeonF32; C],
        samples: &mut [f32; G],
    ) {
        const { assert!((C == 3 || C == 4) && G == C * F32_LANES) };
        let c = channels.as_slice();
        if C == 4 {
            let (halves, []) = samples.as_chunks_mut::<16>() else {
                unreachable!("thirty-two samples are two halves of sixteen")
            };
            unsafe {
                vst4q_f32(
                    halves[0].as_mut_ptr(),
                    float32x4x4_t(c[0].low, c[1].low, c[2].low, c[3].low),
                );
                vst4q_f32(
                    halves[1].as_mut_ptr(),
                    float32x4x4_t(c[0].high, c[1].high, c[2].high, c[3].high),
                );
            }
        } else {
            let (halves, []) = samples.as_chunks_mut::<12>() else {
                unreachable!("twenty-four samples are two halves of twelve")
            };
            unsafe {
                vst3q_f32(
                    halves[0].as_mut_ptr(),
                    float32x4x3_t(c[0].low, c[1].low, c[2].low),
                );
                vst3q_f32(
                    halves[1].as_mut_ptr(),
                    float32x4x3_t(c[0].high, c[1].high, c[2].high),
                );
            }
        }
    }

    #[inline(always)]
    fn store_interleaved_u16<const C: usize, const G: usize>(
        self,
        channels: [NeonI32; C],
        words: &mut [u16; G],
    ) {
        const { assert!((C == 3 || C == 4) && G == C * I32_LANES) };
        let channels = channels.as_slice();
        unsafe {
            if C == 4 {
                vst4q_u16(
                    words.as_mut_ptr(),
                    uint16x8x4_t(
                        channels[0].narrowed(),
                        channels[1].narrowed(),
                        channels[2].narrowed(),
                        channels[3].narrowed(),
                    ),
                );
            } else {
                vst3q_u16(
                    words.as_mut_ptr(),
                    uint16x8x3_t(
                        channels[0].narrowed(),
                        channels[1].narrowed(),
                        channels[2].narrowed(),
                    ),
                );
            }
        }
    }

    #[inline(always)]
    fn load_u8_as_i32(self, bytes: &[u8; I32_LANES]) -> NeonI32 {
        unsafe {
            let words = vmovl_u8(vld1_u8(bytes.as_ptr()));
            NeonI32 {
                low: vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(words))),
                high: vreinterpretq_s32_u32(vmovl_high_u16(words)),
            }
        }
    }

    #[inline(always)]
    fn gather_u32_le(self, bytes: &[u8], offset: NeonI32, valid: NeonMask) -> NeonI32 {
        gather::u32_le(self, bytes, offset, valid)
    }

    #[inline(always)]
    fn gather_pair_f32<const SPLIT: usize>(
        self,
        table: &[f32],
        start: NeonI32,
        first: NeonMask,
        second: NeonMask,
    ) -> [NeonF32; 8] {
        gather::pair_f32::<SPLIT>(self, table, start, first, second)
    }

    #[inline(always)]
    fn gather_pair_u16<const SPLIT: usize>(
        self,
        table: &[u16],
        start: NeonI32,
        first: NeonMask,
        second: NeonMask,
    ) -> [NeonI32; 8] {
        gather::pair_u16::<SPLIT>(self, table, start, first, second)
    }

    #[inline(always)]
    fn round_clamped_f64_to_u16(self, f64s: [Halves<NeonF64>; 2]) -> NeonU16 {
        let high = self.splat_f64(FullScale::U16.divisor().into());
        let [low, upper] = f64s.map(|f64s| round_clamped_f64_octet(f64s, high));
        low.narrow_u16(upper)
    }

    #[inline(always)]
    fn round_clamped_f64_to_u8(self, f64s: [Halves<NeonF64>; 4]) -> NeonU8 {
        let high = self.splat_f64(FullScale::U8.divisor().into());
        self.narrow_i32_to_u8(f64s.map(|f64s| round_clamped_f64_octet(f64s, high)))
    }

    #[inline(always)]
    fn narrow_i32_to_u8(self, ints: [NeonI32; 4]) -> NeonU8 {
        unsafe {
            NeonU8 {
                low: vcombine_u8(vmovn_u16(ints[0].narrowed()), vmovn_u16(ints[1].narrowed())),
                high: vcombine_u8(vmovn_u16(ints[2].narrowed()), vmovn_u16(ints[3].narrowed())),
            }
        }
    }
}

/// [`weighted_sum16`] of sixteen pixels of three bytes.
#[inline(always)]
fn weighted_sum16_of3(pixels: &[u8; 48], weights: [u16; 3]) -> uint8x16_t {
    let rgb = unsafe { vld3q_u8(pixels.as_ptr()) };
    weighted_sum16(rgb.0, rgb.1, rgb.2, weights)
}

/// [`weighted_sum16`] of sixteen pixels of four bytes, the fourth dropped.
#[inline(always)]
fn weighted_sum16_of4(pixels: &[u8; 64], weights: [u16; 3]) -> uint8x16_t {
    let rgba = unsafe { vld4q_u8(pixels.as_ptr()) };
    weighted_sum16(rgba.0, rgba.1, rgba.2, weights)
}

#[inline(always)]
fn round_clamped_f32_to_i32(values: float32x4_t, high: float32x4_t) -> int32x4_t {
    unsafe { vreinterpretq_s32_u32(vcvtnq_u32_f32(vminq_f32(values, high))) }
}

#[inline(always)]
fn round_clamped_f64_octet(f64s: Halves<NeonF64>, high: NeonF64) -> NeonI32 {
    NeonI32 {
        low: round_clamped_f64_quad(f64s.low, high),
        high: round_clamped_f64_quad(f64s.high, high),
    }
}

/// Four lanes clamped to `[0, high]` and rounded: `fcvtnu` rounds to nearest, ties to even, and
/// saturates a negative or NaN lane to 0, so only the high bound is a separate step.
#[inline(always)]
fn round_clamped_f64_quad(f64s: NeonF64, high: NeonF64) -> int32x4_t {
    unsafe {
        vreinterpretq_s32_u32(vcombine_u32(
            round_clamped_pair(f64s.low, high.low),
            round_clamped_pair(f64s.high, high.high),
        ))
    }
}

#[inline(always)]
fn round_clamped_pair(values: float64x2_t, high: float64x2_t) -> uint32x2_t {
    unsafe { vmovn_u64(vcvtnq_u64_f64(vminq_f64(values, high))) }
}

/// The sixteen bytes of `channel` widened, as four quarters of four words.
#[inline(always)]
fn quarters(channel: uint8x16_t) -> [uint16x4_t; 4] {
    unsafe {
        let low = vmovl_u8(vget_low_u8(channel));
        let high = vmovl_high_u8(channel);
        [
            vget_low_u16(low),
            vget_high_u16(low),
            vget_low_u16(high),
            vget_high_u16(high),
        ]
    }
}

/// `weighted_sum_q16` of four pixels given as their channels' quarters.
#[inline(always)]
fn weighted_sum4(channels: [uint16x4_t; 3], weights: [u16; 3]) -> uint16x4_t {
    let [a, b, c] = channels;
    let [w0, w1, w2] = weights;
    unsafe {
        let sum = vmlal_n_u16(vmlal_n_u16(vmull_n_u16(a, w0), b, w1), c, w2);
        let odd = vandq_u32(vshrq_n_u32::<16>(sum), vdupq_n_u32(1));
        vshrn_n_u32::<16>(vaddq_u32(vaddq_u32(sum, vdupq_n_u32(0x7FFF)), odd))
    }
}

/// Sixteen pixels of four channels into `out`, as two rounds of `zip` and one `st1` of four
/// registers. Two `st4`s store the same bytes, but measured up to a sixth slower on an Apple core
/// in one loop body, by the order the compiler gives them.
#[inline(always)]
fn interleave4(channels: [uint8x16_t; 4], out: &mut [u8; 64]) {
    let [r, g, b, a] = channels;
    unsafe {
        let rg = [
            vreinterpretq_u16_u8(vzip1q_u8(r, g)),
            vreinterpretq_u16_u8(vzip2q_u8(r, g)),
        ];
        let ba = [
            vreinterpretq_u16_u8(vzip1q_u8(b, a)),
            vreinterpretq_u16_u8(vzip2q_u8(b, a)),
        ];
        vst1q_u8_x4(
            out.as_mut_ptr(),
            uint8x16x4_t(
                vreinterpretq_u8_u16(vzip1q_u16(rg[0], ba[0])),
                vreinterpretq_u8_u16(vzip2q_u16(rg[0], ba[0])),
                vreinterpretq_u8_u16(vzip1q_u16(rg[1], ba[1])),
                vreinterpretq_u8_u16(vzip2q_u16(rg[1], ba[1])),
            ),
        );
    }
}

/// [`Isa::weighted_sum3_u8`] of sixteen pixels given as their channels.
#[inline(always)]
fn weighted_sum16(c0: uint8x16_t, c1: uint8x16_t, c2: uint8x16_t, weights: [u16; 3]) -> uint8x16_t {
    let (a, b, c) = (quarters(c0), quarters(c1), quarters(c2));
    let words = [
        weighted_sum4([a[0], b[0], c[0]], weights),
        weighted_sum4([a[1], b[1], c[1]], weights),
        weighted_sum4([a[2], b[2], c[2]], weights),
        weighted_sum4([a[3], b[3], c[3]], weights),
    ];
    unsafe {
        vcombine_u8(
            vmovn_u16(vcombine_u16(words[0], words[1])),
            vmovn_u16(vcombine_u16(words[2], words[3])),
        )
    }
}
