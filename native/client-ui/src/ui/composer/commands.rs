use super::*;

pub(super) const SLASH_COMMANDS: &[(&str, &str, bool)] = &[
    ("attach", "加入附件", false),
    ("new", "開新對話", true),
    ("tasks", "背景作業", true),
    ("agents", "子代理", true),
    ("diff", "檢視變更", true),
    ("files", "瀏覽檔案", true),
];

#[derive(Clone, Debug)]
pub(in crate::ui) struct SlashCommand {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) local: bool,
}

pub(super) fn announcement<'a>(events: &'a [ThreadEvent], thread: &Thread) -> Option<&'a [Value]> {
    let event = events.iter().rev().find(|e| {
        e.kind == "status_change" && e.payload.get("status").and_then(Value::as_str) == Some("commands")
    })?;
    match event.payload.get("providerInstanceId") {
        Some(id) if id != &thread.provider_instance_id => return None,
        // Older native daemons omitted the account. Switching accounts clears the session.
        None if thread.acp_session_id.is_none() => return None,
        _ => {}
    }
    Some(event.payload.get("commands")?.as_array()?)
}

pub(super) fn command_source<'a>(app: &'a TavcodeApp, target: Option<&Thread>) -> &'a [Value] {
    let menu = |thr: &Thread| announcement(app.events_by_thread.get(&thr.id)?, thr);
    if let Some(thr) = target {
        return menu(thr).unwrap_or_default();
    }
    let env = app.draft_env();
    let provider = app.selected_provider_instance_id.as_ref();
    app.threads.iter()
        .filter(|thr| thr.cwd == app.new_thread_cwd && thr.worktree_path.is_none()
            && Some(thr.environment_id.as_str()) == env && Some(&thr.provider_instance_id) == provider)
        .filter_map(|thr| menu(thr).map(|items| (&thr.updated_at, items)))
        .max_by_key(|(time, _)| *time)
        .map(|(_, items)| items)
        .unwrap_or_default()
}

pub(super) fn matching_commands(source: &[Value], in_thread: bool, query: &str) -> Vec<SlashCommand> {
    let query = query.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let mut names = Vec::new();
    let mut descriptions = Vec::new();
    let mut add = |name: &str, description: String, local: bool| {
        let key = name.to_lowercase();
        if !seen.insert(key.clone()) { return; }
        let cmd = SlashCommand { name: name.to_owned(), description, local };
        if key == query {
            names.insert(0, cmd);
        } else if key.starts_with(&query) {
            names.push(cmd);
        } else if cmd.description.to_lowercase().contains(&query) {
            descriptions.push(cmd);
        }
    };
    for item in source {
        let Some(name) = item["name"].as_str() else { continue };
        if name.is_empty() || name.contains('/') || name.contains(char::is_whitespace) { continue; }
        let desc = [item["description"].as_str(), item["input"]["hint"].as_str()]
            .into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        add(name, desc, false);
    }
    for &(name, description, thread_only) in SLASH_COMMANDS {
        if in_thread || !thread_only {
            add(name, description.to_owned(), true);
        }
    }
    if names.is_empty() { descriptions } else { names }
}

#[derive(Clone)]
pub(in crate::ui) enum AutocompleteKind {
    Slash(Vec<SlashCommand>),
    Mention {
        start: usize,
        end: usize,
        matches: Vec<Thread>,
    },
}

pub(super) fn detect_autocomplete(
    app: &TavcodeApp,
    target_thread: Option<&Thread>,
    text: &str,
    cursor: usize,
) -> Option<AutocompleteKind> {
    if app.autocomplete_dismissed {
        return None;
    }
    // 1. Slash command when whole text is `/token`
    if let Some(rest) = text.strip_prefix('/') {
        if !rest.contains(char::is_whitespace) && !rest.contains('/') {
            let items = matching_commands(command_source(app, target_thread), target_thread.is_some(), rest);
            if !items.is_empty() {
                return Some(AutocompleteKind::Slash(items));
            }
        }
    }

    // 2. `@` thread mention before cursor
    let safe_cursor = cursor.min(text.len());
    let before = text.get(..safe_cursor)?;
    if let Some(at_pos) = before.rfind('@') {
        let boundary_ok = at_pos == 0 || before[..at_pos].ends_with(char::is_whitespace);
        let query = &before[at_pos + 1..];
        if boundary_ok && !query.contains(char::is_whitespace) {
            let q = query.to_ascii_lowercase();
            let matches: Vec<Thread> = app
                .threads
                .iter()
                .filter(|thr| {
                    q.is_empty()
                        || thr.id.to_ascii_lowercase().contains(&q)
                        || thr.title.to_ascii_lowercase().contains(&q)
                        || thr
                            .project_name
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&q)
                        || thr
                            .branch
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&q)
                })
                .take(8)
                .cloned()
                .collect();
            if !matches.is_empty() {
                return Some(AutocompleteKind::Mention {
                    start: at_pos,
                    end: safe_cursor,
                    matches,
                });
            }
        }
    }
    None
}

pub(super) fn render_composer_autocomplete(
    app: &TavcodeApp,
    target_thread_id: Option<&str>,
    kind: AutocompleteKind,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tid_owned = target_thread_id.map(str::to_string);
    let menu = match kind {
        AutocompleteKind::Slash(commands) => {
            let selected = app.autocomplete_index.min(commands.len().saturating_sub(1));
            crate::ui::bounce::bouncy_box("slash-bounce", popup("slash-autocomplete", t)
                .absolute()
                .bottom(gpui::relative(1.0))
                .mb(px(8.0))
                .left(px(8.0))
                .right(px(8.0))
                .max_h(px(244.0))
                .overflow_y_scroll()
                .border_1()
                .border_color(t.border)).track(&app.autocomplete_scroll)
                .children(commands.into_iter().enumerate().map(|(i, command)| {
                    let tid_c = tid_owned.clone();
                    let name = format!("/{}", command.name);
                    let desc = command.description.clone();
                    popup_row(("slash-cmd", i), i == selected, t, cx.listener(move |this, _, window, cx| {
                        this.run_slash_command(tid_c.as_deref(), &command, cx);
                        if !command.local {
                            window.focus(&this.composer_input_for(tid_c.as_deref(), cx).focus_handle(cx), cx);
                        }
                    }))
                    .flex_none()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(t.font(13.0))
                            .max_w(gpui::relative(0.6)).truncate().child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.font(13.0))
                            .text_color(t.text_muted)
                            .child(desc),
                    )
                }))
        }
        AutocompleteKind::Mention { start, end, matches } => {
            let selected = app.autocomplete_index.min(matches.len().saturating_sub(1));
            crate::ui::bounce::bouncy_box("mention-bounce", popup("mention-autocomplete", t)
                .absolute()
                .bottom(gpui::relative(1.0))
                .mb(px(8.0))
                .left(px(8.0))
                .right(px(8.0))
                .border_1()
                .border_color(t.border))
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .text_size(t.font(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_muted)
                        .child("引用對話（Enter 插入）"),
                )
                .children(matches.into_iter().enumerate().map(|(i, thr)| {
                    let tid_c = tid_owned.clone();
                    let mention_id = thr.id.clone();
                    popup_row(("mention-thr", i), i == selected, t, cx.listener(move |this, _, _, cx| {
                        let inp = this.composer_input_for(tid_c.as_deref(), cx);
                        let rep = format!("@{mention_id} ");
                        inp.update(cx, |inp, cx| inp.replace(start..end, &rep, cx));
                        this.autocomplete_index = 0;
                        cx.notify();
                    }))
                    .text_size(t.font(13.0))
                    .child(app.provider_mark(Some(&thr.environment_id), thr.provider_driver, &thr.provider_badge, 13.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(SharedString::from(if thr.title.is_empty() { thr.id.clone() } else { thr.title })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(t.font(11.0))
                            .text_color(t.text_muted)
                            .child(SharedString::from(thr.id)),
                    )
                }))
        }
    };
    fade_in(menu, "autocomplete-in")
}
