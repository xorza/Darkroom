use std::mem;

use scenarium::GraphId;

use super::*;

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

/// A handed-in document waits on the prompt while the open one has unsaved edits, and the
/// answer decides: Don't Save opens it, a Save whose dialog is cancelled leaves the edits and
/// the document open, as Cancel does. Each answer takes the prompt down.
#[test]
fn a_handed_in_document_waits_on_the_prompt_and_its_answer() {
    use common::TempDir;
    use glam::UVec2;
    use palantir::Harness;

    use crate::core::io::document::saved_paths::SavedPaths;
    use crate::gui::app::discard_dialog::DiscardOutcome;

    let dir = TempDir::new("darkroom-discard-prompt");
    let handed = dir.join("handed.darkroom");
    OpenDocument::default()
        .save_to(&Library::default(), &handed, SavedPaths::Relative)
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
        assert!(app.discard.is_up(), "{choice:?}: the prompt holds the open");
        assert_eq!(app.session.open.path(), None);

        let answered = app
            .discard
            .answer(DiscardOutcome {
                choice,
                dont_ask_again: false,
            })
            .unwrap();
        app.apply_discard_outcome(answered);
        assert!(!app.discard.is_up(), "{choice:?}: the answer takes it down");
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

    use crate::core::io::document::saved_paths::SavedPaths;

    let dir = TempDir::new("darkroom-driven-open");
    let document = dir.join("scene.darkroom");
    OpenDocument::default()
        .save_to(&Library::default(), &document, SavedPaths::Relative)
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

    use crate::core::io::document::saved_paths::SavedPaths;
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
        .save_to(&Library::default(), &document, SavedPaths::Relative)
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
            geometry.ports.center(PortRef::from(input)).is_some()
                && geometry.ports.center(PortRef::from(output)).is_some()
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
/// resources folder and points its path there, as one undo entry; an untitled document has
/// no folder, so the command only says so.
#[test]
fn pack_resources_points_the_paths_at_the_copies_as_one_edit() {
    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::Harness;
    use scenarium::{ConstValue, InputPort, Node, PortId};

    use crate::core::document::Document;
    use crate::core::document::graph_view::NodePlacement;
    use crate::core::io::document::saved_paths::SavedPaths;
    use crate::gui::dialogs::DialogFallback;

    let mut ui = Harness::new(UVec2::new(800, 600));
    let mut app = App::new(
        ui.ui_mut(),
        LaunchInputs {
            preferences: PreferencesStore::Memory.open(),
            document: None,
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
    let node_id = scene.graphs.main_mut().add(Node::from(load));
    scene
        .main_view
        .node_placements
        .insert(node_id, NodePlacement::default());
    let port = InputPort::new(node_id, PortId::new(1));
    let path = picture.to_str().unwrap().to_owned();
    scene
        .graphs
        .main_mut()
        .set_input_binding(port, Binding::Const(ConstValue::FsPath(path.clone())));
    let mut open = OpenDocument::over(scene);
    let document = dir.join("scene.darkroom");
    open.save_to(library, &document, SavedPaths::Relative)
        .unwrap();
    app.open_driven(&document, UnsavedEdits::Refuse).unwrap();

    app.run_command(AppCommand::File(FileCommand::PackResources));
    let copy = dir
        .join("scene.darkroom-resources")
        .join(blake3::hash(b"tiff bytes").to_hex().as_str())
        .join("pic.tiff");
    let bound = |app: &App| {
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
    assert_eq!(
        bound(&app),
        Binding::Const(ConstValue::FsPath(copy.to_str().unwrap().to_owned()))
    );
    assert_eq!(fs::read(&copy).unwrap(), b"tiff bytes");
    app.run_command(AppCommand::Undo);
    assert_eq!(bound(&app), Binding::Const(ConstValue::FsPath(path)));
}
