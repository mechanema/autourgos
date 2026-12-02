// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The tools of each agent, the inputs of the tool calls, and the outcome of a turn.
//!
//! The sandbox tools map to the requests of the sandbox protocol of `krixis-sandbox-agent`: a
//! [`ToolInput`] holds what the model chose, and the Durable Object adds the rest, such as the job
//! id, the timeout and the output limits.
//!
//! Each agent also has one finish tool, which ends its turn: [`Tool::SubmitPlan`] for the
//! Architect, [`Tool::FinishCoding`] for the Coder and [`Tool::SubmitReview`] for the Critic. The
//! outcome of the turn comes from the structured input of that tool, never from the prose of the
//! reply.

use krixis_core::gate::CriticOutcome;
use krixis_core::run::{Agent, AgentStep};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::messages::ToolDefinition;

/// A tool that an agent may call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    /// `read_file`: read a file of the workspace.
    ReadFile,
    /// `run_command`: run a command in the workspace.
    RunCommand,
    /// `write_file`: write a file of the workspace. The Coder only.
    WriteFile,
    /// `show_diff`: the patch of the workspace against the base commit.
    ShowDiff,
    /// `submit_plan`: the Architect ends its turn with a plan.
    SubmitPlan,
    /// `finish_coding`: the Coder ends its turn.
    FinishCoding,
    /// `submit_review`: the Critic ends its turn with its review.
    SubmitReview,
}

/// The tools of the Architect.
const ARCHITECT: [Tool; 3] = [Tool::ReadFile, Tool::RunCommand, Tool::SubmitPlan];
/// The tools of the Coder.
const CODER: [Tool; 5] = [
    Tool::ReadFile,
    Tool::WriteFile,
    Tool::RunCommand,
    Tool::ShowDiff,
    Tool::FinishCoding,
];
/// The tools of the Critic.
const CRITIC: [Tool; 4] = [
    Tool::ReadFile,
    Tool::RunCommand,
    Tool::ShowDiff,
    Tool::SubmitReview,
];

impl Tool {
    /// Every tool.
    pub const ALL: [Self; 7] = [
        Self::ReadFile,
        Self::RunCommand,
        Self::WriteFile,
        Self::ShowDiff,
        Self::SubmitPlan,
        Self::FinishCoding,
        Self::SubmitReview,
    ];

    /// The tools of `agent`, in the order of the request. Only the Coder writes files. The
    /// Architect and the Critic run commands too: the policy checks decide which commands they may
    /// run.
    #[must_use]
    pub const fn of(agent: Agent) -> &'static [Self] {
        match agent {
            Agent::Architect => &ARCHITECT,
            Agent::Coder => &CODER,
            Agent::Critic => &CRITIC,
        }
    }

    /// The tool that ends the turn of `agent`.
    #[must_use]
    pub const fn finish(agent: Agent) -> Self {
        match agent {
            Agent::Architect => Self::SubmitPlan,
            Agent::Coder => Self::FinishCoding,
            Agent::Critic => Self::SubmitReview,
        }
    }

    /// The name of the tool, as the model calls it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ReadFile => "read_file",
            Self::RunCommand => "run_command",
            Self::WriteFile => "write_file",
            Self::ShowDiff => "show_diff",
            Self::SubmitPlan => "submit_plan",
            Self::FinishCoding => "finish_coding",
            Self::SubmitReview => "submit_review",
        }
    }

    /// The tool named `name`, if any.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// The definition of the tool in a request.
    #[must_use]
    pub fn definition(self) -> ToolDefinition {
        ToolDefinition {
            name: self.name().to_owned(),
            description: self.description().to_owned(),
            input_schema: self.input_schema(),
        }
    }

    /// What the tool does, for the model.
    const fn description(self) -> &'static str {
        match self {
            Self::ReadFile => {
                "Read a file of the repository. The path is relative to the root of the repository."
            }
            Self::RunCommand => {
                "Run a program in the repository, with its arguments, and get its exit code, its \
                 standard output and its standard error. No shell runs unless argv names one. The \
                 policy checks may deny a command."
            }
            Self::WriteFile => {
                "Write a whole file of the repository, creating its parent directories. The path is \
                 relative to the root of the repository."
            }
            Self::ShowDiff => "Show the patch of the repository against the base commit.",
            Self::SubmitPlan => {
                "Submit the plan of the change and end your turn. Call it alone, when the plan is \
                 complete."
            }
            Self::FinishCoding => {
                "End your turn once the change is complete and its tests pass. Call it alone."
            }
            Self::SubmitReview => {
                "Submit your review of the patch and end your turn. Call it alone. Approve when the \
                 patch is ready for a pull request. Ask for changes when the Coder must fix \
                 something, and say what in the comments."
            }
        }
    }

    /// The JSON Schema of the input of the tool.
    fn input_schema(self) -> Value {
        let strings = json!({ "type": "array", "items": { "type": "string" } });
        match self {
            Self::ReadFile => json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file, relative to the root of the repository." }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            Self::RunCommand => json!({
                "type": "object",
                "properties": {
                    "argv": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "description": "The program, then its arguments."
                    },
                    "cwd": { "type": "string", "description": "The working directory, relative to the root of the repository. The root when absent." }
                },
                "required": ["argv"],
                "additionalProperties": false
            }),
            Self::WriteFile => json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file, relative to the root of the repository." },
                    "content": { "type": "string", "description": "The whole new content of the file." }
                },
                "required": ["path", "content"],
                "additionalProperties": false
            }),
            Self::ShowDiff => json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
            Self::SubmitPlan => json!({
                "type": "object",
                "properties": {
                    "summary": { "type": "string", "description": "What the change does, in a few sentences." },
                    "steps": {
                        "type": "array",
                        "description": "The ordered steps of the change.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "description": { "type": "string", "description": "What the step does." },
                                "files": { "type": "array", "items": { "type": "string" }, "description": "The files that the step touches." }
                            },
                            "required": ["description", "files"],
                            "additionalProperties": false
                        }
                    },
                    "files": { "type": "array", "items": { "type": "string" }, "description": "Every path that the change touches." },
                    "tests": strings.clone(),
                    "acceptance": strings
                },
                "required": ["summary", "steps", "files", "tests", "acceptance"],
                "additionalProperties": false
            }),
            Self::FinishCoding => json!({
                "type": "object",
                "properties": {
                    "summary": { "type": "string", "description": "What you changed, in a few sentences." }
                },
                "required": ["summary"],
                "additionalProperties": false
            }),
            Self::SubmitReview => json!({
                "type": "object",
                "properties": {
                    "outcome": { "type": "string", "enum": ["approve", "changes"] },
                    "comments": { "type": "string", "description": "Your review. With changes: what the Coder must fix." }
                },
                "required": ["outcome", "comments"],
                "additionalProperties": false
            }),
        }
    }
}

/// The input of a sandbox tool call: what the model chose.
///
/// The Durable Object turns it into a request of the sandbox protocol:
///
/// | Input                     | Sandbox request                                                  |
/// | ------------------------- | ---------------------------------------------------------------- |
/// | [`ToolInput::RunCommand`] | `ExecRequest`: `argv`, `cwd`; the job id, timeout and limits     |
/// | [`ToolInput::ReadFile`]   | `ReadRequest`: `path`; the byte limit                            |
/// | [`ToolInput::WriteFile`]  | `WriteRequest`: `path`, `content` as UTF-8 text                  |
/// | [`ToolInput::ShowDiff`]   | `DiffRequest`: the byte limit                                    |
///
/// The input reaches the policy checks before the sandbox. Nothing in it is checked here beyond its
/// shape: the paths and the argv are untrusted.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum ToolInput {
    /// `run_command`.
    RunCommand(RunCommand),
    /// `read_file`.
    ReadFile(ReadFile),
    /// `write_file`.
    WriteFile(WriteFile),
    /// `show_diff`.
    ShowDiff,
}

impl ToolInput {
    /// The tool of the input.
    #[must_use]
    pub const fn tool(&self) -> Tool {
        match self {
            Self::RunCommand(_) => Tool::RunCommand,
            Self::ReadFile(_) => Tool::ReadFile,
            Self::WriteFile(_) => Tool::WriteFile,
            Self::ShowDiff => Tool::ShowDiff,
        }
    }
}

/// The input of `run_command`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RunCommand {
    /// The program, then its arguments. It is never empty.
    pub argv: Vec<String>,
    /// The working directory, relative to the workspace. `None` is the workspace itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// The input of `read_file`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReadFile {
    /// The file, relative to the workspace.
    pub path: String,
}

/// The input of `write_file`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WriteFile {
    /// The file, relative to the workspace.
    pub path: String,
    /// The whole new content of the file.
    pub content: String,
}

/// What an agent ended its turn with: the input of its finish tool.
///
/// [`AgentStep::PlanWritten`] and [`AgentStep::CodeWritten`] carry no payload, so the Durable
/// Object reads the plan and the review here, with
/// [`Conversation::outcome`](crate::Conversation::outcome).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    /// The plan of the Architect.
    Plan(Plan),
    /// The end of the Coder's turn.
    Code {
        /// What the Coder changed, in its own words.
        summary: String,
    },
    /// The review of the Critic.
    Review(Review),
}

impl Outcome {
    /// The step that the run state machine reads for this outcome.
    #[must_use]
    pub const fn step(&self) -> AgentStep {
        match self {
            Self::Plan(_) => AgentStep::PlanWritten,
            Self::Code { .. } => AgentStep::CodeWritten,
            Self::Review(review) => AgentStep::Reviewed(review.outcome),
        }
    }
}

/// The plan of the Architect: the fields of `plan.json` that the model writes.
///
/// The Durable Object adds `run_id`, `attempt` and `track` (section 8 of the specification,
/// "`plan.json`").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// What the change does, in a few sentences.
    pub summary: String,
    /// The ordered steps.
    pub steps: Vec<PlanStep>,
    /// Every path that the plan touches, for the policy checks before the Coder starts.
    pub files: Vec<String>,
    /// The tests to add or change.
    pub tests: Vec<String>,
    /// The checks that show the intent is met.
    pub acceptance: Vec<String>,
}

/// One step of a [`Plan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    /// What the step does.
    pub description: String,
    /// The files that the step touches.
    pub files: Vec<String>,
}

/// The review of the Critic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// Whether the patch goes on, or back to the Coder.
    pub outcome: CriticOutcome,
    /// The review. With [`CriticOutcome::Changes`], what the Coder must fix.
    pub comments: String,
}

/// The input of `finish_coding`.
#[derive(Deserialize)]
struct FinishCoding {
    summary: String,
}

/// What a `tool_use` block of a reply asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    /// A sandbox tool call.
    Tool(ToolInput),
    /// The finish tool of the agent.
    Finish(Outcome),
}

/// Why a `tool_use` block cannot run. Its text is the `tool_result` that the model reads.
#[derive(Debug, thiserror::Error)]
pub(crate) enum InputError {
    /// No tool has this name.
    #[error("There is no tool named `{0}`.")]
    UnknownTool(String),
    /// The tool is not one of the agent's tools.
    #[error("The tool `{0}` is not one of your tools.")]
    NotYours(&'static str),
    /// The input does not match the schema of the tool.
    #[error("The input of `{tool}` is invalid: {source}.")]
    Invalid {
        /// The tool.
        tool: &'static str,
        /// What does not match.
        source: serde_json::Error,
    },
    /// `run_command` with an empty argv.
    #[error("The argv of `run_command` must name a program.")]
    EmptyArgv,
}

/// Reads the `tool_use` block named `name`, with `input`, of a reply of `agent`.
pub(crate) fn parse_call(agent: Agent, name: &str, input: &Value) -> Result<Call, InputError> {
    let tool = Tool::from_name(name).ok_or_else(|| InputError::UnknownTool(name.to_owned()))?;
    if !Tool::of(agent).contains(&tool) {
        return Err(InputError::NotYours(tool.name()));
    }
    let invalid = |source| InputError::Invalid {
        tool: tool.name(),
        source,
    };
    let call = match tool {
        Tool::ReadFile => Call::Tool(ToolInput::ReadFile(
            ReadFile::deserialize(input).map_err(invalid)?,
        )),
        Tool::RunCommand => {
            let command = RunCommand::deserialize(input).map_err(invalid)?;
            if command.argv.is_empty() {
                return Err(InputError::EmptyArgv);
            }
            Call::Tool(ToolInput::RunCommand(command))
        }
        Tool::WriteFile => Call::Tool(ToolInput::WriteFile(
            WriteFile::deserialize(input).map_err(invalid)?,
        )),
        Tool::ShowDiff => Call::Tool(ToolInput::ShowDiff),
        Tool::SubmitPlan => Call::Finish(Outcome::Plan(Plan::deserialize(input).map_err(invalid)?)),
        Tool::FinishCoding => Call::Finish(Outcome::Code {
            summary: FinishCoding::deserialize(input).map_err(invalid)?.summary,
        }),
        Tool::SubmitReview => Call::Finish(Outcome::Review(
            Review::deserialize(input).map_err(invalid)?,
        )),
    };
    Ok(call)
}

#[cfg(test)]
mod tests {
    use krixis_core::gate::CriticOutcome;
    use krixis_core::run::{Agent, AgentStep};
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::{Call, InputError, Outcome, Review, RunCommand, Tool, ToolInput, parse_call};

    #[test]
    fn each_agent_has_one_finish_tool_and_only_the_coder_writes() {
        for agent in [Agent::Architect, Agent::Coder, Agent::Critic] {
            let tools = Tool::of(agent);
            let finishes: Vec<_> = tools
                .iter()
                .filter(|tool| {
                    [Tool::SubmitPlan, Tool::FinishCoding, Tool::SubmitReview].contains(tool)
                })
                .collect();
            assert_eq!(finishes, vec![&Tool::finish(agent)]);
            assert_eq!(
                tools.contains(&Tool::WriteFile),
                agent == Agent::Coder,
                "only the Coder should write files"
            );
        }
    }

    #[test]
    fn every_tool_name_maps_back_to_its_tool() {
        for tool in Tool::ALL {
            assert_eq!(Tool::from_name(tool.name()), Some(tool));
            assert_eq!(tool.definition().input_schema["type"], json!("object"));
        }
        assert_eq!(Tool::from_name("bash"), None);
    }

    #[test]
    fn a_command_input_becomes_a_tool_input() {
        let call = parse_call(
            Agent::Coder,
            "run_command",
            &json!({"argv": ["cargo", "test"], "cwd": "crates/a"}),
        )
        .expect("should read a command");

        assert_eq!(
            call,
            Call::Tool(ToolInput::RunCommand(RunCommand {
                argv: vec!["cargo".to_owned(), "test".to_owned()],
                cwd: Some("crates/a".to_owned()),
            }))
        );
    }

    #[test]
    fn the_critic_outcome_comes_from_the_tool_input() {
        let call = parse_call(
            Agent::Critic,
            "submit_review",
            &json!({"outcome": "changes", "comments": "Add a test."}),
        )
        .expect("should read a review");

        let Call::Finish(outcome) = call else {
            panic!("submit_review should end the turn");
        };
        assert_eq!(outcome.step(), AgentStep::Reviewed(CriticOutcome::Changes));
        assert_eq!(
            outcome,
            Outcome::Review(Review {
                outcome: CriticOutcome::Changes,
                comments: "Add a test.".to_owned(),
            })
        );
    }

    #[test]
    fn inputs_that_cannot_run_say_why() {
        let cases = [
            (
                Agent::Architect,
                "write_file",
                json!({"path": "a", "content": ""}),
            ),
            (Agent::Coder, "bash", json!({"command": "ls"})),
            (Agent::Coder, "run_command", json!({"argv": []})),
            (Agent::Coder, "read_file", json!({"file": "a"})),
            (
                Agent::Critic,
                "submit_review",
                json!({"outcome": "maybe", "comments": ""}),
            ),
        ];
        for (agent, name, input) in cases {
            let error = parse_call(agent, name, &input).expect_err("should refuse the call");
            assert!(
                !error.to_string().is_empty(),
                "the error of {name} should have a text for the model"
            );
        }
        assert!(
            matches!(
                parse_call(Agent::Architect, "write_file", &json!({})),
                Err(InputError::NotYours("write_file"))
            ),
            "the Architect should not write files"
        );
    }
}
