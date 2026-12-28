//! Fotografie delle schermate senza aprire una finestra: i triangoli che egui prepara per la
//! scheda grafica si riempiono qui uno per uno. Servono a guardare con gli occhi ogni schermata
//! e ogni finestra a ogni dimensione: le prove misurano se un testo è tagliato, non se è bello.
//! Solo nelle prove; il tema scuro, che è un passaggio della scheda grafica, non si vede.

use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{self, epaint::Primitive, Color32, TextureId};

struct Texture {
    width: usize,
    height: usize,
    pixels: Vec<Color32>,
}

/// Lettere, icone e immagini viste finora (egui le consegna una volta sola).
#[derive(Default)]
pub struct Camera {
    pending: Vec<(TextureId, egui::epaint::ImageDelta)>,
    textures: HashMap<TextureId, Texture>,
}

pub struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 3]>,
}

impl Camera {
    /// Da chiamare a ogni fotogramma, anche senza fotografarlo.
    pub fn learn(&mut self, delta: egui::TexturesDelta) {
        self.pending.extend(delta.set);
    }

    fn develop(&mut self) {
        for (id, delta) in self.pending.drain(..) {
            let [w, h] = delta.image.size();
            let pixels: Vec<Color32> = match &delta.image {
                egui::ImageData::Color(c) => c.pixels.clone(),
                egui::ImageData::Font(f) => f.srgba_pixels(None).collect(),
            };
            match delta.pos {
                None => {
                    self.textures.insert(id, Texture { width: w, height: h, pixels });
                }
                Some([x, y]) => {
                    let Some(t) = self.textures.get_mut(&id) else { continue };
                    for row in 0..h {
                        let at = (y + row) * t.width + x;
                        t.pixels[at..at + w].copy_from_slice(&pixels[row * w..(row + 1) * w]);
                    }
                }
            }
        }
    }

    /// Il fotogramma `shapes` in una finestra di `size` punti, con `scale` pixel per punto.
    pub fn shoot(&mut self, ctx: &egui::Context, shapes: Vec<egui::epaint::ClippedShape>, size: egui::Vec2, scale: f32) -> Picture {
        self.develop();
        let (width, height) = ((size.x * scale).round() as usize, (size.y * scale).round() as usize);
        let mut picture = Picture { width, height, pixels: vec![[0.0; 3]; width * height] };
        for p in ctx.tessellate(shapes, scale) {
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            let Some(texture) = self.textures.get(&mesh.texture_id) else { continue };
            let edge = |v: f32, most: usize| (v * scale).round().clamp(0.0, most as f32) as usize;
            let clip = [edge(p.clip_rect.min.x, width), edge(p.clip_rect.min.y, height), edge(p.clip_rect.max.x, width), edge(p.clip_rect.max.y, height)];
            for t in mesh.indices.chunks_exact(3) {
                picture.fill([0, 1, 2].map(|i| mesh.vertices[t[i] as usize]), texture, clip, scale);
            }
        }
        picture
    }
}

impl Texture {
    /// Colore fra i quattro punti più vicini (la scheda grafica fa lo stesso).
    fn at(&self, u: f32, v: f32) -> [f32; 4] {
        let (x, y) = (u * self.width as f32 - 0.5, v * self.height as f32 - 0.5);
        let (left, top) = (x.floor(), y.floor());
        let (fx, fy) = (x - left, y - top);
        let texel = |dx: f32, dy: f32| {
            let c = |v: f32, most: usize| v.clamp(0.0, most as f32 - 1.0) as usize;
            self.pixels[c(top + dy, self.height) * self.width + c(left + dx, self.width)].to_array()
        };
        let mut out = [0.0; 4];
        for (dx, dy, share) in [(0.0, 0.0, (1.0 - fx) * (1.0 - fy)), (1.0, 0.0, fx * (1.0 - fy)), (0.0, 1.0, (1.0 - fx) * fy), (1.0, 1.0, fx * fy)] {
            if share > 0.0 {
                let t = texel(dx, dy);
                for i in 0..4 {
                    out[i] += t[i] as f32 / 255.0 * share;
                }
            }
        }
        out
    }
}

impl Picture {
    fn fill(&mut self, mut v: [egui::epaint::Vertex; 3], texture: &Texture, clip: [usize; 4], scale: f32) {
        let p = |v: &egui::epaint::Vertex| (v.pos.x * scale, v.pos.y * scale);
        let cross = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        let mut area = cross(p(&v[0]), p(&v[1]), p(&v[2]));
        if area == 0.0 || !area.is_finite() {
            return;
        }
        if area < 0.0 {
            v.swap(1, 2);
            area = -area;
        }
        let q = [p(&v[0]), p(&v[1]), p(&v[2])];
        let range = |a: f32, b: f32, c: f32, from: usize, to: usize| {
            let low = a.min(b).min(c).floor().max(from as f32) as usize;
            let high = (a.max(b).max(c).ceil().max(0.0) as usize).min(to);
            low..high.max(low)
        };
        // il punto di mezzo su un lato condiviso appartiene a un solo triangolo (in alto o a sinistra)
        let owns = |a: (f32, f32), b: (f32, f32)| (a.1 == b.1 && b.0 > a.0) || b.1 < a.1;
        let owned = [owns(q[1], q[2]), owns(q[2], q[0]), owns(q[0], q[1])];
        let color = v.map(|x| x.color.to_array().map(|c| c as f32 / 255.0));
        let flat = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
        let sample = texture.at(v[0].uv.x, v[0].uv.y);
        for y in range(q[0].1, q[1].1, q[2].1, clip[1], clip[3]) {
            for x in range(q[0].0, q[1].0, q[2].0, clip[0], clip[2]) {
                let at = (x as f32 + 0.5, y as f32 + 0.5);
                let w = [cross(q[1], q[2], at), cross(q[2], q[0], at), cross(q[0], q[1], at)];
                if (0..3).any(|i| w[i] < 0.0 || (w[i] == 0.0 && !owned[i])) {
                    continue;
                }
                let w = w.map(|x| x / area);
                let t = if flat {
                    sample
                } else {
                    texture.at(w[0] * v[0].uv.x + w[1] * v[1].uv.x + w[2] * v[2].uv.x, w[0] * v[0].uv.y + w[1] * v[1].uv.y + w[2] * v[2].uv.y)
                };
                let c = |i: usize| (w[0] * color[0][i] + w[1] * color[1][i] + w[2] * color[2][i]) * t[i];
                let under = 1.0 - c(3);
                let dot = &mut self.pixels[y * self.width + x];
                for (i, d) in dot.iter_mut().enumerate() {
                    *d = c(i) + *d * under;
                }
            }
        }
    }

    pub fn save(&self, path: &Path) {
        let bytes: Vec<u8> = self.pixels.iter().flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
        let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut png = png::Encoder::new(file, self.width as u32, self.height as u32);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        png.write_header().unwrap().write_image_data(&bytes).unwrap();
    }
}
