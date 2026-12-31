//! [`MlModelKind`]: which of the ML nodes' models a setting is of.

use std::path::{Path, PathBuf};

use lens::MlModelPaths;

/// Which of the ML nodes' model files a Browse pick sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MlModelKind {
    Denoise,
    StarRemoval,
}

impl MlModelKind {
    pub(super) const fn path_mut(self, paths: &mut MlModelPaths) -> &mut Option<PathBuf> {
        match self {
            Self::Denoise => &mut paths.denoise,
            Self::StarRemoval => &mut paths.star_removal,
        }
    }

    pub(crate) fn path(self, paths: &MlModelPaths) -> Option<&Path> {
        match self {
            Self::Denoise => paths.denoise.as_deref(),
            Self::StarRemoval => paths.star_removal.as_deref(),
        }
    }
}
