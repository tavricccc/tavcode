//! Sizes and colors that belong to one component.

use crate::tokens::{ColorToken, ShadowToken, SizeClass, model};
use schemars::JsonSchema;
use serde::Deserialize;

/// A version for phones and upright tablets, and one for everything wider. In component files `compact` lists only what
/// differs from `regular`.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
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
        pub min_height: f32 [32.0, 400.0],
        pub radius: f32 [0.0, 64.0],
        /// Widest the box gets; it is centered beyond that.
        pub max_width: f32 [280.0, 2000.0],
        /// Space between the box and the edges of the conversation.
        pub outer_padding_x: f32 [0.0, 80.0],
        /// The same in a pane narrower than `narrowBelow`.
        pub outer_padding_x_narrow: f32 [0.0, 80.0],
        pub narrow_below: f32 [0.0, 2000.0],
        pub outer_padding_top: f32 [0.0, 80.0],
        pub outer_padding_bottom: f32 [0.0, 80.0],
        pub editor_min_height: f32 [20.0, 300.0],
        pub editor_padding_x: f32 [0.0, 48.0],
        pub editor_padding_top: f32 [0.0, 48.0],
        pub editor_padding_bottom: f32 [0.0, 48.0],
        pub editor_font_size: f32 [10.0, 32.0],
        /// Pixels.
        pub editor_line_height: f32 [12.0, 64.0],
        /// Padding around the row of buttons.
        pub controls_padding: f32 [0.0, 48.0],
        /// Between the left and the right group of buttons.
        pub controls_gap: f32 [0.0, 48.0],
        pub leading_gap: f32 [0.0, 48.0],
        pub trailing_gap: f32 [0.0, 48.0],
        pub attachment_button_size: f32 [20.0, 64.0],
        pub voice_button_size: f32 [20.0, 64.0],
        pub cancel_recording_button_size: f32 [20.0, 64.0],
        pub send_button_size: f32 [24.0, 72.0],
        pub send_icon_size: f32 [8.0, 48.0],
        pub stop_icon_size: f32 [8.0, 48.0],
        pub model_picker_height: f32 [20.0, 64.0],
        pub model_picker_padding_x: f32 [0.0, 32.0],
        pub model_picker_font_size: f32 [8.0, 24.0],
        pub send_mode_font_size: f32 [8.0, 24.0],
        /// The recording line above the editor.
        pub voice_status_font_size: f32 [8.0, 24.0],
        /// Whether the pet sits on the edge of the box.
        pub show_pet: bool,
    }

    pub struct HeaderStyle {
        pub height: f32 [28.0, 96.0],
        pub padding_x: f32 [0.0, 48.0],
        pub padding_right: f32 [0.0, 48.0],
        pub gap: f32 [0.0, 32.0],
        pub font_size: f32 [10.0, 28.0],
        pub font_weight: u16 [100, 900],
        /// A pane narrower than this hides the project name and uses the narrow values.
        pub narrow_below: f32 [0.0, 2000.0],
        pub narrow_padding_x: f32 [0.0, 48.0],
        pub narrow_gap: f32 [0.0, 32.0],
        /// A pane narrower than this keeps only what is needed.
        pub tight_below: f32 [0.0, 2000.0],
        pub button_size: f32 [20.0, 64.0],
        pub title_max_width: f32 [60.0, 1000.0],
        pub title_padding_x: f32 [0.0, 32.0],
        /// Share of the header the project name may take.
        pub project_max_share: f32 [0.0, 1.0],
        pub counter_font_size: f32 [8.0, 24.0],
        pub context_ring_size: f32 [8.0, 48.0],
        pub focus_line_height: f32 [0.0, 8.0],
    }

    pub struct SidebarStyle {
        pub background: ColorToken,
        pub width: f32 [160.0, 800.0],
        pub min_width: f32 [160.0, 800.0],
        pub max_width: f32 [160.0, 1200.0],
        /// Share of the window the sidebar may take.
        pub max_share: f32 [0.1, 1.0],
        pub header_padding_left: f32 [0.0, 48.0],
        pub header_padding_right: f32 [0.0, 48.0],
        pub header_gap: f32 [0.0, 48.0],
        pub brand_font_size: f32 [10.0, 40.0],
        pub toolbar_margin_x: f32 [0.0, 48.0],
        pub toolbar_margin_top: f32 [0.0, 48.0],
        pub toolbar_margin_bottom: f32 [0.0, 48.0],
        pub search_background: ColorToken,
        pub search_height: f32 [24.0, 72.0],
        pub search_padding_x: f32 [0.0, 32.0],
        pub search_font_size: f32 [10.0, 24.0],
        pub filter_button_size: f32 [20.0, 64.0],
        pub new_thread_button_size: f32 [24.0, 72.0],
        pub new_thread_button_radius: f32 [0.0, 40.0],
        /// Height of one conversation including the gap below it.
        pub row_height: f32 [40.0, 200.0],
        pub row_gap: f32 [0.0, 32.0],
        pub row_margin_x: f32 [0.0, 48.0],
        pub row_padding_x: f32 [0.0, 48.0],
        pub row_padding_y: f32 [0.0, 48.0],
        pub row_radius: f32 [0.0, 64.0],
        pub row_title_font_size: f32 [10.0, 28.0],
        pub row_title_line_height: f32 [12.0, 48.0],
        pub row_detail_font_size: f32 [8.0, 24.0],
        pub row_detail_line_height: f32 [10.0, 40.0],
        pub row_detail_gap: f32 [0.0, 32.0],
        /// Fade at the bottom of the list.
        pub list_fade_height: f32 [0.0, 80.0],
        pub footer_height: f32 [28.0, 96.0],
        pub footer_padding_x: f32 [0.0, 48.0],
        pub footer_gap: f32 [0.0, 48.0],
        pub footer_button_size: f32 [20.0, 64.0],
    }

    /// Floating menus and pickers.
    pub struct MenuStyle {
        pub background: ColorToken,
        pub shadow: ShadowToken,
        pub padding: f32 [0.0, 32.0],
        pub gap: f32 [0.0, 32.0],
        pub radius: f32 [0.0, 48.0],
        pub font_size: f32 [10.0, 24.0],
        pub row_padding_x: f32 [0.0, 48.0],
        pub row_padding_y: f32 [0.0, 32.0],
        pub row_gap: f32 [0.0, 32.0],
        pub row_radius: f32 [0.0, 32.0],
        /// Pixels.
        pub row_line_height: f32 [12.0, 64.0],
        pub icon_size: f32 [8.0, 40.0],
        pub filter_width: f32 [120.0, 600.0],
        pub thread_menu_width: f32 [120.0, 600.0],
    }

    pub struct ModelPickerStyle {
        pub background: ColorToken,
        pub width: f32 [280.0, 1200.0],
        pub height: f32 [200.0, 1000.0],
        pub radius: f32 [0.0, 48.0],
        pub rail_width: f32 [48.0, 400.0],
        pub rail_row_height: f32 [24.0, 72.0],
        pub row_height: f32 [24.0, 72.0],
        pub row_radius: f32 [0.0, 32.0],
        pub search_height: f32 [24.0, 80.0],
        pub font_size: f32 [10.0, 24.0],
    }

    /// Buttons, switches and fields.
    pub struct ControlStyle {
        pub icon_size: f32 [8.0, 40.0],
        pub button_height: f32 [20.0, 72.0],
        pub button_padding_x: f32 [0.0, 48.0],
        pub button_gap: f32 [0.0, 32.0],
        pub button_font_size: f32 [9.0, 24.0],
        pub button_icon_size: f32 [8.0, 40.0],
        pub small_button_height: f32 [20.0, 72.0],
        pub small_button_padding_x: f32 [0.0, 48.0],
        pub small_button_font_size: f32 [9.0, 24.0],
        pub switch_width: f32 [20.0, 96.0],
        pub switch_height: f32 [12.0, 56.0],
        pub switch_inset: f32 [0.0, 8.0],
        pub switch_thumb_size: f32 [8.0, 48.0],
        pub segment_height: f32 [20.0, 64.0],
        pub segment_padding_x: f32 [0.0, 48.0],
        pub segment_font_size: f32 [9.0, 24.0],
        pub segment_inset: f32 [0.0, 12.0],
        pub select_height: f32 [20.0, 72.0],
        pub select_font_size: f32 [9.0, 24.0],
        pub field_height: f32 [20.0, 72.0],
        pub field_padding_x: f32 [0.0, 48.0],
        pub field_font_size: f32 [10.0, 24.0],
        pub slider_track_height: f32 [2.0, 32.0],
        pub slider_thumb_size: f32 [8.0, 48.0],
        pub chip_height: f32 [14.0, 48.0],
        pub chip_font_size: f32 [8.0, 24.0],
        pub chip_gap: f32 [0.0, 24.0],
        pub chip_icon_size: f32 [8.0, 32.0],
        pub tooltip_font_size: f32 [8.0, 24.0],
        pub tooltip_radius: f32 [0.0, 32.0],
        pub tooltip_max_width: f32 [80.0, 1000.0],
    }

    /// The settings and usage dialogs, and the pages declared in `pages/`.
    pub struct SettingsStyle {
        pub width: f32 [320.0, 2400.0],
        pub height: f32 [240.0, 2000.0],
        /// Shares of the window the dialog may take.
        pub max_width_share: f32 [0.3, 1.0],
        pub max_height_share: f32 [0.3, 1.0],
        pub radius: f32 [0.0, 64.0],
        pub shadow: ShadowToken,
        pub nav_width: f32 [120.0, 600.0],
        pub section_gap: f32 [0.0, 64.0],
        pub section_title_font_size: f32 [10.0, 28.0],
        /// Space between a section's title and its rows.
        pub section_title_gap: f32 [0.0, 48.0],
        /// Between the rows of one group.
        pub row_gap: f32 [0.0, 32.0],
        pub row_min_height: f32 [32.0, 160.0],
        pub row_padding_x: f32 [0.0, 48.0],
        pub row_padding_y: f32 [0.0, 48.0],
        pub row_content_gap: f32 [0.0, 48.0],
        /// Corners at the outside of a group.
        pub row_outer_radius: f32 [0.0, 64.0],
        /// Corners between two rows.
        pub row_inner_radius: f32 [0.0, 64.0],
        pub row_label_font_size: f32 [10.0, 24.0],
        pub row_detail_font_size: f32 [8.0, 24.0],
    }

    pub struct WorkspaceStyle {
        /// Corners of the conversation area next to the sidebar.
        pub radius: f32 [0.0, 64.0],
        pub min_pane_width: f32 [240.0, 1200.0],
        pub max_panes: u8 [1, 8],
        pub drawer_width: f32 [240.0, 1600.0],
        pub drawer_min_width: f32 [200.0, 1200.0],
        /// Share of the window an expanded drawer takes.
        pub drawer_expanded_share: f32 [0.2, 1.0],
        pub context_card_width: f32 [160.0, 800.0],
        pub context_card_max_height: f32 [160.0, 2000.0],
        pub context_card_radius: f32 [0.0, 64.0],
        pub context_card_font_size: f32 [9.0, 24.0],
        pub find_bar_width: f32 [160.0, 1000.0],
        pub find_bar_height: f32 [24.0, 72.0],
        pub toast_margin: f32 [0.0, 80.0],
        pub toast_gap: f32 [0.0, 48.0],
        pub toast_padding_x: f32 [0.0, 48.0],
        pub toast_padding_y: f32 [0.0, 48.0],
        pub toast_radius: f32 [0.0, 48.0],
        pub toast_font_size: f32 [9.0, 24.0],
    }

    /// Pages, the dock and bottom sheets, which replace the panels beside the conversation on
    /// phones and upright tablets.
    pub struct PhoneStyle {
        /// Space at both sides of a page.
        pub page_padding_x: f32 [0.0, 48.0],
        pub top_padding_y: f32 [0.0, 32.0],
        /// The round buttons at the top right.
        pub top_button_size: f32 [28.0, 64.0],
        pub top_icon_size: f32 [10.0, 40.0],
        pub chip_height: f32 [24.0, 64.0],
        pub chip_padding_x: f32 [0.0, 32.0],
        pub chip_font_size: f32 [10.0, 24.0],
        pub dock_margin_x: f32 [0.0, 80.0],
        pub dock_margin_bottom: f32 [0.0, 80.0],
        pub dock_height: f32 [40.0, 96.0],
        pub dock_gap: f32 [0.0, 48.0],
        pub dock_inset: f32 [0.0, 16.0],
        pub dock_icon_size: f32 [12.0, 40.0],
        /// Widest the dock gets; it is centered beyond that.
        pub dock_max_width: f32 [240.0, 1200.0],
        /// Bar with the back button of a page that slid in.
        pub bar_height: f32 [36.0, 80.0],
        pub bar_font_size: f32 [10.0, 28.0],
        /// How far the page below moves aside, as a share of the width, and how much of it stays visible.
        pub pushed_share: f32 [0.0, 1.0],
        pub pushed_opacity: f32 [0.0, 1.0],
        pub list_row_height: f32 [36.0, 96.0],
        pub list_font_size: f32 [10.0, 28.0],
        pub list_radius: f32 [0.0, 48.0],
        pub list_group_gap: f32 [0.0, 64.0],
        pub sheet_radius: f32 [0.0, 48.0],
        /// Widest a sheet gets; it is centered beyond that.
        pub sheet_max_width: f32 [280.0, 2000.0],
        /// Darkness of the page behind a sheet.
        pub sheet_shade: f32 [0.0, 1.0],
        pub sheet_title_font_size: f32 [10.0, 28.0],
        pub sheet_row_height: f32 [36.0, 96.0],
        pub sheet_row_padding_x: f32 [0.0, 48.0],
        pub sheet_row_radius: f32 [0.0, 48.0],
        pub sheet_font_size: f32 [10.0, 28.0],
        /// Share of the screen the model picker takes.
        pub model_sheet_share: f32 [0.3, 1.0],
        pub model_sheet_max_height: f32 [240.0, 2000.0],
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
