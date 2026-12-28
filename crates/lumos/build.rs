//! Links clang's runtime on macOS, for the `__isPlatformVersionAtLeast` ONNX Runtime's CoreML
//! objects call. std defines the symbol too, but LTO drops it where native code alone calls it
//! ([rust#164915](https://github.com/rust-lang/rust/issues/164915)), and `ort-sys` links the runtime
//! no more ([ort#681](https://github.com/pykeio/ort/issues/681)). Here rather than in the app, so an
//! LTO bench links too. It goes once either is fixed.

#![expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "a build script asks the compiler and reads cargo's environment at build time, and \
              `common` is not one of its dependencies"
)]

use std::env;
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=DEVELOPER_DIR");
    let target_os = env::var("CARGO_CFG_TARGET_OS").expect("cargo states the target OS");
    if target_os == "macos" && env::var_os("CARGO_FEATURE_ML").is_some() {
        link_clang_runtime();
    }
}

fn link_clang_runtime() {
    let output = Command::new("cc")
        .arg("--print-runtime-dir")
        .output()
        .expect("run `cc`, which rustc links with");
    let dir = String::from_utf8(output.stdout).expect("the runtime's folder is UTF-8");
    let dir = Path::new(dir.trim());
    let runtime = dir.join("libclang_rt.osx.a");
    assert!(runtime.is_file(), "clang has no {}", runtime.display());
    println!("cargo::rustc-link-search=native={}", dir.display());
    println!("cargo::rustc-link-lib=clang_rt.osx");
}
