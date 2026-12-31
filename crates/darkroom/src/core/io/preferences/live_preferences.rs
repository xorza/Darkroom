//! [`LivePreferences`]: the preferences of a running session, and how far each change got.

use crate::core::io::preferences::Preferences;
use crate::core::io::preferences::error::PreferencesSaveError;
use crate::core::io::preferences::preferences_store::{PreferencesStore, Saved};

#[derive(Debug)]
pub(crate) struct LivePreferences {
    cur: Preferences,
    /// What the last save was of, whether it was written or failed.
    applied: Preferences,
    /// What the store last took, or loaded: what a save's changes are told by. Behind
    /// [`Self::applied`] while a save failed, so the next one still brings its changes.
    saved: Preferences,
    store: PreferencesStore,
}

impl LivePreferences {
    /// `loaded`, as `store` holds them.
    pub(crate) fn new(loaded: Preferences, store: PreferencesStore) -> Self {
        Self {
            applied: loaded.clone(),
            saved: loaded.clone(),
            cur: loaded,
            store,
        }
    }

    pub(crate) const fn cur(&self) -> &Preferences {
        &self.cur
    }

    pub(crate) const fn cur_mut(&mut self) -> &mut Preferences {
        &mut self.cur
    }

    /// Whether a choice changed since the last save; see [`Preferences::same_choices`].
    pub(crate) fn has_changed(&self) -> bool {
        !self.cur.same_choices(&self.applied)
    }

    /// Write what changed since the last write that held, the window's geometry included. The next
    /// change tries a failed one again.
    pub(crate) fn save(&mut self) -> Result<Saved, PreferencesSaveError> {
        self.applied.clone_from(&self.cur);
        let saved = self.store.save(&self.saved, &self.cur)?;
        self.saved.clone_from(&self.cur);
        Ok(saved)
    }
}

#[cfg(test)]
mod test_internals {
    use crate::core::io::preferences::Preferences;
    use crate::core::io::preferences::live_preferences::LivePreferences;
    use crate::core::io::preferences::preferences_store::PreferencesStore;

    impl LivePreferences {
        pub(crate) const fn saved(&self) -> &Preferences {
            &self.saved
        }

        pub(crate) const fn store(&self) -> &PreferencesStore {
            &self.store
        }
    }
}
