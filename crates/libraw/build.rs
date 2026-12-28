#![expect(
    clippy::disallowed_methods,
    reason = "a build script reads cargo's environment and the sources it compiles, at build time"
)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

include!("defines.rs");

fn main() {
    let root = Path::new("LibRaw");
    compile(root);

    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=defines.rs");
    println!("cargo::rerun-if-changed=shim");
    for dir in ["src", "libraw", "internal"] {
        println!("cargo::rerun-if-changed={}", root.join(dir).display());
    }
}

fn compile(root: &Path) {
    let mut sources = Vec::new();
    collect_sources(&root.join("src"), &mut sources);
    assert!(
        !sources.is_empty(),
        "no LibRaw sources under {}: run `git submodule update --init crates/libraw/LibRaw`",
        root.display()
    );
    sources.sort();
    // Not part of LibRaw: accessors for state its C API does not expose and the lock on its list of
    // allocations, compiled with it to see the same headers and defines.
    sources.push(PathBuf::from("shim/internal.cpp"));
    sources.push(PathBuf::from("shim/shared_memmgr.cpp"));

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .include(root)
        .files(&sources)
        .flag_if_supported("-pthread")
        // No fused multiply-add: aarch64 has FMA in its baseline, where this x64 build has none, and
        // Clang's `on` and GCC's `fast` defaults would round float stages differently on the two.
        // Refused: the defaults, which an LLVM issue and a GCC report trace such a difference to
        // (<https://github.com/llvm/llvm-project/issues/91824>). Cost: possibly slower float code on
        // aarch64. MSVC takes no such flag, and x64 has no FMA to fuse with here.
        .flag_if_supported("-ffp-contract=off")
        // MSVC's unwinding model, which LibRaw's own makefile passes: without one a throw does not
        // destroy the objects of the frames it leaves
        // (<https://learn.microsoft.com/en-us/cpp/build/reference/eh-exception-handling-model>).
        .flag_if_supported("/EHsc")
        // The decoders at full optimization in every profile; the crate's own Rust keeps its
        // profile's level.
        .opt_level(3)
        .warnings(false)
        .extra_warnings(false);
    for define in DEFINES {
        build.define(define, None);
    }
    let shared_memmgr = env::current_dir()
        .expect("a build script runs in its package")
        .join("shim/shared_memmgr.h");
    let include_first = if build.get_compiler().is_like_msvc() {
        "/FI"
    } else {
        "-include"
    };
    build.flag(include_first).flag(shared_memmgr);
    build.include(zlib_include());
    build.compile("raw");
}

/// The headers of the zlib `libz-sys` built, which it names through its `links = "z"`.
fn zlib_include() -> PathBuf {
    PathBuf::from(env::var_os("DEP_Z_INCLUDE").expect("libz-sys states its include directory"))
}

/// Every `.cpp` under `src/` except the `*_ph.cpp` placeholders, which stub out processing stages
/// and define the same symbols as the real ones.
fn collect_sources(dir: &Path, sources: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("readable LibRaw source directory") {
        let path = entry.expect("readable directory entry").path();
        if path.is_dir() {
            collect_sources(&path, sources);
        } else if path.extension().is_some_and(|ext| ext == "cpp")
            && !path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.ends_with("_ph"))
        {
            sources.push(path);
        }
    }
}
