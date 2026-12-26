//! [`CacheKey`]: what a kept frame cache was decoded from and how, so a later run reuses only planes
//! it would have decoded the same way.

use common::FileIdentity;
use serde::{Deserialize, Serialize};

use crate::frame_store::stratified_samples::SAMPLE_LIMIT;
use crate::io::decoder::decode_version::DECODE_VERSION;
use crate::io::decoder::decoder_kind::DecoderKind;
use crate::io::load_ctx::LoadCtx;

/// What a cached frame's planes were decoded from and by.
///
/// A commit records it, and a reuse asks for it whole: the same file, decoder, version and options
/// give the same planes, while another HDU, null policy, float scale or X-Trans pass count decodes
/// others from the same bytes. The decoder and the options name the files too
/// ([`FrameSpill::cached`](crate::frame_store::decode_cache::frame_spill::FrameSpill::cached)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CacheKey {
    pub(crate) source: FileIdentity,
    pub(crate) decoder: DecoderKind,
    pub(crate) decode_version: u64,
    /// FNV-1a of the decode options of the [`LoadCtx`], as bitcode.
    pub(crate) options: u64,
    /// How many samples of a slot the frame keeps beside its planes, [`SAMPLE_LIMIT`].
    pub(crate) sample_limit: usize,
}

impl CacheKey {
    pub(crate) fn new(source: FileIdentity, decoder: DecoderKind, ctx: &LoadCtx) -> Self {
        Self {
            source,
            decoder,
            decode_version: DECODE_VERSION,
            options: ctx.decode.digest(),
            sample_limit: SAMPLE_LIMIT,
        }
    }
}
