# 29 · 平台支持策略（ADR）

> 决策日期：2026-12-31
> 状态：已采纳（短期）
> 相关：[28 优化计划](./28-gpui-optimization-plan.md) §4 P1-4

## 决策

**GPUI 版当前只支持 Windows（x86_64-pc-windows-msvc）。** 其他平台不在支持范围内，
不承诺构建与运行，代码中的非 Windows 分支仅保持可编译，不保证功能等价。

## 背景

- `rust-toolchain.toml` 固定 Windows MSVC 工具链；CI 只有 `windows-latest`。
- 托盘、单实例互斥量、窗口宿主、DPAPI、Job Object、NSIS 安装包、应用更新验签
  都存在 Windows 专属实现（`windows-sys`、`#[cfg(windows)]`）。
- 代码中虽有 `#[cfg(not(target_os = "windows"))]` 分支，但多数只是空实现或降级
  （例如 `hide_to_tray` 返回 `false`、`window_hwnd` 返回 `None`、单实例不限制），
  未在 CI 中编译或验证，属于「看似支持、实际不可用」。

## 选项

| 方案 | 说明 | 结论 |
|---|---|---|
| A. Windows-only | 文档与 README 明确支持范围；非 Windows 不再宣称可用；集中打磨 Windows | **采纳（短期）** |
| B. Windows + Linux | 需 Linux runner、平台适配层、deb 包与自动更新 | 单独立项，不在本轮 |
| C. Windows + Linux + macOS | 需 GPUI kit 的 macOS 验证与完整平台适配 | 暂不考虑 |

## 后果

- README、发布说明与 issue 模板以 Windows 为唯一支持平台。
- 非 Windows 平台不承诺安装包、自动更新与托盘/单实例等系统集成能力。
- 后续若启动 Linux 支持，按新 ADR 单独立项，并补齐 CI 覆盖与平台测试后再声明支持。
