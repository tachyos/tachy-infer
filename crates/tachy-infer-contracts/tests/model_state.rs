use Group::*;
use tachy_infer_contracts::preparation::model::*;

fn sample() -> Layout {
    Layout {
        model: Model::Glm,
        tp: 8,
        pp: 4,
        dp: 1,
        ep: 1,
        layer_ends: vec![20, 40, 59, 78],
        weights: Precision::Fp16,
        compute: Precision::Fp16,
        kv: Precision::Fp16,
        backend: Backend::Other,
        revision: "1".repeat(64),
        layout: "2".repeat(64),
        tokenizer: "3".repeat(64),
        plan_ref: format!("tachy-infer:infer-plan:p@v1#sha256={}", "4".repeat(64)),
        backend_ref: format!("tachy-infer:backend-variant:b@v1#sha256={}", "5".repeat(64)),
        page_tokens: 64,
        index_topk: 2048,
        exact: true,
        multimodal: false,
        mtp: false,
    }
}

#[test]
fn full_model_keys_each_rank_by_stage_and_rejects_bf16_for_fp16() {
    let mut l = sample();
    let p = l.plan().unwrap();
    assert_eq!(p.ranks.len(), 32);
    assert_eq!(p.ranks[8].tp, p.ranks[0].tp);
    assert_eq!(p.ranks[8].pp, 1);
    assert_eq!((p.stages[1].start, p.stages[1].end), (20, 40));
    assert_eq!(p.stages[2].groups.len(), 4);
    assert!(l.issues(Some(Precision::Fp16)).is_empty());
    l.backend = Backend::FlashInferSm120V035;
    let problems = l.issues(Some(Precision::Fp16));
    assert!(problems.contains(&Issue::BackendBf16Only));
    assert!(problems.contains(&Issue::BackendKv));
    l.kv = Precision::Fp8DsMla;
    l.compute = Precision::Bf16;
    l.weights = Precision::Bf16;
    assert!(
        l.issues(Some(Precision::Fp16))
            .contains(&Issue::PrecisionMismatch)
    );
    assert!(l.issues(Some(Precision::Bf16)).is_empty());
    l.tp = 24;
    l.pp = 1;
    l.layer_ends = vec![78];
    assert_eq!(l.plan().unwrap_err(), Issue::TpHeads);
}

#[test]
fn exact_state_uses_physical_sources_only_once() {
    let flash = Model::GlmFlash.proposal(8, 1).unwrap();
    let stage = &flash.stages[0];
    assert_eq!(stage.layers(KdaRecurrent).len(), 34);
    assert_eq!(
        stage.layers(Mla),
        &[3, 7, 11, 15, 19, 23, 27, 31, 35, 39, 43]
    );
    assert_eq!(stage.layers(KdaRecurrent), stage.layers(KdaConvolution));
    let deep = Model::DeepSeekFlash.proposal(8, 2).unwrap();
    assert_eq!(deep.stages[0].layers(Csa2Kv), &[2, 8, 14]);
    assert_eq!(deep.stages[1].layers(Csa2Kv), &[20]);
    assert_eq!(deep.stages[1].layers(SparseIndex), &[20, 24, 28, 32, 36]);
    assert_eq!(deep.stages[1].layers(Swa).len(), 20);
    assert_eq!(deep.stages[1].layers(EngramHistory).len(), 0);
    assert_eq!(deep.aliases.len(), 1);
    assert_eq!(deep.aliases[0].owner, 20);
    assert_eq!(deep.aliases[0].consumers, (21..40).collect::<Vec<_>>());
}

#[test]
fn nominal_precision_is_neither_authority_nor_layout_compatibility() {
    let a = sample();
    assert!(a.compatible(&a));
    for b in [
        Layout { dp: 2, ..a.clone() },
        Layout { ep: 2, ..a.clone() },
        Layout {
            layout: "6".repeat(64),
            ..a.clone()
        },
        Layout {
            tokenizer: "a".repeat(64),
            ..a.clone()
        },
        Layout {
            layer_ends: vec![19, 39, 59, 78],
            ..a.clone()
        },
        Layout {
            page_tokens: 32,
            ..a.clone()
        },
        Layout {
            revision: "9".repeat(64),
            ..a.clone()
        },
        Layout {
            kv: Precision::Bf16,
            ..a.clone()
        },
        Layout {
            plan_ref: a.plan_ref.replace("@v1", "@v2"),
            ..a.clone()
        },
        Layout {
            exact: false,
            ..a.clone()
        },
        Layout {
            multimodal: true,
            ..a.clone()
        },
        Layout {
            mtp: true,
            ..a.clone()
        },
    ] {
        assert!(!a.compatible(&b));
    }
    let bad = Layout {
        layer_ends: vec![20, 40, 40, 78],
        ..a.clone()
    };
    assert_eq!(bad.plan().unwrap_err(), Issue::StageMismatch);
    let bad = Layout { ep: 3, ..a };
    assert_eq!(bad.plan().unwrap_err(), Issue::ExpertLayout);
    assert!(!bad.compatible(&bad));
}

#[test]
fn launch_plan_and_actual_runtime_are_independent() {
    use tachy_infer_contracts::preparation::launch::{Difference, Requirements};
    let expected = Requirements {
        deployment: 5,
        valid_until_ms: 100,
        layout: sample(),
    };
    let inspect = |l: &Layout| expected.compare(l, 5, 99, Some(Precision::Fp16));
    assert!(inspect(&sample()).is_empty());
    let mut actual = sample();
    actual.revision = "a".repeat(64);
    assert_eq!(inspect(&actual), [Difference::Revision]);
    actual = sample();
    actual.backend_ref = actual.backend_ref.replace("b@v1", "c@v1");
    actual.layer_ends[0] -= 1;
    actual.page_tokens = 16;
    actual.ep = 2;
    actual.tokenizer = "b".repeat(64);
    assert_eq!(
        inspect(&actual),
        [
            Difference::Tokenizer,
            Difference::Backend,
            Difference::Parallelism,
            Difference::Stages,
            Difference::Page
        ]
    );
    actual = sample();
    actual.kv = Precision::Bf16;
    assert_eq!(
        inspect(&actual),
        [Difference::Precision, Difference::Incompatible]
    );
    assert_eq!(
        expected.compare(&sample(), 6, 100, None),
        [Difference::Expired, Difference::Deployment]
    );
    let mut unsupported = expected;
    unsupported.layout.exact = false;
    assert_eq!(
        unsupported.compare(&unsupported.layout, 5, 99, None),
        [Difference::Incompatible]
    );
}
