# TachyInfer 端口规范

> 默认 Provider RPC 端口：`7315`。端口号不得包含数字 `4`。

TachyInfer Provider RPC 只负责能力探测、计划校验、计划编译和证据导出。
它不在请求线程中加载模型，不执行逐 Token 计算，也不同步访问 Tachy Data
Layer 热路径。

| 服务 | 默认端口 | 传输 | 用途 |
|---|---:|---|---|
| TachyInfer Provider RPC | 7315 | HTTP/HTTPS | Provider 探测、InferPlan 校验和 BackendVariant 选择 |

端口由 `TACHY_INFER_PORT` 覆盖，绑定地址由 `TACHY_INFER_BIND` 覆盖。生产
环境必须启用 mTLS、主体授权、策略版本、环境 epoch 和幂等键校验。

本机参考服务提供 `GET /healthz`、`GET /v1/providers` 和
`POST /v1/infer-plans/validate`。请求正文必须包含类型化 InferPlan 和
BackendVariant 引用。
