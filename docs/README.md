# docs 文档索引

> OMP Desktop GPUI 的设计、契约、台账与验收文档总入口。
> 版本唯一来源：`desktop-gpui/Cargo.toml`（`package.version`）；当前版本与进度见 `gpui-session-handoff.md`。
> 文档与仓库事实一致性校验：`pnpm doc:check`。

## 1. 阅读顺序（新接手）

1. `../README.md` — 项目概览、支持平台、构建与测试
2. `adr/ADR-0003-platform-windows-only.md` — 平台支持策略（仅 Windows；`29-platform-policy.md` 只留指针）
3. `23-gpui-migration-method.md` — 迁移工作法（基线/台账/影子验收/降级）
4. `gpui-session-handoff.md` — 当前进度、未完成项与下一步
5. `18-home-behavior-baseline.md`、`21-gpui-new-session-baseline.md`、`22-gpui-session-baseline.md` — 行为基线
6. `28-gpui-optimization-plan.md` — 优化路线（P0/P1/P2）
7. `31-error-surface-baseline.md` — 生产段错误面与文件行数基线（门禁口径）
8. `adr/README.md` — 架构决策记录索引（ADR-0001 ~ ADR-0005）

## 2. 文档清单

### 2.1 行为基线与迁移方法（语义验收依据）

| 文档 | 用途 | 维护 |
| --- | --- | --- |
| `16-settings-redesign.md` | 设置中心 6 域 35 页信息架构与交互规范（v1，2026-12-19；当前字段数以 `desktop-gpui/src/settings/settings-fields.json` 为准，155 字段） | 人工 |
| `18-home-behavior-baseline.md` | 主页/侧栏/主工作区框架行为基线（v2，2026-12-24） | 人工 |
| `19-gpui-home-parity.md` | GPUI 主页对齐差异台账（原 gpui-new 分支，现 main） | 人工 |
| `21-gpui-new-session-baseline.md` | 新建会话（欢迎态）行为基线（v1，2026-12-24） | 人工 |
| `22-gpui-session-baseline.md` | 会话界面行为基线（v1，2026-12-24） | 人工 |
| `23-gpui-migration-method.md` | Tauri → GPUI 复刻工作法（冻结基线、功能台账、影子验收、降级登记） | 人工 |

### 2.2 接口契约与约定

| 文档 | 用途 | 维护 |
| --- | --- | --- |
| `25-app-control-contract.md` | 应用控制接口契约（127.0.0.1 HTTP、隐藏 `control` 子命令、MCP stdio、权限/确认/审计/作业/回收站） | 人工；能力清单 `app-control/capabilities.json`，阅读版 `app-control/capabilities.md` 由 `node scripts/check-app-control.mjs --write` 生成 |
| `27-ui-overlay-scroll.md` | UI 浮层与滚动条约定（禁止裸 `overflow_y_scroll`、弹层限高） | 人工；校验 `node scripts/check-ui-scroll.mjs` |
| `24-rpc-compat.md` | RPC 兼容与能力缺口台账（omp 版本基线、启动参数探测降级、能力缺口） | 人工 |
| `17-logging-telemetry.md` | 日志与遥测（本地日志、脱敏、遥测契约、编译期配置） | 人工 |
| `26-omp-feature-integration.md` | omp 19.9.0 功能集成对照（CLI/RPC/工具/集成建议） | 人工 |

### 2.3 台账与验收数据

| 文档 | 用途 | 维护 |
| --- | --- | --- |
| `20-gpui-feature-inventory.md` | 功能台账阅读版（8 主题文件矩阵、交互点、命令对照） | **自动生成，勿手改**：`node scripts/gen-gpui-feature-inventory.mjs`；校验 `--check` |
| `gpui-inventory.json` | 功能台账机器数据 | **自动生成，勿手改** |
| `gpui-feature-status.json` | 人工维护的特性状态（`migrated/partial/todo/degraded/not-applicable` + GPUI 落点） | 人工 |
| `15-manual-qa.md` | 真机测试清单阅读版 | **自动生成，勿手改**：`pnpm test:manual:sync` |
| `manual-qa.json` | 真机测试唯一真相源（pending/archived/历史） | 人工；`pnpm test:manual -- record ...` 写入 |

### 2.4 路线与决策

| 文档 | 用途 | 维护 |
| --- | --- | --- |
| `28-gpui-optimization-plan.md` | GPUI 优化建议与实施路线（P0/P1/P2；评估基线 2.21.1） | 人工 |
| `29-platform-policy.md` | 已迁至 `adr/ADR-0003-platform-windows-only.md`，仅保留指针 | 人工 |
| `31-error-surface-baseline.md` | 生产段错误面与文件行数基线（`scripts/check-rust-structure.mjs` 口径） | 人工；预算 `scripts/rust-structure-budget.json` |
| `32-whisper-evaluation.md` | 本地 Whisper 语音输入评估（保留系统语音为默认；whisper.cpp 可选后端待实机基准） | 人工 |
| `33-credentials-security-review.md` | `omp secrets` UI 安全评审（仅 list/add/remove，值走 stdin，不做 auth 导出导入） | 人工 |
| `adr/` | 架构决策记录：core/UI 边界、actor、平台、更新验签、远程范围 | 人工（每篇 ADR 含背景/决策/后果/缺口） |
| `sbom/` | 依赖 SBOM（CycloneDX 1.5，`scripts/gen-sbom.mjs` 生成）与依赖风险说明 | 自动生成（`sbom.cdx.json`）；README 人工 |

### 2.5 会话交接

| 文档 | 用途 | 维护 |
| --- | --- | --- |
| `gpui-session-handoff.md` | 会话交接：已完成实现、未完成验收、未提交改动与下一步 | 人工（每次会话收尾更新） |

### 2.6 其他目录

- `app-control/` — 应用控制能力目录：`capabilities.json`（唯一来源）与 `capabilities.md`（门禁生成的阅读版，勿手改）。
- `screenshots/` — 截图三类分目录（约定见 `screenshots/README.md`）：`reference/` Tauri 参考图、`evidence/` GPUI 实机 QA 证据（`manual-qa.json` 引用）、`fixtures/` 合成测试截图（当前为空）。
- `adr/` — 架构决策记录，索引见 `adr/README.md`。
- `sbom/` — 依赖清单与供应链风险说明。

## 3. 维护命令

| 命令 | 作用 |
| --- | --- |
| `pnpm doc:check` | 校验版本、设置字段/页面数、应用控制能力数、QA 统计、功能台账状态计数与文档一致 |
| `pnpm doc:sync [版本]` | 发版文档同步：把「当前版本」引用改到目标版本（缺省取 Cargo.toml）并刷新 `docs/15-manual-qa.md` 版本头；发布流水线 `docs` 步骤自动调用 |
| `node scripts/check-app-control.mjs` | 校验 `app-control/capabilities.json` 与契约文档一致（`--write` 重写 `capabilities.md`） |
| `node scripts/gen-gpui-feature-inventory.mjs [--check]` | 生成/校验 `20-gpui-feature-inventory.md` 与 `gpui-inventory.json` |
| `pnpm test:manual:sync` | 由 `manual-qa.json` 重新生成 `15-manual-qa.md` |
| `node scripts/check-ui-scroll.mjs` | 校验 UI 滚动/浮层约定 |
| `node scripts/check-rust-warnings.mjs` | Rust 编译警告预算门禁（`--update` 重写基线） |
| `node scripts/check-rust-structure.mjs` | 文件行数（≤2000）与生产段错误面预算门禁（`--update` 重写基线） |
| `node scripts/gen-sbom.mjs [--check]` | 由 `Cargo.lock` 生成/校验 `docs/sbom/sbom.cdx.json` |
| `node scripts/verify-offline-build.mjs` | 离线构建验证（`cargo fetch --locked` + `cargo check --workspace --locked --offline`） |
| `pnpm test:scripts` | 运行全部 Node 脚本测试 |

## 4. 编号约定

- 编号 `15`–`31` 为历史编号，按主题引用（`docs/18`、`docs/25` 等）；`gpui-session-handoff.md` 为动态交接文档，不编号。
- 新增文档取下一个未占用编号（当前 `34` 起），并在本索引登记；架构决策写入 `adr/ADR-NNNN-*.md`（独立编号）。
- 截图路径统一写 `docs/screenshots/evidence/<文件名>` 或 `docs/screenshots/reference/<文件名>`。
