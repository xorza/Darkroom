//! What a press on the bare canvas means, the one place that precedence is decided: [`CanvasDrag`]
//! and [`CanvasClick`]. A scroll and a pinch go on beside each.

use std::fmt;
use std::fmt::{Display, Formatter};

use palantir::{Modifiers, PointerButton, ShortcutMods};

/// What a drag on the bare canvas is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CanvasDrag {
    Pan,
    /// Shift extends the selection, which the band reads.
    Select,
    /// Ctrl+LMB-drag or RMB-drag → wire breaker.
    Breaker(PointerButton),
    /// The breaker's chord plus Shift → tie line. `crates/darkroom/AGENTS.md`, "Wire ties", "The
    /// tie line is Shift+RMB-drag", holds the decision.
    Tie(PointerButton),
}

/// What a click on the bare canvas is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CanvasClick {
    NewNode,
    Deselect,
}

/// The modifiers a pointer gesture holds and the pointer's part of it, as `Ctrl+Shift+drag`, or
/// `⇧⌘ drag` where the host writes a chord in symbols. The reference
/// reads it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GestureKeys {
    pub(crate) mods: ShortcutMods,
    /// The pointer's part: a click or a drag, and with which button.
    pub(crate) pointer: &'static str,
}

impl Display for GestureKeys {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.mods.gesture(self.pointer).fmt(f)
    }
}

/// What a bare-canvas gesture is reached by and what it does, as the reference shows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GestureHint {
    pub(crate) keys: GestureKeys,
    pub(crate) does: &'static str,
}

/// Every gesture of the bare canvas, in the order the reference lists them.
pub(crate) const HINTS: [GestureHint; 8] = [
    CanvasDrag::Select.hint(),
    CanvasClick::Deselect.hint(),
    CanvasClick::NewNode.hint(),
    CanvasDrag::Pan.hint(),
    CanvasDrag::Breaker(PointerButton::Left).hint(),
    CanvasDrag::Breaker(PointerButton::Right).hint(),
    CanvasDrag::Tie(PointerButton::Left).hint(),
    CanvasDrag::Tie(PointerButton::Right).hint(),
];

const SHIFT: ShortcutMods = ShortcutMods::SHIFT;
const CTRL: ShortcutMods = ShortcutMods::CTRL;

impl CanvasDrag {
    /// What a drag under `button` that began with `mods` held is.
    pub(crate) const fn of(button: PointerButton, mods: Modifiers) -> Self {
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

    /// Its keys and what it does. Beside [`Self::of`], so they change together.
    const fn hint(self) -> GestureHint {
        let (mods, pointer, does) = match self {
            Self::Select => (ShortcutMods::NONE, "drag", "Select with a band"),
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

impl CanvasClick {
    /// What click `count` of a run under `button` is; `None` for the middle one. The first of a
    /// double click clears the selection.
    pub(crate) const fn of(button: PointerButton, count: u8) -> Option<Self> {
        match (button, count) {
            (PointerButton::Right, _) | (PointerButton::Left, 2) => Some(Self::NewNode),
            (PointerButton::Left, _) => Some(Self::Deselect),
            (PointerButton::Middle, _) => None,
        }
    }

    /// Its keys and what it does. Beside [`Self::of`], so they change together.
    const fn hint(self) -> GestureHint {
        let (pointer, does) = match self {
            Self::Deselect => ("click", "Clear the selection"),
            Self::NewNode => ("double-click", "Add a node"),
        };
        GestureHint {
            keys: GestureKeys {
                mods: ShortcutMods::NONE,
                pointer,
            },
            does,
        }
    }
}

#[cfg(test)]
mod tests {
    use palantir::{Modifiers, PointerButton, ShortcutMods};

    use crate::gui::pane::graph_ui::canvas_input::{CanvasClick, CanvasDrag, HINTS};

    /// Each gesture's hint names the button and the modifiers that give the gesture back.
    #[test]
    fn a_gestures_hint_is_what_starts_it() {
        for hint in HINTS {
            let mut held = Modifiers::NONE;
            held.set(Modifiers::CTRL, hint.keys.mods.contains(ShortcutMods::CTRL));
            held.set(
                Modifiers::SHIFT,
                hint.keys.mods.contains(ShortcutMods::SHIFT),
            );
            let drag = |button| CanvasDrag::of(button, held).hint();
            let click = |count| CanvasClick::of(PointerButton::Left, count).unwrap().hint();
            let given = match hint.keys.pointer {
                "drag" => drag(PointerButton::Left),
                "right-drag" => drag(PointerButton::Right),
                "middle-drag" => drag(PointerButton::Middle),
                "click" => click(1),
                "double-click" => click(2),
                other => panic!("{hint:?} names no pointer part: {other}"),
            };
            assert!(!hint.does.is_empty());
            assert_eq!(given.does, hint.does);
            assert_eq!(given.keys.to_string(), hint.keys.to_string());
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
            (left, Modifiers::NONE, CanvasDrag::Select),
            (left, Modifiers::SHIFT, CanvasDrag::Select),
            (left, Modifiers::CTRL, CanvasDrag::Breaker(left)),
            (left, both, CanvasDrag::Tie(left)),
            (right, Modifiers::NONE, CanvasDrag::Breaker(right)),
            (right, Modifiers::CTRL, CanvasDrag::Breaker(right)),
            (right, Modifiers::SHIFT, CanvasDrag::Tie(right)),
            (right, both, CanvasDrag::Tie(right)),
            (middle, Modifiers::NONE, CanvasDrag::Pan),
            (middle, both, CanvasDrag::Pan),
        ] {
            assert_eq!(CanvasDrag::of(button, mods), gesture, "{button:?} {mods:?}");
        }
        // A third click of a run is a first again.
        for (button, count, gesture) in [
            (right, 1, Some(CanvasClick::NewNode)),
            (left, 1, Some(CanvasClick::Deselect)),
            (left, 2, Some(CanvasClick::NewNode)),
            (left, 3, Some(CanvasClick::Deselect)),
            (middle, 1, None),
        ] {
            assert_eq!(
                CanvasClick::of(button, count),
                gesture,
                "{button:?} {count}"
            );
        }
    }
}
