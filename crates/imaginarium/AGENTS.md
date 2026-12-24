# Imaginarium

Pixels in two layouts — interleaved images in every supported pixel format,
and `f32` planes — with the lossless conversions between them, the raster
codecs, and the image ops on a **CPU (SIMD) and a GPU (wgpu compute)
backend**. lens runs its ops as nodes; lumos holds its frames' planes and
reads rasters through its codecs.

- **GPU is optional**, behind the `wgpu` feature (off by default). CPU paths
  compile and pass without it. The tests of a build with it need a GPU
  adapter, a headless machine a software Vulkan driver, and fail without one:
  a test that skips passes, and nobody sees that it did not run.
- **Every format.** A new op or shader handles the full format set, or
  declares the narrower list it supports.
- **One rounding rule.** Narrowing into an integer sample rounds to nearest,
  ties to even, and saturates; the vector kernels take it from the `simd`
  crate's clamped round, the shaders follow it, and every GPU test compares
  with the CPU result.
- **`f32` is nominal `[0, 1]` and unbounded.** 1.0 is full scale for a
  mid-point and a brightness offset; an op clamps an `f32` result only to the
  ends its `Clamp` parameter names, and an integer format saturates on store
  alone. A linear stack holds values past white and below black, and clamping
  in an op loses them. This is GIMP's float mode and the unbounded linear data
  lumos's `SampleDomain` records. Refused: a clamp to `[0, 1]` in each op,
  which makes an `f32` chain lossy.
- **An op that moves black holds it by default.** Contrast/brightness and
  blend take `Clamp::Black` unless told otherwise, as Nuke's Grade node has
  its black clamp on and its white clamp off
  ([Grade](https://learn.foundry.com/nuke/content/reference_guide/color_nodes/grade.html)):
  a stars layer darkened below black otherwise takes that much from every
  pixel a later Add meets, while a highlight past white is data. A blend
  holds its color channels after the alpha mix; its modes are bare formulas.
  Refused: no clamp, as GEGL's brightness-contrast has it, which leaves that
  Add wrong with nothing to show it; a fixed clamp per blend mode, Add at
  white and Subtract at black, which loses a linear Add's star cores.
- **Pixels alone.** `InterleavedImage` and `PlanarImage` hold samples; lumos
  wraps the planes with its metadata, flags and flat gain. Refused: an image
  with a metadata field, which would carry FITS keywords into the raster ops.
- **A decoded image stands as its file says it is seen**: turned by the EXIF or TIFF orientation,
  its alpha straight, so no caller reads a tag. Refused: handing the tag on, which each reader has
  to know of and lumos's row order would contradict.
- **A JPEG decodes through `zune-jpeg` itself, and a cut one is refused**, as
  [Pillow](https://pillow.readthedocs.io/en/stable/reference/ImageFile.html) refuses it by
  default; one that lacks its end marker alone holds the whole picture and reads. Refused:
  `image`'s own decoder over the same crate, which fills the missing rows with gray and offers no
  way to tell.
- **A JPEG's quality is stated by who saves it**, and `JpegQuality::default()` is 85,
  [GIMP's](https://docs.gimp.org/3.2/en/file-jpeg-export.html) default. Refused: a raster format
  that carries its quality, as the quality is known before the path is and the format after.
- **A BigTIFF is written only past what a classic TIFF holds**, 4 GiB, as fewer programs read one.
- **A warp's steps act in the order of their calls**, and a scale or a turn may name the point that
  stays put: the order in which
  [CSS](https://drafts.csswg.org/css-transforms-2/#ctm) composes its translate, rotate and scale
  about an origin, read from the point outwards. Refused: a call that multiplies from the right, as
  `glam`'s own product reads, which moves an image before it scales it.
- **Nearest takes the pixel whose area holds the point**, the rule of a GPU's texture unit. Refused:
  rounding a centre-based position to even, under which a half-pixel shift doubles some pixels and
  drops others.
