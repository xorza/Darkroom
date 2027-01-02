//! [`DocumentFormat`]: the two forms a project file takes: the document's RON text in a
//! `.darkroom` file, which a person or an agent reads and git diffs line by line, or that text
//! zipped in a `.darkroomz` file, a fifth of its size. `crates/darkroom/AGENTS.md`, "The document
//! file", holds the decision.

use std::fs::File;
use std::io::Write as _;
use std::path::Path;

use common::fs::AtomicFile;
use serde::{Deserialize, Serialize};
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::core::document_file::error::{LoadCause, SaveCause};
use crate::core::document_file::job_progress::JobProgress;
use crate::core::document_file::resources::bundle::BundledFiles;
use crate::core::document_file::{MAX_DOCUMENT_BYTES, fits, read_within};

/// How an archive holds an entry written into it.
pub(super) const DEFLATED: SimpleFileOptions =
    SimpleFileOptions::DEFAULT.compression_method(CompressionMethod::Deflated);

/// The one entry a zipped document holds.
pub(super) const DOCUMENT_ENTRY: &str = "document.ron";

pub(crate) const RON_EXTENSION: &str = "darkroom";

pub(crate) const ZIPPED_EXTENSION: &str = "darkroomz";

/// How a project file holds its document. The extension names the form of a new file, as `.svg` and
/// `.svgz` do; a load reads the form its first bytes show, so a misnamed file still opens, and a
/// save in place keeps that form: an archive written as text would lose the files it bundles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DocumentFormat {
    Ron,
    /// A ZIP archive of deflated entries: [`DOCUMENT_ENTRY`], which holds the RON text, and the
    /// files it bundles under `resources/`.
    ZippedRon,
}

impl DocumentFormat {
    pub(crate) const ALL: [Self; 2] = [Self::Ron, Self::ZippedRon];

    pub(crate) const fn extension(self) -> &'static str {
        match self {
            Self::Ron => RON_EXTENSION,
            Self::ZippedRon => ZIPPED_EXTENSION,
        }
    }

    /// The format a new file named `path` is saved in: the one its extension names, without regard
    /// to case, or none for another extension.
    pub(crate) fn of_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        Self::ALL
            .into_iter()
            .find(|format| extension.eq_ignore_ascii_case(format.extension()))
    }

    /// The format of a file whose bytes are `bytes`: a ZIP's signature, `PK`, which no RON
    /// document starts with, or RON text.
    pub(super) fn of(bytes: &[u8]) -> Self {
        if bytes.starts_with(b"PK") {
            Self::ZippedRon
        } else {
            Self::Ron
        }
    }

    /// Write `ron`, a document's text, to `file` in this format, with each of `files` beside it in
    /// an archive, which a plain text file holds none of.
    pub(super) fn write(
        self,
        file: &mut AtomicFile,
        ron: &[u8],
        files: BundledFiles,
        progress: &JobProgress,
    ) -> Result<(), SaveCause> {
        match self {
            Self::Ron => {
                debug_assert!(files.is_empty(), "plain text bundles no file");
                Ok(file.write_all(ron)?)
            }
            Self::ZippedRon => {
                let mut archive = ZipWriter::new(file);
                archive.start_file(DOCUMENT_ENTRY, DEFLATED)?;
                archive.write_all(ron)?;
                files.write_into(&mut archive, progress)?;
                archive.finish()?;
                Ok(())
            }
        }
    }
}

/// The one [`DOCUMENT_ENTRY`] of `archive`, refusing an archive a writer of this format would not
/// make: overlapping entries, two of one name, no document entry, or one that is no file.
pub(super) fn unzip(archive: &mut ZipArchive<File>) -> Result<Vec<u8>, LoadCause> {
    if archive
        .has_overlapping_files()
        .map_err(LoadCause::InspectArchive)?
    {
        return Err(LoadCause::OverlappingEntries);
    }
    // The crate keeps the last entry of a name, so an archive of two would open as either.
    if archive.has_duplicate_names() {
        return Err(LoadCause::DuplicateEntries);
    }
    let entry = archive
        .by_name(DOCUMENT_ENTRY)
        .map_err(|source| match source {
            ZipError::FileNotFound => LoadCause::NoDocumentEntry,
            source => LoadCause::OpenDocumentEntry(source),
        })?;
    if !entry.is_file() {
        return Err(LoadCause::NonFileDocumentEntry);
    }
    let size = entry.size();
    if !fits(size) {
        return Err(LoadCause::DocumentTooLarge { size });
    }
    read_within(entry, MAX_DOCUMENT_BYTES)
}
