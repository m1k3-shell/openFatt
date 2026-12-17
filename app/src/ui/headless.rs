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

/// Scritte tagliate a sinistra: cominciano prima del riquadro che le contiene. Si confronta la
/// scritta intera con il suo ritaglio, perché la parte visibile da sola sembra a posto.
pub fn cut_on_the_left(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in shapes {
        let mut all = Vec::new();
        texts(std::slice::from_ref(&c.shape), Rect::EVERYTHING, &mut all);
        for (s, r) in all {
            let in_view = r.max.y > c.clip_rect.min.y && r.min.y < c.clip_rect.max.y && c.clip_rect.width() > 0.0;
            if in_view && r.min.x < c.clip_rect.min.x - 1.0 && !s.trim().is_empty() && !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// Pulsanti e campi (riquadri con gli angoli arrotondati) con il bordo destro tagliato dal
/// riquadro che li contiene.
pub fn boxes_cut_on_the_right(shapes: &[egui::epaint::ClippedShape]) -> Vec<Rect> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<Rect>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|x| walk(x, clip, out)),
            Shape::Rect(r) if r.corner_radius.ne > 0 && (r.fill.a() > 0 || r.stroke.width > 0.0) => {
                let in_view = r.rect.max.y > clip.min.y && r.rect.min.y < clip.max.y && r.rect.min.x < clip.max.x;
                if in_view && r.rect.max.x > clip.max.x + 1.0 && r.rect.width() > 20.0 && r.rect.height() > 14.0 {
                    out.push(r.rect);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for c in shapes.iter().filter(|c| c.clip_rect.width() > 0.0) {
        walk(&c.shape, c.clip_rect, &mut out);
    }
    out
}

/// Scritte e posizioni di un fotogramma, per confrontarlo con il successivo.
pub fn places(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, i32, i32)> {
    let mut all = Vec::new();
    for c in shapes {
        texts(std::slice::from_ref(&c.shape), c.clip_rect, &mut all);
    }
    all.into_iter().map(|(s, r)| (s, r.min.x.round() as i32, r.min.y.round() as i32)).collect()
}

/// La prima scritta che fra i due fotogrammi ha cambiato posto di oltre 2 punti.
pub fn moved(before: &[(String, i32, i32)], after: &[(String, i32, i32)]) -> Option<String> {
    let far = |a: &(String, i32, i32), b: &(String, i32, i32)| (a.1 - b.1).abs() > 2 || (a.2 - b.2).abs() > 2;
    after.iter().find(|a| {
        let same: Vec<_> = before.iter().filter(|b| b.0 == a.0).collect();
        !same.is_empty() && same.iter().all(|b| far(a, b))
    }).map(|a| a.0.chars().take(50).collect())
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

/// Dove si trova una scritta (il centro), per cliccarla.
pub fn find_text(shapes: &[Shape], text: &str) -> Option<egui::Pos2> {
    shapes.iter().find_map(|s| match s {
        // il centro dei caratteri disegnati: nelle righe che vanno a capo il rettangolo del testo
        // comincia dall'inizio della riga
        Shape::Text(t) if t.galley.text().contains(text) => t.galley.rows.iter().find(|r| !r.glyphs.is_empty()).map(|r| t.pos + r.visuals.mesh_bounds.center().to_vec2()),
        Shape::Vec(v) => find_text(v, text),
        _ => None,
    })
}

/// Interfaccia senza finestra: si disegna, si legge cosa c'è e si clicca davvero.
pub struct Headless {
    pub ctx: egui::Context,
    pub shapes: Vec<Shape>,
    clock: f64,
}

impl Headless {
    pub fn new() -> Self {
        let ctx = egui::Context::default();
        super::theme::install(&ctx);
        Headless { ctx, shapes: Vec::new(), clock: 0.0 }
    }

    pub fn frame(&mut self, events: Vec<egui::Event>, draw: &mut dyn FnMut(&egui::Context)) {
        self.clock += 0.5;
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0))), time: Some(self.clock), events, ..Default::default() };
        let out = self.ctx.run(raw, |ctx| draw(ctx));
        self.shapes = out.shapes.into_iter().map(|c| c.shape).collect();
    }

    pub fn settle(&mut self, draw: &mut dyn FnMut(&egui::Context)) {
        // le finestre si ridimensionano e si ricentrano: si lasciano assestare
        for _ in 0..4 {
            self.frame(vec![], draw);
        }
    }

    pub fn click(&mut self, text: &str, draw: &mut dyn FnMut(&egui::Context)) {
        self.settle(draw);
        let p = find_text(&self.shapes, text).unwrap_or_else(|| panic!("manca {}", text));
        let btn = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        self.frame(vec![egui::Event::PointerMoved(p)], draw);
        self.frame(vec![btn(true)], draw);
        self.frame(vec![btn(false)], draw);
        self.settle(draw);
    }

    /// Lettura con la pistola: il lettore batte il codice e poi Invio, tutto di seguito.
    pub fn scan(&mut self, code: &str, draw: &mut dyn FnMut(&egui::Context)) {
        let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        self.frame(vec![egui::Event::Text(code.into()), key(true), key(false)], draw);
        self.settle(draw);
    }

    pub fn type_text(&mut self, text: &str, draw: &mut dyn FnMut(&egui::Context)) {
        self.frame(vec![egui::Event::Text(text.into())], draw);
        self.settle(draw);
    }

    pub fn shows(&self, text: &str) -> bool {
        find_text(&self.shapes, text).is_some()
    }
}
