//! Why a document file could not be loaded or saved: the file, and the cause, which the code that
//! meets it knows without the file's path.

use std::io;
use std::path::{Path, PathBuf};

use common::{DeserializeError, SerializeError};
use zip::result::ZipError;

use crate::core::document_file::MAX_DOCUMENT_BYTES;
use crate::core::document_file::document_format::{
    DOCUMENT_ENTRY, RON_EXTENSION, ZIPPED_EXTENSION,
};
use crate::core::document_file::resources::MAX_RESOURCE_BYTES;

/// The file at `path` did not load.
#[derive(Debug, thiserror::Error)]
#[error("{path}", path = .path.display())]
pub(crate) struct DocumentLoadError {
    pub(crate) path: PathBuf,
    #[source]
    pub(crate) cause: LoadCause,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum LoadCause {
    #[error("the open was cancelled")]
    Cancelled,
    #[error("a document has the .{RON_EXTENSION} or .{ZIPPED_EXTENSION} extension")]
    InvalidExtension,
    #[error("it holds paths relative to its folder, whose name is not valid Unicode")]
    NonUnicodeFolder,
    #[error(transparent)]
    Open(io::Error),
    #[error("not a valid Darkroom archive")]
    InvalidArchive(#[source] ZipError),
    #[error("failed to inspect the archive")]
    InspectArchive(#[source] ZipError),
    #[error("the archive has overlapping ZIP entries")]
    OverlappingEntries,
    #[error("the archive has two ZIP entries of one name")]
    DuplicateEntries,
    #[error("the archive has no {DOCUMENT_ENTRY}")]
    NoDocumentEntry,
    #[error("failed to open {DOCUMENT_ENTRY} in the archive")]
    OpenDocumentEntry(#[source] ZipError),
    #[error("{DOCUMENT_ENTRY} in the archive is not a file")]
    NonFileDocumentEntry,
    #[error(
        "the document is {size} bytes, over the {max_mib} MiB size limit",
        max_mib = MAX_DOCUMENT_BYTES / (1024 * 1024)
    )]
    DocumentTooLarge { size: u64 },
    #[error("failed to read it")]
    Read(#[source] io::Error),
    /// Boxed: a spanned RON error is large, and every `load` would pay for it in its `Result`.
    #[error("not a valid Darkroom document")]
    Deserialize(#[source] Box<DeserializeError>),
}

/// The document was not saved to `path`.
#[derive(Debug, thiserror::Error)]
#[error("{path}", path = .path.display())]
pub(crate) struct DocumentSaveError {
    pub(crate) path: PathBuf,
    #[source]
    pub(crate) cause: SaveCause,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SaveCause {
    #[error("a document has the .{RON_EXTENSION} or .{ZIPPED_EXTENSION} extension")]
    InvalidExtension,
    #[error("failed to serialize the document")]
    Serialize(#[from] SerializeError),
    #[error(
        "the document is {size} bytes, over the {max_mib} MiB size limit",
        max_mib = MAX_DOCUMENT_BYTES / (1024 * 1024)
    )]
    DocumentTooLarge { size: u64 },
    #[error(transparent)]
    Write(#[from] io::Error),
    #[error("failed to write the archive")]
    Archive(#[from] ZipError),
    /// A file to bundle into the archive that cannot be read.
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
    #[error("the file changed on disk since it was opened")]
    ChangedOnDisk,
    /// Files to bundle with a document saved as plain text, which holds none.
    #[error("plain text holds no bundled files; save it as .{ZIPPED_EXTENSION}")]
    BundleInPlainText,
}

impl LoadCause {
    /// This cause, met in the file at `path`.
    pub(crate) fn at(self, path: &Path) -> DocumentLoadError {
        DocumentLoadError {
            path: path.to_path_buf(),
            cause: self,
        }
    }
}

impl SaveCause {
    /// This cause, met in the save to `path`.
    pub(crate) fn at(self, path: &Path) -> DocumentSaveError {
        DocumentSaveError {
            path: path.to_path_buf(),
            cause: self,
        }
    }
}
