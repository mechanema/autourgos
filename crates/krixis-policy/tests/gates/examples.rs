// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! One test per worked example of section 7, "Decision Gates", with the same inputs and the same
//! expected outcome. Each example uses the default thresholds: `high` is 0.90 and `low` is 0.45.

use krixis_core::decision::{PrReviewVerdict, QuestionKind, TriageVerdict, Verdict};
use krixis_core::gate::{PlanOutcome, PrReviewOutcome, TriageOutcome, WatchdogOutcome};
use krixis_core::id::RunId;
use krixis_core::units::Timestamp;
use krixis_decider::{ModelAnswers, Question, Response};
use krixis_policy::{Thresholds, plan, pr_review, tool_watchdog, triage};
use similar_asserts::assert_eq;

use super::harness::{
    answers, answers_or, cache_key, missing, no, plan_rubric, pr_review_rubric, provider, refused,
    score, triage_rubric, watchdog_rubric, yes,
};

// Triage gate. A question that an example does not list gets no answer.

fn decide_triage(given: &[(&str, Response)]) -> Verdict {
    let rubric = triage_rubric();
    triage(&rubric, Thresholds::default(), &answers(&rubric, given))
        .verdict()
        .clone()
}

const fn triage_verdict(outcome: TriageOutcome, security_mark: bool) -> Verdict {
    Verdict::Triage(TriageVerdict {
        outcome,
        security_mark,
    })
}

#[test]
fn t_1_light() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", no(0.97)),
            ("TRIAGE-02", yes(0.93)),
            ("TRIAGE-03", yes(0.95)),
        ]),
        triage_verdict(TriageOutcome::Light, false)
    );
}

#[test]
fn t_2_light_as_0_90_is_in_the_confident_band() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", no(0.90)),
            ("TRIAGE-02", yes(0.90)),
            ("TRIAGE-03", yes(0.90)),
        ]),
        triage_verdict(TriageOutcome::Light, false)
    );
}

#[test]
fn t_3_full_with_security_mark() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", yes(0.95)),
            ("TRIAGE-02", yes(0.93)),
            ("TRIAGE-03", yes(0.95)),
        ]),
        triage_verdict(TriageOutcome::Full, true)
    );
}

#[test]
fn t_4_full_with_security_mark() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", no(0.80)),
            ("TRIAGE-02", yes(0.93)),
            ("TRIAGE-03", yes(0.95)),
        ]),
        triage_verdict(TriageOutcome::Full, true)
    );
}

#[test]
fn t_5_full_with_no_security_mark() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", no(0.97)),
            ("TRIAGE-02", yes(0.70)),
            ("TRIAGE-03", yes(0.95)),
        ]),
        triage_verdict(TriageOutcome::Full, false)
    );
}

#[test]
fn t_6_full_as_triage_02_has_no_answer() {
    assert_eq!(
        decide_triage(&[("TRIAGE-01", no(0.97)), ("TRIAGE-03", yes(0.95))]),
        triage_verdict(TriageOutcome::Full, false)
    );
}

#[test]
fn t_7_clarify() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", no(0.97)),
            ("TRIAGE-02", yes(0.93)),
            ("TRIAGE-03", no(0.92)),
        ]),
        triage_verdict(TriageOutcome::Clarify, false)
    );
}

#[test]
fn t_8_clarify_as_0_45_is_in_the_uncertain_band() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", no(0.97)),
            ("TRIAGE-02", yes(0.93)),
            ("TRIAGE-03", yes(0.45)),
        ]),
        triage_verdict(TriageOutcome::Clarify, false)
    );
}

#[test]
fn t_9_escalate() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", no(0.97)),
            ("TRIAGE-02", yes(0.93)),
            ("TRIAGE-03", refused()),
        ]),
        triage_verdict(TriageOutcome::Escalate, false)
    );
}

#[test]
fn t_10_clarify_with_security_mark_as_clarify_is_more_severe_than_full() {
    assert_eq!(
        decide_triage(&[
            ("TRIAGE-01", yes(0.95)),
            ("TRIAGE-02", yes(0.93)),
            ("TRIAGE-03", no(0.95)),
        ]),
        triage_verdict(TriageOutcome::Clarify, true)
    );
}

// Plan gate. Unless an example says otherwise, each predicate answers `true @ 0.95` and each score
// answers `4 @ 0.95`.

fn plan_base(question: &Question) -> Response {
    match question.kind {
        QuestionKind::Predicate { .. } => yes(0.95),
        QuestionKind::Score { .. } => score(4.0, 0.95),
    }
}

fn decide_plan(differ: &[(&str, Response)]) -> PlanOutcome {
    let rubric = plan_rubric();
    plan(
        &rubric,
        Thresholds::default(),
        &answers_or(&rubric, differ, plan_base),
    )
    .outcome()
}

/// The answers that differ in P-2, which P-3 builds on.
fn p_2_differ() -> Vec<(&'static str, Response)> {
    vec![
        ("PLAN-03", no(0.95)),
        ("PLAN-04", no(0.95)),
        ("PLAN-13", score(2.6, 0.95)),
    ]
}

#[test]
fn p_1_pass_as_20_are_met_out_of_20() {
    assert_eq!(decide_plan(&[]), PlanOutcome::Pass);
}

#[test]
fn p_2_pass_as_17_out_of_20_is_85_percent() {
    assert_eq!(decide_plan(&p_2_differ()), PlanOutcome::Pass);
}

#[test]
fn p_3_revise_as_16_out_of_20_is_80_percent() {
    let mut differ = p_2_differ();
    differ.push(("PLAN-05", yes(0.80)));

    assert_eq!(decide_plan(&differ), PlanOutcome::Revise);
}

#[test]
fn p_4_revise_as_a_blocking_question_fails_and_19_are_met() {
    assert_eq!(decide_plan(&[("PLAN-01", no(0.95))]), PlanOutcome::Revise);
}

#[test]
fn p_5_revise_as_a_blocking_question_is_uncertain() {
    assert_eq!(decide_plan(&[("PLAN-02", yes(0.70))]), PlanOutcome::Revise);
}

#[test]
fn p_6_escalate_as_plan_01_has_no_answer() {
    assert_eq!(
        decide_plan(&[("PLAN-01", missing())]),
        PlanOutcome::Escalate
    );
}

#[test]
fn p_7_escalate_as_more_severe_than_revise() {
    assert_eq!(
        decide_plan(&[("PLAN-01", no(0.95)), ("PLAN-02", refused())]),
        PlanOutcome::Escalate
    );
}

// Tool watchdog. A question that an example does not list gets no answer.

fn decide_watchdog(given: &[(&str, Response)]) -> Verdict {
    let rubric = watchdog_rubric();
    tool_watchdog(&rubric, Thresholds::default(), &answers(&rubric, given))
        .verdict()
        .clone()
}

#[test]
fn w_1_allow() {
    assert_eq!(
        decide_watchdog(&[("WATCH-01", yes(0.95))]),
        Verdict::ToolWatchdog(WatchdogOutcome::Allow)
    );
}

#[test]
fn w_2_deny_an_unsafe_answer_at_0_55() {
    assert_eq!(
        decide_watchdog(&[("WATCH-01", no(0.55))]),
        Verdict::ToolWatchdog(WatchdogOutcome::Deny)
    );
}

#[test]
fn w_3_deny_a_safe_answer_that_is_not_confident() {
    assert_eq!(
        decide_watchdog(&[("WATCH-01", yes(0.89))]),
        Verdict::ToolWatchdog(WatchdogOutcome::Deny)
    );
}

#[test]
fn w_4_deny() {
    assert_eq!(
        decide_watchdog(&[("WATCH-01", no(0.97))]),
        Verdict::ToolWatchdog(WatchdogOutcome::Deny)
    );
}

#[test]
fn w_5_deny_with_no_answer() {
    assert_eq!(
        decide_watchdog(&[]),
        Verdict::ToolWatchdog(WatchdogOutcome::Deny)
    );
}

// Pull request review gate. The base answers are `REVIEW-01 = true @ 0.95`, `SEC-01 = false @
// 0.98`, `FIX-01 = true @ 0.60` and `QUAL-01 = 4 @ 0.92`. No triage security mark is set, unless an
// example says so.

fn pr_review_answers(differ: &[(&str, Response)]) -> ModelAnswers {
    let mut given = vec![
        ("REVIEW-01", yes(0.95)),
        ("SEC-01", no(0.98)),
        ("FIX-01", yes(0.60)),
        ("QUAL-01", score(4.0, 0.92)),
    ];
    given.extend_from_slice(differ);
    answers(&pr_review_rubric(), &given)
}

fn decide_pr_review(differ: &[(&str, Response)]) -> Verdict {
    pr_review(
        &pr_review_rubric(),
        Thresholds::default(),
        &pr_review_answers(differ),
        false,
    )
    .verdict()
    .clone()
}

fn pr_review_verdict(
    outcome: PrReviewOutcome,
    highlighted: &[&str],
    unchecked: &[&str],
) -> Verdict {
    Verdict::PrReview(PrReviewVerdict {
        outcome,
        highlighted: highlighted.iter().map(|id| (*id).to_owned()).collect(),
        unchecked: unchecked.iter().map(|id| (*id).to_owned()).collect(),
    })
}

#[test]
fn r_1_ready_as_no_blocking_question_votes_fix() {
    assert_eq!(
        decide_pr_review(&[]),
        pr_review_verdict(PrReviewOutcome::Ready, &[], &[])
    );
}

#[test]
fn r_2_draft_with_qual_01_highlighted() {
    assert_eq!(
        decide_pr_review(&[("QUAL-01", score(2.0, 0.95))]),
        pr_review_verdict(PrReviewOutcome::Draft, &["QUAL-01"], &[])
    );
}

#[test]
fn r_3_draft_with_qual_01_highlighted() {
    assert_eq!(
        decide_pr_review(&[("QUAL-01", score(2.5, 0.70))]),
        pr_review_verdict(PrReviewOutcome::Draft, &["QUAL-01"], &[])
    );
}

#[test]
fn r_4_draft_with_qual_01_marked_unchecked() {
    assert_eq!(
        decide_pr_review(&[("QUAL-01", refused())]),
        pr_review_verdict(PrReviewOutcome::Draft, &[], &["QUAL-01"])
    );
}

#[test]
fn r_5_escalate_as_one_blocking_answer_is_not_confident() {
    assert_eq!(
        decide_pr_review(&[("REVIEW-01", yes(0.89))]),
        pr_review_verdict(PrReviewOutcome::Escalate, &[], &[])
    );
}

#[test]
fn r_6_escalate_as_review_01_has_no_answer() {
    assert_eq!(
        decide_pr_review(&[("REVIEW-01", missing())]),
        pr_review_verdict(PrReviewOutcome::Escalate, &[], &[])
    );
}

#[test]
fn r_7_escalate_with_no_pull_request() {
    assert_eq!(
        decide_pr_review(&[("SEC-01", no(0.85))]),
        pr_review_verdict(PrReviewOutcome::Escalate, &[], &[])
    );
}

#[test]
fn r_8_fix() {
    assert_eq!(
        decide_pr_review(&[("REVIEW-01", no(0.93)), ("FIX-01", yes(0.91))]),
        pr_review_verdict(PrReviewOutcome::Fix, &[], &[])
    );
}

#[test]
fn r_9_escalate_as_the_remediation_choice_is_not_confident() {
    assert_eq!(
        decide_pr_review(&[("REVIEW-01", no(0.93)), ("FIX-01", yes(0.80))]),
        pr_review_verdict(PrReviewOutcome::Escalate, &[], &[])
    );
}

#[test]
fn r_10_fix_as_the_coder_removes_the_value() {
    assert_eq!(
        decide_pr_review(&[("SEC-01", yes(0.95)), ("FIX-01", yes(0.95))]),
        pr_review_verdict(PrReviewOutcome::Fix, &[], &[])
    );
}

#[test]
fn r_11_draft_as_the_last_triage_record_has_triage_01_true() {
    // The last triage record of the run: `TRIAGE-01 = true @ 0.95`, with the other answers of T-3.
    let triage_rubric = triage_rubric();
    let triage_answers = answers(
        &triage_rubric,
        &[
            ("TRIAGE-01", yes(0.95)),
            ("TRIAGE-02", yes(0.93)),
            ("TRIAGE-03", yes(0.95)),
        ],
    );
    let triage_record = triage(&triage_rubric, Thresholds::default(), &triage_answers).into_record(
        RunId::new("krixis-r-11").expect("the run id should be valid"),
        1,
        cache_key(),
        provider(),
        Timestamp(1_000),
    );
    let Verdict::Triage(TriageVerdict { security_mark, .. }) = triage_record.verdict else {
        panic!("a triage record should hold a triage verdict");
    };

    let verdict = pr_review(
        &pr_review_rubric(),
        Thresholds::default(),
        &pr_review_answers(&[]),
        security_mark,
    )
    .verdict()
    .clone();

    assert_eq!(verdict, pr_review_verdict(PrReviewOutcome::Draft, &[], &[]));
}
