use palantir::ColorScheme;
use scenarium::{Compound, CompoundId, GraphId, InstancePath, Interface, Node, NodeId};

use crate::core::document::Document;
use crate::core::document::internals::{DocumentFixture, insert_compound, library_file};
use crate::core::document::navigation::Navigation;
use crate::core::document::sync_state::Synced;
use crate::core::document_file::internals::save;
use crate::gui::pane::graph_ui::pane_header::crumbs::{self, CrumbTarget};
use crate::gui::pane::graph_ui::pane_header::library_actions::{
    Names, library_wid, make_unique_wid,
};
use crate::gui::pane::graph_ui::pane_header::{actions_wid, path_wid};
use crate::gui::pane::graph_ui::wid;
use crate::gui::theme::Theme;

/// A compound's band in a 500 px pane, its path, count of uses and actions wider than the
/// pane, cuts the pane's name: the path's bar narrows from its width in a 1400 px pane and
/// ends at least a margin clear of the actions, Lock as wide as in the wide pane, whose bar stands
/// whole a margin inside the pane.
#[test]
fn a_compound_band_too_wide_for_its_pane_cuts_the_name() {
    use glam::UVec2;

    use crate::gui::app::session::test_internals::SessionHarness;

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
    fixture.document.navigate(Navigation::Enter {
        compound,
        through: Some(InstancePath::new(&[instance])),
    });
    let mut h = SessionHarness::new(fixture);
    let graph = GraphId::Compound(compound);
    let rects = |h: &SessionHarness| {
        let rect = |id| h.ui.rect(id).expect("recorded");
        [
            rect(wid::pane_header(graph)),
            rect(path_wid(graph)),
            rect(actions_wid(graph)),
            rect(library_wid(compound, "lock")),
        ]
    };
    h.ui.resize(UVec2::new(1400, 800));
    h.prime(2);
    let [_, wide_path, _, wide_lock] = rects(&h);
    h.ui.resize(UVec2::new(500, 800));
    h.prime(2);
    let [band, path, right, lock] = rects(&h);
    let margin = Theme::new(ColorScheme::Dark).space.sm;
    assert_eq!(band.size.w, 500.0, "{band:?}");
    assert!(path.size.w < wide_path.size.w, "{path:?}");
    assert_eq!(lock.size, wide_lock.size, "Lock reads whole");
    assert!(right.min.x <= lock.min.x, "{lock:?} in {right:?}");
    assert!(lock.max().x <= right.max().x, "{lock:?} in {right:?}");
    assert!(
        path.max().x + margin <= right.min.x,
        "{path:?} before {right:?}"
    );
    assert_eq!(
        right.max().x,
        band.max().x - margin,
        "{right:?} in {band:?}"
    );
}

/// The band's chips act: on a compound placed twice and shown through one instance, Lock locks it and shows its on state, a second press
/// unlocks it, and Make Unique gives that instance a copy of its own, which the pane then
/// shows, the compound left with its other use.
#[test]
fn the_bands_chips_toggle_the_lock_and_make_unique() {
    use crate::gui::app::session::test_internals::SessionHarness;

    let mut fixture = DocumentFixture::default();
    let compound = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        compound,
        Compound::new("Adjust", Interface::default()),
    );
    let instance = fixture.add_instance(compound);
    fixture.add_instance(compound);
    fixture.document.navigate(Navigation::Enter {
        compound,
        through: Some(InstancePath::new(&[instance])),
    });
    let mut h = SessionHarness::new(fixture);
    h.prime(2);
    let press = |h: &mut SessionHarness, id| {
        let at = h.ui.rect(id).expect("the chip").center();
        h.ui.click(at);
        let commands = h.frame();
        h.prime(2);
        commands
    };

    let locked = |h: &SessionHarness| {
        h.shell.session.open.document().sides[&compound]
            .marks
            .locked
    };
    press(&mut h, library_wid(compound, "lock"));
    assert!(locked(&h), "locked");
    press(&mut h, library_wid(compound, "lock"));
    assert!(!locked(&h), "unlocked");

    press(&mut h, make_unique_wid(compound));
    let document = h.shell.session.open.document();
    assert_eq!(document.graphs.uses(compound).count(), 1);
    let GraphId::Compound(copy) = document.workspace().active() else {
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

    use crate::core::shared_library::test_internals::scan;
    use crate::gui::app::session::test_internals::SessionHarness;
    use crate::gui::frame::app_command::AppCommand;

    let dir = TempDir::new("darkroom-band-library");
    let compound = CompoundId::from_u128(1);
    let share = |compound: CompoundId, name: &str| {
        let file = library_file(compound, Compound::new(name, Interface::default()));
        save(&file, &Library::default(), &dir.join("library.darkroom"));
    };
    share(compound, "Adjust");

    let mut fixture = DocumentFixture::default();
    insert_compound(
        &mut fixture.document,
        compound,
        Compound::new("Adjust, changed here", Interface::default()),
    );
    let instance = fixture.add_instance(compound);
    fixture.document.navigate(Navigation::Enter {
        compound,
        through: Some(InstancePath::new(&[instance])),
    });
    let mut h = SessionHarness::new(fixture);
    h.shell.shared = scan(dir.path());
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
    h.shell.session.open.touch_definition();
    h.prime(2);
    assert!(
        chip(&h, "publish_yes").is_none(),
        "asked of another definition"
    );
    press(&mut h, "publish");
    assert_eq!(published(&press(&mut h, "publish_yes")), 1);
    assert!(chip(&h, "publish_yes").is_none(), "answered");

    press(&mut h, "update");
    let document = h.shell.session.open.document();
    assert_eq!(
        document.graphs.compound(compound).unwrap().decl.name,
        "Adjust"
    );
    assert!(chip(&h, "update").is_none(), "in sync");
    assert!(chip(&h, "publish").is_none(), "in sync");
    // Level by equality alone, as a pasted copy is, it starts to follow from the library's
    // definition of now, so the library's next change is an update to it.
    let sides = &mut h.shell.session.open.document_mut().sides;
    sides.get_mut(&compound).unwrap().marks.synced = None;
    press(&mut h, "follow");
    let document = h.shell.session.open.document();
    let side = &document.sides[&compound];
    assert!(side.marks.follows);
    assert_eq!(
        side.marks.synced,
        Some(Synced::level(&document.graphs, compound))
    );

    // The library moves on, so Follow brings its definition with it, one entry to undo.
    press(&mut h, "follow");
    let document = h.shell.session.open.document().clone();
    share(compound, "Adjust more");
    // A header of its own, as a scan made here is no newer than the first.
    let mut h = SessionHarness::new(DocumentFixture {
        document,
        library: Library::default(),
    });
    h.shell.shared = scan(dir.path());
    h.prime(2);
    let standing = |h: &SessionHarness| {
        let document = h.shell.session.open.document();
        (
            document.sides[&compound].marks.follows,
            document.graphs.digest(compound) == h.shell.shared.entry(compound).unwrap().digest,
        )
    };
    assert_eq!(standing(&h), (false, false));
    press(&mut h, "follow");
    assert_eq!(standing(&h), (true, true));
    assert!(h.shell.undo());
    assert_eq!(standing(&h), (false, false), "one entry took both back");

    // The library's own file, open here, is no copy: the path says so and offers nothing.
    h.prime(2);
    let own = "this is the library's file";
    assert!(chip(&h, "update").is_some());
    assert!(h.ui.widgets(Some(own)).is_empty());
    h.shell.session.open.set_path(dir.join("library.darkroom"));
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
        crumbs::crumbs(document, inner)
            .map(|crumb| (crumb.name.to_string(), crumb.target))
            .collect::<Vec<_>>()
    };
    let main = ("Main".to_string(), CrumbTarget::Main);
    let here = ("Inner".to_string(), CrumbTarget::Here);

    assert_eq!(crumbs(&document), [main.clone(), here.clone()]);
    document.navigate(Navigation::Enter {
        compound: inner,
        through: Some(InstancePath::new(&[outer_instance, inner_instance])),
    });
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
    assert_eq!(document.workspace().active(), GraphId::Compound(inner));
}
