//! Paleta del instalador adaptada de `TFLClient/native/src/theme.rs`.
//! Activa el modo Pixel oscuro oficial cuando la app gestionada es `TFLClient`
//! y mantiene una estética limpia moderna para otras aplicaciones de TFLives Studio.

use crate::visual::{self, Frame, mix_rgb};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub pixel: bool,
    pub workspace: u32,
    pub panel: u32,
    pub elevated: u32,
    pub input: u32,
    pub border: u32,
    pub text: u32,
    pub secondary: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_fg: u32,
    pub success: u32,
    pub success_bg: u32,
    pub warning: u32,
    pub warning_bg: u32,
    pub error: u32,
    pub error_bg: u32,
    pub play_bg: u32,
    pub play_hover: u32,
    pub play_frame: Frame,
    pub frame: Frame,
    pub panel_frame: Frame,
}

impl Palette {
    /// Paleta oficial **Dark Pixel** de TFLClient.
    pub fn tfl_pixel() -> Self {
        let accent = 0x3b82f6;
        Self {
            pixel: true,
            workspace: 0x171c28,
            panel: 0x202634,
            elevated: 0x292d3c,
            input: 0x0a0d15,
            border: 0x32394a,
            text: 0xf1f4fa,
            secondary: 0xb6bfce,
            muted: 0x98a4b8,
            accent,
            accent_fg: 0x0b0d12,
            success: 0x34d399,
            success_bg: 0x0e2a22,
            warning: 0xfbbf24,
            warning_bg: 0x2b200c,
            error: 0xff8b92,
            error_bg: 0x2c1419,
            // Tecla primaria blanca-plateada icónica de TFLClient (RC8 Play Key).
            play_bg: 0xf1f4fa,
            play_hover: 0xffffff,
            play_frame: Frame {
                edge: 0x080b12,
                high: 0xffffff,
                low: 0xa2a8b5,
            },
            frame: Frame {
                edge: 0x050810,
                high: 0x555b62,
                low: 0x1a1e2a,
            },
            panel_frame: Frame {
                edge: 0x050810,
                high: 0x3d4454,
                low: 0x131722,
            },
        }
    }

    /// Paleta moderna limpia cuando `TFLSetup` se reutiliza para otra app.
    pub fn modern_generic() -> Self {
        Self {
            pixel: false,
            ..Self::tfl_pixel()
        }
    }

    pub fn for_app_id(app_id: &str) -> Self {
        if app_id.eq_ignore_ascii_case("TFLClient") {
            Self::tfl_pixel()
        } else {
            Self::modern_generic()
        }
    }

    pub fn surface(self, bg: u32, bevel: bool) -> gpui::Div {
        let frame = if self.pixel {
            if bevel {
                self.frame
            } else {
                self.panel_frame
            }
        } else {
            Frame {
                edge: self.border,
                ..self.frame
            }
        };
        visual::surface(self.pixel, bg, frame, bevel, if bevel { 4. } else { 8. })
    }

    pub fn surface_outlined(self, bg: u32, edge: u32, bevel: bool) -> gpui::Div {
        visual::surface(
            self.pixel,
            bg,
            Frame {
                edge,
                high: mix_rgb(edge, 0xffffff, 0.25),
                low: mix_rgb(edge, 0x000000, 0.38),
            },
            bevel,
            if bevel { 4. } else { 8. },
        )
    }

    pub fn key(self, bg: u32, frame: Frame) -> gpui::Div {
        visual::surface(self.pixel, bg, frame, true, 5.)
    }
}
