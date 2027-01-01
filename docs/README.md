# docs 文档索引

> OMP Desktop GPUI 的设计、契约、台账与验收文档总入口。
> 版本唯一来源：`desktop-gpui/Cargo.toml`（`package.version`）；当前版本与进度见 `gpui-session-handoff.md`。
> 文档与仓库事实一致性校验：`pnpm doc:check`。

## 1. 阅读顺序（新接手）

1. `../README.md` — 项目概览、支持平台、构建与测试
2. `29-platform-policy.md` — 平台支持策略（仅 Windows）
3. `23-gpui-migration-method.md` — 迁移工作法（基线/台账/影子验收/降级）
4. `gpui-session-handoff.md` — 当前进度、未完成项与下一步
5. `18-home-behavior-baseline.md`、`21-gpui-new-session-baseline.md`、`22-gpui-session-baseline.md` — 行为基线
6. `28-gpui-optimization-plan.md` — 优化路线（P0/P1/P2）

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
| `29-platform-policy.md` | 平台支持策略 ADR（仅 Windows x86_64-pc-windows-msvc） | 人工 |

### 2.5 会话交接

| 文档 | 用途 | 维护 |
| --- | --- | --- |
| `gpui-session-handoff.md` | 会话交接：已完成实现、未完成验收、未提交改动与下一步 | 人工（每次会话收尾更新） |

### 2.6 其他目录

- `app-control/` — 应用控制能力目录：`capabilities.json`（唯一来源）与 `capabilities.md`（门禁生成的阅读版，勿手改）。
- `screenshots/` — 真机 QA 证据截图，由 `docs/manual-qa.json` 历史记录引用；未按 reference/evidence/fixtures 分类。

## 3. 维护命令

| 命令 | 作用 |
| --- | --- |
| `pnpm doc:check` | 校验版本、设置字段/页面数、应用控制能力数、QA 统计、功能台账状态计数与文档一致 |
| `pnpm doc:sync [版本]` | 发版文档同步：把「当前版本」引用改到目标版本（缺省取 Cargo.toml）并刷新 `docs/15-manual-qa.md` 版本头；发布流水线 `docs` 步骤自动调用 |
| `node scripts/check-app-control.mjs` | 校验 `app-control/capabilities.json` 与契约文档一致（`--write` 重写 `capabilities.md`） |
| `node scripts/gen-gpui-feature-inventory.mjs [--check]` | 生成/校验 `20-gpui-feature-inventory.md` 与 `gpui-inventory.json` |
| `pnpm test:manual:sync` | 由 `manual-qa.json` 重新生成 `15-manual-qa.md` |
| `node scripts/check-ui-scroll.mjs` | 校验 UI 滚动/浮层约定 |
| `pnpm test:scripts` | 运行全部 Node 脚本测试 |

## 4. 编号约定

- 编号 `15`–`29` 为历史编号，按主题引用（`docs/18`、`docs/25` 等）；`gpui-session-handoff.md` 为动态交接文档，不编号。
- 新增文档取下一个未占用编号（当前 `30` 起），并在本索引登记。
