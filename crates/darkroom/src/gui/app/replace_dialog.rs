//! The Replace dialog: where each port of a node would go in the node put in its place, and the
//! replace it confirms.

use palantir::{Configure, Panel, Scroll, SizeSpec, Text, TextWrap, Ui, VAlign, WidgetId, fmt};

use crate::core::edit::replace_plan::{PlannedPort, PortSide, ReplacePlan};
use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::gui::theme::Theme;
use crate::gui::widgets::format;
use crate::gui::widgets::support;

/// The most the port list shows before it scrolls, in logical px.
const LIST_MAX_HEIGHT: f32 = 320.0;

#[derive(Debug)]
pub(super) struct ReplaceDialog {
    plan: ReplacePlan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReplaceChoice {
    Cancel,
    Replace,
}

impl ReplaceDialog {
    pub(super) const fn new(plan: ReplacePlan) -> Self {
        Self { plan }
    }

    pub(super) fn into_plan(self) -> ReplacePlan {
        self.plan
    }

    /// Record the dialog over this frame; the answer given in it.
    pub(super) fn record(&self, ui: &mut Ui, theme: &Theme) -> Option<ReplaceChoice> {
        let plan = &self.plan;
        let title = ui.fmt(format_args!(
            "Replace \u{201c}{}\u{201d} with {}",
            format::node_name(&plan.from_name),
            plan.to_name
        ));
        let note = if plan.ports.is_empty() {
            "The node saved no ports to move."
        } else {
            "Each port's wiring and value move to the port beside it; a port with none is kept as \
             a ghost, to move by hand."
        };
        ConfirmDialog {
            name: "replace",
            title,
            note,
            dismissed: ReplaceChoice::Cancel,
            buttons: &[
                DialogButton {
                    wid: WidgetId::from_hash("darkroom.replace.cancel"),
                    label: "Cancel",
                    answer: ReplaceChoice::Cancel,
                },
                DialogButton {
                    wid: replace_wid(),
                    label: "Replace",
                    answer: ReplaceChoice::Replace,
                },
            ],
        }
        .show(
            ui,
            theme,
            |ui| {
                Scroll::vertical()
                    .id(WidgetId::from_hash("darkroom.replace.ports"))
                    .size(SizeSpec::HUG)
                    .max_size((f32::INFINITY, LIST_MAX_HEIGHT))
                    .show(ui, |ui| {
                        for (idx, port) in plan.ports.iter().enumerate() {
                            port_row(ui, theme, idx, port);
                        }
                    });
            },
            |_| {},
        )
    }
}

/// One old port's row: its side, its name, and the new port it goes to or "kept as a ghost".
fn port_row(ui: &mut Ui, theme: &Theme, idx: usize, port: &PlannedPort) {
    Panel::hstack()
        .id(WidgetId::from_hash(("darkroom.replace.port", idx)))
        .size(SizeSpec::FILL_W)
        .gap(theme.space.sm)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            let side = match port.side {
                PortSide::Input => "input",
                PortSide::Output => "output",
                PortSide::Event => "event",
            };
            Text::new(side)
                .style(&support::muted_text(ui, theme, theme.font.caption))
                .show(ui);
            Text::new(port.name.as_str())
                .style(&support::body_text(ui, theme))
                .show(ui);
            let to = match &port.to {
                Some(name) => fmt!(ui, "\u{2192} {name}"),
                None => ui.intern("kept as a ghost"),
            };
            Text::new(to)
                .style(&support::muted_text(ui, theme, theme.font.body))
                .text_wrap(TextWrap::Ellipsis)
                .size(SizeSpec::FILL_W)
                .show(ui);
        });
}

fn replace_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.replace.replace")
}

#[cfg(test)]
mod tests {
    use glam::UVec2;
    use palantir::ColorScheme;
    use palantir::Harness;
    use palantir::Key;
    use scenarium::{CompoundId, GraphId, Node, NodeId, NodeRemap};

    use crate::core::edit::replace_plan::{PlannedPort, PortSide, ReplacePlan};
    use crate::gui::app::replace_dialog::{ReplaceChoice, ReplaceDialog, replace_wid};
    use crate::gui::theme::Theme;

    fn replacing(from_name: &str) -> ReplaceDialog {
        ReplaceDialog::new(ReplacePlan {
            graph: GraphId::Main,
            node_id: NodeId::from_u128(1),
            with: Node::instance(CompoundId::from_u128(2)),
            remap: NodeRemap::default(),
            from_name: from_name.to_owned(),
            to_name: "Median".to_owned(),
            ports: vec![PlannedPort {
                side: PortSide::Input,
                name: "Image".to_owned(),
                to: Some("Image".to_owned()),
            }],
        })
    }

    /// The title names the node by its title, and a ghost node nothing saved a name for "Unnamed".
    #[test]
    fn the_title_names_the_node_it_replaces() {
        let theme = Theme::new(ColorScheme::Dark);
        for (from_name, shown) in [("Denoise", "Denoise"), ("", "Unnamed")] {
            let dialog = replacing(from_name);
            let mut h = Harness::new(UVec2::new(900, 700));
            h.prime(2, |ui| {
                dialog.record(ui, &theme);
            });
            let title = format!("Replace \u{201c}{shown}\u{201d} with Median");
            assert!(!h.widgets(Some(&title)).is_empty(), "{title}");
        }
    }

    /// The dialog stays up until an answer: the Replace button and Return replace, Esc cancels.
    #[test]
    fn the_replace_button_and_return_confirm_the_plan() {
        #[derive(Clone, Copy)]
        enum Press {
            Button,
            Key(Key),
        }

        let dialog = replacing("Denoise");
        let theme = Theme::new(ColorScheme::Dark);
        for (press, expected) in [
            (Press::Button, ReplaceChoice::Replace),
            (Press::Key(Key::Enter), ReplaceChoice::Replace),
            (Press::Key(Key::Escape), ReplaceChoice::Cancel),
        ] {
            let mut h = Harness::new(UVec2::new(900, 700));
            for _ in 0..2 {
                assert_eq!(h.frame_value(|ui| dialog.record(ui, &theme)), None);
            }
            match press {
                Press::Button => {
                    h.click(replace_wid());
                }
                Press::Key(key) => {
                    h.key(key);
                }
            }
            let choice = h.frame_value(|ui| dialog.record(ui, &theme));
            assert_eq!(choice, Some(expected));
        }
    }
}
