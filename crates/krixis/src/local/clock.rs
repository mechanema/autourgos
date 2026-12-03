// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The clock of the local runner.

use std::time::{SystemTime, UNIX_EPOCH};

use krixis_core::units::Timestamp;
use krixis_orchestrator::Clock;

/// The system clock, in milliseconds since the Unix epoch. A clock set before the epoch reads 0:
/// `krixis-core` saturates every operation on time, so it never panics.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            });
        Timestamp(millis)
    }
}

#[cfg(test)]
mod tests {
    use krixis_orchestrator::Clock as _;

    use super::SystemClock;

    #[test]
    fn it_reads_the_time_of_today() {
        // 2026-12-01, in milliseconds since the Unix epoch.
        let first_of_december = 1_796_083_200_000;

        let now = SystemClock.now();

        assert!(
            now.0 > first_of_december,
            "the clock should read a time after 2026-12-01: {now}"
        );
    }
}
