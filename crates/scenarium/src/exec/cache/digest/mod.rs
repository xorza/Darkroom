//! Content digests for node outputs: the validity key for the per-slot RAM cache and the
//! node-keyed disk cache.
//!
//! A node's output is a pure function of its function identity, its resolved input values, the
//! outputs of its upstream producers, and the prepared identities of external resources it reads.
//! [`RuntimeCache::node_digest`](crate::exec::cache::runtime_cache::RuntimeCache::node_digest)
//! folds that into a 256-bit BLAKE3 digest, reading each `Wire` producer's already-stamped digest
//! (the resolver computes digests producer-first). This module owns the encoding: the hasher, the
//! tags, and the [`DOMAIN`] versioning them. External identities come from the path memo, filled
//! once per run by a [`StampJob`](crate::exec::cache::stamp_job::StampJob), keeping the fold
//! I/O-free. Equal digests mean an identical computation, on this machine or any other.
//!
//! **Trust boundary (what is not folded).** Violating one of these is a false hit, a stale value
//! served:
//! - **A func's id and revision are the implementation contract.** The fold reads the func's
//!   [`FuncRef`](crate::decl::func::func_signature::FuncRef), its id, revision and port signature,
//!   never the lambda. A func whose result changes keeps its id and raises its
//!   [`revision`](crate::FuncBuilder::revision), as Dagster's
//!   [`code_version`](https://dagster.io/docs/guides/build/assets/asset-versioning-and-caching);
//!   that also drops the node's persistent `state`/`event_state` at the next install
//!   ([`Executor::reconcile`](crate::exec::executor::Executor::reconcile)). Refused: a fingerprint
//!   of the whole build, which discards every kept value at each update, as
//!   [ccache](https://ccache.dev/manual/latest.html) does for its compiler; a new id for each
//!   change, as saved graphs bind to the id.
//! - **`Pure` must be pure.** A `Pure` node that reads hidden state (context resources, time, RNG)
//!   has a stable digest regardless; declare it `Impure` (no digest, never cached).
//! - **`FsPath` identity is the file's [`FileIdentity`]**, or that of every file beneath a
//!   directory (empty directories are not part of it), prepared by
//!   [`RuntimeCache::prepare`](crate::exec::cache::runtime_cache::RuntimeCache::prepare). A
//!   same-size edit within one timestamp tick, on a system that states no change time or file id,
//!   can slip through; explicit runtime cache eviction removes the affected node and downstream
//!   blobs.
//! - **A reference is dereferenced only through an input declared with its resource type.** A
//!   lambda that reads a file through an `Any`/`String` input keys nothing and can serve stale
//!   content.
//! - **Custom-value blob format** is disk identity, not value identity. Each blob stamps the
//!   versions of the codecs its values use; changing one invalidates only the relevant disk blobs.

use blake3::Hasher;
use common::FileIdentity;

use crate::data::const_value::ConstValue;

/// Domain separator mixed into every node digest. Bump the suffix when the hashing scheme changes.
pub(super) const DOMAIN: &[u8] = b"scenarium-cache-v9";

/// 256-bit content digest. Cross-machine stable for a given binary. A newtype so an arbitrary byte
/// array can't pose as a digest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Digest(pub(crate) [u8; 32]);

/// A fixed-size value that folds into a [`DigestHasher`] as its little-endian bytes, so a digest
/// is stable across architectures. `usize`/`isize` are deliberately excluded: their width is
/// platform-dependent.
pub(super) trait DigestPod {
    fn write_le(self, hasher: &mut DigestHasher);
}

macro_rules! digest_pod_ints {
    ($($t:ty),*) => {
        $(impl DigestPod for $t {
            fn write_le(self, hasher: &mut DigestHasher) {
                hasher.write_bytes(&self.to_le_bytes());
            }
        })*
    };
}
digest_pod_ints!(u32, u64, u128, i64, i128);

impl DigestPod for f32 {
    fn write_le(self, hasher: &mut DigestHasher) {
        hasher.write_bytes(&self.to_bits().to_le_bytes());
    }
}
impl DigestPod for f64 {
    fn write_le(self, hasher: &mut DigestHasher) {
        hasher.write_bytes(&self.to_bits().to_le_bytes());
    }
}
impl DigestPod for bool {
    fn write_le(self, hasher: &mut DigestHasher) {
        hasher.write_bytes(&[u8::from(self)]);
    }
}

/// One input's discriminant in a node digest.
///
/// The whole space in one place, because three folds write it and a value repeated between them
/// would make two different inputs key alike. Written through [`DigestHasher::write_input_tag`].
#[derive(Clone, Copy, Debug)]
pub(super) enum InputTag {
    /// Nothing bound.
    Unbound = 0,
    /// An authored constant, its value following.
    Const = 1,
    /// A producer port, its digest and port index following.
    Wire = 2,
    /// A resource input, the referent's identity following.
    BoundPaths = 3,
    /// A resource input handed something that is not a path; the marker stands alone.
    BoundMistyped = 4,
    /// One path slot naming nothing. Stands in place of the identity a named path would fold, so
    /// an unset slot keys on its position.
    UnsetPath = 5,
    /// One path slot naming a file, its identity following.
    FilePath = 6,
    /// One path slot naming a folder, the digest of every file beneath it following.
    DirPath = 7,
}

/// A fluent builder for a [`Digest`], a thin wrapper over the BLAKE3 hasher. PODs fold
/// little-endian ([`DigestPod`]), and variable-length data is length-prefixed
/// ([`write_str`](Self::write_str)) so `"ab"+"c"` can't collide with `"a"+"bc"`.
#[derive(Clone, Debug)]
pub(super) struct DigestHasher(Hasher);

impl DigestHasher {
    pub(super) fn new() -> Self {
        Self(Hasher::new())
    }

    /// Fold raw bytes verbatim (no length prefix), for fixed-size data.
    pub(super) fn write_bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.update(bytes);
        self
    }

    /// Fold one input's discriminant; the one place an [`InputTag`] becomes a byte.
    pub(super) fn write_input_tag(&mut self, tag: InputTag) -> &mut Self {
        self.write_bytes(&[tag as u8])
    }

    pub(super) fn write_pod<T: DigestPod>(&mut self, value: T) -> &mut Self {
        value.write_le(self);
        self
    }

    /// Fold a `u64` length then the bytes, so concatenations can't collide.
    pub(super) fn write_len_prefixed(&mut self, bytes: &[u8]) -> &mut Self {
        self.write_pod(bytes.len() as u64).write_bytes(bytes)
    }

    pub(super) fn write_str(&mut self, s: &str) -> &mut Self {
        self.write_len_prefixed(s.as_bytes())
    }

    pub(super) fn write_digest(&mut self, digest: &Digest) -> &mut Self {
        self.write_bytes(&digest.0)
    }

    /// Fold a file's identity in [`FileIdentity::write_to`]'s fixed layout.
    pub(super) fn write_file_identity(&mut self, file: &FileIdentity) -> &mut Self {
        file.write_to(|bytes| {
            self.write_bytes(bytes);
        });
        self
    }

    pub(super) fn finish(&self) -> Digest {
        Digest(self.0.finalize().into())
    }

    /// Fold one constant's own value: a discriminant tag plus a length-prefixed payload.
    ///
    /// Filesystem-path values fold only their authored path strings; the caller folds the files
    /// they point at through `PathIdentities::hash`.
    pub(super) fn write_static(&mut self, value: &ConstValue) {
        match value {
            ConstValue::Null => {
                self.write_bytes(&[0]);
            }
            ConstValue::Float(v) => {
                self.write_bytes(&[1]).write_pod(*v);
            }
            ConstValue::Int(v) => {
                self.write_bytes(&[2]).write_pod(*v);
            }
            ConstValue::Bool(v) => {
                self.write_bytes(&[3]).write_pod(*v);
            }
            ConstValue::String(s) => {
                self.write_bytes(&[4]).write_str(s);
            }
            ConstValue::FsPath(path) => {
                self.write_bytes(&[5]).write_str(path);
            }
            ConstValue::FsPaths(paths) => {
                self.write_bytes(&[6]).write_pod(paths.len() as u64);
                for path in paths {
                    self.write_str(path);
                }
            }
            ConstValue::Enum(name) => {
                self.write_bytes(&[7]).write_str(name);
            }
        }
    }
}

impl Default for DigestHasher {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
