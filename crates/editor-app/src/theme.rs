//! Dark-gray editor theme configuration and 4-level brightness presets.

use egui::{Color32, CornerRadius, FontId, Stroke, TextStyle, Visuals};

pub const THEME_BAR_BG: Color32 = Color32::from_rgb(69, 69, 69); // #454545
pub const THEME_PANEL_BG: Color32 = Color32::from_rgb(56, 56, 56); // #383838
pub const THEME_WELL_BG: Color32 = Color32::from_rgb(44, 44, 44); // #2C2C2C
pub const THEME_CANVAS_BG: Color32 = Color32::from_rgb(40, 40, 40); // #282828
pub const THEME_TAB_ACTIVE: Color32 = Color32::from_rgb(74, 74, 74); // #4A4A4A
pub const THEME_TAB_INACTIVE: Color32 = Color32::from_rgb(50, 50, 50); // #323232
pub const THEME_SURFACE_ALT: Color32 = Color32::from_rgb(62, 62, 62);
pub const THEME_BORDER: Color32 = Color32::from_rgb(80, 80, 80); // #505050
pub const THEME_DIVIDER: Color32 = Color32::from_rgb(38, 38, 38); // #262626
pub const THEME_WIDGET_IDLE: Color32 = Color32::from_rgb(66, 66, 66);
pub const THEME_WIDGET_HOVER: Color32 = Color32::from_rgb(86, 86, 86);
pub const THEME_ACCENT: Color32 = Color32::from_rgb(88, 113, 142); // #58718E slate-blue
pub const THEME_LOGO_PAW: Color32 = Color32::from_rgb(0xEA, 0x90, 0xF8); // #EA90F8 ImageBear orchid
pub const THEME_WARNING: Color32 = Color32::from_rgb(0xE3, 0xB0, 0x6A); // #E3B06A muted amber
pub const THEME_TEXT: Color32 = Color32::from_rgb(225, 225, 225);
pub const THEME_TEXT_MUTED: Color32 = Color32::from_rgb(160, 160, 160);
pub const THEME_GUIDE_CYAN: Color32 = Color32::from_rgb(0, 216, 255);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeBrightness {
    Darkest,
    Dark,
    Medium,
    Light,
}

impl ThemeBrightness {
    pub const ALL: [Self; 4] = [Self::Darkest, Self::Dark, Self::Medium, Self::Light];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Darkest => "Darkest",
            Self::Dark => "Dark (Default)",
            Self::Medium => "Medium Gray",
            Self::Light => "Light Gray",
        }
    }
}

#[derive(Clone, Copy)]
pub struct ThemePalette {
    pub dark_mode: bool,
    pub bar_bg: Color32,
    pub panel_bg: Color32,
    pub well_bg: Color32,
    pub surface_alt: Color32,
    pub widget_idle: Color32,
    pub widget_hover: Color32,
    pub border: Color32,
    pub text: Color32,
}

pub fn palette(brightness: ThemeBrightness) -> ThemePalette {
    match brightness {
        ThemeBrightness::Darkest => ThemePalette {
            dark_mode: true,
            bar_bg: Color32::from_rgb(48, 48, 48),
            panel_bg: Color32::from_rgb(40, 40, 40),
            well_bg: Color32::from_rgb(30, 30, 30),
            surface_alt: Color32::from_rgb(46, 46, 46),
            widget_idle: Color32::from_rgb(52, 52, 52),
            widget_hover: Color32::from_rgb(72, 72, 72),
            border: Color32::from_rgb(66, 66, 66),
            text: Color32::from_rgb(220, 220, 220),
        },
        ThemeBrightness::Dark => ThemePalette {
            dark_mode: true,
            bar_bg: THEME_BAR_BG,
            panel_bg: THEME_PANEL_BG,
            well_bg: THEME_WELL_BG,
            surface_alt: THEME_SURFACE_ALT,
            widget_idle: THEME_WIDGET_IDLE,
            widget_hover: THEME_WIDGET_HOVER,
            border: THEME_BORDER,
            text: THEME_TEXT,
        },
        ThemeBrightness::Medium => ThemePalette {
            dark_mode: true,
            bar_bg: Color32::from_rgb(104, 104, 104),
            panel_bg: Color32::from_rgb(90, 90, 90),
            well_bg: Color32::from_rgb(74, 74, 74),
            surface_alt: Color32::from_rgb(98, 98, 98),
            widget_idle: Color32::from_rgb(108, 108, 108),
            widget_hover: Color32::from_rgb(126, 126, 126),
            border: Color32::from_rgb(120, 120, 120),
            text: Color32::from_rgb(240, 240, 240),
        },
        ThemeBrightness::Light => ThemePalette {
            dark_mode: false,
            bar_bg: Color32::from_rgb(192, 192, 192),
            panel_bg: Color32::from_rgb(180, 180, 180),
            well_bg: Color32::from_rgb(156, 156, 156),
            surface_alt: Color32::from_rgb(190, 190, 190),
            widget_idle: Color32::from_rgb(198, 198, 198),
            widget_hover: Color32::from_rgb(212, 212, 212),
            border: Color32::from_rgb(138, 138, 138),
            text: Color32::from_rgb(26, 26, 26),
        },
    }
}

/// Applies the editor theme, compact typography, and tight control metrics to `ctx`.
pub fn apply_theme(ctx: &egui::Context, brightness: ThemeBrightness) {
    let pal = palette(brightness);
    let mut visuals = if pal.dark_mode {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.window_fill = pal.panel_bg;
    visuals.panel_fill = pal.panel_bg;
    visuals.faint_bg_color = pal.surface_alt;
    visuals.extreme_bg_color = pal.well_bg;
    visuals.override_text_color = Some(pal.text);
    visuals.selection.bg_fill = THEME_ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, Color32::from_rgb(135, 172, 214));

    let radius = CornerRadius::same(2);
    visuals.window_corner_radius = radius;
    visuals.menu_corner_radius = radius;
    visuals.window_stroke = Stroke::new(1.0, pal.border);

    visuals.widgets.noninteractive.bg_fill = pal.panel_bg;
    visuals.widgets.noninteractive.weak_bg_fill = pal.panel_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text);
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = pal.widget_idle;
    visuals.widgets.inactive.weak_bg_fill = pal.widget_idle;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text);
    visuals.widgets.inactive.corner_radius = radius;

    visuals.widgets.hovered.bg_fill = pal.widget_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.widget_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(132, 132, 132));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = radius;

    visuals.widgets.active.bg_fill = THEME_ACCENT;
    visuals.widgets.active.weak_bg_fill = THEME_ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, Color32::from_rgb(145, 185, 230));
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = radius;

    let theme_slot = if pal.dark_mode {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    let mut style = (*ctx.style_of(theme_slot)).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.spacing.window_margin = egui::Margin::same(8);
    style.spacing.slider_width = 120.0;
    style.spacing.combo_width = 130.0;
    style.spacing.interact_size = egui::vec2(30.0, 22.0);
    style.spacing.indent = 18.0;
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(14.0));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(13.5));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(12.0));
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(16.0));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(13.0));

    ctx.set_style_of(theme_slot, style);
    ctx.set_theme(theme_slot);
}
