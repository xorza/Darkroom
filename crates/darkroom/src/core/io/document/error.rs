//! Why a document file could not be loaded or saved.

use std::io;
use std::path::PathBuf;

use common::{DeserializeError, SerializeError};
use zip::result::ZipError;

use crate::core::io::document::MAX_DOCUMENT_BYTES;
use crate::core::io::document::document_format::{DOCUMENT_ENTRY, RON_EXTENSION, ZIPPED_EXTENSION};
use crate::core::io::document::resources::MAX_RESOURCE_BYTES;

#[derive(Debug, thiserror::Error)]
pub(crate) enum DocumentLoadError {
    #[error("the open was cancelled")]
    Cancelled,
    #[error(
        "{path} must use the .{RON_EXTENSION} or .{ZIPPED_EXTENSION} extension",
        path = .path.display()
    )]
    InvalidExtension { path: PathBuf },
    #[error(
        "{path} holds paths relative to its folder, whose name is not valid Unicode",
        path = .path.display()
    )]
    NonUnicodeFolder { path: PathBuf },
    #[error("{path}", path = .path.display())]
    Open {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{path} is not a valid Darkroom archive", path = .path.display())]
    InvalidArchive {
        path: PathBuf,
        #[source]
        source: ZipError,
    },
    #[error("failed to inspect {path}", path = .path.display())]
    InspectArchive {
        path: PathBuf,
        #[source]
        source: ZipError,
    },
    #[error("{path} contains overlapping ZIP entries", path = .path.display())]
    OverlappingEntries { path: PathBuf },
    #[error("{path} contains two ZIP entries of one name", path = .path.display())]
    DuplicateEntries { path: PathBuf },
    #[error("{path} contains no {DOCUMENT_ENTRY}", path = .path.display())]
    NoDocumentEntry { path: PathBuf },
    #[error("failed to open {DOCUMENT_ENTRY} in {path}", path = .path.display())]
    OpenDocumentEntry {
        path: PathBuf,
        #[source]
        source: ZipError,
    },
    #[error("{path} contains a non-file {DOCUMENT_ENTRY} entry", path = .path.display())]
    NonFileDocumentEntry { path: PathBuf },
    #[error(
        "the document in {path} is {size} bytes, over the {max_mib} MiB size limit",
        path = .path.display(),
        max_mib = MAX_DOCUMENT_BYTES / (1024 * 1024)
    )]
    DocumentTooLarge { path: PathBuf, size: u64 },
    #[error("failed to read {path}", path = .path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{path} is not a valid Darkroom document", path = .path.display())]
    Deserialize {
        path: PathBuf,
        /// Boxed: a spanned RON error is large, and every `load` would pay for it in its `Result`.
        #[source]
        source: Box<DeserializeError>,
    },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DocumentSaveError {
    #[error(
        "{path} must use the .{RON_EXTENSION} or .{ZIPPED_EXTENSION} extension",
        path = .path.display()
    )]
    InvalidExtension { path: PathBuf },
    #[error("failed to serialize the document for {path}", path = .path.display())]
    Serialize {
        path: PathBuf,
        #[source]
        source: SerializeError,
    },
    #[error(
        "the document for {path} is {size} bytes, over the {max_mib} MiB size limit",
        path = .path.display(),
        max_mib = MAX_DOCUMENT_BYTES / (1024 * 1024)
    )]
    DocumentTooLarge { path: PathBuf, size: u64 },
    #[error("{path}", path = .path.display())]
    Publish {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("failed to write the archive {path}", path = .path.display())]
    Archive {
        path: PathBuf,
        #[source]
        source: ZipError,
    },
    /// A file a save bundles into its archive that cannot be read.
    #[error("could not read {path} to bundle it", path = .path.display())]
    Resource {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{path} holds {size} bytes, over the {MAX_RESOURCE_BYTES} byte limit", path = .path.display())]
    ResourceTooLarge { path: PathBuf, size: u64 },
    #[error("{path} no longer holds the content it was bundled as", path = .path.display())]
    ResourceChanged { path: PathBuf },
    /// The file is not the one the document was read from or last saved to.
    #[error("{path} changed on disk since it was opened", path = .path.display())]
    ChangedOnDisk { path: PathBuf },
    /// Files to bundle with a document saved as plain text, which holds none.
    #[error("{path} is plain text and holds no bundled files; save it as .{ZIPPED_EXTENSION}", path = .path.display())]
    BundleInPlainText { path: PathBuf },
}

/// Why writing a document's bytes into its file failed, before the save names the file.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DocumentWriteError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Archive(#[from] ZipError),
    /// A file the archive bundles that cannot be read.
    #[error("could not read {path} to bundle it", path = .path.display())]
    Resource {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{path} no longer holds the content it was bundled as", path = .path.display())]
    ResourceChanged { path: PathBuf },
    #[error("the file changed on disk since it was opened")]
    ChangedOnDisk,
}
