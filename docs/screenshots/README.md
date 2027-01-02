# 截图目录约定

三类截图分目录存放，避免参考图被误当 GPUI 实机证据：

| 目录 | 内容 | 来源 |
| --- | --- | --- |
| `reference/` | Tauri 版参考截图（旧仓 `docs/screenshots/` 同名图片） | 冻结的 Tauri 版仓库 |
| `evidence/` | GPUI 实机 / 真机 QA 证据截图，由 `docs/manual-qa.json` 的历史记录引用 | 真实 GPUI 窗口 / 测试包运行 |
| `fixtures/` | 合成测试夹具截图（不来自真实运行，仅用于文档示例或影子验收夹具） | 测试脚本生成 |

维护规则：

- 新真机证据放 `evidence/`，文件名以 `gpui-` 开头，并在 `docs/manual-qa.json` 的 `evidence` 文本里写 `docs/screenshots/evidence/<文件名>`。
- 参考图放 `reference/`，只读，不参与 QA 证据判定。
- `fixtures/` 默认留空；有合成图时在文件名里带 `fixture-` 前缀。
