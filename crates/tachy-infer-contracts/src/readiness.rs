//! Versioned model readiness and framework consumption evidence.
//! These are observations only. They never mint an execution or reuse lease.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessReason {
    Unknown,
    Stale,
    NotRegistered,
    MemberUnavailable,
    CountMissing,
    CountIncompatible,
    GenerationMismatch,
    LayoutMismatch,
    PrecisionMismatch,
    StateIncomplete,
    BudgetExceeded,
    WaitingRelease,
    ConsumptionUnobserved,
    ExecutionNotAuthorized,
    LocalFallbackOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelReadiness {
    pub scope: String,
    pub cluster: String,
    pub domain: String,
    pub instance: String,
    pub deployment: u64,
    pub model: String,
    pub revision: String,
    pub layout_fingerprint: String,
    pub precision: String,
    pub parallel_layout: String,
    pub source_revision: String,
    pub generation: u64,
    pub observed_at_ms: u64,
    pub expires_at_ms: u64,
    pub required_groups: Vec<String>,
    pub registered_groups: Vec<String>,
    pub ready: bool,
    #[serde(default)]
    pub reasons: Vec<ReadinessReason>,
}

impl ModelReadiness {
    pub fn valid_at(&self, generation: u64, now_ms: u64) -> bool {
        self.valid_for(
            &self.scope,
            &self.instance,
            &self.source_revision,
            generation,
            now_ms,
        )
    }

    pub fn valid_for(
        &self,
        scope: &str,
        instance: &str,
        source_revision: &str,
        generation: u64,
        now_ms: u64,
    ) -> bool {
        !scope.is_empty()
            && !instance.is_empty()
            && !source_revision.is_empty()
            && self.scope == scope
            && self.instance == instance
            && self.source_revision == source_revision
            && !self.cluster.is_empty()
            && !self.domain.is_empty()
            && self.deployment != 0
            && !self.model.is_empty()
            && !self.revision.is_empty()
            && !self.layout_fingerprint.is_empty()
            && !self.precision.is_empty()
            && !self.parallel_layout.is_empty()
            && self.generation == generation
            && self.observed_at_ms <= now_ms
            && now_ms < self.expires_at_ms
            && self
                .required_groups
                .iter()
                .all(|g| self.registered_groups.contains(g))
            && (self.ready || !self.reasons.is_empty())
    }

    pub fn reject(&mut self, reason: ReadinessReason) {
        self.ready = false;
        if !self.reasons.contains(&reason) {
            self.reasons.push(reason);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsumptionEvidence {
    pub scope: String,
    pub cluster: String,
    pub domain: String,
    pub attempt: String,
    pub instance: String,
    pub deployment: u64,
    pub layout: String,
    pub source_revision: String,
    pub source: String,
    pub generation: u64,
    pub observed_at_ms: u64,
    pub expires_at_ms: u64,
    pub rank: u16,
    pub external_consumed: u64,
    pub external_skipped: Option<u64>,
    pub prefill: Option<u64>,
}

impl ConsumptionEvidence {
    pub fn valid_at(&self, generation: u64, now_ms: u64) -> bool {
        self.valid_for(
            &self.scope,
            &self.attempt,
            &self.source_revision,
            generation,
            now_ms,
        )
    }

    pub fn valid_for(
        &self,
        scope: &str,
        attempt: &str,
        source_revision: &str,
        generation: u64,
        now_ms: u64,
    ) -> bool {
        !scope.is_empty()
            && !attempt.is_empty()
            && !source_revision.is_empty()
            && self.scope == scope
            && self.attempt == attempt
            && self.source_revision == source_revision
            && !self.cluster.is_empty()
            && !self.domain.is_empty()
            && self.deployment != 0
            && !self.instance.is_empty()
            && !self.layout.is_empty()
            && !self.source.is_empty()
            && self.source == "framework_rank_final"
            && self.generation == generation
            && self.observed_at_ms <= now_ms
            && now_ms < self.expires_at_ms
            && self
                .external_skipped
                .is_none_or(|n| n <= self.external_consumed)
    }
}
