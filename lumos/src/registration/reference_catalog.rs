//! [`ReferenceCatalog`]: the reference's stars checked and prepared once for every frame registered
//! to them.

use glam::DVec2;

use crate::registration::error::{RegistrationCatalog, RegistrationError, StarField};
use crate::registration::kd_tree::KdTree;
use crate::registration::prepared_pair::PreparedPair;
use crate::registration::registrar::Registrar;
use crate::registration::registration_config::RegistrationConfig;
use crate::registration::registration_result::RegistrationResult;
use crate::star_detection::star::Star;

/// The reference's stars, checked and prepared under a [`Registrar`] for every target.
#[derive(Debug)]
pub struct ReferenceCatalog<'a> {
    registrar: &'a Registrar,
    stars: Vec<Star>,
    /// The brightest `max_stars`, which triangle matching forms its triangles over.
    brightest: KdTree,
    /// The SIP origin when the configuration names none.
    origin: DVec2,
}

impl<'a> ReferenceCatalog<'a> {
    /// `stars` checked and prepared under `registrar`.
    ///
    /// # Errors
    ///
    /// A star registration cannot read, or a catalog below the star gates.
    pub(super) fn new(
        registrar: &'a Registrar,
        stars: Vec<Star>,
    ) -> Result<Self, RegistrationError> {
        let brightest = check_catalog(registrar.config(), &stars, RegistrationCatalog::Reference)?;
        Ok(Self {
            registrar,
            origin: bounding_box_centre(&stars),
            stars,
            brightest,
        })
    }

    pub fn stars(&self) -> &[Star] {
        &self.stars
    }

    /// Register `target` to the reference: the transformation that maps the reference stars'
    /// positions onto the target's. Each set matches by its brightest stars, in any order. The
    /// RANSAC noise scale comes from the median FWHM of the stars.
    ///
    /// # Errors
    ///
    /// A star registration cannot read, too few stars, no matching pattern, every model's failure,
    /// or a fit past the RMS gate: each a fact about this target, and so a frame to drop.
    pub fn register(&self, target: &[Star]) -> Result<RegistrationResult, RegistrationError> {
        PreparedPair::new(self, target)?.register()
    }

    pub(super) const fn config(&self) -> &RegistrationConfig {
        self.registrar.config()
    }

    pub(super) const fn brightest(&self) -> &KdTree {
        &self.brightest
    }

    pub(super) const fn origin(&self) -> DVec2 {
        self.origin
    }
}

/// `stars` checked as `catalog` under `config` by [`check_stars`]. Returns its brightest
/// `max_stars` as the tree triangle matching forms its triangles over and RANSAC samples matches
/// from.
pub(super) fn check_catalog(
    config: &RegistrationConfig,
    stars: &[Star],
    catalog: RegistrationCatalog,
) -> Result<KdTree, RegistrationError> {
    check_stars(config, stars, catalog)?;
    Ok(KdTree::build(
        brightest_idxs(stars, config.matching.max_stars)
            .into_iter()
            .map(|idx| stars[idx].pos)
            .collect(),
    )
    .expect("the star gates leave at least three stars in each set"))
}

/// The gates of `catalog` under `config`: every star readable, and as many stars and unsaturated
/// stars as a fit needs.
pub(super) fn check_stars(
    config: &RegistrationConfig,
    stars: &[Star],
    catalog: RegistrationCatalog,
) -> Result<(), RegistrationError> {
    validate_catalog(stars, catalog)?;
    let required = config.model.required_stars();
    if stars.len() < required {
        return Err(RegistrationError::TooFewStars {
            catalog,
            found: stars.len(),
            required,
        });
    }
    // The final fit reads no saturated star, so each catalog needs as many unsaturated ones as the
    // fit needs pairs.
    let usable = stars.iter().filter(|star| !star.saturated).count();
    if usable < config.matching.min_matches {
        return Err(RegistrationError::TooFewUnsaturatedStars {
            catalog,
            found: usable,
            required: config.matching.min_matches,
        });
    }
    Ok(())
}

/// Every star of `catalog` is readable by registration: a finite position and FWHM, and a finite,
/// positive position σ. The other measurements are not read.
fn validate_catalog(stars: &[Star], catalog: RegistrationCatalog) -> Result<(), RegistrationError> {
    for (idx, star) in stars.iter().enumerate() {
        if !star.pos.x.is_finite() || !star.pos.y.is_finite() {
            return Err(RegistrationError::InvalidStarPos {
                catalog,
                idx,
                pos: star.pos,
            });
        }
        let fields = [
            (StarField::Fwhm, f64::from(star.fwhm), star.fwhm.is_finite()),
            (
                StarField::PosSigma,
                star.pos_sigma,
                star.pos_sigma.is_finite() && star.pos_sigma > 0.0,
            ),
        ];
        if let Some(&(field, value, _)) = fields.iter().find(|(_, _, valid)| !valid) {
            return Err(RegistrationError::InvalidStarField {
                catalog,
                idx,
                field,
                value,
            });
        }
    }
    Ok(())
}

/// The indices of the `count` brightest of `stars` by flux, ties to the earlier, in input order: a
/// selection in `O(n)`, so a catalog in any order matches by its brightest stars, and one sorted
/// brightest first keeps its order.
fn brightest_idxs(stars: &[Star], count: usize) -> Vec<usize> {
    let mut idxs: Vec<usize> = (0..stars.len()).collect();
    if count < stars.len() {
        idxs.select_nth_unstable_by(count, |&a, &b| {
            stars[b].flux.total_cmp(&stars[a].flux).then(a.cmp(&b))
        });
        idxs.truncate(count);
        idxs.sort_unstable();
    }
    idxs
}

/// The centre of the stars' bounding box: the SIP origin when none is configured, shared by every
/// frame registered to the same reference.
fn bounding_box_centre(stars: &[Star]) -> DVec2 {
    let (low, high) = stars.iter().fold(
        (DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY)),
        |(low, high), star| (low.min(star.pos), high.max(star.pos)),
    );
    (low + high) / 2.0
}

#[cfg(test)]
mod tests {
    use glam::DVec2;

    use crate::registration::reference_catalog::brightest_idxs;
    use crate::star_detection::star::Star;

    /// The brightest stars by flux, in input order whatever order the catalog came in: of fluxes
    /// 1, 5, 3, 5, 2, the two brightest are the 5s at 1 and 3, the three brightest add the 3 at 2,
    /// and a count past the catalog takes it whole.
    #[test]
    fn the_brightest_stars_are_selected_in_input_order() {
        let stars: Vec<Star> = [1.0, 5.0, 3.0, 5.0, 2.0]
            .into_iter()
            .map(|flux| Star::at(DVec2::ZERO).with_flux(flux))
            .collect();
        assert_eq!(brightest_idxs(&stars, 2), [1, 3]);
        assert_eq!(brightest_idxs(&stars, 3), [1, 2, 3]);
        assert_eq!(brightest_idxs(&stars, 9), [0, 1, 2, 3, 4]);
    }
}
