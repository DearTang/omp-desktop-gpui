# OMP Desktop GPUI

omp 编码代理桌面客户端的原生 GPUI 实现，独立于 Tauri 版 `ompDesktop` 项目（同目录、同级仓库、各自独立开发）。

## 支持平台

当前版本**只支持 Windows（x86_64-pc-windows-msvc）**，其他平台不在支持范围内。
决策与理由见 `docs/adr/ADR-0003-platform-windows-only.md`（`docs/29-platform-policy.md` 只留指针）。

## 当前状态

- 版本线：`desktop-gpui/Cargo.toml` 的 `package.version`（独立于 Tauri 版）。
- 当前版本 `2.24.0`（唯一来源 `desktop-gpui/Cargo.toml`），处于迁移收口阶段：核心会话/设置/工作台已可用，
  部分能力（远程 relay、Hermes 网关、内嵌浏览器预览等）为已知降级，见
  `docs/23-gpui-migration-method.md` §6 与 `docs/28-gpui-optimization-plan.md`。
- 功能台账与真机 QA 清单：`docs/20-gpui-feature-inventory.md`、`docs/manual-qa.json`。
- 文档总索引：`docs/README.md`（分类、维护方式、维护命令）。

## 结构

- `omp-core/` — 与 UI 无关的会话/进程/文件/计划/统计核心逻辑（库）。
- `desktop-gpui/` — GPUI 原生桌面壳（二进制 `desktop-gpui`）。
- `docs/` — 设计、契约、台账与验收文档（索引 `docs/README.md`；`docs/manual-qa.json` 为真机 QA 真相，`docs/15-manual-qa.md` 由它生成）。
- `scripts/` — 测试包打包、真机测试、影子验收脚本。

## 构建与测试

```bash
cargo build -p desktop-gpui
cargo run -p desktop-gpui --features console # 开发时保留控制台日志
cargo test -p omp-core
cargo test -p desktop-gpui --lib
cargo test -p desktop-gpui --test status_window
```

- 版本号唯一来源：`desktop-gpui/Cargo.toml`（`build.rs` 读取并注入 `OMP_APP_VERSION`）。
- Windows 发布包默认不创建控制台窗口；本地调试可用 `--features console` 查看日志。
- 打包隔离测试包：`pnpm gpui:build:test`（产物在 `artifacts/gpui-test/`，应用标识 `.test`）。
- 打包测试渠道 NSIS 安装包：`pnpm gpui:build:installer`（先出测试包，再用 makensis 生成 `*-setup.exe`；makensis 取 `MAKENSIS` 环境变量或 tauri 缓存的 NSIS，图标用 `desktop-gpui/icons/icon.ico`）。
- 真机测试台账：`pnpm test:manual -- --json`，记录用 `pnpm test:manual -- record ...`，改完 JSON 跑 `pnpm test:manual:sync` 重新生成 Markdown。
- 脚本单测：`pnpm test:scripts`。
- 文档一致性门禁：`pnpm doc:check`。

## 与 Tauri 版的关系

- 应用标识保持 `com.argustang.ompdesktop`（测试包 `com.argustang.ompdesktop.test`），与 Tauri 版共享 `~/.omp` 配置与会话数据。
- 设置字段元数据已内置到 `desktop-gpui/src/settings/settings-fields.json`，此后在本仓维护。
- 迁移方法见 `docs/23-gpui-migration-method.md`，主题行为基线见 `docs/18-*`、`21-*`、`22-*`。
