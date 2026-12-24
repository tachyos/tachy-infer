# TachyInfer 开发计划

> 文内版本 **v0.12**（2026-12-24）。

## 核心原则

**数据安全和性能两手都要抓，两手都要硬，数据安全和性能在我们的生态系统中永远都是第一位重要的。**

按生态纪律 D-E38，数据安全与计算正确性是计算的基本前提。Tachy 相对同类系统的竞争优势，只能由同等约束下可复现的端到端性能和计算效率净收益证明。

## 阶段

| 阶段 | 工作 | 退出条件 |
|---|---|---|
| I0 | Rust 契约、JSON Schema、参考执行器、Replay 原因 | 往返、负向字段、确定性参考结果通过 |
| I1 | `InferPlan`、`StateContract`、`BackendVariant` 和 Planner | 同一输入得到同一摘要，租户、布局、纪元和策略漂移被拒绝 |
| I2 | vLLM Provider | 已完成契约适配切片。真实进程、取消、KV 绑定、Completion 和基线性能证据仍待节点集成 |
| I3 | SGLang Provider | 已完成契约适配切片。Radix 前缀、结构化输出、PD/HiCache 和状态回退仍待真实运行时证据 |
| I4 | TensorRT-LLM Provider | 已完成契约适配切片。Spark CUDA/TensorRT、ABI、引擎摘要和性能证据仍待实机 |
| I5 | TGI 兼容 Provider | 已完成兼容契约切片。旧服务迁移、接口兼容和版本差异仍待实机 |
| I6 | DeepSpeed-FastGen Provider | 已完成特性契约切片。blocked KV、Dynamic SplitFuse 和架构矩阵仍待实机 |
| I7 | Loom/Warp/Console 联合 | 文档生成计划、Console 审阅、Loom 租约、Warp Activation、测试和回滚闭环 |
| I8 | M6 与 Spark 双节点案例 | M6 脱敏、Spark 分析、M6 校验和人工批准的安全证据 |

### Data Layer 承诺协同门

I7 及其后所有 Provider 都可以携带 Data Layer 的不透明 `DataDemand` 和可选
`DataPerformanceCommitment` 引用。`Estimate` 只用于带校准引用的软排序，
`Reservation` 才能在声明前置条件满足时参与 deadline 或 `max_queue_wait` 的可行性门。
TachyInfer 不创建第二套 `DataObjectRef`、`DataLease` 或 `Completion`，也不在 Provider
RPC 热路径同步查询数据层。

退出条件包括承诺过期、环境纪元漂移、布局不符、签名不匹配和数据层不可用时的安全回退，
以及承诺违约不改变推理正确性、权限和 fencing 事实的负向测试。

## 接入顺序

1. 先用参考执行器固定契约和 Replay 语义。
2. 以 vLLM 作为通用 NVIDIA 基线，建立 Provider Adapter 的最小闭环。
3. 接入 SGLang，重点验证结构化生成、共享前缀、PD 解耦和 HiCache 状态契约。
4. 接入 TensorRT-LLM，重点验证 Spark 上 CUDA、驱动、运行时 ABI、引擎和精度事实。
5. 保留 TGI 兼容路径，用于迁移和正确性对照，不把维护模式组件作为新内核方向。
6. 接入 DeepSpeed-FastGen，用于 Dynamic SplitFuse 和 blocked KV 的特定组合对照。
7. 通过 Loom 和 Warp 统一所有后端的租约、资源、fencing、Completion 和回滚。

## 每个 Provider 的共同门

- 不能以框架内部 scheduler 代替 Loom 的 Run 和 Quantum 权威。
- 不能以 KV cache hit 代替 Tachy DataObjectRef、StateLease 和布局校验。
- 不能把 engine、wheel、kernel 或镜像标签当作完整制品身份。
- 不能在缺少签名、摘要、环境纪元或 Provider revision 时进入 proven。
- 不能把框架吞吐数字直接推广到其他模型、硬件、轨迹或质量条件。
- 取消、崩溃、旧 Activation、部分 KV、状态丢失和不确定外部结果都必须可重放。
- 每个后端都必须保留完整 Replay 或安全重算路径。

## 性能实验

所有框架使用相同模型修订、Tokenizer、量化、输入轨迹、输出质量、SLO、初始缓存条件。开放负载固定到达轨迹，闭环压测固定并发，分开报告两类实验。至少记录

- TTFT、TPOT、E2E、JCT
- 请求吞吐、合格 Token 和成功任务
- GPU、CPU、ANE、统一内存和显存压力
- KV 命中、复制字节、网络流量和恢复流量
- 预热、编译、加载、排空和回滚时间
- 错误、拒绝、不确定结果和安全事件

未形成可复现基线前不发布性能倍数。

## 当前状态

I0 已完成 Rust 契约参考切片。I1 已完成 `InferPlan` 硬约束选择和跨层引用。I2 至 I6 已完成框架无关的 Provider Adapter Registry 契约切片，未宣称真实框架进程已接入。I7 至 I8 需要 Loom、Warp、Console 和 M6/Spark 实机集成。

## I9 TachyAware 计划绑定

为 `InferPlan` 和 `BackendVariant` 生成 namespace digest、模型/布局/环境纪元摘要和 RouteScope 输入。验证不完整计划、版本漂移、跨租户复用和旧 RouteDecision 失效。

## I10–I14 正确性契约与分域执行

承接 [生态备忘录](https://github.com/tachyos/tachy-ecosystem/blob/main/docs/memo/20261220_001_INFERENCE_CORRECTNESS_AND_TENANCY/INFERENCE_CORRECTNESS_AND_TENANCY_MEMO.md)和[联合计划](https://github.com/tachyos/tachy-ecosystem/blob/main/docs/memo/20261216_001_AI_FACTORY_RUNTIME_ORCHESTRATION/JOINT_DEVELOPMENT_PLAN.md)。I9 继续负责路由输入。以下工作均未验收。

| 阶段 | 交付 | 验收或回退 |
|---|---|---|
| I10 · CT0 | 与 Common、Loom 和 Warp 固定 `CorrectnessContract` 规范化内容、解析、签名闭包和版本矩阵，保留原两条推理引用 | 单字段变更使签名或计划匹配失败。旧格式不能静默获得新模式。工具计划不引入推理依赖 |
| I11 · CT1/2 | `tachy-infer-contracts` 增加参考计算与变换证明边界。Connector 提供真实输入与区间 | CT-T01–03。复算余弦反例、上下文错位、不同适配器、掩码、模态、非有限值、零附近、分差等于 2ε 及分片缺失。精确模式不调用向量服务也能执行 |
| I12 · CT2 | Registry 按变体验证支持范围、采样约束与目标验证。Warp 联测 Prefill 交接、发布、取消与撤权 | CT-T04–07、12。混域、错代、受拒、设备漂移不放行。贪心逐步核对，采样在小词表核验概率和残差，再做分布检验。不同步引擎禁用对应优化 |
| I13 · CT4/5 | 落地 `QualityResult` 与独立评价样例。联动 Loom、Console 区分未评估、估计、合格与失败 | CT-T09–11。迟到与冲突评价不重发业务结果，按租户回放。十一项通过后测 A–F，分设备报告目标验证成本与有效产出 |
| I14 · CT6 | 近似 KV、非前缀和语义答案缓存逐项独立注册，仅使用许可数据和独立缓存 | 标明误差或质量承诺、适用域、样本与停用判据。越界或证据失效停用并隔离产物，禁止写回精确状态 |

按模型、变体、精度、推理模式和设备保存摘要、拒绝原因、对照结果、未测范围和回滚记录。真实模型尚未联调的路径不能用整数参考执行器的结果代验。

## 先证明合法组合，再证明阶段交接

[多机服务联合计划](https://github.com/tachyos/tachy-ecosystem/blob/main/docs/CELL_SERVICE_DEVELOPMENT_PLAN.md) · CELL-02、CELL-07　见[本仓架构](ARCHITECTURE.md)。以下为待验工作。

从 `crates/tachy-infer-contracts/src/correctness.rs` 的 `BoundInferPlan`、`VerifiedPlan` 和 `adapter.rs` 的适配入口开始。保留现有双引用的配对与旧格式拒绝。目标清单先作为测试输入，版本协商完成前不扩展已发布契约。

- **I10。** 给同一模型准备小型、四机、八机三种候选输入，明确哪些后端声明支持。按独立样本验算逐 rank 峰值、通信及并发。首个反例取总显存有余但单 rank 溢出，再测工作区与下一阶段准备发生重叠。
- **I11。** 输出按层、分片和位置划分的必需区间，联调 Connector 逐项映射。先验同组，再验分开的 Prefill 与 Decode。改一处分片归属、尾长、布局、语义或代次，必须失效或走已验证的独立重算。
- **I12–13。** 由 Warp 验证两个 Token 请求共用部署时的增量资源和输出。分别报告可装载、实际启动、输出正确和满足时限。兼容回归另在窗口边缘暂停 Agent，改变工具结果后恢复并逐步对照参考状态。

## 优先交付 Token 用量和质量证据

[生态样例](https://github.com/tachyos/tachy-ecosystem/blob/main/docs/TOKEN_FACTORY_ACCOUNTING.md)与[框架计量](FRAMEWORK_RELATIONSHIP.md)共同约束 I10–I13。先按 `crates/tachy-infer-contracts/src/` 的 `rank_layout.rs`、`correctness.rs` 与 `adapter.rs` 建立单一模型的预期和缺失矩阵。Agent 新增专用能力后置，I14 保持独立。

1. C43 用同一输入回放冷启动、实际复用、部分重算和多 rank 重复计数。TF-06、07 检查框架总量与子集关系。未知细分不按零补齐，价格切换不得改变设备工作量。
2. C44 以同一输出跨两次尝试，注入旧提交、评价晚到和首字超时。TF-04、10 保留失败开销，只有一次满足质量与服务目标的结果可入分母。另测一个输出 Token、无输出和取消。
3. C45–C47 固定到达时序、模型能力、分词版本和任务集对比不同后端。逐项复核草稿丢弃、批次有效份额和增量计量开销。TF-12 下缺少质量、时限或实际设备依据时不作性能结论。

## 先交出可检查的计算依赖（D-E42）

优先执行[架构 §3.5](ARCHITECTURE.md)。围绕同一笔 Token 请求，按以下顺序向 Console 和下游交付。现有参考执行器继续作语义对照，`7315` 参考服务保持禁用真实执行。

1. **I10–11，CELL-02。** 固定模型、变体、采样与正确性要求，从输出、后继状态和恢复依赖反推必需图，标出可省计算、免生成区间、原样共享与私有状态。用本轮未读但下一步要读、复用与省略相交、私有改写污染前缀三个反例核对，逐步比较完整输出与后继状态。C43 可从模型预览下钻到依据和保留原因。
2. **I12，CELL-07。** 按成员给 Exec、Connector 和 Warp 交消费端、布局、有效片段、首次使用与最后读者、增量峰值与回退依赖。区分预填充端与解码端产生首词元的情况。用末片错位及旧变体重放，C44 显示失效位置，缺证不能启用优化。
3. **I13，C45–C47。** 与引擎原生混部路径对照，分别切换接收准备、分离、组批和获准状态变换。按负载分层输出验证范围、误差、额外缓冲和恢复代价。留出窗口复核，运营侧确认费用。只交技术证据，不把外部方案的层数、精度或配比设为默认。

## 4+2 集群先接入可核实的时延和吞吐

[单引擎观察器](../tools/vllm_observer/README.txt)运行在推理进程之外。按公开模型、实例、入口主机、引擎序号和代次绑定，只输出聚合窗口。当前版本支持实时本机 Prometheus、离线双帧、单实例 bench serve 摘要。重启、计数回绕、缺样和时钟异常撤回当前结果。输出 TPS、每卡 TPS、TTFT、TPOT、排队和前缀查询分别计量。客户端达标请求按原时长复核，不能当作业务合格词元。

现场先核配置修订、权重实际精度和并行映射。按短请求、长上下文、重复前缀与混合负载保存原生基线。逐模型建立注意力和状态布局的支持矩阵，核对全量计算、跨层与跨设备复用的输出及后续状态。只交付已证实的计算依赖和适用负载范围。Console 在“TTFT 与吞吐”“调度分析”和“Token 运营”核对同窗证据。未完成实机对照时，保持原生执行与旁路观察。

当前可在本机复跑三个模型的布局、首缺与共同检查点、独立批准与加载比对、逐 rank 计数和单次前向区间。按[离线检查](../crates/tachy-infer-contracts/examples/check_layout.rs)检查候选。GLM-5.3 的严格 FP16 要求三类精度均相符。GLM-5.3-Flash 的线性递归与卷积恢复点要同时成立。DeepSeek-V4.1-Flash 的跨层共享和索引、尺度、历史均需独立确认。

下一轮向 Connector 线交付[逐卡目标](../../tachy-ecosystem/tests/integration/compute-cell/reproduce.txt)，收回支持组合、首缺和实际读取证据。现场先核对制品、后端和数值，再从已批准的框架版本采集真实使用与前向执行。保留单实例原生对照，分开比较三个模型的首词元与持续吞吐。缺少可信框架来源时不登记实际少算。

## 性能验收与交付边界

I13 沿用 CT5 的放行条件。按[架构 §7.1](ARCHITECTURE.md)固定模型、权重、精度、采样和验证规则。同一后端先比较原生执行、仅接入计划和启用增量计算，再与适用的最强原生后端对照。保留各自可用的内核、连续批处理、前缀复用和状态管理。全量回放只校验语义，不能单凭相对回放的加速认定领先。

报告实际重算量、逐步读写字节、峰值显存、每 GPU 小时合格输出、首 Token 和生成间隔 P99。保留拒绝、失败、回退、重新编译和预热消耗。用脱敏输入、计划修订、后端配置及逐次结果支持复验。没有净收益时使用满足原契约的已有后端。

## 更改记录

- v0.12（2026-12-24）　补入三模型必要组、批准与实装对照、逐段实际计算和实机交接。
- v0.11（2026-12-23）　加入单引擎增量窗口、客户端基线与候选布局的现场验证顺序。
- v0.10（2026-12-23）　按 D-E42 优先交付依赖分析、实际消费条件与按负载验证的引擎变体。
- v0.9（2026-12-23）　更新工厂联合计划以及推理正确性与租户治理的链接。
- v0.8（2026-12-22）　I10–I13 首先验证 Token 计算、复用、输出范围和晚到质量，保留 Agent 回归。
- v0.7（2026-12-22）　把逐 rank 验算、数据准备依赖、状态交接和真实服务证据接入 I10–I13。
- v0.6（2026-12-20）：按 D-E38 区分语义参考、原生性能基线和增量计划的附加成本。

- v0.5（2026-12-20）：追加 I10–I14 的契约、参考计算、目标验证、质量结算与独立实验计划。

- v0.4（2026-12-19）：增加 TachyAware 路由输入绑定、namespace digest 和旧决定失效门。

- v0.1（2026-12-18）：建立 Provider 适配顺序、契约门、性能对照和 Loom/Warp/Console 联合路线。
- v0.2（2026-12-18）：完成 I1 计划选择和 I2-I6 五类框架 Adapter Registry 契约切片，明确真实运行时证据仍是后续退出条件。
- v0.3（2026-12-19）：补充 Data Layer `DataPerformanceCommitment` 的不透明引用、Estimate/Reservation 语义、Provider 热路径边界和承诺违约回退门。

## 跨组件消息标准 v1

本仓的模型就绪与框架消费消息遵循生态的 [MESSAGE_PROTOCOL_V1](https://github.com/tachyos/tachy-ecosystem/blob/main/docs/memo/20261223_003_RTX_6000D_TOKEN_FACTORY/MESSAGE_PROTOCOL_V1.md)。ModelReadiness 必须绑定 scope、cluster、domain、instance、deployment、model revision、precision、parallel layout、source.kind、source_revision、generation 和 TTL。ConsumptionEvidence 还必须绑定 attempt、instance、deployment、layout 和 source_revision。generation、scope、attempt 或来源修订不匹配时拒绝使用。external_consumed、external_skipped 和 prefill 保持分列，缺少框架证据时实际少算量保留未知。
