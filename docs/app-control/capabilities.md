# GPUI 应用控制能力目录

> 由 `scripts/check-app-control.mjs --write` 从 `docs/app-control/capabilities.json` 生成，请勿手改。

| 能力 | 权限 | 确认 | 执行 | 状态 | 参数 | 返回 | 说明 |
|---|---|---|---|---|---|---|---|
| `sessions.active.list` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.active.send` | write | 否 | job | 可用 | message:string*, tabId:string | 作业号（jobId），完成后通过 control.jobs.get 查询结果 | 主窗动作 |
| `sessions.active.stop` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.active.set_model` | write | 否 | job | 可用 | selector:string*, tabId:string | 作业号（jobId），等待会话回包后通过 control.jobs.get 查询真实结果 | 主窗动作 |
| `sessions.active.set_thinking` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.active.set_mode` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.active.rename` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `prompts.list` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `prompts.save` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `prompts.delete` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `personas.list` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `personas.save` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `personas.delete` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `personas.set_enabled` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `personas.set_active` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `memories.list` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `memories.save` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `memories.delete` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `guardrails.save` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `guardrails.delete` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.memories.bind` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `autoswitch.list` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `autoswitch.save` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `autoswitch.delete` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `autoswitch.set_enabled` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `autoswitch.clear_logs` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `settings.get` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `settings.patch` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.active.branch` | write | 否 | sync | 不可用：当前 GPUI 版本尚未接通 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.active.fork` | write | 否 | sync | 不可用：当前 GPUI 版本尚未接通 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.active.export_html` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.active.continue` | write | 否 | job | 可用 | message:string* | 作业号（jobId） | 主窗动作 |
| `sessions.queue.list` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.queue.enqueue` | write | 否 | job | 可用 | message:string* | 作业号（jobId） | 主窗动作 |
| `sessions.queue.update` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.queue.remove` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.queue.clear` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.sync.state` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.sync.configure` | admin | 是 | sync | 不可用：当前 GPUI 版本尚未接通 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.sync.remote_list` | admin | 是 | sync | 不可用：当前 GPUI 版本尚未接通 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.sync.push_project` | admin | 是 | sync | 不可用：当前 GPUI 版本尚未接通 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `sessions.sync.pull` | admin | 是 | sync | 不可用：当前 GPUI 版本尚未接通 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `memories.clear_project` | admin | 是 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `appearance.get` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `appearance.patch` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `shortcuts.get` | read | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `shortcuts.set` | write | 否 | sync | 可用 | — | 动作执行结果（结构见 app_ui_actions） | 主窗动作 |
| `flows.run_entry` | admin | 是 | job | 可用 | entryId:string*, cwd:string, mode:string, args:string | 作业号（jobId），任务在目标会话执行完成后可查询 | 主窗动作 |
| `control.capabilities` | read | 否 | sync | 可用 | — | 能力目录与协议版本 | 列出全部应用能力、权限、参数与可用状态 |
| `control.status` | read | 否 | sync | 可用 | — | 协议版本、当前权限设置与发现信息（不含令牌） | 查询控制服务状态与安全设置 |
| `control.audit.list` | read | 否 | sync | 可用 | limit:number | 审计记录数组 | 查询最近的审计记录（参数已脱敏） |
| `control.jobs.list` | read | 否 | sync | 可用 | — | 作业记录数组 | 列出控制作业及状态 |
| `control.jobs.get` | read | 否 | sync | 可用 | id:string* | 作业记录 | 查询单个控制作业状态与结果 |
| `control.jobs.cancel` | admin | 是 | sync | 可用 | id:string* | 取消后的作业记录 | 取消尚未开始的排队作业 |
| `control.batch` | admin | 是 | sync | 可用 | calls:array* | 按顺序返回的每个动作结果；失败时返回出错索引与错误 | 原子批量执行多个控制动作；任一失败则回滚数据文件 |
| `control.trash.list` | read | 否 | sync | 可用 | — | 回收站条目数组，含过期时间 | 列出回收站条目（不含恢复数据） |
| `control.trash.restore` | admin | 是 | sync | 可用 | id:string* | 恢复结果 | 从回收站恢复已删除的资源 |
| `control.trash.purge` | admin | 是 | sync | 可用 | id:string* | 清除结果 | 永久清除指定回收站条目 |
| `models.providers.list` | read | 否 | sync | 可用 | — | 供应商数组，apiKey 移除并附带 hasApiKey | 列出供应商（凭据脱敏） |
| `models.providers.get` | read | 否 | sync | 可用 | id:string* | 供应商配置（凭据脱敏） | 读取单个供应商（凭据脱敏） |
| `models.providers.save` | admin | 是 | sync | 可用 | provider:object*, provider.apiKey:string(敏感), expectedRevision:string | 保存结果 {id, saved, revision} | 新建或更新供应商配置；空 apiKey 保留旧值 |
| `models.providers.delete` | admin | 是 | sync | 可用 | id:string*, expectedRevision:string | {id, removed, trashId, revision} | 删除供应商配置（进入回收站，可限时恢复） |
| `models.providers.set_enabled` | admin | 是 | sync | 可用 | id:string*, enabled:boolean*, expectedRevision:string | {id, enabled, revision} | 启用或停用供应商 |
| `models.providers.reorder` | admin | 是 | sync | 可用 | ids:array*, expectedRevision:string | {ids, revision} | 调整供应商顺序 |
| `schedules.list` | read | 否 | sync | 可用 | — | 定时任务状态 | 列出定时任务及运行记录 |
| `schedules.save` | write | 否 | sync | 可用 | task:object*, expectedRevision:string | {id, saved, revision} | 新建或更新定时任务 |
| `schedules.delete` | admin | 是 | sync | 可用 | id:string*, expectedRevision:string | {id, removed, trashId, revision} | 删除定时任务及运行记录（进入回收站，可限时恢复） |
| `schedules.set_enabled` | write | 否 | sync | 可用 | id:string*, enabled:boolean*, expectedRevision:string | {id, enabled, revision} | 启用或停用定时任务 |
| `schedules.run` | admin | 是 | job | 可用 | id:string* | 作业号（jobId） | 立即运行定时任务 |
| `idle_tasks.save` | write | 否 | sync | 可用 | task:object*, expectedRevision:string | {id, saved, revision} | 新建或更新闲时任务（含闲置开关与归档） |
| `idle_tasks.delete` | admin | 是 | sync | 可用 | id:string*, expectedRevision:string | {id, removed, trashId, revision} | 删除闲时任务（进入回收站，可限时恢复） |
| `idle_tasks.run` | admin | 是 | job | 可用 | id:string* | 作业号（jobId） | 立即运行闲时任务（启动会话并自动发送任务） |
| `flows.list` | read | 否 | sync | 可用 | cwd:string | {entries, workflows} | 列出流程库与工作流定义 |
| `flows.save` | write | 否 | sync | 可用 | name:string*, scope:string, cwd:string, definition:object*, expectedRevision:string | {name, path, revision} | 保存工作流定义 |
| `flows.delete` | admin | 是 | sync | 可用 | name:string*, scope:string, cwd:string, expectedRevision:string | {name, removed, trashId} | 删除工作流定义（进入回收站，可限时恢复） |
| `apps.open_url` | write | 否 | sync | 可用 | url:string* | {ok, url}；失败返回中文错误信息 | 用系统默认浏览器打开 http/https 链接并回执结果 |

参数列中 `*` 表示必填，`(敏感)` 表示可经 `--stdin-secret` 传入且不会回显或写入明文审计。
