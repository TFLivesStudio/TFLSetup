//! Primitivas de dibujo nativas adaptadas del modo Pixel de TFLClient (`native/src/visual.rs`).
//! Incluye el logo oficial en 4 rombos, iconos SVG y marcos escalonados con bisel pixel.

use gpui::{
    AnyElement, AssetSource, Bounds, SharedString, Styled, canvas, div, fill, point, prelude::*,
    px, rgb, size, svg,
};
use std::borrow::Cow;

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path == "logo" {
            let logo = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64" fill="currentColor"><rect x="10.7" y="24.2" width="15.6" height="15.6" rx="2" transform="rotate(45 18.5 32)"/><rect x="37.7" y="24.2" width="15.6" height="15.6" rx="2" transform="rotate(45 45.5 32)"/><rect x="24.2" y="10.7" width="15.6" height="15.6" rx="2" transform="rotate(45 32 18.5)"/><rect x="24.2" y="37.7" width="15.6" height="15.6" rx="2" transform="rotate(45 32 45.5)"/></svg>"#;
            return Ok(Some(Cow::Owned(logo.as_bytes().to_vec())));
        }

        let body = match path {
            "download" => r#"<path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/>"#,
            "check" => r#"<polyline points="20 6 9 17 4 12"/>"#,
            "play" => {
                r#"<polygon points="6 3 20 12 6 21 6 3" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/>"#
            }
            "folder" => r#"<path d="M3 5h7l2 2h9v13H3Z"/>"#,
            "globe" => {
                r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c5 5 5 13 0 18-5-5-5-13 0-18Z"/>"#
            }
            "alert" => {
                r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
            }
            "info" => {
                r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#
            }
            "search" => r#"<circle cx="10.5" cy="10.5" r="6.5"/><path d="m16 16 5 5"/>"#,
            "history" => r#"<path d="M3 12a9 9 0 1 0 3-7L3 8m0-5v5h5m4-1v5l3 2"/>"#,
            "layers" => {
                r#"<path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/>"#
            }
            "hard-drive" => {
                r#"<line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/>"#
            }
            "x" => r#"<path d="m6 6 12 12M18 6 6 18"/>"#,
            "external-link" => {
                r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
            }
            _ => return Ok(None),
        };

        let data = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
        );
        Ok(Some(Cow::Owned(data.into_bytes())))
    }

    fn list(&self, _path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn icon(name: &'static str, side: f32, color: u32) -> impl IntoElement {
    svg()
        .path(name)
        .size(px(side))
        .flex_shrink_0()
        .text_color(rgb(color))
}

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub edge: u32,
    pub high: u32,
    pub low: u32,
}

/// Marco pixel escalonado con cortes 1/2/3 px (portado de `TFLClient/native/src/visual.rs`).
pub fn stepped(bg: u32, frame: Frame, bevel: bool) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if w < 7. || h < 7. {
                return;
            }
            let mut rect = |x: f32, y: f32, width: f32, height: f32, color: u32| {
                if width > 0. && height > 0. {
                    window.paint_quad(fill(
                        Bounds {
                            origin: bounds.origin + point(px(x), px(y)),
                            size: size(px(width), px(height)),
                        },
                        rgb(color),
                    ));
                }
            };
            // Contorno exterior escalonado.
            rect(0., 3., w, h - 6., frame.edge);
            rect(1., 1., w - 2., h - 2., frame.edge);
            rect(3., 0., w - 6., h, frame.edge);

            // Relleno interior: 1px para paneles y 2px para teclas/botones con bisel.
            let b = if bevel { 2. } else { 1. };
            rect(b, 4., w - 2. * b, h - 8., bg);
            rect(4., b, w - 8., h - 2. * b, bg);
            rect(3., 3., w - 6., h - 6., bg);

            if bevel {
                rect(4., 2., w - 8., 2., frame.high);
                rect(2., 4., 2., 1., frame.high);
                rect(w - 4., 4., 2., 1., frame.high);
                rect(4., h - 4., w - 8., 2., frame.low);
                rect(2., h - 5., 2., 1., frame.low);
                rect(w - 4., h - 5., 2., 1., frame.low);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

pub fn surface(pixel: bool, bg: u32, frame: Frame, bevel: bool, radius: f32) -> gpui::Div {
    let element = div().relative();
    if pixel {
        element.child(stepped(bg, frame, bevel))
    } else {
        element
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(frame.edge))
            .rounded(px(radius))
    }
}

/// Barra de progreso segmentada con estética pixel (o continua en modo moderno).
pub fn progress_bar(pixel: bool, percent: i16, fill_color: u32, track_color: u32, edge: u32) -> AnyElement {
    let pct = percent.clamp(0, 100) as f32 / 100.0;
    let hi = mix_rgb(fill_color, 0xffffff, 0.28);
    let lo = mix_rgb(fill_color, 0x000000, 0.28);

    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if w < 12. || h < 6. {
                return;
            }
            let mut rect = |x: f32, y: f32, width: f32, height: f32, color: u32| {
                if width > 0. && height > 0. {
                    window.paint_quad(fill(
                        Bounds {
                            origin: bounds.origin + point(px(x), px(y)),
                            size: size(px(width), px(height)),
                        },
                        rgb(color),
                    ));
                }
            };

            if pixel {
                // Pista exterior escalonada.
                rect(0., 2., w, h - 4., edge);
                rect(2., 0., w - 4., h, edge);
                rect(1., 1., w - 2., h - 2., edge);
                rect(2., 2., w - 4., h - 4., track_color);

                let inner_w = w - 8.;
                let inner_h = h - 8.;
                let seg_w = 10.0_f32;
                let gap = 3.0_f32;
                let total_segs = ((inner_w + gap) / (seg_w + gap)).floor().max(1.0) as usize;
                let filled_segs = ((total_segs as f32) * pct).round() as usize;

                for i in 0..total_segs {
                    let sx = 4. + i as f32 * (seg_w + gap);
                    let sw = seg_w.min(w - 4. - sx);
                    if sw <= 1. {
                        break;
                    }
                    if i < filled_segs {
                        rect(sx, 4., sw, inner_h, fill_color);
                        rect(sx, 4., sw, 2., hi);
                        rect(sx, 4. + inner_h - 2., sw, 2., lo);
                    } else {
                        rect(sx, 4., sw, inner_h, 0x161b26);
                    }
                }
            } else {
                window.paint_quad(
                    fill(bounds, rgb(track_color)).corner_radii(gpui::Corners::all(px(h * 0.5))),
                );
                let fw = (w * pct).max(6.);
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: bounds.origin,
                            size: size(px(fw), px(h)),
                        },
                        rgb(fill_color),
                    )
                    .corner_radii(gpui::Corners::all(px(h * 0.5))),
                );
            }
        },
    )
    .w_full()
    .h(px(16.))
    .into_any_element()
}

pub fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        let x = ((a >> shift) & 0xff) as f32;
        let y = ((b >> shift) & 0xff) as f32;
        (x + (y - x) * t).round().clamp(0.0, 255.0) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}
