//! How a click on a node treats the selection it lands on.

/// Whether a click on a node replaces the selection or toggles the node in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClickMode {
    Replace,
    Toggle,
}

impl ClickMode {
    pub(crate) const fn with_shift(held: bool) -> Self {
        if held { Self::Toggle } else { Self::Replace }
    }
}
