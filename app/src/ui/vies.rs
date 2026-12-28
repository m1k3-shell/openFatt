//! Pulsante e finestra del controllo VIES nella scheda di un cliente o fornitore.

use std::sync::mpsc::{channel, Receiver};

use eframe::egui::{self, RichText};
use openfatt_core::model::{Company, Party, ViesCheck};

use super::theme::{self, icon, MUTED, NEGATIVE, POSITIVE, WARNING};
use crate::vies::{self, Outcome, Query};

/// Controllo in corso, o il suo esito da mostrare.
pub struct Check {
    /// Soggetto della scheda da cui è partito
    party: i64,
    query: Query,
    rx: Receiver<Outcome>,
    outcome: Option<Outcome>,
    /// Campi completati nella scheda.
    filled: Vec<&'static str>,
}

/// Pulsante accanto alla partita IVA, solo per i soggetti di altri paesi europei: il suo aspetto
/// dice com'è andato l'ultimo controllo. Restituisce il controllo da fare.
pub fn button(ui: &mut egui::Ui, p: &Party) -> Option<Query> {
    let q = Query::new(p).ok()?;
    let when = |c: &ViesCheck| c.at.map(|a| a.format("il %d/%m/%Y alle %H:%M").to_string()).unwrap_or_default();
    let (mark, tip) = match vies::last(p, &q) {
        None => (None, "Chiede al VIES della Commissione europea se la partita IVA è iscritta: serve per vendere senza IVA ad aziende di altri paesi europei. Si inviano questa partita IVA e la propria.".to_string()),
        Some(c) if c.valid => (
            Some((icon::CHECK_CIRCLE, POSITIVE)),
            format!("Iscritta al VIES: controllata {}{}. Premere per controllare di nuovo.", when(c), if c.receipt.is_empty() { String::new() } else { format!(", consultazione n. {}", c.receipt) }),
        ),
        Some(c) => (Some((icon::WARNING_CIRCLE, WARNING)), format!("Non risultava iscritta al VIES: controllata {}. Premere per controllare di nuovo.", when(c))),
    };
    ui.spacing_mut().item_spacing.x = 4.0;
    if let Some((i, color)) = mark {
        ui.label(RichText::new(i).color(color).size(15.0)).on_hover_text(&tip);
    }
    theme::button(ui, "", "VIES").on_hover_text(tip).clicked().then_some(q)
}

impl Check {
    pub fn start(party: i64, query: Query, company: &Company) -> Check {
        let (tx, rx) = channel();
        let query = query.asked_by(company);
        let q = query.clone();
        std::thread::spawn(move || {
            let r = crate::recovery::guarded(|| Ok(vies::check(&q)));
            let _ = tx.send(r.unwrap_or_else(|_: String| Outcome::Unchecked("il controllo si è interrotto per un errore del programma".into())));
        });
        Check { party, query, rx, outcome: None, filled: Vec::new() }
    }

    /// Collaudi e catture: controllo in corso, oppure già finito.
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn demo(p: &Party, outcome: Option<Outcome>) -> Check {
        let (tx, rx) = channel();
        match outcome {
            Some(o) => drop(tx.send(o)),
            // il mittente resta vivo: il controllo è ancora in corso
            None => std::mem::forget(tx),
        }
        Check { party: p.id, query: Query::new(p).unwrap(), rx, outcome: None, filled: Vec::new() }
    }

    /// Finestra del controllo. Restituisce (resta aperta, la scheda è cambiata).
    pub fn show(&mut self, ctx: &egui::Context, p: &mut Party) -> (bool, bool) {
        if p.id != self.party {
            return (false, false);
        }
        let mut changed = false;
        if self.outcome.is_none() {
            let got = match self.rx.try_recv() {
                Ok(o) => Some(o),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Outcome::Unchecked("il controllo si è interrotto".into())),
            };
            if let Some(Outcome::Known(c)) = &got {
                // l'esito resta nella scheda: si salva con lei
                if c.valid {
                    vies::tidy(p, &self.query);
                    self.filled = vies::fill(p, &self.query, c);
                }
                p.vies = Some(c.clone());
                changed = true;
            }
            self.outcome = got;
        }
        let mut open = true;
        theme::modal(ctx, "Controllo VIES", 440.0, |ui| {
            let vat = format!("{} {}", self.query.country, self.query.number);
            match &self.outcome {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.add_space(4.0);
                        ui.label(format!("Si chiede al VIES di {}...", vat));
                    });
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Some(Outcome::Known(c)) if c.valid => {
                    ui.label(theme::medium(format!("{}  {} è iscritta al VIES", icon::CHECK_CIRCLE, vat)).color(POSITIVE));
                    ui.add_space(6.0);
                    if c.name.is_empty() && c.address.is_empty() {
                        ui.add(egui::Label::new("Quel paese non comunica nome e indirizzo.").wrap());
                    } else {
                        ui.add(egui::Label::new(theme::medium(&c.name)).wrap());
                        ui.add(egui::Label::new(&c.address).wrap());
                    }
                    if !c.receipt.is_empty() {
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(RichText::new(format!("Consultazione n. {}: è la prova del controllo e resta nella scheda.", c.receipt)).small().color(MUTED)).wrap());
                    }
                    if !self.filled.is_empty() {
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(format!("Nella scheda sono stati completati i campi vuoti: {}. Controllarli prima di salvare.", self.filled.join(" e "))).wrap());
                    }
                }
                Some(Outcome::Known(_)) => {
                    ui.label(theme::medium(format!("{}  {} non risulta iscritta al VIES", icon::WARNING_CIRCLE, vat)).color(WARNING));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new("Può essere scritta male, chiusa, oppure valida ma non abilitata agli scambi fra paesi europei. Finché non risulta iscritta, a questo cliente non si vende senza IVA come cessione intracomunitaria.").wrap());
                }
                Some(Outcome::Unchecked(why)) => {
                    ui.label(theme::medium(format!("{}  {} non è stata controllata", icon::WARNING_CIRCLE, vat)).color(NEGATIVE));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(format!("Non si sa se è iscritta: {}.", why)).wrap());
                }
            }
            ui.add_space(12.0);
            let text = if self.outcome.is_none() { "Annulla" } else { "Chiudi" };
            if theme::button(ui, icon::X, text).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                open = false;
            }
        });
        (open, changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{headless::Headless, parties, Ctx, Msgs};
    use openfatt_core::model::{DocKind, Document, PartyRole};
    use openfatt_store::{PartyFilter, Store};

    #[test]
    fn dalla_scheda_del_cliente_alla_fattura() {
        let store = Store::open_in_memory().unwrap();
        crate::demo::populate(&store).unwrap();
        let mut ui = Headless::new();
        let (mut msgs, mut nav) = (Msgs::default(), Vec::new());
        let mut st = parties::State::with_vies("iscritta");
        macro_rules! draw {
            () => {
                &mut |x: &egui::Context| {
                    egui::CentralPanel::default().show(x, |u| parties::show(u, &mut Ctx { store: &store, msgs: &mut msgs, nav: &mut nav }, &mut st, PartyRole::Customer));
                }
            };
        }
        // l'esito completa i campi vuoti e si salva con la scheda
        ui.settle(draw!());
        assert!(ui.shows("DE 123456789 è iscritta al VIES") && ui.shows("Consultazione n. WAPIAAAAZ1x2y3z4") && ui.shows("nome e indirizzo"));
        ui.click_on_top("\u{E4F6}Chiudi", draw!());
        ui.settle(draw!());
        assert!(!ui.shows("Consultazione n."));
        ui.click("  Salva", draw!());
        let find = |s: &Store| s.parties(&PartyFilter { search: "MUSTER".into(), ..Default::default() }).unwrap().pop().unwrap();
        let p = find(&store);
        assert_eq!((p.zip.as_str(), p.city.as_str(), p.country.as_str()), ("70565", "STUTTGART VAIHINGEN", "DE"));
        assert!(p.vies.as_ref().is_some_and(|c| c.valid && !c.receipt.is_empty()));

        // vendita senza IVA: con il controllo riuscito nessun avviso, altrimenti sì
        let vat = store.vat_codes().unwrap().into_iter().find(|v| v.code == "N3.2").unwrap();
        let plain = store.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap();
        let bill = |p: &Party, v: &openfatt_core::model::VatCode| {
            let mut d = Document::new(DocKind::Invoice);
            (d.party_id, d.party) = (Some(p.id), p.clone());
            d.lines.push(openfatt_core::model::DocLine { description: "Macchina".into(), qty: 1.into(), unit_price: 100.into(), vat: openfatt_core::model::VatRef::from_code(v), ..Default::default() });
            let id = store.save_document(&d).unwrap().id;
            store.issue_document(id).unwrap();
            let (_, issues) = crate::services::create_einvoice(&store, id).unwrap();
            issues.into_iter().find(|i| i.code == "GA-VIES").map(|i| i.message)
        };
        assert_eq!(bill(&p, &vat), None);
        let mut other = p.clone();
        other.vat_number = "987654321".into();
        let other = store.save_party(&other).unwrap();
        assert!(bill(&other, &vat).unwrap().contains("DE987654321 non è ancora stata controllata"));
        assert_eq!(bill(&other, &plain), None);
        let mut other = other;
        other.vies = Some(ViesCheck { number: "DE987654321".into(), at: chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap().and_hms_opt(9, 0, 0), ..Default::default() });
        let other = store.save_party(&other).unwrap();
        assert!(bill(&other, &vat).unwrap().contains("non risultava iscritta al controllo del 01/12/2026"));
    }

    #[test]
    fn pulsante_solo_per_le_partite_iva_europee() {
        let mut ui = Headless::new();
        let mut p = Party { vat_country: "IT".into(), vat_number: "12345678903".into(), ..Default::default() };
        let mut asked = None;
        for (country, number, want) in [("IT", "12345678903", false), ("CH", "CHE123456789", false), ("DE", "", false), ("DE", "123456789", true), ("IT", "DE123456789", true)] {
            (p.vat_country, p.vat_number) = (country.into(), number.into());
            ui.settle(&mut |x| {
                egui::CentralPanel::default().show(x, |u| asked = button(u, &p));
            });
            assert_eq!(ui.shows("VIES"), want, "{} {}", country, number);
        }
        ui.click("VIES", &mut |x| {
            egui::CentralPanel::default().show(x, |u| asked = asked.take().or(button(u, &p)));
        });
        assert_eq!(asked.unwrap().full(), "DE123456789");
    }
}
