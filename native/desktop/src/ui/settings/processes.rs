//! Processes settings section — exact parity with `ProcessesSection` in `SettingsProcesses.tsx`.

use crate::icons::{driver_icon_color, driver_icon_path};
use crate::protocol::{DriverKind, Thread, TrackedProcess};
use crate::theme::ThemeTokens;
use crate::ui::modals::settings::{
    BtnVariant, ConfirmActionKind, ModalSignal, PendingConfirm, ProcessGrouping, StatusTone,
    render_md_btn, render_md_icon_btn, render_md_segmented, render_md_status,
};
use crate::ui::{TavcodeApp, UiSignal};
use chrono::{DateTime, Utc};
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px, svg};
use std::collections::HashMap;

struct ProcessGroup<'a> {
    key: String,
    title: String,
    driver: Option<DriverKind>,
    rows: Vec<(&'a TrackedProcess, Option<&'a Thread>)>,
}

fn group_processes<'a>(
    processes: &'a [TrackedProcess],
    threads: &'a [Thread],
    mode: ProcessGrouping,
) -> Vec<ProcessGroup<'a>> {
    let by_id: HashMap<(&str, &str), &Thread> = threads
        .iter()
        .map(|t| ((t.environment_id.as_str(), t.id.as_str()), t))
        .collect();
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, ProcessGroup<'a>> = HashMap::new();

    for proc in processes {
        let thread = proc
            .thread_id
            .as_deref()
            .and_then(|tid| by_id.get(&(proc.environment_id.as_str(), tid)).copied());
        let driver = thread.map(|t| t.provider_driver);
        let project = thread.and_then(|t| t.project_id.as_deref().or(t.project_name.as_deref()));
        let key = match mode {
            ProcessGrouping::Agent => driver.map(|d| d.as_str().to_string()).unwrap_or_else(|| "unknown".to_string()),
            ProcessGrouping::Project => match project {
                Some(p) => format!("{}:{p}", proc.environment_id),
                None => "unknown".to_string(),
            },
        };
        if !map.contains_key(&key) {
            let title = match mode {
                ProcessGrouping::Project => thread
                    .and_then(|t| t.project_name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "無專案".to_string()),
                ProcessGrouping::Agent => driver
                    .map(|d| d.label().to_string())
                    .unwrap_or_else(|| "未知 Agent".to_string()),
            };
            order.push(key.clone());
            map.insert(
                key.clone(),
                ProcessGroup {
                    key: key.clone(),
                    title,
                    driver: if mode == ProcessGrouping::Agent {
                        driver
                    } else {
                        None
                    },
                    rows: Vec::new(),
                },
            );
        }
        if let Some(g) = map.get_mut(&key) {
            g.rows.push((proc, thread));
        }
    }
    order.into_iter().filter_map(|k| map.remove(&k)).collect()
}

fn format_uptime(started_at: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(started_at) else {
        return "-".to_string();
    };
    let secs = Utc::now()
        .signed_duration_since(dt.with_timezone(&Utc))
        .num_seconds()
        .max(0);
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{secs}s")
    }
}

pub fn refresh_processes_now(app: &mut TavcodeApp) {
    app.modal_state.process_refreshing = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        match api.list_processes(None).await {
            Ok(list) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProcessesReloaded(list)));
            }
            Err(_) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProcessesBusyDone));
            }
        }
    });
}

pub fn kill_process_confirmed(app: &mut TavcodeApp, id: String, env_id: String) {
    let base = app.base_url_for_env(&env_id).ok().flatten();
    app.modal_state.process_busy_id = Some(id.clone());
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        match api.kill_process(&id, base.as_deref()).await {
            Ok(_) => {
                let _ = tx.send(UiSignal::Toast {
                    text: "已終止程序".to_string(),
                    is_error: false,
                });
                if let Ok(list) = api.list_processes(None).await {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProcessesReloaded(list)));
                } else {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProcessesBusyDone));
                }
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProcessesBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("終止失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
}

pub fn kill_orphans_confirmed(app: &mut TavcodeApp) {
    app.modal_state.process_killing_all = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        match api.kill_orphan_processes(None).await {
            Ok(v) => {
                let killed = v.get("killed").and_then(|n| n.as_u64()).unwrap_or(0);
                let _ = tx.send(UiSignal::Toast {
                    text: format!("已清除 {killed} 個孤兒程序"),
                    is_error: false,
                });
                if let Ok(list) = api.list_processes(None).await {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProcessesReloaded(list)));
                } else {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProcessesBusyDone));
                }
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProcessesBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("清除失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
}

pub fn render_processes_section(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let dark = app.dark_mode;
    let mode = app.modal_state.process_grouping;
    let mode_str = match mode {
        ProcessGrouping::Agent => "agent",
        ProcessGrouping::Project => "project",
    };
    let groups = group_processes(&app.processes, &app.threads, mode);
    let total = app.processes.len();
    let orphan_count = app.processes.iter().filter(|p| p.status == "orphan").count();

    let count_text = {
        let mut s = if total > 0 {
            format!("{total} 個處理程序")
        } else {
            "背景程序".to_string()
        };
        if orphan_count > 0 {
            s.push_str(&format!(" · {orphan_count} 個孤兒程序"));
        }
        s
    };

    div()
        .flex()
        .flex_col()
        .gap(px(20.0))
        // Header row
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(t.text_muted)
                        .child(SharedString::from(count_text)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .when(total > 0, |el| {
                            el.child(render_md_segmented(
                                "proc-group",
                                &[("agent", "依 Agent"), ("project", "依專案")],
                                mode_str,
                                Some(t.muted),
                                t,
                                cx,
                                |this, v, cx| {
                                    this.modal_state.process_grouping = if v == "project" {
                                        ProcessGrouping::Project
                                    } else {
                                        ProcessGrouping::Agent
                                    };
                                    cx.notify();
                                },
                            ))
                        })
                        .child(render_md_icon_btn(
                            "proc-refresh-btn",
                            "icons/refresh-cw.svg",
                            BtnVariant::Secondary,
                            false,
                            app.modal_state.process_refreshing,
                            t,
                            cx.listener(|this, _, _, cx| {
                                refresh_processes_now(this);
                                cx.notify();
                            }),
                        ))
                        .when(orphan_count > 0, |el| {
                            el.child(render_md_btn(
                                "proc-kill-orphans",
                                format!("結束所有孤兒程序 ({orphan_count})"),
                                None,
                                BtnVariant::DangerFilled,
                                false,
                                app.modal_state.process_killing_all,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.modal_state.confirm = Some(PendingConfirm {
                                        message: "結束所有孤兒程序？".to_string(),
                                        confirm_label: "結束".to_string(),
                                        action: ConfirmActionKind::KillOrphans,
                                    });
                                    cx.notify();
                                }),
                            ))
                        }),
                ),
        )
        // Body
        .child(if total == 0 {
            div()
                .rounded(px(t.radius(22.0)))
                .bg(t.muted)
                .py(px(28.0))
                .px(px(16.0))
                .flex()
                .justify_center()
                .text_size(px(13.0))
                .text_color(t.text_muted)
                .child("目前沒有追蹤中的背景程序")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .children(groups.into_iter().enumerate().map(|(gi, group)| {
                    let gkey = format!("{mode_str}:{}", group.key);
                    let open = !app.modal_state.process_collapsed_groups.contains(&gkey);
                    let gkey_toggle = gkey.clone();
                    let row_count = group.rows.len();
                    let (icon_path, icon_color) = if let Some(drv) = group.driver {
                        (driver_icon_path(drv), driver_icon_color(drv, dark))
                    } else if mode == ProcessGrouping::Project {
                        ("icons/folder.svg", t.text_muted)
                    } else {
                        ("icons/bot.svg", t.text_muted)
                    };

                    div()
                        .rounded(px(t.radius(22.0)))
                        .bg(t.muted)
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id(SharedString::from(format!("proc-grp-{gi}")))
                                .px(px(16.0))
                                .py(px(14.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this
                                        .modal_state
                                        .process_collapsed_groups
                                        .remove(&gkey_toggle)
                                    {
                                        this.modal_state
                                            .process_collapsed_groups
                                            .insert(gkey_toggle.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path(if open {
                                            "icons/chevron-down.svg"
                                        } else {
                                            "icons/chevron-right.svg"
                                        })
                                        .size(px(14.0))
                                        .text_color(t.text_muted),
                                )
                                .child(svg().path(icon_path).size(px(16.0)).text_color(icon_color))
                                .child(div().truncate().child(SharedString::from(group.title)))
                                .child(
                                    div()
                                        .ml_auto()
                                        .text_size(px(12.0))
                                        .text_color(t.text_muted)
                                        .child(SharedString::from(row_count.to_string())),
                                ),
                        )
                        .when(open, |el| {
                            el.child(
                                div()
                                    .px(px(8.0))
                                    .pb(px(8.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .children(group.rows.into_iter().enumerate().map(
                                        |(ri, (proc, thread))| {
                                            let pid = proc.pid;
                                            let proc_id = proc.id.clone();
                                            let env_id = proc.environment_id.clone();
                                            let busy = app.modal_state.process_busy_id.as_deref()
                                                == Some(proc.id.as_str());
                                            let (tone, st_icon, st_lbl) = match proc.status.as_str() {
                                                "orphan" => (
                                                    StatusTone::Error,
                                                    Some("icons/circle-alert.svg"),
                                                    "孤兒程序",
                                                ),
                                                "detached" => (
                                                    StatusTone::Warning,
                                                    Some("icons/clock-3.svg"),
                                                    "背景執行",
                                                ),
                                                _ => (StatusTone::Accent, None, "執行中"),
                                            };
                                            let mut metas: Vec<String> = Vec::new();
                                            if mode == ProcessGrouping::Agent {
                                                if let Some(pn) =
                                                    thread.and_then(|th| th.project_name.as_deref())
                                                {
                                                    if !pn.is_empty() {
                                                        metas.push(pn.to_string());
                                                    }
                                                }
                                            }
                                            if !proc.ports.is_empty() {
                                                let ps = proc
                                                    .ports
                                                    .iter()
                                                    .map(|p| p.to_string())
                                                    .collect::<Vec<_>>()
                                                    .join(", ");
                                                metas.push(format!("連接埠 {ps}"));
                                            }
                                            if let Some(mb) = proc.memory_mb {
                                                metas.push(format!("{} MB", mb.round() as u64));
                                            }
                                            metas.push(format_uptime(&proc.started_at));
                                            if !proc.environment_name.is_empty() {
                                                metas.push(proc.environment_name.clone());
                                            }

                                            div()
                                                .px(px(14.0))
                                                .py(px(12.0))
                                                .rounded(px(t.radius(16.0)))
                                                .bg(t.canvas)
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(12.0))
                                                .text_size(px(12.5))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(8.0))
                                                                .when(
                                                                    mode == ProcessGrouping::Project,
                                                                    |s| {
                                                                        s.when_some(
                                                                            thread,
                                                                            |el2, th| {
                                                                                el2.child(
                                                                                    svg()
                                                                                        .path(driver_icon_path(th.provider_driver))
                                                                                        .size(px(14.0))
                                                                                        .text_color(driver_icon_color(th.provider_driver, dark)),
                                                                                )
                                                                            },
                                                                        )
                                                                    },
                                                                )
                                                                .child(
                                                                    div()
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .truncate()
                                                                        .child(SharedString::from(
                                                                            if proc.label.is_empty() {
                                                                                proc.command_line.clone()
                                                                            } else {
                                                                                proc.label.clone()
                                                                            },
                                                                        )),
                                                                )
                                                                .child(render_md_status(
                                                                    st_lbl, st_icon, tone, t,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.5))
                                                                .text_color(t.text_muted)
                                                                .truncate()
                                                                .child(SharedString::from(format!(
                                                                    "PID {pid} · {}",
                                                                    proc.command_line
                                                                ))),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_wrap()
                                                                .items_center()
                                                                .gap(px(8.0))
                                                                .text_size(px(11.5))
                                                                .text_color(t.text_muted)
                                                                .children(metas.into_iter().map(
                                                                    |m| {
                                                                        div().child(
                                                                            SharedString::from(m),
                                                                        )
                                                                    },
                                                                )),
                                                        ),
                                                )
                                                .child(render_md_btn(
                                                    SharedString::from(format!(
                                                        "proc-kill-{gi}-{ri}"
                                                    )),
                                                    "結束",
                                                    None,
                                                    BtnVariant::Danger,
                                                    true,
                                                    busy,
                                                    t,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.modal_state.confirm =
                                                            Some(PendingConfirm {
                                                                message: format!(
                                                                    "結束程序 {pid}？"
                                                                ),
                                                                confirm_label: "結束".to_string(),
                                                                action:
                                                                    ConfirmActionKind::KillProcess {
                                                                        id: proc_id.clone(),
                                                                        env_id: env_id.clone(),
                                                                    },
                                                            });
                                                        cx.notify();
                                                    }),
                                                ))
                                        },
                                    )),
                            )
                        })
                }))
                .into_any_element()
        })
        .into_any_element()
}
