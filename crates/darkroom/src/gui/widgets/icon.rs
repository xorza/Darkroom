//! [`Icon`]: every glyph a node, a toolbar and the image viewer draw, as one set.

use std::f32::consts::{FRAC_1_SQRT_2, PI, SQRT_2};

use common::{Libm, LibmVec2};
use glam::Vec2;
use palantir::widget::Recorder;
use palantir::{Border, LineCap, LineJoin, Rect, RgbaF32, Shape, Size, Stroke, TextStyle};

use crate::gui::theme::icon_scale::{CROSS_SPAN, GRID, STROKE};
use crate::gui::widgets::support;

/// One glyph of the editor's icon set: stroke artwork on a 24-unit grid, one stroke width, round
/// caps and joins, painted in one ink. Refused: letters as icons (`R`, `D`, `i`), and font glyphs
/// (`■`, `~`, `↻`), which sit on a font's baseline and weight rather than on the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    /// Run: a play triangle.
    Run,
    /// Run on events: a bar before a play triangle.
    RunEvents,
    /// Run on change: a play triangle inside a clockwise arrow (Lucide `rotate-cw`), a run that
    /// comes round again.
    RunOnChange,
    /// Make a copy of its own: two offset sheets (Lucide `copy`).
    MakeUnique,
    /// Take the library's version: an arrow down into a tray (Lucide `download`).
    Update,
    /// Write into the library: an arrow up out of a tray (Lucide `upload`).
    Publish,
    /// Inspect: an `i` in a circle.
    Inspect,
    /// Show in the viewer: an eye (Lucide `eye`).
    View,
    /// The node's output cache: three stacked disks.
    Cache,
    /// Disable a sink: a power symbol.
    Disable,
    /// A sink, which runs for its effect: an arrow into a bar, where the flow ends (Lucide
    /// `arrow-right-to-line`).
    Sink,
    /// Impure, recomputed every run: a lightning bolt.
    Impure,
    /// Fit the image to the view: four corner brackets.
    Fit,
    /// Give a pane the window: two arrows out to opposite corners (Lucide `maximize-2`).
    Expand,
    /// Give the window back: two arrows in from opposite corners (Lucide `minimize-2`).
    Shrink,
    /// Open a picture: a sun over a hill, in its frame (Lucide `image`).
    Picture,
    /// Open a project: a folder with its tab (Lucide `folder`).
    Folder,
    /// Nearest sampling: a 2 × 2 grid of squares.
    Pixels,
    /// A display stretch: a tone curve rising steeply from black and easing into white, in its
    /// axes.
    Stretch,
    /// Done: a check mark.
    Check,
    /// Failed: a cross.
    Cross,
    /// Add one: a plus.
    Plus,
    /// A place earlier: a chevron up (Lucide `chevron-up`).
    Up,
    /// A place later: a chevron down (Lucide `chevron-down`).
    Down,
    /// Delete: a bin with its lid (Lucide `trash`).
    Bin,
    /// Keep in place: a push pin.
    Pin,
    /// A compound, a graph held as one node: two small nodes joined by a wire.
    Compound,
    /// Read-only by its author's mark: a padlock.
    Lock,
    /// Follows the library: two links of a chain.
    Link,
    /// The system's color scheme: a screen on a stand (Lucide `monitor`).
    Monitor,
    /// The light scheme: a disc with eight rays (Lucide `sun`).
    Sun,
    /// The dark scheme: a crescent (Lucide `moon`).
    Moon,
}

impl Icon {
    /// Paint the icon as the [`Glyph`](palantir::Glyph) before a label in `text`, in its ink.
    pub(crate) fn draw_glyph(self, ui: &mut Recorder, text: &TextStyle) {
        let side = text.line_height();
        self.draw(ui, Rect::new(0.0, 0.0, side, side), text.color);
    }

    /// Paint the icon into the square `box_` of the current panel's space, in `color`.
    pub(crate) fn draw(self, ui: &mut Recorder, box_: Rect, color: RgbaF32) {
        let k = box_.size.w.min(box_.size.h) / GRID;
        let origin = box_.min + (Vec2::new(box_.size.w, box_.size.h) - Vec2::splat(GRID * k)) * 0.5;
        let pen = Pen {
            origin,
            k,
            stroke: Stroke::new(color, STROKE * k)
                .with_cap(LineCap::Round)
                .with_join(LineJoin::Round),
            color,
        };
        match self {
            Self::Run => pen.closed(ui, &[(7.0, 4.5), (19.0, 12.0), (7.0, 19.5)]),
            Self::RunEvents => {
                pen.line(ui, (5.0, 5.0), (5.0, 19.0));
                pen.closed(ui, &[(10.0, 5.0), (20.0, 12.0), (10.0, 19.0)]);
            }
            Self::RunOnChange => {
                // From 3 o'clock round through the bottom to 45° short of it, clockwise on
                // screen, then on to the arrowhead's corner at (21, 8).
                pen.arc(ui, (12.0, 12.0), 9.0, 0.0, 7.0 * PI / 4.0);
                let end = 9.0 * FRAC_1_SQRT_2;
                pen.open(ui, &[(12.0 + end, 12.0 - end), (21.0, 8.0)]);
                pen.open(ui, &[(21.0, 3.0), (21.0, 8.0), (16.0, 8.0)]);
                pen.closed(ui, &[(10.0, 8.5), (15.5, 12.0), (10.0, 15.5)]);
            }
            Self::MakeUnique => {
                pen.frame(ui, (8.0, 8.0, 13.0, 13.0), 2.0);
                pen.open(ui, &[(3.0, 15.0), (3.0, 3.0), (15.0, 3.0)]);
            }
            Self::Update => {
                pen.open(ui, &[(3.0, 15.0), (3.0, 21.0), (21.0, 21.0), (21.0, 15.0)]);
                pen.line(ui, (12.0, 3.0), (12.0, 15.0));
                pen.open(ui, &[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
            }
            Self::Publish => {
                pen.open(ui, &[(3.0, 15.0), (3.0, 21.0), (21.0, 21.0), (21.0, 15.0)]);
                pen.line(ui, (12.0, 15.0), (12.0, 3.0));
                pen.open(ui, &[(7.0, 8.0), (12.0, 3.0), (17.0, 8.0)]);
            }
            Self::Inspect => {
                pen.circle(ui, (12.0, 12.0), 9.0);
                pen.line(ui, (12.0, 11.0), (12.0, 16.5));
                pen.dot(ui, (12.0, 7.75), 1.25);
            }
            Self::View => {
                // Two lids meeting at (3, 12) and (21, 12), each a third of a circle round a center
                // half its radius past the middle: 9 / sin 60°.
                let radius = 9.0 / (PI / 3.0).libm_sin();
                let past = radius * 0.5;
                pen.arc(
                    ui,
                    (12.0, 12.0 + past),
                    radius,
                    -5.0 * PI / 6.0,
                    2.0 * PI / 3.0,
                );
                pen.arc(ui, (12.0, 12.0 - past), radius, PI / 6.0, 2.0 * PI / 3.0);
                pen.circle(ui, (12.0, 12.0), 2.75);
            }
            Self::Cache => {
                for y in [3.5, 10.0, 16.5] {
                    pen.frame(ui, (4.0, y, 16.0, 4.0), 2.0);
                }
            }
            Self::Disable => {
                // Open at the top, where the stem stands: from 300° round to 240°, clockwise on
                // screen.
                pen.arc(ui, (12.0, 13.0), 8.0, -PI / 3.0, 5.0 * PI / 3.0);
                pen.line(ui, (12.0, 3.0), (12.0, 12.0));
            }
            Self::Sink => {
                pen.line(ui, (3.0, 12.0), (17.0, 12.0));
                pen.open(ui, &[(11.0, 6.0), (17.0, 12.0), (11.0, 18.0)]);
                pen.line(ui, (21.0, 5.0), (21.0, 19.0));
            }
            Self::Impure => pen.closed(
                ui,
                &[
                    (13.0, 2.5),
                    (5.0, 13.5),
                    (11.5, 13.5),
                    (10.5, 21.5),
                    (19.0, 10.5),
                    (12.5, 10.5),
                ],
            ),
            Self::Fit => {
                pen.open(ui, &[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]);
                pen.open(ui, &[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)]);
                pen.open(ui, &[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)]);
                pen.open(ui, &[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)]);
            }
            Self::Expand => {
                pen.open(ui, &[(15.0, 3.0), (21.0, 3.0), (21.0, 9.0)]);
                pen.open(ui, &[(9.0, 21.0), (3.0, 21.0), (3.0, 15.0)]);
                pen.line(ui, (21.0, 3.0), (14.0, 10.0));
                pen.line(ui, (3.0, 21.0), (10.0, 14.0));
            }
            Self::Shrink => {
                pen.open(ui, &[(14.0, 4.0), (14.0, 10.0), (20.0, 10.0)]);
                pen.open(ui, &[(10.0, 20.0), (10.0, 14.0), (4.0, 14.0)]);
                pen.line(ui, (21.0, 3.0), (14.0, 10.0));
                pen.line(ui, (3.0, 21.0), (10.0, 14.0));
            }
            Self::Check => pen.open(ui, &[(4.5, 12.5), (9.5, 17.5), (19.5, 6.5)]),
            Self::Plus => {
                pen.line(ui, (5.0, 12.0), (19.0, 12.0));
                pen.line(ui, (12.0, 5.0), (12.0, 19.0));
            }
            Self::Picture => {
                pen.frame(ui, (3.0, 3.0, 18.0, 18.0), 2.0);
                pen.circle(ui, (9.0, 9.0), 2.0);
                pen.open(ui, &[(21.0, 15.0), (16.5, 10.5), (6.0, 21.0)]);
            }
            Self::Folder => pen.closed(
                ui,
                &[
                    (3.0, 4.0),
                    (9.0, 4.0),
                    (11.5, 7.0),
                    (21.0, 7.0),
                    (21.0, 20.0),
                    (3.0, 20.0),
                ],
            ),
            Self::Up => pen.open(ui, &[(6.0, 15.0), (12.0, 9.0), (18.0, 15.0)]),
            Self::Down => pen.open(ui, &[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
            Self::Bin => {
                pen.line(ui, (3.0, 6.0), (21.0, 6.0));
                pen.open(ui, &[(5.0, 6.0), (6.0, 21.0), (18.0, 21.0), (19.0, 6.0)]);
                pen.open(ui, &[(8.0, 6.0), (8.0, 3.0), (16.0, 3.0), (16.0, 6.0)]);
            }
            Self::Cross => {
                let (center, half) = (GRID * 0.5, CROSS_SPAN * 0.5);
                let (near, far) = (center - half, center + half);
                pen.line(ui, (near, near), (far, far));
                pen.line(ui, (far, near), (near, far));
            }
            Self::Pin => {
                pen.line(ui, (9.0, 3.5), (15.0, 3.5));
                pen.closed(
                    ui,
                    &[
                        (10.0, 3.5),
                        (10.0, 10.0),
                        (6.5, 14.5),
                        (17.5, 14.5),
                        (14.0, 10.0),
                        (14.0, 3.5),
                    ],
                );
                pen.line(ui, (12.0, 14.5), (12.0, 20.5));
            }
            Self::Compound => {
                pen.frame(ui, (3.5, 4.5, 7.0, 6.0), 1.5);
                pen.frame(ui, (13.5, 13.5, 7.0, 6.0), 1.5);
                pen.open(ui, &[(10.5, 7.5), (12.0, 7.5), (12.0, 16.5), (13.5, 16.5)]);
            }
            Self::Lock => {
                pen.frame(ui, (5.0, 11.0, 14.0, 9.5), 2.0);
                // The shackle: up from the body's top at x 8 and 16, round over the top.
                pen.line(ui, (8.0, 11.0), (8.0, 7.5));
                pen.line(ui, (16.0, 11.0), (16.0, 7.5));
                pen.arc(ui, (12.0, 7.5), 4.0, PI, PI);
            }
            Self::Link => {
                pen.frame(ui, (2.5, 8.5, 9.0, 7.0), 3.5);
                pen.frame(ui, (12.5, 8.5, 9.0, 7.0), 3.5);
                pen.line(ui, (8.5, 12.0), (15.5, 12.0));
            }
            Self::Monitor => {
                pen.frame(ui, (3.0, 4.0, 18.0, 12.0), 2.0);
                pen.line(ui, (12.0, 16.0), (12.0, 20.0));
                pen.line(ui, (8.0, 20.0), (16.0, 20.0));
            }
            Self::Sun => {
                pen.circle(ui, (12.0, 12.0), 4.0);
                // Eight rays from 7 to 9 units out, one each 45°.
                for ray in 0..8 {
                    let dir = Vec2::libm_from_angle(ray as f32 * PI / 4.0);
                    let [from, to] = [7.0, 9.0].map(|r| Vec2::splat(12.0) + dir * r);
                    pen.line(ui, from, to);
                }
            }
            Self::Moon => {
                // The disc's rim from 3 o'clock round through the bottom to 12, clockwise on
                // screen, and the bite: the arc of the circle through (21, 12), the disc's center
                // and (12, 3), centered half way along the chord from (21, 12) to (12, 3).
                pen.arc(ui, (12.0, 12.0), 9.0, 0.0, 3.0 * PI / 2.0);
                pen.arc(ui, (16.5, 7.5), 4.5 * SQRT_2, PI / 4.0, PI);
            }
            Self::Pixels => {
                for (x, y) in [(5.0, 5.0), (13.0, 5.0), (5.0, 13.0), (13.0, 13.0)] {
                    pen.fill(ui, (x, y, 6.0, 6.0), 1.0);
                }
            }
            Self::Stretch => {
                pen.open(ui, &[(4.0, 4.0), (4.0, 20.0), (20.0, 20.0)]);
                // The midtones transfer `(m − 1)x / ((2m − 1)x − m)` at m = 0.2, the stretch's
                // own curve, at x = 0, 0.1, 0.25, 0.5 and 1 on the 16-unit square from (4, 20).
                pen.open(
                    ui,
                    &[
                        (4.0, 20.0),
                        (5.6, 15.1),
                        (8.0, 10.9),
                        (12.0, 7.2),
                        (20.0, 4.0),
                    ],
                );
            }
        }
    }
}

/// The icon grid mapped onto a box: a point `(x, y)` in grid units lands at `origin + (x, y) * k`,
/// and every stroke round-capped and round-joined.
#[derive(Clone, Copy, Debug)]
struct Pen {
    origin: Vec2,
    k: f32,
    stroke: Stroke,
    color: RgbaF32,
}

impl Pen {
    fn at(self, point: impl Into<Vec2>) -> Vec2 {
        self.origin + point.into() * self.k
    }

    /// The box of a circle of `radius` about `center`.
    fn around(self, center: impl Into<Vec2>, radius: f32) -> Rect {
        Rect::from_center_size(self.at(center), Size::from(2.0 * radius * self.k))
    }

    fn rect(self, (x, y, w, h): (f32, f32, f32, f32)) -> Rect {
        let min = self.at((x, y));
        Rect::new(min.x, min.y, w * self.k, h * self.k)
    }

    fn line(self, ui: &mut Recorder, a: impl Into<Vec2>, b: impl Into<Vec2>) {
        ui.add_shape(Shape::line(self.at(a), self.at(b)), self.stroke);
    }

    /// An open stroke through `points`; at most five, the most any icon draws in one stroke.
    fn open(self, ui: &mut Recorder, points: &[(f32, f32)]) {
        let mut placed = [Vec2::ZERO; 5];
        for (to, &from) in placed.iter_mut().zip(points) {
            *to = self.at(from);
        }
        ui.add_shape(Shape::polyline(&placed[..points.len()]), self.stroke);
    }

    /// A closed stroke through `points` and back to the first; at most six.
    fn closed(self, ui: &mut Recorder, points: &[(f32, f32)]) {
        let mut placed = [Vec2::ZERO; 7];
        for (to, &from) in placed.iter_mut().zip(points) {
            *to = self.at(from);
        }
        placed[points.len()] = placed[0];
        ui.add_shape(Shape::polyline(&placed[..=points.len()]), self.stroke);
    }

    fn circle(self, ui: &mut Recorder, center: impl Into<Vec2>, radius: f32) {
        ui.add_shape(Shape::circle().at(self.around(center, radius)), self.stroke);
    }

    fn arc(
        self,
        ui: &mut Recorder,
        center: impl Into<Vec2>,
        radius: f32,
        start_angle: f32,
        sweep: f32,
    ) {
        ui.add_shape(
            Shape::arc(start_angle, sweep).at(self.around(center, radius)),
            self.stroke,
        );
    }

    fn dot(self, ui: &mut Recorder, center: impl Into<Vec2>, radius: f32) {
        ui.add_shape(support::dot(self.at(center), radius * self.k), self.color);
    }

    /// A rounded-rect outline, its stroke centered on the rect's edge as a polyline's is.
    fn frame(self, ui: &mut Recorder, rect: (f32, f32, f32, f32), radius: f32) {
        let half = STROKE * 0.5;
        let (x, y, w, h) = rect;
        let outer = self.rect((x - half, y - half, w + STROKE, h + STROKE));
        ui.add_shape(
            Shape::rect().at(outer).corners((radius + half) * self.k),
            Border::new(self.stroke.color, self.stroke.width),
        );
    }

    fn fill(self, ui: &mut Recorder, rect: (f32, f32, f32, f32), radius: f32) {
        ui.add_shape(
            Shape::rect().at(self.rect(rect)).corners(radius * self.k),
            self.color,
        );
    }
}
