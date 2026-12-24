//! Tachy Infer local contracts and a tiny reference incremental executor.
//!
//! This crate is deliberately framework-independent. It validates the semantic
//! boundary before a future torch.export frontend or GPU backend is introduced.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;

pub mod adapter;
pub mod correctness;
pub mod preparation;
pub mod readiness;
pub use readiness::{ConsumptionEvidence, ModelReadiness, ReadinessReason};
pub mod rank_layout;
pub mod usage;

pub fn validate_inference_contract_refs(plan: &str, backend: &str) -> Result<(), ContractError> {
    if tachy_contract_ref::ContractRef::parse_versioned(plan, "tachy-infer", "infer-plan", "v1")
        .is_err()
        || tachy_contract_ref::ContractRef::parse_versioned(
            backend,
            "tachy-infer",
            "backend-variant",
            "v1",
        )
        .is_err()
    {
        return Err(ContractError::MissingBackendEvidence(
            "canonical contract references",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelGraphArtifact {
    pub artifact_id: String,
    pub source_digest: String,
    pub weights_digest: String,
    pub framework_version: String,
    pub graph_digest: String,
    pub compiler_revision: String,
    pub signature_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractError {
    EmptyField(&'static str),
    MissingRecoverability,
    ReplayReasonRequired,
    MissingBackendEvidence(&'static str),
    TenantMismatch,
    EnvironmentMismatch,
    PolicyMismatch,
    LayoutMismatch,
    UnsupportedBackend,
    NoBackendCandidate,
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyField(field) => write!(f, "empty contract field: {field}"),
            Self::MissingRecoverability => write!(f, "state contract has no recovery target"),
            Self::ReplayReasonRequired => write!(f, "replay-only plan requires a replay reason"),
            Self::MissingBackendEvidence(field) => {
                write!(f, "backend variant is missing evidence: {field}")
            }
            Self::TenantMismatch => write!(f, "tenant scope does not match execution context"),
            Self::EnvironmentMismatch => write!(f, "environment epoch does not match"),
            Self::PolicyMismatch => write!(f, "policy revision does not match"),
            Self::LayoutMismatch => write!(f, "required layout does not match state layout"),
            Self::UnsupportedBackend => write!(f, "backend does not support the requested plan"),
            Self::NoBackendCandidate => {
                write!(f, "no backend candidate satisfies hard constraints")
            }
        }
    }
}

impl std::error::Error for ContractError {}

impl ModelGraphArtifact {
    pub fn validate(&self) -> Result<(), ContractError> {
        for (name, value) in [
            ("artifact_id", &self.artifact_id),
            ("source_digest", &self.source_digest),
            ("weights_digest", &self.weights_digest),
            ("framework_version", &self.framework_version),
            ("graph_digest", &self.graph_digest),
            ("compiler_revision", &self.compiler_revision),
            ("signature_ref", &self.signature_ref),
        ] {
            if value.is_empty() {
                return Err(ContractError::EmptyField(name));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofStatus {
    Proven,
    Conservative,
    Generic,
    ReplayOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayReason {
    GuardFailed,
    StateUnavailable,
    LayoutMismatch,
    UnsupportedOperator,
    NumericalToleranceExceeded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncrementalPlan {
    pub plan_id: String,
    pub graph_artifact_id: String,
    pub proof_status: ProofStatus,
    pub replay_reasons: Vec<ReplayReason>,
    pub required_layout: Option<String>,
    pub numerical_tolerance_ppm: u64,
    pub signature_ref: String,
}

impl IncrementalPlan {
    pub fn validate(&self) -> Result<(), ContractError> {
        for (name, value) in [
            ("plan_id", &self.plan_id),
            ("graph_artifact_id", &self.graph_artifact_id),
            ("signature_ref", &self.signature_ref),
        ] {
            if value.is_empty() {
                return Err(ContractError::EmptyField(name));
            }
        }
        if matches!(self.proof_status, ProofStatus::ReplayOnly) && self.replay_reasons.is_empty() {
            return Err(ContractError::ReplayReasonRequired);
        }
        Ok(())
    }

    pub fn requires_replay(
        &self,
        guards_hold: bool,
        state_available: bool,
        layout_matches: bool,
    ) -> bool {
        !guards_hold
            || !state_available
            || !layout_matches
            || matches!(self.proof_status, ProofStatus::ReplayOnly)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateContract {
    pub state_id: String,
    pub producer_key: String,
    pub logical_coordinate_system: String,
    pub retention_rule: String,
    pub recoverability_set: Vec<String>,
    pub sharing_policy: String,
    pub tenant_scope: String,
    pub layout_fingerprint: String,
    pub update_law_digest: String,
}

impl StateContract {
    pub fn validate(&self) -> Result<(), ContractError> {
        for (name, value) in [
            ("state_id", &self.state_id),
            ("producer_key", &self.producer_key),
            ("logical_coordinate_system", &self.logical_coordinate_system),
            ("retention_rule", &self.retention_rule),
            ("sharing_policy", &self.sharing_policy),
            ("tenant_scope", &self.tenant_scope),
            ("layout_fingerprint", &self.layout_fingerprint),
            ("update_law_digest", &self.update_law_digest),
        ] {
            if value.is_empty() {
                return Err(ContractError::EmptyField(name));
            }
        }
        if self.recoverability_set.is_empty() {
            return Err(ContractError::MissingRecoverability);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackendVariant {
    pub backend: String,
    pub runtime_abi: String,
    pub provider_revision: String,
    pub precision: String,
    pub kernel_mapping_digest: String,
    pub reference_decomposition: String,
    pub engine_digest: String,
    pub device_arch: String,
    pub environment_epoch: String,
    pub provenance_ref: String,
    pub signature_ref: String,
}

impl BackendVariant {
    pub fn validate(&self) -> Result<(), ContractError> {
        for (name, value) in [
            ("backend", &self.backend),
            ("runtime_abi", &self.runtime_abi),
            ("provider_revision", &self.provider_revision),
            ("precision", &self.precision),
            ("kernel_mapping_digest", &self.kernel_mapping_digest),
            ("reference_decomposition", &self.reference_decomposition),
            ("engine_digest", &self.engine_digest),
            ("device_arch", &self.device_arch),
            ("environment_epoch", &self.environment_epoch),
            ("provenance_ref", &self.provenance_ref),
            ("signature_ref", &self.signature_ref),
        ] {
            if value.is_empty() {
                return Err(ContractError::EmptyField(name));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InferPlan {
    pub plan_id: String,
    pub graph_artifact_id: String,
    pub state_contract_refs: Vec<String>,
    /// Opaque references owned by the Tachy Data Layer. Infer never creates a
    /// second DataObjectRef or Completion authority.
    #[serde(default)]
    pub data_demand_refs: Vec<String>,
    #[serde(default)]
    pub data_performance_commitment_refs: Vec<String>,
    pub required_layout: String,
    pub numerical_tolerance_ppm: u64,
    pub tenant_scope: String,
    pub environment_epoch: String,
    pub policy_revision: String,
    pub guard_set_digest: String,
    pub update_law_digest: String,
    pub backend_candidates: Vec<BackendVariant>,
    pub signature_ref: String,
}

impl InferPlan {
    pub fn validate(&self) -> Result<(), ContractError> {
        for (name, value) in [
            ("plan_id", &self.plan_id),
            ("graph_artifact_id", &self.graph_artifact_id),
            ("required_layout", &self.required_layout),
            ("tenant_scope", &self.tenant_scope),
            ("environment_epoch", &self.environment_epoch),
            ("policy_revision", &self.policy_revision),
            ("guard_set_digest", &self.guard_set_digest),
            ("update_law_digest", &self.update_law_digest),
            ("signature_ref", &self.signature_ref),
        ] {
            if value.is_empty() {
                return Err(ContractError::EmptyField(name));
            }
        }
        if self.state_contract_refs.is_empty() || self.backend_candidates.is_empty() {
            return Err(ContractError::NoBackendCandidate);
        }
        for backend in &self.backend_candidates {
            backend.validate()?;
        }
        Ok(())
    }

    pub fn select_backend<'a>(
        &'a self,
        context: &ExecutionContext,
    ) -> Result<&'a BackendVariant, ContractError> {
        self.select_matching(context, |_| true)
    }

    fn select_matching<'a>(
        &'a self,
        context: &ExecutionContext,
        admissible: impl Fn(&BackendVariant) -> bool,
    ) -> Result<&'a BackendVariant, ContractError> {
        self.validate()?;
        if self.tenant_scope != context.tenant_scope {
            return Err(ContractError::TenantMismatch);
        }
        if self.environment_epoch != context.environment_epoch {
            return Err(ContractError::EnvironmentMismatch);
        }
        if self.policy_revision != context.policy_revision {
            return Err(ContractError::PolicyMismatch);
        }
        if self.required_layout != context.layout_fingerprint {
            return Err(ContractError::LayoutMismatch);
        }
        self.backend_candidates
            .iter()
            .find(|candidate| {
                context
                    .supported_backends
                    .iter()
                    .any(|backend| backend == &candidate.backend)
                    && context.device_arch == candidate.device_arch
                    && candidate.environment_epoch == context.environment_epoch
                    && admissible(candidate)
            })
            .ok_or(ContractError::NoBackendCandidate)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionContext {
    pub tenant_scope: String,
    pub environment_epoch: String,
    pub policy_revision: String,
    pub layout_fingerprint: String,
    pub device_arch: String,
    pub supported_backends: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayFallback {
    pub plan_id: String,
    pub reason: ReplayReason,
    pub full_prefix_length: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InferError {
    EmptyInput,
    GuardFailed,
    StateUnavailable,
    UnsupportedPlan,
    InvalidContract(ContractError),
    ReplayRequired(ReplayFallback),
}

impl fmt::Display for InferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for InferError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReferencePlan {
    TokenLocal,
    SlidingWindow { width: usize },
    FixedRecurrence,
    PrefixSummary,
    Replay,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceState {
    pub position: usize,
    pub recurrence: i64,
    pub summary: i64,
    pub window: VecDeque<i64>,
}

impl ReferenceState {
    pub fn new() -> Self {
        Self {
            position: 0,
            recurrence: 0,
            summary: 0,
            window: VecDeque::new(),
        }
    }
}

impl Default for ReferenceState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct ReferenceExecutor {
    pub plan: ReferencePlan,
    pub state: ReferenceState,
    pub guards_enabled: bool,
}

impl ReferenceExecutor {
    pub fn new(plan: ReferencePlan) -> Self {
        Self {
            plan,
            state: ReferenceState::new(),
            guards_enabled: true,
        }
    }

    pub fn reset(&mut self) {
        self.state = ReferenceState::new();
    }

    pub fn full_prefix(&self, input: &[i64]) -> Result<Vec<i64>, InferError> {
        if input.is_empty() {
            return Err(InferError::EmptyInput);
        }
        let mut state = ReferenceState::new();
        let mut output = Vec::with_capacity(input.len());
        for &token in input {
            output.push(Self::step_state(&self.plan, &mut state, token)?);
        }
        Ok(output)
    }

    pub fn append(&mut self, token: i64) -> Result<i64, InferError> {
        if !self.guards_enabled {
            return Err(InferError::GuardFailed);
        }
        Self::step_state(&self.plan, &mut self.state, token)
    }

    pub fn append_with_plan(
        &mut self,
        token: i64,
        plan: &IncrementalPlan,
    ) -> Result<i64, InferError> {
        self.append_with_context(token, plan, true, true)
    }

    pub fn append_with_context(
        &mut self,
        token: i64,
        plan: &IncrementalPlan,
        state_available: bool,
        layout_matches: bool,
    ) -> Result<i64, InferError> {
        if let Err(error) = plan.validate() {
            return Err(InferError::InvalidContract(error));
        }
        if plan.requires_replay(self.guards_enabled, state_available, layout_matches) {
            let reason = if !self.guards_enabled {
                ReplayReason::GuardFailed
            } else if !state_available {
                ReplayReason::StateUnavailable
            } else if !layout_matches {
                ReplayReason::LayoutMismatch
            } else {
                plan.replay_reasons
                    .first()
                    .cloned()
                    .unwrap_or(ReplayReason::UnsupportedOperator)
            };
            return Err(InferError::ReplayRequired(ReplayFallback {
                plan_id: plan.plan_id.clone(),
                reason,
                full_prefix_length: self.state.position as u64 + 1,
            }));
        }
        self.append(token)
    }

    fn step_state(
        plan: &ReferencePlan,
        state: &mut ReferenceState,
        token: i64,
    ) -> Result<i64, InferError> {
        let output = match plan {
            ReferencePlan::TokenLocal => token,
            ReferencePlan::SlidingWindow { width } => {
                if *width == 0 {
                    return Err(InferError::UnsupportedPlan);
                }
                state.window.push_back(token);
                while state.window.len() > *width {
                    state.window.pop_front();
                }
                state.window.iter().sum()
            }
            ReferencePlan::FixedRecurrence => {
                state.recurrence = state.recurrence.saturating_add(token);
                state.recurrence
            }
            ReferencePlan::PrefixSummary => {
                state.summary = state.summary.saturating_add(token.saturating_mul(token));
                state.summary
            }
            ReferencePlan::Replay => {
                return Err(InferError::ReplayRequired(ReplayFallback {
                    plan_id: "reference-replay".into(),
                    reason: ReplayReason::UnsupportedOperator,
                    full_prefix_length: state.position as u64 + 1,
                }));
            }
        };
        state.position = state.position.saturating_add(1);
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_local_incremental_matches_full_prefix() {
        let mut executor = ReferenceExecutor::new(ReferencePlan::TokenLocal);
        let input = [2, 4, 8];
        let full = executor.full_prefix(&input).unwrap();
        executor.reset();
        let incremental = input
            .iter()
            .map(|token| executor.append(*token).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(full, incremental);
    }

    #[test]
    fn sliding_window_retains_only_required_history() {
        let mut executor = ReferenceExecutor::new(ReferencePlan::SlidingWindow { width: 2 });
        let input = [1, 2, 4, 8];
        let full = executor.full_prefix(&input).unwrap();
        executor.reset();
        let incremental = input
            .iter()
            .map(|token| executor.append(*token).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(full, incremental);
        assert_eq!(
            executor.state.window.iter().copied().collect::<Vec<_>>(),
            vec![4, 8]
        );
    }

    #[test]
    fn recurrence_and_summary_are_incremental() {
        for plan in [ReferencePlan::FixedRecurrence, ReferencePlan::PrefixSummary] {
            let mut executor = ReferenceExecutor::new(plan);
            let input = [1, 2, 3];
            let full = executor.full_prefix(&input).unwrap();
            executor.reset();
            let incremental = input
                .iter()
                .map(|token| executor.append(*token).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(full, incremental);
        }
    }

    #[test]
    fn replay_plan_never_guesses() {
        let mut executor = ReferenceExecutor::new(ReferencePlan::Replay);
        assert!(matches!(
            executor.append(1),
            Err(InferError::ReplayRequired(_))
        ));
    }

    #[test]
    fn plan_guard_failure_is_explicit() {
        let mut executor = ReferenceExecutor::new(ReferencePlan::TokenLocal);
        executor.guards_enabled = false;
        let plan = IncrementalPlan {
            plan_id: "plan-1".into(),
            graph_artifact_id: "graph-1".into(),
            proof_status: ProofStatus::Proven,
            replay_reasons: vec![ReplayReason::GuardFailed],
            required_layout: None,
            numerical_tolerance_ppm: 10,
            signature_ref: "sig:plan".into(),
        };
        assert!(matches!(
            executor.append_with_plan(1, &plan),
            Err(InferError::ReplayRequired(_))
        ));
    }

    #[test]
    fn state_and_layout_failures_have_distinct_replay_reasons() {
        let mut executor = ReferenceExecutor::new(ReferencePlan::TokenLocal);
        let plan = IncrementalPlan {
            plan_id: "plan-1".into(),
            graph_artifact_id: "graph-1".into(),
            proof_status: ProofStatus::Proven,
            replay_reasons: vec![],
            required_layout: Some("layout-a".into()),
            numerical_tolerance_ppm: 10,
            signature_ref: "sig:plan".into(),
        };
        assert!(matches!(
            executor.append_with_context(1, &plan, false, true),
            Err(InferError::ReplayRequired(ReplayFallback {
                reason: ReplayReason::StateUnavailable,
                ..
            }))
        ));
        assert!(matches!(
            executor.append_with_context(1, &plan, true, false),
            Err(InferError::ReplayRequired(ReplayFallback {
                reason: ReplayReason::LayoutMismatch,
                ..
            }))
        ));
    }

    #[test]
    fn contracts_reject_missing_identity_and_recovery() {
        let artifact = ModelGraphArtifact {
            artifact_id: "".into(),
            source_digest: "source".into(),
            weights_digest: "weights".into(),
            framework_version: "torch".into(),
            graph_digest: "graph".into(),
            compiler_revision: "compiler".into(),
            signature_ref: "sig".into(),
        };
        assert_eq!(
            artifact.validate(),
            Err(ContractError::EmptyField("artifact_id"))
        );
        let state = StateContract {
            state_id: "state".into(),
            producer_key: "producer".into(),
            logical_coordinate_system: "time".into(),
            retention_rule: "window".into(),
            recoverability_set: vec![],
            sharing_policy: "tenant".into(),
            tenant_scope: "tenant-a".into(),
            layout_fingerprint: "layout".into(),
            update_law_digest: "law".into(),
        };
        assert_eq!(state.validate(), Err(ContractError::MissingRecoverability));
    }

    #[test]
    fn invalid_plan_is_rejected_before_replay_reasoning() {
        let mut executor = ReferenceExecutor::new(ReferencePlan::TokenLocal);
        let plan = IncrementalPlan {
            plan_id: String::new(),
            graph_artifact_id: "graph-1".into(),
            proof_status: ProofStatus::Proven,
            replay_reasons: vec![],
            required_layout: None,
            numerical_tolerance_ppm: 10,
            signature_ref: "sig:plan".into(),
        };
        assert!(matches!(
            executor.append_with_plan(1, &plan),
            Err(InferError::InvalidContract(ContractError::EmptyField(
                "plan_id"
            )))
        ));
    }

    fn backend(name: &str) -> BackendVariant {
        BackendVariant {
            backend: name.into(),
            runtime_abi: "warp-abi-v1".into(),
            provider_revision: "provider-v1".into(),
            precision: "bf16".into(),
            kernel_mapping_digest: "sha256:kernel".into(),
            reference_decomposition: "reference:full-prefix".into(),
            engine_digest: "sha256:engine".into(),
            device_arch: "sm_100".into(),
            environment_epoch: "env-1".into(),
            provenance_ref: "provenance:1".into(),
            signature_ref: "sig:backend".into(),
        }
    }

    fn infer_plan() -> InferPlan {
        InferPlan {
            plan_id: "infer-plan-1".into(),
            graph_artifact_id: "graph-1".into(),
            state_contract_refs: vec!["state-1".into()],
            data_demand_refs: Vec::new(),
            data_performance_commitment_refs: Vec::new(),
            required_layout: "paged-kv-v1".into(),
            numerical_tolerance_ppm: 20,
            tenant_scope: "tenant-a".into(),
            environment_epoch: "env-1".into(),
            policy_revision: "policy-1".into(),
            guard_set_digest: "sha256:guards".into(),
            update_law_digest: "sha256:update".into(),
            backend_candidates: vec![backend("vllm")],
            signature_ref: "sig:plan".into(),
        }
    }

    fn context() -> ExecutionContext {
        ExecutionContext {
            tenant_scope: "tenant-a".into(),
            environment_epoch: "env-1".into(),
            policy_revision: "policy-1".into(),
            layout_fingerprint: "paged-kv-v1".into(),
            device_arch: "sm_100".into(),
            supported_backends: vec!["vllm".into()],
        }
    }

    #[test]
    fn infer_plan_selects_only_hard_constraint_compatible_backend() {
        let plan = infer_plan();
        assert_eq!(plan.select_backend(&context()).unwrap().backend, "vllm");
    }

    #[test]
    fn infer_plan_rejects_tenant_layout_and_environment_drift() {
        let plan = infer_plan();
        let mut drift = context();
        drift.tenant_scope = "tenant-b".into();
        assert_eq!(
            plan.select_backend(&drift),
            Err(ContractError::TenantMismatch)
        );
        let mut drift = context();
        drift.layout_fingerprint = "other-layout".into();
        assert_eq!(
            plan.select_backend(&drift),
            Err(ContractError::LayoutMismatch)
        );
        let mut drift = context();
        drift.environment_epoch = "env-2".into();
        assert_eq!(
            plan.select_backend(&drift),
            Err(ContractError::EnvironmentMismatch)
        );
    }

    #[test]
    fn backend_without_provenance_or_signature_is_rejected() {
        let mut candidate = backend("vllm");
        candidate.provenance_ref.clear();
        assert_eq!(
            candidate.validate(),
            Err(ContractError::EmptyField("provenance_ref"))
        );
    }

    #[test]
    fn unsupported_backend_has_explicit_failure() {
        let plan = infer_plan();
        let mut context = context();
        context.supported_backends = vec!["sglang".into()];
        assert_eq!(
            plan.select_backend(&context),
            Err(ContractError::NoBackendCandidate)
        );
    }
}
