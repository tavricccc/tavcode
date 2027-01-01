//! Choose a device and a directory together. Browsing leaves the draft untouched.
use super::TavcodeApp;
use super::parts::{Tactile, TooltipExt, choice_state, icon, popup_row};
use super::modals::settings::render_segments;
use super::peers::FolderBrowse;
use super::phone::filter_chip;
use super::phone::sheet::{Sheet, SheetHandle, SheetHeight, sheet_row};
use super::projects::collect_project_choices;
use crate::theme::ThemeTokens;
use gpui::Focusable;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, FontWeight, SharedString, Stateful, Window, div, prelude::*, px, rgba,
};

fn button(id: impl Into<ElementId>, selected: bool, t: &ThemeTokens) -> Stateful<Div> {
    choice_state(
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(36.0))
            .px(px(10.0))
            .rounded(px(t.control_radius()))
            .cursor_pointer(),
        selected,
        t,
    )
}

const TITLE: &str = "選擇專案或資料夾";
const RECENT: &str = "recent";

/// The devices to choose from: those that can be reached and the one chosen. `None` if that leaves no choice.
fn devices(app: &TavcodeApp, b: &FolderBrowse) -> Option<Vec<(String, String, bool)>> {
    let online = app.online_devices();
    let devices: Vec<_> = app
        .devices()
        .into_iter()
        .map(|(id, name)| {
            let reachable = online.contains(&id);
            let note = if !reachable {
                "（離線）"
            } else if app.is_this_machine(&id) {
                "（本機）"
            } else {
                ""
            };
            (id, format!("{name}{note}"), reachable)
        })
        .filter(|(id, _, reachable)| *reachable || *id == b.env_id)
        .collect();
    (devices.len() > 1).then_some(devices)
}

fn tabs(b: &FolderBrowse, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let env = b.env_id.clone();
    let options = vec![(RECENT, "最近專案".into()), ("browse", "瀏覽資料夾".into())];
    let active = if b.projects { RECENT } else { "browse" };
    render_segments("picker-tab".into(), options, active, Some(t.muted), t, cx, move |this, tab, cx| {
        if tab != active {
            this.select_folder_device(env.clone(), tab == RECENT, cx);
        }
    })
    .into_any_element()
}

/// The list below the tabs.
fn content(
    app: &TavcodeApp,
    b: &FolderBrowse,
    sheet: Option<&SheetHandle>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let hint = |text: &'static str| div().p(px(12.0)).text_color(t.text_muted).child(text);
    if !app.online_devices().contains(&b.env_id) {
        return hint("電腦尚未連線").into_any_element();
    }
    if !b.projects {
        return folders(app, b, sheet, t, cx);
    }
    let mut rows = Vec::new();
    for choice in collect_project_choices(&app.projects, &app.threads) {
        for path in choice.paths_on(&b.env_id) {
            let selected = app.draft_env() == Some(&b.env_id) && app.new_thread_cwd == path;
            rows.push(project_row(rows.len(), &choice.name, path, selected, b, sheet, t, cx));
        }
    }
    div()
        .id("picker-projects")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .when(rows.is_empty(), |s| s.child(hint("這台電腦還沒有專案，請切換到「瀏覽資料夾」")))
        .children(rows)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn project_row(
    at: usize,
    name: &str,
    path: &str,
    selected: bool,
    b: &FolderBrowse,
    sheet: Option<&SheetHandle>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Stateful<Div> {
    let choose = choose(b.env_id.clone(), path.to_owned(), sheet, cx);
    let row = match sheet {
        Some(_) => sheet_row(("project", at), Some("folder"), selected, t, choose),
        None => popup_row(("project", at), selected, t, choose).child(icon("folder", 18.0, t.text_muted)),
    };
    row.child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .line_height(px(20.0))
            .child(div().truncate().child(name.to_owned()))
            .child(
                div()
                    .truncate()
                    .text_size(t.font(12.0))
                    .line_height(px(16.0))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(t.text_muted)
                    .child(from_home(path)),
            ),
    )
    .tip(path.to_owned(), t)
}

/// Starts the conversation there, and lets the sheet slide away.
fn choose(
    env: String,
    dir: String,
    sheet: Option<&SheetHandle>,
    cx: &mut Context<TavcodeApp>,
) -> Box<dyn Fn(&ClickEvent, &mut Window, &mut App)> {
    let sheet = sheet.cloned();
    Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
        this.apply_draft_target(env.clone(), dir.clone(), cx);
        match &sheet {
            Some(sheet) => sheet.close(window),
            None => this.folder_browse = None,
        }
    }))
}

/// A path with `~` for the folder of the user, which would only repeat in every row.
fn from_home(path: &str) -> String {
    let separator = if path.contains('\\') { '\\' } else { '/' };
    let mut parts = path.splitn(4, separator);
    let (root, users, name) = (parts.next(), parts.next(), parts.next());
    let windows = root.is_some_and(|root| root.ends_with(':'));
    let home = match users {
        Some("Users") => windows || root == Some(""),
        Some("home") => root == Some(""),
        _ => false,
    };
    if !home || name.is_none_or(str::is_empty) {
        return path.to_owned();
    }
    parts.next().map_or("~".to_owned(), |rest| format!("~{separator}{rest}"))
}

pub(super) fn render(
    app: &TavcodeApp,
    b: &FolderBrowse,
    t: &ThemeTokens,
    window: &Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    if app.phone.active() { render_sheet(app, b, t, window, cx) } else { render_dialog(app, b, t, window, cx) }
}

fn render_sheet(
    app: &TavcodeApp,
    b: &FolderBrowse,
    t: &ThemeTokens,
    window: &Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let sheet = SheetHandle::default();
    let style = &t.ui.components.phone;
    let close = cx.listener(|this, _: &(), _, cx| {
        this.folder_browse = None;
        cx.notify();
    });
    let projects = b.projects;
    let devices = devices(app, b).map(|devices| {
        div().id("picker-devices").flex_none().flex().gap(px(6.0)).overflow_x_scroll().children(devices.into_iter().enumerate().map(
            |(i, (id, name, reachable))| {
                filter_chip(("picker-device", i), name, id == b.env_id, false, t).when(reachable, |s| {
                    s.on_pick(cx.listener(move |this, _, _, cx| this.select_folder_device(id.clone(), projects, cx)))
                })
            },
        ))
    });
    Sheet::new("picker-sheet", sheet.clone(), t, move |window, cx| close(&(), window, cx))
        .title(TITLE)
        // The same height for both tabs, so that it does not jump between them.
        .height(SheetHeight::Fixed(f32::from(window.viewport_size().height) * style.model_sheet_share))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .px(px(10.0))
                .pt(px(6.0))
                .text_size(px(style.sheet_font_size))
                .child(div().flex_none().px(px(6.0)).flex().child(tabs(b, t, cx)))
                .children(devices.map(|devices| div().flex_none().px(px(6.0)).child(devices)))
                .child(content(app, b, Some(&sheet), t, cx)),
        )
        .into_any_element()
}

fn render_dialog(
    app: &TavcodeApp,
    b: &FolderBrowse,
    t: &ThemeTokens,
    window: &Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let view = window.viewport_size();
    let projects = b.projects;
    let close = cx.listener(|this, _: &ClickEvent, _, cx| {
        this.folder_browse = None;
        cx.notify();
    });
    let devices = devices(app, b).map(|devices| {
        div()
            .id("picker-devices")
            .flex()
            .flex_none()
            .gap(px(6.0))
            .flex_wrap()
            .max_h(px(84.0))
            .overflow_y_scroll()
            .children(devices.into_iter().enumerate().map(|(i, (id, name, reachable))| {
                button(("picker-device", i), id == b.env_id, t)
                    .child(icon("server", 16.0, t.text_muted))
                    .child(div().max_w(px(190.0)).truncate().child(name))
                    .when(!reachable, |s| s.opacity(0.5))
                    .when(reachable, |s| {
                        s.on_pick(cx.listener(move |this, _, _, cx| this.select_folder_device(id.clone(), projects, cx)))
                    })
            }))
    });
    let panel = div()
        .id("project-picker")
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .w(px((f32::from(view.width) - 24.0).min(760.0)))
        .h(px((f32::from(view.height) - 24.0).min(640.0)))
        .rounded(px(t.card_radius()))
        .bg(t.canvas)
        .shadow(t.shadow(t.dialog().shadow))
        .p(px(18.0))
        .gap(px(8.0))
        .text_size(t.font(14.0))
        .text_color(t.text)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(t.font(17.0)).child(TITLE))
                .child(button("picker-close", false, t).child(icon("x", 18.0, t.text_muted)).on_tap(close)),
        )
        .children(devices)
        .child(div().flex().flex_none().items_center().child(tabs(b, t, cx)).when(app.is_this_machine(&b.env_id), |s| {
            let env = b.env_id.clone();
            s.child(
                button("picker-system", false, t)
                    .ml_auto()
                    .text_color(t.text_muted)
                    .child("系統選擇器")
                    .on_tap(cx.listener(move |this, _, _, cx| this.pick_system_folder(env.clone(), cx))),
            )
        }))
        .child(content(app, b, None, t, cx));
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("picker-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .on_tap(cx.listener(|this, _, _, cx| {
                    this.folder_browse = None;
                    cx.notify();
                })),
        )
        .child(panel)
        .into_any_element()
}

fn folders(
    app: &TavcodeApp,
    b: &FolderBrowse,
    sheet: Option<&SheetHandle>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let mut area = div().flex_1().min_h_0().flex().flex_col().gap(px(8.0)).child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(t.control_radius()))
            .bg(t.muted)
            .when_some(b.listing.as_ref().and_then(|l| l.parent.clone()), |s, parent| {
                s.child(
                    button("folder-up", false, t)
                        .child(icon("arrow-up", 16.0, t.text))
                        .tip("上一層", t)
                        .on_tap(cx.listener(move |this, _, _, cx| this.browse_folder(parent.clone(), cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.0))
                    .child(app.folder_path_input.clone()),
            )
            .child(
                button("folder-go", false, t)
                    .child("前往")
                    .on_tap(cx.listener(|this, _, _, cx| {
                        let path = this.folder_path_input.read(cx).text().trim().to_owned();
                        this.browse_typed_folder(path, cx);
                    })),
            ),
    );
    if let Some(error) = &b.error {
        area = area.child(div().text_color(t.error).child(error.clone()));
    }
    if b.loading {
        return area
            .child(if b.creating {
                "正在新增資料夾…"
            } else {
                "讀取資料夾中…"
            })
            .into_any_element();
    }
    let Some(l) = &b.listing else {
        return area.into_any_element();
    };
    let roots = l.roots.iter().enumerate().map(|(i, path)| {
        let root = path.clone();
        button(("folder-root", i), root == l.dir, t)
            .child(if i == 0 { "家目錄".to_owned() } else { root.clone() })
            .on_tap(cx.listener(move |this, _, _, cx| this.browse_folder(root.clone(), cx)))
    });
    area = area.child(
        div()
            .id("picker-roots")
            .flex()
            .flex_none()
            .overflow_x_scroll()
            .children(roots),
    );
    if b.creating {
        area = area.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(px(8.0))
                        .rounded(px(t.control_radius()))
                        .bg(t.muted)
                        .child(app.folder_name_input.clone()),
                )
                .child(
                    button("folder-cancel", false, t)
                        .child("取消")
                        .on_tap(cx.listener(|this, _, _, cx| {
                            if let Some(b) = &mut this.folder_browse {
                                b.creating = false;
                                b.error = None;
                            }
                            cx.notify();
                        })),
                )
                .child(
                    button("folder-create", true, t)
                        .child("建立")
                        .on_tap(cx.listener(|this, _, _, cx| this.create_folder(cx))),
                ),
        );
    }
    let entries = l.entries.iter().enumerate().map(|(i, entry)| {
        let path = entry.path.clone();
        popup_row(
            ("folder-entry", i),
            false,
            t,
            cx.listener(move |this, _, _, cx| this.browse_folder(path.clone(), cx)),
        )
        .min_h(px(40.0))
        .child(icon("folder", 16.0, t.text_muted))
        .child(div().flex_1().min_w_0().truncate().child(entry.name.clone()))
        .child(icon("chevron-right", 14.0, t.text_muted))
    });
    area.child(
        div()
            .id(SharedString::from(format!("folder-list-{}", b.seq)))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when(l.entries.is_empty(), |s| {
                s.p(px(12.0)).text_color(t.text_muted).child("空資料夾")
            })
            .children(entries),
    )
    .when(!b.creating && app.folder_path_input.read(cx).text() == l.dir, |s| {
        s.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .child(
                    button("folder-new", false, t)
                        .child(icon("plus", 16.0, t.text))
                        .child("新增資料夾")
                        .on_tap(cx.listener(|this, _, window, cx| {
                            if let Some(b) = &mut this.folder_browse {
                                b.creating = true;
                                b.error = None;
                            }
                            this.folder_name_input
                                .update(cx, |input, cx| input.set_text(String::new(), cx));
                            window.focus(&this.folder_name_input.focus_handle(cx), cx);
                            cx.notify();
                        })),
                )
                .child(
                    button("folder-use", true, t)
                        .child("使用此資料夾")
                        .on_tap(choose(b.env_id.clone(), l.dir.clone(), sheet, cx)),
                ),
        )
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::from_home;

    #[test]
    fn paths_start_at_the_folder_of_the_user() {
        assert_eq!(from_home(r"C:\Users\me\projects\app"), r"~\projects\app");
        assert_eq!(from_home("/home/me/app"), "~/app");
        assert_eq!(from_home("/Users/me"), "~");
        for path in [r"D:\work\app", r"C:\Users", "/srv/Users/me/app", "/"] {
            assert_eq!(from_home(path), path);
        }
    }
}
