//! [`GroupMasters`]: which masters each light of a run is calibrated by.

use std::ptr;

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::calibration::dark_scale::DarkScaleSource;
use crate::image::cfa::per_color::PerColor;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::temperature_source::TemperatureSource;
use crate::stack_product::run_report::CalibrationReport;

/// The masters of a run's light groups, whose lights are numbered group after group.
#[derive(Debug, Clone)]
pub(super) struct GroupMasters<'a> {
    groups: Vec<GroupEnd<'a>>,
}

#[derive(Debug, Clone, Copy)]
struct GroupEnd<'a> {
    /// One past the group's last light.
    end: usize,
    masters: &'a CalibrationMasters,
}

/// Groups by their light counts; one of no light is left out.
impl<'a> FromIterator<(usize, &'a CalibrationMasters)> for GroupMasters<'a> {
    fn from_iter<I: IntoIterator<Item = (usize, &'a CalibrationMasters)>>(groups: I) -> Self {
        let mut end = 0;
        let groups = groups
            .into_iter()
            .filter(|&(count, _)| count > 0)
            .map(|(count, masters)| {
                end += count;
                GroupEnd { end, masters }
            })
            .collect();
        Self { groups }
    }
}

impl<'a> GroupMasters<'a> {
    /// The masters of the light at `idx`, one of the groups'.
    pub(super) fn of(&self, idx: usize) -> &'a CalibrationMasters {
        let group = self.groups.partition_point(|group| group.end <= idx);
        self.groups[group].masters
    }

    /// What calibrating lights to `outcomes` by these masters could not check, or did in a weaker
    /// form than asked: each fact counted once per light that met it, and the floored photosites
    /// of each flat, once for all the groups that share its bundle.
    pub(super) fn report(
        &self,
        outcomes: impl IntoIterator<Item = CalibrationOutcome>,
    ) -> CalibrationReport {
        let masters = || self.groups.iter().map(|group| group.masters);
        let mut report = CalibrationReport {
            flat_dark: masters()
                .filter_map(CalibrationMasters::flat_dark)
                .reduce(DarkComparison::union),
            floored_flat_pixels: masters()
                .enumerate()
                .filter(|&(idx, held)| !masters().take(idx).any(|earlier| ptr::eq(earlier, held)))
                .map(|(_, masters)| masters.floored_flat_pixels() as u64)
                .sum(),
            ..CalibrationReport::default()
        };
        let mut shares = Vec::new();
        for outcome in outcomes {
            shares.extend(outcome.masters_share);
            report.unverified_settings += u64::from(!outcome.settings_compared);
            report.filter_differences += u64::from(outcome.filter_differs);
            report.inferred_mono_lights += u64::from(outcome.pattern_inferred);
            report.patternless_masters += u64::from(outcome.patternless_master);
            if let Some(dark) = outcome.dark.comparison() {
                report.unverified_dark_exposures += u64::from(!dark.exposure_compared);
                report.unverified_dark_temperatures += u64::from(dark.temperature.is_none());
                report.camera_temperature_darks +=
                    u64::from(dark.temperature == Some(TemperatureSource::Camera));
                report.dark_temperature_differences +=
                    u64::from(dark.temperature_difference.is_some());
            }
            match outcome
                .dark
                .scale()
                .map(|scale| (scale.source, scale.factor))
            {
                // A factor of 1 scaled nothing.
                Some((DarkScaleSource::Exposure { .. }, factor)) => {
                    report.scaled_darks += u64::from(factor != 1.0);
                }
                Some((DarkScaleSource::Fitted { .. }, _)) => report.fitted_dark_scales += 1,
                None => {}
            }
        }
        report.masters_share = PerColor::mean(&shares);
        report
    }
}

#[cfg(test)]
mod tests;
