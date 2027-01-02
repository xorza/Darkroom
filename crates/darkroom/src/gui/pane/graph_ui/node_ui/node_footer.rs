//! The node body's footer: the last run's status at the left and the memory the kept output holds at
//! the right, in muted ink; a failed node says why there, and a preview, which has no output, ends
//! in the facts of its image. Recorded on every node, "Not run" before its first run, so a run's end
//! changes no node's height.

use palantir::{Configure, Panel, Sizing, Text, TextWrap, VAlign, fmt};

use crate::core::worker_record::ExecStatus;
use crate::gui::format::bytes::Bytes;
use crate::gui::pane::graph_ui::node_ui::card;
use crate::gui::pane::graph_ui::node_ui::header;
use crate::gui::pane::graph_ui::node_ui::node_record::NodeRecord;
use crate::gui::pane::graph_ui::node_ui::preview_row;
use crate::gui::pane::graph_ui::wid;
use crate::gui::pane::node_parts::run_status::RunStatus;
use crate::gui::theme::Theme;
use crate::gui::ui_action::Ui;
use crate::gui::widgets::support;

/// Draw the node's footer. The memory shows only when non-zero.
pub(super) fn show(ui: &mut Ui, record: &NodeRecord<'_>) {
    let node = record.node;
    let words = record.draw_ctx.words();
    let ram_bytes = node.ram_bytes();
    let status = node.exec_status();
    let theme = node.theme();
    Panel::vstack()
        .id(wid::footer(node.graph_ctx.graph(), node.node_id))
        .width(Sizing::FILL)
        .padding(card::band_padding(theme))
        .gap(theme.space.xs)
        .show(ui, |ui| {
            Panel::hstack()
                .width(Sizing::FILL)
                .gap(theme.space.xs)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    // Its title row holds a preview's input, so its trigger hangs here.
                    if node.preview() {
                        header::own_trigger(ui, record);
                    }
                    Panel::hstack()
                        .visibility(words)
                        .width(Sizing::FILL)
                        .gap(theme.space.md)
                        .child_align(VAlign::Center)
                        .show(ui, |ui| {
                            // A failure's message says more than "Failed", and takes the row's free
                            // width, where the spacer would.
                            if let ExecStatus::Errored(Some(message)) = status {
                                error_line(ui, theme, node.failed_inside(), message);
                                ghost_count(ui, theme, node.ghost_count());
                            } else {
                                RunStatus::new(status).show(ui, theme);
                                ghost_count(ui, theme, node.ghost_count());
                                support::hspacer(ui);
                            }
                            if ram_bytes > 0 {
                                kept_memory(ui, record, ram_bytes);
                            }
                        });
                });
            if node.preview() {
                preview_row::image_facts(ui, node, words);
            }
        });
}

/// How many ghosts touch the node, in the warning ink, where any do: the node keeps wiring it
/// cannot run. No frame, which a run's status owns.
fn ghost_count(ui: &mut Ui, theme: &Theme, count: usize) {
    if count == 0 {
        return;
    }
    let style = theme.text.small.with_color(theme.status.warning);
    let text = if count == 1 {
        ui.intern("1 ghost")
    } else {
        fmt!(ui, "{count} ghosts")
    };
    let label = Text::new(text).style(&style).show(ui);
    support::tooltip_after(
        ui,
        &label,
        Some("Wiring or values the node keeps and cannot run: its func or a port changed"),
    );
}

/// The failure's first line in the error ink, cut to the card's width with the whole message as its
/// tooltip, so the node says why without growing. An instance names the node inside that failed
/// before it.
fn error_line(ui: &mut Ui, theme: &Theme, culprit: Option<&str>, message: &str) {
    let first = message.lines().next().unwrap_or(message);
    let style = theme.text.small.with_color(theme.status.error);
    let text = match culprit {
        Some(name) => fmt!(ui, "{name}: {first}"),
        None => ui.intern(first),
    };
    let line = Text::new(text)
        .style(&style)
        .text_wrap(TextWrap::Ellipsis)
        .width(Sizing::FILL)
        .show(ui);
    support::tooltip_after(ui, &line, Some(message));
}

/// The memory the node's kept output holds.
fn kept_memory(ui: &mut Ui, record: &NodeRecord<'_>, bytes: usize) {
    let node = record.node;
    let style = node.theme().text.small_figure_muted;
    let figure = fmt!(ui, "{}", Bytes::new(bytes as u64));
    let figure = Text::new(figure)
        .id(wid::kept_memory(node.graph_ctx.graph(), node.node_id))
        .style(&style)
        .show(ui);
    support::tooltip_after(ui, &figure, Some("Memory its kept result holds"));
}

#[cfg(test)]
mod tests {
    use palantir::ColorScheme;
    use scenarium::GraphId;

    use crate::core::document::internals::DocumentFixture;
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::wid;
    use crate::gui::theme::Theme;
    use crate::gui::theme::themes::SchemeTheme;

    /// A failed node's footer is one row: the message's first line, the whole message its tooltip,
    /// one label line tall inside the band's padding, no "Failed".
    #[test]
    fn a_failed_node_says_why_on_one_row() {
        use std::io;

        use scenarium::{
            GraphId, InvokeError, NodeExecStatus, NodeStatus, ProgramId, RunError, RunSummary,
        };

        use crate::gui::pane::graph_ui::node_ui::card;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node_id = h.node(0);
        h.shell.complete(RunSummary {
            nodes: vec![NodeStatus {
                program_id: ProgramId::from(node_id),
                status: Some(NodeExecStatus::Errored {
                    error: RunError::Invoke(InvokeError::external(io::Error::other(
                        "no light frames\nprovided",
                    ))),
                }),
                ram_bytes: 0,
            }],
            ..RunSummary::default()
        });
        h.prime(2);
        let footer =
            h.ui.rect(wid::footer(GraphId::Main, node_id))
                .expect("a failure has a footer");
        let theme = Theme::new(ColorScheme::Dark);
        // One label line, 12 × 1.2 = 14.4 px, on the 1/64 px grid the measurer keeps metrics on,
        // which `line_height` snaps to: 922 / 64, a block rounded up to 15 px.
        let caption =
            h.ui.window()
                .theme()
                .text
                .with_font_size(theme.font.caption);
        assert_eq!(caption.line_height(), 922.0 / 64.0);
        let line = caption.block_height(1);
        assert_eq!(line, 15.0);
        let pad = card::band_padding(&theme);
        assert_eq!(footer.size.h, pad.sums().h + line, "one row");
        let texts: Vec<String> = h.ui.widgets(None).into_iter().map(|w| w.text).collect();
        assert!(!texts.iter().any(|text| text == "Failed"), "{texts:?}");
    }

    /// A running node's footer names its step beside the time: `Registering 9 / 80`, then `12 / 80`,
    /// at one width, as the count keeps the width of its last step. A node that reports none shows
    /// the time alone.
    #[test]
    fn a_running_node_shows_its_step() {
        use std::time::Instant;

        use scenarium::{NodeStep, ProgramId, RunPhase};

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node_id = h.node(0);
        let program_id = ProgramId::from(node_id);
        // Under any content's width, so the footer sizes the node.
        let mut theme = SchemeTheme::new(ColorScheme::Dark);
        theme.own.card.min_width = 2.0 * theme.own.card.border_width;
        h.shell.wear(theme, &mut h.ui.assets());
        let at = Instant::now();
        h.shell.progress(program_id, RunPhase::Started { at });
        // The spinner's own wakes only paint, so each frame that is read is asked for.
        let record = |h: &mut CanvasHarness| {
            for _ in 0..2 {
                h.ui.request_repaint();
                h.prime(1);
            }
        };
        record(&mut h);
        let texts: Vec<String> = h.ui.widgets(None).into_iter().map(|w| w.text).collect();
        assert!(
            !texts.iter().any(|text| text.contains("Registering")),
            "{texts:?}"
        );
        let mut widths = Vec::new();
        for (done, count) in [(9, "Registering 9 / 80"), (12, "Registering 12 / 80")] {
            h.shell.progress(
                program_id,
                RunPhase::Working(NodeStep {
                    label: "Registering",
                    done,
                    total: 80,
                }),
            );
            record(&mut h);
            let texts: Vec<String> = h.ui.widgets(None).into_iter().map(|w| w.text).collect();
            assert!(texts.iter().any(|text| text.ends_with(count)), "{texts:?}");
            widths.push(h.node_rect(node_id).size.w);
        }
        assert_eq!(widths[0], widths[1]);
    }

    /// A node that never ran says so in a footer, so its height is the one a run leaves it at,
    /// with a cached output or without: the end of a run moves nothing on the canvas.
    #[test]
    fn a_node_keeps_its_height_when_a_run_ends() {
        use scenarium::{NodeExecStatus, NodeStatus, ProgramId, RunSummary};

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node_id = h.node(0);
        h.prime(2);
        assert!(
            h.ui.rect(wid::footer(GraphId::Main, node_id)).is_some(),
            "an idle node has a footer"
        );
        let before =
            h.ui.rect(wid::body(GraphId::Main, node_id))
                .expect("the body recorded")
                .size
                .h;
        for ram_bytes in [0, 1024] {
            h.shell.complete(RunSummary {
                nodes: vec![NodeStatus {
                    program_id: ProgramId::from(node_id),
                    status: Some(NodeExecStatus::Executed { elapsed_secs: 0.25 }),
                    ram_bytes,
                }],
                ..RunSummary::default()
            });
            h.prime(2);
            let after =
                h.ui.rect(wid::body(GraphId::Main, node_id))
                    .expect("the body recorded")
                    .size
                    .h;
            assert_eq!(before, after, "{ram_bytes} bytes held");
            assert_eq!(
                h.ui.rect(wid::kept_memory(GraphId::Main, node_id))
                    .is_none(),
                ram_bytes == 0,
                "{ram_bytes} bytes held"
            );
        }
    }

    /// A node whose rows are narrower than the card's minimum width takes that width, and its
    /// footer and output port reach its right edge: the footer spans the body inside its 2 px
    /// stroke, the output's circle is centered on the edge. The probe is narrower than 320 px, so
    /// that minimum sizes it.
    #[test]
    fn a_node_at_its_minimum_width_fills_it_to_the_right_edge() {
        use scenarium::PortId;

        use crate::core::document::port_ref::PortRef;

        // A glyph hung on the edge lands a fraction of a pixel past it, as an input's circle on
        // the left edge does.
        const SUBPIXEL: f32 = 0.01;
        const MIN_WIDTH: f32 = 320.0;
        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        h.prime(2);
        let natural = h.node_rect(h.node(0)).size.w;
        assert!(natural < MIN_WIDTH, "{natural}");

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node_id = h.node(0);
        let mut theme = SchemeTheme::new(ColorScheme::Dark);
        theme.own.card.min_width = MIN_WIDTH;
        h.shell.wear(theme, &mut h.ui.assets());
        h.prime(2);
        let body = h.node_rect(node_id);
        assert_eq!(body.size.w, MIN_WIDTH, "{body:?}");
        let footer =
            h.ui.rect(wid::footer(GraphId::Main, node_id))
                .expect("an idle node has a footer");
        let stroke = h.shell.theme.card.border_width;
        assert_eq!(footer.min.x, body.min.x + stroke, "{footer:?} in {body:?}");
        assert_eq!(
            footer.max().x,
            body.max().x - stroke,
            "{footer:?} in {body:?}"
        );
        let output =
            h.ui.rect(wid::port_circle(
                GraphId::Main,
                PortRef::output(node_id, PortId::new(1)),
            ))
            .expect("the output's circle recorded");
        assert!(
            (output.center().x - body.max().x).abs() < SUBPIXEL,
            "{output:?} on {body:?}"
        );
    }
}
