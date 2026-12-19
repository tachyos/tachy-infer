# Tachy Infer Contracts

> 文内版本 **v0.2**（2026-12-19）。

这是 Tachy Infer Compiler 的本机契约和参考增量执行器切片。它是独立于 PyTorch、GPU、Provider 和网络的 Rust crate，用于在未来接入 `torch.export` 前冻结制品、增量计划、状态契约、后端变体和 Replay 回退语义。

## 核心原则

**数据安全和性能两手都要抓，两手都要硬，数据安全和性能在我们的生态系统中永远都是第一位重要的。**

该原则优先约束模型图制品、状态复用、后端变体和增量执行。契约验证、租户范围、状态恢复、布局指纹和 Replay 回退必须先闭合，再讨论性能收益。

## 跨仓契约桥接

跨仓引用、`InferPlan` 与 `IncrementalPlan` 的关系，以及 `LogicalPlan → PlanBundle` 数据执行链，统一见生态权威文档 [`CONTRACT_REFERENCE_AND_PLAN_BUNDLE_BRIDGE.md`](https://gitee.com/klcola/tachy-ecosystem/blob/main/docs/CONTRACT_REFERENCE_AND_PLAN_BUNDLE_BRIDGE.md)。本文只保留 TachyInfer 的实现范围。

`IncrementalPlan` 是参考增量执行器的证明和回放切片。它可以成为编译证据，不能被 Loom 或 Warp 直接当作生产执行计划。
`InferPlan` 是部署级、签名的推理执行计划。Loom 和 Warp 只引用 `InferPlan` 与 `BackendVariant`，不复制数据层的 `DataObjectRef`、`PlanBundle` 或 `Completion`。

## 当前范围

- `ModelGraphArtifact`、`IncrementalPlan`、`StateContract` 和 `BackendVariant` 的字段完整性验证
- Token-local、滑动窗口、固定递推和前缀摘要的确定性参考执行
- guards、状态可用性和布局失配的独立 Replay 原因
- Replay-only 计划不猜测结果
- 不包含 `torch.export`、真实模型权重、GPU 指针、Provider RPC 或专用内核

跨仓执行引用在新契约版本中采用 `owner:kind:id@version#sha256=<digest>`。旧的无类型字符串只能由迁移适配器转换，并且必须留下审计记录。

## 本机检查

```sh
export PATH="/opt/homebrew/bin:/opt/homebrew/sbin:$HOME/.local/bin:$PATH"
rustfmt --edition 2024 src/lib.rs
cargo test --release
/opt/homebrew/bin/cargo-clippy --all-targets -- -D warnings
```

未来接入编译前端时，Python 适配器应留在控制面构建沙箱，不能把租户数据、长期密钥或 Warp 节点句柄写入这些契约。

## 更改记录

- v0.2（2026-12-19）：明确 `IncrementalPlan` 与部署级 `InferPlan` 的层级关系，冻结跨仓引用迁移规则，并链接生态 PlanBundle 桥接文档。
