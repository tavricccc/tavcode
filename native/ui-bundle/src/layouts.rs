//! Which parts each component shows, and in what order. The parts themselves stay in Rust.

use crate::components::Responsive;
use crate::page::UiAction;
use crate::tokens::model;
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::Arc;

macro_rules! items {
    ($(#[$meta:meta])* $name:ident ($group:literal) { $($variant:ident),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
        #[schemars(extend("x-noun" = "元件", "x-capability" = $group))]
        pub enum $name { $($variant,)* }
    };
}

items!(ComposerItem("composer") {
    VoiceStatus, DraftEditor, AttachmentButton, SendModeToggle, ModelPicker, CancelRecordingButton,
    StopButton, VoiceButton, SendButton,
});

items!(HeaderItem("header") {
    SidebarButton, BackButton, ProjectMark, ProjectName, ThreadTitle, ConnectionStatus, FindButton,
    SettleButton, DetailsButton, PaneCounter, SplitButton, ClosePaneButton, DrawerButton,
});

items!(SidebarItem("sidebar") {
    CollapseButton, Brand, SearchField, FilterButton, NewThreadButton, SettingsButton, ProcessesButton,
    UsageButton, AppearanceButton,
});

items!(ThreadRowItem("threadRow") {
    ProjectMark, ProjectName, StatusChip, RelativeTime, DeviceIcon, Place, SubagentCount, DiffStats,
    ProviderMark,
});

items!(ThreadMenuItem("threadMenu") { OpenBeside, ToggleSettled, CopyThreadId, DeleteThread });

items!(
    /// Destinations of the phone navigation. Pages from `pages/` are reached with an action instead.
    NavTab("nav") { Threads, Usage, Settings }
);

model! {
    pub struct ComposerLayout {
        /// Above the editor.
        #[schemars(length(max = 8))]
        pub status: Vec<ComposerItem>,
        #[schemars(length(max = 8))]
        pub content: Vec<ComposerItem>,
        #[schemars(length(max = 12))]
        pub leading: Vec<ComposerItem>,
        #[schemars(length(max = 12))]
        pub trailing: Vec<ComposerItem>,
    }

    pub struct HeaderLayout {
        #[schemars(length(max = 16))]
        pub leading: Vec<HeaderItem>,
        #[schemars(length(max = 16))]
        pub trailing: Vec<HeaderItem>,
    }

    pub struct SidebarLayout {
        #[schemars(length(max = 12))]
        pub header: Vec<SidebarItem>,
        #[schemars(length(max = 12))]
        pub toolbar: Vec<SidebarItem>,
        #[schemars(length(max = 12))]
        pub footer: Vec<SidebarItem>,
        /// Lines above and below the title of each conversation.
        #[schemars(length(max = 12))]
        pub row_top: Vec<ThreadRowItem>,
        #[schemars(length(max = 12))]
        pub row_bottom: Vec<ThreadRowItem>,
    }

    pub struct MenusLayout {
        #[schemars(length(min = 1, max = 12))]
        pub thread: Vec<ThreadMenuItem>,
    }

    pub struct NavItem {
        pub tab: NavTab,
        #[schemars(extend("format" = "icon"))]
        pub icon: Arc<str>,
        pub label: Arc<str>,
    }

    pub struct NavButton {
        #[schemars(extend("format" = "icon"))]
        pub icon: Arc<str>,
        pub label: Arc<str>,
        pub action: UiAction,
    }

    pub struct BottomNavLayout {
        #[schemars(length(min = 2, max = 5))]
        pub items: Vec<NavItem>,
        /// The round button beside the bar.
        #[serde(default)]
        pub button: Option<NavButton>,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layouts {
    pub composer: Responsive<ComposerLayout>,
    pub header: Responsive<HeaderLayout>,
    pub sidebar: Responsive<SidebarLayout>,
    pub menus: MenusLayout,
    pub bottom_nav: BottomNavLayout,
}

/// A path inside the file and what is wrong there.
pub(crate) type Issue = (String, String);

/// No part may appear twice, because each one owns state such as the draft; the required ones have
/// to stay reachable.
fn check_items<T: Copy + PartialEq + std::fmt::Debug>(
    at: &str,
    lists: &[(&str, &[T])],
    required: &[T],
    issues: &mut Vec<Issue>,
) {
    let mut seen: Vec<T> = Vec::new();
    for (name, list) in lists {
        for (i, item) in list.iter().enumerate() {
            if seen.contains(item) {
                issues.push((format!("{at}/{name}/{i}"), format!("元件「{item:?}」只能出現一次")));
            }
            seen.push(*item);
        }
    }
    for item in required.iter().filter(|r| !seen.contains(r)) {
        issues.push((at.to_owned(), format!("少了必要元件「{item:?}」")));
    }
}

fn both<T>(layout: &Responsive<T>) -> [(&'static str, &T); 2] {
    [("/regular", &layout.regular), ("/compact", &layout.compact)]
}

impl Responsive<ComposerLayout> {
    pub(crate) fn issues(&self) -> Vec<Issue> {
        use ComposerItem::*;
        let mut out = Vec::new();
        for (at, l) in both(self) {
            let lists = [
                ("status", &l.status[..]),
                ("content", &l.content),
                ("leading", &l.leading),
                ("trailing", &l.trailing),
            ];
            check_items(at, &lists, &[DraftEditor, SendButton, StopButton], &mut out);
        }
        out
    }
}

impl Responsive<HeaderLayout> {
    pub(crate) fn issues(&self) -> Vec<Issue> {
        use HeaderItem::*;
        let mut out = Vec::new();
        for (at, l) in both(self) {
            let way_out = if at == "/compact" { BackButton } else { SidebarButton };
            check_items(at, &[("leading", &l.leading), ("trailing", &l.trailing)], &[ThreadTitle, way_out], &mut out);
        }
        out
    }
}

impl Responsive<SidebarLayout> {
    pub(crate) fn issues(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        for (at, l) in both(self) {
            let parts = [("header", &l.header[..]), ("toolbar", &l.toolbar), ("footer", &l.footer)];
            // The phone reaches the settings through the bottom navigation.
            let required: &[_] = if at == "/compact" { &[] } else { &[SidebarItem::SettingsButton] };
            check_items(at, &parts, required, &mut out);
            check_items(at, &[("rowTop", &l.row_top), ("rowBottom", &l.row_bottom)], &[], &mut out);
        }
        out
    }
}

impl MenusLayout {
    pub(crate) fn issues(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        check_items("", &[("thread", &self.thread)], &[], &mut out);
        out
    }
}

impl BottomNavLayout {
    pub(crate) fn issues(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        let tabs: Vec<_> = self.items.iter().map(|i| i.tab).collect();
        check_items("", &[("items", &tabs)], &[NavTab::Threads, NavTab::Settings], &mut out);
        out
    }
}
