//! Prove dell'interfaccia senza finestra: si disegna una schermata a una certa larghezza e si
//! controlla dove sono finiti i testi (per esempio che non si sovrappongano). Solo nei test.

use eframe::egui::{self, epaint::Shape, Rect};

/// Testi disegnati: una voce per riga di testo, con l'area dei caratteri effettivamente
/// visibile (dentro il ritaglio). Il rettangolo complessivo di un testo andrebbe bene solo per
/// le righe singole: un testo che va a capo coprirebbe anche quello che sta in mezzo.
pub fn texts(shapes: &[Shape], clip: Rect, out: &mut Vec<(String, Rect)>) {
    for s in shapes {
        match s {
            Shape::Text(t) => {
                let text = t.galley.text().to_string();
                for row in t.galley.rows.iter().filter(|r| !r.glyphs.is_empty()) {
                    let r = row.visuals.mesh_bounds.translate(t.pos.to_vec2()).intersect(clip);
                    if r.width() > 0.0 && r.height() > 0.0 {
                        out.push((text.clone(), r));
                    }
                }
            }
            Shape::Vec(v) => texts(v, clip, out),
            _ => {}
        }
    }
}

/// Disegna `draw` in una finestra di `width` x `height` punti (alcuni fotogrammi, per lasciar
/// assestare le misure) e restituisce i testi dell'ultimo.
pub fn render(width: f32, height: f32, mut draw: impl FnMut(&egui::Context)) -> Vec<(String, Rect)> {
    let ctx = egui::Context::default();
    super::theme::install(&ctx);
    let mut shown = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, height))), ..Default::default() };
        let out = ctx.run(raw, |ctx| draw(ctx));
        shown.clear();
        for c in out.shapes {
            texts(std::slice::from_ref(&c.shape), c.clip_rect, &mut shown);
        }
    }
    shown
}

/// Coppie di testi diversi che si coprono (oltre `tolerance` punti in entrambe le
/// direzioni), fra quelli che iniziano sopra `y_max`.
pub fn overlaps(shown: &[(String, Rect)], y_max: f32, tolerance: f32) -> Vec<(String, String)> {
    let list: Vec<&(String, Rect)> = shown.iter().filter(|(s, r)| !s.trim().is_empty() && r.min.y < y_max && r.width() > 0.5).collect();
    let mut out = Vec::new();
    for (i, a) in list.iter().enumerate() {
        for b in &list[i + 1..] {
            if a.0 == b.0 {
                continue;
            }
            let x = a.1.intersect(b.1);
            if x.width() > tolerance && x.height() > tolerance && !out.contains(&(a.0.clone(), b.0.clone())) {
                out.push((a.0.clone(), b.0.clone()));
            }
        }
    }
    out
}

/// Testi che escono dal bordo destro della finestra.
pub fn beyond(shown: &[(String, Rect)], width: f32) -> Vec<String> {
    shown.iter().filter(|(s, r)| !s.trim().is_empty() && r.max.x > width + 0.5).map(|(s, _)| s.clone()).collect()
}

/// Scritte che si coprono, seguendo l'ordine di disegno: uno sfondo pieno e grande disegnato
/// dopo (una finestra, un menu, un riquadro sopra la schermata) nasconde le scritte che stanno
/// sotto, che quindi non contano più come sovrapposte a quelle della finestra.
pub fn overlaps_in_paint_order(shapes: &[egui::epaint::ClippedShape], tolerance: f32) -> Vec<(String, String)> {
    fn walk(s: &Shape, clip: Rect, active: &mut Vec<(String, Rect)>, out: &mut Vec<(String, String)>, tolerance: f32) {
        match s {
            Shape::Vec(v) => {
                for x in v {
                    walk(x, clip, active, out, tolerance);
                }
            }
            Shape::Rect(r) if r.fill.a() == 255 && r.rect.height() > 60.0 && r.rect.width() > 120.0 => {
                let cover = r.rect.intersect(clip);
                active.retain(|(_, t)| !t.intersects(cover));
            }
            Shape::Text(_) => {
                let mut mine = Vec::new();
                texts(std::slice::from_ref(s), clip, &mut mine);
                for (text, rect) in mine {
                    if text.trim().is_empty() {
                        continue;
                    }
                    for (other, orect) in active.iter() {
                        if *other == text {
                            continue;
                        }
                        let x = rect.intersect(*orect);
                        if x.width() > tolerance && x.height() > tolerance && !out.contains(&(other.clone(), text.clone())) {
                            out.push((other.clone(), text.clone()));
                        }
                    }
                    active.push((text, rect));
                }
            }
            _ => {}
        }
    }
    let mut active = Vec::new();
    let mut out = Vec::new();
    for c in shapes {
        walk(&c.shape, c.clip_rect, &mut active, &mut out, tolerance);
    }
    out
}
