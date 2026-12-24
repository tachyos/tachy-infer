use tachy_infer_contracts::preparation::model::{Group, Model, Plan};
use tachy_infer_contracts::usage::consumption::*;

fn input() -> (Plan, Prefix, Vec<State>, Vec<RankUse>) {
    let plan = Model::GlmFlash.proposal(8, 1).unwrap();
    let p = Prefix {
        input: 36864,
        block: 64,
        local_end: 8192,
        candidate_end: 32768,
        private_from: 36864,
    };
    let states = plan
        .targets()
        .map(|(rank, group)| State {
            rank,
            group,
            stream_end: (!group.checkpoint()).then_some(32768),
            checkpoints: if group.checkpoint() {
                vec![16384, 24576, 32768]
            } else {
                vec![]
            },
        })
        .collect();
    let uses = (0..8)
        .map(|rank| RankUse {
            rank,
            external_consumed: 24576,
            external_skipped: Some(24576),
            prefill: Some(4096),
        })
        .collect();
    (plan, p, states, uses)
}
#[test]
fn reconcile_every_rank_not_the_sum_of_logical_tokens() {
    let (plan, p, mut s, mut u) = input();
    let b = assess(&plan, p, &s).unwrap();
    let result = b.confirm(&u).unwrap();
    assert_eq!(result.external_skipped, Some(24576));
    assert_eq!(result.prefill, Some(4096));
    s.iter_mut()
        .find(|o| o.rank == 3 && o.group == Group::SparseIndex)
        .unwrap()
        .stream_end = Some(384 * 64);
    let c = assess(&plan, p, &s).unwrap();
    assert_eq!(c.end(), 24576);
    assert!(c.confirm(&u).is_err());
    s.iter_mut()
        .find(|o| o.rank == 4 && o.group == Group::KdaRecurrent)
        .unwrap()
        .checkpoints = vec![16384, 32768];
    let d = assess(&plan, p, &s).unwrap();
    assert_eq!(d.end(), 16384);
    for row in &mut u {
        row.external_consumed = 8192;
        row.external_skipped = Some(8192);
        row.prefill = Some(20480);
    }
    assert_eq!(d.confirm(&u).unwrap().prefill, Some(20480));
    // A checkpoint must be common, not just min(last_checkpoint).
    s.iter_mut()
        .find(|o| o.rank == 5 && o.group == Group::KdaConvolution)
        .unwrap()
        .checkpoints = vec![24576];
    assert_eq!(assess(&plan, p, &s).unwrap().end(), 8192);
}
#[test]
fn keep_observed_use_apart_from_prefill_work_and_missing_evidence() {
    let (plan, p, s, mut u) = input();
    let b = assess(&plan, p, &s).unwrap();
    assert!(b.confirm(&u[1..]).is_err());
    u[0].external_skipped = None;
    assert_eq!(b.confirm(&u).unwrap().external_skipped, None);
    u[0].rank = 1;
    assert!(b.confirm(&u).is_err());
    u[0].rank = 0;
    u[1].prefill = Some(2);
    assert!(b.confirm(&u).is_err());
    for row in &mut u {
        row.external_skipped = Some(0);
        row.prefill = Some(28672);
    }
    let x = b.confirm(&u).unwrap();
    assert_eq!(x.external_consumed, 24576);
    assert_eq!(x.external_skipped, Some(0));
}
#[test]
fn protect_local_private_tail_and_required_targets() {
    let (plan, mut p, mut s, _) = input();
    p.private_from = 24575;
    assert_eq!(assess(&plan, p, &s).unwrap().end(), 16384);
    p.private_from = 8191;
    assert!(assess(&plan, p, &s).is_err());
    p.private_from = p.input;
    s[0].checkpoints.reverse();
    assert!(assess(&plan, p, &s).is_err());
    s[0].checkpoints.reverse();
    s[0] = s[1].clone();
    assert!(assess(&plan, p, &s).is_err());
    s.clear();
    assert!(assess(&plan, p, &s).is_err());
    p.block = 0;
    assert!(assess(&plan, p, &s).is_err());
}

#[test]
fn local_fallback_is_an_observation_even_when_a_binding_changed() {
    let (plan, mut p, _, mut u) = input();
    assert!(confirm_local(&plan, p, &u).is_err());
    for row in &mut u {
        row.external_consumed = 0;
        row.external_skipped = Some(0);
        row.prefill = Some(28672);
    }
    assert_eq!(confirm_local(&plan, p, &u).unwrap().prefill, Some(28672));
    u[4].external_skipped = None;
    assert_eq!(confirm_local(&plan, p, &u).unwrap().external_skipped, None);
    p.private_from = 8000;
    assert!(confirm_local(&plan, p, &u).is_err());
}

#[test]
fn explain_first_gap_and_missing_snapshot_independently() {
    let (plan, mut prefix, mut states, _) = input();
    let (_, v) = explain(&plan, prefix, &states).unwrap();
    assert!(v.constraints.is_empty());
    states
        .iter_mut()
        .find(|o| o.rank == 3 && o.group == Group::SparseIndex)
        .unwrap()
        .stream_end = Some(24576);
    states
        .iter_mut()
        .find(|o| o.rank == 5 && o.group == Group::KdaConvolution)
        .unwrap()
        .checkpoints = vec![16384, 32768];
    let (b, v) = explain(&plan, prefix, &states).unwrap();
    assert_eq!(
        (v.aligned_limit, v.stream_end, v.end),
        (32768, 24576, 16384)
    );
    assert_eq!(
        v.constraints,
        [
            Constraint {
                rank: 3,
                group: Group::SparseIndex,
                first_uncovered_block: Some(384),
                end: Some(24576)
            },
            Constraint {
                rank: 5,
                group: Group::KdaConvolution,
                first_uncovered_block: None,
                end: Some(16384)
            }
        ]
    );
    assert!(!b.permits(24576));
    prefix.private_from = 16385;
    let (_, v) = explain(&plan, prefix, &states).unwrap();
    assert_eq!(v.end, 16384);
    assert!(v.constraints.is_empty());
}
