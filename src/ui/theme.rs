use eframe::egui::{
    self, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, Stroke,
    Vec2, Visuals,
};

// ─── Type Scale (strictly 4 sizes) ───────────────────────────────────────────
pub const TYPE_META: f32 = 11.0;  // Micro text / captions beneath components
pub const TYPE_BODY: f32 = 13.0;  // Body, rows, controls
pub const TYPE_TITLE: f32 = 16.0; // Section & card headers, nav items
pub const TYPE_KPI: f32 = 24.0;   // Primary KPI numbers

// ─── Color System: 2 colors (Neutral + Steel Blue), 3 shades each ────────────
// Dark Neutral (3 shades)
pub const COLOR_BG: Color32 = Color32::from_rgb(20, 21, 23);
pub const COLOR_SURFACE: Color32 = Color32::from_rgb(29, 31, 34);
pub const COLOR_SIDEBAR: Color32 = Color32::from_rgb(24, 26, 29);

// Light Neutral (3 shades) - crisp separation between canvas and white cards without borders
const LIGHT_BG: Color32 = Color32::from_rgb(236, 238, 242);
const LIGHT_SURFACE: Color32 = Color32::from_rgb(255, 255, 255);
const LIGHT_SIDEBAR: Color32 = Color32::from_rgb(228, 231, 236);

// Ink shades
pub const COLOR_TEXT_PRIMARY: Color32 = Color32::from_rgb(235, 236, 239);
pub const COLOR_TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 155, 164);
const LIGHT_TEXT_PRIMARY: Color32 = Color32::from_rgb(28, 29, 31);
const LIGHT_TEXT_SECONDARY: Color32 = Color32::from_rgb(96, 102, 110);

// Accent: Steel Blue (3 shades)
pub const COLOR_ACCENT: Color32 = Color32::from_rgb(37, 99, 235);        // Shade 1: Strong
pub const COLOR_ACCENT_VIOLET: Color32 = Color32::from_rgb(59, 130, 246); // Shade 2: Mid (alias kept for views)
pub const COLOR_ACCENT_SOFT: Color32 = Color32::from_rgb(96, 165, 250);   // Shade 3: Soft

// Semantic alias mapped strictly to the 2-color system (Neutral / Accent shades)
pub const COLOR_GOOD: Color32 = COLOR_ACCENT_SOFT;

// Severity and network series colors
pub const COLOR_OK: Color32 = Color32::from_rgb(34, 197, 94);
pub const COLOR_WARN: Color32 = Color32::from_rgb(245, 158, 11);
pub const COLOR_DANGER: Color32 = Color32::from_rgb(239, 68, 68);
pub const COLOR_NET_RX: Color32 = Color32::from_rgb(96, 165, 250);
pub const COLOR_NET_TX: Color32 = Color32::from_rgb(34, 197, 94);

// ─── Dynamic Theme Helpers ───────────────────────────────────────────────────
pub fn bg(ctx: &Context) -> Color32 {
    if ctx.style().visuals.dark_mode { COLOR_BG } else { LIGHT_BG }
}
pub fn surface(ctx: &Context) -> Color32 {
    if ctx.style().visuals.dark_mode { COLOR_SURFACE } else { LIGHT_SURFACE }
}
pub fn sidebar(ctx: &Context) -> Color32 {
    if ctx.style().visuals.dark_mode { COLOR_SIDEBAR } else { LIGHT_SIDEBAR }
}
pub fn text_primary(ctx: &Context) -> Color32 {
    if ctx.style().visuals.dark_mode { COLOR_TEXT_PRIMARY } else { LIGHT_TEXT_PRIMARY }
}
pub fn text_secondary(ctx: &Context) -> Color32 {
    if ctx.style().visuals.dark_mode { COLOR_TEXT_SECONDARY } else { LIGHT_TEXT_SECONDARY }
}
pub fn active_color(ctx: &Context) -> Color32 {
    if ctx.style().visuals.dark_mode {
        Color32::from_rgb(37, 40, 46)
    } else {
        Color32::from_rgb(228, 229, 226)
    }
}
pub fn hover_color(ctx: &Context) -> Color32 {
    if ctx.style().visuals.dark_mode {
        Color32::from_rgb(33, 36, 41)
    } else {
        Color32::from_rgb(238, 239, 236)
    }
}
pub fn track_color(ctx: &Context) -> Color32 {
    if ctx.style().visuals.dark_mode {
        Color32::from_rgb(39, 42, 48)
    } else {
        Color32::from_rgb(241, 243, 246)
    }
}
pub fn accent_color() -> Color32 {
    COLOR_ACCENT
}

/// Return severity color based on load percentage:
/// < 50% green (low/safe), 50..=80% amber (moderate/elevated), > 80% red (high/critical).
pub fn color_for_percent(value: f64) -> Color32 {
    if value > 80.0 {
        COLOR_DANGER
    } else if value >= 50.0 {
        COLOR_WARN
    } else {
        COLOR_OK
    }
}

/// Return temperature safety color per user spec:
/// < 65°C cool green, 65..=82°C warm amber, > 82°C hot red.
pub fn color_for_temperature(temp_c: f64) -> Color32 {
    if temp_c <= 0.0 {
        COLOR_TEXT_SECONDARY
    } else if temp_c < 65.0 {
        COLOR_OK
    } else if temp_c <= 82.0 {
        COLOR_WARN
    } else {
        COLOR_DANGER
    }
}

/// Configure native Windows Segoe UI (Regular & Bold) with full Vietnamese Unicode support.
/// No Inter, Instrument Serif, Geist, or monospace fonts.
fn setup_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let mut regular_data = None;
    let mut bold_data = None;

    #[cfg(target_os = "windows")]
    {
        if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
            regular_data = Some(data);
        } else if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\arial.ttf") {
            regular_data = Some(data);
        }
        if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\segoeuib.ttf") {
            bold_data = Some(data);
        } else if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\arialbd.ttf") {
            bold_data = Some(data);
        }
    }

    if let Some(data) = regular_data {
        fonts.font_data.insert(
            "ui_regular".to_owned(),
            FontData::from_owned(data).into(),
        );
        // Route both Proportional and Monospace slots to Segoe UI so no monospace ever renders
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "ui_regular".to_owned());
        }
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
            fam.clear();
            fam.push("ui_regular".to_owned());
        }
    }

    if let Some(data) = bold_data {
        fonts.font_data.insert(
            "ui_bold".to_owned(),
            FontData::from_owned(data).into(),
        );
        fonts.families.insert(
            FontFamily::Name("ui_bold".into()),
            vec!["ui_bold".to_owned(), "ui_regular".to_owned()],
        );
    }

    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (egui::TextStyle::Heading, egui::FontId::proportional(TYPE_KPI)),
        (egui::TextStyle::Body, egui::FontId::proportional(TYPE_BODY)),
        (egui::TextStyle::Monospace, egui::FontId::proportional(TYPE_BODY)),
        (egui::TextStyle::Button, egui::FontId::proportional(TYPE_BODY)),
        (egui::TextStyle::Small, egui::FontId::proportional(TYPE_META)),
    ]
    .into();
    ctx.set_style(style);
}

/// Apply flat, borderless tonal theme styling to egui context.
pub fn apply_theme(ctx: &Context, is_dark: bool) {
    static INIT_FONTS: std::sync::Once = std::sync::Once::new();
    INIT_FONTS.call_once(|| {
        setup_fonts(ctx);
    });

    let mut visuals = if is_dark { Visuals::dark() } else { Visuals::light() };
    visuals.panel_fill = if is_dark { COLOR_BG } else { LIGHT_BG };
    visuals.window_fill = if is_dark { COLOR_SURFACE } else { LIGHT_SURFACE };
    visuals.faint_bg_color = if is_dark { COLOR_SURFACE } else { LIGHT_SURFACE };
    visuals.extreme_bg_color = if is_dark { Color32::from_rgb(24, 26, 29) } else { LIGHT_SIDEBAR };

    let text_primary_color = if is_dark { COLOR_TEXT_PRIMARY } else { LIGHT_TEXT_PRIMARY };
    let text_secondary_color = if is_dark { COLOR_TEXT_SECONDARY } else { LIGHT_TEXT_SECONDARY };
    let idle_fill = if is_dark { Color32::from_rgb(35, 38, 43) } else { Color32::from_rgb(238, 239, 236) };
    let hover_fill = if is_dark { Color32::from_rgb(42, 46, 53) } else { Color32::from_rgb(228, 229, 226) };

    // Flat borderless widgets
    visuals.widgets.noninteractive.bg_fill = visuals.window_fill;
    visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, text_primary_color);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = idle_fill;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, text_secondary_color);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = hover_fill;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, text_primary_color);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = COLOR_ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = COLOR_ACCENT;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.window_stroke = Stroke::NONE;
    visuals.popup_shadow = egui::epaint::Shadow::NONE;
    visuals.window_shadow = egui::epaint::Shadow::NONE;

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.animation_time = 0.0; // Strictly no animations
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.window_margin = Margin::same(16);
    style.spacing.button_padding = Vec2::new(12.0, 7.0);
    ctx.set_style(style);
}
