//! Offline, text-only state requirements. No device allocation, readiness
//! assertion or external reuse permission is minted by a model name or layout.
use serde::{Deserialize, Serialize};
use tachy_contract_ref::is_sha256;

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub enum Model {
    #[serde(rename = "GLM-5.3")]
    Glm,
    #[serde(rename = "GLM-5.3-Flash")]
    GlmFlash,
    #[serde(rename = "DeepSeek-V4.1-Flash")]
    DeepSeekFlash,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Precision {
    Fp16,
    Bf16,
    Fp8,
    Fp8DsMla,
    Fp4,
    Mixed,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    FlashInferSm120V035,
    Other,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    KdaRecurrent,
    KdaConvolution,
    Mla,
    Rope,
    SparseIndex,
    Scales,
    CedBoundary,
    Csa2Kv,
    Swa,
    EngramHistory,
}

impl Group {
    /// A checkpoint at H is not evidence of the ability to restore at H-1.
    pub fn checkpoint(self) -> bool {
        matches!(
            self,
            Self::KdaRecurrent
                | Self::KdaConvolution
                | Self::CedBoundary
                | Self::Swa
                | Self::EngramHistory
        )
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub model: Model,
    pub revision: String,
    pub layout: String,
    pub tokenizer: String,
    pub plan_ref: String,
    pub backend_ref: String,
    pub backend: Backend,
    pub weights: Precision,
    pub compute: Precision,
    pub kv: Precision,
    pub page_tokens: u32,
    pub tp: u16,
    pub pp: u16,
    pub dp: u16,
    pub ep: u16,
    /// Exclusive boundaries in the actual engine, not a balanced guess.
    pub layer_ends: Vec<u16>,
    pub index_topk: u32,
    pub exact: bool,
    pub multimodal: bool,
    pub mtp: bool,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Issue {
    Identity,
    TpHeads,
    StageMismatch,
    ExpertLayout,
    DataParallel,
    PageSize,
    IndexTopk,
    BackendBf16Only,
    BackendKv,
    PrecisionMismatch,
    ApproximateReplay,
    Multimodal,
    Mtp,
}

#[derive(Debug, Serialize)]
pub struct Requirement {
    pub group: Group,
    pub layers: Vec<u16>,
    pub checkpoint: bool,
    pub tail_tokens: Option<u16>,
}

#[derive(Debug, Serialize)]
pub struct Stage {
    pub start: u16,
    pub end: u16,
    pub groups: Vec<Requirement>,
}

impl Stage {
    pub fn layers(&self, group: Group) -> &[u16] {
        self.groups
            .iter()
            .find(|req| req.group == group)
            .map(|req| req.layers.as_slice())
            .unwrap_or_default()
    }
}

#[derive(Debug, Serialize)]
pub struct Alias {
    pub group: Group,
    pub owner: u16,
    pub consumers: Vec<u16>,
}

#[derive(Debug, Serialize)]
pub struct Rank {
    pub rank: u16,
    pub tp: u16,
    pub pp: u16,
    pub dp: u16,
    pub ep: u16,
}

#[derive(Debug, Serialize)]
pub struct Plan {
    pub model: Model,
    pub stages: Vec<Stage>,
    pub aliases: Vec<Alias>,
    pub ranks: Vec<Rank>,
}

impl Plan {
    pub fn groups(&self, rank: u16) -> Option<&[Requirement]> {
        let r = self.ranks.get(usize::from(rank))?;
        Some(&self.stages[usize::from(r.pp)].groups)
    }

    pub fn targets(&self) -> impl Iterator<Item = (u16, Group)> + '_ {
        self.ranks.iter().flat_map(|r| {
            self.stages[usize::from(r.pp)]
                .groups
                .iter()
                .map(move |g| (r.rank, g.group))
        })
    }
}

impl Model {
    pub fn layers(self) -> u16 {
        match self {
            Self::Glm => 78,
            Self::GlmFlash => 45,
            Self::DeepSeekFlash => 40,
        }
    }

    /// Only the reference text architectures. Sparse index entries are
    /// consumers, not an instruction to copy a shared physical index twice.
    fn stage(self, start: u16, end: u16) -> Stage {
        use Group::*;
        let mut groups = Vec::new();
        let mut add = |group: Group, includes: fn(u16) -> bool| {
            let layers: Vec<_> = (start..end).filter(|&l| includes(l)).collect();
            if !layers.is_empty() {
                groups.push(Requirement {
                    group,
                    layers,
                    checkpoint: group.checkpoint(),
                    tail_tokens: match group {
                        Swa => Some(128),
                        EngramHistory => Some(3),
                        _ => None,
                    },
                });
            }
        };
        match self {
            Self::Glm => {
                for g in [Mla, Rope, SparseIndex, Scales] {
                    add(g, |_| true);
                }
            }
            Self::GlmFlash => {
                for g in [KdaRecurrent, KdaConvolution] {
                    add(g, |l| l % 4 != 3);
                }
                for g in [Mla, SparseIndex, Scales] {
                    add(g, |l| l % 4 == 3);
                }
            }
            Self::DeepSeekFlash => {
                add(CedBoundary, |l| l == 20);
                for g in [Csa2Kv, Scales] {
                    add(g, |l| matches!(l, 2 | 8 | 14 | 20));
                }
                add(SparseIndex, |l| {
                    matches!(l, 2 | 8 | 14 | 20 | 24 | 28 | 32 | 36)
                });
                add(Swa, |_| true);
                add(EngramHistory, |l| matches!(l, 1 | 14));
            }
        }
        Stage { start, end, groups }
    }

    /// For planning only. A caller must use the independent runtime cuts
    /// and rank map for compatibility. No arbitrary PP decomposition is inferred.
    pub fn proposal(self, tp: u16, pp: u16) -> Result<Plan, Issue> {
        if pp == 0 || pp > 32 {
            return Err(Issue::StageMismatch);
        }
        let n = self.layers();
        let ends: Vec<_> = (1..=pp).map(|i| i * (n / pp) + i.min(n % pp)).collect();
        self.expand(tp, pp, 1, 1, &ends)
    }

    fn expand(self, tp: u16, pp: u16, dp: u16, ep: u16, ends: &[u16]) -> Result<Plan, Issue> {
        if tp == 0 || tp > 32 || 64 % tp != 0 {
            return Err(Issue::TpHeads);
        }
        if dp != 1 {
            return Err(Issue::DataParallel);
        }
        // EP overlaps the TP ranks. An alternate mapping requires an
        // independently validated layout, never an extra multiplier.
        if ep == 0 || !tp.is_multiple_of(ep) {
            return Err(Issue::ExpertLayout);
        }
        if pp == 0
            || pp > 32 / tp
            || ends.len() != usize::from(pp)
            || ends.last() != Some(&self.layers())
        {
            return Err(Issue::StageMismatch);
        }
        let mut start = 0;
        let mut stages = Vec::new();
        for &end in ends {
            if end <= start || end > self.layers() {
                return Err(Issue::StageMismatch);
            }
            stages.push(self.stage(start, end));
            start = end;
        }
        let ranks = (0..tp * pp)
            .map(|rank| Rank {
                rank,
                tp: rank % tp,
                pp: rank / tp,
                dp: 0,
                ep: rank % ep,
            })
            .collect();
        let aliases = if self == Self::DeepSeekFlash {
            vec![Alias {
                group: Group::Csa2Kv,
                owner: 20,
                consumers: (21..40).collect(),
            }]
        } else {
            vec![]
        };
        Ok(Plan {
            model: self,
            stages,
            aliases,
            ranks,
        })
    }
}

impl Layout {
    pub fn plan(&self) -> Result<Plan, Issue> {
        self.model
            .expand(self.tp, self.pp, self.dp, self.ep, &self.layer_ends)
    }

    pub fn issues(&self, requested: Option<Precision>) -> Vec<Issue> {
        use Issue::*;
        let mut errors = Vec::new();
        if ![&self.revision, &self.layout, &self.tokenizer]
            .iter()
            .all(|s| is_sha256(s))
            || crate::validate_inference_contract_refs(&self.plan_ref, &self.backend_ref).is_err()
        {
            errors.push(Identity);
        }
        if let Err(err) = self.plan() {
            errors.push(err);
        }
        if self.page_tokens == 0 || self.page_tokens > 1_048_576 {
            errors.push(PageSize);
        }
        if self.index_topk
            != match self.model {
                Model::DeepSeekFlash => 512,
                _ => 2048,
            }
        {
            errors.push(IndexTopk);
        }
        if self.backend == Backend::FlashInferSm120V035 {
            if self.compute != Precision::Bf16 {
                errors.push(BackendBf16Only);
            }
            if self.kv != Precision::Fp8DsMla {
                errors.push(BackendKv);
            }
            if self.index_topk != 2048 && !errors.contains(&IndexTopk) {
                errors.push(IndexTopk);
            }
        }
        if requested.is_some_and(|p| {
            self.weights != p || (p == Precision::Fp16 && (self.compute != p || self.kv != p))
        }) || self.weights == Precision::Fp8DsMla
            || self.compute == Precision::Fp8DsMla
        {
            errors.push(PrecisionMismatch);
        }
        if !self.exact {
            errors.push(ApproximateReplay);
        }
        if self.multimodal {
            errors.push(Multimodal);
        }
        if self.mtp {
            errors.push(Mtp);
        }
        errors
    }

    /// Necessary but not sufficient. Does not check account, input identity,
    /// destination lifetime, content, physical aliasing or numerical quality.
    pub fn compatible(&self, other: &Self) -> bool {
        self == other && self.issues(None).is_empty()
    }
}
