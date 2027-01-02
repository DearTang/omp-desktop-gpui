# 33 · 凭据（omp secrets）UI 安全评审

> 日期：2027-01-02 · 范围：M4 `omp secrets` 管理面板（list/add/remove）
> 评审结论：**通过（有条件）**——只做 `omp secrets` 的 list/add/remove；`omp auth export/import` 不做。

## 1. 范围

| 能力 | 是否纳入 | 说明 |
| --- | --- | --- |
| `omp secrets list` | 是 | 仅名称 + 更新时间 + 存储位置提示（`parse_secrets_list` 已测，无值） |
| `omp secrets add <name> --stdin` | 是 | 值经 stdin 传入（`omp_cli_run_with_stdin_sync`），不进 argv/进程列表 |
| `omp secrets remove <name>` | 是 | 删除前二次确认；无批量删除 |
| `omp auth export/import` | 否 | 产出明文凭据文件，风险高，登记后续评估 |
| 控制接口暴露 secrets | 否 | `capabilities.json` 不新增 secrets 能力 |

## 2. 评审清单与结论

| # | 检查项 | 结论 | 约束/证据 |
| --- | --- | --- | --- |
| 1 | 密钥值不进入命令行参数 | 通过 | 只调用 `omp secrets add <name> --stdin`，值写 stdin（`omp-core/src/omp_env.rs::omp_secrets_add_sync`） |
| 2 | 密钥值不回显 | 通过 | 输入框不展示值；提交后清空输入；列表只显示名称与时间 |
| 3 | 密钥值不进日志/审计/错误信息 | 通过 | 不 `log::` 打印值；错误只透传 `omp` 退出摘要；控制接口不暴露该能力 |
| 4 | 存储位置明示 | 通过 | 面板显示 `omp secrets list` 的 `storage:` 行（OS keychain / agent.db 加密） |
| 5 | 删除需二次确认 | 通过 | 点击删除进入确认态，确认后才执行 `omp secrets remove` |
| 6 | 名称校验 | 通过 | 仅允许 `[A-Za-z0-9._-]` 且非空（防参数注入与路径穿越） |
| 7 | 不导出明文凭据 | 通过 | 不做 export/import；不做"查看值" |
| 8 | 远程会话 | 不适用 | 凭据为本机 omp 配置，面板不区分会话 |
| 9 | 截图/分享泄露 | 通过 | 面板不渲染值；分享按钮只上传会话文件（不含 secrets） |

## 3. 实现约束（对应代码）

- `omp-core/src/omp_env.rs`：复用 `omp_secrets_list_sync` / `omp_secrets_add_sync`（值走 stdin）/ `omp_secrets_remove_sync` / `parse_secrets_list`（已有单测）。
- `desktop-gpui/src/settings/data_view.rs`：`AppControlPanel` 内新增「凭据（omp secrets）」区：
  - 列表：名称 + 更新时间；删除按钮需二次确认（`secrets_confirm_remove: Option<String>`）。
  - 新增：名称输入 + 值输入（密码模式/不落盘）+ 提交后清空值输入；成功后刷新列表并提示「已保存密钥：{name}」。
  - 错误：直接展示 `omp` 返回的中文错误（不含值）。
- 测试：名称校验纯函数单测；面板渲染与删除确认窗口测试；不执行真实 `omp secrets add`（避免写用户密钥库）。

## 4. 后续（不做）

- `omp auth export/import` UI：若未来要做，必须增加"导出前二次确认 + 明示明文落盘 + 文件权限收紧"，本次不实现。
