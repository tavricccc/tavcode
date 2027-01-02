//! Sizes and colors that belong to one component.

use crate::tokens::{ColorToken, ShadowToken, SizeClass, model};
use serde::Deserialize;

/// A version for phones and upright tablets, and one for everything wider. In component files `compact` lists only what
/// differs from `regular`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Responsive<T> {
    pub regular: T,
    pub compact: T,
}

impl<T> Responsive<T> {
    pub fn get(&self, size: SizeClass) -> &T {
        if matches!(size, SizeClass::Compact | SizeClass::Medium) { &self.compact } else { &self.regular }
    }
}

model! {
    pub struct ComposerStyle {
        pub background: ColorToken,
        pub min_height: f32,
        pub radius: f32,
        /// Widest the box gets; it is centered beyond that.
        pub max_width: f32,
        /// Space between the box and the edges of the conversation.
        pub outer_padding_x: f32,
        /// The same in a pane narrower than `narrowBelow`.
        pub outer_padding_x_narrow: f32,
        pub narrow_below: f32,
        pub outer_padding_top: f32,
        pub outer_padding_bottom: f32,
        pub editor_min_height: f32,
        pub editor_padding_x: f32,
        pub editor_padding_top: f32,
        pub editor_padding_bottom: f32,
        pub editor_font_size: f32,
        /// Pixels.
        pub editor_line_height: f32,
        /// Padding around the row of buttons.
        pub controls_padding: f32,
        /// Between the left and the right group of buttons.
        pub controls_gap: f32,
        pub leading_gap: f32,
        pub trailing_gap: f32,
        pub attachment_button_size: f32,
        pub voice_button_size: f32,
        pub cancel_recording_button_size: f32,
        pub send_button_size: f32,
        pub send_icon_size: f32,
        pub stop_icon_size: f32,
        pub model_picker_height: f32,
        pub model_picker_padding_x: f32,
        pub model_picker_font_size: f32,
        pub send_mode_font_size: f32,
        /// The recording line above the editor.
        pub voice_status_font_size: f32,
    }

    pub struct HeaderStyle {
        pub height: f32,
        pub padding_x: f32,
        pub padding_right: f32,
        pub gap: f32,
        pub font_size: f32,
        pub font_weight: u16,
        /// A pane narrower than this hides the project name and uses the narrow values.
        pub narrow_below: f32,
        pub narrow_padding_x: f32,
        pub narrow_gap: f32,
        /// A pane narrower than this keeps only what is needed.
        pub tight_below: f32,
        pub button_size: f32,
        pub title_max_width: f32,
        pub title_padding_x: f32,
        /// Share of the header the project name may take.
        pub project_max_share: f32,
        pub counter_font_size: f32,
        pub context_ring_size: f32,
    }

    pub struct SidebarStyle {
        pub background: ColorToken,
        pub width: f32,
        pub min_width: f32,
        pub max_width: f32,
        /// Share of the window the sidebar may take.
        pub max_share: f32,
        pub header_padding_left: f32,
        pub header_padding_right: f32,
        pub header_gap: f32,
        pub brand_font_size: f32,
        pub toolbar_margin_x: f32,
        pub toolbar_margin_top: f32,
        pub toolbar_margin_bottom: f32,
        pub search_background: ColorToken,
        pub search_height: f32,
        pub search_padding_x: f32,
        pub search_font_size: f32,
        pub filter_button_size: f32,
        pub new_thread_button_size: f32,
        pub new_thread_button_radius: f32,
        /// Height of one conversation including the gap below it.
        pub row_height: f32,
        pub row_gap: f32,
        pub row_margin_x: f32,
        pub row_padding_x: f32,
        pub row_padding_y: f32,
        pub row_radius: f32,
        pub row_title_font_size: f32,
        pub row_title_line_height: f32,
        pub row_detail_font_size: f32,
        pub row_detail_line_height: f32,
        pub row_detail_gap: f32,
        /// Fade at the bottom of the list.
        pub list_fade_height: f32,
        pub footer_height: f32,
        pub footer_padding_x: f32,
        pub footer_gap: f32,
        pub footer_button_size: f32,
    }

    /// Floating menus and pickers.
    pub struct MenuStyle {
        pub background: ColorToken,
        pub shadow: ShadowToken,
        pub padding: f32,
        pub gap: f32,
        pub radius: f32,
        pub font_size: f32,
        pub row_padding_x: f32,
        pub row_padding_y: f32,
        pub row_gap: f32,
        pub row_radius: f32,
        /// Pixels.
        pub row_line_height: f32,
        pub icon_size: f32,
        pub filter_width: f32,
        pub thread_menu_width: f32,
    }

    pub struct ModelPickerStyle {
        pub background: ColorToken,
        pub width: f32,
        pub height: f32,
        pub radius: f32,
        pub rail_width: f32,
        pub rail_row_height: f32,
        pub row_height: f32,
        pub row_radius: f32,
        pub search_height: f32,
        pub font_size: f32,
    }

    /// Buttons, switches and fields.
    pub struct ControlStyle {
        pub icon_size: f32,
        pub button_height: f32,
        pub button_padding_x: f32,
        pub button_gap: f32,
        pub button_font_size: f32,
        pub button_icon_size: f32,
        pub small_button_height: f32,
        pub small_button_padding_x: f32,
        pub small_button_font_size: f32,
        pub switch_width: f32,
        pub switch_height: f32,
        pub switch_inset: f32,
        pub switch_thumb_size: f32,
        pub segment_height: f32,
        pub segment_padding_x: f32,
        pub segment_font_size: f32,
        pub segment_inset: f32,
        pub select_height: f32,
        pub select_font_size: f32,
        pub field_height: f32,
        pub field_padding_x: f32,
        pub field_font_size: f32,
        pub slider_track_height: f32,
        pub slider_thumb_size: f32,
        pub chip_height: f32,
        pub chip_font_size: f32,
        pub chip_gap: f32,
        pub chip_icon_size: f32,
        pub tooltip_font_size: f32,
        pub tooltip_radius: f32,
        pub tooltip_max_width: f32,
    }

    /// The settings and usage dialogs, and the pages declared in `pages/`.
    pub struct SettingsStyle {
        pub width: f32,
        pub height: f32,
        /// Shares of the window the dialog may take.
        pub max_width_share: f32,
        pub max_height_share: f32,
        pub radius: f32,
        pub shadow: ShadowToken,
        pub nav_width: f32,
        pub section_gap: f32,
        pub section_title_font_size: f32,
        /// Space between a section's title and its rows.
        pub section_title_gap: f32,
        /// Between the rows of one group.
        pub row_gap: f32,
        pub row_min_height: f32,
        pub row_padding_x: f32,
        pub row_padding_y: f32,
        pub row_content_gap: f32,
        /// Corners at the outside of a group.
        pub row_outer_radius: f32,
        /// Corners between two rows.
        pub row_inner_radius: f32,
        pub row_label_font_size: f32,
        pub row_detail_font_size: f32,
    }

    pub struct WorkspaceStyle {
        /// Corners of the conversation area next to the sidebar.
        pub radius: f32,
        pub min_pane_width: f32,
        pub max_panes: u8,
        pub drawer_width: f32,
        pub drawer_min_width: f32,
        /// Share of the window an expanded drawer takes.
        pub drawer_expanded_share: f32,
        pub context_card_width: f32,
        pub context_card_max_height: f32,
        pub context_card_radius: f32,
        pub context_card_font_size: f32,
        pub find_bar_width: f32,
        pub find_bar_height: f32,
        pub toast_margin: f32,
        pub toast_gap: f32,
        pub toast_padding_x: f32,
        pub toast_padding_y: f32,
        pub toast_radius: f32,
        pub toast_font_size: f32,
    }

    /// Pages, the dock and bottom sheets, which replace the panels beside the conversation on
    /// phones and upright tablets.
    pub struct PhoneStyle {
        /// Space at both sides of a page.
        pub page_padding_x: f32,
        pub top_padding_y: f32,
        /// The round buttons at the top right.
        pub top_button_size: f32,
        pub top_icon_size: f32,
        pub chip_height: f32,
        pub chip_padding_x: f32,
        pub chip_font_size: f32,
        pub dock_margin_x: f32,
        pub dock_margin_bottom: f32,
        pub dock_height: f32,
        pub dock_gap: f32,
        pub dock_inset: f32,
        pub dock_icon_size: f32,
        /// Widest the dock gets; it is centered beyond that.
        pub dock_max_width: f32,
        /// Bar with the back button of a page that slid in.
        pub bar_height: f32,
        pub bar_font_size: f32,
        /// How far the page below moves aside, as a share of the width, and how much of it stays visible.
        pub pushed_share: f32,
        pub pushed_opacity: f32,
        pub list_row_height: f32,
        pub list_font_size: f32,
        pub list_radius: f32,
        pub list_group_gap: f32,
        pub sheet_radius: f32,
        /// Widest a sheet gets; it is centered beyond that.
        pub sheet_max_width: f32,
        /// Darkness of the page behind a sheet.
        pub sheet_shade: f32,
        pub sheet_title_font_size: f32,
        pub sheet_row_height: f32,
        pub sheet_row_padding_x: f32,
        pub sheet_row_radius: f32,
        pub sheet_font_size: f32,
        /// Share of the screen the model picker takes.
        pub model_sheet_share: f32,
        pub model_sheet_max_height: f32,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Components {
    pub composer: Responsive<ComposerStyle>,
    pub header: Responsive<HeaderStyle>,
    pub sidebar: Responsive<SidebarStyle>,
    pub menu: Responsive<MenuStyle>,
    pub model_picker: Responsive<ModelPickerStyle>,
    pub controls: Responsive<ControlStyle>,
    pub settings: Responsive<SettingsStyle>,
    pub workspace: Responsive<WorkspaceStyle>,
    pub phone: PhoneStyle,
}
