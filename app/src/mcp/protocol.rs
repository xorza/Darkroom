//! [`Protocol`]: the Model Context Protocol of a server that has tools alone, from a line read to
//! the answer written, with no I/O.
//!
//! It serves both generations of the protocol. Since
//! [2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/changelog) each request
//! carries its version in `_meta`; the revisions before it open with `initialize`, which selects
//! their generation for the process
//! ([versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle)).
//! Refused: one generation alone, which ties the server to one client version.

use std::fmt;

use serde::ser::SerializeMap as _;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::mcp::content::{Content, ToolAnswer};
use crate::mcp::session_thread::Job;
use crate::mcp::tool::Tool;

/// The revision whose requests carry their version.
const MODERN: &str = "2026-07-28";
/// The revisions that open with `initialize`, the newest first. The batches 2025-03-26 alone has
/// are refused, as the official SDKs read one message a line over stdio
/// ([`deserializeMessage`](https://github.com/modelcontextprotocol/typescript-sdk/blob/main/packages/core-internal/src/shared/stdio.ts)).
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// The keys of `_meta` a modern request must have.
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";

/// What the server tells an agent before its first call.
const INSTRUCTIONS: &str = "Drives the darkroom node editor, offscreen or in its window. Open a \
project with darkroom_open, play clicks, drags and keys with darkroom_act, read the editor as text with \
darkroom_state and darkroom_ui, and look at it with darkroom_shot. Name things by what the editor \
shows: a node by its name, a port by node, side and name, a widget by its text; use screen \
points only for what has no name. Read state before a shot: text costs less.";

/// What the requests so far settled.
#[derive(Debug, Default)]
pub(crate) struct Protocol {
    /// Whether an `initialize` came, after which a request with no version of its own is a legacy
    /// one.
    initialized: bool,
}

/// The shape of a request's result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Generation {
    Legacy,
    Modern,
}

/// A request's own name for itself, which its answer repeats.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum RequestId {
    Number(i64),
    Text(String),
}

/// A line the client wrote.
#[derive(Debug, PartialEq)]
pub(crate) enum Message {
    Request(Request),
    /// `notifications/cancelled`: the client no longer waits for the request.
    Cancelled(RequestId),
    /// What asks for nothing: another notification, or an answer, as the server asks nothing.
    Other,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Request {
    pub(crate) id: RequestId,
    pub(crate) method: String,
    pub(crate) params: Map<String, Value>,
}

/// What a request leads to.
#[derive(Debug)]
pub(crate) enum Step {
    Answer(Body),
    Call { generation: Generation, job: Job },
}

/// One line of answer; no id for a line whose id could not be read.
#[derive(Debug)]
pub(crate) struct Response {
    pub(crate) id: Option<RequestId>,
    pub(crate) body: Body,
}

#[derive(Debug)]
pub(crate) enum Body {
    Result(Value),
    Tool {
        generation: Generation,
        answer: ToolAnswer,
    },
    Error(ProtocolError),
}

/// Why a line gets a JSON-RPC error.
#[derive(Debug, PartialEq)]
pub(crate) enum ProtocolError {
    /// The line is not JSON.
    NotJson(String),
    /// The line is longer than the server reads.
    LineTooLong {
        max: usize,
    },
    /// The JSON is no request.
    InvalidRequest(&'static str),
    /// The id names a request not yet answered.
    IdInFlight,
    UnknownMethod(String),
    InvalidParams(String),
    UnsupportedVersion {
        requested: String,
    },
}

/// A line that is no message: its error, with the id it has when one could be read.
#[derive(Debug, PartialEq)]
pub(crate) struct Refused {
    pub(crate) id: Option<RequestId>,
    pub(crate) error: ProtocolError,
}

impl Message {
    pub(crate) fn parse(line: &[u8]) -> Result<Self, Refused> {
        let refused = |id, error| Err(Refused { id, error });
        let mut object = match serde_json::from_slice(line) {
            Ok(Value::Object(object)) => object,
            Ok(_) => {
                return refused(
                    None,
                    ProtocolError::InvalidRequest("a message is one object"),
                );
            }
            Err(error) => return refused(None, ProtocolError::NotJson(error.to_string())),
        };
        // An answer, also one to a line whose id could not be read, which has none.
        if !object.contains_key("method")
            && (object.contains_key("result") || object.contains_key("error"))
        {
            return Ok(Self::Other);
        }
        let id = match object.remove("id").map(RequestId::deserialize) {
            None => None,
            Some(Ok(id)) => Some(id),
            Some(Err(_)) => {
                return refused(
                    None,
                    ProtocolError::InvalidRequest("an id is a string or a whole number"),
                );
            }
        };
        if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return refused(
                id,
                ProtocolError::InvalidRequest("`jsonrpc` is not \"2.0\""),
            );
        }
        let Some(Value::String(method)) = object.remove("method") else {
            return refused(
                id,
                ProtocolError::InvalidRequest("a request names a method"),
            );
        };
        let params = match object.remove("params") {
            None => Map::new(),
            Some(Value::Object(params)) => params,
            // A notification is never answered, for an error either
            // (<https://www.jsonrpc.org/specification#notification>).
            Some(_) if id.is_none() => return Ok(Self::Other),
            Some(_) => {
                return refused(
                    id,
                    ProtocolError::InvalidParams("`params` is not an object".to_owned()),
                );
            }
        };
        Ok(match id {
            Some(id) => Self::Request(Request { id, method, params }),
            None if method == "notifications/cancelled" => params
                .get("requestId")
                .and_then(|id| RequestId::deserialize(id).ok())
                .map_or(Self::Other, Self::Cancelled),
            None => Self::Other,
        })
    }
}

impl Protocol {
    /// What `method` with `params` leads to.
    pub(crate) fn step(&mut self, method: &str, params: Map<String, Value>) -> Step {
        self.try_step(method, params)
            .unwrap_or_else(|error| Step::Answer(Body::Error(error)))
    }

    fn try_step(
        &mut self,
        method: &str,
        params: Map<String, Value>,
    ) -> Result<Step, ProtocolError> {
        if method == "initialize" {
            return Ok(Step::Answer(Body::Result(self.initialize(&params)?)));
        }
        let generation = self.generation(&params)?;
        let result = match (generation, method) {
            (_, "tools/call") => return call(generation, params),
            (_, "tools/list") => generation.result(json!({ "tools": tools() }), CacheScope::Public),
            (Generation::Modern, "server/discover") => generation.result(
                json!({
                    "supportedVersions": supported(),
                    "capabilities": { "tools": {} },
                    "instructions": INSTRUCTIONS,
                    "_meta": { "io.modelcontextprotocol/serverInfo": server_info() },
                }),
                CacheScope::Private,
            ),
            // 2026-07-28 removed it.
            (Generation::Legacy, "ping") => json!({}),
            _ => return Err(ProtocolError::UnknownMethod(method.to_owned())),
        };
        Ok(Step::Answer(Body::Result(result)))
    }

    /// The handshake of the revisions before 2026-07-28: the version asked for, or the newest of
    /// them for one the server does not serve this way
    /// ([lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)).
    fn initialize(&mut self, params: &Map<String, Value>) -> Result<Value, ProtocolError> {
        let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) else {
            return Err(ProtocolError::InvalidParams(
                "`protocolVersion` is not a string".to_owned(),
            ));
        };
        self.initialized = true;
        let served = LEGACY.into_iter().find(|&version| version == requested);
        Ok(json!({
            "protocolVersion": served.unwrap_or(LEGACY[0]),
            "capabilities": { "tools": {} },
            "serverInfo": server_info(),
            "instructions": INSTRUCTIONS,
        }))
    }

    /// The generation a request of `params` is served in.
    fn generation(&self, params: &Map<String, Value>) -> Result<Generation, ProtocolError> {
        let meta = params.get("_meta");
        let Some(version) = meta.and_then(|meta| meta.get(VERSION_KEY)) else {
            return if self.initialized {
                Ok(Generation::Legacy)
            } else {
                Err(ProtocolError::InvalidParams(format!(
                    "no protocol version: `_meta` has no `{VERSION_KEY}`, and no `initialize` came"
                )))
            };
        };
        let Some(version) = version.as_str() else {
            return Err(ProtocolError::InvalidParams(format!(
                "`{VERSION_KEY}` is not a string"
            )));
        };
        if LEGACY.contains(&version) {
            return Err(ProtocolError::InvalidParams(format!(
                "protocol version {version} opens with `initialize`"
            )));
        }
        if version != MODERN {
            return Err(ProtocolError::UnsupportedVersion {
                requested: version.to_owned(),
            });
        }
        if !meta
            .and_then(|meta| meta.get(CAPABILITIES_KEY))
            .is_some_and(Value::is_object)
        {
            return Err(ProtocolError::InvalidParams(format!(
                "`_meta` has no `{CAPABILITIES_KEY}`"
            )));
        }
        Ok(Generation::Modern)
    }
}

/// Who may keep a modern list result; none is kept for any time, as a build may change it.
#[derive(Debug, Clone, Copy)]
enum CacheScope {
    Public,
    Private,
}

impl Generation {
    /// `fields` as a list result of this generation.
    fn result(self, mut fields: Value, scope: CacheScope) -> Value {
        if self == Self::Modern {
            fields["resultType"] = json!("complete");
            fields["ttlMs"] = json!(0);
            fields["cacheScope"] = json!(match scope {
                CacheScope::Public => "public",
                CacheScope::Private => "private",
            });
        }
        fields
    }
}

/// The call `params` asks for. An unknown tool is an error of the protocol, and a bad argument an
/// answer the agent reads
/// ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)).
fn call(generation: Generation, mut params: Map<String, Value>) -> Result<Step, ProtocolError> {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err(ProtocolError::InvalidParams(
            "`name` is not a string".to_owned(),
        ));
    };
    let Some(tool) = Tool::ALL.into_iter().find(|tool| tool.name() == name) else {
        return Err(ProtocolError::InvalidParams(format!(
            "Unknown tool: {name}"
        )));
    };
    let arguments = match params.remove("arguments") {
        None => Map::new(),
        Some(Value::Object(arguments)) => arguments,
        Some(_) => {
            return Err(ProtocolError::InvalidParams(
                "`arguments` is not an object".to_owned(),
            ));
        }
    };
    Ok(match tool.job(arguments) {
        Ok(job) => Step::Call { generation, job },
        Err(error) => Step::Answer(Body::Tool {
            generation,
            answer: ToolAnswer::error(format!("the arguments do not read: {error}")),
        }),
    })
}

/// The tools as `tools/list` gives them.
fn tools() -> Vec<Value> {
    Tool::ALL
        .into_iter()
        .map(|tool| {
            json!({
                "name": tool.name(),
                "description": tool.description(),
                "inputSchema": tool.schema(),
            })
        })
        .collect()
}

fn server_info() -> Value {
    json!({ "name": "darkroom", "version": env!("CARGO_PKG_VERSION") })
}

/// Every revision the server serves, the newest first.
fn supported() -> Vec<&'static str> {
    [MODERN].into_iter().chain(LEGACY).collect()
}

impl ProtocolError {
    /// The code [JSON-RPC](https://www.jsonrpc.org/specification#error_object) or the protocol
    /// gives the case.
    const fn code(&self) -> i32 {
        match self {
            Self::NotJson(_) | Self::LineTooLong { .. } => -32700,
            Self::InvalidRequest(_) | Self::IdInFlight => -32600,
            Self::UnknownMethod(_) => -32601,
            Self::InvalidParams(_) => -32602,
            Self::UnsupportedVersion { .. } => -32022,
        }
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotJson(why) => write!(f, "the line is not JSON: {why}"),
            Self::LineTooLong { max } => write!(f, "the line is over {max} bytes"),
            Self::InvalidRequest(why) => f.write_str(why),
            Self::IdInFlight => f.write_str("a request of this id is not yet answered"),
            Self::UnknownMethod(method) => write!(f, "Method not found: {method}"),
            Self::InvalidParams(why) => f.write_str(why),
            Self::UnsupportedVersion { .. } => f.write_str("Unsupported protocol version"),
        }
    }
}

impl Serialize for ProtocolError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("code", &self.code())?;
        map.serialize_entry("message", &format_args!("{self}"))?;
        if let Self::UnsupportedVersion { requested } = self {
            map.serialize_entry(
                "data",
                &json!({ "supported": supported(), "requested": requested }),
            )?;
        }
        map.end()
    }
}

impl Serialize for Response {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("jsonrpc", "2.0")?;
        map.serialize_entry("id", &self.id)?;
        match &self.body {
            Body::Result(result) => map.serialize_entry("result", result)?,
            Body::Tool { generation, answer } => {
                map.serialize_entry(
                    "result",
                    &ToolResult {
                        result_type: (*generation == Generation::Modern).then_some("complete"),
                        content: &answer.content,
                        is_error: answer.is_error,
                    },
                )?;
            }
            Body::Error(error) => map.serialize_entry("error", error)?,
        }
        map.end()
    }
}

/// A call's answer as the `result` of its response.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolResult<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    result_type: Option<&'static str>,
    content: &'a [Content],
    is_error: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::mcp::protocol::{
        Generation, Message, Protocol, ProtocolError, Refused, Request, RequestId, Response, Step,
    };

    /// The response to `method` with `params`, which is no call, as it is written.
    fn answer(protocol: &mut Protocol, method: &str, params: &Value) -> Value {
        let params = params.as_object().unwrap().clone();
        let Step::Answer(body) = protocol.step(method, params) else {
            panic!("{method} is no call");
        };
        let id = Some(RequestId::Number(1));
        serde_json::to_value(Response { id, body }).unwrap()
    }

    /// `_meta` of a request of `version`.
    fn meta(version: &str) -> Value {
        json!({ "_meta": {
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {},
        } })
    }

    fn error(code: i32, message: &str) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": code, "message": message } })
    }

    /// Each line as the message it is, or the error it gets and the id that could be read.
    #[test]
    fn a_line_is_a_request_a_cancel_or_neither() {
        let parse = |line: &str| Message::parse(line.as_bytes());
        let params = json!({ "a": 1 });
        for (id, expected) in [
            ("7", RequestId::Number(7)),
            ("\"x\"", RequestId::Text("x".into())),
        ] {
            assert_eq!(
                parse(&format!(
                    r#"{{"jsonrpc":"2.0","id":{id},"method":"m","params":{{"a":1}}}}"#
                )),
                Ok(Message::Request(Request {
                    id: expected.clone(),
                    method: "m".into(),
                    params: params.as_object().unwrap().clone(),
                }))
            );
            assert_eq!(
                parse(&format!(
                    r#"{{"jsonrpc":"2.0","method":"notifications/cancelled","params":{{"requestId":{id}}}}}"#
                )),
                Ok(Message::Cancelled(expected))
            );
        }
        for other in [
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":[]}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":null,"error":{}}"#,
        ] {
            assert_eq!(parse(other), Ok(Message::Other), "{other}");
        }
        let one = || Some(RequestId::Number(1));
        let invalid = ProtocolError::InvalidRequest;
        for (line, id, error) in [
            ("[]", None, invalid("a message is one object")),
            (
                r#"{"jsonrpc":"2.0","id":null,"method":"m"}"#,
                None,
                invalid("an id is a string or a whole number"),
            ),
            (
                r#"{"jsonrpc":"2.0","id":1.5,"method":"m"}"#,
                None,
                invalid("an id is a string or a whole number"),
            ),
            (
                r#"{"id":1,"method":"m"}"#,
                one(),
                invalid("`jsonrpc` is not \"2.0\""),
            ),
            (
                r#"{"jsonrpc":"2.0","id":1}"#,
                one(),
                invalid("a request names a method"),
            ),
            (
                r#"{"jsonrpc":"2.0","id":1,"method":"m","params":[]}"#,
                one(),
                ProtocolError::InvalidParams("`params` is not an object".into()),
            ),
        ] {
            assert_eq!(parse(line), Err(Refused { id, error }), "{line}");
        }
        for broken in ["{", "\u{FEFF}{}"] {
            assert!(matches!(
                parse(broken),
                Err(Refused {
                    id: None,
                    error: ProtocolError::NotJson(_)
                })
            ));
        }
    }

    /// A request that carries 2026-07-28 is served with no handshake, and one with no version, a
    /// version of the older generation, no capabilities or a version no one serves is refused with
    /// what the specification gives.
    #[test]
    fn a_modern_request_carries_its_version() {
        let mut protocol = Protocol::default();
        let supported = json!([
            "2026-07-28",
            "2025-11-25",
            "2025-06-18",
            "2025-03-26",
            "2024-11-05"
        ]);
        let mut discovered = answer(&mut protocol, "server/discover", &meta("2026-07-28"));
        let result = discovered["result"].as_object_mut().unwrap();
        assert!(result.remove("instructions").unwrap().is_string());
        assert_eq!(
            discovered,
            json!({ "jsonrpc": "2.0", "id": 1, "result": {
                "resultType": "complete",
                "supportedVersions": supported,
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
                "_meta": { "io.modelcontextprotocol/serverInfo": {
                    "name": "darkroom", "version": env!("CARGO_PKG_VERSION"),
                } },
            } })
        );
        assert_eq!(
            answer(&mut protocol, "tools/list", &meta("1900-01-01")),
            json!({ "jsonrpc": "2.0", "id": 1, "error": {
                "code": -32022,
                "message": "Unsupported protocol version",
                "data": { "supported": supported, "requested": "1900-01-01" },
            } })
        );
        assert_eq!(
            answer(&mut protocol, "tools/list", &meta("2025-11-25")),
            error(
                -32602,
                "protocol version 2025-11-25 opens with `initialize`"
            )
        );
        assert_eq!(
            answer(&mut protocol, "tools/list", &json!({})),
            error(
                -32602,
                "no protocol version: `_meta` has no `io.modelcontextprotocol/protocolVersion`, \
                 and no `initialize` came"
            )
        );
        let mut bare = meta("2026-07-28");
        let keys = bare["_meta"].as_object_mut().unwrap();
        keys.remove("io.modelcontextprotocol/clientCapabilities");
        assert_eq!(
            answer(&mut protocol, "tools/list", &bare),
            error(
                -32602,
                "`_meta` has no `io.modelcontextprotocol/clientCapabilities`"
            )
        );
        for method in ["ping", "nope"] {
            assert_eq!(
                answer(&mut protocol, method, &meta("2026-07-28")),
                error(-32601, &format!("Method not found: {method}"))
            );
        }
    }

    /// `initialize` answers the older version asked for, or the newest of them, and serves the
    /// requests with no version after it; one that carries 2026-07-28 is still a modern one.
    #[test]
    fn initialize_opens_the_older_generation() {
        let mut protocol = Protocol::default();
        assert_eq!(
            answer(&mut protocol, "initialize", &json!({})),
            error(-32602, "`protocolVersion` is not a string")
        );
        for (requested, served) in [
            ("2024-11-05", "2024-11-05"),
            ("2025-03-26", "2025-03-26"),
            ("2025-06-18", "2025-06-18"),
            ("2025-11-25", "2025-11-25"),
            ("2026-07-28", "2025-11-25"),
            ("1900-01-01", "2025-11-25"),
        ] {
            let params = json!({ "protocolVersion": requested });
            let mut opened = answer(&mut protocol, "initialize", &params);
            let result = opened["result"].as_object_mut().unwrap();
            assert!(result.remove("instructions").unwrap().is_string());
            assert_eq!(
                opened["result"],
                json!({
                    "protocolVersion": served,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "darkroom", "version": env!("CARGO_PKG_VERSION") },
                })
            );
        }
        assert_eq!(
            answer(&mut protocol, "ping", &json!({})),
            json!({ "jsonrpc": "2.0", "id": 1, "result": {} })
        );
        assert_eq!(
            answer(&mut protocol, "server/discover", &json!({})),
            error(-32601, "Method not found: server/discover")
        );
        let modern = answer(&mut protocol, "tools/list", &meta("2026-07-28"));
        assert_eq!(modern["result"]["resultType"], "complete");
    }

    /// A call of a tool there is, with arguments that read, is a step for the editor's thread; an
    /// unknown tool is the protocol's error, and arguments that do not read are an answer.
    #[test]
    fn a_call_names_a_tool_and_its_arguments() {
        let mut protocol = Protocol { initialized: true };
        let mut call = |params: Value| {
            let params = params.as_object().unwrap().clone();
            protocol.step("tools/call", params)
        };
        for params in [
            json!({ "name": "darkroom_state" }),
            json!({ "name": "darkroom_ui", "arguments": { "limit": 3 } }),
        ] {
            assert!(matches!(
                call(params),
                Step::Call {
                    generation: Generation::Legacy,
                    ..
                }
            ));
        }
        for (params, expected) in [
            (json!({}), error(-32602, "`name` is not a string")),
            (
                json!({ "name": "darkroom_close" }),
                error(-32602, "Unknown tool: darkroom_close"),
            ),
            (
                json!({ "name": "darkroom_ui", "arguments": 3 }),
                error(-32602, "`arguments` is not an object"),
            ),
            (
                json!({ "name": "darkroom_ui", "arguments": { "limit": -1 } }),
                json!({ "jsonrpc": "2.0", "id": 1, "result": {
                    "content": [{
                        "type": "text",
                        "text": "the arguments do not read: invalid value: integer `-1`, \
                                 expected usize",
                    }],
                    "isError": true,
                } }),
            ),
        ] {
            assert_eq!(
                answer(&mut Protocol { initialized: true }, "tools/call", &params),
                expected
            );
        }
    }
}
