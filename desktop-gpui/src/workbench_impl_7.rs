use super::*;
use super::fns::*;

impl Workbench {
    /// 应用整合方案：按分组顺序重建队列（成员图片 / 附件合并到首项），队列已变化则拒绝。
    pub fn apply_queue_merge(&mut self, cx: &mut Context<Self>) {
        match omp_core::queue_edit::apply_merge(
            &self.queue_groups,
            self.queue_revision,
            self.queue_expected_revision,
        ) {
            Ok(merged) => {
                if let Some(active) = self.active_id.clone() {
                    let current: Vec<QueuedPrompt> =
                        self.queues.get(&active).cloned().unwrap_or_default();
                    let mut merged_items: Vec<QueuedPrompt> = Vec::new();
                    for (first_id, text) in &merged {
                        let Some(group) = self.queue_groups.iter().find(|group| {
                            group.items.first().is_some_and(|item| item.id == *first_id)
                        }) else {
                            continue;
                        };
                        if let Some(original) = current.iter().find(|item| item.id == *first_id) {
                            let mut images: Vec<(String, String)> = Vec::new();
                            let mut attachments: Vec<String> = Vec::new();
                            for member in &group.items {
                                for item in current.iter().filter(|item| item.id == member.id) {
                                    for (name, data) in &item.images {
                                        if !images.iter().any(|(existing, _)| existing == name) {
                                            images.push((name.clone(), data.clone()));
                                        }
                                    }
                                    for attachment in &item.attachments {
                                        if !attachments.contains(attachment) {
                                            attachments.push(attachment.clone());
                                        }
                                    }
                                }
                            }
                            merged_items.push(QueuedPrompt {
                                id: original.id,
                                raw: text.clone(),
                                message: self.compose_prompt_with(text, &attachments),
                                images,
                                attachments,
                                lean: original.lean,
                            });
                        } else {
                            // 首项已被自动出队消耗：不重发其文本，保留组内仍在队列的成员原样。
                            for member in &group.items {
                                if let Some(item) = current.iter().find(|item| item.id == member.id) {
                                    merged_items.push(item.clone());
                                }
                            }
                        }
                    }
                    // 未被任何分组覆盖的剩余条目兜底保留，避免队列数据丢失。
                    for item in &current {
                        if !merged_items.iter().any(|kept| kept.id == item.id)
                            && !self
                                .queue_groups
                                .iter()
                                .any(|group| group.items.iter().any(|m| m.id == item.id))
                        {
                            merged_items.push(item.clone());
                        }
                    }
                    self.queues.insert(active, merged_items);
                }
                self.queue_revision = self.queue_revision.wrapping_add(1);
                self.queue_expected_revision = self.queue_revision;
                self.queue_merge_open = false;
                self.queue_edit_error = None;
                my_gpui_kit::services::toast_success(cx, crate::queue_consolidation::Notice::Done(self.queue_groups.len()).text().unwrap_or_default());
            }
            Err(error) => {
                let stale = error == "队列已变化，请刷新后重试";
                self.queue_edit_error = Some(error);
                if stale {
                    my_gpui_kit::services::toast_error(cx, crate::queue_consolidation::Notice::Stale.text().unwrap_or_default());
                }
            }
        }
        cx.notify();
    }

    pub fn active_queue(&self) -> &[QueuedPrompt] {
        self.active_id
            .as_ref()
            .and_then(|id| self.queues.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn dispatch_prompt(&mut self, id: &str, item: QueuedPrompt, steer: bool) {
        let cwd = self
            .sessions
            .iter()
            .find(|session| session.id == id)
            .map(|session| session.cwd.clone())
            .or_else(|| self.active_cwd.clone())
            .unwrap_or_default();
        if !cwd.trim().is_empty() {
            self.snapshot_turn_checkpoint(&cwd);
        }
        let images = prompt_images_from(&item.images);
        let count = item.images.len();
        self.actor.send(Command::Prompt {
            task_id: id.to_owned(),
            message: item.message.clone(),
            model: Some(self.selected_model.clone()),
            thinking: self.prompt_thinking(),
            images,
            steer,
        });
        self.sent_prompts
            .entry(id.to_owned())
            .or_default()
            .push((item.message, count, None));
        if self.run_state.start_run(id, now_unix_ms()) {
            self.persist_run_state();
        }
    }

    pub(crate) fn abort_and_prompt_message(
        &mut self,
        id: &str,
        message: String,
        images: Vec<(String, String)>,
        draft: Option<String>,
    ) {
        let command_images = prompt_images_from(&images);
        let count = images.len();
        self.actor.send(Command::AbortAndPrompt {
            task_id: id.to_owned(),
            message: message.clone(),
            images: command_images,
        });
        self.sent_prompts
            .entry(id.to_owned())
            .or_default()
            .push((message, count, draft));
        if self.run_state.start_run(id, now_unix_ms()) {
            self.persist_run_state();
        }
    }

    /// Ctrl+Enter：忙时打断当前回合并立刻发送；输入框为空则立即执行队首。
    pub fn send_now(&mut self, cx: &mut Context<Self>) {
        let text = self
            .composer
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let Some(id) = self.active_id.clone() else {
            self.send(cx);
            return;
        };
        if text.is_empty() {
            self.run_next_queued_now(cx);
            return;
        }
        if !self.is_session_busy(&id) {
            self.send(cx);
            return;
        }
        if self.active_session().is_none() && !id.starts_with("gpui-new-") {
            self.error = Some("当前会话不在目录中，请重新打开会话。".into());
            cx.notify();
            return;
        }
        let message = self.compose_prompt(&text);
        let images = self.images.clone();
        // 已发出的内容不能留在草稿里，否则切走再切回会被回填进输入框。
        self.drafts.insert(id.clone(), String::new());
        self.abort_and_prompt_message(&id, message, images, Some(text));
        self.clear_input_state();
        cx.notify();
    }

    pub(crate) fn run_next_queued_now(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_id.clone() else {
            return;
        };
        let Some(item) = self.queues.get_mut(&id).and_then(|queue| {
            if queue.is_empty() {
                None
            } else {
                Some(queue.remove(0))
            }
        }) else {
            return;
        };
        self.run_queued_item(&id, item, cx);
    }

    pub(crate) fn run_queued_item(&mut self, id: &str, item: QueuedPrompt, cx: &mut Context<Self>) {
        if self.is_session_busy(id) {
            let message = item.message.clone();
            let images = item.images.clone();
            self.abort_and_prompt_message(id, message, images, None);
        } else {
            self.dispatch_prompt(id, item, false);
        }
        cx.notify();
    }

    pub(crate) fn drain_active_queue(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active_id.clone() else {
            return false;
        };
        self.drain_session_queue(&id, cx)
    }

    /// 自动出队：会话空闲时把队首发出去。
    ///
    /// 只在「本会话没有待确认的在途消息」时才发：一条消息发出去到引擎回显之间
    /// `sent_prompts` 一直非空，那段时间里再发一条会挤进同一个回合。
    pub(crate) fn drain_session_queue(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.is_session_busy(id) || !self.approvals.is_empty() {
            return false;
        }
        let Some(item) = self.queues.get_mut(id).and_then(|queue| {
            if queue.is_empty() {
                None
            } else {
                Some(queue.remove(0))
            }
        }) else {
            return false;
        };
        self.dispatch_prompt(id, item, false);
        self.bump_queue_revision();
        cx.notify();
        true
    }

    /// 所有会话的待发送队列自动出队（含非当前会话）。
    ///
    /// 切走的会话队列也排队等着：用户回到那个会话时看到「一直卡着」的消息，
    /// 就是因为出队只挂在当前会话上。这里按会话空闲逐个排空。
    pub fn drain_queues(&mut self, cx: &mut Context<Self>) -> bool {
        let ids: Vec<String> = self.queues.keys().cloned().collect();
        let mut changed = false;
        for id in ids {
            changed |= self.drain_session_queue(&id, cx);
        }
        changed
    }

    /// 原地改写待发队列条目的原始文本并重算最终提示词（供主窗动作 sessions.queue.update）。
    pub fn update_queued_text(&mut self, id: u64, raw: &str, cx: &mut Context<Self>) -> bool {
        let Some(active) = self.active_id.clone() else {
            return false;
        };
        let Some(attachments) = self
            .queues
            .get(&active)
            .and_then(|queue| queue.iter().find(|item| item.id == id))
            .map(|item| item.attachments.clone())
        else {
            return false;
        };
        let message = self.compose_prompt_with(raw, &attachments);
        if let Some(item) = self
            .queues
            .get_mut(&active)
            .and_then(|queue| queue.iter_mut().find(|item| item.id == id))
        {
            item.raw = raw.to_string();
            item.message = message;
        }
        self.bump_queue_revision();
        cx.notify();
        true
    }

    pub fn remove_queued(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(active) = self.active_id.clone() {
            if let Some(queue) = self.queues.get_mut(&active) {
                queue.retain(|item| item.id != id);
            }
            self.bump_queue_revision();
            cx.notify();
        }
    }

    /// 清空当前会话的本地待发队列。
    pub fn clear_queue(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_id.clone() else {
            return;
        };
        let Some(queue) = self.queues.get_mut(&active) else {
            return;
        };
        if queue.is_empty() {
            return;
        }
        queue.clear();
        self.queue_edit_id = None;
        self.queue_edit_error = None;
        self.queue_merge_open = false;
        self.cancel_queue_merge(cx);
        self.bump_queue_revision();
        cx.notify();
    }

    /// 拖动重排当前会话的待发队列：把 `id` 移到 `target_id` 的位置
    /// （原来在目标之前则插到目标之后，反之插到目标之前）。
    pub fn move_queued_to(&mut self, id: u64, target_id: u64, cx: &mut Context<Self>) {
        if id == target_id {
            return;
        }
        let Some(active) = self.active_id.clone() else {
            return;
        };
        let Some(queue) = self.queues.get_mut(&active) else {
            return;
        };
        let Some(from) = queue.iter().position(|item| item.id == id) else {
            return;
        };
        let Some(target_index) = queue.iter().position(|item| item.id == target_id) else {
            return;
        };
        let item = queue.remove(from);
        let mut to = queue
            .iter()
            .position(|item| item.id == target_id)
            .unwrap_or(queue.len());
        if from < target_index {
            to += 1;
        }
        queue.insert(to, item);
        self.bump_queue_revision();
        cx.notify();
    }

    pub fn edit_queued(&mut self, id: u64, cx: &mut Context<Self>) {
        let exists = self.active_queue().iter().any(|item| item.id == id);
        if !exists {
            return;
        }
        self.queue_edit_id = Some(id);
        self.queue_edit_error = None;
        self.queue_edit_loaded_id = None;
        let item = self
            .active_queue()
            .iter()
            .find(|item| item.id == id)
            .cloned();
        let (images, attachments) = match item {
            Some(item) => (item.images, item.attachments),
            None => (Vec::new(), Vec::new()),
        };
        self.queue_edit_images = images;
        self.queue_edit_attachments = attachments;
        cx.notify();
    }

    pub fn remove_queue_edit_image(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.queue_edit_images.len() {
            self.queue_edit_images.remove(index);
        }
        cx.notify();
    }

    pub fn remove_queue_edit_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.queue_edit_attachments.len() {
            self.queue_edit_attachments.remove(index);
        }
        cx.notify();
    }

    /// 队列编辑框里追加附件：图片扩展名读成 base64（与主输入框一致），其余按路径引用。
    pub fn add_queue_edit_attachment(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            if crate::welcome_view::is_image_path(&path) {
                match crate::welcome_view::read_image_base64(&path) {
                    Ok((name, data)) => {
                        if !self.queue_edit_images.iter().any(|(existing, _)| *existing == name) {
                            self.queue_edit_images.push((name, data));
                        }
                    }
                    Err(error) => {
                        my_gpui_kit::services::toast_error(cx, error);
                    }
                }
            } else if !self
                .queue_edit_attachments
                .iter()
                .any(|existing| std::path::Path::new(existing) == path.as_path())
            {
                self.queue_edit_attachments.push(path.to_string_lossy().into_owned());
            }
        }
        cx.notify();
    }

    pub fn save_queue_edit(&mut self, raw: &str, cx: &mut Context<Self>) {
        let Some(id) = self.queue_edit_id else {
            return;
        };
        let text = match omp_core::queue_edit::queue_edit_value(raw) {
            Ok(text) => text,
            Err(error) => {
                self.queue_edit_error = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(active) = self.active_id.clone() else {
            return;
        };
        let images = self.queue_edit_images.clone();
        let attachments = self.queue_edit_attachments.clone();
        let message = self.compose_prompt_with(&text, &attachments);
        let updated = if let Some(item) = self
            .queues
            .get_mut(&active)
            .and_then(|queue| queue.iter_mut().find(|item| item.id == id))
        {
            item.raw = text;
            item.attachments = attachments;
            item.images = images;
            item.message = message;
            true
        } else {
            false
        };
        if !updated {
            self.queue_edit_error = Some("该消息已不在队列中（可能已发送或被移除）".into());
            cx.notify();
            return;
        }
        self.queue_edit_id = None;
        self.queue_edit_error = None;
        self.bump_queue_revision();
        cx.notify();
    }

    /// 关闭编辑对话框：图片 / 附件的编辑副本一并丢弃，队列不动。
    pub fn close_queue_edit(&mut self, cx: &mut Context<Self>) {
        self.queue_edit_id = None;
        self.queue_edit_error = None;
        self.queue_edit_loaded_id = None;
        self.queue_edit_images.clear();
        self.queue_edit_attachments.clear();
        cx.notify();
    }

    pub fn run_queued_now(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(active) = self.active_id.clone() else {
            return;
        };
        let Some(item) = self.queues.get_mut(&active).and_then(|queue| {
            let index = queue.iter().position(|item| item.id == id)?;
            Some(queue.remove(index))
        }) else {
            return;
        };
        self.run_queued_item(&active, item, cx);
    }

    /// 新建会话「发起闲时」：把当前草稿存为闲时任务并清空草稿。
    pub fn save_draft_as_idle_task(&mut self, cx: &mut Context<Self>) {
        let text = self.draft_text().trim().to_string();
        if text.is_empty() {
            my_gpui_kit::services::toast_warning(cx, "草稿为空，无法发起闲时任务");
            return;
        }
        let Some(cwd) = self.active_cwd.clone() else {
            my_gpui_kit::services::toast_warning(cx, "当前没有可用项目目录");
            return;
        };
        let model = if self.selected_model == "默认模型" {
            String::new()
        } else {
            self.selected_model.clone()
        };
        let thinking = self.thinking.clone();
        let mode = self.mode_label().to_string();
        match self.insert_idle_task(&text, &cwd, &model, &thinking, &mode) {
            Ok(_) => {
                self.set_draft(String::new(), cx);
                self.refresh_idle_badges();
                my_gpui_kit::services::toast_success(cx, "已加入闲时任务");
            }
            Err(error) => my_gpui_kit::services::toast_error(cx, format!("发起闲时任务失败：{error}")),
        }
        cx.notify();
    }

    /// 会话问题 / 历史问题「保存为闲时」：会话忙碌时先确认是否同步停止当前任务。
    /// 带 `recall` 时表示「撤回并添加闲时」：先撤回该问题，撤回成功后再写入闲时任务。
    pub fn request_save_idle(&mut self, text: String, cx: &mut Context<Self>) {
        self.request_save_idle_with_recall(text, false, cx);
    }

    pub fn request_save_idle_with_recall(
        &mut self,
        text: String,
        recall: bool,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let Some(cwd) = self
            .active_cwd
            .clone()
            .or_else(|| self.active_session().map(|session| session.cwd.clone()))
        else {
            my_gpui_kit::services::toast_warning(cx, "当前没有可用项目目录");
            return;
        };
        // 从历史问题面板触发时先收起面板，确认弹窗才能显示在最上层。
        self.history_open = false;
        let busy = self
            .active_id
            .as_deref()
            .is_some_and(|id| self.is_session_busy(id));
        if busy {
            self.idle_save_confirm = Some(IdleSaveConfirm {
                text,
                cwd,
                entry_id: recall.then(String::new),
            });
            cx.notify();
            return;
        }
        if recall {
            if let Some(task_id) = self.active_id.clone() {
                self.pending_branch_action = Some(PendingBranchAction::SaveIdle { text, cwd });
                self.request_branch_messages(&task_id);
                cx.notify();
                return;
            }
        }
        self.insert_idle_result(&text, &cwd, cx, "已保存为闲时任务");
    }

    pub fn confirm_idle_save(&mut self, stop: bool, cx: &mut Context<Self>) {
        let Some(confirm) = self.idle_save_confirm.take() else {
            return;
        };
        if confirm.entry_id.is_some() {
            if let Some(task_id) = self.active_id.clone() {
                if !stop {
                    // 仅保存：不撤回，也不停止当前会话。
                    self.insert_idle_result(&confirm.text, &confirm.cwd, cx, "已保存为闲时任务");
                    return;
                }
                self.stop(cx);
                self.pending_branch_action = Some(PendingBranchAction::SaveIdle {
                    text: confirm.text,
                    cwd: confirm.cwd,
                });
                self.request_branch_messages(&task_id);
                cx.notify();
                return;
            }
        }
        self.insert_idle_result(&confirm.text, &confirm.cwd, cx, "已保存为闲时任务");
        if stop {
            self.stop(cx);
        }
    }

    pub fn cancel_idle_save(&mut self, cx: &mut Context<Self>) {
        self.idle_save_confirm = None;
        cx.notify();
    }

    pub(crate) fn idle_task_model(&self) -> String {
        if self.selected_model == "默认模型" {
            String::new()
        } else {
            self.selected_model.clone()
        }
    }

    pub(crate) fn insert_idle_task(
        &self,
        text: &str,
        cwd: &str,
        model: &str,
        thinking: &str,
        mode: &str,
    ) -> Result<String, String> {
        let payload = serde_json::json!({
            "task": {
                "name": idle_task_name(text),
                "cwd": cwd,
                "prompt": text,
                "model": model,
                "thinking": thinking,
                "mode": mode,
            }
        });
        let result = crate::control::execute_data(&self.dirs, "idle_tasks.save", &payload, "")?;
        Ok(result
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string())
    }
}
