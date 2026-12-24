use std::any;
use std::any::Any;

#[derive(Debug, Default)]
pub struct AnyState {
    boxed: Option<Box<dyn Any + Send>>,
}

impl AnyState {
    pub fn is_none(&self) -> bool {
        self.boxed.is_none()
    }

    pub fn is_some<T>(&self) -> bool
    where
        T: Any + Send,
    {
        match &self.boxed {
            None => false,
            Some(v) => v.is::<T>(),
        }
    }

    pub fn get<T>(&self) -> Option<&T>
    where
        T: Any + Send,
    {
        let boxed = self.boxed.as_ref()?;
        boxed.downcast_ref::<T>()
    }

    pub fn get_mut<T>(&mut self) -> Option<&mut T>
    where
        T: Any + Send,
    {
        let boxed = self.boxed.as_mut()?;
        boxed.downcast_mut::<T>()
    }

    pub fn set<T>(&mut self, value: T)
    where
        T: Any + Send,
    {
        self.boxed = Some(Box::new(value));
    }

    /// The held `T`, taken, the slot left empty; a value of another type stays.
    pub fn take<T>(&mut self) -> Option<T>
    where
        T: Any + Send,
    {
        let boxed = self.boxed.take_if(|boxed| boxed.is::<T>())?;
        Some(*boxed.downcast().expect("type checked above"))
    }

    /// Drop the held value (whatever its type), releasing anything it owns.
    pub fn clear(&mut self) {
        self.boxed = None;
    }

    /// The held `T`, seeding an **empty** slot from `make`.
    ///
    /// # Panics
    ///
    /// If the slot holds some other type. State is keyed by its owning function, so a mismatch
    /// means two owners share one slot, a wiring bug; treating it as empty would drop the other
    /// owner's value.
    pub fn get_or_insert_with<T>(&mut self, make: impl FnOnce() -> T) -> &mut T
    where
        T: Any + Send,
    {
        match self.boxed.as_ref() {
            Some(boxed) => assert!(
                boxed.is::<T>(),
                "AnyState holds another type; requested {}",
                any::type_name::<T>(),
            ),
            None => self.boxed = Some(Box::new(make())),
        }
        self.boxed
            .as_mut()
            .expect("slot filled above")
            .downcast_mut::<T>()
            .expect("type checked above")
    }
}

#[cfg(test)]
mod tests {
    use crate::runtime::any_state::AnyState;

    /// An empty slot seeds; a populated slot of the right type is handed back **as it stands**.
    #[test]
    fn seeding_fills_only_an_empty_slot() {
        let mut state = AnyState::default();
        assert!(state.is_none());

        *state.get_or_insert_with(u32::default) += 7;
        assert_eq!(
            *state.get_or_insert_with(u32::default),
            7,
            "second call must not reseed"
        );
        assert!(state.is_some::<u32>());

        // `clear` releases whatever was held, so the slot seeds again.
        state.clear();
        assert_eq!(*state.get_or_insert_with(|| 41u32), 41);
        assert_eq!(*state.get_or_insert_with(|| 0u32), 41);
    }

    /// A take empties the slot of its own type alone.
    #[test]
    fn a_take_leaves_a_value_of_another_type() {
        let mut state = AnyState::default();
        assert_eq!(state.take::<u32>(), None);
        state.set(String::from("kept"));
        assert_eq!(state.take::<u32>(), None);
        assert_eq!(state.take::<String>().as_deref(), Some("kept"));
        assert!(state.is_none());
    }

    /// A populated slot of the wrong type is a wiring bug, not an empty slot: seeding over it
    /// would drop the other owner's value.
    #[test]
    #[should_panic(expected = "AnyState holds another type")]
    fn seeding_over_a_populated_mismatch_panics() {
        let mut state = AnyState::default();
        state.set(String::from("owned by someone else"));
        state.get_or_insert_with(u32::default);
    }

    /// The non-seeding readers stay fallible: a mismatch there is an answer, not a wiring bug.
    #[test]
    fn plain_reads_report_a_mismatch_rather_than_panicking() {
        let mut state = AnyState::default();
        state.set(9u32);
        assert_eq!(state.get::<u32>(), Some(&9));
        assert_eq!(state.get::<String>(), None);
        assert_eq!(state.get_mut::<String>(), None);
        assert!(!state.is_some::<String>());
    }
}
