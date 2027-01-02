//! Full-resolution viewers for nodes' runtime images: one tab that follows the node last asked for,
//! and one a pin holds on a node ([`TabRef::Viewer`]), as the inspector follows the selection and
//! pins a node. As Blender's compositor shows one Viewer node behind its tree
//! ([backdrop](https://docs.blender.org/manual/en/3.6/compositing/sidebar.html)). Refused: a tab
//! a node, which piles tabs up. A viewer borrows its node's texture from the preview store and
//! keeps only navigation state.
//!
//! The store converts the full RGBA8 texture on demand, for what a viewer on screen shows. A viewer
//! behind another tab converts none until activated; one just activated frames itself at full size
//! at once, the thumbnail standing in until the texture lands. The store keeps the textures last
//! viewed, up to 512 MiB with those on screen, so two previews compared in one viewer flip at once;
//! an older one converts again when it is viewed again.
//!
//! This file is [`ImageViewer`]: the state one viewer tab keeps across frames, and the record pass.
//!
//! [`TabRef::Viewer`]: crate::core::document::tab_ref::TabRef::Viewer

mod camera;
mod glyph;
mod toolbar;

use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;

use glam::{USizeVec2, UVec2, Vec2};
use imaginarium::PixelSample;
use palantir::{
    Align, Chrome, ClipMode, Configure, DragPhase, Fit, ImageDownsample, ImageFilter, ImageHandle,
    ImagePaint, Panel, PointerButton, Shape, Sizing, WidgetId, Window, fmt,
};
use scenarium::{Library, ProgramId};

use crate::core::document::Document;
use crate::core::document::view_target::ViewTarget;
use crate::core::document::viewport::Viewport;
use crate::core::preferences::ViewerBg;
use crate::core::worker_record::ExecStatus;
use crate::core::worker_record::run_view::RunView;
use crate::gui::format::shown_value::float_decimals;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::viewer_action::ViewerAction;
use crate::gui::pane::image_viewer::camera::VIEWER_ZOOM;
use crate::gui::pane::image_viewer::toolbar::{Readout, Toolbar};
use crate::gui::pane::zoom_range::ScrollFrame;
use crate::gui::state::preview_store::{
    FullView, PreviewMessage, PreviewStore, StoredContent, UnstretchedPreview,
};
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};

/// One image-viewer tab's state: what it shows and how it's framed; never persisted.
#[derive(Debug)]
pub(crate) struct ImageViewer {
    /// The tab it stands in, which keys its widgets.
    target: ViewTarget,
    program_id: ProgramId,
    source_size: Option<UVec2>,
    /// Explicit viewport once the user pans/zooms; `None` is fit-to-pane, recomputed each frame.
    /// The image's top-left offset in pane-local logical px plus the zoom (physical display px per
    /// source pixel).
    view: Option<Viewport>,
    pan: Option<PanDrag>,
    /// How the shown image shrinks: area averaging keeps its source brightness. The editor bench
    /// alone sets another.
    downsample: ImageDownsample,
}

/// The drag that pans. One at a time, so a second button pressed meanwhile moves nothing.
#[derive(Debug)]
struct PanDrag {
    button: PointerButton,
    /// The pan where it latched, moved by what was scrolled and zoomed since.
    anchor: Vec2,
    /// What Esc puts back: the view without the drag, `None` being the fit it began at.
    began: Option<Viewport>,
}

/// Drawn when a viewer's node has published nothing yet and no run has said why. An invitation, not
/// a diagnosis, so [`ShownSource::Nothing`] is its own state and not a message.
const NOTHING_YET_HINT: &str = "Run the graph to see this image.";

/// Drawn when the last run skipped the node, so the invitation above would be wrong.
const STOPPED_BEFORE_HINT: &str = "The last run stopped before this node.";

const FAILED_HINT: &str = "This node failed in the last run.";

const MISSING_INPUT_HINT: &str = "The last run could not feed this node an input.";

const RUNNING_HINT: &str = "Running\u{2026}";

/// Drawn for nothing published after the node ran: its value is still on its way, or it
/// published none.
const NO_IMAGE_YET_HINT: &str = "The last run has published no image yet.";

/// Drawn for a value no picture is made of, such as a number. Not a fault.
const NOT_AN_IMAGE_HINT: &str = "This value is not an image.";

/// What [`StoredContent`] means to a viewer: a texture to paint, why there isn't one, or nothing
/// published yet. Three states, so not a `Result`: "no value yet" is neither a texture nor a
/// failure.
#[derive(Clone, Copy, Debug)]
enum ShownSource<'a> {
    Nothing,
    Image(FullView<'a>),
    /// Why this value has no picture.
    NoImage(PreviewMessage<'a>),
}

impl<'a> ShownSource<'a> {
    fn resolve(source: Option<&'a StoredContent>) -> Self {
        match source {
            None => Self::Nothing,
            Some(StoredContent::Image(image)) => match image.full() {
                Ok(view) => Self::Image(view),
                Err(error) => Self::NoImage(PreviewMessage::Failure(error)),
            },
            Some(
                StoredContent::Error(error)
                | StoredContent::Unstretched(UnstretchedPreview { error, .. }),
            ) => Self::NoImage(PreviewMessage::Failure(error)),
            // The preview card shows a non-image value, not a viewer.
            Some(StoredContent::Text(_)) => Self::NoImage(PreviewMessage::Text(NOT_AN_IMAGE_HINT)),
        }
    }

    const fn image(&self) -> Option<FullView<'a>> {
        match *self {
            Self::Image(view) => Some(view),
            Self::Nothing | Self::NoImage(_) => None,
        }
    }

    const fn hint(&self, status: &ExecStatus) -> Option<PreviewMessage<'a>> {
        match self {
            Self::Image(_) => None,
            Self::NoImage(message) => Some(*message),
            Self::Nothing => Some(PreviewMessage::Text(match status {
                ExecStatus::None => NOTHING_YET_HINT,
                ExecStatus::Running { .. } => RUNNING_HINT,
                ExecStatus::Executed(_) | ExecStatus::Cached => NO_IMAGE_YET_HINT,
                ExecStatus::MissingInputs(_) => MISSING_INPUT_HINT,
                ExecStatus::Skipped(_) => STOPPED_BEFORE_HINT,
                ExecStatus::Errored(_) => FAILED_HINT,
            })),
        }
    }
}

/// How the window has its viewers look, the same for each.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewerLook<'a> {
    /// The dark scheme's theme, which what stands over a picture wears in both.
    pub(crate) over_picture: &'a Theme,
    /// The tile of the checkerboard backdrop.
    pub(crate) checker: &'a ImageHandle,
}

/// A picture on screen, for what is written over it.
#[derive(Debug, Clone, Copy)]
struct Shown<'a> {
    ctx: DocCtx<'a>,
    look: ViewerLook<'a>,
    /// The pane's, as last laid out.
    size: Option<Vec2>,
    view: FullView<'a>,
}

impl ImageViewer {
    pub(crate) const fn new(target: ViewTarget, program_id: ProgramId) -> Self {
        Self {
            target,
            program_id,
            source_size: None,
            view: None,
            pan: None,
            downsample: ImageDownsample::Mean,
        }
    }

    /// This viewer as its tab turns into `target`'s, on the same node and at the same framing.
    pub(crate) const fn turned(self, target: ViewTarget) -> Self {
        Self {
            target,
            pan: None,
            ..self
        }
    }

    pub(crate) const fn program_id(&self) -> ProgramId {
        self.program_id
    }

    /// Frame the image by `view`, `None` being the fit. A held pan ends, which would put back the
    /// view it latched on.
    const fn frame(&mut self, view: Option<Viewport>) {
        self.view = view;
        self.let_go();
    }

    /// End a held pan where it is.
    pub(crate) const fn let_go(&mut self) {
        self.pan = None;
    }

    /// End a held pan and take back its travel, as Esc does, keeping what was scrolled and zoomed
    /// meanwhile. Returns whether there was one.
    pub(crate) const fn take_back(&mut self) -> bool {
        let Some(pan) = self.pan.take() else {
            return false;
        };
        self.view = pan.began;
        true
    }

    /// Follow what `previews` holds for the node, ahead of the record: another size of image starts
    /// over at the fit.
    pub(crate) fn settle(&mut self, previews: &PreviewStore) {
        let source = ShownSource::resolve(previews.get(self.program_id));
        let source_size = source.image().map(|view| view.native_size);
        if source_size != self.source_size {
            self.frame(None);
            self.source_size = source_size;
        }
    }

    /// Do what a row over the image asked. A drag materializes the fit into an explicit viewport, and
    /// so does a scroll or a pinch that moves it: one the zoom range refuses keeps the fit.
    pub(crate) fn answer(
        &mut self,
        window: &Window,
        action: ViewerAction,
        previews: &PreviewStore,
    ) {
        if action == ViewerAction::Fit {
            self.frame(None);
            return;
        }
        let source = ShownSource::resolve(previews.get(self.program_id));
        let Some(shown) = source.image() else {
            return;
        };
        let Some(pane) = window.layout_rect(pane_wid(self.target)) else {
            return;
        };
        let size = Vec2::from(pane.size);
        let Some(now) = self.effective_view(window, shown, Some(size)) else {
            return;
        };
        match action {
            ViewerAction::Fit => unreachable!("returned above"),
            ViewerAction::Actual => {
                self.frame(Some(camera::zoom_about_pane_center(now, 1.0, size)));
            }
            ViewerAction::Drag { button, drag } => {
                if drag.phase == DragPhase::Started && self.pan.is_none() {
                    self.pan = Some(PanDrag {
                        button,
                        anchor: now.pan,
                        began: self.view,
                    });
                }
                let held = self.pan.as_ref().filter(|pan| pan.button == button);
                if let Some(&PanDrag { anchor, .. }) = held {
                    let pan = anchor + drag.travel;
                    self.view = Some(Viewport { pan, ..now });
                    if drag.is_ended() {
                        self.pan = None;
                    }
                }
            }
            ViewerAction::Scroll(scroll) => {
                let mut to = now;
                VIEWER_ZOOM.fold_scroll(&mut to, ScrollFrame::new(window, scroll, pane.size));
                if to == now {
                    return;
                }
                self.view = Some(to);
                if let Some(held) = &mut self.pan {
                    held.anchor += to.pan - now.pan;
                    held.began = Some(Viewport {
                        pan: held.anchor,
                        zoom: to.zoom,
                    });
                }
            }
        }
    }

    /// The framing to draw with: the explicit viewport, else the recomputed fit; the single source
    /// for the draw rect, zoom readout and gesture math. Only the fit needs `pane`, so a zoomed
    /// viewer doesn't draw at fit for a frame first.
    ///
    /// `None` means no explicit viewport and no pane to fit into; [`Fit::Contain`] is the right
    /// picture there, as [`camera::fit_viewport`] matches it.
    fn effective_view(
        &self,
        window: &Window,
        image: FullView<'_>,
        pane: Option<Vec2>,
    ) -> Option<Viewport> {
        self.view.or_else(|| {
            Some(camera::fit_viewport(
                logical_size(image.native_size, window),
                pane?,
            ))
        })
    }

    /// Draws the viewer into the whole tab content: the image (or message), header and controls.
    pub(crate) fn show(
        &self,
        ui: &mut Ui,
        ctx: DocCtx<'_>,
        look: ViewerLook<'_>,
        size: Option<Vec2>,
    ) {
        let theme = ctx.app.theme;
        let preferences = ctx.app.preferences.viewer;
        let source = ShownSource::resolve(ctx.app.previews.get(self.program_id));

        let fill = glyph::flat_fill(theme, preferences.bg).unwrap_or(theme.canvas.bg);
        let surface = Panel::zstack()
            .id(pane_wid(self.target))
            .size(Sizing::FILL)
            .clip(ClipMode::Rect)
            .chrome(Chrome::new(fill))
            .show(ui, |ui| {
                if preferences.bg == ViewerBg::Checker
                    && let Some(pane) = size
                {
                    Self::draw_checker(ui, theme, look.checker.clone(), pane);
                }
                if let Some(view) = source.image() {
                    let image = ImagePaint::new(view.handle.clone())
                        .min_filter(ImageFilter::Linear)
                        .mag_filter(preferences.mag_filter)
                        .downsample(self.downsample);
                    match self.effective_view(ui, view, size) {
                        Some(v) => {
                            let at = camera::draw_rect(logical_size(view.native_size, ui), v);
                            ui.add_shape(Shape::rect().at(at), image.fit(Fit::Fill))
                        }
                        // No framing yet: palantir's own contain draws what the fit would.
                        None => ui.add_shape(Shape::rect(), image.fit(Fit::Contain)),
                    };
                    let shown = Shown {
                        ctx,
                        look,
                        size,
                        view,
                    };
                    self.corner(ui, shown);
                    Toolbar {
                        viewer: self,
                        shown,
                        zoom: self.effective_view(ui, view, size).map(|v| v.zoom),
                    }
                    .show(ui);
                }
                // Never drawn over a picture: the enum is either/or. On the readout pill, so the
                // line stays legible over every backdrop.
                if let Some(hint) = source.hint(self.run(ctx).status()) {
                    // A failure reads in the error ink; every other line invites, muted.
                    let ink = match hint {
                        PreviewMessage::Failure(_) => theme.status.error,
                        PreviewMessage::Text(_) => theme.ink.muted,
                    };
                    let max_width = size.map_or(f32::INFINITY, |pane| {
                        (pane.x - 2.0 * theme.space.lg).max(0.0)
                    });
                    Readout {
                        panel: Panel::zstack().align(Align::CENTER),
                        text: fmt!(ui, "{hint}").into(),
                        ink,
                        max_width,
                    }
                    .show(ui, theme);
                }
            });
        let target = self.target;
        for button in [PointerButton::Left, PointerButton::Middle] {
            surface.on_drag(ui, button, move |drag| UiAction::Viewer {
                target,
                action: ViewerAction::Drag { button, drag },
            });
        }
        surface
            .on_scroll(ui, move |scroll| UiAction::Viewer {
                target,
                action: ViewerAction::Scroll(scroll),
            })
            .on_double_click(ui, move |_| UiAction::Viewer {
                target,
                action: ViewerAction::Fit,
            });
    }

    /// The node's last run, which says why a viewer with nothing to show has nothing.
    fn run<'a>(&self, ctx: DocCtx<'a>) -> RunView<'a> {
        let (document, library, id) = (ctx.document(), ctx.app.library, self.program_id);
        document
            .program_decl(library, id)
            .map_or(RunView::None, |decl| {
                ctx.app.worker_record.view(document, library, id, decl)
            })
    }

    /// The screen-fixed checkerboard backdrop across the pane, from one tiled 2×2 texture;
    /// `Nearest` keeps the squares crisp.
    fn draw_checker(ui: &mut Ui, theme: &Theme, tile: ImageHandle, pane: Vec2) {
        ui.add_shape(
            Shape::rect(),
            ImagePaint::new(tile)
                .tile(Vec2::ZERO, pane / (2.0 * theme.viewer.checker_square))
                .min_filter(ImageFilter::Nearest)
                .mag_filter(ImageFilter::Nearest),
        );
    }

    /// What the picture has to say of itself, in the pane's upper left corner, clear of the bar at
    /// its foot, whose width it would move: see [`CornerNote`].
    fn corner(&self, ui: &mut Ui, shown: Shown<'_>) {
        let probe = self
            .effective_view(ui, shown.view, shown.size)
            .and_then(|v| self.probe(ui, shown, v));
        let note = CornerNote {
            view: shown.view,
            probe,
        };
        if note.is_empty() {
            return;
        }
        let theme = shown.look.over_picture;
        Readout {
            panel: Panel::zstack()
                .id(corner_wid(self.target))
                .align(Align::TOP_LEFT)
                .margin(theme.space.sm),
            text: fmt!(ui, "{note}").into(),
            ink: theme.ink.muted,
            max_width: f32::INFINITY,
        }
        .show(ui, theme);
    }

    /// The source pixel under the pointer, through framing `v`, and its samples: `None` while
    /// the pointer is off the pane or off the image. Last frame's pointer, as every response is.
    fn probe(&self, ui: &Ui, shown: Shown<'_>, v: Viewport) -> Option<Probe> {
        let pane = ui.response_for(pane_wid(self.target));
        if !pane.pointer_over {
            return None;
        }
        let native = shown.view.native_size;
        let at = pane.pointer_local?;
        let pos = camera::native_pixel(at, logical_size(native, ui), v, native)?;
        let sample = shown
            .ctx
            .app
            .previews
            .get(self.program_id)?
            .image()?
            .sample(pos)?;
        Some(Probe { pos, sample })
    }
}

/// Whether the shown texture is capped below the source, whether the full one is still on its way,
/// and the pixel under the pointer, as Nuke's viewer writes it apart from its controls.
#[derive(Debug)]
struct CornerNote<'a> {
    view: FullView<'a>,
    probe: Option<Probe>,
}

impl CornerNote<'_> {
    fn is_capped(&self) -> bool {
        self.view.texels != self.view.native_size
    }

    fn is_empty(&self) -> bool {
        self.probe.is_none() && !self.is_capped() && !self.view.is_coming
    }
}

impl Display for CornerNote<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let clauses = [
            self.is_capped().then_some("downscaled view"),
            self.view.is_coming.then_some("preparing full resolution"),
        ];
        let mut sep = "";
        for clause in clauses.into_iter().flatten() {
            write!(f, "{sep}{clause}")?;
            sep = " \u{b7} ";
        }
        if let Some(probe) = &self.probe {
            write!(f, "{sep}{probe}")?;
        }
        Ok(())
    }
}

/// The source pixel under the pointer, and its samples in the source's own type, as Nuke's
/// viewer shows the position and the values of the pixel under the pointer
/// ([viewer controls](https://learn.foundry.com/nuke/content/getting_started/using_interface/using_viewer_controls.html)).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Probe {
    pos: USizeVec2,
    sample: PixelSample,
}

/// `x 2471 y 1338 · 0.031`: the position, then each sample in stored order, an integer as it is and
/// a float at [`float_decimals`], as an input's constant reads.
impl Display for Probe {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "x {} y {} \u{b7}", self.pos.x, self.pos.y)?;
        match &self.sample {
            PixelSample::U8(channels) => {
                for value in channels.as_slice() {
                    write!(f, " {value}")?;
                }
            }
            PixelSample::U16(channels) => {
                for value in channels.as_slice() {
                    write!(f, " {value}")?;
                }
            }
            PixelSample::F32(channels) => {
                for &value in channels.as_slice() {
                    write!(f, " {value:.0$}", float_decimals(f64::from(value)))?;
                }
            }
        }
        Ok(())
    }
}

/// What the following viewer draws while it shows no node: one muted line that says how to
/// show one.
pub(crate) fn nothing_to_show(ui: &mut Ui, theme: &Theme) {
    Panel::zstack()
        .size(Sizing::FILL)
        .chrome(Chrome::new(theme.canvas.bg))
        .show(ui, |ui| {
            Readout {
                panel: Panel::zstack().align(Align::CENTER),
                text: NOTHING_ACTIVE_HINT.into(),
                ink: theme.ink.muted,
                max_width: f32::INFINITY,
            }
            .show(ui, theme);
        });
}

const NOTHING_ACTIVE_HINT: &str = "Press the eye of a node, or V, to show its image here.";

/// Display label for a viewer tab / pane header: what the node is called ([`Document::node_name`]).
/// Each reader resolves its own, as one path walk per label is cheaper than a table keyed by every
/// tab.
pub(crate) fn node_label<'a>(
    document: &'a Document,
    library: &'a Library,
    program_id: ProgramId,
) -> &'a str {
    let graph = document
        .graphs
        .graph_at(program_id.path())
        .expect("a viewer tab's path is in the set");
    document
        .node_name(library, graph, program_id.node_id())
        .expect("a viewer tab's node is in its graph")
}

/// An image's 1:1 logical footprint on the current display (one source pixel per physical pixel),
/// the space every viewport in this module is expressed in: the source's, so a texture capped below
/// it reads the source's zoom.
fn logical_size(native_size: UVec2, ui: &Window) -> Vec2 {
    native_size.as_vec2() / ui.display().scale_factor()
}

fn corner_wid(target: ViewTarget) -> WidgetId {
    WidgetId::from_hash(("darkroom.image_viewer.corner", target))
}

/// A viewer's pane id, keyed by its tab's target, as two tabs can show one preview.
fn pane_wid(target: ViewTarget) -> WidgetId {
    WidgetId::from_hash(("darkroom.image_viewer.pane", target))
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use super::*;

    impl ImageViewer {
        pub(crate) const fn set_downsample(&mut self, downsample: ImageDownsample) {
            self.downsample = downsample;
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use super::*;

    impl ImageViewer {
        /// The framing a person set, `None` being the fit.
        pub(crate) const fn view(&self) -> Option<Viewport> {
            self.view
        }
    }

    pub(crate) fn pane_wid(target: ViewTarget) -> WidgetId {
        super::pane_wid(target)
    }

    /// The control `key` of the bar of `target`'s viewer.
    pub(crate) fn control_wid(target: ViewTarget, key: &'static str) -> WidgetId {
        toolbar::toolbar_wid(target, key)
    }
}

#[cfg(test)]
mod tests;
