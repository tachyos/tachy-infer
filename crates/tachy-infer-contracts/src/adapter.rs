//! Framework adapter capability contracts.
//!
//! Adapters describe and verify evidence at the boundary. They do not embed a
//! framework scheduler and they never treat a cache hit as a Tachy state
//! reference. A future provider process can use these records when it starts
//! a real engine.

use crate::{BackendVariant, ContractError, InferPlan};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameworkBackend {
    Vllm,
    Sglang,
    TensorRtLlm,
    Tgi,
    DeepSpeedFastGen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendFacts {
    pub backend: FrameworkBackend,
    pub runtime_abi: String,
    pub provider_revision: String,
    pub precision: String,
    pub engine_digest: String,
    pub device_arch: String,
    pub environment_epoch: String,
    pub provenance_ref: String,
    pub signature_ref: String,
    pub features: Vec<String>,
}

impl BackendFacts {
    pub fn to_variant(
        &self,
        kernel_mapping_digest: &str,
        reference_decomposition: &str,
    ) -> BackendVariant {
        BackendVariant {
            backend: self.backend.to_string(),
            runtime_abi: self.runtime_abi.clone(),
            provider_revision: self.provider_revision.clone(),
            precision: self.precision.clone(),
            kernel_mapping_digest: kernel_mapping_digest.into(),
            reference_decomposition: reference_decomposition.into(),
            engine_digest: self.engine_digest.clone(),
            device_arch: self.device_arch.clone(),
            environment_epoch: self.environment_epoch.clone(),
            provenance_ref: self.provenance_ref.clone(),
            signature_ref: self.signature_ref.clone(),
        }
    }
}

impl std::fmt::Display for FrameworkBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Vllm => "vllm",
            Self::Sglang => "sglang",
            Self::TensorRtLlm => "tensorrt_llm",
            Self::Tgi => "tgi",
            Self::DeepSpeedFastGen => "deepspeed_fastgen",
        };
        f.write_str(name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterSpec {
    pub backend: FrameworkBackend,
    pub required_features: &'static [&'static str],
    pub supports_cancellation: bool,
    pub supports_structured_output: bool,
    pub performance_status: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterReceipt {
    pub backend: FrameworkBackend,
    pub provider_revision: String,
    pub engine_digest: String,
    pub device_arch: String,
    pub environment_epoch: String,
    pub proven_features: Vec<String>,
    pub performance_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    UnsupportedBackend,
    MissingFeature(String),
    InvalidEvidence(ContractError),
    PlanRejected(ContractError),
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedBackend => f.write_str("unsupported framework backend"),
            Self::MissingFeature(feature) => write!(f, "adapter feature is missing: {feature}"),
            Self::InvalidEvidence(error) => write!(f, "invalid backend evidence: {error}"),
            Self::PlanRejected(error) => write!(f, "infer plan rejected: {error}"),
        }
    }
}

impl std::error::Error for AdapterError {}

pub fn adapter_spec(backend: FrameworkBackend) -> AdapterSpec {
    match backend {
        FrameworkBackend::Vllm => AdapterSpec {
            backend,
            required_features: &["continuous_batching", "paged_kv_v1"],
            supports_cancellation: true,
            supports_structured_output: true,
            performance_status: "baseline_required",
        },
        FrameworkBackend::Sglang => AdapterSpec {
            backend,
            required_features: &["radix_attention", "paged_kv_v1"],
            supports_cancellation: true,
            supports_structured_output: true,
            performance_status: "benchmark_required",
        },
        FrameworkBackend::TensorRtLlm => AdapterSpec {
            backend,
            required_features: &["engine_manifest", "cuda_graphs"],
            supports_cancellation: true,
            supports_structured_output: true,
            performance_status: "engine_specific_evidence_required",
        },
        FrameworkBackend::Tgi => AdapterSpec {
            backend,
            required_features: &["openai_compatible_api"],
            supports_cancellation: true,
            supports_structured_output: false,
            performance_status: "compatibility_only",
        },
        FrameworkBackend::DeepSpeedFastGen => AdapterSpec {
            backend,
            required_features: &["blocked_kv", "dynamic_split_fuse"],
            supports_cancellation: true,
            supports_structured_output: false,
            performance_status: "benchmark_required",
        },
    }
}

pub fn validate_backend(
    plan: &InferPlan,
    facts: &BackendFacts,
) -> Result<AdapterReceipt, AdapterError> {
    let spec = adapter_spec(facts.backend);
    for required in spec.required_features {
        if !facts.features.iter().any(|feature| feature == required) {
            return Err(AdapterError::MissingFeature((*required).into()));
        }
    }
    let variant = facts.to_variant("sha256:kernel-map", "reference-decomposition:v1");
    variant.validate().map_err(AdapterError::InvalidEvidence)?;
    let context = crate::ExecutionContext {
        tenant_scope: plan.tenant_scope.clone(),
        environment_epoch: plan.environment_epoch.clone(),
        policy_revision: plan.policy_revision.clone(),
        layout_fingerprint: plan.required_layout.clone(),
        device_arch: facts.device_arch.clone(),
        supported_backends: vec![facts.backend.to_string()],
    };
    plan.select_backend(&context)
        .map_err(AdapterError::PlanRejected)?;
    Ok(AdapterReceipt {
        backend: facts.backend,
        provider_revision: facts.provider_revision.clone(),
        engine_digest: facts.engine_digest.clone(),
        device_arch: facts.device_arch.clone(),
        environment_epoch: facts.environment_epoch.clone(),
        proven_features: facts.features.clone(),
        performance_status: spec.performance_status.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BackendVariant, InferPlan};

    fn facts(backend: FrameworkBackend) -> BackendFacts {
        let spec = adapter_spec(backend);
        BackendFacts {
            backend,
            runtime_abi: "abi-1".into(),
            provider_revision: "provider-1".into(),
            precision: "bf16".into(),
            engine_digest: "sha256:engine".into(),
            device_arch: "sm_120".into(),
            environment_epoch: "env-1".into(),
            provenance_ref: "prov:1".into(),
            signature_ref: "sig:1".into(),
            features: spec
                .required_features
                .iter()
                .map(|value| (*value).into())
                .collect(),
        }
    }

    fn plan(backend: FrameworkBackend) -> InferPlan {
        let facts = facts(backend);
        InferPlan {
            plan_id: "plan-1".into(),
            graph_artifact_id: "graph-1".into(),
            state_contract_refs: vec!["state-1".into()],
            data_demand_refs: Vec::new(),
            data_performance_commitment_refs: Vec::new(),
            required_layout: "paged-kv-v1".into(),
            numerical_tolerance_ppm: 10,
            tenant_scope: "tenant-a".into(),
            environment_epoch: "env-1".into(),
            policy_revision: "policy-1".into(),
            guard_set_digest: "sha256:guards".into(),
            update_law_digest: "sha256:update".into(),
            backend_candidates: vec![
                facts.to_variant("sha256:kernel-map", "reference-decomposition:v1"),
            ],
            signature_ref: "sig:plan".into(),
        }
    }

    #[test]
    fn all_framework_specs_require_explicit_features() {
        for backend in [
            FrameworkBackend::Vllm,
            FrameworkBackend::Sglang,
            FrameworkBackend::TensorRtLlm,
            FrameworkBackend::Tgi,
            FrameworkBackend::DeepSpeedFastGen,
        ] {
            let mut facts = facts(backend);
            facts.features.clear();
            assert!(matches!(
                validate_backend(&plan(backend), &facts),
                Err(AdapterError::MissingFeature(_))
            ));
        }
    }

    #[test]
    fn adapter_receipt_keeps_engine_and_environment_evidence() {
        let backend = FrameworkBackend::Vllm;
        let receipt = validate_backend(&plan(backend), &facts(backend)).unwrap();
        assert_eq!(receipt.engine_digest, "sha256:engine");
        assert_eq!(receipt.environment_epoch, "env-1");
        assert_eq!(receipt.performance_status, "baseline_required");
    }

    #[test]
    fn missing_required_evidence_is_rejected_before_plan_selection() {
        let mut facts = facts(FrameworkBackend::TensorRtLlm);
        facts.signature_ref.clear();
        assert!(matches!(
            validate_backend(&plan(FrameworkBackend::TensorRtLlm), &facts),
            Err(AdapterError::InvalidEvidence(ContractError::EmptyField(
                "signature_ref"
            )))
        ));
    }

    #[test]
    fn backend_variant_serializes_with_stable_backend_name() {
        let variant: BackendVariant = facts(FrameworkBackend::Sglang).to_variant("k", "r");
        assert_eq!(variant.backend, "sglang");
        assert_eq!(serde_json::to_value(variant).unwrap()["backend"], "sglang");
    }
}
