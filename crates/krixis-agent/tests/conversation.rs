// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The rules of a turn: how each reply becomes a step, and what each error leaves behind.

use krixis_agent::messages::{Message, Role, StopReason};
use krixis_agent::{
    Conversation, ConversationError, MessagesResponse, ModelSettings, OutputLimit, PriceTable,
    ReplyError, ToolOutput, TurnState,
};
use krixis_core::gate::{CriticOutcome, PolicyVerdict};
use krixis_core::id::ToolCallId;
use krixis_core::run::{Agent, AgentStep, ToolCall};
use krixis_core::units::Cost;
use serde_json::{Value, json};
use similar_asserts::assert_eq;

const LIMIT: OutputLimit = OutputLimit::new(1_024);

fn settings() -> ModelSettings {
    ModelSettings {
        model: "claude-opus-5-5".to_owned(),
        max_tokens: 16_000,
        effort: None,
    }
}

fn id(value: &str) -> ToolCallId {
    ToolCallId::new(value)
}

/// A reply with `stop_reason` and `content`, and some usage.
fn reply(stop_reason: &str, content: Value) -> MessagesResponse {
    serde_json::from_value(json!({
        "id": "msg_test",
        "type": "message",
        "role": "assistant",
        "model": "claude-opus-5-5",
        "content": content,
        "stop_reason": stop_reason,
        "usage": {"input_tokens": 100, "output_tokens": 10}
    }))
    .expect("the test reply should deserialize")
}

fn tool_use(call: &str, name: &str, input: Value) -> Value {
    json!({"type": "tool_use", "id": call, "name": name, "input": input})
}

/// A conversation of `agent` whose first request is due.
fn started(agent: Agent) -> Conversation {
    let mut conversation = Conversation::new(agent);
    conversation
        .start_turn("Do the task.")
        .expect("a new conversation should start a turn");
    conversation
}

/// The last user message of the next request.
fn last_message(conversation: &Conversation) -> Message {
    conversation
        .request(&settings())
        .expect("a request should be due")
        .messages
        .last()
        .cloned()
        .expect("the request should have messages")
}

#[test]
fn a_new_conversation_starts_with_the_task_as_text() {
    let conversation = started(Agent::Architect);

    let request = conversation
        .request(&settings())
        .expect("a request should be due");

    assert_eq!(
        request.messages,
        vec![Message {
            role: Role::User,
            content: vec![json!({"type": "text", "text": "Do the task."})],
        }]
    );
    assert_eq!(request.model, "claude-opus-5-5");
    assert_eq!(request.output_config, None);
    let body = serde_json::to_value(&request).expect("the request should serialize");
    for absent in ["tool_choice", "thinking", "temperature", "top_p", "top_k"] {
        assert!(
            body.get(absent).is_none(),
            "the request should not send {absent}"
        );
    }
}

#[test]
fn stop_reasons_that_end_no_step_are_errors_and_change_nothing() {
    for stop_reason in [
        "max_tokens",
        "pause_turn",
        "stop_sequence",
        "model_context_window_exceeded",
        "a_future_reason",
    ] {
        let mut conversation = started(Agent::Coder);
        let before = conversation.clone();
        let truncated = reply(
            stop_reason,
            json!([tool_use(
                "toolu_1",
                "run_command",
                json!({"argv": ["cargo"]})
            )]),
        );

        let result = conversation.apply_reply(&truncated, &PolicyVerdict::Allow);

        assert!(
            matches!(&result, Err(ReplyError::Stopped(reason)) if reason.as_str() == stop_reason),
            "{stop_reason} should be an error, got {result:?}"
        );
        assert_eq!(conversation, before, "{stop_reason} should change nothing");
    }
}

#[test]
fn a_refusal_is_an_error_with_its_category() {
    let mut conversation = started(Agent::Coder);
    let mut refusal = reply("refusal", json!([{"type": "text", "text": ""}]));
    refusal.stop_details = serde_json::from_value(json!({"type": "refusal", "category": "cyber"}))
        .expect("the stop details should deserialize");

    let result = conversation.apply_reply(&refusal, &PolicyVerdict::Allow);

    assert!(
        matches!(&result, Err(ReplyError::Refused { category: Some(category) }) if category == "cyber"),
        "a refusal should be an error, got {result:?}"
    );
}

#[test]
fn a_failed_reply_still_reports_its_cost() {
    let truncated = reply("max_tokens", json!([{"type": "text", "text": "cut"}]));
    let prices = PriceTable {
        input: Cost(1_000_000),
        output: Cost(1_000_000),
        cache_write_5m: Cost::ZERO,
        cache_write_1h: Cost::ZERO,
        cache_read: Cost::ZERO,
    };

    assert_eq!(truncated.cost(&prices), Some(Cost(110)));
}

#[test]
fn a_reply_without_usage_has_no_cost() {
    let mut no_usage = reply("end_turn", json!([]));
    no_usage.usage = None;
    let prices = PriceTable {
        input: Cost(1),
        output: Cost(1),
        cache_write_5m: Cost(1),
        cache_write_1h: Cost(1),
        cache_read: Cost(1),
    };

    assert_eq!(no_usage.cost(&prices), None);
}

#[test]
fn malformed_replies_are_errors() {
    let cases = [
        (reply("end_turn", json!([])), "no content"),
        (
            reply("tool_use", json!([{"type": "text", "text": "hi"}])),
            "no tool_use",
        ),
        (
            reply(
                "tool_use",
                json!([{"type": "tool_use", "id": "toolu_1", "name": "show_diff"}]),
            ),
            "a tool_use without input",
        ),
        (
            reply(
                "tool_use",
                json!([
                    tool_use("toolu_1", "show_diff", json!({})),
                    tool_use("toolu_1", "show_diff", json!({})),
                ]),
            ),
            "a duplicate id",
        ),
    ];
    for (malformed, case) in cases {
        let mut conversation = started(Agent::Coder);
        let before = conversation.clone();

        let result = conversation.apply_reply(&malformed, &PolicyVerdict::Allow);

        assert!(result.is_err(), "{case} should be an error, got {result:?}");
        assert_eq!(conversation, before, "{case} should change nothing");
    }
    let mut missing = reply("end_turn", json!([{"type": "text", "text": "hi"}]));
    missing.stop_reason = None;
    assert!(
        matches!(
            started(Agent::Coder).apply_reply(&missing, &PolicyVerdict::Allow),
            Err(ReplyError::MissingStopReason)
        ),
        "a reply without a stop reason should be an error"
    );
}

#[test]
fn the_tool_calls_wait_for_their_results_then_go_back_in_one_message() {
    let mut conversation = started(Agent::Coder);
    let calls = reply(
        "tool_use",
        json!([
            tool_use("toolu_read", "read_file", json!({"path": "src/lib.rs"})),
            tool_use(
                "toolu_test",
                "run_command",
                json!({"argv": ["cargo", "test"]})
            ),
        ]),
    );

    let step = conversation
        .apply_reply(&calls, &PolicyVerdict::Allow)
        .expect("the reply should give a step");

    assert_eq!(
        step,
        AgentStep::ToolCalls(vec![
            ToolCall {
                id: id("toolu_read"),
                policy: PolicyVerdict::Allow,
            },
            ToolCall {
                id: id("toolu_test"),
                policy: PolicyVerdict::Allow,
            },
        ])
    );
    assert_eq!(conversation.state(), TurnState::AwaitingTools);
    assert_eq!(
        conversation.request(&settings()),
        Err(ConversationError::NotAwaitingModel(
            TurnState::AwaitingTools
        )),
        "no request should be due while a result is missing"
    );

    conversation
        .record_output(
            &id("toolu_test"),
            &ToolOutput::failure("1 test failed"),
            LIMIT,
        )
        .expect("the call should wait for its output");
    assert_eq!(conversation.state(), TurnState::AwaitingTools);
    conversation
        .record_output(
            &id("toolu_read"),
            &ToolOutput::success("pub fn a() {}"),
            LIMIT,
        )
        .expect("the call should wait for its output");

    assert_eq!(
        last_message(&conversation).content,
        vec![
            json!({"type": "tool_result", "tool_use_id": "toolu_read", "content": "pub fn a() {}"}),
            json!({
                "type": "tool_result",
                "tool_use_id": "toolu_test",
                "content": "1 test failed",
                "is_error": true
            }),
        ]
    );
}

#[test]
fn a_denied_call_is_answered_when_the_reply_is_read() {
    let mut conversation = started(Agent::Coder);
    let calls = reply(
        "tool_use",
        json!([tool_use(
            "toolu_rm",
            "run_command",
            json!({"argv": ["rm", "-rf", "/"]})
        )]),
    );

    let step = conversation
        .apply_reply(&calls, &PolicyVerdict::Deny)
        .expect("the reply should give a step");

    assert_eq!(
        step,
        AgentStep::ToolCalls(vec![ToolCall {
            id: id("toolu_rm"),
            policy: PolicyVerdict::Deny,
        }])
    );
    assert_eq!(conversation.state(), TurnState::AwaitingModel);
    assert_eq!(
        conversation.record_denial(&id("toolu_rm"), "denied twice"),
        Err(ConversationError::UnknownToolCall(id("toolu_rm"))),
        "a denied call should need no other result"
    );
    let result = &last_message(&conversation).content[0];
    assert_eq!(result["is_error"], json!(true));
}

#[test]
fn the_watchdog_denial_is_the_result_of_a_reviewed_call() {
    let mut conversation = started(Agent::Coder);
    let calls = reply(
        "tool_use",
        json!([tool_use(
            "toolu_curl",
            "run_command",
            json!({"argv": ["curl", "example.com"]})
        )]),
    );
    conversation
        .apply_reply(&calls, &PolicyVerdict::Review)
        .expect("the reply should give a step");
    assert!(
        conversation.tool_input(&id("toolu_curl")).is_some(),
        "the watchdog should read the input of the call"
    );

    conversation
        .record_denial(&id("toolu_curl"), "the command reaches the network")
        .expect("the reviewed call should wait for its result");

    assert_eq!(
        conversation.record_denial(&id("toolu_curl"), "again"),
        Err(ConversationError::UnknownToolCall(id("toolu_curl")))
    );
    assert_eq!(
        last_message(&conversation).content,
        vec![json!({
            "type": "tool_result",
            "tool_use_id": "toolu_curl",
            "content": "This tool call was denied and did not run: the command reaches the network",
            "is_error": true
        })]
    );
}

#[test]
fn a_second_result_for_the_same_call_is_refused() {
    let mut conversation = started(Agent::Coder);
    let calls = reply(
        "tool_use",
        json!([
            tool_use("toolu_a", "show_diff", json!({})),
            tool_use("toolu_b", "show_diff", json!({})),
        ]),
    );
    conversation
        .apply_reply(&calls, &PolicyVerdict::Allow)
        .expect("the reply should give a step");
    conversation
        .record_output(&id("toolu_a"), &ToolOutput::success("diff"), LIMIT)
        .expect("the call should wait for its output");

    assert_eq!(
        conversation.record_output(&id("toolu_a"), &ToolOutput::success("diff"), LIMIT),
        Err(ConversationError::AlreadyAnswered(id("toolu_a")))
    );
    assert_eq!(
        conversation.record_output(&id("toolu_z"), &ToolOutput::success("diff"), LIMIT),
        Err(ConversationError::UnknownToolCall(id("toolu_z")))
    );
}

#[test]
fn a_long_output_is_cut_with_a_marker() {
    let mut conversation = started(Agent::Coder);
    let calls = reply(
        "tool_use",
        json!([tool_use(
            "toolu_log",
            "run_command",
            json!({"argv": ["cargo", "build"]})
        )]),
    );
    conversation
        .apply_reply(&calls, &PolicyVerdict::Allow)
        .expect("the reply should give a step");

    conversation
        .record_output(
            &id("toolu_log"),
            &ToolOutput::success("x".repeat(100)),
            OutputLimit::new(10),
        )
        .expect("the call should wait for its output");

    assert_eq!(
        last_message(&conversation).content[0]["content"],
        json!("xxxxx\n[krixis: 90 of 100 bytes cut from this output]\nxxxxx")
    );
}

#[test]
fn an_end_turn_without_the_finish_tool_gets_a_reminder() {
    let mut conversation = started(Agent::Critic);
    let prose = reply(
        "end_turn",
        json!([{"type": "text", "text": "The patch looks fine."}]),
    );

    let step = conversation
        .apply_reply(&prose, &PolicyVerdict::Allow)
        .expect("the reply should give a step");

    assert_eq!(step, AgentStep::ToolCalls(Vec::new()));
    assert_eq!(
        conversation.outcome(),
        None,
        "prose should not end the turn"
    );
    assert_eq!(
        last_message(&conversation),
        Message {
            role: Role::User,
            content: vec![json!({
                "type": "text",
                "text": "Your turn is not over until you call submit_review. Call submit_review \
                         alone when you are done."
            })],
        }
    );
}

#[test]
fn a_finish_tool_next_to_other_calls_does_not_end_the_turn() {
    let mut conversation = started(Agent::Critic);
    let mixed = reply(
        "tool_use",
        json!([
            tool_use("toolu_diff", "show_diff", json!({})),
            tool_use(
                "toolu_review",
                "submit_review",
                json!({"outcome": "approve", "comments": "ok"})
            ),
        ]),
    );

    let step = conversation
        .apply_reply(&mixed, &PolicyVerdict::Allow)
        .expect("the reply should give a step");

    assert_eq!(
        step,
        AgentStep::ToolCalls(vec![ToolCall {
            id: id("toolu_diff"),
            policy: PolicyVerdict::Allow,
        }])
    );
    assert_eq!(conversation.outcome(), None);
    conversation
        .record_output(&id("toolu_diff"), &ToolOutput::success("diff"), LIMIT)
        .expect("the call should wait for its output");
    let results = last_message(&conversation).content;
    assert_eq!(results[1]["tool_use_id"], json!("toolu_review"));
    assert_eq!(results[1]["is_error"], json!(true));
}

#[test]
fn a_call_that_cannot_run_is_answered_and_reaches_no_policy_check() {
    let mut conversation = started(Agent::Architect);
    let invalid = reply(
        "tool_use",
        json!([
            tool_use(
                "toolu_write",
                "write_file",
                json!({"path": "a", "content": "b"})
            ),
            tool_use("toolu_bash", "bash", json!({"command": "ls"})),
            tool_use("toolu_plan", "submit_plan", json!({"summary": "no steps"})),
        ]),
    );

    let step = conversation
        .apply_reply(&invalid, &PolicyVerdict::Allow)
        .expect("the reply should give a step");

    assert_eq!(step, AgentStep::ToolCalls(Vec::new()));
    assert_eq!(conversation.state(), TurnState::AwaitingModel);
    let results = last_message(&conversation).content;
    assert_eq!(results.len(), 3);
    for result in &results {
        assert_eq!(
            result["is_error"],
            json!(true),
            "{result} should be an error"
        );
    }
}

#[test]
fn the_critic_outcome_comes_from_its_review() {
    let mut conversation = started(Agent::Critic);
    let review = reply(
        "tool_use",
        json!([tool_use(
            "toolu_review",
            "submit_review",
            json!({"outcome": "changes", "comments": "Add a test."})
        )]),
    );

    let step = conversation
        .apply_reply(&review, &PolicyVerdict::Allow)
        .expect("the reply should give a step");

    assert_eq!(step, AgentStep::Reviewed(CriticOutcome::Changes));
    assert_eq!(conversation.state(), TurnState::Idle);
    assert_eq!(
        conversation.request(&settings()),
        Err(ConversationError::NotAwaitingModel(TurnState::Idle))
    );
}

#[test]
fn a_turn_cannot_start_while_another_is_in_progress() {
    let mut conversation = started(Agent::Coder);

    assert_eq!(
        conversation.start_turn("Another task."),
        Err(ConversationError::TurnInProgress(TurnState::AwaitingModel))
    );
}

#[test]
fn a_reply_is_refused_when_no_request_is_due() {
    let mut conversation = Conversation::new(Agent::Coder);
    let finish = reply(
        "tool_use",
        json!([tool_use(
            "toolu_done",
            "finish_coding",
            json!({"summary": "done"})
        )]),
    );

    assert!(
        matches!(
            conversation.apply_reply(&finish, &PolicyVerdict::Allow),
            Err(ReplyError::NotAwaitingModel(TurnState::Idle))
        ),
        "a reply should need a request"
    );
}

#[test]
fn the_effort_goes_in_the_output_config() {
    let conversation = started(Agent::Coder);
    let settings = ModelSettings {
        effort: Some(krixis_agent::messages::Effort::Xhigh),
        ..settings()
    };

    let request = conversation
        .request(&settings)
        .expect("a request should be due");

    assert_eq!(
        serde_json::to_value(&request).expect("the request should serialize")["output_config"],
        json!({"effort": "xhigh"})
    );
}

#[test]
fn a_stored_conversation_resumes_where_it_stopped() {
    let mut conversation = started(Agent::Coder);
    conversation
        .apply_reply(
            &reply(
                "tool_use",
                json!([tool_use(
                    "toolu_read",
                    "read_file",
                    json!({"path": "README.md"})
                )]),
            ),
            &PolicyVerdict::Allow,
        )
        .expect("the reply should give a step");

    let json = serde_json::to_string(&conversation).expect("the conversation should serialize");
    let mut resumed: Conversation =
        serde_json::from_str(&json).expect("the conversation should deserialize");

    assert_eq!(resumed, conversation);
    assert_eq!(resumed.state(), TurnState::AwaitingTools);
    resumed
        .record_output(&id("toolu_read"), &ToolOutput::success("# Readme"), LIMIT)
        .expect("the resumed call should wait for its output");
    assert_eq!(resumed.state(), TurnState::AwaitingModel);
    assert_eq!(
        StopReason::from("end_turn".to_owned()),
        StopReason::EndTurn,
        "the stop reasons should parse from their API value"
    );
}
