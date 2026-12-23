# Open issues

- **The image cache record serializes a shared flat gain by value**
  (`crates/lens/src/image/codec/mod.rs:98,169-177`): a gain held as
  `FrameGain::Shared(Arc<FlatGain>)` is written whole into each image's record and read back as that
  image's own `FrameGain::Own`, so images one flat divided no longer share it.
- **No node counts a shared flat gain's RAM** (`crates/lens/src/image/mod.rs:221`): an image's RAM
  adds its gain through `FrameGain::own_ram_bytes`, which is zero for `FrameGain::Shared`, whose
  owner is to count it; in `lens` no value owns the gain a FITS load or a copied image shares, so
  the cache's RAM figure leaves out each such grid, 1/16 of a plane per channel.
- **An image node refuses a picture by the memory free at that moment**
  (`crates/lens/src/image/nodes/io.rs:37`): the decode is capped at `SystemMemory::available()`, so
  one file can load in one run and fail in the next.
- **The hot masks of two halves of the real darks disagree**
  (`crates/lumos/src/calibration/calibration_masters/tests/real_data.rs:201`,
  `hot_mask_spatial_distribution_and_repeatability`): over the bundled X-Trans darks the halves and
  the whole set each flag 242 967 pixels, exactly the cap of 1 % of the photosites, and the halves
  share 164 881 of them, a Jaccard of 0.51 where the test asks 0.8. It fails the same way before the
  `lumos-precision` branch.
- **A number's range fill takes its figures under 4.5:1 in the dark scheme**
  (`crates/darkroom/src/gui/theme/const_editor_theme.rs:38`): `RANGE_FILL_ALPHA` lays 0.3 of the
  accent under the text, which on a hovered chip's `element_mid` reads 2.54:1. The light scheme
  reads 6.32:1.
- **The driver answers for a node that does not resolve, which a graph cannot hold**
  (`crates/darkroom/src/driver/shot.rs:240`, `crates/darkroom/src/driver/state.rs:231`): both ask
  `Scope::resolve` of a graph's own nodes and carry on past an `Err`, a legend with no ports and
  the reason in place of the func's name, where the load keeps such a node as a ghost and
  `Scope::decl` asserts the rest resolve.
- **The README asks for libclang to build** (`README.md:24-26`): no build reads it, as the bindings are
  committed in `crates/libraw/src/sys/bindings.rs`; `crates/libraw/bindgen` alone does.
- **The packaging comments describe an older build**
  (`crates/darkroom/packaging/linux/flatpak.sh:24`,
  `crates/darkroom/packaging/macos/bundle.sh:14,37`): they call the release link fat LTO, where the
  profile sets `lto = "thin"`. `flatpak.sh:36`, `install.sh:11` and
  `com.cssodessa.darkroom.desktop:14` in `crates/darkroom/packaging/linux` say `main.rs` sets the
  window's app id, where `crates/darkroom/src/lib.rs:61` does.
- **The default log filter names a crate the build does not hold**
  (`crates/darkroom/src/lib.rs:109`): `rmcp=warn`, and the function's doc explains it, where
  `Cargo.lock` has no `rmcp`.
- **The performance journal cites a missing file and branch** (`.notes/PERF.md:92`):
  `.notes/perf-redesigns-simd.md` and `spike-neon-pixel-mix`.
