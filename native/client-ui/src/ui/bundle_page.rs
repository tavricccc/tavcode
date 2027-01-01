//! Draws the pages a UI bundle describes, from a fixed set of elements.

use crate::ui::shapes::Smooth;
use crate::theme::ThemeTokens;
use crate::ui::modals::settings::{
    BtnVariant, SelectOption, appearance, general::patch_local_setting, leave::Leave, render_md_btn, render_md_select,
    render_setting_group, render_setting_row, render_switch,
};
use crate::ui::parts::{icon, icon_button};
use crate::ui::phone::sheet::{Sheet, SheetHandle};
use crate::ui::{SettingsSection, TavcodeApp};
use gpui::{
    AnyElement, Context, Div, FontWeight, MouseButton, ObjectFit, SharedString, Window, div, img, prelude::*, px,
};
use serde_json::json;
use tavcode_ui_bundle::{
    Align, BoolBinding, ButtonVariant, ChoiceBinding, ComponentSlot, ContainerNode, ImageFit, Justify, Node,
    SectionNode, ShadowToken, SpacingToken, TextNode, TextStyleToken, UiAction,
};

pub fn render_page(app: &TavcodeApp, id: &str, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    match app.dynamic_ui.snapshot().page(id) {
        Some(page) => Painter { app, t }.node(&page.root, id, cx),
        // An update may remove the page that is open.
        None => div().text_color(t.text_muted).child("這個頁面已不存在").into_any_element(),
    }
}

/// The open sheet, covering the dialog.
pub fn render_sheet(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let page_id = match &app.active_modal {
        super::ActiveModal::Page(id) => id.as_ref(),
        super::ActiveModal::Settings(SettingsSection::Appearance) => "settings.appearance",
        _ => return None,
    };
    let snap = app.dynamic_ui.snapshot();
    let sheet = snap.page(page_id)?.sheet(app.modal_state.open_sheet.as_ref()?)?;
    let painter = Painter { app, t };
    let children = painter.nodes(&sheet.children, &format!("{page_id}/{}", sheet.id), cx);
    let close = cx.listener(|this: &mut TavcodeApp, _: &gpui::ClickEvent, _, cx| {
        this.modal_state.open_sheet = None;
        cx.notify();
    });
    if app.phone.active() {
        let clear = cx.listener(|this: &mut TavcodeApp, _: &(), _, cx| {
            this.modal_state.open_sheet = None;
            cx.notify();
        });
        return Some(
            Sheet::new(format!("page-sheet-{}", sheet.id), SheetHandle::default(), t, move |window, cx| clear(&(), window, cx))
                .title(sheet.title.to_string())
                .child(div().w_full().p(px(16.0)).flex().flex_col().gap(px(12.0)).children(children))
                .into_any_element(),
        );
    }
    Some(
        div()
            .id("page-sheet-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .p(px(16.0))
            .bg(gpui::rgba(0x0000005C))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.modal_state.open_sheet = None;
                cx.notify();
            }))
            .child(
                crate::ui::bounce::bouncy_box("page-sheet-bounce", div()
                    .id("page-sheet")
                    .occlude()
                    .w_full()
                    .max_w(px(480.0))
                    .max_h_full()
                    .p(px(20.0))
                    .rounded(px(t.panel_radius()))
                    .bg(t.surface_overlay)
                    .shadow(t.shadow(ShadowToken::Alert))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(painter.styled(TextStyleToken::Title).child(sheet.title.to_string()))
                            .child(icon_button("page-sheet-close", "x", "關閉", app.touch_target().max(30.0), false, t, close)),
                    )
                    .children(children),
            )
            .into_any_element(),
    )
}

struct Painter<'a> {
    app: &'a TavcodeApp,
    t: &'a ThemeTokens,
}

impl Painter<'_> {
    fn space(&self, token: SpacingToken) -> gpui::Pixels {
        px(*self.t.ui.tokens.spacing.get(token))
    }

    fn styled(&self, token: TextStyleToken) -> Div {
        let style = self.t.ui.tokens.typography.styles.get(token);
        div()
            .text_size(px(style.size))
            .line_height(px(style.size * style.line_height))
            .font_weight(FontWeight(style.weight.into()))
    }

    fn nodes(&self, nodes: &[Node], at: &str, cx: &mut Context<TavcodeApp>) -> Vec<AnyElement> {
        nodes.iter().enumerate().map(|(i, node)| self.node(node, &format!("{at}/{i}"), cx)).collect()
    }

    /// `at` is the place in the page, which keeps the state of an element from one frame to the next.
    fn node(&self, node: &Node, at: &str, cx: &mut Context<TavcodeApp>) -> AnyElement {
        let t = self.t;
        let id = SharedString::from(at.to_owned());
        match node {
            Node::Row(n) => self.container(n, div().flex().flex_row()).children(self.nodes(&n.children, at, cx)).into_any_element(),
            Node::Column(n) => self.container(n, div().flex().flex_col()).children(self.nodes(&n.children, at, cx)).into_any_element(),
            Node::Card(n) => {
                let card = div().flex().flex_col().p(px(16.0)).smooth(t.radius(t.dialog().row_outer_radius), t.muted);
                self.container(n, card).children(self.nodes(&n.children, at, cx)).into_any_element()
            }
            Node::Stack(n) => {
                let layers = self.nodes(&n.children, at, cx).into_iter().enumerate();
                self.container(n, div().relative())
                    .children(layers.map(|(i, layer)| div().when(i > 0, |s| s.absolute().inset_0()).child(layer)))
                    .into_any_element()
            }
            Node::List(n) => {
                let rows = self.nodes(&n.children, at, cx).into_iter().enumerate();
                self.container(n, div().flex().flex_col())
                    .children(rows.map(|(i, row)| div().when(i > 0, |s| s.border_t_1().border_color(t.border)).child(row)))
                    .into_any_element()
            }
            Node::Scroll(n) => crate::ui::bounce::bouncy_box(SharedString::from(format!("{at}/bounce")), div()
                .id(SharedString::from(n.id.to_string()))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(self.space(n.gap))
                .p(self.space(n.padding)))
                .children(self.nodes(&n.children, at, cx))
                .into_any_element(),
            Node::Spacer(n) => match n.size {
                Some(size) => div().flex_none().size(self.space(size)).into_any_element(),
                None => div().flex_1().into_any_element(),
            },
            Node::Divider(_) => div().w_full().h(px(1.0)).flex_none().bg(t.border).into_any_element(),
            Node::Text(n) => self.text(n),
            Node::Icon(n) => {
                icon(&n.name, n.size.unwrap_or(t.controls().icon_size), n.color.map_or(t.text, |c| t.color(c))).into_any_element()
            }
            Node::Image(n) => {
                let path = t.ui.image(&n.name).unwrap_or_default();
                img(SharedString::from(path))
                    .w(px(n.width))
                    .h(px(n.height))
                    .max_w_full()
                    .object_fit(match n.fit {
                        Some(ImageFit::Cover) => ObjectFit::Cover,
                        _ => ObjectFit::Contain,
                    })
                    .into_any_element()
            }
            Node::Button(n) => {
                let variant = match n.variant {
                    Some(ButtonVariant::Filled) => BtnVariant::Filled,
                    Some(ButtonVariant::Secondary) => BtnVariant::Secondary,
                    Some(ButtonVariant::Text) => BtnVariant::Text,
                    Some(ButtonVariant::Tonal) | None => BtnVariant::Tonal,
                };
                let action = n.action.clone();
                let icon = n.icon.as_ref().map(|name| format!("icons/{name}.svg"));
                render_md_btn(id, n.label.to_string(), icon.as_deref(), variant, false, false, t, cx.listener(move |this, _, window, cx| {
                    this.run_ui_action(&action, window, cx);
                }))
                .into_any_element()
            }
            Node::Section(n) => self.section(n, at, cx),
            Node::Toolbar(n) => div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .children(self.nodes(&n.leading, &format!("{at}/l"), cx))
                .child(div().flex_1())
                .children(self.nodes(&n.trailing, &format!("{at}/t"), cx))
                .into_any_element(),
            // Drawn by `render_sheet` while it is open.
            Node::Sheet(_) => gpui::Empty.into_any_element(),
            Node::Toggle(_) | Node::Select(_) | Node::Slot(_) => match self.row(node, at, true, true, cx) {
                Some(row) => row,
                None => gpui::Empty.into_any_element(),
            },
        }
    }

    fn container(&self, n: &ContainerNode, base: Div) -> Div {
        let t = self.t;
        base.min_w_0()
            .when(n.gap != SpacingToken::None, |s| s.gap(self.space(n.gap)))
            .when(n.padding != SpacingToken::None, |s| s.p(self.space(n.padding)))
            .when(n.wrap, |s| s.flex_wrap())
            .when(n.grow, |s| s.flex_1())
            .map(|s| match n.align {
                Some(Align::Start) => s.items_start(),
                Some(Align::Center) => s.items_center(),
                Some(Align::End) => s.items_end(),
                Some(Align::Stretch) | None => s,
            })
            .map(|s| match n.justify {
                Some(Justify::Center) => s.justify_center(),
                Some(Justify::End) => s.justify_end(),
                Some(Justify::SpaceBetween) => s.justify_between(),
                Some(Justify::Start) | None => s,
            })
            .when_some(n.background, |s, color| s.bg(t.color(color)))
            .when_some(n.radius, |s, radius| s.rounded(px(t.radius(*t.ui.tokens.radius.get(radius)))))
    }

    fn text(&self, n: &TextNode) -> AnyElement {
        self.styled(n.style.unwrap_or(TextStyleToken::Body))
            .min_w_0()
            .text_color(n.color.map_or(self.t.text, |c| self.t.color(c)))
            .when_some(n.max_lines, |s, lines| s.line_clamp(lines.into()).text_ellipsis())
            .child(n.text.to_string())
            .into_any_element()
    }

    fn section(&self, n: &SectionNode, at: &str, cx: &mut Context<TavcodeApp>) -> AnyElement {
        let d = self.t.dialog();
        let shown: Vec<(usize, &Node)> = n.children.iter().enumerate().filter(|(_, node)| self.is_shown(node)).collect();
        if shown.is_empty() {
            return gpui::Empty.into_any_element();
        }
        let last = shown.len() - 1;
        let rows = shown
            .iter()
            .enumerate()
            .map(|(i, (at_child, node))| {
                let at = format!("{at}/{at_child}");
                self.row(node, &at, i == 0, i == last, cx).unwrap_or_else(|| self.node(node, &at, cx))
            })
            .collect();
        let actions = self.nodes(&n.actions, &format!("{at}/a"), cx);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(d.section_title_gap))
            .when(n.title.is_some() || !actions.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(d.section_title_font_size))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(n.title.as_deref().unwrap_or_default().to_owned()),
                        )
                        .child(div().flex().flex_wrap().gap(px(8.0)).children(actions)),
                )
            })
            .child(render_setting_group(rows, self.t))
            .into_any_element()
    }

    /// Imported themes bring their own colors, so there is no scheme to pick.
    fn is_shown(&self, node: &Node) -> bool {
        match node {
            Node::Slot(slot) => slot.name != ComponentSlot::SchemePicker || appearance::uses_builtin_theme(self.app),
            Node::Sheet(_) => false,
            _ => true,
        }
    }

    /// Settings, drawn as a line of their group. `None` for everything else.
    fn row(&self, node: &Node, at: &str, first: bool, last: bool, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
        let (app, t) = (self.app, self.t);
        let id = SharedString::from(at.to_owned());
        let (label, detail, control) = match node {
            Node::Toggle(n) => {
                let bind = n.bind;
                let switch = render_switch(id, app.bound_bool(bind), false, t, cx.listener(move |this, _, _, cx| {
                    this.flip_bound(bind, cx);
                }));
                (n.label.to_string(), n.detail.as_ref().map(|d| d.to_string().into()), switch.into_any_element())
            }
            Node::Select(n) => {
                let ChoiceBinding::Appearance = n.bind;
                let options = n.options.iter().map(|o| SelectOption::new(&*o.value, &*o.label)).collect();
                let current = match app.settings.appearance.as_str() {
                    value @ ("system" | "dark") => value,
                    _ => "light",
                };
                let choose = |this: &mut TavcodeApp, value: String, cx: &mut Context<TavcodeApp>| {
                    let theme = this.theme_id.clone();
                    this.persist_appearance(&value, &theme, cx);
                };
                let control = if n.segmented {
                    segmented(id, options, current, t, cx, choose)
                } else {
                    render_md_select(app, "page-appearance", options, current, true, t, cx, choose).into_any_element()
                };
                (n.label.to_string(), None, control)
            }
            Node::Slot(slot) if !self.is_shown(node) => {
                debug_assert_eq!(slot.name, ComponentSlot::SchemePicker);
                return Some(gpui::Empty.into_any_element());
            }
            Node::Slot(slot) => match slot.name {
                ComponentSlot::SchemePicker => ("配色".to_owned(), None, appearance::scheme_picker(app, t, cx)),
                ComponentSlot::ThemePicker => return Some(appearance::theme_picker(app, t, cx)),
                ComponentSlot::ImportThemeButton => return Some(appearance::import_theme_button(t, cx)),
                ComponentSlot::InterfaceUpdate => return Some(appearance::interface_update(app, t, cx)),
            },
            _ => return None,
        };
        Some(render_setting_row(label, detail, control, first, last, t))
    }
}

/// Options side by side.
fn segmented(
    id: SharedString,
    options: Vec<SelectOption>,
    current: &str,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
    choose: impl Fn(&mut TavcodeApp, String, &mut Context<TavcodeApp>) + Copy + 'static,
) -> AnyElement {
    let options: Vec<(String, SharedString)> = options.into_iter().map(|o| (o.value, o.label.into())).collect();
    super::modals::settings::render_segments(id, options, current, None, t, cx, choose).into_any_element()
}

impl TavcodeApp {
    fn bound_bool(&self, bind: BoolBinding) -> bool {
        match bind {
            BoolBinding::CloseToTray => self.settings.close_to_tray,
            BoolBinding::Notifications => self.settings.notifications_enabled,
            BoolBinding::OnlyNotifyWhenNeedsYou => self.settings.only_notify_when_needs_you,
            BoolBinding::CompactCompletedTurns => self.settings.compact_completed_turns,
        }
    }

    fn flip_bound(&mut self, bind: BoolBinding, cx: &mut Context<Self>) {
        let next = !self.bound_bool(bind);
        let (field, name) = match bind {
            BoolBinding::CloseToTray => (&mut self.settings.close_to_tray, "closeToTray"),
            BoolBinding::Notifications => (&mut self.settings.notifications_enabled, "notificationsEnabled"),
            BoolBinding::OnlyNotifyWhenNeedsYou => {
                (&mut self.settings.only_notify_when_needs_you, "onlyNotifyWhenNeedsYou")
            }
            BoolBinding::CompactCompletedTurns => (&mut self.settings.compact_completed_turns, "compactCompletedTurns"),
        };
        *field = next;
        patch_local_setting(self, json!({ name: next }));
        cx.notify();
    }

    fn run_ui_action(&mut self, action: &UiAction, window: &mut Window, cx: &mut Context<Self>) {
        use tavcode_ui_bundle::SettingsSection as Named;
        // These act on the conversation behind the dialog.
        if matches!(
            action,
            UiAction::NewThread | UiAction::ToggleSidebar | UiAction::ToggleDrawer | UiAction::ToggleFind | UiAction::SplitPane
        ) {
            self.leave_settings(Leave::Close, cx);
        }
        match action {
            UiAction::NewThread => self.start_new_chat(cx),
            UiAction::GoBack => self.on_close_overlay(&super::CloseOverlay, window, cx),
            UiAction::ToggleSidebar => self.on_toggle_sidebar(&super::ToggleSidebar, window, cx),
            UiAction::ToggleDrawer => self.on_toggle_drawer(&super::ToggleDrawer, window, cx),
            UiAction::ToggleFind => self.on_toggle_find(&super::ToggleFind, window, cx),
            UiAction::SplitPane => self.on_split_pane(&super::SplitPane, window, cx),
            UiAction::ToggleAppearance => self.toggle_appearance(cx),
            UiAction::OpenUsage => self.open_quota(),
            UiAction::OpenSettings => self.open_settings(SettingsSection::General, cx),
            UiAction::OpenSettingsSection { section } => {
                let section = match section {
                    Named::General => SettingsSection::General,
                    Named::Appearance => SettingsSection::Appearance,
                    Named::Voice => SettingsSection::Voice,
                    Named::Providers => SettingsSection::Providers,
                    Named::Devices => SettingsSection::Devices,
                    Named::Processes => SettingsSection::Processes,
                };
                self.open_settings(section, cx);
            }
            UiAction::ReloadThemes => {
                self.fetch_custom_themes();
                self.toast("已重新載入主題", false);
            }
            UiAction::OpenPage { page } => self.open_page(page.clone(), cx),
            UiAction::OpenSheet { sheet } => self.modal_state.open_sheet = Some(sheet.clone()),
            UiAction::CloseSheet => self.modal_state.open_sheet = None,
        }
        cx.notify();
    }

    pub fn toggle_appearance(&mut self, cx: &mut Context<Self>) {
        let next = if self.dark_mode { "light" } else { "dark" };
        let theme = self.theme_id.clone();
        self.persist_appearance(next, &theme, cx);
    }
}
