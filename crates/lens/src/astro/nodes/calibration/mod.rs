//! Calibration-master node and source-aware on-disk master cache.

use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use common::{CancelToken, ErrorChain, MutexExt, fs};
use lumos::{
    CalibrationMasters, CalibrationSet, CfaImage, DecodeConfig, LoadCtx, MasterBuildError,
    MasterCache, MasterKey, MasterRole, MasterSlot, MastersConfig, ProgressCallback,
    ProgressMonitor, SigmaThreshold, WriteError,
};
use scenarium::{
    DataType, DynamicValue, FloatSpan, Func, FuncId, InputDecl, Invocation, InvokeError,
    LibraryBuilder, OutputDecl, async_lambda,
};

use crate::astro::config::fits_full_scale::FitsFullScale;
use crate::astro::config::sensor::SensorChoice;
use crate::astro::masters::{MASTERS_DATA_TYPE, Masters};
use crate::astro::nodes::io::astro_frame_paths_type;
use crate::astro::nodes::runtime;
use crate::blocking;
use crate::choice::Choice;

const BUILD_MASTERS_FUNC_ID: FuncId = FuncId::literal("f2f6f1ff-5b10-409c-900f-d6b48750a529");

/// Why a master could not be kept in its frames' `masters` folder, which the node reports and
/// carries on.
#[derive(Debug, thiserror::Error)]
enum CacheError {
    #[error("failed to write cached calibration master '{path}'", path = .path.display())]
    WriteMaster {
        path: PathBuf,
        #[source]
        source: WriteError,
    },
    #[error(
        "a master is cached only when its frames share one folder, and '{first}' and '{other}' do not",
        first = .first.display(), other = .other.display()
    )]
    SourceDirs { first: PathBuf, other: PathBuf },
    /// The file there states no master's key, so replacing it would lose somebody's own.
    #[error(
        "'{path}' is not a master this app kept, so the new one is not cached",
        path = .path.display()
    )]
    NotOurs { path: PathBuf },
}

/// Whether Build Masters keeps each master in its frames' `masters` folder, to reuse while they are
/// unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caching {
    Off,
    MastersFolder,
}

/// What Build Masters stacks: the frames of each role, none for a role left unwired, the defect
/// threshold, where the masters are kept, and the sensor and full scale of files that state none.
#[derive(Debug)]
struct MastersRequest {
    frames: CalibrationSet<Vec<PathBuf>>,
    sigma: SigmaThreshold,
    caching: Caching,
    sensor: SensorChoice,
    full_scale: FitsFullScale,
}

/// The masters, and what the person should know of their build.
#[derive(Debug)]
struct BuiltMasters {
    masters: CalibrationMasters,
    /// How many frames each role was given.
    frame_counts: CalibrationSet<usize>,
    /// Why any of them could not be kept: at most one failure a role.
    cache_failures: Vec<CacheError>,
    /// The darks keep their bias though bias frames were given, of another setting.
    dark_keeps_bias: bool,
}

impl BuiltMasters {
    fn warnings(&self) -> Vec<String> {
        let mut warnings: Vec<String> = self
            .cache_failures
            .iter()
            .map(|failure| ErrorChain::new(failure).to_string())
            .collect();
        if self.dark_keeps_bias {
            warnings.push(
                "The darks were taken at another gain, ISO, offset or binning than the bias, so \
                 they keep their bias: they match lights of their own exposure alone, and hot \
                 pixels are found with the bias pattern in."
                    .to_owned(),
            );
        }
        warnings.extend(
            self.frame_counts
                .iter()
                .filter(|&(_, &count)| count > 0)
                .filter_map(|(role, &count)| {
                    let what = match role {
                        MasterRole::Dark => "darks",
                        MasterRole::Flat => "flats",
                        MasterRole::Bias => "bias frames",
                        MasterRole::FlatDark => "flat-darks",
                    };
                    runtime::fallback_warning(what, &role.stack_config().combine, count)
                }),
        );
        warnings
    }
}

impl MastersRequest {
    fn build(
        &self,
        cancel: &CancelToken,
        progress: ProgressCallback,
    ) -> Result<BuiltMasters, MasterBuildError> {
        let mut cache = MastersFolder::new(cancel);
        let masters = CalibrationMasters::build(
            CalibrationSet {
                dark: self.frames.dark.as_slice(),
                flat: self.frames.flat.as_slice(),
                bias: self.frames.bias.as_slice(),
                flat_dark: self.frames.flat_dark.as_slice(),
            },
            &MastersConfig {
                hot_sigma: self.sigma,
                cache: match self.caching {
                    Caching::Off => None,
                    Caching::MastersFolder => Some(&cache),
                },
            },
            &self.sensor.ingest(self.full_scale),
            ProgressMonitor::new(progress, cancel.clone()),
        )?;
        Ok(BuiltMasters {
            dark_keeps_bias: masters.dark_holds_bias() && !self.frames.bias.is_empty(),
            masters,
            frame_counts: CalibrationSet {
                dark: self.frames.dark.len(),
                flat: self.frames.flat.len(),
                bias: self.frames.bias.len(),
                flat_dark: self.frames.flat_dark.len(),
            },
            cache_failures: mem::take(cache.failures.get_mut_unpoisoned()),
        })
    }
}

pub(crate) fn register(library: &mut LibraryBuilder) {
    library.add(
        Func::builder(
            BUILD_MASTERS_FUNC_ID,
            "Build Masters",
            async_lambda!(move |Invocation { ctx, inputs, outputs, .. }| {
                cancel = ctx.cancel_flag(),
                progress = runtime::step_progress(ctx.steps()),
            } => {
                debug_assert_eq!(inputs.len(), 8);
                debug_assert_eq!(outputs.len(), 1);

                let frames = |idx: usize| {
                    inputs[idx]
                        .as_fs_paths()
                        .map_or_default(|paths| paths.iter().map(PathBuf::from).collect())
                };
                let request = MastersRequest {
                    frames: CalibrationSet {
                        dark: frames(0),
                        flat: frames(1),
                        bias: frames(2),
                        flat_dark: frames(3),
                    },
                    sigma: {
                        let sigma = inputs[4].required_f64();
                        SigmaThreshold::checked(sigma as f32).map_err(|_refused| {
                            InvokeError::invalid_input(4, "a finite σ of at least 1", sigma)
                        })?
                    },
                    caching: if inputs[5].required_bool() {
                        Caching::MastersFolder
                    } else {
                        Caching::Off
                    },
                    sensor: SensorChoice::of(&inputs[6]),
                    full_scale: FitsFullScale::of(7, &inputs[7])?,
                };

                let built = blocking::run_cancellable(cancel, move |cancel| {
                    request.build(&cancel, progress)
                })
                .await?;
                for warning in built.warnings() {
                    ctx.warn(warning);
                }
                outputs[0] = DynamicValue::from_custom(Masters::from(built.masters));
                Ok(())
            }),
        )
        .revision(4)
        .description(
            "Stacks selected FITS or camera-RAW calibration frames (darks/flats/bias/flat-darks) \
                 into calibration masters. With `cache` on, each master is kept in a `masters` \
                 folder beside its frames, which must share one folder, and reused while that \
                 selection is unchanged. A folder keeps one master of each kind, so give each \
                 filter's flats a folder of their own.",
        )
        .category("Astro")
        .pure()
        .input(1, frames_input("Darks", "dark frames"))
        .input(2, frames_input("Flats", "flat frames"))
        .input(3, frames_input("Bias", "bias frames"))
        .input(4, frames_input("Flat Darks", "flat-dark frames"))
        .input(
            5,
            InputDecl::required("Sigma", DataType::Float)
                .description(
                    "Hot-pixel defect threshold: a master-dark pixel more than this many sigma \
                     above its color's dark background is a defect.",
                )
                .float_span(FloatSpan::at_least(1.0))
                .default(f64::from(SigmaThreshold::DEFAULT.get())),
        )
        .input(
            6,
            InputDecl::required("Cache", DataType::Bool)
                .description(
                    "Keep each master in a `masters` folder beside its frames and reuse it next \
                     run. Another selection from that folder replaces it.",
                )
                .default(true),
        )
        .input(7, SensorChoice::input(SensorChoice::DESCRIPTION))
        .input(8, FitsFullScale::input())
        .output(
            1,
            OutputDecl::new("Masters", MASTERS_DATA_TYPE)
                .description("Calibration masters for the wired roles."),
        )
        .build(),
    );
}

fn frames_input(name: &str, what: &str) -> InputDecl {
    InputDecl::optional(name, astro_frame_paths_type())
        .description(format!("FITS or camera-RAW {what} to stack."))
}

/// Each master kept in the `masters` folder of the one folder its frames share, its header stating
/// the [`MasterKey`] lumos keyed it by: its frames, the masters subtracted from them, and how lumos
/// stacks it, so a flat kept before its bias changed, or by an older lumos, is stacked again. A file
/// there that states no key is somebody's own: it is neither read nor replaced. A frame set that
/// spans folders is not kept.
#[derive(Debug)]
struct MastersFolder<'a> {
    cancel: &'a CancelToken,
    failures: Mutex<Vec<CacheError>>,
}

impl<'a> MastersFolder<'a> {
    const fn new(cancel: &'a CancelToken) -> Self {
        Self {
            cancel,
            failures: Mutex::new(Vec::new()),
        }
    }

    fn keep(slot: &MasterSlot<'_>, master: &CfaImage) -> Result<(), CacheError> {
        let path = master_path(slot)?;
        if fs::exists(&path) && !matches!(MasterKey::of_file(&path), Ok(Some(_))) {
            return Err(CacheError::NotOurs { path });
        }
        let folder = path.parent().expect("a master lies in the masters folder");
        fs::create_dir_all(folder)
            .map_err(WriteError::from)
            .and_then(|()| slot.key.write_master(master, &path))
            .map_err(|source| CacheError::WriteMaster { path, source })
    }
}

impl MasterCache for MastersFolder<'_> {
    /// A slot of no path is a miss, which [`Self::store`] then reports.
    fn load(&self, slot: &MasterSlot<'_>) -> Option<CfaImage> {
        let path = master_path(slot).ok()?;
        if MasterKey::of_file(&path).ok()?? != slot.key {
            return None;
        }
        LoadCtx::new(DecodeConfig::default(), self.cancel.clone())
            .cfa(&path)
            .map_err(|error| {
                tracing::warn!(
                    path = %path.display(),
                    error = %ErrorChain::new(&error),
                    "a kept calibration master does not read; it is stacked again"
                );
            })
            .ok()
    }

    fn store(&self, slot: &MasterSlot<'_>, master: &CfaImage) {
        if let Err(error) = Self::keep(slot, master) {
            self.failures.lock_unpoisoned().push(error);
        }
    }
}

/// The file `slot`'s master is kept in, in the `masters` folder of the one folder its frames share.
fn master_path(slot: &MasterSlot<'_>) -> Result<PathBuf, CacheError> {
    let folder = |frame: &Path| {
        frame
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .to_path_buf()
    };
    let (first, rest) = slot
        .frames
        .split_first()
        .expect("a role with no frames has no slot");
    let shared = folder(first);
    if let Some(other) = rest.iter().find(|frame| folder(frame) != shared) {
        return Err(CacheError::SourceDirs {
            first: first.to_path_buf(),
            other: other.to_path_buf(),
        });
    }
    Ok(shared.join("masters").join(match slot.role {
        MasterRole::Dark => "master_dark.fits",
        MasterRole::Flat => "master_flat.fits",
        MasterRole::Bias => "master_bias.fits",
        MasterRole::FlatDark => "master_flat_dark.fits",
    }))
}

#[cfg(test)]
mod tests;
