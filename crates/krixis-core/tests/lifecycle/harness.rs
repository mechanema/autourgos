// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! A driver that feeds events to a run and walks it to a given state.

use core::num::NonZeroU32;

use krixis_core::decision::{
    DecisionRecord, PrReviewVerdict, ProviderRef, RubricRef, RubricVersion, TriageVerdict, Verdict,
};
use krixis_core::gate::{
    CriticOutcome, HardGate, HardGateOutcome, PlanOutcome, PrReviewOutcome, TriageOutcome,
    WatchdogOutcome,
};
use krixis_core::id::{CommandId, EventId, Login, PatchHash, RunId};
use krixis_core::run::{
    ActivePhase, AgentStep, Command, Estimates, Event, Input, KillSwitch, Limits, PatchInfo,
    PendingStatus, Phase, Request, Retries, Run, RunConfig, SandboxReply, Start, Timer,
    TransitionError, transition,
};
use krixis_core::units::{Cost, DurationMs, Timestamp};

pub(crate) const REQUESTER: &str = "requester";
pub(crate) const BUDGET: Cost = Cost(10_000);
pub(crate) const MAX_DURATION: DurationMs = DurationMs(3_600_000);
pub(crate) const RETRIES: u32 = 2;
pub(crate) const RETRY_DELAY: DurationMs = DurationMs(1_000);
pub(crate) const KILL_SWITCH_INTERVAL: DurationMs = DurationMs(60_000);
pub(crate) const ESTIMATES: Estimates = Estimates {
    model_call: Cost(10),
    decider_call: Cost(5),
    sandbox_call: Cost(2),
};

pub(crate) fn run_id() -> RunId {
    RunId::new("krixis-test").expect("the test run id should be valid")
}

/// The settings of the test runs.
pub(crate) fn config(github_writes: bool) -> RunConfig {
    RunConfig {
        limits: Limits::new(BUDGET, MAX_DURATION),
        retries: Retries {
            max: RETRIES,
            delay: RETRY_DELAY,
        },
        kill_switch_interval: KILL_SWITCH_INTERVAL,
        clarification_deadline: RunConfig::DEFAULT_CLARIFICATION_DEADLINE,
        github_writes,
    }
}

/// A decision record of the test run with `verdict`.
pub(crate) fn record(verdict: Verdict) -> DecisionRecord {
    DecisionRecord {
        run_id: run_id(),
        seq: 1,
        rubric: RubricRef {
            id: "rubric".to_owned(),
            version: RubricVersion::new(NonZeroU32::MIN),
        },
        provider: ProviderRef {
            name: "mock".to_owned(),
            model: "mock".to_owned(),
            model_version: "1".to_owned(),
        },
        cache_key: "key".to_owned(),
        answers: vec![],
        verdict,
        prev_hash: None,
        decided_at: Timestamp(0),
    }
}

pub(crate) const fn triage(outcome: TriageOutcome) -> Verdict {
    Verdict::Triage(TriageVerdict {
        outcome,
        security_mark: false,
    })
}

pub(crate) const fn pr_review(outcome: PrReviewOutcome) -> Verdict {
    Verdict::PrReview(PrReviewVerdict {
        outcome,
        highlighted: Vec::new(),
        unchecked: Vec::new(),
    })
}

/// A patch hash that no other test patch has.
pub(crate) fn patch_hash(seed: u8) -> PatchHash {
    let mut bytes = [0_u8; 32];
    bytes[0] = 1;
    bytes[31] = seed;
    PatchHash::from_bytes(bytes)
}

/// Feeds events to one run.
pub(crate) struct Harness {
    run: Option<Run>,
    pub(crate) now: Timestamp,
    pub(crate) kill_switch: KillSwitch,
    pub(crate) estimates: Estimates,
    events: u64,
    patches: u8,
}

impl Harness {
    /// A run started with `config`, in `Triage`.
    pub(crate) fn start(config: RunConfig) -> (Self, Vec<Command>) {
        let mut harness = Self {
            run: None,
            now: Timestamp(1_000_000),
            kill_switch: KillSwitch::Off,
            estimates: ESTIMATES,
            events: 0,
            patches: 0,
        };
        let commands = harness.apply(Event::IntentReceived(Start {
            run_id: run_id(),
            requester: Login::new(REQUESTER),
            config,
        }));
        (harness, commands)
    }

    /// A run with GitHub writes off, walked to `phase`.
    pub(crate) fn at(phase: ActivePhase) -> Self {
        Self::at_with(config(false), phase)
    }

    /// A run started with `config`, walked to `phase`.
    pub(crate) fn at_with(config: RunConfig, phase: ActivePhase) -> Self {
        let (mut harness, _) = Self::start(config);
        harness.walk_to(phase);
        harness
    }

    pub(crate) fn run(&self) -> &Run {
        self.run.as_ref().expect("the run should exist")
    }

    pub(crate) fn phase(&self) -> Phase {
        self.run().phase()
    }

    /// The input for `event`, with the time, the kill switch and the estimates of the harness.
    pub(crate) fn input(&mut self, event: Event) -> Input {
        self.events += 1;
        Input {
            id: EventId::new(format!("event-{}", self.events)),
            now: self.now,
            kill_switch: self.kill_switch,
            estimates: self.estimates,
            event,
        }
    }

    /// Applies `event`, and keeps the new state when the transition succeeds.
    pub(crate) fn send(&mut self, event: Event) -> Result<Vec<Command>, TransitionError> {
        let input = self.input(event);
        let next = transition(self.run.as_ref(), &input)?;
        self.run = Some(next.state);
        Ok(next.commands)
    }

    /// Applies `event`, which must succeed.
    pub(crate) fn apply(&mut self, event: Event) -> Vec<Command> {
        match self.send(event) {
            Ok(commands) => commands,
            Err(error) => panic!("the event should apply: {error}"),
        }
    }

    pub(crate) fn advance(&mut self, duration: DurationMs) {
        self.now = self.now.saturating_add(duration);
    }

    /// The command that the run waits for.
    pub(crate) fn sent(&self) -> (CommandId, Request) {
        let pending = self
            .run()
            .pending()
            .expect("the run should have a pending command");
        assert_eq!(
            pending.status,
            PendingStatus::Sent,
            "the pending command should be sent"
        );
        (pending.id, pending.request.clone())
    }

    pub(crate) fn sent_id(&self) -> CommandId {
        self.sent().0
    }

    pub(crate) fn decide(&mut self, verdict: Verdict) -> Vec<Command> {
        let command = self.sent_id();
        self.apply(Event::DecisionMade {
            command,
            cost: None,
            record: Box::new(record(verdict)),
        })
    }

    pub(crate) fn model(&mut self, step: AgentStep) -> Vec<Command> {
        let command = self.sent_id();
        self.apply(Event::ModelReplied {
            command,
            cost: None,
            step,
        })
    }

    pub(crate) fn sandbox(&mut self, reply: SandboxReply) -> Vec<Command> {
        let command = self.sent_id();
        self.apply(Event::SandboxReplied {
            command,
            cost: None,
            reply,
        })
    }

    pub(crate) fn written(&mut self) -> Vec<Command> {
        let command = self.sent_id();
        self.apply(Event::WriteDone { command })
    }

    pub(crate) fn fail(&mut self) -> Vec<Command> {
        let command = self.sent_id();
        self.apply(Event::CommandFailed {
            command,
            cost: None,
        })
    }

    /// Fires `timer` at its due time.
    pub(crate) fn fire(&mut self, timer: Timer) -> Vec<Command> {
        let due = self.run().timer(timer).expect("the timer should be set");
        self.now = self.now.max(due);
        self.apply(Event::TimerFired { timer })
    }

    /// Returns a patch that the run has not seen yet.
    pub(crate) fn new_patch(&mut self) -> SandboxReply {
        self.patches += 1;
        SandboxReply::Patch(PatchInfo {
            hash: patch_hash(self.patches),
            final_diff: HardGateOutcome::Pass,
        })
    }

    /// Passes every sandbox gate, and the final diff gate of the patch.
    pub(crate) fn pass_hard_gates(&mut self) -> Vec<Command> {
        let mut commands = vec![];
        for _ in HardGate::SANDBOX {
            commands = self.sandbox(SandboxReply::HardGate(HardGateOutcome::Pass));
        }
        commands
    }

    /// Walks the run from its active state to `phase`, along the path where every gate passes.
    pub(crate) fn walk_to(&mut self, phase: ActivePhase) {
        while self.phase() != Phase::Active(phase) {
            let Phase::Active(current) = self.phase() else {
                panic!(
                    "the walk should stay in active states, not reach {}",
                    self.phase().name()
                );
            };
            match current {
                ActivePhase::Triage => {
                    self.decide(triage(TriageOutcome::Light));
                }
                ActivePhase::Planning => {
                    self.model(AgentStep::PlanWritten);
                    self.written();
                }
                ActivePhase::PlanGate => {
                    self.decide(Verdict::Plan(PlanOutcome::Pass));
                }
                ActivePhase::Coding => {
                    self.model(AgentStep::CodeWritten);
                    let patch = self.new_patch();
                    self.sandbox(patch);
                }
                ActivePhase::HardGates => {
                    self.pass_hard_gates();
                }
                ActivePhase::CriticReview => {
                    self.model(AgentStep::Reviewed(CriticOutcome::Approve));
                }
                ActivePhase::PrReviewGate => {
                    self.decide(pr_review(PrReviewOutcome::Ready));
                }
                ActivePhase::Publishing => panic!("the walk cannot go past Publishing"),
            }
        }
    }

    /// Walks the run to `AwaitingHuman`, with GitHub writes on.
    pub(crate) fn awaiting_human() -> Self {
        let (mut harness, _) = Self::start(config(true));
        harness.decide(triage(TriageOutcome::Clarify));
        harness.written();
        assert_eq!(
            harness.phase(),
            Phase::AwaitingHuman,
            "the run should wait for a human"
        );
        harness
    }
}

/// Limits with `plan_attempts` plans and `remediation_rounds` rounds.
pub(crate) fn limits(plan_attempts: u32, remediation_rounds: u32) -> Limits {
    Limits {
        plan_attempts: NonZeroU32::new(plan_attempts).expect("plan attempts should not be zero"),
        remediation_rounds,
        ..Limits::new(BUDGET, MAX_DURATION)
    }
}

/// The watchdog verdict `outcome`.
pub(crate) const fn watchdog(outcome: WatchdogOutcome) -> Verdict {
    Verdict::ToolWatchdog(outcome)
}
