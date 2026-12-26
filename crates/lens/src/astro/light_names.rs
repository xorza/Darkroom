//! [`LightNames`]: what a run's log calls each light.

use std::ops::Index;
use std::path::{Component, Path, PathBuf};

/// The name a run's log gives each light: the shortest end of its path no other light's path has,
/// as two nights often number their files alike. One path listed twice has one name.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LightNames(Vec<String>);

impl LightNames {
    pub(crate) fn of<P: AsRef<Path>>(paths: &[P]) -> Self {
        // Each path from its file name up, sorted: the paths that share the longest end with one
        // lie beside it.
        let mut ends: Vec<(Vec<Component<'_>>, usize)> = paths
            .iter()
            .enumerate()
            .map(|(idx, path)| (path.as_ref().components().rev().collect(), idx))
            .collect();
        ends.sort_unstable();
        let distinct: Vec<_> = ends.chunk_by(|a, b| a.0 == b.0).collect();

        let mut names = vec![String::new(); paths.len()];
        for (place, same) in distinct.iter().enumerate() {
            let end = &same[0].0;
            let shared = [place.checked_sub(1), Some(place + 1)]
                .into_iter()
                .flatten()
                .filter_map(|beside| distinct.get(beside))
                .map(|beside| {
                    end.iter()
                        .zip(&beside[0].0)
                        .take_while(|(a, b)| a == b)
                        .count()
                })
                .max()
                .unwrap_or(0);
            let name: PathBuf = end[..end.len().min(shared + 1)].iter().rev().collect();
            for &(_, idx) in *same {
                names[idx] = name.display().to_string();
            }
        }
        Self(names)
    }
}

impl Index<usize> for LightNames {
    type Output = str;

    fn index(&self, idx: usize) -> &str {
        &self.0[idx]
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::astro::light_names::LightNames;

    /// Each name against the end of its path that tells it from the others, by its components.
    #[test]
    fn a_light_is_named_by_the_shortest_end_no_other_has() {
        let path = |parts: &[&str]| parts.iter().collect::<PathBuf>();
        let cases: [&[(&[&str], &[&str])]; 5] = [
            &[
                (&["a", "IMG_1.fits"], &["a", "IMG_1.fits"]),
                (&["b", "IMG_1.fits"], &["b", "IMG_1.fits"]),
                (&["b", "IMG_2.fits"], &["IMG_2.fits"]),
            ],
            &[
                (
                    &["a", "lights", "IMG_1.fits"],
                    &["a", "lights", "IMG_1.fits"],
                ),
                (
                    &["b", "lights", "IMG_1.fits"],
                    &["b", "lights", "IMG_1.fits"],
                ),
            ],
            // One path twice is no other path.
            &[
                (&["a", "IMG_1.fits"], &["IMG_1.fits"]),
                (&["a", "IMG_1.fits"], &["IMG_1.fits"]),
            ],
            // A path that is the end of another has no longer name.
            &[
                (&["IMG_1.fits"], &["IMG_1.fits"]),
                (&["a", "IMG_1.fits"], &["a", "IMG_1.fits"]),
            ],
            &[],
        ];
        for lights in cases {
            let paths: Vec<PathBuf> = lights.iter().map(|(light, _)| path(light)).collect();
            let expected = lights
                .iter()
                .map(|(_, name)| path(name).display().to_string())
                .collect();
            assert_eq!(LightNames::of(&paths), LightNames(expected));
        }
    }
}
