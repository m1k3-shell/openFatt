//! Controllo generale dell'archivio: che cosa non va, perché conta e dove si corregge.
//! Il controllo lo fa l'archivio (`openfatt_store::Checkup`), un po' a ogni fotogramma.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use eframe::egui::{self, Color32, CornerRadius, Sense, Vec2};
use openfatt_core::model::PartyRole;
use openfatt_store::{Check, Checkup, Finding, Outcome, Store, Target};

use super::business::Extra;
use super::theme::{self, icon, Tone};
use super::{widgets, Ctx, Nav, Screen};
use crate::backups::Health;
use crate::{recovery, services};

/// Quanto lavora a ogni fotogramma: la finestra resta pronta.
const SLICE: Duration = Duration::from_millis(40);
/// Un controllo che dura meno di così si rifà da solo quando l'archivio cambia: tornando qui
/// dopo una correzione, quella voce non c'è più.
const QUICK: Duration = Duration::from_millis(1500);
/// Voci mostrate per ogni problema, e quante al massimo con "Mostra tutte".
const SHOWN: usize = 8;
const MOST: usize = 300;
/// Giorni di errori del programma da contare.
const DAYS: i64 = 30;

#[derive(Default)]
pub struct State {
    /// Controllo in corso, con il tempo che ha preso finora e com'era l'archivio all'inizio.
    job: Option<(Checkup, Duration, u64)>,
    done: Option<Done>,
    /// Problemi di cui si vedono tutte le voci.
    open: BTreeSet<Check>,
    /// Stato delle copie di sicurezza: non sta nell'archivio, lo dice il programma.
    pub backup: Option<(Health, String)>,
}

struct Done {
    result: Checkup,
    at: NaiveDateTime,
    took: Duration,
    generation: u64,
    /// Errori imprevisti del programma negli ultimi giorni: quanti, e l'ultimo.
    crashes: (usize, Option<NaiveDateTime>),
}

impl State {
    fn start(&mut self, store: &Store) {
        self.job = Some((Checkup::new(chrono::Local::now().date_naive()), Duration::ZERO, store.generation()));
    }

    /// Porta avanti il controllo in corso.
    fn advance(&mut self, store: &Store) {
        let Some((job, took, _)) = &mut self.job else { return };
        let t = Instant::now();
        store.checkup_slice(job, SLICE);
        *took += t.elapsed();
        if job.finished() {
            if let Some((result, took, generation)) = self.job.take() {
                let now = chrono::Local::now().naive_local();
                self.done = Some(Done { result, at: now, took, generation, crashes: recovery::crashes(now - chrono::Duration::days(DAYS)) });
            }
        }
    }

    /// Controllo già fatto, o lasciato a metà (prove e catture).
    #[cfg(test)]
    pub fn demo(store: &Store, finished: bool) -> Self {
        let mut st = State::default();
        st.start(store);
        if finished {
            while st.job.is_some() {
                st.advance(store);
            }
        }
        st
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    if st.job.is_some() {
        st.advance(cx.store);
    } else if st.done.as_ref().is_none_or(|d| d.took < QUICK && d.generation != cx.store.generation()) {
        st.start(cx.store);
    }
    if st.job.is_some() {
        ui.ctx().request_repaint();
    }

    let (mut again, mut copy) = (false, false);
    theme::title_row(ui, &["Archivi"], "Controllo dell'archivio", None, |ui| {
        again = theme::primary_enabled(ui, st.done.is_some() && st.job.is_none(), icon::ARROW_CLOCKWISE, "Ripeti il controllo").clicked();
        copy = theme::button_enabled(ui, st.done.is_some(), icon::CLIPBOARD_TEXT, "Copia l'elenco").on_hover_text("Copia tutto quello che è stato trovato, per esempio per mandarlo a chi può aiutare").clicked();
    });
    ui.add(egui::Label::new(theme::muted("Cerca errori e dimenticanze nei documenti dall'inizio dell'anno scorso, nelle anagrafiche, in magazzino e nel file dell'archivio. Legge soltanto: non cambia niente.")).wrap());
    ui.add_space(10.0);
    if again {
        st.start(cx.store);
    }
    let Some(done) = &st.done else {
        if let Some((job, ..)) = &st.job {
            progress(ui, job);
        }
        return;
    };

    let found: Vec<_> = done.result.outcomes().iter().filter(|o| !o.found.is_empty()).collect();
    let failed: Vec<_> = done.result.outcomes().iter().filter(|o| !o.error.is_empty()).collect();
    let mut fine: Vec<&str> = done.result.outcomes().iter().filter(|o| o.found.is_empty() && o.error.is_empty()).map(|o| o.check.title()).collect();
    // le copie e gli errori del programma non stanno nell'archivio
    let backup = st.backup.as_ref().filter(|b| matches!(b.0, Health::Bad | Health::Warn));
    let (crashes, last) = done.crashes;
    if st.backup.is_some() && backup.is_none() {
        fine.push("Copie di sicurezza");
    }
    if crashes == 0 {
        fine.push("Funzionamento del programma");
    }
    let bad = found.iter().filter(|o| o.check.is_error()).count() + failed.len() + usize::from(backup.is_some_and(|b| b.0 == Health::Bad));
    let look = found.iter().filter(|o| !o.check.is_error()).count() + usize::from(backup.is_some_and(|b| b.0 == Health::Warn)) + usize::from(crashes > 0);
    let crash_text = || format!("{} negli ultimi {} giorni{}", if crashes == 1 { "1 volta".to_string() } else { format!("{} volte", crashes) }, DAYS, last.map(|t| format!(", l'ultima il {}", t.format("%d/%m/%Y alle %H:%M"))).unwrap_or_default());

    if copy {
        let mut t = done.result.text();
        if let Some((_, b)) = backup {
            t.push_str(&format!("\nCopie di sicurezza\n- {}\n", b));
        }
        if crashes > 0 {
            t.push_str(&format!("\nIl programma si è fermato per un errore\n- {}\n", crash_text()));
        }
        ui.ctx().copy_text(t);
        cx.msgs.ok("Elenco copiato: si può incollare in un messaggio");
    }

    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::split_row(
            ui,
            "controllo:riepilogo",
            |ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                let tone = |n: usize, c: Color32| if n > 0 { c } else { theme::MUTED };
                widgets::figure(ui, "Da correggere", bad.to_string(), tone(bad, theme::NEGATIVE));
                widgets::figure(ui, "Da guardare", look.to_string(), tone(look, theme::WARNING));
                widgets::figure(ui, "A posto", fine.len().to_string(), theme::POSITIVE);
            },
            |ui| {
                ui.label(theme::muted(if st.job.is_some() { "Controllo di nuovo…".to_string() } else { format!("Controllo delle {}", done.at.format("%H:%M")) }));
            },
        );
    });
    ui.add_space(10.0);

    let mut go: Option<Nav> = None;
    if bad + look == 0 {
        theme::card(ui, "Tutto a posto", |_| {}, |ui| {
            ui.label(theme::muted("Nessun errore e nessuna dimenticanza."));
        });
        ui.add_space(10.0);
    }
    // prima quello che va corretto
    let mut blocks: Vec<Block> = Vec::new();
    let copies = |h: Health| backup.filter(|b| b.0 == h).map(|(_, text)| Block::Note { title: "Copie di sicurezza", text: text.clone(), tone: if h == Health::Bad { Tone::Negative } else { Tone::Warning }, action: (icon::SHIELD_CHECK, "Copie di sicurezza"), nav: Some(Nav::Go(Screen::Backup)) });
    blocks.extend(copies(Health::Bad));
    if !failed.is_empty() {
        blocks.push(Block::Failed(failed));
    }
    blocks.extend(found.iter().filter(|o| o.check.is_error()).map(|o| Block::Problem(o)));
    blocks.extend(found.iter().filter(|o| !o.check.is_error()).map(|o| Block::Problem(o)));
    blocks.extend(copies(Health::Warn));
    if crashes > 0 {
        let text = format!("{}. Il registro dice in quale punto del programma è successo: serve a chi lo corregge.", crash_text());
        blocks.push(Block::Note { title: "Il programma si è fermato per un errore", text, tone: Tone::Warning, action: (icon::FILE_TEXT, "Apri il registro"), nav: None });
    }
    // su una finestra larga stanno affiancati, ognuno nella colonna più corta
    let columns = ((ui.available_width() / 640.0) as usize).clamp(1, 3).min(blocks.len().max(1));
    let mut piles: Vec<(f32, Vec<Block>)> = (0..columns).map(|_| (0.0, Vec::new())).collect();
    for b in blocks {
        let height = b.height(&st.open);
        let shortest = (0..columns).min_by(|x, y| piles[*x].0.total_cmp(&piles[*y].0)).unwrap_or(0);
        piles[shortest].0 += height;
        piles[shortest].1.push(b);
    }
    if columns == 1 {
        for b in piles.remove(0).1 {
            b.show(ui, cx.store, &mut st.open, &mut go);
        }
    } else {
        theme::columns(ui, columns, |cells| {
            for (ui, (_, pile)) in cells.iter_mut().zip(piles) {
                for b in pile {
                    b.show(ui, cx.store, &mut st.open, &mut go);
                }
            }
        });
    }
    if !fine.is_empty() {
        theme::card(ui, "A posto", |_| {}, |ui| {
            let columns = ((ui.available_width() / 300.0) as usize).clamp(1, 4);
            for line in fine.chunks(columns) {
                theme::columns(ui, columns, |cells| {
                    for (ui, t) in cells.iter_mut().zip(line) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(egui::RichText::new(icon::CHECK).color(theme::POSITIVE));
                            ui.add(egui::Label::new(*t).truncate());
                        });
                    }
                });
            }
        });
    }
    cx.nav.extend(go);
}

/// Avanzamento della prima volta.
fn progress(ui: &mut egui::Ui, job: &Checkup) {
    let (n, of, what) = job.progress();
    theme::card(ui, "Controllo in corso", |_| {}, |ui| {
        ui.label(format!("{} di {}: {}", (n + 1).min(of), of, what));
        ui.add_space(6.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(480.0), 8.0), Sense::hover());
        ui.painter().rect_filled(r, CornerRadius::same(4), theme::TRACK);
        let filled = egui::Rect::from_min_size(r.min, Vec2::new(r.width() * n as f32 / of.max(1) as f32, r.height()));
        ui.painter().rect_filled(filled, CornerRadius::same(4), theme::tint().main);
    });
}

/// Un riquadro della pagina.
enum Block<'a> {
    Problem(&'a Outcome),
    /// Controlli che non sono riusciti.
    Failed(Vec<&'a Outcome>),
    /// Una cosa da sapere che non viene dall'archivio, con il suo comando (senza `nav`: apre il
    /// registro degli errori).
    Note { title: &'a str, text: String, tone: Tone, action: (&'a str, &'a str), nav: Option<Nav> },
}

impl Block<'_> {
    /// Altezza, più o meno: serve a riempire le colonne in modo uguale.
    fn height(&self, open: &BTreeSet<Check>) -> f32 {
        match self {
            Block::Problem(o) => 120.0 + 30.0 * o.found.len().min(if open.contains(&o.check) { MOST } else { SHOWN }) as f32,
            Block::Failed(list) => 70.0 + 20.0 * list.len() as f32,
            Block::Note { .. } => 100.0,
        }
    }

    fn show(self, ui: &mut egui::Ui, store: &Store, open: &mut BTreeSet<Check>, go: &mut Option<Nav>) {
        match self {
            Block::Problem(o) => problem(ui, store, o, open, go),
            Block::Failed(list) => theme::card(ui, "Controlli non riusciti", |_| {}, |ui| {
                for o in &list {
                    ui.add(egui::Label::new(format!("{}: {}", o.check.title(), o.error)).wrap());
                }
            }),
            Block::Note { title, text, tone, action, nav } => {
                let mut pressed = false;
                theme::card(ui, title, |ui| pressed = theme::button(ui, action.0, action.1).clicked(), |ui| {
                    ui.add(egui::Label::new(text).wrap());
                    ui.add_space(4.0);
                    theme::pill(ui, if tone == Tone::Negative { "Da correggere" } else { "Da guardare" }, tone);
                });
                match nav {
                    Some(n) if pressed => *go = Some(n),
                    None if pressed => services::open_path(&recovery::log_file()),
                    _ => {}
                }
            }
        }
        ui.add_space(10.0);
    }
}

/// Un problema: che cosa vuol dire, che cosa fare, e dove.
fn problem(ui: &mut egui::Ui, store: &Store, o: &Outcome, open: &mut BTreeSet<Check>, go: &mut Option<Nav>) {
    let act = remedy(o.check);
    let mut pressed = false;
    theme::card(
        ui,
        o.check.problem(),
        |ui| {
            theme::pill(ui, &o.found.len().to_string(), if o.check.is_error() { Tone::Negative } else { Tone::Warning });
        },
        |ui| {
            ui.add(egui::Label::new(theme::muted(o.check.advice())).wrap());
            if let Some((ic, label, _)) = &act {
                ui.add_space(4.0);
                pressed = ui.horizontal(|ui| theme::button(ui, ic, label).clicked()).inner;
            }
            ui.add_space(4.0);
            let all = open.contains(&o.check);
            let shown = if all { MOST } else { SHOWN };
            ui.spacing_mut().item_spacing.y = 0.0;
            for f in o.found.iter().take(shown) {
                if row(ui, f) {
                    *go = target(store, f.target);
                }
            }
            if o.found.len() > shown {
                ui.add_space(4.0);
                if all {
                    ui.label(theme::muted(format!("e altre {}: «Copia l'elenco» le contiene tutte", o.found.len() - shown)));
                } else if ui.horizontal(|ui| theme::ghost(ui, true, icon::CARET_DOWN, &format!("Mostra tutte ({})", o.found.len())).clicked()).inner {
                    open.insert(o.check);
                }
            }
        },
    );
    if let Some((_, _, nav)) = act.filter(|_| pressed) {
        *go = Some(nav);
    }
}

/// Una voce trovata: tutta la riga si apre con un clic. `true` se è stata scelta.
fn row(ui: &mut egui::Ui, f: &Finding) -> bool {
    let opens = f.target != Target::Nothing;
    let width = ui.available_width();
    let galley = ui.painter().layout(f.text.clone(), egui::TextStyle::Body.resolve(ui.style()), theme::INK, (width - 44.0).max(80.0));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, galley.size().y + 11.0), if opens { Sense::click() } else { Sense::hover() });
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    ui.painter().hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0_f32, theme::RULE));
    if opens && resp.hovered() {
        ui.painter().rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), CornerRadius::same(6), theme::RAISED);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if opens {
        ui.painter().text(egui::pos2(rect.right() - 14.0, rect.center().y), egui::Align2::CENTER_CENTER, icon::CARET_RIGHT, egui::FontId::proportional(14.0), if resp.hovered() { theme::INK } else { theme::MUTED });
    }
    ui.painter().galley(egui::pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0), galley, theme::INK);
    resp.clicked()
}

/// Dove si apre una voce.
fn target(store: &Store, t: Target) -> Option<Nav> {
    match t {
        Target::Nothing => None,
        Target::Document(id) => Some(Nav::OpenDocument(id)),
        Target::Party(id) => {
            let p = store.party(id).ok()??;
            Some(Nav::FindParty(if p.role.is_customer() { PartyRole::Customer } else { PartyRole::Supplier }, id, p.display_name()))
        }
        Target::Product(id) => Some(Nav::FindProduct(id, store.product(id).ok()??.code)),
        Target::EInvoice(id) => Some(Nav::EInvoice(id)),
        Target::Settings => Some(Nav::Go(Screen::Settings)),
    }
}

/// Il comando che risolve tutto un tipo di problema, quando c'è.
fn remedy(c: Check) -> Option<(&'static str, &'static str, Nav)> {
    Some(match c {
        Check::File | Check::Records => (icon::SHIELD_CHECK, "Copie di sicurezza", Nav::Go(Screen::Backup)),
        Check::Numbering => (icon::TRASH, "Cestino", Nav::Go(Screen::Extra(Extra::Trash))),
        Check::Deliveries => (icon::STACK, "Fattura i DDT", Nav::DeferredInvoicing),
        Check::Company => (icon::GEAR_SIX, "Dati dell'azienda", Nav::SettingsTab("Azienda")),
        Check::Till => (icon::STOREFRONT, "Vendite al banco", Nav::CounterTab("vendite")),
        Check::Stock => (icon::LIST_CHECKS, "Inventario", Nav::Go(Screen::Inventory)),
        _ => return None,
    })
}

/// Rovina l'archivio dimostrativo in più punti, per avere qualcosa da trovare.
#[cfg(any(test, feature = "strumenti-prova"))]
pub fn spoil(s: &Store) {
    use openfatt_core::dec;
    use openfatt_core::model::{DocKind, DocLine, Document, Party, Product};
    let today = chrono::Local::now().date_naive();
    let _ = s.save_party(&Party { name: "Carpenteria Metallica Fratelli Bortolotti e Figli S.n.c. di Bortolotti Giuseppe".into(), vat_number: "01234567890".into(), iban: "IT60X0542811101000000123457".into(), zip: "3812".into(), ..Default::default() });
    let _ = s.save_product(&Product { code: "PROMO-2026".into(), description: "Set regalo natalizio con confezione, sottocosto".into(), price: dec!(19.90), cost: dec!(24.50), ..Default::default() });
    let vat = s.vat_codes().unwrap_or_default().iter().find(|v| v.code == "22").map(openfatt_core::model::VatRef::from_code).unwrap_or_default();
    let Some(supplier) = s.parties(&openfatt_store::PartyFilter { role: Some(PartyRole::Supplier), ..Default::default() }).ok().and_then(|v| v.into_iter().next()) else { return };
    for (number, days) in [("2026/118", 20), ("2026-118", 12)] {
        let doc = Document { date: today - chrono::Duration::days(days), party_id: Some(supplier.id), party: supplier.clone(), external_number: number.into(), lines: vec![DocLine { description: "Materiale vario".into(), qty: dec!(1), unit_price: dec!(480), vat: vat.clone(), ..Default::default() }], ..Document::new(DocKind::PurchaseInvoice) };
        if let Ok(d) = s.save_document(&doc) {
            let _ = s.issue_document(d.id);
        }
    }
    for n in 1..=SHOWN + 3 {
        let _ = s.save_party(&Party { name: format!("Cliente importato {}", n), tax_code: format!("BNCMRA80A01H50{}X", n % 10), ..Default::default() });
    }
}

/// Una fattura a un ente pubblico senza la scissione dei pagamenti.
#[cfg(test)]
pub fn invoice_without_split(s: &Store) {
    use openfatt_core::dec;
    use openfatt_core::model::{DocKind, DocLine, Document, VatRef};
    let town = s.parties(&Default::default()).unwrap().into_iter().find(|p| p.is_pa).unwrap();
    let vat = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let lines = vec![DocLine { description: "Arredi".into(), qty: dec!(1), unit_price: dec!(500), vat, ..Default::default() }];
    s.issue_document(s.save_document(&Document { party_id: Some(town.id), lines, ..Document::new(DocKind::Invoice) }).unwrap().id).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::headless::Headless;
    use crate::ui::Msgs;

    #[test]
    fn dal_controllo_alla_correzione() {
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        spoil(&s);
        let (mut msgs, mut nav) = (Msgs::default(), Vec::new());
        let mut st = State { backup: Some((Health::Warn, "Copie esterne da configurare".into())), ..Default::default() };
        let mut ui = Headless::new();
        macro_rules! draw {
            () => {
                &mut |x: &egui::Context| {
                    egui::CentralPanel::default().show(x, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &mut st));
                    });
                }
            };
        }
        // la prima volta si vede l'avanzamento, poi il risultato
        ui.frame(Vec::new(), draw!());
        assert!(ui.shows("Controllo in corso") && ui.shows("1 di 20: File dell'archivio"));
        for _ in 0..200 {
            if ui.shows("Da correggere") {
                break;
            }
            ui.frame(Vec::new(), draw!());
        }
        ui.settle(draw!());
        assert!(ui.shows("Acquisti che sembrano registrati due volte") && ui.shows("n. 2026-118") && ui.shows("protocollo"));
        let done = |st: &State, c: Check| st.done.as_ref().unwrap().result.outcomes().iter().find(|o| o.check == c).unwrap().found.clone();
        assert_eq!(done(&st, Check::Parties).len(), SHOWN + 4);

        // un clic apre il documento
        ui.click("n. 2026-118", draw!());
        let Some(Nav::OpenDocument(doc)) = nav.pop() else { panic!("doveva aprirsi l'acquisto") };
        assert_eq!(done(&st, Check::Purchases)[0].target, Target::Document(doc));
        // eliminato il doppione, tornando qui la voce non c'è più senza chiedere niente
        s.cancel_document(doc).unwrap();
        ui.settle(draw!());
        for _ in 0..200 {
            if st.job.is_none() {
                break;
            }
            ui.frame(Vec::new(), draw!());
        }
        ui.settle(draw!());
        assert!(done(&st, Check::Purchases).is_empty() && !ui.shows("n. 2026-118"));

        // le altre voci si aprono con il loro comando
        assert!(matches!(target(&s, done(&st, Check::Prices)[0].target), Some(Nav::FindProduct(_, c)) if c == "PROMO-2026"));
        assert!(matches!(target(&s, done(&st, Check::Parties)[0].target), Some(Nav::FindParty(PartyRole::Customer, ..))));
        assert!(target(&s, Target::Party(9999)).is_none() && target(&s, Target::Nothing).is_none());
        ui.click("Copia l'elenco", draw!());
        assert!(msgs.list.last().unwrap().text.contains("copiato"));
    }
}
