/// Keep `build.rs` and `bindgen` on identical definitions. Link statically and keep thread safety
/// for concurrent decodes with independent `libraw_data_t` handles. Deflate DNG needs zlib
/// (`libz-sys`), as in LibRaw's `Makefile.dist`. The raw buffer starts at zero, so a sample no
/// decoder wrote is never uninitialized memory behind a `&[u16]`.
const DEFINES: &[&str] = &["LIBRAW_NODLL", "USE_ZLIB", "LIBRAW_CALLOC_RAWSTORE"];
