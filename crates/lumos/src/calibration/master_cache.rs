//! [`MasterCache`]: where a master build keeps a role's master between runs, under a [`MasterKey`].

use std::fmt;
use std::path::Path;

use common::FileIdentity;

use crate::calibration::master_role::MasterRole;
use crate::image::cfa::cfa_image::CfaImage;
use crate::ingest::ingest_config::IngestConfig;
use crate::io::decoder::decode_version::DECODE_VERSION;

/// The reference `master_snapshot` (`internals::characterization`) compares the master stack with:
/// a bias, a dark and a flat with the bias taken from each frame, stacked from mosaic FITS frames.
/// A change that moves the stack past the tolerance writes it anew, which moves every
/// [`MasterKey`], so no master a cache kept from the older stack is reused.
const MASTER_REFERENCE: &[u8] = include_bytes!("../../snapshots/master.ron");

/// What one role's master is stacked from, as a digest: each frame's name and identity, how lumos
/// stacks it, and the keys of the masters taken from each frame (a flat's bias and flat-dark). A
/// master stacked before its subtractor changed, by an older lumos, under other decode options, or
/// from a frame since rewritten has another key, and is stacked again.
///
/// The frames' identities are read before the stack reads them, so a frame changed while it was
/// stacked keys its old content, and the next build stacks the role again. It displays as 64 hex
/// digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MasterKey([u8; 32]);

impl MasterKey {
    /// The key of `role`'s master stacked by this lumos from `frames` under `ingest`, each frame
    /// first losing the masters of `subtracted`; `None` when a frame's identity cannot be read,
    /// whose stack then reports why.
    pub(crate) fn of(
        role: MasterRole,
        frames: &[&Path],
        ingest: &IngestConfig,
        subtracted: &[Self],
    ) -> Option<Self> {
        // Whatever varies in length goes in after its length, so no two inputs share their bytes.
        let count = |hasher: &mut blake3::Hasher, count: usize| {
            let count = u64::try_from(count).expect("a length in memory fits u64");
            hasher.update(&count.to_le_bytes());
        };
        let sized = |hasher: &mut blake3::Hasher, bytes: &[u8]| {
            count(hasher, bytes.len());
            hasher.update(bytes);
        };
        let mut hasher = blake3::Hasher::new();
        hasher.update(&DECODE_VERSION.to_le_bytes());
        sized(&mut hasher, MASTER_REFERENCE);
        hasher.update(&ingest.decode.digest().to_le_bytes());
        sized(&mut hasher, role.extname().as_bytes());
        count(&mut hasher, frames.len());
        for frame in frames {
            let name = frame.file_name()?.as_encoded_bytes();
            let identity = FileIdentity::of(frame).ok()?;
            sized(&mut hasher, name);
            identity.write_to(|bytes| {
                hasher.update(bytes);
            });
        }
        count(&mut hasher, subtracted.len());
        for key in subtracted {
            hasher.update(&key.0);
        }
        Some(Self(*hasher.finalize().as_bytes()))
    }
}

impl fmt::Display for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// One role's master as a cache sees it: the role, its frames, and the key it is kept under.
#[derive(Debug, Clone, Copy)]
pub struct MasterSlot<'a> {
    pub role: MasterRole,
    pub frames: &'a [&'a Path],
    pub key: MasterKey,
}

/// Where [`CalibrationMasters::build`](crate::CalibrationMasters::build) keeps a role's master
/// between runs: read before the role is stacked, written once it is. A cache never fails a build:
/// a miss or an entry that does not read is `None`, and the role is stacked; a store that cannot
/// keep the master is the implementor's to report.
pub trait MasterCache: Sync + fmt::Debug {
    fn load(&self, slot: &MasterSlot<'_>) -> Option<CfaImage>;

    fn store(&self, slot: &MasterSlot<'_>, master: &CfaImage);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use common::{TempDir, fs};

    use crate::calibration::master_cache::MasterKey;
    use crate::calibration::master_role::MasterRole;
    use crate::ingest::ingest_config::IngestConfig;
    use crate::io::fits::fits_load_config::FitsChecksumPolicy;

    /// A key moves with each thing a master is stacked from: a frame rewritten to another length,
    /// the frames' order, a frame left out, the role, a decode option (a FITS checksum required),
    /// and a subtracted master's key. The cache directory and the memory plan change no output and
    /// leave it. A frame that cannot be read has no key.
    #[test]
    fn a_key_moves_with_what_a_master_is_stacked_from() {
        let dir = TempDir::new("lumos-master-key");
        let (a, b) = (dir.join("a.fits"), dir.join("b.fits"));
        fs::write(&a, b"one").unwrap();
        fs::write(&b, b"two").unwrap();
        let ingest = IngestConfig::default();
        let mut strict = IngestConfig::default();
        strict.decode.fits.checksum = FitsChecksumPolicy::RequireValid;
        let mut elsewhere = IngestConfig::with_cache_dir("/elsewhere".into());
        elsewhere.memory_override = Some(1 << 30);
        let key = |role, frames: &[&Path], ingest: &IngestConfig, subtracted: &[MasterKey]| {
            MasterKey::of(role, frames, ingest, subtracted).unwrap()
        };
        let dark = MasterRole::Dark;
        let base = key(dark, &[&a, &b], &ingest, &[]);
        assert_eq!(key(dark, &[&a, &b], &ingest, &[]), base);
        assert_eq!(key(dark, &[&a, &b], &elsewhere, &[]), base);
        assert_ne!(key(dark, &[&b, &a], &ingest, &[]), base);
        assert_ne!(key(dark, &[&a], &ingest, &[]), base);
        assert_ne!(key(MasterRole::Flat, &[&a, &b], &ingest, &[]), base);
        assert_ne!(key(dark, &[&a, &b], &strict, &[]), base);
        assert_ne!(key(dark, &[&a, &b], &ingest, &[base]), base);
        fs::write(&b, b"three").unwrap();
        assert_ne!(key(dark, &[&a, &b], &ingest, &[]), base);
        assert_eq!(base.to_string().len(), 64);
        let absent = dir.join("absent.fits");
        assert!(MasterKey::of(dark, &[&absent], &ingest, &[]).is_none());
    }
}
