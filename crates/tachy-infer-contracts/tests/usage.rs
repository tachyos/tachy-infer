//! One final observation per rank, for a single execution of one sequence.
use tachy_infer_contracts::usage::{
    Attempt, Counts, RankReceipt, ReferenceCache, UsageError, measure,
};

const KEY: Attempt<'static> = Attempt {
    cell: "C1",
    group: "G1",
    generation: 1,
    tenant: "alpha",
    project: "alpha-one",
    run: "T001",
    epoch: 1,
    attempt: 1,
    stage: 1,
    revision: 2,
    model: "host-window-sum-2-v1",
    tokenizer: "u8-v1",
    instance: "host-cell-1",
    ranks: 4,
};

fn receipts() -> Vec<RankReceipt<'static>> {
    (0..4)
        .map(|rank| RankReceipt {
            attempt: KEY,
            rank,
            counts: Counts {
                logical_input: 45,
                exact_reuse: Some(32),
                prefill: Some(13),
                output: 3,
            },
            copied_bytes: 3 * 4096,
            unread_bytes: 0,
        })
        .collect()
}

#[test]
fn one_sequence_four_copies_duplicate_final_and_arbitrary_order() {
    let mut rows = receipts();
    let expected = measure(&KEY, &rows).unwrap();
    assert_eq!(expected.counts, rows[0].counts);
    assert_eq!((expected.copied_bytes, expected.unread_bytes), (49152, 0));
    rows.push(rows[2]);
    rows.reverse();
    assert_eq!(measure(&KEY, &rows), Ok(expected));

    // A ready prefetch may have no model execution at all.
    for row in &mut rows {
        row.counts = Counts {
            logical_input: 0,
            exact_reuse: Some(0),
            prefill: Some(0),
            output: 0,
        };
        row.unread_bytes = row.copied_bytes;
    }
    let unused = measure(&KEY, &rows).unwrap();
    assert_eq!(unused.counts.logical_input, 0);
    assert_eq!((unused.copied_bytes, unused.unread_bytes), (49152, 49152));
    // The last rank never copied its pages on cancellation.
    rows[0].copied_bytes = 0;
    rows[0].unread_bytes = 0;
    assert!(measure(&KEY, &rows).is_err()); // Changed duplicate.
    rows.remove(0);
    rows[0].copied_bytes = 0;
    rows[0].unread_bytes = 0;
    let cancelled = measure(&KEY, &rows).unwrap();
    assert_eq!(
        (cancelled.copied_bytes, cancelled.unread_bytes),
        (36864, 36864)
    );
}

#[test]
fn missing_breakdown_is_never_inferred_from_the_other_fields() {
    let mut rows = receipts();
    for r in &mut rows {
        r.counts.exact_reuse = None;
        r.counts.prefill = None;
    }
    let usage = measure(&KEY, &rows).unwrap();
    assert_eq!(
        serde_json::to_value(usage.counts).unwrap(),
        serde_json::json!({
            "logical_input":45,"exact_reuse":null,"prefill":null,"output":3
        })
    );
    // One rank lacks a field. The report preserves that gap, even when
    // subtraction or a neighboring rank could supply a plausible number.
    let mut rows = receipts();
    rows[0].counts.prefill = None;
    let gap = measure(&KEY, &rows).unwrap();
    assert_eq!(
        (gap.counts.exact_reuse, gap.counts.prefill),
        (Some(32), None)
    );
    rows[1].counts.exact_reuse = None;
    rows[1].counts.prefill = Some(12);
    assert!(measure(&KEY, &rows).is_err());
}

#[test]
fn a_duplicate_cannot_fill_a_hole_or_amend_a_final() {
    let mut rows = receipts();
    assert!(measure(&KEY, &rows[..3]).is_err());
    rows[3] = rows[2];
    assert!(measure(&KEY, &rows).is_err());
    rows[3].rank = 4;
    assert!(measure(&KEY, &rows).is_err());
    let mut rows = receipts();
    rows.push(rows[0]);
    rows[4].counts.prefill = None;
    assert!(measure(&KEY, &rows).is_err());
    rows[4] = rows[0];
    rows[4].copied_bytes -= 1;
    assert!(measure(&KEY, &rows).is_err());
}

#[test]
fn bind_every_rank_to_the_exact_requested_execution() {
    for other in [
        Attempt { cell: "C2", ..KEY },
        Attempt { group: "G2", ..KEY },
        Attempt {
            generation: 2,
            ..KEY
        },
        Attempt {
            tenant: "beta",
            ..KEY
        },
        Attempt {
            project: "alpha-two",
            ..KEY
        },
        Attempt { run: "T002", ..KEY },
        Attempt { epoch: 2, ..KEY },
        Attempt { attempt: 2, ..KEY },
        Attempt { stage: 2, ..KEY },
        Attempt { revision: 1, ..KEY },
        Attempt {
            model: "other",
            ..KEY
        },
        Attempt {
            tokenizer: "other",
            ..KEY
        },
        Attempt {
            instance: "restarted",
            ..KEY
        },
        Attempt { ranks: 3, ..KEY },
    ] {
        let mut rows = receipts();
        rows[1].attempt = other;
        assert!(measure(&KEY, &rows).is_err(), "{other:?}");
        for row in &mut rows {
            row.attempt = other;
        }
        assert!(measure(&KEY, &rows).is_err());
    }
    for invalid in [
        Attempt {
            generation: 0,
            ..KEY
        },
        Attempt { stage: 0, ..KEY },
        Attempt { revision: 0, ..KEY },
        Attempt { attempt: 0, ..KEY },
        Attempt { project: "", ..KEY },
        Attempt {
            instance: " ",
            ..KEY
        },
    ] {
        let mut rows = receipts();
        for row in &mut rows {
            row.attempt = invalid;
        }
        assert!(measure(&invalid, &rows).is_err());
    }
    assert!(measure(&Attempt { ranks: 0, ..KEY }, &[]).is_err());
}

#[test]
fn disagreeing_counts_invalid_subsets_and_overflow_are_rejected() {
    let mut rows = receipts();
    rows[0].counts.output = 4;
    assert!(measure(&KEY, &rows).is_err());
    rows[0].counts = Counts {
        logical_input: 45,
        exact_reuse: Some(0),
        prefill: Some(45),
        output: 3,
    };
    assert!(measure(&KEY, &rows).is_err());
    for (exact_reuse, prefill) in [
        (Some(32), Some(12)),
        (Some(32), Some(14)),
        (None, Some(46)),
        (Some(46), None),
    ] {
        for row in &mut rows {
            row.counts = Counts {
                logical_input: 45,
                exact_reuse,
                prefill,
                output: 3,
            };
        }
        assert!(measure(&KEY, &rows).is_err());
    }
    let mut rows = receipts();
    rows[2].unread_bytes = rows[2].copied_bytes + 1;
    assert!(measure(&KEY, &rows).is_err());
    rows[2].copied_bytes = u64::MAX;
    assert!(measure(&KEY, &rows).is_err());
}

#[test]
fn cold_partial_and_full_snapshots_are_independent_of_host_copy_bytes() {
    let prompt: Vec<u8> = (0..45).collect();
    for (prefix, prefill) in [(0, 45), (32, 13), (45, 0)] {
        let cache = ReferenceCache::prepare(&KEY, &prompt[..prefix]).unwrap();
        let first = cache.execute(&KEY, &prompt, 3).unwrap();
        // Width two: 43+44, 44+87, 87+131.
        assert_eq!(first.tokens, [87, 131, 218]);
        assert_eq!(
            first.counts,
            Counts {
                logical_input: 45,
                exact_reuse: Some(prefix as u64),
                prefill: Some(prefill),
                output: 3
            }
        );
        assert_eq!(cache.execute(&KEY, &prompt, 3).unwrap(), first);
        let mut rows = receipts();
        for r in &mut rows {
            r.counts = first.counts;
        }
        let usage = measure(&KEY, &rows).unwrap();
        assert_eq!(usage.counts, first.counts);
        assert_eq!((usage.copied_bytes, usage.unread_bytes), (49152, 0));
    }
}

#[test]
fn exact_prefix_binding_includes_positions_outside_the_sliding_window() {
    let mut prompt: Vec<u8> = (0..45).collect();
    let cache = ReferenceCache::prepare(&KEY, &prompt[..32]).unwrap();
    prompt[0] = 255;
    assert_eq!(
        cache.execute(&KEY, &prompt, 3),
        Err(UsageError::WrongPrefix)
    );
    prompt[0] = 0;
    assert_eq!(
        cache.execute(&KEY, &prompt[..31], 3),
        Err(UsageError::WrongPrefix)
    );
    prompt[44] = 9; // Outside the saved prefix, so the new suffix must run.
    let execution = cache.execute(&KEY, &prompt, 3).unwrap();
    assert_eq!(execution.tokens, [52, 61, 113]);
    assert_eq!(execution.counts.prefill, Some(13));
    for changed in [
        Attempt {
            tenant: "beta",
            ..KEY
        },
        Attempt {
            project: "alpha-two",
            ..KEY
        },
        Attempt {
            model: "unrelated",
            ..KEY
        },
        Attempt {
            tokenizer: "new",
            ..KEY
        },
        Attempt {
            instance: "new-instance",
            ..KEY
        },
        Attempt { revision: 1, ..KEY },
    ] {
        assert_eq!(
            cache.execute(&changed, &prompt, 3),
            Err(UsageError::WrongAttempt)
        );
    }
    assert!(
        ReferenceCache::prepare(
            &Attempt {
                model: "other",
                ..KEY
            },
            &[]
        )
        .is_err()
    );
    assert!(
        ReferenceCache::prepare(
            &Attempt {
                tokenizer: "other",
                ..KEY
            },
            &[]
        )
        .is_err()
    );
}

#[test]
fn reference_output_wraps_at_one_byte_and_respects_sequence_bounds() {
    let cache = ReferenceCache::prepare(&KEY, &[]).unwrap();
    let prompt = [255, 254];
    for n in 0..=3 {
        let out = cache.execute(&KEY, &prompt, n).unwrap();
        assert_eq!(out.tokens, [253, 251, 248][..n]);
        assert_eq!(out.counts.output, n as u64);
    }
    assert_eq!(
        cache.execute(&KEY, &[], 1),
        Err(UsageError::ReferenceLength)
    );
    assert_eq!(
        cache.execute(&KEY, &prompt, usize::MAX),
        Err(UsageError::ReferenceLength)
    );
    let oversized = vec![0; 65537];
    assert!(ReferenceCache::prepare(&KEY, &oversized).is_err());
    assert_eq!(
        cache.execute(&KEY, &oversized, 0),
        Err(UsageError::ReferenceLength)
    );
    assert_eq!(
        cache.execute(&KEY, &oversized[..65536], 1),
        Err(UsageError::ReferenceLength)
    );
    assert_eq!(
        cache.execute(&KEY, &oversized[..65535], 1).unwrap().tokens,
        [0]
    );
}

#[test]
fn a_sequence_may_span_other_world_sizes_without_replicating_token_counts() {
    for width in [1, 2, 4, 8] {
        let key = Attempt {
            ranks: width,
            ..KEY
        };
        let first = RankReceipt {
            attempt: key,
            ..receipts()[0]
        };
        let rows = (0..width)
            .map(|rank| RankReceipt {
                rank,
                copied_bytes: 10 + u64::from(rank),
                unread_bytes: u64::from(rank),
                ..first
            })
            .collect::<Vec<_>>();
        let n = u64::from(width);
        let result = measure(&key, &rows).unwrap();
        assert_eq!(result.counts, first.counts);
        assert_eq!(result.unread_bytes, n * (n - 1) / 2);
        assert_eq!(result.copied_bytes, 10 * n + result.unread_bytes);
    }
}
#[test]
fn original_epoch_and_resumed_attempt_are_not_interchangeable() {
    let fresh = Attempt { epoch: 0, ..KEY };
    let mut rows = receipts();
    for row in &mut rows {
        row.attempt = fresh;
    }
    assert!(measure(&fresh, &rows).is_ok());
    assert_eq!(measure(&KEY, &rows), Err(UsageError::WrongAttempt));
    rows[0].attempt = KEY;
    assert_eq!(measure(&fresh, &rows), Err(UsageError::WrongAttempt));
}
