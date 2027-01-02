//! The tools' inputs as an agent writes them, and their conversion to the driver's types. The
//! JSON shape is this crate's: the driver's types carry no schema.

use std::fmt;
use std::num::NonZeroU32;
use std::path::PathBuf;

use common::JsonSchema;
use common::json_schema::{Definitions, Schema};
use darkroom::DialogAnswer;
use darkroom::driver::OpenMode;
use darkroom::driver::action::{Action, Play};
use darkroom::driver::locator::{EditorTarget, Locator, Side};
use darkroom::driver::shot::EditorRegion;
use darkroom::driver::state::Detail;
use glam::Vec2;
use palantir::PlayStep as PalantirAction;
use palantir::{PointerButton, Rect, Shortcut, ShortcutMods, WheelDelta, ZoomFactor};
use serde::Deserialize;

/// The longer side of a shot when the call names none: enough to read a node's labels in a
/// whole window, at about 1,300 tokens for a 16:10 picture.
pub(crate) const MAX_SIDE: NonZeroU32 = NonZeroU32::new(1280).expect("1280 is not 0");
pub(crate) const UI_LIMIT: usize = 50;
pub(crate) const RUN_TIMEOUT_S: f32 = 60.0;
/// An hour, past any run an agent waits for in one call.
pub(crate) const RUN_TIMEOUT_S_MAX: f32 = 3600.0;
/// Ten seconds of frames, as each step waits for one: past any drag that shows a move on its way.
pub(crate) const DRAG_STEPS_MAX: u32 = 600;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct OpenParams {
    /// The `.darkroom` or `.darkroomz` document to open, absolute or relative to the server's
    /// working directory; absent, a new unsaved document, which File ▸ Save As names.
    pub(crate) project: Option<PathBuf>,
    /// Copy the project's folder into the session's own temporary directory and open the copy, so
    /// nothing the session does reaches the original. By default the project opens where it is,
    /// as a person's Open does.
    #[serde(default)]
    pub(crate) copy: bool,
}

impl OpenParams {
    pub(crate) const fn mode(&self) -> OpenMode {
        if self.copy {
            OpenMode::Copy
        } else {
            OpenMode::InPlace
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActParams {
    /// The steps, played in order; the editor settles after each. The first to fail stops the rest.
    pub(crate) actions: Vec<ActionParam>,
    /// A shot to take after the last action.
    pub(crate) shot: Option<ShotParams>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct StateParams {
    /// `concise` (the default): each graph's nodes and selection, the focus, the notes and the
    /// undo. `detailed` adds each node's id, ports, bindings, events and run status, and each
    /// graph's wires, event wires and camera.
    #[serde(default)]
    pub(crate) detail: DetailParam,
    /// Only the nodes whose name contains this, and the wires with one at either end.
    pub(crate) nodes: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UiParams {
    /// Only the widgets whose text contains this, ignoring case.
    pub(crate) filter: Option<String>,
    /// The most widgets to list; the reply says how many it left out.
    pub(crate) limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShotParams {
    /// What to picture; the whole window by default.
    #[serde(default)]
    pub(crate) region: RegionParam,
    /// The picture's longer side at most, in pixels.
    pub(crate) max_side: Option<NonZeroU32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WaitRunParams {
    /// Seconds to wait for the run.
    pub(crate) timeout_s: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DetailParam {
    #[default]
    Concise,
    Detailed,
}

/// One step of input.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ActionParam {
    /// Move the pointer there.
    Hover(LocatorParam),
    /// Press and release a button there.
    Click {
        at: LocatorParam,
        #[serde(default)]
        button: ButtonParam,
        /// Modifiers held through the click.
        #[serde(default)]
        mods: Vec<ModParam>,
    },
    /// Two left clicks there, as one double click.
    DoubleClick(LocatorParam),
    /// Press at `from`, move to `to`, release there.
    Drag {
        from: LocatorParam,
        to: LocatorParam,
        #[serde(default)]
        button: ButtonParam,
        #[serde(default)]
        mods: Vec<ModParam>,
        /// Pointer moves on the way, at least 1.
        steps: Option<NonZeroU32>,
    },
    /// Scroll there by `delta` logical pixels, as a touchpad does; a positive `y` scrolls content
    /// down.
    Scroll {
        at: LocatorParam,
        delta: [Finite; 2],
    },
    /// Pinch there by `factor`; above 1 zooms in.
    Pinch { at: LocatorParam, factor: f32 },
    /// One key chord: modifiers and one key joined by `+`, as `ctrl+z`, `shift+delete`, `enter`,
    /// `escape`, `f2` or `a`. `ctrl` is Cmd on macOS.
    Key(String),
    /// Type text into the focused field, committed whole as an input method commits it.
    Type(String),
    /// The answer the next file dialog this act opens gets. Queue it before the action that opens
    /// the dialog.
    Answer(AnswerParam),
    /// Lose the GPU device, as a GPU hang or a driver reset does, to see the editor recover: it
    /// paints whole on a new device before the next action. In the window, every window of the
    /// app loses it.
    LoseDevice,
}

/// A place in the window: by what the editor shows first, by text next, by position last. A node,
/// title, port or text that another widget covers is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum LocatorParam {
    /// A node's body, by its name or its id.
    Node(String),
    /// A node's title bar, by its name or id: drag it to move the node, double-click to rename.
    Header(String),
    /// A port's glyph: the node by name or id, the side, the port by name or index.
    Port {
        node: String,
        side: SideParam,
        port: String,
    },
    /// A point of the graph canvas, `[x, y]` in the coordinates nodes are placed in.
    World([Finite; 2]),
    /// The one visible interactive widget whose text is exactly this: a button, a menu item, a
    /// tab, a field.
    Text(String),
    /// A point of the window, `[x, y]` in logical pixels.
    Screen([Finite; 2]),
    /// Another locator's point, moved by `[dx, dy]` logical pixels.
    Offset { of: Box<Self>, by: [Finite; 2] },
    /// The match at `index`, from 0, of a locator that matches several, in the order an ambiguity
    /// error lists them.
    Nth { of: Box<Self>, index: usize },
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SideParam {
    In,
    Out,
    /// The events the node fires, which an event wire leaves.
    Event,
    /// Where an event wire lands: the node's own, named `trigger`, or an `Outputs` node's, each
    /// named as its event.
    Trigger,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ButtonParam {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModParam {
    /// Cmd on macOS.
    Ctrl,
    Shift,
    Alt,
    Meta,
}

/// A file dialog's answer.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AnswerParam {
    /// One path, for every dialog but a pick of several files.
    Path(PathBuf),
    /// The paths of a pick of several files.
    Paths(Vec<PathBuf>),
    /// The user closed the dialog.
    Cancel,
}

/// What a shot pictures.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum RegionParam {
    #[default]
    Window,
    /// The pane whose visible tab has this name, with its tab strip.
    Pane(String),
    /// A node by name or id, with a 24 px margin.
    Node(String),
    /// A rect of the canvas, `[x, y, w, h]` in the coordinates nodes are placed in.
    World([Finite; 4]),
    /// The match at `index`, from 0, of a pane or a node several have the name of, in the order an
    /// ambiguity error lists them.
    Nth { of: NamedRegionParam, index: usize },
}

/// A region of a shot that has a name, which several places can share.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum NamedRegionParam {
    /// The pane whose visible tab has this name, with its tab strip.
    Pane(String),
    /// A node by name or id, with a 24 px margin.
    Node(String),
}

/// A number an `f32` holds. JSON's `1e39` reads as infinity there, which no coordinate is.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(try_from = "f32")]
pub(crate) struct Finite(f32);

impl TryFrom<f32> for Finite {
    type Error = &'static str;

    fn try_from(value: f32) -> Result<Self, &'static str> {
        if value.is_finite() {
            Ok(Self(value))
        } else {
            Err("a number is past what a 32-bit float holds, about 3.4e38")
        }
    }
}

impl JsonSchema for Finite {
    fn define(defs: &mut Definitions) -> Schema {
        f32::define(defs)
    }
}

/// Why an argument that reads as JSON is no input.
#[derive(Debug)]
pub(crate) enum ParamError {
    BadChord { chord: String },
    BadPinch { factor: f32 },
    TooManySteps { steps: NonZeroU32 },
}

impl fmt::Display for ParamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadChord { chord } => write!(
                f,
                "'{chord}' is not a key chord: write modifiers and one key joined by '+', as \
                 ctrl+shift+z, enter, escape, f2, delete or a single character"
            ),
            Self::BadPinch { factor } => write!(
                f,
                "a pinch factor of {factor} zooms nowhere; give a positive one, above 1 to zoom in"
            ),
            Self::TooManySteps { steps } => write!(
                f,
                "a drag of {steps} steps is over the {DRAG_STEPS_MAX} one may take; each is a frame"
            ),
        }
    }
}

impl From<DetailParam> for Detail {
    fn from(detail: DetailParam) -> Self {
        match detail {
            DetailParam::Concise => Self::Concise,
            DetailParam::Detailed => Self::Detailed,
        }
    }
}

/// What no input can be is refused here, before any of its batch plays.
impl TryFrom<ActionParam> for Action {
    type Error = ParamError;

    fn try_from(action: ActionParam) -> Result<Self, ParamError> {
        let play = |action: Play| Ok(Self::Play(action));
        match action {
            ActionParam::Hover(at) => play(Play::Hover(at.into())),
            ActionParam::Click { at, button, mods } => play(Play::Click {
                at: at.into(),
                button: button.into(),
                mods: modifiers(&mods),
            }),
            ActionParam::DoubleClick(at) => play(Play::DoubleClick(at.into())),
            ActionParam::Drag {
                from,
                to,
                button,
                mods,
                steps,
            } => {
                let steps = steps.unwrap_or(PalantirAction::DRAG_STEPS);
                if steps.get() > DRAG_STEPS_MAX {
                    return Err(ParamError::TooManySteps { steps });
                }
                play(Play::Drag {
                    from: from.into(),
                    to: to.into(),
                    button: button.into(),
                    mods: modifiers(&mods),
                    steps,
                })
            }
            ActionParam::Scroll { at, delta } => play(Play::Scroll {
                at: at.into(),
                delta: WheelDelta::pixels(vec2(delta)),
            }),
            ActionParam::Pinch { at, factor } => play(Play::Pinch {
                at: at.into(),
                factor: ZoomFactor::new(factor).ok_or(ParamError::BadPinch { factor })?,
            }),
            ActionParam::Key(chord) => {
                let shortcut = chord
                    .parse::<Shortcut>()
                    .map_err(|_| ParamError::BadChord { chord })?;
                play(Play::Key(shortcut))
            }
            ActionParam::Type(text) => play(Play::InsertText(text)),
            ActionParam::Answer(answer) => Ok(Self::Answer(answer.into())),
            ActionParam::LoseDevice => Ok(Self::LoseDevice),
        }
    }
}

impl From<LocatorParam> for Locator {
    fn from(locator: LocatorParam) -> Self {
        match locator {
            LocatorParam::Node(node) => Self::app(EditorTarget::Node(node)),
            LocatorParam::Header(node) => Self::app(EditorTarget::NodeHeader(node)),
            LocatorParam::Port { node, side, port } => Self::app(EditorTarget::Port {
                node,
                side: match side {
                    SideParam::In => Side::In,
                    SideParam::Out => Side::Out,
                    SideParam::Event => Side::Event,
                    SideParam::Trigger => Side::Trigger,
                },
                port,
            }),
            LocatorParam::World(point) => Self::app(EditorTarget::World(vec2(point))),
            LocatorParam::Text(text) => Self::text(text),
            LocatorParam::Screen(point) => Self::point(vec2(point)),
            LocatorParam::Offset { of, by } => Self::from(*of).with_offset(vec2(by)),
            LocatorParam::Nth { of, index } => Self::from(*of).with_nth(index),
        }
    }
}

impl From<ButtonParam> for PointerButton {
    fn from(button: ButtonParam) -> Self {
        match button {
            ButtonParam::Left => Self::Left,
            ButtonParam::Right => Self::Right,
            ButtonParam::Middle => Self::Middle,
        }
    }
}

impl From<AnswerParam> for DialogAnswer {
    fn from(answer: AnswerParam) -> Self {
        match answer {
            AnswerParam::Path(path) => Self::Path(path),
            AnswerParam::Paths(paths) => Self::Paths(paths),
            AnswerParam::Cancel => Self::Cancel,
        }
    }
}

impl From<RegionParam> for EditorRegion {
    fn from(region: RegionParam) -> Self {
        match region {
            RegionParam::Window => Self::Window,
            RegionParam::Pane(name) => Self::Pane { name, nth: None },
            RegionParam::Node(node) => Self::Node { node, nth: None },
            RegionParam::World(rect) => {
                let [x, y, w, h] = rect.map(|Finite(v)| v);
                Self::World(Rect::new(x, y, w, h))
            }
            RegionParam::Nth { of, index } => {
                let nth = Some(index);
                match of {
                    NamedRegionParam::Pane(name) => Self::Pane { name, nth },
                    NamedRegionParam::Node(node) => Self::Node { node, nth },
                }
            }
        }
    }
}

fn vec2(xy: [Finite; 2]) -> Vec2 {
    Vec2::from(xy.map(|Finite(v)| v))
}

fn modifiers(mods: &[ModParam]) -> ShortcutMods {
    let mut held = ShortcutMods::NONE;
    for modifier in mods {
        match modifier {
            ModParam::Ctrl => held.insert(ShortcutMods::CTRL),
            ModParam::Shift => held.insert(ShortcutMods::SHIFT),
            ModParam::Alt => held.insert(ShortcutMods::ALT),
            ModParam::Meta => held.insert(ShortcutMods::META),
        }
    }
    held
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use darkroom::DialogAnswer;
    use darkroom::driver::action::{Action, Play};
    use darkroom::driver::locator::{EditorTarget, Locator, Side};
    use darkroom::driver::shot::EditorRegion;
    use glam::Vec2;
    use palantir::PlayStep as PalantirAction;
    use palantir::{PointerButton, Rect, ShortcutMods, WheelDelta, ZoomFactor};
    use serde_json::{Value, json};

    use crate::mcp::params::{ActionParam, RegionParam, ShotParams};

    /// Each way to write a place, as the hover there.
    #[test]
    fn a_locator_reads_as_the_place_it_names() {
        let node = |name: &str| Locator::app(EditorTarget::Node(name.to_owned()));
        for (written, read) in [
            (json!({ "node": "Blur" }), node("Blur")),
            (
                json!({ "header": "Blur" }),
                Locator::app(EditorTarget::NodeHeader("Blur".to_owned())),
            ),
            (
                json!({ "port": { "node": "Blur", "side": "in", "port": "Image" } }),
                Locator::app(EditorTarget::Port {
                    node: "Blur".to_owned(),
                    side: Side::In,
                    port: "Image".to_owned(),
                }),
            ),
            (
                json!({ "port": { "node": "Blur", "side": "out", "port": "0" } }),
                Locator::app(EditorTarget::Port {
                    node: "Blur".to_owned(),
                    side: Side::Out,
                    port: "0".to_owned(),
                }),
            ),
            (
                json!({ "port": { "node": "Timer", "side": "event", "port": "Tick" } }),
                Locator::app(EditorTarget::Port {
                    node: "Timer".to_owned(),
                    side: Side::Event,
                    port: "Tick".to_owned(),
                }),
            ),
            (
                json!({ "port": { "node": "Print", "side": "trigger", "port": "trigger" } }),
                Locator::app(EditorTarget::Port {
                    node: "Print".to_owned(),
                    side: Side::Trigger,
                    port: "trigger".to_owned(),
                }),
            ),
            (
                json!({ "world": [1.0, 2.0] }),
                Locator::app(EditorTarget::World(Vec2::new(1.0, 2.0))),
            ),
            (json!({ "text": "Save" }), Locator::text("Save")),
            (
                json!({ "screen": [1.0, 2.0] }),
                Locator::point(Vec2::new(1.0, 2.0)),
            ),
            (
                json!({ "offset": { "of": { "node": "Blur" }, "by": [3.0, 4.0] } }),
                node("Blur").with_offset(Vec2::new(3.0, 4.0)),
            ),
            (
                json!({ "nth": { "of": { "node": "Blur" }, "index": 2 } }),
                node("Blur").with_nth(2),
            ),
        ] {
            let param: ActionParam = serde_json::from_value(json!({ "hover": written })).unwrap();
            assert_eq!(
                Action::try_from(param).unwrap(),
                Action::Play(Play::Hover(read))
            );
        }
    }

    /// Each action as an agent writes it, with every optional field given and with all left out.
    #[test]
    fn an_action_reads_as_the_step_it_names() {
        let at = |x: f32, y: f32| Locator::point(Vec2::new(x, y));
        for (written, read) in [
            (
                json!({ "click": {
                    "at": { "screen": [1.0, 2.0] }, "button": "middle", "mods": ["ctrl", "alt"],
                } }),
                Action::Play(Play::Click {
                    at: at(1.0, 2.0),
                    button: PointerButton::Middle,
                    mods: ShortcutMods::CTRL | ShortcutMods::ALT,
                }),
            ),
            (
                json!({ "click": { "at": { "screen": [1.0, 2.0] } } }),
                Action::Play(Play::Click {
                    at: at(1.0, 2.0),
                    button: PointerButton::Left,
                    mods: ShortcutMods::NONE,
                }),
            ),
            (
                json!({ "double_click": { "screen": [1.0, 2.0] } }),
                Action::Play(Play::DoubleClick(at(1.0, 2.0))),
            ),
            (
                json!({ "drag": {
                    "from": { "screen": [1.0, 2.0] }, "to": { "screen": [3.0, 4.0] },
                    "button": "right", "mods": ["shift", "meta"], "steps": 600,
                } }),
                Action::Play(Play::Drag {
                    from: at(1.0, 2.0),
                    to: at(3.0, 4.0),
                    button: PointerButton::Right,
                    mods: ShortcutMods::SHIFT | ShortcutMods::META,
                    steps: 600.try_into().unwrap(),
                }),
            ),
            (
                json!({ "drag": {
                    "from": { "screen": [1.0, 2.0] }, "to": { "screen": [3.0, 4.0] },
                } }),
                Action::Play(Play::Drag {
                    from: at(1.0, 2.0),
                    to: at(3.0, 4.0),
                    button: PointerButton::Left,
                    mods: ShortcutMods::NONE,
                    steps: PalantirAction::DRAG_STEPS,
                }),
            ),
            (
                json!({ "scroll": { "at": { "screen": [1.0, 2.0] }, "delta": [5.0, 7.0] } }),
                Action::Play(Play::Scroll {
                    at: at(1.0, 2.0),
                    delta: WheelDelta::pixels(Vec2::new(5.0, 7.0)),
                }),
            ),
            (
                json!({ "pinch": { "at": { "screen": [1.0, 2.0] }, "factor": 1.5 } }),
                Action::Play(Play::Pinch {
                    at: at(1.0, 2.0),
                    factor: ZoomFactor::new(1.5).unwrap(),
                }),
            ),
            (
                json!({ "key": "ctrl+shift+z" }),
                Action::Play(Play::Key("ctrl+shift+z".parse().unwrap())),
            ),
            (
                json!({ "type": "text" }),
                Action::Play(Play::InsertText("text".to_owned())),
            ),
            (
                json!({ "answer": { "path": "/a" } }),
                Action::Answer(DialogAnswer::Path(PathBuf::from("/a"))),
            ),
            (
                json!({ "answer": { "paths": ["/a", "/b"] } }),
                Action::Answer(DialogAnswer::Paths(["/a", "/b"].map(PathBuf::from).into())),
            ),
            (
                json!({ "answer": "cancel" }),
                Action::Answer(DialogAnswer::Cancel),
            ),
            (json!("lose_device"), Action::LoseDevice),
        ] {
            let param: ActionParam = serde_json::from_value(written).unwrap();
            assert_eq!(Action::try_from(param).unwrap(), read);
        }
    }

    #[test]
    fn a_region_reads_as_what_it_pictures() {
        for (written, read) in [
            (json!("window"), EditorRegion::Window),
            (
                json!({ "pane": "Main" }),
                EditorRegion::Pane {
                    name: "Main".to_owned(),
                    nth: None,
                },
            ),
            (
                json!({ "node": "Blur" }),
                EditorRegion::Node {
                    node: "Blur".to_owned(),
                    nth: None,
                },
            ),
            (
                json!({ "world": [1.0, 2.0, 3.0, 4.0] }),
                EditorRegion::World(Rect::new(1.0, 2.0, 3.0, 4.0)),
            ),
            (
                json!({ "nth": { "of": { "pane": "Main" }, "index": 1 } }),
                EditorRegion::Pane {
                    name: "Main".to_owned(),
                    nth: Some(1),
                },
            ),
            (
                json!({ "nth": { "of": { "node": "Blur" }, "index": 0 } }),
                EditorRegion::Node {
                    node: "Blur".to_owned(),
                    nth: Some(0),
                },
            ),
        ] {
            let param: RegionParam = serde_json::from_value(written).unwrap();
            assert_eq!(EditorRegion::from(param), read);
        }
        // There is one window and one rect of the canvas, so neither has an index.
        let window = json!({ "nth": { "of": "window", "index": 0 } });
        assert_eq!(
            serde_json::from_value::<RegionParam>(window)
                .unwrap_err()
                .to_string(),
            "unknown variant `window`, expected `pane` or `node`"
        );
    }

    /// `f32::MAX` is about 3.4028e38: each coordinate takes 3e38 and refuses 1e39, which an `f32`
    /// reads as infinity. A picture has a side of at least one pixel.
    #[test]
    fn a_number_no_input_holds_does_not_read() {
        let action = |action: Value| serde_json::from_value::<ActionParam>(action).err();
        let shot = |shot: Value| serde_json::from_value::<ShotParams>(shot).err();
        let at = json!({ "screen": [1.0, 2.0] });
        let written = |v: f64| {
            [
                action(json!({ "hover": { "world": [v, 0.0] } })),
                action(json!({ "hover": { "screen": [0.0, v] } })),
                action(json!({ "hover": { "offset": { "of": at, "by": [v, 0.0] } } })),
                action(json!({ "scroll": { "at": at, "delta": [0.0, v] } })),
                shot(json!({ "region": { "world": [0.0, 0.0, v, 1.0] } })),
            ]
        };
        for read in written(3e38) {
            assert!(read.is_none(), "{read:?}");
        }
        for v in [1e39, -1e39] {
            for refused in written(v) {
                assert_eq!(
                    refused.unwrap().to_string(),
                    "a number is past what a 32-bit float holds, about 3.4e38"
                );
            }
        }
        assert!(shot(json!({ "max_side": 1 })).is_none());
        assert_eq!(
            shot(json!({ "max_side": 0 })).unwrap().to_string(),
            "invalid value: integer `0`, expected a nonzero u32"
        );
    }
}
