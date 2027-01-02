# Open issues

- **Palantir frees a streamed image's pixels on the frame.** `AttachedStore::pump` drops the whole
  raster on the frame that writes its last band, and `WgpuImageStore::free` on the frame that lets
  the image go (`palantir/crates/palantir-render/src/gpu/resource/wgpu_image_store.rs`). A 24 MP
  image holds 96 MB there. Darkroom frees its own pictures off the frame for the same reason
  (`gui/state/preview_store/job_queue.rs`). Found by reading, not measured.
