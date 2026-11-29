use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};

use super::agent::Exchange;
use super::{
    AgentEvent, BlockKey, BoxFuture, Codec, Handshake, HostEnv, LaunchSpec, ModelResult, Open, Provider, Quick,
    ReplyTo, SessionStart, Step, agent, capitalize, limits,
};
use crate::Shared;
use crate::model::{
    AgentError, Decision, EffortId, EffortOption, LimitWindow, LimitsOutcome, ModelId, ModelOption, ProbeOutcome,
    ProviderConfig, ProviderInfo, ToolCallId, TurnOutcome,
};

pub(crate) struct Claude;

const SIGN_IN_COMMAND: &str = "claude auth login";

const SERVER: &str = "l1";
const TOOL_PREFIX: &str = "mcp__l1__";
const VERSION_TIMEOUT: Duration = Duration::from_secs(4);
const AUTH_TIMEOUT: Duration = Duration::from_secs(8);

const ENGINE_FLAGS: &[&str] = &[
    "--output-format",
    "--input-format",
    "--verbose",
    "--print",
    "--setting-sources",
    "--settings",
    "--strict-mcp-config",
    "--mcp-config",
    "--plugin-dir",
    "--agents",
    "--no-session-persistence",
    "--tools",
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--disallowed-tools",
    "--permission-prompt-tool",
    "--permission-mode",
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--include-partial-messages",
    "--resume",
    "--continue",
    "--session-id",
    "--fork-session",
    "--system-prompt",
    "--system-prompt-file",
    "--append-system-prompt",
    "--append-system-prompt-file",
    "--bare",
];

/// What `claude --resume <id>` says, in its `result` frame or on stderr, when it has no
/// transcript for the id.
const SESSION_LOST: &str = "No conversation found";

impl Provider for Claude {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            default_name: "Claude".into(),
            default_binary: "claude".into(),
            config_env: "CLAUDE_CONFIG_DIR".into(),
            config_dir_default: "~/.claude".into(),
            sign_in_command: SIGN_IN_COMMAND.into(),
            owned_flags: ENGINE_FLAGS.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    fn fallback_model(&self) -> (ModelId, Option<EffortId>) {
        (ModelId("opus".into()), Some(EffortId("high".into())))
    }

    fn launch_choice(&self, cfg: &ProviderConfig) -> (Option<ModelId>, Option<EffortId>) {
        let args = parse_launch_args(&cfg.launch_args);
        (args.model.map(ModelId), args.effort.map(EffortId))
    }

    fn ignored_flags(&self, cfg: &ProviderConfig) -> Vec<String> {
        parse_launch_args(&cfg.launch_args).ignored
    }

    fn session_lost(&self, error: &AgentError) -> bool {
        match error {
            AgentError::Provider { message } | AgentError::Exited { detail: message, .. } => {
                message.contains(SESSION_LOST)
            }
            AgentError::NotFound { .. } | AgentError::SignedOut => false,
        }
    }

    fn quick_probe<'a>(
        &'a self,
        cfg: &'a ProviderConfig,
        host: &'a HostEnv,
    ) -> BoxFuture<'a, Result<Quick, ProbeOutcome>> {
        Box::pin(quick_probe(cfg, host))
    }

    fn launch(&self, cfg: &ProviderConfig, host: &HostEnv, start: &SessionStart) -> Result<LaunchSpec, AgentError> {
        let program = host.resolve(&cfg.binary_path, "claude").map_err(|binary| AgentError::NotFound { binary })?;
        let (env_set, env_remove) = env(cfg, host, std::env::vars_os());
        Ok(LaunchSpec {
            program,
            args: argv(start, &parse_launch_args(&cfg.launch_args)),
            env_set,
            env_remove,
            cwd: host.cwd.clone(),
        })
    }

    fn codec(&self, cfg: &ProviderConfig, open: Open) -> Box<dyn Codec> {
        Box::new(ClaudeCodec::new(parse_launch_args(&cfg.launch_args).model, open))
    }
}

async fn quick_probe(cfg: &ProviderConfig, host: &HostEnv) -> Result<Quick, ProbeOutcome> {
    let program = host.resolve(&cfg.binary_path, "claude").map_err(|binary| ProbeOutcome::NotFound { binary })?;
    let (env_set, env_remove) = env(cfg, host, std::env::vars_os());
    let run = |args: &'static [&'static str], limit: Duration| {
        let mut command = tokio::process::Command::new(&program);
        command.args(args).current_dir(&host.cwd).stdin(std::process::Stdio::null()).kill_on_drop(true);
        crate::shell_path::hide_console(&mut command);
        for key in &env_remove {
            command.env_remove(key);
        }
        for (key, value) in &env_set {
            command.env(key, value);
        }
        let what = format!("{} {}", program.display(), args.join(" "));
        async move {
            match tokio::time::timeout(limit, command.output()).await {
                Ok(Ok(output)) => Ok(output),
                Ok(Err(e)) => Err(format!("{what}: {e}")),
                Err(_) => Err(format!("{what} did not answer within {} s", limit.as_secs())),
            }
        }
    };
    let broken = |version: Option<String>, message: String| ProbeOutcome::Broken { version, message };
    let version_out = run(&["--version"], VERSION_TIMEOUT).await.map_err(|m| broken(None, m))?;
    let version_text = String::from_utf8_lossy(&version_out.stdout);
    let version = match (version_out.status.success(), parse_version(&version_text)) {
        (true, Some(version)) => version,
        (true, None) => return Err(broken(None, format!("--version printed {:?}", version_text.trim()))),
        (false, _) => {
            return Err(broken(
                None,
                format!(
                    "--version exited with {}: {}",
                    version_out.status,
                    String::from_utf8_lossy(&version_out.stderr).trim()
                ),
            ));
        }
    };
    // Signed out, the CLI still prints its JSON and exits 1, so the exit code is not read.
    let auth_out = run(&["auth", "status"], AUTH_TIMEOUT).await.map_err(|m| broken(Some(version.clone()), m))?;
    let auth_text = String::from_utf8_lossy(&auth_out.stdout);
    let (signed_in, plan) = parse_auth_status(&auth_text)
        .ok_or_else(|| broken(Some(version.clone()), format!("auth status printed {:?}", auth_text.trim())))?;
    Ok(Quick { version, signed_in, plan })
}

pub(crate) fn parse_version(output: &str) -> Option<String> {
    output
        .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .map(|w| w.trim_start_matches('v'))
        .find(|w| {
            w.split('.').count() == 3 && w.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        })
        .map(str::to_owned)
}

pub(crate) fn parse_auth_status(stdout: &str) -> Option<(bool, Option<String>)> {
    let v: Value = serde_json::from_str(stdout.trim()).ok()?;
    let logged_in = v["loggedIn"].as_bool()?;
    let plan = plan_label(v["subscriptionType"].as_str(), v["apiProvider"].as_str(), v["authMethod"].as_str());
    Some((logged_in, plan))
}

/// "Claude Max", "Claude Pro", "API key", "Amazon Bedrock". The CLI spells a plan `max` in `auth
/// status` and `Claude Max` in `initialize`, so only the letters are compared.
pub(crate) fn plan_label(
    subscription: Option<&str>,
    api_provider: Option<&str>,
    auth_method: Option<&str>,
) -> Option<String> {
    match api_provider.map(str::to_ascii_lowercase).as_deref() {
        Some("bedrock") => return Some("Amazon Bedrock".into()),
        Some("vertex") => return Some("Google Vertex".into()),
        Some("foundry") => return Some("Microsoft Foundry".into()),
        _ => {}
    }
    if let Some(raw) = subscription.map(str::trim).filter(|s| !s.is_empty()) {
        let key = raw.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let key = key.strip_prefix("claude").unwrap_or(&key);
        let key = key.strip_suffix("subscription").unwrap_or(key);
        return Some(match key {
            "max" | "maxplan" => "Claude Max".into(),
            "max5" | "max5x" => "Claude Max 5x".into(),
            "max20" | "max20x" => "Claude Max 20x".into(),
            "pro" => "Claude Pro".into(),
            "team" => "Claude Team".into(),
            "enterprise" => "Claude Enterprise".into(),
            "free" => "Claude Free".into(),
            _ => format!("Claude {raw}"),
        });
    }
    match auth_method {
        Some("none") | Some("claude.ai") | None => None,
        Some(_) => Some("API key".into()),
    }
}

fn effort_label(id: &str) -> String {
    match id {
        "low" => "Low".into(),
        "medium" => "Medium".into(),
        "high" => "High".into(),
        "xhigh" => "Extra high".into(),
        "max" => "Max".into(),
        other => capitalize(other),
    }
}

pub(crate) fn models(raw: &[Value], prefer: Option<&str>) -> Vec<ModelOption> {
    let default_resolved = raw.iter().find(|m| m["value"] == "default").and_then(|m| m["resolvedModel"].as_str());
    let listed: Vec<&Value> = raw.iter().filter(|m| m["value"].as_str().is_some_and(|v| v != "default")).collect();
    let resolving_to = |model: &str| listed.iter().find(|m| m["resolvedModel"] == model);
    let recommended = prefer
        .and_then(|p| listed.iter().find(|m| m["value"] == p).or_else(|| resolving_to(p)))
        .or_else(|| default_resolved.and_then(resolving_to))
        .and_then(|m| m["value"].as_str());
    listed
        .iter()
        .map(|m| {
            let id = m["value"].as_str().unwrap_or_default();
            ModelOption {
                id: ModelId(id.to_owned()),
                label: m["displayName"].as_str().unwrap_or(id).to_owned(),
                description: m["description"].as_str().unwrap_or_default().to_owned(),
                efforts: if m["supportsEffort"].as_bool().unwrap_or(false) {
                    m["supportedEffortLevels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|e| EffortOption { id: EffortId(e.to_owned()), label: effort_label(e) })
                        .collect()
                } else {
                    Vec::new()
                },
                recommended: Some(id) == recommended,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LaunchArgs {
    pub passthrough: Vec<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub ignored: Vec<String>,
}

/// Whitespace-separated with single or double quotes grouping. `--flag value`, `--flag=value`, and
/// a bare `--flag` are kept; single-dash and positional tokens are dropped, since a positional
/// would become a prompt.
pub(crate) fn parse_launch_args(raw: &str) -> LaunchArgs {
    let tokens = split_args(raw);
    let mut out = LaunchArgs::default();
    let mut i = 0;
    while i < tokens.len() {
        let token = &tokens[i];
        i += 1;
        if !token.starts_with("--") || token == "--" {
            continue;
        }
        let (flag, mut value) = match token.split_once('=') {
            Some((f, v)) => (f.to_owned(), Some(v.to_owned())),
            None => (token.clone(), None),
        };
        if value.is_none() && tokens.get(i).is_some_and(|next| !next.starts_with('-')) {
            value = Some(tokens[i].clone());
            i += 1;
        }
        match flag.as_str() {
            "--model" => out.model = value.filter(|v| !v.is_empty()),
            "--effort" => out.effort = value.filter(|v| !v.is_empty()),
            owned if ENGINE_FLAGS.contains(&owned) => {
                if !out.ignored.contains(&flag) {
                    out.ignored.push(flag);
                }
            }
            _ => {
                out.passthrough.push(flag);
                out.passthrough.extend(value);
            }
        }
    }
    out
}

fn split_args(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (None, c) => current.push(c),
        }
    }
    if started || !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// `--setting-sources=` drops hooks, plugins, and user settings; `--strict-mcp-config` drops
/// account connectors; `--tools=` removes every built-in tool; `--permission-prompt-tool=stdio`
/// makes permission asks reach the host.
pub(crate) fn argv(start: &SessionStart, args: &LaunchArgs) -> Vec<String> {
    let mut argv: Vec<String> = args.passthrough.clone();
    argv.extend(
        [
            "--output-format",
            "stream-json",
            "--verbose",
            "--input-format",
            "stream-json",
            "--setting-sources=",
            "--strict-mcp-config",
            "--tools=",
            "--permission-prompt-tool=stdio",
            "--permission-mode=default",
        ]
        .map(str::to_owned),
    );
    if let Some(model) = start.model.as_ref().map(|m| m.0.clone()).or_else(|| args.model.clone()) {
        argv.extend(["--model".into(), model]);
    }
    if let Some(effort) = start.effort.as_ref().map(|e| e.0.clone()).or_else(|| args.effort.clone()) {
        argv.extend(["--effort".into(), effort]);
    }
    argv.push("--include-partial-messages".into());
    if let Some(id) = &start.resume {
        argv.extend(["--resume".into(), id.clone()]);
    }
    argv
}

/// Starts from the engine's env, drops what leaks in from whatever launched the app (another
/// Claude Code session, a different login), and sets what the SDK sets.
pub(crate) fn env(
    cfg: &ProviderConfig,
    host: &HostEnv,
    parent: impl Iterator<Item = (OsString, OsString)>,
) -> (Vec<(OsString, OsString)>, Vec<OsString>) {
    let remove: Vec<OsString> = parent
        .map(|(k, _)| k)
        .filter(|k| {
            let k = k.to_string_lossy();
            k == "CLAUDECODE"
                || k.starts_with("CLAUDE_CODE_")
                || [
                    "CLAUDE_EFFORT",
                    "CLAUDE_AGENT_SDK_VERSION",
                    "NODE_OPTIONS",
                    "ANTHROPIC_API_KEY",
                    "ANTHROPIC_AUTH_TOKEN",
                ]
                .contains(&k.as_ref())
        })
        .collect();
    let mut set: Vec<(OsString, OsString)> = vec![("PATH".into(), host.path.clone())];
    let config_dir = cfg.config_dir.trim();
    if !config_dir.is_empty() {
        set.push(("CLAUDE_CONFIG_DIR".into(), host.expand_home(config_dir).into_os_string()));
    }
    set.extend(
        [
            ("CLAUDE_CODE_ENTRYPOINT", "sdk-ts"),
            ("CLAUDE_CODE_SDK_READS_SESSION_STATE", "1"),
            ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
            ("CLAUDE_CODE_AUTO_CONNECT_IDE", "0"),
            ("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v))),
    );
    (set, remove)
}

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

const USAGE_REQUEST_ID: &str = "l1-usage";

pub(crate) struct UsageExchange;

impl Exchange for UsageExchange {
    type Output = Result<ClaudeUsage, String>;

    fn open(&mut self) -> Vec<String> {
        vec![json!({ "type": "control_request", "request_id": USAGE_REQUEST_ID, "request": { "subtype": "get_usage", "skip_behaviors": true } }).to_string()]
    }

    fn read(&mut self, line: &str) -> Option<Self::Output> {
        let v = serde_json::from_str::<Value>(line).ok()?;
        let response = &v["response"];
        if v["type"] != "control_response" || response["request_id"] != USAGE_REQUEST_ID {
            return None;
        }
        Some(if response["subtype"] == "success" {
            parse_usage(&response["response"])
        } else {
            Err(response["error"].as_str().unwrap_or("get_usage failed").to_owned())
        })
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum ClaudeUsage {
    Limited { plan: Option<String>, windows: Vec<LimitWindow> },
    NoRateLimits { plan: Option<String> },
}

pub(crate) fn parse_usage(response: &Value) -> Result<ClaudeUsage, String> {
    let plan = plan_label(response["subscription_type"].as_str(), None, None)
        .map(|p| p.strip_prefix("Claude ").map(str::to_owned).unwrap_or(p));
    let rate_limits = &response["rate_limits"];
    if response["rate_limits_available"] != true || rate_limits.is_null() {
        return Ok(ClaudeUsage::NoRateLimits { plan });
    }
    let entries = rate_limits["limits"].as_array().ok_or("get_usage answered with no rate_limits.limits list")?;
    Ok(ClaudeUsage::Limited { plan, windows: entries.iter().filter_map(usage_window).collect() })
}

fn usage_window(entry: &Value) -> Option<LimitWindow> {
    let left_percent = 100 - entry["percent"].as_f64()?.clamp(0.0, 100.0).round() as u8;
    let kind = entry["kind"].as_str().unwrap_or_default();
    let scope = entry["scope"]["model"]["display_name"].as_str();
    let base = match kind {
        "session" => "Session".to_owned(),
        "weekly_all" | "weekly_scoped" => "Weekly".to_owned(),
        _ => capitalize(entry["group"].as_str().unwrap_or(kind)),
    };
    let (id, label) = match scope {
        Some(scope) => (format!("{kind}:{scope}"), format!("{base} · {scope}")),
        None => (kind.to_owned(), base),
    };
    let resets_at_ms = entry["resets_at"]
        .as_str()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis());
    Some(LimitWindow {
        id,
        label,
        left_percent,
        resets_at_ms,
        level: limits::level(left_percent, entry["severity"].as_str()),
    })
}

pub(crate) async fn read_limits(shared: &Shared, cfg: &ProviderConfig, host: &HostEnv) -> LimitsOutcome {
    let spec = match Claude.launch(cfg, host, &SessionStart { model: None, effort: None, resume: None }) {
        Ok(spec) => spec,
        Err(AgentError::NotFound { binary }) => return LimitsOutcome::NotFound { binary },
        Err(other) => return limits::start_failed(agent::StartError::Reported(other)),
    };
    let usage = match agent::exchange(shared, &spec, UsageExchange).await {
        Ok(Ok(usage)) => usage,
        Ok(Err(message)) => return LimitsOutcome::Failed { message },
        Err(e) => return limits::start_failed(e),
    };
    let signed_in = match &usage {
        ClaudeUsage::Limited { .. } => None,
        ClaudeUsage::NoRateLimits { .. } => quick_probe(cfg, host).await.ok().map(|quick| quick.signed_in),
    };
    usage_outcome(usage, signed_in)
}

/// `get_usage` answers a signed-out CLI and an API-key sign-in alike, so `auth status` decides.
fn usage_outcome(usage: ClaudeUsage, signed_in: Option<bool>) -> LimitsOutcome {
    match usage {
        ClaudeUsage::Limited { plan, windows } => LimitsOutcome::Ready { plan, windows },
        ClaudeUsage::NoRateLimits { .. } if signed_in == Some(false) => {
            LimitsOutcome::SignedOut { sign_in_command: SIGN_IN_COMMAND.into() }
        }
        ClaudeUsage::NoRateLimits { plan } => LimitsOutcome::NoLimits { plan },
    }
}

#[cfg(test)]
mod tests;
