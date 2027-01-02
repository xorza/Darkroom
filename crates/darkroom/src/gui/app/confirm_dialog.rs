//! [`ConfirmDialog`]: the frame every dialog over the document records in, a message band over a
//! footer of buttons, and the rule that ends it.

use palantir::{
    Button, Chrome, Configure, Corners, InternedStr, Modal, Panel, Scroll, Sizing, Spacing, Text,
    TextWrap, VAlign, WidgetId,
};

use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::dialog_choice::DialogChoice;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::support;

/// The most a dialog's list shows before it scrolls, in logical px.
const LIST_MAX_HEIGHT: f32 = 320.0;

/// A dialog that asks one question. The message follows macOS alerts.
#[derive(Debug)]
pub(super) struct ConfirmDialog<'a> {
    /// Keys every widget id of the dialog.
    pub(super) name: &'static str,
    pub(super) title: InternedStr,
    pub(super) note: &'a str,
    /// What Esc and a press outside answer.
    pub(super) dismissed: DialogChoice,
    /// Left to right; the last is the default: it wears the accent and holds focus on opening, so
    /// Return answers it. Never one that destroys what the person did not ask to lose.
    pub(super) buttons: &'a [DialogButton],
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DialogButton {
    /// Keys the button's id, by [`part_wid`].
    pub(super) part: &'static str,
    pub(super) label: &'static str,
    pub(super) answer: DialogChoice,
}

impl ConfirmDialog<'_> {
    /// Record the dialog over the current frame, `body` under the note and `leading` at the
    /// footer's left. Its answer goes to the app as [`AppCommand::Answer`], ahead of the next record,
    /// which is without it.
    ///
    /// # Panics
    /// If it has no button.
    pub(super) fn show(
        self,
        ui: &mut Ui,
        theme: &Theme,
        body: impl FnOnce(&mut Ui),
        leading: impl FnOnce(&mut Ui),
    ) {
        let Self {
            name,
            title,
            note,
            dismissed,
            buttons,
        } = self;
        let default = part_wid(name, buttons.last().expect("a dialog has a button").part);
        let inset = theme.space.xl;
        let measure = (title_measure(theme), f32::INFINITY);
        let answered = |answer| UiAction::App(AppCommand::Answer(answer));
        // The bands seat flush inside the panel's border, which the layout insets them by; each
        // pads its own content.
        Modal::new()
            .id(part_wid(name, "modal"))
            .padding(Spacing::ZERO)
            .show(ui, |ui| {
                Panel::vstack()
                    .id(part_wid(name, "message"))
                    .width(Sizing::FILL)
                    .padding(inset)
                    .gap(theme.space.sm)
                    .show(ui, |ui| {
                        Text::new(title)
                            .id(part_wid(name, "title"))
                            .style(&theme.text.title)
                            .text_wrap(TextWrap::Wrap)
                            .max_size(measure)
                            .show(ui);
                        Text::new(note)
                            .id(part_wid(name, "note"))
                            .style(&theme.text.body_muted)
                            .text_wrap(TextWrap::Wrap)
                            .max_size(measure)
                            .show(ui);
                        body(ui);
                    });
                Panel::hstack()
                    .id(part_wid(name, "footer"))
                    .width(Sizing::FILL)
                    .padding((inset, theme.space.lg))
                    .gap(theme.space.sm)
                    .child_align(VAlign::Center)
                    .chrome(footer_chrome(theme))
                    .show(ui, |ui| {
                        leading(ui);
                        support::hspacer(ui);
                        for button in buttons {
                            let wid = part_wid(name, button.part);
                            let answer = button.answer;
                            let mut shown =
                                Button::new(button.label).id(wid).autofocus(wid == default);
                            if wid == default {
                                shown = shown.style(&theme.primary_button);
                            }
                            shown.show(ui).on_click(ui, move |_| answered(answer));
                        }
                    });
            })
            .on_close(ui, move |_| answered(dismissed));
    }
}

/// A list under the note of the dialog `name`, which scrolls past [`LIST_MAX_HEIGHT`].
pub(super) fn scroll_list(ui: &mut Ui, name: &'static str, rows: impl FnOnce(&mut Ui)) {
    Scroll::vertical()
        .id(part_wid(name, "list"))
        .max_height(LIST_MAX_HEIGHT)
        .show(ui, rows);
}

/// The id of `part` of the dialog `name`: "modal", "message", "footer", "title", "note", "list", or
/// a button's own.
pub(super) fn part_wid(name: &'static str, part: &'static str) -> WidgetId {
    WidgetId::from_hash(("darkroom.dialog", name, part))
}

/// The title's and the note's measure: about 60 characters at the title size, 30 of its ems,
/// inside the 45 to 75 a line of reading text holds (Bringhurst, *The Elements of Typographic
/// Style*, 2.1.2), so a long name wraps rather than widening the dialog. The band has no such
/// bound, as a list of paths under the note takes the width it needs.
fn title_measure(theme: &Theme) -> f32 {
    30.0 * theme.font.title
}

/// A dialog's footer strip: the surround fill, rounded on its bottom two corners at the float
/// radius less the panel's hairline, so it seats inside that line. The surround the top bar and the
/// tab strips sit on, as Fluent's dialog sets its commands on a band of their own
/// ([ContentDialog](https://learn.microsoft.com/windows/apps/design/controls/dialogs-and-flyouts/dialogs)).
fn footer_chrome(theme: &Theme) -> Chrome {
    let radius = (theme.radius.float - theme.stroke.hairline).max(0.0);
    Chrome::rounded(
        theme.colors.surround_bg,
        Corners::new(0.0, 0.0, radius, radius),
    )
}

#[cfg(test)]
mod tests {
    use crate::gui::frame::app_command::AppCommand;
    use crate::gui::frame::dialog_choice::{DialogChoice, DiscardChoice};
    use crate::gui::ui_action::test_internals::{self, Harness};
    use crate::gui::ui_action::{Ui, UiAction};
    use glam::{UVec2, Vec2};
    use palantir::WidgetId;
    use palantir::{Checkbox, Chrome, ColorScheme, Configure as _, Corners, Key, Rect};

    use crate::gui::app::confirm_dialog::{
        ConfirmDialog, DialogButton, footer_chrome, part_wid, title_measure,
    };
    use crate::gui::theme::Theme;
    use crate::gui::theme::themes::SchemeTheme;

    const NAME: &str = "test";

    const LEADING_WID: WidgetId = WidgetId::named("test.confirm.leading");

    fn show(ui: &mut Ui, theme: &Theme, title: &str) {
        let title = ui.intern(title);
        let button = |part, label, answer| DialogButton {
            part,
            label,
            answer: DialogChoice::Discard(answer),
        };
        ConfirmDialog {
            name: NAME,
            title,
            note: "Your changes will be lost if you don't save them.",
            dismissed: DialogChoice::Discard(DiscardChoice::Cancel),
            buttons: &[
                button("discard", "Don't Save", DiscardChoice::Discard),
                button("cancel", "Cancel", DiscardChoice::Cancel),
                button("save", "Save", DiscardChoice::Save),
            ],
        }
        .show(
            ui,
            theme,
            |_| {},
            |ui| {
                Checkbox::new(false)
                    .id(LEADING_WID)
                    .label("Don't ask again")
                    .show(ui);
            },
        );
    }

    /// The message and the footer band under it seat flush inside the panel's 1 px hairline, the
    /// footer rounded at the float radius less that hairline, 10 − 1 = 9. The note sits a `sm`
    /// under the title, the leading control starts the footer where the title starts the message,
    /// one `xl` in, and the buttons end it one `xl` from the right, an `lg` under its top, in the
    /// order given, the last in the accent, all centered on one line. A long title wraps inside
    /// its measure; Return picks the last button, and Esc the dismissed answer.
    #[test]
    fn the_last_button_ends_the_footer_in_the_accent_and_return_picks_it() {
        let SchemeTheme {
            own: theme,
            palantir,
        } = SchemeTheme::new(ColorScheme::Dark);
        let mut h = test_internals::harness(UVec2::new(1200, 800));
        let long = "Save changes to “a file name long enough to run well past the title's \
                    measure.darkroom” before quitting?";
        let answer = |h: &mut Harness| {
            h.frame(|ui| show(ui, &theme, long));
            h.take_actions().pop().map(|action| match action {
                UiAction::App(AppCommand::Answer(DialogChoice::Discard(choice))) => choice,
                other => panic!("the dialog answers alone: {other:?}"),
            })
        };
        assert_eq!(answer(&mut h), None);
        assert_eq!(answer(&mut h), None);
        let rect = |wid: WidgetId| h.rect(wid).expect("recorded");
        let [
            panel,
            message,
            footer,
            title,
            note,
            leading,
            discard,
            cancel,
            save,
        ] = [
            part_wid(NAME, "modal").with("panel"),
            part_wid(NAME, "message"),
            part_wid(NAME, "footer"),
            part_wid(NAME, "title"),
            part_wid(NAME, "note"),
            LEADING_WID,
            part_wid(NAME, "discard"),
            part_wid(NAME, "cancel"),
            part_wid(NAME, "save"),
        ]
        .map(rect);
        let inset = theme.space.xl;

        let edge = theme.stroke.hairline;
        assert_eq!(edge, 1.0);
        assert_eq!(palantir.widgets.modal.panel.paint.border.width, edge);
        assert_eq!(
            message.min,
            panel.min + Vec2::splat(edge),
            "flush at the top"
        );
        assert_eq!(
            footer.min.y,
            message.max().y,
            "the footer closes the message"
        );
        assert_eq!(footer.min.x, message.min.x);
        assert_eq!(footer.size.w, message.size.w);
        assert_eq!(
            footer.max(),
            panel.max() - Vec2::splat(edge),
            "flush at the bottom"
        );
        assert_eq!(
            footer_chrome(&theme),
            Chrome::rounded(theme.colors.surround_bg, Corners::new(0.0, 0.0, 13.0, 13.0))
        );

        assert_eq!(title.min, message.min + Vec2::splat(inset));
        assert_eq!(note.min.x, title.min.x);
        assert_eq!(note.min.y, title.max().y + theme.space.sm);
        assert_eq!(message.max().y, note.max().y + inset);
        assert_eq!(
            leading.min.x, title.min.x,
            "the footer's content lines up with the title"
        );
        assert!(leading.max().x < discard.min.x);
        assert!(discard.max().x < cancel.min.x);
        assert!(cancel.max().x < save.min.x);
        assert_eq!(save.max().x, footer.max().x - inset);
        assert_eq!(save.min.y, footer.min.y + theme.space.lg);
        assert_eq!(save.max().y, footer.max().y - theme.space.lg);
        let mid = |r: Rect| r.min.y + r.size.h / 2.0;
        for (slot, r) in [
            ("leading", leading),
            ("don't save", discard),
            ("cancel", cancel),
        ] {
            assert_eq!(mid(r), mid(save), "{slot} centers on the row");
        }

        let measure = title_measure(&theme) + 2.0 * inset;
        assert!(message.size.w <= measure, "{}", message.size.w);
        let line = palantir
            .base
            .text
            .with_font_size(theme.font.title)
            .line_height();
        assert!(
            title.size.h >= 2.0 * line,
            "the title wraps: {}",
            title.size.h
        );
        assert_eq!(
            theme.primary_button.unselected.normal.chrome.paint.fill,
            theme.colors.accent.into()
        );
        h.key(Key::Enter);
        assert_eq!(answer(&mut h), Some(DiscardChoice::Save));

        let mut h = test_internals::harness(UVec2::new(1200, 800));
        assert_eq!(answer(&mut h), None);
        assert_eq!(answer(&mut h), None);
        h.key(Key::Escape);
        assert_eq!(answer(&mut h), Some(DiscardChoice::Cancel));
    }
}
