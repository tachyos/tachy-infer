//! Reuse ordinary v1 contract selection for the diagnostic model. The
//! identifiers here describe a local fixture. It has no signing key, no
//! detached signature, and cannot produce a VerifiedPlan.
use super::{LAYOUT, MODEL};
use crate::correctness::{BoundInferPlan, CorrectnessContract, Mode, PlanRefs, Reject};
use crate::{BackendVariant, ExecutionContext, InferPlan};
use tachy_contract_ref::{ScopeRef, canonical_digest};

pub(super) fn references() -> Result<PlanRefs, Reject> {
    let scope = ScopeRef {
        tenant_id: "alpha",
        project_id: "alpha-one",
        isolation_domain: "local",
        policy_revision: "token-cell-v1",
    };
    let context = ExecutionContext {
        tenant_scope: scope.tenant_id.into(),
        environment_epoch: "1".into(),
        policy_revision: scope.policy_revision.into(),
        layout_fingerprint: LAYOUT.into(),
        device_arch: "reference-cpu".into(),
        supported_backends: vec!["host".into()],
    };
    let digest = |source: &[u8]| canonical_digest("infer/fixture/v1", &[MODEL.as_bytes(), source]);
    let contract = CorrectnessContract {
        contract_version: 1,
        contract_id: "odd-sum-exact".into(),
        mode: Mode::Exact,
        model_revision: MODEL.into(),
        adapter_revision: "none".into(),
        input_encoding_revision: "u32-le-v1".into(),
        template_revision: "none".into(),
        state_semantics_revision: "odd-suffix-v1".into(),
        update_law_digest: digest(b"2*i+1")?,
        precision: "u32".into(),
        quantization: "none".into(),
        decoding_policy: "constrained-greedy-r1".into(),
        constraint_revision: "sum-first-60".into(),
        layout_fingerprint: LAYOUT.into(),
        device_arch: context.device_arch.clone(),
        transform: "verified_prefix".into(),
        observable: "target_next_token".into(),
        verifier_revision: "odd-reference-v1".into(),
        publish_after: "verification".into(),
        fallback: "replay_reference".into(),
    };
    let variant = BackendVariant {
        backend: "host".into(),
        runtime_abi: "local-v1".into(),
        provider_revision: "host-v1".into(),
        precision: contract.precision.clone(),
        kernel_mapping_digest: digest(b"host-u32")?,
        reference_decomposition: MODEL.into(),
        engine_digest: digest(b"odd-reference-v1")?,
        device_arch: context.device_arch.clone(),
        environment_epoch: context.environment_epoch.clone(),
        provenance_ref: "local-fixture".into(),
        signature_ref: "unsigned-local".into(),
    };
    let plan = InferPlan {
        plan_id: MODEL.into(),
        graph_artifact_id: MODEL.into(),
        state_contract_refs: vec![format!(
            "tachy-infer:state-contract:odd-suffix@v1#sha256={}",
            digest(b"next/audit/effect/recovery")?
        )],
        data_demand_refs: vec![format!(
            "tachy-data:data-demand:T001@v1#sha256={}",
            "c".repeat(64)
        )],
        data_performance_commitment_refs: vec![],
        required_layout: LAYOUT.into(),
        numerical_tolerance_ppm: 0,
        tenant_scope: scope.tenant_id.into(),
        environment_epoch: context.environment_epoch.clone(),
        policy_revision: scope.policy_revision.into(),
        guard_set_digest: digest(b"3 blocks of 10, 4 ranks")?,
        update_law_digest: contract.update_law_digest.clone(),
        backend_candidates: vec![variant],
        signature_ref: "unsigned-local".into(),
    };
    BoundInferPlan::bind(plan, &contract, scope)?.references(&contract, scope, &context)
}
