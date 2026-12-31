use std::time::Duration;

use super::*;
use glam::UVec2;
use palantir::ColorScheme;
use palantir::{PointerButton, RgbaF32};
use scenarium::internals::test_graph::TestGraph;
use scenarium::{DataType, FuncId, Graph, GraphId, Library, PortId, internals};

use crate::core::document::internals::DocumentFixture;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
use crate::gui::pane::graph_ui::wid;

fn enlarge(t: &mut palantir::Theme) {
    t.base.text.font_size *= 3.0;
    t.widgets.menu.padding = palantir::Spacing::all(24.0);
    t.widgets.menu.gap = 12.0;
}

fn bulk_library(n: usize) -> Library {
    let mut library = Library::default();
    for i in 0..n {
        library.add(
            internals::stub_func(FuncId::unique(), format!("func{i:02}"))
                .category("Bulk")
                .build(),
        );
    }
    library
}

/// The new-node palette keeps its search field and its results inside the height cap, at whatever
/// height the field measures. The results `Scroll` needs an explicit cap of its own: a stack hands
/// every non-`Fill` child its full main extent, so a `Hug` scroll offered the popup's cap takes
/// all of it and shoves the search row past the bottom. The second case scales the field's text
/// and the popup's padding well up.
#[test]
fn the_palette_sizes_its_results_area_from_the_search_row_it_actually_has() {
    use palantir::Rect;

    const SURFACE: UVec2 = UVec2::new(1200, 900);

    #[derive(Debug, Clone, Copy)]
    struct Palette {
        field: Rect,
        results: Rect,
        cap: f32,
    }

    /// Records one palette open, in the stock dark theme with `restyle` applied.
    fn open_palette(restyle: impl Fn(&mut palantir::Theme)) -> Palette {
        // Enough rows in one category to overflow any sane cap.
        let library = bulk_library(60);
        let mut h = CanvasHarness::shaping_text(
            DocumentFixture::with_library(Graph::default(), library),
            SURFACE,
        );
        let mut theme = palantir::Theme::stock(ColorScheme::Dark);
        restyle(&mut theme);
        h.window.dark = h.ui.assets().load_theme(theme).unwrap();

        h.frame();
        h.ui.right_click(Vec2::new(500.0, 400.0));
        h.prime(2);

        let cap = popup_cap(&h.ctx.theme, SURFACE.y as f32);
        Palette {
            field: h.ui.rect(search_row_wid()).expect("search row recorded"),
            results: h.ui.rect(results_wid()).expect("results recorded"),
            cap,
        }
    }

    /// The field sits above the results, and the two plus the popup's inset fit the cap with no
    /// slack the inset doesn't account for, catching an allowance that over-subtracts as well as
    /// one that under-subtracts.
    fn assert_fits(palette: Palette, menu: &palantir::MenuTheme, label: &str) {
        let Palette {
            field,
            results,
            cap,
        } = palette;
        assert!(
            field.max().y <= results.min.y + 0.5,
            "{label}: the results overlap the search field ({field:?} vs {results:?})",
        );
        // The inset is the theme's padding plus the panel's border, which palantir folds into the
        // padding on every side.
        let inset = menu.padding.sums().h + 2.0 * menu.panel.paint.border.width;
        let used = inset + (results.max().y - field.min.y);
        assert!(
            used <= cap + 0.5,
            "{label}: field {} and results {} overflow the {cap} cap (used {used})",
            field.size.h,
            results.size.h,
        );
        // With 60 rows the results always want more room than they get, so an over-subtracting
        // allowance would leave a dead band.
        assert!(
            used >= cap - 1.0,
            "{label}: {} px of the {cap} cap went unused (used {used})",
            cap - used,
        );
    }

    let plain = palantir::Theme::stock(ColorScheme::Dark);
    let small = open_palette(|_| {});
    assert_fits(small, &plain.widgets.menu, "default theme");

    // Restyle both terms a fixed allowance could never track; the results area has to give up
    // exactly what they took.
    let mut restyled = palantir::Theme::stock(ColorScheme::Dark);
    enlarge(&mut restyled);
    let big = open_palette(enlarge);
    assert_fits(big, &restyled.widgets.menu, "bigger field and popup");

    assert!(
        big.field.size.h > small.field.size.h,
        "the field really did grow: {} → {}",
        small.field.size.h,
        big.field.size.h,
    );
    assert!(
        big.results.size.h < small.results.size.h,
        "and the results gave up the difference: {} → {}",
        small.results.size.h,
        big.results.size.h,
    );
}

/// An idle frame that only paints must not read as the canvas having been away: the open palette
/// focuses its search field, whose caret blink wakes the runtime with no input and no record
/// pass. A stamp that counted painted frames would see a gap at every blink and reset every
/// in-flight gesture on the next real frame; the reset is `GraphUi`-wide, so the palette stands
/// in for every gesture.
#[test]
fn a_caret_blink_does_not_read_as_the_canvas_having_been_away() {
    const IDLE: Duration = Duration::from_millis(600);

    let mut h = CanvasHarness::new(DocumentFixture::with_library(
        Graph::default(),
        bulk_library(12),
    ));
    h.frame();
    let anchor = Vec2::new(500.0, 400.0);
    h.ui.right_click(anchor);
    // The third settles the hover of the palette that opened under the pointer.
    h.prime(3);
    let opened = h.ui.rect(results_wid()).expect("the palette opened");

    h.ui.advance(IDLE);
    assert!(
        !h.try_frame(),
        "the idle frame recorded a pass, so it is not the paint-only case \
         this test is about",
    );

    h.ui.hover(opened.center() + Vec2::new(1.0, 0.0));
    h.prime(1);
    assert_eq!(
        h.ui.rect(results_wid()),
        Some(opened),
        "the palette closed across a paint-only frame",
    );
}

/// Replace asked with no pointer over the window opens the palette, in the middle of the pane, and
/// its key hint says that a pick replaces.
#[test]
fn a_replace_with_no_pointer_opens_the_palette() {
    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    let node = h.node(0);
    h.asks.push(CanvasAction::Replace {
        node_id: node,
        at: None,
    });
    h.prime(3);
    assert!(h.palette_open());
    let pane = h.ui.rect(canvas::outer_wid(GraphId::Main)).unwrap();
    let middle = Vec2::new(pane.size.w, pane.size.h) * 0.5;
    assert_eq!(h.graph_ui.gestures.new_node_ui.world_pos, middle);
    assert!(!h.ui.widgets(Some("replace")).is_empty());
}

/// A wire that no function takes says so, and no query is quoted.
#[test]
fn a_wire_nothing_takes_says_so() {
    let mut g = TestGraph::new();
    let node = g.add("text", |n| n.input(DataType::String));
    let port = PortRef::input(node, PortId::new(1));
    let mut h = CanvasHarness::new(g);
    h.prime(2);
    h.ui.press(wid::port_circle(GraphId::Main, port), PointerButton::Left);
    h.frame();
    h.ui.drag_to(Vec2::new(600.0, 600.0));
    h.frame();
    h.ui.release(PointerButton::Left);
    h.prime(3);
    assert!(h.palette_open());
    let texts = |text| h.ui.widgets(Some(text)).len();
    assert!(texts("No function takes this wire.") > 0);
    assert_eq!(texts("\u{201c}"), 0);
}

/// The search reports a change only when its fold changed: once per edit of the query, not every
/// frame and not when the edit only changed the case.
#[test]
fn the_search_reports_only_a_changed_fold() {
    let mut search = Search::default();
    assert!(!search.fold(), "an empty query folds to what it was");

    search.text.push_str("Blur");
    assert!(search.fold());
    assert_eq!(search.folded, "blur");
    assert!(!search.fold(), "an unchanged query is no change");

    search.text.make_ascii_uppercase();
    assert!(!search.fold(), "a case change folds the same");
    assert_eq!(search.folded, "blur");

    search.text.push('x');
    assert!(search.fold());
    assert_eq!(search.folded, "blurx");
}

/// The cap is [`POPUP_MAX_HEIGHT`] inside a tall window, the window less the theme's `lg` (16)
/// inside a short one, and the floor inside one shorter still.
#[test]
fn the_popup_cap_holds_the_palette_inside_the_window() {
    let theme = Theme::new(ColorScheme::Dark);
    assert_eq!(popup_cap(&theme, 900.0), 400.0);
    assert_eq!(popup_cap(&theme, 300.0), 300.0 - 16.0);
    assert_eq!(popup_cap(&theme, 100.0), POPUP_MIN_HEIGHT);
}

/// The palette keeps the place its first frame took: opened near the window's bottom edge, the
/// window lifts the whole library above the point, and the first letter, which leaves a few rows,
/// must not drop the field back to the point.
#[test]
fn the_search_field_stays_where_the_palette_opened() {
    const SURFACE: UVec2 = UVec2::new(1200, 900);
    let mut h = CanvasHarness::sized(
        DocumentFixture::with_library(Graph::default(), bulk_library(60)),
        SURFACE,
    );
    h.frame();
    h.ui.right_click(Vec2::new(500.0, 860.0));
    h.prime(3);
    let opened = h.ui.rect(search_row_wid()).expect("the palette opened");
    assert!(
        opened.min.y < 860.0 - 100.0,
        "premise: the window lifted the palette above the point ({opened:?})",
    );

    h.ui.type_text("func0");
    h.prime(3);
    let results = h.ui.rect(results_wid()).expect("rows match");
    assert!(
        results.size.h < 400.0 - 100.0,
        "premise: the query shrank the list ({results:?})",
    );
    assert_eq!(h.ui.rect(search_row_wid()), Some(opened), "the field moved");
}

/// Down walks the focus past the scroll's bottom edge, and the list follows: the focused row is
/// inside the results' rect and the first row has scrolled out.
#[test]
fn the_list_follows_the_focus_the_keys_move() {
    let mut h = CanvasHarness::new(DocumentFixture::with_library(
        Graph::default(),
        bulk_library(60),
    ));
    h.frame();
    h.ui.right_click(Vec2::new(500.0, 100.0));
    h.prime(3);
    for _ in 0..30 {
        h.ui.key(Key::ArrowDown);
        h.prime(1);
    }
    h.prime(2);
    let results = h.ui.rect(results_wid()).expect("the palette opened");
    let focused =
        h.ui.rect(node_palette::row_wid(30))
            .expect("row 30 recorded");
    assert!(
        results.contains_rect(focused),
        "row 30 ({focused:?}) is outside the results ({results:?})",
    );
    let first = h.ui.rect(node_palette::row_wid(0));
    assert!(
        first.is_none_or(|first| first.size.h == 0.0),
        "the first row is still in view: {first:?}",
    );
}

/// The focused row's ink keeps 4.5:1 on its tint (WCAG 2.2 SC 1.4.3), and a match's accent on a
/// resting row keeps it on the popup's fill, a node's. The tint is an opaque wash.
#[test]
fn the_focused_rows_ink_keeps_its_contrast_on_the_tint() {
    let theme = Theme::new(ColorScheme::Dark);
    let tint = node_palette::focus_fill(&theme);
    assert_eq!(tint.a, 1.0, "a wash is opaque");
    let luminance = |c: RgbaF32| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    let contrast = |ink: RgbaF32, fill: RgbaF32| (luminance(ink) + 0.05) / (luminance(fill) + 0.05);
    let text = theme.ink.text;
    let ratio = contrast(text, tint);
    assert!(
        ratio >= 4.5,
        "the focused row's ink is {ratio:.2}:1 on its tint"
    );
    let ratio = contrast(theme.colors.accent, theme.card.fill);
    assert!(ratio >= 4.5, "a resting match is {ratio:.2}:1 on the popup");
}

/// A compound's pane lists an `Inputs` node, which a pick adds with no binding; the main graph's
/// does not, as it has no interface.
#[test]
fn only_a_compounds_pane_lists_an_inputs_node() {
    use scenarium::{Boundary, Compound, CompoundId, GraphId, Interface};

    use crate::core::document::internals::insert_compound;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::gui::graph_ctx::test_internals::GraphCtxFixture;
    use crate::gui::pane::graph_ui::gesture::new_node_ui::node_palette::{
        NodePalette, PaletteEntry,
    };

    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("inner", Interface::default()),
    );
    let fixture = GraphCtxFixture::over(fixture);
    let lists_inputs = |graph| {
        let palette = NodePalette {
            graph_ctx: fixture.graph_ctx_of(graph, palantir::Display::default()),
            pos: Vec2::ZERO,
            replacing: false,
            dropped: None,
        };
        let inputs: Vec<_> = palette
            .entries()
            .filter(|entry| matches!(entry, PaletteEntry::Inputs))
            .collect();
        if let [entry] = inputs.as_slice() {
            let pick = palette.add(*entry, None);
            let GraphIntent::AddNode { node, bindings, .. } = pick.add else {
                panic!("a pick adds a node");
            };
            assert_eq!(node.boundary(), Some(Boundary::Inputs));
            assert!(bindings.is_empty());
            assert!(pick.brought.compounds.is_empty());
        }
        inputs.len()
    };
    assert_eq!(lists_inputs(GraphId::Compound(id)), 1);
    assert_eq!(lists_inputs(GraphId::Main), 0);
}

/// The rows an open palette lists follow a definition that changes under it, as a followed
/// compound's update does: the focus stays on its row, or goes to the first where that row went, and
/// a pick lands the wire on a port the definition declares.
#[test]
fn an_open_palette_follows_a_definition_that_changes() {
    use palantir::Key;
    use scenarium::{
        Binding, Compound, CompoundId, InputDecl, Interface, Numbered, OutputPort, Ports,
    };

    use crate::core::document::internals::insert_compound;

    let taking = |names: &[(u32, &str)]| {
        let input = |&(id, name): &(u32, &str)| {
            Numbered::new(PortId::new(id), InputDecl::optional(name, DataType::Int))
        };
        Interface::new(Ports {
            inputs: names.iter().map(input).collect(),
            outputs: vec![],
        })
    };
    let id = CompoundId::from_u128(1);
    let mut fixture = DocumentFixture::probes(1);
    let source = fixture.node(0);
    let compound = Compound::new("Mix", taking(&[(1, "a"), (2, "b"), (3, "c")]));
    insert_compound(&mut fixture.document, id, compound);
    let mut h = CanvasHarness::new(fixture);
    h.prime(2);
    let output = PortRef::output(source, PortId::new(1));
    h.ui.press(wid::port_circle(GraphId::Main, output), PointerButton::Left);
    h.frame();
    h.ui.drag_to(Vec2::new(600.0, 600.0));
    h.frame();
    h.ui.release(PointerButton::Left);
    h.prime(2);
    let landings = |h: &CanvasHarness| {
        let search = &h.graph_ui.gestures.new_node_ui.search;
        let ports = (0..search.rows.len())
            .filter_map(|idx| search.rows.get(idx)?.landing)
            .map(|landing| landing.port.get())
            .collect::<Vec<_>>();
        (ports, search.focused)
    };
    let redefine = |h: &mut CanvasHarness, names| {
        h.redefine(id, taking(names));
        h.prime(1);
    };
    // The probe's one input, then the compound's.
    assert_eq!(landings(&h), (vec![1, 1, 2, 3], 0));
    for _ in 0..2 {
        h.ui.key(Key::ArrowDown);
        h.prime(1);
    }
    assert_eq!(landings(&h).1, 2);
    redefine(&mut h, &[(2, "b"), (3, "c")]);
    assert_eq!(landings(&h), (vec![1, 2, 3], 1), "the focus stays on b");
    h.ui.key(Key::ArrowDown);
    h.prime(1);
    redefine(&mut h, &[(2, "b")]);
    assert_eq!(landings(&h), (vec![1, 2], 0), "c went");
    h.ui.key(Key::ArrowDown);
    h.prime(1);

    h.ui.key(Key::Enter);
    let picked = h.frame();
    let [
        GraphIntent::AddNode { node_id, .. },
        GraphIntent::SetInput { input, to },
    ] = &*picked
    else {
        panic!("a node and its wire: {picked:?}");
    };
    assert_eq!((input.node_id, input.port), (*node_id, PortId::new(2)));
    let wired = Binding::Wire(OutputPort::new(source, PortId::new(1)));
    assert_eq!(*to, Some(wired));
}

/// The palette takes what one frame brings in its order: Enter picks once, whether a second Enter,
/// a click outside or Esc follows it, and after an Esc or a click outside, which close it, nothing.
#[test]
fn the_palette_takes_a_frames_input_in_its_order() {
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Enter,
        Escape,
        ClickOutside,
    }
    use Step::{ClickOutside, Enter, Escape};

    for (steps, added) in [
        ([Enter, Enter], 1),
        ([Enter, ClickOutside], 1),
        ([Enter, Escape], 1),
        ([Escape, Enter], 0),
        ([ClickOutside, Enter], 0),
    ] {
        let mut h = CanvasHarness::new(DocumentFixture::with_library(
            Graph::default(),
            bulk_library(3),
        ));
        h.frame();
        h.ui.right_click(Vec2::new(500.0, 400.0));
        h.prime(3);
        h.advance_past_double_click();
        for step in steps {
            match step {
                Enter => _ = h.ui.key(Key::Enter),
                Escape => _ = h.ui.key(Key::Escape),
                ClickOutside => _ = h.ui.click(Vec2::new(100.0, 100.0)),
            }
        }
        let raised = h.frame();
        let adds = raised
            .iter()
            .filter(|intent| matches!(intent, GraphIntent::AddNode { .. }))
            .count();
        assert_eq!(adds, added, "{steps:?}: {raised:?}");
        assert!(!h.palette_open(), "{steps:?}");
    }
}
