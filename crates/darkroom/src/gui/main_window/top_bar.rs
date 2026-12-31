//! The one bar on top of the window: the menus at the left, the document's name in the middle, and
//! at the right how far a file job came, the run controls and the memory in use.
//!
//! - **A job stands beside Run**, so neither a message nor a run hides it.
//! - **The memory is one figure**, the process's, with what the run cache holds in its tooltip.

use palantir::{
    Align, Chrome, ClipMode, Configure, Grid, Panel, Sizing, Spacing, Text, TextWrap, Track,
    VAlign, WidgetId, fmt,
};

use crate::core::io::preferences::recent_documents::RecentDocuments;
use crate::core::open_document::UNTITLED;
use crate::gui::format::bytes::Bytes;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::main_window::{menu_bar, run_controls};
use crate::gui::ui_action::Ui;
use crate::gui::widgets::chip::ChipFace;
use crate::gui::widgets::support;

const BAR_WID: WidgetId = WidgetId::named("darkroom.top_bar");
const DOCUMENT_WID: WidgetId = WidgetId::named("darkroom.top_bar.document");
const CONTROLS_WID: WidgetId = WidgetId::named("darkroom.top_bar.controls");
const MEMORY_WID: WidgetId = WidgetId::named("darkroom.top_bar.memory");

/// The bar narrower than this, in logical px, drops the run chips' words and the memory, which
/// leaves the document's name about as much room as in a wide one.
const WORDS_W_MIN: f32 = 960.0;

/// Draw the bar. The name, with a dot while the document has unsaved edits, is centered on the window
/// while the sides leave it room, moved over where one does not, and cut in its middle where even
/// that is too narrow. A grid of a fill, a hug and a fill track (CSS's `1fr auto 1fr`): each fill
/// keeps its content's floor, so the menus widen theirs and the name moves over. Refused: a name
/// centered in the window over the menus, which it overlapped in a narrow window.
pub(super) fn show(ui: &mut Ui, ctx: DocCtx<'_>, recent: &RecentDocuments, process_memory: u64) {
    let theme = ctx.theme();
    let active = GraphCtx::of(ctx, ctx.active());
    let window_w = ui.display().logical_size().w;
    let is_wide = window_w >= WORDS_W_MIN;
    Grid::new()
        .id(BAR_WID)
        .width(Sizing::FILL)
        .cols(&[Track::FILL, Track::HUG, Track::FILL])
        .rows(&[Track::HUG])
        // A window narrower than the menus and the chips cuts the bar, and the dock keeps its width.
        .max_width(window_w)
        .clip(ClipMode::Rect)
        .chrome(Chrome::new(theme.colors.surround_bg))
        .show(ui, |grid| {
            grid.cell((0, 0), |ui| menu_bar::show(ui, active, recent));
            grid.cell((0, 1), |ui| document_name(ui, ctx));
            grid.cell((0, 2), |ui| {
                Panel::hstack()
                    .id(CONTROLS_WID)
                    .align(Align::RIGHT)
                    .padding(Spacing::xy(theme.space.sm, theme.space.xs))
                    .gap(theme.space.xs)
                    .child_align(VAlign::Center)
                    .show(ui, |ui| {
                        if let Some(job) = ctx.job() {
                            Text::new(fmt!(ui, "{job}"))
                                .style(&theme.text.body_muted)
                                .show(ui);
                        }
                        let face = if is_wide {
                            ChipFace::IconAndWord
                        } else {
                            ChipFace::Icon
                        };
                        run_controls::show(ui, active, face);
                        if is_wide && process_memory > 0 {
                            memory(ui, ctx, process_memory);
                        }
                    });
            });
        });
}

/// A byte figure's width floor: `Bytes` writes at most 10 below 1000 GiB, as `1023.9 MiB`.
const BYTES_GLYPHS: u8 = 10;

/// The process's memory, right-aligned in a box of its widest value's width, so the run chips
/// beside it stand still as its digits change.
fn memory(ui: &mut Ui, ctx: DocCtx<'_>, process_memory: u64) {
    let theme = ctx.theme();
    let width =
        support::figure_width(ui, &theme.text.figure_muted, BYTES_GLYPHS) + 2.0 * theme.space.sm;
    let figure = Text::new(fmt!(ui, "{}", Bytes::new(process_memory)))
        .id(MEMORY_WID)
        .style(&theme.text.figure_muted)
        .padding((theme.space.sm, 0.0))
        .width(width)
        .text_align(Align::RIGHT)
        .show(ui);
    let cached = Bytes::new(ctx.worker_record().cache_ram_bytes() as u64);
    let told = fmt!(ui, "Memory in use \u{b7} {cached} in kept results");
    support::tooltip_after(ui, &figure, Some(told));
}

/// The open document's file name, or [`UNTITLED`] before its first save, with a dot while it has
/// unsaved edits; its folder is the tooltip.
fn document_name(ui: &mut Ui, ctx: DocCtx<'_>) {
    let (open, theme) = (ctx.open(), ctx.theme());
    let path = open.path();
    let name = path
        .and_then(|path| path.file_name())
        .map_or_else(|| UNTITLED.into(), |name| name.to_string_lossy());
    let row = Panel::hstack()
        .id(DOCUMENT_WID)
        .align(Align::CENTER)
        .gap(theme.space.sm)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            if open.is_dirty() {
                support::dot_cell(ui, theme, theme.ink.muted);
            }
            Text::new(fmt!(ui, "{name}"))
                .style(&theme.text.body)
                .text_wrap(TextWrap::EllipsisMiddle)
                .show(ui);
        });
    let folder = path
        .and_then(|path| path.parent())
        .map(|folder| fmt!(ui, "{}", folder.display()));
    support::tooltip_after(ui, &row, folder);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use glam::UVec2;

    use crate::core::document::internals::DocumentFixture;
    use crate::gui::app::session::test_internals::SessionHarness;
    use crate::gui::main_window::menu_bar;
    use crate::gui::main_window::run_controls::RUN_CHIP_WID;
    use crate::gui::main_window::top_bar::{BAR_WID, CONTROLS_WID, DOCUMENT_WID, MEMORY_WID};

    /// At 1200 px the name's center is the bar's; at 800 px the even split, (800 − name) / 2, is
    /// under the menus' width, so the name starts where the menus end, at its full width; at 600 px
    /// it has less than that width between the sides, so it is cut to fit there.
    #[test]
    fn the_name_centers_then_moves_past_the_menus_then_is_cut() {
        let mut h = SessionHarness::new(DocumentFixture::probes(1));
        h.session.open.set_path(PathBuf::from(
            "/tmp/a-document-name-long-enough-to-cut.darkroom",
        ));
        let mut at = |width: u32| {
            h.ui.resize(UVec2::new(width, 800));
            h.prime(3);
            let rect = |wid| h.ui.rect(wid).expect("recorded");
            [BAR_WID, menu_bar::WID, DOCUMENT_WID, CONTROLS_WID].map(rect)
        };

        let [bar, menus, name, controls] = at(1200);
        let full = name.size.w;
        assert_eq!(menus.min.x, bar.min.x);
        assert_eq!(controls.max().x, bar.max().x);
        assert_eq!(name.center().x, bar.center().x, "centered on the window");
        assert!(name.min.x > menus.max().x, "clear of the menus");
        assert!(name.max().x < controls.min.x, "clear of the controls");

        let [bar, menus, name, controls] = at(800);
        assert!((bar.size.w - full) / 2.0 < menus.size.w);
        assert!(menus.size.w + full + controls.size.w <= bar.size.w);
        assert_eq!(name.min.x, menus.max().x, "moved against the menus");
        assert_eq!(name.size.w, full, "whole");
        assert_eq!(controls.max().x, bar.max().x);

        let [bar, menus, name, controls] = at(600);
        let left = controls.min.x - menus.max().x;
        assert!(left < full);
        assert_eq!(menus.min.x, bar.min.x);
        assert_eq!(controls.max().x, bar.max().x);
        assert!(name.size.w <= left, "cut to what is left: {}", name.size.w);
        assert_eq!(
            name.center().x,
            f32::midpoint(menus.max().x, controls.min.x),
            "centered in what is left"
        );
    }

    /// The memory shows once it was read, in a box one width whatever its digits, 1.0 KiB against
    /// 1023.9 MiB, so the run chip stands still; a bar under 960 px drops it with the chips' words.
    #[test]
    fn the_memory_holds_its_width_and_leaves_a_narrow_bar() {
        let mut h = SessionHarness::new(DocumentFixture::default());
        h.prime(3);
        assert_eq!(h.ui.rect(MEMORY_WID), None, "no reading");
        let mut read = |bytes: u64, width: u32| {
            h.ui.resize(UVec2::new(width, 800));
            h.process_memory = bytes;
            h.prime(3);
            (h.ui.rect(MEMORY_WID), h.ui.rect(RUN_CHIP_WID).unwrap())
        };
        let (short, run) = read(1024, 1200);
        assert!(short.is_some());
        assert_eq!(read(1_073_636_966, 1200), (short, run));
        assert!(read(1024, 960).0.is_some());
        let (none, square) = read(1024, 959);
        assert_eq!(none, None);
        assert_eq!(square.size.w, square.size.h, "the icon alone");
        assert!(run.size.w > run.size.h, "its word beside it");
    }
}
