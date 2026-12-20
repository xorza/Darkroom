//! [`PaneKind`]: a pane a menu shows by name.

use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;

/// A pane a menu shows by name, one tab at most each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PaneKind {
    Viewer,
    Inspector,
    Preferences,
    Reference,
}

impl PaneKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Viewer => "Viewer",
            Self::Inspector => "Inspector",
            Self::Preferences => "Preferences",
            Self::Reference => "Keyboard and Mouse",
        }
    }

    /// The tab the kind shows: the following viewer, the selection's inspector.
    pub(crate) const fn tab(self) -> TabRef {
        match self {
            Self::Viewer => TabRef::Viewer(ViewTarget::Active),
            Self::Inspector => TabRef::Inspector(InspectTarget::Selection),
            Self::Preferences => TabRef::Preferences,
            Self::Reference => TabRef::Reference,
        }
    }
}
