# 17 · 日志与遥测

## 本地日志（不依赖遥测开关）

- 落点：`%LOCALAPPDATA%/<identifier>/logs/`，活动文件 `app.log`、`app-error.log`（仅 ERROR）与 `panic.log`。
- 写入：有界 channel（2048）+ 单写线程；`OMP_LOG_LEVEL=error|warn|info|debug|trace|off`，默认 `info`。
- 轮转与清理：单文件 512 KiB 自动轮转；启动与每 6 小时按设置 `logRetention`（3/7/14/30 天）与目录 32 MiB 上限删除最旧归档；活动文件永不删除。Windows 轮转失败时继续写当前文件。
- 脱敏：所有落盘内容、panic 文本、诊断尾读与导出统一经 `omp_core::redact::scrub`（令牌、私钥、URL userinfo、Windows 用户名、邮箱、IPv4、主机名）。脱敏只降低泄露面，不是合规上报依据。
- 诊断：反馈/诊断读取活动日志末尾 64 KiB；导出为单个已脱敏文本文件，不自动上传、不打包配置。

### 事件表

| 事件 | 内容 |
|------|------|
| panic | 位置 + 脱敏后的 panic 文本写 `panic.log`；同时尽力上报 `app_error`（`reason=panic`），独立锁避免通道重入 |
| 内部错误 | `record_internal_error_here!` 传封闭 `code/scope/stage/operation/kind` 与独立源码 `location` |
| RPC 传输 | `record_transport` 映射为 `kind` 白名单与 frame/depth/bytes 分桶 |
| 会话退出 | `record_session_exit` 映射为 reason、退出码状态、时长分桶与启动阶段 |

## 遥测（对齐 Tauri 版 `telemetry_v2` 契约）

- 唯一状态真值：`%APPDATA%/<identifier>/telemetry-consent.json`（同意、队列、限流、installationId、sessionId、心跳/重试状态），原子写；设置页字段只是镜像。
- 事件集：`app_start`、`$heartbeat`、`app_error`、`omp_session_exit`、`rpc_transport`、`update_result`、`telemetry_health`。不发送页面浏览、提示词、会话正文、文件路径、URL、原始错误文本或堆栈。
- 顶层字段：`eventId`、`installationId`、`sessionId`、`occurredAt`、`name`、`version`、`buildId`（`<应用版本>-<构建时间戳>`，可用 `BUILD_ID` 环境变量覆盖）、`releaseChannel`、`channel`、`platform`、`arch`、`properties`；采集端要求 `buildId` 为非空字符串。
- 字段：仅封闭枚举、分桶、计数与 SHA-256 聚类指纹；`telemetry_v2::validate` 在入队前校验白名单并复算 fingerprint。
- 队列：单队列上限 100 条 / 256 KiB；`app_error` 5 分钟聚合窗口、最多 32 键、每日 500 单位、单键 1000 计数；超限只记健康指标。
- 发送：HTTPS POST `{endpoint}/collect/api/v1/events`，`{website:"ompdesktop-gpui",key,events}`；禁止重定向；15 秒超时；优先当前代理，代理失败不回退直连，退避 30 秒至 1 小时；退出最多补发 2 秒。
- 开关：关闭遥测清空队列与限流统计；首次未同意不发送；未配置采集端时只记录同意状态。测试构建默认禁用，`OMP_TELEMETRY_ALLOW_TEST=1` 且单独配置端点才启用。

## 编译期配置

`omp-core/build.rs` 读取并注入以下变量，空白视为未配置；`OMP_TELEMETRY_*` 五项进程环境变量优先，未设置时回退读取仓库根 `.env.telemetry.local`（已被 `.gitignore` 覆盖，`KEY=VALUE`，支持 `#` 注释）；`OMP_BUILD_CHANNEL` 只读进程环境变量。

| 变量 | 说明 |
|------|------|
| `OMP_TELEMETRY_ENDPOINT` | HTTPS 采集端基址，拼接 `/collect/api/v1/events` |
| `OMP_TELEMETRY_KEY` | 32 位十六进制 site key |
| `OMP_TELEMETRY_CA_PATH` | 可选：PEM CA 路径，嵌入后只信任该根证书 |
| `OMP_TELEMETRY_SPKI_SHA256` | 可选：逗号分隔的叶证书 SPKI SHA-256 base64 pin |
| `OMP_TELEMETRY_ALLOW_TEST` | 测试包为 `1` 时才允许采集 |
| `OMP_BUILD_CHANNEL` | 等于 `test` 时视为测试构建（仅进程环境变量，不从 `.env.telemetry.local` 读取） |

正式构建配置采集端时必须同时配置 CA 或 SPKI pin；`configured=false` 时不创建网络线程。

### OmniDo 采集端接入

仓库根创建 `.env.telemetry.local`（不入库）：

```
OMP_TELEMETRY_ENDPOINT=https://omnido.ggbond.fun:1688
OMP_TELEMETRY_KEY=<site_key>
OMP_TELEMETRY_CA_PATH=certs/isrg-root-x1.crt
OMP_TELEMETRY_ALLOW_TEST=1
```

- `OMP_TELEMETRY_KEY` 从 OmniDo analytics「接入信息」获取，不提交到仓库。
- `certs/isrg-root-x1.crt` 是 Let's Encrypt ISRG Root X1 根证书（PEM 格式）；`OMP_TELEMETRY_CA_PATH` 相对路径按仓库根解析。该入口用根证书校验，不要改用叶证书 pin：续期换密钥后已安装客户端会永久停报。
- `OMP_TELEMETRY_ALLOW_TEST=1` 可省略；写上后本机打出的测试包会以 `test` 渠道真实上报。
- 配置生效后 `desktop-gpui` 启动即创建遥测线程；打包脚本（`pnpm gpui:build:test` 等）自动读取该文件，无需额外传参。
- 改完配置或证书后复验：`cargo test -p omp-core telemetry_client::tests::live_flush_reaches_collector -- --ignored`，会向采集端真实发送一条 `app_start`。
