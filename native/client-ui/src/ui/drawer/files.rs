use super::*;

impl TavcodeApp {
    pub(crate) fn toggle_files_dir(&mut self, thread_id: String, dir: String, cx: &mut Context<Self>) {
        let expanded = self
            .drawer_state
            .files_expanded
            .entry(thread_id.clone())
            .or_default();
        let now_open = if expanded.contains(&dir) {
            expanded.remove(&dir);
            false
        } else {
            expanded.insert(dir.clone());
            true
        };
        if now_open
            && !self
                .drawer_state
                .files_tree
                .contains_key(&(thread_id.clone(), dir.clone()))
        {
            self.load_drawer_files_dir(thread_id, dir);
        }
        cx.notify();
    }

    pub(crate) fn load_drawer_files_dir(&self, thread_id: String, dir: String) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id) else {
            return;
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                let _ = ui_tx.send(crate::ui::UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
        };
        self.rt.spawn(async move {
            let dir_opt = if dir.is_empty() {
                None
            } else {
                Some(dir.as_str())
            };
            if let Ok(mut entries) = api.list_files(&thread_id, dir_opt, base.as_deref()).await {
                entries.sort_by(|a, b| {
                    b.is_directory
                        .cmp(&a.is_directory)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                let _ = ui_tx.send(crate::ui::UiSignal::DrawerFilesLoaded {
                    thread_id,
                    dir,
                    entries,
                });
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Files Surface (nested expandable tree)
// ---------------------------------------------------------------------------

pub(super) fn render_files_surface(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tid = &thread.id;
    let root_entries = app
        .drawer_state
        .files_tree
        .get(&(tid.clone(), String::new()));

    let content = match root_entries {
        None => div()
            .py(px(32.0))
            .flex()
            .justify_center()
            .text_size(t.font(13.0))
            .text_color(t.text_muted)
            .child("讀取資料夾中…")
            .into_any_element(),
        Some(list) if list.is_empty() => div()
            .py(px(32.0))
            .flex()
            .justify_center()
            .text_size(t.font(13.0))
            .text_color(t.text_muted)
            .child("空資料夾")
            .into_any_element(),
        Some(_) => {
            let mut rows = Vec::new();
            collect_file_tree_rows(app, tid, "", 0, &mut rows, t, cx);
            div()
                .flex()
                .flex_col()
                .children(rows)
                .into_any_element()
        }
    };

    crate::ui::bounce::bouncy_area("drawer-files-scroll-bounce", div()
        .id("drawer-files-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(8.0))
        .child(content))
        .into_any_element()
}

fn collect_file_tree_rows(
    app: &TavcodeApp,
    thread_id: &str,
    dir: &str,
    depth: usize,
    out: &mut Vec<AnyElement>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) {
    let Some(entries) = app
        .drawer_state
        .files_tree
        .get(&(thread_id.to_string(), dir.to_string()))
    else {
        return;
    };
    let expanded_set = app.drawer_state.files_expanded.get(thread_id);

    for entry in entries {
        let is_dir = entry.is_directory;
        let is_open = is_dir && expanded_set.is_some_and(|s| s.contains(&entry.path));
        let path = entry.path.clone();
        let name = entry.name.clone();
        let tid = thread_id.to_string();
        let row_idx = out.len();

        let icon = if is_dir {
            if is_open {
                "folder-open"
            } else {
                "folder"
            }
        } else {
            crate::file_icons::file_icon(&entry.name)
        };
        let icon_color = if is_dir {
            rgba_alpha(t.text, 0.70)
        } else {
            rgba_alpha(t.text, 0.55)
        };

        out.push(
            div()
                .id(SharedString::from(format!("ftree-{row_idx}")))
                .w_full()
                .pl(px((depth as f32) * 16.0 + 10.0))
                .pr(px(10.0))
                .py(px(6.0))
                .rounded(px(t.control_radius()))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(t.font(13.0))
                .text_color(t.text)
                .hover(|s| s.bg(t.hover_overlay()))
                .active(|s| s.bg(t.press_overlay()))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if is_dir {
                        this.toggle_files_dir(tid.clone(), path.clone(), cx);
                    } else {
                        let fr = parse_file_ref(&path, "").unwrap_or(ParsedFileRef {
                            path: path.clone(),
                            name: name.clone(),
                            ext: String::new(),
                            kind: RefKind::File,
                            line: None,
                            end_line: None,
                        });
                        this.open_quick_look(fr, None, cx);
                    }
                }))
                .child(crate::ui::parts::icon(icon, 14.0, icon_color))
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(entry.name.clone())))
                .into_any_element(),
        );

        if is_dir && is_open {
            collect_file_tree_rows(app, thread_id, &entry.path, depth + 1, out, t, cx);
        }
    }
}
