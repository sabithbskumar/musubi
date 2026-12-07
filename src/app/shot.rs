//! Headless screenshots for tests: rasterizes egui's triangles (with their textures) on the CPU,
//! so a UI state can be looked at without a window or a GPU. Blending is done in gamma space,
//! so colors are close to, not exactly, what the GPU draws.

use super::*;
use egui::epaint::{ImageData, Primitive};

/// The textures egui has uploaded so far, kept up to date from each frame's deltas.
#[derive(Default)]
pub(super) struct Textures(HashMap<egui::TextureId, egui::ColorImage>);

impl Textures {
    pub(super) fn update(&mut self, delta: &egui::TexturesDelta) {
        for (id, deltas) in &delta.set {
            for d in deltas {
                let ImageData::Color(img) = &d.image;
                match d.pos {
                    None => {
                        self.0.insert(*id, (**img).clone());
                    }
                    Some([x0, y0]) => {
                        let Some(dst) = self.0.get_mut(id) else { continue };
                        let (dw, [w, h]) = (dst.width(), img.resolution());
                        let dst = dst.pixels_mut();
                        for y in 0..h {
                            for x in 0..w {
                                dst[(y0 + y) * dw + x0 + x] = img.pixels()[y * w + x];
                            }
                        }
                    }
                }
            }
        }
        for id in &delta.free {
            self.0.remove(id);
        }
    }

    fn sample(&self, id: egui::TextureId, uv: egui::Pos2) -> [f32; 4] {
        let Some(img) = self.0.get(&id) else { return [1.0; 4] };
        let [w, h] = img.resolution();
        // Bilinear, as the GPU samples the font atlas.
        let (fx, fy) = (uv.x * w as f32 - 0.5, uv.y * h as f32 - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let px = |x: f32, y: f32| {
            let (x, y) = ((x as isize).clamp(0, w as isize - 1) as usize, (y as isize).clamp(0, h as isize - 1) as usize);
            img.pixels()[y * w + x].to_array().map(|c| c as f32 / 255.0)
        };
        let (a, b, c, d) = (px(x0, y0), px(x0 + 1.0, y0), px(x0, y0 + 1.0), px(x0 + 1.0, y0 + 1.0));
        std::array::from_fn(|i| (a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty) + (c[i] * (1.0 - tx) + d[i] * tx) * ty)
    }
}

/// Draws one frame's output into an RGBA image of the screen at `ppp` pixels per point.
pub(super) fn render(ctx: &egui::Context, out: egui::FullOutput, tex: &mut Textures, size: egui::Vec2, ppp: f32) -> image::RgbaImage {
    tex.update(&out.textures_delta);
    let mut out = out;
    out.textures_delta.clear();
    let (w, h) = ((size.x * ppp) as usize, (size.y * ppp) as usize);
    let mut buf = vec![[0.0f32; 3]; w * h];
    for prim in ctx.tessellate(out.shapes, ppp) {
        let Primitive::Mesh(m) = prim.primitive else { continue };
        let clip = prim.clip_rect;
        let (cx0, cy0) = ((clip.min.x * ppp).max(0.0) as usize, (clip.min.y * ppp).max(0.0) as usize);
        let (cx1, cy1) = (((clip.max.x * ppp).ceil() as usize).min(w), ((clip.max.y * ppp).ceil() as usize).min(h));
        for tri in m.indices.chunks(3) {
            let v = [m.vertices[tri[0] as usize], m.vertices[tri[1] as usize], m.vertices[tri[2] as usize]];
            let p = v.map(|v| v.pos * ppp);
            let d = (p[1].y - p[2].y) * (p[0].x - p[2].x) + (p[2].x - p[1].x) * (p[0].y - p[2].y);
            if d.abs() < 1e-9 {
                continue;
            }
            let x0 = (p.iter().map(|p| p.x).fold(f32::MAX, f32::min).floor().max(0.0) as usize).max(cx0);
            let x1 = (p.iter().map(|p| p.x).fold(f32::MIN, f32::max).ceil() as usize).min(cx1);
            let y0 = (p.iter().map(|p| p.y).fold(f32::MAX, f32::min).floor().max(0.0) as usize).max(cy0);
            let y1 = (p.iter().map(|p| p.y).fold(f32::MIN, f32::max).ceil() as usize).min(cy1);
            for y in y0..y1 {
                for x in x0..x1 {
                    let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let l0 = ((p[1].y - p[2].y) * (sx - p[2].x) + (p[2].x - p[1].x) * (sy - p[2].y)) / d;
                    let l1 = ((p[2].y - p[0].y) * (sx - p[2].x) + (p[0].x - p[2].x) * (sy - p[2].y)) / d;
                    let l2 = 1.0 - l0 - l1;
                    if l0 < -1e-5 || l1 < -1e-5 || l2 < -1e-5 {
                        continue;
                    }
                    let col: [f32; 4] = std::array::from_fn(|i| {
                        (v[0].color.to_array()[i] as f32 * l0 + v[1].color.to_array()[i] as f32 * l1 + v[2].color.to_array()[i] as f32 * l2) / 255.0
                    });
                    let uv = egui::pos2(v[0].uv.x * l0 + v[1].uv.x * l1 + v[2].uv.x * l2, v[0].uv.y * l0 + v[1].uv.y * l1 + v[2].uv.y * l2);
                    let t = tex.sample(m.texture_id, uv);
                    let src: [f32; 4] = std::array::from_fn(|i| col[i] * t[i]);
                    let dst = &mut buf[y * w + x];
                    for i in 0..3 {
                        dst[i] = src[i] + dst[i] * (1.0 - src[3]);
                    }
                }
            }
        }
    }
    image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
        let c = buf[y as usize * w + x as usize];
        image::Rgba([(c[0].clamp(0.0, 1.0) * 255.0) as u8, (c[1].clamp(0.0, 1.0) * 255.0) as u8, (c[2].clamp(0.0, 1.0) * 255.0) as u8, 255])
    })
}
