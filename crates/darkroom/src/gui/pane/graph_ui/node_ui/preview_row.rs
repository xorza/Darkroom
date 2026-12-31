//! A preview node's body content: the value wired into it.
//!
//! It stands between the header and the footer, whose last line is [`image_facts`]; selection,
//! dragging, the breaker and the input wire come from the node machinery.

use palantir::{
    Align, Chrome, ComboBox, Configure, CursorIcon, Fit, ImagePaint, Panel, Sense, Shape, SizeSpec,
    Sizing, Text, TextWrap, VAlign, Visibility, fmt,
};

use crate::core::edit::document_request::DocumentRequest;
use crate::core::preview_func;
use crate::gui::format::bytes::Bytes;
use crate::gui::format::pixel_size::PixelSize;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::node_ui::card;
use crate::gui::pane::graph_ui::node_ui::card::LabeledValue;
use crate::gui::pane::graph_ui::node_ui::node_record::NodeRecord;
use crate::gui::pane::graph_ui::node_ui::port_row;
use crate::gui::pane::graph_ui::wid;
use crate::gui::state::preview_store::StoredContent;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::support;

/// The picture's width over its height on a card of the least width: the 3:2 of a camera's sensor,
/// so its image fills the area from edge to edge.
const PICTURE_ASPECT: f32 = 1.5;

/// What a preview shows when it has never received a value: a run that produced nothing and a
/// preview wired to nothing both mean "there is no value yet".
const EMPTY_LABEL: &str = "No value yet";

/// What a preview shows from the end of its run to its first picture, which a worker makes.
const CONVERTING_LABEL: &str = "Preparing\u{2026}";

/// The value the node's program node published last, if the pane shows an instance that has one.
fn stored(node: NodeCtx<'_>) -> Option<&StoredContent> {
    let previews = node.graph_ctx.run_state().previews();
    previews.get(node.program_id()?)
}

/// The words in place of a value: one is on its way, or there is none.
fn absent_label(node: NodeCtx<'_>) -> &'static str {
    let previews = node.graph_ctx.run_state().previews();
    if node.program_id().is_some_and(|id| previews.converts(id)) {
        CONVERTING_LABEL
    } else {
        EMPTY_LABEL
    }
}

/// The value area's height, fixed, so a node does not resize as values arrive and vanish.
fn picture_height(theme: &Theme) -> f32 {
    let width = theme.card.preview_min_width - 2.0 * theme.card.border_width;
    (width / PICTURE_ASPECT).round()
}

/// Draws one preview node's value area: the picture from edge to edge on the canvas's own ground,
/// and Display over it while the pointer is over the node.
pub(super) fn show(ui: &mut Ui, record: &NodeRecord<'_>) {
    let node = record.node;
    let theme = node.theme();
    let stored = stored(node);
    let has_image = stored.and_then(StoredContent::image).is_some();
    // A picture reads at any zoom; the line that stands in for one is words.
    let words = record.draw_ctx.words();
    let content = Panel::zstack()
        .id(wid::preview_image(node.graph_ctx.graph(), node.node_id))
        .size((Sizing::FILL, picture_height(theme)))
        .chrome(Chrome::new(theme.canvas.bg))
        .child_align(Align::CENTER)
        // Only an image opens a viewer, so only an image is clickable.
        .sense(if has_image { Sense::CLICK } else { Sense::NONE })
        .show(ui, |ui| {
            if let Some(image) = stored.and_then(StoredContent::image) {
                ui.add_shape(
                    Shape::rect(),
                    ImagePaint::new(image.preview.handle.clone()).fit(Fit::Contain),
                );
            } else {
                // `message` complements `image`: it covers a formatted non-image value and a value
                // that failed to prepare, in the body ink; having nothing takes the muted ink of
                // every empty state.
                let (text, style) = match stored.and_then(StoredContent::message) {
                    Some(message) => (
                        fmt!(ui, "{message}"),
                        support::sized_text(ui, theme.font.caption),
                    ),
                    None => (
                        ui.intern(absent_label(node)),
                        support::muted_text(ui, theme, theme.font.caption),
                    ),
                };
                Text::new(text)
                    .style(&style)
                    .margin(card::band_padding(theme))
                    .visibility(words)
                    .text_wrap(TextWrap::Wrap)
                    .show(ui);
            }
            display(ui, record);
        })
        .response;
    if content.is_hovered() {
        ui.request_cursor(CursorIcon::Pointer);
    }
    // The card's one action: show this node's value at full resolution in the viewer that follows
    // the active preview. Navigation, not a graph edit, as the pane arrangement is the dock's.
    if has_image {
        let program_id = node
            .program_id()
            .expect("an image is stored only under a program node");
        content.on_click(ui, move |_| {
            UiAction::Document(DocumentRequest::ShowPreview(program_id))
        });
    }
}

/// How the picture maps the image to the screen, over its lower edge while the pointer is over the
/// node or the list is open.
fn display(ui: &mut Ui, record: &NodeRecord<'_>) {
    let node = record.node;
    let input = node
        .input(preview_func::DISPLAY_PORT)
        .expect("a preview declares its Display");
    let editor = wid::const_editor(node.graph_ctx.graph(), input.port());
    if !node.hovered() && !ComboBox::is_open(ui, editor) {
        return;
    }
    let theme = node.theme();
    Panel::hstack()
        .id_salt("preview_display")
        .size((Sizing::FILL, theme.row_height()))
        .align(Align::BOTTOM)
        .margin(theme.space.sm)
        .show(ui, |ui| port_row::value_cell(ui, record, input));
}

/// The image's facts, the footer's last line: resolution, pixel format and original source size.
/// The line stands empty with no image, so a value that comes or goes changes no node's height.
pub(super) fn image_facts(ui: &mut Ui, node: NodeCtx<'_>, words: Visibility) {
    let theme = node.theme();
    let image = stored(node).and_then(StoredContent::image);
    let line = card::figure_style(ui, theme).block_height(1);
    Panel::hstack()
        .id_salt("preview_info")
        .visibility(words)
        .size(SizeSpec::FILL_W)
        .min_size((0.0, line))
        .gap(theme.space.md)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            let Some(image) = image else {
                return;
            };
            card::bare_value(ui, theme, PixelSize(image.preview.native_size));
            card::bare_value(ui, theme, image.preview.native_format);
            Panel::hstack()
                .id_salt("preview_info_size")
                .size(SizeSpec::HUG)
                .gap(theme.space.xs)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    LabeledValue {
                        label: "Source",
                        value: Bytes::new(image.source_bytes as u64),
                    }
                    .show(ui, theme);
                });
        });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::Vec2;
    use lens::{Choice, DisplayStretch};
    use scenarium::{GraphId, InputPort, LibraryBuilder, ProgramId, TriggerPort};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::preview_func;
    use crate::gui::pane::graph_ui::node_ui::preview_row::{CONVERTING_LABEL, EMPTY_LABEL};
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::wid;
    use crate::gui::port_ref::PortRef;
    use crate::gui::state::preview_store;

    /// A preview says how its last run went, as every node does, and the facts of its image under
    /// that; the card is as tall before the image as with it.
    #[test]
    fn a_preview_shows_its_status_and_keeps_its_height() {
        let mut fixture = DocumentFixture::default();
        let node = fixture.add(&preview_func::func(Arc::default()));
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let body = wid::body(GraphId::Main, node);
        let text = |h: &CanvasHarness| {
            h.ui.widgets(None)
                .into_iter()
                .find(|widget| widget.id == body)
                .expect("the body is listed")
                .text
        };
        assert!(text(&h).ends_with("Not run"), "{}", text(&h));
        let height = h.node_rect(node).size.h;

        h.ctx.run_state.previews_mut().publish(
            ProgramId::from(node),
            preview_store::test_internals::opaque_image_value(),
            DisplayStretch::Linear,
        );
        h.ctx.run_state.previews_mut().settle(&mut h.ui.assets());
        h.prime(2);
        // 2 × 1 RGB8 is 6 bytes.
        let facts = "Not run 2 \u{d7} 1 RGB u8 Source 6 B";
        assert!(text(&h).ends_with(facts), "{}", text(&h));
        assert_eq!(h.node_rect(node).size.h, height);
    }

    /// A preview's input hangs on the left edge level with its title, which starts where any node's
    /// does, 12 px inside the 2 px stroke; its trigger hangs under it, level with the run's status.
    /// It has no row for Value or Display, and the picture spans the body inside the stroke, 3:2 on
    /// a card of the least width: 240 − 2 · 2 = 236 wide, 236 / 1.5 = 157.3 → 157 tall.
    #[test]
    fn a_previews_picture_runs_edge_to_edge_under_its_title_and_input() {
        const SUBPIXEL: f32 = 0.01;
        let mut fixture = DocumentFixture::default();
        let node = fixture.add(&preview_func::func(Arc::default()));
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let rect = |id| h.ui.rect(id).expect("recorded");
        let main = GraphId::Main;
        let (body, title) = (h.node_rect(node), rect(wid::rename(main, node)));
        let input = rect(wid::port_circle(
            main,
            PortRef::input(node, preview_func::VALUE_PORT),
        ));
        let trigger = rect(wid::trigger_glyph(main, TriggerPort::from(node)));
        let (picture, footer) = (
            rect(wid::preview_image(main, node)),
            rect(wid::footer(main, node)),
        );
        assert!((title.min.x - (body.min.x + 14.0)).abs() < SUBPIXEL);
        for glyph in [input, trigger] {
            assert!((glyph.center().x - body.min.x).abs() < SUBPIXEL);
        }
        assert!((input.center().y - title.center().y).abs() < SUBPIXEL);
        assert!(footer.min.y < trigger.min.y && trigger.max().y < footer.max().y);
        assert_eq!((picture.size.w, picture.size.h), (236.0, 157.0));
        assert_eq!(picture.min.x, body.min.x + 2.0);
        assert_eq!(picture.max().y, footer.min.y);
        assert!(title.max().y < picture.min.y);
        let display = PortRef::input(node, preview_func::DISPLAY_PORT);
        assert_eq!(h.ui.rect(wid::port_circle(main, display)), None);
    }

    /// Display lies over the picture while the pointer is over the node, and while its list is
    /// open, where a pick sets it.
    #[test]
    fn display_shows_over_the_picture_under_the_pointer() {
        let mut library = LibraryBuilder::default();
        DisplayStretch::register(&mut library);
        let mut fixture = DocumentFixture {
            library: library.build(),
            ..DocumentFixture::default()
        };
        let node = fixture.add(&preview_func::func(Arc::default()));
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let port = InputPort::new(node, preview_func::DISPLAY_PORT);
        let display = wid::const_editor(GraphId::Main, port);
        assert_eq!(h.ui.rect(display), None, "hidden at rest");
        let height = h.node_rect(node).size.h;

        h.ui.hover(wid::rename(GraphId::Main, node));
        h.prime(2);
        let picture = h.ui.rect(wid::preview_image(GraphId::Main, node)).unwrap();
        let shown = h.ui.rect(display).expect("shown under the pointer");
        assert!(picture.contains(shown.min) && picture.contains(shown.max()));
        assert_eq!(h.node_rect(node).size.h, height);

        h.ui.click(shown.center());
        h.prime(2);
        h.ui.hover(Vec2::new(picture.max().x + 60.0, picture.min.y));
        h.prime(2);
        assert!(h.ui.rect(display).is_some(), "held by its open list");
        let auto =
            h.ui.widgets(Some("Auto"))
                .into_iter()
                .find(|widget| widget.text == "Auto")
                .expect("the list offers Auto");
        h.ui.click(auto.id);
        let intents = h.frame();
        assert!(
            matches!(&*intents, [GraphIntent::SetInput { input, .. }] if *input == port),
            "{intents:?}"
        );
    }

    /// From the end of its run to its first picture a preview says one is being made, and not that
    /// there is none.
    #[test]
    fn a_preview_says_its_picture_is_being_made() {
        let mut fixture = DocumentFixture::default();
        let node = fixture.add(&preview_func::func(Arc::default()));
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let says = |h: &CanvasHarness, label| {
            let body = wid::body(GraphId::Main, node);
            let widgets = h.ui.widgets(None);
            let body = widgets.iter().find(|widget| widget.id == body);
            body.expect("the body is listed").text.contains(label)
        };
        assert!(says(&h, EMPTY_LABEL));
        h.ctx.run_state.previews_mut().publish(
            ProgramId::from(node),
            preview_store::test_internals::opaque_image_value(),
            DisplayStretch::Linear,
        );
        h.ui.command(|_| {});
        h.prime(2);
        assert!(says(&h, CONVERTING_LABEL) && !says(&h, EMPTY_LABEL));
        h.ctx.run_state.previews_mut().settle(&mut h.ui.assets());
        h.ui.command(|_| {});
        h.prime(2);
        assert!(!says(&h, CONVERTING_LABEL) && !says(&h, EMPTY_LABEL));
    }

    /// Clicking a preview card's image asks the dock for that node's viewer tab, the canvas's one
    /// view-tier request.
    #[test]
    fn clicking_a_preview_card_asks_for_its_viewer_tab() {
        let mut fixture = DocumentFixture::default();
        let node = fixture.add(&preview_func::func(Arc::default()));
        let mut h = CanvasHarness::new(fixture);
        // The run projection `App` would have filled from a completed run:
        // without a value the card records `Sense::NONE` and swallows the click.
        h.ctx.run_state.previews_mut().publish(
            ProgramId::from(node),
            preview_store::test_internals::opaque_image_value(),
            DisplayStretch::Linear,
        );
        h.ctx.run_state.previews_mut().settle(&mut h.ui.assets());
        h.prime(2);
        assert!(
            h.shown_previews.is_empty(),
            "nothing asked for before the click"
        );

        h.ui.click(wid::preview_image(GraphId::Main, node));
        let intents = h.frame();

        assert_eq!(h.shown_previews, [ProgramId::from(node)]);
        assert!(
            intents.is_empty(),
            "opening a viewer is navigation, not a graph edit: {intents:?}"
        );
    }
}
