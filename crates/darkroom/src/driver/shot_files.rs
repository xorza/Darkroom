//! The pictures a driven session keeps on disk, the last [`SHOTS_KEPT`] of them.

use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;

use common::{ErrorChain, fs};

use crate::driver::error::DriverError;
use crate::driver::io_error;
use crate::driver::shot::EditorRegion;

/// The shots a session keeps as files. `crates/darkroom/AGENTS.md`, "The editor harness", "A driven
/// session keeps its last 64 shots".
pub const SHOTS_KEPT: usize = 64;

/// The folder of a session's shots, which is RAM on a tmpfs `/tmp`.
#[derive(Debug)]
pub(crate) struct ShotFiles {
    dir: PathBuf,
    /// The files on disk, the oldest first, at most [`SHOTS_KEPT`].
    kept: VecDeque<PathBuf>,
    /// Shots written, which numbers the next one's file.
    written: u32,
}

impl ShotFiles {
    pub(crate) const fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            kept: VecDeque::new(),
            written: 0,
        }
    }

    /// Write `png`, a picture of `region`, as `<n>-<region>.png` in place of the oldest file once
    /// there are [`SHOTS_KEPT`]; its path.
    pub(crate) fn write(
        &mut self,
        region: &EditorRegion,
        png: &[u8],
    ) -> Result<PathBuf, DriverError> {
        if self.kept.len() == SHOTS_KEPT
            && let Some(oldest) = self.kept.pop_front()
            && let Err(error) = fs::remove_file(&oldest)
            // The agent may have moved it away.
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(
                "darkroom: the shot {} was not removed: {}",
                oldest.display(),
                ErrorChain::new(&error)
            );
        }
        fs::create_dir_all(&self.dir).map_err(|source| io_error(&self.dir, source))?;
        self.written += 1;
        let path = self
            .dir
            .join(format!("{:03}-{}.png", self.written, region.slug()));
        // Before the write, as one that fails can leave a part of the file.
        self.kept.push_back(path.clone());
        fs::write(&path, png).map_err(|source| io_error(&path, source))?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use common::{TempDir, fs};

    use crate::driver::shot::EditorRegion;
    use crate::driver::shot_files::{SHOTS_KEPT, ShotFiles};

    /// The 64 files last written stay, each with its own bytes: of 67 the first three go, one of
    /// them moved away before its turn.
    #[test]
    fn the_last_shots_stay() {
        let dir = TempDir::new("darkroom-shot-files");
        let mut files = ShotFiles::new(dir.join("shots"));
        let region = EditorRegion::Node {
            node: "Blur".to_owned(),
            nth: None,
        };
        let paths: Vec<_> = (0..=66_u8)
            .map(|idx| {
                let path = files.write(&region, &[idx]).unwrap();
                if idx == 1 {
                    fs::remove_file(&path).unwrap();
                }
                path
            })
            .collect();
        assert_eq!(paths[0], dir.join("shots").join("001-node-blur.png"));
        assert_eq!(paths[66], dir.join("shots").join("067-node-blur.png"));
        let kept: Vec<usize> = (0..paths.len())
            .filter(|&idx| fs::exists(&paths[idx]))
            .collect();
        assert_eq!(kept, (3..67).collect::<Vec<_>>());
        assert_eq!(kept.len(), SHOTS_KEPT);
        assert_eq!(fs::read(&paths[66]).unwrap(), [66]);
    }
}
