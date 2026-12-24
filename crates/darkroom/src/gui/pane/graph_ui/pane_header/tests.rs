use glam::Vec2;
use palantir::ColorScheme;
use scenarium::{Compound, CompoundId, GraphId, InstancePath, Interface, Node, NodeId};

use crate::core::document::Document;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::sync_state::{DefinitionDigest, Synced};
use crate::gui::pane::graph_ui::pane_header::crumbs::{Crumb, CrumbTarget, for_each_crumb};
use crate::gui::pane::graph_ui::pane_header::library_actions::{
    Names, library_wid, make_unique_wid,
};
use crate::gui::pane::graph_ui::pane_header::{band_wid, right_wid};
use crate::gui::theme::Theme;

/// The band floats over the main graph's canvas, which fills the pane from its top, reads
/// Main, and its zoom control lists the camera's commands, each raising its framing of the
/// pane it sits on.
#[test]
fn the_band_names_the_pane_and_its_zoom_lists_the_camera() {
    use crate::gui::app::session::internals::SessionHarness;
    use crate::gui::command::Command;
    use crate::gui::frame::app_command::AppCommand;
    use crate::gui::frame::framing::Framing;
    use crate::gui::frame::pane_ask::PaneAsk;
    use crate::gui::pane::graph_ui::canvas;
    use crate::gui::pane::graph_ui::pane_header::{MAIN, zoom_control_wid};

    let mut h = SessionHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    let band = h.ui.rect(band_wid(GraphId::Main)).expect("the band");
    let canvas =
        h.ui.rect(canvas::outer_wid(GraphId::Main))
            .expect("the canvas");
    assert_eq!(canvas.min, band.min, "the band over the canvas's top");
    assert!(
        h.ui.widgets(Some(MAIN))
            .iter()
            .any(|widget| widget.text == MAIN)
    );
    let zoom = h.ui.rect(zoom_control_wid(GraphId::Main)).unwrap();
    assert!(
        h.ui.widgets(Some("100%"))
            .iter()
            .any(|widget| widget.text == "100%")
    );

    h.ui.click(zoom.center());
    h.frame();
    h.prime(2);
    let label = Command::ZoomToFit.spec().label;
    let row =
        h.ui.widgets(Some(label))
            .into_iter()
            .find(|widget| widget.text.starts_with(label))
            .expect("the zoom control lists Zoom to Fit");
    h.ui.click(row.id);
    let commands = h.frame();
    assert!(
        matches!(
            commands[..],
            [AppCommand::Pane {
                graph: GraphId::Main,
                ask: PaneAsk::Frame(Framing::Fit)
            }]
        ),
        "{commands:?}"
    );
}

/// A drag on the zoom control zooms the camera, 200 px right from 100 % to 200 %, then 400 px
/// down from there to 50 %, and opens no menu; its width holds while its figures go from four
/// glyphs to three.
#[test]
fn a_drag_on_the_zoom_control_zooms_and_holds_its_width() {
    use palantir::PointerButton;

    use crate::gui::app::session::internals::SessionHarness;
    use crate::gui::command::Command;
    use crate::gui::pane::graph_ui::pane_header::zoom_control_wid;

    let mut h = SessionHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    let control = h.ui.rect(zoom_control_wid(GraphId::Main)).unwrap();
    let drag = |h: &mut SessionHarness, by: Vec2| {
        let at = control.center();
        h.ui.press(at, PointerButton::Left);
        h.frame();
        h.ui.drag_to(at + by);
        h.prime(2);
        h.ui.release(PointerButton::Left);
        h.prime(2);
        h.session.open.document().main_view.viewport.zoom
    };
    assert_eq!(drag(&mut h, Vec2::new(200.0, 0.0)), 2.0);
    assert_eq!(drag(&mut h, Vec2::new(0.0, 400.0)), 0.5);
    let label = Command::ZoomToFit.spec().label;
    assert!(
        !h.ui
            .widgets(Some(label))
            .iter()
            .any(|widget| widget.text.starts_with(label)),
        "a drag opens no menu"
    );
    assert!(
        h.ui.widgets(Some("50%"))
            .iter()
            .any(|widget| widget.text == "50%")
    );
    let after = h.ui.rect(zoom_control_wid(GraphId::Main)).unwrap();
    assert_eq!(after.size, control.size);
}

/// Esc on a held zoom drag puts the camera back and ends the drag, though the button stays down,
/// and leaves the selection, which it clears once nothing is held.
#[test]
fn esc_on_a_held_zoom_drag_ends_it_and_keeps_the_selection() {
    use palantir::{Key, PointerButton};

    use crate::core::document::item_id::ItemId;
    use crate::gui::app::session::internals::SessionHarness;
    use crate::gui::pane::graph_ui::pane_header::zoom_control_wid;

    let mut fixture = DocumentFixture::probes(1);
    let node = *fixture
        .document
        .main_view
        .node_placements
        .keys()
        .next()
        .unwrap();
    fixture
        .document
        .main_view
        .selected
        .insert(ItemId::Node(node));
    let mut h = SessionHarness::new(fixture);
    h.prime(2);
    let start = h.session.open.document().main_view.viewport;
    let view = |h: &SessionHarness| {
        let view = &h.session.open.document().main_view;
        (view.viewport, view.selected.contains(&ItemId::Node(node)))
    };
    let at = h.ui.rect(zoom_control_wid(GraphId::Main)).unwrap().center();
    h.ui.press(at, PointerButton::Left);
    h.frame();
    h.ui.drag_to(at + Vec2::new(200.0, 0.0));
    h.prime(2);
    assert_eq!(view(&h).0.zoom, 2.0);

    h.ui.key(Key::Escape);
    h.prime(2);
    assert_eq!(view(&h), (start, true));
    h.ui.drag_to(at + Vec2::new(400.0, 0.0));
    h.prime(2);
    assert_eq!(view(&h), (start, true), "the drag is over");
    h.ui.release(PointerButton::Left);
    h.prime(2);
    h.ui.key(Key::Escape);
    h.prime(2);
    assert_eq!(view(&h), (start, false));
}

/// A compound's band in a 500 px pane, its path, count of uses and actions wider than the
/// pane, cuts the pane's name: the controls' pill narrows from its width in a 1400 px pane and
/// ends at least a margin clear of the right side, whose actions keep their places, Lock as in
/// the wide pane, and which stands whole a margin inside the pane.
#[test]
fn a_compound_band_too_wide_for_its_pane_cuts_the_name() {
    use glam::UVec2;

    use crate::gui::app::session::internals::SessionHarness;

    let mut fixture = DocumentFixture::default();
    let compound = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        compound,
        Compound::new(
            "A compound named past any narrow pane",
            Interface::default(),
        ),
    );
    let instance = fixture.add_instance(compound);
    fixture.add_instance(compound);
    fixture
        .document
        .enter(compound, Some(InstancePath::new(&[instance])));
    let mut h = SessionHarness::new(fixture);
    let graph = GraphId::Compound(compound);
    let rects = |h: &SessionHarness| {
        let rect = |id| h.ui.rect(id).expect("recorded");
        [
            rect(band_wid(graph)),
            rect(band_wid(graph).with("controls")),
            rect(right_wid(graph)),
            rect(library_wid(compound, "lock")),
        ]
    };
    h.ui.resize(UVec2::new(1400, 800));
    h.prime(2);
    let [_, wide_controls, _, wide_lock] = rects(&h);
    h.ui.resize(UVec2::new(500, 800));
    h.prime(2);
    let [band, controls, right, lock] = rects(&h);
    let margin = Theme::new(ColorScheme::Dark).space.sm;
    assert_eq!(band.size.w, 500.0, "{band:?}");
    assert!(controls.size.w < wide_controls.size.w, "{controls:?}");
    assert_eq!(lock.size, wide_lock.size, "Lock reads whole");
    assert!(right.min.x <= lock.min.x, "{lock:?} in {right:?}");
    assert!(lock.max().x <= right.max().x, "{lock:?} in {right:?}");
    assert!(
        controls.max().x + margin <= right.min.x,
        "{controls:?} before {right:?}"
    );
    assert_eq!(
        right.max().x,
        band.max().x - margin,
        "{right:?} in {band:?}"
    );
}

/// The band's chips act: Run on Change, on at the start, asks for Manual; on a compound placed
/// twice and shown through one instance, Lock locks it and shows its on state, a second press
/// unlocks it, and Make Unique gives that instance a copy of its own, which the pane then
/// shows, the compound left with its other use.
#[test]
fn the_bands_chips_toggle_the_run_mode_the_lock_and_make_unique() {
    use crate::core::io::preferences::run_mode::RunMode;
    use crate::gui::app::session::internals::SessionHarness;
    use crate::gui::frame::app_command::AppCommand;

    let mut fixture = DocumentFixture::default();
    let compound = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        compound,
        Compound::new("Adjust", Interface::default()),
    );
    let instance = fixture.add_instance(compound);
    fixture.add_instance(compound);
    fixture
        .document
        .enter(compound, Some(InstancePath::new(&[instance])));
    let mut h = SessionHarness::new(fixture);
    h.prime(2);
    let graph = GraphId::Compound(compound);
    let press = |h: &mut SessionHarness, id| {
        let at = h.ui.rect(id).expect("the chip").center();
        h.ui.click(at);
        let commands = h.frame();
        h.prime(2);
        commands
    };

    let commands = press(&mut h, band_wid(graph).with("run_on_change"));
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, AppCommand::SetRunMode(RunMode::Manual))),
        "{commands:?}"
    );

    let locked = |h: &SessionHarness| h.session.open.document().sides[&compound].locked;
    press(&mut h, library_wid(compound, "lock"));
    assert!(locked(&h), "locked");
    press(&mut h, library_wid(compound, "lock"));
    assert!(!locked(&h), "unlocked");

    press(&mut h, make_unique_wid(compound));
    let document = h.session.open.document();
    assert_eq!(document.graphs.uses(compound).count(), 1);
    let GraphId::Compound(copy) = document.active() else {
        panic!("the pane shows a compound");
    };
    assert_ne!(copy, compound, "the pane shows the copy");
    assert_eq!(document.graphs.uses(copy).count(), 1);
}

/// A compound that changed here and in the library offers Update and Publish, and no Follow:
/// a first press on Publish arms it and shows the check and the cross, the cross disarms it
/// with no write, and the check asks for the publish once. Update then puts the library's
/// definition in place, so the two stand in sync: Update and Publish go, and Follow comes, whose
/// press makes the copy follow the library and shows its on state.
#[test]
fn the_library_chips_update_publish_once_asked_and_follow() {
    use common::TempDir;
    use scenarium::Library;

    use crate::core::io::document;
    use crate::core::io::document::Replace;
    use crate::core::io::document::saved_paths::SavedPaths;
    use crate::core::shared_library::scan;
    use crate::gui::app::session::internals::SessionHarness;
    use crate::gui::frame::app_command::AppCommand;

    let dir = TempDir::new("darkroom-band-library");
    let compound = CompoundId::from_u128(1);
    let mut library_file = DocumentFixture::default();
    insert_compound(
        &mut library_file.document,
        compound,
        Compound::new("Adjust", Interface::default()),
    );
    library_file
        .document
        .sides
        .get_mut(&compound)
        .unwrap()
        .shared = true;
    document::save(
        &library_file.document,
        &Library::default(),
        &dir.join("library.darkroom"),
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();

    let mut fixture = DocumentFixture::default();
    insert_compound(
        &mut fixture.document,
        compound,
        Compound::new("Adjust, changed here", Interface::default()),
    );
    let instance = fixture.add_instance(compound);
    fixture
        .document
        .enter(compound, Some(InstancePath::new(&[instance])));
    let mut h = SessionHarness::new(fixture);
    h.shared = scan(dir.path());
    h.prime(2);
    let chip = |h: &SessionHarness, part| h.ui.rect(library_wid(compound, part));
    let press = |h: &mut SessionHarness, part| {
        let at = chip(h, part).expect("the chip shows").center();
        h.ui.click(at);
        let commands = h.frame();
        h.prime(2);
        commands
    };
    let published = |commands: &[AppCommand]| {
        commands
            .iter()
            .filter(|command| matches!(command, AppCommand::Publish { .. }))
            .count()
    };
    assert!(chip(&h, "update").is_some());
    assert!(chip(&h, "follow").is_none(), "no Follow over local changes");
    assert!(chip(&h, "publish_yes").is_none(), "not armed");

    assert_eq!(published(&press(&mut h, "publish")), 0);
    assert!(chip(&h, "publish_yes").is_some(), "armed");
    let question = "overwrite the library's changes to Adjust in library.darkroom?";
    assert_eq!(h.ui.widgets(Some(question)).len(), 1);
    assert_eq!(published(&press(&mut h, "publish_no")), 0);
    assert!(chip(&h, "publish_yes").is_none(), "disarmed");
    press(&mut h, "publish");
    h.session.open.touch_definition();
    h.prime(2);
    assert!(
        chip(&h, "publish_yes").is_none(),
        "asked of another definition"
    );
    press(&mut h, "publish");
    assert_eq!(published(&press(&mut h, "publish_yes")), 1);
    assert!(chip(&h, "publish_yes").is_none(), "answered");

    press(&mut h, "update");
    let document = h.session.open.document();
    assert_eq!(
        document.graphs.compound(compound).unwrap().decl.name,
        "Adjust"
    );
    assert!(chip(&h, "update").is_none(), "in sync");
    assert!(chip(&h, "publish").is_none(), "in sync");
    // Level by equality alone, as a pasted copy is, it starts to follow from the library's
    // definition of now, so the library's next change is an update to it.
    let digest = DefinitionDigest::of(&document.graphs, compound);
    let sides = &mut h.session.open.document_mut().sides;
    sides.get_mut(&compound).unwrap().synced = None;
    press(&mut h, "follow");
    let side = &h.session.open.document().sides[&compound];
    assert!(side.follows);
    assert_eq!(
        side.synced,
        Some(Synced {
            library: digest.clone(),
            local: digest,
        })
    );

    // The library moves on, so Follow brings its definition with it, one entry to undo.
    press(&mut h, "follow");
    let document = h.session.open.document().clone();
    let mut library_file = DocumentFixture::default();
    let moved = Compound::new("Adjust more", Interface::default());
    insert_compound(&mut library_file.document, compound, moved);
    let side = library_file.document.sides.get_mut(&compound).unwrap();
    side.shared = true;
    document::save(
        &library_file.document,
        &Library::default(),
        &dir.join("library.darkroom"),
        SavedPaths::Relative,
        Replace::Any,
    )
    .unwrap();
    // A header of its own, as a scan made here is no newer than the first.
    let mut h = SessionHarness::new(DocumentFixture {
        document,
        library: Library::default(),
    });
    h.shared = scan(dir.path());
    h.prime(2);
    let standing = |h: &SessionHarness| {
        let document = h.session.open.document();
        (
            document.sides[&compound].follows,
            document.graphs.digest(compound) == h.shared.entry(compound).unwrap().digest,
        )
    };
    assert_eq!(standing(&h), (false, false));
    press(&mut h, "follow");
    assert_eq!(standing(&h), (true, true));
    assert!(h.undo());
    assert_eq!(standing(&h), (false, false), "one entry took both back");

    // The library's own file, open here, is no copy: the path says so and offers nothing.
    h.prime(2);
    let own = "this is the library's file";
    assert!(chip(&h, "update").is_some());
    assert!(h.ui.widgets(Some(own)).is_empty());
    h.session.open.set_path(dir.join("library.darkroom"));
    h.prime(2);
    assert!(chip(&h, "update").is_none());
    assert!(chip(&h, "follow").is_none());
    assert!(!h.ui.widgets(Some(own)).is_empty());
}

/// Two names read whole, and past them the rest are counted.
#[test]
fn a_long_list_of_names_is_counted() {
    for (count, words) in [
        (1, "A"),
        (2, "A and B"),
        (3, "A, B and 1 more"),
        (4, "A, B and 2 more"),
    ] {
        let names = ["A", "B", "C", "D"].map(str::to_owned);
        assert_eq!(Names(&names[..count]).to_string(), words);
    }
}

/// The path down to a compound two levels in names the main graph, the enclosing compound
/// through the outer instance, and the compound itself; shown through no instance it names
/// the main graph and the compound alone.
#[test]
fn the_header_names_each_graph_down_to_the_pane() {
    let mut fixture = DocumentFixture::default();
    let [inner, outer] = [1, 2].map(CompoundId::from_u128);
    insert_compound(
        &mut fixture.document,
        inner,
        Compound::new("Inner", Interface::default()),
    );
    let mut enclosing = Compound::new("Outer", Interface::default());
    let inner_instance = NodeId::from_u128(20);
    let placed = Node::instance(inner);
    enclosing.graph.insert(inner_instance, placed);
    insert_compound(&mut fixture.document, outer, enclosing);
    let outer_instance = fixture.add_instance(outer);
    let mut document = fixture.document;
    let crumbs = |document: &Document| {
        let mut crumbs = Vec::new();
        for_each_crumb(document, inner, |Crumb { name, target }| {
            crumbs.push((name.to_string(), target));
        });
        crumbs
    };
    let main = ("Main".to_string(), CrumbTarget::Main);
    let here = ("Inner".to_string(), CrumbTarget::Here);

    assert_eq!(crumbs(&document), [main.clone(), here.clone()]);
    document.enter(
        inner,
        Some(InstancePath::new(&[outer_instance, inner_instance])),
    );
    assert_eq!(
        crumbs(&document),
        [
            main,
            (
                "Outer".to_string(),
                CrumbTarget::Enter {
                    compound: outer,
                    through: InstancePath::new(&[outer_instance]),
                }
            ),
            here,
        ]
    );
    assert_eq!(document.active(), GraphId::Compound(inner));
}
