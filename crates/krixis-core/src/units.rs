// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Units of the run state: cost, time and durations.
//!
//! `krixis-core` reads no clock. The run's Durable Object passes the current time in with each
//! event, as a [`Timestamp`]. Every operation saturates, so a clock that goes backwards never
//! panics.

use core::fmt;

use serde::{Deserialize, Serialize};

/// An amount of the run budget, in the smallest unit of the budget currency, such as micro-dollars.
///
/// A price table in the configuration turns the usage of a call into a cost. The state machine only
/// adds costs and compares them to the budget, so an integer keeps every sum exact.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Cost(pub u64);

impl Cost {
    /// No cost.
    pub const ZERO: Self = Self(0);

    /// Adds two costs, and stops at the largest value instead of overflowing.
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

impl fmt::Display for Cost {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// A point in time, in milliseconds since the Unix epoch.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Timestamp(pub u64);

impl Timestamp {
    /// The time `duration` after this one, or the largest timestamp instead of overflowing.
    #[must_use]
    pub const fn saturating_add(self, duration: DurationMs) -> Self {
        Self(self.0.saturating_add(duration.0))
    }

    /// The time elapsed since `earlier`, or zero when `earlier` is later than this time.
    #[must_use]
    pub const fn saturating_since(self, earlier: Self) -> DurationMs {
        DurationMs(self.0.saturating_sub(earlier.0))
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}ms", self.0)
    }
}

/// A span of time, in milliseconds.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct DurationMs(pub u64);

impl DurationMs {
    /// No time.
    pub const ZERO: Self = Self(0);

    const MILLIS_PER_DAY: u64 = 24 * 60 * 60 * 1000;

    /// A number of days, or the largest duration instead of overflowing.
    #[must_use]
    pub const fn from_days(days: u64) -> Self {
        Self(days.saturating_mul(Self::MILLIS_PER_DAY))
    }

    /// Adds two durations, and stops at the largest value instead of overflowing.
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }

    /// Subtracts `other`, and stops at zero instead of overflowing.
    #[must_use]
    pub const fn saturating_sub(self, other: Self) -> Self {
        Self(self.0.saturating_sub(other.0))
    }
}

impl fmt::Display for DurationMs {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}ms", self.0)
    }
}

#[cfg(test)]
mod tests {
    use similar_asserts::assert_eq;

    use super::{Cost, DurationMs, Timestamp};

    #[test]
    fn arithmetic_saturates_instead_of_overflowing() {
        assert_eq!(Cost(u64::MAX).saturating_add(Cost(1)), Cost(u64::MAX));
        assert_eq!(
            Timestamp(u64::MAX).saturating_add(DurationMs(1)),
            Timestamp(u64::MAX)
        );
        assert_eq!(
            DurationMs(1).saturating_sub(DurationMs(2)),
            DurationMs::ZERO
        );
        assert_eq!(DurationMs::from_days(u64::MAX), DurationMs(u64::MAX));
    }

    #[test]
    fn a_clock_that_goes_backwards_counts_no_time() {
        assert_eq!(
            Timestamp(10).saturating_since(Timestamp(25)),
            DurationMs::ZERO
        );
        assert_eq!(
            Timestamp(25).saturating_since(Timestamp(10)),
            DurationMs(15)
        );
    }

    #[test]
    fn seven_days_in_milliseconds() {
        assert_eq!(DurationMs::from_days(7), DurationMs(604_800_000));
    }
}
