vLLM 单引擎观测

在 GPU 机上把整个 tools/vllm_observer 目录交给 Python 3.10+ 运行。只用标准库，
无需安装 vLLM SDK、加载模型、访问 GPU 或改动推理线程。适用于 Linux 与 macOS。
采集器没有监听端口，Infer 的 7315 和 Console 的 7316 保持原用途。

先在本机核实部署

使用已核对的集群、KV 共享域、主机、部署、公开模型标识和部署代次。下面仅为写法。
标识用 1 至 64 个 ASCII 字母、数字、下划线、点、短横线，以字母或数字开头。
请使用公开代号，勿填地址、凭据、用户、私有路径。更换部署时递增 generation。
engine 是 vLLM 的十进制引擎序号，取 0 至 65535，无前导零。gpus 是这个引擎独占
的完整卡数，取 1 至 65535。跨机实例只采一次，不能每台主机都报一遍相同引擎。
model-name 在本机精准匹配服务别名或 bench 的 model_id，默认等于 model，不导出。
这些关联信息由部署方负责核实。采集器无法证明授权、卡的归属、模型精度或硬件布局。

在 tachy-infer 根目录使用以下 shell 函数复用已经核实的选项。

observe_vllm_engine() {
  python3 -IB tools/vllm_observer \
    --cluster c1 --domain kv1 --node gpu1 --instance G1 --generation 1 \
    --model m1 --model-name served-name --engine 0 --gpus 8 "$@"
}

实时读取

  observe_vllm_engine --live
  observe_vllm_engine --live --interval 2 --watch --output ./G1-0.json

仅直接 GET http://127.0.0.1:8000/metrics，套接字超时 2 秒。端口固定，无凭据、
代理、跳转、模型请求或远程写入。若本机端口、授权或指标格式不兼容，走离线导入。
默认双帧采完退出。--interval 为 1 至 299 的整数秒，默认 2。--watch 在前台滚动，
相邻成功窗共用交界帧，失败立即发布错误并从两次新采样重新开始。Ctrl+C 或 SIGTERM
停止，保留原时间的最后一个文件。停采后没有定时写入。文件出现故障时先修复再重启。

不传 --output 时，每窗向标准输出写一行 JSON。指定时，在同目录落盘临时文件并原子
替换指定的普通文件，权限 0600。目录应预先建好，每个引擎每种来源使用不同文件，
只允许指定采集方写入。由部署方将最新完整文件提供给 Console，采集器不负责传送。
退出码 0 表示本次成功，1 表示本次已发布拒绝，2 表示参数或输出不可用，130 表示中断。
参数、写入或进程故障可能保留旧文件，读取方须按 end_ms 重新判断时效。

离线复核

  observe_vllm_engine --frames first.prom last.prom \
    --start-ms 1700000000000 --end-ms 1700000002000 --output ./G1-0-history.json
  observe_vllm_engine --bench result.json --end-ms 1700000002000 \
    --output ./G1-0-client.json

请替换为采集结束时刻的 Unix 毫秒。保留历史原时钟，不填导入时刻、文件修改时间或
bench 的无时区日期。两个 Prometheus 文件按先后分别提供，不能指向同一文件。
客户端只读一份 vllm bench serve 保存的最终摘要。基线与对照各自保存为独立文件，
不用追加模式。vLLM 0.23.0 默认只选 P99，通常还有中位数。要获得三项分位数，
既有获批测量可以选用 --save-result --percentile-metrics ttft,tpot --metric-percentiles 50,95,99。
若需达标请求数，在客户端按服务目标传 --goodput，示例写法为 --goodput ttft:500 tpot:50，
门槛单位为毫秒。另行留存两次实际门槛、数据集、请求分布、版本与配置供复核。
工具不会发起基准测试。建议关闭详细输出。只导入已确认唯一目标引擎的测试，
跨多个引擎的客户端汇总无法从摘要反推单引擎归属。

每份输入限 4 MiB，UTF-8，普通文件。Prometheus 使用 V1 经典文本，按 model_name 和
engine 选择同一序列。要求 generation_tokens_total，以及 process_start_time_seconds
或该输出计数器的 vllm:generation_tokens_created。某些多进程配置两种标记都没有，
此时拒绝跨帧推断。重启标记只能覆盖导出进程和计数器的可见生命周期。标记不变也无法
证明底层设备未更换。变更部署务必同步更改代次并丢弃跨代帧。

给 Console 的读数

单文件不超过 4096 字节。schema 固定为 tachy.vllm.observation.v1。来源 prometheus
表示本机回环，prometheus_file 表示历史双帧，bench_serve 表示客户端。来源不混用。
start_ms 和 end_ms 给出原窗口，时间、代次和计数不超过 2^53−1。实时以单调钟计算
两次收到完整响应之间的时长，以末帧墙钟定位。墙钟与单调钟的时长差超过 50 ms 拒绝。
Prometheus 窗口限 1000 至 300000 ms。bench 取 duration 秒，限 24 小时，四舍五入
至毫秒，至少 1 ms。保持各机时钟同步。消费方应拒绝未来帧，实时超过 60 秒标过期。
跨引擎求和须同源、同模型、同域、同部署口径、同起止窗、成员完整且设备互不重叠。
独立轮询不保证同窗，禁止靠对齐显示刻度或修改原时钟凑齐。

成功时 error 为空，metrics 只含以下读数，未知值为 null。没有分母就不计算比率。

  output_tokens   引擎 generation_tokens_total 增量，或客户端 total_output_tokens。
                  客户端同时提供总吞吐与输入词元数时，按原始秒数复核输入加输出的总吞吐，
                  输入词元始终不计入 output_tokens。
  output_tps      输出词元数乘 1000 再除以窗口毫秒数，单位 token/s。
  tps_per_gpu     同一未舍入分数再除以 gpus。两种速率独立四舍五入至小数点后三位。
  requests        引擎 request_success_total 中 stop 与 length 增量之和，或客户端 completed。
  failed          引擎 abort 与 error 增量，加已报告的 repetition，或客户端 failed。
                  两组分别要求对应基础原因齐全。客户端两类请求按 vLLM 客户端口径计算。
  running/waiting 末帧正在执行与等待的请求数，不能当作排队时长。
  queue_ms        引擎已完成请求排队毫秒的 [P50,P95,P99]。仅当两帧均有
                  vllm:request_queue_time_seconds 时添加，算法与下方两项时延相同。
                  单帧缺失拒绝该窗，两帧都缺失时省略此键，无新增样本则为三个 null。
  kv_usage        末帧 kv_cache_usage_perc，0 至 1 的占用比例。
  prefix_hits、prefix_queries 与 external_hits、external_queries
                  前缀命中和查询的词元增量，前者为本机，后者为连接器。不能把外部命中
                  直接归于某个后端或断言跨机，也不能由命中推定 TTFT 已经改善。
  ttft_ms/tpot_ms [P50,P95,P99]，单位毫秒。前者为首词元，后者为请求级后续每词元耗时。
                  引擎取 time_to_first_token_seconds、request_time_per_output_token_seconds
                  直方图差分，在有限桶内线性插值，空样本和落入 +Inf 的分位留空。
                  有 _sum 时逐帧和逐窗按各桶计数复核时长总和，保留浮点累加误差。
                  无穷桶有样本时仅核总和下界。
                  不使用 inter_token_latency_seconds 替代。客户端保留已报告分位或中位数，
                  无样本的零占位留空。若输出总量不超过完成请求数，交换摘要无法证明至少
                  一条请求有多个词元，TPOT 留空。V1 引擎可能把仅一词元请求按零 TPOT 计入，
                  客户端 TPOT 则排除它们。不能跨引擎平均分位或混合两种测量。

仅 bench_serve 成功时附带 metrics.client。旧版摘要没有该对象时各项均未知。

  input_tokens       total_input_tokens，成功请求输入词元总数。缺失时为 null。
  max_concurrency    配置的并发上限，取正整数，缺失或 null 时未知。
  request_rate       配置的每秒请求率，取正数或字符串 "inf"。后者表示未设有限的
                     速率上限。缺失或 null 时未知。实际到达率可能受轨迹或并发限制影响。
  qualified_requests 达到客户端全部已设目标的请求数。仅从 request_goodput 乘
                     原始 duration 秒恢复，两个 JSON 数字均按精确十进制解析。
                     最接近的整数 q 不能超过 completed，差值绝对值不能超过
                     min(q / 2^50, 0.000001)，仅用于容纳浮点除法与序列化误差。
                     显式零保留，未给出或为 null 时留空。不能由分位数推算达标请求数，
                     也不能将其折算为达标词元。0.23.0 的单词元请求在达标判断中按
                     TPOT 为零处理，在客户端 TPOT 分位数中排除。

计数、completed 与 failed 之和及有限的 request_rate 均不得超过 2^53−1。若完成数、
失败数及达标数都已知且完成数与失败数之和大于零，可用达标数除以该和。
例如 2 秒内完成 3 项、失败 1 项，
request_goodput 为每秒 1 项，达标数为 2，占全部 4 项的 50%。摘要不证明两次试验
门槛、负载和运行条件一致，未核对这些条件前不能报告收益。

失败时 metrics 为 null，start_ms 和 end_ms 都为 0，优先读取 error。仅实时失败
附带顶层 observed_at_ms，取拒绝当时的 Unix 毫秒。消费方按同一部署的成功 end_ms
或失败 observed_at_ms 判断先后。新的失败应清除旧读数，迟到的错误不能覆盖新结果。
离线失败不改实时状态。仅收到旧版无时间的错误时，无法证明其晚于已存窗口。

  unavailable    输入不可用或 HTTP 非成功响应
  format         类型、格式、大小或数值范围不合法
  identity       模型或引擎不匹配
  window         时钟异常或时长越界
  restart        重启标记变化或累计值回退
  series         重复、多余标签、两帧选定序列不同
  inconsistent   命中超过查询、桶计数矛盾或客户端速率不符等
  missing        缺少所需字段、起点标记或成对证据

复核依据（源码按 vLLM 0.23.0 核对）

从仓库根目录运行 python3 -IB -m unittest discover -s tools/vllm_observer -v。
测试使用自造数值和内存 HTTP 响应，无实机性能结论。

vLLM V1 指标与多进程设计
https://docs.vllm.ai/en/stable/usage/metrics/
https://docs.vllm.ai/en/stable/design/metrics/
https://github.com/vllm-project/vllm/blob/v0.23.0/vllm/v1/metrics/loggers.py
https://github.com/vllm-project/vllm/blob/v0.23.0/vllm/v1/metrics/stats.py
vLLM bench serve 的参数和摘要
https://docs.vllm.ai/en/stable/cli/bench/serve/
https://github.com/vllm-project/vllm/blob/v0.23.0/vllm/benchmarks/serve.py
经典直方图的有限桶插值
https://prometheus.io/docs/prometheus/latest/querying/functions/#histogram_quantile

单次文本预填充的框架消费回调

  python3 -IB tools/vllm_observer/usage.py < private.ndjson

只接收有权限的框架侧采集器交出的最终计数。可在采集器进程调用 usage.collect(header, frames)。
不调用设备、SDK 或外部服务。输入上限 128 KiB。一条尝试一个文件，首行由调度记录独立给出
scope、prefix、width。后续每行是一个 rank 的对象，行序任意。字段如下。

  scope   cluster domain generation tenant project run attempt instance deployment layout model
  prefix  input block local_end candidate_end private_from
  行      source=framework_rank_final scope prefix observed_at_ms environment process counts
  counts  rank external_consumed external_skipped prefill

scope 中 layout 为布局的 64 位小写十六进制摘要。代次、尝试、部署、环境和进程号均为正整数。
width 为本实例本次尝试 1 到 32 个全局 rank。时间为已对齐的 Unix 毫秒，不能用归集时间续期。
prefix 为词元计数与从零起算的绝对右开边界。private_from 是重写起点，无重写时取 input。
所有 rank 都须给出同一序列的逻辑量，不将副本相加。external_consumed 须为框架确实使用的
连续外部增量。external_skipped 仅计因外部状态实际省下的位置，prefill 计实际计算的位置。
若后两项缺少任一直接观测，对应项传 null。多次执行、投机、回滚等不能按此口径测定时不报。
原生 vLLM 公共指标不能替代此回调，未安装框架采集器就不生成该输入。禁止用命中量推算。

结果为 source=infer_rank_final 和按 rank 排好的 ranks，嵌入同一授权尝试的 callback。
仅供本机授权查询。消费方还需逐项核实设备可见、读者、状态依赖、身份和有效期。实测资料
不得含提示、原始词元、地址或私有键。出错退出 2，无部分结果。

若获准的框架采集器能直接报告单次完整文本预填充的执行区间，同一入口也接受以下行。

  行      source=framework_rank_ranges scope prefix observed_at_ms environment process
          rank consumed_end skipped_end chunks

consumed_end 是实际连续外部使用终点，须按块对齐。skipped_end 是显式确认的免算终点。
二者都从输入原点计，外部增量各自扣除 local_end。chunks 按实际执行顺序列出 [起,止) 的逻辑位置对，
从 skipped_end 一直到 input，不能留洞、重复、重叠或倒序。每 rank 1 到 2048 段，128 KiB 总上限不变。
接收侧同时复核 forward 中的原始端点和各段与 counts 是否相容。各 rank 切分点可不同。
不能把预定的工作、到达事件、页数、/metrics 的累计值当作执行区间，也不能仅以输入总数倒推跳过量。
缺少完整边界时，只能走上面的实际计数接口并保留未知项。无可靠消费证据时整份回调缺位。
