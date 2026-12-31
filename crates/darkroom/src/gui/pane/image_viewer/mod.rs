//! Full-resolution viewers for preview nodes' runtime images: one tab that follows the active
//! preview, and one a pin holds on a node ([`TabRef::Viewer`]), as the inspector follows the
//! selection and pins a node. As Blender's compositor shows one Viewer node behind its tree
//! ([backdrop](https://docs.blender.org/manual/en/3.6/compositing/sidebar.html)). Refused: a tab
//! a preview, which piles tabs up. A viewer borrows its node's texture from the preview store and
//! keeps only navigation state.
//!
//! The store converts the full RGBA8 texture on demand, when a viewer on screen first asks for it. A
//! viewer behind another tab asks for none until activated; one just activated frames itself at full
//! size at once, the thumbnail standing in until the texture lands. The store keeps the textures last viewed, up to
//! 512 MiB with those on screen, so two previews compared in one viewer flip at once; an older one
//! converts again when it is viewed again.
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
use lens::DisplayStretch;
use palantir::{
    Align, Chrome, ClipMode, Configure, DragPhase, Fit, ImageDownsample, ImageFilter, ImageHandle,
    ImagePaint, Panel, PointerButton, Sense, Shape, SizeSpec, Spacing, WidgetId, Window, fmt,
};
use scenarium::{Library, NodeAddr, ProgramId};

use crate::core::document::Document;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::document::viewport::Viewport;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::io::preferences::preference_edit::PreferenceEdit;
use crate::core::io::preferences::{ViewerBg, ViewerPreferences};
use crate::gui::format::percent::Percent;
use crate::gui::format::pixel_size::PixelSize;
use crate::gui::format::shown_value::float_decimals;
use crate::gui::frame::app_command::{AppCommand, ViewCommand};
use crate::gui::frame::requests::Requests;
use crate::gui::frame::viewer_action::ViewerAction;
use crate::gui::pane::image_viewer::camera::VIEWER_ZOOM;
use crate::gui::pane::image_viewer::glyph::Swatch;
use crate::gui::pane::image_viewer::toolbar::{BACKDROPS, Controls, Readout};
use crate::gui::state::preview_store::error::DrawablePreviewError;
use crate::gui::state::preview_store::{
    DrawableImage, FullView, PreviewMessage, PreviewStore, StoredContent,
};
use crate::gui::state::run_state::ExecStatus;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::pill;
use crate::gui::widgets::support;
use crate::gui::widgets::zoom_range::ScrollFrame;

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

/// The drag that pans: the button that holds it, and the pan where it latched. One at a time, so a
/// second button pressed meanwhile moves nothing.
#[derive(Debug)]
struct PanDrag {
    button: PointerButton,
    anchor: Vec2,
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

/// What [`StoredContent`] means to a viewer: a texture to paint, why there isn't one, or nothing
/// published yet. Three states, so not a `Result`: "no value yet" is neither a texture nor a
/// failure.
#[derive(Clone, Debug)]
enum ShownSource<'a> {
    Nothing,
    Image(FullView),
    /// Why this value has no picture: the reason, not its wording. A good non-image value is
    /// [`DrawablePreviewError::NotAnImage`].
    NoImage(&'a DrawablePreviewError),
}

impl<'a> ShownSource<'a> {
    fn resolve(source: Option<&'a StoredContent>) -> Self {
        match source {
            None => Self::Nothing,
            Some(StoredContent::Image(image)) => match image.full() {
                Ok(view) => Self::Image(view),
                Err(error) => Self::NoImage(error),
            },
            Some(content @ (StoredContent::Error(_) | StoredContent::Unstretched(_))) => {
                let Some(PreviewMessage::Failure(error)) = content.message() else {
                    unreachable!("a failed value reads as its failure")
                };
                Self::NoImage(error)
            }
            // The preview card shows a non-image value, not a viewer.
            Some(StoredContent::Text(_)) => Self::NoImage(&DrawablePreviewError::NotAnImage),
        }
    }

    const fn image(&self) -> Option<&FullView> {
        match self {
            Self::Image(view) => Some(view),
            Self::Nothing | Self::NoImage(_) => None,
        }
    }

    const fn hint(&self, status: &ExecStatus) -> Option<PreviewMessage<'_>> {
        match self {
            Self::Image(_) => None,
            Self::NoImage(error) => Some(PreviewMessage::Failure(error)),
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

#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewerPane<'a> {
    pub(crate) theme: &'a Theme,
    /// The tab's title, never empty — [`node_label`] supplies the fallback.
    pub(crate) title: &'a str,
    pub(crate) previews: &'a PreviewStore,
    /// The tile of the checkerboard backdrop.
    pub(crate) checker: &'a ImageHandle,
    /// The node's last-run status, which says why a viewer with nothing to show has nothing.
    pub(crate) status: &'a ExecStatus,
    pub(crate) size: Option<Vec2>,
    /// Whether the viewer follows the active preview, so its pin holds this one in a tab.
    pub(crate) pinnable: bool,
    pub(crate) display: PreviewDisplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreviewDisplay {
    pub(crate) stretch: DisplayStretch,
    pub(crate) home: StretchHome,
}

/// Where the stretch a viewer shows is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StretchHome {
    /// A preview node's Display input.
    Display {
        node: NodeAddr,
        /// Whether the node's graph takes no edit, so the stretch is not to be set.
        read_only: bool,
    },
    /// The document's view state, for a node with no Display.
    View(ProgramId),
}

impl PreviewDisplay {
    pub(crate) fn of(document: &Document, program_id: ProgramId) -> Self {
        let home = if document.holds_preview_node(program_id) {
            let graph = document
                .graphs
                .graph_at(program_id.path())
                .expect("a viewer tab's path is in the set");
            StretchHome::Display {
                node: NodeAddr::new(graph, program_id.node_id()),
                read_only: document.read_only(graph).is_some(),
            }
        } else {
            StretchHome::View(program_id)
        };
        Self {
            stretch: document.preview_stretch(program_id),
            home,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Shown<'a> {
    pane: ViewerPane<'a>,
    view: &'a FullView,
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

    pub(crate) const fn program_id(&self) -> ProgramId {
        self.program_id
    }

    /// Frame the image by `view`, `None` being the fit. A held pan ends, which would put back the
    /// view it latched on.
    const fn frame(&mut self, view: Option<Viewport>) {
        self.view = view;
        self.pan = None;
    }

    /// Follow what `previews` holds for the node, ahead of the record: another size of image starts
    /// over at the fit, and a full texture no one asked for is asked for on `out`, which scopes the
    /// conversion to viewers on screen. The thumbnail stands in until it lands.
    pub(crate) fn settle(&mut self, previews: &PreviewStore, out: &mut Requests) {
        let source = ShownSource::resolve(previews.get(self.program_id));
        if let ShownSource::Image(FullView::Unasked(_)) = source {
            out.push_app(AppCommand::View(ViewCommand::ConvertFull {
                program_id: self.program_id,
            }));
        }
        let source_size = source.image().map(|view| view.image().native_size);
        if source_size != self.source_size {
            self.frame(None);
            self.source_size = source_size;
        }
    }

    /// Do what a row over the image asked: a drag and a scroll pan, and a scroll under the command
    /// key and a pinch zoom about the cursor. The fit materializes into an explicit viewport on the
    /// first of them.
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
        let Some(shown) = source.image().map(FullView::image) else {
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
                    let anchor = now.pan;
                    self.pan = Some(PanDrag { button, anchor });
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
                if let Some(held) = &mut self.pan {
                    held.anchor += to.pan - now.pan;
                }
                self.view = Some(to);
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
        image: &DrawableImage,
        pane: Option<Vec2>,
    ) -> Option<Viewport> {
        self.view
            .or_else(|| Some(camera::fit_viewport(logical_size(image, window), pane?)))
    }

    /// Draws the viewer into the whole tab content: the image (or message), header and controls.
    pub(crate) fn show(
        &self,
        ui: &mut Ui,
        pane_view: ViewerPane<'_>,
        preferences: ViewerPreferences,
    ) {
        let ViewerPane {
            theme,
            previews,
            checker,
            status,
            size: pane,
            ..
        } = pane_view;
        let source = ShownSource::resolve(previews.get(self.program_id));

        let fill = glyph::flat_fill(theme, preferences.bg).unwrap_or(theme.canvas.bg);
        let surface = Panel::zstack()
            .id(pane_wid(self.target))
            .size(SizeSpec::FILL)
            .sense(Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::PINCH)
            .clip(ClipMode::Rect)
            .chrome(Chrome::new(fill))
            .show(ui, |ui| {
                if preferences.bg == ViewerBg::Checker
                    && let Some(pane) = pane
                {
                    Self::draw_checker(ui, theme, checker.clone(), pane);
                }
                if let Some(view) = source.image() {
                    let shown = view.image();
                    let image = ImagePaint::new(shown.handle.clone())
                        .min_filter(ImageFilter::Linear)
                        .mag_filter(preferences.mag_filter)
                        .downsample(self.downsample);
                    match self.effective_view(ui, shown, pane) {
                        Some(v) => {
                            let at = camera::draw_rect(logical_size(shown, ui), v);
                            ui.add_shape(Shape::rect().at(at), image.fit(Fit::Fill))
                        }
                        // No framing yet: palantir's own contain draws what the fit would.
                        None => ui.add_shape(Shape::rect(), image.fit(Fit::Contain)),
                    };
                    let shown = Shown {
                        pane: pane_view,
                        view,
                    };
                    self.top_row(ui, shown, preferences);
                    self.probe_readout(ui, shown);
                }
                // Never drawn over a picture: the enum is either/or. On the readout pill, so the
                // line stays legible over every backdrop.
                if let Some(hint) = source.hint(status) {
                    // A failure reads in the error ink; every other line invites, muted.
                    let ink = match hint {
                        PreviewMessage::Failure(_) => theme.status.error,
                        PreviewMessage::Text(_) => theme.ink.muted,
                    };
                    let max_width = pane_view.size.map_or(f32::INFINITY, |pane| {
                        (pane.x - 2.0 * theme.space.lg).max(0.0)
                    });
                    Readout {
                        panel: Panel::zstack().id_salt("viewer_hint").align(Align::CENTER),
                        text: fmt!(ui, "{hint}").into(),
                        ink,
                        max_width,
                    }
                    .show(ui, theme);
                }
            })
            .response;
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

    /// The row along the pane's top: the readout at the left, cut with an ellipsis where it would
    /// reach the control panel. One row lays both out, so the readout yields in the frame they
    /// share.
    fn top_row(&self, ui: &mut Ui, shown: Shown<'_>, preferences: ViewerPreferences) {
        let margin = shown.pane.theme.space.sm;
        Panel::hstack()
            .id(top_row_wid(self.target))
            .size(SizeSpec::FILL_W)
            .padding(Spacing::new(margin, margin, margin, 0.0))
            .gap(margin)
            .child_align(Align::TOP_LEFT)
            .show(ui, |ui| {
                self.header(ui, shown);
                support::hspacer(ui, "viewer_top_spacer");
                self.controls(ui, shown, preferences);
            });
    }

    fn header(&self, ui: &mut Ui, shown: Shown<'_>) {
        let readout = HeaderReadout {
            title: shown.pane.title,
            shown: shown.view,
            zoom: self
                .effective_view(ui, shown.view.image(), shown.pane.size)
                .map(|v| v.zoom),
        };
        let theme = shown.pane.theme;
        Readout {
            panel: Panel::zstack().id(header_wid(self.target)),
            text: fmt!(ui, "{readout}").into(),
            ink: theme.ink.muted,
            max_width: f32::INFINITY,
        }
        .show(ui, theme);
    }

    /// The pixel under the pointer, in a pill of its own at the pane's bottom left, as Nuke's
    /// viewer writes it along its foot: apart from the header, which a narrow pane cuts and whose
    /// width it would move.
    fn probe_readout(&self, ui: &mut Ui, shown: Shown<'_>) {
        let Some(probe) = self
            .effective_view(ui, shown.view.image(), shown.pane.size)
            .and_then(|v| self.probe(ui, shown, v))
        else {
            return;
        };
        let theme = shown.pane.theme;
        let margin = theme.space.sm;
        Readout {
            panel: Panel::zstack()
                .id(probe_wid(self.target))
                .align(Align::BOTTOM_LEFT)
                .margin(Spacing::new(margin, 0.0, 0.0, margin)),
            text: fmt!(ui, "{probe}").into(),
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
        let image = shown.view.image();
        let pos = camera::native_pixel(
            pane.pointer_local?,
            logical_size(image, ui),
            v,
            image.native_size,
        )?;
        let sample = shown
            .pane
            .previews
            .get(self.program_id)?
            .image()?
            .sample(pos)?;
        Some(Probe { pos, sample })
    }

    /// The floating control panel in the pane's top-right corner, the viewer twin of the graph
    /// toolbar: the top pill frames the view (fit, 100%), the column below edits the shared
    /// backdrop and sampling preferences. Drawn after the image so buttons hit-test above the
    /// gesture surface.
    fn controls(&self, ui: &mut Ui, shown: Shown<'_>, preferences: ViewerPreferences) {
        let (theme, target) = (shown.pane.theme, self.target);
        let ask = move |action| move |_| UiAction::Viewer { target, action };
        let controls = Controls { target, theme };
        Panel::vstack()
            .id(controls.wid("panel"))
            .size(SizeSpec::HUG)
            .child_align(Align::TOP_RIGHT)
            .gap(theme.space.sm)
            .show(ui, |ui| {
                let framing = Panel::zstack().id(controls.wid("pill_framing"));
                pill::show(ui, theme, framing, Panel::hstack().id_salt("row"), |ui| {
                    if shown.pane.pinnable {
                        let held = TabRef::Viewer(ViewTarget::Node(self.program_id));
                        Chip::new(
                            controls.wid("pin"),
                            "Pin — keep this preview in its own tab",
                        )
                        .show_icon(ui, theme, Icon::Pin)
                        .on_click(ui, move |_| UiAction::Document(DocumentRequest::Show(held)));
                    }
                    Chip::new(controls.wid("fit"), "Fit to view")
                        .show_icon(ui, theme, Icon::Fit)
                        .on_click(ui, ask(ViewerAction::Fit));
                    Chip::new(controls.wid("100"), "Zoom to 100%")
                        .show_icon(ui, theme, Icon::ActualSize)
                        .on_click(ui, ask(ViewerAction::Actual));
                });
                let appearance = Panel::zstack().id(controls.wid("pill_appearance"));
                pill::show(
                    ui,
                    theme,
                    appearance,
                    Panel::vstack().id_salt("row"),
                    |ui| {
                        for (mode, key, tooltip) in BACKDROPS {
                            let selected = preferences.bg == mode;
                            Chip::new(controls.wid(key), tooltip)
                                .show(ui, theme, |ui, s, _| {
                                    Swatch { mode, selected }.draw(ui, s, theme);
                                })
                                .on_click(ui, move |_| {
                                    UiAction::App(AppCommand::Prefer(PreferenceEdit::ViewerBg(
                                        mode,
                                    )))
                                });
                        }
                        pill::rule(ui, theme);
                        controls.filter_toggle(ui, preferences.mag_filter);
                        controls.stretch_toggle(ui, shown.pane.display);
                    },
                );
            });
    }
}

/// The viewer's top-left readout: source node, native size and pixel format, then whether the
/// texture is capped below the source, whether the full texture is still on its way, and the zoom.
///
/// Rendered on demand: `fmt!` puts the finished line into the record pass's text arena every frame.
#[derive(Debug)]
struct HeaderReadout<'a> {
    title: &'a str,
    shown: &'a FullView,
    /// `None` only while a fit-mode viewer waits for its first arranged pane.
    zoom: Option<f32>,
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

impl Display for HeaderReadout<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let DrawableImage {
            texels,
            native_size,
            native_format,
            ..
        } = self.shown.image();
        write!(
            f,
            "{} · {} · {native_format}",
            self.title,
            PixelSize(*native_size)
        )?;
        if texels != native_size {
            f.write_str(" · downscaled view")?;
        }
        if matches!(self.shown, FullView::Coming(_) | FullView::Unasked(_)) {
            f.write_str(" · preparing full resolution")?;
        }
        if let Some(zoom) = self.zoom {
            write!(f, " · {}", Percent::new(zoom))?;
        }
        Ok(())
    }
}

/// What the following viewer draws while no preview is active: one muted line that says how to
/// show one.
pub(crate) fn nothing_to_show(ui: &mut Ui, theme: &Theme) {
    Panel::zstack()
        .id_salt("viewer_nothing")
        .size(SizeSpec::FILL)
        .chrome(Chrome::new(theme.canvas.bg))
        .show(ui, |ui| {
            Readout {
                panel: Panel::zstack()
                    .id_salt("viewer_nothing_hint")
                    .align(Align::CENTER),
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
fn logical_size(image: &DrawableImage, ui: &Window) -> Vec2 {
    image.native_size.as_vec2() / ui.display().scale_factor()
}

fn header_wid(target: ViewTarget) -> WidgetId {
    WidgetId::from_hash(("darkroom.image_viewer.header", target))
}

fn probe_wid(target: ViewTarget) -> WidgetId {
    WidgetId::from_hash(("darkroom.image_viewer.probe", target))
}

fn top_row_wid(target: ViewTarget) -> WidgetId {
    WidgetId::from_hash(("darkroom.image_viewer.top_row", target))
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
mod tests;
