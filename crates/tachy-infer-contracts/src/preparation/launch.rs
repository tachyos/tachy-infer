//! Compare an independently approved, time-limited launch description with
//! what the engine actually loaded. The trusted owner checks authority and
//! source identity separately. Equality here does not grant a lease.
use super::model::{Layout, Precision};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirements {
    pub deployment: u64,
    pub valid_until_ms: u64,
    pub layout: Layout,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Difference {
    Expired,
    Deployment,
    Model,
    Revision,
    Tokenizer,
    Plan,
    Layout,
    Backend,
    Precision,
    Parallelism,
    Stages,
    Page,
    Index,
    Execution,
    Incompatible,
}

impl Requirements {
    pub fn compare(
        &self,
        observed: &Layout,
        deployment: u64,
        now_ms: u64,
        precision: Option<Precision>,
    ) -> Vec<Difference> {
        let expected = &self.layout;
        let mut out = vec![];
        let mut check = |equal: bool, cause| {
            if !equal {
                out.push(cause);
            }
        };
        check(
            now_ms != 0 && now_ms < self.valid_until_ms,
            Difference::Expired,
        );
        check(
            deployment != 0 && self.deployment == deployment,
            Difference::Deployment,
        );
        check(expected.model == observed.model, Difference::Model);
        check(expected.revision == observed.revision, Difference::Revision);
        check(
            expected.tokenizer == observed.tokenizer,
            Difference::Tokenizer,
        );
        check(expected.plan_ref == observed.plan_ref, Difference::Plan);
        check(expected.layout == observed.layout, Difference::Layout);
        check(
            expected.backend == observed.backend && expected.backend_ref == observed.backend_ref,
            Difference::Backend,
        );
        check(
            expected.compute == observed.compute
                && expected.kv == observed.kv
                && expected.weights == observed.weights,
            Difference::Precision,
        );
        check(
            expected.tp == observed.tp
                && expected.pp == observed.pp
                && expected.dp == observed.dp
                && expected.ep == observed.ep,
            Difference::Parallelism,
        );
        check(
            expected.layer_ends == observed.layer_ends,
            Difference::Stages,
        );
        check(
            expected.page_tokens == observed.page_tokens,
            Difference::Page,
        );
        check(
            expected.index_topk == observed.index_topk,
            Difference::Index,
        );
        check(
            expected.exact == observed.exact
                && expected.mtp == observed.mtp
                && expected.multimodal == observed.multimodal,
            Difference::Execution,
        );
        check(
            expected.issues(precision).is_empty() && observed.issues(precision).is_empty(),
            Difference::Incompatible,
        );
        // Protect future additions to Layout even before they have a display label.
        if out.is_empty() && expected != observed {
            out.push(Difference::Layout);
        }
        out
    }
}
