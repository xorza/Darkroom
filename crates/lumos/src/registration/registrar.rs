//! [`Registrar`]: a registration configuration checked.

use crate::error::InvalidConfigField;
use crate::registration::error::{RegistrationCatalog, RegistrationError};
use crate::registration::reference_catalog::{self, ReferenceCatalog};
use crate::registration::registration_config::RegistrationConfig;
use crate::registration::registration_result::RegistrationResult;
use crate::star_detection::star::Star;

/// A [`RegistrationConfig`] its validation accepted: every failure of a pair it registers is the
/// pair's own.
#[derive(Debug, Clone)]
pub struct Registrar {
    config: RegistrationConfig,
}

impl Registrar {
    /// A registrar under `config`.
    ///
    /// # Panics
    /// When a configuration parameter is invalid: a config a caller validated, or built itself.
    pub fn new(config: RegistrationConfig) -> Self {
        Self::checked(config).unwrap_or_else(|invalid| panic!("{invalid}"))
    }

    /// [`Self::new`], or the configuration parameter that is invalid.
    ///
    /// # Errors
    ///
    /// The first invalid configuration parameter.
    pub fn checked(config: RegistrationConfig) -> Result<Self, InvalidConfigField> {
        config.validate()?;
        Ok(Self { config })
    }

    pub const fn config(&self) -> &RegistrationConfig {
        &self.config
    }

    /// Whether `stars` pass the gates a catalog does, the reference's and a target's alike.
    pub(crate) fn accepts(&self, stars: &[Star]) -> bool {
        reference_catalog::check_stars(&self.config, stars, RegistrationCatalog::Reference).is_ok()
    }

    /// `stars` as the reference every target registers to: checked against the star gates, its
    /// brightest stars as the tree triangle matching reads, and the SIP origin when the
    /// configuration names none, made once for every target.
    ///
    /// # Errors
    ///
    /// A star registration cannot read, or a catalog below the star gates: no target could
    /// register to it.
    pub fn reference(&self, stars: Vec<Star>) -> Result<ReferenceCatalog<'_>, RegistrationError> {
        ReferenceCatalog::new(self, stars)
    }

    /// The transform that maps `reference`'s star positions onto `target`'s: sugar over
    /// [`Self::reference`] and [`ReferenceCatalog::register`], for a single pair.
    ///
    /// # Errors
    ///
    /// Either's.
    pub fn register(
        &self,
        reference: &[Star],
        target: &[Star],
    ) -> Result<RegistrationResult, RegistrationError> {
        self.reference(reference.to_vec())?.register(target)
    }
}
