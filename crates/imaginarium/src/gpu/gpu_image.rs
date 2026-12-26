use std::iter;
use std::sync::mpsc;

use crate::gpu::Gpu;
use crate::gpu::error::GpuError;
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;

/// Image data on the GPU, as a storage buffer of tightly packed pixel bytes with no row
/// padding or stride; shaders address it per `u32` word. Only the buffer's total size is
/// rounded up to a multiple of 4 (`COPY_BUFFER_ALIGNMENT`); the trailing bytes are never
/// read back.
///
/// # Panics
/// A transfer or an op on it panics inside `wgpu` when the device is lost or its memory runs out.
#[derive(Debug)]
pub struct GpuImage {
    buffer: wgpu::Buffer,
    pub(crate) desc: InterleavedDesc,
}

impl GpuImage {
    pub const fn desc(&self) -> InterleavedDesc {
        self.desc
    }

    pub fn from_image(gpu: &Gpu, image: &InterleavedImage) -> Result<Self, GpuError> {
        let desc = image.desc();
        let buffer = Self::buffer(gpu, desc, true)?;
        {
            let mut mapped = buffer
                .slice(..)
                .get_mapped_range_mut()
                .expect("a buffer mapped at creation maps whole");
            let byte_len = desc.byte_len();
            let padding = mapped.len() - byte_len;
            mapped.slice(..byte_len).copy_from_slice(image.bytes());
            mapped.slice(byte_len..).copy_from_slice(&[0; 3][..padding]);
        }
        buffer.unmap();
        Ok(Self { buffer, desc })
    }

    pub fn new_empty(gpu: &Gpu, desc: InterleavedDesc) -> Result<Self, GpuError> {
        Ok(Self {
            buffer: Self::buffer(gpu, desc, false)?,
            desc,
        })
    }

    /// A storage buffer for `desc`, or an error when the device cannot bind one that large.
    fn buffer(
        gpu: &Gpu,
        desc: InterleavedDesc,
        mapped_at_creation: bool,
    ) -> Result<wgpu::Buffer, GpuError> {
        let byte_len = buffer_byte_len(desc);
        if byte_len > gpu.max_buffer_byte_len() {
            return Err(GpuError::BufferTooLarge {
                desc,
                byte_len,
                max: gpu.max_buffer_byte_len(),
            });
        }
        Ok(gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_image_buffer"),
            size: byte_len,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation,
        }))
    }

    pub fn to_image(&self, gpu: &Gpu) -> Result<InterleavedImage, GpuError> {
        let staging = Readback::start(gpu, &self.buffer, buffer_byte_len(self.desc)).wait(gpu)?;
        let mut image = InterleavedImage::new_zeroed(self.desc);
        {
            let mapped = staging
                .slice(..)
                .get_mapped_range()
                .expect("the map callback reported success");
            image
                .bytes_mut()
                .copy_from_slice(&mapped[..self.desc.byte_len()]);
        }
        staging.unmap();
        Ok(image)
    }

    pub fn clone_buffer(&self, gpu: &Gpu) -> Result<Self, GpuError> {
        let copy = Self::new_empty(gpu, self.desc)?;
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("gpu_image_clone_encoder"),
            });
        encoder.copy_buffer_to_buffer(&self.buffer, 0, &copy.buffer, 0, buffer_byte_len(self.desc));
        gpu.queue.submit(iter::once(encoder.finish()));
        Ok(copy)
    }

    pub(crate) const fn read_buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    #[expect(
        clippy::needless_pass_by_ref_mut,
        reason = "`&mut self` keeps a shader from writing an image the caller only lent"
    )]
    pub(crate) const fn write_buffer(&mut self) -> &wgpu::Buffer {
        &self.buffer
    }
}

#[derive(Debug)]
struct Readback {
    staging: wgpu::Buffer,
    mapped: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
}

impl Readback {
    fn start(gpu: &Gpu, buffer: &wgpu::Buffer, byte_len: u64) -> Self {
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_image_staging"),
            size: byte_len,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("gpu_image_readback_encoder"),
            });
        encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, byte_len);
        gpu.queue.submit(iter::once(encoder.finish()));

        let (sender, mapped) = mpsc::sync_channel(1);
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result).ok();
            });
        Self { staging, mapped }
    }

    /// The mapped staging buffer, blocking until the device has run the copy.
    fn wait(self, gpu: &Gpu) -> Result<wgpu::Buffer, GpuError> {
        gpu.wait();
        // A concurrent poll on a shared device may claim this callback and fire it just
        // after our wait returns, so block on the handoff, not the poll.
        self.mapped.recv().expect("the map callback runs once")?;
        Ok(self.staging)
    }
}

/// The packed byte size rounded up to `COPY_BUFFER_ALIGNMENT`, a whole number of `u32`
/// words: the only padding a buffer has, 1-3 bytes at its end.
const fn buffer_byte_len(desc: InterleavedDesc) -> u64 {
    desc.byte_len().next_multiple_of(4) as u64
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::gpu::Gpu;
    use crate::gpu::gpu_image::Readback;

    /// The first `count` words of a storage buffer, read back through a staging copy.
    pub(crate) fn read_back_words(gpu: &Gpu, buffer: &wgpu::Buffer, count: u32) -> Vec<u32> {
        let staging = Readback::start(gpu, buffer, u64::from(count) * 4)
            .wait(gpu)
            .unwrap();
        let words = bytemuck::cast_slice(&staging.slice(..).get_mapped_range().unwrap()).to_vec();
        staging.unmap();
        words
    }
}

#[cfg(test)]
mod tests {
    use common::{USize2, thread};
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::color::color_format::ColorFormat;
    use crate::gpu::error::GpuError;
    use crate::gpu::gpu_image::GpuImage;
    use crate::interleaved::interleaved_desc::InterleavedDesc;
    use crate::test_internals::create_test_image;
    use crate::test_internals::gpu::test_gpu;

    /// Raises its flag as it drops, so the poll thread stops however the read-back ends, a
    /// panic included: `thread::scope` joins it before passing the panic on and would wait
    /// for ever. `Relaxed`, as the flag publishes no other data.
    struct StopOnDrop<'a>(&'a AtomicBool);

    impl Drop for StopOnDrop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    /// 16385 × 16384 pixels of 16 B are 4 295 229 440 B, more than the 4 294 967 295 any device
    /// binds: refused by name before a buffer is made.
    #[test]
    fn an_image_no_device_binds_is_refused() {
        let gpu = test_gpu();
        let desc = InterleavedDesc::new(USize2::new(16_385, 16_384), ColorFormat::RGBA_F32);
        let max = gpu.max_buffer_byte_len();
        assert!(matches!(
            GpuImage::new_empty(gpu, desc),
            Err(GpuError::BufferTooLarge {
                desc: refused,
                byte_len: 4_295_229_440,
                max: at_most,
            }) if refused == desc && at_most == max
        ));
    }

    /// Every format, at a width whose packed size is not a whole number of words, comes
    /// back byte for byte, and through a buffer copy while another thread polls the device, which
    /// may run the read-back's callback in its place.
    #[test]
    fn upload_and_read_back_round_trip() {
        let gpu = test_gpu();
        for format in ColorFormat::ALL {
            let image = create_test_image(format, USize2::new(7, 3), 11);
            let uploaded = GpuImage::from_image(gpu, &image).unwrap();
            assert_eq!(
                uploaded.to_image(gpu).unwrap().bytes(),
                image.bytes(),
                "{format}"
            );

            let copy = uploaded.clone_buffer(gpu).unwrap();
            let done = AtomicBool::new(false);
            let read_back = thread::scope(|scope| {
                scope.spawn("gpu-poll", || {
                    while !done.load(Ordering::Relaxed) {
                        gpu.device.poll(wgpu::PollType::Poll).unwrap();
                        std::thread::yield_now();
                    }
                });
                let _stop = StopOnDrop(&done);
                copy.to_image(gpu).unwrap()
            });
            assert_eq!(
                read_back.bytes(),
                image.bytes(),
                "{format}, polled elsewhere"
            );
        }
    }
}
