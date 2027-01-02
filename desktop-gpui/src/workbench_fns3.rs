use super::*;

impl Workbench {
    pub(crate) fn side_ui_key_for_active(&self) -> String {
        self.active_id
            .clone()
            .unwrap_or_else(|| WELCOME_SIDE_UI_KEY.to_string())
    }

    /// 把当前右侧面板状态写进 `SessionUiRegistry` 的指定会话键。
    pub(crate) fn persist_side_ui_to(&mut self, key: &str) {
        if key.is_empty() {
            return;
        }
        let mut panels = self.side_panel_tabs.clone();
        if let Some(panel) = self.side_panel {
            if !panels.contains(&panel) {
                panels.push(panel);
            }
        }
        panels.sort_by_key(|panel| {
            SidePanel::ALL
                .iter()
                .position(|item| item == panel)
                .unwrap_or(usize::MAX)
        });
        panels.dedup();
        let tabs = panels
            .iter()
            .map(|panel| panel.key().to_string())
            .collect::<Vec<_>>();
        let active = self.side_panel.map(|panel| panel.key().to_string());
        let state = self.session_ui.get_or_insert(key);
        if state.side_tabs == tabs && state.side_tab == active {
            return;
        }
        state.side_tabs = tabs;
        state.side_tab = active;
    }

    pub(crate) fn persist_side_ui(&mut self) {
        let key = self.side_ui_key.clone();
        self.persist_side_ui_to(&key);
    }

    pub(crate) fn restore_side_ui_from(&mut self, key: &str) {
        let state = self.session_ui.get_or_insert(key).clone();
        self.side_panel_tabs = state
            .side_tabs
            .iter()
            .filter_map(|key| SidePanel::from_key(key))
            .collect();
        self.side_panel = state.side_tab.as_deref().and_then(SidePanel::from_key);
        self.sort_side_panel_tabs();
        if let Some(panel) = self.side_panel {
            if !self.side_panel_tabs.contains(&panel) {
                self.side_panel_tabs.push(panel);
                self.sort_side_panel_tabs();
            }
        }
    }

    /// 切会话/回欢迎态时同步右侧面板状态：旧会话状态存回注册表，新会话恢复自己的。
    pub fn sync_side_ui(&mut self) {
        let key = self.side_ui_key_for_active();
        if key == self.side_ui_key {
            return;
        }
        self.persist_side_ui();
        self.side_ui_key = key;
        let current = self.side_ui_key.clone();
        self.restore_side_ui_from(&current);
    }

    /// 欢迎态只允许项目级面板；远程会话隐藏本地预览。当前激活标签不可用时退回第一个可用已开标签。
    pub fn effective_side_panel(&self) -> Option<SidePanel> {
        let remote = self.is_remote_active();
        let welcome = self.active_id.is_none();
        if let Some(panel) = self.side_panel {
            if panel.allowed_in_scope(remote, welcome) {
                return Some(panel);
            }
        }
        self.side_panel_tabs
            .iter()
            .copied()
            .find(|panel| panel.allowed_in_scope(remote, welcome))
    }

    /// 当前主副窗口布局：(内容框宽度, 副窗口宽度)。副窗口关闭时宽度为 0。
    pub fn side_panel_layout(&self) -> (f32, f32) {
        let side_open = self.effective_side_panel().is_some();
        let frame_width = if self.active_id.is_some() {
            session_frame_width(self.main_width, side_open)
        } else {
            // 欢迎态内容框铺满主区（对齐 Tauri `.workbench-content-frame` 默认 width:100%）。
            self.main_width.max(0.0)
        };
        let side_width = if side_open {
            side_panel_width_px(frame_width, self.side_window_split)
        } else {
            0.0
        };
        (frame_width, side_width)
    }

    /// 打开文件预览：HTML / 视频直接交系统默认程序，其余类型在预览面板内按类型渲染。
    pub fn open_preview_file(&mut self, path: String, cx: &mut Context<Self>) {
        let kind = crate::file_tree_panel::preview_kind(&path, false);
        let exists = std::path::Path::new(&path).is_file();
        self.preview_file = Some((path.clone(), None));
        self.open_side_panel(SidePanel::Preview);
        if exists
            && matches!(
                kind,
                crate::file_tree_panel::PreviewKind::Html | crate::file_tree_panel::PreviewKind::Video
            )
        {
            if let Err(error) = crate::file_tree_panel::open_with_default_app(&path) {
                my_gpui_kit::services::toast_error(cx, error);
            }
        }
        cx.notify();
    }

    /// 打开并激活右侧面板标签：加入已打开集合（按 `SidePanel::ALL` 顺序去重）并设为当前标签。
    pub fn open_side_panel(&mut self, panel: SidePanel) {
        self.sync_side_ui();
        if !self.side_panel_tabs.contains(&panel) {
            self.side_panel_tabs.push(panel);
            self.sort_side_panel_tabs();
        }
        self.side_panel = Some(panel);
        self.persist_side_ui();
    }

    pub(crate) fn sort_side_panel_tabs(&mut self) {
        let rank = |panel: SidePanel| {
            SidePanel::ALL
                .iter()
                .position(|item| *item == panel)
                .unwrap_or(usize::MAX)
        };
        self.side_panel_tabs.sort_by_key(|panel| rank(*panel));
        self.side_panel_tabs.dedup();
    }

    /// 让已打开集合跟上直接写 `side_panel` 的旧调用方：当前标签不在集合里就补进去。
    pub fn sync_side_panel_tabs(&mut self) {
        self.sync_side_ui();
        let mut changed = false;
        if let Some(panel) = self.side_panel {
            if !self.side_panel_tabs.contains(&panel) {
                self.side_panel_tabs.push(panel);
                self.sort_side_panel_tabs();
                changed = true;
            }
        }
        if changed {
            self.persist_side_ui();
        }
    }

    /// 关闭单个标签：关的是当前标签时优先激活右邻，其次左邻；集合空了就收起侧栏。
    pub fn close_side_panel_tab(&mut self, panel: SidePanel) {
        self.sync_side_ui();
        self.sync_side_panel_tabs();
        let Some(index) = self.side_panel_tabs.iter().position(|item| *item == panel) else {
            return;
        };
        self.side_panel_tabs.remove(index);
        if self.side_panel == Some(panel) {
            self.side_panel = self
                .side_panel_tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|left| self.side_panel_tabs.get(left)))
                .copied();
        }
        self.persist_side_ui();
    }

    /// 关闭整个右侧面板窗口：清空已打开集合并收起。
    pub fn close_side_panel_window(&mut self) {
        self.sync_side_ui();
        self.side_panel_tabs.clear();
        self.side_panel = None;
        self.persist_side_ui();
    }

    /// 选中任务 HUD 里的一条 shell 运行：记下选中项并打开「终端」侧栏查看输出
    /// （对齐 Tauri 的右侧终端标签；底部终端坞由顶部工具栏「终端」独立开关）。
    pub fn select_hud_terminal_run(&mut self, id: impl Into<String>) {
        self.focused_hud_run = Some(id.into());
        self.open_side_panel(SidePanel::Terminal);
    }

    /// 选中任务 HUD 里的一个子智能体：记下选中项并打开「子智能体」侧栏。
    pub fn select_hud_agent(&mut self, id: impl Into<String>) {
        self.focused_hud_agent = Some(id.into());
        self.open_side_panel(SidePanel::Agents);
    }

    /// 扩展 `setStatus` 状态入账：按会话 task_id 归一后存入状态卡表。
    pub(crate) fn apply_extension_status(&mut self, task_id: &str, request: &serde_json::Value) {
        let list = self.extension_statuses.entry(task_id.to_string()).or_default();
        crate::extension_widgets::apply_ext_status(list, request);
    }

    /// 扩展 `notify` 提示：只出 info 级 toast，不计入失败横幅。
    pub(crate) fn notify_extension_notice(&self, cx: &mut Context<Self>, text: String) {
        my_gpui_kit::services::toast_info(cx, text);
    }

    /// 停止当前会话里运行中的 shell 工具：发 omp 的 `abort_bash` RPC。
    /// omp 只支持会话粒度中止，不能停单条命令（与 Tauri 版 `session.abortBash()` 同口径）。
    pub fn stop_running_terminal(&self) -> Result<(), String> {
        let task_id = self
            .active_id
            .clone()
            .ok_or_else(|| "没有活动会话，无法停止终端".to_string())?;
        self.actor.send(Command::Rpc {
            task_id,
            command: "abort_bash".into(),
            params: serde_json::json!({}),
            tag: "hud-stop-terminal".into(),
        });
        Ok(())
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default()
}

/// 从失败消息里提取 HTTP 状态码（如 `HTTP 429`），没有则返回 0。
pub(crate) fn failure_code(error: &str) -> u32 {
    let mut rest = error;
    while let Some(index) = rest.find("HTTP ") {
        rest = &rest[index + 5..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(code) = digits.parse::<u32>() {
            if (100..600).contains(&code) {
                return code;
            }
        }
    }
    0
}
pub(crate) fn normalize_thinking_setting(value: &str) -> String {
    omp_core::model_catalog::canonical_thinking_level(value)
        .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
        .unwrap_or_else(|| "medium".into())
}

pub(crate) fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn batch_candidates(sessions: &[SessionMeta], running: &HashMap<String, bool>) -> Vec<String> {
    sessions
        .iter()
        .filter(|session| !running.get(&session.id).copied().unwrap_or(false))
        .map(|session| session.id.clone())
        .collect()
}

pub fn usage_today(stats: &omp_core::usage::UsageStats, today: &str) -> (u64, u64, f64, u64) {
    stats
        .buckets
        .iter()
        .filter(|bucket| bucket.date == today)
        .fold(
            (0, 0, 0.0, 0),
            |(total, messages, cost, reasoning), bucket| {
                (
                    total.saturating_add(bucket.total),
                    messages.saturating_add(bucket.messages),
                    cost + bucket.cost,
                    reasoning.saturating_add(bucket.reasoning),
                )
            },
        )
}

/// 统计刷新防抖（Tauri STATS_REFRESH_DELAY_MS）。
pub(crate) const STATS_DEBOUNCE_MS: u64 = 400;

/// 本会话账本刷新间隔：运行中 1s（增量读新增行），空闲 30s。
pub(crate) fn ledger_interval_ms(busy: bool) -> u64 {
    if busy { 1_000 } else { 30_000 }
}
