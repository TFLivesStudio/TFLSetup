//! Port nativo de la escena pixel-art procedural **Eldervale 4.1** de `TFLClient/native/src/scene.rs`.
//! Dibuja cielo con ciclo día/noche, estrellas, sol/luna, nubes, banderas ondeando y reflejos en agua.

use crate::scene_data::*;
use gpui::RenderImage;
use image::{Frame, Rgba, RgbaImage};
use std::sync::Arc;

const W: usize = 480;
const H: usize = 270;
const SHORE: i32 = 145;
const ISLAND: i32 = 184;

type Color = [u8; 3];
type Pixel = [u8; 4];

fn clamp(x: f32) -> f32 {
    x.clamp(0., 1.)
}

fn round(x: f32) -> i32 {
    (x + 0.5).floor() as i32
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| round(a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).clamp(0, 255) as u8)
}

fn curve(values: &[f32; 8], phase: f32) -> f32 {
    let pos = phase.rem_euclid(1.) * 8.;
    let i = pos.floor() as usize;
    let u = pos - i as f32;
    let (a, b, c, d) = (
        values[(i + 7) % 8],
        values[i],
        values[(i + 1) % 8],
        values[(i + 2) % 8],
    );
    let tangent = |x: f32, y: f32| if x * y > 0. { 2. * x * y / (x + y) } else { 0. };
    let (m, n) = (tangent(b - a, c - b), tangent(c - b, d - c));
    let u2 = u * u;
    let u3 = u2 * u;
    (2. * u3 - 3. * u2 + 1.) * b + (u3 - 2. * u2 + u) * m + (-2. * u3 + 3. * u2) * c + (u3 - u2) * n
}

fn sample(track: &Track, phase: f32) -> Color {
    std::array::from_fn(|i| round(curve(&track[i], phase)).clamp(0, 255) as u8)
}

fn wind(t: f32) -> f32 {
    (t * 0.72).sin() * 0.62 + (t * 1.37 + 0.8).sin() * 0.26 + (t * 0.24 + 1.7).sin() * 0.12
}

#[derive(Clone)]
struct Canvas {
    data: Vec<Pixel>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            data: vec![[0; 4]; W * H],
        }
    }

    fn clear(&mut self) {
        self.data.fill([0; 4]);
    }

    fn set(&mut self, x: i32, y: i32, c: Color, alpha: f32) {
        if x < 0 || x >= W as i32 || y < 0 || y >= H as i32 || alpha <= 0. {
            return;
        }
        let dest = &mut self.data[y as usize * W + x as usize];
        if alpha >= 0.999 {
            *dest = [c[0], c[1], c[2], 255];
            return;
        }
        let old = dest[3] as f32 / 255.;
        let a = alpha + old * (1. - alpha);
        for i in 0..3 {
            dest[i] = round((c[i] as f32 * alpha + dest[i] as f32 * old * (1. - alpha)) / a)
                .clamp(0, 255) as u8;
        }
        dest[3] = round(a * 255.) as u8;
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color, alpha: f32) {
        let (x, y, w, h) = (round(x), round(y), round(w).max(0), round(h).max(0));
        let l = x.max(0);
        let r = (x + w).min(W as i32);
        let top = y.max(0);
        let end = (y + h).min(H as i32);
        if r <= l || end <= top {
            return;
        }
        if alpha >= 0.999 {
            for j in top..end {
                self.data[j as usize * W + l as usize..j as usize * W + r as usize]
                    .fill([c[0], c[1], c[2], 255]);
            }
        } else {
            for j in top..end {
                for i in l..r {
                    self.set(i, j, c, alpha);
                }
            }
        }
    }

    fn poly(&mut self, pts: &[(f32, f32)], offset: (f32, f32), scale: f32, c: Color) {
        let points: Vec<_> = pts
            .iter()
            .map(|(x, y)| (x * scale + offset.0, y * scale + offset.1))
            .collect();
        let low = points
            .iter()
            .map(|p| p.1)
            .fold(f32::INFINITY, f32::min)
            .floor() as i32;
        let high = points
            .iter()
            .map(|p| p.1)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil() as i32;
        let mut xs = Vec::with_capacity(points.len());
        for y in low.max(0)..high.min(H as i32) {
            xs.clear();
            let cy = y as f32 + 0.5;
            for i in 0..points.len() {
                let (a, b) = points[i];
                let (d, e) = points[(i + points.len() - 1) % points.len()];
                if (b > cy) != (e > cy) {
                    xs.push(a + (cy - b) * (d - a) / (e - b));
                }
            }
            xs.sort_by(f32::total_cmp);
            for pair in xs.chunks_exact(2) {
                let x = (pair[0] - 0.5).ceil();
                self.rect(x, y as f32, (pair[1] - 0.5).ceil() - x, 1., c, 1.);
            }
        }
    }

    fn disk(&mut self, x: i32, y: i32, r: i32, c: Color) {
        for j in -r..=r {
            let a = ((r * r - j * j) as f32).sqrt().floor() as i32;
            self.rect((x - a) as f32, (y + j) as f32, (a * 2 + 1) as f32, 1., c, 1.);
        }
    }

    fn bands(&mut self, colors: &[Color], start: i32, height: i32, alpha: f32) {
        for y in 0..height {
            let f = y as f32 / (height - 1) as f32 * (colors.len() - 1) as f32;
            let i = (f.floor() as usize).min(colors.len() - 2);
            self.rect(
                0.,
                (start + y) as f32,
                W as f32,
                1.,
                mix(colors[i], colors[i + 1], f - i as f32),
                alpha,
            );
        }
    }

    fn radial(&mut self, x: f32, y: f32, inner: f32, outer: f32, c: Color, alpha: f32, middle: f32) {
        if alpha <= 0.001 {
            return;
        }
        let minx = (x - outer).floor().max(0.) as i32;
        let maxx = (x + outer).ceil().min(W as f32) as i32;
        let miny = (y - outer).floor().max(0.) as i32;
        let maxy = (y + outer).ceil().min(SHORE as f32) as i32;
        for yi in miny..maxy {
            for xi in minx..maxx {
                let d = ((xi as f32 + 0.5 - x).powi(2) + (yi as f32 + 0.5 - y).powi(2)).sqrt();
                let f = clamp((d - inner) / (outer - inner));
                let a = if f < 0.45 {
                    alpha * (1. - (1. - middle) * f / 0.45)
                } else {
                    alpha * middle * (1. - f) / 0.55
                };
                self.set(xi, yi, c, a);
            }
        }
    }

    fn overlay(&mut self, source: &Canvas) {
        for (i, p) in source.data.iter().enumerate() {
            if p[3] == 255 {
                self.data[i] = *p;
            } else if p[3] != 0 {
                self.set(
                    (i % W) as i32,
                    (i / W) as i32,
                    [p[0], p[1], p[2]],
                    p[3] as f32 / 255.,
                );
            }
        }
    }

    fn row(&mut self, source: &Canvas, sy: i32, dy: i32, start: i32, width: i32, shift: i32, alpha: f32) {
        if sy < 0 || sy >= H as i32 || dy < 0 || dy >= H as i32 {
            return;
        }
        for x in start..(start + width).min(W as i32) {
            let p = source.data[sy as usize * W + x as usize];
            let xx = x + shift;
            if p[3] != 0 && xx >= 0 && xx < W as i32 {
                if p[3] == 255 && alpha >= 0.999 {
                    self.data[dy as usize * W + xx as usize] = p;
                } else {
                    self.set(xx, dy, [p[0], p[1], p[2]], alpha * p[3] as f32 / 255.);
                }
            }
        }
    }

    fn reflect(&mut self, source: &Canvas, anchor: i32, t: f32, strength: f32, compress: f32) {
        for y in anchor..H as i32 {
            let d = (y - anchor) as f32;
            let sy = anchor - 1 - (d / compress).floor() as i32;
            if sy < 0 {
                break;
            }
            let shift = round(
                (d * 0.2 - t * 0.78).sin() * (0.32 + d * 0.021).min(2.1)
                    + (d * 0.093 - t * 0.49).sin() * 0.62,
            );
            self.row(source, sy, y, 0, W as i32, shift, strength);
        }
    }
}

pub(crate) struct World {
    masks: Vec<Vec<u8>>,
    layers: Vec<Canvas>,
    table: Vec<Color>,
    upper: Canvas,
    island: Canvas,
    frame: Canvas,
}

impl World {
    fn new() -> Self {
        let bytes = include_bytes!("../assets/eldervale-layers.rle");
        let mut masks = Vec::new();
        let mut mask = Vec::with_capacity(W * H);
        for r in bytes.chunks_exact(3) {
            let count = u16::from_le_bytes([r[0], r[1]]) as usize;
            mask.extend(std::iter::repeat_n(r[2], count));
            if mask.len() == W * H {
                masks.push(std::mem::replace(&mut mask, Vec::with_capacity(W * H)));
            }
        }
        assert_eq!(masks.len(), 6);
        Self {
            masks,
            layers: (0..6).map(|_| Canvas::new()).collect(),
            table: Vec::new(),
            upper: Canvas::new(),
            island: Canvas::new(),
            frame: Canvas::new(),
        }
    }

    fn lighting(&mut self, phase: f32) {
        let table: Vec<_> = WORLD.iter().map(|tr| sample(tr, phase)).collect();
        if table == self.table {
            return;
        }
        self.table = table;
        for (l, mask) in self.layers.iter_mut().zip(&self.masks) {
            for (i, &id) in mask.iter().enumerate() {
                l.data[i] = if id == 0 {
                    [0; 4]
                } else {
                    let c = self.table[id as usize - 1];
                    [c[0], c[1], c[2], 255]
                };
            }
        }
    }

    fn flags(&mut self, t: f32) {
        self.island.data.copy_from_slice(&self.layers[1].data);
        for (x, y, phase) in [(341., 73., 0.1), (398., 60., 1.5), (370., 35., 2.7)] {
            for i in 1_i32..11 {
                let u = (i - 1) as f32 / 9.;
                let shift = round(u * (0.95 * (t * 1.8 - u * 4. + phase).sin() + 0.7 * wind(t))) as f32;
                let notch = if i >= 8 { (3 - (11 - i)).max(0) } else { 0 };
                self.island.rect(
                    x + i as f32,
                    y + shift,
                    1.,
                    if notch != 0 { 2. } else { 4. },
                    self.table[FLAG],
                    1.,
                );
                if notch != 0 {
                    self.island
                        .rect(x + i as f32, y + shift + 3., 1., 1., self.table[FLAG], 1.);
                }
                if (2..=5).contains(&i) {
                    self.island
                        .rect(x + i as f32, y + shift + 1., 1., 1., self.table[GOLD], 1.);
                }
            }
        }
    }

    fn sky(&mut self, t: f32, phase: f32) {
        let g = &mut self.upper;
        g.clear();
        let cols: Vec<_> = SKY.iter().map(|track| sample(track, phase)).collect();
        g.bands(&cols, 0, SHORE + 1, 1.);
        let orbit = |moon: bool| {
            let a = phase * std::f32::consts::TAU + if moon { 0. } else { -std::f32::consts::PI };
            (263. + 195. * a.sin(), 130. - 106. * a.cos(), a.cos())
        };
        let (sunx, _, _) = orbit(false);
        let twilight = curve(&[0., 0.09, 0.4, 0.1, 0., 0.09, 0.43, 0.13], phase);
        g.radial(sunx, 128., 6., 185., sample(&GLOW, phase), twilight, 0.4);
        let star = curve(&[0.8, 0.59, 0.045, 0., 0., 0., 0.035, 0.62], phase);
        for &(x, y, c) in STARS {
            g.set(
                x,
                y,
                c,
                star * (0.85 + 0.15 * (t * (0.6 + (x % 5) as f32 * 0.1) + y as f32 * 0.29).sin()),
            );
        }
        for (x, y) in [(48., 24.), (124., 39.), (191., 16.), (274., 31.), (436., 19.)] {
            let a = star * (0.83 + 0.17 * (t * 0.83 + x * 0.31).sin());
            g.rect(x - 1., y, 3., 1., [249, 231, 205], a);
            g.rect(x, y - 1., 1., 3., [249, 231, 205], a);
            g.rect(x, y, 1., 1., [255, 247, 226], a);
        }
        for moon in [true, false] {
            let (x, y, alt) = orbit(moon);
            let (x, y) = (round(x), round(y));
            if y - 54 >= SHORE {
                continue;
            }
            let a = clamp((alt - 0.06) / 0.6);
            let warmth = 1. - a * a * (3. - 2. * a);
            let core = if moon {
                [249, 231, 203]
            } else {
                mix([255, 240, 176], [255, 186, 128], warmth)
            };
            let shell = if moon {
                [231, 201, 160]
            } else {
                mix([255, 220, 145], [233, 146, 105], warmth)
            };
            g.radial(
                x as f32,
                y as f32,
                14.,
                54.,
                core,
                if moon { 0.16 } else { 0.26 },
                0.35,
            );
            g.disk(x, y, 18, shell);
            g.disk(x - 1, y - 1, 16, core);
            if moon {
                let offset = (x as f32, y as f32);
                g.poly(
                    &[(-10., -8.), (-5., -10.), (-2., -7.), (-4., -4.), (-9., -4.)],
                    offset,
                    1.,
                    [213, 180, 178],
                );
                g.poly(
                    &[(6., 1.), (10., 0.), (12., 4.), (8., 7.), (5., 5.)],
                    offset,
                    1.,
                    [225, 195, 188],
                );
                g.poly(
                    &[(-5., 8.), (-1., 6.), (3., 9.), (1., 12.), (-3., 12.)],
                    offset,
                    1.,
                    [223, 191, 183],
                );
            } else {
                g.rect(x as f32 - 9., y as f32 - 11., 10., 2., [255, 247, 201], 1.);
                g.rect(x as f32 - 13., y as f32 - 7., 3., 6., [255, 245, 192], 1.);
            }
        }
        let cloud: Vec<_> = CLOUD.iter().map(|tr| sample(tr, phase)).collect();
        for (i, xx, y, s, v) in [
            (0, 26., 35., 0.75, 5.1),
            (1, 183., 23., 0.9, 6.2),
            (2, 330., 46., 0.9, 4.6),
            (1, 64., 69., 0.72, 5.5),
            (0, 223., 73., 1.05, 6.8),
            (2, 431., 84., 0.76, 5.8),
        ] {
            let margin = (100.0_f32 * s).ceil() + 8.;
            let x = ((xx + margin + t * v).rem_euclid(W as f32 + margin + 8.) - margin).floor();
            g.poly(CLOUD_SHAPES[i], (x, y + 2.), s, cloud[2]);
            g.poly(CLOUD_SHAPES[i], (x, y), s, cloud[0]);
            g.poly(
                &[
                    (12., 10.),
                    (23., 8.),
                    (28., 5.),
                    (36., 5.),
                    (41., 2.),
                    (48., 2.),
                    (52., 5.),
                    (44., 5.),
                    (39., 8.),
                    (30., 7.),
                    (25., 10.),
                ],
                (x, y),
                s,
                cloud[1],
            );
            g.rect(x + 17. * s, y + 11. * s, 24. * s, 1., cloud[1], 1.);
        }
        g.data[SHORE as usize * W..].fill([0; 4]);
    }

    pub(crate) fn render_pixels(&mut self, t: f32) -> RgbaImage {
        let phase = t.rem_euclid(80.) / 80.;
        self.lighting(phase);
        self.flags(t);
        self.sky(t, phase);
        self.upper.overlay(&self.layers[0]);
        self.frame.clear();
        self.frame.overlay(&self.upper);

        let water: Vec<_> = WATER.iter().map(|tr| sample(tr, phase)).collect();
        self.frame.bands(&water, SHORE, H as i32 - SHORE, 1.);
        self.frame.reflect(&self.upper, SHORE, t, 0.59, 1.02);
        self.frame.reflect(&self.island, ISLAND, t, 0.86, 0.54);
        self.frame.reflect(&self.layers[2], 212, t, 0.65, 1.);
        self.frame.bands(&water, SHORE, H as i32 - SHORE, 0.18);

        let wave = sample(&WAVE, phase);
        let (mut y, mut i) = (SHORE + 3, 0);
        while y < H as i32 {
            let depth = (y - SHORE) as f32 / (H as i32 - SHORE) as f32;
            let spacing = round(35. + depth * 47.);
            let count = ((W as f32 + 80.) / spacing as f32).ceil() as i32 + 1;
            let period = count * spacing;
            for j in 0..count {
                let a = (0.08 + depth * 0.09)
                    * (0.72 + 0.28 * (t * 0.8 + j as f32 * 1.9 + i as f32 * 0.71).sin());
                let x = ((j * spacing + y * 19) as f32 + t * (1.1 + depth * 1.4))
                    .rem_euclid(period as f32)
                    - 40.;
                let len = round((5. + depth * 20.) * [0.65, 1., 0.48, 1.3][((i + j) % 4) as usize])
                    as f32;
                self.frame.rect(x, y as f32, len, 1., wave, a);
                if (i + j) % 5 == 0 {
                    self.frame.rect(x + len + 5., y as f32, 3., 1., wave, a);
                }
            }
            y += 3 + (y - SHORE) / 33;
            i += 1;
        }

        self.frame.overlay(&self.island);
        self.frame.overlay(&self.layers[2]);
        self.frame.overlay(&self.layers[3]);
        for (x, width, phase) in [(0, 120, 0.2), (360, 120, 2.1)] {
            for y in 120..242 {
                let shift = round(
                    (1.02 * (t * 0.86 + phase + (y - 135) as f32 * 0.034).sin() + 0.55 * wind(t))
                        * clamp((219 - y) as f32 / 70.),
                );
                self.frame.row(&self.layers[4], y, y, x, width, shift, 1.);
            }
        }
        self.frame.overlay(&self.layers[5]);

        // Escalado nearest-neighbour 2x (BGRA para GPUI).
        let mut out = RgbaImage::new((W * 2) as u32, (H * 2) as u32);
        for (y, row) in self.frame.data.chunks_exact(W).enumerate() {
            for (x, p) in row.iter().enumerate() {
                let c = Rgba([p[2], p[1], p[0], 255]);
                let x = (x * 2) as u32;
                let y = (y * 2) as u32;
                out.put_pixel(x, y, c);
                out.put_pixel(x + 1, y, c);
                out.put_pixel(x, y + 1, c);
                out.put_pixel(x + 1, y + 1, c);
            }
        }
        out
    }
}

fn texture(out: RgbaImage) -> Arc<RenderImage> {
    let frames: smallvec::SmallVec<[Frame; 1]> = smallvec::smallvec![Frame::new(out)];
    Arc::new(RenderImage::new(frames))
}

pub struct Scene {
    world: Option<World>,
    pub image: Arc<RenderImage>,
    start: std::time::Instant,
}

impl Scene {
    pub fn new(initial_time_secs: f32) -> Self {
        let mut world = World::new();
        let image = texture(world.render_pixels(initial_time_secs));
        Self {
            world: Some(world),
            image,
            start: std::time::Instant::now(),
        }
    }

    pub(crate) fn render_next(&mut self, offset_secs: f32) {
        if let Some(mut world) = self.world.take() {
            let t = offset_secs + self.start.elapsed().as_secs_f32();
            let pixels = world.render_pixels(t);
            self.image = texture(pixels);
            self.world = Some(world);
        }
    }
}

/// Genera una imagen RGBA del frame de Eldervale (útil para previsualización offline).
#[allow(dead_code)]
pub fn render_preview_rgba(t: f32) -> RgbaImage {
    let mut world = World::new();
    let mut out = world.render_pixels(t);
    for p in out.pixels_mut() {
        p.0.swap(0, 2); // BGRA -> RGBA
    }
    out
}
