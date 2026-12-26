//! [`Listed`]: a report's list, cut to the room the report has.

use std::num::NonZeroUsize;

use serde::Serialize;

/// The first of a report's list, and how many it left out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Listed<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub omitted: Option<NonZeroUsize>,
}

impl<T> Listed<T> {
    /// As many of `items` as `room` has places, which it takes from it.
    pub(crate) fn first(
        items: impl IntoIterator<Item = T, IntoIter: ExactSizeIterator>,
        room: &mut usize,
    ) -> Self {
        let items = items.into_iter();
        let shown = items.len().min(*room);
        *room -= shown;
        Self {
            omitted: NonZeroUsize::new(items.len() - shown),
            items: items.take(shown).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use crate::driver::listed::Listed;

    /// A list takes its places from the room, which the next one finds, and counts what it left out.
    #[test]
    fn a_list_is_cut_to_the_room_left() {
        let cut = |items: &[u8], omitted| Listed {
            items: items.to_vec(),
            omitted: NonZeroUsize::new(omitted),
        };
        let mut room = 3;
        assert_eq!(
            Listed::first([1, 2, 3, 4, 5], &mut room),
            cut(&[1, 2, 3], 2)
        );
        assert_eq!(room, 0);
        assert_eq!(Listed::first([6, 7], &mut room), cut(&[], 2));
        let mut room = 3;
        assert_eq!(Listed::first([1, 2], &mut room), cut(&[1, 2], 0));
        assert_eq!(room, 1);
    }
}
