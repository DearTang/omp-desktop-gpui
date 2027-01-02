# 25 · GPUI 应用控制接口契约

> 用途：定义 OMP Desktop GPUI 面向大模型与本机工具的统一控制入口、权限、确认、审计、作业、事务、回收站与验收门禁。
> 能力清单唯一来源：`docs/app-control/capabilities.json`；阅读版由门禁生成：`docs/app-control/capabilities.md`。

## 1. 入口与协议

- 传输：仅监听 `127.0.0.1` 回环地址，不对外网或局域网开放。
- 服务发现：数据目录下 `app-control-service.json`，包含 `protocolVersion`、`port`、`token`、`pid`；Unix 权限 0600。
- HTTP：
  - `GET /v1/health` → `{ "ok": true, "protocolVersion": 1 }`。
  - `POST /v1/call`，请求头 `Authorization: Bearer <token>`（常量时间比较），请求体 `{ "version": 1, "action": "<能力名>", "args": { ... }, "tabId": "<可选>" }`。
  - 响应 `{ "ok": true, "result": ... }` 或 `{ "ok": false, "error": "..." }`；协议版本不符返回 400，令牌错误返回 401，权限不足/只读/已关闭返回 403。
- 隐藏子命令：主程序 `control --action <能力> --args '<JSON>' [--tab-id <id>] [--wait] [--timeout <秒>] [--no-start]`。
  - `--args -` 从标准输入读取 JSON。
  - `--stdin-secret provider.apiKey` 逐行读取密钥并注入参数，不落命令行、不回显、不写明文审计。
  - 无运行实例时自动拉起应用并等待健康检查（默认 20 秒，`--no-start` 禁止冷启动）；已有实例直接转发。
  - 作业能力自动返回 `jobId`；`--wait` 轮询至完成或超时（默认 120 秒）。
  - 作业查询：`control jobs list`、`control jobs get <id>`、`control jobs cancel <id>`。

## 2. 权限与确认

默认设置 `AppControlSettings`：`enabled = true`、`write_enabled = true`、`admin_enabled = false`。

| 权限 | 允许动作 | 默认 |
| --- | --- | --- |
| `read` | 查询状态、目录、列表、脱敏配置 | 开启 |
| `write` | 普通写入（外观、设置、定时任务保存、流程保存、会话发送等） | 开启 |
| `admin` | 删除、密钥、登录、运行、批量、跨项目、管理类操作 | 关闭 |

- 控制总开关关闭时拒绝全部调用；只读模式拒绝 `write` 与 `admin`。
- 能力目录中 `confirmation = true` 的动作必须弹出桌面确认框，展示动作名、摘要与脱敏参数。
- 确认前重新读取权限；弹窗存在期间每 500ms 复查，权限关闭立即拒绝并清理待确认请求；120 秒未确认自动超时拒绝。
- 同一时刻只允许一个待确认请求；已有待确认时新请求直接报错，不排队覆盖。
- 模型不得读取明文密钥、不得修改控制权限、不得清理审计；供应商输出统一经 `public_provider` 脱敏。

## 3. 审计与草稿冲突

- 所有经统一入口执行的请求写入 `app-control-audit.jsonl`：时间、来源 `tabId`、能力、风险级别、结果、错误、脱敏参数、耗时。
- 审计查询 `control.audit.list` 最多返回 500 条；敏感字段（`apiKey`、`token`、`secret`、`password`、`credential` 等）统一替换为 `[REDACTED]`。
- 设置写入（`settings.patch`、`appearance.patch`、`shortcuts.set`、`autoswitch.*`）前检查设置页是否存在未保存草稿；存在时拒绝并提示先保存或放弃，避免覆盖用户编辑。
- 模型供应商表单、定时任务编辑器、流程编辑器打开期间，控制接口拒绝该域的保存/删除/启停/排序写入；界面自身保存不受影响。
- 模型供应商、定时任务、流程的读取结果带 `revision`（文件内容哈希）；写入可传 `expectedRevision`，与当前不一致时返回“版本已冲突”并拒绝写入。
- 写操作串行执行；版本/草稿冲突直接报错，不静默覆盖。

## 4. 作业（异步动作）

- `execution = "job"` 的能力先落盘作业记录并返回 `{ "jobId": "...", "status": "queued" }`，随后在宿主轮询中推进。
- 状态：`queued` → `running` → `succeeded` / `failed` / `cancelled`；取消仅对 `queued` 生效。
- 作业存储：数据目录 `app-control-jobs.json`；参数脱敏；保留 7 天，应用重启后将未完成作业标记为中断失败。
- 会话类作业等待目标会话忙转空闲或 RPC 回包（最长 30 分钟）；`sessions.active.set_model` 等待真实回包并更新选中模型。
- 通过 `control.jobs.list`、`control.jobs.get`、`control.jobs.cancel` 查询或取消。

## 5. 批量事务（`control.batch`）

- 仅管理员且需确认；参数 `calls: [{ action, args }]`，按顺序执行并返回每个结果。
- 执行前对数据目录、配置目录、状态目录、`models.yml`、相关项目 `.pi/workflows` 做快照；任一子调用失败即恢复快照、重载设置并返回失败索引与错误。
- 拒绝嵌套 `control.batch`；拒绝包含作业能力（异步无法原子回滚）。

## 6. 回收站与限时恢复

- `models.providers.delete`、`schedules.delete`、`flows.delete` 不直接销毁数据，而是写入数据目录 `app-control-trash.json` 并返回 `trashId`。
- 条目保留 7 天；`control.trash.list` 只返回元数据，不返回恢复载荷（避免密钥经列表泄漏）。
- `control.trash.restore` 按原位置恢复；目标已存在同名资源时报错并把条目放回回收站；`control.trash.purge` 永久清除。
- 恢复与永久清除均为管理员能力且需确认。

## 7. 界面与模型共用执行入口

- 统一执行入口：`desktop-gpui/src/control.rs` 的 `execute_data`（无界面依赖的数据能力）与 `execute` / `execute_audited`（完整能力）；既有 48 个动作转发 `desktop-gpui/src/app_ui_actions.rs::dispatch`。
- 界面写操作（模型供应商、定时任务、流程定义、会话 max_tokens 修复等）必须走 `execute_data` / `execute_sync`，不得在界面模块直接调用受管控的底层写 API；`scripts/check-app-control.mjs` 会扫描并拦截。
- 会话来源按请求 `tabId` 路由，非活动会话会切换目标后发送，目标不存在报错。
- 模型提示与技能：`omp-core/src/control.rs::install_skill` 写入 `~/.omp/agent/skills/omp-desktop-control/SKILL.md`；会话启动时注入控制提示，指向隐藏子命令与 `docs/25-app-control-contract.md`。
- 外部打开：所有系统浏览器/默认程序打开统一走 `omp-core/src/external_open.rs`（URL 仅允许 http/https、拒绝控制字符与空主机，允许 localhost/私网）；`apps.open_url` 为写权限、无需确认、进审计，返回 `{ok, url}` 或中文错误。

## 8. 能力目录与验收门禁

- `docs/app-control/capabilities.json` 是能力目录唯一数据源，由 Rust 编译期嵌入；`docs/app-control/capabilities.md` 由 `node scripts/check-app-control.mjs --write` 生成，禁止手改。
- 门禁校验：能力名唯一、字段/参数/权限/确认/可用状态完整、既有 48 动作与新能力全部有执行入口与测试引用、界面模块无直接受管控写 API、生成文档一致、台账与真机验收项已登记。
- 命令：

```bash
node scripts/check-app-control.mjs
node scripts/check-app-control.mjs --write
pnpm control:check
pnpm control:test
```

## 9. MCP stdio 入口

- 命令：`desktop-gpui.exe control mcp [--no-start]`，进程内按行收发 JSON-RPC 2.0（MCP stdio 传输）；只有响应写标准输出，日志走标准错误。
- 能力映射：`docs/app-control/capabilities.json` 中每个 `available = true` 的能力暴露为一个工具，工具名 `omp_` + 能力名（`.`/`-` 替换为 `_`），如 `models.providers.save` → `omp_models_providers_save`；参数按能力 `params` 生成 JSON Schema（含 `required`，敏感参数标 `writeOnly`）。
- 方法：`initialize`（协议版本协商，支持 `2025-06-18` / `2025-03-26` / `2024-11-05`）、`ping`、`tools/list`、`tools/call`；`notifications/*` 不响应；未知方法返回 JSON-RPC `-32601`，坏 JSON 返回 `-32700`。
- 调用语义：`tools/call` 转发到与 HTTP/CLI 相同的控制传输层（`CallRequest{action, args, tabId, version}`，参数里的 `tabId` 作为来源会话）；权限、确认弹窗、审计、作业、回收站与 HTTP/CLI 完全一致，不新增绕过路径。工具执行失败返回 `isError: true` 的文本结果；缺少必填参数直接报错且不触发调用。
- 客户端配置示例（Claude Code 等 MCP 客户端）：

```json
{"mcpServers":{"omp-desktop":{"command":"E:/Program Files/OMP Desktop Gpui/desktop-gpui.exe","args":["control","mcp"]}}}
```

- 真机验收：`control mcp` 的 initialize / tools/list / tools/call（只读能力、写能力确认弹窗）需并入 `QA-086` 补测。

## 10. 真机验收

- 真机项登记在 `docs/manual-qa.json` 的 `QA-086`，覆盖冷启动转发、能力目录、写串行、确认与权限关闭、作业、批量回滚、回收站恢复、审计脱敏、界面共用入口。
