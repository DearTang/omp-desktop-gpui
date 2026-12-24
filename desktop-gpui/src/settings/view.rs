use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::{
    model::Catalog,
    reliability::{AutoSwitchKind, FallbackMode},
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
    let off = cx.global::<my_gpui_kit::KitConfig>().theme.palette.border_strong;
    gpui_component::theme::Theme::update(cx, |theme| {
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
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let label = field_label(state, id);
    let description = field_description(state, id);
    let selected = state.selected_field.as_deref() == Some(id);
    let body = match id {
        "appearance.theme.mode" => {
            let mode = match state.values.theme.as_str() {
                "light" => 0,
                "system" => 2,
                _ => 1,
            };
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
        "appearance.theme.accentHue" => my_gpui_kit::MySlider::new("setting-accent-hue")
            .min(0.0)
            .max(360.0)
            .step(1.0)
            .value(state.values.accent_hue)
            .suffix("°")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::Accent(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
        "appearance.typography.fontSize" => my_gpui_kit::MySlider::new("setting-font-scale")
            .min(0.5)
            .max(2.0)
            .step(0.05)
            .value(state.values.font_size_scale)
            .suffix("×")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.on_event(SettingsEvent::FontScale(value), cx)
                        });
                    }
                }
            })
            .into_any_element(),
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
            let split = my_gpui_kit::MySlider::new("setting-split")
                .min(25.0)
                .max(75.0)
                .step(1.0)
                .value(state.values.split_ratio * 100.0)
                .suffix("%")
                .on_change({
                    let entity = entity.clone();
                    move |value, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(SettingsEvent::Split(value / 100.0), cx)
                            });
                        }
                    }
                })
                .into_any_element();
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
        "general.runtime.askTimeoutMinutes" => {
            my_gpui_kit::MySlider::new("setting-ask-timeout-minutes")
                .min(1.0)
                .max(30.0)
                .step(1.0)
                .value(state.values.ask_timeout_minutes as f32)
                .suffix("分钟")
                .disabled(!state.values.ask_timeout_enabled)
                .on_change({
                    let entity = entity.clone();
                    move |value, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.on_event(SettingsEvent::AskTimeoutMinutes(value as i64), cx)
                            });
                        }
                    }
                })
                .into_any_element()
        }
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
        "model.reliability.retryAttempts" => my_gpui_kit::MySlider::new("setting-retry-attempts")
            .min(1.0)
            .max(5.0)
            .step(1.0)
            .value(state.reliability_draft.retry_max_attempts as f32)
            .suffix("次")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.reliability_draft.retry_max_attempts = value as u32;
                        });
                    }
                }
            })
            .into_any_element(),
        "model.reliability.retryInterval" => my_gpui_kit::MySlider::new("setting-retry-interval")
            .min(1.0)
            .max(10.0)
            .step(1.0)
            .value(state.reliability_draft.retry_interval_seconds as f32)
            .suffix("秒")
            .on_change({
                let entity = entity.clone();
                move |value, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.reliability_draft.retry_interval_seconds = value as u64;
                        });
                    }
                }
            })
            .into_any_element(),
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
        | "model.reliability.switchTo" => div().into_any_element(),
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
        _ => unavailable(id).into_any_element(),
    };
    field_row(id, label, description, body, p, selected)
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

fn button(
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

fn field_row(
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
            div()
                .id(format!("setting-control-{}", id))
                .test_support()
                .child(body),
        )
        .id(format!("setting-{id}"))
        .test_support()
        .into_any_element()
}

fn unavailable(id: &str) -> impl IntoElement {
    div()
        .px_3()
        .py_2()
        .rounded(px(6.0))
        .text_xs()
        .text_color(my_gpui_kit::rgb(0x9aa0a6))
        .child(format!("未迁移：{id} 尚无 GPUI 生效路径"))
}

fn field_label(state: &SettingsState, id: &str) -> String {
    state.language.text(&field(state, id).label).to_string()
}

fn field_description(state: &SettingsState, id: &str) -> Option<String> {
    field(state, id)
        .desc
        .as_ref()
        .map(|label| state.language.text(label).to_string())
}

fn field<'a>(_state: &'a SettingsState, id: &'a str) -> &'a super::model::Field {
    Catalog::get()
        .fields
        .iter()
        .find(|field| field.id == id)
        .expect("字段必须存在于元数据表")
}
