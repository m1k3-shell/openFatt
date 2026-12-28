//! Conservazione digitale delle fatture elettroniche e ordini NSO della Pubblica Amministrazione.

use std::collections::HashMap;

use chrono::Datelike;
use eframe::egui;

use super::theme::{self, icon, Tone};
use super::widgets::{count, moment, year_field};
use super::{Ctx, Nav};

pub struct State {
    year: i32,
    /// Riferimento della ricevuta del conservatore, per ogni pacchetto da consegnare.
    notes: HashMap<i64, String>,
    settings: Option<openfatt_store::ConservationSettings>,
}

impl Default for State {
    fn default() -> Self {
        State { year: chrono::Local::now().date_naive().year() - 1, notes: HashMap::new(), settings: None }
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    theme::title_row(ui, &["Fattura elettronica"], "Conservazione e ordini NSO", None, |_| {});
    theme::side_by_side(ui, 460.0, |ui, part| {
        if part == 0 {
            theme::card(ui, "Conservazione digitale", |_| {}, |ui| packages(ui, cx, st));
            ui.add_space(8.0);
            theme::card(ui, "Pacchetti preparati", |_| {}, |ui| records(ui, cx, st));
        } else {
            theme::card(ui, "Ordini NSO della Pubblica Amministrazione", |_| {}, |ui| orders(ui, cx));
        }
    });
}

fn packages(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    ui.label("La conservazione a norma la fa un conservatore. Il servizio gratuito dell'Agenzia delle Entrate (Fatture e Corrispettivi, previa adesione) conserva le fatture passate dallo SdI; in alternativa si consegna il pacchetto annuale al conservatore scelto.");
    ui.add_space(2.0);
    ui.label(theme::muted("Il pacchetto contiene le fatture emesse e ricevute (anche firmate), le ricevute dello SdI, l'indice con i metadati e le impronte SHA-256."));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label("Anno");
        year_field(ui, &mut st.year);
        if theme::primary(ui, icon::ARCHIVE, "Prepara il pacchetto...").clicked() {
            match cx.store.conservation_package(st.year) {
                Ok(p) => {
                    if let Some(path) = rfd::FileDialog::new().add_filter("ZIP", &["zip"]).set_file_name(&p.file_name).save_file() {
                        match std::fs::write(&path, &p.zip) {
                            Ok(_) => cx.msgs.ok(format!("Pacchetto con {} salvato in {}", count(p.count, "fattura", "fatture"), path.display())),
                            Err(e) => cx.msgs.err(e.to_string()),
                        }
                    }
                }
                Err(e) => cx.msgs.err(e.to_string()),
            }
        }
        if theme::button(ui, icon::SEAL_CHECK, "Verifica pacchetto...").on_hover_text("Ricontrolla le impronte SHA-256 di un pacchetto già salvato").clicked() {
            if let Some(path) = rfd::FileDialog::new().add_filter("ZIP", &["zip"]).pick_file() {
                match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| openfatt_store::verify_conservation_package(&b).map_err(|e| e.to_string())) {
                    Ok(c) if c.problems.is_empty() => cx.msgs.ok(format!("Pacchetto integro: {} file su {} con l'impronta dell'indice", c.ok, c.files)),
                    Ok(c) => cx.msgs.err(format!("Pacchetto alterato o incompleto: {}", c.problems.join("; "))),
                    Err(e) => cx.msgs.err(e),
                }
            }
        }
        if theme::button(ui, icon::USER, "Responsabile e conservatore...").clicked() {
            st.settings = Some(cx.store.conservation_settings().unwrap_or_default());
        }
    });
    let Some(s) = st.settings.as_mut() else { return };
    let mut close = false;
    ui.add_space(8.0);
    theme::rule(ui);
    ui.add_space(8.0);
    egui::Grid::new("cons_set").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        for (label, v, hint) in [
            ("Responsabile della conservazione", &mut s.responsible, "nome e cognome"),
            ("Delegato", &mut s.delegate, ""),
            ("Conservatore", &mut s.conservator, "Agenzia delle Entrate o conservatore scelto"),
            ("Contratto / adesione", &mut s.contract, "riferimento"),
            ("Copie conservate in", &mut s.storage, "es. NAS ufficio e disco esterno"),
        ] {
            ui.label(label);
            super::widgets::sized(ui, egui::TextEdit::singleline(v).hint_text(hint), 280.0);
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    ui.label(theme::muted("Compaiono nell'indice del pacchetto e nella bozza del manuale della conservazione inclusa nel pacchetto."));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if theme::primary(ui, icon::CHECK, "Salva").clicked() && cx.msgs.check(cx.store.set_conservation_settings(s), "Dati della conservazione salvati").is_some() {
            close = true;
        }
        if theme::button(ui, icon::X, "Chiudi").clicked() {
            close = true;
        }
    });
    if close {
        st.settings = None;
    }
}

/// I pacchetti già preparati: quando, con quante fatture e se sono arrivati al conservatore.
fn records(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let (list, _) = super::memo(ui.ctx(), "conservation", cx.store.generation(), (), || cx.store.conservation_records().unwrap_or_default());
    if list.is_empty() {
        ui.label(theme::muted("Ancora nessuno. Ogni pacchetto preparato resta in questo elenco, con lo stato della consegna."));
        return;
    }
    egui::Grid::new("cons_records").num_columns(4).striped(true).spacing([14.0, 6.0]).show(ui, |ui| {
        super::widgets::heads(ui, &["Anno", ">Fatture", "Preparato il", "Consegna al conservatore"]);
        for r in list.iter().take(12) {
            ui.label(r.year.to_string()).on_hover_text(format!("{}\nSHA-256 {}", r.file_name, r.hash));
            super::widgets::right(ui, r.count.to_string());
            ui.label(moment(&r.created_at));
            ui.horizontal(|ui| {
                if r.status == "CONSEGNATO" {
                    theme::pill(ui, "Consegnato", Tone::Positive);
                    ui.add(egui::Label::new(theme::muted(&r.note)).truncate());
                    return;
                }
                theme::pill(ui, "Da consegnare", Tone::Warning);
                let note = st.notes.entry(r.id).or_default();
                super::widgets::sized(ui, egui::TextEdit::singleline(note).hint_text("rif. ricevuta"), 110.0);
                if theme::row_button(ui, icon::CHECK, "Segna come consegnato").clicked() && cx.msgs.check(cx.store.mark_conservation_delivered(r.id, note.trim()), "Pacchetto segnato come consegnato").is_some() {
                    st.notes.remove(&r.id);
                }
            });
            ui.end_row();
        }
    });
}

fn orders(ui: &mut egui::Ui, cx: &mut Ctx) {
    ui.label("Gli ordini elettronici degli enti del Servizio sanitario arrivano dal Nodo di Smistamento degli Ordini tramite un intermediario PEPPOL, in formato UBL. Importato il file XML, l'ordine diventa un ordine cliente; la fattura che lo evade riporta la tripletta ID, data e #punto ordinante# in DatiOrdineAcquisto, come richiesto per il pagamento.");
    ui.add_space(6.0);
    if theme::primary(ui, icon::FILE_ARROW_DOWN, "Importa un ordine NSO (XML)...").clicked() {
        if let Some(files) = rfd::FileDialog::new().add_filter("Ordine UBL", &["xml"]).pick_files() {
            let mut last = None;
            for f in files {
                let r = std::fs::read(&f).map_err(|e| e.to_string()).and_then(|b| openfatt_interop::nso::parse_order(&openfatt_interop::csv::decode(&b)));
                match r {
                    Ok(o) => {
                        if let Some(d) = cx.msgs.check(cx.store.import_nso_order(&o), "") {
                            cx.msgs.ok(format!("Ordine NSO {} del {} importato ({})", o.id, o.issue_date.map(|d| d.format("%d/%m/%Y").to_string()).unwrap_or_default(), count(o.lines.len(), "riga", "righe")));
                            last = Some(d.id);
                        }
                    }
                    Err(e) => cx.msgs.err(format!("{}: {}", f.display(), e)),
                }
            }
            if let Some(id) = last {
                cx.nav.push(Nav::OpenDocument(id));
            }
        }
    }
    ui.add_space(6.0);
    ui.label(theme::muted("Per un ordine ricevuto fuori dal NSO (email, telefono) l'ente può chiedere \"#NO#\" nel campo Commessa/Convenzione dei riferimenti dell'ordine."));
}

#[cfg(test)]
mod tests {
    use super::super::headless::Headless;
    use super::*;

    /// Il riferimento della ricevuta scritto per un pacchetto resta di quel pacchetto.
    #[test]
    fn una_ricevuta_per_pacchetto() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        let xml = include_bytes!("../../../specs/esempi/IT01234567890_FPR01.xml");
        let f = openfatt_fatturapa::parse::parse_bytes(xml).unwrap();
        let received = chrono::Local::now().naive_local();
        s.import_incoming_at("IT01234567890_FPR01.xml", xml, None, &f, "1", Some(received)).unwrap().unwrap();
        let year = f.bodies[0].dati_generali.documento.data.unwrap().year();
        for _ in 0..2 {
            s.conservation_package(year).unwrap();
        }
        let ids: Vec<i64> = s.conservation_records().unwrap().iter().map(|r| r.id).collect();
        assert_eq!(ids.len(), 2);
        let (mut ui, mut msgs, mut nav, mut st) = (Headless::new(), super::super::Msgs::default(), Vec::new(), State::default());
        macro_rules! draw {
            () => {
                &mut |x: &egui::Context| {
                    theme::install(x);
                    egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &mut st));
                }
            };
        }
        ui.settle(draw!());
        // il primo campo è quello della prima riga
        ui.click("rif. ricevuta", draw!());
        ui.type_text("RdV 2026/15", draw!());
        assert!(ui.shows("rif. ricevuta"), "l'altro campo resta vuoto");
        ui.click(icon::CHECK, draw!());
        let got = s.conservation_records().unwrap();
        assert_eq!(got.iter().map(|r| (r.status.as_str(), r.note.as_str())).filter(|x| x.0 == "CONSEGNATO").collect::<Vec<_>>(), [("CONSEGNATO", "RdV 2026/15")]);
        assert_eq!(got.iter().filter(|r| r.note.is_empty()).count(), 1);
    }
}
