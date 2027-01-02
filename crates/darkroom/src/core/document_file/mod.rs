//! Darkroom documents: one project file, the document's RON text as it is in a `.darkroom` file or
//! zipped in a `.darkroomz` one.
//!
//! - **The file holds the document and its manifest**, the saved declaration of each func its
//!   graphs name ([`scenarium::Manifest`]). A save derives the manifest from the library and a
//!   load hands it to [`ReadDocument::reconciled`]; memory keeps none, as the file holds paths
//!   relative and memory absolute ([`SavedPaths`]).
//! - **A save looks at the file it replaces last, just before the rename**, once its own is whole
//!   and on disk ([`SealedFile`](common::fs::SealedFile)), without a lock, as VS Code looks at the
//!   time and size just before it writes
//!   ([`fileService.ts`](https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/common/fileService.ts)).
//!   Refused: a lock file beside the project, as git's, which only Darkroom would honor.

pub(crate) mod document_format;
pub(crate) mod error;
pub(crate) mod export;
pub(crate) mod file_jobs;
pub(crate) mod file_stamp;
pub(crate) mod job_progress;
pub(crate) mod on_disk;
pub(crate) mod resources;
pub(crate) mod saved_paths;

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read, Seek as _};
use std::path::{self, Component, Path, PathBuf};

use common::fs::{AtomicFile, PublicationMode};
use common::{SerdeFormat, fs};
use scenarium::{Library, Manifest};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::core::document::Document;
use crate::core::document::read_document::ReadDocument;
use crate::core::document::sync_state::UntouchedDigests;
use crate::core::document_file::document_format::DocumentFormat;
use crate::core::document_file::error::{
    DocumentLoadError, DocumentSaveError, LoadCause, SaveCause,
};
use crate::core::document_file::file_stamp::FileStamp;
use crate::core::document_file::job_progress::JobProgress;
use crate::core::document_file::on_disk::OnDisk;
use crate::core::document_file::resources::RefusedEntry;
use crate::core::document_file::resources::bundle::{Bundle, BundledFiles, bundle};
use crate::core::document_file::resources::resource_name::ResourceName;
use crate::core::document_file::saved_paths::SavedPaths;

const MAX_DOCUMENT_BYTES: u64 = 256 * 1024 * 1024;

/// A document read from its file with the manifest saved beside it, and each resource of its
/// archive it names that was not unpacked.
#[derive(Debug)]
pub(crate) struct LoadedFile {
    pub(crate) document: ReadDocument,
    pub(crate) manifest: Manifest,
    pub(crate) refused: Vec<RefusedEntry>,
    /// The file it was read from.
    pub(crate) on_disk: OnDisk,
}

/// Where a save writes, and how.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SaveTarget<'a> {
    pub(crate) path: &'a Path,
    pub(crate) format: DocumentFormat,
    pub(crate) paths: SavedPaths,
    pub(crate) replace: Replace,
}

impl<'a> SaveTarget<'a> {
    /// A file of its own at `path`: the form its extension names, its paths relative, in place of
    /// anything.
    pub(crate) fn new(path: &'a Path) -> Result<Self, DocumentSaveError> {
        let format =
            DocumentFormat::of_path(path).ok_or_else(|| SaveCause::InvalidExtension.at(path))?;
        Ok(Self {
            path,
            format,
            paths: SavedPaths::Relative,
            replace: Replace::Any,
        })
    }

    /// The file `on_disk` states, in the form it has, its paths relative, while it is still that
    /// version.
    pub(crate) fn in_place(on_disk: &'a OnDisk) -> Self {
        Self {
            path: &on_disk.path,
            format: on_disk.format,
            paths: SavedPaths::Relative,
            replace: on_disk.stamp.map_or(Replace::Any, Replace::Unchanged),
        }
    }
}

/// What a save may put its file in place of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Replace {
    /// Whatever is there, as the person or the caller chose the place.
    Any,
    /// This version alone, or nothing at all.
    Unchanged(FileStamp),
}

/// What a save did not carry, and the file it left.
#[derive(Debug)]
pub(crate) struct SaveReport {
    /// Each bundled file the document names that no archive and no folder holds.
    pub(crate) missing: Vec<ResourceName>,
    pub(crate) on_disk: OnDisk,
}

impl SaveReport {
    /// What the status line says of the files a save, `done`, could not carry; `None` with none.
    pub(crate) fn missing_line(&self, done: &str) -> Option<String> {
        let first = self.missing.first()?.file();
        Some(match self.missing.len() {
            1 => format!("{done}; 1 bundled file is missing: {first}"),
            count => format!("{done}; {count} bundled files are missing, {first} the first"),
        })
    }
}

/// What a file holds, as a save writes it.
#[derive(Clone, Copy, Debug, Serialize)]
struct FileRef<'a> {
    document: &'a Document,
    manifest: &'a Manifest,
}

/// What a file holds, as a load reads it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileOwned {
    document: ReadDocument,
    manifest: Manifest,
}

/// Read the document at `path` whole, the files an archive bundles unpacked beside it. What it holds
/// is made consistent by [`ReadDocument::reconciled`], which the caller runs against its library.
pub(crate) fn load(path: &Path) -> Result<LoadedFile, DocumentLoadError> {
    decode(path)?.into_loaded(&JobProgress::default())
}

impl DecodedFile {
    /// Whether [`Self::into_loaded`] has a bundled file to write, which can take as long as the disk
    /// does.
    pub(crate) fn needs_unpack(&self) -> bool {
        self.archive.as_ref().is_some_and(|archive| {
            resources::needs_unpack(archive, &self.on_disk.path, &self.file.document.document)
        })
    }

    /// The document of the file: the resources of an archive it names unpacked beside it,
    /// as `progress` follows and can cancel, and each path it holds absolute against its folder.
    pub(crate) fn into_loaded(
        self,
        progress: &JobProgress,
    ) -> Result<LoadedFile, DocumentLoadError> {
        let Self {
            file: FileOwned {
                mut document,
                manifest,
            },
            archive,
            on_disk,
        } = self;
        let path = &*on_disk.path;
        let ReadDocument { document: read, .. } = &mut document;
        let untouched = UntouchedDigests::of(read);
        let refused = match archive {
            Some(mut archive) => resources::unpack(&mut archive, path, read, progress)
                .map_err(|cause| cause.at(path))?,
            None => Vec::new(),
        };
        saved_paths::resolve(read, path).map_err(|cause| cause.at(path))?;
        untouched.settle(read);
        Ok(LoadedFile {
            document,
            manifest,
            refused,
            on_disk,
        })
    }
}

/// Give `document` the paths a load of its save to `path` as `format` holds: relative in the file,
/// and each bundled file where that load unpacks it. No file is read or written.
pub(crate) fn read_back(
    document: &mut Document,
    path: &Path,
    format: DocumentFormat,
) -> Result<(), DocumentLoadError> {
    if format == DocumentFormat::ZippedRon {
        resources::relocate(document, path);
    }
    SavedPaths::Relative.apply(document, path, format);
    saved_paths::resolve(document, path).map_err(|cause| cause.at(path))
}

/// `path` as memory holds a document's: absolute, its folder resolved by the file system where it
/// goes through `..`, or a file picked in that folder would lie outside it by name. A link with no
/// `..` stays as the person typed it.
pub(crate) fn absolute_path(path: &Path) -> io::Result<PathBuf> {
    let absolute = path::absolute(path)?;
    let climbs = absolute
        .components()
        .any(|part| part == Component::ParentDir);
    match (absolute.parent(), absolute.file_name()) {
        (Some(folder), Some(name)) if climbs => Ok(fs::canonicalize(folder)?.join(name)),
        _ => Ok(absolute),
    }
}

/// The folder `<file name><suffix>` beside the document at `path`, where what goes with the
/// document and not in it lies: two documents of one folder, or a plain one and an archive of one
/// stem, have one each.
pub(crate) fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .expect("a document's path names a file")
        .to_owned();
    name.push(suffix);
    path.with_file_name(name)
}

/// The folder a document's nodes keep their outputs in on disk, `<file name>-cache` beside it, so
/// it goes with the project's folder. A Save As carries none along: each place fills its own.
pub(crate) fn cache_folder(document: &Path) -> PathBuf {
    beside(document, "-cache")
}

/// What a file holds, and the archive that held it, which a plain text file is not.
#[derive(Debug)]
pub(crate) struct DecodedFile {
    file: FileOwned,
    archive: Option<ZipArchive<File>>,
    /// The file, its stamp read before its first byte.
    on_disk: OnDisk,
}

/// Read the text of the file at `path`, in either format; the files an archive bundles stay in it.
pub(crate) fn decode(path: &Path) -> Result<DecodedFile, DocumentLoadError> {
    decode_file(path).map_err(|cause| cause.at(path))
}

fn decode_file(path: &Path) -> Result<DecodedFile, LoadCause> {
    if DocumentFormat::of_path(path).is_none() {
        return Err(LoadCause::InvalidExtension);
    }
    let mut file = fs::open(path).map_err(LoadCause::Open)?;
    let stamp = FileStamp::of(&file.metadata().map_err(LoadCause::Read)?);
    let mut signature = Vec::new();
    (&mut file)
        .take(2)
        .read_to_end(&mut signature)
        .map_err(LoadCause::Read)?;
    file.rewind().map_err(LoadCause::Read)?;
    // An archive is read where it lies, as its bundled files may exceed the document limit; plain
    // text is read whole.
    let format = DocumentFormat::of(&signature);
    let (ron, archive) = match format {
        DocumentFormat::Ron => (read_text(file)?, None),
        DocumentFormat::ZippedRon => {
            let mut archive = ZipArchive::new(file).map_err(LoadCause::InvalidArchive)?;
            (document_format::unzip(&mut archive)?, Some(archive))
        }
    };
    Ok(DecodedFile {
        file: decode_text(&ron)?,
        archive,
        on_disk: OnDisk {
            path: path.to_path_buf(),
            stamp,
            format,
        },
    })
}

/// The whole text of `file`, within the document limit.
pub(crate) fn read_text(file: File) -> Result<Vec<u8>, LoadCause> {
    read_within(file, MAX_DOCUMENT_BYTES)
}

/// All `reader` gives of a document, `limit` bytes at most. It is grown as it reads, and one byte
/// past the limit tells a document over it from one at it: a size a file system or an archive
/// stated before the read is its word, which a reserve would trust with the whole limit.
fn read_within(reader: impl Read, limit: u64) -> Result<Vec<u8>, LoadCause> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(LoadCause::Read)?;
    let size = bytes.len() as u64;
    if size > limit {
        return Err(LoadCause::DocumentTooLarge { size });
    }
    Ok(bytes)
}

/// What `text`, a file's, holds.
pub(crate) fn decode_text<T: DeserializeOwned>(text: &[u8]) -> Result<T, LoadCause> {
    SerdeFormat::Ron
        .deserialize(text)
        .map_err(|source| LoadCause::Deserialize(Box::new(source)))
}

/// `value` as the text a file holds, within the document limit.
pub(crate) fn encode_text(value: &impl Serialize) -> Result<Vec<u8>, SaveCause> {
    let text = SerdeFormat::Ron.serialize(value)?;
    let size = text.len() as u64;
    if !fits(size) {
        return Err(SaveCause::DocumentTooLarge { size });
    }
    Ok(text)
}

/// Write `document` as `target` says, with the manifest `library` gives its funcs. An archive
/// bundles each unpacked file the document names.
pub(crate) fn save(
    document: &Document,
    library: &Library,
    target: SaveTarget<'_>,
) -> Result<SaveReport, DocumentSaveError> {
    let manifest = document.graphs.manifest(library);
    write(
        FileRef {
            document,
            manifest: &manifest,
        },
        target,
        &BTreeSet::new(),
        &JobProgress::default(),
    )
}

/// [`save`] to a file of its own at `path` with the manifest the caller derived, bundling each file
/// of `extra` too: what an export picked to carry. Only an archive bundles.
pub(crate) fn save_bundling(
    document: &Document,
    manifest: &Manifest,
    path: &Path,
    extra: &BTreeSet<String>,
    progress: &JobProgress,
) -> Result<SaveReport, DocumentSaveError> {
    write(
        FileRef { document, manifest },
        SaveTarget::new(path)?,
        extra,
        progress,
    )
}

fn write(
    file: FileRef<'_>,
    target: SaveTarget<'_>,
    extra: &BTreeSet<String>,
    progress: &JobProgress,
) -> Result<SaveReport, DocumentSaveError> {
    debug_assert!(
        file.document.validate().is_ok(),
        "a saved document is consistent: {:?}",
        file.document.validate()
    );
    let missing = publish(file, target, extra, progress).map_err(|cause| cause.at(target.path))?;
    Ok(SaveReport {
        missing,
        on_disk: OnDisk {
            path: target.path.to_path_buf(),
            // Off the published file, as a network mount can state another time once it is closed.
            stamp: fs::metadata(target.path)
                .ok()
                .and_then(|metadata| FileStamp::of(&metadata)),
            format: target.format,
        },
    })
}

/// Put `file` where `target` says, whole or not at all; each bundled file it names that is nowhere.
fn publish(
    file: FileRef<'_>,
    target: SaveTarget<'_>,
    extra: &BTreeSet<String>,
    progress: &JobProgress,
) -> Result<Vec<ResourceName>, SaveCause> {
    let FileRef { document, manifest } = file;
    let SaveTarget {
        path,
        format,
        paths,
        replace,
    } = target;
    let Bundle {
        document: mut saved,
        files,
        missing,
    } = match format {
        DocumentFormat::ZippedRon => bundle(document, path, extra)?,
        DocumentFormat::Ron if extra.is_empty() => Bundle {
            document: document.clone(),
            files: BundledFiles::default(),
            missing: Vec::new(),
        },
        DocumentFormat::Ron => return Err(SaveCause::BundleInPlainText),
    };
    paths.apply(&mut saved, path, format);
    UntouchedDigests::of(document).settle(&mut saved);
    let encoded = encode_text(&FileRef {
        document: &saved,
        manifest,
    })?;
    let mut file = AtomicFile::new(path, PublicationMode::Durable)?;
    format.write(&mut file, &encoded, files, progress)?;
    let sealed = file.seal()?;
    // Last, as an archive can take long to write and to sync.
    check_replaced(path, replace)?;
    sealed.replace()?;
    Ok(missing)
}

fn check_replaced(path: &Path, replace: Replace) -> Result<(), SaveCause> {
    let Replace::Unchanged(stamp) = replace else {
        return Ok(());
    };
    match fs::metadata(path) {
        Ok(metadata) if FileStamp::of(&metadata) == Some(stamp) => Ok(()),
        Ok(_) => Err(SaveCause::ChangedOnDisk),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Whether a `size`-byte document is within the limit, the one predicate a load and a save both
/// hold a document to.
const fn fits(size: u64) -> bool {
    size <= MAX_DOCUMENT_BYTES
}

/// The relative paths the document at `path` holds that climb out of its folder.
pub(crate) fn paths_leaving_folder(path: &Path) -> Result<Vec<String>, DocumentLoadError> {
    Ok(saved_paths::leaving_folder(
        &decode(path)?.file.document.document,
    ))
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::path::Path;

    use scenarium::Library;

    use crate::core::document::Document;
    use crate::core::document_file;
    use crate::core::document_file::{SaveReport, SaveTarget};

    /// Save `document` to `path`, its paths relative and over whatever is there; what the save
    /// reports.
    pub(crate) fn save(document: &Document, library: &Library, path: &Path) -> SaveReport {
        document_file::save(document, library, SaveTarget::new(path).unwrap()).unwrap()
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::path::Path;

    use crate::core::document::Document;

    /// Write `document` to `path` as it is, unchecked, with an empty manifest: a file holding
    /// what no save writes, as a relative path that climbs out of its folder.
    pub(crate) fn write_unchecked(document: &Document, path: &Path) {
        use common::{SerdeFormat, fs};
        use scenarium::Manifest;

        use crate::core::document_file::FileRef;

        let file = FileRef {
            document,
            manifest: &Manifest::default(),
        };
        fs::write(path, SerdeFormat::Ron.serialize(&file).unwrap()).unwrap();
    }
}

#[cfg(test)]
mod tests;
