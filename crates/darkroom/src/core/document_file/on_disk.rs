//! [`OnDisk`]: where a document's file is, its form, and the version of it a session has seen.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::core::document_file::document_format::DocumentFormat;
use crate::core::document_file::file_stamp::FileStamp;

/// The file a document was read from or written to, as that read or write left it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OnDisk {
    pub(crate) path: PathBuf,
    /// `None` where the system states no time, and a save then asks nothing.
    pub(crate) stamp: Option<FileStamp>,
    /// The form the file has, whatever its extension names, which a save in place keeps.
    pub(crate) format: DocumentFormat,
}
