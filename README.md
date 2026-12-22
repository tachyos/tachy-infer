# TachyInfer

> 文内版本 **v0.4**（2026-12-20）。

TachyInfer 是推理计划编译和框架适配层。它要从模型的实际读取需求判断下一步还需要哪些状态，哪些历史计算可以沿用。计划的价值取决于比现有引擎额外省下的计算和读写能否抵偿编译、验证与回放成本。当前为 Rust 契约和参考执行器，尚无真实模型加速结论。

## 核心原则

**数据安全和性能两手都要抓，两手都要硬，数据安全和性能在我们的生态系统中永远都是第一位重要的。**

按生态纪律 D-E38，数据安全与计算正确性是计算的基本前提。Tachy 相对同类系统的竞争优势，只能由同等约束下可复现的端到端性能和计算效率净收益证明。见[架构设计](docs/ARCHITECTURE.md)和[开发计划](docs/DEV_PLAN.md)。

TachyInfer 先冻结模型图、权重、状态、布局、后端和数值正确性契约，再选择具体推理框架。任何性能路径都必须保留租户、数据身份、状态版本、布局指纹、运行纪元、Provider 版本、审计和回退事实。

## 系统定位

TachyInfer 不重新实现 vLLM、SGLang、TensorRT-LLM、TGI 或 DeepSpeed-FastGen 的全部推理引擎。它负责把上层模型和数据需求编译成可验证的 `InferPlan`、`StateContract`、`BackendVariant` 和 `ReplayFallback`，再由 Warp Provider 适配具体框架。

```text
TachyConsole
  → Loom Orchestrator
    → TachyInfer Planner / Compiler
      → InferPlan + StateContract + BackendVariant
        → Warp Runtime Provider Adapter
          ├── vLLM
          ├── SGLang
          ├── TensorRT-LLM
          ├── Hugging Face TGI
          └── DeepSpeed-FastGen
```

TachyInfer 负责编译、验证和回退。Warp 负责节点执行、资源生命周期、隔离、fencing 和 Completion。Loom 负责准入、调度、租约、阶段和公平。Tachy 数据层负责 DataObjectRef、KV 状态、布局和数据正确性。Console 负责文档驱动的计划输入、人工监督和模型控制。

## 与现有框架的关系

| 框架 | 主要定位 | TachyInfer 接入方式 | 首要安全和性能边界 |
|---|---|---|---|
| vLLM | 通用高吞吐 LLM serving，PagedAttention、连续批处理、OpenAI 兼容接口和分布式推理 | `VllmProvider`，消费 InferPlan 和 KV/DataDemand，采集请求、KV、批处理与完成事实 | 不让框架内部调度绕过 Loom 的租约和 Warp 的资源账，不把 OpenAI API 身份当数据身份 |
| SGLang | 结构化生成语言与运行时，RadixAttention、前缀复用、连续批处理、PD 解耦和 HiCache | `SglangProvider`，映射结构化计划、前缀状态、PD 角色和 KV 布局 | 前缀复用必须有租户、布局、版本和摘要边界，PD 节点必须验证 peer revision 和状态契约 |
| TensorRT-LLM | NVIDIA 硬件优化推理栈，PyExecutor、KVCacheManager、调度、模型引擎和采样器 | `TrtllmProvider`，优先 Spark CUDA/TensorRT 路径，记录 runtime ABI 和 engine/provider revision | 引擎和 ABI 必须签名、可复现、可回滚，不能把高性能 engine 当作正确性证明 |
| Hugging Face TGI | 生产服务工具和模型服务器，支持多硬件变体、分片、连续批处理和流式 API。当前进入维护模式 | `TgiCompatProvider` 作为兼容和迁移路径，不作为 Tachy 主性能路线 | 版本和变体差异必须记录，避免使用已维护模式组件承载新的核心优化 |
| DeepSpeed-FastGen | DeepSpeed-MII 与 DeepSpeed-Inference 组合，blocked KV cache 和 Dynamic SplitFuse 连续批处理 | `FastGenProvider` 作为 NVIDIA 性能对照和特定模型路径 | wheel、kernel、CUDA 架构和模型支持矩阵必须固定，不能把 alpha/特定硬件结果泛化 |

## 结论

这些框架属于 Warp 的推理 Provider 或 Provider 内部执行引擎。它们不替代 Loom 的跨节点编排、TachyInfer 的契约编译、Tachy 数据层的 KV 和状态权威、Warp 的安全边界或 TachyConsole 的审批控制。

TachyInfer 采用“适配器优先、逐路径证明、保留 Replay”的策略。先接入成熟框架获得可运行性和基线，再针对 M6 和 Spark 的真实硬件事实优化。只有在连续轨迹、状态契约、正确性、恢复和性能门全部通过后，才把某个后端标记为 `proven`。

## 目录

- `crates/tachy-infer-contracts/` Rust 契约、参考增量执行器和 Provider Adapter Registry 参考切片
- `schema/` Infer Contracts JSON Schema
- `examples/` 最小契约样例
- `docs/FRAMEWORK_RELATIONSHIP.md` 框架关系和接入边界
- `docs/ARCHITECTURE.md` TachyInfer 编译、适配、验证和回退架构
- `docs/DEV_PLAN.md` 联合开发计划
- `tools/check_design.py` 离线契约检查

## 当前实现边界

当前仅包含框架无关的 Rust 契约、确定性参考执行器、布局和状态回退语义。尚未实现真实 vLLM、SGLang、TensorRT-LLM、TGI 或 DeepSpeed-FastGen Adapter、`torch.export` 前端、真实模型权重、GPU kernel、Provider RPC 或模型下载服务。

## 检查

```sh
python3 tools/check_design.py
cargo test --workspace --locked
```

## 开源策略与许可

按 D-E39，Tachy 计划通过开源软件发展新一代智算集群生态。TachyInfer 的开源目标是让模型作者和框架开发者能检查状态需求、接入新后端、复现实验，并通过公开接口接入 Tachy Data Layer 的标准系统实现。各项软件的公开范围和许可以实际发布版本为准。

本仓库采用 Apache License 2.0，完整条款见 `LICENSE`。

我们保留调整、修改开源策略和许可条款的权利。调整后的策略和条款适用于其公布后的版本；既有版本仍以发布时附带的许可条款为准。

## 更改记录

- v0.4（2026-12-20）：按 D-E38、D-E39 说明推理计划的计算收益目标与开源范围。

- v0.3（2026-12-18）：增加五类框架的能力特性门、AdapterReceipt 和启动前证据验证，仍不宣称真实框架已接入。
- v0.2（2026-12-18）：建立 TachyInfer 主仓骨架、框架关系、编译/适配/回退边界和 Rust 契约迁移切片。
