- move the macOS `application:openURLs:` hook (`darkroom/src/platform/macos/open_files.rs`) into palantir's winit host as `App::open_files` once palantir moves past winit 0.30 and its `objc2-app-kit` 0.2
- dropping a file on the canvas, once winit 0.31

- a node that merges mono masters of several filters into a color image, as `Align To` of `Stack Lights` puts them on one grid
- auto chosen reference frame for stacking and manually specified
- visual node groups
- shared simd library

- 3. StagingBelt::discard_free_chunks. It frees belt chunks that were not used since the last recall. UploadStaging (src/gpu/resource/upload_staging.rs) says the belt keeps every chunk for its whole life. It works around that by giving each upload larger than a chunk its own buffer, but a burst of many small uploads, like a first frame full of new glyphs, still grows the chunk count for good. Calling discard_free_chunks after a run of quiet frames would make the belt shrink back, as the "Scratch decays" rule in src/gpu/AGENTS.md asks.
  - Cost: it needs an idle window so chunks don't churn. Calling it every frame would drop chunks that are used every other frame.
