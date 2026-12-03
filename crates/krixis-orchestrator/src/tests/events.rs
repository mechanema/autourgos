// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Events applied twice, the schedule table and the alarm.

use krixis_agent::ReplayClient;
use krixis_core::id::EventId;
use krixis_core::run::{
    ActivePhase, CloseReason, EscalationReason, Event, KillSwitch, Phase, Timer,
};
use krixis_core::units::{DurationMs, Timestamp};
use similar_asserts::assert_eq;

use super::harness::{DownDecider, Harness, T0, confident_decider, config, happy_replies, intent};
use crate::error::LoopError;
use crate::store::{Row, Slot};

#[test]
fn an_event_applied_twice_is_dropped_the_second_time() {
    // Arrange
    let harness = Harness::new(ReplayClient::new(Vec::new()), confident_decider());
    harness.start(config());
    let orchestrator = harness.orchestrator();

    // Act
    let first = orchestrator
        .deliver(
            EventId::new("delivery-2"),
            Event::LabelRemoved,
            KillSwitch::Off,
        )
        .expect("the event should apply");
    let state = harness.snapshot().run;
    let second = orchestrator
        .deliver(
            EventId::new("delivery-2"),
            Event::LabelRemoved,
            KillSwitch::Off,
        )
        .expect("the event should be dropped");

    // Assert
    assert_eq!(first.phase, Some(Phase::Closed(CloseReason::LabelRemoved)));
    assert!(first.dropped.is_empty());
    assert_eq!(
        second.dropped,
        vec!["event delivery-2 was already applied".to_owned()]
    );
    assert_eq!(harness.snapshot().run, state, "the state should not change");
}

#[test]
fn an_intent_delivered_twice_starts_one_run() {
    // Arrange
    let harness = Harness::new(ReplayClient::new(Vec::new()), confident_decider());
    harness.start(config());
    let state = harness.snapshot().run;

    // Act: the same delivery, then a redelivery under another id.
    let again = harness.start(config());
    let other = pollster::block_on(harness.orchestrator().start(
        EventId::new("delivery-other"),
        intent(),
        super::harness::run_start(config()),
        KillSwitch::Off,
    ))
    .expect("the event should be dropped");

    // Assert
    assert_eq!(again.dropped.len(), 1, "{again:?}");
    assert_eq!(other.dropped.len(), 1, "{other:?}");
    assert!(other.dropped[0].contains("already exists"), "{other:?}");
    assert_eq!(harness.snapshot().run, state, "the state should not change");
}

#[test]
fn an_intent_goes_through_start() {
    let harness = Harness::new(ReplayClient::new(Vec::new()), confident_decider());

    let result = harness.orchestrator().deliver(
        EventId::new("delivery-1"),
        Event::IntentReceived(super::harness::run_start(config())),
        KillSwitch::Off,
    );

    assert!(
        matches!(result, Err(LoopError::StartWithoutIntent)),
        "{result:?}"
    );
}

#[test]
fn timers_are_rows_of_the_schedule_table_and_the_alarm_is_the_earliest() {
    // Arrange: a Decision Model that cannot be reached.
    let harness = Harness::new(ReplayClient::new(Vec::new()), DownDecider::new());

    // Act
    let started = harness.start(config());

    // Assert: the duration row, and the wake row of the triage call, due now.
    let duration = Row {
        slot: Slot::Timer(Timer::Duration),
        due: T0.saturating_add(DurationMs::from_days(1)),
    };
    assert_eq!(
        harness.snapshot().schedule,
        vec![
            duration,
            Row {
                slot: Slot::Wake,
                due: T0
            }
        ]
    );
    assert_eq!(started.next_alarm, Some(T0));

    // Act: the call fails.
    let failed = harness.wake();

    // Assert: the retry row replaces the wake row, and the alarm is the earliest row.
    let retry = Row {
        slot: Slot::Timer(Timer::Retry),
        due: T0.saturating_add(DurationMs(1_000)),
    };
    assert_eq!(harness.snapshot().schedule, vec![duration, retry]);
    assert_eq!(failed.next_alarm, Some(retry.due));
    assert_eq!(harness.decider.calls.get(), 1);

    // Act: an alarm that fires early runs nothing.
    let early = harness.wake();

    // Assert
    assert_eq!(harness.decider.calls.get(), 1);
    assert_eq!(early.next_alarm, Some(retry.due));

    // Act: the retries run out.
    harness.run_to_rest();

    // Assert
    assert_eq!(harness.decider.calls.get(), 3, "one call and two retries");
    let snapshot = harness.snapshot();
    assert_eq!(
        snapshot.run.as_ref().map(krixis_core::run::Run::phase),
        Some(Phase::Escalated(EscalationReason::CommandRetries))
    );
    assert!(
        snapshot.schedule.is_empty(),
        "an escalated run keeps no row"
    );
    assert_eq!(
        harness.orchestrator().next_alarm().expect("should load"),
        None
    );
}

#[test]
fn a_wake_runs_a_bounded_number_of_commands_and_the_next_wake_goes_on() {
    // Arrange
    let mut harness = Harness::new(ReplayClient::new(happy_replies()), confident_decider());
    harness.settings.max_commands_per_wake = 1;
    harness.start(config());

    // Act
    let first = harness.wake();

    // Assert: the triage ran; the Architect call waits for the next wake, due now.
    assert_eq!(first.phase, Some(Phase::Active(ActivePhase::Planning)));
    assert_eq!(first.next_alarm, Some(T0));
    assert_eq!(harness.model.requests().len(), 0);

    // Act
    let reports = harness.run_to_rest();

    // Assert
    assert!(reports.len() > 10, "each command should take one wake");
    assert_eq!(
        harness
            .snapshot()
            .run
            .as_ref()
            .map(krixis_core::run::Run::phase),
        Some(Phase::Delivered)
    );
}

#[test]
fn the_kill_switch_holds_the_next_call() {
    // Arrange
    let harness = Harness::new(ReplayClient::new(Vec::new()), confident_decider());
    harness.start(config());

    // Act: the triage runs with the switch on.
    let report = pollster::block_on(harness.orchestrator().wake(KillSwitch::On))
        .expect("the wake should store");

    // Assert: the triage call ran before the switch was read, then the Architect call is held.
    assert_eq!(
        report.phase,
        Some(Phase::Suspended(krixis_core::run::Paused::Active(
            ActivePhase::Planning
        )))
    );
    assert!(
        harness.snapshot().dispatches.is_empty(),
        "no call should wait"
    );
    assert_eq!(
        report.next_alarm,
        Some(Timestamp(T0.0 + 60_000)),
        "the kill switch row checks again after its interval"
    );
}

#[test]
fn a_wake_starts_no_command_once_its_time_is_spent() {
    // Arrange: each read of the clock takes one minute, and a wake may start commands for three:
    // the reads before the triage take two, the triage takes three more.
    let mut harness = Harness::new(ReplayClient::new(happy_replies()), confident_decider());
    harness.settings.max_wake_ms = 3 * 60 * 1_000;
    harness.start(config());
    harness.clock.tick.set(DurationMs(60_000));

    // Act
    let first = harness.wake();

    // Assert: the triage ran, then the time ran out: the Architect call waits for the next wake.
    assert_eq!(first.phase, Some(Phase::Active(ActivePhase::Planning)));
    assert_eq!(harness.model.requests().len(), 0);
    assert!(
        harness
            .snapshot()
            .dispatches
            .iter()
            .all(|dispatch| dispatch.started.is_none()),
        "the waiting call should not have started"
    );
    assert!(
        first
            .next_alarm
            .is_some_and(|due| due <= harness.clock_now()),
        "the next wake should be due at once: {first:?}"
    );
}
