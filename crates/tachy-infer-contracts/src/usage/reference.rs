//! Host reference execution only. The independent correctness replay below
//! is separate from the work of the measured incremental sequence.
use super::{Attempt, Counts, UsageError};
use crate::{ReferenceExecutor, ReferencePlan};

const PLAN: ReferencePlan = ReferencePlan::SlidingWindow { width: 2 };
const MAX_SEQUENCE: usize = 65_536;

fn advance(executor: &mut ReferenceExecutor, token: u8) -> Result<i64, UsageError> {
    executor
        .append(i64::from(token))
        .map_err(|_| UsageError::ReferenceMismatch)
}

/// An immutable, local snapshot of the width-two executor and its prefix
/// observations. The snapshot is bound to all fields of the attempt.
pub struct ReferenceCache<'a> {
    key: Attempt<'a>,
    prefix: Vec<u8>,
    executor: ReferenceExecutor,
    observations: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceOutput {
    pub tokens: Vec<u8>,
    pub counts: Counts,
}

impl<'a> ReferenceCache<'a> {
    /// Prepare once before the measured pass. Use an empty prefix for a
    /// cold sequence. A retained final score permits a fully warm first step.
    pub fn prepare(key: &Attempt<'a>, prefix: &[u8]) -> Result<Self, UsageError> {
        key.validate()?;
        if key.model != "host-window-sum-2-v1" || key.tokenizer != "u8-v1" {
            return Err(UsageError::UnsupportedReference);
        }
        if prefix.len() > MAX_SEQUENCE {
            return Err(UsageError::ReferenceLength);
        }
        let mut executor = ReferenceExecutor::new(PLAN);
        let mut observations = Vec::with_capacity(prefix.len());
        for &token in prefix {
            observations.push(advance(&mut executor, token)?);
        }
        Ok(Self {
            key: *key,
            prefix: prefix.to_vec(),
            executor,
            observations,
        })
    }

    /// Evaluate only the remaining prompt positions before generating tokens.
    /// A nonempty prompt and its output together are bounded to 65,536 bytes.
    pub fn execute(
        &self,
        key: &Attempt<'_>,
        prompt: &[u8],
        steps: usize,
    ) -> Result<ReferenceOutput, UsageError> {
        if *key != self.key {
            return Err(UsageError::WrongAttempt);
        }
        if prompt.is_empty() || prompt.len() > MAX_SEQUENCE || steps > MAX_SEQUENCE - prompt.len() {
            return Err(UsageError::ReferenceLength);
        }
        if !prompt.starts_with(&self.prefix) {
            return Err(UsageError::WrongPrefix);
        }
        let mut executor = self.executor.clone();
        let mut observed = self.observations.clone();
        let reused = executor.state.position;
        if reused != self.prefix.len() || observed.len() != reused {
            return Err(UsageError::ReferenceMismatch);
        }
        for &token in &prompt[reused..] {
            observed.push(advance(&mut executor, token)?);
        }
        let prefill = executor.state.position - reused;
        let mut tokens = Vec::with_capacity(steps);
        for _ in 0..steps {
            let next = observed
                .last()
                .ok_or(UsageError::ReferenceMismatch)?
                .rem_euclid(256) as u8;
            tokens.push(next);
            observed.push(advance(&mut executor, next)?);
        }

        // Compare every observed score and each selected token with an
        // independent pass from the empty state, including the cache seam.
        let input: Vec<_> = prompt
            .iter()
            .chain(&tokens)
            .map(|&x| i64::from(x))
            .collect();
        let reference = ReferenceExecutor::new(PLAN)
            .full_prefix(&input)
            .map_err(|_| UsageError::ReferenceMismatch)?;
        if reference != observed
            || tokens.iter().enumerate().any(|(i, &token)| {
                i64::from(token) != reference[prompt.len() - 1 + i].rem_euclid(256)
            })
        {
            return Err(UsageError::ReferenceMismatch);
        }
        Ok(ReferenceOutput {
            counts: Counts {
                logical_input: prompt.len() as u64,
                exact_reuse: Some(reused as u64),
                prefill: Some(prefill as u64),
                output: tokens.len() as u64,
            },
            tokens,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupted_snapshot_never_passes_the_independent_reference_check() {
        let key = Attempt {
            cell: "C1",
            group: "G1",
            generation: 1,
            tenant: "alpha",
            project: "alpha-one",
            run: "T001",
            epoch: 1,
            attempt: 1,
            stage: 1,
            revision: 2,
            model: "host-window-sum-2-v1",
            tokenizer: "u8-v1",
            instance: "cell-session",
            ranks: 4,
        };
        let prompt: Vec<_> = (0..45).collect();
        let mut partial = ReferenceCache::prepare(&key, &prompt[..32]).unwrap();
        assert_eq!(partial.executor.state.position, 32);
        // A cold fallback would silently erase this discrepancy.
        partial.executor.state.window.clear();
        assert_eq!(
            partial.execute(&key, &prompt, 3),
            Err(UsageError::ReferenceMismatch)
        );
        let mut full = ReferenceCache::prepare(&key, &prompt).unwrap();
        full.observations[44] += 1;
        assert_eq!(
            full.execute(&key, &prompt, 3),
            Err(UsageError::ReferenceMismatch)
        );
    }
}
