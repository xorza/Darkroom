//! Four calibration roles carrying values of one common type.

use crate::calibration::master_role::MasterRole;

/// Four calibration roles carrying values of one common type; named fields prevent swapping roles
/// when `T` is the same for all four.
#[derive(Debug, Default, Clone, Copy)]
pub struct CalibrationSet<T> {
    pub dark: T,
    pub flat: T,
    pub bias: T,
    /// Dark calibration data taken at the flat exposure time.
    pub flat_dark: T,
}

impl<T> CalibrationSet<T> {
    /// The value for `role`. Total, because a set holds one of everything [`MasterRole`] names.
    pub const fn get(&self, role: MasterRole) -> &T {
        match role {
            MasterRole::Dark => &self.dark,
            MasterRole::Flat => &self.flat,
            MasterRole::Bias => &self.bias,
            MasterRole::FlatDark => &self.flat_dark,
        }
    }

    pub(crate) const fn get_mut(&mut self, role: MasterRole) -> &mut T {
        match role {
            MasterRole::Dark => &mut self.dark,
            MasterRole::Flat => &mut self.flat,
            MasterRole::Bias => &mut self.bias,
            MasterRole::FlatDark => &mut self.flat_dark,
        }
    }

    pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> CalibrationSet<U> {
        let Self {
            dark,
            flat,
            bias,
            flat_dark,
        } = self;
        let dark = f(dark);
        let flat = f(flat);
        let bias = f(bias);
        CalibrationSet {
            dark,
            flat,
            bias,
            flat_dark: f(flat_dark),
        }
    }

    /// The four roles in [`MasterRole::ALL`] order, each with its value. The one place that
    /// decides what "all the roles" means: a fifth role is a compile error here.
    pub fn iter(&self) -> impl Iterator<Item = (MasterRole, &T)> {
        MasterRole::ALL
            .into_iter()
            .map(|role| (role, self.get(role)))
    }
}
