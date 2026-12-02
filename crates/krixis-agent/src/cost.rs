// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The price table that turns the `usage` of a reply into a [`Cost`].
//!
//! `krixis-core` only adds costs and compares them to the budget. The prices come from the
//! configuration: this crate holds none.

use krixis_core::units::Cost;
use serde::{Deserialize, Serialize};

use crate::messages::Usage;

/// The number of tokens that one price of a [`PriceTable`] pays for.
const TOKENS_PER_PRICE: u128 = 1_000_000;

/// The price of one million tokens of each kind of the `usage` object, in the unit of [`Cost`],
/// such as micro-dollars.
///
/// The cost of a reply is the sum, for each kind of token, of its count times its price, divided
/// by one million and rounded up, so that the budget is never charged less than the tokens cost:
///
/// ```text
/// cost = ceil((input_tokens × input
///            + output_tokens × output
///            + ephemeral_5m_input_tokens × cache_write_5m
///            + ephemeral_1h_input_tokens × cache_write_1h
///            + other cache writes × max(cache_write_5m, cache_write_1h)
///            + cache_read_input_tokens × cache_read) / 1 000 000)
/// ```
///
/// The other cache writes are the `cache_creation_input_tokens` that the `cache_creation`
/// breakdown does not split by time to live. A reply that has no breakdown charges every cache
/// write at the higher of the two write prices.
///
/// One table holds one set of prices: the price of a model, at one speed and one service tier. The
/// `speed`, `service_tier` and `server_tool_use` fields of `usage` change no price.
///
/// It has no default: a table of zero prices would make every model call free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PriceTable {
    /// The price of one million input tokens that use no cache.
    pub input: Cost,
    /// The price of one million output tokens, thinking included.
    pub output: Cost,
    /// The price of one million input tokens written to a 5 minute cache entry.
    pub cache_write_5m: Cost,
    /// The price of one million input tokens written to a 1 hour cache entry.
    pub cache_write_1h: Cost,
    /// The price of one million input tokens read from the cache.
    pub cache_read: Cost,
}

impl PriceTable {
    /// The cost of the tokens of `usage`. It saturates at the largest cost instead of overflowing.
    #[must_use]
    pub fn cost(&self, usage: &Usage) -> Cost {
        let split = usage.cache_creation.unwrap_or_default();
        let unsplit = usage
            .cache_creation_input_tokens
            .unwrap_or(0)
            .saturating_sub(
                split
                    .ephemeral_5m_input_tokens
                    .saturating_add(split.ephemeral_1h_input_tokens),
            );
        let priced = [
            (usage.input_tokens, self.input),
            (usage.output_tokens, self.output),
            (split.ephemeral_5m_input_tokens, self.cache_write_5m),
            (split.ephemeral_1h_input_tokens, self.cache_write_1h),
            (unsplit, self.cache_write_5m.max(self.cache_write_1h)),
            (usage.cache_read_input_tokens.unwrap_or(0), self.cache_read),
        ];
        let total = priced
            .into_iter()
            .fold(0_u128, |total, (tokens, Cost(price))| {
                total.saturating_add(u128::from(tokens).saturating_mul(u128::from(price)))
            });
        Cost(u64::try_from(total.div_ceil(TOKENS_PER_PRICE)).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use krixis_core::units::Cost;
    use similar_asserts::assert_eq;

    use super::PriceTable;
    use crate::messages::{CacheCreation, Usage};

    /// Prices in micro-dollars per million tokens, for the tests only.
    const PRICES: PriceTable = PriceTable {
        input: Cost(4_000_000),
        output: Cost(20_000_000),
        cache_write_5m: Cost(5_000_000),
        cache_write_1h: Cost(8_000_000),
        cache_read: Cost(400_000),
    };

    /// No price, for the tests that set one price only.
    const FREE: PriceTable = PriceTable {
        input: Cost::ZERO,
        output: Cost::ZERO,
        cache_write_5m: Cost::ZERO,
        cache_write_1h: Cost::ZERO,
        cache_read: Cost::ZERO,
    };

    #[test]
    fn input_and_output_tokens_are_priced_per_million() {
        let usage = Usage {
            input_tokens: 1_000,
            output_tokens: 500,
            ..Usage::default()
        };

        assert_eq!(PRICES.cost(&usage), Cost(4_000 + 10_000));
    }

    #[test]
    fn cache_writes_follow_their_time_to_live_and_reads_their_own_price() {
        let usage = Usage {
            input_tokens: 0,
            output_tokens: 0,
            cache_creation_input_tokens: Some(3_000),
            cache_read_input_tokens: Some(10_000),
            cache_creation: Some(CacheCreation {
                ephemeral_5m_input_tokens: 1_000,
                ephemeral_1h_input_tokens: 2_000,
            }),
        };

        assert_eq!(PRICES.cost(&usage), Cost(5_000 + 16_000 + 4_000));
    }

    #[test]
    fn cache_writes_without_a_breakdown_pay_the_higher_write_price() {
        let usage = Usage {
            cache_creation_input_tokens: Some(1_000),
            ..Usage::default()
        };

        assert_eq!(PRICES.cost(&usage), Cost(8_000));
    }

    #[test]
    fn a_fraction_of_a_unit_is_rounded_up() {
        let usage = Usage {
            input_tokens: 1,
            ..Usage::default()
        };
        let prices = PriceTable {
            input: Cost(1),
            ..FREE
        };

        assert_eq!(prices.cost(&usage), Cost(1));
        assert_eq!(prices.cost(&Usage::default()), Cost(0));
    }

    #[test]
    fn the_cost_saturates_instead_of_overflowing() {
        let usage = Usage {
            input_tokens: u64::MAX,
            output_tokens: u64::MAX,
            ..Usage::default()
        };
        let prices = PriceTable {
            input: Cost(u64::MAX),
            output: Cost(u64::MAX),
            ..FREE
        };

        assert_eq!(prices.cost(&usage), Cost(u64::MAX));
    }
}
