//! [`SetFacts`]: what every frame of a stack has to state alike.

use arrayvec::ArrayVec;

use crate::frame::frame_facts::FrameFacts;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::metadata::image_provenance::RowOrder;
use crate::image::metadata::sample_domain::{SampleDomain, ScaleOrigin};
use crate::ingest::error::AdmissionError;

/// The facts a frame set must agree on — sample domain, row order and CFA pattern — each held by
/// the first frames that state it, and checked in that order.
///
/// A frame that states no domain or row order (synthesized, not decoded) is skipped for that fact
/// rather than taken as agreeing, as refusing would refuse every in-memory fixture. Every frame
/// states a CFA pattern, `None` being "no mosaic".
///
/// [`SampleDomain::conversion_to`] is not transitive: a frame of no stated unit relates to a
/// `Jy/beam` and to a `count/s` one, and one of a declared scale of 1 to an assumed 1 and to a
/// declared 65535, where each two do not relate. So the domains are held as witnesses, of which
/// four are enough for every two admitted frames to convert.
#[derive(Debug)]
pub(crate) struct SetFacts {
    /// The first frame that states a domain, the first of an assumed scale, the first of another
    /// scale than the first's, and the first that states a unit, in index order, each frame once.
    /// Any two frames convert exactly when all scales are equal or all are declared, the pedestals
    /// are all known or all unknown, and the stated units are one.
    domains: ArrayVec<Stated<SampleDomain>, 4>,
    row_order: Option<Stated<RowOrder>>,
    /// The first frame's sensor pattern, `None` for frames with none.
    cfa_type: Stated<Option<CfaType>>,
}

/// A fact and the frame that stated it first.
#[derive(Debug)]
struct Stated<T> {
    idx: usize,
    value: T,
}

impl SetFacts {
    /// The facts frame 0 states, which every later frame is held to.
    pub(super) fn of_first(facts: &FrameFacts) -> Self {
        Self::of_frame(0, facts)
    }

    fn of_frame(idx: usize, facts: &FrameFacts) -> Self {
        let mut set = Self {
            domains: ArrayVec::new(),
            row_order: None,
            cfa_type: Stated {
                idx,
                value: facts.cfa_type,
            },
        };
        set.record(idx, facts);
        set
    }

    /// Check one light against the reference it is to be combined with, each with its idx, by which
    /// the error names them.
    pub(crate) fn check_pair(
        (reference_idx, reference): (usize, &FrameFacts),
        (idx, light): (usize, &FrameFacts),
    ) -> Result<(), AdmissionError> {
        Self::of_frame(reference_idx, reference).check(idx, light)
    }

    /// Check a whole set's facts in index order, each frame against those before it; the first
    /// that disagrees is named.
    ///
    /// # Panics
    ///
    /// When the set is empty.
    pub(crate) fn check_set<'f>(
        facts: impl IntoIterator<Item = &'f FrameFacts>,
    ) -> Result<(), AdmissionError> {
        let mut facts = facts.into_iter().enumerate();
        let (_, first) = facts.next().expect("a set has a frame");
        let mut set = Self::of_first(first);
        facts.try_for_each(|(idx, facts)| set.admit(idx, facts))
    }

    /// Check frame `idx` against the facts stated before it, then record the ones it states
    /// first. Frames come in index order, so each fact is held to the lowest index that states it.
    fn admit(&mut self, idx: usize, facts: &FrameFacts) -> Result<(), AdmissionError> {
        self.check(idx, facts)?;
        self.record(idx, facts);
        Ok(())
    }

    /// Check frame `idx` against the facts recorded so far, without recording its own.
    pub(super) fn check(&self, idx: usize, facts: &FrameFacts) -> Result<(), AdmissionError> {
        if let Some(domain) = &facts.domain
            && let Some(reference) = self
                .domains
                .iter()
                .find(|witness| domain.conversion_to(&witness.value).is_none())
        {
            return Err(AdmissionError::SampleDomainMismatch {
                idx,
                actual: Box::new(domain.clone()),
                reference_idx: reference.idx,
                expected: Box::new(reference.value.clone()),
            });
        }
        if let (Some(actual), Some(reference)) = (facts.row_order, &self.row_order)
            && actual != reference.value
        {
            return Err(AdmissionError::RowOrderMismatch {
                idx,
                actual,
                reference_idx: reference.idx,
                expected: reference.value,
            });
        }
        if facts.cfa_type != self.cfa_type.value {
            return Err(AdmissionError::CfaPatternMismatch {
                idx,
                actual: facts.cfa_type,
                reference_idx: self.cfa_type.idx,
                expected: self.cfa_type.value,
            });
        }
        Ok(())
    }

    fn record(&mut self, idx: usize, facts: &FrameFacts) {
        if let Some(domain) = &facts.domain {
            let none = |held: fn(&SampleDomain) -> bool| {
                held(domain) && !self.domains.iter().any(|witness| held(&witness.value))
            };
            let another_scale = self.domains.first().is_some_and(|first| {
                domain.scale != first.value.scale
                    && self
                        .domains
                        .iter()
                        .all(|witness| witness.value.scale == first.value.scale)
            });
            if none(|_| true)
                || none(|domain| domain.origin == ScaleOrigin::Assumed)
                || none(|domain| domain.unit.is_some())
                || another_scale
            {
                self.domains.push(Stated {
                    idx,
                    value: domain.clone(),
                });
            }
        }
        if let Some(row_order) = facts.row_order {
            self.row_order.get_or_insert(Stated {
                idx,
                value: row_order,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::frame::capture_conditions::CaptureConditions;
    use crate::frame::frame_facts::FrameFacts;
    use crate::image::metadata::image_provenance::RowOrder;
    use crate::ingest::error::AdmissionError;
    use crate::ingest::set_facts::SetFacts;

    /// A light is held to the reference alone, and the error names each by its own idx.
    #[test]
    fn a_pair_is_named_by_its_idxs() {
        let facts = |row_order| FrameFacts {
            domain: None,
            row_order: Some(row_order),
            cfa_type: None,
            saturation_flagged: false,
            conditions: CaptureConditions::default(),
            dark_comparison: None,
            photosite_shares: None,
        };
        let [up, down] = [RowOrder::BottomUp, RowOrder::TopDown].map(facts);
        assert!(SetFacts::check_pair((4, &up), (2, &up)).is_ok());
        assert!(matches!(
            SetFacts::check_pair((4, &up), (2, &down)),
            Err(AdmissionError::RowOrderMismatch {
                idx: 2,
                actual: RowOrder::TopDown,
                reference_idx: 4,
                expected: RowOrder::BottomUp,
            })
        ));
    }
}
