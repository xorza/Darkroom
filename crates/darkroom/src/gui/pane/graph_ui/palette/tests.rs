use std::time::Duration;

use super::*;
use glam::UVec2;
use palantir::ColorScheme;
use palantir::{InputEvent, PointerButton, RgbaF32};
use scenarium::internals::test_graph::TestGraph;
use scenarium::{DataType, FuncId, Graph, GraphId, Library, PortId, SPECIAL_NODES, internals};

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

/// The palette takes its one size whatever it lists, and its parts fill it with nothing left over:
/// the search row, the results, and the description under them, at whatever height the field
/// measures. The second case scales the field's text and the popup's padding well up.
#[test]
fn the_palette_shares_its_one_size_among_its_parts() {
    const SURFACE: UVec2 = UVec2::new(1200, 900);

    /// The height the results get with `rows` in the library, checked against the parts around them.
    fn results_height(rows: usize, restyle: impl Fn(&mut palantir::Theme)) -> f32 {
        let mut h = CanvasHarness::shaping_text(
            DocumentFixture::with_library(Graph::default(), bulk_library(rows)),
            SURFACE,
        );
        let mut theme = palantir::Theme::stock(ColorScheme::Dark);
        restyle(&mut theme);
        let menu = theme.widgets.menu.clone();
        h.window.dark = h.ui.assets().load_theme(theme).unwrap();
        h.frame();
        h.ui.right_click(Vec2::new(500.0, 400.0));
        h.prime(2);

        let [field, results, description] =
            [SEARCH_ROW_WID, RESULTS_WID, DESCRIPTION_WID].map(|wid| h.ui.rect(wid).unwrap());
        assert!(field.max().y <= results.min.y, "{field:?} {results:?}");
        assert!(results.max().y <= description.min.y);
        // The padding plus the panel's border, which palantir folds into it on every side, and the
        // description's margin of `space.xs` under it.
        let inset = menu.padding.sums().h + 2.0 * menu.panel.paint.border.width;
        let used = inset + description.max().y + h.ctx.theme.space.xs - field.min.y;
        assert!((used - POPUP_SIZE.h).abs() <= 0.5, "used {used}");
        results.size.h
    }

    let plain = results_height(60, |_| {});
    assert_eq!(results_height(2, |_| {}), plain, "two rows take no less");
    let enlarged = results_height(60, enlarge);
    assert!(enlarged < plain - 50.0, "{plain} gives up to {enlarged}");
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
    let opened = h.ui.rect(RESULTS_WID).expect("the palette opened");

    h.ui.advance(IDLE);
    assert!(
        !h.try_frame(),
        "the idle frame recorded a pass, so it is not the paint-only case \
         this test is about",
    );

    h.ui.hover(opened.center() + Vec2::new(1.0, 0.0));
    h.prime(1);
    assert_eq!(
        h.ui.rect(RESULTS_WID),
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
    assert_eq!(h.graph_ui.palette.world_pos, middle);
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

/// The size is [`POPUP_SIZE`] inside a large window, the window less the theme's `lg` (16) inside a
/// small one, each side by itself, and the floor inside one smaller still.
#[test]
fn the_popup_stays_inside_the_window() {
    let theme = Theme::new(ColorScheme::Dark);
    let size = |w, h| popup_size(&theme, Size::new(w, h));
    assert_eq!(size(1600.0, 900.0), POPUP_SIZE);
    assert_eq!(size(1600.0, 400.0), Size::new(560.0, 400.0 - 16.0));
    assert_eq!(size(500.0, 900.0), Size::new(500.0 - 16.0, 490.0));
    assert_eq!(size(100.0, 100.0), POPUP_SIZE_MIN);
}

/// A click on a category lists its rows alone and the typing goes on: a letter searches every
/// category again, and Enter picks the match.
#[test]
fn a_category_is_picked_and_the_typing_goes_on() {
    let mut library = Library::default();
    for (name, category) in [("Load", "File"), ("Blur", "Image"), ("Crop", "Image")] {
        let func = internals::stub_func(FuncId::unique(), name).category(category);
        library.add(func.build());
    }
    let load = library.iter().find(|func| func.name() == "Load").unwrap();
    let load = load.id();
    let mut h = CanvasHarness::new(DocumentFixture::with_library(Graph::default(), library));
    h.frame();
    h.ui.right_click(Vec2::new(500.0, 300.0));
    h.prime(3);
    let listed = |h: &CanvasHarness| h.graph_ui.palette.search.rows.len();
    let specials = SPECIAL_NODES.len();
    assert_eq!(listed(&h), 3 + specials);
    let image = {
        let search = &h.graph_ui.palette.search;
        // File leads or follows the specials' own category by name; Image is found by its text.
        let texts = h.ui.widgets(Some("Image"));
        assert!(!texts.is_empty());
        (0..search.rows.categories().len())
            .find(|&idx| {
                let rect = h.ui.rect(node_palette::category_wid(Some(idx))).unwrap();
                texts.iter().any(|text| rect.contains(text.rect.center()))
            })
            .expect("a category is named Image")
    };
    let row = h.ui.rect(node_palette::category_wid(Some(image))).unwrap();
    h.ui.click(row.center());
    h.prime(2);
    assert_eq!(listed(&h), 2, "Blur and Crop");
    h.ui.click(
        h.ui.rect(node_palette::category_wid(None))
            .unwrap()
            .center(),
    );
    h.prime(2);
    assert_eq!(listed(&h), 3 + specials, "All");
    h.ui.click(row.center());
    h.prime(2);
    h.ui.type_text("load");
    h.prime(2);
    assert_eq!(h.graph_ui.palette.search.focused, 0);
    h.ui.key(Key::Enter);
    let raised = h.frame();
    let [GraphIntent::AddNode { node, .. }] = &*raised else {
        panic!("Enter adds the match: {raised:?}");
    };
    assert_eq!(node.func_id(), Some(load));
}

/// The pointer takes the focus to the row it moves onto, and a list the arrow keys scroll under it
/// at rest does not take it back. Gone from the window, it leaves the palette as it was.
#[test]
fn the_focus_goes_to_the_row_the_pointer_moves_onto() {
    let mut h = CanvasHarness::new(DocumentFixture::with_library(
        Graph::default(),
        bulk_library(60),
    ));
    h.frame();
    h.ui.right_click(Vec2::new(500.0, 100.0));
    h.prime(3);
    let focused = |h: &CanvasHarness| h.graph_ui.palette.search.focused;
    assert_eq!(focused(&h), 0, "the pointer that opened it chose none");
    let row = |h: &CanvasHarness, idx| h.ui.rect(node_palette::row_wid(idx)).unwrap().center();
    h.ui.hover(row(&h, 4));
    h.prime(2);
    assert_eq!(focused(&h), 4);
    for _ in 0..26 {
        h.ui.key(Key::ArrowDown);
        h.prime(1);
    }
    h.prime(2);
    assert_eq!(focused(&h), 30);
    // Off the rows it leaves the focus where it was.
    h.ui.hover(h.ui.rect(SEARCH_ROW_WID).unwrap().center());
    h.prime(2);
    assert_eq!(focused(&h), 30);
    h.ui.on_input(InputEvent::PointerLeft);
    h.prime(2);
    assert!(h.palette_open());
    assert_eq!(focused(&h), 30);
}

/// The palette keeps the place its first frame took: opened near the window's bottom edge, the
/// window lifts it above the point, and a query that leaves a few rows, or none, moves nothing.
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
    let opened = h.ui.rect(SEARCH_ROW_WID).expect("the palette opened");
    assert!(
        opened.min.y < 860.0 - 100.0,
        "premise: the window lifted the palette above the point ({opened:?})",
    );

    for query in ["func0", "zzz"] {
        h.ui.type_text(query);
        h.prime(3);
        assert_eq!(h.ui.rect(SEARCH_ROW_WID), Some(opened), "{query}");
    }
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
    let results = h.ui.rect(RESULTS_WID).expect("the palette opened");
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
    use crate::gui::pane::graph_ui::palette::node_palette::{NodePalette, PaletteEntry};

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
            graph_ctx: fixture.graph_ctx_of(graph),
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
        let search = &h.graph_ui.palette.search;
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
