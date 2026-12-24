use super::*;
use common::USize2;
use palantir::ColorScheme;
use std::cell::Cell;
use std::sync::Arc;

use imaginarium::{Channels, ColorFormat};
use lens::Choice;
use palantir::internals::{headless_test_gpu, isolated_headless_test_gpu};
use palantir::{Harness, OffscreenHost, PointerButton};
use scenarium::{Binding, GraphId, InputPort, NodeId};

use crate::core::document::internals::DocumentFixture;
use crate::core::preview_sink;
use crate::core::wake;
use crate::gui::state::preview_store;

/// A new device holds none of the old one's textures, and the next draw fills the same handle
/// again.
#[test]
fn a_checker_tile_fills_again_on_a_new_device() {
    let theme = Theme::new(ColorScheme::Dark);
    let first = isolated_headless_test_gpu();
    let mut host = OffscreenHost::builder(first.handles()).build();
    let mut viewer = ImageViewer::new(ViewTarget::Active, viewer_node());
    let tile = viewer.checker_tile(host.ui(), &theme);
    assert!(tile.is_resident());

    let device = headless_test_gpu();
    host.recover(device.handles());
    assert!(!tile.is_resident());

    assert!(viewer.checker_tile(host.ui(), &theme).is_resident());
    assert!(tile.is_resident());
}

/// The header line: the fixed head, then the conditional clauses (the capped-texture note,
/// the still-converting note and the zoom readout, with two significant digits under 10 %),
/// rendered in every combination to check their order.
#[test]
fn header_readout_adds_its_conditional_clauses_only_when_they_apply() {
    let h = Harness::builder(UVec2::ONE).mono().build();
    let handle = h
        .ui()
        .load_image(&glyph::checker_image(&Theme::new(ColorScheme::Dark)))
        .expect("a 2x2 checker fits every supported GPU");
    // The texture is the 2×2 checker throughout; `native_size` against
    // `texels` is what says whether the view is capped below its source.
    let shown = |native_size| DrawableImage {
        handle: handle.clone(),
        texels: UVec2::new(2, 2),
        native_size,
        native_format: ColorFormat::RGBA_U8,
    };
    let line = |view: &FullView, zoom| {
        HeaderReadout {
            title: "img",
            shown: view,
            zoom,
        }
        .to_string()
    };

    let full = FullView::Ready(shown(UVec2::new(2, 2)));
    assert_eq!(line(&full, None), "img · 2 × 2 · RGBA u8");
    assert_eq!(line(&full, Some(1.25)), "img · 2 × 2 · RGBA u8 · 125%");
    // Under 10 % two significant digits, so a fit far below the range reads as what it is.
    for (zoom, percent) in [
        (0.1, "10%"),
        (0.05, "5.0%"),
        (0.004, "0.40%"),
        (0.000_4, "0.040%"),
    ] {
        assert_eq!(
            line(&full, Some(zoom)),
            format!("img · 2 × 2 · RGBA u8 · {percent}"),
            "{zoom}"
        );
    }

    // The pixel under the pointer reads its position, then its samples as stored.
    let probe = Probe {
        pos: USizeVec2::new(3, 1),
        sample: PixelSample::U8(Channels::Rgba([1, 2, 3, 255])),
    };
    assert_eq!(probe.to_string(), "x 3 y 1 · 1 2 3 255");

    let capped = FullView::Ready(shown(UVec2::new(8192, 4096)));
    assert_eq!(
        line(&capped, None),
        "img · 8192 × 4096 · RGBA u8 · downscaled view"
    );
    assert_eq!(
        line(&capped, Some(0.5)),
        "img · 8192 × 4096 · RGBA u8 · downscaled view · 50%"
    );

    let converting = FullView::Converting(shown(UVec2::new(8192, 4096)));
    assert_eq!(
        line(&converting, Some(0.5)),
        "img · 8192 × 4096 · RGBA u8 · downscaled view · preparing full resolution · 50%"
    );
}

/// A main-graph preview `node`'s Display at its default.
fn linear(node: ProgramId) -> PreviewDisplay {
    PreviewDisplay {
        node: NodeAddr::new(GraphId::Main, node.node_id()),
        stretch: DisplayStretch::Linear,
    }
}

fn viewer_node() -> ProgramId {
    ProgramId::from(NodeId::from_u128(1))
}

#[test]
fn sync_source_refits_only_for_size_changes_or_removal() {
    let mut viewer = ImageViewer::new(ViewTarget::Active, viewer_node());
    viewer.view = Some(Viewport {
        pan: Vec2::ZERO,
        zoom: 3.0,
    });
    viewer.sync_source(Some(UVec2::new(2, 2)));
    assert!(
        viewer.view.is_none(),
        "first image establishes fresh framing"
    );

    viewer.view = Some(Viewport {
        pan: Vec2::new(4.0, 5.0),
        zoom: 2.0,
    });
    viewer.sync_source(Some(UVec2::new(2, 2)));
    assert_eq!(
        viewer.view,
        Some(Viewport {
            pan: Vec2::new(4.0, 5.0),
            zoom: 2.0,
        }),
        "same-size revisions preserve inspection framing"
    );

    viewer.sync_source(Some(UVec2::new(3, 1)));
    assert!(viewer.view.is_none(), "dimension changes refit");
    viewer.view = Some(Viewport {
        pan: Vec2::ZERO,
        zoom: 4.0,
    });
    viewer.sync_source(None);
    assert!(viewer.view.is_none(), "removing the source clears framing");
}

/// Each way a store entry yields no texture carries its own reason, and the absent entry
/// carries none: it draws a hint, so it must stay distinguishable from a real failure. The
/// hint says why from the node's last run, each case its own line.
#[test]
fn resolve_separates_no_entry_from_a_reason_there_is_no_image() {
    let h = Harness::builder(UVec2::ONE).mono().build();

    let nothing = ShownSource::resolve(None, h.ui());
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
        (ExecStatus::MissingInputs(vec![0]), MISSING_INPUT_HINT),
        (ExecStatus::Skipped, STOPPED_BEFORE_HINT),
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
    let resolved = ShownSource::resolve(Some(&errored), h.ui());
    assert!(resolved.image().is_none());
    assert_eq!(
        resolved.hint(&ExecStatus::None).unwrap().to_string(),
        "image is 8589934592x1, past the longest texture edge"
    );

    // A good non-image value is not a failure, and reads as one thing a
    // viewer can't show rather than as that value's own formatting.
    let text = StoredContent::Text("7".to_owned());
    let resolved = ShownSource::resolve(Some(&text), h.ui());
    assert!(resolved.image().is_none());
    assert_eq!(
        resolved.hint(&ExecStatus::None).unwrap().to_string(),
        "value is not an image"
    );
}

/// The frame that first draws a viewer frames it in one pass against the pane it was handed, at the
/// full texture's size, with the thumbnail standing in; the framing doesn't move when the full
/// texture lands later.
///
/// The pane is a parameter because a viewer cannot measure itself: its own widget is at most one
/// pass old, and a tab switch destroys it, so the dock measures the content area instead.
#[test]
fn the_frame_that_first_draws_a_viewer_frames_it_at_the_full_size() {
    let mut h = Harness::builder(UVec2::ONE).mono().build();
    let mut fixture = DocumentFixture::default();
    let node = ProgramId::from(fixture.add(&preview_sink::func(Arc::default())));
    let mut store = PreviewStore::new(wake::internals::noop());
    // 512×256: a 256×128 thumbnail, and a deviceless harness caps the full
    // texture at nothing, so it keeps the source's own size.
    store.publish(
        node,
        preview_store::internals::image_value(USize2::new(512, 256), ColorFormat::RGB_U8),
        DisplayStretch::Linear,
    );
    store.settle(h.ui());

    let theme = Theme::new(ColorScheme::Dark);
    let mut preferences = ViewerPreferences::default();
    let mut viewer = ImageViewer::new(ViewTarget::Active, node);
    let pane = Some(Vec2::new(800.0, 600.0));
    // The record closure runs once per pass, so counting it says the frame settled in one;
    // `FrameReport` doesn't name the pass structure.
    let passes = Cell::new(0u32);
    let mut frame = |h: &mut Harness, viewer: &mut ImageViewer, store: &PreviewStore| {
        h.frame(|ui| {
            passes.set(passes.get() + 1);
            let view = ViewerPane {
                theme: &theme,
                title: "img",
                previews: store,
                status: &ExecStatus::None,
                size: pane,
                pinnable: false,
                display: linear(node),
            };
            viewer.show(
                ui,
                view,
                ViewerWrites {
                    preferences: &mut preferences,
                    out: &mut Requests::default(),
                },
            );
        })
    };
    let first = frame(&mut h, &mut viewer, &store);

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
        passes.get(),
        1,
        "and needs no second pass to settle its framing"
    );

    let framing = Viewport {
        pan: Vec2::new(10.0, 20.0),
        zoom: 2.0,
    };
    viewer.view = Some(framing);
    store.settle(h.ui());
    frame(&mut h, &mut viewer, &store);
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
    // A surface the pane's size, which the pane fills as its tab's content does.
    let mut h = Harness::builder(UVec2::new(800, 600)).mono().build();
    let mut fixture = DocumentFixture::default();
    let node = ProgramId::from(fixture.add(&preview_sink::func(Arc::default())));
    let mut store = PreviewStore::new(wake::internals::noop());
    store.publish(
        node,
        preview_store::internals::image_value(USize2::new(512, 256), ColorFormat::RGB_U8),
        DisplayStretch::Linear,
    );
    store.settle(h.ui());
    let theme = Theme::new(ColorScheme::Dark);
    let mut preferences = ViewerPreferences::default();
    let mut viewer = ImageViewer::new(ViewTarget::Active, node);
    let mut frame = |h: &mut Harness, viewer: &mut ImageViewer| {
        h.frame(|ui| {
            let view = ViewerPane {
                theme: &theme,
                title: "img",
                previews: &store,
                status: &ExecStatus::None,
                size: Some(Vec2::new(800.0, 600.0)),
                pinnable: false,
                display: linear(node),
            };
            viewer.show(
                ui,
                view,
                ViewerWrites {
                    preferences: &mut preferences,
                    out: &mut Requests::default(),
                },
            );
        });
    };
    frame(&mut h, &mut viewer);
    frame(&mut h, &mut viewer);
    assert_eq!(viewer.view, None, "at fit, no framing of its own");
    // The readout pill stands as tall as the control pill beside it: an 18 px icon in a 30 px
    // chip, and 4 px of the pill's padding above and below, 38.
    let controls = toolbar::controls_wid(ViewTarget::Active, "pill_framing");
    let [header, pill] =
        [header_wid(ViewTarget::Active), controls].map(|wid| h.rect(wid).expect("recorded"));
    assert_eq!(header.size.h, 38.0);
    assert_eq!((header.min.y, header.size.h), (pill.min.y, pill.size.h));

    let grab = h
        .rect(pane_wid(ViewTarget::Active))
        .expect("the widget shows")
        .center();
    // The pane's center is over the source's center pixel, (400 − 0) / 800 · 512 = 256 and
    // (300 − 100) / 400 · 256 = 128, which the zeroed source holds as 0 in each channel.
    h.hover(grab);
    frame(&mut h, &mut viewer);
    let mut probe = None;
    h.frame(|ui| {
        let pane = ViewerPane {
            theme: &theme,
            title: "img",
            previews: &store,
            status: &ExecStatus::None,
            size: Some(Vec2::new(800.0, 600.0)),
            pinnable: false,
            display: linear(node),
        };
        let source = ShownSource::resolve(store.get(node), ui);
        let view = source.image().expect("an image is stored");
        let framing = viewer
            .effective_view(ui, view.image(), pane.size)
            .expect("a pane to fit in");
        probe = viewer.probe(ui, Shown { pane, view }, framing);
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
    frame(&mut h, &mut viewer);
    frame(&mut h, &mut viewer);
    assert!(
        h.rect(probe_wid(ViewTarget::Active)).is_some(),
        "the probe's pill shows"
    );

    h.press(grab, PointerButton::Left);
    frame(&mut h, &mut viewer);
    h.drag_to(grab + Vec2::new(30.0, -20.0));
    frame(&mut h, &mut viewer);
    assert_eq!(
        viewer.view,
        Some(Viewport {
            pan: Vec2::new(30.0, 80.0),
            zoom: 1.5625,
        })
    );
    h.release(PointerButton::Left);
    frame(&mut h, &mut viewer);

    h.advance_past_double_click();
    for _ in 0..2 {
        h.click(grab);
        frame(&mut h, &mut viewer);
    }
    assert_eq!(viewer.view, None, "fitting again");
}

/// The following viewer and one pinned on the preview it follows stand side by side: no widget id
/// is shared, and a drag over one moves it alone. The 512 × 256 image fits the 400 × 600 pane at
/// 400 / 512 = 0.78125, 400 × 200 at pan (0, (600 − 200) / 2) = (0, 200).
#[test]
fn two_viewers_of_one_preview_move_apart() {
    let mut h = Harness::builder(UVec2::new(800, 600)).mono().build();
    let mut fixture = DocumentFixture::default();
    let node = ProgramId::from(fixture.add(&preview_sink::func(Arc::default())));
    let mut store = PreviewStore::new(wake::internals::noop());
    store.publish(
        node,
        preview_store::internals::image_value(USize2::new(512, 256), ColorFormat::RGB_U8),
        DisplayStretch::Linear,
    );
    store.settle(h.ui());
    let theme = Theme::new(ColorScheme::Dark);
    let targets = [ViewTarget::Active, ViewTarget::Node(node)];
    let mut viewers = targets.map(|target| ImageViewer::new(target, node));
    let frame = |h: &mut Harness, viewers: &mut [ImageViewer; 2]| {
        h.frame(|ui| {
            Panel::hstack()
                .id_salt("split")
                .size(SizeSpec::FILL)
                .show(ui, |ui| {
                    for (idx, viewer) in viewers.iter_mut().enumerate() {
                        let pane = ViewerPane {
                            theme: &theme,
                            title: "img",
                            previews: &store,
                            status: &ExecStatus::None,
                            size: Some(Vec2::new(400.0, 600.0)),
                            pinnable: false,
                            display: linear(node),
                        };
                        let writes = ViewerWrites {
                            preferences: &mut ViewerPreferences::default(),
                            out: &mut Requests::default(),
                        };
                        Panel::zstack()
                            .id_salt(idx)
                            .size(SizeSpec::FILL)
                            .show(ui, |ui| viewer.show(ui, pane, writes));
                    }
                });
        });
        assert_eq!(h.ui().explicit_id_collision_count(), 0);
    };
    frame(&mut h, &mut viewers);
    frame(&mut h, &mut viewers);

    let grab = h
        .rect(pane_wid(targets[0]))
        .expect("the pane shows")
        .center();
    h.press(grab, PointerButton::Middle);
    frame(&mut h, &mut viewers);
    h.drag_to(grab + Vec2::new(30.0, -20.0));
    frame(&mut h, &mut viewers);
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

/// An empty viewer in a pane narrower than its hint's margins draws the frame, its hint cut to
/// nothing.
#[test]
fn an_empty_viewer_draws_in_a_pane_narrower_than_its_margins() {
    let mut h = Harness::builder(UVec2::new(20, 200)).mono().build();
    let theme = Theme::new(ColorScheme::Dark);
    assert!(2.0 * theme.space.lg > 20.0, "premise");
    let node = viewer_node();
    let store = PreviewStore::new(wake::internals::noop());
    let mut viewer = ImageViewer::new(ViewTarget::Active, node);
    h.frame(|ui| {
        let pane = ViewerPane {
            theme: &theme,
            title: "img",
            previews: &store,
            status: &ExecStatus::None,
            size: Some(Vec2::new(20.0, 200.0)),
            pinnable: false,
            display: linear(node),
        };
        let writes = ViewerWrites {
            preferences: &mut ViewerPreferences::default(),
            out: &mut Requests::default(),
        };
        viewer.show(ui, pane, writes);
    });
    assert!(h.rect(pane_wid(ViewTarget::Active)).is_some());
}

/// The stretch toggle sets the shown preview's Display, one graph edit on the node's graph: Auto
/// from Linear, and Linear from Auto, the chip on while the preview shows through Auto.
#[test]
fn the_stretch_toggle_sets_the_previews_display() {
    use crate::core::edit::document_request::DocumentRequest;
    use crate::core::edit::graph_intent::GraphIntent;

    let mut h = Harness::builder(UVec2::new(800, 600)).mono().build();
    let mut fixture = DocumentFixture::default();
    let node = ProgramId::from(fixture.add(&preview_sink::func(Arc::default())));
    let mut store = PreviewStore::new(wake::internals::noop());
    store.publish(
        node,
        preview_store::internals::image_value(USize2::new(64, 32), ColorFormat::RGB_U8),
        DisplayStretch::Linear,
    );
    store.settle(h.ui());
    let theme = Theme::new(ColorScheme::Dark);
    let mut preferences = ViewerPreferences::default();
    let mut viewer = ImageViewer::new(ViewTarget::Active, node);
    let mut toggle = |h: &mut Harness, stretch: DisplayStretch| {
        let mut out = Requests::default();
        let mut frame = |h: &mut Harness, out: &mut Requests| {
            h.frame(|ui| {
                let pane = ViewerPane {
                    theme: &theme,
                    title: "img",
                    previews: &store,
                    status: &ExecStatus::None,
                    size: Some(Vec2::new(800.0, 600.0)),
                    pinnable: false,
                    display: PreviewDisplay {
                        node: NodeAddr::new(GraphId::Main, node.node_id()),
                        stretch,
                    },
                };
                viewer.show(
                    ui,
                    pane,
                    ViewerWrites {
                        preferences: &mut preferences,
                        out,
                    },
                );
            });
        };
        frame(h, &mut Requests::default());
        frame(h, &mut Requests::default());
        h.click(toolbar::controls_wid(ViewTarget::Active, "stretch"));
        frame(h, &mut out);
        out.document().drain().collect::<Vec<_>>()
    };
    for (from, to) in [
        (DisplayStretch::Linear, DisplayStretch::Auto),
        (DisplayStretch::Auto, DisplayStretch::Linear),
    ] {
        let requests = toggle(&mut h, from);
        let [DocumentRequest::Graph { graph, intent, .. }] = requests.as_slice() else {
            panic!("{from:?}: one graph edit, not {requests:?}");
        };
        assert_eq!(*graph, GraphId::Main);
        let GraphIntent::SetInput { input, to: binding } = intent else {
            panic!("{from:?}: an input set, not {intent:?}");
        };
        assert_eq!(
            *input,
            InputPort::new(node.node_id(), preview_sink::DISPLAY_PORT)
        );
        assert_eq!(*binding, Some(Binding::Const(to.to_const())));
    }
}
