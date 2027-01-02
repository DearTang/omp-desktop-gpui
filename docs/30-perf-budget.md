# 30 · 性能预算与基线

> 对应：[28 优化计划](./28-gpui-optimization-plan.md) §4 P1-3
> 测量脚本：`scripts/gpui-perf-baseline.mjs`；预算：`scripts/gpui-perf-budget.json`；基线：`docs/perf-baseline.json`

## 测量方式

```bash
node scripts/gpui-perf-baseline.mjs            # 打印当前测量值
node scripts/gpui-perf-baseline.mjs --write    # 更新 docs/perf-baseline.json
node scripts/gpui-perf-baseline.mjs --check    # 对照预算，超预算失败（CI package-test job 使用）
```

- 体积：`target/release/desktop-gpui.exe`（target 目录由 `cargo metadata` 解析）与 `artifacts/gpui-test/` 下最新版本的 zip / setup 安装包。
- 冷启动：新进程执行 `desktop-gpui.exe control --action control.capabilities`，重复 3 次取中位数（CLI 启动到返回能力目录的耗时，不含 UI 窗口初始化）。
- 完整基准（UI 冷启动到可交互、空闲内存、长会话滚动帧率、10 MB 工具输出）尚未自动化，见下方「未自动化项」。

## 当前基线（2027-01-02，`desktop-gpui 2.24.0`）

| 指标 | 实测 | 预算（防回退） | 目标（docs/28） |
| --- | --- | --- | --- |
| release exe | 81,402,880 B（77.6 MiB） | ≤ 85,500,000 B | < 55 MB |
| 测试包 zip | 24,501,507 B（23.4 MiB） | ≤ 26,000,000 B | < 20 MB |
| 测试包 setup | 24,545,620 B（23.4 MiB） | ≤ 26,000,000 B | < 20 MB |
| CLI 冷启动（中位数） | 90 ms（样本 74 / 90 / 93） | ≤ 3000 ms | — |
| UI 冷启动到可交互 | 未测量 | — | P50 < 1.5s |
| 空闲内存 | 未测量 | — | < 150 MB |
| 单会话 1000 条消息 | 未测量 | — | < 300 MB |
| 10 会话并发 | 未测量 | — | < 800 MB |
| 长会话滚动帧率 | 未测量 | — | 60 FPS |

预算 = 当前基线 + 约 5% 余量，用于阻断回退；目标值是后续优化方向，未达成前不阻断。

## 与目标的差距与优化方向

- **exe 77.6 MiB → 目标 < 55 MB**：2027-01-02 文件预览高亮引入 `my-gpui-kit` 的 8 个 tree-sitter 语法包（rust/typescript/javascript/python/toml/bash/markdown/diff），exe 由 68.9 MiB 增至 77.6 MiB，预算按「基线 + 5% 余量」由 76,000,000 B 调至 85,500,000 B（功能代价，非回归）。release profile 已开 `lto = "thin"`、`codegen-units = 16`、`strip = true`；可尝试 `lto = "fat"`、`opt-level = "z"` 或 `"s"`、`panic = "abort"`（需评估崩溃可观测性）、依赖特性裁剪（`windows` / `windows-sys` 特性、`my-gpui-kit` features `syntax-*` 语言包按需、`speech` 按需）。
- **测试包 23.4 MiB → 目标 < 20 MB**：随 exe 体积下降自然收敛；NSIS 压缩参数可再调。
- **UI 冷启动 / 内存 / 长会话 / 大输出**：需要真实启动窗口的基准（`--with-ui` 类参数或独立 bench 二进制），在有人值守的机器上跑并保存趋势；CI 只保留体积与 CLI 冷启动 smoke。

## 未自动化项

- UI 冷启动到可交互时间（启动进程 + 轮询 `control.status` 可用）。
- 空闲内存 / 多会话内存（进程工作集采样）。
- 1000 条消息会话 fixture、10 MB 工具输出、10 个项目 50 会话、100 次模型切换的帧时间与 CPU。
