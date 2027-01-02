use std::cell::Cell;
use std::collections::BTreeSet;
use std::path;
use std::vec;

use super::*;
use common::{TempDir, fs};
use glam::UVec2;
use lens::MlModelPaths;
use palantir::{AgentWindow, DragValue, Image, Key, PointerButton, WidgetId, WindowCommand};
use scenarium::{
    Binding, Compound, ConstValue, DataType, FileMode, Func, InputPort, Interface, Manifest, Node,
    OutputPort, PortId,
};

use crate::core::clip::Clip;
use crate::core::document::Document;
use crate::core::document::compound_side::ReadOnly;
use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::internals::{
    DocumentFixture, add_instance, holding, insert_compound, library_file,
};
use crate::core::document::item_id::ItemId;
use crate::core::document::view_target::ViewTarget;
use crate::core::document_file::internals::save;
use crate::core::edit::compound_intent::Mark;
use crate::core::edit::const_target::ConstTarget;
use crate::core::edit::error::EditRefusal;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::preferences::Preferences;
use crate::core::recovery::Recovery;
use crate::core::recovery::test_internals::leave_behind;
use crate::core::wake;
use crate::gui::app::confirm_dialog::part_wid;
use crate::gui::app::crash_recovery::LeftCopies;
use crate::gui::app::export_dialog::bundle_wid;
use crate::gui::command::Command;
use crate::gui::dialogs::DialogAnswer;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::main_window::start::{self, OPEN_IMAGE_WID};
use crate::gui::pane::graph_ui::canvas_scene::CanvasScenes;
use crate::gui::pane::graph_ui::wid;
use crate::gui::pane::inspector;
use crate::gui::path_type::PathType;
use crate::gui::sheet::preferences::LIBRARY_FOLDER_WID;
use crate::gui::sheet::{CLOSE_WID, MODAL_WID};
use crate::gui::ui_action::test_internals::{self, Harness};

/// Write an empty document to `path`.
fn save_empty(path: &Path) {
    save(
        OpenDocument::default().document(),
        &Library::default(),
        path,
    );
}

impl App {
    /// Run `command` with no window, so what it asks of one is dropped.
    fn run_now(&mut self, command: AppCommand) {
        self.run_command(command, &mut Commands::default());
    }

    fn undo_now(&mut self) {
        self.session.undo(&mut self.requests, &mut self.status);
    }
}

/// The app, which runs a command of the shell in its next update, as one a row sends.
#[derive(Debug)]
struct Sent<'a> {
    app: &'a mut App,
    command: Option<AppCommand>,
}

impl palantir::App for Sent<'_> {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        self.app.update(window, actions, commands);
        if let Some(command) = self.command.take() {
            self.app.run_command(command, commands);
        }
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        self.app.record(frame);
    }
}

/// The app in an offscreen window.
struct AppHarness {
    ui: Harness,
    app: App,
}

impl AppHarness {
    fn new(size: UVec2) -> Self {
        Self::launched(size, LaunchInputs::offscreen())
    }

    fn launched(size: UVec2, inputs: LaunchInputs) -> Self {
        let ui = test_internals::harness(size);
        let app = App::new(ui.assets(), ui.window().waker(), inputs);
        Self { ui, app }
    }

    /// An app that keeps recovery copies in `folder` and offers those left there.
    fn recovering(size: UVec2, folder: &Path) -> Self {
        Self::with_copies(size, folder, LeftCopies::Offer)
    }

    fn with_copies(size: UVec2, folder: &Path, left: LeftCopies) -> Self {
        let recovery = RecoveryInputs {
            folder: folder.to_path_buf(),
            left,
        };
        let inputs = LaunchInputs {
            recovery: Some(recovery),
            ..LaunchInputs::offscreen()
        };
        Self::launched(size, inputs)
    }

    /// A frame whether or not the window owes one.
    fn frame(&mut self) {
        self.ui.request_repaint();
        self.ui.frame_app(&mut self.app);
    }

    /// Press button `part` of the dialog `name`, in frames of the app.
    fn press(&mut self, name: &'static str, part: &'static str) {
        for _ in 0..2 {
            self.frame();
        }
        self.ui.click(part_wid(name, part));
        self.frame();
    }

    /// Frames until the app settles, its jobs and its scans landed.
    fn settle(&mut self) {
        self.ui.request_repaint();
        self.ui.session(&mut self.app).settle().unwrap();
        while self.app.is_busy() {
            // The bound is for a hang alone.
            assert!(
                self.ui.wait_for_wake(Duration::from_secs(30)),
                "the work hangs"
            );
            self.ui.session(&mut self.app).settle().unwrap();
        }
    }
}

/// An archive in `dir` of a document of one Load Image node, which carries the file it reads,
/// `tiff bytes`; the archive's path.
fn archive_of_a_picture(dir: &Path) -> PathBuf {
    let picture = dir.join("pic.tiff");
    fs::write(&picture, b"tiff bytes").unwrap();
    let picture = picture.to_str().unwrap().to_owned();
    let library = RuntimeLibrary::stock();
    let mut fixture = DocumentFixture::default();
    let node_id = fixture.add(library.cur().by_name("Load Image").unwrap());
    let mut document = fixture.document;
    document.graphs.main_mut().set_input_binding(
        InputPort::new(node_id, PortId::new(1)),
        Binding::Const(ConstValue::FsPath(picture.clone())),
    );
    let archive = dir.join("scene.darkroomz");
    document_file::save_bundling(
        &document,
        &document.graphs.manifest(library.cur()),
        &archive,
        &BTreeSet::from([picture]),
        &JobProgress::default(),
    )
    .unwrap();
    archive
}

/// The recovery copies in `folder`.
fn copies(folder: &Path) -> usize {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "ron"))
        .count()
}

/// Whether a dialog is up.
fn asks(app: &App) -> bool {
    app.session.dialog.is_some()
        || app
            .recovery
            .as_ref()
            .is_some_and(|recovery| recovery.prompt().is_some())
}

/// The path picked for an interface input's default becomes that default, and a pick for a compound
/// gone meanwhile changes nothing.
#[test]
fn a_picked_folder_becomes_the_interface_default() {
    use scenarium::{InputDecl, Numbered, PortId, Ports};

    // Absolute on every system, as a dialog answers.
    let dir = TempDir::new("darkroom-interface-default");
    let picked = dir.join("in");
    let mut h = AppHarness::new(UVec2::new(800, 600));
    let [held, gone] = [1, 2].map(CompoundId::from_u128);
    let port = PortId::new(1);
    let interface = Interface::new(Ports {
        inputs: vec![Numbered::new(
            port,
            InputDecl::optional("folder", DataType::Dir),
        )],
        outputs: vec![],
    });
    let mut document = Document::default();
    insert_compound(&mut document, held, Compound::new("inner", interface));
    h.app.adopt_document(OpenDocument::over(document));
    for compound in [gone, held] {
        h.app.dialogs.queue(DialogAnswer::Path(picked.clone()));
        h.app.run_now(AppCommand::PickPath(PathPick {
            target: ConstTarget::InterfaceDefault { compound, port },
            path_type: PathType::Dir,
        }));
        let document = h.app.session.open.document();
        let interface = &document.graphs.compound(held).unwrap().decl.interface;
        assert_eq!(
            interface.inputs()[0].default_value,
            (compound == held).then(|| ConstValue::FsPath(picked.to_str().unwrap().to_owned()))
        );
    }
}

/// A model file picked in the preferences sets the path of its own node and leaves the other.
#[test]
fn a_picked_model_sets_its_own_path_alone() {
    let dir = TempDir::new("darkroom-model-pick");
    let picked = dir.join("model.onnx");
    for (model, expected) in [
        (
            MlModel::Denoise,
            MlModelPaths {
                denoise: Some(picked.clone()),
                star_removal: None,
            },
        ),
        (
            MlModel::StarRemoval,
            MlModelPaths {
                denoise: None,
                star_removal: Some(picked.clone()),
            },
        ),
    ] {
        let mut h = AppHarness::new(UVec2::new(800, 600));
        h.app.preferences.cur_mut().ml_models = MlModelPaths {
            denoise: None,
            star_removal: None,
        };
        h.app.dialogs.queue(DialogAnswer::Path(picked.clone()));
        h.app.run_now(AppCommand::PickMlModel(model));
        assert_eq!(h.app.preferences.cur().ml_models, expected, "{model:?}");
    }
}

/// A handed-in document waits on the prompt while the open one has unsaved edits, and the
/// answer decides: Don't Save opens it, a Save whose dialog is cancelled leaves the edits and
/// the document open, as Cancel does. Each answer takes the prompt down.
#[test]
fn a_handed_in_document_waits_on_the_prompt_and_its_answer() {
    let dir = TempDir::new("darkroom-discard-prompt");
    let handed = dir.join("handed.darkroom");
    save_empty(&handed);
    for (choice, opened) in [
        (DiscardChoice::Discard, true),
        (DiscardChoice::Save, false),
        (DiscardChoice::Cancel, false),
    ] {
        let mut h = AppHarness::new(UVec2::new(800, 600));
        h.app.session.open.set_dirty(true);
        h.app.open_document_at(handed.clone());
        assert_eq!(h.app.session.open.path(), None);

        let Some(DocumentDialog::Discard(prompt)) = h.app.session.dialog.take() else {
            panic!("{choice:?}: the prompt holds the open");
        };
        h.app.answer_discard(prompt, choice);
        assert!(h.app.session.dialog.is_none(), "{choice:?}");
        assert_eq!(
            (h.app.session.open.path(), h.app.session.open.is_dirty()),
            if opened {
                (Some(handed.as_path()), false)
            } else {
                (None, true)
            },
            "{choice:?}"
        );
    }

    // The save the prompt asked for fails, for a folder that is gone: the edits stay unsaved, the
    // open they held back does not happen, and the failure shows.
    let gone = dir.join("gone").join("scene.darkroom");
    let mut h = AppHarness::new(UVec2::new(800, 600));
    h.app.session.open.set_path(gone.clone());
    h.app.session.open.set_dirty(true);
    h.app.open_document_at(handed);
    h.press("discard", "save");
    let failed = |app: &App| {
        let line = &app.status.cur().expect("the failure shows").line;
        assert!(line.starts_with("save failed: "), "{line}");
        assert_eq!(app.session.open.path(), Some(gone.as_path()));
        assert!(app.session.open.is_dirty());
        assert!(app.session.dialog.is_none());
    };
    failed(&h.app);
    h.app.save_document(
        &dir.join("gone2").join("b.darkroom"),
        Overwrite::Always,
        None,
    );
    failed(&h.app);
}

/// A Save the prompt asks for goes on with the open it held back once the document is saved, also
/// where another program changed the file meanwhile: Overwrite and Save As save it and go on, and
/// Cancel, or a Save As whose picker is cancelled, drops the open and leaves the edits. "Don't ask
/// again" holds where the open went through.
#[test]
fn a_save_goes_on_with_what_it_was_for() {
    let dir = TempDir::new("darkroom-save-then-open");
    let next = dir.join("next.darkroom");
    save_empty(&next);
    // Whether the file changed, the conflict's answer, the picker's, and whether the open lands.
    let cases = [
        (false, None, None, true),
        (true, Some("overwrite"), None, true),
        (true, Some("save_as"), Some(true), true),
        (true, Some("save_as"), Some(false), false),
        (true, Some("cancel"), None, false),
    ];
    for (idx, (changed, answer, picked, lands)) in cases.into_iter().enumerate() {
        let what = format!("{changed} {answer:?} {picked:?}");
        let scene = dir.join(format!("scene{idx}.darkroom"));
        let copy = dir.join(format!("copy{idx}.darkroom"));
        save_empty(&scene);
        let mut h = AppHarness::new(UVec2::new(1200, 800));
        h.app.open_document_at(scene.clone());
        h.app.session.open.set_dirty(true);
        if changed {
            fs::write(&scene, b"theirs").unwrap();
        }
        h.app.open_document_at(next.clone());
        h.frame();
        h.frame();
        h.ui.click(part_wid("discard", "dont_ask_again"));
        h.frame();
        h.press("discard", "save");
        assert_eq!(
            matches!(h.app.session.dialog, Some(DocumentDialog::Conflict(_))),
            changed,
            "{what}"
        );
        if let Some(answer) = answer {
            assert_eq!(fs::read(&scene).unwrap(), b"theirs", "{what}");
            assert!(h.app.preferences.cur().confirm_unsaved_changes, "{what}");
            if let Some(picked) = picked {
                h.app.dialogs.queue(if picked {
                    DialogAnswer::Path(copy.clone())
                } else {
                    DialogAnswer::Cancel
                });
            }
            h.press("conflict", answer);
        }
        assert!(h.app.session.dialog.is_none(), "{what}");
        let open = if lands { &next } else { &scene };
        assert_eq!(h.app.session.open.path(), Some(open.as_path()), "{what}");
        assert_eq!(h.app.session.open.is_dirty(), !lands, "{what}");
        assert_eq!(
            h.app.preferences.cur().confirm_unsaved_changes,
            !lands,
            "{what}"
        );
        let overwritten = !changed || answer == Some("overwrite");
        assert_eq!(
            fs::read(&scene).unwrap() != b"theirs",
            overwritten,
            "{what}"
        );
        assert_eq!(fs::is_file(&copy), picked == Some(true), "{what}");
    }
}

/// A Save before a quit or an open that could not carry a bundled file, which is nowhere any more, leaves
/// the document open under its warning, as an export does. It is saved, so asking again goes through.
#[test]
fn a_save_that_misses_a_file_keeps_what_it_was_for_from_going_on() {
    let dir = TempDir::new("darkroom-save-misses");
    let next = dir.join("next.darkroom");
    save_empty(&next);
    for quits in [true, false] {
        let ask = |app: &mut App| {
            app.run_now(if quits {
                AppCommand::Quit
            } else {
                AppCommand::OpenAt(next.clone())
            });
        };
        let archive = archive_of_a_picture(dir.path());
        let mut h = AppHarness::new(UVec2::new(1200, 800));
        h.app.open_document_at(archive.clone());
        h.settle();
        fs::remove_dir_all(resources::folder(&archive)).unwrap();
        fs::remove_file(&archive).unwrap();
        h.app.session.open.set_dirty(true);

        ask(&mut h.app);
        h.press("discard", "save");
        let line = &h.app.status.cur().expect("the missing file shows").line;
        assert!(
            line.starts_with("saved; 1 bundled file is missing: "),
            "{line}"
        );
        assert!(!h.app.quit_flag().is_raised());
        assert_eq!(h.app.session.open.path(), Some(archive.as_path()));
        assert!(!h.app.session.open.is_dirty());

        ask(&mut h.app);
        assert_eq!(h.app.quit_flag().is_raised(), quits);
        let open = if quits { &archive } else { &next };
        assert_eq!(h.app.session.open.path(), Some(open.as_path()));
    }
}

/// "Don't ask again" stands only for a transition that goes through: a picker cancelled after the
/// prompt, or a file that does not load, leaves the edits open and the prompt on.
#[test]
fn a_dropped_transition_keeps_the_prompt_on() {
    let dir = TempDir::new("darkroom-dropped-transition");
    let next = dir.join("next.darkroom");
    save_empty(&next);
    let broken = dir.join("broken.darkroom");
    fs::write(&broken, b"no document").unwrap();
    for (picked, lands) in [
        (DialogAnswer::Cancel, false),
        (DialogAnswer::Path(broken), false),
        (DialogAnswer::Path(next), true),
    ] {
        let mut h = AppHarness::new(UVec2::new(800, 600));
        h.app.session.open.set_dirty(true);
        h.app.dialogs.queue(picked.clone());
        let prompt = Waiting {
            transition: PendingTransition::OpenPicked,
            dont_ask_again: true,
        };
        h.app.answer_discard(prompt, DiscardChoice::Discard);
        assert_eq!(h.app.session.open.is_dirty(), !lands, "{picked:?}");
        assert_eq!(
            h.app.preferences.cur().confirm_unsaved_changes,
            !lands,
            "{picked:?}"
        );
    }
}

/// The window's close button asks what a quit asks: with unsaved work the prompt comes up and the
/// window stays, through a Cancel and through a save, answered in the frame of a second press,
/// that finds the file changed. A clean document closes at once, and so does one the prompt is off
/// for; neither leaves a recovery copy, whatever frame follows.
#[test]
fn the_close_button_quits_or_asks_and_ends_the_recovery() {
    let dir = TempDir::new("darkroom-close-button");
    let folder = dir.join("recovery");
    let closes = |ui: &Harness| {
        let closed = matches!(
            ui.window_commands(),
            [WindowCommand::Close(window)] if *window == MAIN_WINDOW
        );
        assert_eq!(closed, !ui.window_commands().is_empty());
        closed
    };
    let mut h = AppHarness::recovering(UVec2::new(1200, 800), &folder);
    let scene = dir.join("scene.darkroom");
    save_empty(&scene);
    h.app.open_document_at(scene.clone());
    h.app.session.open.set_dirty(true);
    fs::write(&scene, b"theirs").unwrap();
    h.frame();
    h.ui.request_close();
    h.ui.frame_app(&mut h.app);
    assert!(!closes(&h.ui), "the prompt is up");
    h.frame();
    assert!(h.ui.rect(part_wid("discard", "title")).is_some());
    h.ui.key(Key::Escape);
    h.ui.frame_app(&mut h.app);
    assert!(h.app.session.dialog.is_none());
    assert!(!closes(&h.ui), "cancelled");

    h.ui.request_close();
    h.ui.frame_app(&mut h.app);
    h.frame();
    h.ui.request_close();
    h.ui.frame_app(&mut h.app);
    h.ui.key(Key::Enter);
    h.ui.frame_app(&mut h.app);
    assert!(
        matches!(
            &h.app.session.dialog,
            Some(DocumentDialog::Conflict(ConflictPrompt {
                then: Some(Waiting {
                    transition: PendingTransition::Quit,
                    ..
                }),
                ..
            }))
        ),
        "{:?}",
        h.app.session.dialog
    );
    assert!(!closes(&h.ui), "the conflict is up");
    h.press("conflict", "overwrite");
    assert!(closes(&h.ui), "saved, and the quit went on");
    assert_eq!(copies(&folder), 0);
    drop(h.app);

    for dirty in [false, true] {
        let mut h = AppHarness::recovering(UVec2::new(1200, 800), &folder);
        h.app.preferences.cur_mut().confirm_unsaved_changes = false;
        h.app.session.open.set_dirty(true);
        h.frame();
        h.app.recovery.as_mut().unwrap().own_mut().finish_write();
        assert_eq!(copies(&folder), 1, "dirty {dirty}");
        h.app.session.open.set_dirty(dirty);
        h.app.session.open.touch_definition();
        h.ui.advance(Duration::from_secs(31));
        h.ui.request_close();
        h.ui.frame_app(&mut h.app);
        assert!(closes(&h.ui), "dirty {dirty}");
        assert!(h.app.quit_flag().is_raised());
        h.frame();
        drop(h.app);
        assert_eq!(copies(&folder), 0, "dirty {dirty}");
    }
}

/// A launch owes one run for the document it opened, as a later open does.
#[test]
fn a_launch_owes_a_run_for_its_document() {
    use crate::internals::fixture;

    let dir = TempDir::new("darkroom-launch-run");
    let path = fixture::previews_beside_a_save(dir.path());
    let inputs = LaunchInputs {
        document: Some(path.clone()),
        ..LaunchInputs::offscreen()
    };
    let mut h = AppHarness::launched(UVec2::new(800, 600), inputs);
    assert_eq!(h.app.session.open.path(), Some(path.as_path()));
    h.ui.frame_app(&mut h.app);
    assert_eq!(h.app.runs_asked(), 1, "the launch owes a run");
    h.ui.frame_app(&mut h.app);
    assert_eq!(h.app.runs_asked(), 1, "one run");
}

/// A launch opens the document its command line names, else the last one where the preferences
/// reopen it, else a new one. A named file outranks the last document and leaves it the last one; a
/// file that does not load says so once, opens nothing, not the last one either, and is no more
/// offered, as the last document or among the recent ones. An archive with files to unpack opens
/// once they are, and then as any other does.
#[test]
fn a_launch_opens_the_named_file_else_the_last_document() {
    let dir = TempDir::new("darkroom-launch");
    let plain = dir.join("plain.darkroom");
    save_empty(&plain);
    let [archive, last_archive] = ["named", "last"].map(|name| {
        let folder = dir.join(name);
        fs::create_dir(&folder).unwrap();
        archive_of_a_picture(&folder)
    });
    let missing = dir.join("missing.darkroom");
    let invalid = dir.join("invalid.json");
    // Kept by a `.` component, which `Path`'s own `==` skips.
    let dotted = dir.join(".").join("plain.darkroom");
    assert_ne!(dotted.as_os_str(), plain.as_os_str());
    let failed = |path: &Path| Some(format!("load failed: {}", path.display()));
    let launch = |preferences: Preferences, document: Option<PathBuf>| {
        let mut launch = LaunchInputs::offscreen();
        launch.preferences.preferences = preferences;
        launch.document = document;
        AppHarness::launched(UVec2::new(800, 600), launch)
    };

    // The argument, the last document and whether it is reopened; what opens, what stays the last
    // document, and how the status line begins.
    let cases = [
        (None, None, true, None, None, None),
        (None, Some(&plain), true, Some(&plain), Some(&plain), None),
        (None, Some(&plain), false, None, Some(&plain), None),
        (
            None,
            Some(&last_archive),
            true,
            Some(&last_archive),
            Some(&last_archive),
            None,
        ),
        (None, Some(&invalid), true, None, None, failed(&invalid)),
        (
            Some(&dotted),
            Some(&missing),
            true,
            Some(&plain),
            Some(&missing),
            None,
        ),
        (
            Some(&archive),
            Some(&missing),
            true,
            Some(&archive),
            Some(&missing),
            None,
        ),
        (
            Some(&missing),
            Some(&plain),
            true,
            None,
            Some(&plain),
            failed(&missing),
        ),
    ];
    for (argument, last, reopens, opened, still_last, line) in cases {
        let case = format!("{argument:?} {last:?} {reopens}");
        let mut preferences = Preferences {
            document_path: last.cloned(),
            load_last_document: reopens,
            ..Preferences::default()
        };
        for path in [last, argument].into_iter().flatten() {
            preferences.recent.note(path);
        }
        let mut h = launch(preferences, argument.cloned());
        let unpacks = opened.is_some_and(|path| path.extension() == archive.extension());
        let opens = h.app.jobs.status().map(|job| job.kind) == Some(JobKind::Open);
        assert_eq!(opens, unpacks, "{case}");
        if unpacks {
            assert_eq!(h.app.session.open.path(), None, "{case}");
            assert_eq!(
                h.app.preferences.cur().document_path.as_ref(),
                last,
                "{case}"
            );
        }
        h.settle();

        let path = h.app.session.open.path().map(Path::as_os_str);
        assert_eq!(path, opened.map(|path| path.as_os_str()), "{case}");
        assert_eq!(
            h.app.preferences.cur().document_path.as_ref(),
            still_last,
            "{case}"
        );
        let recent: Vec<_> = h.app.preferences.cur().recent.iter().collect();
        let tried = argument.or_else(|| last.filter(|_| reopens));
        if let Some(opened) = opened {
            assert_eq!(recent.first(), Some(&opened.as_path()), "{case}");
        } else if let Some(tried) = tried {
            assert!(!recent.contains(&tried.as_path()), "{case}");
        }
        let status = h.app.status.cur().map(|message| message.line.to_owned());
        match (&status, line) {
            (None, None) => {}
            (Some(status), Some(line)) => assert!(status.starts_with(&line), "{case}: {status}"),
            (status, line) => panic!("{case}: {status:?}, not {line:?}"),
        }
    }

    // An empty argument has no absolute form, so it does not load, and says so.
    let last = Preferences {
        document_path: Some(plain.clone()),
        ..Preferences::default()
    };
    let h = launch(last, Some(PathBuf::new()));
    assert_eq!(h.app.session.open.path(), None);
    assert_eq!(h.app.preferences.cur().document_path, Some(plain));
    let line = h.app.status.cur().unwrap().line;
    assert!(line.starts_with("load failed: : "), "{line}");
}

/// An archive with files to unpack opens beside the document it will replace, which stands and takes
/// edits until the files are there. The edits a person gave up as they asked for the open go with no
/// second question; one made since is asked about, and Cancel keeps it. "Don't ask again" holds once
/// the archive is open. With its files there, the next open is done at once. An open page stays over
/// the window throughout.
#[test]
fn an_archive_unpacks_beside_the_open_document() {
    let dir = TempDir::new("darkroom-open-archive");
    let archive = archive_of_a_picture(dir.path());
    let resources = resources::folder(&archive);
    // Whether the document takes an edit while the archive unpacks, the answer to the question it
    // raises, and whether the archive opens.
    for (edited, answer, opened) in [
        (false, None, true),
        (true, Some("discard"), true),
        (true, Some("cancel"), false),
    ] {
        let mut h = AppHarness::new(UVec2::new(800, 600));
        h.app.sheet = Some(Sheet::Preferences);
        h.app.session.open.set_dirty(true);
        h.app.open_document_at(archive.clone());
        let Some(DocumentDialog::Discard(mut prompt)) = h.app.session.dialog.take() else {
            panic!("the unsaved edits are asked about");
        };
        prompt.dont_ask_again = true;
        h.app.answer_discard(prompt, DiscardChoice::Discard);
        assert_eq!(h.app.jobs.status().unwrap().kind, JobKind::Open);
        assert_eq!(h.app.session.open.path(), None);
        assert!(h.app.preferences.cur().confirm_unsaved_changes);
        if edited {
            add_load_image(&mut h.app);
        }
        h.settle();
        assert!(h.app.session.awaited.is_none());
        assert_eq!(h.app.session.dialog.is_some(), edited);
        if let Some(answer) = answer {
            assert_eq!(h.app.session.open.path(), None);
            h.press("discard", answer);
        }
        let path = h.app.session.open.path();
        assert_eq!(path, opened.then_some(archive.as_path()), "{answer:?}");
        assert_eq!(h.app.session.open.is_dirty(), !opened);
        assert_eq!(h.app.preferences.cur().confirm_unsaved_changes, edited);
        assert_eq!(h.app.status.cur(), None);
        assert_eq!(
            h.app.sheet,
            Some(Sheet::Preferences),
            "no document closes it"
        );

        h.app.session.open.set_dirty(false);
        h.app.open_document_at(archive.clone());
        assert!(h.app.jobs.status().is_none(), "nothing is left to unpack");
        assert_eq!(h.app.session.open.path(), Some(archive.as_path()));
        fs::remove_dir_all(&resources).unwrap();
    }
}

/// While an archive unpacks, a document with nothing to unpack takes the open one's place and stops
/// the unpack. A cancel leaves the document as it was. Neither the stopped archive nor a part of a
/// file is left behind.
#[test]
fn an_unpack_gives_way_to_a_cancel_and_to_another_document() {
    let dir = TempDir::new("darkroom-open-archive-cancel");
    let archive = archive_of_a_picture(dir.path());
    let plain = dir.join("plain.darkroom");
    save_empty(&plain);
    let mut h = AppHarness::new(UVec2::new(800, 600));
    for stop in [AppCommand::CancelJob, AppCommand::OpenAt(plain.clone())] {
        fs::remove_dir_all(resources::folder(&archive)).ok();
        let before = h.app.session.open.path().map(Path::to_path_buf);
        h.app.run_now(AppCommand::OpenAt(archive.clone()));
        assert_eq!(h.app.session.open.path(), before.as_deref());

        let opens = matches!(stop, AppCommand::OpenAt(_));
        h.app.run_now(stop);
        h.settle();
        let expected = if opens { Some(plain.clone()) } else { before };
        assert_eq!(h.app.session.open.path(), expected.as_deref());
        assert!(h.app.session.awaited.is_none());
        assert!(h.app.session.dialog.is_none());
        assert_eq!(h.app.status.cur(), None);
        let whole = blake3::hash(b"tiff bytes").to_hex().to_string();
        let left = fs::read_dir(resources::folder(&archive))
            .into_iter()
            .flatten()
            .all(|entry| entry.unwrap().file_name() == whole.as_str());
        assert!(left, "a temporary is left");
    }
}

/// An archive asked for while a job runs opens once that is over, a pack or another archive stopped
/// for it and an export written first. A cancel while it waits for the export leaves the document,
/// and the export goes on.
#[test]
fn a_later_archive_wins_over_the_job_that_runs() {
    let dir = TempDir::new("darkroom-later-archive");
    let [first, second] = ["first", "second"].map(|name| {
        let folder = dir.join(name);
        fs::create_dir(&folder).unwrap();
        archive_of_a_picture(&folder)
    });
    let exported = dir.join("exported.darkroom");
    let picture = dir.join("first").join("pic.tiff");
    let sources = BTreeSet::from([picture.to_str().unwrap().to_owned()]);
    for (kind, cancels) in [
        (JobKind::Open, false),
        (JobKind::Pack, false),
        (JobKind::Export, false),
        (JobKind::Export, true),
    ] {
        fs::remove_dir_all(resources::folder(&second)).ok();
        let mut h = AppHarness::new(UVec2::new(800, 600));
        match kind {
            JobKind::Open => h.app.run_now(AppCommand::OpenAt(first.clone())),
            JobKind::Pack => h.app.jobs.start_pack(sources.clone(), dir.join("packed")),
            JobKind::Export => start_export(&mut h.app, &exported),
        }
        h.app.run_now(AppCommand::OpenAt(second.clone()));
        assert_eq!(h.app.jobs.status().unwrap().kind, JobKind::Open);
        assert_eq!(h.app.session.open.path(), None);
        if cancels {
            h.app.run_now(AppCommand::CancelJob);
            assert!(h.app.session.awaited.is_none());
        }
        h.settle();
        let expected = (!cancels).then_some(second.as_path());
        assert_eq!(h.app.session.open.path(), expected, "{kind:?}");
        assert!(h.app.session.awaited.is_none());
        assert!(h.app.session.dialog.is_none());
        assert_eq!(h.app.status.cur(), None);
        let writes = kind == JobKind::Export;
        assert_eq!(fs::remove_file(&exported).is_ok(), writes, "{kind:?}");
    }

    // The first has landed and waits for the open edit alone.
    for folder in [&first, &second] {
        fs::remove_dir_all(resources::folder(folder)).ok();
    }
    let mut h = AppHarness::new(UVec2::new(800, 600));
    h.app.run_now(AppCommand::OpenAt(first));
    while h.app.session.awaited.is_none() {
        assert!(h.ui.wait_for_wake(Duration::from_secs(30)));
        h.app.land_job(&mut Commands::default());
    }
    h.app.run_now(AppCommand::OpenAt(second.clone()));
    h.app.run_now(AppCommand::Land);
    assert_eq!(h.app.session.open.path(), None);
    h.settle();
    assert_eq!(h.app.session.open.path(), Some(second.as_path()));
}

/// Write an empty document to `path` off the frame, as an export does.
fn start_export(app: &mut App, path: &Path) {
    app.jobs.start_export(
        Document::default(),
        Manifest::default(),
        path.to_path_buf(),
        BTreeSet::new(),
    );
}

/// A quit while an export is written waits for it, and says so. A failed export keeps the window
/// open with its error; an edit made meanwhile is asked about; another document that takes the open
/// one's place ends the quit, its word with it.
#[test]
fn a_quit_waits_for_the_export_that_runs() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Meanwhile {
        Nothing,
        Fails,
        Edit,
        New,
    }

    let dir = TempDir::new("darkroom-quit-export");
    for meanwhile in [
        Meanwhile::Nothing,
        Meanwhile::Fails,
        Meanwhile::Edit,
        Meanwhile::New,
    ] {
        let to = match meanwhile {
            Meanwhile::Fails => dir.join("absent").join("a.darkroom"),
            _ => dir.join("a.darkroom"),
        };
        let mut h = AppHarness::new(UVec2::new(800, 600));
        start_export(&mut h.app, &to);
        h.app.run_now(AppCommand::Quit);
        assert!(!h.app.quit_flag().is_raised(), "{meanwhile:?}");
        assert_eq!(
            h.app.status.cur().unwrap().line,
            "the export is being written: the editor closes once it is"
        );
        match meanwhile {
            Meanwhile::Nothing | Meanwhile::Fails => {}
            Meanwhile::Edit => add_load_image(&mut h.app),
            Meanwhile::New => {
                h.app.run_now(AppCommand::New);
                assert_eq!(h.app.status.cur(), None);
            }
        }
        h.settle();
        let quits = meanwhile == Meanwhile::Nothing;
        assert_eq!(h.app.quit_flag().is_raised(), quits, "{meanwhile:?}");
        assert!(h.app.session.awaited.is_none());
        let asks = matches!(
            h.app.session.dialog,
            Some(DocumentDialog::Discard(Waiting {
                transition: PendingTransition::Quit,
                ..
            }))
        );
        assert_eq!(asks, meanwhile == Meanwhile::Edit, "{meanwhile:?}");
        let failed = meanwhile == Meanwhile::Fails;
        assert_eq!(h.app.status.cur().is_some(), failed, "{meanwhile:?}");
        assert_eq!(fs::is_file(&to), !failed, "{meanwhile:?}");
    }
}

/// An edit that adds a Load Image node to the main graph.
fn add_load_image(app: &mut App) {
    let load = Node::from(app.library.cur().by_name("Load Image").unwrap());
    let add = GraphIntent::add_node(Vec2::ZERO, NodeId::unique(), load);
    app.apply_edits([DocumentRequest::edit(GraphId::Main, add)]);
}

/// An idle app waits for nothing. File ▸ Quit raises the quit flag at once, as a clone of it reads,
/// and closes the window as the frame ends.
#[test]
fn a_quit_closes_the_window() {
    let mut h = AppHarness::new(UVec2::new(800, 600));
    assert!(
        !h.ui.frame_app(&mut h.app).repaint_requested,
        "nothing waits"
    );
    assert!(!h.app.is_busy());

    assert!(h.ui.window_commands().is_empty());
    let quit = h.app.quit_flag().clone();
    assert!(!quit.is_raised());
    h.app.run_now(AppCommand::Quit);
    assert!(quit.is_raised(), "a clone sees the quit");
    h.ui.frame_app(&mut h.app);
    assert!(matches!(
        h.ui.window_commands(),
        [WindowCommand::Close(window)] if *window == MAIN_WINDOW
    ));
}

/// A driver's open loads the file and reports a load that fails, also of the open document's
/// own file, which stays open; with unsaved edits it refuses, and a new document too, unless
/// told to discard them.
#[test]
fn a_driven_open_reports_its_load_and_keeps_unsaved_edits() {
    let dir = TempDir::new("darkroom-driven-open");
    let document = dir.join("scene.darkroom");
    save_empty(&document);
    let mut h = AppHarness::new(UVec2::new(800, 600));
    h.app.open_driven(&document, UnsavedEdits::Refuse).unwrap();
    assert_eq!(h.app.session.open.path(), Some(document.as_path()));

    fs::write(&document, b"not a document").unwrap();
    match h.app.open_driven(&document, UnsavedEdits::Refuse) {
        Err(DrivenOpenError::NotOpened { path, line }) => {
            assert_eq!(path, document);
            assert!(line.starts_with("load failed: "), "{line}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        h.app.session.open.path(),
        Some(document.as_path()),
        "still open"
    );

    h.app.session.open.set_dirty(true);
    let unsaved = DrivenOpenError::Unsaved {
        document: Some(document.clone()),
    };
    assert_eq!(
        h.app.open_driven(&document, UnsavedEdits::Refuse),
        Err(unsaved.clone())
    );
    assert_eq!(h.app.new_driven(UnsavedEdits::Refuse), Err(unsaved));
    assert!(h.app.session.open.is_dirty(), "the edits stay");
    h.app.new_driven(UnsavedEdits::Discard).unwrap();
    assert_eq!(h.app.session.open.path(), None, "a discard goes through");
    assert!(!h.app.session.open.is_dirty());
}

/// An app on the driver's host: a scripted Open dialog opens the answered document; with a
/// file store the open is remembered in that file, and with the memory store nothing is
/// written. A file store whose file does not parse sets it aside and remembers the open in a
/// new file; one whose file cannot be read runs as the memory store, so the file stays as it
/// is. The status line says which at launch, until a save of the preferences succeeds.
#[test]
fn a_scripted_open_loads_the_answer_and_the_store_decides_what_persists() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum File {
        Valid,
        Unparsable,
        Unreadable,
    }

    let dir = TempDir::new("darkroom-scripted-open");
    let document = dir.join("scene.darkroom");
    save_empty(&document);
    let preferences_file = dir.join("darkroom.preferences.ron");

    // A file store over a valid file, a memory store, a file store over a file that does not
    // parse, and one over a file that cannot be read, a directory.
    let backup = dir.join("darkroom.preferences.invalid.ron");
    for (store, file) in [
        (
            PreferencesStore::File(preferences_file.clone()),
            File::Valid,
        ),
        (PreferencesStore::Memory, File::Valid),
        (
            PreferencesStore::File(preferences_file.clone()),
            File::Unparsable,
        ),
        (
            PreferencesStore::File(preferences_file.clone()),
            File::Unreadable,
        ),
    ] {
        fs::remove_file(&preferences_file).ok();
        match file {
            File::Valid => {}
            File::Unparsable => fs::write(&preferences_file, b"not ron").unwrap(),
            File::Unreadable => fs::create_dir(&preferences_file).unwrap(),
        }
        let mut dialogs = Dialogs::new(DialogFallback::Refuse);
        dialogs.queue(DialogAnswer::Path(document.clone()));
        let inputs = LaunchInputs {
            preferences: store.clone().open(),
            dialogs,
            ..LaunchInputs::offscreen()
        };
        let mut h = AppHarness::launched(UVec2::new(800, 600), inputs);
        let status = h.app.status.cur().map(|message| message.line.to_owned());
        let says = |words: &str| {
            assert!(
                status.as_deref().is_some_and(|line| line.contains(words)),
                "{file:?}: the status line says {words:?} at launch: {status:?}"
            );
        };
        assert_eq!(h.app.session.open.path(), None, "{file:?}: launched empty");
        h.app.run_now(AppCommand::Open);
        assert_eq!(
            h.app.session.open.path(),
            Some(document.as_path()),
            "{file:?}"
        );
        h.frame();
        match (&store, file) {
            (PreferencesStore::File(_), File::Valid) => assert_eq!(
                store.open().preferences.document_path,
                Some(document.clone()),
                "the file store remembers the open"
            ),
            (PreferencesStore::File(_), File::Unparsable) => {
                assert_eq!(*h.app.preferences.store(), store);
                says(&format!("kept it as '{}'", backup.display()));
                assert_eq!(
                    h.app.status.cur(),
                    None,
                    "the save that remembers the open clears it"
                );
                assert_eq!(fs::read(&backup).unwrap(), b"not ron", "set aside whole");
                assert_eq!(
                    store.clone().open().preferences.document_path,
                    Some(document.clone()),
                    "the new file remembers the open"
                );
            }
            (PreferencesStore::File(_), File::Unreadable) => {
                assert_eq!(*h.app.preferences.store(), PreferencesStore::Memory);
                says("settings are not saved");
                assert!(fs::is_dir(&preferences_file), "the file stays as it was");
                fs::remove_dir(&preferences_file).unwrap();
            }
            (PreferencesStore::Memory, _) => assert!(
                !fs::exists(&preferences_file),
                "the memory store writes nothing"
            ),
        }
    }
}

/// The app, counting its record passes.
#[derive(Debug)]
struct CountedPasses {
    app: App,
    passes: Cell<u32>,
}

impl palantir::App for CountedPasses {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        self.app.update(window, actions, commands);
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        self.passes.update(|passes| passes + 1);
        self.app.record(frame);
    }
}

/// An app over four nodes in a row, all in view at zoom 1, wired a → b, b → c and a → d: 3 wires,
/// of which hiding b leaves 1.
struct Chained {
    counted: CountedPasses,
    /// b, a node with a wire on each side.
    node: NodeId,
}

fn chained(assets: Assets, waker: Waker) -> Chained {
    let mut app = App::offscreen(assets, waker);
    let library = app.library.cur();
    let func = |name| library.by_name(name).expect("a func of the editor's");
    let (brightness, convert) = (func("Brightness / Contrast"), func("Convert"));
    let mut fixture = DocumentFixture::default();
    let a = fixture.add(brightness);
    let [b, c, d] = [(); 3].map(|()| fixture.add(convert));
    for (idx, node) in [a, b, c, d].into_iter().enumerate() {
        fixture = fixture.placed(node, Vec2::new(40.0 + 300.0 * idx as f32, 40.0));
    }
    let output = |func: &Func, node| OutputPort::new(node, func.outputs()[0].id);
    let input = |node| InputPort::new(node, convert.inputs()[0].id);
    fixture.wire(output(brightness, a), input(b));
    fixture.wire(output(convert, b), input(c));
    fixture.wire(output(brightness, a), input(d));
    app.adopt_document(OpenDocument::over(fixture.document));
    Chained {
        counted: CountedPasses {
            app,
            passes: Cell::new(0),
        },
        node: b,
    }
}

fn wires_anchored(app: &App, window: &Window) -> usize {
    use crate::core::document::port_ref::PortRef;

    let session = &app.session;
    let doc = DocCtx {
        app: app.ctx(app.themes.settled(window)),
        open: &session.open,
    };
    let graph_ctx = GraphCtx::of(doc, GraphId::Main);
    let scene = CanvasScenes::of(window, graph_ctx).expect("the canvas recorded");
    let geometry = &scene.geometry;
    let document = session.open.document();
    let view = &document.main_view;
    document
        .graphs
        .main()
        .wiring()
        .bindings()
        .filter_map(|(input, binding)| match binding {
            Binding::Wire(output) => Some((input, *output)),
            Binding::Const(_) => None,
        })
        .filter(|&(input, output)| {
            [PortRef::from(input), PortRef::from(output)]
                .into_iter()
                .all(|port| geometry.center(view, port).is_some())
        })
        .count()
}

/// A window's first frame opens with the warmup, as no frame is on screen to read, so it and
/// the pass past it take the document from no rects to every wire anchored, in two records.
#[test]
fn a_cold_window_anchors_every_wire_in_its_first_frame() {
    use palantir::OffscreenHost;
    use palantir::internals::headless_test_gpu;

    let gpu = headless_test_gpu();
    let target = gpu.target("darkroom.test.cold", UVec2::new(1600, 1000));
    let mut host = OffscreenHost::builder(gpu.handles()).actions().build();
    let Chained { mut counted, .. } = chained(host.assets(), host.window().waker());
    host.frame(target.as_target(), &mut counted);
    assert_eq!(counted.passes.get(), 2, "the warmup and the pass past it");
    assert_eq!(wires_anchored(&counted.app, host.window()), 3);
}

/// What the pointer does on the canvas is on screen in its own frame, by one record: a click on a
/// node's body selects, on bare canvas clears, a right click opens the node's menu, and a drag's
/// latch and stop move a node, or a rubber band.
#[test]
fn the_canvas_answers_the_pointer_in_one_record() {
    use palantir::{Locator, PointerButton};

    use crate::gui::pane::graph_ui::wid;

    let mut ui = test_internals::harness(UVec2::new(1600, 1000));
    let Chained { mut counted, node } = chained(ui.assets(), ui.window().waker());
    let document = counted.app.session.open.document();
    let moved_from = document.main_view.node_placements[&node].pos;
    ui.request_repaint();
    for _ in 0..4 {
        ui.frame_app(&mut counted);
    }
    let selected =
        |counted: &CountedPasses| counted.app.session.open.document().main_view.selected.len();
    let body = wid::body(GraphId::Main, node);
    // The click's release frame, past the press frame the harness runs before it.
    let click = |ui: &mut Harness, counted: &mut CountedPasses, at: Locator, button| {
        ui.advance_past_double_click();
        ui.press(at, button);
        ui.frame_app(counted);
        ui.release(button);
        counted.passes.set(0);
        ui.frame_app(counted);
        counted.passes.get()
    };

    assert_eq!(
        click(&mut ui, &mut counted, body.into(), PointerButton::Left),
        1,
        "a click on a body"
    );
    assert_eq!(selected(&counted), 1, "the click selected");

    let bare = ui.point_in(wid::outer_canvas(GraphId::Main), Vec2::new(4.0, 4.0));
    assert_eq!(
        click(&mut ui, &mut counted, bare.into(), PointerButton::Left),
        1,
        "a click on bare canvas"
    );
    assert_eq!(selected(&counted), 0, "the click cleared it");

    assert_eq!(
        click(&mut ui, &mut counted, body.into(), PointerButton::Right),
        1,
        "a right click on a body"
    );
    assert_eq!(selected(&counted), 1, "the right click selected");
    assert_eq!(ui.widgets(Some("Replace with")).len(), 1, "the menu shows");
    ui.key(Key::Escape);
    ui.frame_app(&mut counted);
    ui.frame_app(&mut counted);

    // The passes of a left drag from `from`'s latch frame and its stop frame.
    let drag = |ui: &mut Harness, counted: &mut CountedPasses, from: Vec2| {
        ui.advance_past_double_click();
        ui.press(from, PointerButton::Left);
        ui.frame_app(counted);
        ui.drag_to(from + Vec2::new(30.0, 20.0));
        counted.passes.set(0);
        ui.frame_app(counted);
        let latch = counted.passes.get();
        ui.release(PointerButton::Left);
        counted.passes.set(0);
        ui.frame_app(counted);
        [latch, counted.passes.get()]
    };
    let footer = ui
        .rect(wid::footer(GraphId::Main, node))
        .expect("the node shows")
        .center();
    assert_eq!(drag(&mut ui, &mut counted, footer), [1, 1], "a node's drag");
    assert_eq!(
        counted
            .app
            .session
            .open
            .document()
            .main_view
            .node_placements[&node]
            .pos,
        moved_from + Vec2::new(30.0, 20.0),
        "the node followed"
    );
    let band = ui.point_in(wid::outer_canvas(GraphId::Main), Vec2::new(4.0, 4.0));
    assert_eq!(drag(&mut ui, &mut counted, band), [1, 1], "a band's drag");

    let title = ui
        .widgets(Some("File"))
        .into_iter()
        .find(|widget| widget.text == "File")
        .expect("the menu bar shows")
        .id;
    assert_eq!(
        click(&mut ui, &mut counted, title.into(), PointerButton::Left),
        1,
        "a click on a menu title"
    );
}

/// A change saves once, however it came: a form's edit in place, then nothing while no choice
/// moves, a resize included, and an edit back saves again. A deleted file shows each write. A
/// failed write does not retry until the next change.
#[test]
fn a_change_saves_once_a_resize_nothing_and_an_edit_back_again() {
    let dir = TempDir::new("darkroom-preferences-saves");
    let file = dir.join("darkroom.preferences.ron");
    let store = PreferencesStore::File(file.clone());
    let inputs = LaunchInputs {
        preferences: store.clone().open(),
        ..LaunchInputs::offscreen()
    };
    let mut h = AppHarness::launched(UVec2::new(800, 600), inputs);
    h.frame();
    assert!(!fs::exists(&file), "a launch writes nothing");

    // The sheet's own checkbox, through a real click.
    h.ui.key(Command::ShowSheet(Sheet::Preferences).chord_keys());
    h.frame();
    h.frame();
    let label = "Ask to save changes";
    let checkbox = |ui: &Harness| {
        ui.widgets(Some(label))
            .first()
            .expect("the sheet shows the checkbox")
            .id
    };
    let id = checkbox(&h.ui);
    h.ui.click(id);
    h.frame();
    assert!(
        !h.app.preferences.cur().confirm_unsaved_changes,
        "the click edited it"
    );
    assert!(
        !store.clone().open().preferences.confirm_unsaved_changes,
        "the edit reached the file"
    );

    fs::remove_file(&file).unwrap();
    h.frame();
    assert!(!fs::exists(&file), "no change, no write");

    let before = h.app.preferences.cur().window;
    h.ui.resize(UVec2::new(900, 700));
    h.frame();
    assert_ne!(
        h.app.preferences.cur().window,
        before,
        "the geometry followed"
    );
    assert!(!fs::exists(&file), "a resize writes nothing");

    h.app.preferences.cur_mut().confirm_unsaved_changes = true;
    h.frame();
    assert!(
        store.open().preferences.confirm_unsaved_changes,
        "the edit back reached the file"
    );

    // A model path also reaches the library that a new node takes its default from.
    let model = dir.join("denoise.onnx");
    h.app.preferences.cur_mut().ml_models.denoise = Some(model.clone());
    h.frame();
    let denoise = h.app.library.cur().by_name("ML Denoise").unwrap();
    assert_eq!(
        denoise.inputs()[1].default_value,
        Some(ConstValue::FsPath(model.to_str().unwrap().to_string())),
    );

    // A failed write reports itself and waits for the next change, not the next frame: a
    // folder in the file's place refuses it, and is gone before the frame that would retry.
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    h.app.preferences.cur_mut().relative_paths = !h.app.preferences.cur().relative_paths;
    h.frame();
    assert!(h.app.status.cur().is_some(), "the failure reports itself");
    fs::remove_dir(&file).unwrap();
    h.frame();
    assert!(!fs::exists(&file), "no retry with no change");
    h.app.preferences.cur_mut().relative_paths = !h.app.preferences.cur().relative_paths;
    h.frame();
    assert!(fs::exists(&file), "the next change writes");
    assert!(h.app.status.cur().is_none(), "and clears the failure");
}

/// A framing row takes the one route a framing has, a command, and lands in the one pass of its
/// click: Zoom to 100% from zoom 2 ends at zoom 1, in that frame.
#[test]
fn a_framing_row_lands_in_its_clicks_frame() {
    use palantir::PointerButton;

    use crate::gui::command::Command;

    let mut ui = test_internals::harness(UVec2::new(1600, 1000));
    let Chained { mut counted, .. } = chained(ui.assets(), ui.window().waker());
    ui.request_repaint();
    for _ in 0..4 {
        ui.frame_app(&mut counted);
    }
    counted
        .app
        .session
        .open
        .document_mut()
        .main_view
        .viewport
        .zoom = 2.0;
    ui.request_repaint();
    ui.frame_app(&mut counted);

    ui.click(wid::zoom_control(GraphId::Main));
    ui.frame_app(&mut counted);
    ui.frame_app(&mut counted);
    let label = Command::ZoomToActual.spec().label;
    let row = ui
        .widgets(Some(label))
        .into_iter()
        .find(|widget| widget.text.starts_with(label))
        .expect("the zoom control lists the row")
        .id;
    ui.press(row, PointerButton::Left);
    ui.frame_app(&mut counted);
    ui.release(PointerButton::Left);
    counted.passes.set(0);
    ui.frame_app(&mut counted);
    assert_eq!(counted.passes.get(), 1);
    let view = &counted.app.session.open.document().main_view;
    assert_eq!(view.viewport.zoom, 1.0, "the framing landed");
}

/// A prompt raised between frames records ahead of the menu bar, so the frame that shows it
/// closes an open menu in its one record pass. Save holds the focus after it, whether a click
/// or the keyboard opened the menu, which leaves the focus on a row of its own.
#[test]
fn a_prompt_over_an_open_menu_takes_one_pass_and_the_focus() {
    for by_keyboard in [false, true] {
        let mut ui = test_internals::harness(UVec2::new(800, 600));
        let mut counted = CountedPasses {
            app: App::offscreen(ui.assets(), ui.window().waker()),
            passes: Cell::new(0),
        };
        counted.app.session.open.set_dirty(true);
        ui.frame_app(&mut counted);
        ui.frame_app(&mut counted);
        let widget = |ui: &Harness, text: &str| {
            ui.widgets(Some(text))
                .into_iter()
                .find(|widget| widget.text == text)
                .unwrap_or_else(|| panic!("no widget reads {text:?}"))
                .id
        };
        let file = widget(&ui, "File");
        if by_keyboard {
            // Tab reaches the first title and shows the ring, so the menu takes focus.
            ui.key(Key::Tab);
            ui.frame_app(&mut counted);
            assert_eq!(ui.window().focused(), Some(file));
            ui.key(Key::Enter);
        } else {
            ui.click(file);
        }
        ui.frame_app(&mut counted);
        ui.frame_app(&mut counted);
        assert_eq!(ui.widgets(Some("Save As")).len(), 1, "the menu is open");
        assert_eq!(
            ui.window().focused().is_some_and(|focus| focus != file),
            by_keyboard,
            "by keyboard {by_keyboard}: the keyboard's menu takes the focus"
        );

        counted.app.hand_over(PathBuf::from("/tmp/handed.darkroom"));
        ui.request_repaint();
        counted.passes.set(0);
        ui.frame_app(&mut counted);
        assert_eq!(counted.passes.get(), 1, "by keyboard {by_keyboard}");
        assert_eq!(ui.widgets(Some("Save As")).len(), 0, "the menu closed");
        assert_eq!(
            ui.window().focused(),
            Some(widget(&ui, "Save")),
            "by keyboard {by_keyboard}: Return presses Save"
        );
        ui.click(part_wid("discard", "cancel"));
        ui.frame_app(&mut counted);
        assert!(
            counted.app.session.dialog.is_none(),
            "by keyboard {by_keyboard}: the closed menu left nothing over the prompt"
        );
        assert!(counted.app.session.open.is_dirty());
    }
}

/// An Undo that brings a node back shows it with all its wires in its own frame, from the keyboard
/// and as a command run between frames: it lands ahead of the record, whose second pass draws the
/// wires at the rects of the first.
#[test]
fn a_node_and_its_wires_appear_together_after_an_undo() {
    use scenarium::GraphId;

    use crate::gui::command::Command;
    use crate::gui::pane::graph_ui::wid;

    let mut ui = test_internals::harness(UVec2::new(1600, 1000));
    let Chained { mut counted, node } = chained(ui.assets(), ui.window().waker());
    ui.request_repaint();
    for _ in 0..4 {
        ui.frame_app(&mut counted);
    }
    assert_eq!(wires_anchored(&counted.app, ui.window()), 3);
    // The node's body, which a hidden node does not list; a delete and its undo keep the id.
    let body = |ui: &Harness| {
        ui.widgets(None)
            .into_iter()
            .find(|widget| widget.id == wid::body(GraphId::Main, node))
    };

    let delete = |ui: &mut Harness, counted: &mut CountedPasses| {
        let shown = body(ui).expect("the node shows").id;
        // A second click in the span would open the title's rename editor, which takes the key.
        ui.advance_past_double_click();
        ui.click(shown);
        ui.frame_app(counted);
        // Off the node, whose return under the pointer would ask a frame for its hover.
        ui.hover(Vec2::new(800.0, 700.0));
        ui.key(Command::Delete.chord_keys());
        for _ in 0..2 {
            ui.frame_app(counted);
        }
        assert!(body(ui).is_none(), "deleted");
        let document = counted.app.session.open.document();
        assert!(document.graphs.main().find(node).is_none());
    };

    for by_keyboard in [true, false] {
        delete(&mut ui, &mut counted);
        assert_eq!(
            wires_anchored(&counted.app, ui.window()),
            1,
            "the other wire"
        );
        if by_keyboard {
            ui.key(Command::Undo.chord_keys());
        } else {
            counted.app.undo_now();
            ui.request_repaint();
        }
        counted.passes.set(0);
        let report = ui.frame_app(&mut counted);
        assert_eq!(counted.passes.get(), 2, "by keyboard {by_keyboard}");
        assert!(body(&ui).is_some(), "by keyboard {by_keyboard}");
        assert_eq!(
            wires_anchored(&counted.app, ui.window()),
            3,
            "by keyboard {by_keyboard}"
        );
        assert!(!report.repaint_requested, "by keyboard {by_keyboard}");
    }
}

/// File ▸ Pack Resources copies the file a Load Image node reads into the document's
/// resources folder and points its path there, as one undo entry, once the copies are made: a
/// second command until then is refused, and an input given another file meanwhile keeps it. New,
/// a cancel and a Save As each stop a pack, which then edits nothing. An untitled document has no
/// folder, so the command only says so.
#[test]
fn pack_resources_points_the_paths_at_the_copies_as_one_edit() {
    use scenarium::{ConstValue, InputPort, Node, PortId};

    use crate::core::document::Document;
    use crate::core::document::graph_view::NodePlacement;

    let mut h = AppHarness::new(UVec2::new(800, 600));
    h.app.run_now(AppCommand::PackResources);
    assert!(
        h.app
            .status
            .cur()
            .is_some_and(|message| message.line.contains("save the document first")),
        "{:?}",
        h.app.status.cur()
    );

    let dir = TempDir::new("darkroom-pack-resources");
    let picture = dir.join("pic.tiff");
    fs::write(&picture, b"tiff bytes").unwrap();
    let library = h.app.library.cur();
    let load = library.by_name("Load Image").unwrap();
    let mut scene = Document::default();
    let path = picture.to_str().unwrap().to_owned();
    let [port, repointed] = [(); 2].map(|()| {
        let node_id = scene.graphs.main_mut().add(Node::from(load));
        scene
            .main_view
            .node_placements
            .insert(node_id, NodePlacement::default());
        let port = InputPort::new(node_id, PortId::new(1));
        scene
            .graphs
            .main_mut()
            .set_input_binding(port, Binding::Const(ConstValue::FsPath(path.clone())));
        port
    });
    let document = dir.join("scene.darkroom");
    save(&scene, library, &document);
    h.app.open_driven(&document, UnsavedEdits::Refuse).unwrap();

    h.app.run_now(AppCommand::PackResources);
    assert!(h.app.is_busy());
    assert!(h.app.status.cur().is_none());
    h.app.run_now(AppCommand::PackResources);
    assert!(
        h.app
            .status
            .cur()
            .is_some_and(|message| message.line.contains("being packed")),
        "{:?}",
        h.app.status.cur()
    );
    let other = Binding::Const(ConstValue::FsPath("/other.tiff".to_owned()));
    h.app.apply_edits([DocumentRequest::edit(
        GraphId::Main,
        GraphIntent::SetInput {
            input: repointed,
            to: Some(other.clone()),
        },
    )]);
    h.settle();
    assert!(
        h.app.status.cur().is_none(),
        "the refusal left with the job"
    );
    let copy = dir
        .join("scene.darkroom-resources")
        .join(blake3::hash(b"tiff bytes").to_hex().as_str())
        .join("pic.tiff");
    let bound_at = |app: &App, port| {
        app.session
            .open
            .document()
            .graphs
            .main()
            .wiring()
            .binding(port)
            .unwrap()
            .clone()
    };
    let bound = |app: &App| bound_at(app, port);
    assert_eq!(bound_at(&h.app, repointed), other);
    assert_eq!(
        bound(&h.app),
        Binding::Const(ConstValue::FsPath(copy.to_str().unwrap().to_owned()))
    );
    assert_eq!(fs::read(&copy).unwrap(), b"tiff bytes");
    h.app.undo_now();
    assert_eq!(bound(&h.app), Binding::Const(ConstValue::FsPath(path)));

    // A file that is gone stays where the node says, and is named.
    let lost = dir.join("lost.tiff").to_str().unwrap().to_owned();
    let binding = Binding::Const(ConstValue::FsPath(lost.clone()));
    h.app.apply_edits([DocumentRequest::edit(
        GraphId::Main,
        GraphIntent::set_input(repointed, binding.clone()),
    )]);
    h.app.run_now(AppCommand::PackResources);
    h.settle();
    assert_eq!(bound_at(&h.app, repointed), binding);
    let said = h.app.status.cur().unwrap().line.to_owned();
    assert_eq!(said, format!("1 file was not packed: {lost} is missing"));
    h.app.undo_now();
    h.app.undo_now();

    // A pack that was cancelled is still ending as another is asked for: the word of the refusal
    // goes with it.
    h.app.run_now(AppCommand::PackResources);
    h.app.run_now(AppCommand::CancelJob);
    h.app.run_now(AppCommand::PackResources);
    assert!(h.app.status.cur().is_some());
    h.settle();
    assert!(h.app.status.cur().is_none());

    // The copies would lie beside the old file. A plain save moves nothing.
    let unpacked = bound(&h.app);
    h.app.run_now(AppCommand::PackResources);
    h.app.run_now(AppCommand::Save);
    assert_eq!(h.app.status.cur(), None);
    h.app
        .dialogs
        .queue(DialogAnswer::Path(dir.join("moved.darkroom")));
    h.app.run_now(AppCommand::SaveAs);
    h.settle();
    assert!(
        h.app
            .status
            .cur()
            .is_some_and(|message| message.line.starts_with("the pack stopped")),
        "{:?}",
        h.app.status.cur()
    );
    assert_eq!(bound(&h.app), unpacked);

    h.app.run_now(AppCommand::PackResources);
    h.app.perform(Waiting::new(PendingTransition::New));
    h.settle();
    assert!(h.app.session.open.document().graphs.main().is_empty());
    assert!(!h.app.session.open.can_undo());
}

/// Raise each dialog over the open document: the prompt, the export of `compound` and the replace
/// of the `Preview` it holds.
fn raise(app: &mut App, dialog: &str, compound: CompoundId) {
    match dialog {
        "discard" => {
            app.session.open.set_dirty(true);
            app.run_now(AppCommand::New);
        }
        "export" => app.run_now(AppCommand::Export { compound }),
        "replace" => {
            let graph = GraphId::Compound(compound);
            let node_id = preview_in(app, compound);
            let with = Node::from(app.library.cur().by_name("Load Image").unwrap());
            app.run_now(AppCommand::ProposeReplace {
                graph,
                node_id,
                with: Box::new(with),
            });
        }
        other => panic!("no dialog {other}"),
    }
}

fn preview_in(app: &App, compound: CompoundId) -> NodeId {
    let graphs = &app.session.open.document().graphs;
    graphs
        .graph(GraphId::Compound(compound))
        .iter()
        .find(|node| node.func_id().is_some())
        .expect("the compound holds the preview")
        .node_id
}

/// A document whose one compound, `Inner`, holds a `Preview` and sits in no tab.
fn preview_in_a_compound(library: &Library, compound: CompoundId) -> OpenDocument {
    let mut document = Document::default();
    let mut inner = Compound::new("Inner", Interface::default());
    inner
        .graph
        .add_func_node(library.by_name("Preview").unwrap());
    insert_compound(&mut document, compound, inner);
    OpenDocument::over(document)
}

/// A dialog goes with the document it asks about: a driver's open over each leaves none up, and
/// the next frame shows none. A newer dialog replaces the one up: a file handed over with unsaved
/// edits puts the prompt in the export's place.
#[test]
fn a_dialog_goes_with_its_document() {
    let dir = TempDir::new("darkroom-dialog-document");
    let next = dir.join("next.darkroom");
    save_empty(&next);
    let compound = CompoundId::from_u128(1);
    let mut h = AppHarness::new(UVec2::new(1200, 800));
    for dialog in ["discard", "export", "replace"] {
        let open = preview_in_a_compound(h.app.library.cur(), compound);
        h.app.adopt_document(open);
        raise(&mut h.app, dialog, compound);
        let title = part_wid(dialog, "title");
        h.frame();
        h.frame();
        assert!(h.ui.rect(title).is_some(), "{dialog} is up");
        h.app.open_driven(&next, UnsavedEdits::Discard).unwrap();
        assert!(h.app.session.dialog.is_none(), "{dialog}");
        h.frame();
        assert!(h.ui.rect(title).is_none(), "{dialog} is gone");
    }

    let open = preview_in_a_compound(h.app.library.cur(), compound);
    h.app.adopt_document(open);
    raise(&mut h.app, "export", compound);
    h.app.session.open.set_dirty(true);
    h.app.open_document_at(next.clone());
    assert!(
        matches!(
            &h.app.session.dialog,
            Some(DocumentDialog::Discard(Waiting {
                    transition: PendingTransition::OpenAt(path),
                    ..
                })) if *path == next
        ),
        "{:?}",
        h.app.session.dialog
    );
}

/// A Replace confirmed in a compound locked while its dialog was up is refused in the click's
/// frame, its reason on the status line; one that lands leaves no run owed past its frame.
#[test]
fn a_confirmed_replace_lands_or_says_why_in_its_own_frame() {
    let compound = CompoundId::from_u128(1);
    for locked in [true, false] {
        let mut ui = test_internals::harness(UVec2::new(1200, 800));
        let mut counted = CountedPasses {
            app: App::offscreen(ui.assets(), ui.window().waker()),
            passes: Cell::new(0),
        };
        let open = preview_in_a_compound(counted.app.library.cur(), compound);
        counted.app.adopt_document(open);
        raise(&mut counted.app, "replace", compound);
        for _ in 0..3 {
            ui.request_repaint();
            ui.frame_app(&mut counted);
        }
        let document = counted.app.session.open.document_mut();
        document.sides.get_mut(&compound).unwrap().marks.locked = locked;
        ui.request_repaint();
        ui.frame_app(&mut counted);
        ui.key(Key::Enter);
        counted.passes.set(0);
        ui.frame_app(&mut counted);
        assert_eq!(counted.passes.get(), 1);
        let app = &mut counted.app;
        assert!(app.session.dialog.is_none(), "answered");
        let refusal = EditRefusal::ReadOnly {
            why: ReadOnly::Locked,
        };
        assert_eq!(
            app.status.cur().map(|message| message.line.to_owned()),
            locked.then(|| refusal.to_string())
        );
        let held = app
            .session
            .open
            .document()
            .graphs
            .graph(GraphId::Compound(compound));
        let load = app.library.cur().by_name("Load Image").unwrap();
        assert_eq!(
            held.iter().any(|node| node.func_id() == Some(load.id())),
            !locked
        );
    }
}

/// A warning about an edit stands until the next thing the person does: an edit that lands, a
/// selection among them, or a run asked for. A refusal after a refusal keeps its line, and an
/// undo that names a graph no tab shows keeps its own past the next idle frame.
#[test]
fn a_warning_about_an_edit_stands_until_the_next_act() {
    use scenarium::Boundary;

    let compound = CompoundId::from_u128(1);
    let mut h = AppHarness::new(UVec2::new(1200, 800));
    let open = preview_in_a_compound(h.app.library.cur(), compound);
    h.app.adopt_document(open);
    let edit = |app: &mut App, graph, intent| {
        app.apply_edits([DocumentRequest::edit(graph, intent)]);
        app.run_commands(&mut Commands::default());
        app.status.cur().map(|message| message.line.to_owned())
    };
    let add = || GraphIntent::add_node(Vec2::ZERO, NodeId::unique(), Node::from(Boundary::Inputs));
    let inside = GraphId::Compound(compound);
    let lock = |app: &mut App, locked| {
        let document = app.session.open.document_mut();
        document.sides.get_mut(&compound).unwrap().marks.locked = locked;
    };
    let refused = Some(
        EditRefusal::ReadOnly {
            why: ReadOnly::Locked,
        }
        .to_string(),
    );

    lock(&mut h.app, true);
    assert_eq!(edit(&mut h.app, inside, add()), refused);
    assert_eq!(edit(&mut h.app, inside, add()), refused);
    let select = GraphIntent::SetSelection {
        to: BTreeSet::from([ItemId::Node(preview_in(&h.app, compound))]),
    };
    assert_eq!(edit(&mut h.app, inside, select), None, "a selection landed");

    assert_eq!(edit(&mut h.app, inside, add()), refused);
    h.app
        .run_now(AppCommand::Run(RunCommand::Ask(RunAsk::Sinks)));
    assert_eq!(h.app.status.cur(), None, "a run asked for");

    lock(&mut h.app, false);
    assert_eq!(edit(&mut h.app, inside, add()), None);
    h.app.undo_now();
    h.ui.request_repaint();
    h.ui.frame_app(&mut h.app);
    assert_eq!(
        h.app.status.cur().map(|message| message.line),
        Some("undid an edit in compound \"Inner\", which no tab shows")
    );

    let lock = CompoundIntent::SetMark {
        id: compound,
        to: Mark::Locked(true),
    };
    h.app.apply_edits([DocumentRequest::Compound(lock)]);
    h.app.run_commands(&mut Commands::default());
    assert_eq!(h.app.status.cur(), None);
    h.app.undo_now();
    assert_eq!(
        h.app.status.cur().map(|message| message.line),
        Some("undid an edit in compound \"Inner\", which no tab shows"),
        "a mark beside the definition is an edit of it"
    );
}

/// A warning takes itself down ten seconds after the frame that showed it first, and an error waits
/// for its cross.
#[test]
fn a_warning_leaves_by_itself_and_an_error_by_its_cross() {
    let mut h = AppHarness::new(UVec2::new(1200, 800));
    h.ui.frame_app(&mut h.app);
    h.app
        .status
        .error(StatusFamily::Document, "save failed".to_owned());
    h.app.status.warn(StatusFamily::Edit, "refused".to_owned());
    h.ui.frame_app(&mut h.app);
    let standing = |app: &App| app.status.standing().map(|m| m.family).collect::<Vec<_>>();
    let both = [StatusFamily::Document, StatusFamily::Edit];
    h.ui.advance(Duration::from_millis(9_900));
    h.ui.frame_app(&mut h.app);
    assert_eq!(standing(&h.app), both);
    h.ui.advance(Duration::from_millis(200));
    h.ui.frame_app(&mut h.app);
    assert_eq!(standing(&h.app), [StatusFamily::Document]);
    h.app.run_now(AppCommand::CloseNote(StatusFamily::Document));
    assert_eq!(standing(&h.app), []);
}

/// A compound that follows the library takes the library's definition as the scan lands, the
/// constant its new interface has no port for kept as a ghost, which the frame ends saying; and
/// as a document opens after the scan, as one undo entry. A follower in sync leaves its document
/// clean. A publish then puts this document's definition in the library, and is refused over a file
/// that changed since the scan.
#[test]
fn a_follower_updates_on_the_scan_and_as_a_document_opens() {
    use scenarium::{DataType, GraphSet, InputDecl, InputPort, Numbered, PortId, Ports};

    use crate::core::document::sync_state::Synced;

    let dir = TempDir::new("darkroom-follow-on-open");
    let folder = dir.join("library");
    fs::create_dir(&folder).unwrap();
    let compound = CompoundId::from_u128(1);
    let input = PortId::new(1);
    let ours = Compound::new(
        "Denoise",
        Interface::new(Ports {
            inputs: vec![Numbered::new(
                input,
                InputDecl::optional("amount", DataType::Int),
            )],
            outputs: vec![],
        }),
    );
    let theirs = Compound::new("Denoise", Interface::default());
    let save = |document: Document, path: &Path| save(&document, &Library::default(), path);
    save(
        library_file(compound, theirs.clone()),
        &folder.join("lib.darkroom"),
    );
    let digest = |graphs: &GraphSet| graphs.digest(compound);
    let following = |held: &Compound, amount: Option<i64>| {
        let mut document = holding(compound, held.clone());
        let synced = Synced::level(&document.graphs, compound);
        let side = document.sides.get_mut(&compound).unwrap();
        side.marks.follows = true;
        side.marks.synced = Some(synced);
        let node = add_instance(&mut document, compound);
        if let Some(amount) = amount {
            document.graphs.main_mut().set_input_binding(
                InputPort::new(node, input),
                Binding::Const(ConstValue::Int(amount)),
            );
        }
        document
    };
    let line = |app: &App| app.status.cur().map(|message| message.line.to_owned());

    let mut h = AppHarness::new(UVec2::new(800, 600));
    h.app
        .adopt_document(OpenDocument::over(following(&ours, Some(3))));
    h.app.preferences.cur_mut().library_folder = Some(folder);
    h.settle();
    let library = h.app.library_scan.library().entry(compound).unwrap().digest;
    assert_eq!(digest(&h.app.session.open.document().graphs), library);
    let standing: Vec<&str> = h.app.status.standing().map(|noted| noted.line).collect();
    assert_eq!(
        standing,
        [
            "the update kept 1 binding(s) its ports no longer hold as ghosts",
            "updated 1 followed compound(s) from the library",
        ]
    );

    let behind = following(&ours, None);
    let synced = digest(&behind.graphs);
    assert_ne!(synced, library);
    save(behind, &dir.join("behind.darkroom"));
    save(following(&theirs, None), &dir.join("level.darkroom"));
    h.app
        .open_driven(&dir.join("behind.darkroom"), UnsavedEdits::Discard)
        .unwrap();
    assert_eq!(digest(&h.app.session.open.document().graphs), library);
    assert_eq!(
        line(&h.app).as_deref(),
        Some("updated 1 followed compound(s) from the library")
    );
    h.app.undo_now();
    assert_eq!(
        digest(&h.app.session.open.document().graphs),
        synced,
        "one entry"
    );
    assert!(!h.app.session.open.can_undo());
    h.app
        .open_driven(&dir.join("level.darkroom"), UnsavedEdits::Discard)
        .unwrap();
    assert!(!h.app.session.open.is_dirty(), "in sync already");

    // A publish writes the file, records both sides' digests, and has the folder read again.
    let mut mine = following(&ours, None);
    mine.sides.get_mut(&compound).unwrap().marks.follows = false;
    h.app.adopt_document(OpenDocument::over(mine));
    h.app.run_now(AppCommand::Publish { compound });
    // `None` while the library is outdated.
    let listed = |app: &App| {
        let entry = app.library_scan.library().entry(compound);
        entry.map(|entry| entry.digest)
    };
    h.settle();
    assert_ne!(listed(&h.app), Some(library));
    let document = h.app.session.open.document();
    assert_eq!(listed(&h.app), Some(digest(&document.graphs)));
    assert_eq!(
        document.sides[&compound].marks.synced,
        Some(Synced::level(&document.graphs, compound))
    );
    assert_eq!(line(&h.app), None);

    // The file moved since the scan: the publish says so and has the folder read again, and what
    // it said stands past the scan.
    let ours = listed(&h.app);
    let file = library_file(compound, theirs);
    let shared = h.app.preferences.cur().library_folder.clone().unwrap();
    save(file, &shared.join("lib.darkroom"));
    h.app.run_now(AppCommand::Publish { compound });
    let moved = PublishError::Moved {
        path: shared.join("lib.darkroom"),
    };
    assert_eq!(line(&h.app), Some(moved.to_string()));
    h.settle();
    assert!(listed(&h.app).is_some());
    assert_ne!(listed(&h.app), ours);
    assert_eq!(line(&h.app), Some(moved.to_string()));

    // A file gone since the scan: the publish says it does not load, and the folder is read again.
    fs::remove_file(shared.join("lib.darkroom")).unwrap();
    h.app.run_now(AppCommand::Publish { compound });
    let gone = PublishError::from(document_file::load(&shared.join("lib.darkroom")).unwrap_err());
    assert!(matches!(gone, PublishError::Load(_)), "{gone:?}");
    let gone = ErrorChain::new(&gone).to_string();
    assert_eq!(line(&h.app), Some(gone.clone()));
    h.settle();
    assert_eq!(listed(&h.app), None);
    assert_eq!(line(&h.app), Some(gone));
}

/// Unsaved work a crashed session left is asked about at the next launch, over whatever document
/// opens meanwhile and once each question about that document is answered. Restore opens it unsaved
/// under its own path, and the old copy goes once this session's own holds the work; a quit leaves
/// nothing. Discard asks about the next copy, with Return on Restore again, and Later leaves the
/// copy for the launch after.
#[test]
fn unsaved_work_of_a_crashed_session_is_offered_and_restored() {
    let dir = TempDir::new("darkroom-recover");
    let folder = dir.join("recovery");
    let path = dir.join("scene.darkroom");
    let mut lost = OpenDocument::new_document();
    lost.set_path(path.clone());
    lost.set_dirty(true);
    // The older of two, discarded below.
    let mut other = OpenDocument::new_document();
    other.set_dirty(true);
    leave_behind(&folder, &other, Duration::from_secs(1000));
    leave_behind(&folder, &lost, Duration::from_secs(2000));

    let mut h = AppHarness::recovering(UVec2::new(1200, 800), &folder);
    let title = |ui: &Harness, named: &str| !ui.widgets(Some(named)).is_empty();
    h.frame();
    h.frame();
    assert!(title(&h.ui, "scene.darkroom"), "the newest first");
    let desktop = dir.join("desktop.darkroom");
    save_empty(&desktop);
    h.app.session.open.set_dirty(true);
    h.app.open_document_at(desktop.clone());
    h.frame();
    h.frame();
    assert!(!title(&h.ui, "scene.darkroom"), "the prompt in its place");
    h.ui.click(part_wid("discard", "discard"));
    h.frame();
    assert_eq!(h.app.session.open.path(), Some(desktop.as_path()));
    h.frame();
    assert!(title(&h.ui, "scene.darkroom"), "asked again");
    h.ui.key(Key::Enter);
    h.frame();
    assert!(!asks(&h.app));
    assert_eq!(h.app.session.open.path(), Some(path.as_path()));
    assert_eq!(h.app.session.open.document(), lost.document());
    assert!(h.app.session.open.is_dirty());
    let recovery = h.app.recovery.as_mut().unwrap().own_mut();
    recovery.finish_write();
    assert!(!recovery.holds_restored());
    assert_eq!(
        copies(&folder),
        2,
        "this session's, and the one not answered"
    );
    h.app.quit();
    assert_eq!(copies(&folder), 1);
    drop(h.app);

    leave_behind(&folder, &lost, Duration::from_secs(500));
    let mut h = AppHarness::recovering(UVec2::new(1200, 800), &folder);
    h.frame();
    h.frame();
    assert!(title(&h.ui, "a new document"));
    h.ui.click(part_wid("recover", "discard"));
    h.frame();
    h.frame();
    assert!(title(&h.ui, "scene.darkroom"), "then the older");
    assert_eq!(copies(&folder), 1);
    h.ui.click(part_wid("recover", "later"));
    h.frame();
    assert!(!asks(&h.app));
    h.app.quit();
    drop(h.app);
    assert_eq!(copies(&folder), 1, "for the launch after");

    let mut h = AppHarness::recovering(UVec2::new(1200, 800), &folder);
    h.frame();
    h.frame();
    assert!(title(&h.ui, "scene.darkroom"), "asked again");
    h.ui.key(Key::Enter);
    h.frame();
    assert_eq!(h.app.session.open.path(), Some(path.as_path()));
    assert!(h.app.session.open.is_dirty());
    h.app.end_recovery();
    drop(h.app);
    assert_eq!(copies(&folder), 0);
    drop(Recovery::open(&folder, wake::internals::noop()).unwrap());
    let names: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["folder.lock"]);
}

/// A driven window's app asks nothing about what a crashed session left, and keeps a copy of its
/// own beside it; the next ordinary launch is offered both, the newest first.
#[test]
fn a_driven_app_leaves_the_copies_to_the_next_launch() {
    let dir = TempDir::new("darkroom-recover-driven");
    let folder = dir.join("recovery");
    let mut lost = OpenDocument::new_document();
    lost.set_path(path::absolute("scene.darkroom").unwrap());
    lost.set_dirty(true);
    leave_behind(&folder, &lost, Duration::from_secs(1000));

    let mut h = AppHarness::with_copies(UVec2::new(1200, 800), &folder, LeftCopies::Leave);
    h.frame();
    h.frame();
    assert!(!asks(&h.app));
    assert_eq!(copies(&folder), 1);
    h.app.session.open.set_dirty(true);
    h.frame();
    h.app.recovery.as_mut().unwrap().own_mut().finish_write();
    assert_eq!(copies(&folder), 2);
    // As a kill ends it.
    drop(h.app);

    let mut h = AppHarness::recovering(UVec2::new(1200, 800), &folder);
    for (named, left) in [("a new document", 1), ("scene.darkroom", 0)] {
        h.frame();
        h.frame();
        assert!(!h.ui.widgets(Some(named)).is_empty(), "{named}");
        h.ui.click(part_wid("recover", "discard"));
        h.frame();
        assert_eq!(copies(&folder), left, "{named}");
    }
    assert!(!asks(&h.app));
}

/// A restored document still knows the version of the file it was read from: a save over a newer
/// one asks first.
#[test]
fn a_restored_document_asks_before_it_writes_over_a_newer_file() {
    let dir = TempDir::new("darkroom-recover-conflict");
    let folder = dir.join("recovery");
    let scene = dir.join("scene.darkroom");
    save_empty(&scene);
    let mut lost = OpenDocument::load(scene.clone(), &Library::default())
        .unwrap()
        .open;
    lost.set_dirty(true);
    leave_behind(&folder, &lost, Duration::from_secs(1000));
    fs::write(&scene, b"newer").unwrap();

    let mut h = AppHarness::recovering(UVec2::new(1200, 800), &folder);
    h.press("recover", "restore");
    assert_eq!(h.app.session.open.path(), Some(scene.as_path()));
    h.app.run_now(AppCommand::Save);
    assert!(matches!(
        h.app.session.dialog,
        Some(DocumentDialog::Conflict(_))
    ));
    assert_eq!(fs::read(&scene).unwrap(), b"newer");
}

/// A recovery folder that cannot be made leaves the session without a copy, which edits and quits
/// as any other.
#[test]
fn a_session_runs_with_no_recovery_folder() {
    let dir = TempDir::new("darkroom-recover-nowhere");
    let file = dir.join("file");
    fs::write(&file, b"in the way").unwrap();
    let mut h = AppHarness::recovering(UVec2::new(800, 600), &file.join("recovery"));
    assert!(h.app.recovery.is_none());
    let line = h.app.status.cur().expect("the failure stands").line;
    let start = "unsaved work has no recovery copy in this session: ";
    assert!(line.starts_with(start), "{line}");
    assert!(!asks(&h.app));
    h.app.session.open.set_dirty(true);
    h.frame();
    h.app.quit();
    assert!(h.app.quit_flag().is_raised());
}

/// A recovery copy that is not written says so on the status line until one is, or until nothing is
/// unsaved; a copy that does not load is counted there.
#[test]
fn a_recovery_copy_that_fails_says_so() {
    let dir = TempDir::new("darkroom-recover-fails");
    let folder = dir.join("recovery");
    fs::create_dir(&folder).unwrap();
    let broken = "00000000-0000-4000-8000-000000000001.ron";
    fs::write(folder.join(broken), b"no copy").unwrap();
    let mut h = AppHarness::recovering(UVec2::new(800, 600), &folder);
    let line = |app: &App| app.status.cur().map(|message| message.line.to_owned());
    let unread = format!("1 recovery copy in {} was not read", folder.display());
    assert_eq!(line(&h.app).as_ref(), Some(&unread));

    let failed = |app: &App| {
        line(app).is_some_and(|line| line.starts_with("the recovery copy was not written: "))
    };
    let write = |h: &mut AppHarness| {
        // Past the interval, so a write is due.
        h.ui.advance(Duration::from_secs(31));
        h.frame();
        h.app.recovery.as_mut().unwrap().own_mut().finish_write();
        h.frame();
    };
    let own = h
        .app
        .recovery
        .as_mut()
        .unwrap()
        .own_mut()
        .file()
        .to_path_buf();
    h.app.session.open.set_dirty(true);
    write(&mut h);
    assert!(fs::is_file(&own));
    assert_eq!(line(&h.app), Some(unread), "a good write does not hide it");

    fs::remove_file(&own).unwrap();
    fs::create_dir(&own).unwrap();
    h.app.session.open.touch_definition();
    write(&mut h);
    assert!(failed(&h.app), "{:?}", line(&h.app));
    fs::remove_dir(&own).unwrap();
    write(&mut h);
    assert_eq!(line(&h.app), None);
    assert!(fs::is_file(&own));

    fs::remove_file(&own).unwrap();
    fs::create_dir(&own).unwrap();
    h.app.session.open.touch_definition();
    write(&mut h);
    assert!(failed(&h.app), "{:?}", line(&h.app));
    h.app.session.open.set_dirty(false);
    h.frame();
    assert_eq!(line(&h.app), None, "nothing left to lose");
}

/// An export writes a document of the compound: plain with its path stripped, or an archive with
/// the ticked path's file inside. One that cannot be written says why on the status line, and one
/// that is leaves it empty.
#[test]
fn an_export_writes_its_file_and_says_what_stopped_it() {
    let dir = TempDir::new("darkroom-app-export");
    let picture = dir.join("pic.tiff");
    fs::write(&picture, b"tiff bytes").unwrap();
    let compound = CompoundId::from_u128(1);
    for (ticked, name, written) in [
        (false, "plain.darkroom", true),
        (true, "bundled.darkroomz", true),
        (false, "absent/plain.darkroom", false),
    ] {
        let mut h = AppHarness::new(UVec2::new(1200, 800));
        let library = h.app.library.cur();
        let load = library.by_name("Load Image").unwrap();
        let mut inner = Compound::new("Inner", Interface::default());
        let node_id = inner.graph.add_func_node(load);
        let port = InputPort::new(node_id, PortId::new(1));
        let path = picture.to_str().unwrap().to_owned();
        inner
            .graph
            .set_input_binding(port, Binding::Const(ConstValue::FsPath(path)));
        let mut document = Document::default();
        insert_compound(&mut document, compound, inner);
        h.app.adopt_document(OpenDocument::over(document));

        raise(&mut h.app, "export", compound);
        for _ in 0..2 {
            h.frame();
        }
        if ticked {
            h.ui.click(bundle_wid(0));
            h.frame();
        }
        let to = dir.join(name);
        h.app.dialogs.queue(DialogAnswer::Path(to.clone()));
        h.press("export", "export");
        h.settle();
        assert_eq!(h.app.status.cur().is_none(), written, "{name}");
        assert_eq!(fs::is_file(&to), written, "{name}");
        if !written {
            let failure = h.app.status.cur().map(|message| message.line.to_owned());
            h.app.perform(Waiting::new(PendingTransition::New));
            let line = h.app.status.cur().map(|message| message.line.to_owned());
            assert_eq!(line, failure, "a new document hides no failure");
            continue;
        }
        let loaded = OpenDocument::load(to, h.app.library.cur()).unwrap();
        let held = loaded
            .open
            .document()
            .graphs
            .graph(GraphId::Compound(compound));
        let bound = held.wiring().binding(port).map(|binding| match binding {
            Binding::Const(ConstValue::FsPath(path)) => fs::read(Path::new(path)).unwrap(),
            other => panic!("a path was bound: {other:?}"),
        });
        assert_eq!(bound, ticked.then(|| b"tiff bytes".to_vec()), "{name}");
    }
}

/// Each dialog starts where what it asks about lies: beside the document, on its name or one made
/// of it where it saves, and a path's pick at the path the port holds.
#[test]
fn each_dialog_starts_at_what_it_asks_about() {
    use crate::gui::dialogs::dialog_start::DialogStart;
    use crate::gui::frame::app_command::ViewCommand;

    let dir = TempDir::new("darkroom-dialog-starts");
    let scene = dir.join("s.darkroom");
    let compound = CompoundId::from_u128(1);
    let mut h = AppHarness::new(UVec2::new(1200, 800));
    let library = h.app.library.cur();
    let mut fixture = DocumentFixture::default();
    let load = library.by_name("Load Image").unwrap();
    let port = InputPort::new(fixture.add(load), PortId::new(1));
    let named = Compound::new("A/B", Interface::default());
    insert_compound(&mut fixture.document, compound, named);
    h.app.adopt_document(OpenDocument::over(fixture.document));

    let started = |app: &mut App, command: AppCommand| {
        app.dialogs.queue(DialogAnswer::Cancel);
        app.run_now(command);
        app.dialogs.last_start.take().expect("a dialog was asked")
    };
    let save_as = || AppCommand::SaveAs;
    let save_image = || AppCommand::View(ViewCommand::SaveImage);
    let pick = |path_type| {
        let target = ConstTarget::Input {
            graph: GraphId::Main,
            port,
        };
        AppCommand::PickPath(PathPick { target, path_type })
    };
    let kind = scenarium::FileKindId::from_u128(1);
    let mode = FileMode::Open;
    let file = PathType::File { kind, mode };

    let named = |name: &str| DialogStart::default().named(name);
    assert_eq!(started(&mut h.app, save_as()), named("Untitled.darkroom"));
    assert_eq!(started(&mut h.app, save_image()), named("Untitled.png"));
    assert_eq!(started(&mut h.app, pick(file)), DialogStart::default());

    h.app.save_document(&scene, Overwrite::Always, None);
    let beside = DialogStart::within(Some(dir.path()));
    let named = |name: &str| beside.clone().named(name);
    assert_eq!(started(&mut h.app, save_as()), named("s.darkroom"));
    assert_eq!(started(&mut h.app, save_image()), named("s.png"));
    let open = AppCommand::Open;
    assert_eq!(started(&mut h.app, open), beside);
    assert_eq!(started(&mut h.app, pick(file)), beside);

    h.app.dialogs.queue(DialogAnswer::Cancel);
    let document = h.app.session.open.document();
    let dialog = ExportDialog::new(document, compound, h.app.library.cur());
    h.app.export(&dialog);
    let export = h.app.dialogs.last_start.take();
    assert_eq!(export, Some(named("A_B.darkroom")));

    let held = dir.join("in").join("a.tiff");
    let value = Binding::Const(ConstValue::FsPath(held.to_str().unwrap().to_owned()));
    h.app.apply_edits([DocumentRequest::edit(
        GraphId::Main,
        GraphIntent::set_input(port, value),
    )]);
    assert_eq!(started(&mut h.app, pick(file)), DialogStart::at(&held));
    assert_eq!(
        started(&mut h.app, pick(PathType::Dir)),
        DialogStart::within(Some(&held))
    );

    let folder = AppCommand::PickLibraryFolder;
    assert_eq!(started(&mut h.app, folder), DialogStart::default());
    h.app.preferences.cur_mut().library_folder = Some(held.clone());
    let folder = AppCommand::PickLibraryFolder;
    let library = DialogStart::within(Some(&held));
    assert_eq!(started(&mut h.app, folder), library);

    let gone = ConstTarget::Input {
        graph: GraphId::Compound(CompoundId::from_u128(2)),
        port,
    };
    h.app.run_now(AppCommand::PickPath(PathPick {
        target: gone,
        path_type: file,
    }));
    assert_eq!(h.app.dialogs.last_start, None, "a graph that went out");

    let line = |app: &App| app.status.cur().map(|message| message.line.to_owned());
    start_export(&mut h.app, &dir.join("other.darkroom"));
    h.app.export(&dialog);
    let running = "an export is being written: wait for it to end";
    assert_eq!(line(&h.app).as_deref(), Some(running));
    assert_eq!(
        h.app.dialogs.last_start, None,
        "no file is picked for nothing"
    );
    h.settle();
    h.app.adopt_document(OpenDocument::new_document());
    h.app.export(&dialog);
    let gone = "nothing to export: \"A/B\" left the document";
    assert_eq!(line(&h.app).as_deref(), Some(gone));
    assert_eq!(h.app.dialogs.last_start, None, "a compound that went out");
}

/// Save Image writes the window as it stands to its file, off the frame, and an image into a folder
/// that is not there names why on the status line. Copy Image puts the window on the clipboard.
#[test]
fn a_saved_image_holds_the_window() {
    use std::time::Instant;

    use palantir::OffscreenHost;
    use palantir::internals::headless_test_gpu;

    use crate::gui::frame::app_command::ViewCommand;

    let dir = TempDir::new("darkroom-save-image");
    let size = UVec2::new(320, 240);
    let gpu = headless_test_gpu();
    let target = gpu.target("darkroom.test.save-image", size);
    let mut host = OffscreenHost::builder(gpu.handles()).actions().build();
    let mut app = App::offscreen(host.assets(), host.window().waker());
    for (path, written) in [
        (dir.join("a.png"), true),
        (dir.join("absent").join("a.png"), false),
    ] {
        app.dialogs.queue(DialogAnswer::Path(path.clone()));
        let mut sent = Sent {
            app: &mut app,
            command: Some(AppCommand::View(ViewCommand::SaveImage)),
        };
        host.frame(target.as_target(), &mut sent);
        // The bound is for a hang alone.
        let started = Instant::now();
        let landed = |app: &App| app.status.cur().is_some() || fs::is_file(&path);
        while app.view_capture.is_saving() || !landed(&app) {
            assert!(started.elapsed() < Duration::from_secs(10));
            host.frame(target.as_target(), &mut app);
        }
        assert_eq!(app.status.cur().is_none(), written);
        assert_eq!(fs::is_file(&path), written);
        if written {
            let image = Image::from_png(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(image.size(), size);
        }
    }

    app.status.clear(StatusFamily::View);
    let mut sent = Sent {
        app: &mut app,
        command: Some(AppCommand::View(ViewCommand::CopyImage)),
    };
    host.frame(target.as_target(), &mut sent);
    let started = Instant::now();
    let copied = loop {
        if let Some(image) = host.clipboard_image().unwrap() {
            break image;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        host.frame(target.as_target(), &mut app);
    };
    assert_eq!(copied.size(), size);
}

/// A paste of a node whose func this build lacks lands nothing and names the func.
#[test]
fn a_paste_of_an_unknown_func_says_so() {
    let mut source = DocumentFixture::default();
    let node = source.node_at(Vec2::ZERO);
    let text = Clip::copy(
        &source.document,
        GraphId::Main,
        &source.library,
        &BTreeSet::from([ItemId::Node(node)]),
    )
    .expect("the selection holds a node")
    .to_text();

    let mut h = AppHarness::new(UVec2::new(1200, 800));
    h.frame();
    h.ui.set_clipboard_text(&text);
    h.ui.key(Command::Paste.chord_keys());
    for _ in 0..2 {
        h.frame();
    }
    assert!(h.app.session.open.document().graphs.main().is_empty());
    let line = h.app.status.cur().map(|message| message.line.to_owned());
    assert_eq!(
        line.as_deref(),
        Some(
            "the clip does not fit this graph: new node does not resolve: the library holds no func \
             under its id"
        )
    );
}

/// An app over a saved document of one Save Image, selected, its quality 3, with 7 typed over that
/// in a field and not entered.
struct Typed {
    h: AppHarness,
    scene: PathBuf,
    port: InputPort,
    field: WidgetId,
}

/// Which of the two fields of the quality takes the typing.
#[derive(Clone, Copy, Debug)]
enum QualityField {
    Inspector,
    Node,
}

impl Typed {
    /// Its document in `dir`.
    fn new(dir: &Path, field: QualityField) -> Self {
        let mut typed = Self::opened(dir, field);
        typed.h.ui.type_text("7");
        typed.h.frame();
        assert!(typed.edits());
        assert_eq!(typed.quality(), 3, "typed, not entered");
        typed
    }

    /// As [`Self::new`], the field open over the 3 with nothing typed yet.
    fn opened(dir: &Path, field: QualityField) -> Self {
        let mut h = AppHarness::new(UVec2::new(1200, 800));
        let library = h.app.library.cur();
        let mut fixture = DocumentFixture::default();
        let node_id = fixture.add(library.by_name("Save Image").unwrap());
        let port = InputPort::new(node_id, PortId::new(4));
        fixture
            .document
            .graphs
            .main_mut()
            .set_input_binding(port, Binding::Const(ConstValue::Int(3)));
        let scene = dir.join("scene.darkroom");
        save(&fixture.document, library, &scene);
        h.app.open_document_at(scene.clone());
        let select = GraphIntent::SetSelection {
            to: BTreeSet::from([ItemId::Node(node_id)]),
        };
        h.app
            .apply_edits([DocumentRequest::edit(GraphId::Main, select)]);
        h.app
            .document_mut()
            .navigate(Navigation::Show(TabRef::Inspector(
                InspectTarget::Selection,
            )));
        for _ in 0..3 {
            h.frame();
        }
        let field = match field {
            QualityField::Inspector => inspector::test_internals::input_editor(port),
            QualityField::Node => wid::const_editor(GraphId::Main, port),
        };
        h.ui.click(field);
        for _ in 0..2 {
            h.frame();
        }
        assert!(!h.app.session.open.is_dirty());
        Self {
            h,
            scene,
            port,
            field,
        }
    }

    fn press(&mut self, command: Command) {
        self.h.ui.key(command.chord_keys());
        self.answered();
    }

    /// The frame that hands the field over, and the one that answers what waited for it.
    fn answered(&mut self) {
        for _ in 0..2 {
            self.h.frame();
        }
    }

    /// Whether the field is open and holds the focus.
    fn edits(&self) -> bool {
        DragValue::is_editing(self.h.ui.window(), self.field)
            && self.h.ui.window().focused() == Some(self.field)
    }

    fn quality(&self) -> i64 {
        quality_in(self.h.app.session.open.document(), self.port)
    }

    fn asks_to_discard(&self) -> bool {
        matches!(self.h.app.session.dialog, Some(DocumentDialog::Discard(_)))
    }
}

fn quality_in(document: &Document, port: InputPort) -> i64 {
    match document.graphs.main().wiring().binding(port) {
        Some(Binding::Const(ConstValue::Int(quality))) => *quality,
        other => panic!("the quality is a constant: {other:?}"),
    }
}

/// Backspace or Delete on the focused number of a selected node opens its editor, empty, and leaves
/// the node, while an undo there still takes the last step back, 4 to 3.
#[test]
fn erasing_on_a_focused_number_leaves_its_node() {
    let dir = TempDir::new("darkroom-number-erase");
    for key in [Key::Backspace, Key::Delete] {
        let mut t = Typed::opened(dir.path(), QualityField::Node);
        t.h.ui.key(Key::Enter);
        t.h.frame();
        assert_eq!(t.h.ui.window().focused(), Some(t.field), "{key:?}");
        assert!(!t.edits(), "{key:?}");

        t.h.ui.key(Key::ArrowUp);
        t.h.frame();
        assert_eq!(t.quality(), 4, "{key:?}");
        t.press(Command::Undo);
        assert_eq!(t.quality(), 3, "{key:?}");

        t.h.ui.key(key);
        t.h.frame();
        assert!(t.edits(), "{key:?}");
        assert_eq!(t.quality(), 3, "{key:?}, and the node is there");
    }
}

/// A chord commits the field that is open before it acts: a save writes the 7, the edit going on;
/// what would replace or end the document asks about it; a duplicate copies it; and a pane that
/// shows or closes over the field keeps it. A zoom reads no value and leaves the draft.
#[test]
fn a_chord_acts_on_what_the_open_field_holds() {
    let dir = TempDir::new("darkroom-chord-commits");
    let typed = |field| Typed::new(dir.path(), field);

    for at_once in [false, true] {
        let mut t = if at_once {
            let mut t = Typed::opened(dir.path(), QualityField::Inspector);
            t.h.ui.type_text("7");
            t
        } else {
            typed(QualityField::Inspector)
        };
        t.press(Command::SaveDocument);
        assert_eq!(t.quality(), 7, "at once {at_once}");
        assert!(t.edits(), "at once {at_once}");
        assert!(!t.h.app.session.open.is_dirty(), "at once {at_once}");
        let library = t.h.app.library.cur();
        let saved = OpenDocument::load(t.scene.clone(), library).unwrap().open;
        assert_eq!(quality_in(saved.document(), t.port), 7);
        t.h.ui.type_text("5");
        t.h.ui.key(Key::Enter);
        t.h.frame();
        assert_eq!(t.quality(), 75, "typed on after the save");
    }

    for command in [Command::Quit, Command::NewDocument, Command::OpenDocument] {
        let mut t = typed(QualityField::Inspector);
        t.press(command);
        assert!(t.asks_to_discard(), "{command:?}");
        assert_eq!(t.quality(), 7, "{command:?}");
        assert!(!t.h.app.quit_flag().is_raised(), "{command:?}");
    }

    let mut t = typed(QualityField::Inspector);
    t.press(Command::CloseTab);
    let inspector = TabRef::Inspector(InspectTarget::Selection);
    let shows = |app: &App, tab| {
        let layout = app.session.open.document().workspace().layout();
        layout.active_tabs().any(|shown| shown == tab)
    };
    assert!(!shows(&t.h.app, inspector));
    assert_eq!(t.quality(), 7, "the tab closed over it");

    let mut t = typed(QualityField::Node);
    t.press(Command::ShowSheet(Sheet::Preferences));
    assert!(t.h.ui.rect(MODAL_WID).is_some());
    assert_eq!(t.quality(), 7, "the preferences cover it");

    let mut t = typed(QualityField::Inspector);
    t.press(Command::Duplicate);
    let main = t.h.app.session.open.document().graphs.main();
    let copies: Vec<i64> = main
        .iter()
        .map(|node| {
            let port = InputPort::new(node.node_id, t.port.port);
            quality_in(t.h.app.session.open.document(), port)
        })
        .collect();
    assert_eq!(copies, [7, 7]);

    let mut t = typed(QualityField::Inspector);
    t.press(Command::ZoomToActual);
    assert_eq!(t.quality(), 3, "the zoom leaves the draft");
    assert!(t.edits());
}

/// The window's close button, a document the desktop hands over and an archive that lands each ask
/// about a value typed and not entered in a document with no other edit, and keep it.
#[test]
fn a_document_gives_way_only_past_what_the_open_field_holds() {
    let dir = TempDir::new("darkroom-draft-guards");
    let next = dir.join("next.darkroom");
    save_empty(&next);
    let archive = archive_of_a_picture(dir.path());
    let asked = |t: &Typed, what: &str| {
        assert!(t.asks_to_discard(), "{what}");
        assert_eq!(t.quality(), 7, "{what}");
        assert_eq!(
            t.h.app.session.open.path(),
            Some(t.scene.as_path()),
            "{what}"
        );
    };

    let mut t = Typed::new(dir.path(), QualityField::Inspector);
    t.h.ui.request_close();
    t.answered();
    asked(&t, "the close button");
    assert!(!t.h.app.quit_flag().is_raised());

    let mut t = Typed::new(dir.path(), QualityField::Inspector);
    t.h.app.hand_over(next);
    t.answered();
    asked(&t, "a hand-over");

    let mut t = Typed::opened(dir.path(), QualityField::Inspector);
    t.h.app.open_document_at(archive);
    t.h.ui.type_text("7");
    t.h.settle();
    asked(&t, "an archive that lands");
    assert!(t.h.app.session.awaited.is_none());
}

/// An empty project offers the ways to start and the recent projects, the newest first. Open Image
/// adds the node that loads the picked file as one edit, at the middle of its pane, and shows it in
/// the viewer; a file no node loads adds none and says so. A graph with a node offers nothing.
#[test]
fn an_empty_project_starts_from_a_picture_or_a_recent_project() {
    let dir = TempDir::new("darkroom-start");
    let [older, newer] = ["older.darkroom", "newer.darkroom"].map(|name| dir.join(name));
    for path in [&older, &newer] {
        save_empty(path);
    }
    let mut h = AppHarness::new(UVec2::new(1200, 800));
    h.frame();
    h.frame();
    assert!(h.ui.widgets(Some("Recent")).is_empty(), "none is recent");
    h.app.preferences.cur_mut().recent.note(&older);
    h.app.preferences.cur_mut().recent.note(&newer);
    h.settle();
    let row = |ui: &Harness, name| ui.widgets(Some(name))[0].clone();
    let [first, second] = ["newer.darkroom", "older.darkroom"].map(|name| row(&h.ui, name));
    assert!(first.rect.min.y < second.rect.min.y);
    h.ui.click(second.id);
    h.settle();
    assert_eq!(h.app.session.open.path(), Some(older.as_path()));

    let text = dir.join("a.txt");
    h.app.dialogs.queue(DialogAnswer::Path(text));
    h.ui.click(OPEN_IMAGE_WID);
    h.settle();
    assert!(h.app.session.open.document().graphs.main().is_empty());
    assert!(h.app.status.cur().is_some(), "no node loads it");

    let picture = dir.join("a.png");
    let bytes = include_bytes!("../../../assets/icons/darkroom-256.png");
    fs::write(&picture, bytes).unwrap();
    h.app.dialogs.queue(DialogAnswer::Path(picture.clone()));
    h.ui.click(OPEN_IMAGE_WID);
    h.settle();
    assert_eq!(h.app.status.cur(), None);
    let document = h.app.session.open.document();
    let main = document.graphs.main();
    let [node_id] = main.iter().map(|node| node.node_id).collect::<Vec<_>>()[..] else {
        panic!("one node");
    };
    let library = h.app.library.cur();
    assert_eq!(
        document.node_name(library, GraphId::Main, node_id),
        Some("Load Image")
    );
    let file = ConstValue::FsPath(picture.to_str().unwrap().to_owned());
    assert_eq!(
        main.wiring()
            .binding(InputPort::new(node_id, PortId::new(1))),
        Some(&Binding::Const(file))
    );
    assert_eq!(
        document.workspace().shown_in(ViewTarget::Active),
        Some(ProgramId::from(node_id))
    );
    let viewer = TabRef::Viewer(ViewTarget::Active);
    assert!(document.workspace().shown_tabs().any(|tab| tab == viewer));
    assert_eq!(h.ui.rect(start::WID), None);
    let pane = h.ui.rect(wid::outer_canvas(GraphId::Main)).unwrap();
    let node = h.ui.rect(wid::body(GraphId::Main, node_id)).unwrap();
    let off = (node.center() - pane.center()).abs().max_element();
    assert!(off <= 1.0, "whole pixels: {node:?} in {pane:?}");

    h.app.undo_now();
    h.settle();
    assert!(h.app.session.open.document().graphs.main().is_empty());
    assert!(h.ui.rect(start::WID).is_some());
}

/// A sheet opens over the window by its command, holds the window's chords back, and closes by its
/// button, Esc and a press outside, which hands over what is typed in it. A dialog stands in its
/// place, and gives it back.
#[test]
fn a_sheet_covers_the_window_until_it_is_closed() {
    let mut h = AppHarness::new(UVec2::new(1200, 800));
    let open = |h: &mut AppHarness| {
        h.ui.key(Command::ShowSheet(Sheet::Preferences).chord_keys());
        h.frame();
        h.frame();
        assert!(h.ui.rect(MODAL_WID).is_some(), "premise: open");
    };
    let is_open = |h: &mut AppHarness| {
        h.frame();
        h.frame();
        h.ui.rect(MODAL_WID).is_some()
    };
    h.frame();

    open(&mut h);
    h.ui.key(Command::Quit.chord_keys());
    assert!(is_open(&mut h));
    assert!(!h.app.quit_flag().is_raised(), "the chord is held back");
    h.ui.click(CLOSE_WID);
    assert!(!is_open(&mut h), "its button");

    open(&mut h);
    h.ui.key(Key::Escape);
    assert!(!is_open(&mut h), "Esc");

    open(&mut h);
    h.ui.click(LIBRARY_FOLDER_WID);
    h.frame();
    h.ui.type_text("/shared");
    h.frame();
    h.ui.press(Vec2::new(5.0, 400.0), PointerButton::Left);
    h.ui.release(PointerButton::Left);
    assert!(!is_open(&mut h), "a press outside");
    // On Windows it takes the working drive.
    let folder = Some(path::absolute("/shared").unwrap());
    assert_eq!(h.app.preferences.cur().library_folder, folder);

    open(&mut h);
    h.app.prompt_discard(PendingTransition::Quit);
    assert!(!is_open(&mut h), "the dialog alone");
    h.ui.key(Key::Escape);
    assert!(is_open(&mut h), "back once it is answered");
}

/// A quit saves the library folder typed in Preferences and not entered.
#[test]
fn a_quit_keeps_the_preference_being_typed() {
    let mut h = AppHarness::new(UVec2::new(1200, 800));
    h.ui.key(Command::ShowSheet(Sheet::Preferences).chord_keys());
    for _ in 0..3 {
        h.frame();
    }
    h.ui.click(LIBRARY_FOLDER_WID);
    h.frame();
    h.ui.type_text("/shared");
    h.frame();
    assert_eq!(h.app.preferences.cur().library_folder, None);
    h.ui.request_close();
    h.frame();
    assert!(h.app.quit_flag().is_raised());
    // On Windows it takes the working drive.
    let folder = Some(path::absolute("/shared").unwrap());
    assert_eq!(h.app.preferences.cur().library_folder, folder);
    assert_eq!(h.app.preferences.saved().library_folder, folder);
}
