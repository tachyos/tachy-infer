//! Read-only host exercise for one fixed input. The caller validates the
//! real scope, every destination, block geometry, visibility and the common
//! usable prefix before calling verify. This module accepts no completion
//! claims and has no publication, accounting or external side effects.
mod binding;

use super::{Consumer, Graph, Item, Origin, Read, Reject, Segment, Storage};
use serde::Serialize;

const MODEL: &str = "host-odd-sum-v1";
const LAYOUT: &str = "host-page-v1";
const ITEMS: usize = 100;
const BLOCK: usize = 10;
const PRIVATE: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    None,
    DropNext,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Analysis {
    pub model: &'static str,
    pub layout: &'static str,
    pub inference_plan_ref: String,
    pub backend_variant_ref: String,
    pub block_items: usize,
    pub private_from: usize,
    pub ranks: usize,
    /// Maximum primary handoff per rank, not a delivery receipt.
    pub bytes_per_rank: usize,
    pub segments: Vec<Segment>,
}

#[derive(Debug)]
pub struct Plan(Analysis);

/// Derive requirements from all sinks of the complete reference model.
/// DropNext changes only the proposed optimization, never those sinks.
pub fn prepare(fault: Fault) -> Result<Plan, Reject> {
    let refs = binding::references().map_err(|_| Reject::Deployment)?;
    let items = std::array::from_fn::<_, ITEMS, _>(|i| Item {
        origin: if i < PRIVATE {
            Origin::Original
        } else {
            Origin::Private
        },
        inputs: Some(&[]),
    });
    let reads = [
        Read {
            consumer: Consumer::Output,
            items: 0..60,
        },
        Read {
            consumer: Consumer::Next,
            items: 60..68,
        },
        Read {
            consumer: Consumer::Audit,
            items: 68..72,
        },
        Read {
            consumer: Consumer::Effect,
            items: 72..76,
        },
        Read {
            consumer: Consumer::Recovery,
            items: 76..80,
        },
    ];
    let graph = Graph {
        refs: &refs,
        items: &items,
        reads: &reads,
    };
    let trace = graph.trace(&refs)?;
    trace.check_omission(80..ITEMS)?;
    if fault == Fault::DropNext {
        trace.check_omission(60..68)?;
    }
    Ok(Plan(Analysis {
        model: MODEL,
        layout: LAYOUT,
        inference_plan_ref: refs.inference_plan_ref,
        backend_variant_ref: refs.backend_variant_ref,
        block_items: BLOCK,
        private_from: PRIVATE,
        ranks: 4,
        bytes_per_rank: PRIVATE * size_of::<u32>(),
        segments: trace.segments,
    }))
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Reference {
    pub model: &'static str,
    pub output: u32,
    pub next: Vec<u32>,
    pub audit: Vec<u32>,
    pub effect: Vec<u32>,
    pub recovery: Vec<u32>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Work {
    pub original: usize,
    pub omitted: usize,
    pub reused: usize,
    pub executed: usize,
    /// Hypothetical set arithmetic only. No access to the private interval.
    pub overlap_executed: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub reference: Reference,
    pub actual: Reference,
    pub work: Work,
}

impl Plan {
    pub fn analysis(&self) -> &Analysis {
        &self.0
    }

    /// Compare every live item in order, then every externally relevant
    /// result. The full reference path is deliberately paid separately from
    /// the candidate work counts. No timing or real service gain is inferred.
    pub fn verify(&self, prefix: &[u32]) -> Result<Report, Reject> {
        let plan = self.analysis();
        if prefix.len() > plan.private_from || !prefix.len().is_multiple_of(plan.block_items) {
            return Err(Reject::Prefix);
        }
        let full: Vec<u32> = (1..).step_by(2).take(ITEMS).collect();
        let reference = Reference {
            model: MODEL,
            output: full[..60].iter().sum(),
            next: full[60..68].to_vec(),
            audit: full[68..72].to_vec(),
            effect: full[72..76].to_vec(),
            recovery: full[76..80].to_vec(),
        };
        let mut actual = Reference {
            model: plan.model,
            output: 0,
            next: vec![],
            audit: vec![],
            effect: vec![],
            recovery: vec![],
        };
        let mut work = Work {
            original: full.len(),
            omitted: 0,
            reused: 0,
            executed: 0,
            overlap_executed: 0,
        };
        for segment in &plan.segments {
            if segment.storage == Storage::Omit {
                work.omitted += segment.end - segment.start;
                continue;
            }
            for i in segment.start..segment.end {
                work.overlap_executed += usize::from(!(60..90).contains(&i));
                let value = match prefix.get(i) {
                    Some(&v) if segment.shareable => {
                        work.reused += 1;
                        v
                    }
                    Some(_) => return Err(Reject::Private(i)),
                    None => {
                        work.executed += 1;
                        2 * i as u32 + 1
                    }
                };
                if full.get(i) != Some(&value) {
                    return Err(Reject::Mismatch(i));
                }
                // This host fixture has only direct root reads.
                for &consumer in &segment.consumers {
                    match consumer {
                        Consumer::Output => actual.output += value,
                        Consumer::Next => actual.next.push(value),
                        Consumer::Audit => actual.audit.push(value),
                        Consumer::Effect => actual.effect.push(value),
                        Consumer::Recovery => actual.recovery.push(value),
                        Consumer::Sampling => return Err(Reject::Result),
                    }
                }
            }
        }
        if actual != reference
            || work.reused != prefix.len()
            || work.omitted + work.reused + work.executed != work.original
        {
            return Err(Reject::Result);
        }
        Ok(Report {
            reference,
            actual,
            work,
        })
    }
}

#[test]
fn recomparison_rejects_post_state_loss_even_if_the_output_and_work_total_survive() {
    for index in 2..=5 {
        let mut plan = prepare(Fault::None).unwrap();
        plan.0.segments[index].storage = Storage::Omit;
        assert_eq!(plan.verify(&[]), Err(Reject::Result));
    }
    let mut plan = prepare(Fault::None).unwrap();
    plan.0.segments[3].consumers = vec![Consumer::Effect];
    plan.0.segments[4].consumers = vec![Consumer::Audit];
    assert_eq!(plan.verify(&[]), Err(Reject::Result));
}
