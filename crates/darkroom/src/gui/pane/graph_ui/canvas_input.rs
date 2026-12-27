//! [`CanvasGesture`]: what a press on the bare canvas means, the one place that precedence is
//! decided.

use palantir::{Modifiers, PointerButton, ShortcutMods};

use crate::gui::format::gesture_keys::GestureKeys;

/// The gesture a drag or a click on the bare canvas is. A scroll and a pinch go on beside each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CanvasGesture {
    Pan,
    /// Shift extends the selection, which the band reads.
    Select,
    /// Ctrl+LMB-drag or RMB-drag → wire breaker.
    Breaker(PointerButton),
    /// The breaker's chord plus Shift → tie line. `crates/darkroom/AGENTS.md`, "Wire ties", "The
    /// tie line is Shift+RMB-drag", holds the decision.
    Tie(PointerButton),
    NewNode,
    Deselect,
}

impl CanvasGesture {
    /// What a drag under `button` that began with `mods` held is.
    pub(crate) const fn of_drag(button: PointerButton, mods: Modifiers) -> Self {
        let shift = mods.contains(Modifiers::SHIFT);
        let cuts = match button {
            PointerButton::Middle => return Self::Pan,
            PointerButton::Right => true,
            PointerButton::Left => mods.contains(Modifiers::CTRL),
        };
        match (cuts, shift) {
            (true, true) => Self::Tie(button),
            (true, false) => Self::Breaker(button),
            (false, _) => Self::Select,
        }
    }

    /// What click `count` of a run under `button` is; `None` for the middle one. The first of a
    /// double click clears the selection.
    pub(crate) const fn of_click(button: PointerButton, count: u8) -> Option<Self> {
        match (button, count) {
            (PointerButton::Right, _) | (PointerButton::Left, 2) => Some(Self::NewNode),
            (PointerButton::Left, _) => Some(Self::Deselect),
            (PointerButton::Middle, _) => None,
        }
    }
}

/// What a bare-canvas gesture is reached by and what it does, as the reference and the status bar
/// show.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GestureHint {
    pub(crate) keys: GestureKeys,
    pub(crate) does: &'static str,
}

impl CanvasGesture {
    pub(crate) const ALL: [Self; 8] = [
        Self::Select,
        Self::Deselect,
        Self::NewNode,
        Self::Pan,
        Self::Breaker(PointerButton::Left),
        Self::Breaker(PointerButton::Right),
        Self::Tie(PointerButton::Left),
        Self::Tie(PointerButton::Right),
    ];

    /// The gesture's keys and what it does. Beside [`Self::of_drag`], so they change together.
    pub(crate) const fn hint(self) -> GestureHint {
        const SHIFT: ShortcutMods = ShortcutMods::SHIFT;
        const CTRL: ShortcutMods = ShortcutMods::CTRL;
        let (mods, pointer, does) = match self {
            Self::Select => (ShortcutMods::NONE, "drag", "Select with a band"),
            Self::Deselect => (ShortcutMods::NONE, "click", "Clear the selection"),
            Self::NewNode => (ShortcutMods::NONE, "double-click", "Add a node"),
            Self::Pan => (ShortcutMods::NONE, "middle-drag", "Pan"),
            Self::Breaker(PointerButton::Right) => {
                (ShortcutMods::NONE, "right-drag", "Cut the wires crossed")
            }
            Self::Breaker(_) => (CTRL, "drag", "Cut the wires crossed"),
            Self::Tie(PointerButton::Right) => (SHIFT, "right-drag", "Tie the wires crossed"),
            Self::Tie(_) => (CTRL.union(SHIFT), "drag", "Tie the wires crossed"),
        };
        GestureHint {
            keys: GestureKeys { mods, pointer },
            does,
        }
    }
}

#[cfg(test)]
mod tests {
    use palantir::{Modifiers, PointerButton, ShortcutMods};

    use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;

    /// Each gesture's hint names the button and the modifiers that give the gesture back.
    #[test]
    fn a_gestures_hint_is_what_starts_it() {
        for gesture in CanvasGesture::ALL {
            let hint = gesture.hint();
            assert!(!hint.does.is_empty(), "{gesture:?}");
            let mut held = Modifiers::NONE;
            held.set(Modifiers::CTRL, hint.keys.mods.contains(ShortcutMods::CTRL));
            held.set(
                Modifiers::SHIFT,
                hint.keys.mods.contains(ShortcutMods::SHIFT),
            );
            let drag = |button| Some(CanvasGesture::of_drag(button, held));
            let given = match hint.keys.pointer {
                "drag" => drag(PointerButton::Left),
                "right-drag" => drag(PointerButton::Right),
                "middle-drag" => drag(PointerButton::Middle),
                "click" => CanvasGesture::of_click(PointerButton::Left, 1),
                "double-click" => CanvasGesture::of_click(PointerButton::Left, 2),
                other => panic!("{gesture:?} names no pointer part: {other}"),
            };
            assert_eq!(given, Some(gesture));
        }
    }

    /// Shift alone leaves a left drag the band, no modifier keeps a middle drag from the pan, and
    /// Ctrl adds nothing to the right button's.
    #[test]
    fn a_drag_is_told_by_its_button_and_modifiers() {
        let (left, right, middle) = (
            PointerButton::Left,
            PointerButton::Right,
            PointerButton::Middle,
        );
        let both = Modifiers::CTRL | Modifiers::SHIFT;
        for (button, mods, gesture) in [
            (left, Modifiers::NONE, CanvasGesture::Select),
            (left, Modifiers::SHIFT, CanvasGesture::Select),
            (left, Modifiers::CTRL, CanvasGesture::Breaker(left)),
            (left, both, CanvasGesture::Tie(left)),
            (right, Modifiers::NONE, CanvasGesture::Breaker(right)),
            (right, Modifiers::CTRL, CanvasGesture::Breaker(right)),
            (right, Modifiers::SHIFT, CanvasGesture::Tie(right)),
            (right, both, CanvasGesture::Tie(right)),
            (middle, Modifiers::NONE, CanvasGesture::Pan),
            (middle, both, CanvasGesture::Pan),
        ] {
            assert_eq!(
                CanvasGesture::of_drag(button, mods),
                gesture,
                "{button:?} {mods:?}"
            );
        }
        // A third click of a run is a first again.
        for (button, count, gesture) in [
            (right, 1, Some(CanvasGesture::NewNode)),
            (left, 1, Some(CanvasGesture::Deselect)),
            (left, 2, Some(CanvasGesture::NewNode)),
            (left, 3, Some(CanvasGesture::Deselect)),
            (middle, 1, None),
        ] {
            assert_eq!(
                CanvasGesture::of_click(button, count),
                gesture,
                "{button:?} {count}"
            );
        }
    }
}
