/// Keep `build.rs` and `bindgen` on identical definitions. Link statically and keep thread safety
/// for concurrent decodes with independent `libraw_data_t` handles. Deflate DNG needs zlib
/// (`libz-sys`), as in LibRaw's `Makefile.dist`.
const DEFINES: &[&str] = &["LIBRAW_NODLL", "USE_ZLIB"];
