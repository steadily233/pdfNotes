//! Visual theme: a light, calm GoodNotes-like look.
//!
//! Central place for colors, shadows and frames of the desktop shell so the
//! app code stays free of magic color values.

use eframe::egui::{self, Color32, CornerRadius, Margin, Shadow, Stroke};

/// Canvas background behind the pages (soft cool gray).
pub const CANVAS_BACKGROUND: Color32 = Color32::from_rgb(0xE8, 0xEA, 0xEE);
/// Page fill shown while the raster is still loading.
pub const PAGE_FILL: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
/// Floating toolbar background.
pub const TOOLBAR_FILL: Color32 = Color32::from_rgb(0xFD, 0xFD, 0xFE);
/// Hairline border around floating surfaces.
pub const TOOLBAR_BORDER: Color32 = Color32::from_rgb(0xDC, 0xDE, 0xE4);
/// Default icon / text color.
pub const TEXT: Color32 = Color32::from_rgb(0x3C, 0x40, 0x48);
/// Secondary text color.
pub const TEXT_WEAK: Color32 = Color32::from_rgb(0x7A, 0x7F, 0x8A);
/// Icon color on an active (accent filled) button.
pub const ICON_ACTIVE: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
/// Disabled icon color.
pub const ICON_DISABLED: Color32 = Color32::from_rgb(0xC3, 0xC7, 0xCF);
/// Accent color (active tool, selection, links).
pub const ACCENT: Color32 = Color32::from_rgb(0x2F, 0x7B, 0xF6);
/// Soft accent used for hovered buttons.
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0xE4, 0xEE, 0xFD);
/// Selection outline color (matches the accent).
pub const SELECTION: Color32 = ACCENT;
/// Scrollbar track (subtle gray bar at the canvas edge).
pub const SCROLLBAR_TRACK: Color32 = Color32::from_black_alpha(12);
/// Scrollbar handle.
pub const SCROLLBAR_HANDLE: Color32 = Color32::from_black_alpha(70);
/// Scrollbar handle while hovered or dragged.
pub const SCROLLBAR_HANDLE_ACTIVE: Color32 = Color32::from_black_alpha(120);
/// Subtle accent frame around the focused pane while split.
pub const FOCUS_BORDER: Color32 = Color32::from_rgba_premultiplied(0x1C, 0x49, 0x90, 150);
/// Background of a tab that is shown in the non-focused split pane.
pub const TAB_SECONDARY_FILL: Color32 = Color32::from_rgb(0xEC, 0xEF, 0xF4);
/// Error text color.
pub const ERROR_TEXT: Color32 = Color32::from_rgb(0xB4, 0x2B, 0x2B);
/// Error pill background.
pub const ERROR_FILL: Color32 = Color32::from_rgb(0xFD, 0xEC, 0xEC);

/// Soft drop shadow below each page.
pub fn page_shadow() -> Shadow {
    Shadow {
        offset: [0, 2],
        blur: 10,
        spread: 0,
        color: Color32::from_black_alpha(26),
    }
}

/// Shadow of floating UI surfaces (toolbar, pills).
pub fn floating_shadow() -> Shadow {
    Shadow {
        offset: [0, 4],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(38),
    }
}

/// Frame of the floating bottom toolbar: rounded pill with hairline border.
pub fn toolbar_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(TOOLBAR_FILL)
        .stroke(Stroke::new(1.0, TOOLBAR_BORDER))
        .corner_radius(CornerRadius::same(18))
        .shadow(floating_shadow())
        .inner_margin(Margin::symmetric(10, 6))
}

/// Frame of the floating tab strip (below the toolbar).
pub fn tab_strip_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(TOOLBAR_FILL)
        .stroke(Stroke::new(1.0, TOOLBAR_BORDER))
        .corner_radius(CornerRadius::same(14))
        .shadow(floating_shadow())
        .inner_margin(Margin::symmetric(8, 5))
}

/// Frame of a floating popover (settings, add-page menu).
pub fn popup_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(TOOLBAR_FILL)
        .stroke(Stroke::new(1.0, TOOLBAR_BORDER))
        .corner_radius(CornerRadius::same(14))
        .shadow(floating_shadow())
        .inner_margin(Margin::symmetric(14, 12))
}

/// Applies the light theme to the egui context.
pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = CANVAS_BACKGROUND;
    visuals.window_fill = TOOLBAR_FILL;
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(4.0, 4.0);
    });
}
