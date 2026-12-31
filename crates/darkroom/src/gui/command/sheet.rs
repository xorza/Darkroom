//! [`Sheet`]: a page over the whole window.

/// A page that opens over the window and closes again, as neither is worked in beside a graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Sheet {
    Preferences,
    Keyboard,
}

impl Sheet {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Preferences => "Preferences",
            Self::Keyboard => "Keyboard and Mouse",
        }
    }
}
