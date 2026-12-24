# TachyInfer 与主流推理框架关系

> 文内版本 **v0.5**（2026-12-23）。

## 核心原则

**数据安全和性能两手都要抓，两手都要硬，数据安全和性能在我们的生态系统中永远都是第一位重要的。**

本文件同时约束框架选型、适配器实现、基线测试、数据边界和发布门。任何框架的吞吐、延迟或显存收益，都不能降低数据身份、租户隔离、状态校验、计算正确性、审计和回退要求。

## 分层关系

```text
应用和 Agent 需求
  → TachyConsole PlanDraft
    → Loom Run / Quantum / Lease / Fencing
      → TachyInfer InferPlan / StateContract / BackendVariant
        → Warp Bubble / Provider Adapter
          → Inference Framework Runtime
            ├── vLLM
            ├── SGLang
            ├── TensorRT-LLM
            ├── TGI
            └── DeepSpeed-FastGen
              → GPU / CPU / Apple backend

Tachy Data Layer
  ↕ DataObjectRef / KV State / DataLease / Completion
```

数据执行链必须在同一张跨仓图中保持可见。TachyInfer 产生 `InferPlan` 和 `BackendVariant`，数据层由 `DataDemand` 进入 Connector 的 `LogicalPlan`，再由 Exec 编译为 `PlanBundle`，通过 `TransferRequest` 执行并以 `Completion` 发布事实。`InferPlan` 负责模型计算计划，`PlanBundle` 负责数据执行计划，两者使用 `run_id`、`run_epoch`、`quantum_id`、`activation_id`、布局指纹和环境纪元关联，不能互相替代。

`IncrementalPlan` 只属于 TachyInfer 参考执行器的证明与回放切片。Loom 和 Warp 直接引用部署级 `InferPlan`，需要证明信息时引用签名的证明附件。完整的引用格式、可空性和迁移规则见生态权威文档 `tachy-ecosystem/docs/CONTRACT_REFERENCE_AND_PLAN_BUNDLE_BRIDGE.md`。

推理框架是算子执行、批处理、KV 管理和模型服务实现。TachyInfer 是编译与验证层。Warp 是节点执行、安全隔离和资源生命周期层。Loom 是任务编排和资源租约权威。TachyConsole 是人机监督和模型控制面。

## 关系矩阵

| 组件 | 它擅长什么 | Tachy 采用方式 | Tachy 不委托给它的权威 |
|---|---|---|---|
| vLLM | 通用 LLM 服务、PagedAttention、连续批处理、OpenAI 兼容服务、分布式执行 | 主流通用基线和首个兼容 Provider | Loom 的全局公平、Tachy 数据身份、Warp fencing、跨租户审计 |
| SGLang | 结构化生成、RadixAttention、前缀复用、运行时程序和 PD 解耦 | Agent/结构化生成优先适配，验证前缀和分阶段状态契约 | 业务 Agent 图、跨节点状态权威、Tachy KV 身份 |
| TensorRT-LLM | NVIDIA 平台优化、PyExecutor、KVCacheManager、调度和采样 | Spark 首选性能候选和硬件对照路径 | Engine 签名之外的安全授权、模型正确性证明、Loom 运行权威 |
| TGI | 模型服务、分片、流式 API、连续批处理和多硬件变体 | 兼容和迁移 Provider。官方文档当前说明项目进入维护模式 | 新架构主路径、持续性能优化和长期核心依赖 |
| DeepSpeed-FastGen | DeepSpeed-MII 与 DeepSpeed-Inference、blocked KV cache、Dynamic SplitFuse | NVIDIA 性能对照和特定模型 Provider | alpha 或特定硬件结果的普遍性、跨后端状态权威 |

### vLLM

vLLM 的 PagedAttention 和连续批处理适合作为通用基线。TachyInfer 通过 `VllmProvider` 把请求计划、模型修订、KV 布局、DataDemand、取消和完成映射到 vLLM 接口。框架内部的请求队列和 batch scheduler 可以优化局部执行，但每个请求仍然必须有 Loom 的 Quantum、Warp 的 Activation 和 Tachy 数据层的状态引用。

### SGLang

SGLang 将结构化生成语言前端与运行时结合，RadixAttention 适合共享前缀和 Agent 多轮调用。TachyInfer 必须把程序图、前缀摘要、结构化输出约束、状态契约和 Replay 路径一起编译。启用 PD 解耦或 HiCache 时，Prefill 和 Decode Provider 必须使用兼容 revision、peer layout 和同一策略，不能根据缓存命中猜测结果。SGLang 文档明确要求 PD worker 的 revision 和 policy 一致，这类检查应上收为 TachyInfer 契约并在 Warp 启动时再次验证。

### TensorRT-LLM

TensorRT-LLM 提供 PyExecutor、模型引擎、调度、KVCacheManager 和采样器。当前官方架构文档以 PyTorch backend 为执行后端，旧 TensorRT backend 已移除。TachyInfer 因此不把历史 engine 构建命令当作稳定接口，而是通过带 `runtime_abi`、`provider_revision`、`engine_digest` 和 `precision` 的 BackendVariant 接入。Spark 路径必须以实测 CUDA、驱动、TensorRT-LLM 和架构事实生成 Profile。

### TGI

TGI 仍然可以作为标准服务和迁移参考。其文档当前明确项目处于 maintenance mode，并建议后续优化引擎关注 vLLM、SGLang 和 MLX 等路径。Tachy 继续保留 `TgiCompatProvider`，用于兼容已有部署、接口迁移和正确性对照，不把 TGI 作为新性能内核的主要投入方向。

### DeepSpeed-FastGen

DeepSpeed-FastGen 将 MII、DeepSpeed-Inference、Dynamic SplitFuse 和 blocked KV cache 结合。TachyInfer 通过 `FastGenProvider` 记录 wheel、kernel、CUDA 架构、模型和配置指纹。它适合作为 NVIDIA 性能对照，或在特定模型与硬件组合上作为候选后端。Alpha 版本、预编译 kernel 和有限模型矩阵要求严格的版本固定和负向验证。

## 接入协议

每个 Provider Adapter 都实现相同逻辑接口。

```text
ProbeProvider(node_facts)
ValidateArtifact(artifact_manifest)
CompileOrLoadProfile(infer_plan, backend_facts)
StartActivation(run_epoch, quantum, profile)
SubmitRequest(request_ref, state_contract)
Checkpoint(prefix_ref, state_contract)
Cancel(run_epoch, request_id)
CollectCompletion(completion_ref)
DrainAndRelease(run_epoch)
```

Adapter 不得取得 Loom 的全局写权威，不得修改 Tachy DataObjectRef，不得把 GPU 指针、MR、QP、文件描述符或长期密钥写入 InferPlan、StateContract 或可迁移 Capsule。

## 选择规则

1. 先做硬约束过滤。模型架构、量化、布局、Provider、驱动、运行时 ABI、租户和数据范围任一不满足就拒绝。
2. 再做正确性验证。按正确性契约分别判定模型输出、状态语义、结构化约束与复现，取消、恢复、重放和不确定结果依原安全不变量核对。
3. 最后比较性能。使用相同模型、相同轨迹、相同质量、相同 SLO 和相同数据命中条件比较 TTFT、TPOT、E2E、吞吐、内存压力、复制字节、恢复流量和失败总体。
4. 记录证据。每个 BackendVariant 记录 `provenance_ref`、`environment_epoch`、`policy_revision`、校准样本和过期时间。

## 各引擎共用的验收矩阵

同一框架的不同版本、设备和内核独立登记。框架宣称前缀命中、相似分数高或吞吐好，都不能替代以下证据。

| 能力 | 正例 | 拒绝或降级边界 |
|---|---|---|
| 前缀缓存与迁移 | 分域稳定键、实际前缀、正确位置、兼容布局、本次授权与同步 | 不能禁用隐式跨域复用时分实例隔离或拒绝接入。未覆盖尾块按参考重算 |
| 批处理与分离服务 | 批内范围可验证，Prefill 成功回执与 Decode 当前绑定一致 | 混域隔离未证时仅同域组批，错代或已取消时不 Decode |
| 精度与草稿 | 按变体验证贪心或目标采样，记录随机数与检查成本 | 缺目标验证关闭草稿，不能用同种子偶然同文证明分布相同 |
| 多租户与回收 | 限额、计量、设备清理、越权故障注入、隔离等级证据 | 声明不足时换获准资源或拒绝，不能把逻辑配额当作硬件隔离 |

先通过共同安全与正确性检查，再按[开发计划](DEV_PLAN.md)比较原生最佳等价配置和 Tachy 路径。能力不等价的结果只用于诊断。

## Token 用量如何接到工作台（目标）

每个适配器声明用量字段的权威来源、单位、计数层次、是否累计和彼此包含关系。保留原值与正规化结果的可追溯映射。引擎公开的进程总量只有在可证明归属时才分给某次请求。推测解码的草稿、推理子集和输入缓存不能仅凭字段相似相加。

联调以同一逻辑请求比较流式增量、累计快照和末条汇总。重复末条不增量，累计回退先查实例代次，缺末条或重连后有洞时标待核。多 rank 上相同结果只归一次，真实各卡消耗分别报告。只有生成量的后端标明缺少实际交付或质量证据。详见[架构 §7.3](ARCHITECTURE.md)。

## 可选优化怎样接入（D-E42，设计目标）

以调优后原生路径为基线。首次接入只核对现有的阶段、读写区间、状态身份、目标能力和回收事件。沿用已有适配器与[推理计划](ARCHITECTURE.md)，不要求引擎安装通用编译语言或让 Loom 组织逐轮批次。

- **模型特化。** 若引擎能证明预填充只需部分层和有限的边界激活，记录余下工作在哪一端完成。未提供此保证的模型走原路径。分离前先确认解码端接收条件。逐项对照接收准备、分离、组批及叠加效应。
- **状态优化。** 先记录优化方法自身的辅助状态和存活期，再测复用与净峰值。引擎控制页回收和组批，Connector 控制框架缓冲引用。无法证明原始共享页不受改变时隔离为请求私有或停用该优化。
- **选择证据。** 同窗测混合长度、突发、饱和后退化、旧代取消和回退，保留少搬却更慢、吞吐高却交付少的区间。只有正确性、后续状态和隔离逐项通过，才比较经济范围。文献观察见[AutoKernel 与 KVCC 的独立核对](https://github.com/tachyos/tachy-ecosystem/blob/main/docs/memo/20261223_002_COMPUTE_BEFORE_SCHEDULING/README.md)。

## 当前决策

- 通用 NVIDIA 基线优先 vLLM
- 结构化 Agent 和前缀复用优先 SGLang
- Spark 性能主候选优先 TensorRT-LLM，同时保留 vLLM 和 SGLang 对照
- DeepSpeed-FastGen 作为性能对照和特定组合候选
- TGI 保留兼容和迁移路径
- M6 采用 MLX、Metal、Core ML Provider，不把 CUDA 框架直接移植到 Apple 路径

这些是设计优先级，不是未经测试的性能结论。

## 更改记录

- v0.5（2026-12-23）　限定引擎特化、接收准备与状态优化的接入条件、消融顺序和默认回退。
- v0.4（2026-12-22）　规定后端累计与增量、子集与总量以及多 rank 计量的交接和反例。
- v0.3（2026-12-20）：统一框架复用、分离执行、采样与租户隔离的验收口径。

- v0.2（2026-12-19）：补入 `LogicalPlan → PlanBundle` 数据执行链，明确 `IncrementalPlan` 仅为证明切片，并链接跨仓契约桥接权威文本。
