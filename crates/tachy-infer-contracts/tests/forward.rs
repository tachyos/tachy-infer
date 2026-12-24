use tachy_infer_contracts::usage::consumption::{Evaluated, Forward, Prefix, RankUse, Reason};

const INPUT: Prefix = Prefix {
    input: 36864,
    block: 64,
    local_end: 8192,
    candidate_end: 32768,
    private_from: 36864,
};
const ROW: RankUse = RankUse {
    rank: 3,
    external_consumed: 24576,
    external_skipped: Some(20480),
    prefill: Some(8192),
};

fn pass() -> Forward {
    Forward {
        consumed_end: 32768,
        skipped_end: 28672,
        chunks: vec![[28672, 30720], [30720, 32768], [32768, 36864]],
    }
}

#[test]
fn independent_skip_and_work_with_recomputation() {
    assert_eq!(
        pass().check(INPUT, ROW),
        Ok(Evaluated {
            first: 28672,
            end: 36864,
            chunks: 3,
            overlap: 4096
        })
    );
    for row in [
        RankUse {
            external_skipped: None,
            ..ROW
        },
        RankUse {
            prefill: None,
            ..ROW
        },
        RankUse {
            external_skipped: Some(24576),
            prefill: Some(4096),
            ..ROW
        },
        RankUse {
            external_consumed: 20480,
            ..ROW
        },
    ] {
        assert_eq!(pass().check(INPUT, row), Err(Reason::Conflict));
    }
}

#[test]
fn no_gap_overlap_reorder_or_protected_position() {
    for chunks in [
        vec![],
        vec![[28672, 28672], [28672, 36864]],
        vec![[28673, 36864]],
        vec![[28672, 30000], [29999, 36864]],
        vec![[28672, 30000], [30001, 36864]],
        vec![[30000, 36864], [28672, 30000]],
        vec![[28672, 36863]],
        vec![[28672, u64::MAX]],
        vec![[0, 1]; 2049],
    ] {
        assert!(Forward { chunks, ..pass() }.check(INPUT, ROW).is_err());
    }
    for prefix in [
        Prefix { block: 0, ..INPUT },
        Prefix {
            private_from: 32000,
            ..INPUT
        },
        Prefix { input: 0, ..INPUT },
        Prefix {
            candidate_end: 32767,
            ..INPUT
        },
    ] {
        assert_eq!(pass().check(prefix, ROW), Err(Reason::Range));
    }
}

#[test]
fn per_position_oracle_for_all_skip_and_consumption_cuts() {
    for used in (4..20).step_by(2) {
        for skipped in 4..=used {
            for split in skipped + 1..=20 {
                let chunks = if split == 20 {
                    vec![[skipped, 20]]
                } else {
                    vec![[skipped, split], [split, 20]]
                };
                let f = Forward {
                    consumed_end: used,
                    skipped_end: skipped,
                    chunks,
                };
                let p = Prefix {
                    input: 20,
                    block: 2,
                    local_end: 4,
                    candidate_end: 20,
                    private_from: 20,
                };
                let actual = |i: u64| f.chunks.iter().any(|[a, b]| (*a..*b).contains(&i));
                let row = RankUse {
                    rank: 0,
                    external_consumed: used - 4,
                    external_skipped: Some(skipped - 4),
                    prefill: Some((4..20).filter(|&i| actual(i)).count() as u64),
                };
                let view = f.check(p, row).unwrap();
                assert_eq!(
                    view.overlap,
                    (4..used).filter(|&i| actual(i)).count() as u64
                );
            }
        }
    }
}
