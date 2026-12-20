# TachyInfer 架构设计

> 文内版本 **v0.9**（2026-12-20）。

## Console CLI 与联合预检

TachyInfer 向 Console 输出推理契约能力事实。能力摘要必须区分 `InferPlan`、`BackendVariant`、契约引用检查与 Replay 参考切片，以及真实框架进程、Provider RPC、GPU 内核、编译缓存和生产 KV 绑定仍未完成的边界。Console 和 `tachyctl` 只能观察这些事实，不能因为 UI 或模型选择了框架就绕过 Loom 和 Warp 的准入。

推理能力事实必须绑定版本、环境纪元、Provider revision、模型制品摘要和证据引用。任何事实不完整、签名缺失或版本漂移都应阻止部署和性能比较。

## 0. 核心原则

**数据安全和性能两手都要抓，两手都要硬，数据安全和性能在我们的生态系统中永远都是第一位重要的。**

TachyInfer 的每个优化必须能够同时回答四个问题。它处理的模型和状态是谁的，它如何保持计算正确，它如何避免进入热路径的安全旁路，它如何用可重放证据证明收益。没有完整契约的增量执行只允许作为 Replay 候选，不得伪装为已证明优化。

## 1. 组件边界

```text
TachyConsole
  → PlanDraft / ModelArtifactManifest
    → Loom
      → InferPlanner
        ├── Graph Frontend
        ├── Contract Checker
        ├── Incremental Planner
        ├── Backend Selector
        ├── Provider Adapter Registry
        └── Evidence and Replay Compiler
          → Warp Runtime
            → vLLM / SGLang / TensorRT-LLM / TGI / DeepSpeed-FastGen
```

| 组件 | 权威职责 | 不取得的权威 |
|---|---|---|
| Graph Frontend | 读取经过授权的模型图和配置，生成规范化图摘要 | 不接触长期密钥、节点 GPU 句柄和未授权租户数据 |
| Contract Checker | 校验图、权重、状态、布局、数值容差和签名 | 不用性能分数放宽硬约束 |
| Incremental Planner | 生成前缀复用、KV 复用、增量计算和 Replay 计划 | 不自行发布业务结果 |
| Backend Selector | 根据能力和证据选择 Provider Variant | 不跨租户比较或绕过策略 |
| Provider Adapter | 将 InferPlan 映射到具体推理框架 | 不创建全局 Run 权威 |
| Evidence Compiler | 编译启动、正确性、性能、回退和版本证据 | 不把未测结果标记为 proven |

## 2. 核心契约

### 2.1 ModelGraphArtifact

模型图、权重、来源、框架版本、图摘要、编译器修订和签名组成不可变制品。模型图摘要不等于权重完整性，二者必须独立校验。

### 2.2 InferPlan

`InferPlan` 是从图和状态契约生成的可验证执行计划。它包含计划摘要、输入输出布局、状态读取、更新律、guards、数值容差、资源需求、Provider 候选、Replay 条件和策略版本。

```text
InferPlan {
  plan_id
  graph_artifact_id
  state_contract_refs[]
  data_demand_refs[]                 # opaque Tachy Data Layer references
  data_performance_commitment_refs[] # optional opaque commitments
  input_layout
  output_layout
  guard_set_digest
  update_law_digest
  required_layout
  numerical_tolerance_ppm
  backend_candidates[]
  replay_policy
  tenant_scope
  environment_epoch
  policy_revision
  signature_ref
}
```

`InferPlan` 可以携带 Tachy Data Layer 的不透明 `DataDemand` 引用和可选
`DataPerformanceCommitment` 引用。TachyInfer 不重新定义 `DataObjectRef`、
`DataLease`、`Completion` 或 `data_ready_sync`。计划选择只能把承诺引用传给
Loom/Warp 做环境、布局、租约和有效期检查，数据层的 `Completion` 仍是实际数据
就绪事实。没有性能承诺时，计划必须保留可验证的保守数据路径或 Replay 路径。

### 2.3 StateContract

StateContract 描述 KV、前缀摘要、滑动窗口、递推状态和 Agent Session 状态的逻辑坐标、生产者、保留规则、恢复集合、共享策略、租户范围、布局指纹和更新律摘要。它与 Tachy DataObjectRef 对接，不创建第二套数据身份。

### 2.4 BackendVariant

BackendVariant 描述具体推理框架和硬件组合。

```text
BackendVariant {
  backend
  runtime_abi
  provider_revision
  engine_digest
  precision
  device_arch
  kernel_mapping_digest
  reference_decomposition
  environment_epoch
  provenance_ref
  signature_ref
}
```

缺少 `engine_digest`、`environment_epoch`、`provenance_ref` 或签名的 NVIDIA 后端只能作为实验候选，不能进入生产激活。

### 2.5 Provider Adapter Registry

`adapter.rs` 提供框架无关的 Provider Adapter Registry 参考切片。它把五类框架的能力声明、必需特性、取消能力和性能证据状态固定成可测试契约。Registry 只验证启动前事实并生成 `AdapterReceipt`，不复制框架 scheduler、KV manager 或批处理器。

每个适配器必须提交运行时 ABI、Provider 修订、引擎摘要、设备架构、环境纪元、来源和签名，再通过 `InferPlan::select_backend` 的租户、策略、布局、设备和纪元硬约束。缺少特性或证据时，适配器在计划选择前失败。TGI 适配器的性能状态固定为兼容性用途，不能被误标为生产性能证明。

### 2.6 CorrectnessContract 设计

TachyInfer 生成不可变正确性契约，拟以 `correctness_contract_ref` 纳入部署计划摘要与签名。上文是原计划示意。CT0 完成注册和双端适配前不得写入旧格式。Loom 和 Warp 仍只交换 `InferPlan` 与 `BackendVariant` 两个推理引用。详见[契约说明](CONTRACTS_REFERENCE.md)。

- `Exact` 为默认，固定模型、输入处理、状态语义、精度、量化与采样。保留基线计算语义，不能据此承诺不同设备逐字节复现。
- `Reproducible` 另约定可观察量与执行包络，包含设备、算子、批次、随机状态及消耗顺序。无法满足则拒绝。
- `Bounded` 和 `QualityGoverned` 要求明确同意并单独验收。前者声明适用域和误差边界，后者声明任务判据与漂移处置。二者默认关闭，产物与精确缓存分区，均不能弱化权限、字节完整性、版本或副作用语义。

Provider 必须同时满足所有适用条件。计算认证按变体与环境给出。每次执行按当次主体、租户、项目与数据域授权，不能把编译时的 `tenant_scope` 当作永久能力。

## 3. 编译和执行流程

```text
授权模型制品
  → 规范化 Graph Frontend
  → 图、权重、签名和许可证验证
  → StateContract 绑定 Tachy DataObjectRef
  → 生成 InferPlan
  → 硬约束和数值容差检查
  → 生成 vLLM/SGLang/TRT-LLM/TGI/FastGen 候选
  → BackendVariant 能力和证据匹配
  → Loom 生成 Quantum
  → Warp 启动 Provider Activation
  → 参考/增量一致性检查
  → 运行、Completion、Usage 和证据
```

编译在控制面执行。生成的计划是不可变制品。逐 Token、逐 Decode 和 GPU kernel 路径只消费已验证计划，不同步调用 Python 前端、模型 Worker 或 Console。

## 4. 正确性和回退

先核验当次授权、运行和环境纪元、fencing、策略与预算。越权、过期或篡改须拒绝并上报，禁止把这类失败自动转换为 Replay。仍在授权内时，保护条件失败、缺状态、布局不符、算子不支持或误差超界才可按批准计划退回完整参考计算，缺获准路径就停止。记录原失败与新尝试，不能覆盖失败证据。

精确状态按实际 Token、前缀链、位置和掩码、模型与适配器、模态输入、并行和布局等核验。相似问法可以提示受限召回，不能复用不同上下文的 KV。计算比较与对象传输分开，合法重算生成新对象版本和绑定。

检索草稿在私有缓冲产生。贪心只发布逐步等于目标选择的部分。采样还须验证完整接受、拒绝、残差分布、随机状态和约束处理。未经验证的结果不得进入流、工具或权威状态。对要求整段审查的任务，完成评价后再发布。允许事后评价的任务将待评、抽样估计与逐项确认分列，独立 `QualityResult` 不改写数据层 Completion。

## 5. 框架适配层

TachyInfer 通过 Provider Adapter 接入主流推理框架。

- `VllmProvider` 适合通用 NVIDIA 基线和 OpenAI 兼容服务
- `SglangProvider` 适合结构化生成、前缀复用、Agent 程序和 PD/HiCache 组合
- `TrtllmProvider` 适合 Spark CUDA/TensorRT 性能路径
- `TgiCompatProvider` 适合兼容、迁移和旧服务对照
- `FastGenProvider` 适合 NVIDIA Dynamic SplitFuse 和 blocked KV cache 对照

框架内部 Scheduler、KV Manager、batching 和 sampler 只负责局部执行。Loom 仍负责跨节点 Run、Quantum、租约、公平、恢复和 fencing。Warp 仍负责节点资源、隔离、Provider 启动和 Completion。Tachy Data Layer 仍负责 KV 和状态身份。

## 6. 安全设计

- Graph、权重、Tokenizer、Engine、Kernel 和配置都必须有摘要、来源和签名。
- Provider Adapter 只能访问被 CapabilityGrant 授权的数据和设备。
- StateContract 必须绑定租户、布局、版本、RunEpoch 和 StateLease。
- Python、torch.export 和外部编译器运行在隔离的控制面沙箱。
- 编译器输入、模型输出、工具描述和外部文档按不可信输入处理。
- 长期密钥、GPU 指针、MR、QP、文件描述符和节点私有路径不得进入计划和可迁移状态。
- 任何数值近似必须明确记录误差界、采样策略和回退条件。
- 适配器异常、不确定完成和部分 KV 命中必须进入明确事实状态。

## 7. 性能设计

- 编译、校验、模型加载和预热在控制面或部署阶段完成。
- 热路径只消费不可变计划和预分配的资源契约。
- KV 复用、Prefix Cache、Radix Cache、PagedAttention、blocked KV 和 SplitFuse 都通过 StateContract 观察，不复制第二套缓存权威。
- 计划选择使用基线、环境纪元、质量和 SLO 约束，不用未经校准的 Warp Factor 放宽正确性。
- 指标至少包含 TTFT、TPOT、E2E、吞吐、KV 命中分类、复制字节、GPU/ANE/CPU 利用率、内存压力、恢复流量和失败总体。
- Data Layer 的 `Estimate` 只能作为带校准引用的候选性能信号，`Reservation` 才能在前置条件满足时作为 deadline 或 `max_queue_wait` 可行性门。两者都不能放宽布局、完整性、消费者可见性、权限、StateLease 或数值正确性检查。
- Provider RPC 不在热路径同步请求 Data Layer。它只在计划生成和阶段准入时绑定承诺引用，并在异步证据处理中关联 `Completion` 和实际路径。
- TachyInfer 可以向 Loom 提供 Provider 局部观测，例如 batch queue、prefill/decode 利用率、取消率、KV 等待和 engine 负载，但这些观测只作为 Loom 动态感知的输入，不能改变 Data Layer 的数据身份或 Completion 语义。

## 8. 当前实现边界

当前实现包括框架无关的 Rust 契约、参考增量执行器和五类框架的能力与证据验证切片。尚未实现真实框架进程适配、Provider RPC、torch.export 前端、GPU kernel、模型下载服务或分布式编译缓存。适配器测试证明契约拒绝和证据传播，不宣称已经运行真实推理框架。

## 9. Provider RPC 服务化

Provider RPC 默认使用 `7315`，端口和健康检查遵循生态 `SERVICE_PORTS.md`。

TachyInfer 当前是契约和规划库。真实 Provider RPC 需要把 Adapter Registry 暴露为受控服务，负责探测、计划编译、Profile 生成、正确性测试和 Provider 证据导出。它不能拥有 Loom 的 Run 写权威，也不能直接创建 Warp Activation。

最小接口如下：

```text
GET  /v1/providers
POST /v1/providers/{provider_id}/probe
POST /v1/infer-plans/validate
POST /v1/infer-plans/compile
POST /v1/backend-variants/select
POST /v1/correctness-runs
POST /v1/evidence-bundles
```

每个请求必须携带模型 Artifact manifest、StateContract、租户、策略版本、环境纪元和幂等键。真实框架 Worker 由 Warp 启动，TachyInfer 不在 HTTP handler 中加载模型或执行逐 Token 计算。M6 Provider 可以先实现 Ollama/MLX/Metal sidecar，再逐步替换为原生 MLX/Metal 执行路径。Spark Provider 需要在 NodeAgent 重新探测 CUDA、驱动、架构和 TensorRT/vLLM/SGLang 版本后生成 BackendVariant。

## TachyAware 计划绑定

TachyInfer 可以为 `InferPlan`、`BackendVariant` 和 `StateContract` 生成路由输入摘要，包括模型修订、Tokenizer、模板、适配器、量化、布局、并行方式、Provider 能力和环境纪元。它可以引用 TachyAware 的 `RouteScope` 输入，但不签发租约，不选择业务端点，也不发布 Completion。

Provider 适配器必须把影响计算结果和数据可见性的字段纳入 namespace digest。缓存命中、框架队列和 Provider 局部观测只能作为 Loom/TachyAware 的软评分输入，不能绕过模型、布局、租户、权限和数据层完成硬门。InferPlan 版本或 BackendVariant 发生变化时，旧 RouteDecision 必须失效并在阶段边界重新编译。

## 更改记录

- v0.9（2026-12-20）：补入部署计划的正确性契约，区分计算验证、授权失败、Replay 和输出策略。

- v0.8（2026-12-19）：增加 TachyAware 路由输入摘要、namespace digest、计划失效和 Provider 软评分边界。

- v0.7（2026-12-19）：新增 `/v1/capabilities` 只读推理能力事实，明确框架进程、Provider RPC、GPU kernel 和 KV 绑定仍未接入。

- v0.3（2026-12-18）：增加五类框架 Provider Adapter Registry 参考切片、能力特性门、AdapterReceipt 和启动前证据验证。
- v0.4（2026-12-19）：增加 TachyInfer Provider RPC 服务化、M6 sidecar/Metal 路径和 Spark BackendVariant 重新探测边界。
- v0.5（2026-12-19）：增加 Data Layer `DataPerformanceCommitment` 不透明引用、Estimate/Reservation 语义和 Provider 热路径隔离。
- v0.6（2026-12-19）：明确 Provider 局部运行观测可以作为 Loom 动态性能感知输入，但不改变 Data Layer 数据身份和 Completion 权威。
- v0.2（2026-12-18）：增加主流推理框架适配边界、InferPlan、BackendVariant、安全回退、控制面编译和性能证据设计。
- v0.1（2026-12-18）：建立 Rust Infer Contracts 和确定性参考增量执行器。
