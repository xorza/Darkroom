//! [`SipOrder`]: a SIP polynomial's order, and the terms it holds.

/// The highest total power of a SIP polynomial's terms. Between two dithered exposures through one
/// lens a barrel or pincushion field leaves order 2, a mustache order 4; a field one frame alone
/// has takes one more, 3 and 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SipOrder {
    Two = 2,
    Three,
    Four,
    Five,
}

/// Every term of the highest order, `u^p·v^q` with `2 ≤ p + q ≤ 5`, by total power and then by
/// descending `p`: each order's terms are a prefix of it.
const TERMS: [(usize, usize); SipOrder::Five.term_count()] = {
    let mut terms = [(0, 0); SipOrder::Five.term_count()];
    let mut next = 0;
    let mut total = 2;
    while total <= SipOrder::Five.get() {
        let mut p = total;
        loop {
            terms[next] = (p, total - p);
            next += 1;
            if p == 0 {
                break;
            }
            p -= 1;
        }
        total += 1;
    }
    terms
};

impl SipOrder {
    const ALL: [Self; 4] = [Self::Two, Self::Three, Self::Four, Self::Five];

    /// Every order from the lowest to this one.
    pub(crate) fn up_to(self) -> impl Iterator<Item = Self> {
        Self::ALL.into_iter().filter(move |&order| order <= self)
    }

    pub const fn get(self) -> usize {
        self as usize
    }

    /// The count of terms of each axis's polynomial: the `(order + 1)(order + 2)/2` monomials up to
    /// `order` less the three of degree 0 and 1.
    pub const fn term_count(self) -> usize {
        let order = self.get();
        (order + 1) * (order + 2) / 2 - 3
    }

    /// The pairs a fit of this order needs: three per term, astrometry.net's practice against
    /// overfitting.
    pub const fn required_points(self) -> usize {
        3 * self.term_count()
    }

    pub(crate) fn terms(self) -> &'static [(usize, usize)] {
        &TERMS[..self.term_count()]
    }
}

#[cfg(test)]
mod tests {
    use crate::registration::distortion::sip::sip_order::SipOrder;

    /// Each order holds every term up to it and no other: 3, 7, 12 and 18 of them.
    #[test]
    fn each_order_holds_its_terms_by_total_power() {
        let orders = SipOrder::ALL;
        assert_eq!(SipOrder::Two.up_to().collect::<Vec<_>>(), orders[..1]);
        assert_eq!(SipOrder::Five.up_to().collect::<Vec<_>>(), orders);
        assert_eq!(orders.map(SipOrder::term_count), [3, 7, 12, 18]);
        for order in orders {
            let terms = order.terms();
            assert_eq!(terms.len(), order.term_count(), "{order:?}");
            assert!(
                terms
                    .iter()
                    .all(|&(p, q)| (2..=order.get()).contains(&(p + q))),
                "{order:?}"
            );
        }
        assert_eq!(SipOrder::Five.terms().last(), Some(&(0, 5)));
        assert_eq!(
            SipOrder::Three.terms(),
            [(2, 0), (1, 1), (0, 2), (3, 0), (2, 1), (1, 2), (0, 3)]
        );
    }
}
