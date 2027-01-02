use super::*;

impl TavcodeApp {
    pub(crate) fn remove_custom_theme(&mut self, id: String, cx: &mut Context<Self>) {
        self.custom_themes.retain(|(known, _)| *known != id);
        if self.theme_id == id {
            self.persist_theme("default", cx);
        }
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let result = api.delete_theme(&id).await;
            let _ = tx.send(UiSignal::ThemeRemoved(result.map(drop).map_err(|e| e.to_string())));
        });
    }

    pub(crate) fn sync_input_colors(&self, cx: &mut Context<Self>) {
        let mut sel: gpui::Hsla = self.theme.accent.into();
        sel.a = 0.25;
        let t = self.theme.text;
        let p = self.theme.placeholder;
        let a = self.theme.accent;
        let snapshot = tavcode_design::design();
        self.search_input.update(cx, |inp, cx| {
            inp.set_placeholder(snapshot.text.sidebar.search_placeholder.to_string());
            inp.set_colors(t, p, a, sel);
            cx.notify();
        });
        for (_, input) in self.queue.edits.values() {
            input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        }
        self.find_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.ql_find_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.model_search_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        for inp in std::iter::once(&self.composer_input).chain(self.composer_inputs.values()) {
            inp.update(cx, |i, cx| {
                i.set_colors(t, p, a, sel);
                cx.notify();
            });
        }
        for inp in self.timeline_state.forms.inputs() {
            inp.update(cx, |i, _| i.set_colors(t, p, a, sel));
        }
        self.peer_url_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.peer_code_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.folder_name_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.folder_path_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.secret_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.prov_display_name_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.prov_name_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.prov_badge_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.prov_default_model_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.runtime_custom_bin_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.tunnel_hostname_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.tunnel_token_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.modal_state.sync_colors(t, p, a, sel, cx);
    }

    pub(crate) fn apply_theme(&mut self, theme_id: &str, dark: bool, cx: &mut Context<Self>) {
        self.theme_id = theme_id.to_string();
        self.dark_mode = dark;
        let base = ThemeTokens::named(self.size_class, theme_id, dark);
        self.theme = match self.custom_themes.iter().find(|(id, _)| id == theme_id) {
            Some((_, custom)) => ThemeTokens::from_theme_json_with_base(theme_id, custom, base),
            None => base,
        };
        self.sync_input_colors(cx);
        cx.notify();
    }

    pub(super) fn apply_saved_theme(&mut self, cx: &mut Context<Self>) {
        let dark = match self.settings.appearance.as_str() {
            "dark" => true,
            "light" => false,
            _ => self.system_dark,
        };
        let theme_id = self.settings.active_theme_id.clone();
        self.apply_theme(&theme_id, dark, cx);
    }

    pub(super) fn follow_system_appearance(&mut self, appearance: gpui::WindowAppearance, cx: &mut Context<Self>) {
        use gpui::WindowAppearance::{Dark, VibrantDark};
        self.system_dark = matches!(appearance, Dark | VibrantDark);
        self.apply_saved_theme(cx);
    }

    pub(crate) fn fetch_custom_themes(&self) {
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            if let Ok(raw_list) = api.list_themes(None).await {
                let mut parsed = Vec::new();
                for item in raw_list {
                    let id = item
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let theme_val = item.get("theme").unwrap_or(&item);
                    if let Ok(t) = serde_json::from_value::<ThemeJsonV1>(theme_val.clone()) {
                        let key = if id.is_empty() { t.name.clone() } else { id };
                        parsed.push((key, t));
                    }
                }
                let _ = tx.send(UiSignal::ThemesLoaded(parsed));
            }
        });
    }

    /// Changes the colours and keeps following the system when that is chosen.
    pub(crate) fn persist_theme(&mut self, theme_id: &str, cx: &mut Context<Self>) {
        let appearance = self.settings.appearance.clone();
        self.persist_appearance(&appearance, theme_id, cx);
    }

    pub(crate) fn toggle_appearance(&mut self, cx: &mut Context<Self>) {
        let next = if self.dark_mode { "light" } else { "dark" };
        let theme = self.theme_id.clone();
        self.persist_appearance(next, &theme, cx);
    }

    pub(crate) fn persist_appearance(&mut self, appearance: &str, theme_id: &str, cx: &mut Context<Self>) {
        self.settings.appearance = appearance.to_string();
        self.settings.active_theme_id = theme_id.to_string();
        self.apply_saved_theme(cx);
        let api = self.api.clone();
        let patch = json!({
            "appearance": appearance,
            "activeThemeId": theme_id,
        });
        self.rt.spawn(async move {
            let _ = api.patch_settings(&patch, None).await;
        });
    }
}
