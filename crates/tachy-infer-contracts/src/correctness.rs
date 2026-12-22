//! CT0 deploy-time proof. Only an explicitly registered exact, greedy profile
//! is implemented. No compilation, signature verification or vector lookup
//! belongs on the token path.
use crate::{BackendVariant, ExecutionContext, InferPlan};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Arc;
use tachy_contract_ref::{
    BindingError, ContractRef, ScopeRef, SignedBinding, canonical_digest, is_sha256,
    valid_identifier,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reject {
    Invalid,
    Unsupported,
    Plan,
    Variant,
    Scope,
    Signature(BindingError),
    Output,
}

impl From<BindingError> for Reject {
    fn from(error: BindingError) -> Self {
        Self::Signature(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Exact,
    Reproducible,
    Bounded,
    QualityGoverned,
}

/// Wire format v1. All revisions are opaque, immutable registry identifiers.
/// Explicit values such as "none" distinguish no adapter from missing evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct CorrectnessContract {
    pub contract_version: u32,
    pub contract_id: String,
    pub mode: Mode,
    pub model_revision: String,
    pub adapter_revision: String,
    pub input_encoding_revision: String,
    pub template_revision: String,
    pub state_semantics_revision: String,
    pub update_law_digest: String,
    pub precision: String,
    pub quantization: String,
    pub decoding_policy: String,
    pub constraint_revision: String,
    pub layout_fingerprint: String,
    pub device_arch: String,
    pub transform: String,
    pub observable: String,
    pub verifier_revision: String,
    pub publish_after: String,
    pub fallback: String,
}

impl Serialize for CorrectnessContract {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for CorrectnessContract {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        struct ContractMap;
        impl<'de> serde::de::Visitor<'de> for ContractMap {
            type Value = CorrectnessContract;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a named correctness contract")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                access: A,
            ) -> Result<Self::Value, A::Error> {
                CorrectnessContract::deserialize(serde::de::value::MapAccessDeserializer::new(
                    access,
                ))
            }
        }
        decoder.deserialize_map(ContractMap)
    }
}

fn field(value: &str) -> bool {
    valid_identifier(value)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
}

fn hash(purpose: &str, fields: &[&str]) -> Result<String, Reject> {
    let bytes: Vec<_> = fields.iter().map(|s| s.as_bytes()).collect();
    canonical_digest(purpose, &bytes).map_err(|_| Reject::Invalid)
}

fn reference(kind: &str, id: &str, digest: &str) -> Result<String, Reject> {
    if !field(id) {
        return Err(Reject::Invalid);
    }
    let value = format!("tachy-infer:{kind}:{id}@v1#sha256={digest}");
    ContractRef::parse_versioned(&value, "tachy-infer", kind, "v1").map_err(|_| Reject::Invalid)?;
    Ok(value)
}

impl CorrectnessContract {
    /// Validated *description*, never a deployment capability.
    pub fn contract_ref(&self) -> Result<String, Reject> {
        if self.contract_version != 1
            || self.mode != Mode::Exact
            || self.decoding_policy != "constrained-greedy-r1"
            || self.transform != "verified_prefix"
            || self.observable != "target_next_token"
            || self.publish_after != "verification"
            || !matches!(self.fallback.as_str(), "reject" | "replay_reference")
        {
            return Err(Reject::Unsupported);
        }
        let fields: &[&str] = &[
            "1",
            &self.contract_id,
            "Exact",
            &self.model_revision,
            &self.adapter_revision,
            &self.input_encoding_revision,
            &self.template_revision,
            &self.state_semantics_revision,
            &self.update_law_digest,
            &self.precision,
            &self.quantization,
            &self.decoding_policy,
            &self.constraint_revision,
            &self.layout_fingerprint,
            &self.device_arch,
            &self.transform,
            &self.observable,
            &self.verifier_revision,
            &self.publish_after,
            &self.fallback,
        ];
        if !is_sha256(&self.update_law_digest) || !fields.iter().all(|v| field(v)) {
            return Err(Reject::Invalid);
        }
        reference(
            "correctness-contract",
            &self.contract_id,
            &hash("infer/correctness/v1", fields)?,
        )
    }
}

impl BackendVariant {
    pub fn variant_ref(&self) -> Result<String, Reject> {
        let fields: &[&str] = &[
            &self.backend,
            &self.runtime_abi,
            &self.provider_revision,
            &self.precision,
            &self.kernel_mapping_digest,
            &self.reference_decomposition,
            &self.engine_digest,
            &self.device_arch,
            &self.environment_epoch,
            &self.provenance_ref,
            &self.signature_ref,
        ];
        if !is_sha256(&self.kernel_mapping_digest)
            || !is_sha256(&self.engine_digest)
            || !fields.iter().all(|f| valid_identifier(f))
        {
            return Err(Reject::Variant);
        }
        reference(
            "backend-variant",
            &self.backend,
            &hash("infer/variant/v1", fields)?,
        )
    }
}

// Explicit count handles an absent optional list without an empty field.
// Order is significant even for fallback candidates.
fn list(purpose: &str, refs: &[String]) -> Result<String, Reject> {
    if refs.len() > 128 {
        return Err(Reject::Invalid);
    }
    let mut distinct = BTreeSet::new();
    if !refs.iter().all(|r| {
        r.len() <= 1024
            && !r.chars().any(|c| c.is_whitespace() || c.is_control())
            && distinct.insert(r)
    }) {
        return Err(Reject::Invalid);
    }
    let count = refs.len().to_string();
    let mut fields = vec![count.as_str()];
    fields.extend(refs.iter().map(String::as_str));
    hash(purpose, &fields)
}

/// Deployable representation of InferPlan, distinct from legacy catalog input.
/// The envelope is not serialized from a pre-parsed JSON Value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Named<BoundFields>")]
pub struct BoundInferPlan {
    pub plan: InferPlan,
    pub correctness_contract_ref: String,
    pub scope_digest: String,
}

// Serde's default struct decoder can also accept positional arrays.
// The v1 signed envelope requires named fields at *every* object boundary,
// including the otherwise optional lists in the legacy catalog type.
struct Named<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Named<T> {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        struct Map<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Map<T> {
            type Value = Named<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a named v1 object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                access: A,
            ) -> Result<Self::Value, A::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(access)).map(Named)
            }
        }
        decoder.deserialize_map(Map(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoundFields {
    plan: Named<PlanFields>,
    correctness_contract_ref: String,
    scope_digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFields {
    plan_id: String,
    graph_artifact_id: String,
    state_contract_refs: Vec<String>,
    data_demand_refs: Vec<String>,
    data_performance_commitment_refs: Vec<String>,
    required_layout: String,
    numerical_tolerance_ppm: u64,
    tenant_scope: String,
    environment_epoch: String,
    policy_revision: String,
    guard_set_digest: String,
    update_law_digest: String,
    backend_candidates: Vec<Named<BackendVariant>>,
    signature_ref: String,
}

impl From<Named<BoundFields>> for BoundInferPlan {
    fn from(Named(fields): Named<BoundFields>) -> Self {
        let Named(p) = fields.plan;
        Self {
            plan: InferPlan {
                plan_id: p.plan_id,
                graph_artifact_id: p.graph_artifact_id,
                state_contract_refs: p.state_contract_refs,
                data_demand_refs: p.data_demand_refs,
                data_performance_commitment_refs: p.data_performance_commitment_refs,
                required_layout: p.required_layout,
                numerical_tolerance_ppm: p.numerical_tolerance_ppm,
                tenant_scope: p.tenant_scope,
                environment_epoch: p.environment_epoch,
                policy_revision: p.policy_revision,
                guard_set_digest: p.guard_set_digest,
                update_law_digest: p.update_law_digest,
                backend_candidates: p.backend_candidates.into_iter().map(|Named(b)| b).collect(),
                signature_ref: p.signature_ref,
            },
            correctness_contract_ref: fields.correctness_contract_ref,
            scope_digest: fields.scope_digest,
        }
    }
}

/// The two references exposed to the scheduler. Neither is an authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRefs {
    pub inference_plan_ref: String,
    pub backend_variant_ref: String,
}

/// Supplied by the local trust store and Provider registry. Never deserialize
/// expectations or the verification key from the candidate being checked.
pub struct DeploymentPolicy<'a> {
    pub scope: ScopeRef<'a>,
    pub context: &'a ExecutionContext,
    pub allowed: &'a PlanRefs,
    pub public_key: &'a [u8; 32],
    pub revocation_epoch: u64,
    pub not_before_ms: u64,
    pub expires_at_ms: u64,
    pub now_ms: u64,
}

#[derive(Debug)]
pub struct VerifiedPlan {
    refs: PlanRefs,
    deployment_digest: String,
    scope_digest: String,
    contract: CorrectnessContract,
    variant: BackendVariant,
    graph_artifact_id: String,
    state_contract_refs: Vec<String>,
    data_demand_refs: Vec<String>,
    // Process-local identity for this exact grant. Matching plan references
    // alone cannot transplant a result across re-verification or rollback.
    instance: Arc<()>,
    valid_from: u64,
    expires_at: u64,
    epoch: u64,
}

impl BoundInferPlan {
    pub fn bind(
        plan: InferPlan,
        contract: &CorrectnessContract,
        scope: ScopeRef<'_>,
    ) -> Result<Self, Reject> {
        let bound = Self {
            plan,
            correctness_contract_ref: contract.contract_ref()?,
            scope_digest: scope.digest().map_err(|_| Reject::Scope)?,
        };
        bound.plan_ref(contract, scope)?;
        Ok(bound)
    }

    fn plan_ref(
        &self,
        contract: &CorrectnessContract,
        scope: ScopeRef<'_>,
    ) -> Result<String, Reject> {
        let p = &self.plan;
        if self.scope_digest != scope.digest().map_err(|_| Reject::Scope)?
            || p.tenant_scope != scope.tenant_id
            || p.policy_revision != scope.policy_revision
        {
            return Err(Reject::Scope);
        }
        if p.backend_candidates.len() > 32
            || p.state_contract_refs.len() > 128
            || p.data_demand_refs.is_empty()
            || p.data_demand_refs.iter().any(|d| !valid_identifier(d))
            || p.data_demand_refs.len() > 128
            || p.data_performance_commitment_refs.len() > 128
            || p.numerical_tolerance_ppm != 0
            || p.validate().is_err()
            || !is_sha256(&p.guard_set_digest)
            || ![&p.graph_artifact_id, &p.environment_epoch, &p.signature_ref]
                .iter()
                .all(|v| valid_identifier(v))
            || self.correctness_contract_ref != contract.contract_ref()?
            || p.required_layout != contract.layout_fingerprint
            || p.update_law_digest != contract.update_law_digest
        {
            return Err(Reject::Plan);
        }
        for (values, owner, kind) in [
            (&p.state_contract_refs, "tachy-infer", "state-contract"),
            (&p.data_demand_refs, "tachy-data", "data-demand"),
            (
                &p.data_performance_commitment_refs,
                "tachy-data",
                "data-performance-commitment",
            ),
        ] {
            if values
                .iter()
                .any(|r| ContractRef::parse_versioned(r, owner, kind, "v1").is_err())
            {
                return Err(Reject::Plan);
            }
        }
        let variants = p
            .backend_candidates
            .iter()
            .map(BackendVariant::variant_ref)
            .collect::<Result<Vec<_>, _>>()?;
        let digest = hash(
            "infer/plan/v1",
            &[
                &p.plan_id,
                &p.graph_artifact_id,
                &list("infer/states/v1", &p.state_contract_refs)?,
                &list("infer/demands/v1", &p.data_demand_refs)?,
                &list("infer/commitments/v1", &p.data_performance_commitment_refs)?,
                &p.required_layout,
                "0",
                &p.tenant_scope,
                &p.environment_epoch,
                &p.policy_revision,
                &p.guard_set_digest,
                &p.update_law_digest,
                &list("infer/variants/v1", &variants)?,
                &p.signature_ref,
                &self.correctness_contract_ref,
                &self.scope_digest,
            ],
        )?;
        reference("infer-plan", &p.plan_id, &digest)
    }

    /// Issuance/registry path. This alone cannot activate a plan.
    pub fn references(
        &self,
        contract: &CorrectnessContract,
        scope: ScopeRef<'_>,
        context: &ExecutionContext,
    ) -> Result<PlanRefs, Reject> {
        self.selection(contract, scope, context)
            .map(|(refs, _)| refs)
    }

    fn selection(
        &self,
        contract: &CorrectnessContract,
        scope: ScopeRef<'_>,
        context: &ExecutionContext,
    ) -> Result<(PlanRefs, &BackendVariant), Reject> {
        let inference_plan_ref = self.plan_ref(contract, scope)?;
        let selected = self
            .plan
            .select_matching(context, |candidate| {
                candidate.precision == contract.precision
                    && candidate.device_arch == contract.device_arch
            })
            .map_err(|_| Reject::Variant)?;
        let refs = PlanRefs {
            inference_plan_ref,
            backend_variant_ref: selected.variant_ref()?,
        };
        Ok((refs, selected))
    }

    /// Recompute the complete closure and compare both registry pins before
    /// checking its detached signature. No caller-provided verification bit.
    pub fn verify(
        &self,
        contract: &CorrectnessContract,
        policy: &DeploymentPolicy<'_>,
        binding: &SignedBinding<'_>,
        signature: &[u8; 64],
    ) -> Result<VerifiedPlan, Reject> {
        if policy.now_ms < policy.not_before_ms || policy.now_ms >= policy.expires_at_ms {
            return Err(Reject::Scope);
        }
        let (refs, selected) = self.selection(contract, policy.scope, policy.context)?;
        if &refs != policy.allowed {
            return Err(Reject::Plan);
        }
        let subject = refs.subject_digest()?;
        let expected = SignedBinding {
            issuer: "tachy-infer",
            audience: "loom",
            scope: policy.scope,
            subject_digest: &subject,
            not_before_ms: binding.not_before_ms,
            expires_at_ms: binding.expires_at_ms,
            revocation_epoch: policy.revocation_epoch,
        };
        binding.verify(&expected, policy.public_key, signature, policy.now_ms)?;
        Ok(VerifiedPlan {
            refs,
            deployment_digest: subject,
            scope_digest: self.scope_digest.clone(),
            contract: contract.clone(),
            variant: selected.clone(),
            graph_artifact_id: self.plan.graph_artifact_id.clone(),
            state_contract_refs: self.plan.state_contract_refs.clone(),
            data_demand_refs: self.plan.data_demand_refs.clone(),
            instance: Arc::new(()),
            valid_from: policy.now_ms,
            expires_at: binding.expires_at_ms.min(policy.expires_at_ms),
            epoch: policy.revocation_epoch,
        })
    }
}

impl PlanRefs {
    pub fn subject_digest(&self) -> Result<String, Reject> {
        crate::validate_inference_contract_refs(
            &self.inference_plan_ref,
            &self.backend_variant_ref,
        )
        .map_err(|_| Reject::Invalid)?;
        hash(
            "infer/deployment/v1",
            &[&self.inference_plan_ref, &self.backend_variant_ref],
        )
    }
}

/// A successful comparison on the trusted local channel. The receiver
/// independently binds the digest to the sanctioned execution and output.
#[derive(Debug)]
pub struct VerifiedOutput {
    output_digest: String,
    verification_digest: String,
    execution_digest: String,
    verified_at_ms: u64,
    accepted_output_units: u64,
    instance: Arc<()>,
}
impl VerifiedOutput {
    pub fn output_digest(&self) -> &str {
        &self.output_digest
    }
    pub fn verification_digest(&self) -> &str {
        &self.verification_digest
    }
    pub fn execution_digest(&self) -> &str {
        &self.execution_digest
    }
    pub fn verified_at_ms(&self) -> u64 {
        self.verified_at_ms
    }
    /// Count only the nonempty, whole token sequence compared to the target.
    pub fn accepted_output_units(&self) -> u64 {
        self.accepted_output_units
    }
    /// Local provenance check. The consumer must still validate the current
    /// authority, execution attempt, event ordering and publication window.
    pub fn belongs_to(&self, plan: &VerifiedPlan) -> bool {
        Arc::ptr_eq(&self.instance, &plan.instance)
    }
}

/// Snapshot derived from an independently authenticated execution grant.
#[derive(Clone, Copy)]
pub struct OutputContext<'a> {
    pub inference_plan_ref: &'a str,
    pub backend_variant_ref: &'a str,
    pub execution_digest: &'a str,
    pub scope: ScopeRef<'a>,
    pub revocation_epoch: u64,
    pub now_ms: u64,
}

impl VerifiedPlan {
    pub fn refs(&self) -> &PlanRefs {
        &self.refs
    }
    pub fn expires_at_ms(&self) -> u64 {
        self.expires_at
    }
    pub fn contract(&self) -> &CorrectnessContract {
        &self.contract
    }
    pub fn variant(&self) -> &BackendVariant {
        &self.variant
    }
    pub fn graph_artifact_id(&self) -> &str {
        &self.graph_artifact_id
    }
    pub fn state_contract_refs(&self) -> &[String] {
        &self.state_contract_refs
    }
    pub fn data_demand_refs(&self) -> &[String] {
        &self.data_demand_refs
    }

    /// Stage-boundary check against an independently refreshed local grant.
    /// A verified deployment does not grant access to a particular Run.
    pub fn check_scope(
        &self,
        scope: ScopeRef<'_>,
        revocation_epoch: u64,
        now_ms: u64,
    ) -> Result<(), Reject> {
        if self.scope_digest != scope.digest().map_err(|_| Reject::Scope)?
            || revocation_epoch != self.epoch
            || now_ms < self.valid_from
            || now_ms >= self.expires_at
        {
            return Err(Reject::Scope);
        }
        Ok(())
    }

    /// Check at output/chunk boundaries. 'target' must come from the trusted
    /// target-model channel for this exact execution, never the draft source.
    /// Digests bind accepted tokens to this attempt, not a reusable KV key.
    pub fn verify_output(
        &self,
        context: &OutputContext<'_>,
        target: &[u32],
        proposed: &[u32],
    ) -> Result<VerifiedOutput, Reject> {
        let execution_digest = context.execution_digest;
        if self.refs.inference_plan_ref != context.inference_plan_ref
            || self.refs.backend_variant_ref != context.backend_variant_ref
        {
            return Err(Reject::Scope);
        }
        self.check_scope(context.scope, context.revocation_epoch, context.now_ms)?;
        if !is_sha256(execution_digest)
            || proposed.is_empty()
            || proposed.len() > 65536
            || target.len() != proposed.len()
            || target != proposed
        {
            return Err(Reject::Output);
        }
        let bytes: Vec<_> = proposed
            .iter()
            .flat_map(|token| token.to_be_bytes())
            .collect();
        let output_digest = canonical_digest(
            "infer/output/v1",
            &[self.deployment_digest.as_bytes(), &bytes],
        )
        .map_err(|_| Reject::Output)?;
        let verification_digest = canonical_digest(
            "infer/result/v1",
            &[execution_digest.as_bytes(), output_digest.as_bytes()],
        )
        .map_err(|_| Reject::Output)?;
        Ok(VerifiedOutput {
            output_digest,
            verification_digest,
            execution_digest: execution_digest.to_owned(),
            verified_at_ms: context.now_ms,
            accepted_output_units: proposed.len() as u64,
            instance: Arc::clone(&self.instance),
        })
    }
}

/// A diagnostic for one constrained greedy step with a *proven*, uniform,
/// absolute error bound on every logit. This never authorizes publication.
/// No sorting, allocation, sampling or context reuse. Widen f32 inputs before
/// subtraction and doubling. Equality at the threshold is not sufficient.
pub fn stable_greedy_step(logits: &[f32], absolute_error: f32) -> Option<usize> {
    if logits.len() < 2 || !absolute_error.is_finite() || absolute_error < 0.0 {
        return None;
    }
    let mut best = f64::NEG_INFINITY;
    let mut second = best;
    let mut selected = 0;
    for (index, &x) in logits.iter().enumerate() {
        if !x.is_finite() {
            return None;
        }
        let x = f64::from(x);
        if x > best {
            second = best;
            best = x;
            selected = index;
        } else if x > second {
            second = x;
        }
    }
    (best - second > 2.0 * f64::from(absolute_error)).then_some(selected)
}
