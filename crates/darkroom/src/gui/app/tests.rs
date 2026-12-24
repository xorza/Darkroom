use std::collections::BTreeSet;
use std::mem;

use scenarium::{Compound, DataType, GraphId, Interface, Node, NodeId};

use super::*;
use crate::core::document::Document;
use crate::core::document::compound_side::ReadOnly;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::internals::insert_compound;
use crate::core::document::item_id::ItemId;
use crate::core::edit::error::EditRefusal;
use crate::core::io::document::saved_paths::SavedPaths;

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
    use common::TempDir;
    use glam::UVec2;
    use palantir::Harness;
    use scenarium::{InputDecl, Numbered, PortId, Ports};

    use crate::gui::dialogs::DialogAnswer;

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
        app.run_command(AppCommand::Edit(EditCommand::PickPath(PathPick {
            target: PathPickTarget::InterfaceDefault { compound, port },
            path_type: PathType::Dir,
        })));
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
    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::Harness;

    let dir = TempDir::new("darkroom-discard-prompt");
    let handed = dir.join("handed.darkroom");
    OpenDocument::default()
        .save_to(
            &Library::default(),
            &handed,
            SavedPaths::Relative,
            Overwrite::Always,
        )
        .unwrap();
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

    // The save the prompt asked for fails, for a folder that is gone and for a file another
    // program changed: the edits stay unsaved, the open they held back does not happen, and the
    // failure or the question shows.
    let changed = dir.join("changed.darkroom");
    OpenDocument::default()
        .save_to(
            &Library::default(),
            &changed,
            SavedPaths::Relative,
            Overwrite::Always,
        )
        .unwrap();
    for (path, conflict) in [
        (dir.join("gone").join("scene.darkroom"), false),
        (changed, true),
    ] {
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::offscreen(ui.ui_mut());
        if conflict {
            app.open_document_at(path.clone());
            fs::write(&path, b"theirs").unwrap();
        } else {
            app.session.open.set_path(path.clone());
        }
        app.session.open.set_dirty(true);
        app.open_document_at(handed.clone());
        let Some(DocumentDialog::Discard(prompt)) = app.session.dialog.take() else {
            panic!("the prompt holds the open");
        };
        app.apply_discard_outcome(
            prompt.transition,
            DiscardOutcome {
                choice: DiscardChoice::Save,
                dont_ask_again: false,
            },
        );
        assert_eq!(app.session.open.path(), Some(path.as_path()));
        assert!(app.session.open.is_dirty());
        if conflict {
            assert!(matches!(
                app.session.dialog,
                Some(DocumentDialog::Conflict(_))
            ));
            assert_eq!(fs::read(&path).unwrap(), b"theirs");
            // Answered Overwrite.
            app.save_document(&path, Overwrite::Always);
            assert!(!app.session.open.is_dirty());
            assert_ne!(fs::read(&path).unwrap(), b"theirs");
        } else {
            let failed = |app: &App| {
                let line = &app.status.cur().expect("the failure shows").line;
                assert!(line.starts_with("save failed: "), "{line}");
                assert_eq!(app.session.open.path(), Some(path.as_path()));
                assert!(app.session.open.is_dirty());
            };
            failed(&app);
            app.save_document(&dir.join("gone2").join("b.darkroom"), Overwrite::Always);
            failed(&app);
        }
    }
}

/// A launch owes one run for the document it opened, as a later open does.
#[test]
fn a_launch_owes_a_run_for_its_document() {
    use common::TempDir;
    use glam::UVec2;
    use palantir::Harness;

    use crate::core::io::preferences::preferences_store::PreferencesStore;
    use crate::gui::dialogs::{DialogFallback, Dialogs};
    use crate::internals::fixture;

    let dir = TempDir::new("darkroom-launch-run");
    let path = fixture::previews_beside_a_save(dir.path());
    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::new(
        ui.ui_mut(),
        LaunchInputs {
            preferences: PreferencesStore::Memory.open(),
            document: Some(path.clone()),
            recovery: None,
            dialogs: Dialogs::new(DialogFallback::Refuse),
        },
    );
    assert_eq!(app.session.open.path(), Some(path.as_path()));
    assert!(app.requests.take_run(), "the launch owes a run");
    assert!(!app.requests.take_run(), "one run");
}

/// A view capture asks frames until its image lands, and the app reads as busy only while a
/// preview converts, which wakes the window; File ▸ Quit raises the quit flag at once, as a
/// clone of it reads, and closes the window as its pass ends.
#[test]
fn a_capture_asks_frames_and_a_quit_closes_the_window() {
    use glam::UVec2;
    use palantir::{App as _, Harness, WindowCommand};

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
    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::Harness;

    let dir = TempDir::new("darkroom-driven-open");
    let document = dir.join("scene.darkroom");
    OpenDocument::default()
        .save_to(
            &Library::default(),
            &document,
            SavedPaths::Relative,
            Overwrite::Always,
        )
        .unwrap();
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
    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::Harness;

    use crate::gui::dialogs::DialogAnswer;
    use crate::gui::dialogs::DialogFallback;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum File {
        Valid,
        Unparsable,
        Unreadable,
    }

    let dir = TempDir::new("darkroom-scripted-open");
    let document = dir.join("scene.darkroom");
    OpenDocument::default()
        .save_to(
            &Library::default(),
            &document,
            SavedPaths::Relative,
            Overwrite::Always,
        )
        .unwrap();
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
    use glam::UVec2;
    use palantir::OffscreenHost;
    use palantir::internals::headless_test_gpu;

    let gpu = headless_test_gpu();
    let target = gpu.target("darkroom.test.cold", UVec2::new(1600, 1000));
    let mut host = OffscreenHost::builder(gpu.handles()).build();
    let mut counted = CountedPasses {
        app: App::offscreen(host.ui_mut()),
        passes: 0,
        undo_after_pass: false,
    };
    counted
        .app
        .open_document_at(PathBuf::from("sample/sample.darkroom"));
    host.frame(target.as_target(), &mut counted);
    assert_eq!(counted.passes, 2, "the warmup and the pass past it");
    assert_eq!(wires_anchored(&counted.app), 13);
}

/// The input stage acts on a frame's input once, over the frame's two passes: a click on a
/// node's body selects, on bare canvas clears, a right click opens the node's menu, and a
/// drag's latch and stop move a node, or a rubber band, once.
#[test]
fn the_input_stage_acts_once_over_a_frames_two_passes() {
    use glam::{UVec2, Vec2};
    use palantir::{Harness, Locator, PointerButton};

    use crate::core::document::viewport::Viewport;
    use crate::gui::pane::graph_ui::{canvas, wid};

    const NODE: &str = "Auto Stretch";

    let mut ui = Harness::new(UVec2::new(1600, 1000));
    let mut counted = CountedPasses {
        app: App::offscreen(ui.ui_mut()),
        passes: 0,
        undo_after_pass: false,
    };
    counted
        .app
        .open_document_at(PathBuf::from("sample/sample.darkroom"));
    let document = counted.app.session.open.document_mut();
    let node = document
        .graphs
        .main()
        .iter()
        .find(|node| node.name.as_deref() == Some(NODE))
        .expect("the sample holds the node")
        .node_id;
    let moved_from = document.main_view.node_placements[&node].pos;
    // The camera at zoom 1 with the node in view, whatever the sample was saved at, so a drag
    // moves the node by the pixels it travels.
    document.main_view.viewport = Viewport {
        pan: Vec2::splat(200.0) - moved_from,
        zoom: 1.0,
    };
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
    ui.key(palantir::Key::Escape);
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
    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::Harness;

    use crate::core::document::tab_ref::TabRef;
    use crate::gui::dialogs::DialogFallback;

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
    let frame = |ui: &mut Harness, app: &mut App| {
        ui.ui_mut().request_repaint();
        ui.frame_app(app);
    };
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
    use glam::UVec2;
    use palantir::{Harness, PointerButton};

    use crate::gui::command::Command;
    use crate::gui::pane::graph_ui::pane_header;

    let mut ui = Harness::new(UVec2::new(1600, 1000));
    let mut counted = CountedPasses {
        app: App::offscreen(ui.ui_mut()),
        passes: 0,
        undo_after_pass: false,
    };
    counted
        .app
        .open_document_at(PathBuf::from("sample/sample.darkroom"));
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
    use glam::UVec2;
    use palantir::{Harness, Key};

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
    }
}

/// An edit that lands after pass A, as a menu's Undo does, first records its node in pass B,
/// which has no rects for it. That frame shows neither the node nor its wires, the other 5 of
/// the sample's 7, and asks the next frame by itself, with no input and no change under the
/// pointer. That frame shows the node and all 7 in one pass. An Undo from the keyboard lands
/// before pass A, so its own frame shows them all.
#[test]
fn a_node_and_its_wires_appear_together_after_an_undo() {
    use glam::UVec2;
    use palantir::Harness;

    use scenarium::GraphId;

    use crate::gui::command::Command;
    use crate::gui::pane::graph_ui::wid;

    const NODE: &str = "Auto Stretch";

    let mut ui = Harness::new(UVec2::new(1600, 1000));
    let mut counted = CountedPasses {
        app: App::offscreen(ui.ui_mut()),
        passes: 0,
        undo_after_pass: false,
    };
    counted
        .app
        .open_document_at(PathBuf::from("sample/sample.darkroom"));
    ui.ui_mut().request_repaint();
    for _ in 0..4 {
        ui.frame_app(&mut counted);
    }
    assert_eq!(wires_anchored(&counted.app), 13);
    // The node's body, which a hidden node does not list. By its id, as the sample's zoom draws
    // its nodes at the title level, whose hidden words a widget's text still names; a delete
    // and its undo keep the id.
    let node_id = counted
        .app
        .session
        .open
        .document()
        .graphs
        .main()
        .iter()
        .find(|node| node.name.as_deref() == Some(NODE))
        .expect("the sample holds the node")
        .node_id;
    let title = |ui: &Harness| {
        ui.widgets(None)
            .into_iter()
            .find(|widget| widget.id == wid::body(GraphId::Main, node_id))
    };

    let delete = |ui: &mut Harness, counted: &mut CountedPasses| {
        let node = title(ui).expect("the node shows").id;
        // A second click in the span would open the title's rename editor, which takes the key.
        ui.advance_past_double_click();
        ui.click(node);
        ui.frame_app(counted);
        ui.key(Command::Delete.chord_keys());
        for _ in 0..2 {
            ui.frame_app(counted);
        }
        assert!(title(ui).is_none(), "deleted");
        let document = counted.app.session.open.document();
        assert!(
            document
                .graphs
                .main()
                .iter()
                .all(|node| node.name.as_deref() != Some(NODE))
        );
    };

    delete(&mut ui, &mut counted);
    counted.undo_after_pass = true;
    ui.ui_mut().request_repaint();
    counted.passes = 0;
    let report = ui.frame_app(&mut counted);
    assert_eq!(counted.passes, 2);
    assert!(title(&ui).is_none(), "laid out unseen");
    assert_eq!(wires_anchored(&counted.app), 11, "the other wires");
    assert!(report.repaint_requested, "the edit asks the next frame");
    counted.passes = 0;
    let report = ui.frame_app(&mut counted);
    assert_eq!(counted.passes, 1);
    assert!(title(&ui).is_some(), "the node shows");
    assert_eq!(wires_anchored(&counted.app), 13, "with all its wires");
    assert!(!report.repaint_requested, "settled");

    delete(&mut ui, &mut counted);
    ui.key(Command::Undo.chord_keys());
    ui.frame_app(&mut counted);
    assert!(title(&ui).is_some(), "the chord's own frame shows it");
    assert_eq!(wires_anchored(&counted.app), 13);

    // An edit no frame raised owes its pass too, as a command run between frames does.
    delete(&mut ui, &mut counted);
    counted.app.run_command(AppCommand::Undo);
    ui.ui_mut().request_repaint();
    counted.passes = 0;
    ui.frame_app(&mut counted);
    assert_eq!(counted.passes, 2, "the record and the relayout it owed");
    assert!(title(&ui).is_some(), "the command's frame shows it");
    assert_eq!(wires_anchored(&counted.app), 13);
}

/// File ▸ Pack Resources copies the file a Load Image node reads into the document's
/// resources folder and points its path there, as one undo entry, once the copies are made: a
/// second command until then is refused, and an input given another file meanwhile keeps it. New
/// stops a pack, which then edits nothing. An untitled document has no folder, so the command only
/// says so.
#[test]
fn pack_resources_points_the_paths_at_the_copies_as_one_edit() {
    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::Harness;
    use scenarium::{ConstValue, InputPort, Node, PortId};

    use crate::core::document::Document;
    use crate::core::document::graph_view::NodePlacement;
    use crate::gui::dialogs::DialogFallback;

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
    use common::TempDir;
    use glam::UVec2;
    use palantir::Harness;

    use crate::gui::app::confirm_dialog;

    let dir = TempDir::new("darkroom-dialog-document");
    let next = dir.join("next.darkroom");
    OpenDocument::default()
        .save_to(
            &Library::default(),
            &next,
            SavedPaths::Relative,
            Overwrite::Always,
        )
        .unwrap();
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
            ui.rect(confirm_dialog::part_wid(dialog, "title")).is_some()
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
    use glam::UVec2;
    use palantir::{Harness, Key};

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
    use glam::{UVec2, Vec2};
    use palantir::Harness;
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
/// clean. A publish then puts this document's definition in the library.
#[test]
fn a_follower_updates_on_the_scan_and_as_a_document_opens() {
    use std::thread;
    use std::time::Instant;

    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::Harness;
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
        let synced = digest(&document.graphs);
        let side = document.sides.get_mut(&compound).unwrap();
        side.follows = true;
        side.synced = Some(Synced {
            library: synced,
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
    let listed = |app: &App| app.library_scan.library().entry(compound).unwrap().digest;
    let deadline = Instant::now() + Duration::from_secs(5);
    while listed(&app) == library {
        assert!(Instant::now() < deadline, "the scan lands");
        thread::yield_now();
        ui.ui_mut().request_repaint();
        ui.frame_app(&mut app);
    }
    let document = app.session.open.document();
    assert_eq!(listed(&app), digest(&document.graphs));
    assert_eq!(
        document.sides[&compound].synced,
        Some(Synced {
            library: listed(&app),
            local: digest(&document.graphs),
        })
    );
}

/// Unsaved work a crashed session left is asked about at the next launch, over whatever document
/// opens meanwhile. Restore opens it unsaved under its own path, and the old copy goes once this
/// session's own holds the work; a quit leaves nothing. Discard asks about the next copy, with
/// Return on Restore again.
#[test]
fn unsaved_work_of_a_crashed_session_is_offered_and_restored() {
    use std::time::Duration;

    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::{Harness, Key};

    use crate::core::io::recovery::Recovery;
    use crate::core::io::recovery::internals::leave_behind;
    use crate::gui::app::recover_dialog;
    use crate::gui::dialogs::DialogFallback;

    let dir = TempDir::new("darkroom-recover");
    let folder = dir.join("recovery");
    let copies = || {
        fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "ron"))
            .count()
    };
    let launch = |ui: &mut Harness| {
        App::new(
            ui.ui_mut(),
            LaunchInputs {
                preferences: PreferencesStore::Memory.open(),
                document: None,
                recovery: Some(folder.clone()),
                dialogs: Dialogs::new(DialogFallback::Refuse),
            },
        )
    };
    let frame = |ui: &mut Harness, app: &mut App| {
        ui.ui_mut().request_repaint();
        ui.frame_app(app);
    };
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
    let mut app = launch(&mut ui);
    let title = |ui: &Harness, named: &str| !ui.widgets(Some(named)).is_empty();
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    assert!(title(&ui, "scene.darkroom"), "the newest first");
    let desktop = dir.join("desktop.darkroom");
    OpenDocument::default()
        .save_to(
            &Library::default(),
            &desktop,
            SavedPaths::Relative,
            Overwrite::Always,
        )
        .unwrap();
    app.open_document_at(desktop.clone());
    assert_eq!(app.session.open.path(), Some(desktop.as_path()));
    frame(&mut ui, &mut app);
    ui.key(Key::Enter);
    frame(&mut ui, &mut app);
    assert!(app.session.dialog.is_none());
    assert_eq!(app.session.open.path(), Some(path.as_path()));
    assert_eq!(app.session.open.document(), lost.document());
    assert!(app.session.open.is_dirty());
    // The write that started ends, and only then does the old copy go.
    for _ in 0..1000 {
        if copies() == 2 && !app.recovery.as_ref().unwrap().holds_restored() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
        frame(&mut ui, &mut app);
    }
    assert_eq!(copies(), 2, "this session's, and the one not answered");
    app.quit();
    assert_eq!(copies(), 1);
    drop(app);

    leave_behind(&folder, &lost, Duration::from_secs(500));
    let mut ui = Harness::new(UVec2::new(1200, 800));
    let mut app = launch(&mut ui);
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    assert!(title(&ui, "a new document"));
    ui.click(recover_dialog::button_wid("discard"));
    frame(&mut ui, &mut app);
    frame(&mut ui, &mut app);
    assert!(title(&ui, "scene.darkroom"), "then the older");
    assert_eq!(copies(), 1);
    ui.key(Key::Enter);
    frame(&mut ui, &mut app);
    assert_eq!(app.session.open.path(), Some(path.as_path()));
    assert!(app.session.open.is_dirty());
    app.drop_recovery();
    drop(app);
    assert_eq!(copies(), 0);
    drop(Recovery::open(&folder).unwrap());
    let names: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["folder.lock"]);
}
