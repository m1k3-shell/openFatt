//! Posizioni aperte del cliente: la fascia sotto il suo nome nei documenti di vendita e la
//! finestra che avvisa di insoluti e scadenze non pagate prima di mandargli altra merce.

use std::sync::Arc;

use eframe::egui::{self, Color32, RichText, Stroke};
use openfatt_core::model::DocKind;
use openfatt_store::{DueState, OpenPositions, Store};

use super::theme::{self, icon};
use super::widgets::{self, eur};

/// Scadenze elencate nella finestra; le altre sono nella scheda del cliente.
const MAX_ROWS: usize = 8;

/// Documenti verso un cliente per cui conviene saperlo (una nota di credito non manda merce,
/// e l'autofattura riguarda un fornitore).
pub fn relevant(kind: DocKind) -> bool {
    kind.is_sale() && !kind.is_credit() && kind != DocKind::SelfInvoice
}

/// Documenti con cui la merce esce dal magazzino.
pub fn ships(kind: DocKind) -> bool {
    relevant(kind) && kind.stock_effect() < 0
}

/// Posizioni del cliente, rilette solo quando l'archivio cambia. `place` distingue le schermate.
pub fn of_party(ctx: &egui::Context, store: &Store, place: &'static str, party: i64, exclude: Option<i64>) -> Arc<OpenPositions> {
    let today = chrono::Local::now().date_naive();
    super::memo(ctx, ("posizioni", place), store.generation(), (party, exclude, today), || {
        let p = store.party(party).ok().flatten().unwrap_or_default();
        store.open_positions(&p, today, exclude).unwrap_or_default()
    })
    .0
}

/// Fascia con le posizioni aperte: rossa se c'è qualcosa di urgente. `true` se si chiede il
/// dettaglio.
pub fn band(ui: &mut egui::Ui, pos: &OpenPositions) -> bool {
    if pos.is_empty() {
        return false;
    }
    let (fill, edge, ink, glyph, text) = if pos.urgent() {
        (Color32::from_rgb(0xff, 0xed, 0xea), Color32::from_rgb(0xf0, 0xb4, 0xae), Color32::from_rgb(0x83, 0x1c, 0x1e), icon::WARNING, pos.problems().join("  ·  "))
    } else {
        (Color32::from_rgb(0xf3, 0xf5, 0xf8), theme::BORDER, theme::MUTED, icon::INFO, pos.notes().join("  ·  "))
    };
    let mut open = false;
    egui::Frame::new().fill(fill).stroke(Stroke::new(1.0_f32, edge)).corner_radius(4).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(glyph).size(15.0).color(ink));
            ui.label(theme::medium(text).size(13.0).color(ink));
            open = ui.link(RichText::new("Dettagli").size(13.0)).clicked();
        });
    });
    open
}

/// Cella allineata a destra, di larghezza fissa (in una griglia prenderebbe tutta la riga).
fn right(ui: &mut egui::Ui, text: RichText) {
    ui.allocate_ui_with_layout(egui::vec2(96.0, 18.0), egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(text));
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Answer {
    /// Letto: si prosegue con il documento.
    Seen,
    /// Letto, e si vuole la scheda del cliente con documenti e pagamenti.
    Card,
}

/// Finestra con il dettaglio delle posizioni aperte.
pub fn window(ctx: &egui::Context, name: &str, pos: &OpenPositions) -> Option<Answer> {
    let mut out = None;
    theme::window(if pos.urgent() { "Attenzione: posizioni aperte" } else { "Posizioni aperte" })
        .id(egui::Id::new("posizioni_aperte"))
        .resizable(false)
        // sugli schermi piccoli la finestra scorre e prende la larghezza di partenza
        .default_width(580.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(560.0_f32.min(ui.available_width()));
            ui.horizontal(|ui| {
                if pos.urgent() {
                    ui.label(RichText::new(icon::WARNING).size(26.0).color(theme::NEGATIVE));
                }
                ui.label(theme::bold(widgets::truncate(name, 60)).size(18.0));
            });
            ui.add_space(4.0);
            for p in pos.problems() {
                ui.label(theme::medium(p).size(15.0).color(theme::NEGATIVE));
            }
            for n in pos.notes() {
                ui.label(theme::muted(n));
            }
            if !pos.dues.is_empty() {
                ui.add_space(8.0);
                egui::Grid::new("posizioni_scadenze").num_columns(4).striped(true).spacing([18.0, 5.0]).show(ui, |ui| {
                    for h in ["Documento", "Scadenza", "Situazione"] {
                        ui.label(theme::medium(h).color(theme::MUTED));
                    }
                    right(ui, theme::medium("Da incassare").color(theme::MUTED));
                    ui.end_row();
                    for d in pos.dues.iter().take(MAX_ROWS) {
                        let bad = matches!(d.state, DueState::Returned | DueState::Overdue);
                        let col = if bad { theme::NEGATIVE } else { theme::INK };
                        let state = if d.days > 0 { format!("{} da {} {}", d.state.label(), d.days, if d.days == 1 { "giorno" } else { "giorni" }) } else { d.state.label().to_string() };
                        ui.label(widgets::truncate(&d.due.doc_label, 42));
                        ui.label(d.due.date.format("%d/%m/%Y").to_string());
                        ui.label(RichText::new(state).color(col));
                        right(ui, RichText::new(format!("€ {}", eur(d.due.residual_eur()))).color(col));
                        ui.end_row();
                    }
                });
                if pos.dues.len() > MAX_ROWS {
                    ui.label(theme::muted(match pos.dues.len() - MAX_ROWS {
                        1 => "e un'altra scadenza, nella scheda del cliente".to_string(),
                        n => format!("e altre {} scadenze, nella scheda del cliente", n),
                    }));
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::CHECK, "Ho visto, continuo").clicked() {
                    out = Some(Answer::Seen);
                }
                if theme::button(ui, icon::USER, "Scheda del cliente").clicked() {
                    out = Some(Answer::Card);
                }
            });
        });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{editor::Editor, headless::Headless, Ctx, Msgs, Nav};
    use chrono::Duration;
    use openfatt_core::dec;
    use openfatt_core::model::*;

    const WINDOW: &str = "Ho visto, continuo";
    const ASK: &str = "Emettere comunque il documento?";

    struct Bench {
        store: Store,
        ui: Headless,
        msgs: Msgs,
        nav: Vec<Nav>,
        vat: VatRef,
    }

    impl Bench {
        fn new() -> Self {
            let store = Store::open_in_memory().unwrap();
            let vat = VatRef::from_code(&store.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
            Bench { store, ui: Headless::new(), msgs: Msgs::default(), nav: Vec::new(), vat }
        }
        fn customer(&self, name: &str) -> Party {
            self.store.save_party(&Party { name: name.into(), ..Default::default() }).unwrap()
        }
        fn doc(&self, kind: DocKind, p: &Party, days_ago: i64) -> Document {
            let mut d = Document::new(kind);
            d.date = chrono::Local::now().date_naive() - Duration::days(days_ago);
            // come «Nuovo Doc.» dalla scheda del cliente: il cliente c'è già, non lo si sceglie
            d.party_id = Some(p.id);
            d.party = p.clone();
            d.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat: self.vat.clone(), ..Default::default() });
            d
        }
        fn unpaid_invoice(&self, p: &Party, days_ago: i64) {
            self.store.issue_document(self.store.save_document(&self.doc(DocKind::Invoice, p, days_ago)).unwrap().id).unwrap();
        }
        fn draw(&mut self, e: &mut Editor) {
            let (store, msgs, nav) = (&self.store, &mut self.msgs, &mut self.nav);
            self.ui.settle(&mut |x| {
                egui::CentralPanel::default().show(x, |ui| e.show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }));
            });
        }
        fn click(&mut self, e: &mut Editor, text: &str) {
            let (store, msgs, nav) = (&self.store, &mut self.msgs, &mut self.nav);
            self.ui.click(text, &mut |x| {
                egui::CentralPanel::default().show(x, |ui| e.show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }));
            });
        }
    }

    #[test]
    fn avvisa_aprendo_un_preventivo_per_chi_non_ha_pagato() {
        let mut b = Bench::new();
        let late = b.customer("Cliente Moroso");
        b.unpaid_invoice(&late, 40);
        let mut e = Editor::new(&b.store, b.doc(DocKind::Quote, &late, 0));
        b.draw(&mut e);
        assert!(b.ui.shows(WINDOW) && b.ui.shows("1 scadenza non pagata per € 122,00, in ritardo di 40 giorni"));
        assert!(b.ui.shows("scaduta da 40 giorni"));
        // letto: la finestra si chiude, la fascia resta e riapre il dettaglio
        b.click(&mut e, WINDOW);
        assert!(!b.ui.shows(WINDOW) && b.ui.shows("1 scadenza non pagata"));
        b.click(&mut e, "Dettagli");
        assert!(b.ui.shows(WINDOW));

        // chi è in regola: nessuna finestra, e senza nulla di aperto nemmeno la fascia
        let fine = b.customer("Cliente Puntuale");
        let mut e = Editor::new(&b.store, b.doc(DocKind::Quote, &fine, 0));
        b.draw(&mut e);
        assert!(!b.ui.shows(WINDOW) && !b.ui.shows("Dettagli"));
        b.unpaid_invoice(&fine, 0);
        b.draw(&mut e);
        assert!(!b.ui.shows(WINDOW) && b.ui.shows("€ 122,00 da incassare, non ancora scaduti"));

        // una nota di credito e un acquisto non mandano merce al cliente
        for kind in [DocKind::CreditNote, DocKind::PurchaseInvoice, DocKind::SelfInvoice] {
            let mut e = Editor::new(&b.store, b.doc(kind, &late, 0));
            b.draw(&mut e);
            assert!(!b.ui.shows(WINDOW), "{:?}", kind);
        }
    }

    #[test]
    fn prima_di_emettere_un_ddt_chiede_conferma_se_non_si_e_visto() {
        let mut b = Bench::new();
        let late = b.customer("Cliente Moroso");
        b.unpaid_invoice(&late, 40);

        // avviso letto in questa finestra: si emette senza una seconda domanda
        let mut e = Editor::new(&b.store, b.doc(DocKind::DeliveryNote, &late, 0));
        b.draw(&mut e);
        b.click(&mut e, WINDOW);
        b.click(&mut e, "Emetti");
        assert!(!b.ui.shows(ASK));
        assert_eq!(e.doc.status, DocStatus::Issued);

        // bozza vista, salvata e ripresa più tardi: l'avviso non si riapre da solo...
        let mut e = Editor::new(&b.store, b.doc(DocKind::DeliveryNote, &late, 0));
        b.draw(&mut e);
        b.click(&mut e, WINDOW);
        b.click(&mut e, "Salva");
        let saved = e.doc.id;
        assert!(saved != 0);
        b.draw(&mut e);
        let mut e = Editor::new(&b.store, b.store.document(saved).unwrap());
        b.draw(&mut e);
        assert!(!b.ui.shows(WINDOW) && b.ui.shows("1 scadenza non pagata"));
        // ...ma prima di far uscire la merce si chiede conferma
        b.click(&mut e, "Emetti");
        assert!(b.ui.shows(ASK));
        assert_eq!(e.doc.status, DocStatus::Draft);
        b.click(&mut e, "Annulla");
        assert_eq!(e.doc.status, DocStatus::Draft);
        b.click(&mut e, "Emetti");
        b.click(&mut e, "Conferma");
        assert_eq!(e.doc.status, DocStatus::Issued);
    }

    #[test]
    fn emettendo_piu_bozze_dall_elenco_chiede_conferma_solo_per_chi_non_ha_pagato() {
        use crate::ui::{documents, DocGroup};
        let mut b = Bench::new();
        let (late, fine) = (b.customer("Cliente Moroso"), b.customer("Cliente Puntuale"));
        b.unpaid_invoice(&late, 40);
        let draft = |b: &Bench, p: &Party| b.store.save_document(&b.doc(DocKind::DeliveryNote, p, 0)).unwrap().id;
        let status = |b: &Bench, id: i64| b.store.document(id).unwrap().status;
        let click = |b: &mut Bench, st: &mut documents::State, text: &str| {
            let (store, msgs, nav) = (&b.store, &mut b.msgs, &mut b.nav);
            b.ui.click(text, &mut |x| {
                egui::CentralPanel::default().show(x, |ui| documents::show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }, st, DocGroup::DeliveryNotes));
            });
        };

        let ok = draft(&b, &fine);
        let mut st = documents::State::default();
        // l'elenco si apre senza nulla di selezionato
        click(&mut b, &mut st, "Cliente Puntuale");
        st.selected = [ok].into();
        click(&mut b, &mut st, "Emetti");
        assert_eq!(status(&b, ok), DocStatus::Issued);

        let (ok, bad) = (draft(&b, &fine), draft(&b, &late));
        st.selected = [ok, bad].into();
        click(&mut b, &mut st, "Emetti");
        assert!(b.ui.shows("Cliente Moroso: 1 scadenza non pagata") && !b.ui.shows("Cliente Puntuale: "));
        assert_eq!((status(&b, ok), status(&b, bad)), (DocStatus::Draft, DocStatus::Draft));
        // il pulsante, non il titolo della finestra
        click(&mut b, &mut st, "  Conferma");
        assert_eq!((status(&b, ok), status(&b, bad)), (DocStatus::Issued, DocStatus::Issued));
    }

    #[test]
    fn aspetta_che_la_nota_fissata_sia_letta() {
        let mut b = Bench::new();
        let late = b.customer("Cliente Moroso");
        b.unpaid_invoice(&late, 40);
        b.store.save_pinned_note(0, "party", late.id, "Solo bonifico anticipato").unwrap();
        let mut e = Editor::new(&b.store, b.doc(DocKind::Quote, &late, 0));
        let mut pins = crate::ui::pinned::Alerts::default();
        pins.push(vec![crate::ui::pinned::PinRequest { entity: "party", id: late.id, title: late.display_name() }]);
        let (store, msgs, nav, ui) = (&b.store, &mut b.msgs, &mut b.nav, &mut b.ui);
        let mut draw = |x: &egui::Context| {
            egui::CentralPanel::default().show(x, |ui| e.show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }));
            pins.show(x, store, msgs);
        };
        ui.settle(&mut draw);
        assert!(ui.shows("Solo bonifico anticipato") && !ui.shows(WINDOW));
        ui.click("Ok, visionato", &mut draw);
        assert!(!ui.shows("Solo bonifico anticipato") && ui.shows(WINDOW));
    }
}
