//! Write each [`Kernel`] once, generic over an [`Isa`] token. [`Kernel::dispatch`] selects
//! [`IsaTier::widest`] at compile time. The baseline is AVX2 with FMA on x86_64 (required at build
//! time), NEON on aarch64 and `Portable` lane loops elsewhere.
//!
//! Logical vectors are always 256 bits, one AVX2 register or two NEON registers. Tails and
//! reductions therefore share a lane order. Results match bit for bit across backends except for
//! NaN signs and payloads. Tests compare hardware overrides to `Portable` operation by operation.
//!
//! Kernels use safe loads from fixed-size arrays obtained through `as_chunks` or checked slices.
//! Inline operations reached by [`Kernel::run`] with `#[inline(always)]` to avoid a cross-crate
//! call per vector. Call repeated loads and gathers directly because closures cannot carry that
//! attribute.

#[expect(
    clippy::disallowed_types,
    reason = "the backends are the one place the workspace names a vector register"
)]
mod backend;
mod f32x8;
mod f64x4;
mod frexp;
mod full_scale;
mod halves;
mod i32x8;
mod isa;
mod isa_tier;
mod kernel;
mod mask8;
mod math;
mod u16x16;
mod u8x32;

#[cfg(target_arch = "x86_64")]
pub use crate::backend::avx2_fma::{
    Avx2Fma, f32x8::Avx2F32, f64x4::Avx2F64, i32x8::Avx2I32, mask8::Avx2Mask, u8x32::Avx2U8,
    u16x16::Avx2U16,
};
#[cfg(target_arch = "aarch64")]
pub use crate::backend::neon::{
    Neon, f32x8::NeonF32, f64x4::NeonF64, i32x8::NeonI32, mask8::NeonMask, u8x32::NeonU8,
    u16x16::NeonU16,
};
#[cfg(any(
    feature = "internals",
    not(any(target_arch = "x86_64", target_arch = "aarch64"))
))]
pub use crate::backend::portable::{
    Portable, f32x8::PortableF32, f64x4::PortableF64, i32x8::PortableI32, mask8::PortableMask,
    u8x32::PortableU8, u16x16::PortableU16,
};
pub use crate::f32x8::{F32_LANES, F32x8};
pub use crate::f64x4::{F64_LANES, F64x4};
pub use crate::frexp::Frexp;
pub use crate::full_scale::FullScale;
pub use crate::halves::Halves;
pub use crate::i32x8::{I32_LANES, I32x8};
pub use crate::isa::{Isa, Mask};
pub use crate::isa_tier::IsaTier;
pub use crate::kernel::Kernel;
pub use crate::mask8::Mask8;
pub use crate::math::{ASINH_LOG_FROM, Math};
pub use crate::u8x32::{U8_LANES, U8x32};
pub use crate::u16x16::{U16_LANES, U16x16};

#[cfg(test)]
mod tests;
