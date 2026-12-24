//! Accounting for one sequence replicated across ranks. The caller owns
//! execution authority, rank identity and the finality of each observation.
//! These local types neither publish an output nor acknowledge its delivery.
pub mod consumption;
mod reference;

pub use reference::{ReferenceCache, ReferenceOutput};
use serde::Serialize;
use tachy_contract_ref::valid_identifier;

/// The expected execution comes from the caller independently of the rows.
/// An instance identifies the same producer lifetime across all its ranks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Attempt<'a> {
    pub cell: &'a str,
    pub group: &'a str,
    pub generation: u64,
    pub tenant: &'a str,
    pub project: &'a str,
    pub run: &'a str,
    /// Original Loom RunEpoch. Zero identifies a fresh, unmigrated Run.
    pub epoch: u64,
    pub attempt: u64,
    pub stage: u64,
    pub revision: u64,
    pub model: &'a str,
    pub tokenizer: &'a str,
    pub instance: &'a str,
    pub ranks: u16,
}

impl Attempt<'_> {
    fn validate(&self) -> Result<(), UsageError> {
        if self.ranks == 0
            || [self.generation, self.attempt, self.stage, self.revision].contains(&0)
            || ![
                self.cell,
                self.group,
                self.tenant,
                self.project,
                self.run,
                self.model,
                self.tokenizer,
                self.instance,
            ]
            .into_iter()
            .all(valid_identifier)
        {
            return Err(UsageError::InvalidAttempt);
        }
        Ok(())
    }
}

/// Final sequence counts. For a fully metered pass the prefix reused by the
/// model and the positions newly evaluated partition the logical input.
/// The generated output carries no quality, billing or delivery assertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub logical_input: u64,
    pub exact_reuse: Option<u64>,
    pub prefill: Option<u64>,
    pub output: u64,
}

impl Counts {
    fn agree(&mut self, next: Self) -> Result<(), UsageError> {
        if self.logical_input != next.logical_input || self.output != next.output {
            return Err(UsageError::InconsistentCounts);
        }
        for (current, observed) in [
            (&mut self.exact_reuse, next.exact_reuse),
            (&mut self.prefill, next.prefill),
        ] {
            if let Some(n) = observed
                && current.replace(n).is_some_and(|old| old != n)
            {
                return Err(UsageError::InconsistentCounts);
            }
        }
        Ok(())
    }

    fn check_partition(self) -> Result<(), UsageError> {
        if self.exact_reuse.is_some_and(|n| n > self.logical_input)
            || self.prefill.is_some_and(|n| n > self.logical_input)
            || self
                .exact_reuse
                .zip(self.prefill)
                .is_some_and(|(a, b)| a.checked_add(b) != Some(self.logical_input))
        {
            return Err(UsageError::InvalidPartition);
        }
        Ok(())
    }
}

/// One rank's final cumulative observation. Counters for the logical
/// sequence are shared. Byte counts cover only this rank's physical copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RankReceipt<'a> {
    pub attempt: Attempt<'a>,
    pub rank: u16,
    pub counts: Counts,
    pub copied_bytes: u64,
    pub unread_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub counts: Counts,
    pub copied_bytes: u64,
    pub unread_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageError {
    InvalidAttempt,
    WrongAttempt,
    MissingRank,
    UnexpectedRank,
    ConflictingReceipt,
    InconsistentCounts,
    InvalidPartition,
    InvalidBytes,
    Overflow,
    UnsupportedReference,
    ReferenceLength,
    WrongPrefix,
    ReferenceMismatch,
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for UsageError {}

/// Reconcile a complete set of zero-based ranks. An exact final replay
/// is harmless. A missing breakdown remains unknown, including when the
/// value could be guessed from a different rank or from the other field.
pub fn measure(attempt: &Attempt<'_>, rows: &[RankReceipt<'_>]) -> Result<Usage, UsageError> {
    attempt.validate()?;
    let width = usize::from(attempt.ranks);
    if rows.len() < width {
        return Err(UsageError::MissingRank);
    }
    let mut by_rank = vec![None; width];
    for row in rows {
        if row.attempt != *attempt {
            return Err(UsageError::WrongAttempt);
        }
        let slot = by_rank
            .get_mut(usize::from(row.rank))
            .ok_or(UsageError::UnexpectedRank)?;
        if slot.replace(row).is_some_and(|previous| previous != row) {
            return Err(UsageError::ConflictingReceipt);
        }
    }
    let mut counts = rows[0].counts;
    let mut copied_bytes = 0_u64;
    let mut unread_bytes = 0_u64;
    for slot in by_rank {
        let row = slot.ok_or(UsageError::MissingRank)?;
        counts.agree(row.counts)?;
        if row.unread_bytes > row.copied_bytes {
            return Err(UsageError::InvalidBytes);
        }
        copied_bytes = copied_bytes
            .checked_add(row.copied_bytes)
            .ok_or(UsageError::Overflow)?;
        unread_bytes = unread_bytes
            .checked_add(row.unread_bytes)
            .ok_or(UsageError::Overflow)?;
    }
    counts.check_partition()?;
    if rows.iter().any(|r| r.counts.exact_reuse.is_none()) {
        counts.exact_reuse = None;
    }
    if rows.iter().any(|r| r.counts.prefill.is_none()) {
        counts.prefill = None;
    }
    Ok(Usage {
        counts,
        copied_bytes,
        unread_bytes,
    })
}
