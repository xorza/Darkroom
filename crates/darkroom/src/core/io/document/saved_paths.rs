//! [`SavedPaths`]: how a document file holds the paths its path inputs name. In memory no path
//! needs a folder; the file holds a path inside the document's folder relative to it, so the folder
//! moves or is copied whole and its files go with it. `crates/darkroom/AGENTS.md`, "Paths are
//! absolute in memory and relative inside the document's folder in the file", holds the decision.

use std::path::{self, Component, Path, PathBuf};

use scenarium::PathForm;

use crate::core::document::Document;
use crate::core::io::document::document_format::DocumentFormat;
use crate::core::io::document::error::DocumentLoadError;
use crate::core::io::document::resources::resource_name::ResourceName;

/// How a save writes a path that lies inside the document's folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SavedPaths {
    /// Relative to the folder, with `/` between its parts on every system.
    Relative,
    /// As the document holds it.
    Absolute,
}

impl SavedPaths {
    /// Turn the paths of `document` into those a save to `path` as `format` writes.
    pub(super) fn apply(self, document: &mut Document, path: &Path, format: DocumentFormat) {
        if self == Self::Relative {
            let folder = folder(path);
            document.map_paths(|value| relative_to(value, &folder, format));
        }
    }
}

/// Make each relative path `document` holds absolute, against the folder of `path`, the file it
/// was read from. A path of another system stays as it is: a join would rewrite it, as
/// `PathBuf::push` keeps a drive and drops the rest for `/data/a.fit` on Windows.
pub(super) fn resolve(document: &mut Document, path: &Path) -> Result<(), DocumentLoadError> {
    let folder = folder(path);
    let Some(base) = folder.to_str() else {
        if any_path(document, |value| needs_folder(value).then_some(())) {
            return Err(DocumentLoadError::NonUnicodeFolder {
                path: path.to_path_buf(),
            });
        }
        return Ok(());
    };
    debug_assert!(!base.is_empty(), "an absolute folder");
    document.map_paths(|value| {
        if !needs_folder(value) {
            return None;
        }
        // Part by part, so the separators are the system's own: `inputs/a.tiff` read on Windows
        // is `C:\p\inputs\a.tiff`, the path a pick there gives, not `C:\p\inputs/a.tiff`.
        let mut joined = folder.clone();
        for part in Path::new(value).components() {
            if part != Component::CurDir {
                joined.push(part);
            }
        }
        Some(
            joined
                .into_os_string()
                .into_string()
                .expect("a Unicode folder joined with a Unicode path"),
        )
    });
    Ok(())
}

/// The folder a document at `path` lies in, absolute: a relative path is taken against the
/// working directory, as opening it does.
fn folder(path: &Path) -> PathBuf {
    let folder = path.parent().unwrap_or(path);
    path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf())
}

fn needs_folder(value: &str) -> bool {
    PathForm::of(value) == PathForm::Relative
}

/// `value` relative to `folder` when it lies inside it; `.` for the folder itself. A path that
/// reaches its place through `..` stays absolute: a relative form would hold the `..`, and only the
/// file system says where `..` leads past a link, so it is not folded away. So does one whose
/// relative form a load would read as something else: `C:/x.fits`, a file in a folder that Unix
/// lets be called `C:`, or, in an archive, what names one of its entries. Refused: bundling a file
/// by such a name, which trusts a digest no one checked.
fn relative_to(value: &str, folder: &Path, format: DocumentFormat) -> Option<String> {
    if PathForm::of(value) != PathForm::Absolute {
        return None;
    }
    let inner = Path::new(value).strip_prefix(folder).ok()?;
    if inner.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    let parts: Vec<&str> = inner
        .components()
        .map(|part| {
            part.as_os_str()
                .to_str()
                .expect("a part of a Unicode path is Unicode")
        })
        .collect();
    if parts.is_empty() {
        return Some(".".to_string());
    }
    let joined = parts.join("/");
    let reads_back = PathForm::of(&joined) == PathForm::Relative
        && !(format == DocumentFormat::ZippedRon && ResourceName::parse(&joined).is_some());
    reads_back.then_some(joined)
}

fn any_path<T>(document: &Document, mut map: impl FnMut(&str) -> Option<T>) -> bool {
    let mut any = false;
    document.for_each_path(|_, value| any |= map(value).is_some());
    any
}

/// The relative paths of `document` that climb out of the folder they are relative to, as
/// `../x.tiff` does: a copy of the folder alone would point them at other files. Sorted, each
/// once, as the order of node ids is no order a reader follows.
pub(crate) fn leaving_folder(document: &Document) -> Vec<String> {
    let mut leaving = Vec::new();
    document.for_each_path(|_, value| {
        if needs_folder(value) && climbs_out(value) {
            leaving.push(value.to_string());
        }
    });
    leaving.sort_unstable();
    leaving.dedup();
    leaving
}

/// Whether the relative `value`, read part by part, ever names a folder above its start.
fn climbs_out(value: &str) -> bool {
    let mut depth = 0_i32;
    for part in Path::new(value).components() {
        match part {
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
        if depth < 0 {
            return true;
        }
    }
    false
}
