# ompDesktop-GPUI 项目说明（Agent 上下文）

## 项目定位

OMP Desktop 的 GPUI 原生实现，独立仓库（`F:/personalProject/ompDesktop-GPUI`），
与 Tauri 版 `F:/personalProject/ompDesktop` 同级、互不依赖。不再通过分支开发 GPUI 版本。

## 关键约定

- 版本号唯一来源：`desktop-gpui/Cargo.toml`（`build.rs` 读取注入 `OMP_APP_VERSION` /
  `OMP_APP_IDENTIFIER` / `OMP_APP_TITLE`，`OMP_BUILD_CHANNEL=test` 时加 `-test` 后缀并切 `.test` 标识）。
- 应用标识 `com.argustang.ompdesktop` 与 Tauri 版共享 `~/.omp` 配置与会话数据。
- 设置字段元数据：`desktop-gpui/src/settings/settings-fields.json`（`build.rs` 校验
  version=1 / domains=6 / pages=35 / fields=150 后规范化输出到 `OUT_DIR`）。
- `omp-core/src/remote_host.rs` 通过 `include_str!("../../omp-recommended.json")` 内嵌建议 omp 版本。
- 真机测试：`docs/manual-qa.json` 是真相，`docs/15-manual-qa.md` 由
  `pnpm test:manual:sync` 生成，勿手改 Markdown。
- 测试包打包：`pnpm gpui:build:test`（`scripts/package-gpui-test.mjs`，产物 `artifacts/gpui-test/`）。
- 脚本单测：`pnpm test:scripts`。

## 文档导航

- `docs/23-gpui-migration-method.md` — 迁移方法与影子验收。
- `docs/20-gpui-feature-inventory.md` / `docs/gpui-inventory.json` — 特性盘点（冻结快照，生成脚本未迁入）。
- `docs/18-home-behavior-baseline.md`、`docs/21-gpui-new-session-baseline.md`、`docs/22-gpui-session-baseline.md` — 主题行为基线。
- `docs/gpui-feature-status.json` — 特性状态台账。
- `docs/gpui-session-handoff.md` — 会话交接记录。
