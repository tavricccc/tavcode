use super::*;

pub(super) fn render_model_picker_popover(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let target_tid = thread.map(|thr| thr.id.clone());
    let (cur_inst_id, cur_model, cur_thinking, cur_mode) = if let Some(thr) = thread {
        (
            thr.provider_instance_id.clone(),
            thr.model.clone(),
            thr.thinking_level,
            thr.runtime_mode,
        )
    } else {
        (
            app.selected_provider_instance_id.clone().unwrap_or_default(),
            app.selected_model.clone(),
            app.selected_thinking,
            app.selected_runtime_mode,
        )
    };

    let env_id = thread
        .map(|thr| thr.environment_id.clone())
        .or_else(|| app.draft_env().map(str::to_string));
    let providers: Vec<ProviderInstance> = app
        .instances_for(env_id.as_deref())
        .iter()
        .filter(|i| i.enabled)
        .cloned()
        .collect();
    let rail = app.model_picker_rail.clone();
    let query = app.model_search_input.read(cx).text().trim().to_lowercase();

    let rows: Vec<(ProviderInstance, ProviderModelInfo, String)> = providers
        .iter()
        .flat_map(|inst| {
            inst.models
                .clone()
                .unwrap_or_default()
                .into_iter()
                .map(|m| {
                    let key = format!("{}:{}", inst.id, m.id);
                    (inst.clone(), m, key)
                })
        })
        .filter(|(inst, m, key)| {
            let rail_ok = match &rail {
                Some(r) => inst.id == *r,
                None => app.favorite_models.contains(key),
            };
            let q_ok = query.is_empty()
                || m.label.to_lowercase().contains(&query)
                || m.id.to_lowercase().contains(&query);
            rail_ok && q_ok
        })
        .collect();

    let selected_inst = providers.iter().find(|i| i.id == cur_inst_id);
    let selected_driver = selected_inst
        .map(|i| i.driver)
        .or_else(|| thread.map(|thr| thr.provider_driver))
        .unwrap_or(DriverKind::Claude);
    let selected_info = selected_inst
        .and_then(|i| i.models.as_ref())
        .and_then(|ms| ms.iter().find(|m| m.id == cur_model))
        .cloned();
    let thinking_levels = selected_info
        .as_ref()
        .and_then(|m| m.thinking_levels.clone())
        .unwrap_or_default();
    let show_runtime_mode = selected_driver.supports_runtime_mode();

    let manage_env = env_id.clone();
    let style = t.ui.components.model_picker.get(app.size_class);
    let composer = t.ui.components.composer.get(app.size_class);
    let phone = app.phone.active();
    let gap = if pane_width < composer.narrow_below { composer.outer_padding_x_narrow } else { composer.outer_padding_x };
    let room = pane_width - gap * 2.0;
    let narrow = room < style.width + 44.0;
    let width = if narrow { room.max(280.0) } else { style.width };
    let font = px(style.font_size);
    let mark_size = if phone { 20.0 } else { 17.0 };

    let account = rail.as_ref().and_then(|id| providers.iter().find(|i| i.id == *id));
    let title = account.map_or_else(|| t.ui.text.phone.favorites.to_string(), |i| i.display_name.clone());
    let sheet = SheetHandle::default();
    let manage_sheet = sheet.clone();
    let rail_button = |id: gpui::ElementId, picked: bool, name: String| {
        div()
            .id(id)
            .w_full()
            .h(px(style.rail_row_height))
            .flex_none()
            .rounded(px(t.nested_radius(t.radius(style.radius), RAIL_PADDING)))
            .flex()
            .items_center()
            .justify_center()
            .map(|s| if picked { s.bg(t.accent_surface) } else { s.hover(|h| h.bg(t.hover_overlay())) })
            .active(|s| s.opacity(0.72))
            .tip(name, t)
    };
    let rail_color = |picked: bool| if picked { t.accent_surface_foreground } else { t.text_muted };

    let option_row = |label: &'static str, select: AnyElement| {
        div()
            .h(px(style.rail_row_height))
            .pl(px(12.0))
            .pr(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .text_size(font)
            .child(label)
            .child(select)
    };
    let level_target = target_tid.clone();
    let mode_target = target_tid.clone();
    let level_choices = thinking_levels.clone();
    let options = (!thinking_levels.is_empty() || show_runtime_mode).then(|| {
        div()
            .flex_none()
            .mt(px(6.0))
            .rounded(px(t.radius(style.row_radius)))
            .bg(if phone { t.muted } else { t.canvas })
            .when(!thinking_levels.is_empty(), |el| {
                let select = render_select(
                    app,
                    THINKING_SELECT,
                    thinking_levels.iter().map(|level| SelectOption::new(level.label(), level.label())).collect(),
                    cur_thinking.label(),
                    SelectLook::Row,
                    t,
                    cx,
                    move |this, picked, cx| {
                        if let Some(level) = level_choices.iter().find(|level| level.label() == picked) {
                            this.update_thread_model(level_target.as_deref(), None, None, Some(*level), None, cx);
                        }
                    },
                );
                el.child(option_row("思考程度", select.into_any_element()))
            })
            .when(show_runtime_mode, |el| {
                let select = render_select(
                    app,
                    ACCESS_SELECT,
                    RUNTIME_MODES.iter().map(|mode| SelectOption::new(mode.label(), mode.label())).collect(),
                    cur_mode.label(),
                    SelectLook::Row,
                    t,
                    cx,
                    move |this, picked, cx| {
                        if let Some(mode) = RUNTIME_MODES.iter().find(|mode| mode.label() == picked) {
                            this.update_thread_model(mode_target.as_deref(), None, None, None, Some(*mode), cx);
                        }
                    },
                );
                el.child(option_row("存取權限", select.into_any_element()))
            })
    });

    let content = div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                // Favorites, accounts and the way to their settings, as icons.
                .child(
                    div()
                        .w(px(style.rail_width))
                        .flex_none()
                        .p(px(RAIL_PADDING))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            crate::ui::bounce::bouncy_box("mp-rail-bounce", div()
                                .id("mp-rail-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(3.0)))
                                .child(
                                    rail_button("mp-rail-fav".into(), rail.is_none(), t.ui.text.phone.favorites.to_string())
                                        .on_pick(cx.listener(|this, _, _, cx| {
                                            this.model_picker_rail = None;
                                            cx.notify();
                                        }))
                                        .child(icon("star-filled", mark_size, rail_color(rail.is_none()))),
                                )
                                .children(providers.iter().enumerate().map(|(i, inst)| {
                                    let id = inst.id.clone();
                                    rail_button(("mp-inst", i).into(), rail.as_deref() == Some(inst.id.as_str()), inst.display_name.clone())
                                        .on_pick(cx.listener(move |this, _, _, cx| {
                                            this.model_picker_rail = Some(id.clone());
                                            cx.notify();
                                        }))
                                        .child(app.provider_mark(env_id.as_deref(), inst.driver, &inst.badge, mark_size))
                                })),
                        )
                        .child(
                            rail_button("mp-manage".into(), false, "管理供應商".into())
                                .on_tap(cx.listener(move |this, _, window, cx| {
                                    this.dismiss(&manage_sheet, close_model_picker, window);
                                    this.open_settings(SettingsSection::Providers, cx);
                                    if let Some(id) = &manage_env {
                                        crate::ui::modals::settings::providers::select_provider_device(this, id.clone(), cx);
                                    }
                                    cx.notify();
                                }))
                                .child(icon("settings", mark_size, t.text_muted)),
                        ),
                )
                // Models of the picked account, and how they run.
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(8.0))
                        .pb(px(6.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(34.0))
                                .flex_none()
                                .pl(px(6.0))
                                .flex()
                                .items_center()
                                .text_size(px(t.ui.tokens.typography.styles.label.size))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_muted)
                                .child(div().flex_1().min_w_0().truncate().child(title))
                                .when_some(rail.clone(), |el, id| {
                                    let busy = app.discovering_models.is_some();
                                    let refresh_env = env_id.clone();
                                    el.child(
                                        icon_button(
                                            "mp-refresh",
                                            "rotate-cw",
                                            "重新整理模型",
                                            if phone { 34.0 } else { 26.0 },
                                            false,
                                            t,
                                            cx.listener(move |this, _, _, cx| {
                                                this.refresh_models(id.clone(), refresh_env.as_deref(), cx);
                                            }),
                                        )
                                        .when(busy, |s| s.opacity(0.5)),
                                    )
                                }),
                        )
                        .child(bouncy_area(
                            "mp-model-bounce",
                            div()
                                .id("mp-model-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .when(rows.is_empty(), |el| {
                                    let empty_msg = if providers.is_empty() {
                                        "請先到「管理」新增或啟用供應商"
                                    } else if !query.is_empty() {
                                        "查無模型"
                                    } else if app.discovering_models.is_some() {
                                        "讀取模型中…"
                                    } else if rail.is_some() {
                                        "尚未取得模型"
                                    } else {
                                        "尚未收藏模型"
                                    };
                                    el.child(
                                        div()
                                            .py(px(24.0))
                                            .flex()
                                            .justify_center()
                                            .text_size(font)
                                            .text_color(t.text_muted)
                                            .child(empty_msg),
                                    )
                                })
                                .children(rows.into_iter().enumerate().map(|(i, (inst, m, key))| {
                                    let is_cur = inst.id == cur_inst_id && m.id == cur_model;
                                    let is_fav = app.favorite_models.contains(&key);
                                    let iid = inst.id.clone();
                                    let mid = m.id.clone();
                                    let tid = target_tid.clone();
                                    let fav_key = key.clone();
                                    let row_sheet = sheet.clone();
                                    let has_levels = m.thinking_levels.as_ref().is_some_and(|l| !l.is_empty());
                                    let next_think = m.default_thinking_level;
                                    div()
                                        .w_full()
                                        .h(px(style.row_height))
                                        .px(px(6.0))
                                        .rounded(px(t.radius(style.row_radius)))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .text_size(font)
                                        .map(|s| {
                                            if is_cur {
                                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                            } else {
                                                s.hover(|h| h.bg(t.hover_overlay()))
                                            }
                                        })
                                        .child(
                                            div()
                                                .id(("mp-model", i))
                                                .flex_1()
                                                .min_w_0()
                                                .h_full()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .on_pick(cx.listener(move |this, _, window, cx| {
                                                    this.update_thread_model(
                                                        tid.as_deref(),
                                                        Some(iid.clone()),
                                                        Some(mid.clone()),
                                                        next_think,
                                                        None,
                                                        cx,
                                                    );
                                                    if !has_levels {
                                                        this.dismiss(&row_sheet, close_model_picker, window);
                                                    }
                                                }))
                                                .when(rail.is_none(), |s| {
                                                    s.child(
                                                        // One width, so names line up with and without a badge.
                                                        div().w(px(36.0)).flex_none().flex().child(
                                                            app.provider_mark(env_id.as_deref(), inst.driver, &inst.badge, 16.0),
                                                        ),
                                                    )
                                                })
                                                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(m.label)))
                                                .when(is_cur, |s| s.child(icon("check", 14.0, t.accent_surface_foreground))),
                                        )
                                        .child(
                                            div()
                                                .id(("mp-fav", i))
                                                .group(FACE_GROUP)
                                                .relative()
                                                .size(px((style.row_height - 6.0).max(22.0)))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(face(style.row_height - 6.0, Some(style.row_height - 6.0), style.row_height, None, t))
                                                .on_tap(cx.listener(move |this, _, _, cx| {
                                                    if !this.favorite_models.remove(&fav_key) {
                                                        this.favorite_models.insert(fav_key.clone());
                                                    }
                                                    this.save_ui_state_soon(cx);
                                                    cx.notify();
                                                }))
                                                .child(icon(
                                                    if is_fav { "star-filled" } else { "star" },
                                                    if phone { 15.0 } else { 13.0 },
                                                    if is_fav {
                                                        gpui::Hsla::from(t.accent)
                                                    } else {
                                                        alpha(t.text_muted, 0.55)
                                                    },
                                                )),
                                        )
                                })),
                        ))
                        .children(options),
                ),
        )
        .child(
            div()
                .flex_none()
                .p(px(8.0))
                .child(
                    div()
                        .h(px(style.search_height))
                        .px(px(14.0))
                        .rounded(px(t.control_radius()))
                        .bg(if phone { t.muted } else { t.canvas })
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(style.font_size.max(13.0)))
                        .child(icon("search", 16.0, t.text_muted))
                        .child(div().flex_1().min_w_0().child(app.model_search_input.clone())),
                ),
        );

    if phone {
        let look = &t.ui.components.phone;
        // With the keyboard up a share of what is left would be too little for the list.
        let height = (app.usable_height * look.model_sheet_share).max(480.0).min(look.model_sheet_max_height);
        let close = cx.listener(|this: &mut TavcodeApp, _: &(), _, cx| {
            close_model_picker(this);
            cx.notify();
        });
        return Sheet::new("model-sheet", sheet.clone(), t, move |window, cx| close(&(), window, cx))
            .height(SheetHeight::Fixed(height))
            .child(content)
            .into_any_element();
    }
    let picker = popup("model-picker-popover", t)
        .p_0()
        .gap_0()
        .absolute()
        .bottom(px(54.0))
        .right(px(if narrow { 0.0 } else { 44.0 }))
        .w(px(width))
        .h(px(style.height))
        .max_h(px((app.usable_height - 180.0).max(200.0)))
        .rounded(px(t.radius(style.radius)))
        .bg(t.color(style.background))
        .border_1()
        .border_color(t.border)
        .overflow_hidden()
        .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
            if this.close_model_select() {
                cx.notify();
            }
        }))
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            close_model_picker(this);
            cx.notify();
        }))
        .child(content);
    fade_in(picker, "model-picker-in")
}

fn close_model_picker(app: &mut TavcodeApp) {
    app.model_picker_open = false;
    app.model_picker_target = None;
    app.close_model_select();
}
