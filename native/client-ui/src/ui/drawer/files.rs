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
            collect_tree_rows(app, tid, "", 0, &mut rows);
            let height = (f32::from(t.font(13.0)) * 1.6 + 12.0).round();
            let (count, tid, t) = (rows.len(), tid.clone(), t.clone());
            let row = cx.processor(move |app, at: usize, _, cx| render_tree_row(app, &tid, &rows[at], at, height, &t, cx));
            lazy_rows(count, height, row).into_any_element()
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

/// A file or folder in the tree: entry `at` of the folder `dir`.
struct TreeRow {
    dir: Rc<str>,
    at: usize,
    depth: usize,
}

fn is_dir_open(app: &TavcodeApp, thread_id: &str, entry: &FileEntry) -> bool {
    entry.is_directory && app.drawer_state.files_expanded.get(thread_id).is_some_and(|open| open.contains(&entry.path))
}

/// Everything that is listed, with what is in the open folders.
fn collect_tree_rows(app: &TavcodeApp, thread_id: &str, dir: &str, depth: usize, out: &mut Vec<TreeRow>) {
    let Some(entries) = app.drawer_state.files_tree.get(&(thread_id.to_owned(), dir.to_owned())) else { return };
    let dir: Rc<str> = dir.into();
    for (at, entry) in entries.iter().enumerate() {
        out.push(TreeRow { dir: dir.clone(), at, depth });
        if is_dir_open(app, thread_id, entry) {
            collect_tree_rows(app, thread_id, &entry.path, depth + 1, out);
        }
    }
}

fn render_tree_row(
    app: &TavcodeApp,
    thread_id: &str,
    row: &TreeRow,
    ix: usize,
    height: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let entries = app.drawer_state.files_tree.get(&(thread_id.to_owned(), row.dir.to_string()));
    let Some(entry) = entries.and_then(|entries| entries.get(row.at)) else { return div().into_any_element() };
    let (path, name, is_dir, tid) = (entry.path.clone(), entry.name.clone(), entry.is_directory, thread_id.to_owned());
    let (symbol, color) = match (is_dir, is_dir_open(app, thread_id, entry)) {
        (true, true) => ("folder-open", 0.70),
        (true, false) => ("folder", 0.70),
        _ => (crate::file_icons::file_icon(&name), 0.55),
    };
    div()
        .id(("ftree", ix))
        .w_full()
        .h(px(height))
        .pl(px(row.depth as f32 * 16.0 + 10.0))
        .pr(px(10.0))
        .rounded(px(t.control_radius()))
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(t.font(13.0))
        .text_color(t.text)
        .hover(|s| s.bg(t.hover_overlay()))
        .active(|s| s.bg(t.press_overlay()))
        .child(icon(symbol, 14.0, rgba_alpha(t.text, color)))
        .child(div().flex_1().min_w_0().truncate().child(name.clone()))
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
        .into_any_element()
}
