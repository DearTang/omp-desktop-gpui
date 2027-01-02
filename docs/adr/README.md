# 架构决策记录（ADR）

| 编号 | 决策 | 状态 | 日期 |
| --- | --- | --- | --- |
| [ADR-0001](ADR-0001-core-ui-boundary.md) | core / UI 边界：`omp-core` 无 UI，`desktop-gpui` 只做视图与交互 | 已采纳 | 2027-01-02 |
| [ADR-0002](ADR-0002-actor-model.md) | 会话 actor 模型：独立线程 + `Command`/`Update` 枚举 + 事件泵 | 已采纳 | 2027-01-02 |
| [ADR-0003](ADR-0003-platform-windows-only.md) | 平台策略：仅支持 Windows（x86_64-pc-windows-msvc） | 已采纳 | 2027-01-02 |
| [ADR-0004](ADR-0004-update-signing.md) | 更新包验签：`SHA256SUMS` + ed25519 签名 | 已采纳（已实现） | 2027-01-02 |
| [ADR-0005](ADR-0005-remote-scope.md) | 远程能力范围：SSH 主机与会话同步可用，relay/Hermes 不接入 | 已采纳 | 2027-01-02 |

## 约定

- 文件名 `ADR-NNNN-<slug>.md`，编号递增不复用。
- 每篇记录：背景、决策、后果、现状与剩余缺口。
- 历史编号文档（`docs/29-platform-policy.md` 等）保留指针指向对应 ADR，避免旧引用断链。
- 新决策先写 ADR 再改代码；推翻旧决策时新 ADR 引用旧编号并标注「取代」。
