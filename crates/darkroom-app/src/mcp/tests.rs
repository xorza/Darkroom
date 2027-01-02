use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead as _, BufReader, PipeReader, PipeWriter, Write as _};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Barrier};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use common::internals::alone::alone;
use common::internals::running_threads;
use common::{LogRing, TempDir, fs, par, thread as threads};
use darkroom::driver::action::{Action, Play};
use darkroom::driver::error::DriverError;
use darkroom::driver::listed::Listed;
use darkroom::driver::state::{Detail, NodeRun, Note};
use darkroom::driver::{DisplayKind, Driver, SessionConfig};
use darkroom::internals::fixture;
use glam::UVec2;
use palantir::SystemScale;
use serde_json::{Value, json};

use crate::mcp::connection::{Connection, UNANSWERED_MAX};
use crate::mcp::content::{Content, ToolAnswer};
use crate::mcp::protocol::{Generation, Protocol, Step};
use crate::mcp::server_end::{ServeUntil, ServerEnd, ServerEnds};
use crate::mcp::session_thread::{self, Ended, SessionThread, ToolError};

const BRIGHTNESS: &str = "Brightness / Contrast";

struct Connected {
    client: Client,
    /// Held for as long as the server is asked: its drop ends the editor's thread.
    session: SessionThread,
    server: JoinHandle<ServerEnd>,
}

struct Client {
    to: Option<PipeWriter>,
    from: BufReader<PipeReader>,
    generation: Generation,
    id: i64,
}

impl Client {
    fn line(&mut self, line: &str) {
        let to = self.to.as_mut().expect("the client is connected");
        to.write_all(line.as_bytes()).unwrap();
        to.write_all(b"\n").unwrap();
    }

    /// Ask for `method` with this client generation's version in the request, and give its id.
    fn ask(&mut self, method: &str, mut params: Value) -> i64 {
        self.id += 1;
        if self.generation == Generation::Modern {
            params["_meta"] = modern_meta();
        }
        let request =
            json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params });
        self.line(&request.to_string());
        self.id
    }

    fn ask_tool(&mut self, tool: &str, arguments: &Value) -> i64 {
        self.ask(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )
    }

    fn answer(&mut self) -> Option<Value> {
        let mut line = String::new();
        let len = self.from.read_line(&mut line).unwrap();
        (len > 0).then(|| serde_json::from_str(&line).unwrap())
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.ask(method, params);
        let mut answer = self.answer().expect("the server answers");
        assert_eq!(answer["id"], id, "{answer}");
        answer["result"].take()
    }

    fn call(&mut self, tool: &str, arguments: &Value) -> Value {
        let result = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        assert_eq!(result["isError"], false, "{result}");
        result["content"].clone()
    }

    fn call_json(&mut self, tool: &str, arguments: &Value) -> Value {
        parsed(&self.call(tool, arguments)[0])
    }

    fn call_error(&mut self, tool: &str, arguments: &Value) -> String {
        let result = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        assert_eq!(result["isError"], true, "{result}");
        text(&result["content"][0]).to_owned()
    }
}

fn text(block: &Value) -> &str {
    assert_eq!(block["type"], "text");
    block["text"].as_str().unwrap()
}

fn parsed(block: &Value) -> Value {
    serde_json::from_str(text(block)).unwrap()
}

/// The `_meta` of each request of 2026-07-28.
fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

/// The `_meta` of each result of 2026-07-28.
fn server_meta() -> Value {
    json!({ "io.modelcontextprotocol/serverInfo": {
        "name": "darkroom", "version": env!("CARGO_PKG_VERSION"),
    } })
}

/// A session on `document`, or on a new one, whose end `ends` is told.
fn start(display: DisplayKind, document: Option<PathBuf>, ends: &ServerEnds) -> SessionThread {
    SessionThread::start(
        move || launch(display, document.as_deref()),
        ends.sender.clone(),
    )
}

fn launch(display: DisplayKind, document: Option<&Path>) -> Result<Driver, DriverError> {
    let config = SessionConfig {
        display,
        size: UVec2::new(800, 600),
        scale: SystemScale::ONE,
    };
    session_thread::launch(config, LogRing::default(), document)
}

/// A headless server whose session waits to be made on `document` until the sender drops.
fn connect_waiting(document: Option<PathBuf>) -> (Connected, Sender<()>) {
    let (release, released) = mpsc::channel();
    let ends = ServerEnds::new();
    let session = SessionThread::start(
        move || {
            released.recv().unwrap_err();
            launch(DisplayKind::Cpu, document.as_deref())
        },
        ends.sender.clone(),
    );
    let connected = serve(
        Generation::Legacy,
        session,
        ends,
        ServeUntil::SessionOrClient,
    );
    (connected, release)
}

/// A client of a headless server of a session on `document`, or on a new one.
fn connect(generation: Generation, display: DisplayKind, document: Option<PathBuf>) -> Connected {
    let ends = ServerEnds::new();
    let session = start(display, document, &ends);
    serve(generation, session, ends, ServeUntil::SessionOrClient)
}

fn serve(
    generation: Generation,
    session: SessionThread,
    ends: ServerEnds,
    until: ServeUntil,
) -> Connected {
    let (input, to) = io::pipe().unwrap();
    let (from, output) = io::pipe().unwrap();
    let server = threads::spawn("test-mcp-server", {
        let tasks = session.tasks().clone();
        move || {
            let connection = Connection {
                input: BufReader::new(input),
                output,
                // A test that stops reading waits it out.
                last_answers_wait: Duration::from_millis(50),
            };
            connection.serve(&tasks, ends, until)
        }
    });
    let mut client = Client {
        to: Some(to),
        from: BufReader::new(from),
        generation,
        id: 0,
    };
    if generation == Generation::Legacy {
        let version = json!({ "protocolVersion": "2025-11-25", "capabilities": {} });
        let opened = client.request("initialize", version);
        assert_eq!(opened["protocolVersion"], "2025-11-25");
        client.line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    }
    Connected {
        client,
        session,
        server,
    }
}

/// Hold the editor's thread of `session` in a task until the sender drops, and return once it is.
fn hold(session: &SessionThread) -> Sender<()> {
    let (release, released) = mpsc::channel();
    let holding = Arc::new(Barrier::new(2));
    session
        .tasks()
        .post({
            let holding = Arc::clone(&holding);
            move |_| {
                holding.wait();
                released.recv().unwrap_err();
            }
        })
        .unwrap();
    holding.wait();
    release
}

fn run(
    session: &SessionThread,
    call: impl FnOnce(&mut Driver) -> Result<Vec<Content>, ToolError> + Send + 'static,
) -> Receiver<ToolAnswer> {
    let (answer, answered) = mpsc::channel();
    session
        .tasks()
        .post(move |session| answer.send(session.run(call)).unwrap())
        .unwrap();
    answered
}

fn error_text(answer: &ToolAnswer) -> &str {
    assert!(answer.is_error);
    only_text(answer)
}

fn only_text(answer: &ToolAnswer) -> &str {
    let [Content::Text(text)] = answer.content.as_slice() else {
        panic!("{answer:?}");
    };
    text
}

fn ended(session: &SessionThread) -> String {
    let answer = run(session, |_| Ok(Vec::new()));
    error_text(&answer.recv().unwrap()).to_owned()
}

/// Both generations list the six tools, each with an example it reads and the schema of its input: an
/// object whose properties are the fields an agent writes, where every type a schema refers to is
/// defined. The modern list carries the fields that came with it, and the legacy one none.
#[test]
fn the_server_lists_its_six_tools_with_their_schemas() {
    /// Every `$ref` under `value`.
    fn references(value: &Value, found: &mut BTreeSet<String>) {
        match value {
            Value::Object(fields) => {
                if let Some(Value::String(to)) = fields.get("$ref") {
                    found.insert(to.clone());
                }
                fields.values().for_each(|value| references(value, found));
            }
            Value::Array(items) => items.iter().for_each(|value| references(value, found)),
            _ => {}
        }
    }

    let [legacy, modern] = [Generation::Legacy, Generation::Modern].map(|generation| {
        let Connected {
            mut client,
            session: _session,
            ..
        } = connect(generation, DisplayKind::Cpu, None);
        client.request("tools/list", json!({}))
    });
    let tools = &legacy["tools"];
    assert_eq!(legacy, json!({ "tools": tools }));
    assert_eq!(
        modern,
        json!({
            "tools": tools,
            "resultType": "complete",
            "ttlMs": 0,
            "cacheScope": "public",
            "_meta": server_meta(),
        })
    );
    let properties = [
        ("darkroom_act", vec!["actions", "shot"]),
        ("darkroom_open", vec!["copy", "project"]),
        ("darkroom_shot", vec!["max_side", "region"]),
        ("darkroom_state", vec!["detail", "nodes"]),
        ("darkroom_ui", vec!["filter", "limit"]),
        ("darkroom_wait_run", vec!["timeout_s"]),
    ];
    let tools = tools.as_array().unwrap();
    assert_eq!(tools.len(), properties.len());
    for (tool, (name, properties)) in tools.iter().zip(properties) {
        assert_eq!(tool["name"], name);
        let description = tool["description"].as_str().unwrap();
        let (_, example) = description.split_once("Example: ").unwrap();
        let arguments: Value = serde_json::from_str(example).unwrap();
        let params = json!({ "name": name, "arguments": arguments, "_meta": modern_meta() });
        let params = params.as_object().unwrap().clone();
        let step = Protocol::default().step("tools/call", params);
        assert!(matches!(step, Step::Call { .. }), "{name}: {example}");
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object");
        let mut keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, properties);
        let mut referred = BTreeSet::new();
        references(schema, &mut referred);
        let defined: BTreeSet<String> = schema["$defs"]
            .as_object()
            .into_iter()
            .flat_map(|defs| defs.keys())
            .map(|name| format!("#/$defs/{name}"))
            .collect();
        assert_eq!(referred, defined, "{name}");
    }
}

/// A server started on no document is on a new one, and answers calls past the requests it holds.
/// An opened fixture reports the build and its nodes; a click on a name two nodes share is a tool
/// error that names the action it stopped at and lists both, and `nth` picks one. A bad chord or an
/// impossible pinch factor refuses its batch before any of it plays. The CPU display has no
/// shots, and an act whose shot fails still reports the actions it played. A project that does
/// not open leaves the open document as it was.
#[test]
fn an_opened_project_is_driven_through_the_tools() {
    let Connected {
        mut client,
        session: _session,
        ..
    } = connect(Generation::Modern, DisplayKind::Cpu, None);
    // More calls at once than the server holds: the ones past them wait in the pipe.
    let asked: Vec<i64> = (0..=UNANSWERED_MAX * 2)
        .map(|_| client.ask_tool("darkroom_state", &json!({})))
        .collect();
    let answers: Vec<Value> = asked.iter().map(|_| client.answer().unwrap()).collect();
    for (id, answer) in asked.iter().zip(&answers) {
        assert_eq!(answer["id"], *id);
        assert_eq!(answer["result"], answers[0]["result"]);
    }
    let early = parsed(&answers[0]["result"]["content"][0]);
    assert_eq!(
        (&early["document"], &early["graphs"][0]["nodes"]),
        (&Value::Null, &json!({ "items": [] })),
        "the session starts on a new document"
    );

    let dir = TempDir::new("darkroom-mcp-open");
    let project = fixture::project(dir.path(), &[BRIGHTNESS, BRIGHTNESS]);
    let opened = client.call_json("darkroom_open", &json!({ "project": project }));
    assert_eq!(opened["build"], env!("DARKROOM_BUILD"));
    assert_eq!(
        opened["state"]["graphs"][0]["nodes"]["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // A concise node says only what a concise report holds, so no list reads as empty.
    let keys = |value: &Value| -> Vec<String> {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort_unstable();
        keys
    };
    let main = &opened["state"]["graphs"][0];
    assert_eq!(keys(&main["nodes"]["items"][0]), ["func", "name", "screen"]);
    assert_eq!(main.get("details"), None);
    let state = client.call_json("darkroom_state", &json!({ "detail": "detailed" }));
    let main = &state["graphs"][0];
    assert_eq!(
        keys(&main["nodes"]["items"][0]["details"]),
        [
            "disabled", "events", "id", "inputs", "outputs", "run", "triggers"
        ]
    );
    assert_eq!(main["name"], "Main");
    let names: Vec<&str> = main["nodes"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, [BRIGHTNESS, BRIGHTNESS]);
    assert_eq!(main["details"]["wires"], json!({ "items": [] }));

    let message = client.call_error(
        "darkroom_act",
        &json!({ "actions": [
            { "hover": { "screen": [10.0, 10.0] } },
            { "click": { "at": { "node": BRIGHTNESS } } },
        ] }),
    );
    assert!(
        message.starts_with("action 2 of 2 failed, and the ones before it ran: "),
        "{message}"
    );
    assert!(
        message.contains("matches 2 places; pick one with nth: 0: at ")
            && message.contains(", 1: at "),
        "{message}"
    );
    let second = json!({ "nth": { "of": { "node": BRIGHTNESS }, "index": 1 } });
    let report = client.call_json(
        "darkroom_act",
        &json!({ "actions": [{ "click": { "at": second } }] }),
    );
    assert_eq!(report["selection"], json!({ "items": [BRIGHTNESS] }));

    // Each bad action refuses its batch before any of it plays: the click on the empty corner,
    // which would clear the selection, does not run.
    let clear = json!({ "click": { "at": { "screen": [1.0, 1.0] } } });
    for (bad, why) in [
        (
            json!({ "key": "ctrl+banana" }),
            "'ctrl+banana' is not a key chord",
        ),
        (
            json!({ "pinch": { "at": { "screen": [1.0, 1.0] }, "factor": 0.0 } }),
            "a pinch factor of 0 zooms nowhere",
        ),
        (
            json!({ "drag": {
                "from": { "node": BRIGHTNESS }, "to": { "node": BRIGHTNESS }, "steps": 601,
            } }),
            "a drag of 601 steps is over the 600 one may take",
        ),
        (
            json!({ "leap": {} }),
            "the arguments do not read: unknown variant `leap`",
        ),
        (
            json!({ "click": { "at": { "screen": [1.0, 1.0] }, "modifiers": ["ctrl"] } }),
            "the arguments do not read: unknown field `modifiers`",
        ),
    ] {
        let message = client.call_error("darkroom_act", &json!({ "actions": [clear, bad] }));
        assert!(message.starts_with(why), "{message}");
    }
    for seconds in [1e19, -1.0, 3601.0] {
        let message = client.call_error("darkroom_wait_run", &json!({ "timeout_s": seconds }));
        assert!(
            message.ends_with("; give a number of seconds from 0 to 3600"),
            "{message}"
        );
    }
    let message = client.call_error("darkroom_open", &json!({ "path": project }));
    assert!(
        message.starts_with("the arguments do not read: unknown field `path`"),
        "{message}"
    );
    let kept = client.call_json("darkroom_state", &json!({}));
    assert_eq!(kept["document"], project.to_str().unwrap());
    assert_eq!(
        kept["graphs"][0]["selection"],
        json!({ "items": [BRIGHTNESS] })
    );

    let no_shot = client.call_error("darkroom_shot", &json!({}));
    assert!(no_shot.contains("GPU display"), "{no_shot}");
    // A shot that fails after the actions keeps their report: they ran.
    let acted = client.call(
        "darkroom_act",
        &json!({ "actions": [{ "hover": { "screen": [10.0, 10.0] } }], "shot": {} }),
    );
    assert_eq!(
        parsed(&acted[0])["selection"],
        json!({ "items": [BRIGHTNESS] })
    );
    assert_eq!(
        text(&acted[1]),
        format!("The actions ran; the shot after them failed: {no_shot}")
    );

    let new = client.call_json("darkroom_open", &json!({}));
    assert_eq!(
        (
            &new["state"]["document"],
            &new["state"]["graphs"][0]["nodes"]
        ),
        (&Value::Null, &json!({ "items": [] })),
        "no project is a new unsaved document"
    );
    let missing = dir.path().join("missing").join("scene.darkroom");
    let message = client.call_error("darkroom_open", &json!({ "project": missing }));
    assert!(message.starts_with("the editor did not open "), "{message}");
    let after = client.call_json("darkroom_state", &json!({}));
    assert_eq!(
        after["document"],
        Value::Null,
        "a project that does not open leaves the new document open"
    );
}

/// A list writes how many it left out where it left any.
#[test]
fn a_cut_list_says_how_many_it_omitted() {
    for (omitted, written) in [
        (0, json!({ "items": ["a"] })),
        (2, json!({ "items": ["a"], "omitted": 2 })),
    ] {
        let list = Listed {
            items: vec!["a"],
            omitted: NonZeroUsize::new(omitted),
        };
        assert_eq!(serde_json::to_value(list).unwrap(), written);
    }
}

/// A node's run and a note are in the protocol by the report's own names.
#[test]
fn a_run_and_a_note_are_written_in_snake_case() {
    for (run, written) in [
        (NodeRun::NotRun, json!("not_run")),
        (
            NodeRun::Executed { seconds: 0.25 },
            json!({ "executed": { "seconds": 0.25 } }),
        ),
        (
            NodeRun::MissingInputs {
                ports: vec!["Image".to_owned()],
            },
            json!({ "missing_inputs": { "ports": ["Image"] } }),
        ),
    ] {
        assert_eq!(serde_json::to_value(run).unwrap(), written);
    }
    let note = Note::Warning("refused".to_owned());
    assert_eq!(
        serde_json::to_value(note).unwrap(),
        json!({ "warning": "refused" })
    );
}

/// A quit, which an action asks, ends the session and the server, and says so in place of the
/// actions after it. The calls that wait get the error that says why and every answer is written.
/// A close after the quit and a later call keep the reason it ended for.
#[test]
fn a_quit_ends_the_session_and_answers_the_calls_that_wait() {
    let dir = TempDir::new("darkroom-mcp-quit");
    let project = fixture::project(dir.path(), &[BRIGHTNESS]);
    let Connected {
        mut client,
        session,
        server,
    } = connect(Generation::Legacy, DisplayKind::Cpu, Some(project.clone()));
    let started = client.call_json("darkroom_state", &json!({}));
    assert_eq!(started["document"], project.to_str().unwrap());

    let held = hold(&session);
    let quit = client.ask_tool(
        "darkroom_act",
        &json!({ "actions": [{ "key": "ctrl+q" }, { "key": "escape" }] }),
    );
    let after = client.ask_tool("darkroom_state", &json!({}));
    // The ping's answer shows that both calls wait by now.
    client.request("ping", json!({}));
    drop(held);
    let quit_answer = client.answer().unwrap();
    assert_eq!(
        (&quit_answer["id"], &quit_answer["result"]["isError"]),
        (&json!(quit), &json!(false))
    );
    assert_eq!(
        text(&quit_answer["result"]["content"][0]),
        "The editor quit at action 1 of 2, and the session is closed; the actions after it did not \
         run."
    );
    let why = "the session ended when the editor quit";
    assert_eq!(
        client.answer().unwrap(),
        json!({
            "jsonrpc": "2.0",
            "id": after,
            "result": { "content": [{ "type": "text", "text": why }], "isError": true },
        })
    );
    assert_eq!(client.answer(), None, "the server closed its output");
    assert!(matches!(
        server.join().unwrap(),
        ServerEnd::Session(Ended::Quit)
    ));

    session.tasks().close().unwrap();
    assert_eq!(ended(&session), why);
    let late = run(&session, |_| panic!("an ended session runs no call"));
    assert_eq!(error_text(&late.recv().unwrap()), why);

    // Any other call that meets the quit ends the session too, its answer the driver's error.
    let Connected {
        client: _client,
        session,
        server,
    } = connect(Generation::Legacy, DisplayKind::Cpu, None);
    let met = run(&session, |driver| {
        let quit = Action::Play(Play::Key("ctrl+q".parse().unwrap()));
        driver.act(&[quit], &|| false).unwrap_err();
        driver.state(Detail::Concise, None)?;
        Ok(Vec::new())
    });
    let met = met.recv().unwrap();
    assert!(error_text(&met).starts_with("the editor quit "), "{met:?}");
    assert!(matches!(
        server.join().unwrap(),
        ServerEnd::Session(Ended::Quit)
    ));
    assert_eq!(ended(&session), why);
}

/// A panic on the editor's thread is its call's answer, with the message and where it was raised,
/// and ends the session and the server; a call that waits says how the session ended.
#[test]
fn a_panic_ends_the_session() {
    let Connected {
        mut client,
        session,
        server,
    } = connect(Generation::Modern, DisplayKind::Cpu, None);
    let held = hold(&session);
    let line = line!() + 1;
    let panicked = run(&session, |_| panic!("boom"));
    let after = client.ask_tool("darkroom_state", &json!({}));
    let unknown = client.ask("nope", json!({}));
    assert_eq!(client.answer().unwrap()["id"], unknown, "the call waits");
    drop(held);
    let panicked = panicked.recv().unwrap();
    let message = error_text(&panicked);
    assert!(
        message.contains(&format!("boom at {}:{line}", file!())),
        "{message}"
    );
    let answer = client.answer().unwrap();
    assert_eq!(answer["id"], after);
    let message = text(&answer["result"]["content"][0]);
    assert!(
        message.starts_with("the session ended when the editor panicked: boom"),
        "{message}"
    );
    assert_eq!(client.answer(), None);
    assert!(matches!(
        server.join().unwrap(),
        ServerEnd::Session(Ended::Panic(panic)) if panic.starts_with("boom at ")
    ));
}

/// Beside a window the server stays until its client leaves or the window closes: past a panic each
/// call says how the session ended, a session that never started lists the tools and says why at each
/// call, and as the window closes every call taken in is answered.
#[test]
fn beside_a_window_the_server_outlives_the_session() {
    let ends = ServerEnds::new();
    let session = start(DisplayKind::Cpu, None, &ends);
    let Connected {
        mut client,
        session,
        server,
    } = serve(
        Generation::Modern,
        session,
        ends,
        ServeUntil::ClientOrWindow,
    );
    run(&session, |_| panic!("boom")).recv().unwrap();
    for _ in 0..2 {
        let message = client.call_error("darkroom_state", &json!({}));
        assert!(
            message.starts_with("the session ended when the editor panicked: boom at "),
            "{message}"
        );
    }
    client.to = None;
    assert!(matches!(server.join().unwrap(), ServerEnd::ClientLeft));

    let ends = ServerEnds::new();
    let window = ends.sender.clone();
    let session = start(DisplayKind::Cpu, None, &ends);
    let Connected {
        mut client,
        session,
        server,
    } = serve(
        Generation::Modern,
        session,
        ends,
        ServeUntil::ClientOrWindow,
    );
    // The calls on their way as the window closes: each is answered before the server ends.
    let held = hold(&session);
    let asked: Vec<i64> = (0..3)
        .map(|_| client.ask_tool("darkroom_state", &json!({})))
        .collect();
    let unknown = client.ask("nope", json!({}));
    assert_eq!(client.answer().unwrap()["id"], unknown, "the calls wait");
    window.send(ServerEnd::WindowClosed).unwrap();
    drop(held);
    for id in asked {
        assert_eq!(client.answer().unwrap()["id"], id);
    }
    assert_eq!(client.answer(), None);
    assert!(matches!(server.join().unwrap(), ServerEnd::WindowClosed));

    let ends = ServerEnds::new();
    let session = SessionThread::start(|| Err(DriverError::WindowClosed), ends.sender.clone());
    let Connected {
        mut client,
        session: _session,
        ..
    } = serve(
        Generation::Legacy,
        session,
        ends,
        ServeUntil::ClientOrWindow,
    );
    let tools = client.request("tools/list", json!({}));
    assert_eq!(tools["tools"].as_array().unwrap().len(), 6);
    assert_eq!(
        client.call_error("darkroom_state", &json!({})),
        "the session did not start: the window is gone, and the session with it"
    );
}

/// A wait for the run an open started answers the state once the run ended, and a second wait
/// that none was started since.
#[test]
fn a_wait_for_a_run_answers_the_state() {
    let dir = TempDir::new("darkroom-mcp-wait");
    let project = fixture::previews_beside_a_save(dir.path());
    let Connected {
        mut client,
        session: _session,
        ..
    } = connect(Generation::Legacy, DisplayKind::Cpu, None);
    client.call("darkroom_open", &json!({ "project": project }));
    let state = client.call_json("darkroom_wait_run", &json!({ "timeout_s": 30 }));
    assert_eq!(state["document"], project.to_str().unwrap());
    let message = client.call_error("darkroom_wait_run", &json!({}));
    assert!(
        message.starts_with("no run was started since the last wait"),
        "{message}"
    );
}

/// A close, which the window's end asks, ends the session and removes its directory before it
/// returns, though the client stopped reading with its output full, and the server ends without
/// waiting for that client to read on. What the writer still holds, a client that reads on gets.
#[test]
fn a_close_does_not_wait_for_a_client_that_stopped_reading() {
    let Connected {
        mut client,
        session,
        server,
    } = connect(Generation::Legacy, DisplayKind::Cpu, None);
    let session_dir = run(&session, |driver| {
        let dir = driver.session_dir().display().to_string();
        Ok(vec![Content::Text(dir)])
    });
    let session_dir = session_dir.recv().unwrap();
    let session_dir = only_text(&session_dir);
    assert!(fs::is_dir(session_dir));
    // Each list is tens of kilobytes, so a few fill the pipe and the rest of the answers wait.
    let first = client.ask("tools/list", json!({}));
    for _ in 1..UNANSWERED_MAX {
        client.ask("tools/list", json!({}));
    }
    // The server is at them by now.
    assert_eq!(client.answer().unwrap()["id"], first);
    session.tasks().close().unwrap();
    assert!(
        !fs::exists(session_dir),
        "the close waits for the driver's drop"
    );
    assert_eq!(ended(&session), "the session ended when its window closed");
    assert!(matches!(
        server.join().unwrap(),
        ServerEnd::Session(Ended::Closed)
    ));
    let mut answered = 1;
    while let Some(answer) = client.answer() {
        assert_eq!(answer["id"], first + answered);
        assert_eq!(answer["result"]["tools"].as_array().unwrap().len(), 6);
        answered += 1;
    }
}

/// A cancelled call that waits neither runs nor answers: the open it asked for does not happen. A
/// request between is answered while the editor's thread is busy, and an id still waiting is
/// refused a second time.
#[test]
fn a_cancelled_call_does_not_run() {
    let dir = TempDir::new("darkroom-mcp-cancel");
    let project = fixture::project(dir.path(), &[BRIGHTNESS]);
    let Connected {
        mut client,
        session,
        ..
    } = connect(Generation::Legacy, DisplayKind::Cpu, None);
    let held = hold(&session);
    let open = client.ask_tool("darkroom_open", &json!({ "project": project }));
    client.line(&format!(
        r#"{{"jsonrpc":"2.0","id":{open},"method":"ping"}}"#
    ));
    assert_eq!(
        client.answer().unwrap(),
        json!({
            "jsonrpc": "2.0",
            "id": open,
            "error": { "code": -32600, "message": "a request of this id is not yet answered" },
        })
    );
    client.line(&format!(
        r#"{{"jsonrpc":"2.0","method":"notifications/cancelled","params":{{"requestId":{open}}}}}"#
    ));
    assert_eq!(client.request("ping", json!({})), json!({}));
    drop(held);
    let state = client.call_json("darkroom_state", &json!({}));
    assert_eq!(state["document"], Value::Null);
}

/// A line that is no request gets the error that says why, a blank one nothing, and the line after
/// each is served. The long line is a byte over the 1 MiB the server reads.
#[test]
fn a_bad_line_does_not_end_the_server() {
    let Connected {
        mut client,
        session: _session,
        ..
    } = connect(Generation::Legacy, DisplayKind::Cpu, None);
    let refused = |client: &mut Client, code: i32| {
        let answer = client.answer().unwrap();
        assert_eq!(
            (answer.get("id"), &answer["error"]["code"]),
            (None, &json!(code)),
            "{answer}"
        );
        assert_eq!(client.request("ping", json!({})), json!({}));
    };
    client.line("{");
    refused(&mut client, -32700);
    client.line(&" ".repeat((1 << 20) + 1));
    refused(&mut client, -32700);
    client.line("[]");
    refused(&mut client, -32600);
    client.line("");
    assert_eq!(client.request("ping", json!({})), json!({}));
}

/// When the input ends or the client stops taking answers, the server ends without waiting for
/// the running call, and the calls that wait never run.
#[test]
fn the_server_ends_with_its_client() {
    let dir = TempDir::new("darkroom-mcp-left");
    let project = fixture::project(dir.path(), &[BRIGHTNESS]);
    let document = |session: &SessionThread| {
        let state = run(session, |driver| {
            let state = driver.state(Detail::Concise, None)?;
            Ok(vec![Content::Text(serde_json::to_string(&state).unwrap())])
        });
        let state = state.recv().unwrap();
        serde_json::from_str::<Value>(only_text(&state)).unwrap()["document"].clone()
    };

    let Connected {
        mut client,
        session,
        server,
    } = connect(Generation::Modern, DisplayKind::Cpu, None);
    let held = hold(&session);
    client.ask_tool("darkroom_open", &json!({ "project": project }));
    client.to = None;
    assert!(matches!(server.join().unwrap(), ServerEnd::ClientLeft));
    drop(held);
    assert_eq!(document(&session), Value::Null, "the open did not run");
    assert_eq!(client.answer(), None);

    let Connected {
        client,
        session,
        server,
    } = connect(Generation::Modern, DisplayKind::Cpu, None);
    let Client { to, from, .. } = client;
    drop(from);
    let mut to = to.unwrap();
    to.write_all(b"[]\n").unwrap();
    assert!(matches!(server.join().unwrap(), ServerEnd::ClientLeft));
    assert_eq!(document(&session), Value::Null, "the session stays");
}

/// On the GPU display a shot comes back as a PNG image block and its legend, which names the
/// node; an action can end in one. A lost device is replaced before the actions after it.
#[test]
fn a_shot_is_an_image_and_its_legend() {
    let dir = TempDir::new("darkroom-mcp-shot");
    let project = fixture::project(dir.path(), &[BRIGHTNESS]);
    let Connected {
        mut client,
        session: _session,
        ..
    } = connect(
        Generation::Modern,
        DisplayKind::IsolatedTestGpu,
        Some(project),
    );
    let acted = client.call(
        "darkroom_act",
        &json!({
            "actions": ["lose_device", { "click": { "at": { "node": BRIGHTNESS } } }],
            "shot": { "region": { "node": BRIGHTNESS }, "max_side": 200 },
        }),
    );
    assert_eq!(
        (&acted[1]["type"], &acted[1]["mimeType"]),
        (&json!("image"), &json!("image/png"))
    );
    // The eight bytes every PNG starts with, 89 50 4E 47 0D 0A 1A 0A, and the first of the zeros
    // of the length after them.
    let data = acted[1]["data"].as_str().unwrap();
    assert!(data.starts_with("iVBORw0KGgoA"), "{}", &data[..12]);
    let legend = parsed(&acted[2]);
    assert_eq!(legend["nodes"][0]["name"], BRIGHTNESS);
    let (w, h) = (legend["size"][0].as_u64(), legend["size"][1].as_u64());
    assert_eq!(
        w.max(h),
        Some(200),
        "the node with its margin is wider than 200 px, so its longer side scales to 200"
    );
}

/// The server reads before its session is made: the handshake and the list of tools are answered,
/// and a call waits for the session.
#[test]
fn the_server_answers_before_its_session_is_made() {
    // The handshake is in the connect.
    let (connected, release) = connect_waiting(None);
    let Connected {
        mut client,
        session: _session,
        ..
    } = connected;
    let state = client.ask_tool("darkroom_state", &json!({}));
    let tools = client.request("tools/list", json!({}));
    assert_eq!(tools["tools"].as_array().unwrap().len(), 6);
    drop(release);
    let answer = client.answer().unwrap();
    assert_eq!(
        (&answer["id"], &answer["result"]["isError"]),
        (&json!(state), &json!(false))
    );
}

/// A headless server on a document that does not open ends, and a call asked meanwhile says why; so
/// does one whose session panics as it is made, with the panic.
#[test]
fn a_session_that_is_not_made_ends_a_headless_server() {
    let dir = TempDir::new("darkroom-mcp-start");
    let (connected, release) = connect_waiting(Some(dir.join("missing.darkroom")));
    let Connected {
        mut client,
        session: _session,
        server,
    } = connected;
    let asked = client.ask_tool("darkroom_state", &json!({}));
    // The ping's answer shows that the call waits by now.
    client.request("ping", json!({}));
    drop(release);
    let answer = client.answer().unwrap();
    assert_eq!(answer["id"], asked);
    let message = text(&answer["result"]["content"][0]);
    assert!(
        message.starts_with("the session did not start: the editor did not open "),
        "{message}"
    );
    assert_eq!(client.answer(), None);
    assert!(matches!(
        server.join().unwrap(),
        ServerEnd::Session(Ended::NotStarted(_))
    ));

    let ends = ServerEnds::new();
    let session = SessionThread::start(|| panic!("boom"), ends.sender.clone());
    assert!(ended(&session).starts_with("the session ended when the editor panicked: boom at "));
    assert!(matches!(
        ends.receiver.recv().unwrap(),
        ServerEnd::Session(Ended::Panic(panic)) if panic.starts_with("boom at ")
    ));
}

/// The threads a served editor runs on: the pool, one worker a core, two for the document's
/// worker, and one for each other job. A new thread is a decision, taken here.
#[test]
fn a_served_editor_runs_on_the_threads_it_states() {
    alone(|| {
        let before = running_threads();
        par::start();
        let Connected {
            client: _client,
            session,
            ..
        } = connect(Generation::Legacy, DisplayKind::Cpu, None);
        session.tasks().settle().unwrap();

        let mut expected: BTreeMap<String, usize> = (0..par::threads())
            .map(|idx| (format!("par-{idx}"), 1))
            .collect();
        expected.extend(
            [
                ("darkroom-worker", 2),
                ("mcp-reader", 1),
                ("mcp-session", 1),
                ("mcp-writer", 1),
                ("preview", 1),
                ("test-mcp-server", 1),
            ]
            .map(|(name, count)| (name.to_owned(), count)),
        );
        // A thread names itself as it starts to run.
        let deadline = Instant::now() + Duration::from_secs(10);
        let ours = loop {
            let mut ours = running_threads();
            for (name, count) in &before {
                let now = ours.get_mut(name).expect("the harness's threads stay");
                *now -= *count;
            }
            ours.retain(|_, count| *count > 0);
            if ours == expected || Instant::now() > deadline {
                break ours;
            }
            std::thread::yield_now();
        };
        assert_eq!(ours, expected);
    });
}
