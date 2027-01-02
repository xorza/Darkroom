//! [`RecoveryFile`]: the unsaved work of an open document as a recovery copy holds it.

use scenarium::Manifest;
use serde::{Deserialize, Serialize};

use crate::core::document_file::on_disk::OnDisk;

/// What a recovery copy holds of an open document, which is a `Document` to write and a
/// `ReadDocument` read back.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryFile<D> {
    /// So the first save after a restore still asks before it writes over another version; `None`
    /// too for a path that is not Unicode, which the text cannot hold.
    pub(crate) on_disk: Option<OnDisk>,
    pub(crate) manifest: Manifest,
    /// Its paths absolute, as memory holds them.
    pub(crate) document: D,
}
