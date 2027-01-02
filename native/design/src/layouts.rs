//! Which parts each component shows, and in what order. The parts themselves stay in Rust.

use crate::components::Responsive;
use crate::tokens::model;
use serde::Deserialize;

macro_rules! items {
    ($name:ident { $($variant:ident),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
        pub enum $name { $($variant,)* }
    };
}

items!(ComposerItem {
    VoiceStatus, DraftEditor, AttachmentButton, SendModeToggle, ModelPicker, CancelRecordingButton,
    StopButton, VoiceButton, SendButton,
});

items!(HeaderItem {
    SidebarButton, BackButton, ProviderMark, ProjectName, ThreadTitle, ConnectionStatus, FindButton,
    SettleButton, DetailsButton, PaneCounter, SplitButton, ClosePaneButton, DrawerButton,
});

items!(SidebarItem {
    CollapseButton, Brand, SearchField, FilterButton, NewThreadButton, SettingsButton, ProcessesButton,
    UsageButton, AppearanceButton,
});

items!(ThreadRowItem {
    ProjectMark, ProjectName, ThreadTitle, StatusChip, RelativeTime, DeviceIcon, DeviceName, Place,
    SubagentCount, DiffStats, ProviderMark,
});

items!(ThreadMenuItem { OpenBeside, ToggleSettled, CopyThreadId, DeleteThread });

model! {
    pub struct ComposerLayout {
        /// Above the editor.
        pub status: Vec<ComposerItem>,
        pub content: Vec<ComposerItem>,
        pub leading: Vec<ComposerItem>,
        pub trailing: Vec<ComposerItem>,
    }

    pub struct HeaderLayout {
        pub leading: Vec<HeaderItem>,
        pub trailing: Vec<HeaderItem>,
    }

    /// `toolbar` is a column of labelled rows above the conversations.
    /// `compact` is the home page of a phone: `header` is its title, `toolbar` the buttons beside it and
    /// `footer` the dock.
    pub struct SidebarLayout {
        pub header: Vec<SidebarItem>,
        pub toolbar: Vec<SidebarItem>,
        pub footer: Vec<SidebarItem>,
        /// Lines above and below the title of each conversation. The title has a line of its own unless
        /// `rowTop` contains it.
        pub row_top: Vec<ThreadRowItem>,
        pub row_bottom: Vec<ThreadRowItem>,
    }

    pub struct MenusLayout {
        pub thread: Vec<ThreadMenuItem>,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layouts {
    pub composer: Responsive<ComposerLayout>,
    pub header: Responsive<HeaderLayout>,
    pub sidebar: Responsive<SidebarLayout>,
    pub menus: MenusLayout,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design;

    /// No part may appear twice, because each one owns state such as the draft; the required ones
    /// have to stay reachable.
    fn check<T: PartialEq + std::fmt::Debug>(lists: &[&[T]], required: &[T]) {
        let all: Vec<&T> = lists.iter().copied().flatten().collect();
        for (i, item) in all.iter().enumerate() {
            assert!(!all[..i].contains(item), "{item:?} appears twice");
        }
        for item in required {
            assert!(all.contains(&item), "{item:?} is missing");
        }
    }

    #[test]
    fn layouts_keep_what_the_app_cannot_do_without() {
        let layouts = &design().layouts;
        for l in [&layouts.composer.regular, &layouts.composer.compact] {
            use ComposerItem::*;
            check(&[&l.status, &l.content, &l.leading, &l.trailing], &[DraftEditor, SendButton, StopButton]);
        }
        for (l, way_out) in
            [(&layouts.header.regular, HeaderItem::SidebarButton), (&layouts.header.compact, HeaderItem::BackButton)]
        {
            check(&[&l.leading, &l.trailing], &[HeaderItem::ThreadTitle, way_out]);
        }
        for l in [&layouts.sidebar.regular, &layouts.sidebar.compact] {
            check(&[&l.header, &l.toolbar, &l.footer], &[SidebarItem::SettingsButton]);
            check(&[&l.row_top, &l.row_bottom], &[]);
        }
        check(&[&layouts.menus.thread], &[]);
        assert!(!layouts.menus.thread.is_empty());
    }
}
