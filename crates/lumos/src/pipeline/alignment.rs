//! [`Alignment`]: the reference light, and how each other light registered to it, or all of them
//! to an anchor.

use std::iter;

use common::{CancelToken, USize2, par};
use rayon::prelude::*;

use crate::error::Cancelled;
use crate::pipeline::anchor::Anchor;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::framing::{Framing, OutputFrame};
use crate::registration::error::RegistrationError;
use crate::registration::reference_catalog::ReferenceCatalog;
use crate::registration::registrar::Registrar;
use crate::registration::registration_result::RegistrationResult;
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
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

    const fn registration(&self) -> Option<&RegistrationResult> {
        match self {
            Self::Registered(registration) => Some(registration),
            Self::Dropped(_) => None,
        }
    }
}

/// Every light registered to one reference, before any is warped.
#[derive(Debug)]
pub(super) struct Alignment {
    pub(super) reference: usize,
    /// The other lights in input order, the reference left out.
    pub(super) others: Vec<Aligned>,
    /// How the reference itself lies on an anchor's grid; `None` when the grid is its own.
    pub(super) on_anchor: Option<Box<RegistrationResult>>,
}

/// The stars of one light, and its place among the run's.
#[derive(Debug, Clone, Copy)]
pub(super) struct LightStars<'a> {
    pub(super) idx: usize,
    pub(super) stars: &'a [Star],
}

impl Alignment {
    /// The most lights tried as the reference. Each trial registers every other light again, and a
    /// light that registered to an earlier trial is not tried itself, so the bound counts groups of
    /// lights that share a field, not lights.
    const MAX_TRIALS: usize = 5;

    /// The `lights` against the first of `ranked` that at least half of the other ranked lights
    /// register to; when none does, against the one most did, the earliest of equals. So a stray,
    /// a light of another field, does not become the stack however sharp it is. A lone light is the
    /// reference whatever its stars, as nothing registers to it.
    ///
    /// `ranked` holds the place in `lights` of one light at least, best first, and of that light
    /// alone when the caller named it, as [`Self::reference`] holds its place.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::Reference`] when no light could register to any of `ranked`, for the
    /// first of them; [`AlignStackError::Cancelled`].
    pub(super) fn found(
        lights: &[LightStars<'_>],
        ranked: &[usize],
        registrar: &Registrar,
        cancel: &CancelToken,
    ) -> Result<Self, AlignStackError> {
        debug_assert!(!ranked.is_empty());
        if let [_] = lights {
            return Ok(Self {
                reference: 0,
                others: Vec::new(),
                on_anchor: None,
            });
        }
        let mut grouped = vec![false; lights.len()];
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
            let catalog = match registrar.reference(lights[reference].stars.to_vec()) {
                Ok(catalog) => catalog,
                Err(source) => {
                    refused.get_or_insert(AlignStackError::Reference {
                        idx: lights[reference].idx,
                        source,
                    });
                    continue;
                }
            };
            trials += 1;
            let others: Vec<Aligned> = par::iter(lights)
                .enumerate()
                .filter(|&(pos, _)| pos != reference)
                .map(|(_, light)| Aligned::of(&catalog, light.stars))
                .collect();
            let mut registered = 0;
            for (pos, _) in others
                .iter()
                .enumerate()
                .filter(|(_, aligned)| aligned.registration().is_some())
            {
                grouped[if pos < reference { pos } else { pos + 1 }] = true;
                registered += 1;
            }
            tracing::info!(
                reference = lights[reference].idx,
                registered,
                others = others.len(),
                "Registered the lights to a reference"
            );
            if best.as_ref().is_none_or(|(most, _)| registered > *most) {
                best = Some((
                    registered,
                    Self {
                        reference,
                        others,
                        on_anchor: None,
                    },
                ));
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

    /// The `lights` against the stars of `anchor`, the reference the first of `ranked` that
    /// registers.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::Anchor`] when no light can register to the anchor's stars, or none of
    /// `ranked` does, for the first of them.
    pub(super) fn to_anchor(
        lights: &[LightStars<'_>],
        ranked: &[usize],
        anchor: &Anchor,
        registrar: &Registrar,
    ) -> Result<Self, AlignStackError> {
        debug_assert!(!ranked.is_empty());
        let catalog = registrar
            .reference(anchor.stars().to_vec())
            .map_err(AlignStackError::Anchor)?;
        let mut others: Vec<Aligned> = par::iter(lights)
            .map(|light| Aligned::of(&catalog, light.stars))
            .collect();
        let reference = ranked
            .iter()
            .copied()
            .find(|&pos| others[pos].registration().is_some())
            .unwrap_or(ranked[0]);
        match others.remove(reference) {
            Aligned::Registered(on_anchor) => {
                tracing::info!(
                    reference = lights[reference].idx,
                    registered = 1 + others.iter().filter_map(Aligned::registration).count(),
                    lights = lights.len(),
                    "Registered the lights to the anchor"
                );
                Ok(Self {
                    reference,
                    others,
                    on_anchor: Some(on_anchor),
                })
            }
            Aligned::Dropped(error) => Err(AlignStackError::Anchor(error)),
        }
    }

    /// The frame `framing` gives the master of these lights, each of `light`, on the grid of a
    /// reference or an anchor of `grid`; `None` where it would hold no pixel.
    pub(super) fn output(
        &self,
        framing: Framing,
        grid: USize2,
        light: USize2,
    ) -> Option<OutputFrame> {
        let own = WarpTransform::from(Transform::identity());
        let reference = self
            .on_anchor
            .as_ref()
            .map_or(&own, |registration| registration.warp());
        let others = self.others.iter().filter_map(Aligned::registration);
        let warps: Vec<&WarpTransform> = iter::once(reference)
            .chain(others.map(RegistrationResult::warp))
            .collect();
        framing.output(grid, &warps, light)
    }
}

#[cfg(test)]
mod tests {
    use common::{CancelToken, USize2};
    use glam::DVec2;

    use crate::pipeline::alignment::{Aligned, Alignment, LightStars};
    use crate::pipeline::anchor::Anchor;
    use crate::pipeline::error::AlignStackError;
    use crate::registration::error::{RegistrationCatalog, RegistrationError};
    use crate::registration::registrar::Registrar;
    use crate::registration::registration_config::RegistrationConfig;
    use crate::registration::registration_result::RegistrationResult;
    use crate::star_detection::star::Star;
    use common::Rng;

    /// The light `light` of the field `field`: its 40 stars over 1000 px, each light 3 px on from
    /// the one before.
    fn light(field: u64, light: usize) -> Vec<Star> {
        let mut rng = Rng::seeded(field);
        let shift = DVec2::splat(3.0 * light as f64);
        (0..40)
            .map(|star| {
                let pos = DVec2::new(rng.unit_f64(), rng.unit_f64()) * 1000.0;
                Star::at(pos + shift).with_flux(1000.0 - 10.0 * star as f32)
            })
            .collect()
    }

    /// `lights` as the ones of a run from its light 10 on.
    fn of_run(lights: &[Vec<Star>]) -> Vec<LightStars<'_>> {
        lights
            .iter()
            .enumerate()
            .map(|(pos, stars)| LightStars {
                idx: 10 + pos,
                stars,
            })
            .collect()
    }

    fn found(lights: &[Vec<Star>], ranked: &[usize]) -> Result<Alignment, AlignStackError> {
        let registrar = Registrar::new(RegistrationConfig::default());
        Alignment::found(&of_run(lights), ranked, &registrar, &CancelToken::never())
    }

    /// The fields of `fields`, a light each, against `ranked`: the reference, and the lights that
    /// registered to it.
    fn aligned(fields: &[u64], ranked: &[usize]) -> (usize, Vec<usize>) {
        let lights: Vec<Vec<Star>> = fields
            .iter()
            .enumerate()
            .map(|(idx, &field)| light(field, idx))
            .collect();
        let Alignment {
            reference, others, ..
        } = found(&lights, ranked).unwrap();
        assert_eq!(others.len(), fields.len() - 1);
        let registered = others
            .iter()
            .enumerate()
            .filter(|(_, aligned)| matches!(aligned, Aligned::Registered(_)))
            .map(|(pos, _)| pos + usize::from(pos >= reference))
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
                    idx: 11,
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

    /// Every light registers to the anchor's stars, the reference to them too: the first ranked one
    /// that does. An anchor of no light's field is refused by the first ranked light's error, and
    /// one of too few stars by its own.
    #[test]
    fn an_anchor_takes_every_light_onto_its_grid() {
        let registrar = Registrar::new(RegistrationConfig::default());
        let lights = [light(2, 0), light(1, 1), light(1, 2), light(1, 4)];
        let aligned = |stars: Vec<Star>, ranked: &[usize]| {
            let anchor = Anchor::new(stars, USize2::new(1200, 1100));
            Alignment::to_anchor(&of_run(&lights), ranked, &anchor, &registrar)
        };
        let Alignment {
            reference,
            others,
            on_anchor,
        } = aligned(light(1, 0), &[0, 2, 1, 3]).unwrap();
        assert_eq!(reference, 2);
        let shift = |registration: &RegistrationResult| registration.warp().apply(DVec2::ZERO);
        assert!((shift(&on_anchor.unwrap()) - 6.0).length() < 1e-6);
        assert!(matches!(others[0], Aligned::Dropped(_)));
        for (aligned, expected) in others[1..].iter().zip([3.0, 12.0]) {
            let Aligned::Registered(registration) = aligned else {
                panic!("{aligned:?}");
            };
            assert!((shift(registration) - expected).length() < 1e-6);
        }

        for (stars, catalog) in [
            (light(3, 0), None),
            (
                light(1, 0)[..5].to_vec(),
                Some(RegistrationCatalog::Reference),
            ),
        ] {
            let error = aligned(stars, &[1, 2]).unwrap_err();
            let AlignStackError::Anchor(source) = &error else {
                panic!("{error:?}");
            };
            let refused = match source {
                RegistrationError::TooFewStars { catalog, .. } => Some(*catalog),
                _ => None,
            };
            assert_eq!(refused, catalog, "{source:?}");
        }
    }

    #[test]
    fn a_cancelled_run_tries_no_light() {
        let token = CancelToken::new();
        token.cancel();
        let stars = light(1, 0);
        let registrar = Registrar::new(RegistrationConfig::default());
        assert!(matches!(
            Alignment::found(&of_run(&[stars.clone(), stars]), &[0], &registrar, &token),
            Err(AlignStackError::Cancelled)
        ));
    }
}
