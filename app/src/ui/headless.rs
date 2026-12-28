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

/// Suggerimenti ("cerca nome, P.IVA...", nel colore `weak`) e date che non stanno nel loro campo:
/// si leggerebbero a metà. Un testo scritto da chi usa il programma invece può scorrere.
pub fn cut_in_their_field(shapes: &[egui::epaint::ClippedShape], weak: egui::Color32) -> Vec<String> {
    fn date(s: &str) -> bool {
        s.len() == 10 && s.char_indices().all(|(i, c)| if i == 2 || i == 5 { c == '/' } else { c.is_ascii_digit() })
    }
    fn frames(s: &Shape, out: &mut Vec<Rect>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|x| frames(x, out)),
            Shape::Rect(r) if r.corner_radius.ne > 0 && r.rect.height() < 34.0 => out.push(r.rect),
            _ => {}
        }
    }
    let mut boxes = Vec::new();
    shapes.iter().for_each(|c| frames(&c.shape, &mut boxes));
    // il testo di un campo si ritaglia al riquadro del campo, meno i margini
    let in_a_field = |clip: Rect| clip.height() < 30.0 && boxes.iter().any(|r| r.contains_rect(clip) && r.width() - clip.width() < 14.0 && r.height() - clip.height() < 10.0);
    // una colonna che esce a destra di un elenco che scorre di lato non è un campo stretto
    let at_the_edge = |clip: Rect| shapes.iter().any(|o| (o.clip_rect.max.x - clip.max.x).abs() < 0.5 && o.clip_rect.height() > 100.0 && o.clip_rect.width() > clip.width() * 2.0);
    fn walk(s: &Shape, clip: Rect, (field, edge): (bool, bool), weak: egui::Color32, out: &mut Vec<String>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|x| walk(x, clip, (field, edge), weak, out)),
            Shape::Text(t) if t.fallback_color == weak || (!edge && date(t.galley.text())) || (field && t.galley.text().chars().count() <= 16) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                let in_view = r.max.y > clip.min.y && r.min.y < clip.max.y && r.min.x < clip.max.x;
                let text = t.galley.text().to_string();
                // (la freccia di una tendina non è un suggerimento)
                if in_view && r.max.x > clip.max.x + 1.0 && text.trim().chars().count() > 1 && !out.contains(&text) {
                    out.push(text);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for c in shapes.iter().filter(|c| c.clip_rect.width() > 0.0) {
        walk(&c.shape, c.clip_rect, (in_a_field(c.clip_rect), at_the_edge(c.clip_rect)), weak, &mut out);
    }
    out
}

/// Testi strizzati in una colonna troppo stretta: vanno a capo ogni parola, o ogni lettera, e
/// occupano una striscia alta che non si legge.
pub fn squeezed(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<String>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|x| walk(x, clip, out)),
            Shape::Text(t) => {
                let g = &t.galley;
                let text = g.text();
                let rows = g.rows.len();
                let long = text.chars().filter(|c| !c.is_whitespace()).count();
                let r = g.rect.translate(t.pos.to_vec2());
                let in_view = r.max.y > clip.min.y && r.min.y < clip.max.y;
                // (un testo scritto già su più righe può averne di corte)
                if in_view && rows >= 3 && !text.contains('\n') && long <= rows * 7 && !out.iter().any(|o| o == text) {
                    out.push(text.to_string());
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

/// Scritte che non stanno alla stessa altezza del campo o del pulsante che hanno accanto nella
/// riga: (scritta, di quanti punti è più in basso, riquadro accanto). Si guardano solo le cose
/// disegnate una dopo l'altra: quelle di una finestra e della schermata sotto non c'entrano.
pub fn crooked(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, f32, Rect)> {
    /// Riga di testo: scritta, posto dei caratteri, altezza della riga.
    type Line = (String, Rect, Rect);
    fn walk(s: &Shape, clip: Rect, order: &mut usize, lines: &mut Vec<(usize, Line)>, boxes: &mut Vec<(usize, Rect)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|x| walk(x, clip, order, lines, boxes)),
            Shape::Text(t) => {
                *order += 1;
                for row in t.galley.rows.iter().filter(|r| !r.glyphs.is_empty()) {
                    let ink = row.visuals.mesh_bounds.translate(t.pos.to_vec2());
                    if clip.contains_rect(ink) && !t.galley.text().trim().is_empty() {
                        lines.push((*order, (t.galley.text().to_string(), ink, row.rect.translate(t.pos.to_vec2()))));
                    }
                }
            }
            Shape::Rect(r) if r.corner_radius.ne > 0 && r.stroke.width > 0.0 && (17.0..44.0).contains(&r.rect.height()) && r.rect.width() > 17.0 && clip.contains_rect(r.rect) => {
                *order += 1;
                boxes.push((*order, r.rect));
            }
            _ => {}
        }
    }
    let (mut order, mut lines, mut boxes) = (0, Vec::new(), Vec::new());
    for c in shapes.iter().filter(|c| c.clip_rect.width() > 0.0) {
        walk(&c.shape, c.clip_rect, &mut order, &mut lines, &mut boxes);
    }
    let mut out = Vec::new();
    for (i, (text, ink, row)) in &lines {
        // le scritte dentro un riquadro sono la sua, e quelle una sopra l'altra un blocco solo
        if boxes.iter().any(|(_, b)| b.expand(0.5).contains_rect(*ink)) {
            continue;
        }
        let stacked = lines.iter().any(|(j, (_, o, r))| (j, o) != (i, ink) && o.min.x < ink.max.x && o.max.x > ink.min.x && r.min.y < row.max.y + 7.0 && r.max.y > row.min.y - 7.0);
        if stacked {
            continue;
        }
        let near = boxes
            .iter()
            .filter(|(j, b)| i.abs_diff(*j) <= 6 && b.min.y < ink.max.y && b.max.y > ink.min.y)
            .map(|(_, b)| (if b.min.x >= ink.max.x { b.min.x - ink.max.x } else { ink.min.x - b.max.x }, *b))
            .filter(|(gap, _)| *gap >= 0.0)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, b)) = near {
            let off = row.center().y - b.center().y;
            if off.abs() > 1.4 {
                out.push((text.clone(), off, b));
            }
        }
    }
    out
}

/// Pulsanti e campi (riquadri con gli angoli arrotondati) con il bordo destro tagliato dal
/// riquadro che li contiene: basta mezzo punto perché il bordo, sottile, non si veda più.
pub fn boxes_cut_on_the_right(shapes: &[egui::epaint::ClippedShape]) -> Vec<Rect> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<Rect>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|x| walk(x, clip, out)),
            Shape::Rect(r) if r.corner_radius.ne > 0 && (r.fill.a() > 0 || r.stroke.width > 0.0) => {
                let in_view = r.rect.max.y > clip.min.y && r.rect.min.y < clip.max.y && r.rect.min.x < clip.max.x;
                if in_view && r.rect.max.x > clip.max.x + 0.2 && r.rect.width() > 20.0 && r.rect.height() > 14.0 {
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
    painted(shapes, tolerance).1
}

/// Le scritte che si vedono davvero: quelle nascoste da una finestra o da un menu no.
pub fn uncovered(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect)> {
    painted(shapes, 1.5).0
}

type Painted = (Vec<(String, Rect)>, Vec<(String, String)>);

fn painted(shapes: &[egui::epaint::ClippedShape], tolerance: f32) -> Painted {
    fn walk(s: &Shape, clip: Rect, active: &mut Vec<(String, Rect)>, out: &mut Vec<(String, String)>, tolerance: f32) {
        match s {
            Shape::Vec(v) => {
                let mut shadow = false;
                for x in v {
                    if let (true, Shape::Rect(r)) = (shadow, x) {
                        // il riquadro disegnato sulla sua ombra è un menu o una finestra: copre
                        // quello che c'è sotto anche se è piccolo (un menu con una voce sola)
                        let cover = r.rect.intersect(clip);
                        active.retain(|(_, t)| r.fill.a() < 255 || !t.intersects(cover));
                    }
                    shadow = matches!(x, Shape::Rect(r) if r.blur_width > 0.0);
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
    (active, out)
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
    pub clock: f64,
    /// Tasti tenuti premuti (Ctrl, Maiusc) durante i fotogrammi.
    pub held: egui::Modifiers,
    /// Dimensione della finestra.
    pub size: egui::Vec2,
    /// Pixel per punto (1,5 = lo zoom di Windows al 150%).
    pub scale: f32,
    camera: super::picture::Camera,
}

impl Headless {
    pub fn new() -> Self {
        let ctx = egui::Context::default();
        super::theme::install(&ctx);
        Headless { ctx, shapes: Vec::new(), clock: 0.0, held: Default::default(), size: egui::vec2(1280.0, 800.0), scale: 1.0, camera: Default::default() }
    }

    pub fn frame(&mut self, events: Vec<egui::Event>, draw: &mut dyn FnMut(&egui::Context)) {
        let shapes = self.run(events, draw);
        self.shapes = shapes.into_iter().map(|c| c.shape).collect();
    }

    fn run(&mut self, events: Vec<egui::Event>, draw: &mut dyn FnMut(&egui::Context)) -> Vec<egui::epaint::ClippedShape> {
        self.clock += 0.5;
        let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), self.size)), time: Some(self.clock), events, modifiers: self.held, ..Default::default() };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.scale);
        let out = self.ctx.run(raw, |ctx| draw(ctx));
        self.camera.learn(out.textures_delta);
        out.shapes
    }

    /// Fotografia di quello che si vedrebbe nella finestra (dopo qualche fotogramma).
    pub fn photo(&mut self, draw: &mut dyn FnMut(&egui::Context)) -> super::picture::Picture {
        for _ in 0..8 {
            self.frame(vec![], draw);
        }
        let shapes = self.run(vec![], draw);
        self.camera.shoot(&self.ctx, shapes, self.size, self.scale)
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
        self.click_at(p, draw);
    }

    /// Dov'è una scritta: basta una parte; con «=» davanti è esatta ed è quella disegnata per
    /// ultima (la finestra che sta sopra).
    pub fn find(&self, text: &str) -> Option<egui::Pos2> {
        match text.strip_prefix('=') {
            Some(exact) => self.on_top(exact),
            None => find_text(&self.shapes, text),
        }
    }

    fn on_top(&self, text: &str) -> Option<egui::Pos2> {
        let mut all = Vec::new();
        texts(&self.shapes, Rect::EVERYTHING, &mut all);
        all.iter().rev().find(|(t, _)| t.trim() == text).map(|(_, r)| r.center())
    }

    /// Clic sull'ultima scritta uguale a `text`: quella della finestra che sta sopra, quando la
    /// schermata sotto ha un pulsante con lo stesso nome.
    pub fn click_on_top(&mut self, text: &str, draw: &mut dyn FnMut(&egui::Context)) {
        self.settle(draw);
        let p = self.on_top(text).unwrap_or_else(|| panic!("manca {}", text));
        self.click_at(p, draw);
    }

    pub fn click_at(&mut self, p: egui::Pos2, draw: &mut dyn FnMut(&egui::Context)) {
        let held = self.held;
        let btn = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: held };
        self.frame(vec![egui::Event::PointerMoved(p)], draw);
        // (il suggerimento che compare qui viene misurato in un posto provvisorio: per un solo
        // fotogramma, invisibile, può coprire quello su cui si sta per fare clic)
        self.frame(vec![], draw);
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

    /// Un tasto premuto e rilasciato.
    pub fn key(&mut self, k: egui::Key, draw: &mut dyn FnMut(&egui::Context)) {
        let e = |pressed| egui::Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        self.frame(vec![e(true), e(false)], draw);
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
