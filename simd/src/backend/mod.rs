//! Select the baseline at compile time. AArch64 uses NEON, x86_64 requires AVX2 and FMA
//! (x86-64-v3), and other architectures dispatch to `Portable`.

#[cfg(all(
    target_arch = "x86_64",
    not(all(target_feature = "avx2", target_feature = "fma"))
))]
compile_error!(
    "the x86 baseline is x86-64-v3: build with `-C target-cpu=x86-64-v3`, as `.cargo/config.toml` does"
);

#[cfg(target_arch = "x86_64")]
pub(crate) mod avx2_fma;
#[cfg(target_arch = "aarch64")]
pub(crate) mod neon;
#[cfg(any(
    feature = "internals",
    not(any(target_arch = "x86_64", target_arch = "aarch64"))
))]
pub(crate) mod portable;
