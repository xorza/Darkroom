use std::collections::BTreeMap;

use glam::Vec2;
use scenarium::{InputPort, NodeId, OutputPort, PortId};

use crate::core::document::graph_view::GraphView;
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::gui::pane::graph_ui::scene::tie_layout::{TieLayout, WireSpan, strand_dir};

/// A data wire of its own, from a fresh node to another.
fn wire() -> WireKey {
    WireKey::Data(DataWire {
        output: OutputPort::new(NodeId::unique(), PortId::new(1)),
        input: InputPort::new(NodeId::unique(), PortId::new(1)),
    })
}

/// A view with one tie at `center`, turned by `angle`, through which each of `wires` runs, and
/// the layout of it with each wire's ends at its span.
fn tied(center: Vec2, angle: TieAngle, wires: &[(WireKey, WireSpan)]) -> TieLayout {
    let tie = TieId::unique();
    let mut view = GraphView::default();
    view.ties.insert(tie, Tie { pos: center, angle });
    for &(wire, _) in wires {
        view.routes.insert(wire, Route::new([tie]));
    }
    let spans: BTreeMap<WireKey, WireSpan> = wires.iter().copied().collect();
    let mut layout = TieLayout::default();
    layout.rebuild(&view, |wire| spans.get(&wire).copied());
    layout
}

fn span(start: (f32, f32), end: (f32, f32)) -> WireSpan {
    WireSpan {
        start: Vec2::from(start),
        end: Vec2::from(end),
    }
}

/// The slot of `wire` in its one tie: where its first piece ends.
fn slot(layout: &TieLayout, wire: WireKey) -> Vec2 {
    layout.pieces(wire).unwrap()[0].p3
}

/// The playground's mini scene: outputs at x 200 and y 83, 105, 213, 303, inputs at x 460 and
/// y 243, 83, 265, 105, and a tie at (330, 175). The chords `(260, 160)`, `(260, -22)`,
/// `(260, 52)` and `(260, -198)` run at 31.6°, -4.8°, 11.3° and -37.3°. At twice the angle their unit
/// vectors sum to about `(2.625, 0.144)`, at 3.1°, so the strands run at 1.6° and the axis nearly
/// along `+y`. Every chord's midpoint lies on `x = 330`, so along the axis it is about its `y` less
/// 175: m1 `163 - 175 = -12`, m2 `94 - 175 = -81`, m3 `239 - 175 = 64`,
/// m4 `204 - 175 = 29`. That orders the band m2, m1, m4, m3, at `-13.5`, `-4.5`, `4.5` and
/// `13.5` along the axis: `(rank - 1.5) · 9`.
#[test]
fn the_barycenters_order_a_band() {
    let [m1, m2, m3, m4] = [wire(), wire(), wire(), wire()];
    let layout = tied(
        Vec2::new(330.0, 175.0),
        TieAngle::Auto,
        &[
            (m1, span((200.0, 83.0), (460.0, 243.0))),
            (m2, span((200.0, 105.0), (460.0, 83.0))),
            (m3, span((200.0, 213.0), (460.0, 265.0))),
            (m4, span((200.0, 303.0), (460.0, 105.0))),
        ],
    );
    let band = &layout.bands()[0];
    assert_eq!(band.strand_count(), 4);
    assert!(
        band.dir.abs_diff_eq(Vec2::new(0.9996, 0.0276), 1e-4),
        "{band:?}"
    );
    for (wire, along) in [(m2, -13.5), (m1, -4.5), (m4, 4.5), (m3, 13.5)] {
        assert_eq!(slot(&layout, wire), band.center + band.axis * along);
    }
}

/// Two strands mirrored about the band's line, chords `(200, 100)` and `(200, -100)`, normalise
/// to `(x, y)` and `(x, -y)`, whose sum `(2x, 0)` normalises to exactly `(1, 0)`.
#[test]
fn mirrored_strands_run_the_band_square_to_them() {
    let layout = tied(
        Vec2::new(100.0, 0.0),
        TieAngle::Auto,
        &[
            (wire(), span((0.0, -50.0), (200.0, 50.0))),
            (wire(), span((0.0, 50.0), (200.0, -50.0))),
        ],
    );
    let band = &layout.bands()[0];
    assert_eq!((band.dir, band.axis), (Vec2::X, Vec2::Y));
}

/// A band pinned to 90° stands along `+y`, so its strands run along `+x`: `(sin 90°, -cos 90°)`.
/// 90° in radians is no `f32`, so its cosine misses zero by `4.4e-8`, under the `1e-7` this
/// allows.
#[test]
fn a_band_pinned_to_ninety_degrees_runs_its_strands_along_x() {
    let layout = tied(
        Vec2::ZERO,
        TieAngle::Pinned(90.0),
        &[(wire(), span((-100.0, -80.0), (100.0, 40.0)))],
    );
    let band = &layout.bands()[0];
    assert!(band.dir.abs_diff_eq(Vec2::X, 1e-7), "{band:?}");
    assert!(band.axis.abs_diff_eq(Vec2::Y, 1e-7), "{band:?}");
}

/// Three level strands at y -10, 0 and 10 through a tie at the origin run along `x`, so the axis
/// is `+y` and the slots sit `(rank - 1) · 9` along it: -9, 0 and +9.
#[test]
fn three_strands_sit_nine_apart_about_the_center() {
    let [low, mid, high] = [wire(), wire(), wire()];
    let layout = tied(
        Vec2::ZERO,
        TieAngle::Auto,
        &[
            (high, span((-100.0, 10.0), (100.0, 10.0))),
            (low, span((-100.0, -10.0), (100.0, -10.0))),
            (mid, span((-100.0, 0.0), (100.0, 0.0))),
        ],
    );
    for (wire, y) in [(low, -9.0), (mid, 0.0), (high, 9.0)] {
        assert_eq!(slot(&layout, wire), Vec2::new(0.0, y));
    }
}

/// A tied wire is G1 at its slot: both pieces run there along the strand direction, `(1, 0)` for
/// a level wire. Each handle is `0.4` of its piece's chord within `[24, 140]`: the first piece's
/// chord from `(-100, 0)` to the slot `(0, 0)` is 100, so its handle is 40, and the second's,
/// 400 long, is held to 140.
#[test]
fn a_tied_wire_keeps_its_tangent_through_the_slot() {
    let level = wire();
    let layout = tied(
        Vec2::ZERO,
        TieAngle::Auto,
        &[(level, span((-100.0, 0.0), (400.0, 0.0)))],
    );
    let [into, out_of] = layout.pieces(level).unwrap() else {
        panic!("one tie makes two pieces");
    };
    assert_eq!(into.p3, out_of.p0);
    assert_eq!(into.p2, into.p3 - Vec2::new(40.0, 0.0));
    assert_eq!(out_of.p1, out_of.p0 + Vec2::new(140.0, 0.0));
    assert_eq!(
        into.p1,
        into.p0 + Vec2::new(40.0, 0.0),
        "the port end leaves along +x"
    );
    assert!(
        layout.pieces(wire()).is_none(),
        "an untied wire has no pieces"
    );
}

/// A tied event wire runs as a tied data wire over the same span does, its last piece meeting
/// its trigger level from the left, along `+x`, as an untied wire meets it.
#[test]
fn a_tied_event_wire_meets_its_trigger_as_a_data_wire_does() {
    use scenarium::{EventPort, Subscription};

    let event = WireKey::Event(Subscription::new(
        EventPort::new(NodeId::unique(), PortId::new(1)),
        NodeId::unique(),
    ));
    let data = wire();
    let (start, end) = ((-100.0, 0.0), (100.0, 80.0));
    let last = |key| {
        let layout = tied(Vec2::ZERO, TieAngle::Auto, &[(key, span(start, end))]);
        let [_, last] = layout.pieces(key).unwrap() else {
            panic!("one tie makes two pieces");
        };
        [last.p0, last.p1, last.p2, last.p3]
    };
    let [_, _, p2, p3] = last(event);
    assert_eq!(last(event), last(data));
    assert_eq!(p3, Vec2::from(end));
    assert_eq!(p3.y, p2.y, "the arriving handle is level");
    assert!(p2.x < p3.x, "and comes from the left: {p2} to {p3}");
}

/// Two wires through a chain of ties keep one strand order in every band, so they never cross:
/// level ones, two that fan out from one point and two that fan in to one, through two to five
/// upright bands 100 apart, whichever wire's key sorts first and whichever way the ties' ids run
/// along the chain. Each band puts the upper wire at −4.5 and the lower at +4.5.
#[test]
fn chained_ties_keep_one_strand_order() {
    let mut keys = [wire(), wire()];
    keys.sort_unstable();
    let [first, second] = keys;
    let runs = [
        ("level", (-50.0, -50.0), (50.0, 50.0)),
        ("fan out", (0.0, -50.0), (0.0, 50.0)),
        ("fan in", (-50.0, 0.0), (50.0, 0.0)),
    ];
    for (name, upper_run, lower_run) in runs {
        for count in 2..=5_usize {
            for (upper, lower) in [(first, second), (second, first)] {
                for backward in [false, true] {
                    let mut ties: Vec<TieId> = (1..=count as u128).map(TieId::from_u128).collect();
                    if backward {
                        ties.reverse();
                    }
                    let mut view = GraphView::default();
                    for (idx, &tie) in ties.iter().enumerate() {
                        let placed = Tie {
                            pos: Vec2::new(100.0 * idx as f32, 0.0),
                            angle: TieAngle::Pinned(90.0),
                        };
                        view.ties.insert(tie, placed);
                    }
                    let end = 100.0 * count as f32;
                    let spans = BTreeMap::from(
                        [(upper, upper_run), (lower, lower_run)]
                            .map(|(wire, (from, to))| (wire, span((-100.0, from), (end, to)))),
                    );
                    for &wire in spans.keys() {
                        view.routes.insert(wire, Route::new(ties.iter().copied()));
                    }
                    let mut layout = TieLayout::default();
                    layout.rebuild(&view, |wire| spans.get(&wire).copied());
                    for step in 0..count {
                        let y = |wire| layout.pieces(wire).unwrap()[step].p3.y;
                        assert_eq!(
                            [y(upper), y(lower)],
                            [-4.5, 4.5],
                            "{name}, tie {step} of {count}, ids backward: {backward}"
                        );
                    }
                }
            }
        }
    }
}

/// Strands that run opposite ways through a band agree on its axis: chords (200, 0) and (−200, 10)
/// turn it as (200, 0) and (200, −10) do. It points as most of them run, and rightward where as
/// many run each way; two at right angles have no mean axis, so the band stands as over level
/// strands. The order of the runs changes no more than the last digits of their sum.
#[test]
fn the_strands_mean_axis_holds_whichever_way_they_run() {
    let dir = |runs: &[(f32, f32)]| strand_dir(runs.iter().map(|&run| Vec2::from(run)));
    let bisector = dir(&[(200.0, 0.0), (200.0, -10.0)]);
    assert_eq!(dir(&[(200.0, 0.0), (-200.0, 10.0)]), bisector);
    // Half the angle of (200, −10): its unit vector and (1, 0) summed, and normalized.
    let half = (Vec2::new(200.0, -10.0).normalize() + Vec2::X).normalize();
    assert!(bisector.abs_diff_eq(half, 1e-6), "{bisector} for {half}");

    assert_eq!(dir(&[(-200.0, 10.0), (-200.0, -10.0)]), Vec2::NEG_X);
    assert_eq!(dir(&[(0.0, -50.0)]), Vec2::NEG_Y);
    assert_eq!(dir(&[(0.0, 80.0), (0.0, 50.0)]), Vec2::Y);
    for none in [
        &[][..],
        &[(0.0, 0.0)],
        &[(100.0, 0.0), (0.0, 50.0)],
        &[(30.0, 10.0), (-10.0, 30.0)],
    ] {
        assert_eq!(dir(none), Vec2::X, "{none:?}");
    }

    let [a, b, c] = [(200.0, 0.0), (-200.0, 10.0), (-100.0, -50.0)];
    let want = dir(&[a, b, c]);
    assert!(want.x < 0.0, "two of three run leftward");
    for order in [[a, c, b], [b, a, c], [b, c, a], [c, a, b], [c, b, a]] {
        assert!(dir(&order).abs_diff_eq(want, 1e-6), "{order:?}");
    }
}
