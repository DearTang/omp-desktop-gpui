use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui_component::scroll::ScrollableElement as _;
use my_gpui_kit::component::input::{InputEvent, InputState};
use my_gpui_kit::services::{toast, FeedbackKind, ToastOptions};
use my_gpui_kit::{
    div, px, App, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled,
    Subscription, WeakEntity, Window,
};
use my_gpui_kit::{MyButton, MyDialog, MyInput};

use crate::project_ops::{self, WorktreeInfo, WorktreeRemovalConditions};
use crate::workbench::Workbench;

#[derive(Clone)]
pub enum GitAction {
    Switch(String),
    DeleteBranch(String),
    RemoveWorktree(PathBuf),
    NewBranch,
    AiBranchName,
    SearchChanged,
    Refresh,
    Close,
    Request(Box<(String, GitAction)>),
    Confirm,
    CancelConfirm,
}

pub struct GitDialog {
    pub workbench: Entity<Workbench>,
    pub open: bool,
    pub cwd: String,
    pub worktrees: Vec<WorktreeInfo>,
    pub branches: Vec<project_ops::GitBranch>,
    pub search: Entity<InputState>,
    pub branch_input: Entity<InputState>,
    search_subscription: Option<Subscription>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub confirm: Option<String>,
    pub pending: Option<GitAction>,
    pub ai_cancel: Option<Arc<AtomicBool>>,
    pending_action: Option<GitAction>,
    ai_requested: bool,
    pub ai_suggestion: Option<String>,
}
impl my_gpui_kit::EventEmitter<GitAction> for GitDialog {}

impl GitDialog {
    pub fn new(workbench: Entity<Workbench>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            open: false,
            cwd: String::new(),
            worktrees: Vec::new(),
            branches: Vec::new(),
            search: _window.use_keyed_state("git-search-input", cx, |window, cx| {
                InputState::new(window, cx)
            }),
            branch_input: _window.use_keyed_state("git-branch-input", cx, |window, cx| {
                InputState::new(window, cx)
            }),
            search_subscription: None,
            notice: None,
            error: None,
            confirm: None,
            pending: None,
            ai_cancel: None,
            pending_action: None,
            ai_requested: false,
            ai_suggestion: None,
        }
    }

    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.cwd = self
            .workbench
            .read(cx)
            .active_cwd
            .clone()
            .unwrap_or_default();
        self.open = true;
        self.notice = None;
        self.error = None;
        self.confirm = None;
        self.refresh(cx);
        self.subscribe_search(cx);
    }

    pub fn dispatch(&mut self, action: GitAction, cx: &mut Context<Self>) {
        self.pending_action = Some(action);
        cx.notify();
    }

    fn subscribe_search(&mut self, cx: &mut Context<Self>) {
        if self.search_subscription.is_none() {
            let input = self.search.clone();
            self.search_subscription =
                Some(cx.subscribe(&input, |this, _, _: &InputEvent, cx| this.refresh(cx)));
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.worktrees = match project_ops::list_worktrees(&self.cwd) {
            Ok(mut worktrees) => {
                let wb = self.workbench.read(cx);
                let sessions = wb.sessions.clone();
                for worktree in &mut worktrees {
                    let path = normalize_path(&worktree.path);
                    worktree.session_count = Some(
                        sessions
                            .iter()
                            .filter(|session| {
                                wb.is_session_live(&session.id)
                                    && (normalize_path(PathBuf::from(&session.cwd).as_path())
                                        == path
                                        || session.cwd.replace('\\', "/").trim_end_matches('/')
                                            == path)
                            })
                            .count() as i64,
                    );
                }
                worktrees
            }
            Err(error) => {
                self.fail(error, cx);
                Vec::new()
            }
        };
        self.branches = match project_ops::search_branches(
            &self.cwd,
            &self.search.read(cx).value().to_string(),
        ) {
            Ok(branches) => branches,
            Err(error) => {
                self.fail(error, cx);
                Vec::new()
            }
        };
        cx.notify();
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error.clone());
        toast(
            cx,
            error,
            ToastOptions {
                kind: Some(FeedbackKind::Error),
                ..Default::default()
            },
        );
    }

    fn success(&mut self, message: String, cx: &mut Context<Self>) {
        self.notice = Some(message.clone());
        self.error = None;
        toast(
            cx,
            message,
            ToastOptions {
                kind: Some(FeedbackKind::Success),
                ..Default::default()
            },
        );
        self.refresh(cx);
    }

    fn selected_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        self.workbench.update(cx, |wb, cx| {
            wb.select_branch(branch);
            cx.notify();
        });
    }

    fn ai_name(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        let wb = self.workbench.clone();
        let dirs = wb.read(cx).dirs.clone();
        let model = wb.read(cx).selected_model.clone();
        let prompt = "请根据当前 Git 仓库的任务上下文，只给出一行简短分支名建议，使用英文、小写、连字符，不要解释。".to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        self.ai_cancel = Some(cancel.clone());
        self.error = None;
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::oneshot::ask_cancellable(&dirs, &cwd, &model, &prompt, cancel)
                })
                .await;
            {
                let mut async_cx = cx.clone();
                let _ = weak.update(&mut async_cx, |this, cx| {
                    this.ai_cancel = None;
                    match result {
                        Ok(raw) => {
                            let taken = project_ops::search_branches(&this.cwd, "")
                                .map(|items| {
                                    items.into_iter().map(|item| item.name).collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            let name = project_ops::unique_branch_name(
                                &project_ops::sanitize_branch_name(&raw),
                                &taken,
                            );
                            if let Err(error) = project_ops::valid_branch(&name) {
                                this.fail(error, cx);
                            } else {
                                this.ai_suggestion = Some(name);
                            }
                        }
                        Err(error) => this.fail(error, cx),
                    }
                });
            }
        })
        .detach();
    }

    fn request(&mut self, message: String, action: GitAction, cx: &mut Context<Self>) {
        self.confirm = Some(message);
        self.pending = Some(action);
        cx.notify();
    }

    fn perform(&mut self, action: GitAction, cx: &mut Context<Self>) {
        match action {
            GitAction::Switch(branch) => match project_ops::switch_branch(&self.cwd, &branch) {
                Ok(()) => {
                    self.selected_branch(branch.clone(), cx);
                    self.success(format!("已切换到 {branch}"), cx);
                }
                Err(error) => self.fail(error, cx),
            },
            GitAction::DeleteBranch(branch) => {
                match project_ops::delete_branch(&self.cwd, &branch, false) {
                    Ok(()) => self.success(format!("已删除分支 {branch}"), cx),
                    Err(error) => self.fail(error, cx),
                }
            }
            GitAction::RemoveWorktree(path) => {
                let info = self
                    .worktrees
                    .iter()
                    .find(|item| item.path == path)
                    .cloned();
                let Some(info) = info else {
                    return;
                };
                if info.is_main {
                    self.fail("主检出不能移除".into(), cx);
                    return;
                }
                if !info.managed {
                    self.fail("只有 ~/.omp/wt 下的工作树可以移除；其他路径仅作展示".into(), cx);
                    return;
                }
                let conditions = WorktreeRemovalConditions {
                    dirty: info.dirty,
                    locked: info.locked,
                    has_sessions: info.session_count.unwrap_or(0) > 0,
                };
                if conditions.locked {
                    self.fail("工作树已锁定，拒绝删除".into(), cx);
                    return;
                }
                match project_ops::remove_worktree(&self.cwd, &path, conditions) {
                    Ok(()) => {
                        self.workbench.update(cx, |wb, cx| {
                            wb.refresh_git();
                            cx.notify();
                        });
                        self.refresh(cx);
                        self.success("工作树已移除".into(), cx);
                    }
                    Err(error) => self.fail(error, cx),
                }
            }
            GitAction::NewBranch => {
                let branch = self.branch_input.read(cx).value().trim().to_string();
                if let Err(error) = project_ops::valid_branch(&branch) {
                    self.fail(error, cx);
                    return;
                }
                match project_ops::create_branch(&self.cwd, &branch, None) {
                    Ok(()) => {
                        self.workbench
                            .update(cx, |wb, cx| wb.select_new_branch(branch.clone()));
                        self.success(format!("已新建分支 {branch}"), cx);
                    }
                    Err(error) => self.fail(error, cx),
                }
            }
            GitAction::AiBranchName => self.ai_requested = true,
            GitAction::SearchChanged | GitAction::Refresh => self.refresh(cx),
            GitAction::Close => self.open = false,
            GitAction::Request(request) => {
                let (message, action) = *request;
                self.request(message, action, cx);
            }
            GitAction::Confirm | GitAction::CancelConfirm => {}
        }
    }

    fn render_worktree(&self, info: &WorktreeInfo, weak: WeakEntity<Self>) -> impl IntoElement {
        let remove_path = info.path.clone();
        let remove_weak = weak;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_1()
            .child(info.path.display().to_string())
            .child(format!(
                "{} · HEAD {} · {}{}{}{}{}{}{}",
                info.branch.as_deref().unwrap_or("(detached)"),
                &info.head.chars().take(8).collect::<String>(),
                if info.is_main {
                    "主检出"
                } else {
                    "工作树"
                },
                if info.dirty { " · dirty" } else { "" },
                if info.locked { " · locked" } else { "" },
                if info.prunable { " · prunable" } else { "" },
                if !info.managed { " · 非托管" } else { "" },
                if info.session_count.unwrap_or(0) > 0 {
                    " · 有会话"
                } else {
                    ""
                },
                if info.locked || !info.managed {
                    " · 禁止移除"
                } else {
                    ""
                }
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(if info.is_main {
                        div().into_any_element()
                    } else {
                        let confirm_message = match crate::sidebar_actions::worktree_removal_check(
                            &info,
                            info.session_count.unwrap_or(0).max(0) as usize,
                        ) {
                            crate::sidebar_actions::WorktreeRemovalCheck::Confirm(message) => message,
                            crate::sidebar_actions::WorktreeRemovalCheck::Blocked(message) => message,
                        };
                        MyButton::new(format!("git-remove-{}", remove_path.display()))
                            .label("移除工作树")
                            .disabled(!info.managed || info.locked)
                            .on_click(move |_, cx| {
                                emit(
                                    &remove_weak,
                                    GitAction::Request(Box::new((
                                        confirm_message.clone(),
                                        GitAction::RemoveWorktree(remove_path.clone()),
                                    ))),
                                    cx,
                                );
                            })
                            .into_any_element()
                    }),
            )
    }
}

fn emit(weak: &WeakEntity<GitDialog>, action: GitAction, cx: &mut App) {
    let _ = weak.update(cx, |_, cx| cx.emit(action));
}

fn normalize_path(path: &std::path::Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

impl Render for GitDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(name) = self.ai_suggestion.take() {
            self.branch_input
                .update(cx, |input, cx| input.set_value(name, window, cx));
        }
        if self.ai_requested && self.ai_cancel.is_none() {
            self.ai_requested = false;
            self.ai_name(window, cx);
        }
        if let Some(action) = self.pending_action.take() {
            self.perform(action, cx);
        }
        let this = cx.weak_entity();
        let new_branch = cx.weak_entity();
        let ai_branch = cx.weak_entity();
        let refresh = cx.weak_entity();
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(div().text_sm().child(self.cwd.clone()))
            .child(MyInput::new(&self.search).label("搜索分支"))
            .child(
                div()
                    .max_h(px(220.0))
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(
                        self.worktrees
                            .iter()
                            .map(|info| self.render_worktree(info, cx.weak_entity())),
                    ),
            )
            .child(
                div()
                    .max_h(px(160.0))
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(self.branches.iter().map(|branch| {
                        let name = branch.name.clone();
                        let delete_name = name.clone();
                        let switch_weak = cx.weak_entity();
                        let delete_weak = cx.weak_entity();
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().text_sm().child(if branch.current {
                                format!("● {name}")
                            } else {
                                name.clone()
                            }))
                            .child(
                                MyButton::new(format!("git-branch-switch-{name}"))
                                    .label("切换")
                                    .on_click(move |_, cx| {
                                        emit(&switch_weak, GitAction::Switch(name.clone()), cx);
                                    }),
                            )
                            .child(if branch.current {
                                div().into_any_element()
                            } else {
                                MyButton::new(format!("git-branch-delete-{delete_name}"))
                                    .label("删除")
                                    .on_click(move |_, cx| {
                                        emit(
                                            &delete_weak,
                                            GitAction::Request(Box::new((
                                                format!("确认删除分支 {delete_name}？"),
                                                GitAction::DeleteBranch(delete_name.clone()),
                                            ))),
                                            cx,
                                        );
                                    })
                                    .into_any_element()
                            })
                    })),
            )
            .child(MyInput::new(&self.branch_input).label("新分支"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        MyButton::new("git-new-branch")
                            .label("新建分支")
                            .on_click(move |_, cx| emit(&new_branch, GitAction::NewBranch, cx)),
                    )
                    .child(
                        MyButton::new("git-ai-branch")
                            .label("AI 分支名")
                            .on_click(move |_, cx| emit(&ai_branch, GitAction::AiBranchName, cx)),
                    )
                    .child(
                        MyButton::new("git-refresh")
                            .label("刷新")
                            .on_click(move |_, cx| emit(&refresh, GitAction::Refresh, cx)),
                    ),
            )
            .children(self.notice.clone().map(|text| div().text_sm().child(text)))
            .children(self.error.clone().map(|text| div().text_sm().child(text)));
        let confirm = self
            .confirm
            .clone()
            .map(|message| {
                let weak = this.clone();
                let cancel = this.clone();
                MyDialog::new("git-confirm", "确认 Git 操作")
                    .open(true)
                    .size(my_gpui_kit::DialogSize::Sm)
                    .danger(true)
                    .confirm_text("确认")
                    .cancel_text("取消")
                    .on_confirm(move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            let action = entity.update(cx, |this, _| this.pending.take());
                            if let Some(action) = action {
                                entity.update(cx, |this, cx| {
                                    this.confirm = None;
                                    this.perform(action, cx);
                                });
                            }
                        }
                    })
                    .on_close(move |_, cx| {
                        if let Some(entity) = cancel.upgrade() {
                            entity.update(cx, |this, _| {
                                this.confirm = None;
                                this.pending = None;
                            });
                        }
                    })
                    .child(div().child(message))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());
        div()
            .child(
                MyDialog::new("git-dialog", "Git 管理")
                    .open(self.open)
                    .size(my_gpui_kit::DialogSize::Lg)
                    .hide_footer(true)
                    .show_close(true)
                    .close_on_click_modal(true)
                    .close_on_press_escape(true)
                    .on_close(move |_, cx| {
                        if let Some(entity) = this.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.open = false;
                                if let Some(cancel) = this.ai_cancel.take() {
                                    cancel.store(true, Ordering::Release);
                                }
                                cx.notify();
                            });
                        }
                    })
                    .child(body),
            )
            .child(confirm)
    }
}
