use std::cell::Cell;
use std::{slice, vec};

use super::*;
use common::USize2;
use imaginarium::{Channels, ColorFormat};
use lens::{Choice, DisplayStretch};
use palantir::{
    App, ColorScheme, Commands, Frame, FrameReport, WheelDelta, WindowSettings, ZoomFactor,
};
use scenarium::{
    Binding, Compound, CompoundId, GraphId, InputDecl, InputPort, InstancePath, Interface,
    Numbered, PortId, Ports,
};

use crate::core::document::internals::{self, DocumentFixture};
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::preferences::ViewerPreferences;
use crate::core::preferences::preference_edit::PreferenceEdit;
use crate::core::preview_func;
use crate::core::wake;
use crate::core::worker_record::SkipCause;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::graph_ctx::test_internals::GraphCtxFixture;
use crate::gui::state::preview_store;
use crate::gui::state::preview_store::error::DrawablePreviewError;
use crate::gui::theme::checker::Checker;
use crate::gui::ui_action::test_internals::{self, Harness};

/// The bar's facts are the source's size and format, whatever texture shows it. The corner says
/// nothing of a whole image with no pointer over it, else that the texture is capped below its
/// source, that the full one is on its way, and the pixel under the pointer, in that order.
#[test]
fn the_facts_and_the_corner_say_what_holds() {
    let h = test_internals::mono_harness(UVec2::ONE);
    let handle = h
        .assets()
        .load_image(&Theme::new(ColorScheme::Dark).viewer.checker())
        .expect("a 2x2 checker fits every supported GPU");
    // The texture is the 2×2 checker throughout; `native_size` against
    // `texels` is what says whether the view is capped below its source.
    let ready = |native_size| FullView {
        handle: &handle,
        texels: UVec2::new(2, 2),
        native_size,
        native_format: ColorFormat::RGBA_U8,
        is_coming: false,
    };
    let coming = |native_size| FullView {
        is_coming: true,
        ..ready(native_size)
    };
    let capped = UVec2::new(8192, 4096);
    assert_eq!(
        toolbar::ImageFacts(ready(capped)).to_string(),
        "8192 × 4096 · RGBA u8"
    );
    let pixel = Probe {
        pos: USizeVec2::new(4, 5),
        sample: PixelSample::U8(Channels::Mono(7)),
    };
    for (view, probe, text) in [
        (ready(UVec2::new(2, 2)), None, ""),
        (ready(UVec2::new(2, 2)), Some(pixel), "x 4 y 5 · 7"),
        (ready(capped), None, "downscaled view"),
        (coming(UVec2::new(2, 2)), None, "preparing full resolution"),
        (
            coming(capped),
            Some(pixel),
            "downscaled view · preparing full resolution · x 4 y 5 · 7",
        ),
    ] {
        let note = CornerNote { view, probe };
        assert_eq!(note.to_string(), text);
        assert_eq!(note.is_empty(), text.is_empty(), "{text}");
    }

    // The pixel under the pointer reads its position, then its samples: an integer as stored, a
    // float at the fewest decimals from 3 that keep it within 0.5 %, so a faint one does not read
    // 0.
    for (sample, text) in [
        (PixelSample::U8(Channels::Rgba([1, 2, 3, 255])), "1 2 3 255"),
        (
            PixelSample::U16(Channels::Rgb([0, 257, 65535])),
            "0 257 65535",
        ),
        (PixelSample::F32(Channels::Mono(4e-6)), "0.000004"),
        (
            PixelSample::F32(Channels::Rgb([0.5, -0.5, f32::NAN])),
            "0.500 -0.500 NaN",
        ),
    ] {
        let pos = USizeVec2::new(2, 3);
        assert_eq!(
            Probe { pos, sample }.to_string(),
            format!("x 2 y 3 · {text}")
        );
    }
}

/// What a viewer's pane shows: the image of one preview node of the main graph, its Display linear.
#[derive(Debug)]
struct PaneInputs {
    scene: GraphCtxFixture,
    node: ProgramId,
    checker: Checker,
    size: Vec2,
}

impl PaneInputs {
    /// Has `node` publish an `image`-sized RGB source.
    fn publish(&mut self, h: &Harness, node: ProgramId, image: USize2) {
        let value = preview_store::test_internals::image_value(image, ColorFormat::RGB_U8);
        let previews = &mut self.scene.previews;
        previews.publish(node, value, DisplayStretch::Linear);
        previews.settle(&mut h.assets());
    }

    const fn look(&self) -> ViewerLook<'_> {
        ViewerLook {
            over_picture: &self.scene.theme,
            checker: self.checker.tile(),
        }
    }
}

/// A viewer's pane filling a surface, over a deviceless harness, which caps no texture.
#[derive(Debug)]
struct ViewerFixture {
    h: Harness,
    inputs: PaneInputs,
    /// What the frames asked for.
    out: DocumentQueue,
    /// The record passes of the last frame.
    passes: Cell<u32>,
    /// The tab the pin asked for last.
    pinned: Cell<Option<TabRef>>,
}

impl ViewerFixture {
    /// A pane as large as its `surface`, its node's card holding an `image`-sized RGB source.
    fn new(surface: UVec2, image: USize2) -> Self {
        let fixture = Self::empty(surface);
        let mut inputs = fixture.inputs;
        inputs.publish(&fixture.h, inputs.node, image);
        Self { inputs, ..fixture }
    }

    /// [`Self::new`], its node having published nothing.
    fn empty(surface: UVec2) -> Self {
        let mut fixture = DocumentFixture::default();
        let node = ProgramId::from(fixture.add(&preview_func::func()));
        let scene = GraphCtxFixture::over(fixture);
        let h = test_internals::mono_harness(surface);
        let checker = Checker::load(&mut h.assets(), &scene.theme);
        Self {
            h,
            inputs: PaneInputs {
                scene,
                node,
                checker,
                size: surface.as_vec2(),
            },
            out: DocumentQueue::default(),
            passes: Cell::new(0),
            pinned: Cell::new(None),
        }
    }

    fn viewer(&self) -> ImageViewer {
        ImageViewer::new(ViewTarget::Active, self.inputs.node)
    }

    fn frame(&mut self, viewer: &mut ImageViewer) -> FrameReport {
        self.frame_of(slice::from_mut(viewer))
    }

    fn frame_of(&mut self, viewers: &mut [ImageViewer]) -> FrameReport {
        let Self {
            h,
            inputs,
            out,
            passes,
            pinned,
        } = self;
        passes.set(0);
        let report = h.frame_app(&mut ViewerFrame {
            viewers,
            inputs,
            out,
            passes,
            pinned,
        });
        assert_eq!(h.shown().explicit_id_collision_count(), 0);
        report
    }

    /// Click the control `key` of the following viewer's bar, and show the frame that hears it.
    fn click(&mut self, viewer: &mut ImageViewer, key: &'static str) {
        self.h.click(toolbar::toolbar_wid(ViewTarget::Active, key));
        self.frame(viewer);
    }
}

/// One frame of viewers side by side, which takes its actions as the session and the shell do.
#[derive(Debug)]
struct ViewerFrame<'a> {
    viewers: &'a mut [ImageViewer],
    inputs: &'a mut PaneInputs,
    out: &'a mut DocumentQueue,
    passes: &'a Cell<u32>,
    pinned: &'a Cell<Option<TabRef>>,
}

impl App for ViewerFrame<'_> {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        _: &mut Commands<UiAction>,
    ) {
        for action in actions {
            match action {
                UiAction::Viewer { target, action } => {
                    let viewer = self
                        .viewers
                        .iter_mut()
                        .find(|viewer| viewer.target == target);
                    let viewer = viewer.expect("a viewer on screen raised it");
                    viewer.answer(window, action, &self.inputs.scene.previews);
                }
                UiAction::App(AppCommand::Prefer(PreferenceEdit::ViewerBg(bg))) => {
                    self.inputs.scene.preferences.viewer.bg = bg;
                }
                UiAction::App(AppCommand::Prefer(PreferenceEdit::ViewerFilter(to))) => {
                    self.inputs.scene.preferences.viewer.mag_filter = to;
                }
                UiAction::Document(request) => self.out.push(request),
                UiAction::Pin(tab) => self.pinned.set(Some(tab)),
                action => panic!("no viewer raises {action:?}"),
            }
        }
        for viewer in &mut *self.viewers {
            viewer.settle(&self.inputs.scene.previews);
        }
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        let ui = frame.begin(WindowSettings::default());
        self.passes.update(|passes| passes + 1);
        Panel::hstack()
            .id_salt("split")
            .size(Sizing::FILL)
            .show(ui, |ui| {
                for (idx, viewer) in self.viewers.iter().enumerate() {
                    Panel::zstack()
                        .id_salt(idx)
                        .size(Sizing::FILL)
                        .show(ui, |ui| {
                            let inputs = &*self.inputs;
                            let ctx = inputs.scene.doc_ctx();
                            viewer.show(ui, ctx, inputs.look(), Some(inputs.size));
                        });
                }
            });
    }
}

/// Another size of image, or none, starts over at the fit, while another image of one size keeps the
/// framing a person set.
#[test]
fn a_viewer_refits_only_for_another_size_of_image() {
    let mut f = ViewerFixture::empty(UVec2::new(800, 600));
    let mut viewer = f.viewer();
    let settle = |f: &mut ViewerFixture, viewer: &mut ImageViewer, image: USize2| {
        f.inputs.publish(&f.h, f.inputs.node, image);
        viewer.settle(&f.inputs.scene.previews);
    };
    let framing = Some(Viewport {
        pan: Vec2::new(4.0, 5.0),
        zoom: 2.0,
    });
    viewer.view = framing;
    settle(&mut f, &mut viewer, USize2::new(2, 2));
    assert_eq!(viewer.view, None, "the first image");
    viewer.view = framing;
    settle(&mut f, &mut viewer, USize2::new(2, 2));
    assert_eq!(viewer.view, framing, "another of its size");
    settle(&mut f, &mut viewer, USize2::new(3, 1));
    assert_eq!(viewer.view, None, "another size");
    viewer.view = framing;
    viewer.settle(&PreviewStore::new(wake::internals::noop()));
    assert_eq!(viewer.view, None, "no image");
}

/// Each way a store entry yields no texture carries its own reason, and the absent entry
/// carries none: it draws a hint, so it must stay distinguishable from a real failure. The
/// hint says why from the node's last run, each case its own line.
#[test]
fn resolve_separates_no_entry_from_a_reason_there_is_no_image() {
    let nothing = ShownSource::resolve(None);
    assert!(
        matches!(nothing, ShownSource::Nothing),
        "an absent entry is its own state, not a failure: {nothing:?}"
    );
    for (status, hint) in [
        (ExecStatus::None, NOTHING_YET_HINT),
        (
            ExecStatus::Running {
                since: std::time::Instant::now(),
                step: None,
            },
            RUNNING_HINT,
        ),
        (ExecStatus::Executed(0.5), NO_IMAGE_YET_HINT),
        (ExecStatus::Cached, NO_IMAGE_YET_HINT),
        (
            ExecStatus::MissingInputs(vec![PortId::new(1)]),
            MISSING_INPUT_HINT,
        ),
        (
            ExecStatus::Skipped(SkipCause::Upstream),
            STOPPED_BEFORE_HINT,
        ),
        (ExecStatus::Errored(None), FAILED_HINT),
    ] {
        assert_eq!(
            nothing.hint(&status).unwrap().to_string(),
            hint,
            "{status:?}"
        );
    }
    let lines = [
        NOTHING_YET_HINT,
        RUNNING_HINT,
        NO_IMAGE_YET_HINT,
        MISSING_INPUT_HINT,
        STOPPED_BEFORE_HINT,
        FAILED_HINT,
    ];
    for (i, line) in lines.iter().enumerate() {
        assert!(
            !lines[i + 1..].contains(line),
            "{line:?} reads for two reasons"
        );
    }

    let size = USize2::new(1 << 33, 1);
    let errored = StoredContent::Error(DrawablePreviewError::EdgeTooLong { size });
    let resolved = ShownSource::resolve(Some(&errored));
    assert!(resolved.image().is_none());
    assert_eq!(
        resolved.hint(&ExecStatus::None).unwrap().to_string(),
        "image is 8589934592x1, past the longest texture edge"
    );

    // A good non-image value is not a failure, and reads as one thing a
    // viewer can't show rather than as that value's own formatting, in the ink of an invitation.
    let text = StoredContent::Text("7".to_owned());
    let resolved = ShownSource::resolve(Some(&text));
    assert!(resolved.image().is_none());
    assert!(matches!(
        resolved.hint(&ExecStatus::None),
        Some(PreviewMessage::Text(NOT_AN_IMAGE_HINT))
    ));
}

/// The frame that first draws a viewer frames it in one pass against the pane it was handed, at the
/// full texture's size, with the thumbnail standing in; the framing doesn't move when the full
/// texture lands later.
///
/// The pane is a parameter because a viewer cannot measure itself: its own widget is at most one
/// pass old, and a tab switch destroys it, so the dock measures the content area instead.
#[test]
fn the_frame_that_first_draws_a_viewer_frames_it_at_the_full_size() {
    // 512×256: a 256×128 thumbnail, and a full texture of the source's own size.
    let mut f = ViewerFixture::new(UVec2::new(800, 600), USize2::new(512, 256));
    let mut viewer = f.viewer();
    let first = f.frame(&mut viewer);

    assert_eq!(
        viewer.source_size,
        Some(UVec2::new(512, 256)),
        "the first pass framed itself at the full texture's size, \
         not at the thumbnail standing in for it"
    );
    assert!(
        !first.repaint_requested,
        "a viewer handed its pane owes the host nothing"
    );
    assert_eq!(
        f.passes.get(),
        1,
        "and needs no second pass to settle its framing"
    );

    let framing = Viewport {
        pan: Vec2::new(10.0, 20.0),
        zoom: 2.0,
    };
    viewer.view = Some(framing);
    f.inputs.scene.previews.settle(&mut f.h.assets());
    f.frame(&mut viewer);
    assert_eq!(viewer.source_size, Some(UVec2::new(512, 256)));
    assert_eq!(
        viewer.view,
        Some(framing),
        "the full texture landing keeps the framing the user set"
    );
}

/// A viewer at fit holds no framing of its own until a gesture moves it: a drag then starts
/// from the fit and pans by the pointer's travel, and a double click goes back to fitting. A
/// 512 × 256 image in an 800 × 600 pane fits at min(800 / 512, 600 / 256) = 1.5625, which is
/// 800 × 400, centered at pan (0, (600 − 400) / 2) = (0, 100).
#[test]
fn a_drag_starts_from_the_fit_and_a_double_click_fits_again() {
    let mut f = ViewerFixture::new(UVec2::new(800, 600), USize2::new(512, 256));
    let mut viewer = f.viewer();
    f.frame(&mut viewer);
    f.frame(&mut viewer);
    assert_eq!(viewer.view, None, "at fit, no framing of its own");
    // The bar stands centered 8 px over the pane's foot: an 18 px icon in a 30 px chip, and 4 px of
    // the bar's padding above and below, 38.
    let bar =
        f.h.rect(toolbar::toolbar_wid(ViewTarget::Active, "bar"))
            .expect("recorded");
    assert_eq!((bar.min.y, bar.size.h), (600.0 - 8.0 - 38.0, 38.0));
    assert!((bar.center().x - 400.0).abs() < 1.0, "{bar:?}");

    let grab =
        f.h.rect(pane_wid(ViewTarget::Active))
            .expect("the widget shows")
            .center();
    // The pane's center is over the source's center pixel, (400 − 0) / 800 · 512 = 256 and
    // (300 − 100) / 400 · 256 = 128, which the zeroed source holds as 0 in each channel.
    f.h.hover(grab);
    f.frame(&mut viewer);
    let mut probe = None;
    f.h.frame(|ui| {
        let source = ShownSource::resolve(f.inputs.scene.previews.get(f.inputs.node));
        let view = source.image().expect("an image is stored");
        let framing = viewer
            .effective_view(ui, view, Some(f.inputs.size))
            .expect("a pane to fit in");
        let shown = Shown {
            ctx: f.inputs.scene.doc_ctx(),
            look: f.inputs.look(),
            size: Some(f.inputs.size),
            view,
        };
        probe = viewer.probe(ui, shown, framing);
    });
    assert_eq!(
        probe,
        Some(Probe {
            pos: USizeVec2::new(256, 128),
            sample: PixelSample::U8(Channels::Rgb([0, 0, 0])),
        })
    );
    // Frames that show the pane again, so the press below lands on it: the second reads the
    // pane's pointer from the first, and shows the probe's pill.
    f.frame(&mut viewer);
    f.frame(&mut viewer);
    assert!(
        f.h.rect(corner_wid(ViewTarget::Active)).is_some(),
        "the probe's pill shows"
    );

    f.h.press(grab, PointerButton::Left);
    f.frame(&mut viewer);
    f.h.drag_to(grab + Vec2::new(30.0, -20.0));
    f.frame(&mut viewer);
    let dragged = Some(Viewport {
        pan: Vec2::new(30.0, 80.0),
        zoom: 1.5625,
    });
    assert_eq!(viewer.view, dragged);
    // A second button pressed and let go meanwhile moves nothing, and the first pans on: another
    // (10, 0) from its own press.
    f.h.press(grab + Vec2::new(30.0, -20.0), PointerButton::Middle);
    f.frame(&mut viewer);
    assert_eq!(viewer.view, dragged);
    f.h.drag_to(grab + Vec2::new(40.0, -20.0));
    f.frame(&mut viewer);
    f.h.release(PointerButton::Middle);
    f.frame(&mut viewer);
    assert_eq!(
        viewer.view,
        Some(Viewport {
            pan: Vec2::new(40.0, 80.0),
            zoom: 1.5625,
        })
    );
    f.h.release(PointerButton::Left);
    f.frame(&mut viewer);

    // A wheel notch up zooms by 1.05 about the pointer.
    f.h.scroll(grab, WheelDelta::notches(Vec2::new(0.0, -1.0)));
    f.frame(&mut viewer);
    let mut wheeled = Viewport {
        pan: Vec2::new(40.0, 80.0),
        zoom: 1.5625,
    };
    VIEWER_ZOOM.zoom_about(&mut wheeled, grab, 1.05);
    assert_eq!(viewer.view, Some(wheeled));

    f.h.advance_past_double_click();
    for _ in 0..2 {
        f.h.click(grab);
        f.frame(&mut viewer);
    }
    assert_eq!(viewer.view, None, "fitting again");
}

/// A 16 × 16 image fits a 800 × 600 pane at 600 / 16 = 37.5, past the zoom range's 32: a notch in
/// moves nothing and goes on fitting, and one out zooms from the fit.
#[test]
fn a_wheel_the_zoom_range_refuses_keeps_the_fit() {
    let mut f = ViewerFixture::new(UVec2::new(800, 600), USize2::new(16, 16));
    let mut viewer = f.viewer();
    f.frame(&mut viewer);
    f.frame(&mut viewer);
    let at = Vec2::new(400.0, 300.0);
    f.h.scroll(at, WheelDelta::notches(Vec2::new(0.0, -1.0)));
    f.frame(&mut viewer);
    assert_eq!(viewer.view, None, "still at fit");
    f.h.scroll(at, WheelDelta::notches(Vec2::new(0.0, 1.0)));
    f.frame(&mut viewer);
    let zoom = viewer.view.expect("the notch out moved the view").zoom;
    assert_eq!(zoom, 37.5 * ZoomFactor::from_wheel(1.05, 1.0).get());
}

/// The following viewer and one pinned on the preview it follows stand side by side: no widget id
/// is shared, and a drag over one moves it alone. The 512 × 256 image fits the 400 × 600 pane at
/// 400 / 512 = 0.78125, 400 × 200 at pan (0, (600 − 200) / 2) = (0, 200).
#[test]
fn two_viewers_of_one_preview_move_apart() {
    let mut f = ViewerFixture::new(UVec2::new(800, 600), USize2::new(512, 256));
    f.inputs.size.x = 400.0;
    let node = f.inputs.node;
    let targets = [ViewTarget::Active, ViewTarget::Node(node)];
    let mut viewers = targets.map(|target| ImageViewer::new(target, node));
    f.frame_of(&mut viewers);
    f.frame_of(&mut viewers);
    let pins = targets.map(|target| f.h.rect(toolbar::toolbar_wid(target, "pin")).is_some());
    assert_eq!(
        pins,
        [true, false],
        "the one that follows alone can be pinned"
    );

    let grab =
        f.h.rect(pane_wid(targets[0]))
            .expect("the pane shows")
            .center();
    f.h.press(grab, PointerButton::Middle);
    f.frame_of(&mut viewers);
    f.h.drag_to(grab + Vec2::new(30.0, -20.0));
    f.frame_of(&mut viewers);
    assert_eq!(
        viewers.map(|viewer| viewer.view),
        [
            Some(Viewport {
                pan: Vec2::new(30.0, 180.0),
                zoom: 0.78125,
            }),
            None,
        ]
    );
}

/// 100% pressed while a middle drag holds the pan stays: the view is the dragged one zoomed about
/// the pane's center, and the drag, still held, moves it no more.
#[test]
fn a_zoom_to_100_ends_a_held_pan() {
    let mut f = ViewerFixture::new(UVec2::new(800, 600), USize2::new(1024, 256));
    let mut viewer = f.viewer();
    f.frame(&mut viewer);
    f.frame(&mut viewer);
    let chip = toolbar::toolbar_wid(ViewTarget::Active, "100");
    let chip = f.h.rect(chip).expect("the control shows").center();
    f.h.press(chip - Vec2::new(200.0, 100.0), PointerButton::Middle);
    f.frame(&mut viewer);
    f.h.drag_to(chip);
    f.frame(&mut viewer);
    let dragged = viewer.view.expect("the drag moved the view");
    assert_ne!(dragged.zoom, 1.0, "premise");
    f.h.press(chip, PointerButton::Left);
    f.frame(&mut viewer);
    f.h.release(PointerButton::Left);
    f.frame(&mut viewer);
    let full = camera::zoom_about_pane_center(dragged, 1.0, Vec2::new(800.0, 600.0));
    assert_eq!(viewer.view, Some(full));
    f.h.drag_to(chip + Vec2::new(10.0, 0.0));
    f.frame(&mut viewer);
    f.frame(&mut viewer);
    assert_eq!(viewer.view, Some(full));
}

/// An empty viewer in a pane narrower than its hint's margins draws the frame, its hint cut to
/// nothing.
#[test]
fn an_empty_viewer_draws_in_a_pane_narrower_than_its_margins() {
    let mut f = ViewerFixture::empty(UVec2::new(20, 200));
    assert!(2.0 * f.inputs.scene.theme.space.lg > 20.0, "premise");
    let mut viewer = f.viewer();
    f.frame(&mut viewer);
    assert!(f.h.rect(pane_wid(ViewTarget::Active)).is_some());
}

/// The bar's controls over a 512 × 256 image in an 800 × 600 pane: 100 % shows one source pixel
/// a display pixel about the pane's center, where the fit had it, so (400 − 256, 300 − 128); Fit
/// goes back to following the pane. A backdrop and the sampling toggle write the preferences. The
/// pin, which the following viewer alone shows, asks to hold the tab on the preview.
#[test]
fn each_control_sets_what_it_says() {
    let mut f = ViewerFixture::new(UVec2::new(800, 600), USize2::new(512, 256));
    let mut viewer = f.viewer();
    f.frame(&mut viewer);
    f.frame(&mut viewer);

    f.click(&mut viewer, "100");
    assert_eq!(
        viewer.view,
        Some(Viewport {
            pan: Vec2::new(144.0, 172.0),
            zoom: 1.0,
        })
    );
    f.click(&mut viewer, "fit");
    assert_eq!(viewer.view, None);

    let mut expected = ViewerPreferences::default();
    assert_eq!(expected.bg, ViewerBg::Theme, "premise");
    for (label, bg) in [
        ("Black", ViewerBg::Black),
        ("White", ViewerBg::White),
        ("Checkerboard", ViewerBg::Checker),
        ("Canvas", ViewerBg::Theme),
    ] {
        f.click(&mut viewer, "backdrop");
        f.frame(&mut viewer);
        f.frame(&mut viewer);
        let rows = f.h.widgets(Some(label));
        let row = rows.iter().find(|row| row.text == label);
        f.h.click(row.expect("the menu lists each").id);
        f.frame(&mut viewer);
        f.frame(&mut viewer);
        expected.bg = bg;
        assert_eq!(f.inputs.scene.preferences.viewer, expected, "{label}");
    }
    for mag_filter in [ImageFilter::Linear, ImageFilter::Nearest] {
        f.click(&mut viewer, "filter");
        expected.mag_filter = mag_filter;
        assert_eq!(f.inputs.scene.preferences.viewer, expected);
    }

    f.click(&mut viewer, "pin");
    let held = TabRef::Viewer(ViewTarget::Node(f.inputs.node));
    assert_eq!(f.pinned.take(), Some(held));
}

/// 100 % is one source pixel a display pixel, whatever texture shows the source: at a scale of 1, a
/// 200 × 100 source draws 200 × 100.
#[test]
fn a_source_draws_at_its_own_size() {
    let h = test_internals::mono_harness(UVec2::new(800, 600));
    let drawn = logical_size(UVec2::new(200, 100), h.window());
    assert_eq!(drawn, Vec2::new(200.0, 100.0));
}

/// The stretch toggle sets the shown preview's Display, one graph edit on the node's graph: Auto
/// from Linear, and Linear from Auto; in a graph that takes no edit it asks for none. A Display
/// wired from the compound's input is set at the instance, whatever the compound takes. For a node
/// with no Display it asks for the viewers' own stretch, and edits no graph.
#[test]
fn the_stretch_toggle_sets_the_previews_display() {
    use crate::core::edit::document_request::DocumentRequest;
    use crate::core::edit::graph_intent::GraphIntent;

    let mut f = ViewerFixture::empty(UVec2::new(800, 600));
    let preview = f.inputs.node;
    let func = preview_func::func();
    let locked = CompoundId::from_u128(1);
    let interface = Interface::new(Ports {
        inputs: vec![Numbered::new(
            PortId::new(7),
            InputDecl::optional("Display", DisplayStretch::DATA_TYPE),
        )],
        outputs: vec![],
    });
    let mut compound = Compound::new("Locked", interface);
    let inner = compound.graph.add_func_node(&func);
    let wired = compound.graph.add_func_node(&func);
    let passed = PortId::new(7);
    let inputs_node = compound.graph.inputs_node();
    compound.graph.set_input_binding(
        InputPort::new(wired, preview_func::DISPLAY_PORT),
        Binding::wire(inputs_node, passed),
    );
    let document = f.inputs.scene.open.document_mut();
    internals::insert_compound(document, locked, compound);
    let instance = internals::add_instance(document, locked);
    let side = document.sides.get_mut(&locked).expect("it was inserted");
    side.marks.locked = true;
    let held = ProgramId::of(InstancePath::MAIN.child(instance), inner);
    let wired = ProgramId::of(InstancePath::MAIN.child(instance), wired);
    // An instance is a node with no Display.
    let plain = ProgramId::from(instance);
    for node in [preview, held, wired, plain] {
        f.inputs.publish(&f.h, node, USize2::new(64, 32));
    }

    let toggle = |f: &mut ViewerFixture, node: ProgramId| {
        let mut viewer = ImageViewer::new(ViewTarget::Active, node);
        f.frame(&mut viewer);
        f.frame(&mut viewer);
        f.click(&mut viewer, "stretch");
        f.out.drain().collect::<Vec<_>>()
    };
    let display = |node: ProgramId| InputPort::new(node.node_id(), preview_func::DISPLAY_PORT);
    for (from, to) in [
        (DisplayStretch::Linear, DisplayStretch::Auto),
        (DisplayStretch::Auto, DisplayStretch::Linear),
    ] {
        let document = f.inputs.scene.open.document_mut();
        let holds = Binding::Const(from.to_const());
        let graphs = &mut document.graphs;
        for input in [display(preview), InputPort::new(instance, passed)] {
            graphs.main_mut().set_input_binding(input, holds.clone());
        }
        let body = graphs.graph_mut(GraphId::Compound(locked));
        body.set_input_binding(display(held), holds);
        document.navigate(Navigation::StretchView {
            program_id: plain,
            stretch: from,
        });

        for (node, holder) in [
            (preview, display(preview)),
            (wired, InputPort::new(instance, passed)),
        ] {
            let requests = toggle(&mut f, node);
            let [
                DocumentRequest::Graph {
                    graph: GraphId::Main,
                    intent: GraphIntent::SetInput { input, to: binding },
                    ..
                },
            ] = requests.as_slice()
            else {
                panic!("{from:?}: one input set of the main graph, not {requests:?}");
            };
            assert_eq!(*input, holder);
            assert_eq!(*binding, Some(Binding::Const(to.to_const())));
        }
        let refused = toggle(&mut f, held);
        assert!(refused.is_empty(), "read-only: {refused:?}");
        let requests = toggle(&mut f, plain);
        assert!(
            matches!(
                requests[..],
                [DocumentRequest::Navigate(Navigation::StretchView { program_id, stretch })]
                    if program_id == plain && stretch == to
            ),
            "{from:?}: {requests:?}"
        );
    }
}
