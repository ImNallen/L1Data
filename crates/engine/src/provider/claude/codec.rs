use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{models, plan_label};
use crate::model::{AgentError, Decision, ToolCallId, TurnOutcome};
use crate::provider::{AgentEvent, BlockKey, Codec, Handshake, ModelResult, Open, ReplyTo, Step};

const SERVER: &str = "l1";
const TOOL_PREFIX: &str = "mcp__l1__";

enum HostRequest {
    Initialize,
    Interrupt,
}

pub(crate) struct ClaudeCodec {
    next_request: u64,
    pending: HashMap<String, HostRequest>,
    prefer_model: Option<String>,
    open: Open,
    message: u32,
    text_blocks: HashSet<BlockKey>,
    calls_by_rpc_id: HashMap<String, ToolCallId>,
    interrupted: bool,
}

impl ClaudeCodec {
    pub(crate) fn new(prefer_model: Option<String>, open: Open) -> Self {
        Self {
            next_request: 0,
            pending: HashMap::new(),
            prefer_model,
            open,
            message: 0,
            text_blocks: HashSet::new(),
            calls_by_rpc_id: HashMap::new(),
            interrupted: false,
        }
    }

    fn request(&mut self, kind: HostRequest, body: Value) -> String {
        self.next_request += 1;
        let id = format!("req_{}", self.next_request);
        self.pending.insert(id.clone(), kind);
        json!({ "type": "control_request", "request_id": id, "request": body }).to_string()
    }

    fn handshake(&self, response: &Value) -> Handshake {
        let account = &response["account"];
        Handshake {
            version: response["claude_code_version"].as_str().map(str::to_owned),
            plan: plan_label(account["subscriptionType"].as_str(), account["apiProvider"].as_str(), None),
            models: models(response["models"].as_array().map_or(&[][..], Vec::as_slice), self.prefer_model.as_deref()),
        }
    }

    fn mcp(&mut self, request_id: &str, message: &Value) -> Step {
        let rpc_id = message.get("id").cloned().unwrap_or(json!(0));
        let reply = |result: Value| Step {
            replies: vec![mcp_reply(request_id, json!({ "jsonrpc": "2.0", "id": rpc_id, "result": result }))],
            events: Vec::new(),
        };
        match message["method"].as_str() {
            Some("initialize") => reply(json!({
                "protocolVersion": message["params"]["protocolVersion"],
                "capabilities": { "tools": { "listChanged": true } },
                "serverInfo": { "name": SERVER, "version": env!("CARGO_PKG_VERSION") },
            })),
            Some("tools/list") => reply(json!({
                "tools": self.open.tools.iter().map(|t| json!({ "name": t.name, "description": t.description, "inputSchema": (t.input_schema)() })).collect::<Vec<_>>()
            })),
            Some("tools/call") => {
                let params = &message["params"];
                let call = ToolCallId(
                    params["_meta"]["claudecode/toolUseId"]
                        .as_str()
                        .map_or_else(|| format!("rpc-{rpc_id}"), str::to_owned),
                );
                self.calls_by_rpc_id.insert(rpc_id.to_string(), call.clone());
                Step {
                    replies: Vec::new(),
                    events: vec![AgentEvent::ToolCall {
                        reply: ReplyTo::new(json!({ "request_id": request_id, "id": rpc_id })),
                        call,
                        name: params["name"].as_str().unwrap_or_default().to_owned(),
                        input: params.get("arguments").cloned().unwrap_or(json!({})),
                    }],
                }
            }
            Some("notifications/cancelled") => {
                let cancelled = message["params"]["requestId"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| message["params"]["requestId"].as_u64().map(|n| n.to_string()));
                let mut step = reply(json!({}));
                if let Some(call) = cancelled.and_then(|id| self.calls_by_rpc_id.remove(&id)) {
                    step.events.push(AgentEvent::ToolCancelled { call });
                }
                step
            }
            Some(method) if method.starts_with("notifications/") => reply(json!({})),
            _ => Step {
                replies: vec![mcp_reply(
                    request_id,
                    json!({ "jsonrpc": "2.0", "id": rpc_id, "error": { "code": -32601, "message": "method not found" } }),
                )],
                events: Vec::new(),
            },
        }
    }

    fn result(&self, v: &Value) -> TurnOutcome {
        if self.interrupted {
            return TurnOutcome::Stopped;
        }
        if v["subtype"] == "success" && !v["is_error"].as_bool().unwrap_or(false) {
            return TurnOutcome::Completed;
        }
        let message = v["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .next()
            .map(str::to_owned)
            .or_else(|| v["result"].as_str().filter(|s| !s.is_empty()).map(str::to_owned))
            .unwrap_or_else(|| v["subtype"].as_str().unwrap_or("error").to_owned());
        let signed_out = v["api_error_status"].as_u64() == Some(401)
            || message.contains("/login")
            || message.contains("Not logged in");
        TurnOutcome::Failed { error: if signed_out { AgentError::SignedOut } else { AgentError::Provider { message } } }
    }
}

fn mcp_reply(request_id: &str, rpc: Value) -> String {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": { "mcp_response": rpc } } }).to_string()
}

fn control_error(request_id: &str, error: &str) -> String {
    json!({ "type": "control_response", "response": { "subtype": "error", "request_id": request_id, "error": error } })
        .to_string()
}

fn tool_name(name: &str) -> String {
    name.strip_prefix(TOOL_PREFIX).unwrap_or(name).to_owned()
}

impl Codec for ClaudeCodec {
    fn open(&mut self) -> Vec<String> {
        vec![self.request(
            HostRequest::Initialize,
            json!({ "subtype": "initialize", "systemPrompt": self.open.system_prompt, "sdkMcpServers": [SERVER] }),
        )]
    }

    fn user_turn(&mut self, text: &str) -> Vec<String> {
        vec![json!({ "type": "user", "session_id": "", "message": { "role": "user", "content": [{ "type": "text", "text": text }] }, "parent_tool_use_id": null }).to_string()]
    }

    fn interrupt(&mut self) -> Vec<String> {
        self.interrupted = true;
        vec![self.request(HostRequest::Interrupt, json!({ "subtype": "interrupt" }))]
    }

    fn permission(&mut self, reply: &ReplyTo, decision: Decision, input: &Value, message: &str) -> Vec<String> {
        let (request_id, tool_use_id) = (reply.field("request_id"), reply.field("tool_use_id"));
        let response = match decision {
            Decision::Run => json!({ "behavior": "allow", "updatedInput": input, "toolUseID": tool_use_id }),
            Decision::Deny => json!({ "behavior": "deny", "message": message, "toolUseID": tool_use_id }),
        };
        vec![json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } }).to_string()]
    }

    fn tool_result(&mut self, reply: &ReplyTo, result: &ModelResult) -> Vec<String> {
        let rpc_id = reply.field("id");
        self.calls_by_rpc_id.remove(&rpc_id.to_string());
        let mut body = json!({ "content": [{ "type": "text", "text": result.text }] });
        if result.is_error {
            body["isError"] = json!(true);
        }
        vec![mcp_reply(
            reply.field("request_id").as_str().unwrap_or_default(),
            json!({ "jsonrpc": "2.0", "id": rpc_id, "result": body }),
        )]
    }

    fn read(&mut self, line: &str) -> Step {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Step::default() };
        let event = |event: AgentEvent| Step { replies: Vec::new(), events: vec![event] };
        match v["type"].as_str() {
            Some("control_response") => {
                let response = &v["response"];
                let Some(kind) = response["request_id"].as_str().and_then(|id| self.pending.remove(id)) else {
                    return Step::default();
                };
                match kind {
                    HostRequest::Initialize if response["subtype"] == "success" => {
                        event(AgentEvent::Ready(self.handshake(&response["response"])))
                    }
                    HostRequest::Initialize => {
                        let message = response["error"].as_str().unwrap_or("initialize failed").to_owned();
                        event(AgentEvent::TurnEnded(TurnOutcome::Failed { error: AgentError::Provider { message } }))
                    }
                    HostRequest::Interrupt => Step::default(),
                }
            }
            Some("control_request") => {
                let request_id = v["request_id"].as_str().unwrap_or_default().to_owned();
                let request = &v["request"];
                match request["subtype"].as_str() {
                    Some("mcp_message") if request["server_name"] == SERVER => {
                        self.mcp(&request_id, &request["message"])
                    }
                    Some("can_use_tool") => event(AgentEvent::Permission {
                        reply: ReplyTo::new(json!({ "request_id": request_id, "tool_use_id": request["tool_use_id"] })),
                        call: ToolCallId(request["tool_use_id"].as_str().unwrap_or_default().to_owned()),
                        name: tool_name(request["tool_name"].as_str().unwrap_or_default()),
                        input: request.get("input").cloned().unwrap_or(json!({})),
                    }),
                    _ => Step { replies: vec![control_error(&request_id, "unsupported")], events: Vec::new() },
                }
            }
            Some("system") if v["subtype"] == "init" => {
                event(AgentEvent::TurnStarted { session_id: v["session_id"].as_str().unwrap_or_default().to_owned() })
            }
            Some("stream_event") if v["parent_tool_use_id"].is_null() => {
                let ev = &v["event"];
                let key = |index: &Value| BlockKey { message: self.message, index: index.as_u64().unwrap_or(0) as u32 };
                match ev["type"].as_str() {
                    Some("message_start") => {
                        self.message += 1;
                        Step::default()
                    }
                    Some("content_block_delta") if ev["delta"]["type"] == "text_delta" => {
                        let block = key(&ev["index"]);
                        self.text_blocks.insert(block);
                        event(AgentEvent::Text {
                            block,
                            delta: ev["delta"]["text"].as_str().unwrap_or_default().to_owned(),
                        })
                    }
                    Some("content_block_stop") if self.text_blocks.remove(&key(&ev["index"])) => {
                        event(AgentEvent::TextDone { block: key(&ev["index"]) })
                    }
                    _ => Step::default(),
                }
            }
            Some("assistant") if v["parent_tool_use_id"].is_null() => Step {
                replies: Vec::new(),
                events: v["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|block| block["type"] == "tool_use")
                    .map(|block| AgentEvent::ToolUse {
                        call: ToolCallId(block["id"].as_str().unwrap_or_default().to_owned()),
                        name: tool_name(block["name"].as_str().unwrap_or_default()),
                        input: block.get("input").cloned().unwrap_or(json!({})),
                    })
                    .collect(),
            },
            Some("result") => event(AgentEvent::TurnEnded(self.result(&v))),
            _ => Step::default(),
        }
    }
}
