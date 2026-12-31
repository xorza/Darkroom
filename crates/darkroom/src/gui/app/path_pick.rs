//! The file dialog of a path constant, and the constant its answer makes.

use std::path::{Path, PathBuf};

use scenarium::{ConstValue, FileMode, Library};

use crate::core::open_document::OpenDocument;
use crate::gui::app::error::NonUnicodePath;
use crate::gui::dialogs::Dialogs;
use crate::gui::dialogs::dialog_start::DialogStart;
use crate::gui::frame::app_command::PathPick;
use crate::gui::path_type::PathType;

/// Ask for what `pick` sets, in a blocking dialog. `None` for one put away.
pub(super) fn ask(
    pick: &PathPick,
    open: &OpenDocument,
    library: &Library,
    dialogs: &mut Dialogs,
) -> Result<Option<ConstValue>, NonUnicodePath> {
    let extensions: Vec<&str> = pick
        .path_type
        .extensions(library)
        .iter()
        .map(String::as_str)
        .collect();
    let start = start(pick, open);
    let picked = match pick.path_type {
        PathType::Dir => dialogs.dir(&start).map(fs_path),
        PathType::File { mode, .. } => match mode {
            FileMode::Open => dialogs.existing_file(&extensions, &start).map(fs_path),
            FileMode::OpenMany => dialogs.existing_files(&extensions, &start).map(fs_paths),
            FileMode::Save => dialogs.new_file(&extensions, &start).map(fs_path),
        },
    };
    picked.transpose()
}

/// Where the dialog of `pick` starts: at the path the constant holds, else beside the document.
fn start(pick: &PathPick, open: &OpenDocument) -> DialogStart {
    let path = pick
        .target
        .held(&open.document().graphs)
        .and_then(ConstValue::as_fs_paths)
        .and_then(<[String]>::first)
        .filter(|path| !path.trim().is_empty())
        .map(Path::new);
    match (path, pick.path_type) {
        (None, _) => DialogStart::beside(open.path()),
        (Some(folder), PathType::Dir) => DialogStart::within(Some(folder)),
        (Some(file), PathType::File { .. }) => DialogStart::at(file),
    }
}

pub(super) fn fs_path(path: PathBuf) -> Result<ConstValue, NonUnicodePath> {
    unicode(path).map(ConstValue::FsPath)
}

/// Several picked paths as an `FsPaths` input value — refused whole when any
/// one of them is not Unicode, since a partial list is not what was picked.
fn fs_paths(paths: Vec<PathBuf>) -> Result<ConstValue, NonUnicodePath> {
    paths
        .into_iter()
        .map(unicode)
        .collect::<Result<_, _>>()
        .map(ConstValue::FsPaths)
}

fn unicode(path: PathBuf) -> Result<String, NonUnicodePath> {
    path.into_os_string()
        .into_string()
        .map_err(|path| NonUnicodePath(PathBuf::from(path)))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use common::internals::non_unicode_name;
    use scenarium::ConstValue;

    use crate::gui::app::error::NonUnicodePath;
    use crate::gui::app::path_pick::{fs_path, fs_paths};

    /// A pick with a unit that is not Unicode is refused whole, naming that path, rather than
    /// pointing the node at a file that does not exist.
    #[test]
    fn a_pick_that_is_not_unicode_is_refused_whole() {
        let good = PathBuf::from("/data/a.fit");
        let mut bad_name = non_unicode_name(0);
        bad_name.push("b.fit");
        let bad = Path::new("/data").join(bad_name);

        assert!(matches!(
            fs_path(good.clone()),
            Ok(ConstValue::FsPath(path)) if path == "/data/a.fit"
        ));
        assert!(matches!(
            fs_paths(vec![good.clone()]),
            Ok(ConstValue::FsPaths(paths)) if paths == ["/data/a.fit"]
        ));
        assert!(matches!(fs_path(bad.clone()), Err(NonUnicodePath(path)) if path == bad));
        assert!(matches!(
            fs_paths(vec![good, bad.clone()]),
            Err(NonUnicodePath(path)) if path == bad
        ));
    }
}
