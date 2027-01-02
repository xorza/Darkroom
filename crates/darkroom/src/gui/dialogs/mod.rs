//! [`Dialogs`]: the file pickers `App` asks for paths through: the answers a driver queued, then
//! native ones (rfd) in the window. A cancelled or failed pick returns `None` rather than crashing.
//! Each starts where what it asks about lies: beside the document, or at the file it stands for.
//! Project byte⇄type plumbing lives in `crate::core::document_file`.

pub(crate) mod dialog_start;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::fs;

use crate::core::document_file;
use crate::core::document_file::document_format::DocumentFormat;
use crate::gui::dialogs::dialog_start::DialogStart;

/// Where `App`'s path picks are answered: the answers a driver queued, one per ask in order, then
/// the fallback. A queued answer of the other shape reads as a cancel and logs an error, which the
/// driver reports. `crates/darkroom/AGENTS.md`, "The editor harness", "A dialog takes a queued
/// answer, else asks the person".
#[derive(Debug)]
pub(crate) struct Dialogs {
    queued: VecDeque<DialogAnswer>,
    fallback: DialogFallback,
    /// Where the last ask started.
    #[cfg(test)]
    pub(crate) last_start: Option<DialogStart>,
}

/// One scripted answer to a file dialog, taken by the next dialog the app opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogAnswer {
    /// One path, for every ask but the multi-file pick.
    Path(PathBuf),
    /// The multi-file pick's paths.
    Paths(Vec<PathBuf>),
    /// The user closed the dialog.
    Cancel,
}

#[derive(Debug)]
pub(crate) enum DialogFallback {
    /// The platform's file dialogs, which block until the person answers, with the flag raised.
    Native(NativeDialogFlag),
    /// A cancel, and an error for the driver to report: a session no one can see must not block
    /// on a dialog.
    Refuse,
}

/// Raised while a native dialog is open, which blocks the main thread until the person answers:
/// a driver on another thread reads it to say why the editor does not answer.
#[derive(Clone, Debug, Default)]
pub(crate) struct NativeDialogFlag(Arc<AtomicBool>);

/// Lowers the flag when dropped, so a dialog that panics does not leave it raised.
#[derive(Debug)]
struct RaisedFlag<'a>(&'a AtomicBool);

impl NativeDialogFlag {
    pub(crate) fn is_raised(&self) -> bool {
        // Relaxed: the flag publishes no other data, and a reader acts on its value alone.
        self.0.load(Ordering::Relaxed)
    }

    fn raise(&self) -> RaisedFlag<'_> {
        self.0.store(true, Ordering::Relaxed);
        RaisedFlag(&self.0)
    }
}

impl Drop for RaisedFlag<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileType<'a> {
    label: &'a str,
    extension: &'a str,
}

/// A kind of file a save names: the file types its dialog offers, of which the first is the one
/// a typed name without any of their extensions takes, as the native dialogs add none. A kind
/// of several forms offers each as a type, as Inkscape offers SVG and compressed SVG: rfd reports
/// the path alone, not the filter picked, so the extension is what carries the choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SavedFile<'a> {
    types: &'a [FileType<'a>],
}

const PLAIN_PROJECT: FileType<'static> = FileType {
    label: "Darkroom project",
    extension: DocumentFormat::Ron.extension(),
};

const COMPRESSED_PROJECT: FileType<'static> = FileType {
    label: "Compressed Darkroom project",
    extension: DocumentFormat::ZippedRon.extension(),
};

/// Every extension the app itself writes.
const WRITTEN: [&str; 3] = [
    DocumentFormat::Ron.extension(),
    DocumentFormat::ZippedRon.extension(),
    PNG_EXTENSION,
];

const PNG_EXTENSION: &str = "png";

impl<'a> SavedFile<'a> {
    /// A project, `format`'s type first: the dialog opens on it and a bare name takes it, so a
    /// Save As of a compressed project stays compressed unless the person picks otherwise.
    pub(crate) const fn project(format: DocumentFormat) -> Self {
        match format {
            DocumentFormat::Ron => Self {
                types: &[PLAIN_PROJECT, COMPRESSED_PROJECT],
            },
            DocumentFormat::ZippedRon => Self {
                types: &[COMPRESSED_PROJECT, PLAIN_PROJECT],
            },
        }
    }

    /// A compressed project alone: what an export that bundles files writes, as plain text holds
    /// none.
    pub(crate) const ARCHIVE: Self = Self {
        types: &[COMPRESSED_PROJECT],
    };

    pub(crate) const PNG: Self = Self {
        types: &[FileType {
            label: "PNG image",
            extension: PNG_EXTENSION,
        }],
    };

    /// `stem` with the extension of the first type.
    pub(crate) fn file_name(self, stem: &str) -> String {
        format!("{stem}.{}", self.default_type().extension)
    }

    /// The type a name without any of this kind's extensions takes.
    const fn default_type(self) -> FileType<'a> {
        self.types[0]
    }

    /// `path` with one of this kind's extensions: one it ends in, without regard to case, kept as
    /// typed; else the first type's, in place of another the app writes, and after any other name,
    /// whose dot is the person's, as in "M31 2.5h". Blender replaces a known image extension alone
    /// too, as removing any other "may remove part of the user defined name"
    /// ([`do_ensure_image_extension`](https://github.com/blender/blender/blob/main/source/blender/blenkernel/intern/image_format.cc)).
    fn extended(self, mut path: PathBuf) -> PathBuf {
        let Some(name) = path.file_name() else {
            return path;
        };
        let ends_in = |extension: &str| {
            let name = name.as_encoded_bytes();
            name.len()
                .checked_sub(extension.len() + 1)
                .filter(|&stem_len| stem_len > 0)
                .is_some_and(|stem_len| {
                    let (dot, tail) = name[stem_len..].split_at(1);
                    dot == b"." && tail.eq_ignore_ascii_case(extension.as_bytes())
                })
        };
        if self.types.iter().any(|kind| ends_in(kind.extension)) {
            return path;
        }
        let extension = self.default_type().extension;
        if ends_in("") || WRITTEN.into_iter().any(ends_in) {
            path.set_extension(extension);
        } else {
            let mut name = name.to_os_string();
            name.push(".");
            name.push(extension);
            path.set_file_name(name);
        }
        path
    }

    /// The file a save to `picked` would replace without the dialog having asked about it: the
    /// extended name, when it differs from the picked one and exists.
    fn unconfirmed_target(self, picked: &Path) -> Option<PathBuf> {
        let target = self.extended(picked.to_path_buf());
        (target != picked && fs::exists(&target)).then_some(target)
    }
}

impl Dialogs {
    pub(crate) const fn new(fallback: DialogFallback) -> Self {
        Self {
            queued: VecDeque::new(),
            fallback,
            #[cfg(test)]
            last_start: None,
        }
    }

    pub(crate) fn queue(&mut self, answer: DialogAnswer) {
        self.queued.push_back(answer);
    }

    /// Drop the answers no dialog took; how many there were. One left queued would answer a later
    /// dialog, the person's own included, with no prompt before a save over its path.
    pub(crate) fn drop_unanswered(&mut self) -> usize {
        let count = self.queued.len();
        self.queued.clear();
        count
    }

    /// A project file to open.
    pub(crate) fn project_open_path(&mut self, start: &DialogStart) -> Option<PathBuf> {
        self.path("open a project", start, pick_project_open_path)
    }

    /// Where to save a file of `kind`; the extension is added.
    pub(crate) fn save_path(
        &mut self,
        kind: SavedFile<'_>,
        start: &DialogStart,
    ) -> Option<PathBuf> {
        let ask = format!("save a {}", kind.default_type().label);
        self.save_as(&ask, kind, start)
    }

    /// One existing file with one of `extensions`, or any file for none.
    pub(crate) fn existing_file(
        &mut self,
        extensions: &[&str],
        start: &DialogStart,
    ) -> Option<PathBuf> {
        self.path("pick a file", start, |start| {
            filtered_file_dialog(extensions, start).pick_file()
        })
    }

    /// Existing files with one of `extensions`, sorted, each once, at least one.
    pub(crate) fn existing_files(
        &mut self,
        extensions: &[&str],
        start: &DialogStart,
    ) -> Option<Vec<PathBuf>> {
        let queued = |ask: &str, answer| match answer {
            DialogAnswer::Paths(paths) => Some(paths.into_iter().map(absolute).collect()),
            DialogAnswer::Cancel => None,
            DialogAnswer::Path(_) => unanswered(ask, Some(&answer)),
        };
        let picked = self.answer("pick files", start, queued, |start| {
            filtered_file_dialog(extensions, start).pick_files()
        })?;
        normalize_file_selection(picked)
    }

    /// A file to create, with one of `extensions`. With exactly one, a name without it gets it
    /// and an existing extended name is confirmed, as a save's is; with several no one of them is
    /// the name's, so the name stays as typed.
    pub(crate) fn new_file(&mut self, extensions: &[&str], start: &DialogStart) -> Option<PathBuf> {
        const ASK: &str = "name a new file";
        match extensions {
            [extension] => {
                let label = "Files";
                let types = &[FileType { label, extension }];
                self.save_as(ASK, SavedFile { types }, start)
            }
            _ => self.path(ASK, start, |start| {
                named(filtered_file_dialog(extensions, start), start).save_file()
            }),
        }
    }

    pub(crate) fn dir(&mut self, start: &DialogStart) -> Option<PathBuf> {
        self.path("pick a folder", start, |start| {
            file_dialog(start).pick_folder()
        })
    }

    /// A save of `kind` that `ask` names, with the extension added.
    fn save_as(&mut self, ask: &str, kind: SavedFile<'_>, start: &DialogStart) -> Option<PathBuf> {
        self.path(ask, start, |start| pick_save_path(kind, start))
            .map(|path| kind.extended(path))
    }

    /// A one-path ask.
    fn path(
        &mut self,
        ask: &str,
        start: &DialogStart,
        native: impl FnOnce(&DialogStart) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        self.answer(ask, start, queued_path, native)
    }

    /// What `ask` gets, from `start`: the next queued answer as `queued` reads it, else `native`
    /// behind the fallback.
    fn answer<T>(
        &mut self,
        ask: &str,
        start: &DialogStart,
        queued: impl FnOnce(&str, DialogAnswer) -> Option<T>,
        native: impl FnOnce(&DialogStart) -> Option<T>,
    ) -> Option<T> {
        #[cfg(test)]
        {
            self.last_start = Some(start.clone());
        }
        match self.queued.pop_front() {
            Some(answer) => queued(ask, answer),
            None => self.fall_back(ask, || native(start)),
        }
    }

    /// `native` for [`DialogFallback::Native`], its flag raised while it runs, else a refusal
    /// of `ask`.
    fn fall_back<T>(&self, ask: &str, native: impl FnOnce() -> Option<T>) -> Option<T> {
        match &self.fallback {
            DialogFallback::Native(flag) => {
                let _raised = flag.raise();
                native()
            }
            DialogFallback::Refuse => unanswered(ask, None),
        }
    }
}

fn queued_path(ask: &str, answer: DialogAnswer) -> Option<PathBuf> {
    match answer {
        DialogAnswer::Path(path) => Some(absolute(path)),
        DialogAnswer::Cancel => None,
        DialogAnswer::Paths(_) => unanswered(ask, Some(&answer)),
    }
}

/// `path` as a native dialog answers it: as a document keeps one in memory.
fn absolute(path: PathBuf) -> PathBuf {
    document_file::absolute_path(&path).unwrap_or(path)
}

/// An ask with no answer of its shape: a cancel, and an error for the driver to report.
fn unanswered<T>(ask: &str, answer: Option<&DialogAnswer>) -> Option<T> {
    match answer {
        None => tracing::error!("a dialog asked to {ask}, and no queued answer was left"),
        Some(answer) => tracing::error!("a dialog asked to {ask}, and the answer was {answer:?}"),
    }
    None
}

fn file_dialog(start: &DialogStart) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    match &start.folder {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
}

/// `dialog`, a save's, on the name of `start`: a pick of what is there takes none.
fn named(dialog: rfd::FileDialog, start: &DialogStart) -> rfd::FileDialog {
    match &start.file_name {
        Some(name) => dialog.set_file_name(name),
        None => dialog,
    }
}

fn pick_project_open_path(start: &DialogStart) -> Option<PathBuf> {
    file_dialog(start)
        .add_filter(
            "Darkroom project",
            &DocumentFormat::ALL.map(DocumentFormat::extension),
        )
        .pick_file()
}

/// The native dialog confirms overwriting the name the user typed, not the one
/// [`SavedFile::extended`] makes of it, so when that one exists the dialog asks again with it
/// filled in and its own overwrite prompt answers for the file to be replaced. A second save
/// dialog rather than a message box: rfd shows message boxes on Linux through zenity, which a
/// desktop may lack, and the save then fails with nothing on screen.
fn pick_save_path(kind: SavedFile<'_>, start: &DialogStart) -> Option<PathBuf> {
    let mut picked = save_dialog(kind, start).save_file()?;
    while let Some(target) = kind.unconfirmed_target(&picked) {
        picked = save_dialog(kind, &DialogStart::at(&target)).save_file()?;
    }
    Some(picked)
}

fn save_dialog(kind: SavedFile<'_>, start: &DialogStart) -> rfd::FileDialog {
    let dialog = named(file_dialog(start), start);
    kind.types.iter().fold(dialog, |dialog, kind| {
        dialog.add_filter(kind.label, &[kind.extension])
    })
}

fn filtered_file_dialog(extensions: &[&str], start: &DialogStart) -> rfd::FileDialog {
    let dialog = file_dialog(start);
    if extensions.is_empty() {
        dialog
    } else {
        dialog.add_filter("Files", extensions)
    }
}

fn normalize_file_selection(mut paths: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
    paths.sort();
    paths.dedup();
    if paths.is_empty() { None } else { Some(paths) }
}

#[cfg(test)]
mod tests;
