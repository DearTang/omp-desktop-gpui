# GPUI 版本开发会话交接

> 整理时间：2026-12-20  
> 当前分支：`gpui-new`  
> 当前基线提交：`9906b6f`（`feat(settings): 设置中心重设计规范与字段元数据表`）  
> 本文用途：接续当前 GPUI 开发，区分已完成实现、未完成验收、未提交改动和下一步操作。

## 1. 当前结论

GPUI 设置中心的默认值、可靠性、上下文与记忆、提示词与人格四页已完成主要实现。可靠性执行链、上下文文件保存、人格与项目记忆保存均已有代码和自动验证。

尚未完成的核心事项是 `@pending` 会话绑定的真实 UI 端到端验收：保存函数回归测试通过，但真实窗口输入后 `bySession` 仍为空。因此 `docs/manual-qa.json` 中的 `QA-076` 如实保持 `blocked`，不能标记通过。

当前尚未提交、推送、打 tag 或打包；工作树同时包含旧 Tauri 版本改动和新增 GPUI 目录，不能整体提交。

## 2. 已完成部分

### 2.1 GPUI 设置中心

- 通用与外观设置、字段搜索跳转、代理配置与连接测试、桌面会话过滤。
- 默认值设置：对话模式、智能计划、极速模式，支持保存、重启恢复和新会话生效。
- 可靠性设置：自动重试、空回合继续、错误码、拦截规则、重试次数与间隔、模型降级、恢复原模型、自动切换规则。
- 可靠性运行时：错误去重、重试预算、取消、网络错误降级、自定义降级链、不可用时间窗口、恢复探测与自动切回。
- 上下文与记忆设置：用户级和项目级上下文文件、编辑保存、冲突检测、备份列表。
- 提示词与人格：提示词管理、人格新增/保存/启停/默认人格/会话绑定、项目记忆与路径护栏。
- 人格加载兼容：未知来源按 `manual` 修复，缺失 `enabled` 按启用处理，清理悬空引用。
- 新会话注入：临时 ID 领取 `@pending` 记忆与护栏，人格仅消费一次；手动新会话不继承无人值守默认人格。
- 旧配置兼容：可靠性旧别名迁入规范字段，未知字段保留，损坏文件拒绝覆盖。
- 修复可靠性草稿被通用事件尾部覆盖。
- 上下文与提示词页仅渲染自定义面板，不再重复渲染旧占位字段。
- 会话绑定保存时读取当前控件值，避免未收到 `Change` 事件时使用空草稿。

### 2.2 自动验证

最后一轮代码验证结果：

| 验证项 | 结果 |
| --- | --- |
| `cargo test -p desktop-gpui --lib --offline` | 131 项通过 |
| `cargo test -p desktop-gpui --test status_window --offline` | 10 项通过 |
| `cargo test -p omp-core --offline` | 287 项通过，8 项忽略 |
| `cargo build -p desktop-gpui --offline` | 成功 |

构建使用：

```bash
CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo build -p desktop-gpui --offline
```

### 2.3 真实窗口已观察

在项目内隔离 `HOME / APPDATA / LOCALAPPDATA` 下实际完成：

- 四页导航、字段和页签渲染。
- 可靠性开关点击后保存，`settings.json` 中 `retryEnabled=true`。
- 用户 `AGENTS.md` 正文通过界面保存，并自动维护 `@AGENTS.evolved.md` 导入行。
- 人格保存后出现在人格列表。
- QA 项目记忆保存后出现在项目列表，并写入 `ompdesktop-session-memories.json`。
- 提示词、人格、记忆与护栏页签实际切换。

最终截图：

- `docs/screenshots/gpui-settings-reliability.png`
- `docs/screenshots/gpui-settings-context.png`
- `docs/screenshots/gpui-settings-personas.png`
- `docs/screenshots/gpui-settings-memories.png`

## 3. 未完成内容

### P0：`@pending` 会话绑定真实 UI 未落盘

已观察：

- 项目记忆本身能保存。
- `PromptsPanel::save_binding` 会读取当前输入控件值。
- 回归测试 `binding_save_reads_current_editor_values_without_change_event` 通过。
- 真实窗口输入 `@pending` 和记忆 ID 后点击「保存会话绑定」，`bySession` 仍为 `{}`。

当前不能据此认定根因。需继续确认：

1. UIA 输入是否进入目标 GPUI 控件，并改变实际编辑器值。
2. 输入事件是否被 `programmatic` 标志或订阅时序忽略。
3. 保存按钮点击是否真正调用 `save_binding`。
4. `save_binding` 读取到的会话 ID 与绑定 ID 是什么。
5. `prompt_data::set_session_memories` 是否收到非空 ID，写入结果是否成功。

不要仅重复点击或重复读取同一文件；应先在输入订阅、保存函数和持久化边界取得一次完整证据。

### P1：文档与发布收尾未完成

- `docs/manual-qa.json` 已登记 `QA-076`，状态为 `blocked`。
- `docs/15-manual-qa.md` 仍显示 19 项，尚未包含 `QA-076`，需要运行项目既有的真机清单同步命令。
- `RELEASE_NOTES_STAGING.md` 尚未追加本次四页功能与修复条目。
- `progress.md`、`task_plan.md` 尚未记录本轮最终验证和剩余阻塞。
- 临时验收脚本尚未清理：
  - `scripts/gpui-four-pages-launch.ps1`
  - `scripts/gpui-four-pages-uia.ps1`
  - `scripts/gpui-four-pages-capture.ps1`
- `.qa-gpui-four-pages/` 是忽略的隔离夹具目录，可在证据保存后清理。

### P1：真机验收未完成

- 尚未做安装包内验收。
- 可靠性规则只验证了页面配置保存和自动测试，尚未逐项验证真实模型失败、重试、降级和恢复行为。
- 对话模式的 `MySelect` 实际选择仍受测试工具限制，未完成真实选择与重启保持验证。
- `QA-076` 的绑定端到端验收未通过。
- 当前登记版本与运行版本同为 `2.15.3`。按项目规则，同版本正式构建不能仅凭开发构建标记 `passed`；后续需使用合规测试包或更高登记版本完成正式验收。

### P2：提交与发布未完成

- 未提交 GPUI 代码。
- 未推送分支。
- 未创建 tag。
- 未打包或发布安装包。
- 当前工作树包含大量既有 Tauri 修改，不能使用全量 `git add`。

## 4. 后续实施计划

### 阶段一：定位并修复 `@pending` 绑定

目标：真实 UI 输入后，`@pending` 与记忆 ID 能写入 `bySession`，且新会话消费后仅生效一次。

步骤：

1. 在隔离窗口复现一次，记录点击前后输入控件值、草稿值和 `save_binding` 调用证据。
2. 修复真实根因，不绕过输入事件，也不直接改写状态文件冒充 UI 成功。
3. 保留或扩展现有回归测试，使其覆盖实际消费者路径。
4. 重新验证新会话领取、人格单次消费和已有目标不覆盖。

### 阶段二：完成四页最终回归

1. 运行桌面 crate 单元测试和窗口测试。
2. 运行 `omp-core` 测试。
3. 重新构建 `desktop-gpui`。
4. 重启隔离窗口，复验可靠性保存、上下文编辑、人格保存、项目记忆保存和会话绑定。
5. 更新最终截图，确认无重复占位行和布局回归。

### 阶段三：同步文档与发布暂存

1. 追加 `RELEASE_NOTES_STAGING.md` 条目。
2. 更新 `progress.md` 和 `task_plan.md`。
3. 使用项目既有命令同步 `docs/15-manual-qa.md`，不要手改生成文件。
4. 核对 `docs/manual-qa.json` 可解析，QA 编号、状态、版本与证据一致。
5. 按真实结果更新 `QA-076`；未通过就继续保留 `blocked`。

### 阶段四：清理与交付

1. 保存必要证据后删除本次临时验收脚本和隔离夹具。
2. 核对最终工作树，不误删用户或其他会话的既有修改。
3. 使用选择性提交，只提交本次 GPUI 改动和对应文档。
4. 推送前再次核对分支和远端。
5. 需要发布时再执行打包流程，不提前打 tag。

## 5. 主要文件与入口

| 用途 | 文件 |
| --- | --- |
| GPUI 应用外壳 | `desktop-gpui/src/app.rs` |
| GPUI 工作台 | `desktop-gpui/src/workbench.rs` |
| 会话 actor 与可靠性执行链 | `desktop-gpui/src/session_actor.rs` |
| 重试、降级、自动切换纯逻辑 | `desktop-gpui/src/reliability.rs` |
| 设置状态与保存事件 | `desktop-gpui/src/settings/state.rs` |
| 设置页字段渲染 | `desktop-gpui/src/settings/view.rs` |
| 可靠性配置与校验 | `desktop-gpui/src/settings/reliability.rs` |
| 设置持久化与旧配置迁移 | `desktop-gpui/src/settings/store.rs` |
| 上下文文件面板 | `desktop-gpui/src/settings/context_view.rs` |
| 提示词、人格、记忆面板 | `desktop-gpui/src/settings/prompts_view.rs` |
| 新会话人格/记忆注入 | `desktop-gpui/src/session_prompt.rs` |
| 人格、提示词、记忆底层存储 | `omp-core/src/prompt_data.rs` |
| 上下文文件底层读写 | `omp-core/src/context_files.rs` |
| 窗口测试 | `desktop-gpui/tests/status_window.rs` |
| QA 清单 | `docs/manual-qa.json` |
| 生成的 QA Markdown | `docs/15-manual-qa.md` |

## 6. 验证命令

```bash
cargo fmt --manifest-path Cargo.toml

CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo test -p desktop-gpui --lib --offline
CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo test -p desktop-gpui --test status_window --offline
CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo test -p omp-core --offline
CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo build -p desktop-gpui --offline
```

文档检查：

```bash
jq empty docs/manual-qa.json
```

## 7. 风险与执行约束

- 工作树包含旧 Tauri 与 GPUI 两套改动，提交必须按路径筛选。
- `desktop-gpui/`、`omp-core/` 当前是未跟踪目录，不要在未核对内容前整体加入暂存区。
- 不覆盖用户真实配置；验收使用隔离目录和夹具。
- 不复制、不读取真实凭据。
- 不因回归测试通过就把真实 UI 验收标记为通过。
- 不修改 `docs/15-manual-qa.md` 生成内容；使用项目同步命令。
- 未确认安装包验收前，不宣称可发布。
- 清理临时文件时只删除本会话产生的脚本与夹具，不处理其他未跟踪文件。

## 8. 建议接续顺序

1. 先解决 `@pending` 真实 UI 绑定问题。
2. 再跑四页最终回归与真实窗口复验。
3. 然后同步 QA、发布暂存和进度记录。
4. 最后清理临时产物并进行选择性提交。
5. 发布另行确认，不在本轮自动执行。
