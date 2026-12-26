//! [`MasterBuild`]: a session's calibration frames stacked into their masters, role by role.

use std::path::Path;

use arrayvec::ArrayVec;

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::error::{CalibrationError, MasterBuildError};
use crate::calibration::master_cache::{MasterCache, MasterKey, MasterSlot};
use crate::calibration::master_role::MasterRole;
use crate::calibration::master_stack::MasterStack;
use crate::calibration::subtraction;
use crate::calibration::subtractor::Subtractor;
use crate::error::Cancelled;
use crate::image::cfa::cfa_image::CfaImage;
use crate::ingest::ingest_config::IngestConfig;
use crate::progress::progress_monitor::ProgressMonitor;

/// How [`CalibrationMasters::build`] builds: the σ of defect detection and the optional master
/// cache.
#[derive(Debug, Clone, Copy)]
pub struct MastersConfig<'a> {
    pub hot_sigma: SigmaThreshold,
    pub cache: Option<&'a dyn MasterCache>,
}

impl Default for MastersConfig<'_> {
    fn default() -> Self {
        Self {
            hot_sigma: SigmaThreshold::DEFAULT,
            cache: None,
        }
    }
}

/// One build of a session's masters, the body of [`CalibrationMasters::build`].
#[derive(Debug)]
pub(super) struct MasterBuild<'a> {
    pub(super) frames: CalibrationSet<Vec<&'a Path>>,
    pub(super) config: &'a MastersConfig<'a>,
    pub(super) ingest: &'a IngestConfig,
    pub(super) monitor: ProgressMonitor,
}

/// A role's master, and the key it is kept under: `None` for a build with no cache, or when the
/// identity of a frame it was stacked from, or that its subtractors were, did not read.
#[derive(Debug)]
struct KeyedMaster {
    role: MasterRole,
    image: CfaImage,
    key: Option<MasterKey>,
}

impl MasterBuild<'_> {
    pub(super) fn run(self) -> Result<CalibrationMasters, MasterBuildError> {
        // Without flats a flat-dark would be stacked and dropped.
        if self.frames.flat.is_empty() && !self.frames.flat_dark.is_empty() {
            return Err(MasterBuildError::Calibration(
                CalibrationError::FlatDarksWithoutFlats {
                    count: self.frames.flat_dark.len(),
                },
            ));
        }
        let bias = self.master(MasterRole::Bias, &[])?;
        // The bias leaves a flat-dark of its setting first, so the dark signal scales to the
        // flat's exposure alone; each flat then loses the bias once.
        let flat_dark = match self.master(MasterRole::FlatDark, &[])? {
            Some(master) => {
                let bias = bias.as_ref().map(|bias| &bias.image);
                Some(KeyedMaster {
                    image: subtraction::without_own_bias(master.role, master.image, bias)?,
                    ..master
                })
            }
            None => None,
        };
        let flat = {
            let [bias_image, flat_dark_image] =
                [&bias, &flat_dark].map(|master| master.as_ref().map(|master| &master.image));
            let lost = subtraction::flat_subtractors(bias_image, flat_dark_image);
            let subtract: ArrayVec<&KeyedMaster, 2> = [&bias, &flat_dark]
                .into_iter()
                .flatten()
                .filter(|master| lost.iter().any(|subtractor| subtractor.role == master.role))
                .collect();
            self.master(MasterRole::Flat, &subtract)?
        };
        let dark = self.master(MasterRole::Dark, &[])?;
        let image = |master: Option<KeyedMaster>| master.map(|master| master.image);
        Ok(CalibrationMasters::from_images(
            CalibrationSet {
                dark: image(dark),
                flat: image(flat),
                bias: image(bias),
                flat_dark: image(flat_dark),
            },
            self.config.hot_sigma,
            &self.monitor.cancel,
        )?)
    }

    /// The master of `role`, each of its frames first losing the masters of `subtract`: the cache's
    /// when it holds one, stacked and handed to the cache otherwise; `None` for a role with no
    /// frames.
    fn master(
        &self,
        role: MasterRole,
        subtract: &[&KeyedMaster],
    ) -> Result<Option<KeyedMaster>, MasterBuildError> {
        let Self {
            frames,
            config,
            ingest,
            monitor,
        } = self;
        let paths = frames.get(role).as_slice();
        if paths.is_empty() {
            return Ok(None);
        }
        Cancelled::check(&monitor.cancel)?;
        let kept = config.cache.and_then(|cache| {
            let subtracted: ArrayVec<MasterKey, 2> = subtract
                .iter()
                .map(|master| master.key)
                .collect::<Option<_>>()?;
            let key = MasterKey::of(role, paths, ingest, &subtracted)?;
            Some((
                cache,
                MasterSlot {
                    role,
                    frames: paths,
                    key,
                },
            ))
        });
        let key = kept.map(|(_, slot)| slot.key);
        if let Some(image) = kept.and_then(|(cache, slot)| cache.load(&slot)) {
            return Ok(Some(KeyedMaster { role, image, key }));
        }
        let subtractors: ArrayVec<Subtractor<'_>, 2> =
            subtract.iter().map(|master| master.subtractor()).collect();
        let image = MasterStack {
            paths,
            role,
            config: role.stack_config(),
            ingest,
            subtract: &subtractors,
        }
        .run(monitor.clone())?;
        if let Some((cache, slot)) = kept {
            cache.store(&slot, &image);
        }
        Ok(Some(KeyedMaster { role, image, key }))
    }
}

impl KeyedMaster {
    const fn subtractor(&self) -> Subtractor<'_> {
        Subtractor {
            role: self.role,
            master: &self.image,
        }
    }
}

#[cfg(test)]
mod tests;
