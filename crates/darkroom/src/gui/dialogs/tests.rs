use std::panic::{self, AssertUnwindSafe};
use std::path::{self, PathBuf};

use common::{TempDir, fs};

use crate::core::document_file::document_format::DocumentFormat;
use crate::gui::dialogs::dialog_start::DialogStart;
use crate::gui::dialogs::{
    DialogAnswer, DialogFallback, Dialogs, FileType, NativeDialogFlag, SavedFile,
    normalize_file_selection,
};

/// A save keeps an extension of its kind, without regard to case, puts its own in place of another
/// the app writes, and after any other name, whose dot is part of it. Only an extended name that
/// exists and differs from the pick is owed a second confirmation, not a bare name over nothing or
/// a pick that already carries the extension.
#[test]
fn only_an_existing_extended_name_needs_confirming_again() {
    let plain = SavedFile::project(DocumentFormat::Ron);
    let compressed = SavedFile::project(DocumentFormat::ZippedRon);
    let fits = SavedFile {
        types: &[FileType {
            label: "Files",
            extension: "fits",
        }],
    };
    for (kind, typed, saved) in [
        (plain, "scene", "scene.darkroom"),
        (plain, "scene.json", "scene.json.darkroom"),
        (plain, "scene.DARKROOM", "scene.DARKROOM"),
        // The compressed file type is the project's too.
        (plain, "scene.darkroomz", "scene.darkroomz"),
        (plain, "scene.DARKROOMZ", "scene.DARKROOMZ"),
        // A bare name takes the open project's format, and the other type stays the person's pick.
        (compressed, "scene", "scene.darkroomz"),
        (compressed, "scene.darkroom", "scene.darkroom"),
        (SavedFile::PNG, "view", "view.png"),
        (SavedFile::PNG, "view.darkroom", "view.png"),
        (SavedFile::PNG, "view.PNG", "view.PNG"),
        (SavedFile::PNG, "view.", "view.png"),
        (SavedFile::PNG, "M31 2.5h", "M31 2.5h.png"),
        (SavedFile::PNG, ".png", ".png.png"),
        (fits, "stack.r", "stack.r.fits"),
        (fits, "stack.g", "stack.g.fits"),
        (fits, "a/stack.Fits", "a/stack.Fits"),
    ] {
        assert_eq!(kind.extended(PathBuf::from(typed)), PathBuf::from(saved));
    }

    let project = SavedFile::project(DocumentFormat::Ron);
    let dir = TempDir::new("darkroom-save-target");
    let bare = dir.join("scene");
    let extended = dir.join("scene.darkroom");
    assert_eq!(
        project.unconfirmed_target(&bare),
        None,
        "nothing to replace yet"
    );

    fs::write(&extended, b"x").unwrap();
    assert_eq!(project.unconfirmed_target(&bare), Some(extended.clone()));
    assert_eq!(
        SavedFile::PNG.unconfirmed_target(&bare),
        None,
        "another kind's file is not the one a save replaces"
    );
    assert_eq!(
        project.unconfirmed_target(&extended),
        None,
        "the dialog confirmed this file itself"
    );
    assert_eq!(
        project.unconfirmed_target(&dir.join("scene.DARKROOM")),
        None,
        "the extension matches without regard to case, so nothing is appended"
    );
}

#[test]
fn file_selection_is_sorted_deduplicated_and_nonempty() {
    assert_eq!(normalize_file_selection(Vec::new()), None);
    assert_eq!(
        normalize_file_selection(vec![
            PathBuf::from("b.fit"),
            PathBuf::from("a.fit"),
            PathBuf::from("b.fit"),
        ]),
        Some(vec![PathBuf::from("a.fit"), PathBuf::from("b.fit")])
    );
}

/// Answers are absolute as a native dialog's are (a relative one is taken against the working
/// directory); a save or new file gets its extension, a file list comes back sorted and once
/// each. A cancel, an answer of the other shape and an ask past the last answer read as `None`,
/// the last from the refusing fallback; an answer queued after that goes to the next ask.
#[test]
fn queued_answers_go_to_the_asks_in_order_before_the_fallback() {
    // As a native dialog answers: absolute, so `/p` on Windows takes the working drive.
    let abs = |path: &str| path::absolute(path).unwrap();
    let start = &DialogStart::default();
    let mut dialogs = Dialogs::new(DialogFallback::Refuse);
    for answer in [
        DialogAnswer::Path(PathBuf::from("/p/scene.darkroom")),
        DialogAnswer::Path(PathBuf::from("/p/copy")),
        DialogAnswer::Paths(vec![PathBuf::from("/d/b.fit"), PathBuf::from("/d/a.fit")]),
        DialogAnswer::Cancel,
        DialogAnswer::Paths(vec![PathBuf::from("/d/c.fit")]),
        DialogAnswer::Path(PathBuf::from("/d")),
        DialogAnswer::Path(PathBuf::from("inputs/x.fit")),
        DialogAnswer::Path(PathBuf::from("/o/out")),
        DialogAnswer::Path(PathBuf::from("/o/out")),
    ] {
        dialogs.queue(answer);
    }
    assert_eq!(
        dialogs.project_open_path(start),
        Some(abs("/p/scene.darkroom"))
    );
    assert_eq!(
        dialogs.save_path(SavedFile::project(DocumentFormat::Ron), start),
        Some(abs("/p/copy.darkroom"))
    );
    assert_eq!(
        dialogs.existing_files(&["fit"], start),
        Some(vec![abs("/d/a.fit"), abs("/d/b.fit")])
    );
    assert_eq!(dialogs.new_file(&[], start), None, "cancelled");
    assert_eq!(
        dialogs.existing_file(&["fit"], start),
        None,
        "a list for a one-file ask"
    );
    assert_eq!(dialogs.dir(start), Some(abs("/d")));
    let relative = dialogs.existing_file(&["fit"], start).unwrap();
    assert!(relative.is_absolute(), "{}", relative.display());
    assert_eq!(
        relative,
        abs("inputs/x.fit"),
        "taken against the working directory"
    );
    assert_eq!(
        dialogs.new_file(&["png"], start),
        Some(abs("/o/out.png")),
        "one extension is added"
    );
    assert_eq!(
        dialogs.new_file(&["png", "tiff"], start),
        Some(abs("/o/out")),
        "of several none is the name's"
    );
    assert_eq!(dialogs.dir(start), None, "no answer left");
    assert_eq!(dialogs.existing_files(&[], start), None, "no answer left");

    dialogs.queue(DialogAnswer::Path(PathBuf::from("/q")));
    assert_eq!(
        dialogs.dir(start),
        Some(abs("/q")),
        "a later answer wins again"
    );
}

/// The native fallback raises its flag while the dialog runs and lowers it after, also when the
/// dialog panics; the refusing fallback runs no dialog.
#[test]
fn the_native_flag_is_raised_only_while_a_dialog_runs() {
    let flag = NativeDialogFlag::default();
    let dialogs = Dialogs::new(DialogFallback::Native(flag.clone()));
    assert!(!flag.is_raised());
    assert_eq!(
        dialogs.fall_back("ask", || Some(flag.is_raised())),
        Some(true)
    );
    assert!(!flag.is_raised());

    let unwound = panic::catch_unwind(AssertUnwindSafe(|| {
        dialogs.fall_back("ask", || -> Option<()> { panic!("the dialog failed") })
    }));
    assert!(unwound.is_err());
    assert!(!flag.is_raised(), "a panic lowers the flag");

    let refused = Dialogs::new(DialogFallback::Refuse);
    assert_eq!(
        refused.fall_back("ask", || -> Option<()> {
            unreachable!("a refusal runs no dialog")
        }),
        None
    );
}
