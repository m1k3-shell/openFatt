//! Note fissate: l'avviso che compare aprendo un cliente, fornitore, articolo o
//! documento, e la finestra per scriverle.

use eframe::egui::{self, Color32, RichText, Stroke, Vec2};
use openfatt_store::{PinnedNote, Store};

use super::theme::{self, icon};
use super::Msgs;

/// Colori del foglietto giallo, uguali in tutto il programma.
pub const PAPER: Color32 = Color32::from_rgb(0xff, 0xf3, 0xb0);
pub const PAPER_EDGE: Color32 = Color32::from_rgb(0xe2, 0xb0, 0x1e);
pub const PAPER_INK: Color32 = Color32::from_rgb(0x3a, 0x2c, 0x00);
const SEEN_FILL: Color32 = Color32::from_rgb(0xf3, 0xf4, 0xf6);

/// Una cosa appena aperta di cui mostrare le note fissate.
#[derive(Debug, Clone, PartialEq)]
pub struct PinRequest {
    pub entity: &'static str,
    pub id: i64,
    pub title: String,
}

/// "2026-12-01 15:04:05" → "01/12/2026 15:04".
fn when(ts: &str) -> String {
    match chrono::NaiveDateTime::parse_from_str(ts, "%Y-%m-%d %H:%M:%S") {
        Ok(t) => t.format("%d/%m/%Y %H:%M").to_string(),
        Err(_) => ts.to_string(),
    }
}

fn written(n: &PinnedNote) -> String {
    let by = if n.created_by.is_empty() { String::new() } else { format!(" da {}", n.created_by) };
    format!("Fissata{} il {}", by, when(&n.created_at))
}

fn seen(n: &PinnedNote) -> String {
    let by = if n.seen_by.is_empty() { String::new() } else { format!(" da {}", n.seen_by) };
    format!("Visionata{} il {}", by, when(&n.seen_at))
}

/// Avvisi in coda: uno alla volta, al centro dello schermo, sopra a tutto.
#[derive(Default)]
pub struct Alerts {
    queue: Vec<PinRequest>,
    current: Option<(PinRequest, Vec<PinnedNote>)>,
}

impl Alerts {
    /// Accoda le cose appena aperte (una sola volta ciascuna).
    pub fn push(&mut self, reqs: Vec<PinRequest>) {
        for r in reqs {
            let same = |x: &PinRequest| x.entity == r.entity && x.id == r.id;
            if self.queue.iter().any(same) || self.current.as_ref().is_some_and(|(c, _)| same(c)) {
                continue;
            }
            self.queue.push(r);
        }
    }

    pub fn clear(&mut self) {
        self.queue.clear();
        self.current = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, store: &Store, msgs: &mut Msgs) {
        while self.current.is_none() && !self.queue.is_empty() {
            let r = self.queue.remove(0);
            match store.active_pinned_notes(r.entity, r.id) {
                Ok(notes) if !notes.is_empty() => self.current = Some((r, notes)),
                Ok(_) => {}
                Err(e) => msgs.err(e.to_string()),
            }
        }
        let Some((req, notes)) = &mut self.current else { return };

        // fondo scurito: finché non si risponde, il resto della finestra non riceve clic
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("pin_alert_backdrop")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(110));
            ui.allocate_rect(screen, egui::Sense::click());
        });

        let mut done: Vec<(i64, bool)> = Vec::new();
        let frame = egui::Frame::window(&ctx.style()).fill(PAPER).stroke(Stroke::new(2.0_f32, PAPER_EDGE)).inner_margin(egui::Margin::same(18));
        crate::ui::theme::window("Nota fissata")
            .id(egui::Id::new("pin_alert"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(frame)
            .show(ctx, |ui| {
                // testi non selezionabili: il clic va sempre ai pulsanti
                ui.style_mut().interaction.selectable_labels = false;
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::PUSH_PIN).size(26.0).color(Color32::from_rgb(0xc2, 0x41, 0x0c)));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(if notes.len() > 1 { format!("{} note fissate", notes.len()) } else { "Nota fissata".to_string() }).size(20.0).strong().color(PAPER_INK));
                        ui.label(RichText::new(&req.title).size(14.0).color(PAPER_INK));
                    });
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical().drag_to_scroll(false).max_height((ctx.screen_rect().height() - 220.0).max(200.0)).show(ui, |ui| {
                    for (i, n) in notes.iter().enumerate() {
                        if i > 0 {
                            ui.add_space(4.0);
                            ui.separator();
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(&n.text).size(18.0).color(PAPER_INK));
                        ui.label(RichText::new(written(n)).size(12.0).color(Color32::from_rgb(0x7a, 0x62, 0x10)));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            // niente suggerimenti al passaggio del mouse: comparirebbero sopra il pulsante
                            if theme::primary(ui, icon::CHECK, "Ok, visionato").clicked() {
                                done.push((n.id, true));
                            }
                            if theme::button(ui, icon::BELL_RINGING, "Continua segnalazione").clicked() {
                                done.push((n.id, false));
                            }
                        });
                    }
                });
                ui.add_space(10.0);
                ui.label(RichText::new("«Ok, visionato» la toglie per tutti; «Continua segnalazione» la fa comparire di nuovo la prossima volta.").size(12.0).color(Color32::from_rgb(0x7a, 0x62, 0x10)));
            });

        for (id, ack) in done {
            if ack {
                msgs.check(store.acknowledge_pinned_note(id), "Nota segnata come visionata");
            }
            notes.retain(|n| n.id != id);
        }
        if notes.is_empty() {
            self.current = None;
        }
    }
}

/// Pulsante «Nota fissata» accanto ad «Allegati»: giallo quando ci sono note attive.
pub fn button(ui: &mut egui::Ui, store: &Store, entity: &str, id: i64) -> bool {
    let n = store.active_pinned_count(entity, id).unwrap_or(0);
    let hint = "Nota che compare ben visibile ogni volta che si apre, finché non si sceglie «Ok, visionato»";
    if n == 0 {
        return theme::button(ui, icon::PUSH_PIN, "Nota fissata...").on_hover_text(hint).clicked();
    }
    let text = RichText::new(format!("{}  Nota fissata ({})", icon::PUSH_PIN, n)).color(PAPER_INK).strong();
    ui.add(egui::Button::new(text).fill(PAPER).stroke(Stroke::new(1.0_f32, PAPER_EDGE)).min_size(Vec2::new(0.0, 27.0))).on_hover_text(hint).clicked()
}

/// Finestra per scrivere, correggere, riattivare ed eliminare le note fissate di una cosa.
pub struct NotesDialog {
    entity: &'static str,
    id: i64,
    title: String,
    text: String,
    /// Nota in correzione (0 = nuova)
    editing: i64,
}

impl NotesDialog {
    pub fn new(entity: &'static str, id: i64, title: impl Into<String>) -> Self {
        NotesDialog { entity, id, title: title.into(), text: String::new(), editing: 0 }
    }

    /// Restituisce false quando la finestra va chiusa.
    pub fn show(&mut self, ctx: &egui::Context, store: &Store, msgs: &mut Msgs) -> bool {
        let mut open = true;
        let what = match self.entity {
            "party" => "il soggetto",
            "product" => "l'articolo",
            _ => "il documento",
        };
        crate::ui::theme::window(format!("{} Note fissate - {}", icon::PUSH_PIN, self.title)).id(egui::Id::new(("pin_notes", self.entity, self.id))).collapsible(false).default_width(560.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(RichText::new(format!("La nota compare al centro dello schermo ogni volta che si apre {}, finché qualcuno non sceglie «Ok, visionato». Con «Continua segnalazione» comparirà ancora la volta dopo.", what)).color(theme::MUTED));
            ui.add_space(6.0);
            let list = store.pinned_notes(self.entity, self.id).unwrap_or_default();
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for n in &list {
                    let (fill, edge) = if n.active { (PAPER, PAPER_EDGE) } else { (SEEN_FILL, Color32::from_gray(210)) };
                    egui::Frame::new().fill(fill).stroke(Stroke::new(1.0_f32, edge)).corner_radius(6.0).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(&n.text).size(15.0).color(if n.active { PAPER_INK } else { theme::MUTED }));
                        let mut meta = written(n);
                        if !n.active {
                            meta = format!("{} · {}", meta, seen(n));
                        }
                        ui.label(RichText::new(meta).small().color(theme::MUTED));
                        ui.horizontal(|ui| {
                            if theme::button(ui, icon::PENCIL_SIMPLE, "Modifica").clicked() {
                                self.editing = n.id;
                                self.text = n.text.clone();
                            }
                            if n.active {
                                if theme::button(ui, icon::CHECK, "Segna visionata").on_hover_text("Non comparirà più all'apertura").clicked() {
                                    msgs.check(store.acknowledge_pinned_note(n.id), "Nota segnata come visionata");
                                }
                            } else if theme::button(ui, icon::BELL_RINGING, "Riattiva").on_hover_text("Torna a comparire all'apertura").clicked() {
                                msgs.check(store.reactivate_pinned_note(n.id), "Nota riattivata");
                            }
                            if theme::button(ui, icon::TRASH, "").on_hover_text("Elimina la nota").clicked() {
                                msgs.check(store.delete_pinned_note(n.id), "Nota eliminata");
                                if self.editing == n.id {
                                    self.editing = 0;
                                    self.text.clear();
                                }
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(if self.editing != 0 { "Correggi la nota" } else { "Nuova nota" }).strong());
            ui.add(egui::TextEdit::multiline(&mut self.text).desired_rows(3).desired_width(f32::INFINITY).hint_text("es. Pagamento solo anticipato: chiedere il bonifico prima della consegna"));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let label = if self.editing != 0 { "Salva la correzione" } else { "Fissa la nota" };
                if theme::primary_enabled(ui, !self.text.trim().is_empty(), icon::PUSH_PIN, label).clicked() && msgs.check(store.save_pinned_note(self.editing, self.entity, self.id, &self.text), if self.editing != 0 { "Nota corretta" } else { "Nota fissata" }).is_some() {
                    self.editing = 0;
                    self.text.clear();
                }
                if self.editing != 0 && theme::button(ui, "", "Annulla correzione").clicked() {
                    self.editing = 0;
                    self.text.clear();
                }
                if theme::button(ui, icon::X, "Chiudi").clicked() {
                    open = false;
                }
            });
        });
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{epaint::Shape, pos2, vec2, Event, Pos2, Rect};

    /// Posizione del testo indicato fra le forme disegnate.
    fn find_text(shapes: &[Shape], text: &str) -> Option<Pos2> {
        for s in shapes {
            match s {
                Shape::Text(t) if t.galley.text().contains(text) => return Some(t.pos + t.galley.rect.center().to_vec2()),
                Shape::Vec(v) => {
                    if let Some(p) = find_text(v, text) {
                        return Some(p);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Interfaccia senza finestra: si disegna, si legge cosa c'è e si clicca davvero.
    struct Headless {
        ctx: egui::Context,
        shapes: Vec<Shape>,
    }

    impl Headless {
        fn new() -> Self {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            Headless { ctx, shapes: Vec::new() }
        }
        fn frame(&mut self, events: Vec<Event>, draw: &mut dyn FnMut(&egui::Context)) {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0))), events, ..Default::default() };
            let out = self.ctx.run(raw, |ctx| draw(ctx));
            self.shapes = out.shapes.into_iter().map(|c| c.shape).collect();
        }
        fn settle(&mut self, draw: &mut dyn FnMut(&egui::Context)) {
            // le finestre si ridimensionano e si ricentrano: si lasciano assestare
            self.frame(vec![], draw);
            self.frame(vec![], draw);
        }
        fn click(&mut self, text: &str, draw: &mut dyn FnMut(&egui::Context)) {
            self.settle(draw);
            let p = find_text(&self.shapes, text).unwrap_or_else(|| panic!("manca {}", text));
            let btn = |pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![Event::PointerMoved(p)], draw);
            self.frame(vec![btn(true)], draw);
            self.frame(vec![btn(false)], draw);
            self.settle(draw);
        }
        fn type_text(&mut self, text: &str, draw: &mut dyn FnMut(&egui::Context)) {
            self.frame(vec![Event::Text(text.into())], draw);
            self.settle(draw);
        }
        fn shows(&self, text: &str) -> bool {
            find_text(&self.shapes, text).is_some()
        }
    }

    #[test]
    fn avviso_ok_visionato_e_continua_segnalazione() {
        let store = Store::open_in_memory().unwrap();
        let c = store.save_party(&openfatt_core::model::Party { name: "Rossi".into(), ..Default::default() }).unwrap();
        let n1 = store.save_pinned_note(0, "party", c.id, "Pagamento solo anticipato").unwrap();
        store.save_pinned_note(0, "party", c.id, "Nuova sede a Milano").unwrap();
        let req = || PinRequest { entity: "party", id: c.id, title: "Rossi".into() };
        let mut alerts = Alerts::default();
        let mut msgs = Msgs::default();
        let mut ui = Headless::new();

        // la stessa cosa richiesta due volte compare una volta sola
        alerts.push(vec![req(), req()]);
        ui.settle(&mut |x| alerts.show(x, &store, &mut msgs));
        assert!(ui.shows("2 note fissate") && ui.shows("Pagamento solo anticipato") && ui.shows("Nuova sede a Milano"));

        // «Ok, visionato» sulla prima: si spegne nell'archivio, la seconda resta a video
        ui.click("Ok, visionato", &mut |x| alerts.show(x, &store, &mut msgs));
        let act = store.active_pinned_notes("party", c.id).unwrap();
        assert_eq!(act.len(), 1);
        assert!(act.iter().all(|n| n.id != n1));
        assert!(!ui.shows("Pagamento solo anticipato") && ui.shows("Nuova sede a Milano"));

        // «Continua segnalazione»: l'avviso si chiude ma la nota resta attiva
        ui.click("Continua segnalazione", &mut |x| alerts.show(x, &store, &mut msgs));
        assert!(!ui.shows("Nuova sede a Milano"));
        assert_eq!(store.active_pinned_count("party", c.id).unwrap(), 1);

        // alla prossima apertura ricompare solo quella
        alerts.push(vec![req()]);
        ui.settle(&mut |x| alerts.show(x, &store, &mut msgs));
        assert!(ui.shows("Nuova sede a Milano") && !ui.shows("Pagamento solo anticipato"));
    }

    #[test]
    fn finestra_scrivi_visiona_riattiva() {
        let store = Store::open_in_memory().unwrap();
        let p = store.save_product(&openfatt_core::model::Product { code: "MAGLIA".into(), description: "Maglia".into(), ..Default::default() }).unwrap();
        let mut dialog = NotesDialog::new("product", p.id, "Maglia");
        let mut msgs = Msgs::default();
        let mut ui = Headless::new();
        let mut open = true;

        // si scrive nel riquadro e si fissa la nota
        ui.click("es. Pagamento solo anticipato", &mut |x| open &= dialog.show(x, &store, &mut msgs));
        ui.type_text("Taglie piccole esaurite", &mut |x| open &= dialog.show(x, &store, &mut msgs));
        ui.click("Fissa la nota", &mut |x| open &= dialog.show(x, &store, &mut msgs));
        let notes = store.pinned_notes("product", p.id).unwrap();
        assert_eq!(notes.len(), 1, "{:?}", msgs.list.iter().map(|m| m.text.clone()).collect::<Vec<_>>());
        assert!(notes[0].active && notes[0].text == "Taglie piccole esaurite");
        assert!(ui.shows("Taglie piccole esaurite"));

        ui.click("Segna visionata", &mut |x| open &= dialog.show(x, &store, &mut msgs));
        assert!(!store.pinned_notes("product", p.id).unwrap()[0].active);
        assert!(ui.shows("Visionata il"));

        ui.click("Riattiva", &mut |x| open &= dialog.show(x, &store, &mut msgs));
        assert!(store.pinned_notes("product", p.id).unwrap()[0].active);

        ui.click("Chiudi", &mut |x| open &= dialog.show(x, &store, &mut msgs));
        assert!(!open);
    }
}
