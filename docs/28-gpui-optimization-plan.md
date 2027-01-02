# 28 · GPUI 版本优化建议与实施路线

> 评估日期：2026-12-31
>
> 评估基线版本：`desktop-gpui 2.21.1`（当前工作树版本以 `docs/gpui-session-handoff.md` 为准，当前 2.24.0）
>
> 目标：在保持原生 GPUI 架构优势的前提下，把项目从“功能已大量实现、验收与工程治理未收口”推进到“可稳定替代 Tauri 版的交付状态”。
>
> 相关：[23 迁移工作法](./23-gpui-migration-method.md)、[24 RPC 兼容](./24-rpc-compat.md)、[25 应用控制契约](./25-app-control-contract.md)、[26 omp 功能集成](./26-omp-feature-integration.md)、[27 UI 浮层与滚动](./27-ui-overlay-scroll.md)。
>
> 执行状态（2027-01-02）：P1-1 上帝文件拆分、P1-2 生产段错误面清零、P1-4 平台策略、P2-4 文档/ADR/截图分类、P2-5 SBOM 与离线构建已收口（见 `docs/adr/`、`docs/31-error-surface-baseline.md`、`docs/sbom/`）。

## 0. 结论

GPUI 版本当前最大的矛盾不是“功能太少”，而是：

1. **实现广度已经很高，但行为验收证据不足**：411 个 Tauri 源文件中只有 5 个达到 `migrated`，197 个为 `partial`，173 个为 `todo`，28 个为 `degraded`。
2. **核心架构值得保留，但代码复杂度开始反噬维护效率**：`workbench.rs`、`sidebar_view.rs`、`transcript_view.rs`、`session_actor.rs` 均已达到 6000–13000 行量级。
3. **测试数量可观，但测试结果与 CI 稳定性不足**：核心逻辑测试强，窗口测试和时序敏感测试仍存在失败与跳过。
4. **发布与安全链尚未达到 Tauri 版水平**：~~更新包缺少 ed25519 验签~~（2027-01-02 校准：ed25519 验签已实现，见 ADR-0004），安装包更大，远程 relay/Hermes 仍未接通。
5. **平台策略模糊**：工具链和 CI 实质是 Windows-only，但代码中仍有大量非 Windows 空实现，容易形成“看起来支持、实际不可用”的假象。

建议按 **P0 稳定交付 → P1 结构治理 → P2 功能收口** 三阶段推进，目标是在 8–12 周内把综合完成度从当前约 **7.1/10** 提升到 **8.5/10**。

---

## 1. 当前事实基线

| 项目 | 当前状态 | 说明 |
|---|---|---|
| 版本 | `2.21.1` | 独立版本线，不能直接与 Tauri `2.19.2` 比较成熟度 |
| 架构 | `omp-core` + `desktop-gpui` | core/UI 分层、actor、增量 TranscriptStore 方向正确 |
| 代码规模 | 生产 Rust 约 14.5 万行，测试 Rust 约 4.7 万行 | 测试密度不低，但巨型文件集中 |
| 编译检查 | `cargo check --workspace --locked --offline` 通过 | 当前工作树可编译，但仍有警告债务 |
| 全量测试 | `cargo test --workspace --locked --offline --no-fail-fast` 当前失败 | `desktop-gpui` lib test 有 9 个编译错误，集中在 `transcript_view.rs` 测试代码与 `SessionMeta`/`Workbench` 接口漂移 |
| 编译警告 | `omp-core` 19 个，`desktop-gpui` 115 个 | 包含死代码、未使用导入、可见性不一致、未使用 `Result` 等 |
| 设置中心 | 6 域 / 35 页 / 155 字段 | 页面覆盖完整，但多数仍为 `partial` |
| 应用控制 | 76 项能力 | 权限、确认、审计、作业、回收站体系已建立 |
| 真机 QA | 35 项待测，其中 8 blocked | 窗口交互、安装包、真实模型链路仍需收口 |
| 功能台账 | 5 migrated / 197 partial / 173 todo / 28 degraded / 8 N/A | `partial` 不等于未实现，但说明验收证据不足 |
| 平台 | Windows MSVC 工具链、Windows CI | 非 Windows 分支多为空实现或降级 |
| 发布物 | 测试安装包约 23.3 MB，exe 约 68.2 MB | 体积大于 Tauri 版，需建立性能与体积预算 |

> 注：当前工作树包含大量未提交改动，且评估期间发生过并发修改。以上数字是 2026-12-31 的评估快照，实施时应先固定一个 clean baseline。

---

## 2. 目标与完成定义

### 2.1 三阶段目标

| 阶段 | 时间 | 目标 |
|---|---|---|
| P0 稳定交付 | 0–2 周 | 构建、测试、CI、安装包、更新验签达到可发布状态 |
| P1 结构治理 | 3–6 周 | 巨型文件拆分、错误处理收敛、性能预算落地、平台策略明确 |
| P2 功能收口 | 7–12 周 | 核心功能影子验收、远程能力决策、QA 清零、文档证据净化 |

### 2.2 GPUI 版“可替代 Tauri”的完成定义

只有同时满足以下条件，才建议把 GPUI 设为默认版本：

- [ ] `cargo check --workspace --locked --offline` 零错误。
- [ ] `cargo test --workspace --locked --offline --no-fail-fast` 全绿，无跳过核心用例。
- [ ] `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings` 通过。
- [ ] 窗口测试不再依赖不稳定时序，CI 不再跳过 sidebar 核心交互。
- [ ] 启动、内存、长会话、大工具输出、安装包体积有明确预算且持续达标。
- [x] 更新包具备 ed25519 验签（2027-01-02 已实现，见 ADR-0004）；[ ] 安装包具备可回滚的升级链路。
- [ ] 核心会话、设置、Git、文件、终端、工作流完成至少一轮影子验收。
- [ ] 真机 QA pending 从 35 降到 5 以内，blocked 有明确结论。
- [ ] Windows-only 或跨平台路线形成书面决策，非 Windows 不再静默空实现。
- [ ] 文档、分支、版本、截图证据与当前代码一致。

---

## 3. P0：稳定交付（0–2 周）

### P0-1 建立 clean baseline 与零失败测试

**问题**

- 工作树包含 40+ 个修改文件和新增文件，并发编辑曾造成重复定义、编译阻断。
- 当前 `cargo test --workspace --locked --offline --no-fail-fast` 无法完成：`desktop-gpui` lib test 有 9 个编译错误，集中在 `transcript_view.rs` 测试代码引用了已不存在的 `SessionMeta` 字段、`Workbench::ensure_session_ui` 和 `Workbench::transcript_view`。
- 上一轮已编译测试二进制的串行结果为：`desktop-gpui` 库 736 通过 / 3 失败，窗口测试 15 通过 / 11 失败。该结果只能代表当时快照，不能替代当前源码的全量测试。
- CI 当前跳过 2 个 core 用例和 3 个 sidebar 用例，长期跳过会掩盖真实回归。

**具体动作**

1. 在固定提交或固定 worktree 上建立 baseline，禁止在验收期间并发改写同一文件。
2. 修复以下已知失败域：
   - `transcript_view`：完全不折叠模式、运行中思考展开、长输出展开。
   - `status_window`：设置页滚动、欢迎态窄布局、回收站、命令面板、工作流编辑器。
   - `terminal_dock`：真实 shell 保活与 prompt 输出。
3. 为时序敏感用例改为：
   - 显式推进测试时钟；
   - 等待具体状态条件，不依赖固定 `sleep`；
   - 使用独立 fixture 和串行锁；
   - 无法稳定运行的用例拆出为真机 QA，而不是永久 skip。
4. 恢复 `[profile.test] debug-assertions = true`，让测试尽可能暴露边界错误。
5. 增加 `cargo test --workspace --no-fail-fast` 作为本地发布前命令。

**验收标准**

- 全量测试连续 3 次通过。
- CI 无核心用例 skip。
- 失败用例能在 10 分钟内定位到单一模块。

**工作量**：3–5 人日。

---

### P0-2 建立真正有效的 CI 质量门禁

**问题**

- 当前 CI 能跑测试和脚本，但缺少 fmt、clippy、警告预算、安装包 smoke。
- 115 个编译警告会让真实错误淹没在噪音里。

**具体动作**

1. CI 增加以下 blocking jobs：
   - `cargo fmt --all --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace --locked --offline --no-fail-fast`
   - `pnpm test:scripts`
   - `node scripts/gen-gpui-feature-inventory.mjs --check`
   - `node scripts/check-app-control.mjs`
   - `node scripts/check-ui-scroll.mjs`
   - 测试包构建 + 解压 + 启动 smoke
2. 警告治理采用预算制：
   - 第一周允许 134 个；
   - 第二周降到 80 个；
   - 第四周降到 20 个；
   - 最终 0 warning。
3. 将 `unused_must_use`、`private_interfaces`、`dead_code` 作为优先清理项。
4. CI 上传测试报告、失败截图和编译警告摘要。

**验收标准**

- PR 合并前所有门禁自动执行。
- 新警告必须在同一 PR 清理。
- 失败时能直接下载日志、截图和测试报告。

**工作量**：2–3 人日。

---

### P0-3 补齐发布与更新安全链

**问题**

- ~~GPUI 更新只校验 `SHA256SUMS`，没有 Tauri 版的 ed25519 签名验证。~~
  （2027-01-02 校准：已实现，见 `docs/adr/ADR-0004-update-signing.md`；`app_update.rs` 的 `verify_manifest_signature` + `publish-gitee-release.mjs` 生成 `SHA256SUMS.sig`。剩余为公钥轮换流程与回滚测试。）
- 安装包约 23.3 MB，缺少代码签名和升级失败回滚的完整验收。
- 发布脚本刚建立，尚未经过真实 release 全链路验证。

**具体动作**

1. 在 `omp-core/src/app_update.rs` 增加：
   - `SHA256SUMS.sig` 下载与解析；
   - ed25519 公钥验签；
   - 签名失败时拒绝下载/安装；
   - 公钥版本化与轮换说明。
2. 发布脚本生成：
   - 安装包 SHA256；
   - ed25519 签名清单；
   - release 元数据；
   - 便携包与安装包一致性校验。
3. 增加升级失败回滚测试：
   - 安装器非零退出；
   - 旧 exe 被移走；
   - 新版本无法启动；
   - 回滚到旧版本并保留用户数据。
4. 评估 Authenticode 代码签名；未签名前至少在 README 和发布说明中明确。
5. 建立安装包 smoke：解压 → 启动 → 关闭 → 卸载 → 数据目录不被误删。

**验收标准**

- 篡改安装包或签名清单时更新被拒绝。
- 升级失败可自动回滚。
- 测试包与正式包使用同一套验签逻辑。

**工作量**：4–6 人日。

---

### P0-4 影子验收 MVP

**问题**

- `gpui-shadow-verify.mjs` 已有夹具、归一化和比对，但两侧 trace 采集驱动尚未自动化。
- 大量 `partial` 项不是没实现，而是没有 commands/RPC/磁盘证据。

**具体动作**

第一阶段只覆盖 5 条核心链路：

1. 欢迎态创建会话并发送首条消息。
2. 会话中工具调用、审批、回合结束。
3. 设置页修改代理并保存。
4. 模型供应商新增/编辑/删除。
5. Git 面板查看 diff 与暂存。

实现方式：

- GPUI 侧增加测试专用 trace hook，记录 `UiEvent`、`Command`、RPC 和持久化写入。
- Tauri 侧通过 CDP 或命令日志采集同样字段。
- 每条链路固定 expected trace，CI 中运行 compare。
- 截图只作为辅助证据，不作为唯一通过条件。

**验收标准**

- 5 条核心链路全部 `compare` 通过。
- 新增功能必须同时提交 expected trace 和 actual trace。
- `partial → migrated` 必须有 trace 报告支撑。

**工作量**：5–8 人日。

---

## 4. P1：结构治理（3–6 周）

### P1-1 拆分上帝文件

**问题**

| 文件 | 当前行数 | 主要职责 |
|---|---:|---|
| `desktop-gpui/src/workbench.rs` | 约 13,700 | 会话状态、队列、弹窗、统计、侧栏、输入、渲染、测试 |
| `desktop-gpui/src/sidebar_view.rs` | 约 10,600 | 侧栏模型、菜单、拖拽、渲染、定时任务、回收站、测试 |
| `desktop-gpui/src/transcript_view.rs` | 约 6,200 | 消息流、工具卡、Markdown、滚动、图片、测试 |
| `desktop-gpui/src/session_actor.rs` | 约 6,100 | RPC、进程、历史、重试、跨会话、测试 |

**拆分原则**

- 按“状态 / 动作 / 渲染 / 协议 / 测试”拆分，不按行数机械切块。
- `workbench.rs` 只保留 `Workbench` 状态与少量跨模块协调。
- UI 渲染函数迁入 `*_view.rs` 或 `render/` 子模块。
- 纯逻辑迁入 `omp-core` 或独立 `*_state.rs` / `*_actions.rs`。
- 每个文件目标不超过 1500 行；复杂渲染文件不超过 2000 行。

**建议模块边界**

```text
desktop-gpui/src/
  workbench/
    mod.rs          # Workbench 状态、构造、跨模块协调
    session.rs      # 会话打开、关闭、切换、别名
    queue.rs        # 本地队列、编辑、合并、出队
    dialogs.rs      # 弹窗状态与提交
    stats.rs        # 用量、上下文、账本刷新
    render.rs       # 顶层布局与子模块装配
  sidebar/
    mod.rs
    model.rs        # 分组、排序、过滤、预览
    actions.rs      # 右键菜单、批量、归档、标签
    render.rs       # 侧栏渲染
    schedule.rs     # 定时任务卡片与编辑器
  transcript/
    mod.rs
    message.rs      # 用户/助手消息
    tool.rs         # 工具卡与工具组
    markdown.rs     # Markdown、代码块、路径、图片
    scroll.rs       # 虚拟列表、跟随尾部、跳转
  session_actor/
    mod.rs
    command.rs
    update.rs
    rpc.rs
    history.rs
    recovery.rs
    cross_session.rs
```

**验收标准**

- 4 个文件均降到 2000 行以内。
- 拆分前后窗口测试、core 测试全绿。
- 跨模块只通过明确 struct/enum 交互，不出现循环引用。

**工作量**：8–12 人日，建议分 4 个独立 PR。

---

### P1-2 收敛错误处理

**问题**

- 生产 Rust 中约 210 个 `unwrap`、97 个 `expect`、1 个 `panic!`。
- 进程启动、RPC、文件写入、配置保存等边界不宜 panic。

**具体动作**

1. 按风险分级清理：
   - P0：进程启动、RPC 发送、文件原子写、配置保存、更新安装。
   - P1：UI 事件处理、模型切换、Git 操作、会话恢复。
   - P2：纯展示函数和测试代码。
2. 为错误添加上下文：
   - `tab_id`、`session_id`、命令名、路径、阶段。
   - 用户可见错误保持中文，日志保留英文键值。
3. 对 `unwrap_or_default` 保持克制：配置损坏不能被静默当成空配置覆盖。
4. 对 `expect` 增加明确前置条件注释；无法证明时改为 `Result`。
5. 引入 `thiserror` 仅用于 core 内部错误枚举，边界统一转 `String`，符合现有约定。

**验收标准**

- P0 路径生产代码 `unwrap/expect/panic` 清零。
- 配置损坏、RPC 超时、进程不存在均有可恢复错误。
- 新增错误路径至少一个单元测试。

**工作量**：5–7 人日。

---

### P1-3 建立性能预算与基准

**问题**

- 原生 GPUI 有性能潜力，但当前没有持续基准。
- 安装包和 exe 体积大于 Tauri 版。
- 长会话、大工具输出、多会话并发缺少量化验收。

**建议预算（需用首轮基线校准）**

| 指标 | 建议目标 |
|---|---|
| 冷启动到可交互 | P50 < 1.5s，P95 < 3s |
| 空闲内存 | < 150 MB |
| 单会话 1000 条消息 | < 300 MB |
| 10 个会话并发 | < 800 MB |
| 长会话滚动 | 60 FPS，无持续 ResizeObserver 循环 |
| 10 MB 工具输出 | 不阻塞 UI，不触发进程退出 |
| Windows 安装包 | < 20 MB |
| release exe | < 55 MB |

**实施方式**

1. 新增 `scripts/gpui-perf-baseline.mjs` 或独立 bench 二进制。
2. 固定 fixture：
   - 1000 条消息会话；
   - 10 MB 工具输出；
   - 10 个项目 / 50 个会话；
   - 100 次模型切换。
3. 记录启动、内存、CPU、帧时间、安装包体积。
4. CI 只跑快速 smoke；完整基准每周运行并保存趋势。
5. 超预算时阻断 release，而不是事后解释。

**验收标准**

- 连续 4 周无性能回退。
- 长会话与大输出场景有自动回归。
- 体积优化项可量化：依赖裁剪、资源压缩、LTO/codegen 配置。

**工作量**：4–6 人日。

---

### P1-4 明确平台策略

**问题**

- 工具链固定 Windows MSVC，CI 仅 Windows。
- 非 Windows 分支存在大量空实现：打开目录返回 `Ok`、单实例不限制、性能读数为空。
- 这会造成“代码可编译，但功能不可用”的假支持。

**决策选项**

**方案 A：Windows-only（推荐短期）**

- README、CI、发布页明确只支持 Windows。
- 非 Windows 分支改为明确 `Err("当前平台暂不支持")`。
- 移除或隔离无法验证的平台代码。
- 集中资源打磨 Windows 体验。

**方案 B：Windows + Linux**

- 增加 Linux runner。
- 实现 `open_path`、`open_terminal`、单实例、托盘、性能采样。
- 修复 `wt.exe`、PowerShell、DPAPI、Job Object 等平台假设。
- 建立 Linux deb 包与自动更新。

**方案 C：Windows + Linux + macOS**

- 需要完整平台适配层和 GPUI kit 的 macOS 验证。
- 不建议在当前阶段投入。

**验收标准**

- 形成 ADR 决策并写入 README。
- 不支持的平台不再静默成功。
- CI 覆盖所有声明支持的平台。

**工作量**：方案 A 1–2 人日；方案 B 8–12 人日；方案 C 单独排期。

---

### P1-5 收敛真机 QA

**问题**

- 35 项待测，8 blocked，14 项核心回归。
- blocked 项长期不处理会变成“永久未知”。

**具体动作**

1. 将 QA 分为三类：
   - 核心回归：会话、审批、设置、Git、终端、工作流。
   - 平台能力：托盘、悬浮球、远程、安装包。
   - 低频功能：市场、订阅、OAuth、诊断。
2. 核心回归全部自动化或半自动化。
3. blocked 项在 2 周内给出结论：
   - 修复并转 pending；
   - 明确降级；
   - 或从产品范围移除。
4. 安装包验收独立流程：
   - 全新安装；
   - 覆盖升级；
   - 测试包与正式包并存；
   - 卸载后数据保留策略。

**验收标准**

- pending ≤ 5。
- blocked = 0，或每项有书面结论。
- 核心回归每版本自动复测。

**工作量**：4–6 人日，不含真实设备等待时间。

---

## 5. P2：功能收口（7–12 周）

### P2-1 核心功能影子验收

**目标**

把 `partial` 项按主题批量转为 `migrated`，优先顺序：

1. 主页与欢迎态。
2. 新建会话与输入栏。
3. 会话消息流、工具卡、审批、队列。
4. 设置中心。
5. Git / 文件 / 终端。
6. 工作流与定时任务。

**执行方式**

- 每个主题建立 expected trace 集。
- 每个 PR 必须附带 actual trace 和 compare 报告。
- 只有全部交互点、命令/RPC、持久化、磁盘状态一致，才能标 `migrated`。
- 对纯 GPUI 无法等价的能力，保持 `degraded` 并写清用户可见替代行为。

**验收标准**

- 核心主题 `migrated + degraded` 占比 > 80%。
- `todo` 全部有明确处置。
- 不再出现“按钮画出来但点击无行为”。

**工作量**：10–15 人日，按主题分批。

---

### P2-2 远程能力决策

**现状**

- 远程 relay 仅读配置，未真正接通。
- Hermes 网关未迁移。
- 浏览器预览降级为外部打开。
- 会话同步只有配置与手动动作，无后台定时推送。

**建议**

1. 短期：明确 GPUI 版不支持手机远程控制，UI 直接说明，不与 Tauri 混淆。
2. 中期：若产品需要，优先迁移：
   - SSH 远程项目；
   - 会话同步；
   - relay 出站连接；
   - Hermes ticket 通道。
3. 浏览器预览：
   - 保留外部浏览器打开；
   - 或接入系统 WebView，但需评估体积、内存和平台差异。

**验收标准**

- 每个远程能力要么真实可用，要么明确降级。
- 不在设置页展示“已启用但实际未运行”的开关。

**工作量**：决策 1 人日；relay 8–12 人日；Hermes 8–12 人日。

---

### P2-3 凭据、分享与插件能力收口

**待办**

- `omp auth` / `omp secrets` 宿主层已完成，UI 未接。
- 分享仍以复制 jsonl 为主，无独立加密链接按钮。
- `plugin doctor`、技能发布/搜索未接。
- `omp commit` 未接入 AI 提交说明生成。

**建议优先级**

1. `omp secrets` / `omp auth`：先完成安全评审，再决定是否做 UI。
2. 分享：优先接 `/share` 的加密链接回显，不重复实现加密协议。
3. 插件：`plugin doctor` 价值高，优先于市场搜索。
4. `omp commit`：若 Git 面板已有提交说明生成，可暂缓。

**验收标准**

- 凭据不出现在命令行、日志、审计和截图中。
- 分享失败有明确错误，不静默退回复制文件。
- 插件安装/卸载/doctor 均有真实 CLI 回归。

**工作量**：6–10 人日。

---

### P2-4 文档与证据治理

**问题**

- 交接文档仍写旧分支 `gpui-new` 和旧基线。
- 部分截图与 Tauri 版哈希完全相同，容易被误认为 GPUI 实机证据。
- 文档中字段数、能力数存在 151/155、72/75 等漂移。

**具体动作**

1. 更新 `docs/gpui-session-handoff.md`：
   - 当前分支 `main`；
   - 当前版本；
   - 当前阻塞；
   - 下一批任务。
2. 截图分为：
   - `reference/`：Tauri 参考图；
   - `evidence/`：GPUI 实机截图；
   - `fixtures/`：合成测试截图。
3. 所有文档数字由脚本生成或校验，禁止手写静态统计。
4. README 增加“支持平台 / 已知降级 / 当前阶段”。
5. 为关键架构建立 ADR：
   - core/UI 边界；
   - actor 模型；
   - 平台策略；
   - 更新验签；
   - 远程能力范围。

**验收标准**

- 文档不再出现旧分支、旧版本、旧字段数。
- 每张 GPUI 证据图可追溯到测试运行。
- 新开发者可按文档完成首次构建和测试。

**工作量**：2–3 人日。

---

### P2-5 依赖与供应链治理

**问题**

- `my-gpui-kit`、`my-gpui-shell` 来自同一 Gitee git tag，属于关键单点。
- Node 脚本无依赖是优点，但发布工具链仍依赖本机 NSIS、Rust 工具链和外部脚本。

**具体动作**

1. 生成 SBOM：
   - Rust crate 清单；
   - git 依赖 commit；
   - NSIS 版本；
   - Node 脚本哈希。
2. 为关键 git 依赖记录 commit hash 和升级说明。
3. 建立离线构建验证：
   - `cargo fetch --locked`；
   - `cargo build --release --locked --offline`；
   - 测试包构建。
4. 评估将 `my-gpui-kit` 的稳定 commit 镜像到第二来源。
5. 发布产物增加 provenance 或构建元数据。

**验收标准**

- 干净环境可按文档离线构建。
- 依赖升级可回滚。
- 关键依赖有第二来源或明确风险说明。

**工作量**：3–5 人日。

---

## 6. 里程碑建议

| 里程碑 | 时间 | 交付物 |
|---|---|---|
| M0：Baseline 冻结 | 第 1 周 | clean worktree、测试失败清单、警告基线 |
| M1：可发布 | 第 2 周 | 全量测试全绿、CI 门禁、更新验签、安装包 smoke |
| M2：可维护 | 第 4–6 周 | 4 个上帝文件拆分、P0 错误路径清零、性能预算 |
| M3：可替代 | 第 8–10 周 | 核心主题影子验收、QA pending ≤ 5、平台决策落地 |
| M4：可演进 | 第 12 周 | 文档证据净化、依赖治理、远程能力范围冻结 |

---

## 7. 风险与对策

| 风险 | 影响 | 对策 |
|---|---|---|
| 并发修改工作树 | 编译阻断、验收结果失真 | 固定 baseline，单人写入，PR 隔离 |
| 为拆而拆 | 模块更碎、跨文件跳转成本上升 | 按职责拆，不按行数拆；保持向后兼容 |
| 只追 warning 数字 | 盲目 `allow` 掩盖问题 | warning 分类治理，禁止无理由 `allow` |
| 影子验收过度设计 | 驱动开发耗时超过功能开发 | 先做 5 条 MVP，再逐步扩展 |
| Windows-only 长期化 | 限制用户群 | 形成书面决策，明确降级，不伪装支持 |
| 远程功能拖累主线 | 核心功能延期 | 远程独立专项，不阻塞 GPUI 主线毕业 |
| 性能预算过严 | 频繁误报 | 首轮先测基线，再定目标 |
| 发布安全链拖延 | 更新风险 | P0 优先完成 ed25519 验签与回滚 |

---

## 8. 明确不做

- 不为“跨平台”而跨平台：没有真实 CI 和平台适配就不声明支持。
- 不重写 core：保留 `omp-core` 与 actor 模型，只做边界收敛。
- 不追求像素级复刻：行为、命令、持久化一致优先。
- 不一次性清除所有 `partial`：按主题验收，逐批转 `migrated`。
- 不用 `allow` 堆掉 warning：必须修根因或书面豁免。
- 不让 GPUI 与 Tauri 长期对等迭代：GPUI 是替代候选，不是第二条永久产品线。

---

## 9. 实施顺序速查

```text
第 1 周
├─ 固定 clean baseline
├─ 复现并分类全部失败测试
├─ 建立 warning 基线
└─ 确定 Windows-only / 跨平台路线

第 2 周
├─ 修复 core / window 测试
├─ CI 加 fmt + clippy + test + package smoke
├─ 更新包 ed25519 验签
└─ 5 条影子验收 MVP

第 3–6 周
├─ 拆分 workbench / sidebar / transcript / session_actor
├─ P0 错误路径清零
├─ 性能基准与预算
└─ QA blocked 全部结论化

第 7–12 周
├─ 核心主题影子验收
├─ 远程能力范围冻结
├─ 文档与证据治理
└─ GPUI 替代 Tauri 毕业评审
```

---

## 10. 毕业评审检查表

### 工程

- [ ] clean baseline 可复现。
- [ ] fmt / clippy / test / scripts 全绿。
- [ ] 无核心测试 skip。
- [ ] warning = 0。
- [ ] 4 个上帝文件均 < 2000 行。

### 功能

- [ ] 主页、新建会话、会话、设置、Git、文件、终端、工作流完成影子验收。
- [ ] 核心交互无空按钮、无静默降级。
- [ ] `partial` 项有明确剩余差异。
- [ ] `todo` 项有处置结论。

### 质量

- [ ] 核心测试连续 3 次通过。
- [ ] 长会话、大输出、多会话基准达标。
- [ ] 真机 QA pending ≤ 5，blocked = 0。
- [ ] 安装包全新安装、覆盖升级、回滚、卸载通过。

### 安全

- [ ] 更新包 ed25519 验签。
- [ ] 凭据、日志、审计、截图无泄漏。
- [ ] 应用控制权限与确认无回归。
- [ ] 远程能力要么真实可用，要么明确降级。

### 平台与文档

- [ ] 支持平台书面明确。
- [ ] 非支持平台不再静默成功。
- [ ] README、交接文档、版本、字段数、能力数一致。
- [ ] 参考图与 GPUI 实机证据分离。

---

## 11. 最终建议

GPUI 版不需要推倒重来。当前架构方向、core/UI 分层、actor 模型、增量 TranscriptStore 和应用控制体系都值得保留。真正需要的是：

1. **先把交付状态做稳**：测试、CI、验签、安装包。
2. **再把复杂度降下来**：拆分上帝文件、清理错误处理、建立性能预算。
3. **最后把功能证据补齐**：影子验收、真机 QA、文档净化。

只要按 P0 → P1 → P2 推进，GPUI 版有机会在 8–12 周内从“高潜力替代候选”变成“可默认交付的原生版本”。
