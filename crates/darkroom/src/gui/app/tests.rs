use std::collections::BTreeSet;
use std::mem;

use common::{TempDir, fs};
use glam::{UVec2, Vec2};
use palantir::{Harness, Key, WindowCommand};
use scenarium::{
    Compound, DataType, Func, GraphId, InputPort, Interface, Node, NodeId, OutputPort, PortId,
};

use super::*;
use crate::core::clip::Clip;
use crate::core::document::Document;
use crate::core::document::compound_side::ReadOnly;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::edit::error::EditRefusal;
use crate::core::io::document::saved_paths::SavedPaths;
use crate::core::recovery::internals::leave_behind;
use crate::core::runtime_library::RuntimeLibrary;
use crate::gui::app::confirm_dialog::part_wid;
use crate::gui::app::export_dialog::bundle_wid;
use crate::gui::command::Command;
use crate::gui::dialogs::{DialogAnswer, DialogFallback};

/// Write an empty document to `path`.
fn save_empty(path: &Path) {
    OpenDocument::default()
        .save_to(
            &Library::default(),
            path,
            SavedPaths::Relative,
            Overwrite::Always,
        )
        .unwrap();
}

/// A frame whether or not the window owes one.
fn frame(ui: &mut Harness, app: &mut App) {
    ui.ui_mut().request_repaint();
    ui.frame_app(app);
}

/// Press button `part` of the dialog `name`, in frames of the app.
fn press(ui: &mut Harness, app: &mut App, name: &'static str, part: &'static str) {
    for _ in 0..2 {
        frame(ui, app);
    }
    ui.click(part_wid(name, part));
    frame(ui, app);
}

/// An app launched on `document`, as the command line names one, with `preferences` in memory.
fn launch(ui: &mut Harness, preferences: Preferences, document: Option<PathBuf>) -> App {
    let opened = PreferencesStore::Memory.open();
    App::new(
        ui.ui_mut(),
        LaunchInputs {
            preferences: OpenedPreferences {
                preferences,
                ..opened
            },
            document,
            recovery: None,
            dialogs: Dialogs::new(DialogFallback::Refuse),
        },
    )
}

/// Frames until no job runs, its landing among them.
fn finish_job(ui: &mut Harness, app: &mut App) {
    while app.jobs.status().is_some() {
        assert!(ui.wait_for_wake(Duration::from_secs(10)));
        frame(ui, app);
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
    document::save_bundling(
        &document,
        &document.graphs.manifest(library.cur()),
        &archive,
        &BTreeSet::from([picture]),
        &JobProgress::default(),
    )
    .unwrap();
    archive
}

/// An app that keeps recovery copies in `folder`.
fn launch_recovering(ui: &mut Harness, folder: &Path) -> App {
    App::new(
        ui.ui_mut(),
        LaunchInputs {
            preferences: PreferencesStore::Memory.open(),
            document: None,
            recovery: Some(folder.to_path_buf()),
            dialogs: Dialogs::new(DialogFallback::Refuse),
        },
    )
}

/// The recovery copies in `folder`.
fn copies(folder: &Path) -> usize {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "ron"))
        .count()
}

/// A pick with a unit that is not Unicode is refused whole, naming that path, rather than
/// pointing the node at a file that does not exist.
#[test]
fn a_pick_that_is_not_unicode_is_refused_whole() {
    use common::internals::non_unicode_name;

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

/// The path picked for an interface input's default becomes that default, and a pick for a compound
/// gone meanwhile changes nothing.
#[test]
fn a_picked_folder_becomes_the_interface_default() {
    use scenarium::{InputDecl, Numbered, PortId, Ports};

    // Absolute on every system, as a dialog answers.
    let dir = TempDir::new("darkroom-interface-default");
    let picked = dir.join("in");
    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::offscreen(ui.ui_mut());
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
    app.adopt_document(OpenDocument::over(document));
    for compound in [gone, held] {
        app.dialogs.queue(DialogAnswer::Path(picked.clone()));
        app.run_command(AppCommand::PickPath(PathPick {
            target: PathPickTarget::InterfaceDefault { compound, port },
            path_type: PathType::Dir,
        }));
        let document = app.session.open.document();
        let interface = &document.graphs.compound(held).unwrap().decl.interface;
        assert_eq!(
            interface.inputs()[0].default_value,
            (compound == held).then(|| ConstValue::FsPath(picked.to_str().unwrap().to_owned()))
        );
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
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::offscreen(ui.ui_mut());
        app.session.open.set_dirty(true);
        app.open_document_at(handed.clone());
        assert_eq!(app.session.open.path(), None);

        let Some(DocumentDialog::Discard(prompt)) = app.session.dialog.take() else {
            panic!("{choice:?}: the prompt holds the open");
        };
        app.apply_discard_outcome(
            prompt.transition,
            DiscardOutcome {
                choice,
                dont_ask_again: false,
            },
        );
        assert!(app.session.dialog.is_none(), "{choice:?}");
        assert_eq!(
            (app.session.open.path(), app.session.open.is_dirty()),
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
    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::offscreen(ui.ui_mut());
    app.session.open.set_path(gone.clone());
    app.session.open.set_dirty(true);
    app.open_document_at(handed);
    press(&mut ui, &mut app, "discard", "save");
    let failed = |app: &App| {
        let line = &app.status.cur().expect("the failure shows").line;
        assert!(line.starts_with("save failed: "), "{line}");
        assert_eq!(app.session.open.path(), Some(gone.as_path()));
        assert!(app.session.open.is_dirty());
        assert!(app.session.dialog.is_none());
    };
    failed(&app);
    app.save_document(&dir.join("gone2").join("b.darkroom"), Overwrite::Always);
    failed(&app);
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
        let mut ui = Harness::new(UVec2::new(1200, 800));
        let mut app = App::offscreen(ui.ui_mut());
        app.open_document_at(scene.clone());
        app.session.open.set_dirty(true);
        if changed {
            fs::write(&scene, b"theirs").unwrap();
        }
        app.open_document_at(next.clone());
        frame(&mut ui, &mut app);
        frame(&mut ui, &mut app);
        ui.click(part_wid("discard", "dont_ask_again"));
        frame(&mut ui, &mut app);
        press(&mut ui, &mut app, "discard", "save");
        assert_eq!(
            matches!(app.session.dialog, Some(DocumentDialog::Conflict(_))),
            changed,
            "{what}"
        );
        if let Some(answer) = answer {
            assert_eq!(fs::read(&scene).unwrap(), b"theirs", "{what}");
            assert!(app.preferences.confirm_unsaved_changes, "{what}");
            if let Some(picked) = picked {
                app.dialogs.queue(if picked {
                    DialogAnswer::Path(copy.clone())
                } else {
                    DialogAnswer::Cancel
                });
            }
            press(&mut ui, &mut app, "conflict", answer);
        }
        assert!(app.session.dialog.is_none(), "{what}");
        let open = if lands { &next } else { &scene };
        assert_eq!(app.session.open.path(), Some(open.as_path()), "{what}");
        assert_eq!(app.session.open.is_dirty(), !lands, "{what}");
        assert_eq!(app.preferences.confirm_unsaved_changes, !lands, "{what}");
        let overwritten = !changed || answer == Some("overwrite");
        assert_eq!(
            fs::read(&scene).unwrap() != b"theirs",
            overwritten,
            "{what}"
        );
        assert_eq!(fs::is_file(&copy), picked == Some(true), "{what}");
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
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::offscreen(ui.ui_mut());
        app.session.open.set_dirty(true);
        app.dialogs.queue(picked.clone());
        app.apply_discard_outcome(
            PendingTransition::OpenPicked,
            DiscardOutcome {
                choice: DiscardChoice::Discard,
                dont_ask_again: true,
            },
        );
        assert_eq!(app.session.open.is_dirty(), !lands, "{picked:?}");
        assert_eq!(
            app.preferences.confirm_unsaved_changes, !lands,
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
    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = launch_recovering(&mut ui, &folder);
    let scene = dir.join("scene.darkroom");
    save_empty(&scene);
    app.open_document_at(scene.clone());
    app.session.open.set_dirty(true);
    fs::write(&scene, b"theirs").unwrap();
    ui.request_close();
    ui.frame_app(&mut app);
    assert!(!closes(&ui), "the prompt is up");
    frame(&mut ui, &mut app);
    assert!(ui.rect(part_wid("discard", "title")).is_some());
    ui.key(Key::Escape);
    ui.frame_app(&mut app);
    assert!(app.session.dialog.is_none());
    assert!(!closes(&ui), "cancelled");

    ui.request_close();
    ui.frame_app(&mut app);
    frame(&mut ui, &mut app);
    ui.request_close();
    ui.key(Key::Enter);
    ui.frame_app(&mut app);
    assert!(
        matches!(
            &app.session.dialog,
            Some(DocumentDialog::Conflict(ConflictPrompt {
                then: Some(Waiting {
                    transition: PendingTransition::Quit,
                    ..
                }),
                ..
            }))
        ),
        "{:?}",
        app.session.dialog
    );
    assert!(!closes(&ui), "the conflict is up");
    press(&mut ui, &mut app, "conflict", "overwrite");
    assert!(closes(&ui), "saved, and the quit went on");
    assert_eq!(copies(&folder), 0);
    drop(app);

    for dirty in [false, true] {
        let mut ui = Harness::new(UVec2::new(1200, 800));
        let mut app = launch_recovering(&mut ui, &folder);
        app.preferences.confirm_unsaved_changes = false;
        app.session.open.set_dirty(true);
        frame(&mut ui, &mut app);
        app.recovery.as_mut().unwrap().finish_write();
        assert_eq!(copies(&folder), 1, "dirty {dirty}");
        app.session.open.set_dirty(dirty);
        app.session.open.touch_definition();
        ui.advance(Duration::from_secs(31));
        ui.request_close();
        ui.frame_app(&mut app);
        assert!(closes(&ui), "dirty {dirty}");
        assert!(app.quit_flag().is_raised());
        frame(&mut ui, &mut app);
        drop(app);
        assert_eq!(copies(&folder), 0, "dirty {dirty}");
    }
}

/// A launch owes one run for the document it opened, as a later open does.
#[test]
fn a_launch_owes_a_run_for_its_document() {
    use crate::internals::fixture;

    let dir = TempDir::new("darkroom-launch-run");
    let path = fixture::previews_beside_a_save(dir.path());
    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = launch(&mut ui, Preferences::default(), Some(path.clone()));
    assert_eq!(app.session.open.path(), Some(path.as_path()));
    assert!(app.requests.take_run(), "the launch owes a run");
    assert!(!app.requests.take_run(), "one run");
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
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = launch(&mut ui, preferences, argument.cloned());
        let unpacks = opened.is_some_and(|path| path.extension() == archive.extension());
        assert_eq!(app.session.opening.is_some(), unpacks, "{case}");
        if unpacks {
            assert_eq!(app.session.open.path(), None, "{case}");
            assert_eq!(app.preferences.document_path.as_ref(), last, "{case}");
        }
        finish_job(&mut ui, &mut app);

        let path = app.session.open.path().map(Path::as_os_str);
        assert_eq!(path, opened.map(|path| path.as_os_str()), "{case}");
        assert_eq!(app.preferences.document_path.as_ref(), still_last, "{case}");
        let recent: Vec<_> = app.preferences.recent.iter().collect();
        let tried = argument.or_else(|| last.filter(|_| reopens));
        if let Some(opened) = opened {
            assert_eq!(recent.first(), Some(&opened.as_path()), "{case}");
        } else if let Some(tried) = tried {
            assert!(!recent.contains(&tried.as_path()), "{case}");
        }
        let status = app.status.cur().map(|message| message.line.to_owned());
        match (&status, line) {
            (None, None) => {}
            (Some(status), Some(line)) => assert!(status.starts_with(&line), "{case}: {status}"),
            (status, line) => panic!("{case}: {status:?}, not {line:?}"),
        }
    }

    // An empty argument has no absolute form, so it does not load, and says so.
    let mut ui = Harness::new(UVec2::new(800, 600));
    let last = Preferences {
        document_path: Some(plain.clone()),
        ..Preferences::default()
    };
    let app = launch(&mut ui, last, Some(PathBuf::new()));
    assert_eq!(app.session.open.path(), None);
    assert_eq!(app.preferences.document_path, Some(plain));
    let line = app.status.cur().unwrap().line;
    assert!(line.starts_with("load failed: : "), "{line}");
}

/// An archive with files to unpack opens beside the document it will replace, which stands and takes
/// edits until the files are there. The edits a person gave up as they asked for the open go with no
/// second question; one made since is asked about, and Cancel keeps it. "Don't ask again" holds once
/// the archive is open. With its files there, the next open is done at once.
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
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::offscreen(ui.ui_mut());
        app.session.open.set_dirty(true);
        app.open_document_at(archive.clone());
        let Some(DocumentDialog::Discard(prompt)) = app.session.dialog.take() else {
            panic!("the unsaved edits are asked about");
        };
        app.apply_discard_outcome(
            prompt.transition,
            DiscardOutcome {
                choice: DiscardChoice::Discard,
                dont_ask_again: true,
            },
        );
        assert!(app.session.opening.is_some());
        assert_eq!(app.jobs.status().unwrap().kind, JobKind::Open);
        assert_eq!(app.session.open.path(), None);
        assert!(app.preferences.confirm_unsaved_changes);
        if edited {
            let load = Node::from(app.runtime.library.cur().by_name("Load Image").unwrap());
            let add = GraphIntent::add_node(Vec2::ZERO, NodeId::unique(), load);
            app.session.apply_edit(
                GraphId::Main,
                add,
                app.runtime.library.cur(),
                &mut app.requests,
            );
        }
        finish_job(&mut ui, &mut app);
        assert!(app.session.opening.is_none());
        assert_eq!(app.session.dialog.is_some(), edited);
        if let Some(answer) = answer {
            assert_eq!(app.session.open.path(), None);
            press(&mut ui, &mut app, "discard", answer);
        }
        let path = app.session.open.path();
        assert_eq!(path, opened.then_some(archive.as_path()), "{answer:?}");
        assert_eq!(app.session.open.is_dirty(), !opened);
        assert_eq!(app.preferences.confirm_unsaved_changes, edited);
        assert_eq!(app.status.cur(), None);

        app.session.open.set_dirty(false);
        app.open_document_at(archive.clone());
        assert!(app.jobs.status().is_none(), "nothing is left to unpack");
        assert_eq!(app.session.open.path(), Some(archive.as_path()));
        fs::remove_dir_all(&resources).unwrap();
    }
}

/// While an archive unpacks, another open that has files to unpack is refused with a word, and one
/// that has none takes the document's place and stops the unpack. A cancel leaves the document as it
/// was. Neither the stopped archive nor a part of a file is left behind.
#[test]
fn an_unpack_gives_way_to_a_cancel_and_to_another_document() {
    let dir = TempDir::new("darkroom-open-archive-cancel");
    let archive = archive_of_a_picture(dir.path());
    let plain = dir.join("plain.darkroom");
    save_empty(&plain);
    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::offscreen(ui.ui_mut());
    for stop in [
        AppCommand::File(FileCommand::CancelJob),
        AppCommand::OpenAt(plain.clone()),
    ] {
        fs::remove_dir_all(resources::folder(&archive)).ok();
        let before = app.session.open.path().map(Path::to_path_buf);
        app.run_command(AppCommand::OpenAt(archive.clone()));
        app.run_command(AppCommand::OpenAt(archive.clone()));
        let line = app.status.cur().unwrap().line;
        assert!(line.starts_with("an archive is being unpacked"), "{line}");
        assert_eq!(app.session.open.path(), before.as_deref());

        let opens = matches!(stop, AppCommand::OpenAt(_));
        app.run_command(stop);
        finish_job(&mut ui, &mut app);
        let expected = if opens { Some(plain.clone()) } else { before };
        assert_eq!(app.session.open.path(), expected.as_deref());
        assert!(app.session.opening.is_none());
        assert!(app.session.dialog.is_none());
        assert_eq!(app.status.cur(), None);
        let whole = blake3::hash(b"tiff bytes").to_hex().to_string();
        let left = fs::read_dir(resources::folder(&archive))
            .into_iter()
            .flatten()
            .all(|entry| entry.unwrap().file_name() == whole.as_str());
        assert!(left, "a temporary is left");
    }
}

/// A view capture asks frames until its image lands, and the app reads as busy only while a
/// preview converts, which wakes the window; File ▸ Quit raises the quit flag at once, as a
/// clone of it reads, and closes the window as its pass ends.
#[test]
fn a_capture_asks_frames_and_a_quit_closes_the_window() {
    use palantir::App as _;

    use crate::gui::frame::app_command::ViewCommand;

    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::offscreen(ui.ui_mut());
    assert!(!ui.frame_app(&mut app).repaint_requested, "nothing waits");
    assert!(!app.is_busy());
    app.run_command(AppCommand::View(ViewCommand::CopyImage));
    assert!(
        ui.frame_app(&mut app).repaint_requested,
        "the capture waits"
    );
    assert!(
        !app.is_busy(),
        "a capture is the frames' work, not a wake's"
    );
    app.capture = None;
    assert!(!ui.frame_app(&mut app).repaint_requested);

    assert!(ui.window_commands().is_empty());
    let quit = app.quit_flag().clone();
    assert!(!quit.is_raised());
    app.run_command(AppCommand::Quit);
    assert!(quit.is_raised(), "a clone sees the quit");
    ui.frame_app(&mut app);
    assert!(matches!(
        ui.window_commands(),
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
    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::offscreen(ui.ui_mut());
    app.open_driven(&document, UnsavedEdits::Refuse).unwrap();
    assert_eq!(app.session.open.path(), Some(document.as_path()));

    fs::write(&document, b"not a document").unwrap();
    match app.open_driven(&document, UnsavedEdits::Refuse) {
        Err(DrivenOpenError::NotOpened { path, status }) => {
            assert_eq!(path, document);
            assert!(status.is_some_and(|line| line.starts_with("load failed: ")));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        app.session.open.path(),
        Some(document.as_path()),
        "still open"
    );

    app.session.open.set_dirty(true);
    let unsaved = DrivenOpenError::Unsaved {
        document: Some(document.clone()),
    };
    assert_eq!(
        app.open_driven(&document, UnsavedEdits::Refuse),
        Err(unsaved.clone())
    );
    assert_eq!(app.new_driven(UnsavedEdits::Refuse), Err(unsaved));
    assert!(app.session.open.is_dirty(), "the edits stay");
    app.new_driven(UnsavedEdits::Discard).unwrap();
    assert_eq!(app.session.open.path(), None, "a discard goes through");
    assert!(!app.session.open.is_dirty());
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
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut dialogs = Dialogs::new(DialogFallback::Refuse);
        dialogs.queue(DialogAnswer::Path(document.clone()));
        let mut app = App::new(
            ui.ui_mut(),
            LaunchInputs {
                preferences: store.clone().open(),
                document: None,
                recovery: None,
                dialogs,
            },
        );
        let status = app.status.cur().map(|message| message.line.to_owned());
        let says = |words: &str| {
            assert!(
                status.as_deref().is_some_and(|line| line.contains(words)),
                "{file:?}: the status line says {words:?} at launch: {status:?}"
            );
        };
        assert_eq!(app.session.open.path(), None, "{file:?}: launched empty");
        app.run_command(AppCommand::File(FileCommand::Open));
        assert_eq!(
            app.session.open.path(),
            Some(document.as_path()),
            "{file:?}"
        );
        ui.ui_mut().request_repaint();
        ui.frame_app(&mut app);
        match (&store, file) {
            (PreferencesStore::File(_), File::Valid) => assert_eq!(
                store.open().preferences.document_path,
                Some(document.clone()),
                "the file store remembers the open"
            ),
            (PreferencesStore::File(_), File::Unparsable) => {
                assert_eq!(app.preferences_store, store);
                says(&format!("kept it as '{}'", backup.display()));
                assert_eq!(
                    app.status.cur(),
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
                assert_eq!(app.preferences_store, PreferencesStore::Memory);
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

/// The app, counting its record passes. With `undo_after_pass`, it undoes once after its next
/// pass, where a menu's Undo lands, and asks a second pass as that click does.
#[derive(Debug)]
struct CountedPasses {
    app: App,
    passes: u32,
    undo_after_pass: bool,
}

impl palantir::App for CountedPasses {
    fn record(&mut self, window: palantir::WindowToken, ui: &mut Ui) {
        self.passes += 1;
        palantir::App::record(&mut self.app, window, ui);
        if mem::take(&mut self.undo_after_pass) {
            let _edit = self.app.session.open.undo();
            ui.request_relayout();
        }
    }
}

/// An app over four nodes in a row, all in view at zoom 1, wired a → b, b → c and a → d: 3 wires,
/// of which hiding b leaves 1.
struct Chained {
    counted: CountedPasses,
    /// b, a node with a wire on each side.
    node: NodeId,
}

fn chained(ui: &mut Ui) -> Chained {
    let mut app = App::offscreen(ui);
    let library = app.runtime.library.cur();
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
            passes: 0,
            undo_after_pass: false,
        },
        node: b,
    }
}

fn wires_anchored(app: &App) -> usize {
    use crate::gui::port_ref::PortRef;

    let geometry = app.session.geometry();
    let view = &app.session.open.document().main_view;
    app.session
        .open
        .document()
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
                .all(|port| geometry.ports.center(view, port).is_some())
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
    let mut host = OffscreenHost::builder(gpu.handles()).build();
    let Chained { mut counted, .. } = chained(host.ui_mut());
    host.frame(target.as_target(), &mut counted);
    assert_eq!(counted.passes, 2, "the warmup and the pass past it");
    assert_eq!(wires_anchored(&counted.app), 3);
}

/// The input stage acts on a frame's input once, over the frame's two passes: a click on a
/// node's body selects, on bare canvas clears, a right click opens the node's menu, and a
/// drag's latch and stop move a node, or a rubber band, once.
#[test]
fn the_input_stage_acts_once_over_a_frames_two_passes() {
    use palantir::{Locator, PointerButton};

    use crate::gui::pane::graph_ui::{canvas, wid};

    let mut ui = Harness::new(UVec2::new(1600, 1000));
    let Chained { mut counted, node } = chained(ui.ui_mut());
    let document = counted.app.session.open.document();
    let moved_from = document.main_view.node_placements[&node].pos;
    ui.ui_mut().request_repaint();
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
        counted.passes = 0;
        ui.frame_app(counted);
        counted.passes
    };

    assert_eq!(
        click(&mut ui, &mut counted, body.into(), PointerButton::Left),
        2,
        "a click on a body"
    );
    assert_eq!(selected(&counted), 1, "the click selected");

    let bare = ui.point_in(canvas::outer_wid(GraphId::Main), Vec2::new(4.0, 4.0));
    assert_eq!(
        click(&mut ui, &mut counted, bare.into(), PointerButton::Left),
        2,
        "a click on bare canvas"
    );
    assert_eq!(selected(&counted), 0, "the click cleared it");

    assert_eq!(
        click(&mut ui, &mut counted, body.into(), PointerButton::Right),
        2,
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
        counted.passes = 0;
        ui.frame_app(counted);
        let latch = counted.passes;
        ui.release(PointerButton::Left);
        counted.passes = 0;
        ui.frame_app(counted);
        [latch, counted.passes]
    };
    let footer = ui
        .rect(wid::footer(GraphId::Main, node))
        .expect("the node shows")
        .center();
    assert_eq!(drag(&mut ui, &mut counted, footer), [2, 2], "a node's drag");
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
    let band = ui.point_in(canvas::outer_wid(GraphId::Main), Vec2::new(4.0, 4.0));
    assert_eq!(drag(&mut ui, &mut counted, band), [2, 2], "a band's drag");

    let title = ui
        .widgets(Some("File"))
        .into_iter()
        .find(|widget| widget.text == "File")
        .expect("the menu bar shows")
        .id;
    assert_eq!(
        click(&mut ui, &mut counted, title.into(), PointerButton::Left),
        2,
        "a click on a menu title"
    );
}

/// A change saves once, however it came: a form's edit in place, then nothing while no choice
/// moves, a resize included, and an edit back saves again. A deleted file shows each write. A
/// failed write does not retry until the next change.
#[test]
fn a_change_saves_once_a_resize_nothing_and_an_edit_back_again() {
    use crate::core::document::tab_ref::TabRef;

    let dir = TempDir::new("darkroom-preferences-saves");
    let file = dir.join("darkroom.preferences.ron");
    let store = PreferencesStore::File(file.clone());
    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::new(
        ui.ui_mut(),
        LaunchInputs {
            preferences: store.clone().open(),
            document: None,
            recovery: None,
            dialogs: Dialogs::new(DialogFallback::Refuse),
        },
    );
    frame(&mut ui, &mut app);
    assert!(!fs::exists(&file), "a launch writes nothing");

    // The Preferences tab's own checkbox, through a real click.
    app.session
        .open
        .document_mut()
        .layout
        .apply(palantir::DockOperation::OpenTab {
            tab: TabRef::Preferences,
        });
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    let label = "Ask to save unsaved changes";
    let checkbox = |ui: &Harness| {
        ui.widgets(Some(label))
            .first()
            .expect("the tab shows the checkbox")
            .id
    };
    let id = checkbox(&ui);
    ui.click(id);
    frame(&mut ui, &mut app);
    assert!(
        !app.preferences.confirm_unsaved_changes,
        "the click edited it"
    );
    assert!(
        !store.clone().open().preferences.confirm_unsaved_changes,
        "the edit reached the file"
    );

    fs::remove_file(&file).unwrap();
    frame(&mut ui, &mut app);
    assert!(!fs::exists(&file), "no change, no write");

    let before = app.preferences.window;
    ui.resize(UVec2::new(900, 700));
    frame(&mut ui, &mut app);
    assert_ne!(app.preferences.window, before, "the geometry followed");
    assert!(!fs::exists(&file), "a resize writes nothing");

    app.preferences.confirm_unsaved_changes = true;
    frame(&mut ui, &mut app);
    assert!(
        store.open().preferences.confirm_unsaved_changes,
        "the edit back reached the file"
    );

    // A model path also reaches the library that a new node takes its default from.
    let model = dir.join("denoise.onnx");
    app.preferences.ml_models.denoise = Some(model.clone());
    frame(&mut ui, &mut app);
    let denoise = app.runtime.library.cur().by_name("ML Denoise").unwrap();
    assert_eq!(
        denoise.inputs()[1].default_value,
        Some(ConstValue::FsPath(model.to_str().unwrap().to_string())),
    );

    // A failed write reports itself and waits for the next change, not the next frame: a
    // folder in the file's place refuses it, and is gone before the frame that would retry.
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    app.preferences.relative_paths = !app.preferences.relative_paths;
    frame(&mut ui, &mut app);
    assert!(app.status.cur().is_some(), "the failure reports itself");
    fs::remove_dir(&file).unwrap();
    frame(&mut ui, &mut app);
    assert!(!fs::exists(&file), "no retry with no change");
    app.preferences.relative_paths = !app.preferences.relative_paths;
    frame(&mut ui, &mut app);
    assert!(fs::exists(&file), "the next change writes");
    assert!(app.status.cur().is_none(), "and clears the failure");
}

/// A framing row takes the one route a framing has, a command the record raises, and lands in
/// the second pass of its click: Zoom to 100% from zoom 2 ends at zoom 1, in that frame.
#[test]
fn a_framing_row_lands_in_its_clicks_second_pass() {
    use palantir::PointerButton;

    use crate::gui::command::Command;
    use crate::gui::pane::graph_ui::pane_header;

    let mut ui = Harness::new(UVec2::new(1600, 1000));
    let Chained { mut counted, .. } = chained(ui.ui_mut());
    ui.ui_mut().request_repaint();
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
    ui.ui_mut().request_repaint();
    ui.frame_app(&mut counted);

    ui.click(pane_header::zoom_control_wid(GraphId::Main));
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
    counted.passes = 0;
    ui.frame_app(&mut counted);
    assert_eq!(counted.passes, 2, "the click's two passes");
    let view = &counted.app.session.open.document().main_view;
    assert_eq!(view.viewport.zoom, 1.0, "the framing landed");
}

/// A prompt raised between frames records ahead of the menu bar, so the frame that shows it
/// closes an open menu in its one record pass. Save holds the focus after it, whether a click
/// or the keyboard opened the menu, which leaves the focus on a row of its own.
#[test]
fn a_prompt_over_an_open_menu_takes_one_pass_and_the_focus() {
    for by_keyboard in [false, true] {
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut counted = CountedPasses {
            app: App::offscreen(ui.ui_mut()),
            passes: 0,
            undo_after_pass: false,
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
            assert_eq!(ui.ui().focus(), Some(file));
            ui.key(Key::Enter);
        } else {
            ui.click(file);
        }
        ui.frame_app(&mut counted);
        ui.frame_app(&mut counted);
        assert_eq!(ui.widgets(Some("Save As")).len(), 1, "the menu is open");
        assert_eq!(
            ui.ui().focus().is_some_and(|focus| focus != file),
            by_keyboard,
            "by keyboard {by_keyboard}: the keyboard's menu takes the focus"
        );

        counted
            .app
            .open_document_at(PathBuf::from("/tmp/handed.darkroom"));
        ui.ui_mut().request_repaint();
        counted.passes = 0;
        ui.frame_app(&mut counted);
        assert_eq!(counted.passes, 1, "by keyboard {by_keyboard}");
        assert_eq!(ui.widgets(Some("Save As")).len(), 0, "the menu closed");
        assert_eq!(
            ui.ui().focus(),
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

/// An edit that lands after pass A, as a menu's Undo does, first records its node in pass B,
/// which has no rects for it. That frame shows neither the node nor its wires, only the 1 of the 3
/// that does not touch it, and asks the next frame by itself, with no input and no change under
/// the pointer. That frame shows the node and all 3 in one pass. An Undo from the keyboard lands
/// before pass A, so its own frame shows them all.
#[test]
fn a_node_and_its_wires_appear_together_after_an_undo() {
    use scenarium::GraphId;

    use crate::gui::command::Command;
    use crate::gui::pane::graph_ui::wid;

    let mut ui = Harness::new(UVec2::new(1600, 1000));
    let Chained { mut counted, node } = chained(ui.ui_mut());
    ui.ui_mut().request_repaint();
    for _ in 0..4 {
        ui.frame_app(&mut counted);
    }
    assert_eq!(wires_anchored(&counted.app), 3);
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
        ui.key(Command::Delete.chord_keys());
        for _ in 0..2 {
            ui.frame_app(counted);
        }
        assert!(body(ui).is_none(), "deleted");
        let document = counted.app.session.open.document();
        assert!(document.graphs.main().find(node).is_none());
    };

    delete(&mut ui, &mut counted);
    counted.undo_after_pass = true;
    ui.ui_mut().request_repaint();
    counted.passes = 0;
    let report = ui.frame_app(&mut counted);
    assert_eq!(counted.passes, 2);
    assert!(body(&ui).is_none(), "laid out unseen");
    assert_eq!(wires_anchored(&counted.app), 1, "the other wire");
    assert!(report.repaint_requested, "the edit asks the next frame");
    counted.passes = 0;
    let report = ui.frame_app(&mut counted);
    assert_eq!(counted.passes, 1);
    assert!(body(&ui).is_some(), "the node shows");
    assert_eq!(wires_anchored(&counted.app), 3, "with all its wires");
    assert!(!report.repaint_requested, "settled");

    delete(&mut ui, &mut counted);
    ui.key(Command::Undo.chord_keys());
    ui.frame_app(&mut counted);
    assert!(body(&ui).is_some(), "the chord's own frame shows it");
    assert_eq!(wires_anchored(&counted.app), 3);

    // An edit no frame raised owes its pass too, as a command run between frames does.
    delete(&mut ui, &mut counted);
    counted.app.run_command(AppCommand::Undo);
    ui.ui_mut().request_repaint();
    counted.passes = 0;
    ui.frame_app(&mut counted);
    assert_eq!(counted.passes, 2, "the record and the relayout it owed");
    assert!(body(&ui).is_some(), "the command's frame shows it");
    assert_eq!(wires_anchored(&counted.app), 3);
}

/// File ▸ Pack Resources copies the file a Load Image node reads into the document's
/// resources folder and points its path there, as one undo entry, once the copies are made: a
/// second command until then is refused, and an input given another file meanwhile keeps it. New,
/// a cancel and a Save As each stop a pack, which then edits nothing. An untitled document has no folder, so the command only
/// says so.
#[test]
fn pack_resources_points_the_paths_at_the_copies_as_one_edit() {
    use scenarium::{ConstValue, InputPort, Node, PortId};

    use crate::core::document::Document;
    use crate::core::document::graph_view::NodePlacement;

    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::new(
        ui.ui_mut(),
        LaunchInputs {
            preferences: PreferencesStore::Memory.open(),
            document: None,
            recovery: None,
            dialogs: Dialogs::new(DialogFallback::Refuse),
        },
    );
    app.run_command(AppCommand::File(FileCommand::PackResources));
    assert!(
        app.status
            .cur()
            .is_some_and(|message| message.line.contains("save the document first")),
        "{:?}",
        app.status.cur()
    );

    let dir = TempDir::new("darkroom-pack-resources");
    let picture = dir.join("pic.tiff");
    fs::write(&picture, b"tiff bytes").unwrap();
    let library = app.runtime.library.cur();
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
    let mut open = OpenDocument::over(scene);
    let document = dir.join("scene.darkroom");
    open.save_to(library, &document, SavedPaths::Relative, Overwrite::Always)
        .unwrap();
    app.open_driven(&document, UnsavedEdits::Refuse).unwrap();

    app.run_command(AppCommand::File(FileCommand::PackResources));
    assert!(palantir::App::is_busy(&app));
    assert!(app.status.cur().is_none());
    app.run_command(AppCommand::File(FileCommand::PackResources));
    assert!(
        app.status
            .cur()
            .is_some_and(|message| message.line.contains("being packed")),
        "{:?}",
        app.status.cur()
    );
    let other = Binding::Const(ConstValue::FsPath("/other.tiff".to_owned()));
    app.session.apply_edit(
        GraphId::Main,
        GraphIntent::SetInput {
            input: repointed,
            to: Some(other.clone()),
        },
        app.runtime.library.cur(),
        &mut app.requests,
    );
    let mut settle = |app: &mut App| {
        while {
            ui.ui_mut().request_repaint();
            ui.frame_app(app);
            app.jobs.status().is_some()
        } {
            assert!(ui.wait_for_wake(Duration::from_secs(10)));
        }
    };
    settle(&mut app);
    assert!(app.status.cur().is_none(), "the refusal left with the job");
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
    assert_eq!(bound_at(&app, repointed), other);
    assert_eq!(
        bound(&app),
        Binding::Const(ConstValue::FsPath(copy.to_str().unwrap().to_owned()))
    );
    assert_eq!(fs::read(&copy).unwrap(), b"tiff bytes");
    app.run_command(AppCommand::Undo);
    assert_eq!(bound(&app), Binding::Const(ConstValue::FsPath(path)));

    // A pack that was cancelled is still ending as another is asked for: the word of the refusal
    // goes with it.
    app.run_command(AppCommand::File(FileCommand::PackResources));
    app.run_command(AppCommand::File(FileCommand::CancelJob));
    app.run_command(AppCommand::File(FileCommand::PackResources));
    assert!(app.status.cur().is_some());
    settle(&mut app);
    assert!(app.status.cur().is_none());

    // The copies would lie beside the old file. A plain save moves nothing.
    let unpacked = bound(&app);
    app.run_command(AppCommand::File(FileCommand::PackResources));
    app.run_command(AppCommand::File(FileCommand::Save));
    assert_eq!(app.status.cur(), None);
    app.dialogs
        .queue(DialogAnswer::Path(dir.join("moved.darkroom")));
    app.run_command(AppCommand::File(FileCommand::SaveAs));
    settle(&mut app);
    assert!(
        app.status
            .cur()
            .is_some_and(|message| message.line.starts_with("the pack stopped")),
        "{:?}",
        app.status.cur()
    );
    assert_eq!(bound(&app), unpacked);

    app.run_command(AppCommand::File(FileCommand::PackResources));
    app.perform(PendingTransition::New);
    settle(&mut app);
    assert!(app.session.open.document().graphs.main().is_empty());
    assert!(!app.session.open.can_undo());
}

/// Raise each dialog over the open document: the prompt, the export of `compound` and the replace
/// of the `Preview` it holds.
fn raise(app: &mut App, dialog: &str, compound: CompoundId) {
    match dialog {
        "discard" => {
            app.session.open.set_dirty(true);
            app.run_command(AppCommand::File(FileCommand::New));
        }
        "export" => app.run_command(AppCommand::Export { compound }),
        "replace" => {
            let graph = GraphId::Compound(compound);
            let node_id = preview_in(app, compound);
            let with = Node::from(app.runtime.library.cur().by_name("Load Image").unwrap());
            app.run_command(AppCommand::ProposeReplace {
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
    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = App::offscreen(ui.ui_mut());
    for dialog in ["discard", "export", "replace"] {
        let open = preview_in_a_compound(app.runtime.library.cur(), compound);
        app.adopt_document(open);
        raise(&mut app, dialog, compound);
        let frame = |ui: &mut Harness, app: &mut App| {
            ui.ui_mut().request_repaint();
            ui.frame_app(app);
            ui.rect(part_wid(dialog, "title")).is_some()
        };
        frame(&mut ui, &mut app);
        assert!(frame(&mut ui, &mut app), "{dialog} is up");
        app.open_driven(&next, UnsavedEdits::Discard).unwrap();
        assert!(app.session.dialog.is_none(), "{dialog}");
        assert!(!frame(&mut ui, &mut app), "{dialog} is gone");
    }

    let open = preview_in_a_compound(app.runtime.library.cur(), compound);
    app.adopt_document(open);
    raise(&mut app, "export", compound);
    app.session.open.set_dirty(true);
    app.open_document_at(next.clone());
    assert!(
        matches!(
            &app.session.dialog,
            Some(DocumentDialog::Discard(DiscardPrompt {
                transition: PendingTransition::OpenAt(path)
            })) if *path == next
        ),
        "{:?}",
        app.session.dialog
    );
}

/// A Replace confirmed in a compound locked while its dialog was up is refused in the click's two
/// passes, its reason on the status line; one that lands leaves neither a relayout nor a run
/// owed past its frame.
#[test]
fn a_confirmed_replace_lands_or_says_why_in_its_own_frame() {
    let compound = CompoundId::from_u128(1);
    for locked in [true, false] {
        let mut ui = Harness::new(UVec2::new(1200, 800));
        let mut counted = CountedPasses {
            app: App::offscreen(ui.ui_mut()),
            passes: 0,
            undo_after_pass: false,
        };
        let open = preview_in_a_compound(counted.app.runtime.library.cur(), compound);
        counted.app.adopt_document(open);
        raise(&mut counted.app, "replace", compound);
        for _ in 0..3 {
            ui.ui_mut().request_repaint();
            ui.frame_app(&mut counted);
        }
        let document = counted.app.session.open.document_mut();
        document.sides.get_mut(&compound).unwrap().locked = locked;
        ui.key(Key::Enter);
        counted.passes = 0;
        ui.frame_app(&mut counted);
        assert_eq!(counted.passes, 2);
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
        let load = app.runtime.library.cur().by_name("Load Image").unwrap();
        assert_eq!(
            held.iter().any(|node| node.func_id() == Some(load.id())),
            !locked
        );
        assert!(!app.requests.owes_relayout());
        assert!(!app.requests.take_run());
    }
}

/// A warning about an edit stands until the next thing the person does: an edit that lands, a
/// selection among them, or a run asked for. A refusal after a refusal keeps its line, and an
/// undo that names a graph no tab shows keeps its own past the next idle frame.
#[test]
fn a_warning_about_an_edit_stands_until_the_next_act() {
    use scenarium::Boundary;

    let compound = CompoundId::from_u128(1);
    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = App::offscreen(ui.ui_mut());
    let open = preview_in_a_compound(app.runtime.library.cur(), compound);
    app.adopt_document(open);
    let edit = |app: &mut App, graph, intent| {
        app.session
            .apply_edit(graph, intent, app.runtime.library.cur(), &mut app.requests);
        app.run_commands();
        app.status.cur().map(|message| message.line.to_owned())
    };
    let add = || GraphIntent::add_node(Vec2::ZERO, NodeId::unique(), Node::from(Boundary::Inputs));
    let inside = GraphId::Compound(compound);
    let lock = |app: &mut App, locked| {
        let document = app.session.open.document_mut();
        document.sides.get_mut(&compound).unwrap().locked = locked;
    };
    let refused = Some(
        EditRefusal::ReadOnly {
            why: ReadOnly::Locked,
        }
        .to_string(),
    );

    lock(&mut app, true);
    assert_eq!(edit(&mut app, inside, add()), refused);
    assert_eq!(edit(&mut app, inside, add()), refused);
    let select = GraphIntent::SetSelection {
        to: BTreeSet::from([ItemId::Node(preview_in(&app, compound))]),
    };
    assert_eq!(edit(&mut app, inside, select), None, "a selection landed");

    assert_eq!(edit(&mut app, inside, add()), refused);
    app.run_command(AppCommand::Run(RunCommand::Once));
    assert_eq!(app.status.cur(), None, "a run asked for");

    lock(&mut app, false);
    assert_eq!(edit(&mut app, inside, add()), None);
    app.requests.push_app(AppCommand::Undo);
    app.run_commands();
    ui.ui_mut().request_repaint();
    ui.frame_app(&mut app);
    assert_eq!(
        app.status.cur().map(|message| message.line),
        Some("undid an edit in compound \"Inner\", which no tab shows")
    );
}

/// A compound that follows the library takes the library's definition as the scan lands, the
/// constant its new interface has no port for kept as a ghost, which the frame ends saying; and
/// as a document opens after the scan, as one undo entry. A follower in sync leaves its document
/// clean. A publish then puts this document's definition in the library, and is refused over a file
/// that changed since the scan.
#[test]
fn a_follower_updates_on_the_scan_and_as_a_document_opens() {
    use std::thread;
    use std::time::Instant;

    use scenarium::{DataType, GraphSet, InputDecl, InputPort, Numbered, PortId, Ports};

    use crate::core::document::sync_state::{DefinitionDigest, Synced};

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
    let mut file = Document::default();
    insert_compound(&mut file, compound, theirs.clone());
    file.sides.get_mut(&compound).unwrap().shared = true;
    let save = |document: Document, path: &Path| {
        OpenDocument::over(document)
            .save_to(
                &Library::default(),
                path,
                SavedPaths::Relative,
                Overwrite::Always,
            )
            .unwrap();
    };
    save(file, &folder.join("lib.darkroom"));
    let digest = |graphs: &GraphSet| graphs.digest(compound);
    let following = |held: &Compound, amount: Option<i64>| {
        let mut document = Document::default();
        insert_compound(&mut document, compound, held.clone());
        let synced = DefinitionDigest::of(&document.graphs, compound);
        let side = document.sides.get_mut(&compound).unwrap();
        side.follows = true;
        side.synced = Some(Synced {
            library: synced.clone(),
            local: synced,
        });
        let node = document.graphs.main_mut().add(Node::instance(compound));
        document
            .main_view
            .node_placements
            .insert(node, NodePlacement::default());
        if let Some(amount) = amount {
            document.graphs.main_mut().set_input_binding(
                InputPort::new(node, input),
                Binding::Const(ConstValue::Int(amount)),
            );
        }
        document
    };
    let line = |app: &App| app.status.cur().map(|message| message.line.to_owned());

    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::offscreen(ui.ui_mut());
    app.adopt_document(OpenDocument::over(following(&ours, Some(3))));
    app.preferences.library_folder = Some(folder);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.library_scan.library().entries().is_empty() {
        assert!(Instant::now() < deadline, "the scan lands");
        thread::yield_now();
        ui.ui_mut().request_repaint();
        ui.frame_app(&mut app);
    }
    let library = app.library_scan.library().entry(compound).unwrap().digest;
    assert_eq!(digest(&app.session.open.document().graphs), library);
    assert_eq!(
        line(&app).as_deref(),
        Some("the update kept 1 binding(s) its ports no longer hold as ghosts")
    );

    let behind = following(&ours, None);
    let synced = digest(&behind.graphs);
    assert_ne!(synced, library);
    save(behind, &dir.join("behind.darkroom"));
    save(following(&theirs, None), &dir.join("level.darkroom"));
    app.open_driven(&dir.join("behind.darkroom"), UnsavedEdits::Discard)
        .unwrap();
    assert_eq!(digest(&app.session.open.document().graphs), library);
    assert_eq!(
        line(&app).as_deref(),
        Some("updated 1 followed compound(s) from the library")
    );
    app.run_command(AppCommand::Undo);
    assert_eq!(
        digest(&app.session.open.document().graphs),
        synced,
        "one entry"
    );
    assert!(!app.session.open.can_undo());
    app.open_driven(&dir.join("level.darkroom"), UnsavedEdits::Discard)
        .unwrap();
    assert!(!app.session.open.is_dirty(), "in sync already");

    // A publish writes the file, records both sides' digests, and has the folder read again.
    let mut mine = following(&ours, None);
    mine.sides.get_mut(&compound).unwrap().follows = false;
    app.adopt_document(OpenDocument::over(mine));
    app.run_command(AppCommand::Publish { compound });
    // `None` while the library is outdated.
    let listed = |app: &App| {
        let entry = app.library_scan.library().entry(compound);
        entry.map(|entry| entry.digest)
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while listed(&app).is_none_or(|digest| digest == library) {
        assert!(Instant::now() < deadline, "the scan lands");
        thread::yield_now();
        ui.ui_mut().request_repaint();
        ui.frame_app(&mut app);
    }
    let document = app.session.open.document();
    assert_eq!(listed(&app), Some(digest(&document.graphs)));
    assert_eq!(
        document.sides[&compound].synced,
        Some(Synced {
            library: DefinitionDigest::of(&document.graphs, compound),
            local: DefinitionDigest::of(&document.graphs, compound),
        })
    );
    assert_eq!(line(&app), None);

    // The file moved since the scan: the publish says so and has the folder read again, and what
    // it said stands past the scan.
    let ours = listed(&app);
    let mut file = Document::default();
    insert_compound(&mut file, compound, theirs);
    file.sides.get_mut(&compound).unwrap().shared = true;
    let shared = app.preferences.library_folder.clone().unwrap();
    save(file, &shared.join("lib.darkroom"));
    app.run_command(AppCommand::Publish { compound });
    let moved = PublishError::Moved {
        path: shared.join("lib.darkroom"),
    };
    assert_eq!(line(&app), Some(moved.to_string()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while listed(&app).is_none_or(|digest| Some(digest) == ours) {
        assert!(Instant::now() < deadline, "the scan lands");
        thread::yield_now();
        ui.ui_mut().request_repaint();
        ui.frame_app(&mut app);
    }
    assert_eq!(line(&app), Some(moved.to_string()));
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

    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = launch_recovering(&mut ui, &folder);
    let title = |ui: &Harness, named: &str| !ui.widgets(Some(named)).is_empty();
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    assert!(title(&ui, "scene.darkroom"), "the newest first");
    let desktop = dir.join("desktop.darkroom");
    save_empty(&desktop);
    app.session.open.set_dirty(true);
    app.open_document_at(desktop.clone());
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    assert!(!title(&ui, "scene.darkroom"), "the prompt in its place");
    ui.click(part_wid("discard", "discard"));
    frame(&mut ui, &mut app);
    assert_eq!(app.session.open.path(), Some(desktop.as_path()));
    frame(&mut ui, &mut app);
    assert!(title(&ui, "scene.darkroom"), "asked again");
    ui.key(Key::Enter);
    frame(&mut ui, &mut app);
    assert!(!app.asks());
    assert_eq!(app.session.open.path(), Some(path.as_path()));
    assert_eq!(app.session.open.document(), lost.document());
    assert!(app.session.open.is_dirty());
    let recovery = app.recovery.as_mut().unwrap();
    assert!(recovery.holds_restored(), "until this session's is written");
    recovery.finish_write();
    assert!(!recovery.holds_restored());
    assert_eq!(
        copies(&folder),
        2,
        "this session's, and the one not answered"
    );
    app.quit();
    assert_eq!(copies(&folder), 1);
    drop(app);

    leave_behind(&folder, &lost, Duration::from_secs(500));
    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = launch_recovering(&mut ui, &folder);
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    assert!(title(&ui, "a new document"));
    ui.click(part_wid("recover", "discard"));
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    assert!(title(&ui, "scene.darkroom"), "then the older");
    assert_eq!(copies(&folder), 1);
    ui.click(part_wid("recover", "later"));
    frame(&mut ui, &mut app);
    assert!(!app.asks());
    app.quit();
    drop(app);
    assert_eq!(copies(&folder), 1, "for the launch after");

    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = launch_recovering(&mut ui, &folder);
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    assert!(title(&ui, "scene.darkroom"), "asked again");
    ui.key(Key::Enter);
    frame(&mut ui, &mut app);
    assert_eq!(app.session.open.path(), Some(path.as_path()));
    assert!(app.session.open.is_dirty());
    app.end_recovery();
    drop(app);
    assert_eq!(copies(&folder), 0);
    drop(Recovery::open(&folder).unwrap());
    let names: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["folder.lock"]);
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

    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = launch_recovering(&mut ui, &folder);
    press(&mut ui, &mut app, "recover", "restore");
    assert_eq!(app.session.open.path(), Some(scene.as_path()));
    app.run_command(AppCommand::File(FileCommand::Save));
    assert!(matches!(
        app.session.dialog,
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
    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = launch_recovering(&mut ui, &file.join("recovery"));
    assert!(app.recovery.is_none());
    assert!(!app.asks());
    app.session.open.set_dirty(true);
    frame(&mut ui, &mut app);
    app.quit();
    assert!(app.quit_flag().is_raised());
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
        let mut ui = Harness::new(UVec2::new(1200, 800));
        let mut app = App::offscreen(ui.ui_mut());
        let library = app.runtime.library.cur();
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
        app.adopt_document(OpenDocument::over(document));

        raise(&mut app, "export", compound);
        for _ in 0..2 {
            frame(&mut ui, &mut app);
        }
        if ticked {
            ui.click(bundle_wid(0));
            frame(&mut ui, &mut app);
        }
        let to = dir.join(name);
        app.dialogs.queue(DialogAnswer::Path(to.clone()));
        press(&mut ui, &mut app, "export", "export");
        while app.jobs.status().is_some() {
            assert!(ui.wait_for_wake(Duration::from_secs(10)));
            frame(&mut ui, &mut app);
        }
        assert_eq!(app.status.cur().is_none(), written, "{name}");
        assert_eq!(fs::is_file(&to), written, "{name}");
        if !written {
            continue;
        }
        let loaded = OpenDocument::load(to, app.runtime.library.cur()).unwrap();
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

    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = App::offscreen(ui.ui_mut());
    frame(&mut ui, &mut app);
    ui.ui_mut().clipboard().set_text(&text);
    ui.key(Command::Paste.chord_keys());
    frame(&mut ui, &mut app);
    assert!(app.session.open.document().graphs.main().is_empty());
    let line = app.status.cur().map(|message| message.line.to_owned());
    assert_eq!(
        line.as_deref(),
        Some(
            "the clip does not fit this graph: new node does not resolve: the library holds no func \
             under its id"
        )
    );
}
