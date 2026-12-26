use thiserror::Error;

use crate::interleaved::interleaved_desc::InterleavedDesc;

/// Why the GPU or one of its buffers is not there.
#[derive(Debug, Error)]
pub enum GpuError {
    #[error("no suitable GPU adapter")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("the GPU device does not open")]
    Device(#[from] wgpu::RequestDeviceError),
    /// An image whose buffer, `byte_len` bytes, is past the `max` the device binds.
    #[error("a {desc} image needs a {byte_len}-byte buffer; this device binds at most {max}")]
    BufferTooLarge {
        desc: InterleavedDesc,
        byte_len: u64,
        max: u64,
    },
    #[error("the GPU buffer does not map")]
    Map(#[from] wgpu::BufferAsyncError),
}
