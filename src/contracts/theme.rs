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
    pub bg_sky_cool: Color,
    pub bg_sky_warm: Color,
    pub bg_sky_hot: Color,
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
                name: "MIDNIGHT GRID",
                bg_sky_cool: Color::Rgb(10, 10, 22),
                bg_sky_warm: Color::Rgb(32, 12, 42),
                bg_sky_hot: Color::Rgb(64, 10, 24),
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
                name: "RED CIRCUIT",
                bg_sky_cool: Color::Rgb(10, 8, 10),
                bg_sky_warm: Color::Rgb(34, 8, 12),
                bg_sky_hot: Color::Rgb(78, 8, 16),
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
                name: "AMBER RAIN",
                bg_sky_cool: Color::Rgb(12, 20, 24),
                bg_sky_warm: Color::Rgb(42, 24, 12),
                bg_sky_hot: Color::Rgb(84, 34, 10),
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
                name: "GHOST PHOSPHOR",
                bg_sky_cool: Color::Rgb(6, 16, 12),
                bg_sky_warm: Color::Rgb(12, 32, 20),
                bg_sky_hot: Color::Rgb(44, 24, 16),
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
