//! [`Bundle`]: what a save of an archive writes, and where each file it carries is found.
//!
//! - **A file's bytes come from the first place that has them**: the archive the save replaces,
//!   then the archive the file was unpacked from, which its path names, then the unpacked file. So
//!   an unpacked copy a person edited does not displace the original.
//! - **An entry an archive holds is copied as it lies, compressed**, so a save again of a large
//!   project deflates nothing. Refused: a save off the frame, which needs a dirty flag against a
//!   moving document and a quit that waits, on the path that must never lose work;
//!   `ZipWriter::new_append` into the live file, which is no atomic replace.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use common::fs::{self, AtomicFile};
use zip::result::ZipError;
use zip::{ZipArchive, ZipWriter};

use crate::core::document::Document;
use crate::core::io::document::document_format;
use crate::core::io::document::error::{DocumentSaveError, DocumentWriteError};
use crate::core::io::document::job_progress::JobProgress;
use crate::core::io::document::resources::MAX_RESOURCE_BYTES;
use crate::core::io::document::resources::hashed_copy::{CopyError, copy_hashed};
use crate::core::io::document::resources::resource_name::{ResourceName, archive_of};

#[derive(Debug)]
pub(crate) struct Bundle {
    /// The document with each bundled path as its entry's name.
    pub(crate) document: Document,
    pub(crate) files: BundledFiles,
    /// Each file the document names that no archive and no folder holds. Its name is written as it
    /// is, so a hand copy or a later open can fill it.
    pub(crate) missing: Vec<ResourceName>,
}

/// The entries a save writes, each name once, and the archives some of them lie in, open.
#[derive(Debug, Default)]
pub(crate) struct BundledFiles {
    archives: Vec<ZipArchive<File>>,
    entries: Vec<(ResourceName, ResourceSource)>,
}

#[derive(Debug)]
enum ResourceSource {
    /// An entry of an archive, by its place in [`BundledFiles::archives`].
    Archived {
        archive: usize,
        idx: usize,
    },
    File(PathBuf),
}

/// The files a save of `document` to `save_path` bundles: each unpacked file it names, of any
/// archive's resources folder, and each path in `extra`, hashed off the disk. An `extra` file that
/// cannot be read, or is over [`MAX_RESOURCE_BYTES`], is the error.
pub(crate) fn bundle(
    document: &Document,
    save_path: &Path,
    extra: &BTreeSet<String>,
) -> Result<Bundle, DocumentSaveError> {
    let mut names: BTreeMap<String, ResourceName> = BTreeMap::new();
    document.for_each_path(|_, value| {
        if let Some(name) = ResourceName::of_unpacked(Path::new(value)) {
            names.insert(value.to_string(), name);
        }
    });
    for path in extra {
        if !names.contains_key(path) {
            names.insert(path.clone(), picked_name(Path::new(path))?);
        }
    }

    // One entry a name: two paths to one content bundle it once.
    let mut paths: BTreeMap<&ResourceName, Vec<&str>> = BTreeMap::new();
    for (path, name) in &names {
        paths.entry(name).or_default().push(path);
    }
    let mut archives = Archives::default();
    let mut entries = Vec::new();
    let mut missing = Vec::new();
    for (name, paths) in paths {
        if let Some(source) = find(&mut archives, save_path, name, &paths)? {
            entries.push((name.clone(), source));
        } else if let Some(picked) = paths.iter().find(|path| extra.contains(**path)) {
            return Err(unreadable(
                Path::new(picked),
                io::ErrorKind::NotFound.into(),
            ));
        } else {
            missing.push(name.clone());
        }
    }
    let mut saved = document.clone();
    saved.map_paths(|value| names.get(value).map(ToString::to_string));
    Ok(Bundle {
        document: saved,
        files: BundledFiles {
            archives: archives.open,
            entries,
        },
        missing,
    })
}

/// The name of the entry the file a person picked at `path` becomes.
fn picked_name(path: &Path) -> Result<ResourceName, DocumentSaveError> {
    let read = |source| unreadable(path, source);
    let mut file = fs::open(path).map_err(read)?;
    let size = file.metadata().map_err(read)?.len();
    if size > MAX_RESOURCE_BYTES {
        return Err(DocumentSaveError::ResourceTooLarge {
            path: path.to_path_buf(),
            size,
        });
    }
    match copy_hashed(&mut file, &mut io::sink()) {
        Ok(copy) => Ok(ResourceName::new(&copy.digest, path)),
        Err(CopyError::Read(source) | CopyError::Write(source)) => Err(read(source)),
    }
}

fn find(
    archives: &mut Archives,
    save_path: &Path,
    name: &ResourceName,
    paths: &[&str],
) -> Result<Option<ResourceSource>, DocumentSaveError> {
    if let Some(source) = archives.entry(save_path, name)? {
        return Ok(Some(source));
    }
    for path in paths {
        if let Some(archive) = archive_of(Path::new(path))
            && let Some(source) = archives.entry(&archive, name)?
        {
            return Ok(Some(source));
        }
    }
    for path in paths {
        let path = Path::new(path);
        match fs::metadata(path) {
            Ok(_) => return Ok(Some(ResourceSource::File(path.to_path_buf()))),
            Err(error) if is_absent(&error) => {}
            Err(error) => return Err(unreadable(path, error)),
        }
    }
    Ok(None)
}

/// The archives a save looks into, each opened once.
#[derive(Debug, Default)]
struct Archives {
    open: Vec<ZipArchive<File>>,
    /// Each path looked at, and its place in `open`; `None` for one that holds nothing.
    looked_at: Vec<(PathBuf, Option<usize>)>,
}

impl Archives {
    fn entry(
        &mut self,
        path: &Path,
        name: &ResourceName,
    ) -> Result<Option<ResourceSource>, DocumentSaveError> {
        let known = self.looked_at.iter().find(|(looked, _)| looked == path);
        let archive = if let Some((_, archive)) = known {
            *archive
        } else {
            let archive = open(path)?.map(|archive| {
                self.open.push(archive);
                self.open.len() - 1
            });
            self.looked_at.push((path.to_path_buf(), archive));
            archive
        };
        Ok(archive.and_then(|archive| {
            let idx = self.open[archive].index_for_name(name.as_str())?;
            Some(ResourceSource::Archived { archive, idx })
        }))
    }
}

/// The archive at `path`; `None` when nothing is there, or what is there is no ZIP. Any other
/// failure is the save's, as the entries it holds would be lost unseen.
fn open(path: &Path) -> Result<Option<ZipArchive<File>>, DocumentSaveError> {
    let file = match fs::open(path) {
        Ok(file) => file,
        Err(error) if is_absent(&error) => return Ok(None),
        Err(error) => return Err(unreadable(path, error)),
    };
    match ZipArchive::new(file) {
        Ok(archive) => Ok(Some(archive)),
        Err(ZipError::InvalidArchive(_)) => Ok(None),
        Err(error) => Err(unreadable(path, error.into())),
    }
}

fn is_absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

fn unreadable(path: &Path, source: io::Error) -> DocumentSaveError {
    DocumentSaveError::Resource {
        path: path.to_path_buf(),
        source,
    }
}

impl BundledFiles {
    pub(crate) const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Write each entry into `archive`, then close those they came from: Windows can refuse to
    /// replace a file that is open.
    pub(crate) fn write_into(
        mut self,
        archive: &mut ZipWriter<&mut AtomicFile>,
        progress: &JobProgress,
    ) -> Result<(), DocumentWriteError> {
        progress.begin(self.entries.len());
        for (name, source) in self.entries {
            match source {
                ResourceSource::Archived {
                    archive: source,
                    idx,
                } => archive.raw_copy_file(self.archives[source].by_index_raw(idx)?)?,
                ResourceSource::File(path) => {
                    let unreadable =
                        |path: PathBuf| move |source| DocumentWriteError::Resource { path, source };
                    let mut file = fs::open(&path).map_err(unreadable(path.clone()))?;
                    // 20 bytes an entry, as a file can grow past what was measured.
                    archive
                        .start_file(name.as_str(), document_format::DEFLATED.large_file(true))?;
                    let copy = match copy_hashed(&mut file, archive) {
                        Ok(copy) => copy,
                        Err(CopyError::Read(source)) => return Err(unreadable(path)(source)),
                        Err(CopyError::Write(source)) => return Err(source.into()),
                    };
                    if copy.digest.to_hex().as_str() != name.digest() {
                        return Err(DocumentWriteError::ResourceChanged { path });
                    }
                }
            }
            progress.advance();
        }
        Ok(())
    }
}
