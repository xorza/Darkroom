//! [`RunStatus`]: the last run's word on a node, as its footer and the inspector's chip draw it.

use palantir::{Configure, Panel, Rect, RgbaF32, Spinner, Text, VAlign, fmt};
use scenarium::NodeStep;

use crate::core::worker_record::{ExecStatus, SkipCause};
use crate::gui::format::elapsed::Elapsed;
use crate::gui::theme::Theme;
use crate::gui::ui_action::Ui;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::support;

/// The run time's width floor in figures: `Elapsed` writes at most 7, which
/// `every_run_time_fits_the_reserved_width` pins.
///
/// A node is `Hug` above a min width, so a change in the footer's measured width moves the node's
/// right edge and the output ports its wires anchor to. A live timer re-formats every frame, so
/// without a floor a running node twitches its wires when the digit count changes (`9.99s` →
/// `10.00s`). The same floor keeps the title beside the inspector's chip still. A floor rather than
/// a fixed width, so a rare longer value still renders rather than clipping.
const RUN_TIME_GLYPHS: u8 = 7;

/// The last run's word on a node, in its status ink: the time when it ran, the spinner, the live time
/// and the node's own step while it runs, a cross and "Failed" when it failed, and a word for the
/// rest. One table of words, so the node and the inspector say one thing.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RunStatus<'a> {
    status: &'a ExecStatus,
}

impl<'a> RunStatus<'a> {
    pub(crate) const fn new(status: &'a ExecStatus) -> Self {
        Self { status }
    }

    /// The hue of a status that asks for attention: a run in progress, a node not fed, and the one
    /// that failed. A good run reads as quietly as one that did not happen, and a failure marks its
    /// cause alone.
    pub(crate) const fn hue(self, theme: &Theme) -> Option<RgbaF32> {
        match self.status {
            ExecStatus::None
            | ExecStatus::Skipped(_)
            | ExecStatus::Cached
            | ExecStatus::Executed(_) => None,
            ExecStatus::Running { .. } => Some(theme.status.busy),
            ExecStatus::MissingInputs(_) => Some(theme.status.warning),
            ExecStatus::Errored(_) => Some(theme.status.error),
        }
    }

    /// The ink of the status's words: its hue, else the muted ink.
    pub(crate) fn ink(self, theme: &Theme) -> RgbaF32 {
        self.hue(theme).unwrap_or(theme.ink.muted)
    }

    pub(crate) fn show(self, ui: &mut Ui, theme: &Theme) {
        let Self { status } = self;
        let color = self.ink(theme);
        Panel::hstack()
            .gap(theme.space.xs)
            .child_align(VAlign::Center)
            .show(ui, |ui| match status {
                ExecStatus::Executed(secs) => run_time(ui, theme, *secs, color),
                ExecStatus::Running { since, step } => {
                    Spinner::new()
                        .size(theme.icon.inline.icon)
                        .color(color)
                        .show(ui);
                    run_time(ui, theme, since.elapsed().as_secs_f64(), color);
                    if let Some(step) = step {
                        node_step(ui, theme, *step, color);
                    }
                }
                ExecStatus::Errored(_) => {
                    cross(ui, theme, color);
                    word(ui, theme, "Failed", color);
                }
                ExecStatus::None => word(ui, theme, "Not run", color),
                ExecStatus::Cached => word(ui, theme, "Cached", color),
                ExecStatus::MissingInputs(_) => word(ui, theme, "Missing inputs", color),
                ExecStatus::Skipped(SkipCause::Upstream) => {
                    word(ui, theme, "Skipped \u{b7} input failed", color);
                }
                ExecStatus::Skipped(SkipCause::Twin) => {
                    word(ui, theme, "Skipped \u{b7} identical node failed", color);
                }
            });
    }
}

fn cross(ui: &mut Ui, theme: &Theme, color: RgbaF32) {
    let side = theme.icon.inline.icon;
    Panel::zstack().size(side).show(ui, |ui| {
        Icon::Cross.draw(ui, Rect::new(0.0, 0.0, side, side), color);
    });
}

fn run_time(ui: &mut Ui, theme: &Theme, secs: f64, color: RgbaF32) {
    let elapsed = fmt!(ui, "{}", Elapsed::new(secs));
    let style = theme.text.small_figure.with_color(color);
    let floor = support::figure_width(ui, &style, RUN_TIME_GLYPHS);
    Text::new(elapsed).style(&style).min_width(floor).show(ui);
}

/// `Registering 12 / 80`: the count's floor is its width at the last step, so the node's right edge
/// holds still within a stage, as [`RUN_TIME_GLYPHS`] holds it for the time.
fn node_step(ui: &mut Ui, theme: &Theme, step: NodeStep, color: RgbaF32) {
    let NodeStep { label, done, total } = step;
    word(ui, theme, label, color);
    let style = theme.text.small_figure.with_color(color);
    let count = fmt!(ui, "{done} / {total}");
    let digits = total.checked_ilog10().map_or(1, |power| power + 1);
    let glyphs = u8::try_from(2 * digits + 3).expect("two counts take at most 43 glyphs");
    let floor = support::figure_width(ui, &style, glyphs);
    Text::new(count).style(&style).min_width(floor).show(ui);
}

fn word(ui: &mut Ui, theme: &Theme, text: &'static str, color: RgbaF32) {
    let style = theme.text.small.with_color(color);
    Text::new(text).style(&style).show(ui);
}

#[cfg(test)]
mod tests {
    use crate::gui::ui_action::test_internals;
    use glam::UVec2;
    use palantir::ColorScheme;
    use palantir::WidgetId;

    use super::*;
    use scenarium::PortId;
    use std::time::Instant;

    /// Every run time `Elapsed::new` writes, from each unit's smallest to its widest, fits the
    /// floor the label reserves, measured with real shaping in the label's own style.
    #[test]
    fn every_run_time_fits_the_reserved_width() {
        let secs = [
            0.0, 999.4e-6, 999.94e-3, 9.994, 99.999, 999.994, 999.996, 9_999.96, 999_999.0,
        ];
        let theme = Theme::new(ColorScheme::Dark);
        let mut h = test_internals::harness(UVec2::new(800, 200));
        let id = |i: usize| WidgetId::from_hash(("run_time", i));
        let mut floor = 0.0;
        h.frame(|ui| {
            let style = theme.text.small_figure;
            floor = support::figure_width(ui, &style, RUN_TIME_GLYPHS);
            for (i, &s) in secs.iter().enumerate() {
                Text::new(Elapsed::new(s).to_string())
                    .id(id(i))
                    .style(&style)
                    .show(ui);
            }
        });
        // Seven figures of the mono face, whose advance is 600 of its 1000 units per em, at the
        // 12 px caption tier: 7 × 7.2 = 50.4 px, up to a whole 51.
        assert_eq!(floor, 51.0);
        let mut widest = 0.0_f32;
        for (i, &s) in secs.iter().enumerate() {
            let width = h.rect(id(i)).expect("label arranged").size.w;
            assert!(
                width <= floor,
                "{} is {width} px wide, past the {floor} px floor",
                Elapsed::new(s),
            );
            widest = widest.max(width);
        }
        assert_eq!(widest, floor, "the widest run time fills the floor");
    }

    /// Only a status that asks for attention takes a hue, which frames the node and inks its words:
    /// one in progress, one the run could not feed, and the one that failed. A good run, a cache
    /// hit and a node a failure stopped keep the resting shadow and the muted ink: a hue is left
    /// for what asks for attention.
    #[test]
    fn only_a_status_that_asks_for_attention_takes_a_hue() {
        let theme = Theme::new(ColorScheme::Dark);
        let s = &theme.status;
        let cases = [
            (ExecStatus::None, None, theme.ink.muted),
            (ExecStatus::Cached, None, theme.ink.muted),
            (ExecStatus::Executed(0.5), None, theme.ink.muted),
            (
                ExecStatus::Skipped(SkipCause::Upstream),
                None,
                theme.ink.muted,
            ),
            (
                ExecStatus::Running {
                    since: Instant::now(),
                    step: None,
                },
                Some(s.busy),
                s.busy,
            ),
            (
                ExecStatus::MissingInputs(vec![PortId::new(1)]),
                Some(s.warning),
                s.warning,
            ),
            (ExecStatus::Errored(None), Some(s.error), s.error),
        ];
        for (status, hue, ink) in cases {
            assert_eq!(RunStatus::new(&status).hue(&theme), hue, "{status:?} hue");
            assert_eq!(RunStatus::new(&status).ink(&theme), ink, "{status:?} ink");
        }
    }
}
