//! Per-document on-disk cache location. A node with a disk-backed `CacheMode` persists its output
//! to a blob store rooted beside the document file, so the cache travels with the project. An
//! unsaved document has no path and stays memory-only until first save.

use std::path::{Path, PathBuf};

use crate::core::io::document::document_format::DocumentFormat;

/// The cache directory for a document: `<stem>.<extension>-cache/` beside the document file, the
/// extension in its lower case (`proj/scene.darkroom` → `proj/scene.darkroom-cache/`,
/// `proj/scene.darkroomz` → `proj/scene.darkroomz-cache/`), so two projects in one folder keep
/// separate stores. Save-As or moving the project does not carry the cache along; each location
/// refills its own lazily.
pub(crate) fn root(document_path: &Path) -> PathBuf {
    let format = DocumentFormat::of_path(document_path)
        .expect("a document's path carries a project extension");
    let stem = document_path.file_stem().unwrap_or_default();
    let mut name = stem.to_os_string();
    name.push(".");
    name.push(format.extension());
    name.push("-cache");
    document_path.with_file_name(name)
}

#[cfg(test)]
mod tests;
