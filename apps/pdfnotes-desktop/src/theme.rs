//! Visual theme: a light and a dark look (GoodNotes-like chrome, white paper).
//!
//! All colours, shadows and frames are derived from the active [`Mode`]. The
//! mode is stored in `egui`'s context data (per context, so it survives
//! frames and resizes) and can be toggled from the settings popover or with a
//! keyboard shortcut. Page *paper* stays white in both modes (it is the
//! rasterized document); the chrome around it switches between light and dark.

use eframe::egui::{self, Color32, CornerRadius, Margin, Shadow, Stroke};

/// Which colour scheme is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Light chrome (cool grey/blue-grey canvas).
    Light,
    /// Offwhite / cream paper theme: warm, low-contrast beige chrome and warm
    /// off-white pages — easy on the eyes for long writing sessions.
    Offwhite,
    /// Dark chrome, white paper (default).
    #[default]
    Dark,
}

/// True while the dark theme is active.
pub fn is_dark(ctx: &egui::Context) -> bool {
    current(ctx) == Mode::Dark
}

/// How document pages are displayed.
///
/// In dark mode the page raster is inverted (black paper, light text) and the
/// background behind the page is the dark canvas colour, so pages blend into
/// the app instead of glowing white.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLook {
    /// Background fill drawn behind the page (and used for transparent
    /// pixels of the page texture).
    pub background: Color32,
    /// Whether page pixels should be inverted (dark paper).
    pub invert: bool,
    /// Tint applied when painting the page texture (`WHITE` = none).
    pub tint: Color32,
}

/// The page appearance for the current theme.
pub fn page_look(ctx: &egui::Context) -> PageLook {
    let palette = c(ctx);
    match current(ctx) {
        Mode::Dark => PageLook {
            background: Color32::from_rgb(0x16, 0x16, 0x1E),
            invert: true,
            tint: Color32::WHITE,
        },
        Mode::Light => PageLook {
            background: palette.page_fill,
            invert: false,
            tint: Color32::WHITE,
        },
        Mode::Offwhite => PageLook {
            background: palette.canvas_background,
            // Warm paper: the white page raster is tinted cream (multiplied),
            // and transparent pixels get the warm page fill instead of pure
            // white.
            invert: false,
            tint: palette.page_fill,
        },
    }
}

/// Currently selected theme mode.
pub fn current(ctx: &egui::Context) -> Mode {
    ctx.data(|data| data.get_temp::<Mode>(mode_key()).unwrap_or_default())
}

/// Applies `mode` and re-applies the visuals immediately.
pub fn set(ctx: &egui::Context, mode: Mode) {
    ctx.data_mut(|data| data.insert_temp(mode_key(), mode));
    apply(ctx);
}

fn mode_key() -> egui::Id {
    egui::Id::new("pdfnotes-theme-mode")
}

/// Toggles between light and dark.
pub fn toggle(ctx: &egui::Context) {
    let next = match current(ctx) {
        Mode::Light => Mode::Offwhite,
        Mode::Offwhite => Mode::Dark,
        Mode::Dark => Mode::Light,
    };
    set(ctx, next);
}

/// All dynamic colours for the active mode.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Canvas background behind the pages.
    pub canvas_background: Color32,
    /// Page fill (paper) — stays white in both modes.
    pub page_fill: Color32,
    /// Floating toolbar / popover background.
    pub toolbar_fill: Color32,
    /// Hairline border around floating surfaces and the tab bar.
    pub toolbar_border: Color32,
    /// Primary text / icon color.
    pub text: Color32,
    /// Secondary text color.
    pub text_weak: Color32,
    /// Icon color on an accent-filled button.
    pub icon_active: Color32,
    /// Disabled icon / text color.
    pub icon_disabled: Color32,
    /// Accent color (active tool, selection, links).
    pub accent: Color32,
    /// Soft accent used for hovered buttons and the focused tab.
    pub accent_soft: Color32,
    /// Selection outline color (matches the accent).
    pub selection: Color32,
    /// Scrollbar track.
    pub scrollbar_track: Color32,
    /// Scrollbar handle.
    pub scrollbar_handle: Color32,
    /// Scrollbar handle while hovered or dragged.
    pub scrollbar_handle_active: Color32,
    /// Accent frame around the focused pane while split.
    pub focus_border: Color32,
    /// Background of the docked tab bar.
    pub tab_bar_fill: Color32,
    /// Background of a tab shown in the non-focused split pane.
    pub tab_secondary_fill: Color32,
    /// Error text color.
    pub error_text: Color32,
    /// Error pill background.
    pub error_fill: Color32,
    /// Loading shimmer band (over white paper, stays light).
    pub loading_shimmer: Color32,
    /// Page drop-shadow color.
    pub page_shadow_color: Color32,
    /// Shadow color of floating surfaces.
    pub floating_shadow_color: Color32,
}

/// Palette of the active mode. Cheap (a stack copy); call freely.
pub fn c(ctx: &egui::Context) -> Palette {
    match current(ctx) {
        Mode::Light => Palette {
            canvas_background: Color32::from_rgb(0xE8, 0xEA, 0xEE),
            page_fill: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            toolbar_fill: Color32::from_rgb(0xFD, 0xFD, 0xFE),
            toolbar_border: Color32::from_rgb(0xDC, 0xDE, 0xE4),
            text: Color32::from_rgb(0x3C, 0x40, 0x48),
            text_weak: Color32::from_rgb(0x7A, 0x7F, 0x8A),
            icon_active: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            icon_disabled: Color32::from_rgb(0xC3, 0xC7, 0xCF),
            accent: Color32::from_rgb(0x2F, 0x7B, 0xF6),
            accent_soft: Color32::from_rgb(0xE4, 0xEE, 0xFD),
            selection: Color32::from_rgb(0x2F, 0x7B, 0xF6),
            scrollbar_track: Color32::from_black_alpha(12),
            scrollbar_handle: Color32::from_black_alpha(70),
            scrollbar_handle_active: Color32::from_black_alpha(120),
            focus_border: Color32::from_rgba_unmultiplied(0x2F, 0x7B, 0xF6, 150),
            tab_bar_fill: Color32::from_rgb(0xF1, 0xF2, 0xF5),
            tab_secondary_fill: Color32::from_rgb(0xEC, 0xEF, 0xF4),
            error_text: Color32::from_rgb(0xB4, 0x2B, 0x2B),
            error_fill: Color32::from_rgb(0xFD, 0xEC, 0xEC),
            loading_shimmer: Color32::from_rgb(0xF1, 0xF3, 0xF7),
            page_shadow_color: Color32::from_black_alpha(26),
            floating_shadow_color: Color32::from_black_alpha(38),
        },
        // Offwhite: warm paper theme. Cream canvas, beige chrome, muted brown
        // ink text, soft warm accent. Pages stay warm off-white (see page_look).
        Mode::Offwhite => Palette {
            canvas_background: Color32::from_rgb(0xEC, 0xE7, 0xDB),
            page_fill: Color32::from_rgb(0xFA, 0xF6, 0xEC),
            toolbar_fill: Color32::from_rgb(0xF6, 0xF1, 0xE5),
            toolbar_border: Color32::from_rgb(0xD8, 0xCF, 0xBC),
            text: Color32::from_rgb(0x4A, 0x42, 0x36),
            text_weak: Color32::from_rgb(0x8A, 0x80, 0x70),
            icon_active: Color32::from_rgb(0xFF, 0xFA, 0xF0),
            icon_disabled: Color32::from_rgb(0xBD, 0xB5, 0xA5),
            accent: Color32::from_rgb(0xB0, 0x6A, 0x3A),
            accent_soft: Color32::from_rgb(0xEE, 0xE3, 0xD0),
            selection: Color32::from_rgb(0xB0, 0x6A, 0x3A),
            scrollbar_track: Color32::from_black_alpha(10),
            scrollbar_handle: Color32::from_black_alpha(60),
            scrollbar_handle_active: Color32::from_rgb(0xB0, 0x6A, 0x3A),
            focus_border: Color32::from_rgba_unmultiplied(0xB0, 0x6A, 0x3A, 150),
            tab_bar_fill: Color32::from_rgb(0xE6, 0xDF, 0xD0),
            tab_secondary_fill: Color32::from_rgb(0xF0, 0xEA, 0xDC),
            error_text: Color32::from_rgb(0xA8, 0x3E, 0x2E),
            error_fill: Color32::from_rgb(0xF3, 0xE0, 0xD4),
            loading_shimmer: Color32::from_rgb(0xF3, 0xEE, 0xE2),
            page_shadow_color: Color32::from_black_alpha(26),
            floating_shadow_color: Color32::from_black_alpha(40),
        },
        // Tokyo Night palette (nightfox/tokyonight.nvim):
        // bg #1a1b26, bg_dark #16161e, bg_highlight #292e42, blue #7aa2f7,
        // teal #7dcfff, purple #bb9af7, green #9ece6a, orange #ff9e64,
        // yellow #e0af68, red #f7768e, fg #c0caf5, comment #565f89.
        Mode::Dark => Palette {
            canvas_background: Color32::from_rgb(0x1A, 0x1B, 0x26),
            page_fill: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            toolbar_fill: Color32::from_rgb(0x1F, 0x23, 0x35),
            toolbar_border: Color32::from_rgb(0x29, 0x2E, 0x42),
            text: Color32::from_rgb(0xC0, 0xCA, 0xF5),
            text_weak: Color32::from_rgb(0x73, 0x7A, 0xA2),
            icon_active: Color32::from_rgb(0x1A, 0x1B, 0x26),
            icon_disabled: Color32::from_rgb(0x3B, 0x42, 0x61),
            accent: Color32::from_rgb(0x7A, 0xA2, 0xF7),
            accent_soft: Color32::from_rgb(0x28, 0x33, 0x55),
            selection: Color32::from_rgb(0x7D, 0xCF, 0xFF),
            scrollbar_track: Color32::from_white_alpha(10),
            scrollbar_handle: Color32::from_white_alpha(55),
            scrollbar_handle_active: Color32::from_rgb(0x7A, 0xA2, 0xF7),
            focus_border: Color32::from_rgba_unmultiplied(0x7A, 0xA2, 0xF7, 160),
            tab_bar_fill: Color32::from_rgb(0x16, 0x16, 0x1E),
            tab_secondary_fill: Color32::from_rgb(0x29, 0x2E, 0x42),
            error_text: Color32::from_rgb(0xF7, 0x76, 0x8E),
            error_fill: Color32::from_rgb(0x3A, 0x21, 0x2E),
            loading_shimmer: Color32::from_rgb(0xF1, 0xF3, 0xF7),
            page_shadow_color: Color32::from_black_alpha(110),
            floating_shadow_color: Color32::from_black_alpha(140),
        },
    }
}

/// Soft drop shadow below each page.
pub fn page_shadow(ctx: &egui::Context) -> Shadow {
    Shadow {
        offset: [0, 2],
        blur: 10,
        spread: 0,
        color: c(ctx).page_shadow_color,
    }
}

/// Shadow of floating UI surfaces (toolbar, pills).
pub fn floating_shadow(ctx: &egui::Context) -> Shadow {
    Shadow {
        offset: [0, 4],
        blur: 20,
        spread: 0,
        color: c(ctx).floating_shadow_color,
    }
}

/// Frame of the floating toolbar: rounded pill with hairline border.
pub fn toolbar_frame(ctx: &egui::Context) -> egui::Frame {
    let p = c(ctx);
    egui::Frame::NONE
        .fill(p.toolbar_fill)
        .stroke(Stroke::new(1.0, p.toolbar_border))
        .corner_radius(CornerRadius::same(18))
        .shadow(floating_shadow(ctx))
        .inner_margin(Margin::symmetric(10, 6))
}

/// Frame of a floating popover (settings, add-page menu).
pub fn popup_frame(ctx: &egui::Context) -> egui::Frame {
    let p = c(ctx);
    egui::Frame::NONE
        .fill(p.toolbar_fill)
        .stroke(Stroke::new(1.0, p.toolbar_border))
        .corner_radius(CornerRadius::same(14))
        .shadow(floating_shadow(ctx))
        .inner_margin(Margin::symmetric(14, 12))
}

/// Applies the visuals of the current mode to the egui context.
pub fn apply(ctx: &egui::Context) {
    let p = c(ctx);
    let mut visuals = match current(ctx) {
        Mode::Light | Mode::Offwhite => egui::Visuals::light(),
        Mode::Dark => egui::Visuals::dark(),
    };
    visuals.override_text_color = Some(p.text);
    visuals.panel_fill = p.canvas_background;
    visuals.window_fill = p.toolbar_fill;
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(4.0, 4.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_mode_is_the_default() {
        let ctx = egui::Context::default();
        assert_eq!(current(&ctx), Mode::Dark);
        assert!(is_dark(&ctx));
        let look = page_look(&ctx);
        assert!(look.invert, "dark mode inverts pages");
        assert_eq!(look.background, Color32::from_rgb(0x16, 0x16, 0x1E));
        // Tokyo Night accent (blue) for the active tool.
        assert_eq!(c(&ctx).accent, Color32::from_rgb(0x7A, 0xA2, 0xF7));
        assert_eq!(
            c(&ctx).canvas_background,
            Color32::from_rgb(0x1A, 0x1B, 0x26)
        );
    }

    #[test]
    fn light_mode_keeps_white_pages() {
        let ctx = egui::Context::default();
        set(&ctx, Mode::Light);
        let look = page_look(&ctx);
        assert!(!look.invert);
        assert_eq!(look.background, Color32::from_rgb(0xFF, 0xFF, 0xFF));
        set(&ctx, Mode::Dark);
        assert!(is_dark(&ctx));
    }

    #[test]
    fn default_mode_is_dark() {
        assert_eq!(Mode::default(), Mode::Dark);
    }

    #[test]
    fn offwhite_has_warm_tones_and_a_cream_page() {
        let ctx = egui::Context::default();
        set(&ctx, Mode::Offwhite);
        let palette = c(&ctx);
        assert!(palette.canvas_background.r() > palette.canvas_background.b());
        let look = page_look(&ctx);
        assert!(!look.invert);
        assert!(look.tint.r() > look.tint.b(), "warm page tint");
        // Cycling: Light -> Offwhite -> Dark -> Light.
        set(&ctx, Mode::Light);
        toggle(&ctx);
        assert_eq!(current(&ctx), Mode::Offwhite);
        toggle(&ctx);
        assert_eq!(current(&ctx), Mode::Dark);
        toggle(&ctx);
        assert_eq!(current(&ctx), Mode::Light);
    }
}
