use glam::Vec2;
use palantir::ColorScheme;
use palantir::{Modifiers, PointerButton};

use crate::core::document::internals::DocumentFixture;
use crate::core::document::item_id::ItemId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::pane::graph_ui::gesture::gestures::HeldGesture;
use crate::gui::pane::graph_ui::gesture::selection_ui::border;
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
use crate::gui::theme::Theme;

/// Escape cancels a rubber band: no `SetSelection`, and the next band starts from a clean base. A
/// band still running after Esc would commit on release; the second band checks that `base` was
/// not left behind to add the abandoned selection to the next drag.
#[test]
fn escape_cancels_a_rubber_band_and_leaves_no_residue() {
    use palantir::Key;

    let fixture = DocumentFixture::probes(2);
    let (a, b) = (fixture.node(0), fixture.node(1));
    let mut h = CanvasHarness::new(
        fixture
            .placed(a, Vec2::new(40.0, 40.0))
            .placed(b, Vec2::new(400.0, 40.0)),
    );
    h.prime(2);

    let empty = Vec2::new(20.0, 400.0);
    h.ui.press(empty, PointerButton::Left);
    h.frame();
    h.ui.drag_to(Vec2::new(700.0, 60.0));
    h.frame();
    h.ui.key(Key::Escape);
    let cancelled = h.frame();
    assert!(
        cancelled.is_empty(),
        "a cancelled band commits nothing: {cancelled:?}"
    );
    h.ui.release(PointerButton::Left);
    let after = h.frame();
    assert!(
        after.is_empty(),
        "and the release of a cancelled band commits nothing either: {after:?}"
    );

    // A fresh band over `a` alone must select exactly `a`; if the cancelled drag's `base`
    // survived, `b` would ride along. The nodes sit at x = 40 and x = 400, so a sweep stopping at
    // x = 150 reaches only the first.
    h.ui.press(empty, PointerButton::Left);
    h.frame();
    h.ui.drag_to(Vec2::new(150.0, 100.0));
    h.frame();
    h.ui.release(PointerButton::Left);
    let intents = h.frame();
    assert!(
        matches!(
            intents[..],
            [GraphIntent::SetSelection { ref to }] if to.len() == 1 && to.contains(&ItemId::Node(a)),
        ),
        "the next band selects only what it swept, with no residue from the \
         cancelled one: {intents:?} (b = {b:?})"
    );
}

/// A band the window's lost focus cut off selects nothing, as on Esc.
#[test]
fn a_band_cut_off_selects_nothing() {
    use palantir::InputEvent;

    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    h.ui.press(Vec2::new(20.0, 400.0), PointerButton::Left);
    h.frame();
    h.ui.drag_to(Vec2::new(700.0, 60.0));
    h.frame();
    let Some(HeldGesture::Band(band)) = h.graph_ui.gestures.held() else {
        panic!("the band is held");
    };
    assert_eq!(band.preview().len(), 1);
    h.ui.on_input(InputEvent::SurfaceFocusLost);
    let cut = h.frame();
    assert!(cut.is_empty(), "{cut:?}");
    assert!(!matches!(
        h.graph_ui.gestures.held(),
        Some(HeldGesture::Band(_))
    ));
}

/// A Shift-band commits the union of what it swept and what was already selected, counting a node
/// in both once. `base` arrives sorted, but the sweep appends in paint order and can add a node
/// twice; `Selection::swept` binary-searches the result, and an unsorted or duplicated sweep
/// paints the wrong selection and trips its debug assertion.
#[test]
fn a_shift_band_unions_with_the_committed_selection_counting_overlap_once() {
    let fixture = DocumentFixture::probes(2);
    let (a, b) = (fixture.node(0), fixture.node(1));
    let mut h = CanvasHarness::new(
        fixture
            .placed(a, Vec2::new(40.0, 40.0))
            .placed(b, Vec2::new(260.0, 40.0)),
    );
    // `a` is already selected and the band sweeps both, so `a` reaches the swept buffer twice.
    h.document_mut().main_view.selected.insert(ItemId::Node(a));
    h.prime(2);

    h.ui.hold_modifiers(Modifiers::SHIFT);
    h.ui.press(Vec2::new(20.0, 400.0), PointerButton::Left);
    h.frame();
    h.ui.drag_to(Vec2::new(700.0, 60.0));
    h.frame();
    h.ui.release(PointerButton::Left);
    let intents = h.frame();

    // Both nodes, each once: the duplicate was folded before the `BTreeSet`.
    assert!(
        matches!(
            intents[..],
            [GraphIntent::SetSelection { ref to }]
                if to.len() == 2
                    && to.contains(&ItemId::Node(a))
                    && to.contains(&ItemId::Node(b)),
        ),
        "the shift band commits both nodes exactly once: {intents:?} (a = {a:?}, b = {b:?})"
    );
    assert!(
        h.graph_ui.gestures.held().is_none(),
        "the release frame paints the committed set, which its drain just wrote"
    );
}

/// The band's border is one hairline on screen at every zoom: its world width times the zoom is
/// 1 px, so 2 world px at 50 % and half a world px at 200 %.
#[test]
fn the_band_border_is_a_screen_hairline_at_every_zoom() {
    let theme = Theme::new(ColorScheme::Dark);
    for (zoom, world) in [(0.5, 2.0), (1.0, 1.0), (2.0, 0.5)] {
        assert_eq!(border(&theme, zoom).width, world, "{zoom}");
        assert_eq!(world * zoom, theme.stroke.hairline);
    }
}
