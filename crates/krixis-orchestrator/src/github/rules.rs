// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The read-only check, before a pull request opens, that its base branch requires a human
//! approval that the App can neither give nor bypass.
//!
//! Checked against the REST API description of GitHub, version 2026-03-10, and the permissions of
//! GitHub Apps on 2026-12-03:
//!
//! - `GET /repos/{owner}/{repo}/rules/branches/{branch}` returns the active rules that apply to the
//!   branch, from every level, each with the `ruleset_id` of its ruleset. Rulesets in `evaluate` or
//!   `disabled` mode are not returned. It needs the `metadata` permission (read), which every token
//!   has.
//! - A `pull_request` rule has `parameters.required_approving_review_count`, from 0 to 10.
//! - `GET /repos/{owner}/{repo}/rulesets/{ruleset_id}` returns `current_user_can_bypass`, the bypass
//!   of the caller: `always`, `pull_requests_only`, `never` or `exempt`. It also needs `metadata`.
//! - Classic branch protection needs the `administration` permission to read, which the App does
//!   not get: the check sees rulesets only, so the checklist asks for a ruleset.
//!
//! The App cannot approve its own pull request: GitHub does not let an author approve their pull
//! request. So a ruleset that the App cannot bypass and that requires one approval requires a
//! human one.

use alloc::vec::Vec;

use serde::Deserialize;

/// One active rule of a branch.
#[derive(Deserialize)]
struct BranchRule {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    ruleset_id: Option<u64>,
    #[serde(default)]
    parameters: Option<PullRequestParameters>,
}

/// The parameters of a `pull_request` rule. Other rules have other parameters: every field is
/// optional, so that they still decode.
#[derive(Deserialize)]
struct PullRequestParameters {
    #[serde(default)]
    required_approving_review_count: Option<u64>,
}

/// The ids of the rulesets that require at least one approval on the branch, from the body of
/// `GET /repos/{owner}/{repo}/rules/branches/{branch}`.
///
/// # Errors
///
/// Returns the serde error when the body is not a list of rules.
pub fn approval_rulesets(rules: &[u8]) -> Result<Vec<u64>, serde_json::Error> {
    let rules: Vec<BranchRule> = serde_json::from_slice(rules)?;
    let mut ids: Vec<u64> = rules
        .into_iter()
        .filter(|rule| rule.kind == "pull_request")
        .filter(|rule| {
            rule.parameters
                .as_ref()
                .and_then(|parameters| parameters.required_approving_review_count)
                .is_some_and(|count| count >= 1)
        })
        .filter_map(|rule| rule.ruleset_id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

/// The part of a ruleset that the check reads.
#[derive(Deserialize)]
struct Ruleset {
    #[serde(default)]
    current_user_can_bypass: Option<String>,
}

/// Whether the caller cannot bypass the ruleset, from the body of
/// `GET /repos/{owner}/{repo}/rulesets/{ruleset_id}`: `current_user_can_bypass` is `never`. A
/// missing field counts as a bypass: the check fails closed.
///
/// # Errors
///
/// Returns the serde error when the body is not a ruleset.
pub fn cannot_bypass(ruleset: &[u8]) -> Result<bool, serde_json::Error> {
    let ruleset: Ruleset = serde_json::from_slice(ruleset)?;
    Ok(ruleset.current_user_can_bypass.as_deref() == Some("never"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::{approval_rulesets, cannot_bypass};

    #[test]
    fn only_pull_request_rules_with_an_approval_count() {
        let rules = json!([
            {"type": "deletion", "ruleset_id": 1},
            {"type": "pull_request", "ruleset_id": 2, "parameters": {
                "required_approving_review_count": 0, "dismiss_stale_reviews_on_push": true,
                "require_code_owner_review": false, "require_last_push_approval": true,
                "required_review_thread_resolution": false}},
            {"type": "pull_request", "ruleset_id": 3, "parameters": {
                "required_approving_review_count": 1, "dismiss_stale_reviews_on_push": true,
                "require_code_owner_review": false, "require_last_push_approval": true,
                "required_review_thread_resolution": false},
             "ruleset_source_type": "Organization", "ruleset_source": "mechanema"},
            {"type": "required_status_checks", "ruleset_id": 4, "parameters": {
                "required_status_checks": [], "strict_required_status_checks_policy": true}},
            {"type": "pull_request", "parameters": {"required_approving_review_count": 2}},
        ]);

        let ids = approval_rulesets(rules.to_string().as_bytes()).expect("rules");

        assert_eq!(ids, alloc::vec![3]);
        assert!(approval_rulesets(b"{}").is_err());
    }

    #[test]
    fn only_never_means_the_app_cannot_bypass() {
        for (bypass, expected) in [
            (json!("never"), true),
            (json!("always"), false),
            (json!("pull_requests_only"), false),
            (json!("exempt"), false),
            (json!(null), false),
        ] {
            let ruleset =
                json!({"id": 3, "enforcement": "active", "current_user_can_bypass": bypass});

            assert_eq!(
                cannot_bypass(ruleset.to_string().as_bytes()).expect("a ruleset"),
                expected,
                "{bypass}"
            );
        }
        assert_eq!(
            cannot_bypass(json!({"id": 3}).to_string().as_bytes()).expect("a ruleset"),
            false
        );
    }
}
