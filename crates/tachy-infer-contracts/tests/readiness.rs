use tachy_infer_contracts::{ConsumptionEvidence, ModelReadiness, ReadinessReason};
fn model() -> ModelReadiness {
    ModelReadiness {
        scope: "compute".into(),
        cluster: "c1".into(),
        domain: "kv6".into(),
        instance: "i1".into(),
        deployment: 9,
        model: "GLM-5.3-Flash".into(),
        revision: "weights-v1".into(),
        layout_fingerprint: "layout-v1".into(),
        precision: "fp16".into(),
        parallel_layout: "tp8".into(),
        source_revision: "infer-v1".into(),
        generation: 4,
        observed_at_ms: 100,
        expires_at_ms: 200,
        required_groups: vec!["kda".into(), "conv".into()],
        registered_groups: vec!["kda".into(), "conv".into()],
        ready: true,
        reasons: vec![],
    }
}
#[test]
fn readiness_requires_groups_generation_and_ttl() {
    let x = model();
    assert!(x.valid_at(4, 199));
    assert!(!x.valid_for("other", "i1", "infer-v1", 4, 150));
    assert!(!x.valid_for("compute", "i1", "old", 4, 150));
    assert!(!x.valid_at(3, 199));
    assert!(!x.valid_at(4, 200));
    let mut y = x.clone();
    y.registered_groups.pop();
    assert!(!y.valid_at(4, 150));
}
#[test]
fn rejected_readiness_keeps_reason_without_fabricating_data() {
    let mut x = model();
    x.reject(ReadinessReason::PrecisionMismatch);
    assert!(!x.ready);
    assert!(x.valid_at(4, 150));
    assert_eq!(x.reasons, vec![ReadinessReason::PrecisionMismatch]);
}
#[test]
fn consumption_evidence_keeps_consumed_and_skipped_distinct() {
    let x = ConsumptionEvidence {
        scope: "compute".into(),
        cluster: "c1".into(),
        domain: "kv6".into(),
        attempt: "a1".into(),
        instance: "i1".into(),
        deployment: 9,
        layout: "layout-v1".into(),
        source_revision: "infer-v1".into(),
        source: "framework_rank_final".into(),
        generation: 4,
        observed_at_ms: 100,
        expires_at_ms: 200,
        rank: 3,
        external_consumed: 24576,
        external_skipped: Some(20480),
        prefill: Some(8192),
    };
    assert!(x.valid_at(4, 150));
    let mut y = x.clone();
    y.external_skipped = Some(24577);
    assert!(!y.valid_at(4, 150));
}
