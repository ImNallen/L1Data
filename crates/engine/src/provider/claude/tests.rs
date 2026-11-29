use super::*;
use crate::model::LimitLevel;
use crate::model::{Decision, ToolCallId, TurnOutcome};
use crate::provider::ToolSpec;
use crate::provider::{AgentEvent, BlockKey, ModelResult, Step};

const INITIALIZE: &str = include_str!("../../../tests/fixtures/claude/initialize.jsonl");
const TURN: &str = include_str!("../../../tests/fixtures/claude/turn.jsonl");
const MCP: &str = include_str!("../../../tests/fixtures/claude/mcp.jsonl");
const PERMISSIONS: &str = include_str!("../../../tests/fixtures/claude/permissions.jsonl");
const INTERRUPT: &str = include_str!("../../../tests/fixtures/claude/interrupt.jsonl");
const RESUME: &str = include_str!("../../../tests/fixtures/claude/resume.jsonl");

fn frames(fixture: &str) -> Vec<Value> {
    fixture
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}

fn frame(fixture: &str, pick: impl Fn(&Value) -> bool) -> &str {
    fixture
        .lines()
        .find(|l| !l.trim().is_empty() && pick(&serde_json::from_str::<Value>(l).unwrap()))
        .expect("a frame matching the predicate")
}

fn json(line: &str) -> Value {
    serde_json::from_str(line).unwrap()
}

fn opened() -> ClaudeCodec {
    let mut codec = ClaudeCodec::new(None, Open { system_prompt: "You are the assistant.", tools: &TOOLS });
    let lines = codec.open();
    assert_eq!(
        json(&lines[0])["request"],
        json!({ "subtype": "initialize", "systemPrompt": "You are the assistant.", "sdkMcpServers": ["l1"] })
    );
    codec
}

static TOOLS: [ToolSpec; 1] = [ToolSpec {
    name: "get_secret_word",
    description: "Returns the secret word. Call this when the user asks for the secret word.",
    input_schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
}];

fn initialize_response() -> String {
    let mut v = json(frame(INITIALIZE, |v| v["type"] == "control_response"));
    v["response"]["request_id"] = json!("req_1");
    v.to_string()
}

#[test]
fn the_initialize_response_yields_version_plan_and_models_with_the_default_alias_hidden() {
    let mut codec = opened();
    let step = codec.read(&initialize_response());
    assert!(step.replies.is_empty());
    let [AgentEvent::Ready(handshake)] = step.events.as_slice() else { panic!("{:?}", step.events) };
    assert_eq!(handshake.version.as_deref(), Some("2.1.301"));
    assert_eq!(handshake.plan.as_deref(), Some("Claude Max"));
    let ids: Vec<&str> = handshake.models.iter().map(|m| m.id.0.as_str()).collect();
    assert_eq!(ids[..5], ["opus", "fable", "sonnet", "haiku", "claude-haiku-4-5-20251001"]);
    assert_eq!(handshake.models.len(), 12, "13 captured minus the default alias");
    let recommended: Vec<&str> = handshake.models.iter().filter(|m| m.recommended).map(|m| m.id.0.as_str()).collect();
    assert_eq!(recommended, ["opus"]);
    assert_eq!(handshake.models[0].label, "Opus 5.5");
    assert_eq!(
        handshake.models[0].efforts.iter().map(|e| format!("{}={}", e.id.0, e.label)).collect::<Vec<_>>(),
        ["low=Low", "medium=Medium", "high=High", "xhigh=Extra high", "max=Max"]
    );
    assert!(handshake.models[4].efforts.is_empty(), "a model without effort support lists none");
    assert_eq!(handshake.models.iter().find(|m| m.id.0 == "claude-opus-4-6").unwrap().efforts.len(), 4);
    assert_eq!(codec.read(&initialize_response()), Step::default(), "an answer to an unknown request is ignored");
}

#[test]
fn a_launch_argument_model_names_the_recommended_one_by_value_or_by_resolved_model() {
    let recommended_with = |launch_args: &str| {
        let cfg = ProviderConfig {
            launch_args: launch_args.into(),
            ..crate::model::default_config(crate::model::ProviderKind::Claude)
        };
        let mut codec = Claude.codec(&cfg, Open::PROBE);
        codec.open();
        let step = codec.read(&initialize_response());
        let [AgentEvent::Ready(handshake)] = step.events.as_slice() else { panic!("{:?}", step.events) };
        handshake.models.iter().filter(|m| m.recommended).map(|m| m.id.0.clone()).collect::<Vec<_>>()
    };
    assert_eq!(recommended_with("--model claude-opus-5-5"), ["opus"]);
    assert_eq!(recommended_with("--model claude-sonnet-5-5"), ["sonnet"], "a resolved model that is not the default's");
    assert_eq!(recommended_with("--model sonnet"), ["sonnet"]);
    assert_eq!(recommended_with("--model nope"), ["opus"], "an unknown model falls back to the default's model");
}

#[test]
fn owned_flags_are_the_launch_arguments_that_change_nothing_and_are_reported_ignored() {
    let owned = Claude.info().owned_flags;
    for flag in &owned {
        let args = parse_launch_args(&format!("{flag} x"));
        assert_eq!(
            (args.passthrough, args.model, args.effort, args.ignored),
            (vec![], None, None, vec![flag.clone()]),
            "{flag}"
        );
    }
    for flag in [
        "--permission-mode",
        "--plugin-dir",
        "--agents",
        "--append-system-prompt-file",
        "--no-session-persistence",
        "--mcp-config",
        "--settings",
    ] {
        assert!(owned.contains(&flag.to_owned()), "{flag} is not owned");
    }
    assert!(!owned.iter().any(|f| f == "--model" || f == "--effort"), "{owned:?}");
    let cfg = ProviderConfig {
        launch_args: "--verbose --verbose --betas x --settings=/s".into(),
        ..crate::model::default_config(crate::model::ProviderKind::Claude)
    };
    assert_eq!(Claude.ignored_flags(&cfg), ["--verbose", "--settings"], "as typed, each once, in order");
}

#[test]
fn a_lost_session_is_the_no_conversation_found_text_in_the_result_or_on_stderr() {
    let lost = "No conversation found with session ID: 11111111-2222-4333-8444-555555555555";
    assert!(Claude.session_lost(&AgentError::Provider { message: lost.into() }));
    assert!(Claude.session_lost(&AgentError::Exited { code: Some(1), detail: format!("warn: something\n{lost}\n") }));
    assert!(!Claude.session_lost(&AgentError::Provider { message: "Overloaded".into() }));
    assert!(!Claude.session_lost(&AgentError::Exited { code: Some(1), detail: "killed".into() }));
    assert!(!Claude.session_lost(&AgentError::SignedOut));
}

#[test]
fn the_mcp_handshake_is_answered_by_the_codec_with_the_captured_shapes() {
    let mut codec = opened();
    let frames = frames(MCP);
    let requests: Vec<&Value> = frames.iter().filter(|f| f["type"] == "control_request").collect();
    let answers: Vec<&Value> = frames.iter().filter(|f| f["type"] == "control_response").collect();
    let init = codec.read(&requests[0].to_string());
    assert!(init.events.is_empty());
    let mut mine = json(&init.replies[0]);
    mine["response"]["response"]["mcp_response"]["result"]["serverInfo"]["version"] =
        answers[0]["response"]["response"]["mcp_response"]["result"]["serverInfo"]["version"].clone();
    assert_eq!(mine, *answers[0]);
    let initialized = codec.read(&requests[1].to_string());
    assert_eq!(json(&initialized.replies[0]), *answers[1], "a notification gets the SDK's dummy reply");
    let list = codec.read(&requests[2].to_string());
    assert_eq!(json(&list.replies[0]), *answers[2]);
}

#[test]
fn a_tools_call_carries_the_tool_use_id_and_its_answer_matches_the_captured_one() {
    let mut codec = opened();
    let frames = frames(MCP);
    let call = frames.iter().find(|f| f["request"]["message"]["method"] == "tools/call").unwrap();
    let step = codec.read(&call.to_string());
    assert!(step.replies.is_empty());
    let [AgentEvent::ToolCall { reply, call: id, name, input }] = step.events.as_slice() else {
        panic!("{:?}", step.events)
    };
    assert_eq!(
        (id.0.as_str(), name.as_str(), input),
        ("toolu_01VWceXctBsdrbyvCTabAGKN", "get_secret_word", &json!({}))
    );
    let answer = codec.tool_result(reply, &ModelResult { text: "pineapple".into(), is_error: false });
    let captured = frames
        .iter()
        .find(|f| f["response"]["response"]["mcp_response"]["result"]["content"][0]["text"] == "pineapple")
        .unwrap();
    assert_eq!(json(&answer[0]), *captured);
    let error = codec.tool_result(reply, &ModelResult { text: "boom".into(), is_error: true });
    assert_eq!(json(&error[0])["response"]["response"]["mcp_response"]["result"]["isError"], json!(true));
    let unknown = codec.read(&json!({ "type": "control_request", "request_id": "r9", "request": { "subtype": "mcp_message", "server_name": "l1", "message": { "jsonrpc": "2.0", "id": 7, "method": "resources/list" } } }).to_string());
    assert_eq!(json(&unknown.replies[0])["response"]["response"]["mcp_response"]["error"]["code"], json!(-32601));
}

#[test]
fn a_cancelled_notification_names_the_call_it_cancels() {
    let mut codec = opened();
    let call = frames(MCP).into_iter().find(|f| f["request"]["message"]["method"] == "tools/call").unwrap();
    codec.read(&call.to_string());
    let cancel = json!({ "type": "control_request", "request_id": "c1", "request": { "subtype": "mcp_message", "server_name": "l1", "message": { "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 2 } } } });
    let step = codec.read(&cancel.to_string());
    assert_eq!(
        step.events,
        vec![AgentEvent::ToolCancelled { call: ToolCallId("toolu_01VWceXctBsdrbyvCTabAGKN".into()) }]
    );
    assert_eq!(json(&step.replies[0])["response"]["response"]["mcp_response"]["result"], json!({}));
}

#[test]
fn can_use_tool_becomes_a_permission_event_answered_with_the_captured_allow_and_deny() {
    let mut codec = opened();
    let ask = frame(PERMISSIONS, |v| v["request"]["tool_name"] == "mcp__l1__get_secret_word");
    let step = codec.read(ask);
    let [AgentEvent::Permission { reply, call, name, input }] = step.events.as_slice() else {
        panic!("{:?}", step.events)
    };
    assert_eq!(
        (call.0.as_str(), name.as_str(), input),
        ("toolu_01VWceXctBsdrbyvCTabAGKN", "get_secret_word", &json!({}))
    );
    let allow = codec.permission(reply, Decision::Run, input, "");
    assert_eq!(json(&allow[0]), json(frame(PERMISSIONS, |v| v["response"]["response"]["behavior"] == "allow")));
    let deny = json(&codec.permission(reply, Decision::Deny, input, "The user declined this tool call.")[0]);
    let captured = json(frame(PERMISSIONS, |v| v["response"]["response"]["behavior"] == "deny"));
    assert_eq!(deny["response"]["response"]["message"], captured["response"]["response"]["message"]);
    let keys = |v: &Value| v["response"]["response"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(
        keys(&deny),
        keys(&captured),
        "the deny answer has the captured keys; the captured one denied another call"
    );
    let other = codec.read(
        &json!({ "type": "control_request", "request_id": "h1", "request": { "subtype": "hook_callback" } })
            .to_string(),
    );
    assert_eq!(
        json(&other.replies[0])["response"],
        json!({ "subtype": "error", "request_id": "h1", "error": "unsupported" })
    );
}

#[test]
fn a_turn_streams_text_keyed_by_message_and_block_then_ends_completed() {
    let mut codec = opened();
    let mut events = Vec::new();
    for line in TURN.lines().filter(|l| !l.trim().is_empty()) {
        let step = codec.read(line);
        assert!(step.replies.is_empty(), "{line}");
        events.extend(step.events);
    }
    assert_eq!(
        events,
        vec![
            AgentEvent::TurnStarted { session_id: "47f4ae39-701c-42cb-8889-9c74f6359898".into() },
            AgentEvent::Text { block: BlockKey { message: 1, index: 0 }, delta: "391".into() },
            AgentEvent::TextDone { block: BlockKey { message: 1, index: 0 } },
            AgentEvent::TurnEnded(TurnOutcome::Completed),
        ]
    );
    let second = codec.read(frame(TURN, |v| v["event"]["type"] == "message_start"));
    assert!(second.events.is_empty());
    let delta = codec.read(frame(TURN, |v| v["event"]["delta"]["type"] == "text_delta"));
    assert_eq!(
        delta.events,
        vec![AgentEvent::Text { block: BlockKey { message: 2, index: 0 }, delta: "391".into() }],
        "the next message restarts the block index under a new message number"
    );
    let stop_without_text = codec.read(&json!({ "type": "stream_event", "event": { "type": "content_block_stop", "index": 3 }, "parent_tool_use_id": null }).to_string());
    assert_eq!(stop_without_text, Step::default(), "a stop for a block that streamed no text is not a TextDone");
}

#[test]
fn an_assistant_frame_with_a_tool_use_block_becomes_one_tool_use_event() {
    let mut codec = opened();
    let step = codec.read(frame(MCP, |v| v["type"] == "assistant"));
    assert_eq!(
        step.events,
        vec![AgentEvent::ToolUse {
            call: ToolCallId("toolu_01VWceXctBsdrbyvCTabAGKN".into()),
            name: "get_secret_word".into(),
            input: json!({})
        }]
    );
    let text_only = codec.read(frame(TURN, |v| v["type"] == "assistant"));
    assert_eq!(text_only, Step::default());
}

#[test]
fn results_map_to_completed_stopped_signed_out_and_provider_errors() {
    let mut codec = opened();
    let success = frame(TURN, |v| v["type"] == "result");
    assert_eq!(codec.read(success).events, vec![AgentEvent::TurnEnded(TurnOutcome::Completed)]);
    let denied = frame(PERMISSIONS, |v| v["type"] == "result");
    assert_eq!(
        codec.read(denied).events,
        vec![AgentEvent::TurnEnded(TurnOutcome::Completed)],
        "a denied tool is not a failed turn"
    );
    let lost = frame(RESUME, |v| v["type"] == "result" && v["is_error"] == true);
    assert_eq!(
        codec.read(lost).events,
        vec![AgentEvent::TurnEnded(TurnOutcome::Failed {
            error: AgentError::Provider {
                message: "No conversation found with session ID: 11111111-2222-4333-8444-555555555555".into()
            }
        })]
    );
    let mut unauthorized = json(lost);
    unauthorized["api_error_status"] = json!(401);
    assert_eq!(
        codec.read(&unauthorized.to_string()).events,
        vec![AgentEvent::TurnEnded(TurnOutcome::Failed { error: AgentError::SignedOut })]
    );
    let mut login = json(lost);
    login["errors"] = json!([]);
    login["result"] = json!("Not logged in · Please run /login");
    assert_eq!(
        codec.read(&login.to_string()).events,
        vec![AgentEvent::TurnEnded(TurnOutcome::Failed { error: AgentError::SignedOut })]
    );
}

#[test]
fn an_interrupt_request_matches_the_capture_and_the_aborted_result_is_stopped() {
    let mut codec = opened();
    let lines = codec.interrupt();
    let captured = json(frame(INTERRUPT, |v| v["request"]["subtype"] == "interrupt"));
    assert_eq!(json(&lines[0])["request"], captured["request"]);
    let response = frame(INTERRUPT, |v| v["response"]["response"]["still_queued"].is_array());
    let mut response = json(response);
    response["response"]["request_id"] = json!("req_2");
    assert_eq!(codec.read(&response.to_string()), Step::default());
    assert_eq!(
        codec.read(frame(INTERRUPT, |v| v["type"] == "result")).events,
        vec![AgentEvent::TurnEnded(TurnOutcome::Stopped)]
    );
}

#[test]
fn the_user_turn_matches_the_captured_line() {
    let mut codec = opened();
    let line = codec.user_turn("What is 17 times 23? Think briefly, then reply with only the number.");
    assert_eq!(json(&line[0]), json(frame(TURN, |v| v["type"] == "user")));
}

#[test]
fn unknown_and_unparseable_lines_yield_nothing() {
    let mut codec = opened();
    for line in TURN.lines().chain(INTERRUPT.lines()).chain(RESUME.lines()).filter(|l| !l.trim().is_empty()) {
        let v = json(line);
        let known = ["control_response", "control_request", "result"].contains(&v["type"].as_str().unwrap_or_default())
            || (v["type"] == "system" && v["subtype"] == "init")
            || (v["type"] == "stream_event"
                && (v["event"]["type"] == "message_start"
                    || v["event"]["delta"]["type"] == "text_delta"
                    || v["event"]["type"] == "content_block_stop"));
        if known {
            continue;
        }
        assert_eq!(codec.read(line), Step::default(), "{line}");
    }
    assert_eq!(codec.read("not json"), Step::default());
    assert_eq!(codec.read(""), Step::default());
    let subagent = json!({ "type": "stream_event", "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "x" } }, "parent_tool_use_id": "toolu_parent" });
    assert_eq!(codec.read(&subagent.to_string()), Step::default(), "a subagent's text is not the reply");
}

const USAGE: &str = include_str!("../../../tests/fixtures/claude/usage.jsonl");
const USAGE_SIGNED_OUT: &str = include_str!("../../../tests/fixtures/claude/usage-signed-out.jsonl");

#[test]
fn the_usage_request_is_one_get_usage_control_request() {
    assert_eq!(
        UsageExchange.open().iter().map(|l| json(l)).collect::<Vec<_>>(),
        [
            json!({ "type": "control_request", "request_id": "l1-usage", "request": { "subtype": "get_usage", "skip_behaviors": true } })
        ]
    );
}

#[test]
fn the_captured_usage_reads_three_windows_from_the_limits_list_alone() {
    let Some(Ok(usage)) = UsageExchange.read(USAGE.trim()) else { panic!("the captured reply is the answer") };
    let window = |id: &str, label: &str, left_percent: u8, resets_at_ms: i64| LimitWindow {
        id: id.into(),
        label: label.into(),
        left_percent,
        resets_at_ms: Some(resets_at_ms),
        level: LimitLevel::Normal,
    };
    assert_eq!(
        usage,
        ClaudeUsage::Limited {
            plan: Some("Max".into()),
            windows: vec![
                window("session", "Session", 92, 1_792_198_799_595),
                window("weekly_all", "Weekly", 98, 1_792_774_799_595),
                window("weekly_scoped:Fable", "Weekly · Fable", 98, 1_792_774_799_595),
            ],
        }
    );
}

#[test]
fn signed_out_the_reply_succeeds_with_no_rate_limits() {
    assert_eq!(UsageExchange.read(USAGE_SIGNED_OUT.trim()), Some(Ok(ClaudeUsage::NoRateLimits { plan: None })));
    let unavailable =
        json!({ "subscription_type": "pro", "rate_limits_available": false, "rate_limits": { "limits": [] } });
    assert_eq!(parse_usage(&unavailable), Ok(ClaudeUsage::NoRateLimits { plan: Some("Pro".into()) }));
    assert_eq!(
        parse_usage(&json!({ "rate_limits_available": true, "rate_limits": {} })),
        Err("get_usage answered with no rate_limits.limits list".into())
    );
}

#[test]
fn no_rate_limits_read_as_signed_out_only_when_auth_status_says_so() {
    let none = || ClaudeUsage::NoRateLimits { plan: None };
    assert_eq!(
        usage_outcome(none(), Some(false)),
        LimitsOutcome::SignedOut { sign_in_command: "claude auth login".into() }
    );
    assert_eq!(usage_outcome(none(), Some(true)), LimitsOutcome::NoLimits { plan: None });
    assert_eq!(
        usage_outcome(none(), None),
        LimitsOutcome::NoLimits { plan: None },
        "an auth status that failed claims nothing"
    );
    let limited = ClaudeUsage::Limited { plan: Some("Max".into()), windows: Vec::new() };
    assert_eq!(usage_outcome(limited, None), LimitsOutcome::Ready { plan: Some("Max".into()), windows: Vec::new() });
}

#[test]
fn a_window_clamps_used_percent_names_an_unknown_kind_by_group_and_needs_a_percent() {
    let reply = json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": { "limits": [
            { "kind": "session", "group": "session", "percent": 140, "severity": "critical", "resets_at": "2026-10-17T01:00:00+00:00", "scope": null },
            { "kind": "monthly_scoped", "group": "monthly", "percent": 85.4, "severity": "warning", "resets_at": null, "scope": { "model": { "display_name": "Opus" } } },
            { "kind": "weekly_all", "group": "weekly", "percent": null, "severity": "normal" },
        ] } });
    let Ok(ClaudeUsage::Limited { windows, .. }) = parse_usage(&reply) else { panic!("the reply has limits") };
    assert_eq!(
        windows,
        [
            LimitWindow {
                id: "session".into(),
                label: "Session".into(),
                left_percent: 0,
                resets_at_ms: Some(1_792_198_800_000),
                level: LimitLevel::Exhausted
            },
            LimitWindow {
                id: "monthly_scoped:Opus".into(),
                label: "Monthly · Opus".into(),
                left_percent: 15,
                resets_at_ms: None,
                level: LimitLevel::Low
            },
        ]
    );
}

#[test]
fn the_usage_exchange_skips_other_frames_and_reports_an_error_reply() {
    assert_eq!(UsageExchange.read(r#"{"type":"system","subtype":"init"}"#), None);
    assert_eq!(
        UsageExchange
            .read(r#"{"type":"control_response","response":{"subtype":"success","request_id":"req_1","response":{}}}"#),
        None
    );
    assert_eq!(UsageExchange.read("not json"), None);
    assert_eq!(UsageExchange.read(r#"{"type":"control_response","response":{"subtype":"error","request_id":"l1-usage","error":"Unknown subtype"}}"#), Some(Err("Unknown subtype".into())));
}

#[test]
fn versions_and_auth_status_parse_from_the_captured_outputs() {
    assert_eq!(parse_version("2.1.301 (Claude Code)\n").as_deref(), Some("2.1.301"));
    assert_eq!(parse_version("command not found"), None);
    let signed_in = frame(INITIALIZE, |v| v["loggedIn"] == true);
    assert_eq!(parse_auth_status(signed_in), Some((true, Some("Claude Max".into()))));
    let signed_out = frame(INITIALIZE, |v| v["loggedIn"] == false);
    assert_eq!(parse_auth_status(signed_out), Some((false, None)));
    assert_eq!(parse_auth_status("not json"), None);
}

#[test]
fn plan_labels() {
    for (sub, api, auth, label) in [
        (Some("Claude Max"), Some("firstParty"), None, Some("Claude Max")),
        (Some("max"), Some("firstParty"), Some("claude.ai"), Some("Claude Max")),
        (Some("max_5x"), None, None, Some("Claude Max 5x")),
        (Some("pro"), None, None, Some("Claude Pro")),
        (Some("team"), None, None, Some("Claude Team")),
        (Some("enterprise"), None, None, Some("Claude Enterprise")),
        (Some("Some Odd Plan"), None, None, Some("Claude Some Odd Plan")),
        (None, Some("bedrock"), None, Some("Amazon Bedrock")),
        (None, Some("vertex"), None, Some("Google Vertex")),
        (None, Some("firstParty"), Some("api_key"), Some("API key")),
        (None, Some("firstParty"), Some("claude.ai"), None),
        (None, None, Some("none"), None),
    ] {
        assert_eq!(plan_label(sub, api, auth).as_deref(), label, "{sub:?} {api:?} {auth:?}");
    }
}

#[test]
fn launch_arguments_drop_engine_flags_and_lift_model_and_effort() {
    let args = parse_launch_args(
        "--model claude-opus-5-5 --effort=low --debug-file '/tmp/my log' --permission-mode=plan --verbose -p hello --betas x --dangerously-skip-permissions",
    );
    assert_eq!(args.passthrough, ["--debug-file", "/tmp/my log", "--betas", "x"]);
    assert_eq!((args.model.as_deref(), args.effort.as_deref()), (Some("claude-opus-5-5"), Some("low")));
    assert_eq!(args.ignored, ["--permission-mode", "--verbose", "--dangerously-skip-permissions"]);
    assert_eq!(parse_launch_args("  hello -x "), LaunchArgs::default());
    assert_eq!(parse_launch_args("--betas=x --debug").passthrough, ["--betas", "x", "--debug"]);
}

#[test]
fn argv_is_the_verified_isolated_one_plus_model_effort_resume_and_passthrough() {
    let start = SessionStart {
        model: Some(ModelId("opus".into())),
        effort: Some(EffortId("high".into())),
        resume: Some("abc".into()),
    };
    let argv = argv(&start, &parse_launch_args("--model x --debug-file /tmp/l"));
    assert_eq!(
        argv.join(" "),
        "--debug-file /tmp/l --output-format stream-json --verbose --input-format stream-json --setting-sources= --strict-mcp-config --tools= --permission-prompt-tool=stdio --permission-mode=default --model opus --effort high --include-partial-messages --resume abc",
        "the passthrough goes first, so the engine's flags win"
    );
    let probe = argv_for(&SessionStart { model: None, effort: None, resume: None }, "");
    assert!(!probe.iter().any(|a| a == "--model" || a == "--effort" || a == "--resume"), "{probe:?}");
    let preferred = argv_for(&SessionStart { model: None, effort: None, resume: None }, "--model sonnet");
    assert_eq!(
        preferred.iter().position(|a| a == "--model").map(|i| preferred[i + 1].as_str()),
        Some("sonnet"),
        "the probe runs the launch arguments' model"
    );
}

fn argv_for(start: &SessionStart, launch_args: &str) -> Vec<String> {
    argv(start, &parse_launch_args(launch_args))
}

#[test]
fn the_child_env_drops_what_leaks_in_and_sets_what_the_sdk_sets() {
    let host =
        HostEnv { path: "/usr/bin:/opt/homebrew/bin".into(), home: "/Users/a".into(), cwd: "/data/assistant".into() };
    let parent = [
        ("HOME", "/Users/a"),
        ("CLAUDECODE", "1"),
        ("CLAUDE_CODE_ENTRYPOINT", "cli"),
        ("CLAUDE_EFFORT", "max"),
        ("ANTHROPIC_API_KEY", "sk"),
        ("ANTHROPIC_AUTH_TOKEN", "t"),
        ("NODE_OPTIONS", "--inspect"),
        ("LANG", "C"),
    ]
    .map(|(k, v)| (OsString::from(k), OsString::from(v)));
    let cfg = ProviderConfig {
        provider: crate::model::ProviderKind::Claude,
        enabled: true,
        display_name: "Claude".into(),
        binary_path: String::new(),
        config_dir: "~/.claude-work".into(),
        launch_args: String::new(),
    };
    let (set, remove) = env(&cfg, &host, parent.into_iter());
    let removed: Vec<String> = remove.iter().map(|k| k.to_string_lossy().into_owned()).collect();
    assert_eq!(
        removed,
        [
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_EFFORT",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "NODE_OPTIONS"
        ]
    );
    let get = |k: &str| set.iter().find(|(n, _)| n == k).map(|(_, v)| v.to_string_lossy().into_owned());
    assert_eq!(get("PATH").as_deref(), Some("/usr/bin:/opt/homebrew/bin"));
    assert_eq!(get("CLAUDE_CONFIG_DIR").as_deref(), Some("/Users/a/.claude-work"));
    assert_eq!(get("CLAUDE_CODE_ENTRYPOINT").as_deref(), Some("sdk-ts"));
    assert_eq!(get("ENABLE_CLAUDEAI_MCP_SERVERS").as_deref(), Some("false"));
    assert_eq!(get("HOME"), None, "HOME is inherited untouched");
    let inherited = env(&ProviderConfig { config_dir: String::new(), ..cfg }, &host, std::iter::empty()).0;
    assert!(
        !inherited.iter().any(|(k, _)| k == "CLAUDE_CONFIG_DIR"),
        "an empty config dir leaves the variable to the environment"
    );
}

#[cfg(unix)]
#[test]
fn the_binary_resolves_on_the_host_path_or_names_where_it_looked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let claude = bin.join("claude");
    std::fs::write(&claude, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host = HostEnv {
        path: std::env::join_paths([bin.clone(), std::path::PathBuf::from("/nonexistent")]).unwrap(),
        home: dir.path().to_owned(),
        cwd: dir.path().join("assistant"),
    };
    assert_eq!(host.resolve("", "claude").unwrap(), claude);
    assert_eq!(host.resolve("~/bin/claude", "claude").unwrap(), claude);
    assert_eq!(host.resolve("/nope", "claude").unwrap_err(), "/nope");
    assert_eq!(
        host.resolve("missing", "claude").unwrap_err(),
        format!("missing on PATH ({}:/nonexistent)", bin.display())
    );
    let here = std::env::current_dir().unwrap();
    assert_eq!(
        host.resolve("nope/claude", "claude").unwrap_err(),
        here.join("nope/claude").display().to_string(),
        "a relative path is taken against the engine's own directory"
    );
}
