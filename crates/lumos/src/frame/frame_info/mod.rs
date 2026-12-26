//! [`FrameInfo`]: what a frame is, read from its file's header without decoding it, and what it is
//! worth to a memory estimate.

use imaginarium::PlanarDesc;

use crate::frame::frame_stats::FrameStats;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::Demosaic;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::flags::pixel_flags::DilationScratch;
use crate::image::frame::{Frame, Samples};
use crate::image::frame_desc;
use crate::memory::memory_footprint::MemoryFootprint;
use crate::noise::mosaic_noise_measure::MosaicNoiseMeasure;

/// What a frame is, read from its header: its shape, its sensor's pattern — `None` for a frame of
/// planes, no sensor frame — what its decoder holds, and the bytes of the flat gain its file
/// stores, none for a file with none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameInfo {
    pub(crate) desc: PlanarDesc,
    pub(crate) cfa_type: Option<CfaType>,
    pub(crate) decoder: DecoderBytes,
    pub(crate) gain_bytes: usize,
}

/// What a decoder holds while it makes a frame, beside the frame's own bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DecoderBytes {
    /// Held until the frame's samples are allocated, then freed: a camera RAW's whole file, which
    /// LibRaw parses in place until it unpacked the sensor data.
    pub(crate) source: usize,
    /// Held beside the frame while it is made: the raw buffer LibRaw unpacks into, a FITS file's
    /// chunk buffers.
    pub(crate) beside: usize,
}

impl DecoderBytes {
    /// The peak of a decode that makes a frame of `frame` bytes: what stays beside, with the source
    /// before the frame and the frame after it.
    pub(crate) const fn peak(self, frame: usize) -> usize {
        self.beside
            + if self.source > frame {
                self.source
            } else {
                frame
            }
    }
}

impl FrameInfo {
    /// What `image`, decoded already, settles, its decoder having held `decoder` beside it.
    pub(crate) fn of_decoded(image: &Frame<impl Samples>, decoder: DecoderBytes) -> Self {
        Self {
            desc: image.desc(),
            cfa_type: image.sensor_pattern(),
            decoder,
            gain_bytes: image.flat_gain().map_or(0, |gain| gain.ram_bytes()),
        }
    }

    /// The frame's decode: its samples and its flag plane kept, which a decoder that flags
    /// saturation gives most frames, and the decoder's bytes on the way.
    pub(crate) const fn decoded(self) -> MemoryFootprint {
        let frame = frame_desc::decoded_byte_len(self.desc);
        MemoryFootprint {
            kept: frame,
            peak: self.decoder.peak(frame),
        }
    }

    /// What one such frame's way into a stack holds on `workers`: its decode, then its statistics
    /// beside the frame.
    pub(crate) fn footprint(self, workers: usize) -> MemoryFootprint {
        self.decoded().beside(FrameStats::heap_bytes(
            self.desc,
            self.cfa_type.and_then(CfaType::mosaic),
            workers,
        ))
    }

    /// `way`, which ends on the frame's decoded mosaic, then the demosaic on `workers`, an X-Trans
    /// one in `passes`: the noise the demosaic measures on the mosaic beside it, the block ORs its
    /// flags grow by to the demosaic's support, then the demosaic, which carries the flags to the
    /// frame it makes.
    pub(crate) fn demosaiced(
        self,
        way: MemoryFootprint,
        passes: MarkesteijnPasses,
        workers: usize,
    ) -> MemoryFootprint {
        let cfa_type = self
            .cfa_type
            .expect("a frame that demosaics is a sensor frame");
        let size = self.desc.size();
        let noise = cfa_type
            .mosaic()
            .map_or(0, |mosaic| MosaicNoiseMeasure::heap_bytes(size, mosaic));
        let dilation = cfa_type
            .mosaic()
            .map_or(0, |_| DilationScratch::heap_bytes(size, workers));
        let flags = frame_desc::flag_plane_byte_len(self.desc);
        let demosaic = Demosaic::of(cfa_type, passes).footprint(self.desc, workers);
        way.beside(noise).beside(dilation).then(MemoryFootprint {
            kept: demosaic.kept + flags,
            peak: demosaic.peak + flags,
        })
    }
}

#[cfg(test)]
mod tests;
