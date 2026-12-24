//! Read-side reconciliation. Connector supplies independently verified,
//! contiguous ends (already truncated at the first gap). This module only
//! reasons about dependencies and framework counters, never keys or pages.
use super::Counts;
use crate::preparation::model::{Group, Plan};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prefix {
    pub input: u64,
    pub block: u64,
    pub local_end: u64,
    pub candidate_end: u64,
    pub private_from: u64,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub rank: u16,
    pub group: Group,
    /// Global logical positions. A unary checkpoint has no stream extent.
    pub stream_end: Option<u64>,
    pub checkpoints: Vec<u64>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankUse {
    pub rank: u16,
    pub external_consumed: u64,
    pub external_skipped: Option<u64>,
    pub prefill: Option<u64>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ResultCounts {
    pub external_consumed: u64,
    pub external_skipped: Option<u64>,
    pub prefill: Option<u64>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Range,
    Duplicate,
    Target,
    Checkpoint,
    Incomplete,
    Conflict,
    NoCoverage,
}

#[derive(Debug, Serialize)]
pub struct Boundary {
    prefix: Prefix,
    width: usize,
    stream_end: u64,
    end: u64,
    /// None if all state groups are streams.
    common: Option<BTreeSet<u64>>,
}

impl Boundary {
    pub fn end(&self) -> u64 {
        self.end
    }

    pub fn permits(&self, end: u64) -> bool {
        let local = self.prefix.local_end;
        end == local
            || (end > local
                && end <= self.end
                && end.is_multiple_of(self.prefix.block)
                && self
                    .common
                    .as_ref()
                    .is_none_or(|common| common.contains(&end)))
    }

    /// Only applicable to already validated, same-attempt, exact callback
    /// observations. Receipts and visibility are checked by the caller.
    /// This text-only pass assumes all other reused positions are local APC.
    pub fn confirm(&self, rows: &[RankUse]) -> Result<ResultCounts, Reason> {
        if rows.len() != self.width || rows.is_empty() {
            return Err(Reason::Incomplete);
        }
        let mut seen = BTreeSet::new();
        let consumed = rows[0].external_consumed;
        let end = self
            .prefix
            .local_end
            .checked_add(consumed)
            .ok_or(Reason::Range)?;
        if !self.permits(end) {
            return Err(Reason::NoCoverage);
        }
        let mut skipped = None;
        let mut prefill = None;
        for row in rows {
            if usize::from(row.rank) >= self.width || !seen.insert(row.rank) {
                return Err(Reason::Target);
            }
            if consumed != row.external_consumed {
                return Err(Reason::Conflict);
            }
            if let Some(value) = row.external_skipped
                && (value > consumed || skipped.replace(value).is_some_and(|n| n != value))
            {
                return Err(Reason::Conflict);
            }
            if let Some(value) = row.prefill
                && (value > self.prefix.input - self.prefix.local_end
                    || prefill.replace(value).is_some_and(|n| n != value))
            {
                return Err(Reason::Conflict);
            }
        }
        Counts {
            logical_input: self.prefix.input,
            exact_reuse: skipped.map(|v| v + self.prefix.local_end),
            prefill,
            output: 0,
        }
        .check_partition()
        .map_err(|_| Reason::Conflict)?;
        if rows.iter().any(|r| r.external_skipped.is_none()) {
            skipped = None;
        }
        if rows.iter().any(|r| r.prefill.is_none()) {
            prefill = None;
        }
        Ok(ResultCounts {
            external_consumed: consumed,
            external_skipped: skipped,
            prefill,
        })
    }
}

fn validate(prefix: Prefix) -> Result<(), Reason> {
    let Prefix {
        input,
        block,
        local_end,
        candidate_end,
        private_from,
    } = prefix;
    if !(1..=1_048_576).contains(&input)
        || block == 0
        || block > 1_048_576
        || local_end >= input
        || !local_end.is_multiple_of(block)
        || !(local_end..=input).contains(&private_from)
        || !(local_end..=input).contains(&candidate_end)
    {
        return Err(Reason::Range);
    }
    Ok(())
}

/// Confirm explicit zero external use, e.g. a local fallback after a failed
/// transfer. Never fabricates per-group observations or missing counters.
pub fn confirm_local(
    plan: &Plan,
    prefix: Prefix,
    rows: &[RankUse],
) -> Result<ResultCounts, Reason> {
    validate(prefix)?;
    Boundary {
        prefix,
        width: plan.ranks.len(),
        stream_end: prefix.local_end,
        end: prefix.local_end,
        common: None,
    }
    .confirm(rows)
}

pub fn assess(plan: &Plan, prefix: Prefix, states: &[State]) -> Result<Boundary, Reason> {
    validate(prefix)?;
    let Prefix {
        input,
        block,
        local_end,
        candidate_end,
        private_from,
    } = prefix;
    let mut wanted: BTreeSet<_> = plan.targets().collect();
    if wanted.is_empty() || wanted.len() != states.len() {
        return Err(Reason::Incomplete);
    }
    // Leave a forward position and never cross a private rewrite.
    let mut stream_end = (input - 1).min(candidate_end).min(private_from) / block * block;
    let mut common: Option<BTreeSet<u64>> = None;
    let mut entries = 0;
    for row in states {
        if !wanted.remove(&(row.rank, row.group)) {
            return Err(Reason::Target);
        }
        if row.group.checkpoint() {
            // Bound the entire set, including malformed/unused suffixes.
            if row.stream_end.is_some()
                || row.checkpoints.len() > 65_536 - entries
                || row.checkpoints.windows(2).any(|w| w[0] >= w[1])
                || row
                    .checkpoints
                    .iter()
                    .any(|&v| v <= local_end || v > candidate_end || v % block != 0)
            {
                return Err(Reason::Checkpoint);
            }
            entries += row.checkpoints.len();
            if let Some(values) = &mut common {
                values.retain(|v| row.checkpoints.binary_search(v).is_ok());
            } else {
                common = Some(row.checkpoints.iter().copied().collect());
            }
        } else {
            let v = row.stream_end.ok_or(Reason::Range)?;
            if !(local_end..=candidate_end).contains(&v)
                || v % block != 0
                || !row.checkpoints.is_empty()
            {
                return Err(Reason::Range);
            }
            stream_end = stream_end.min(v);
        }
    }
    let end = common.as_ref().map_or(stream_end, |values| {
        values
            .range(..=stream_end)
            .next_back()
            .copied()
            .unwrap_or(local_end)
    });
    Ok(Boundary {
        prefix,
        width: plan.ranks.len(),
        stream_end,
        end,
        common,
    })
}

/// Reasons why a candidate did not reach its requested prefix. These are
/// read-side observations, separate from transfer and actual computation.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct Constraint {
    pub rank: u16,
    pub group: Group,
    pub first_uncovered_block: Option<u64>,
    pub end: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Coverage {
    pub aligned_limit: u64,
    pub stream_end: u64,
    pub end: u64,
    pub constraints: Vec<Constraint>,
}

pub fn explain(
    plan: &Plan,
    prefix: Prefix,
    states: &[State],
) -> Result<(Boundary, Coverage), Reason> {
    let boundary = assess(plan, prefix, states)?;
    let aligned_limit = (prefix.input - 1)
        .min(prefix.candidate_end)
        .min(prefix.private_from)
        / prefix.block
        * prefix.block;
    let stream_end = boundary.stream_end;
    let constraints = states
        .iter()
        .filter_map(|s| {
            let end = if s.group.checkpoint() {
                // A later snapshot does not imply a snapshot at the stream end.
                if stream_end == prefix.local_end
                    || s.checkpoints.binary_search(&stream_end).is_ok()
                {
                    return None;
                }
                s.checkpoints
                    .iter()
                    .rev()
                    .find(|&&v| v < stream_end)
                    .copied()
            } else {
                if s.stream_end.is_some_and(|n| n >= aligned_limit) {
                    return None;
                }
                s.stream_end
            };
            Some(Constraint {
                rank: s.rank,
                group: s.group,
                first_uncovered_block: s.stream_end.map(|v| v / prefix.block),
                end,
            })
        })
        .collect();
    let coverage = Coverage {
        aligned_limit,
        stream_end,
        end: boundary.end(),
        constraints,
    };
    Ok((boundary, coverage))
}

/// Optional, independently observed execution boundaries for one completed
/// text prefill. Never infer the skipped region from input minus total work.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forward {
    pub consumed_end: u64,
    pub skipped_end: u64,
    /// Logical positions actually evaluated, in execution order. Not token IDs.
    pub chunks: Vec<[u64; 2]>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct Evaluated {
    pub first: u64,
    pub end: u64,
    pub chunks: usize,
    /// Positions covered by consumed state but also evaluated in this pass.
    pub overlap: u64,
}

impl Forward {
    pub fn check(&self, prefix: Prefix, observed: RankUse) -> Result<Evaluated, Reason> {
        validate(prefix)?;
        let local = prefix.local_end;
        let limit = prefix
            .private_from
            .min(prefix.candidate_end)
            .min(prefix.input - 1);
        if !(local..=limit).contains(&self.consumed_end)
            || !self.consumed_end.is_multiple_of(prefix.block)
            || !(local..=self.consumed_end).contains(&self.skipped_end)
            || !(1..=2048).contains(&self.chunks.len())
        {
            return Err(Reason::Range);
        }
        let mut cursor = self.skipped_end;
        let mut evaluated = 0;
        let mut overlap = 0;
        for &[start, end] in &self.chunks {
            if start != cursor || start >= end || end > prefix.input {
                return Err(Reason::Range);
            }
            evaluated += end - start;
            overlap += end.min(self.consumed_end).saturating_sub(start);
            cursor = end;
        }
        if cursor != prefix.input {
            return Err(Reason::Incomplete);
        }
        if observed.external_consumed != self.consumed_end - local
            || observed.external_skipped != Some(self.skipped_end - local)
            || observed.prefill != Some(evaluated)
        {
            return Err(Reason::Conflict);
        }
        Ok(Evaluated {
            first: self.skipped_end,
            end: cursor,
            chunks: self.chunks.len(),
            overlap,
        })
    }
}
