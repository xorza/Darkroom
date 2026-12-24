//! [`FileStamp`]: which version of a document's file a session has seen.

use std::fs::Metadata;

use common::FileIdentity;
use serde::{Deserialize, Serialize};

/// A file's length and modification time, which a save compares with the file it would replace. VS
/// Code compares the same two
/// ([`etag`](https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/common/files.ts)).
/// Cost: a replacement of equal length and time goes unseen. Refused: the whole [`FileIdentity`],
/// whose change time moves with a tag or a permission, and whose file id some network mounts give
/// anew, so each would ask for nothing; the content's hash, a read of the whole file at each save.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileStamp {
    len: u64,
    mtime_ns: i128,
}

impl FileStamp {
    /// `None` where the system states no modification time.
    pub(super) fn of(metadata: &Metadata) -> Option<Self> {
        let FileIdentity { len, mtime_ns, .. } = FileIdentity::from_metadata(metadata).ok()?;
        Some(Self { len, mtime_ns })
    }
}
