//! The window's run controls: Run, Run on Change and the event loop's, at the right of the top bar.
//!
//! - **One set for the window**, as a run takes the whole document whichever pane is in front.
//!   Refused: a set over each graph pane, which said the same thing once a pane.

use palantir::{Click, Menu, WidgetId};
use scenarium::RunKind;

use crate::core::io::preferences::run_mode::RunMode;
use crate::gui::command::Command;
use crate::gui::command_menu::{self, RUN_MENU, Unavailable};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::{Chip, ChipFace};
use crate::gui::widgets::icon::Icon;

pub(crate) const RUN_CHIP_WID: WidgetId = WidgetId::named("darkroom.run_controls.run");
pub(crate) const RUN_ON_CHANGE_CHIP_WID: WidgetId =
    WidgetId::named("darkroom.run_controls.run_on_change");
pub(crate) const EVENTS_CHIP_WID: WidgetId = WidgetId::named("darkroom.run_controls.events");

/// Record the three chips, `face` saying whether each has its word beside its icon. Their commands
/// act on `active`, the active graph.
///
/// **The run chip is Cancel Run, and lit, only for a run a person asked for.** While a refresh or
/// an event runs it is Run, unlit, and a press takes the refresh back and runs; Cancel Run stays in
/// the menu, and the running node shows its own timer. ComfyUI's Run stays pressable too, and turns
/// to Stop only in its continuous mode
/// ([ComfyQueueButton.vue](https://github.com/Comfy-Org/ComfyUI_frontend/blob/main/src/platform/queue/components/run/ComfyQueueButton.vue)).
/// Refused: Run but lit, as a lit chip means "press to cancel"; Cancel Run for any run, by which
/// the chip and its chord differ. Cost: the chip does not show a long refresh.
pub(super) fn show(ui: &mut Ui, active: GraphCtx<'_>, face: ChipFace) {
    let theme = active.theme();
    let activity = active.worker_record().activity();
    let asked = activity.run == Some(RunKind::Asked);
    let (run, word) = if asked {
        (Command::CancelRun, "Cancel")
    } else {
        (Command::Run, "Run")
    };
    let raise = move |command, _: Click| UiAction::Command { command, at: None };
    // Run alone idles with a status-colored glyph; the others sit muted beside it.
    Chip::command(RUN_CHIP_WID, run)
        .selected(asked)
        .idle_glyph(theme.status.success)
        .ink(theme.status.busy)
        .word(face, word)
        .show_icon(ui, theme, Icon::Run)
        .on_click(ui, move |click| raise(run, click));
    Menu::context(&ui.response_for(RUN_CHIP_WID)).show(ui, |ui| {
        command_menu::record(ui, RUN_MENU, active, Unavailable::Greyed, raise);
    });
    // A preference, not a run in flight: a toggle's neutral on state.
    Chip::command(RUN_ON_CHANGE_CHIP_WID, Command::ToggleRunOnChange)
        .selected(active.run_mode() == RunMode::OnChange)
        .word(face, "On Change")
        .show_icon(ui, theme, Icon::RunOnChange)
        .on_click(ui, move |click| raise(Command::ToggleRunOnChange, click));
    Chip::command(EVENTS_CHIP_WID, Command::ToggleEvents)
        .selected(activity.event_loop)
        .ink(theme.status.busy)
        .word(face, "Events")
        .show_icon(ui, theme, Icon::RunEvents)
        .on_click(ui, move |click| raise(Command::ToggleEvents, click));
}
