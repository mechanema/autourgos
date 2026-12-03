// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The daily write cap of each managed repository (issue #14): a ledger of the writes of each UTC
//! day, which the check point asks for a slot before any token is minted.
//!
//! - A write reserves its slot under a key made of its run and the idempotency key of its command
//!   ([`WriteKey`]). A retry keeps both, so it finds its slot and is never counted twice, even
//!   after midnight: the key holds no day. A write that a retry finds on GitHub
//!   ([`Written::Found`](super::Written::Found)) reserved its slot on its first attempt.
//! - A slot stays spent when its write fails afterwards: the cap counts the writes it allowed, not
//!   the writes that reached GitHub. That errs on the side of fewer writes.
//! - The day comes from the clock of the run, which the loop passes in: the ledger never reads a
//!   clock of its own.
//! - The check and the count are one step: [`WriteCap::reserve`] reads the ledger and records the
//!   slot with nothing in between, so that two runs cannot both take the last slot.
//!
//! The Worker keeps the ledger of each repository in a Durable Object of its own, named from the
//! repository ([`Repository::normalized`]). [`MemoryCap`] keeps it in memory, for the tests and
//! the local runner (issue #23).

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use core::fmt;
use std::sync::Mutex;

use krixis_core::id::{CommandId, RunId};
use krixis_core::units::Timestamp;
use serde::{Deserialize, Serialize};

use super::repository::Repository;

/// How many days the ledger keeps a slot after its day: a retry within that time finds it. The
/// retries of a command come within minutes, so a week is a wide margin.
pub const RETENTION_DAYS: u64 = 7;

/// The milliseconds of one day. Unix time has no leap seconds: every day has exactly this many.
const MILLIS_PER_DAY: u64 = 24 * 60 * 60 * 1_000;

/// A day of the UTC calendar, counted from 1970-01-01.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct UtcDay(pub u64);

impl UtcDay {
    /// The UTC day of `now`.
    #[must_use]
    pub const fn of(now: Timestamp) -> Self {
        Self(now.0 / MILLIS_PER_DAY)
    }

    /// The first day whose slots the ledger still keeps on this day: older slots are dropped.
    #[must_use]
    pub const fn oldest_kept(self) -> Self {
        Self(self.0.saturating_sub(RETENTION_DAYS))
    }
}

impl fmt::Display for UtcDay {
    /// The date, as `YYYY-MM-DD`: the civil date of the proleptic Gregorian calendar
    /// (`civil_from_days` of Howard Hinnant's "chrono-Compatible Low-Level Date Algorithms").
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.0 + 719_468;
        let era = days / 146_097;
        let day_of_era = days - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + u64::from(month <= 2);
        write!(formatter, "{year:04}-{month:02}-{day:02}")
    }
}

/// The key of a write in the ledger: `<run_id>/<command id>`. A retry of the command keeps it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WriteKey(String);

impl WriteKey {
    /// The key of the command `command` of the run `run_id`.
    #[must_use]
    pub fn new(run_id: &RunId, command: CommandId) -> Self {
        Self(format!("{}/{}", run_id.as_str(), command.0))
    }

    /// The key as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WriteKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A write that asks the ledger of its repository for a slot. It is also the body that the Worker
/// sends to the Durable Object of the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    /// The repository whose ledger counts the write, as [`Repository::normalized`] writes it: the
    /// managed repository of the run, for a push to its fork too.
    pub repository: String,
    /// The UTC day of the write, from the clock of the run.
    pub day: UtcDay,
    /// The key of the write.
    pub key: WriteKey,
    /// The cap: how many writes the repository may take on one day.
    pub limit: u32,
}

impl Reservation {
    /// The reservation of the write `key` on `repository`, at `now`, under `limit`.
    #[must_use]
    pub fn new(repository: &Repository, now: Timestamp, key: WriteKey, limit: u32) -> Self {
        Self {
            repository: repository.normalized(),
            day: UtcDay::of(now),
            key,
            limit,
        }
    }

    /// Whether `reserved` is an answer that this reservation can get: a count within the limit it
    /// sent. The check point denies the write on any other answer.
    #[must_use]
    pub fn expects(&self, reserved: &Reserved) -> bool {
        match *reserved {
            Reserved::Counted { count, limit } => {
                limit == self.limit && count >= 1 && count <= limit
            }
            Reserved::AlreadyCounted { day } => day >= self.day.oldest_kept(),
            Reserved::Full { count, limit } => limit == self.limit && count >= limit,
        }
    }
}

/// What the ledger answers to a [`Reservation`]. It is also the JSON body of the answer of the
/// Durable Object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Reserved {
    /// The write took a slot: the repository has taken `count` writes on this day, this one
    /// included.
    Counted {
        /// The writes of the day, this one included.
        count: u32,
        /// The cap.
        limit: u32,
    },
    /// The key holds a slot already: a retry, counted once on `day`.
    AlreadyCounted {
        /// The day the write was counted on.
        day: UtcDay,
    },
    /// No slot is left on this day: the write must not happen.
    Full {
        /// The writes of the day.
        count: u32,
        /// The cap.
        limit: u32,
    },
}

/// The answer of a ledger to a reservation: `existing` is the day of the slot that the key holds
/// already, if any, and `count` the writes of the day. The one rule of both ledgers, the Durable
/// Object and [`MemoryCap`].
#[must_use]
pub fn decide(existing: Option<UtcDay>, count: u32, limit: u32) -> Reserved {
    match existing {
        Some(day) => Reserved::AlreadyCounted { day },
        None if count >= limit => Reserved::Full { count, limit },
        None => Reserved::Counted {
            count: count.saturating_add(1),
            limit,
        },
    }
}

/// A ledger that cannot answer. The check point denies the write.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CapError(pub String);

/// The ledger of the daily write cap, one per repository.
///
/// It is a port of the host: a Durable Object per repository in the Worker, [`MemoryCap`] in the
/// tests and the local runner.
#[expect(
    async_fn_in_trait,
    reason = "no Send bound on purpose: the Worker reaches the ledger through a Durable Object \
              stub, whose futures are not Send"
)]
pub trait WriteCap {
    /// Takes a slot for `reservation`, or says why not, in one step: the ledger records the slot
    /// in the same step that reads the count, so that two writes cannot both take the last slot.
    /// It also drops the slots of the days before [`UtcDay::oldest_kept`].
    ///
    /// # Errors
    ///
    /// Returns a [`CapError`] when the ledger cannot answer. The check point then denies the
    /// write.
    async fn reserve(&self, reservation: &Reservation) -> Result<Reserved, CapError>;
}

impl<C: WriteCap> WriteCap for &C {
    async fn reserve(&self, reservation: &Reservation) -> Result<Reserved, CapError> {
        (**self).reserve(reservation).await
    }
}

/// The ledgers in memory, for the tests and the local runner: one map of keys to days per
/// repository. One lock holds the read and the write of each reservation.
#[derive(Debug, Default)]
pub struct MemoryCap {
    ledgers: Mutex<BTreeMap<String, BTreeMap<WriteKey, UtcDay>>>,
}

impl MemoryCap {
    /// The writes that the ledger of `repository` counts on `day`.
    #[must_use]
    pub fn count(&self, repository: &Repository, day: UtcDay) -> usize {
        self.ledgers.lock().map_or(0, |ledgers| {
            ledgers.get(&repository.normalized()).map_or(0, |ledger| {
                ledger.values().filter(|kept| **kept == day).count()
            })
        })
    }
}

impl WriteCap for MemoryCap {
    async fn reserve(&self, reservation: &Reservation) -> Result<Reserved, CapError> {
        // A lock poisoned by a panic in another reservation denies the write: the ledger may be
        // half written.
        let mut ledgers = self
            .ledgers
            .lock()
            .map_err(|_| CapError("the ledger in memory is poisoned".into()))?;
        let ledger = ledgers.entry(reservation.repository.clone()).or_default();
        let oldest = reservation.day.oldest_kept();
        ledger.retain(|_, day| *day >= oldest);
        let count = ledger
            .values()
            .filter(|day| **day == reservation.day)
            .count();
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        let reserved = decide(
            ledger.get(&reservation.key).copied(),
            count,
            reservation.limit,
        );
        if matches!(reserved, Reserved::Counted { .. }) {
            ledger.insert(reservation.key.clone(), reservation.day);
        }
        Ok(reserved)
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;
    use alloc::vec::Vec;
    use std::sync::Barrier;

    use krixis_core::id::{CommandId, RunId};
    use krixis_core::units::Timestamp;
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::{MemoryCap, Reservation, Reserved, UtcDay, WriteCap, WriteKey, decide};
    use crate::github::Repository;

    /// 2026-12-03T00:00:00Z, in milliseconds.
    const DAY_START: Timestamp = Timestamp(1_796_256_000_000);
    /// One day, in milliseconds.
    const DAY: u64 = 86_400_000;

    fn managed() -> Repository {
        Repository::parse("mechanema/krixis").expect("valid")
    }

    fn key(command: u64) -> WriteKey {
        WriteKey::new(&RunId::new("krixis-42").expect("valid"), CommandId(command))
    }

    fn reserve(cap: &MemoryCap, now: Timestamp, command: u64, limit: u32) -> Reserved {
        pollster::block_on(cap.reserve(&Reservation::new(&managed(), now, key(command), limit)))
            .expect("the ledger in memory answers")
    }

    #[test]
    fn a_utc_day_is_a_date() {
        assert_eq!(UtcDay::of(DAY_START), UtcDay(20_790));
        assert_eq!(UtcDay::of(Timestamp(DAY_START.0 - 1)), UtcDay(20_789));
        assert_eq!(UtcDay(20_790).to_string(), "2026-12-03");
        assert_eq!(UtcDay(0).to_string(), "1970-01-01");
        assert_eq!(UtcDay(19_782).to_string(), "2024-02-29");
        assert_eq!(UtcDay(11_016).to_string(), "2000-02-29");
        assert_eq!(UtcDay(10_956).to_string(), "1999-12-31");
    }

    #[test]
    fn the_rule_counts_a_new_key_until_the_cap_and_never_a_known_key() {
        assert_eq!(decide(None, 0, 2), Reserved::Counted { count: 1, limit: 2 });
        assert_eq!(decide(None, 1, 2), Reserved::Counted { count: 2, limit: 2 });
        assert_eq!(decide(None, 2, 2), Reserved::Full { count: 2, limit: 2 });
        assert_eq!(decide(None, 0, 0), Reserved::Full { count: 0, limit: 0 });
        assert_eq!(
            decide(Some(UtcDay(3)), 2, 2),
            Reserved::AlreadyCounted { day: UtcDay(3) },
            "a retry passes a full cap: it was counted"
        );
    }

    #[test]
    fn the_cap_stops_at_its_limit_and_starts_again_the_next_utc_day() {
        let cap = MemoryCap::default();
        let late = Timestamp(DAY_START.0 + DAY - 1);

        assert_eq!(
            reserve(&cap, DAY_START, 1, 2),
            Reserved::Counted { count: 1, limit: 2 }
        );
        assert_eq!(
            reserve(&cap, late, 2, 2),
            Reserved::Counted { count: 2, limit: 2 }
        );
        assert_eq!(
            reserve(&cap, late, 3, 2),
            Reserved::Full { count: 2, limit: 2 }
        );
        assert_eq!(
            reserve(&cap, Timestamp(DAY_START.0 + DAY), 3, 2),
            Reserved::Counted { count: 1, limit: 2 },
            "the next UTC day has its own slots"
        );
    }

    #[test]
    fn a_retry_is_counted_once_even_across_midnight() {
        let cap = MemoryCap::default();
        let tomorrow = Timestamp(DAY_START.0 + DAY);

        reserve(&cap, DAY_START, 1, 1);

        assert_eq!(
            reserve(&cap, DAY_START, 1, 1),
            Reserved::AlreadyCounted {
                day: UtcDay::of(DAY_START)
            }
        );
        assert_eq!(
            reserve(&cap, tomorrow, 1, 1),
            Reserved::AlreadyCounted {
                day: UtcDay::of(DAY_START)
            },
            "the retry keeps the slot of its first day"
        );
        assert_eq!(cap.count(&managed(), UtcDay::of(tomorrow)), 0);
        assert_eq!(
            reserve(&cap, tomorrow, 2, 1),
            Reserved::Counted { count: 1, limit: 1 }
        );
    }

    #[test]
    fn each_repository_has_its_own_ledger_whatever_its_case() {
        let cap = MemoryCap::default();
        let other = Repository::parse("mechanema/other").expect("valid");
        let upper = Repository::parse("Mechanema/KRIXIS").expect("valid");

        reserve(&cap, DAY_START, 1, 1);
        let on_other =
            pollster::block_on(cap.reserve(&Reservation::new(&other, DAY_START, key(2), 1)));
        let on_upper =
            pollster::block_on(cap.reserve(&Reservation::new(&upper, DAY_START, key(3), 1)));

        assert_eq!(on_other, Ok(Reserved::Counted { count: 1, limit: 1 }));
        assert_eq!(
            on_upper,
            Ok(Reserved::Full { count: 1, limit: 1 }),
            "another case names the same repository"
        );
    }

    #[test]
    fn old_slots_are_dropped_after_the_retention() {
        let cap = MemoryCap::default();
        reserve(&cap, DAY_START, 1, 5);

        reserve(
            &cap,
            Timestamp(DAY_START.0 + (super::RETENTION_DAYS + 1) * DAY),
            2,
            5,
        );

        assert_eq!(cap.count(&managed(), UtcDay::of(DAY_START)), 0);
    }

    #[test]
    fn two_writes_racing_for_the_last_slot_get_one_slot() {
        // Every round leaves one slot, then as many threads as writes race for it: the lock holds
        // the read of the count and the record of the slot, so exactly one write takes it.
        const RACERS: u64 = 8;
        for round in 0..50 {
            let cap = MemoryCap::default();
            for command in 0..4 {
                reserve(&cap, DAY_START, command, 5);
            }
            let start = Barrier::new(usize::try_from(RACERS).expect("small"));

            let outcomes: Vec<Reserved> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..RACERS)
                    .map(|racer| {
                        let cap = &cap;
                        let start = &start;
                        scope.spawn(move || {
                            start.wait();
                            reserve(cap, DAY_START, 100 + racer, 5)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|handle| handle.join().expect("the racer should not panic"))
                    .collect()
            });

            let counted = outcomes
                .iter()
                .filter(|outcome| matches!(outcome, Reserved::Counted { .. }))
                .count();
            assert_eq!(counted, 1, "round {round}: {outcomes:?}");
            assert_eq!(cap.count(&managed(), UtcDay::of(DAY_START)), 5);
        }
    }

    #[test]
    fn a_reservation_expects_a_count_within_its_own_limit() {
        let reservation = Reservation::new(&managed(), DAY_START, key(1), 3);

        assert!(reservation.expects(&Reserved::Counted { count: 3, limit: 3 }));
        assert!(reservation.expects(&Reserved::Full { count: 3, limit: 3 }));
        assert!(reservation.expects(&Reserved::AlreadyCounted {
            day: UtcDay::of(DAY_START)
        }));
        for unexpected in [
            Reserved::Counted { count: 4, limit: 3 },
            Reserved::Counted { count: 0, limit: 3 },
            Reserved::Counted { count: 1, limit: 9 },
            Reserved::Full { count: 1, limit: 3 },
            Reserved::AlreadyCounted { day: UtcDay(0) },
        ] {
            assert!(!reservation.expects(&unexpected), "{unexpected:?}");
        }
    }

    #[test]
    fn the_wire_form_is_plain_json() {
        let reservation = Reservation::new(
            &Repository::parse("Mechanema/Krixis").expect("valid"),
            DAY_START,
            key(7),
            20,
        );

        assert_eq!(
            serde_json::to_value(&reservation).expect("serializes"),
            json!({"repository": "mechanema/krixis", "day": 20_790, "key": "krixis-42/7",
                   "limit": 20})
        );
        assert_eq!(
            serde_json::from_value::<Reserved>(json!({"outcome": "full", "count": 20,
                                                       "limit": 20}))
            .expect("deserializes"),
            Reserved::Full {
                count: 20,
                limit: 20
            }
        );
        assert!(serde_json::from_value::<Reserved>(json!({"outcome": "maybe"})).is_err());
    }
}
