use ed25519_dalek::{Signer, SigningKey};
use tachy_contract_ref::{ScopeRef, SignedBinding, canonical_digest};
use tachy_infer_contracts::ExecutionContext;
use tachy_infer_contracts::correctness::{
    BoundInferPlan, CorrectnessContract, DeploymentPolicy, Mode, OutputContext, Reject,
    stable_greedy_step,
};

const CONTRACT: &str = include_str!("../../../examples/correctness-contract.v1.json");
const BOUND: &str = include_str!("../../../examples/bound-infer-plan.v1.json");

fn fixtures() -> (
    CorrectnessContract,
    BoundInferPlan,
    ScopeRef<'static>,
    ExecutionContext,
) {
    let scope = ScopeRef {
        tenant_id: "tenant-a",
        project_id: "campus",
        isolation_domain: "campus-retrieval",
        policy_revision: "policy-17",
    };
    (
        serde_json::from_str(CONTRACT).unwrap(),
        serde_json::from_str(BOUND).unwrap(),
        scope,
        ExecutionContext {
            tenant_scope: "tenant-a".into(),
            environment_epoch: "env-1".into(),
            policy_revision: "policy-17".into(),
            layout_fingerprint: "paged-kv-v1".into(),
            device_arch: "reference-cpu".into(),
            supported_backends: vec!["reference".into()],
        },
    )
}

#[test]
fn independent_registry_pins_and_omitted_evidence() {
    let (contract, bound, scope, ctx) = fixtures();
    assert_eq!(
        BoundInferPlan::bind(bound.plan.clone(), &contract, scope).unwrap(),
        bound
    );
    let refs = bound.references(&contract, scope, &ctx).unwrap();
    assert_eq!(
        refs.inference_plan_ref,
        "tachy-infer:infer-plan:demo-plan@v1#sha256=a5c40836f0f5634fca4965a8abf9e8c421796b41abd09dd14b7f5a4c063c2ca3"
    );
    assert_eq!(
        refs.backend_variant_ref,
        "tachy-infer:backend-variant:reference@v1#sha256=6baa42b0e168d6563ebf1f3208dddd656c962a15c58434172a30a7b1b628e5db"
    );
    assert_eq!(
        refs.subject_digest().unwrap(),
        "30c6d4f15eb50ebccac12751be6c685e9e0d39143f48cd31e7a0acf045211e0c"
    );
    for text in [
        CONTRACT.replace("\"Exact\"", "\"exact\""),
        CONTRACT.replacen('{', "{\"mode\":\"Exact\",", 1),
        CONTRACT.replacen('{', "{\"verified\":true,", 1),
    ] {
        assert!(serde_json::from_str::<CorrectnessContract>(&text).is_err());
    }
    for text in [
        BOUND.replace("\"precision\":", "\"unregistered\":1,\"precision\":"),
        BOUND.replace("\"plan_id\":", "\"plan_id\":\"x\",\"plan_id\":"),
        BOUND.replacen('{', "{\"signature_verified\":true,", 1),
    ] {
        assert!(serde_json::from_str::<BoundInferPlan>(&text).is_err());
    }
    for mode in [Mode::Reproducible, Mode::Bounded, Mode::QualityGoverned] {
        assert_eq!(
            (CorrectnessContract {
                mode,
                ..contract.clone()
            })
            .contract_ref(),
            Err(Reject::Unsupported)
        );
    }
    let mut bad = bound.clone();
    bad.plan.data_demand_refs = vec!["demand-legacy".into()];
    assert!(bad.references(&contract, scope, &ctx).is_err());
    let mut bad = bound.clone();
    bad.plan.data_demand_refs.clear();
    assert!(bad.references(&contract, scope, &ctx).is_err());
    let mut bad = bound.clone();
    bad.plan
        .state_contract_refs
        .push(bad.plan.state_contract_refs[0].clone());
    assert!(bad.references(&contract, scope, &ctx).is_err());
    let mut bad = bound.clone();
    bad.plan.numerical_tolerance_ppm = 1;
    assert!(bad.references(&contract, scope, &ctx).is_err());
    let mut mixed = bound.clone();
    let mut wrong = mixed.plan.backend_candidates[0].clone();
    wrong.precision = "fp16".into();
    mixed.plan.backend_candidates.insert(0, wrong);
    let other = mixed.references(&contract, scope, &ctx).unwrap();
    assert_eq!(refs.backend_variant_ref, other.backend_variant_ref);
    assert_ne!(refs.inference_plan_ref, other.inference_plan_ref);
}

#[test]
fn only_the_declared_signed_closure_may_verify_and_publish() {
    let (contract, bound, scope, ctx) = fixtures();
    let refs = bound.references(&contract, scope, &ctx).unwrap();
    let subject = refs.subject_digest().unwrap();
    let signer = SigningKey::from_bytes(&[71; 32]);
    let public = signer.verifying_key().to_bytes();
    let binding = SignedBinding {
        issuer: "tachy-infer",
        audience: "loom",
        scope,
        subject_digest: &subject,
        not_before_ms: 10,
        expires_at_ms: 100,
        revocation_epoch: 1,
    };
    let sig = signer.sign(&binding.signing_bytes().unwrap()).to_bytes();
    let policy = DeploymentPolicy {
        scope,
        context: &ctx,
        allowed: &refs,
        public_key: &public,
        revocation_epoch: 1,
        not_before_ms: 20,
        expires_at_ms: 90,
        now_ms: 20,
    };
    let verified = bound.verify(&contract, &policy, &binding, &sig).unwrap();
    assert_eq!(verified.expires_at_ms(), 90);
    let later = DeploymentPolicy {
        expires_at_ms: 120,
        ..policy
    };
    assert_eq!(
        bound
            .verify(&contract, &later, &binding, &sig)
            .unwrap()
            .expires_at_ms(),
        100
    );
    for bad in [
        DeploymentPolicy {
            now_ms: 19,
            ..policy
        },
        DeploymentPolicy {
            now_ms: 90,
            ..policy
        },
        DeploymentPolicy {
            scope: ScopeRef {
                project_id: "archive",
                ..scope
            },
            ..policy
        },
        DeploymentPolicy {
            scope: ScopeRef {
                isolation_domain: "other",
                ..scope
            },
            ..policy
        },
        DeploymentPolicy {
            revocation_epoch: 2,
            ..policy
        },
    ] {
        assert!(bound.verify(&contract, &bad, &binding, &sig).is_err());
    }
    assert!(
        bound
            .verify(&contract, &policy, &binding, &[0; 64])
            .is_err()
    );
    let source = serde_json::to_value(&contract).unwrap();
    for key in source.as_object().unwrap().keys() {
        let mut changed = source.clone();
        changed.as_object_mut().unwrap().remove(key);
        assert!(
            serde_json::from_value::<CorrectnessContract>(changed).is_err(),
            "{key}"
        );
    }
    let envelope = serde_json::to_value(&bound).unwrap();
    for path in ["", "/plan", "/plan/backend_candidates/0"] {
        for key in envelope.pointer(path).unwrap().as_object().unwrap().keys() {
            let mut changed = envelope.clone();
            changed
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(key);
            assert!(
                serde_json::from_value::<BoundInferPlan>(changed).is_err(),
                "{path}/{key}"
            );
        }
    }
    let positional = serde_json::json!([
        1,
        "exact-demo",
        "Exact",
        "weights-r7",
        "none",
        "input-r2",
        "chat-r3",
        "causal-r3",
        "a".repeat(64),
        "bf16",
        "none",
        "constrained-greedy-r1",
        "vocab-r1",
        "paged-kv-v1",
        "reference-cpu",
        "verified_prefix",
        "target_next_token",
        "target-r7",
        "verification",
        "replay_reference"
    ]);
    assert!(serde_json::from_value::<CorrectnessContract>(positional).is_err());
    let mut positional = envelope.clone();
    positional["plan"]["backend_candidates"][0] = serde_json::json!([
        "reference",
        "abi",
        "r1",
        "bf16",
        "map",
        "ref",
        "engine",
        "cpu",
        "env",
        "source",
        "sig"
    ]);
    assert!(serde_json::from_value::<BoundInferPlan>(positional).is_err());
    let mut legacy = envelope["plan"].clone();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("data_performance_commitment_refs");
    assert!(serde_json::from_value::<tachy_infer_contracts::InferPlan>(legacy).is_ok());
    // Every serialized leaf must be rejected on modification, even when its
    // shape and owner are still valid. This catches forgotten digest fields.
    for (text, is_plan) in [(CONTRACT, false), (BOUND, true)] {
        let original: serde_json::Value = serde_json::from_str(text).unwrap();
        let mut mutations = Vec::new();
        mutate(&original, "", &mut mutations);
        assert!(mutations.len() >= 20);
        for (pointer, changed) in mutations {
            let mut value = original.clone();
            *value.pointer_mut(&pointer).unwrap() = changed;
            let accepted = if is_plan {
                serde_json::from_value::<BoundInferPlan>(value)
                    .is_ok_and(|p| p.verify(&contract, &policy, &binding, &sig).is_ok())
            } else {
                serde_json::from_value::<CorrectnessContract>(value)
                    .is_ok_and(|c| bound.verify(&c, &policy, &binding, &sig).is_ok())
            };
            assert!(!accepted, "accepted changed {pointer}");
        }
    }
    let attempt = "4".repeat(64);
    let output = OutputContext {
        inference_plan_ref: &refs.inference_plan_ref,
        backend_variant_ref: &refs.backend_variant_ref,
        execution_digest: &attempt,
        scope,
        revocation_epoch: 1,
        now_ms: 89,
    };
    let accepted = verified.verify_output(&output, &[7, 8], &[7, 8]).unwrap();
    assert_eq!(accepted.accepted_output_units(), 2);
    assert_eq!(accepted.execution_digest(), attempt);
    assert_eq!(accepted.verified_at_ms(), 89);
    assert!(accepted.belongs_to(&verified));
    // Same references, even the very same signature, but a different
    // deployment check must not recover another instance's output.
    let reissued = bound.verify(&contract, &policy, &binding, &sig).unwrap();
    assert_eq!(reissued.refs(), verified.refs());
    assert!(!accepted.belongs_to(&reissued));
    assert_eq!(
        accepted.verification_digest(),
        canonical_digest(
            "infer/result/v1",
            &[attempt.as_bytes(), accepted.output_digest().as_bytes()]
        )
        .unwrap()
    );
    let next = "5".repeat(64);
    let changed = verified
        .verify_output(
            &OutputContext {
                execution_digest: &next,
                ..output
            },
            &[7, 8],
            &[7, 8],
        )
        .unwrap();
    assert_eq!(accepted.output_digest(), changed.output_digest());
    assert_ne!(
        accepted.verification_digest(),
        changed.verification_digest()
    );
    for bad in [
        OutputContext {
            inference_plan_ref: "other",
            ..output
        },
        OutputContext {
            backend_variant_ref: "other",
            ..output
        },
        OutputContext {
            now_ms: 19,
            ..output
        },
        OutputContext {
            now_ms: 90,
            ..output
        },
        OutputContext {
            revocation_epoch: 2,
            ..output
        },
    ] {
        assert!(verified.verify_output(&bad, &[7, 8], &[7, 8]).is_err());
    }
    for proposed in [&[][..], &[7], &[7, 9], &[7, 8, 9]] {
        assert!(verified.verify_output(&output, &[7, 8], proposed).is_err());
    }
    assert!(verified.verify_output(&output, &[], &[]).is_err());
}

#[test]
fn checked_deployment_retains_the_actual_selection_without_catalog_aliases() {
    let (mut contract, mut bound, scope, ctx) = fixtures();
    let selected = bound.plan.backend_candidates[0].clone();
    let mut incompatible = selected.clone();
    incompatible.precision = "fp16".into();
    bound.plan.backend_candidates.insert(0, incompatible);
    let refs = bound.references(&contract, scope, &ctx).unwrap();
    let subject = refs.subject_digest().unwrap();
    let signer = SigningKey::from_bytes(&[23; 32]);
    let binding = SignedBinding {
        issuer: "tachy-infer",
        audience: "loom",
        scope,
        subject_digest: &subject,
        not_before_ms: 10,
        expires_at_ms: 100,
        revocation_epoch: 3,
    };
    let verified = bound
        .verify(
            &contract,
            &DeploymentPolicy {
                scope,
                context: &ctx,
                allowed: &refs,
                public_key: &signer.verifying_key().to_bytes(),
                revocation_epoch: 3,
                not_before_ms: 12,
                expires_at_ms: 110,
                now_ms: 20,
            },
            &binding,
            &signer.sign(&binding.signing_bytes().unwrap()).to_bytes(),
        )
        .unwrap();
    let model = bound.plan.graph_artifact_id.clone();
    let states = bound.plan.state_contract_refs.clone();
    let demands = bound.plan.data_demand_refs.clone();
    bound.plan.graph_artifact_id.clear();
    bound.plan.state_contract_refs.clear();
    bound.plan.data_demand_refs.clear();
    bound.plan.backend_candidates[1].engine_digest.clear();
    contract.verifier_revision.clear();
    assert_eq!(verified.graph_artifact_id(), model);
    assert_eq!(verified.state_contract_refs(), states);
    assert_eq!(verified.data_demand_refs(), demands);
    assert_eq!(verified.variant(), &selected);
    assert_eq!(verified.contract().verifier_revision, "target-r7");
    assert_eq!(verified.check_scope(scope, 3, 20), Ok(()));
    assert_eq!(verified.check_scope(scope, 3, 99), Ok(()));
    assert_eq!(verified.check_scope(scope, 2, 20), Err(Reject::Scope));
    assert_eq!(verified.check_scope(scope, 3, 19), Err(Reject::Scope));
    assert_eq!(verified.check_scope(scope, 3, 100), Err(Reject::Scope));
    let foreign = ScopeRef {
        project_id: "foreign",
        ..scope
    };
    assert_eq!(verified.check_scope(foreign, 3, 20), Err(Reject::Scope));
    let context = OutputContext {
        inference_plan_ref: &refs.inference_plan_ref,
        backend_variant_ref: &refs.backend_variant_ref,
        execution_digest: &"3".repeat(64),
        scope,
        revocation_epoch: 3,
        now_ms: 20,
    };
    let tokens = vec![777; 65537];
    assert!(matches!(
        verified.verify_output(&context, &tokens, &tokens),
        Err(Reject::Output)
    ));
    let max = &tokens[..65536];
    assert_eq!(
        verified
            .verify_output(&context, max, max)
            .unwrap()
            .accepted_output_units(),
        65536
    );
}

fn mutate(value: &serde_json::Value, pointer: &str, out: &mut Vec<(String, serde_json::Value)>) {
    use serde_json::{Value, json};
    match value {
        Value::Array(arr) if arr.is_empty() => out.push((
            pointer.into(),
            json!([format!(
                "tachy-data:data-performance-commitment:new@v1#sha256={}",
                "9".repeat(64)
            )]),
        )),
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                mutate(v, &format!("{pointer}/{i}"), out)
            }
        }
        Value::Object(obj) => {
            for (key, v) in obj {
                mutate(v, &format!("{pointer}/{key}"), out)
            }
        }
        Value::String(s) => out.push((
            pointer.into(),
            json!(if s.len() == 64 || s.contains("#sha256=") {
                format!("{}7", &s[..s.len() - 1])
            } else {
                format!("{s}-v2")
            }),
        )),
        Value::Number(_) => out.push((pointer.into(), json!(2))),
        _ => panic!("unexpected field {pointer}"),
    }
}

#[test]
fn cosine_nearness_is_not_a_kv_equivalence_proof() {
    let k1 = [100.0_f64, 1.0];
    let k2 = [100.0_f64, -1.0];
    let dot = |a: [f64; 2], b: [f64; 2]| a[0] * b[0] + a[1] * b[1];
    let cosine = dot(k1, k2) / (dot(k1, k1) * dot(k2, k2)).sqrt();
    assert!(cosine > 0.9998);
    let weight = |k| 1.0 / (1.0 + (-dot([0.0, 5.0], k)).exp());
    assert!(weight(k1) > 0.993 && weight(k2) < 0.007);
}

#[test]
fn greedy_diagnostic_is_strict_finite_and_local_to_one_step() {
    assert_eq!(stable_greedy_step(&[8., 10.], 1.), None);
    assert_eq!(stable_greedy_step(&[7., 10.], 1.), Some(1));
    assert_eq!(stable_greedy_step(&[10., 7., 10.], 0.), None);
    assert_eq!(stable_greedy_step(&[-f32::MAX, f32::MAX], f32::MAX), None);
    assert_eq!(stable_greedy_step(&[0., f32::from_bits(1)], 0.), Some(1));
    for value in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        assert_eq!(stable_greedy_step(&[1., 2., value], 0.), None);
        assert_eq!(stable_greedy_step(&[1., 2.], value), None);
    }
    assert_eq!(stable_greedy_step(&[1., 2.], -1.), None);
    assert_eq!(stable_greedy_step(&[1.], 0.), None);
}
