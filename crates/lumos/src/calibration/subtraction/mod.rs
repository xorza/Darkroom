//! [`Subtraction`]: the additive masters taken from one frame, resolved against it, then removed
//! in one pass.

use std::fmt;

use arrayvec::ArrayVec;

use crate::calibration::calibration_pass::{CalibrationPass, Saturation, Subtracted};
use crate::calibration::dark_match::{DarkBias, DarkMatch};
use crate::calibration::error::CalibrationError;
use crate::calibration::imposed_flags;
use crate::calibration::master_role::MasterRole;
use crate::calibration::sensor::Sensor;
use crate::calibration::subtractor::Subtractor;
use crate::frame::capture_conditions::{CaptureConditions, SensorSetting, SettingsCompared};
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::metadata::sample_domain::{DomainMap, SampleDomain};

/// What a master is taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtractionTarget {
    Light,
    /// A master of the role, or each of the frames it is stacked from.
    Master(MasterRole),
}

impl fmt::Display for SubtractionTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Light => f.write_str("the light"),
            Self::Master(role) => write!(f, "the {role} master"),
        }
    }
}

/// The additive masters taken from one frame, in order, resolved against it: each one's map into
/// the frame's domain as it stands when that master applies (a bias moves the pedestal the next map
/// sees) and, for a master that holds dark signal, its match to the frame.
#[derive(Debug)]
pub(crate) struct Subtraction<'a> {
    terms: ArrayVec<Term<'a>, 2>,
    /// Whether every master's sensor setting was compared with the frame's in full.
    pub(crate) settings: SettingsCompared,
    /// The frame's domain once every term is removed.
    domain: Option<SampleDomain>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Term<'a> {
    pub(crate) subtractor: Subtractor<'a>,
    /// The master's samples in the frame's domain, as the frame stands when it applies.
    pub(crate) map: DomainMap,
    /// The master's match to the frame, when it holds dark signal.
    pub(crate) matched: Option<DarkMatch>,
}

impl<'a> Term<'a> {
    /// The master's term in the pass, its signal scaled by `scale`.
    pub(crate) fn subtracted(&self, scale: f64) -> Subtracted<'a> {
        Subtracted {
            samples: self.subtractor.master.data().pixels(),
            map: self.map,
            scale,
        }
    }

    /// The scale its match gives the master's signal: the frame's exposure over the master's, 1
    /// for a master of no dark signal or one taken at the frame's exposure.
    pub(super) fn matched_scale(&self) -> f64 {
        self.matched.map_or(1.0, DarkMatch::factor)
    }
}

impl<'a> Subtraction<'a> {
    /// `subtractors`, in order, resolved against `frame`, a `target`.
    ///
    /// # Errors
    ///
    /// A [`CalibrationError`] that names the master's role: it was read at another sensor setting than the frame, one that
    /// holds dark signal was taken at another exposure it cannot be scaled from, or a master's
    /// domain cannot be expressed in the frame's.
    pub(crate) fn resolve(
        target: SubtractionTarget,
        frame: &CfaImage,
        subtractors: impl IntoIterator<Item = Subtractor<'a>>,
    ) -> Result<Self, CalibrationError> {
        let conditions = CaptureConditions::of(&frame.metadata);
        let mut domain = frame.metadata.derived.domain().cloned();
        let mut terms = ArrayVec::new();
        let mut settings = SettingsCompared::All;
        for subtractor in subtractors {
            let master = subtractor.master;
            let removes = subtractor.removes();
            let compared = conditions
                .setting
                .compare(SensorSetting::of(&master.metadata))
                .map_err(|source| CalibrationError::MasterMismatch {
                    component: subtractor.role,
                    target,
                    source: source.into(),
                })?;
            if compared == SettingsCompared::Partly {
                settings = SettingsCompared::Partly;
            }
            let matched = removes
                .thermal
                .then(|| {
                    DarkMatch::new(
                        conditions,
                        CaptureConditions::of(&master.metadata),
                        DarkBias::held_in(removes),
                    )
                })
                .transpose()
                .map_err(|source| CalibrationError::MasterMismatch {
                    component: subtractor.role,
                    target,
                    source,
                })?;
            let map = subtractor.map_into(target, domain.as_ref())?;
            if let (Some(domain), Some(master)) = (&mut domain, master.metadata.derived.domain()) {
                domain.pedestal = domain.after_subtracting(master);
            }
            terms.push(Term {
                subtractor,
                map,
                matched,
            });
        }
        Ok(Self {
            terms,
            settings,
            domain,
        })
    }

    pub(crate) fn term(&self, role: MasterRole) -> Option<&Term<'a>> {
        self.terms.iter().find(|term| term.subtractor.role == role)
    }

    /// Removes every term from `frame` in one pass, each signal scaled by its match, flagged
    /// `NO_DATA` where `imposed` says and saturated as `saturation` says; then
    /// [records](Self::record) it.
    pub(crate) fn apply(
        self,
        frame: &mut CfaImage,
        imposed: Option<&PixelFlags>,
        saturation: Saturation,
    ) {
        CalibrationPass {
            subtracted: self
                .terms
                .iter()
                .map(|term| term.subtracted(term.matched_scale()))
                .collect(),
            flat: None,
            imposed,
            saturation,
        }
        .apply(frame);
        self.record(frame);
    }

    /// Record in `frame`, once its samples lost every term, what each master held and what its
    /// match did not compare, and the domain the frame now has.
    pub(crate) fn record(self, frame: &mut CfaImage) {
        for term in &self.terms {
            term.subtractor.record_removal(frame, term.matched);
        }
        frame.metadata.derived.set_domain(self.domain);
    }
}

/// `master`, in its `role`, without `bias`, when there is one of its own sensor setting and the
/// master still holds it. A bias read at another setting holds another offset, so the master then
/// keeps its own.
///
/// # Errors
///
/// The bias is of another sensor than the master, or [`Subtraction::resolve`] refuses it.
pub(crate) fn without_own_bias(
    role: MasterRole,
    mut master: CfaImage,
    bias: Option<&CfaImage>,
) -> Result<CfaImage, CalibrationError> {
    if let Some(bias) = bias
        && !master.metadata.derived.calibration().bias
    {
        Sensor::of_master(role, &master).admit([(
            MasterRole::Bias.into(),
            Sensor::of_master(MasterRole::Bias, bias),
        )])?;
        let of_its_setting = SensorSetting::of(&master.metadata)
            .compare(SensorSetting::of(&bias.metadata))
            .is_ok();
        if !of_its_setting {
            return Ok(master);
        }
        let subtractors = [Subtractor {
            role: MasterRole::Bias,
            master: bias,
        }];
        Subtraction::resolve(SubtractionTarget::Master(role), &master, subtractors)?.apply(
            &mut master,
            unmeasured(&subtractors).as_ref(),
            Saturation::Kept,
        );
    }
    Ok(master)
}

/// What a flat loses: its flat-dark, and the bias unless that flat-dark still holds it.
pub(crate) fn flat_subtractors<'a>(
    bias: Option<&'a CfaImage>,
    flat_dark: Option<&'a CfaImage>,
) -> ArrayVec<Subtractor<'a>, 2> {
    let of = |role, master: Option<&'a CfaImage>| master.map(|master| Subtractor { role, master });
    let flat_dark = of(MasterRole::FlatDark, flat_dark);
    let bias = of(MasterRole::Bias, bias)
        .filter(|_| !flat_dark.is_some_and(|flat_dark| flat_dark.removes().bias));
    [bias, flat_dark].into_iter().flatten().collect()
}

/// `NO_DATA` wherever one of `subtractors` holds no measurement — a fill, or a saturated bound —
/// as a pass imposes it: the value subtracted there is not one either. `None` when none holds
/// such a pixel.
pub(crate) fn unmeasured(subtractors: &[Subtractor<'_>]) -> Option<PixelFlags> {
    imposed_flags::of(subtractors.iter().map(|subtractor| subtractor.master), None)
}

#[cfg(test)]
mod tests;
