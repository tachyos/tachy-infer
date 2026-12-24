use ed25519_dalek::{Signer, SigningKey};
use tachy_contract_ref::{ScopeRef, SignedBinding};
use tachy_infer_contracts::{
    ExecutionContext,
    correctness::{BoundInferPlan, CorrectnessContract, DeploymentPolicy, VerifiedPlan},
    preparation::{
        Consumer, Graph, Item, Origin, Read, Reject, Storage,
        odd_sum::{Fault, Reference, Work, prepare},
    },
};

#[test]
fn every_complete_prefix_matches_the_independently_enumerated_values() {
    let plan = prepare(Fault::None).unwrap();
    let a = plan.analysis();
    assert_eq!(a.model, "host-odd-sum-v1");
    assert_eq!(a.layout, "host-page-v1");
    assert_eq!(
        (a.block_items, a.private_from, a.ranks, a.bytes_per_rank),
        (10, 30, 4, 120)
    );
    tachy_infer_contracts::validate_inference_contract_refs(
        &a.inference_plan_ref,
        &a.backend_variant_ref,
    )
    .unwrap();
    let spans: Vec<_> = a
        .segments
        .iter()
        .map(|s| (s.start..s.end, s.consumers.clone(), s.storage, s.shareable))
        .collect();
    assert_eq!(
        spans,
        [
            (0..30, vec![Consumer::Output], Storage::Handoff, true),
            (30..60, vec![Consumer::Output], Storage::Local, false),
            (60..68, vec![Consumer::Next], Storage::Retain, false),
            (68..72, vec![Consumer::Audit], Storage::Retain, false),
            (72..76, vec![Consumer::Effect], Storage::Retain, false),
            (76..80, vec![Consumer::Recovery], Storage::Retain, false),
            (80..100, vec![], Storage::Omit, false),
        ]
    );
    assert_eq!(
        serde_json::to_value(a).unwrap()["segments"][0]["storage"],
        "handoff"
    );
    let expected = Reference {
        model: "host-odd-sum-v1",
        output: 3600,
        next: vec![121, 123, 125, 127, 129, 131, 133, 135],
        audit: vec![137, 139, 141, 143],
        effect: vec![145, 147, 149, 151],
        recovery: vec![153, 155, 157, 159],
    };
    let input: Vec<u32> = (0..40).map(|i| i + i + 1).collect();
    for (size, executed) in [(0, 80), (10, 70), (20, 60), (30, 50)] {
        let report = plan.verify(&input[..size]).unwrap();
        assert_eq!(report.reference, expected);
        assert_eq!(report.actual, expected);
        assert_eq!(
            report.work,
            Work {
                original: 100,
                omitted: 20,
                reused: size,
                executed,
                overlap_executed: 60,
            }
        );
    }
    for n in [1, 9, 21, 29, 31, 40] {
        assert_eq!(plan.verify(&input[..n]), Err(Reject::Prefix));
    }
}

#[test]
fn sum_alone_would_miss_both_a_swapped_pair_and_missing_future_state() {
    assert_eq!(
        prepare(Fault::DropNext).unwrap_err(),
        Reject::Required(60, Consumer::Next)
    );
    let plan = prepare(Fault::None).unwrap();
    for i in 0..30 {
        let mut input: Vec<u32> = (1..60).step_by(2).collect();
        let mut swapped = input.clone();
        swapped.swap(i, 29 - i);
        assert_eq!(plan.verify(&swapped), Err(Reject::Mismatch(i.min(29 - i))));
        input[i] = u32::MAX;
        assert_eq!(plan.verify(&input), Err(Reject::Mismatch(i)));
    }
}

// A separate, signed example for the generic API. No production key or
// exercise-only deployment bypass is required for this test.
fn deployment() -> (VerifiedPlan, ScopeRef<'static>) {
    let contract: CorrectnessContract = serde_json::from_str(include_str!(
        "../../../examples/correctness-contract.v1.json"
    ))
    .unwrap();
    let bound: BoundInferPlan =
        serde_json::from_str(include_str!("../../../examples/bound-infer-plan.v1.json")).unwrap();
    let scope = ScopeRef {
        tenant_id: "tenant-a",
        project_id: "campus",
        isolation_domain: "campus-retrieval",
        policy_revision: "policy-17",
    };
    let context = ExecutionContext {
        tenant_scope: "tenant-a".into(),
        environment_epoch: "env-1".into(),
        policy_revision: "policy-17".into(),
        layout_fingerprint: "paged-kv-v1".into(),
        device_arch: "reference-cpu".into(),
        supported_backends: vec!["reference".into()],
    };
    let refs = bound.references(&contract, scope, &context).unwrap();
    let signer = SigningKey::from_bytes(&[37; 32]);
    let binding = SignedBinding {
        issuer: "tachy-infer",
        audience: "loom",
        scope,
        subject_digest: &refs.subject_digest().unwrap(),
        not_before_ms: 0,
        expires_at_ms: 90,
        revocation_epoch: 1,
    };
    let signature = signer.sign(&binding.signing_bytes().unwrap()).to_bytes();
    let policy = DeploymentPolicy {
        scope,
        context: &context,
        allowed: &refs,
        public_key: &signer.verifying_key().to_bytes(),
        revocation_epoch: 1,
        not_before_ms: 0,
        expires_at_ms: 90,
        now_ms: 10,
    };
    (
        bound
            .verify(&contract, &policy, &binding, &signature)
            .unwrap(),
        scope,
    )
}

fn roots() -> [Read; 5] {
    [
        Read {
            consumer: Consumer::Output,
            items: 4..5,
        },
        Read {
            consumer: Consumer::Next,
            items: 3..4,
        },
        Read {
            consumer: Consumer::Audit,
            items: 4..5,
        },
        Read {
            consumer: Consumer::Effect,
            items: 2..3,
        },
        Read {
            consumer: Consumer::Recovery,
            items: 3..4,
        },
    ]
}

#[test]
fn all_five_item_dags_match_forward_reachability_including_multiple_consumers() {
    let (plan, scope) = deployment();
    let reads = roots();
    for mask in 0..1024 {
        let mut bit = 0;
        let inputs: [Vec<usize>; 5] = std::array::from_fn(|i| {
            (0..i)
                .filter(|_| {
                    bit += 1;
                    mask & (1 << (bit - 1)) != 0
                })
                .collect()
        });
        let items = inputs.each_ref().map(|list| Item {
            origin: Origin::Private,
            inputs: Some(list),
        });
        let trace = Graph {
            refs: plan.refs(),
            items: &items,
            reads: &reads,
        }
        .analyze(&plan, scope, 1, 20)
        .unwrap();
        for i in 0..5 {
            let mut reachable = [false; 5];
            reachable[i] = true;
            for j in i + 1..5 {
                reachable[j] = inputs[j].iter().any(|&p| reachable[p]);
            }
            let expected: Vec<_> = reads
                .iter()
                .filter(|r| reachable[r.items.start])
                .map(|r| r.consumer)
                .collect();
            let actual = trace
                .segments()
                .iter()
                .find(|s| (s.start..s.end).contains(&i))
                .unwrap();
            assert_eq!(actual.consumers, expected, "graph {mask} item {i}");
            assert_eq!(trace.check_omission(i..i + 1).is_ok(), expected.is_empty());
            // Direct readers are a separate lifetime. 2, 3 and 4 are
            // always live, while 1 can be an unused intermediate.
            let direct = (i + 1..5)
                .filter(|&j| {
                    inputs[j].contains(&i) && (j >= 2 || inputs[2..].iter().any(|v| v.contains(&j)))
                })
                .collect::<Vec<_>>();
            let readers = trace.readers(i).unwrap();
            assert_eq!(readers.first_step, direct.first().copied());
            assert_eq!(readers.last_step, direct.last().copied());
            let sinks: Vec<_> = reads
                .iter()
                .filter(|r| r.items.contains(&i))
                .map(|r| r.consumer)
                .collect();
            assert_eq!(readers.sinks().collect::<Vec<_>>(), sinks);
            let storage = if expected.is_empty() {
                Storage::Omit
            } else if sinks.is_empty() {
                Storage::Local
            } else {
                Storage::Retain
            };
            assert_eq!(actual.storage, storage);
        }
    }
}

#[test]
fn deployment_scope_lease_and_both_references_must_still_match() {
    let (plan, scope) = deployment();
    let items = [Item {
        origin: Origin::Private,
        inputs: Some(&[]),
    }; 5];
    let graph = Graph {
        refs: plan.refs(),
        items: &items,
        reads: &roots(),
    };
    graph.analyze(&plan, scope, 1, 89).unwrap();
    let other = ScopeRef {
        project_id: "other",
        ..scope
    };
    for (s, epoch, ms) in [(other, 1, 10), (scope, 2, 10), (scope, 1, 90)] {
        assert_eq!(graph.analyze(&plan, s, epoch, ms), Err(Reject::Deployment));
    }
    for backend in [false, true] {
        let mut edited = plan.refs().clone();
        if backend {
            edited.backend_variant_ref.push('0');
        } else {
            edited.inference_plan_ref.push('0');
        }
        let bad = Graph {
            refs: &edited,
            ..graph
        };
        assert_eq!(bad.analyze(&plan, scope, 1, 10), Err(Reject::Deployment));
    }
}

#[test]
fn incomplete_or_unknown_reads_and_relabelled_private_work_cannot_disappear() {
    let (plan, scope) = deployment();
    let trace = |items: &[Item<'_>], reads: &[Read]| {
        Graph {
            refs: plan.refs(),
            items,
            reads,
        }
        .analyze(&plan, scope, 1, 10)
    };
    let leaf = Item {
        origin: Origin::Private,
        inputs: Some(&[]),
    };
    let mut items = [leaf; 5];
    let mut reads = Vec::from(roots());
    let valid = trace(&items, &reads).unwrap();
    assert!(valid.check_omission(0..2).is_ok());
    assert_eq!(
        valid.check_omission(1..4),
        Err(Reject::Required(2, Consumer::Effect))
    );
    for bad in [1..1, 0..usize::MAX] {
        assert_eq!(valid.check_omission(bad), Err(Reject::Shape));
    }
    for (i, root) in reads.iter().enumerate() {
        let mut incomplete = Vec::from(roots());
        incomplete.remove(i);
        assert_eq!(
            trace(&items, &incomplete),
            Err(Reject::Missing(root.consumer))
        );
    }
    reads.push(Read {
        consumer: Consumer::Sampling,
        items: 1..2,
    });
    items[1].inputs = Some(&[0]);
    let sample = trace(&items, &reads).unwrap();
    assert_eq!(
        sample.check_omission(0..1),
        Err(Reject::Required(0, Consumer::Sampling))
    );
    items[1].origin = Origin::Original;
    assert_eq!(trace(&items, &reads), Err(Reject::Private(1)));
    items[1] = leaf;
    items[0].inputs = None;
    assert_eq!(trace(&items, &reads), Err(Reject::Unknown(0)));
    for invalid in [&[0][..], &[1], &[usize::MAX]] {
        items[0].inputs = Some(invalid);
        assert_eq!(trace(&items, &reads), Err(Reject::Dependency(0)));
    }
    reads[0].items = 0..usize::MAX;
    assert_eq!(trace(&items, &reads), Err(Reject::Shape));
    let mut many = vec![leaf; 65_536];
    assert_eq!(
        trace(&many, &roots())
            .unwrap()
            .segments()
            .last()
            .unwrap()
            .end,
        many.len()
    );
    for read in &mut reads {
        read.items = 0..many.len();
    }
    assert_eq!(trace(&many, &reads), Err(Reject::Shape));
    many.push(leaf);
    assert_eq!(trace(&many, &roots()), Err(Reject::Shape));
}
