# Tachy Infer Contracts

> 文内版本 **v0.3**（2026-12-20）。

这是 Tachy Infer Compiler 的本机契约和参考增量执行器切片。它是独立于 PyTorch、GPU、Provider 和网络的 Rust crate，用于在未来接入 `torch.export` 前冻结制品、增量计划、状态契约、后端变体和 Replay 回退语义。

## 核心原则

**数据安全和性能两手都要抓，两手都要硬，数据安全和性能在我们的生态系统中永远都是第一位重要的。**

该原则优先约束模型图制品、状态复用、后端变体和增量执行。契约验证、租户范围、状态恢复、布局指纹和 Replay 回退必须先闭合，再讨论性能收益。

## 跨仓契约桥接

跨仓引用、`InferPlan` 与 `IncrementalPlan` 的关系，以及 `LogicalPlan → PlanBundle` 数据执行链，统一见生态权威文档 `tachy-ecosystem/docs/CONTRACT_REFERENCE_AND_PLAN_BUNDLE_BRIDGE.md`。本文分别说明现有实现和拟议扩展。

`IncrementalPlan` 是参考增量执行器的证明和回放切片。它可以成为编译证据，不能被 Loom 或 Warp 直接当作生产执行计划。
`InferPlan` 是部署级、签名的推理执行计划。Loom 和 Warp 只引用 `InferPlan` 与 `BackendVariant`，不复制数据层的 `DataObjectRef`、`PlanBundle` 或 `Completion`。

## 当前范围

- `ModelGraphArtifact`、`IncrementalPlan`、`InferPlan`、`StateContract` 和 `BackendVariant` 的字段完整性验证
- Token-local、滑动窗口、固定递推和前缀摘要的确定性参考执行
- guards、状态可用性和布局失配的独立 Replay 原因
- Replay-only 计划不猜测结果
- 不包含 `torch.export`、真实模型权重、GPU 指针、Provider RPC 或专用内核

跨仓执行引用在新契约版本中采用 `owner:kind:id@version#sha256=<digest>`。旧的无类型字符串只能由迁移适配器转换，并且必须留下审计记录。

## CT0 扩展提案

候选 kind 为 `tachy-infer:correctness-contract`。以下均待注册，不能直接交给现有 Schema。引用加入 `InferPlan` 的签名闭包，不加入 `ScheduleDecision` 或 `RuntimeProfile` 的顶层引用对。

| 字段组 | 必须固定的内容 | 失败处理 |
|---|---|---|
| 基线 | 模型、适配器、输入编码、模板、状态更新律、精度、量化、解码和约束修订 | 缺任一适用修订，或解析到其他制品时拒绝 |
| 变换 | 模式、允许的变换、适用布局与硬件、验证方法及版本、是否允许流式发布 | 不认识的模式、变换或证据禁止启用。不支持的旧格式限原有明确权限与能力 |
| 数值范围 | 比较量、参考实现、范数、单位、近零分母处理、非有限值、误差累积规则和适用域 | 单层误差、样本最大值和 `numerical_tolerance_ppm` 不能各自证明端到端上界 |
| 任务与恢复 | 任务断言、风险、评价器、样本量、置信区间、漂移阈值、停用、合法回退与隔离规则 | 证据缺失时不计合格或禁用变换。禁止把安全拒绝改写为计算成功 |

`crates/tachy-infer-contracts/src/lib.rs` 的 `IncrementalPlan::requires_replay` 检查保护条件、状态与布局。容差字段和原因枚举不证明已经度量误差。若当前步所有 logit 的绝对误差有经证实的上界 ε，且参考最高与次高差严格大于 2ε，才能据此保证本步贪心首选不变。相等、非有限值或采样不得套用此论证。测试见[计划 I10–I14](DEV_PLAN.md)。

## 本机检查

```sh
export PATH="/opt/homebrew/bin:/opt/homebrew/sbin:$HOME/.local/bin:$PATH"
cargo fmt --all -- --check
cargo test --locked --workspace --release
cargo clippy --workspace --all-targets -- -D warnings
```

未来接入编译前端时，Python 适配器应留在控制面构建沙箱，不能把租户数据、长期密钥或 Warp 节点句柄写入这些契约。

## 更改记录

- v0.3（2026-12-20）：补齐 InferPlan 解释，列明正确性引用、适用域与数值反例，修正工作区自检命令。

- v0.2（2026-12-19）：明确 `IncrementalPlan` 与部署级 `InferPlan` 的层级关系，冻结跨仓引用迁移规则，并链接生态 PlanBundle 桥接文档。
