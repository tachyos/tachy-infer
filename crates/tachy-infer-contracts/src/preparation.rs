//! Offline dependency analysis for an exact, stateful backend. No wire decoder,
//! grant, completion, or dispatch capability. The trusted frontend must supply
//! the complete graph and observable roots independently of the optimization.
//! Never use the candidate's own list of remaining consumers as that graph.
use crate::correctness::{PlanRefs, VerifiedPlan};
use serde::Serialize;
use std::ops::Range;
use tachy_contract_ref::ScopeRef;

pub mod launch;
pub mod model;
pub mod odd_sum;

// Direct-indexed values bound both the worklist and the explanation. Also
// bound fan-in and root expansion so repeated ranges cannot hide O(n²) work.
const MAX_ITEMS: usize = 65_536;
const MAX_READS: usize = 4 * MAX_ITEMS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Consumer {
    Output,
    Next,
    Audit,
    Effect,
    Recovery,
    Sampling,
}

impl Consumer {
    const ALL: [Self; 6] = [
        Self::Output,
        Self::Next,
        Self::Audit,
        Self::Effect,
        Self::Recovery,
        Self::Sampling,
    ];

    fn flag(self) -> u8 {
        1 << (self as u8)
    }
}

/// A root reads a half-open interval of the reference model's ordered values.
pub struct Read {
    pub consumer: Consumer,
    pub items: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Unchanged, immutable input. Eligibility only, never access permission.
    Original,
    Private,
}

#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub origin: Origin,
    /// Input indices in topological order. Merge all feasible branches.
    /// None means unproven, Some(&[]) a known leaf.
    pub inputs: Option<&'a [usize]>,
}

pub struct Graph<'a> {
    pub refs: &'a PlanRefs,
    pub items: &'a [Item<'a>],
    pub reads: &'a [Read],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Storage {
    Omit,
    Local,
    Retain,
    Handoff,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub start: usize,
    pub end: usize,
    /// Transitive reasons to keep this range, not an execution schedule.
    pub consumers: Vec<Consumer>,
    pub storage: Storage,
    pub shareable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    Deployment,
    Shape,
    Missing(Consumer),
    Unknown(usize),
    Dependency(usize),
    Private(usize),
    Required(usize, Consumer),
    Prefix,
    Mismatch(usize),
    Result,
}

/// Direct readers in the declared topological order, separate from the
/// transitive reasons in Segment. Neither bound is a runtime release event.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Readers {
    pub first_step: Option<usize>,
    pub last_step: Option<usize>,
    direct: u8,
}

impl Readers {
    pub fn sinks(&self) -> impl Iterator<Item = Consumer> {
        Consumer::ALL
            .into_iter()
            .filter(|c| self.direct & c.flag() != 0)
    }
}

/// A local explanation. Keep derived ranges immutable while testing a
/// proposed omission against the complete reference.
#[derive(Debug, PartialEq, Eq)]
pub struct Trace {
    segments: Vec<Segment>,
    readers: Vec<Readers>,
}

impl Trace {
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    pub fn readers(&self, item: usize) -> Option<&Readers> {
        self.readers.get(item)
    }

    pub fn check_omission(&self, range: Range<usize>) -> Result<(), Reject> {
        if range.is_empty() || range.end > self.readers.len() {
            return Err(Reject::Shape);
        }
        let first = self.segments.partition_point(|s| s.end <= range.start);
        for segment in self.segments[first..]
            .iter()
            .take_while(|s| s.start < range.end)
        {
            if let Some(&reason) = segment.consumers.first() {
                return Err(Reject::Required(range.start.max(segment.start), reason));
            }
        }
        Ok(())
    }
}

impl Graph<'_> {
    /// Inspect a locally trusted graph pinned to a verified deployment.
    /// The producer still owns graph provenance. Plan IDs alone cannot
    /// authenticate an external graph or activate its proposed optimization.
    pub fn analyze(
        &self,
        plan: &VerifiedPlan,
        scope: ScopeRef<'_>,
        epoch: u64,
        now_ms: u64,
    ) -> Result<Trace, Reject> {
        plan.check_scope(scope, epoch, now_ms)
            .map_err(|_| Reject::Deployment)?;
        self.trace(plan.refs())
    }

    fn trace(&self, expected: &PlanRefs) -> Result<Trace, Reject> {
        if self.refs != expected {
            return Err(Reject::Deployment);
        }
        let n = self.items.len();
        if !(1..=MAX_ITEMS).contains(&n) || self.reads.len() > MAX_READS {
            return Err(Reject::Shape);
        }
        let mut remaining = MAX_READS;
        let mut reasons = vec![0_u8; n];
        let mut seen = 0;
        for Read { consumer, items } in self.reads {
            if items.is_empty() || items.end > n {
                return Err(Reject::Shape);
            }
            remaining = remaining.checked_sub(items.len()).ok_or(Reject::Shape)?;
            seen |= consumer.flag();
            for entry in &mut reasons[items.clone()] {
                *entry |= consumer.flag();
            }
        }
        // The exact greedy profile has no stochastic sample. If a sampling
        // constraint is present, propagate it like any other consumer.
        for root in Consumer::ALL {
            if root != Consumer::Sampling && seen & root.flag() == 0 {
                return Err(Reject::Missing(root));
            }
        }

        let mut readers: Vec<_> = reasons
            .iter()
            .map(|&direct| Readers {
                direct,
                ..Readers::default()
            })
            .collect();
        let mut storage = vec![Storage::Omit; n];
        for (i, item) in self.items.iter().enumerate().rev() {
            let inputs = item.inputs.ok_or(Reject::Unknown(i))?;
            remaining = remaining.checked_sub(inputs.len()).ok_or(Reject::Shape)?;
            // A derived value can never be relabeled as the original page.
            if item.origin == Origin::Original && !inputs.is_empty() {
                return Err(Reject::Private(i));
            }
            for &parent in inputs {
                if parent >= i {
                    return Err(Reject::Dependency(i));
                }
                if reasons[i] != 0 {
                    readers[parent].first_step = Some(i);
                    readers[parent].last_step.get_or_insert(i);
                    reasons[parent] |= reasons[i];
                }
            }
            if reasons[i] != 0 {
                storage[i] = match item.origin {
                    Origin::Original => Storage::Handoff,
                    // An intermediate used to produce next state need only
                    // live through its own readers, not the next decode.
                    Origin::Private if readers[i].direct & !Consumer::Output.flag() == 0 => {
                        Storage::Local
                    }
                    Origin::Private => Storage::Retain,
                };
            }
        }

        let mut segments = Vec::new();
        let mut start = 0;
        for end in 1..=n {
            if end == n || reasons[start] != reasons[end] || storage[start] != storage[end] {
                segments.push(Segment {
                    start,
                    end,
                    consumers: Consumer::ALL
                        .into_iter()
                        .filter(|root| reasons[start] & root.flag() != 0)
                        .collect(),
                    storage: storage[start],
                    shareable: storage[start] == Storage::Handoff,
                });
                start = end;
            }
        }
        Ok(Trace { segments, readers })
    }
}
