//! [`Alignment`]: the reference light, and how each other light registered to it.

use common::{CancelToken, par};
use rayon::prelude::*;

use crate::error::Cancelled;
use crate::pipeline::error::AlignStackError;
use crate::registration::error::RegistrationError;
use crate::registration::reference_catalog::ReferenceCatalog;
use crate::registration::registrar::Registrar;
use crate::registration::registration_result::RegistrationResult;
use crate::star_detection::star::Star;

/// One light against the reference.
#[derive(Debug)]
pub(super) enum Aligned {
    Registered(Box<RegistrationResult>),
    /// Why registration refused it, which leaves it out of the stack.
    Dropped(RegistrationError),
}

impl Aligned {
    pub(super) fn of(catalog: &ReferenceCatalog<'_>, stars: &[Star]) -> Self {
        match catalog.register(stars) {
            Ok(registration) => Self::Registered(Box::new(registration)),
            Err(error) => Self::Dropped(error),
        }
    }

    const fn is_registered(&self) -> bool {
        matches!(self, Self::Registered(_))
    }
}

/// Every light registered to one reference, before any is warped.
#[derive(Debug)]
pub(super) struct Alignment {
    pub(super) reference: usize,
    /// The other lights in input order, the reference left out.
    pub(super) others: Vec<Aligned>,
}

impl Alignment {
    /// The most lights tried as the reference. Each trial registers every other light again, and a
    /// light that registered to an earlier trial is not tried itself, so the bound counts groups of
    /// lights that share a field, not lights.
    const MAX_TRIALS: usize = 5;

    /// The lights of `stars` against the first of `ranked` that at least half of the other ranked lights
    /// register to; when none does, against the one most did, the earliest of equals. So a stray,
    /// a light of another field, does not become the stack however sharp it is.
    ///
    /// `ranked` holds one light at least, best first, and that light alone when the caller named it.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::Reference`] when no light could register to any of `ranked`, for the
    /// first of them; [`AlignStackError::Cancelled`].
    pub(super) fn found(
        stars: &[&[Star]],
        ranked: &[usize],
        registrar: &Registrar,
        cancel: &CancelToken,
    ) -> Result<Self, AlignStackError> {
        debug_assert!(!ranked.is_empty());
        let mut grouped = vec![false; stars.len()];
        let mut best: Option<(usize, Self)> = None;
        let mut refused = None;
        let mut trials = 0;
        for &reference in ranked {
            if trials == Self::MAX_TRIALS {
                break;
            }
            if grouped[reference] {
                continue;
            }
            Cancelled::check(cancel)?;
            let catalog = match registrar.reference(stars[reference].to_vec()) {
                Ok(catalog) => catalog,
                Err(source) => {
                    refused.get_or_insert(AlignStackError::Reference {
                        idx: reference,
                        source,
                    });
                    continue;
                }
            };
            trials += 1;
            let others: Vec<Aligned> = par::iter(stars)
                .enumerate()
                .filter(|&(idx, _)| idx != reference)
                .map(|(_, stars)| Aligned::of(&catalog, stars))
                .collect();
            let mut registered = 0;
            for (pos, _) in others
                .iter()
                .enumerate()
                .filter(|(_, aligned)| aligned.is_registered())
            {
                grouped[Self::light_idx(reference, pos)] = true;
                registered += 1;
            }
            tracing::info!(
                reference,
                registered,
                others = others.len(),
                "Registered the lights to a reference"
            );
            if best.as_ref().is_none_or(|(most, _)| registered > *most) {
                best = Some((registered, Self { reference, others }));
            }
            if 2 * registered >= ranked.len() - 1 {
                break;
            }
        }
        match (best, refused) {
            (Some((_, alignment)), _) => Ok(alignment),
            (None, Some(refused)) => Err(refused),
            (None, None) => unreachable!("the first ranked light is tried or refused"),
        }
    }

    /// The light at `pos` among those left when `reference` is taken out.
    pub(super) const fn light_idx(reference: usize, pos: usize) -> usize {
        if pos < reference { pos } else { pos + 1 }
    }
}

#[cfg(test)]
mod tests {
    use common::CancelToken;
    use glam::DVec2;

    use crate::internals::test_rng::TestRng;
    use crate::pipeline::alignment::{Aligned, Alignment};
    use crate::pipeline::error::AlignStackError;
    use crate::registration::error::{RegistrationCatalog, RegistrationError};
    use crate::registration::registrar::Registrar;
    use crate::registration::registration_config::RegistrationConfig;
    use crate::star_detection::star::Star;

    /// The light `light` of the field `field`: its 40 stars over 1000 px, each light 3 px on from
    /// the one before.
    fn light(field: u64, light: usize) -> Vec<Star> {
        let mut rng = TestRng::new(field);
        let shift = DVec2::splat(3.0 * light as f64);
        (0..40)
            .map(|star| {
                let pos = DVec2::new(rng.next_f64(), rng.next_f64()) * 1000.0;
                Star::at(pos + shift).with_flux(1000.0 - 10.0 * star as f32)
            })
            .collect()
    }

    fn found(lights: &[Vec<Star>], ranked: &[usize]) -> Result<Alignment, AlignStackError> {
        let stars: Vec<&[Star]> = lights.iter().map(Vec::as_slice).collect();
        let registrar = Registrar::new(RegistrationConfig::default());
        Alignment::found(&stars, ranked, &registrar, &CancelToken::never())
    }

    /// The fields of `fields`, a light each, against `ranked`: the reference, and the lights that
    /// registered to it.
    fn aligned(fields: &[u64], ranked: &[usize]) -> (usize, Vec<usize>) {
        let lights: Vec<Vec<Star>> = fields
            .iter()
            .enumerate()
            .map(|(idx, &field)| light(field, idx))
            .collect();
        let Alignment { reference, others } = found(&lights, ranked).unwrap();
        assert_eq!(others.len(), fields.len() - 1);
        let registered = others
            .iter()
            .enumerate()
            .filter(|(_, aligned)| matches!(aligned, Aligned::Registered(_)))
            .map(|(pos, _)| Alignment::light_idx(reference, pos))
            .collect();
        (reference, registered)
    }

    /// Lights of field 1 with sharper strays of other fields, the strays ranked first. One and two
    /// strays among ten are passed over, at the first light, the last and between; five lights of
    /// each of two fields go to the first ranked; and a named light is the reference though all
    /// but one other drop.
    #[test]
    fn the_reference_is_the_first_most_lights_register_to() {
        assert_eq!(
            aligned(
                &[2, 1, 1, 1, 1, 1, 1, 1, 1, 1],
                &[0, 3, 1, 2, 4, 5, 6, 7, 8, 9]
            ),
            (3, vec![1, 2, 4, 5, 6, 7, 8, 9])
        );
        assert_eq!(
            aligned(
                &[1, 1, 1, 2, 1, 1, 1, 1, 1, 2],
                &[9, 3, 1, 0, 2, 4, 5, 6, 7, 8]
            ),
            (1, vec![0, 2, 4, 5, 6, 7, 8])
        );
        assert_eq!(
            aligned(
                &[1, 2, 1, 2, 1, 2, 1, 2, 1, 2],
                &[5, 0, 1, 2, 3, 4, 6, 7, 8, 9]
            ),
            (5, vec![1, 3, 7, 9])
        );
        assert_eq!(aligned(&[1, 1, 1, 2, 1, 1, 1, 1, 1, 2], &[3]), (3, vec![9]));
        assert_eq!(aligned(&[1], &[0]), (0, vec![]));
    }

    /// Six lights of field 2 ranked before eight of field 1 cost one trial: those that registered
    /// to the first are not tried. Strays each of its own field cost one apiece, so behind four the
    /// field of eight is found in the fifth trial, and behind five it is not: no trial aligned any
    /// light, and the first stands.
    #[test]
    fn the_trials_count_fields() {
        let ranked: Vec<usize> = (0..14).collect();
        assert_eq!(
            aligned(&[2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1], &ranked),
            (6, (7..14).collect())
        );
        assert_eq!(
            aligned(&[2, 3, 4, 5, 1, 1, 1, 1, 1, 1, 1, 1], &ranked[..12]),
            (4, (5..12).collect())
        );
        assert_eq!(
            aligned(&[2, 3, 4, 5, 6, 1, 1, 1, 1, 1, 1, 1], &ranked[..12]),
            (0, vec![])
        );
    }

    /// A light too few of whose stars are unsaturated is passed over for the next; when every light
    /// is, the error is the first ranked one's.
    #[test]
    fn a_light_that_cannot_be_registered_to_is_passed_over() {
        let saturated = |idx| {
            let mut stars = light(1, idx);
            for star in &mut stars[3..] {
                star.saturated = true;
            }
            stars
        };
        let lights = [saturated(0), light(1, 1), light(1, 2)];
        assert_eq!(found(&lights, &[0, 2, 1]).unwrap().reference, 2);

        let error = found(&[saturated(0), saturated(1)], &[1, 0]).unwrap_err();
        assert!(
            matches!(
                error,
                AlignStackError::Reference {
                    idx: 1,
                    source: RegistrationError::TooFewUnsaturatedStars {
                        catalog: RegistrationCatalog::Reference,
                        found: 3,
                        required: 8
                    }
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_cancelled_run_tries_no_light() {
        let token = CancelToken::new();
        token.cancel();
        let stars = light(1, 0);
        let registrar = Registrar::new(RegistrationConfig::default());
        assert!(matches!(
            Alignment::found(&[&stars], &[0], &registrar, &token),
            Err(AlignStackError::Cancelled)
        ));
    }
}
