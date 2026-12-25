use ratatui::style::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeId {
    MidnightGrid,
    RedCircuit,
    AmberRain,
    Ghost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub id: ThemeId,
    pub name: &'static str,
    /// Behind all text.
    pub panel: Color,
    /// Sky from the top down. The glow over the horizon goes from calm to hot with the load.
    pub zenith: Color,
    pub mid_sky: Color,
    pub glow_calm: Color,
    pub glow_hot: Color,
    pub building_silhouette: Color,
    pub building_edge: Color,
    pub window_lit: Color,
    pub window_swap: Color,
    pub window_off: Color,
    pub accent_primary: Color,
    pub accent_secondary: Color,
    pub warning: Color,
    pub danger: Color,
    pub text_dim: Color,
    pub text_bright: Color,
}

/// One color per tower, by slot, and the same for the app's row in the list. Checked for
/// contrast on dark and for color-blind separation of neighbours; the name is always there too.
pub const APP_COLORS: [Color; super::TOWER_COUNT] = [
    Color::Rgb(51, 140, 237),
    Color::Rgb(231, 102, 36),
    Color::Rgb(0, 168, 136),
    Color::Rgb(210, 142, 5),
    Color::Rgb(226, 77, 139),
    Color::Rgb(10, 172, 35),
    Color::Rgb(152, 135, 239),
    Color::Rgb(235, 98, 99),
];

impl ThemeId {
    pub fn next(self) -> Self {
        match self {
            Self::MidnightGrid => Self::RedCircuit,
            Self::RedCircuit => Self::AmberRain,
            Self::AmberRain => Self::Ghost,
            Self::Ghost => Self::MidnightGrid,
        }
    }
    pub fn palette(self) -> Palette {
        match self {
            Self::MidnightGrid => Palette {
                id: self,
                name: "Midnight grid",
                panel: Color::Rgb(11, 12, 26),
                zenith: Color::Rgb(8, 8, 30),
                mid_sky: Color::Rgb(46, 22, 86),
                glow_calm: Color::Rgb(44, 104, 158),
                glow_hot: Color::Rgb(255, 96, 72),
                building_silhouette: Color::Rgb(16, 18, 30),
                building_edge: Color::Rgb(36, 46, 72),
                window_lit: Color::Rgb(0, 240, 255),
                window_swap: Color::Rgb(252, 238, 10),
                window_off: Color::Rgb(24, 28, 44),
                accent_primary: Color::Rgb(0, 240, 255),
                accent_secondary: Color::Rgb(255, 0, 85),
                warning: Color::Rgb(252, 238, 10),
                danger: Color::Rgb(255, 24, 68),
                text_dim: Color::Rgb(110, 124, 150),
                text_bright: Color::Rgb(235, 244, 255),
            },
            Self::RedCircuit => Palette {
                id: self,
                name: "Red circuit",
                panel: Color::Rgb(13, 9, 12),
                zenith: Color::Rgb(10, 5, 12),
                mid_sky: Color::Rgb(66, 12, 34),
                glow_calm: Color::Rgb(150, 38, 58),
                glow_hot: Color::Rgb(255, 128, 48),
                building_silhouette: Color::Rgb(18, 14, 16),
                building_edge: Color::Rgb(72, 24, 30),
                window_lit: Color::Rgb(235, 235, 240),
                window_swap: Color::Rgb(255, 92, 56),
                window_off: Color::Rgb(30, 22, 26),
                accent_primary: Color::Rgb(255, 32, 54),
                accent_secondary: Color::Rgb(245, 245, 250),
                warning: Color::Rgb(255, 168, 36),
                danger: Color::Rgb(255, 0, 34),
                text_dim: Color::Rgb(138, 118, 122),
                text_bright: Color::Rgb(252, 246, 248),
            },
            Self::AmberRain => Palette {
                id: self,
                name: "Amber rain",
                panel: Color::Rgb(10, 16, 20),
                zenith: Color::Rgb(6, 14, 24),
                mid_sky: Color::Rgb(34, 48, 62),
                glow_calm: Color::Rgb(176, 108, 46),
                glow_hot: Color::Rgb(255, 104, 30),
                building_silhouette: Color::Rgb(18, 22, 24),
                building_edge: Color::Rgb(58, 72, 68),
                window_lit: Color::Rgb(255, 168, 48),
                window_swap: Color::Rgb(255, 94, 34),
                window_off: Color::Rgb(26, 32, 34),
                accent_primary: Color::Rgb(255, 158, 44),
                accent_secondary: Color::Rgb(42, 212, 204),
                warning: Color::Rgb(255, 204, 64),
                danger: Color::Rgb(255, 64, 32),
                text_dim: Color::Rgb(128, 144, 138),
                text_bright: Color::Rgb(255, 240, 220),
            },
            Self::Ghost => Palette {
                id: self,
                name: "Ghost phosphor",
                panel: Color::Rgb(6, 14, 11),
                zenith: Color::Rgb(3, 10, 10),
                mid_sky: Color::Rgb(8, 48, 38),
                glow_calm: Color::Rgb(34, 150, 100),
                glow_hot: Color::Rgb(236, 214, 70),
                building_silhouette: Color::Rgb(10, 22, 16),
                building_edge: Color::Rgb(28, 86, 56),
                window_lit: Color::Rgb(48, 255, 148),
                window_swap: Color::Rgb(198, 255, 64),
                window_off: Color::Rgb(16, 34, 24),
                accent_primary: Color::Rgb(48, 255, 148),
                accent_secondary: Color::Rgb(118, 255, 224),
                warning: Color::Rgb(220, 255, 72),
                danger: Color::Rgb(255, 74, 92),
                text_dim: Color::Rgb(84, 144, 112),
                text_bright: Color::Rgb(220, 255, 236),
            },
        }
    }
}
