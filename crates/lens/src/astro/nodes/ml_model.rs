//! [`MlModel`]: the model file an ML node loads, and where the host found each.

use std::path::{Path, PathBuf};

/// The model of one of the ML nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MlModel {
    Denoise,
    StarRemoval,
}

impl MlModel {
    pub const ALL: [Self; 2] = [Self::Denoise, Self::StarRemoval];
}

/// The ONNX files the ML nodes load, each unset until a person picks one: lumos ships no model,
/// and a bare file name would resolve against a working directory nobody chose. A missing field
/// reads as unset.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MlModelPaths {
    pub denoise: Option<PathBuf>,
    pub star_removal: Option<PathBuf>,
}

impl MlModelPaths {
    pub fn get(&self, model: MlModel) -> Option<&Path> {
        match model {
            MlModel::Denoise => self.denoise.as_deref(),
            MlModel::StarRemoval => self.star_removal.as_deref(),
        }
    }

    pub const fn get_mut(&mut self, model: MlModel) -> &mut Option<PathBuf> {
        match model {
            MlModel::Denoise => &mut self.denoise,
            MlModel::StarRemoval => &mut self.star_removal,
        }
    }

    /// Every model's, in the order of [`MlModel::ALL`].
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Option<PathBuf>> {
        let Self {
            denoise,
            star_removal,
        } = self;
        [denoise, star_removal].into_iter()
    }
}
