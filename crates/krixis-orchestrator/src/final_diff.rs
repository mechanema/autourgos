// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The final diff gate, in the control plane (section 7, "Final Diff Gate").
//!
//! Issue #10 builds the gate in `krixis-policy`. Until it merges, [`final_diff`] fails every patch
//! with a clear reason, so that no patch reaches the Critic or a pull request without the
//! authoritative scope check. Each failure goes back to the Coder as a finding, and the run
//! escalates once its remediation rounds run out. The gate of #10 replaces this one function: the
//! loop calls nothing else.

use krixis_core::gate::HardGateOutcome;

use crate::intent::Intent;

/// The outcome of the final diff gate on one patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalDiff {
    /// Whether the patch passes.
    pub outcome: HardGateOutcome,
    /// Why it fails, for the Coder and the logs.
    pub reason: Option<String>,
}

/// The signature of the final diff gate: the patch, as the sandbox agent returns it, and the scope
/// of the intent.
pub type FinalDiffGate = fn(patch: &[u8], intent: &Intent) -> FinalDiff;

/// Why [`final_diff`] fails every patch.
pub const NOT_BUILT: &str = "the final diff gate is not built yet (issue #10): no patch passes \
                             until it checks the paths and file modes of the diff";

/// The final diff gate on `patch`. It fails every patch until the gate of issue #10 replaces this
/// function.
#[must_use]
pub fn final_diff(_patch: &[u8], _intent: &Intent) -> FinalDiff {
    FinalDiff {
        outcome: HardGateOutcome::Fail,
        reason: Some(NOT_BUILT.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use krixis_core::gate::HardGateOutcome;
    use krixis_core::id::RunId;
    use similar_asserts::assert_eq;

    use super::{NOT_BUILT, final_diff};
    use crate::intent::Intent;

    #[test]
    fn every_patch_fails_until_issue_10() {
        let intent = Intent {
            run_id: RunId::new("krixis-diff").expect("the run id should be valid"),
            title: "t".to_owned(),
            body: "b".to_owned(),
            allowed_paths: vec!["**".to_owned()],
            forbidden_paths: Vec::new(),
            overrides: Vec::new(),
        };

        let verdict = final_diff(b"diff --git a/src/lib.rs b/src/lib.rs\n", &intent);

        assert_eq!(verdict.outcome, HardGateOutcome::Fail);
        assert_eq!(verdict.reason.as_deref(), Some(NOT_BUILT));
    }
}
