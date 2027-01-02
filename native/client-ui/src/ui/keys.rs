use super::*;

pub fn register_app_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewThread, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("escape", CloseOverlay, None),
        KeyBinding::new("ctrl-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-f", ToggleFind, None),
        KeyBinding::new("ctrl-\\", SplitPane, None),
        KeyBinding::new("ctrl-shift-\\", ClosePane, None),
        KeyBinding::new("ctrl-alt-left", FocusPrevPane, None),
        KeyBinding::new("ctrl-alt-right", FocusNextPane, None),
        KeyBinding::new("ctrl-c", CopySelection, None),
    ]);
}

impl TavcodeApp {
    // Action handlers
    pub(super) fn on_new_thread(&mut self, _: &NewThread, _w: &mut Window, cx: &mut Context<Self>) {
        self.start_new_chat(cx);
    }

    pub(super) fn on_open_settings(&mut self, _: &OpenSettings, _w: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(SettingsSection::General, cx);
    }

    pub(super) fn on_close_overlay(&mut self, _: &CloseOverlay, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_state.confirm.is_some() {
            self.modal_state.confirm = None;
        } else if self.drawer_state.ql_lightbox_open {
            self.drawer_state.ql_lightbox_open = false;
            self.ql_reset_zoom();
        } else if self.row_menu.is_some() {
            self.row_menu = None;
        } else if self.drawer_state.ql_menu_open {
            self.drawer_state.ql_menu_open = false;
        } else if self.drawer_state.ql_find_open {
            self.drawer_state.ql_find_open = false;
            self.drawer_state.ql_find_query.clear();
            self.drawer_state.ql_find_match_idx = 0;
        } else if self.drawer_state.ql_selected_lines.is_some() {
            self.drawer_state.ql_selected_lines = None;
        } else if self.close_model_select() {
            // The picker itself stays open.
        } else if self.model_picker_open || self.model_picker_target.is_some() {
            self.model_picker_open = false;
            self.model_picker_target = None;
        } else if self.queue.menu.take().is_some() {
            // Only the menu closes.
        } else if self.device_menu_open {
            self.device_menu_open = false;
        } else if self.folder_browse.is_some() {
            self.folder_browse = None;
        } else if self.filter_open {
            self.filter_open = false;
        } else if self.search_open && self.search_input.focus_handle(cx).is_focused(window) {
            self.toggle_search(window, cx);
        } else if self.floating_card.is_some() {
            self.floating_card = None;
        } else if self.find.is_some() {
            self.find = None;
        } else if !matches!(self.active_modal, ActiveModal::None) {
            if !modals::on_escape(self, cx) {
                self.leave_settings(modals::settings::leave::Leave::Close, cx);
            }
        } else {
            self.autocomplete_dismissed = true;
        }
        cx.notify();
    }

    pub(super) fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _w: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    pub(super) fn on_toggle_context(&mut self, _: &ToggleContextCard, _w: &mut Window, cx: &mut Context<Self>) {
        self.context_card_open = !self.context_card_open;
        cx.notify();
    }

    pub(super) fn on_toggle_drawer(&mut self, _: &ToggleDrawer, _w: &mut Window, cx: &mut Context<Self>) {
        self.drawer_open = !self.drawer_open;
        if self.drawer_open {
            self.refresh_drawer_data();
        }
        cx.notify();
    }

    pub(super) fn on_toggle_find(&mut self, _: &ToggleFind, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) {
            if let Some(tid) = self.active_thread_id.clone() {
                self.toggle_find(&tid, window, cx);
            }
        }
    }

    pub(super) fn on_split_pane(&mut self, _: &SplitPane, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) {
            self.open_beside(None, window, cx);
        }
    }

    pub(super) fn on_close_pane(&mut self, _: &ClosePane, _w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) && self.layout.panes.len() > 1 {
            let active = self.active_thread_id.clone();
            self.close_pane(&active, cx);
            cx.notify();
        }
    }

    pub(super) fn on_focus_prev_pane(&mut self, _: &FocusPrevPane, _w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) && self.layout.panes.len() > 1 {
            self.focus_neighbour(false, cx);
        }
    }

    pub(super) fn on_focus_next_pane(&mut self, _: &FocusNextPane, _w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) && self.layout.panes.len() > 1 {
            self.focus_neighbour(true, cx);
        }
    }

    pub(super) fn on_copy_selection(&mut self, _: &CopySelection, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.ql_selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
            self.toast("已複製選取內容", false);
            cx.notify();
        } else if let Some(selected) = self.timeline_state.selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
        }
    }
}
