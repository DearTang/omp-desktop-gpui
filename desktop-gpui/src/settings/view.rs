use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::{
    model::Catalog,
    reliability::{AutoSwitchKind, FallbackMode},
    slider,
    state::{chain_input_id, rule_input_id, window_input_id, SettingsEvent, SettingsState},
};

pub fn apply_kit(values: &super::store::SettingsValues, cx: &mut App) {
    let mode = match values.theme.as_str() {
        "light" => my_gpui_kit::ThemeMode::Light,
        "system" => my_gpui_kit::ThemeMode::System,
        _ => my_gpui_kit::ThemeMode::Dark,
    };
    my_gpui_kit::set_theme_preference(cx, mode);
    my_gpui_kit::set_accent_hue(cx, values.accent_hue);
    my_gpui_kit::set_font_size_scale(cx, values.font_size_scale);
    my_gpui_kit::set_motion_enabled(cx, values.motion);
    sync_switch_off_token(cx);
}

/// my-gpui-kit 把开关「未选中」轨道映射成主色（与选中同色），改回中性边框灰，
/// 让开关的 开/关 一眼可分。必须在 set_theme_* 之后调用（它们会重建 Theme）。
pub fn sync_switch_off_token(cx: &mut App) {
    let off = my_gpui_kit::palette(cx).border_strong;
    my_gpui_kit::ComponentTheme::update(cx, |theme| {
        theme.colors.switch = off;
    });
}

pub fn render_field(
    state: &SettingsState,
    id: &str,
    _window: &mut Window,
    cx: &mut Context<SettingsState>,
) -> my_gpui_kit::AnyElement {
    let entity = cx.weak_entity();
    let p = my_gpui_kit::palette(cx);
    let label = field_label(state, id);
    let description = field_description(state, id);
    let selected = state.selected_field.as_deref() == Some(id);
    let body = match id {
        "appearance.theme.mode" => {
            let mode = theme_mode_index(&state.values.theme);
            my_gpui_kit::MySegmented::new("setting-theme-mode", ["深色", "浅色", "跟随系统"])
                .selected(mode)
                .on_change({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        let value = ["dark", "light", "system"][index];
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(SettingsEvent::Theme(value.into()), cx)
                            });
                        }
                    }
                })
                .into_any_element()
        }
        "appearance.theme.accentHue" => slider::scale_slider(
            "setting-accent-hue",
            state.values.accent_hue,
            0.0,
            360.0,
            10.0,
            "°",
            false,
            &p,
            {
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::Accent(value), cx)
                        });
                    }
                }
            },
        ),
        "appearance.typography.fontSize" => slider::scale_slider(
            "setting-font-scale",
            state.values.font_size_scale,
            0.5,
            2.0,
            0.05,
            "×",
            false,
            &p,
            {
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::FontScale(value), cx)
                        });
                    }
                }
            },
        ),
        "appearance.typography.sessionFontSize" => slider::scale_slider(
            "setting-session-font-size",
            state.values.session_font_size,
            10.0,
            32.0,
            1.0,
            "px",
            false,
            &p,
            {
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::SessionFontSize(value), cx)
                        });
                    }
                }
            },
        ),
        "appearance.typography.motion" => my_gpui_kit::MyToggle::new("setting-motion")
            .checked(state.values.motion)
            .label("启用界面动效")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::Motion(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "appearance.layout.split" => {
            let split = slider::scale_slider(
                "setting-split",
                state.values.side_window_split,
                20.0,
                60.0,
                1.0,
                "%",
                false,
                &p,
                {
                    let entity = entity.clone();
                    move |value, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(SettingsEvent::SideWindowSplit(value), cx)
                            });
                        }
                    }
                },
            );
            return field_row(id, label, description, split, p, selected);
        }
        "appearance.layout.usageWidget" => my_gpui_kit::MyToggle::new("setting-usage-visible")
            .checked(state.values.usage_visible)
            .label("显示今日用量")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::UsageVisible(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "appearance.layout.usageHideDetails" => my_gpui_kit::MyToggle::new("setting-usage-hide-details")
            .checked(state.values.usage_hide_details)
            .label("隐藏具体用量列表")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::UsageHideDetails(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "appearance.layout.usageTheme" => {
            let index = if state.values.usage_theme == "compact" {
                1
            } else {
                0
            };
            my_gpui_kit::MySegmented::new("setting-usage-theme", ["经典", "紧凑"])
                .selected(index)
                .on_change({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        let value = if index == 0 { "classic" } else { "compact" };
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(SettingsEvent::UsageTheme(value.into()), cx)
                            });
                        }
                    }
                })
                .into_any_element()
        }
        "appearance.layout.processDisplay" => {
            use crate::process_display::ProcessDisplay;
            let current = ProcessDisplay::parse(&state.values.process_display);
            let index = ProcessDisplay::ALL
                .iter()
                .position(|mode| *mode == current)
                .unwrap_or(1);
            let mut select = my_gpui_kit::MySelect::new("setting-process-display");
            for mode in ProcessDisplay::ALL {
                select = select.option(mode.as_str(), mode.label());
            }
            select
                .selected(Some(index))
                .on_change({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        let value = ProcessDisplay::ALL[index].as_str();
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(
                                    SettingsEvent::SetString(
                                        "appearance.layout.processDisplay".into(),
                                        value.into(),
                                    ),
                                    cx,
                                )
                            });
                        }
                    }
                })
                .into_any_element()
        }
        "appearance.layout.detailsDefault" => {
            const OPTIONS: [(&str, &str); 2] = [("collapsed", "收起"), ("expanded", "展开")];
            let index = if state.values.details_default == "expanded" {
                1
            } else {
                0
            };
            let mut select = my_gpui_kit::MySelect::new("setting-details-default");
            for (value, label) in OPTIONS {
                select = select.option(value, label);
            }
            select
                .selected(Some(index))
                .on_change({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        let value = OPTIONS[index].0;
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(
                                    SettingsEvent::SetString(
                                        "appearance.layout.detailsDefault".into(),
                                        value.into(),
                                    ),
                                    cx,
                                )
                            });
                        }
                    }
                })
                .into_any_element()
        }
        "model.context.memoryTools" => my_gpui_kit::MyToggle::new("setting-memory-tools")
            .checked(state.values.memory_tools_disabled)
            .label("禁用记忆工具")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::MemoryToolsDisabled(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "model.defaults.chatMode" => {
            let modes = ["plan", "confirm", "edit", "full"];
            let index = modes
                .iter()
                .position(|mode| *mode == state.values.chat_mode)
                .unwrap_or(2);
            let mut select = my_gpui_kit::MySelect::new("setting-default-chat-mode");
            for (index, label) in ["计划", "确认", "编辑", "全自动"].into_iter().enumerate()
            {
                select = select.option(modes[index], label);
            }
            select
                .selected(Some(index))
                .on_change({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(SettingsEvent::ChatMode(modes[index].into()), cx)
                            });
                        }
                    }
                })
                .into_any_element()
        }
        "model.defaults.smartPlan" => my_gpui_kit::MyToggle::new("setting-smart-plan")
            .checked(state.values.smart_plan_enabled)
            .label("智能计划")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::SmartPlan(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "model.defaults.fastMode" => my_gpui_kit::MyToggle::new("setting-fast-mode-feature")
            .checked(state.values.fast_mode_feature_enabled)
            .label("极速模式功能")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::FastModeFeature(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "general.runtime.askTimeout" => my_gpui_kit::MyToggle::new("setting-ask-timeout")
            .checked(state.values.ask_timeout_enabled)
            .label("提问超时自动按推荐项作答")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::AskTimeoutEnabled(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "general.runtime.askTimeoutMinutes" => slider::scale_slider(
            "setting-ask-timeout-minutes",
            state.values.ask_timeout_minutes as f32,
            1.0,
            30.0,
            1.0,
            "分钟",
            !state.values.ask_timeout_enabled,
            &p,
            {
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::AskTimeoutMinutes(value as i64), cx)
                        });
                    }
                }
            },
        ),
        "general.notifications.done" => my_gpui_kit::MyToggle::new("setting-done-notice")
            .checked(state.values.done_notice_enabled)
            .label("完成提醒")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::DoneNotice(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "model.reliability.retryEnabled" => reliability_toggle(
            &entity,
            "retryEnabled",
            state.reliability_draft.retry_enabled,
            "启用错误码自动重试",
        ),
        "model.reliability.emptyTurn" => reliability_toggle(
            &entity,
            "emptyTurn",
            state.reliability_draft.empty_turn_resume_enabled,
            "空回合自动继续",
        ),
        "model.reliability.retryCodes" => {
            reliability_lines(state, &entity, "retry-codes", "每行一个 HTTP 错误码")
        }
        "model.reliability.blockKeywords" => reliability_lines(
            state,
            &entity,
            "block-rules",
            "每行一条关键字或 /正则/flags",
        ),
        "model.reliability.retryAttempts" => slider::scale_slider(
            "setting-retry-attempts",
            state.reliability_draft.retry_max_attempts as f32,
            1.0,
            5.0,
            1.0,
            "次",
            false,
            &p,
            {
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.reliability_draft.retry_max_attempts = value as u32;
                        });
                    }
                }
            },
        ),
        "model.reliability.retryInterval" => slider::scale_slider(
            "setting-retry-interval",
            state.reliability_draft.retry_interval_seconds as f32,
            1.0,
            10.0,
            1.0,
            "秒",
            false,
            &p,
            {
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.reliability_draft.retry_interval_seconds = value as u64;
                        });
                    }
                }
            },
        ),
        "model.reliability.fallbackEnabled" => reliability_toggle(
            &entity,
            "fallbackEnabled",
            state.reliability_draft.model_fallback_enabled,
            "重试失败后自动降级",
        ),
        "model.reliability.fallbackMode" => {
            let custom = state.reliability_draft.model_fallback_mode == FallbackMode::Custom;
            let select = my_gpui_kit::MySelect::new("setting-fallback-mode")
                .option("preference", "按常用模型")
                .option("custom", "自定义降级链")
                .selected(Some(usize::from(custom)))
                .on_change({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.reliability_draft.model_fallback_mode = if index == 1 {
                                    FallbackMode::Custom
                                } else {
                                    FallbackMode::Preference
                                };
                            });
                        }
                    }
                });
            div()
                .flex_col()
                .gap_2()
                .child(select)
                .when(custom, |container| {
                    container.child(fallback_chain_editor(state, &entity))
                })
                .into_any_element()
        }
        "model.reliability.fallbackRecover" => reliability_toggle(
            &entity,
            "fallbackRecover",
            state.reliability_draft.auto_retry_recover_original,
            "可用后自动切回原模型",
        ),
        "model.reliability.switchRuleName" => autoswitch_panel(state, &entity).into_any_element(),
        "model.reliability.switchKind"
        | "model.reliability.switchTime"
        | "model.reliability.switchWeekdays"
        | "model.reliability.switchFrom"
        | "model.reliability.switchTo" => {
            let text = match state.autoswitch.rules.first() {
                None => "尚未配置自动切换规则".to_string(),
                Some(rule) => match id {
                    "model.reliability.switchKind" => match rule.kind {
                        crate::settings::reliability::AutoSwitchKind::QuotaDrain => "配额耗尽",
                        crate::settings::reliability::AutoSwitchKind::Schedule => "定时",
                        crate::settings::reliability::AutoSwitchKind::AppStart => "应用启动",
                    }
                    .to_string(),
                    "model.reliability.switchTime" => rule.time.clone(),
                    "model.reliability.switchWeekdays" => {
                        if rule.weekdays.is_empty() {
                            "每天".to_string()
                        } else {
                            rule.weekdays
                                .iter()
                                .map(u8::to_string)
                                .collect::<Vec<_>>()
                                .join(",")
                        }
                    }
                    "model.reliability.switchFrom" => rule.from_selector.clone(),
                    _ => rule.to_selector.clone(),
                },
            };
            div().text_sm().child(text).into_any_element()
        }
        "general.runtime.desktopOnly" => {
            my_gpui_kit::MyToggle::new("setting-desktop-sessions-only")
                .checked(state.only_desktop_sessions)
                .label("只显示桌面端会话")
                .on_change({
                    let entity = entity.clone();
                    move |value, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(SettingsEvent::DesktopSessionsOnly(value), cx)
                            });
                        }
                    }
                })
                .into_any_element()
        }
        "general.network.enabled" => my_gpui_kit::MyToggle::new("setting-proxy-enabled")
            .checked(state.proxy.enabled)
            .label("启用网络代理")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::ProxyEnabled(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "general.network.scheme" => {
            let schemes = ["http", "https", "socks5", "socks5h"];
            let index = schemes
                .iter()
                .position(|scheme| *scheme == state.proxy.scheme)
                .unwrap_or(0);
            let mut select = my_gpui_kit::MySelect::new("setting-proxy-scheme");
            for (index, scheme) in schemes.iter().enumerate() {
                select = select.option(*scheme, ["HTTP", "HTTPS", "SOCKS5", "SOCKS5H"][index]);
            }
            select
                .selected(Some(index))
                .on_change({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        let value = schemes[index];
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(SettingsEvent::ProxyScheme(value.into()), cx)
                            });
                        }
                    }
                })
                .into_any_element()
        }
        "general.network.host"
        | "general.network.port"
        | "general.network.username"
        | "general.network.password" => {
            let key = match id {
                "general.network.host" => "proxy-host",
                "general.network.port" => "proxy-port",
                "general.network.username" => "proxy-username",
                _ => "proxy-password",
            };
            state
                .input(key)
                .map(|input| {
                    my_gpui_kit::MyInput::new(input)
                        .id(format!("setting-input-{id}"))
                        .accessibility_label(label.clone())
                        .masked(id == "general.network.password")
                        .into_any_element()
                })
                .unwrap_or_else(|| div().into_any_element())
        }
        "data.usage.overview" => div()
            .id("settings-usage-overview")
            .text_sm()
            .text_color(p.text_secondary)
            .child("今日用量显示在侧栏底部；可通过侧栏页脚按钮展开或收起。")
            .into_any_element(),
        "general.network.test" => my_gpui_kit::MyButton::new("setting-proxy-test")
            .label("测试连接")
            .disabled(state.testing_proxy || state.saving_proxy)
            .on_click({
                let entity = entity.clone();
                move |_, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| this.on_event(SettingsEvent::TestProxy, cx));
                    }
                }
            })
            .into_any_element(),
        // ---- S4 通用 ----
        "general.language.ui" => select_control(
            state,
            &entity,
            id,
            &["zh", "en"],
            &["中文", "English"],
            &state.values.language,
            true,
        ),
        "general.language.output" => select_control(
            state,
            &entity,
            id,
            &["auto", "zh", "en"],
            &["跟随界面", "中文", "English"],
            &state.values.output_language,
            true,
        ),
        "general.startup.autostart" => toggle_control(
            state,
            &entity,
            id,
            state.values.autostart,
            "登录系统后自动启动",
        ),
        "general.startup.picker" => toggle_control(
            state,
            &entity,
            id,
            state.values.startup_picker,
            "启动时询问打开哪个会话",
        ),
        "general.runtime.idleExit" => toggle_control(
            state,
            &entity,
            id,
            state.values.idle_exit,
            "启用空闲退出",
        ),
        "general.runtime.idleExitMinutes" => slider_control(
            state,
            &entity,
            id,
            state.values.idle_exit_minutes as f64,
            5.0,
            240.0,
            5.0,
            " 分钟",
            &p,
        ),
        "general.runtime.crossSession" => toggle_control(
            state,
            &entity,
            id,
            state.values.cross_session,
            "允许跨会话协作",
        ),
        "general.runtime.untrustedProject" => toggle_control(
            state,
            &entity,
            id,
            state.values.untrusted_project,
            "新开会话忽略项目提供的配置/提示词并禁用 LSP",
        ),
        "general.runtime.crossSessionMode" => select_control(
            state,
            &entity,
            id,
            &["default", "full"],
            &["默认（需确认）", "完全访问"],
            &state.values.cross_session_mode,
            false,
        ),
        "general.runtime.maxSessions" => slider_control(
            state,
            &entity,
            id,
            state.values.max_sessions as f64,
            1.0,
            32.0,
            1.0,
            " 个",
            &p,
        ),
        "general.runtime.memoryThreshold" => slider_control(
            state,
            &entity,
            id,
            state.values.memory_threshold_gb as f64,
            1.0,
            32.0,
            1.0,
            " GB",
            &p,
        ),
        "general.runtime.subagentMaxConcurrency" => slider_control(
            state,
            &entity,
            id,
            state.subagent_max_concurrency as f64,
            1.0,
            64.0,
            1.0,
            " 个",
            &p,
        ),
        "general.shortcuts.search"
        | "general.shortcuts.newSession"
        | "general.shortcuts.fontIncrease"
        | "general.shortcuts.fontDecrease"
        | "general.shortcuts.fontReset" => {
            let key = id.trim_start_matches("general.shortcuts.").to_string();
            let recording = state.shortcut_recording.as_deref() == Some(key.as_str());
            let binding = if recording {
                "按下新快捷键…（Esc 取消）".to_string()
            } else {
                state
                    .values
                    .shortcuts
                    .get(&key)
                    .cloned()
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| default_shortcut(&key).to_string())
            };
            let click_entity = entity.clone();
            let click_key = key.clone();
            div()
                .id(format!("setting-shortcut-{key}"))
                .px_3()
                .py_1()
                .rounded(px(6.0))
                .border_1()
                .border_color(if recording { p.accent } else { p.border_strong })
                .text_xs()
                .cursor_pointer()
                .child(binding)
                .on_click(move |_, _, cx| {
                    if let Some(entity) = click_entity.upgrade() {
                        entity.update(cx, |state, cx| {
                            state.begin_shortcut_recording(click_key.clone(), cx)
                        });
                    }
                })
                .test_support()
                .into_any_element()
        }
        "general.privacy.telemetry" => toggle_control(
            state,
            &entity,
            id,
            state.values.telemetry_enabled,
            "启用匿名遥测",
        ),
        "general.diagnostics.logRetention" => select_control(
            state,
            &entity,
            id,
            &["3d", "7d", "14d", "30d"],
            &["3 天", "7 天", "14 天", "30 天"],
            &state.values.log_retention,
            false,
        ),
        "general.diagnostics.gcScope" => select_control(
            state,
            &entity,
            id,
            &["all", "sessions", "logs"],
            &["全部", "仅会话", "仅日志"],
            &state.values.gc_scope,
            false,
        ),
        "general.diagnostics.gcPreview" => my_gpui_kit::MyButton::new("setting-gc-preview")
            .label("预览可清理内容")
            .on_click({
                let entity = entity.clone();
                move |_, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| this.on_event(SettingsEvent::GcPreview, cx));
                    }
                }
            })
            .into_any_element(),
        // ---- S4 外观 ----
        "appearance.theme.accent" => select_control(
            state,
            &entity,
            id,
            &["teal", "blue", "violet", "amber", "rose"],
            &["青绿", "湖蓝", "紫罗兰", "琥珀", "玫红"],
            &state.values.accent,
            false,
        ),
        "appearance.theme.prose" => select_control(
            state,
            &entity,
            id,
            &["default", "serif", "sans", "mono"],
            &["默认", "衬线", "无衬线", "等宽"],
            &state.values.prose_theme,
            false,
        ),
        "appearance.typography.opacity" => slider_control(
            state,
            &entity,
            id,
            state.values.opacity as f64,
            0.3,
            1.0,
            0.05,
            "×",
            &p,
        ),
        "appearance.typography.popupOpacity" => slider_control(
            state,
            &entity,
            id,
            state.values.popup_opacity as f64,
            0.3,
            1.0,
            0.05,
            "×",
            &p,
        ),
        "appearance.layout.infoBar" => toggle_control(
            state,
            &entity,
            id,
            state.values.info_bar,
            "显示信息栏",
        ),
        "appearance.window.material" => select_control(
            state,
            &entity,
            id,
            &["none", "mica", "acrylic", "vibrancy"],
            &["无", "Mica", "Acrylic", "Vibrancy"],
            &state.values.window_material,
            false,
        ),
        "appearance.window.frost" => slider_control(
            state,
            &entity,
            id,
            state.values.frost as f64,
            0.0,
            100.0,
            5.0,
            "%",
            &p,
        ),
        "appearance.window.backgroundMode" => select_control(
            state,
            &entity,
            id,
            &["none", "color", "image", "url"],
            &["无", "纯色", "本地图片", "网络图片"],
            &state.values.background_mode,
            false,
        ),
        "appearance.window.backgroundUrl" => {
            if state.values.background_mode == "image" {
                let weak = entity.clone();
                let current = state.values.background_url.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(!current.is_empty(), |row| {
                        row.child(
                            div()
                                .max_w(px(360.0))
                                .truncate()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child(current),
                        )
                    })
                    .child(
                        my_gpui_kit::MyButton::new("setting-background-url-pick")
                            .label("选择图片…")
                            .on_click(move |window: &mut Window, cx: &mut App| {
                                let weak = weak.clone();
                                my_gpui_kit::ext::file_dialog::open_file(
                                    window,
                                    cx,
                                    my_gpui_kit::ext::OpenFileOptions::new()
                                        .extensions(["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                                        .prompt("选择背景图片"),
                                    move |outcome, _, cx| {
                                        let my_gpui_kit::ext::FileDialogOutcome::Picked(paths) =
                                            outcome
                                        else {
                                            return;
                                        };
                                        let Some(path) = paths.into_iter().next() else {
                                            return;
                                        };
                                        if let Some(entity) = weak.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.on_event(
                                                    SettingsEvent::SetText(
                                                        "appearance.window.backgroundUrl".into(),
                                                        path.to_string_lossy().into_owned(),
                                                    ),
                                                    cx,
                                                );
                                            });
                                        }
                                    },
                                );
                            }),
                    )
                    .into_any_element()
            } else {
                state
                    .input("setting-background-url")
                    .map(|input| {
                        my_gpui_kit::MyInput::new(input)
                            .id("setting-input-background-url")
                            .accessibility_label(label.clone())
                            .into_any_element()
                    })
                    .unwrap_or_else(|| div().into_any_element())
            }
        }
        "appearance.window.backgroundIntensity" => slider_control(
            state,
            &entity,
            id,
            state.values.background_intensity as f64,
            0.0,
            100.0,
            5.0,
            "%",
            &p,
        ),
        "appearance.floating.ball" => toggle_control(
            state,
            &entity,
            id,
            state.values.floating_ball,
            "显示悬浮球",
        ),
        "appearance.floating.quotaDisplay" => {
            let field_id = id.to_string();
            my_gpui_kit::MySegmented::new("setting-floating-quota-display", ["已用", "剩余", "百分比"])
                .selected(match state.values.floating_quota_display.as_str() {
                    "used" => 0,
                    "remaining" => 1,
                    _ => 2,
                })
                .on_change({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        let value = ["used", "remaining", "percent"][index];
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(
                                    SettingsEvent::SetString(field_id.clone(), value.to_string()),
                                    cx,
                                )
                            });
                        }
                    }
                })
                .into_any_element()
        }
        "appearance.floating.warnThreshold" => slider_control(
            state,
            &entity,
            id,
            state.values.floating_warn_threshold as f64,
            5.0,
            95.0,
            5.0,
            "%",
            &p,
        ),
        "appearance.floating.dangerThreshold" => slider_control(
            state,
            &entity,
            id,
            state.values.floating_danger_threshold as f64,
            10.0,
            100.0,
            5.0,
            "%",
            &p,
        ),
        _ => unavailable(id).into_any_element(),
    };
    field_row(id, label, description, body, p, selected)
}

/// 默认应用级快捷键（GPUI 固定注册；Tauri ShortcutsPanel 只读展示同款）。
pub(super) fn default_shortcut(key: &str) -> &'static str {
    match key {
        "search" => "Ctrl+K",
        "newSession" => "Ctrl+N",
        "fontIncrease" => "Ctrl+=",
        "fontDecrease" => "Ctrl+-",
        "fontReset" => "Ctrl+0",
        _ => "",
    }
}

fn select_control(
    state: &SettingsState,
    entity: &my_gpui_kit::WeakEntity<SettingsState>,
    id: &str,
    values: &'static [&'static str],
    labels: &'static [&'static str],
    current: &str,
    _text: bool,
) -> my_gpui_kit::AnyElement {
    let mut select = my_gpui_kit::MySelect::new(format!("setting-select-{id}"));
    for (value, label) in values.iter().zip(labels.iter()) {
        select = select.option(*value, *label);
    }
    let selected = values.iter().position(|value| *value == current).unwrap_or(0);
    let field_id = id.to_string();
    let entity = entity.clone();
    let _ = state;
    select
        .selected(Some(selected))
        .on_change(move |index, _, cx| {
            let Some(value) = values.get(index) else {
                return;
            };
            if let Some(entity) = entity.upgrade() {
                entity.update(cx, |this, cx| {
                    this.on_event(
                        SettingsEvent::SetString(field_id.clone(), (*value).to_string()),
                        cx,
                    )
                });
            }
        })
        .into_any_element()
}

fn toggle_control(
    _state: &SettingsState,
    entity: &my_gpui_kit::WeakEntity<SettingsState>,
    id: &str,
    checked: bool,
    label: &'static str,
) -> my_gpui_kit::AnyElement {
    let field_id = id.to_string();
    my_gpui_kit::MyToggle::new(format!("setting-toggle-{id}"))
        .checked(checked)
        .label(label)
        .on_change({
            let entity = entity.clone();
            move |value, _, cx| {
                if let Some(entity) = entity.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.on_event(SettingsEvent::SetBool(field_id.clone(), value), cx)
                    });
                }
            }
        })
        .into_any_element()
}

fn slider_control(
    _state: &SettingsState,
    entity: &my_gpui_kit::WeakEntity<SettingsState>,
    id: &str,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    suffix: &'static str,
    p: &my_gpui_kit::theme::Palette,
) -> my_gpui_kit::AnyElement {
    let field_id = id.to_string();
    let entity = (*entity).clone();
    slider::scale_slider(
        format!("setting-slider-{id}"),
        value as f32,
        min as f32,
        max as f32,
        step as f32,
        suffix,
        false,
        p,
        move |value, _, cx| {
            if let Some(entity) = entity.upgrade() {
                entity.update(cx, |this, cx| {
                    this.on_event(
                        SettingsEvent::SetNumber(field_id.clone(), value as f64),
                        cx,
                    )
                });
            }
        },
    )
}

fn reliability_toggle(
    entity: &my_gpui_kit::WeakEntity<SettingsState>,
    key: &'static str,
    checked: bool,
    label: &'static str,
) -> my_gpui_kit::AnyElement {
    let entity = entity.clone();
    my_gpui_kit::MyToggle::new(format!("setting-{key}"))
        .checked(checked)
        .label(label)
        .on_change(move |value, _, cx| {
            if let Some(entity) = entity.upgrade() {
                entity.update(cx, |this, cx| {
                    this.on_event(SettingsEvent::ReliabilityToggle(key, value), cx)
                });
            }
        })
        .into_any_element()
}

fn reliability_lines(
    state: &SettingsState,
    _entity: &my_gpui_kit::WeakEntity<SettingsState>,
    input_id: &'static str,
    hint: &str,
) -> my_gpui_kit::AnyElement {
    let input = state.textarea(input_id).map_or_else(
        || div().into_any_element(),
        |input| {
            my_gpui_kit::MyTextArea::new(input)
                .rows(4)
                .accessibility_label(hint)
                .into_any_element()
        },
    );
    div()
        .flex_col()
        .gap_2()
        .child(input)
        .child(div().text_xs().child(hint.to_string()))
        .into_any_element()
}

pub(super) fn button(
    entity: &my_gpui_kit::WeakEntity<SettingsState>,
    id: String,
    label: &'static str,
    event: SettingsEvent,
) -> my_gpui_kit::MyButton {
    let entity = entity.clone();
    my_gpui_kit::MyButton::new(id)
        .label(label)
        .on_click(move |_, cx| {
            if let Some(entity) = entity.upgrade() {
                entity.update(cx, |this, cx| this.on_event(event.clone(), cx));
            }
        })
}

fn fallback_chain_editor(
    state: &SettingsState,
    entity: &my_gpui_kit::WeakEntity<SettingsState>,
) -> my_gpui_kit::AnyElement {
    let mut editor = div()
        .id("fallback-chain-editor")
        .test_support()
        .flex_col()
        .gap_2();
    for (index, entry) in state
        .reliability_draft
        .custom_fallback_chain
        .iter()
        .enumerate()
    {
        let mut row = div().flex().gap_2().items_center();
        if let Some(input) = state.input(&chain_input_id("selector", index)) {
            row = row.child(
                my_gpui_kit::MyInput::new(input)
                    .id(format!("setting-{}", chain_input_id("selector", index)))
                    .accessibility_label("降级模型选择器"),
            );
        }
        row = row.child(button(
            entity,
            format!("fallback-add-window-{index}"),
            "添加不可用时段",
            SettingsEvent::AddFallbackWindow(index),
        ));
        row = row.child(button(
            entity,
            format!("fallback-remove-{index}"),
            "删除模型",
            SettingsEvent::RemoveFallbackEntry(index),
        ));
        editor = editor.child(row);
        for (window_index, window) in entry.windows.iter().enumerate() {
            let mut window_row = div().flex().gap_2().items_center().pl_4();
            for field in ["start", "end"] {
                let id = window_input_id(index, window_index, field);
                if let Some(input) = state.input(&id) {
                    window_row = window_row.child(
                        my_gpui_kit::MyInput::new(input)
                            .id(format!("setting-{id}"))
                            .accessibility_label(if field == "start" {
                                "开始时间"
                            } else {
                                "结束时间"
                            }),
                    );
                }
            }
            let mut days = div().flex().gap_1();
            for day in 0..=6 {
                let day_entity = entity.clone();
                days = days.child(
                    my_gpui_kit::MyToggle::new(format!(
                        "fallback-day-{index}-{window_index}-{day}"
                    ))
                    .checked(window.days.contains(&day))
                    .label(format!("{day}"))
                    .on_change(move |checked, _, cx| {
                        if let Some(entity) = day_entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                if let Some(window) = this
                                    .reliability_draft
                                    .custom_fallback_chain
                                    .get_mut(index)
                                    .and_then(|entry| entry.windows.get_mut(window_index))
                                {
                                    if checked && !window.days.contains(&day) {
                                        window.days.push(day);
                                    }
                                    if !checked {
                                        window.days.retain(|value| *value != day);
                                    }
                                    this.refresh_reliability_inputs = true;
                                }
                            });
                        }
                    }),
                );
            }
            window_row = window_row
                .child(days)
                .child(div().text_xs().child("0=周日，空=每天；start > end 跨午夜"));
            window_row = window_row.child(button(
                entity,
                format!("fallback-remove-window-{index}-{window_index}"),
                "删除时段",
                SettingsEvent::RemoveFallbackWindow(index, window_index),
            ));
            editor = editor.child(window_row);
        }
    }
    if let Some(input) = state.input("new-fallback-selector") {
        editor = editor.child(
            my_gpui_kit::MyInput::new(input)
                .id("setting-new-fallback-selector")
                .accessibility_label("新降级模型选择器"),
        );
    }
    editor
        .child(button(
            entity,
            "fallback-add-entry".into(),
            "添加降级模型",
            SettingsEvent::AddFallbackEntry,
        ))
        .into_any_element()
}

fn autoswitch_panel(
    state: &SettingsState,
    entity: &my_gpui_kit::WeakEntity<SettingsState>,
) -> my_gpui_kit::AnyElement {
    let mut panel = div()
        .id("autoswitch-panel")
        .test_support()
        .flex_col()
        .gap_2()
        .child(div().text_xs().child(
            "配额耗尽、定时或应用启动时切换会话模型；运行中即时切换，未运行会话登记待切换。",
        ));
    for (index, rule) in state.autoswitch.rules.iter().enumerate() {
        let mut row = div()
            .id(format!("autoswitch-rule-{}", rule.id))
            .test_support()
            .flex()
            .gap_2()
            .items_center();
        row = row.child(
            my_gpui_kit::MyTag::new(rule.name.clone()).tone(if rule.enabled {
                my_gpui_kit::MyTone::Success
            } else {
                my_gpui_kit::MyTone::Neutral
            }),
        );
        row = row.child(div().text_xs().child(format!(
            "{:?} · {} → {} · {} {:?}",
            rule.kind, rule.from_selector, rule.to_selector, rule.time, rule.weekdays
        )));
        let toggle_entity = entity.clone();
        let toggle_id = rule.id.clone();
        row = row.child(
            my_gpui_kit::MyToggle::new(format!("autoswitch-toggle-{}", rule.id))
                .checked(rule.enabled)
                .label("启用")
                .on_change(move |value, _, cx| {
                    if let Some(entity) = toggle_entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(
                                SettingsEvent::AutoSwitchToggle(toggle_id.clone(), value),
                                cx,
                            )
                        });
                    }
                }),
        );
        row = row.child(button(
            entity,
            format!("autoswitch-edit-{}", rule.id),
            "编辑",
            SettingsEvent::AutoSwitchEdit(index),
        ));
        row = row.child(button(
            entity,
            format!("autoswitch-run-{}", rule.id),
            "执行",
            SettingsEvent::RunAutoSwitch(rule.id.clone()),
        ));
        row = row.child(button(
            entity,
            format!("autoswitch-delete-{}", rule.id),
            "删除",
            SettingsEvent::AutoSwitchDelete(rule.id.clone()),
        ));
        panel = panel.child(row);
    }
    panel = panel.child(button(
        entity,
        "autoswitch-add".into(),
        "新增规则",
        SettingsEvent::AutoSwitchAdd,
    ));
    if let Some(rule) = &state.autoswitch_draft {
        panel = panel.child(autoswitch_editor(state, entity, rule));
    }
    panel
        .child(
            div().id("autoswitch-logs").test_support().text_xs().child(
                state
                    .autoswitch
                    .logs
                    .iter()
                    .take(10)
                    .map(|log| {
                        format!(
                            "{} {} {} → {} ({} 会话)",
                            log.at, log.rule, log.from, log.to, log.sessions
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        )
        .into_any_element()
}

fn autoswitch_editor(
    state: &SettingsState,
    entity: &my_gpui_kit::WeakEntity<SettingsState>,
    rule: &super::reliability::AutoSwitchRule,
) -> my_gpui_kit::AnyElement {
    let mut form = div()
        .id(format!("autoswitch-editor-{}", rule.id))
        .test_support()
        .flex_col()
        .gap_2()
        .p_3()
        .border_1();
    for (field, label) in [
        ("name", "规则名称"),
        ("from", "源模型（空=任意）"),
        ("to", "目标模型"),
        ("time", "时间 HH:mm"),
    ] {
        let id = rule_input_id(&rule.id, field);
        if let Some(input) = state.input(&id) {
            form = form.child(
                my_gpui_kit::MyInput::new(input)
                    .id(format!("setting-{id}"))
                    .accessibility_label(label)
                    .disabled(rule.kind != AutoSwitchKind::Schedule && field == "time"),
            );
        }
    }
    let kinds = [
        AutoSwitchKind::QuotaDrain,
        AutoSwitchKind::Schedule,
        AutoSwitchKind::AppStart,
    ];
    let index = kinds
        .iter()
        .position(|kind| *kind == rule.kind)
        .unwrap_or(0);
    let select_entity = entity.clone();
    form = form.child(
        my_gpui_kit::MySelect::new(format!("autoswitch-kind-{}", rule.id))
            .option("quotaDrain", "配额耗尽")
            .option("schedule", "定时切换")
            .option("appStart", "应用启动")
            .selected(Some(index))
            .on_change(move |index, _, cx| {
                if let Some(entity) = select_entity.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.on_event(SettingsEvent::AutoSwitchKind(0, kinds[index]), cx)
                    });
                }
            }),
    );
    let mut days = div().flex().gap_1();
    for day in 1..=7 {
        let day_entity = entity.clone();
        days = days.child(
            my_gpui_kit::MyToggle::new(format!("autoswitch-day-{}-{day}", rule.id))
                .checked(rule.weekdays.contains(&day))
                .label(format!(
                    "周{}",
                    ['一', '二', '三', '四', '五', '六', '日'][usize::from(day - 1)]
                ))
                .disabled(rule.kind != AutoSwitchKind::Schedule)
                .on_change(move |checked, _, cx| {
                    if let Some(entity) = day_entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::AutoSwitchWeekday(0, day, checked), cx)
                        });
                    }
                }),
        );
    }
    let primary_entity = entity.clone();
    form = form.child(days).child(
        my_gpui_kit::MyToggle::new(format!("autoswitch-primary-{}", rule.id))
            .checked(rule.switch_primary)
            .label("同步设为默认模型")
            .on_change(move |checked, _, cx| {
                if let Some(entity) = primary_entity.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.on_event(SettingsEvent::AutoSwitchPrimary(0, checked), cx)
                    });
                }
            }),
    );
    form.child(button(
        entity,
        format!("autoswitch-save-{}", rule.id),
        "保存规则",
        SettingsEvent::SaveAutoSwitchDraft,
    ))
    .child(button(
        entity,
        format!("autoswitch-cancel-{}", rule.id),
        "取消",
        SettingsEvent::CancelAutoSwitchDraft,
    ))
    .into_any_element()
}

pub(super) fn field_row(
    id: &str,
    label: String,
    description: Option<String>,
    body: my_gpui_kit::AnyElement,
    p: my_gpui_kit::theme::Palette,
    selected: bool,
) -> my_gpui_kit::AnyElement {
    let mut block = div()
        .flex_1()
        .min_w_0()
        .flex_col()
        .gap_1()
        .child(div().text_sm().child(label));
    if let Some(description) = description {
        block = block.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(description),
        );
    }
    div()
        .flex()
        .items_center()
        .gap_4()
        .px_3()
        .py_3()
        .rounded(px(8.0))
        .border_1()
        .border_color(if selected { p.accent } else { p.border_subtle })
        .child(block)
        .child(
            // 控件区必须有确定宽度：MyInput/MySlider 内部用 w_full/size_full，
            // 在 flex 行的 auto 宽度容器里会按 0 宽测量，输入框与滑杆会塌成小方块。
            div()
                .id(format!("setting-control-{}", id))
                .test_support()
                .w(px(240.0))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(body),
        )
        .id(format!("setting-{id}"))
        .test_support()
        .into_any_element()
}

/// 主题分段控件索引，与 `["深色", "浅色", "跟随系统"]` 选项顺序一致。
fn theme_mode_index(theme: &str) -> usize {
    match theme {
        "light" => 1,
        "system" => 2,
        _ => 0,
    }
}

pub(super) fn unavailable(id: &str) -> impl IntoElement {
    div()
        .px_3()
        .py_2()
        .rounded(px(6.0))
        .text_xs()
        .text_color(my_gpui_kit::rgb(0x9aa0a6))
        .child(format!("未迁移：{id} 尚无 GPUI 生效路径"))
}

pub(super) fn field_label(state: &SettingsState, id: &str) -> String {
    field(state, id)
        .map(|field| state.language.text(&field.label).to_string())
        .unwrap_or_else(|| id.to_string())
}

pub(super) fn field_description(state: &SettingsState, id: &str) -> Option<String> {
    field(state, id).and_then(|field| {
        field
            .desc
            .as_ref()
            .map(|label| state.language.text(label).to_string())
    })
}

pub(super) fn field<'a>(
    _state: &'a SettingsState,
    id: &'a str,
) -> Option<&'a super::model::Field> {
    Catalog::get().fields.iter().find(|field| field.id == id)
}

#[cfg(test)]
mod tests {
    use super::theme_mode_index;

    #[test]
    fn theme_mode_index_matches_segment_options() {
        // 选项顺序：["深色", "浅色", "跟随系统"]
        assert_eq!(theme_mode_index("dark"), 0);
        assert_eq!(theme_mode_index("light"), 1);
        assert_eq!(theme_mode_index("system"), 2);
    }
}
