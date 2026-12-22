# TachyInfer 架构设计

> 文内版本 **v0.13**（2026-12-22）。
> 原生集群与常驻服务是目标架构。当前契约与参考实现的范围见 §8。

TachyInfer 负责模型计算语义、增量执行与状态计划、后端兼容和计划验证。部署前分析模型的读写依赖，目的是让常驻引擎在后续请求中减少重复计算、状态保留和跨节点搬运。只有实际节省超过编译、验证及回退成本，相关优化才值得启用。

## Console CLI 与联合预检

TachyInfer 向 Console 输出推理契约能力事实。能力摘要必须区分 `InferPlan`、`BackendVariant`、契约引用检查与 Replay 参考切片，以及真实框架进程、Provider RPC、GPU 内核、编译缓存和生产 KV 绑定仍未完成的边界。Console 和 `tachyctl` 只能观察这些事实，不能因为 UI 或模型选择了框架就绕过 Loom 和 Warp 的准入。

推理能力事实必须绑定版本、环境纪元、Provider revision、模型制品摘要和证据引用。任何事实不完整、签名缺失或版本漂移都应阻止部署和性能比较。

## 0. 核心原则

**数据安全和性能两手都要抓，两手都要硬，数据安全和性能在我们的生态系统中永远都是第一位重要的。**

按生态纪律 D-E38，数据安全与计算正确性是计算的基本前提。Tachy 相对同类系统的竞争优势，只能由同等约束下可复现的端到端性能和计算效率净收益证明。

按 D-E39，本组件以开源为目标，依照 Tachy Data Layer 公开契约与标准系统实现协作。介绍 TachyKV、TachyFS、TachyVec 和 Braid 时，对外仅说明产品形态、功能和公开标准接口。

TachyInfer 的每个优化必须能够同时回答四个问题。它处理的模型和状态是谁的，它如何保持计算正确，它如何避免进入热路径的安全旁路，它如何用可重放证据证明收益。没有完整契约的增量执行只允许作为 Replay 候选，不得伪装为已证明优化。

## 1. 组件边界

**原生集群原则（D-E40）**　优先面向持续有负载、一个或少数热门模型常驻的 Token 生产池。不同模型可以分组部署，也可以在资源与隔离均允许时同机运行。一个模型的预填充与解码也可能跨多个节点组。计划按模型修订、阶段和兼容的后端环境验证，不能从服务名或物理机相同推断状态能通用。

下图按职责分层。Console 和 InferPlanner 在部署和变更时工作，模型请求无需逐次调用二者。

```text
模型服务
Console       集群运营、租户治理、部署验证、有效产出
Loom          生产池与阶段准入           TachyAware   限定范围内选路
TachyInfer    模型语义与状态计划验证     Warp         原生节点管理、资源隔离与交接、Provider 生命周期
推理引擎      原生进程、兼容容器或受限执行环境
Tachy Data Layer
TachyOS Linux
裸金属节点
```

原生部署借鉴 HPC 直接管理节点，计划以 Ubuntu LTS 为基础构建专用 TachyOS Linux。Warp 提供驱动、设备拓扑、NUMA、RDMA、NVMe 和隔离能力事实。TachyInfer 据此验证运行时 ABI、并行分片和状态布局要求，交付计划和变体引用。Loom 分配资源，Warp 绑定设备并管理进程。原生路径无需外部容器引擎或编排器。接入外部平台时，候选只使用授权配额内实际可见、可验证的能力。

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

§2.2 是计划语义示意。[CT0 参考实现](../crates/tachy-infer-contracts/src/correctness.rs)用 `BoundInferPlan` 将 `correctness_contract_ref` 和范围摘要纳入部署校验，保留旧目录格式。Loom 和 Warp 仍只交换 `InferPlan` 与 `BackendVariant` 两个推理引用。参考实现仅支持特定的精确受约束贪心配置，下列其他模式属于设计目标。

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
  → Warp 核验节点并为本次工作激活已批准的 Provider
  → 参考/增量一致性检查
  → 运行、Completion、Usage 和证据
```

编译在控制面执行。生成的计划是不可变制品。逐 Token、逐 Decode 和 GPU kernel 路径只消费已验证计划，不同步调用 Python 前端、模型 Worker 或 Console。

### 3.1 常驻服务如何复用计划

| 边界 | 可沿用的工作 | 必须重新确认的事实 |
|---|---|---|
| 部署与扩容 | 在授权范围内复用同一图、权重和配置的分析结果。为适用的后端分别生成候选，预先验证参考输出、状态更新和恢复 | 每个目标节点组核对实际驱动、ABI、引擎摘要、设备、并行方式、布局和环境纪元。由 Warp 负责加载与预热 |
| 新请求与阶段交接 | 常驻引擎沿用已装载的变体和计划，按保护条件选择已验证的执行分支 | 按当次授权、租约、输入前缀、状态版本和可见性验证绑定。预填充交给解码时还要核对双方分片、位置和数据就绪证据。布局不同只能走已验证的转换或批准的重算路径 |
| 变化与失效 | 排队或热度变化可以在已验证范围内调整选路。单次缓存缺失按 §4 处理 | 模型、适配器、掩码语义或更新律改变时重做受影响的依赖分析。后端、布局或环境纪元改变时停止沿用旧绑定，重新验证变体与计划。旧路由决定失效。撤权或超期直接拒绝 |

例如，混合注意力模型中，全历史层需要的 KV 与滑动窗口层需要的 KV 可分别推导。若窗口层支持回滚至更早的位置，恢复时可能读到当前窗口之外的 KV。此时须保留相应区间或证明可合法重建。测试应在窗口边界前后中断并恢复，逐步核对输出和后续状态。即使能够缩小逻辑范围，也须测量后端按页回收和跨节点传输的实际字节。

### 3.2 为一份模型服务描述可行的设备组合（设计目标）

Loom 需要知道一次部署有哪些可行解。TachyInfer 按模型、精度、工作负载和后端描述约束，在已注册的 `InferPlan` 与 `BackendVariant` 组合上绑定可核验的部署清单摘要。两个既有推理引用保持不变。清单是设计输入，不是本次新增的网络字段。真实节点、设备、租期与预算由 Loom 选择，Warp 核实本地绑定。

| 需要固定的条件 | 部署验算 | 不能据此承诺的事项 |
|---|---|---|
| 模型与质量 | 制品和权重摘要、适配器、分词、计算与 KV 精度、量化、卸载、上下文与输出约束。逐项匹配正确性契约 | 两种同字节宽度的精度、两个不同量化版本不可自动替换 |
| 并行布局 | 列出具体阶段、必需进程（rank）、每个 rank 的权重分片、通信组、流水边、专家归属与共享张量。分别标出数据并行副本 | 不能从总卡数推出张量、流水线或专家切分合法。重叠的通信维度不可直接相乘 |
| 峰值资源 | 逐 rank 列明常驻权重、KV 与其他增量状态随上下文和并发的增长、通信与临时空间、碎片余量、主存、互连及网卡需求 | 不能从总显存为正推断每个 rank 有余量。混合专家只激活部分参数不能抵减未卸载的权重 |
| 服务条件 | 给出验证过的硬件与后端组合、设备间所需连通性、支持的输入区间、批次与并发上限、预热和回退条件。估计与证据分列 | 静态可装载、启动成功、通过正确性和满足负载时限是不同结论 |

对每个 rank 和每个可能并存的阶段，检查 `权重 + 当前及新增状态 + 同时在用的工作区与通信缓冲 + 余量 ≤ 获配可用字节`。规划时从空分区起算。对已常驻的实例做增量准入时，若用的是扣除常驻占用后的可用量，只比较新增峰值。复用缓冲须能证明生命周期不重叠。将预算按物理设备和共享池再次汇总，避免多个 rank 各自通过却合计超限。

**两个反例。** 四个 80 GB 分区中，四个 rank 预计分别占 84、66、66、66 GB。总量只用 282 GB，第一项仍不合法。两个 16 卡副本可以各自承接独立请求，不意味着同一计划支持一次 32 卡张量并行。布局变更须有另一份验证过的计划与变体。

### 3.3 数据何时可以提前准备

1. 部署期按 rank 生成必要权重、常量和依赖图。把可提前读取、必须等输入已知、只能从本次执行产生的对象分开。按服务修订给出分片范围、依赖顺序和允许的布局转换。只向数据层表达需求，不获取设备所有权。
2. 阶段期核对状态契约。精确 KV 只认可本次授权内连续且可见的区间。预填充与解码分组时，核对两端的层、头、位置、分片与精度映射，缺失、乱序或错误代次的必需分片不能靠其他 rank 的成功补足。先验证本次 Prefill 回执，再按合法交接、已验证转换或重算路径继续。
3. 某个成员换代时，旧设备绑定和所涉通信组就绪证明失效。若模型与语义未变，可复用仍匹配的静态分析。并行布局、精度或内核改变须重验受影响的计划、状态映射和正确性。旧端点名或同样的 rank 数不足以继承资格。

**验证顺序。** 同一轨迹分别测试单组和多个副本、同组与分组预填充和解码。先逐项核对参考输出与后续状态，再测最慢 rank 的内存峰值、通信等待、预热时间、每租户 TTFT 与 TPOT、整池合格输出。加入错置分片、热点专家倾斜、末个 rank 延迟、旧代完成和降精度请求。缺少相应证明时报告未知或拒绝，不推导为已支持。§8 的本地验证范围不变。

### 3.4 把下一阶段需要的数据交代清楚（设计目标）

对每条依赖给出生产者、消费者、布局、必需区间和最早可准备的条件。相同的逻辑块在不同目标上可能有不同的分片。下游据此选择传输或已验证的重算，只有完成对应映射才能缩短等待。

| 依赖 | 哪些工作可以提前 | 放行前还缺什么 |
|---|---|---|
| 固定模型权重 | 部署意图获准后，按并行清单准备对应分片 | 本代全组实际载入、通信和参考校验 |
| 已知的连续前缀 | 在已授权目标上准备可复用部分，记录首缺和真实尾长 | 本次输入、位置、目标布局、同步与消费权限逐项一致 |
| 本次 Prefill 新产生的状态 | 可以先准备合法的目标和传输资源，按依赖允许的粒度流水交付 | 未产生的字节不能声明命中。Decode 依赖的每个区间均有本次有效证据 |
| 尚未返回的工具结果 | 仅分析后续可能用到的静态子图 | 取得获准结果及其版本后重新验证依赖，不能预先执行外部动作 |

**峰值反例。** 同一设备剩余 12 GiB，阶段一工作区占 8 GiB，准备阶段二需要 6 GiB。若两者重叠，新增峰值至少为 14 GiB，必须推迟准备、改变已验证的执行顺序或拒绝。只有证明阶段一的最后读者已退出，才能按分时上界估算。任何调整都要重算关键路径，并在相应后端复核输出和后续状态。

## 4. 正确性和回退

先核验当次授权、运行和环境纪元、fencing、策略与预算。越权、过期或篡改须拒绝并上报，禁止把这类失败自动转换为 Replay。仍在授权内时，保护条件失败、缺状态、布局不符、算子不支持或误差超界才可按批准计划退回完整参考计算，缺获准路径就停止。记录原失败与新尝试，不能覆盖失败证据。

精确状态按实际 Token、前缀链、位置和掩码、模型与适配器、模态输入、并行和布局等核验。相似问法可以提示受限召回，不能复用不同上下文的 KV。计算比较与对象传输分开，合法重算生成新对象版本和绑定。

检索草稿在私有缓冲产生。贪心只发布逐步等于目标选择的部分。采样还须验证完整接受、拒绝、残差分布、随机状态和约束处理。未经验证的结果不得进入流、工具或权威状态。对要求整段审查的任务，完成评价后再发布。允许事后评价的任务将待评、抽样估计与逐项确认分列，独立 `QualityResult` 不改写数据层 Completion。

## 5. 框架适配层

TachyInfer 计划通过 Provider Adapter 接入主流推理框架。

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

### 7.1 成熟推理引擎还能省下哪些工作

[vLLM 的前缀缓存](https://docs.vllm.ai/en/latest/features/automatic_prefix_caching/)已经可以复用相同输入的部分预填充结果。TachyInfer 要进一步验证，依据模型图推导状态的读取范围和更新方式，能否让后端跨步骤少算、少保留、少搬运。部署前，从计算图的消费者反推需求，检查追加输入后旧结果是否稳定，再为相应后端生成可执行的计划。

在《AI 工厂执行容器与任务调度编排生态设计》§10.2 的八节点假设算例中，两台预填充节点与六台解码节点各自组成的节点组均可处理每秒 120 个请求，交接链路每秒只能传 105 份状态。若唯一瓶颈是传输字节，带宽不变且每个请求只交接一次，每份状态至少要减少 `1 − 105/120 = 12.5%` 的实际传输字节，链路才可能跟上两端。若原生引擎已经消除了这些字节，或转换与重新分片引入更多等待，计划就没有这项增益。该算例不代表实测结果。

内部 `IncrementalPlan` 用于推导与参考验证。部署时向 Loom 和 Warp 交付 `InferPlan` 与 `BackendVariant` 成对引用。可把编译作为离线构建步骤，保留现有框架的内核和批处理。在同等验证条件下，若原生框架已能取得相同效果，优先使用原生实现和轻量适配。只有共享编译、隔离等需求确实存在时才评估独立服务。

按[性能实验](DEV_PLAN.md)与对应硬件上调优后的 vLLM、[SGLang](https://docs.sglang.io/docs/advanced_features/server_arguments) 或 TensorRT-LLM 比较。全量参考计算用于核验正确性。应分别测首次编译、稳态和失效重建，按计划实际使用次数摊销开销。短序列、模型频繁切换、回放比例高时优化可能得不偿失。

### 7.2 常驻生产池的对照实验（待验证）

在同一组设备、节点拓扑、隔离与配额下固定模型、精度、解码、请求到达轨迹、初始缓存、故障时点和 SLO。先对同一常驻引擎依次测原生优化、只接入计划验证、单独启用状态裁剪或增量计算、联合启用。保留原生编译、混合注意力与 KV 管理、前缀复用和连续批处理。再与目标负载下经调优的最强可复现后端对照。若比较原生进程与容器，另做单变量实验。

1. **稳定长会话。** 分别在全历史与混合注意力模型上做同模型对照，固定交接次数。记录实际重算量、跨节点字节、显存占用时间、首 Token 和生成间隔 P99。增加一组原生引擎已按相同范围回收和传输的对照，检验计划是否只增加验证成本。
2. **短会话与滚动升级。** 逐步缩短修订间隔，注入布局变化、状态丢失和旧纪元。核查失效范围、错误复用次数、重建和回放。旧绑定被接受或输出违约即判失败。按每次修订的真实寿命分别核算编译、验证、加载和预热，未投入使用的构建也计入总成本。
3. **判定净收益。** 在完整观察窗内，按整池分配卡时（含预热与空闲）比较质量和时限均达标的输出 Token，并在等产出下比较各类资源消耗。同一项开销只计一次。报告逐租户尾延迟与失败总体、置信区间，以及从何种复用次数开始抵偿增量成本。未达到预先登记的收益和非退化条件时，停用相应优化，保留满足契约的原生路径。

## 8. 当前实现边界

当前实现包括框架无关的 Rust 契约、参考增量执行器和五类框架的能力与证据验证切片。参考选择器按候选顺序返回首个满足条件的变体，未对真实引擎的执行成本做最优选择。尚未实现真实框架进程适配、Provider RPC、torch.export 前端、GPU kernel、模型下载服务或分布式编译缓存。适配器测试证明契约拒绝和证据传播，不宣称已经运行真实推理框架。

[7315 参考服务](../crates/tachy-infer-service/src/main.rs)只校验推理双引用的格式和正确性契约描述，明确返回 `execution_enabled=false`。常驻引擎的状态交接、升级失效与整池净收益均待实机验证。

## 9. Provider RPC 服务化

Provider RPC 默认使用 `7315`，端口和健康检查遵循生态 `SERVICE_PORTS.md`。

TachyInfer 当前是契约和规划库。真实 Provider RPC 需要把 Adapter Registry 暴露为受控服务，负责探测、计划编译、Profile 生成、正确性测试和 Provider 证据导出。它不能拥有 Loom 的 Run 写权威，也不能直接创建 Warp Activation。

以下为服务化的目标接口，当前可用范围见 §8。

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

- v0.13（2026-12-22）　引入阶段依赖的可提前范围、内存峰值反例与重验条件，连接布局验证和运行时派发。
- v0.12（2026-12-22）　在部署计划中描述多机并行约束、逐 rank 容量、阶段兼容、复验范围与服务验证方法。
- v0.11（2026-12-21）：按 D-E40 明确常驻生产池的模型语义、状态计划、后端验证与节点执行分工，增加计划失效、摊销及原生引擎对照实验。

- v0.10（2026-12-20）：按 D-E38、D-E39 增加增量计划的适用边界、原生引擎对照和编译摊销。

- v0.9（2026-12-20）：补入部署计划的正确性契约，区分计算验证、授权失败、Replay 和输出策略。

- v0.8（2026-12-19）：增加 TachyAware 路由输入摘要、namespace digest、计划失效和 Provider 软评分边界。

- v0.7（2026-12-19）：新增 `/v1/capabilities` 只读推理能力事实，明确框架进程、Provider RPC、GPU kernel 和 KV 绑定仍未接入。

- v0.3（2026-12-18）：增加五类框架 Provider Adapter Registry 参考切片、能力特性门、AdapterReceipt 和启动前证据验证。
- v0.4（2026-12-19）：增加 TachyInfer Provider RPC 服务化、M6 sidecar/Metal 路径和 Spark BackendVariant 重新探测边界。
- v0.5（2026-12-19）：增加 Data Layer `DataPerformanceCommitment` 不透明引用、Estimate/Reservation 语义和 Provider 热路径隔离。
- v0.6（2026-12-19）：明确 Provider 局部运行观测可以作为 Loom 动态性能感知输入，但不改变 Data Layer 数据身份和 Completion 权威。
- v0.2（2026-12-18）：增加主流推理框架适配边界、InferPlan、BackendVariant、安全回退、控制面编译和性能证据设计。
- v0.1（2026-12-18）：建立 Rust Infer Contracts 和确定性参考增量执行器。
