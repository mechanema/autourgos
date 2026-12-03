// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The confidence thresholds: section 7 of the specification, "Confidence Bands and Thresholds".

use alloc::vec::Vec;
use core::mem;

use krixis_core::decision::{Band, ProviderRef, RubricVersion};
use krixis_core::gate::Gate;
use krixis_decider::Confidence;

/// A pair of thresholds that does not hold `0 <= low < high <= 1`.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
#[error("thresholds high {high} and low {low} do not hold 0 <= low < high <= 1")]
pub struct ThresholdError {
    high: f64,
    low: f64,
}

/// The two thresholds that put a confidence in a band.
///
/// | Band      | Confidence `c`                     |
/// | --------- | ---------------------------------- |
/// | Confident | `c >= high`                        |
/// | Uncertain | `low <= c < high`                  |
/// | Low       | `c < low`, or an unreadable answer |
///
/// `low` stays below `high`, and both are from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    high: f64,
    low: f64,
}

impl Thresholds {
    /// The starting defaults of section 7: `high` is 0.90 and `low` is 0.45. No labelled set backs
    /// them yet: they apply until a calibration exists for the provider, the model and the rubric
    /// version of a call.
    pub const UNCALIBRATED: Self = Self {
        high: 0.90,
        low: 0.45,
    };

    /// Checks and returns the thresholds `high` and `low`.
    ///
    /// # Errors
    ///
    /// Returns [`ThresholdError`] unless `0 <= low < high <= 1`. A threshold that is not a number
    /// fails too.
    pub fn new(high: f64, low: f64) -> Result<Self, ThresholdError> {
        if (0.0..high).contains(&low) && high <= 1.0 {
            Ok(Self { high, low })
        } else {
            Err(ThresholdError { high, low })
        }
    }

    /// The lowest confidence of the confident band.
    #[must_use]
    pub const fn high(self) -> f64 {
        self.high
    }

    /// The lowest confidence of the uncertain band.
    #[must_use]
    pub const fn low(self) -> f64 {
        self.low
    }

    /// The band of a readable answer given with `confidence`.
    #[must_use]
    pub fn band(self, confidence: Confidence) -> Band {
        let confidence = confidence.get();
        if confidence >= self.high {
            Band::Confident
        } else if confidence >= self.low {
            Band::Uncertain
        } else {
            Band::Low
        }
    }
}

impl Default for Thresholds {
    /// The uncalibrated defaults, [`Thresholds::UNCALIBRATED`].
    fn default() -> Self {
        Self::UNCALIBRATED
    }
}

/// The thresholds calibrated for one provider, model, model version and rubric version.
#[derive(Debug, Clone, PartialEq)]
pub struct Calibration {
    /// The Decision Model: provider, model name and model version.
    pub provider: ProviderRef,
    /// The gate of the rubric.
    pub gate: Gate,
    /// The version of the rubric.
    pub rubric_version: RubricVersion,
    /// The calibrated thresholds.
    pub thresholds: Thresholds,
}

/// The calibrated thresholds, set per provider, model and rubric version.
///
/// A call with no calibration gets [`Thresholds::UNCALIBRATED`]. A calibration matches the
/// provider name, the model name and the model version, and the gate and the version of the rubric:
/// a new rubric version, or a new model version, starts again from the defaults.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Calibrations {
    calibrations: Vec<Calibration>,
}

impl Calibrations {
    /// No calibration: every call gets the defaults.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            calibrations: Vec::new(),
        }
    }

    /// Adds `calibration`, and returns the thresholds it replaces for the same provider, gate and
    /// rubric version, if any.
    pub fn insert(&mut self, calibration: Calibration) -> Option<Thresholds> {
        let existing = self.calibrations.iter_mut().find(|existing| {
            existing.is_for(
                &calibration.provider,
                calibration.gate,
                calibration.rubric_version,
            )
        });
        match existing {
            Some(existing) => Some(mem::replace(
                &mut existing.thresholds,
                calibration.thresholds,
            )),
            None => {
                self.calibrations.push(calibration);
                None
            }
        }
    }

    /// The thresholds of a call to `provider` on the rubric of `gate` at `rubric_version`: the
    /// calibrated ones, or the defaults.
    #[must_use]
    pub fn thresholds(
        &self,
        provider: &ProviderRef,
        gate: Gate,
        rubric_version: RubricVersion,
    ) -> Thresholds {
        self.calibrations
            .iter()
            .find(|calibration| calibration.is_for(provider, gate, rubric_version))
            .map_or(Thresholds::UNCALIBRATED, |calibration| {
                calibration.thresholds
            })
    }
}

impl Calibration {
    fn is_for(&self, provider: &ProviderRef, gate: Gate, rubric_version: RubricVersion) -> bool {
        &self.provider == provider && self.gate == gate && self.rubric_version == rubric_version
    }
}

#[cfg(test)]
mod tests {
    use krixis_core::decision::{Band, ProviderRef, RubricVersion};
    use krixis_core::gate::Gate;
    use krixis_decider::Confidence;
    use similar_asserts::assert_eq;

    use super::{Calibration, Calibrations, ThresholdError, Thresholds};

    fn confidence(value: f64) -> Confidence {
        Confidence::try_from(value).expect("the value should be a confidence")
    }

    fn version(value: u32) -> RubricVersion {
        RubricVersion::try_from(value).expect("the value should be a rubric version")
    }

    #[test]
    fn the_defaults_are_the_uncalibrated_values_of_section_7() {
        let thresholds = Thresholds::default();

        assert_eq!(thresholds, Thresholds::UNCALIBRATED);
        assert_eq!(thresholds.high(), 0.90);
        assert_eq!(thresholds.low(), 0.45);
    }

    #[test]
    fn each_threshold_is_the_lowest_confidence_of_its_band() {
        let thresholds = Thresholds::default();

        for (value, band) in [
            (1.0, Band::Confident),
            (0.90, Band::Confident),
            (0.89, Band::Uncertain),
            (0.45, Band::Uncertain),
            (0.449, Band::Low),
            (0.0, Band::Low),
        ] {
            assert_eq!(
                thresholds.band(confidence(value)),
                band,
                "a confidence of {value} should be in the {band:?} band"
            );
        }
    }

    #[test]
    fn low_stays_below_high_and_both_are_from_zero_to_one() {
        assert_eq!(
            Thresholds::new(0.8, 0.3).map(|thresholds| (thresholds.high(), thresholds.low())),
            Ok((0.8, 0.3))
        );
        assert!(
            Thresholds::new(1.0, 0.0).is_ok(),
            "the widest pair should be valid"
        );
        assert_eq!(
            Thresholds::new(0.5, 0.5),
            Err(ThresholdError {
                high: 0.5,
                low: 0.5
            })
        );
        for (high, low) in [
            (0.45, 0.90),
            (1.1, 0.5),
            (0.9, -0.1),
            (f64::NAN, 0.45),
            (0.9, f64::NAN),
            (f64::INFINITY, 0.45),
        ] {
            assert!(
                Thresholds::new(high, low).is_err(),
                "high {high} and low {low} should be rejected"
            );
        }
    }

    #[test]
    fn a_call_with_no_calibration_gets_the_defaults() {
        let provider = ProviderRef::new("jev", "jev-1", "2026-11");
        let calibrated = Thresholds::new(0.8, 0.4).expect("the thresholds should be valid");
        let mut calibrations = Calibrations::new();
        let replaced = calibrations.insert(Calibration {
            provider: provider.clone(),
            gate: Gate::Plan,
            rubric_version: version(2),
            thresholds: calibrated,
        });

        assert_eq!(replaced, None);
        assert_eq!(
            calibrations.thresholds(&provider, Gate::Plan, version(2)),
            calibrated
        );
        for (name, provider, gate, rubric_version) in [
            (
                "a new rubric version",
                provider.clone(),
                Gate::Plan,
                version(3),
            ),
            ("another gate", provider.clone(), Gate::Triage, version(2)),
            (
                "a new model version",
                ProviderRef::new("jev", "jev-1", "2026-12"),
                Gate::Plan,
                version(2),
            ),
            (
                "another model",
                ProviderRef::new("jev", "jev-2", "2026-11"),
                Gate::Plan,
                version(2),
            ),
        ] {
            assert_eq!(
                calibrations.thresholds(&provider, gate, rubric_version),
                Thresholds::UNCALIBRATED,
                "{name} should start again from the defaults"
            );
        }
    }

    #[test]
    fn a_new_calibration_replaces_the_one_of_the_same_call() {
        let provider = ProviderRef::new("jev", "jev-1", "2026-11");
        let first = Thresholds::new(0.8, 0.4).expect("the thresholds should be valid");
        let second = Thresholds::new(0.85, 0.5).expect("the thresholds should be valid");
        let calibration = |thresholds| Calibration {
            provider: provider.clone(),
            gate: Gate::PrReview,
            rubric_version: version(1),
            thresholds,
        };
        let mut calibrations = Calibrations::new();

        calibrations.insert(calibration(first));
        let replaced = calibrations.insert(calibration(second));

        assert_eq!(replaced, Some(first));
        assert_eq!(
            calibrations.thresholds(&provider, Gate::PrReview, version(1)),
            second
        );
    }
}
