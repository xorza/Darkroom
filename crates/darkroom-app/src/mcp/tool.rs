//! [`Tool`]: the editor's tools, and the [`Call`] of one, run on the editor's thread.

use std::path::PathBuf;
use std::time::Duration;

use common::ErrorChain;
use common::json_schema::RootSchema;
use darkroom::driver::Driver;
use darkroom::driver::action::Action;
use darkroom::driver::error::{ActFailure, DriverError};
use darkroom::driver::shot::{EditorRegion, LegendNode};
use darkroom::driver::shot_files::SHOTS_KEPT;
use darkroom::driver::state::{Detail, NODE_LIMIT, State, WIRE_LIMIT};
use glam::UVec2;
use palantir::PlayStep as PalantirAction;
use serde::{Deserialize as _, Serialize};
use serde_json::{Map, Value};

use crate::mcp::content::Content;
use crate::mcp::params::{
    ActParams, DRAG_STEPS_MAX, MAX_SIDE, OpenParams, RUN_TIMEOUT_S, RUN_TIMEOUT_S_MAX, ShotParams,
    StateParams, UI_LIMIT, UiParams, WaitRunParams,
};
use crate::mcp::session_thread::ToolError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Act,
    Open,
    Shot,
    State,
    Ui,
    WaitRun,
}

/// A call of a [`Tool`] with its arguments read.
#[derive(Debug)]
pub(crate) enum Call {
    Act(ActParams),
    Open(OpenParams),
    Shot(ShotParams),
    State(StateParams),
    Ui(UiParams),
    WaitRun(WaitRunParams),
}

#[derive(Debug, Serialize)]
struct Opened {
    /// The commit the server was built from, and whether the tree differed: a server older than
    /// the source says so here.
    build: &'static str,
    /// Where this session's copy, saves and shots live.
    session_dir: PathBuf,
    state: State,
}

#[derive(Debug, Serialize)]
struct ShotLegend<'a> {
    path: &'a PathBuf,
    /// `[width, height]` of the picture.
    size: UVec2,
    nodes: &'a [LegendNode],
}

impl Tool {
    pub(crate) const ALL: [Self; 6] = [
        Self::Act,
        Self::Open,
        Self::Shot,
        Self::State,
        Self::Ui,
        Self::WaitRun,
    ];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Act => "darkroom_act",
            Self::Open => "darkroom_open",
            Self::Shot => "darkroom_shot",
            Self::State => "darkroom_state",
            Self::Ui => "darkroom_ui",
            Self::WaitRun => "darkroom_wait_run",
        }
    }

    /// What the tool does and answers, with its defaults and an example.
    pub(crate) fn description(self) -> String {
        match self {
            Self::State => format!(
                "The editor as text: the open document, whether it has unsaved edits, whether an \
                 undo is possible, each graph (the main graph first, then each compound, the \
                 active one marked) with each of its nodes by name with its rect on screen and \
                 its selection, the focus, the notes the window shows, each an error or a \
                 warning, and the warnings and errors logged since the last call. detailed adds each node's id, ports, bindings, events, \
                 triggers and run status and whether it is disabled, and each graph's wires, \
                 event wires and camera. nodes keeps the nodes whose name contains it and the \
                 wires with one at either end. The answer lists at most {NODE_LIMIT} nodes and \
                 {WIRE_LIMIT} wires, the active graph's first, and each list says how many it \
                 omitted. Example: \
                 {{\"detail\": \"detailed\", \"nodes\": \"Blur\"}}"
            ),
            Self::Open => "Open a .darkroom or .darkroomz project in the editor, in place of the \
                 open document; with no project, a new unsaved document, which a Save As names. A \
                 project that does not open leaves the open document as it was. The project opens \
                 where it is, so saves reach the original; copy opens a copy of its folder in the \
                 session's own temporary directory instead, so nothing the session does reaches \
                 the original. Answers with the build the server runs, the session directory, and the \
                 editor's state. Example: \
                 {\"project\": \"crates/darkroom/sample/sample.darkroom\"}"
                .to_owned(),
            Self::Act => format!(
                "Play input into the editor: clicks, double clicks, drags, scrolls, pinches, key \
                 chords, typed text, the answers file dialogs take, and a GPU device loss, \
                 \"lose_device\", to see the editor recover. The editor settles after each \
                 action; the first that fails stops the rest, a cancelled call stops before its \
                 next one, and one that quits the editor ends the session and the server. A drag \
                 takes {DRAG_STEPS} steps on its way unless steps says, at most {DRAG_STEPS_MAX}. \
                 An answer is for a dialog of the same call: one no dialog took is dropped and \
                 counted in unused_answers. Name each place with a locator: node, header, port, \
                 text, world, screen, offset or nth. An event wire goes from a port of side event \
                 to one of side trigger. Answers with the selection, the dirty flag and the \
                 focus, and with a shot when one is asked. Example: {{\"actions\": \
                 [{{\"click\": {{\"at\": {{\"node\": \"Blur\"}}}}}}, {{\"drag\": {{\"from\": \
                 {{\"port\": {{\"node\": \"Load Image\", \"side\": \"out\", \"port\": \
                 \"Image\"}}}}, \"to\": {{\"port\": {{\"node\": \"Blur\", \"side\": \"in\", \
                 \"port\": \"Image\"}}}}}}}}, {{\"key\": \"ctrl+s\"}}], \"shot\": {{\"region\": \
                 {{\"node\": \"Blur\"}}}}}}",
                DRAG_STEPS = PalantirAction::DRAG_STEPS,
            ),
            Self::Ui => format!(
                "The visible widgets that take input, in paint order: each one's text, its rect \
                 in logical pixels, and whether it clicks, drags, takes the focus or is disabled. \
                 A node's controls show while the pointer is over it or it is selected: hover it \
                 first. \
                 Use it to find the text a text locator names. filter keeps the widgets whose \
                 text contains it, ignoring case; limit caps the list, at {UI_LIMIT} by default, \
                 and the answer says how many it omitted. Example: {{\"filter\": \"save\"}}"
            ),
            Self::Shot => format!(
                "A picture of the editor as a user's screenshot gives it: the window, the \
                 default, a pane by its tab's name, a node by name with a margin, or a rect of \
                 the canvas; nth picks one of several with the name. It is scaled so that its \
                 longer side is at most max_side pixels, {MAX_SIDE} by default, and comes with a \
                 legend of each visible node and port of each graph on screen at its rect in the \
                 picture's pixels, so a point seen in it becomes a locator. It is written to path too, where the last {SHOTS_KEPT} shots \
                 stay. Read darkroom_state first: text costs fewer tokens. Example: \
                 {{\"region\": {{\"node\": \"Blur\"}}, \"max_side\": 800}}"
            ),
            Self::WaitRun => format!(
                "Wait until the run a darkroom_act or darkroom_open started last on the editor's \
                 worker has finished and the editor settles, for at most timeout_s seconds, \
                 {RUN_TIMEOUT_S} by default and up to {RUN_TIMEOUT_S_MAX}; a run that finished \
                 already answers at once, and with none started since the last wait the answer is \
                 an error that says so. An open runs the previews in Run on Change; else start \
                 the run in a darkroom_act, as with Run in the top bar, Run to Selected Node in \
                 a node's menu or ctrl+r. Example: {{\"timeout_s\": 120}}"
            ),
        }
    }

    pub(crate) fn schema(self) -> RootSchema {
        match self {
            Self::Act => RootSchema::of::<ActParams>(),
            Self::Open => RootSchema::of::<OpenParams>(),
            Self::Shot => RootSchema::of::<ShotParams>(),
            Self::State => RootSchema::of::<StateParams>(),
            Self::Ui => RootSchema::of::<UiParams>(),
            Self::WaitRun => RootSchema::of::<WaitRunParams>(),
        }
    }

    /// The call `arguments` ask of this tool.
    pub(crate) fn call(self, arguments: Map<String, Value>) -> Result<Call, serde_json::Error> {
        let arguments = Value::Object(arguments);
        Ok(match self {
            Self::Act => Call::Act(ActParams::deserialize(arguments)?),
            Self::Open => Call::Open(OpenParams::deserialize(arguments)?),
            Self::Shot => Call::Shot(ShotParams::deserialize(arguments)?),
            Self::State => Call::State(StateParams::deserialize(arguments)?),
            Self::Ui => Call::Ui(UiParams::deserialize(arguments)?),
            Self::WaitRun => Call::WaitRun(WaitRunParams::deserialize(arguments)?),
        })
    }
}

impl Call {
    /// Run this on `driver`; a long one stops once `given_up` answers that no one waits for it.
    pub(crate) fn run(
        self,
        driver: &mut Driver,
        given_up: &dyn Fn() -> bool,
    ) -> Result<Vec<Content>, ToolError> {
        match self {
            Self::Act(params) => act(driver, params, given_up),
            Self::Open(params) => open(driver, &params),
            Self::Shot(params) => shot(driver, params),
            Self::State(params) => {
                let state = driver.state(params.detail.into(), params.nodes.as_deref())?;
                Ok(vec![json(&state)?])
            }
            Self::Ui(params) => {
                let limit = params.limit.unwrap_or(UI_LIMIT);
                let ui = driver.ui(params.filter.as_deref(), limit)?;
                Ok(vec![json(&ui)?])
            }
            Self::WaitRun(params) => wait_run(driver, &params, given_up),
        }
    }
}

/// Open the project, or a new document for none, in place of the open one.
fn open(driver: &mut Driver, params: &OpenParams) -> Result<Vec<Content>, ToolError> {
    match &params.project {
        Some(project) => driver.open(project, params.mode())?,
        None => driver.new_document()?,
    }
    let opened = Opened {
        build: env!("DARKROOM_BUILD"),
        session_dir: driver.session_dir().to_path_buf(),
        state: driver.state(Detail::Concise, None)?,
    };
    Ok(vec![json(&opened)?])
}

fn act(
    driver: &mut Driver,
    params: ActParams,
    given_up: &dyn Fn() -> bool,
) -> Result<Vec<Content>, ToolError> {
    let actions = params
        .actions
        .into_iter()
        .map(Action::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let count = actions.len();
    let report = match driver.act(&actions, given_up) {
        Ok(report) => report,
        Err(ActFailure {
            ran,
            error: DriverError::Quit,
        }) => {
            return Ok(vec![Content::Text(format!(
                "The editor quit at action {} of {count}, and the session is closed; the actions \
                 after it did not run.",
                (ran + 1).min(count)
            ))]);
        }
        Err(ActFailure { ran, error }) if ran < count => {
            return Err(ToolError(format!(
                "action {} of {count} failed, and the ones before it ran: {}",
                ran + 1,
                ErrorChain::new(&error)
            )));
        }
        Err(ActFailure { error, .. }) => {
            return Err(ToolError(format!(
                "the {count} actions ran, and reading the editor after them failed: {}",
                ErrorChain::new(&error)
            )));
        }
    };
    let mut content = vec![json(&report)?];
    if let Some(params) = params.shot {
        // The actions ran whatever the shot does: their report stays, so the agent does not play
        // them again.
        match shot(driver, params) {
            Ok(shot) => content.extend(shot),
            Err(ToolError(message)) => content.push(Content::Text(format!(
                "The actions ran; the shot after them failed: {message}"
            ))),
        }
    }
    Ok(content)
}

fn wait_run(
    driver: &mut Driver,
    params: &WaitRunParams,
    given_up: &dyn Fn() -> bool,
) -> Result<Vec<Content>, ToolError> {
    let seconds = params.timeout_s.unwrap_or(RUN_TIMEOUT_S);
    if !(0.0..=RUN_TIMEOUT_S_MAX).contains(&seconds) {
        return Err(ToolError(format!(
            "timeout_s is {seconds}; give a number of seconds from 0 to {RUN_TIMEOUT_S_MAX}"
        )));
    }
    driver.wait_run(Duration::from_secs_f32(seconds), given_up)?;
    Ok(vec![json(&driver.state(Detail::Concise, None)?)?])
}

fn shot(driver: &mut Driver, params: ShotParams) -> Result<Vec<Content>, ToolError> {
    let max_side = params.max_side.unwrap_or(MAX_SIDE);
    let shot = driver.shot(&EditorRegion::from(params.region), max_side)?;
    let legend = json(&ShotLegend {
        path: &shot.path,
        size: shot.size,
        nodes: &shot.legend,
    })?;
    Ok(vec![Content::Png(shot.png), legend])
}

fn json(value: &impl Serialize) -> Result<Content, ToolError> {
    serde_json::to_string(value)
        .map(Content::Text)
        .map_err(|error| ToolError(format!("the answer did not serialize: {error}")))
}
