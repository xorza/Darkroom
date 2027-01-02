//! What an empty project shows in the middle of its graph: the ways to start.
//!
//! - **It stands over the graph's pane, not in it**, as projects and pictures to open are the
//!   window's business. The canvas around it takes a double-click and a scroll as ever.

use std::path::Path;

use palantir::{
    Align, Button, Configure, Glyph, InternedStr, Panel, Response, Sizing, Spacing, Text,
    TextStyle, TextWrap, VAlign, WidgetId, fmt,
};

use crate::core::preferences::recent_documents::RecentDocuments;
use crate::gui::command::Command;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::link::Link;
use palantir::widget::Recorder;

pub(crate) const WID: WidgetId = WidgetId::named("darkroom.start");
pub(crate) const OPEN_IMAGE_WID: WidgetId = WidgetId::named("darkroom.start.open_image");

/// A way's width, in logical px: its icon, its words and its chord, a gutter apart.
const WAY_WIDTH: f32 = 300.0;

/// The recent projects listed, about as tall as the ways beside them. File lists the rest.
const RECENT_MAX: usize = 5;

/// The widest a recent project's folder shows before its middle is cut.
const FOLDER_WIDTH_MAX: f32 = 240.0;

/// Record the ways to start at the center of the pane: a picture, a project, a node, and beside them
/// the recent projects, under them where the pane is narrower.
pub(super) fn show(ui: &mut Ui, ctx: AppCtx<'_>) {
    let (theme, recent) = (ctx.theme, &ctx.preferences.recent);
    Panel::zstack()
        .size(Sizing::FILL)
        .child_align(Align::CENTER)
        .show(ui, |ui| {
            Panel::wrap_hstack()
                .id(WID)
                .padding(theme.space.xl)
                .gap(2.0 * theme.space.xl)
                .line_gap(theme.space.xl)
                .show(ui, |ui| {
                    ways(ui, theme);
                    if recent.iter().next().is_some() {
                        recent_projects(ui, theme, recent);
                    }
                });
        });
}

fn ways(ui: &mut Ui, theme: &Theme) {
    Panel::vstack().gap(theme.space.sm).show(ui, |ui| {
        Way {
            wid: OPEN_IMAGE_WID,
            icon: Icon::Picture,
            label: "Open Image\u{2026}",
            command: None,
        }
        .show(ui, theme)
        .on_click(ui, |_| UiAction::App(AppCommand::OpenImage));
        for (icon, label, command) in [
            (Icon::Folder, "Open Project\u{2026}", Command::OpenDocument),
            (Icon::Plus, "Add a Node", Command::AddNode),
        ] {
            Way {
                wid: way_wid(command),
                icon,
                label,
                command: Some(command),
            }
            .show(ui, theme)
            .on_click(ui, move |_| UiAction::Command { command, at: None });
        }
    });
}

/// One way to start: a wide button of its icon and words, with the chord of the command it raises
/// at its right. The one with no command is the main one.
struct Way {
    wid: WidgetId,
    icon: Icon,
    label: &'static str,
    command: Option<Command>,
}

impl Way {
    fn show(self, ui: &mut Ui, theme: &Theme) -> Response {
        let Self {
            wid,
            icon,
            label,
            command,
        } = self;
        let inset = theme.space.lg;
        Panel::zstack()
            .id_salt(label)
            .size((WAY_WIDTH, 1.5 * theme.row_height()))
            .show(ui, |ui| {
                let paint = |ui: &mut Recorder, text: &TextStyle| icon.draw_glyph(ui, text);
                let mut button = Button::new(label)
                    .id(wid)
                    .icon(Glyph::Painted(&paint))
                    .text_align(Align::LEFT)
                    .padding((inset, 0.0))
                    .size(Sizing::FILL);
                if command.is_none() {
                    button = button.style(&theme.primary_button);
                }
                let response = button.show(ui);
                if let Some(keys) = command.and_then(Command::keys) {
                    let keys = fmt!(ui, "{keys}");
                    Text::new(keys)
                        .style(&theme.text.small_figure_muted)
                        .align(Align::RIGHT)
                        .margin(Spacing::ZERO.with_right(inset))
                        .show(ui);
                }
                response
            })
            .inner
    }
}

fn recent_projects(ui: &mut Ui, theme: &Theme, recent: &RecentDocuments) {
    Panel::vstack().gap(theme.space.xxs).show(ui, |ui| {
        Text::new("Recent")
            .style(&theme.text.heading)
            .margin(Spacing::ZERO.with_bottom(theme.space.xs))
            .show(ui);
        for (idx, path) in recent.iter().take(RECENT_MAX).enumerate() {
            recent_project(ui, theme, idx, path);
        }
    });
}

/// The project at `path`, its file's name a link that opens it, then its folder.
fn recent_project(ui: &mut Ui, theme: &Theme, idx: usize, path: &Path) {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let name: InternedStr = fmt!(ui, "{}", name.display());
    Panel::hstack()
        .id_salt(("recent", idx))
        .height(theme.row_height())
        .gap(theme.space.sm)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            // Its path rather than its place, as a save can move the list ahead of the pick.
            let opened = path.to_path_buf();
            Link::new(recent_wid(idx), name)
                .show(ui, theme)
                .on_click(ui, move |_| {
                    UiAction::App(AppCommand::OpenAt(opened.clone()))
                });
            if let Some(folder) = path.parent() {
                let folder = fmt!(ui, "{}", folder.display());
                Text::new(folder)
                    .style(&theme.text.small_figure_muted)
                    .text_wrap(TextWrap::EllipsisMiddle)
                    .max_width(FOLDER_WIDTH_MAX)
                    .show(ui);
            }
        });
}

fn way_wid(command: Command) -> WidgetId {
    WidgetId::from_hash(("darkroom.start.way", command))
}

fn recent_wid(idx: usize) -> WidgetId {
    WidgetId::from_hash(("darkroom.start.recent", idx))
}
