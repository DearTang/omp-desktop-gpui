# ADR-0003 · 平台策略（仅 Windows）

> 状态：已采纳（2027-01-02）；取代 `docs/29-platform-policy.md` 的正文（原文档保留指针）
> 相关：`docs/28-gpui-optimization-plan.md` §P1-4

## 背景

- `rust-toolchain.toml` 固定 `1.101.0-x86_64-pc-windows-msvc`，CI 只有 `windows-latest`。
- 托盘、单实例互斥量、窗口宿主、DPAPI、Job Object、NSIS 安装包、应用更新验签都存在 Windows 专属实现。
- 代码里曾有多处 `#[cfg(not(windows))]` 空实现/降级：打开目录返回 `Ok(())`、单实例返回空守卫、
  用默认程序打开用 `xdg-open`/`open` 分支——看起来跨平台，实际从未在 CI 编译或运行过。

## 决策

**GPUI 版只支持 Windows（x86_64-pc-windows-msvc）**，其他平台不承诺构建与运行。

1. 文档与 README 以 Windows 为唯一支持平台。
2. **非 Windows 的假成功分支改显式报错**（2027-01-02）：
   - `desktop-gpui/src/app.rs`：`open_path` / `open_in_vs_code` / `open_in_vs_code_path` / `open_terminal`
     非 Windows 返回 `Err("当前平台不支持：…（仅支持 Windows）")`；
   - `desktop-gpui/src/single_instance.rs`：`claim` 非 Windows 记 `log::error!` 并返回 `None`；
   - `desktop-gpui/src/main.rs`：`main()` 开头非 Windows 直接打印「当前平台不支持…」并 `exit(1)`；
   - `desktop-gpui/src/file_tree_panel.rs::open_with_default_app` 非 Windows 返回 `Err`；
   - `desktop-gpui/src/transcript_markdown.rs` 的 `open_with_default_app` / `open_external` / `reveal_in_explorer`
     非 Windows 弹错误提示（`当前平台不支持：…（仅支持 Windows）`）。
3. 仍保留的非 Windows 分支属于真实实现或无害探测（如 `omp-core` 的 `/proc/<pid>` 存活探测、`file_storage` 的
   rename 回退、`omp_env` 的环境报告文本、`perf::process_readings` 返回空列表），**未在 CI 验证**，不作为支持承诺。
4. 不新增 Linux/macOS runner；如需跨平台，按 `docs/28` P1-4 方案 B 单独立项（先补 runner 与平台适配层，再声明支持）。

## 后果

- 非 Windows 运行时会得到明确的中文错误，而不是「看似成功」。
- 非 Windows 分支在 Windows 上不参与编译，改错只能靠代码评审；当前没有 Linux `cargo check` job（本地无法验证
  gpui/wayland 等依赖是否可在 Linux 编译，不引入可能直接失败的 CI）。
- 未来若加 Linux runner，先跑 `cargo check --workspace` 验证非 Windows 分支可编译，再决定是否支持运行。
