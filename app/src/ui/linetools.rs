//! Strumenti sulle righe del documento: calcolo inverso, copia di righe da un altro
//! documento, ultimi prezzi praticati, confezioni, sconto merce, documenti ricorrenti
//! e allegati.

use eframe::egui::{self, RichText};
use openfatt_core::calc;
use openfatt_core::model::*;
use openfatt_core::money::{fmt_it_trim, parse_dec};
use openfatt_store::{DownPayment, LastPrice, Recurrence, Store};
use rust_decimal::Decimal;

use super::theme::{self, icon};
use super::widgets::{self, eur, GRAY};
use super::Msgs;

/// Dialogo di copia righe: documento scelto e righe spuntate.
#[derive(Default)]
pub struct CopyState {
    pub search: String,
    pub doc: Option<Document>,
    pub checked: Vec<bool>,
}

#[derive(Default)]
pub struct Tools {
    /// riga, totale desiderato, totale IVA inclusa
    pub reverse_line: Option<(usize, String, bool)>,
    pub target_total: Option<String>,
    pub copy: Option<CopyState>,
    pub last_prices: Option<(usize, Vec<LastPrice>)>,
    pub packs: Option<(usize, String)>,
    /// Riga con la quantità cambiata da un dialogo, e quella di prima: il documento ricalcola
    /// scaglioni e componenti.
    pub qty_changed: Option<(usize, Decimal)>,
    pub percent: Option<(String, String)>,
    pub recurring: Option<Recurrence>,
    pub attachments: Option<Attachments>,
    /// Note fissate al documento.
    pub pin_notes: Option<super::pinned::NotesDialog>,
    /// Cronologia delle modifiche.
    pub history: Option<super::history::Dialog>,
    /// Nota di credito: scelta della fattura da stornare (e delle righe).
    pub credit: Option<CopyState>,
    /// Fattura di saldo: fatture d'acconto da detrarre.
    pub down: Option<DownState>,
    /// Documenti in sospeso del cliente da includere (preventivi, ordini, DDT, acconti).
    pub include: Option<IncludeState>,
    /// Fattura d'acconto da un preventivo o un ordine: importo e se è una percentuale.
    pub down_payment: Option<(String, bool)>,
}

/// Dialogo "Includi documenti": documenti in sospeso del soggetto, con la spunta.
#[derive(Default)]
pub struct IncludeState {
    loaded: bool,
    list: Vec<openfatt_store::Includable>,
    checked: Vec<bool>,
    /// Fattura d'acconto: preventivo scelto, importo e se è una percentuale.
    chosen: Option<usize>,
    amount: String,
    percent: bool,
}

/// Dialogo delle fatture d'acconto da detrarre.
#[derive(Default)]
pub struct DownState {
    loaded: bool,
    list: Vec<DownPayment>,
    checked: Vec<bool>,
}

/// Esito di un dialogo che modifica le righe.
pub enum LineAction {
    None,
    Changed,
}

impl Tools {

    /// Mostra i dialoghi aperti. Restituisce Changed se il documento è stato modificato.
    pub fn show(&mut self, ctx: &egui::Context, store: &Store, msgs: &mut Msgs, doc: &mut Document) -> LineAction {
        let mut changed = false;
        changed |= self.reverse_line_dialog(ctx, doc, msgs);
        changed |= self.target_total_dialog(ctx, doc, msgs);
        changed |= self.include_dialog(ctx, store, doc, msgs);
        changed |= self.copy_dialog(ctx, store, doc, msgs);
        changed |= self.credit_dialog(ctx, store, doc, msgs);
        changed |= self.down_dialog(ctx, store, doc, msgs);
        changed |= self.last_prices_dialog(ctx, doc);
        changed |= self.packs_dialog(ctx, store, doc);
        changed |= self.percent_dialog(ctx, doc, msgs);
        self.recurring_dialog(ctx, store, msgs, doc);
        if let Some(a) = &mut self.attachments {
            if !a.show(ctx, store, msgs) {
                self.attachments = None;
            }
        }
        if let Some(n) = &mut self.pin_notes {
            if !n.show(ctx, store, msgs) {
                self.pin_notes = None;
            }
        }
        if changed {
            LineAction::Changed
        } else {
            LineAction::None
        }
    }

    fn reverse_line_dialog(&mut self, ctx: &egui::Context, doc: &mut Document, msgs: &mut Msgs) -> bool {
        let Some((i, target, with_vat)) = &mut self.reverse_line else { return false };
        let mut close = false;
        let mut changed = false;
        crate::ui::theme::window("Calcola il prezzo dal totale").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            let Some(l) = doc.lines.get(*i).cloned() else {
                close = true;
                return;
            };
            ui.label(RichText::new(format!("Riga {}: {}", *i + 1, widgets::truncate(&l.description, 50))).color(GRAY));
            ui.label(format!("Quantità {} · sconti {} · IVA {}", fmt_it_trim(l.qty, 0, 4), if l.discounts.is_empty() { "nessuno" } else { &l.discounts }, l.vat.label()));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Totale della riga desiderato");
                widgets::sized(ui, egui::TextEdit::singleline(target).hint_text("es. 100,00"), 110.0).request_focus();
            });
            ui.checkbox(with_vat, "Il totale comprende l'IVA");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let parsed = parse_dec(target);
                if theme::primary_enabled(ui, parsed.is_some(), icon::CALCULATOR, "Calcola il prezzo").clicked() {
                    if let Some(t) = parsed {
                        match calc::unit_price_for_total(t, l.qty, &l.discounts, l.vat.rate, *with_vat, doc.prices_include_vat) {
                            Some(p) => {
                                let l = &mut doc.lines[*i];
                                l.unit_price = p;
                                if l.product_id.is_some() {
                                    l.price_note = openfatt_core::pricing::PRICE_FROM_TOTAL.into();
                                }
                                msgs.ok(format!("Prezzo unitario {}", fmt_it_trim(p, 2, 6)));
                                changed = true;
                                close = true;
                            }
                            None => msgs.err("Impossibile calcolare: quantità zero o sconto del 100%"),
                        }
                    }
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.reverse_line = None;
        }
        changed
    }

    fn target_total_dialog(&mut self, ctx: &egui::Context, doc: &mut Document, msgs: &mut Msgs) -> bool {
        let Some(target) = &mut self.target_total else { return false };
        let mut close = false;
        let mut changed = false;
        crate::ui::theme::window("Porta il totale a...").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            let current = calc::compute(doc).map(|t| t.total).unwrap_or_default();
            ui.label(format!("Totale attuale IVA inclusa: € {}", eur(current)));
            ui.label(RichText::new("Si calcola lo sconto sul documento (o la maggiorazione, se il totale desiderato è più alto). Lo sconto documento attuale viene sostituito.").small().color(GRAY));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Totale desiderato IVA inclusa");
                widgets::sized(ui, egui::TextEdit::singleline(target), 110.0).request_focus();
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let parsed = parse_dec(target);
                if theme::primary_enabled(ui, parsed.is_some(), icon::CALCULATOR, "Applica").clicked() {
                    if let Some(t) = parsed {
                        match calc::discount_for_total(doc, t) {
                            Ok((d, got)) => {
                                doc.discount = if d.is_zero() { String::new() } else { fmt_it_trim(d, 0, 4).replace('.', "") };
                                if got == t {
                                    msgs.ok(format!("Sconto documento {}%: totale € {}", fmt_it_trim(d, 0, 4), eur(got)));
                                } else {
                                    msgs.warn(format!("Sconto {}%: il totale più vicino è € {} (arrotondamenti delle righe)", fmt_it_trim(d, 0, 4), eur(got)));
                                }
                                changed = true;
                                close = true;
                            }
                            Err(e) => msgs.err(e.0),
                        }
                    }
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.target_total = None;
        }
        changed
    }

    /// Documenti in sospeso del cliente o fornitore: si spuntano e si includono, con le righe
    /// collegate a quelle di origine e gli acconti detratti.
    fn include_dialog(&mut self, ctx: &egui::Context, store: &Store, doc: &mut Document, msgs: &mut Msgs) -> bool {
        let Some(st) = &mut self.include else { return false };
        let acconto = doc.kind == DocKind::DownPaymentInvoice;
        if !st.loaded {
            st.list = store.includable_documents(doc).unwrap_or_default();
            st.checked = vec![true; st.list.len()];
            // fattura d'acconto: un solo preventivo, proposto se è l'unico
            st.chosen = if st.list.len() == 1 { Some(0) } else { None };
            st.percent = false;
            st.loaded = true;
        }
        let mut close = false;
        let mut changed = false;
        let mut show_all = false;
        let who = if doc.kind.is_purchase() { "fornitore" } else { "cliente" };
        crate::ui::theme::window(format!("{}  Includi documenti", icon::FILE_PLUS)).default_width(620.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            if acconto {
                ui.label(RichText::new(format!("Preventivi e ordini di {}: si sceglie quello su cui è l'acconto e se ne indica l'importo. La riga sarà \"Acconto su preventivo n. ... del ...\"; nella fattura di saldo, scegliendo il preventivo, l'acconto si detrae da solo.", doc.party.display_name())).color(GRAY));
            } else {
                ui.label(RichText::new(format!("Documenti di {} ancora da riprendere in {}: le righe restano collegate al documento di origine, che risulta evaso; le fatture d'acconto si detraggono. Per un acconto su un preventivo si sceglie il preventivo, che porta con sé l'acconto.", doc.party.display_name(), doc.kind.label().to_lowercase())).color(GRAY));
            }
            ui.add_space(6.0);
            if st.list.is_empty() {
                ui.label(theme::medium(if acconto { format!("Nessun preventivo o ordine aperto per questo {}.", who) } else { format!("Nessun documento in sospeso per questo {}.", who) }));
            } else if acconto {
                for (i, x) in st.list.iter().enumerate() {
                    ui.horizontal(|ui| {
                        theme::choice(ui, &mut st.chosen, Some(i), theme::medium(x.title()));
                        ui.label(format!("€ {}", eur(x.total)));
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Acconto");
                    widgets::sized(ui, egui::TextEdit::singleline(&mut st.amount).hint_text("es. 5"), 90.0);
                    theme::choice(ui, &mut st.percent, false, "€ (imponibile)");
                    theme::choice(ui, &mut st.percent, true, "%");
                });
            } else {
                ui.horizontal(|ui| {
                    if ui.small_button("Tutti").clicked() {
                        st.checked.iter_mut().for_each(|c| *c = true);
                    }
                    if ui.small_button("Nessuno").clicked() {
                        st.checked.iter_mut().for_each(|c| *c = false);
                    }
                });
                egui::ScrollArea::vertical().id_salt("include_docs").max_height(360.0).show(ui, |ui| {
                    egui::Grid::new("include_grid").num_columns(3).striped(true).spacing([14.0, 6.0]).show(ui, |ui| {
                        for (i, x) in st.list.iter().enumerate() {
                            ui.checkbox(&mut st.checked[i], theme::medium(x.title()));
                            widgets::right(ui, format!("€ {}", eur(x.total)));
                            let what = match x.down_payment {
                                Some(r) if !x.note.is_empty() => format!("{}, da detrarre: € {}", x.note, eur(r)),
                                Some(r) => format!("acconto da detrarre: € {}", eur(r)),
                                None if x.partial => format!("{} ancora da riprendere (evaso in parte)", widgets::count(x.open_lines, "riga", "righe")),
                                None => format!("{} da riprendere", widgets::count(x.open_lines, "riga", "righe")),
                            };
                            ui.label(RichText::new(what).color(GRAY));
                            ui.end_row();
                        }
                    });
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if acconto {
                    let amount = parse_dec(&st.amount).filter(|v| *v > Decimal::ZERO);
                    if theme::primary_enabled(ui, st.chosen.is_some() && amount.is_some(), icon::HAND_COINS, "Crea l'acconto").clicked() {
                        if let (Some(i), Some(v)) = (st.chosen, amount) {
                            match store.fill_down_payment(doc, st.list[i].id, v, st.percent) {
                                Ok(()) => {
                                    msgs.ok(format!("Acconto su {}", st.list[i].title()));
                                    changed = true;
                                    close = true;
                                }
                                Err(e) => msgs.err(e.to_string()),
                            }
                        }
                    }
                    if theme::button(ui, icon::X, "Chiudi").clicked() {
                        close = true;
                    }
                    return;
                }
                let ids: Vec<i64> = st.list.iter().zip(st.checked.iter()).filter(|(_, c)| **c).map(|(x, _)| x.id).collect();
                if theme::primary_enabled(ui, !ids.is_empty(), icon::FILE_PLUS, &format!("Includi ({})", ids.len())).clicked() {
                    match store.include_documents(doc, &ids) {
                        Ok(rep) => {
                            msgs.ok(rep.text());
                            changed = true;
                            close = true;
                        }
                        Err(e) => msgs.err(e.to_string()),
                    }
                }
                if theme::button(ui, icon::MAGNIFYING_GLASS, "Cerca in tutti i documenti...").on_hover_text("Copia righe da qualsiasi documento dell'archivio").clicked() {
                    show_all = true;
                    close = true;
                }
                if theme::button(ui, icon::X, "Chiudi").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.include = None;
        }
        if show_all {
            self.copy = Some(Default::default());
        }
        changed
    }

    fn copy_dialog(&mut self, ctx: &egui::Context, store: &Store, doc: &mut Document, msgs: &mut Msgs) -> bool {
        let Some(cs) = &mut self.copy else { return false };
        let mut close = false;
        let mut changed = false;
        crate::ui::theme::window("Copia righe da un altro documento").default_width(720.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Cerca");
                widgets::sized(ui, egui::TextEdit::singleline(&mut cs.search).hint_text("\"fattura 3\", cliente, articolo, importo"), 260.0);
            });
            ui.add_space(4.0);
            theme::columns(ui, 2, |cols| {
                egui::ScrollArea::vertical().id_salt("copy_docs").max_height(360.0).show(&mut cols[0], |ui| {
                    // si rilegge solo quando cambia la ricerca o l'archivio, non a ogni disegno
                    let search = super::settled(ctx, "copia_righe", &cs.search);
                    let (list, _) = super::memo(ctx, "copia_righe", store.generation(), search.clone(), || {
                        store.documents(&openfatt_store::DocFilter { search: search.clone(), limit: Some(81), ..Default::default() }).unwrap_or_default()
                    });
                    for d in list.iter().filter(|d| d.id != doc.id).take(80) {
                        let sel = cs.doc.as_ref().map(|x| x.id) == Some(d.id);
                        let who = if d.party_name.is_empty() { String::new() } else { format!(" · {}", widgets::truncate(&d.party_name, 28)) };
                        let label = format!("{} {} · {}{}", d.kind.label(), d.number_label, d.date.format("%d/%m/%Y"), who);
                        if ui.selectable_label(sel, label).clicked() {
                            if let Ok(full) = store.document(d.id) {
                                cs.checked = vec![true; full.lines.len()];
                                cs.doc = Some(full);
                            }
                        }
                    }
                });
                let ui = &mut cols[1];
                match &cs.doc {
                    None => {
                        ui.label(RichText::new("Scegliere un documento a sinistra").color(GRAY));
                    }
                    Some(src) => {
                        ui.horizontal(|ui| {
                            if ui.small_button("Tutte").clicked() {
                                cs.checked.iter_mut().for_each(|c| *c = true);
                            }
                            if ui.small_button("Nessuna").clicked() {
                                cs.checked.iter_mut().for_each(|c| *c = false);
                            }
                        });
                        egui::ScrollArea::vertical().id_salt("copy_lines").max_height(330.0).show(ui, |ui| {
                            for (i, l) in src.lines.iter().enumerate() {
                                let t = match l.kind {
                                    LineKind::Item => format!("{} x {}  € {}", fmt_it_trim(l.qty, 0, 3), widgets::truncate(&l.description, 40), eur(l.unit_price)),
                                    LineKind::Text => format!("(testo) {}", widgets::truncate(&l.description, 50)),
                                    LineKind::Subtotal => "(subtotale)".into(),
                                };
                                ui.checkbox(&mut cs.checked[i], t);
                            }
                        });
                    }
                }
            });
            ui.add_space(6.0);
            // fattura d'acconto in una fattura: va detratta, non copiata
            let down = cs.doc.as_ref().filter(|s| s.kind == DocKind::DownPaymentInvoice && openfatt_store::can_deduct_down_payments(doc.kind)).map(|s| s.id);
            // fattura in una nota di credito: si cita come fattura stornata
            let credited = cs.doc.as_ref().filter(|s| openfatt_store::creditable_kinds(doc.kind).contains(&s.kind)).map(|s| s.id);
            if down.is_some() {
                ui.label(RichText::new("Fattura d'acconto: nella fattura di saldo si detrae, con il riferimento alla fattura d'acconto e gli importi in negativo.").color(GRAY));
            } else if credited.is_some() {
                ui.label(RichText::new("Le righe spuntate si stornano e la fattura viene citata nella nota di credito (anche nella fattura elettronica).").color(GRAY));
            }
            theme::footer(ui, |ui| {
                let n = cs.checked.iter().filter(|c| **c).count();
                if let Some(id) = down {
                    if theme::primary(ui, icon::MINUS_CIRCLE, "Detrai l'acconto").clicked() && msgs.check(store.deduct_down_payments(doc, &[id]), "Acconto detratto").is_some() {
                        changed = true;
                        close = true;
                    }
                }
                if let (Some(id), false) = (credited, close) {
                    if theme::primary_enabled(ui, n > 0, icon::ARROW_U_UP_LEFT, &format!("Storna {}", widgets::count(n, "riga", "righe"))).clicked() {
                        let idx: Vec<usize> = cs.checked.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i).collect();
                        if msgs.check(store.credit_invoice(doc, id, Some(&idx)), "Righe stornate").is_some() {
                            changed = true;
                            close = true;
                        }
                    }
                } else if !close && theme::button_enabled(ui, cs.doc.is_some() && n > 0, icon::COPY, &format!("Copia {}", widgets::count(n, "riga", "righe"))).clicked() {
                    // documento che questo può evadere (preventivo, ordine, DDT, arrivo dello
                    // stesso soggetto): le righe restano collegate, come con "Includi documenti",
                    // così non si scarica due volte e l'origine risulta evasa
                    let linkable = cs.doc.as_ref().filter(|s| openfatt_store::source_kinds(doc.kind).contains(&s.kind) && (doc.party_id.is_none() || s.party_id == doc.party_id));
                    if let Some(src) = linkable {
                        let idx: Vec<usize> = cs.checked.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i).collect();
                        match store.include_lines(doc, src.id, &idx) {
                            Ok(k) => {
                                msgs.ok(match k {
                                    1 => format!("1 riga ripresa da {}, collegata al documento di origine", src.title()),
                                    k => format!("{} righe riprese da {}, collegate al documento di origine", k, src.title()),
                                });
                                changed = true;
                                close = true;
                            }
                            Err(e) => msgs.err(e.to_string()),
                        }
                    } else if let Some(src) = &cs.doc {
                        let purchase_to_sale = src.kind.is_purchase() != doc.kind.is_purchase();
                        for (l, _) in src.lines.iter().zip(cs.checked.iter()).filter(|(_, c)| **c) {
                            let mut c = openfatt_store::copy_line(l);
                            // da acquisto a vendita (o viceversa) il prezzo segue l'articolo
                            if purchase_to_sale {
                                if let Some(p) = l.product_id.and_then(|id| store.product(id).ok().flatten()) {
                                    c.unit_price = if doc.kind.is_purchase() { p.cost } else { p.price };
                                    c.discounts.clear();
                                    c.code = p.code.clone();
                                }
                            }
                            if src.prices_include_vat != doc.prices_include_vat && c.kind == LineKind::Item {
                                let m = Decimal::ONE + c.vat.rate / Decimal::ONE_HUNDRED;
                                c.unit_price = openfatt_core::money::round_dp(if doc.prices_include_vat { c.unit_price * m } else { c.unit_price / m }, 6);
                            }
                            doc.lines.push(c);
                        }
                        msgs.ok(format!("{} da {}", widgets::count(n, "riga copiata", "righe copiate"), src.title()));
                        changed = true;
                        close = true;
                    }
                }
                if theme::button(ui, icon::X, "Chiudi").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.copy = None;
        }
        changed
    }

    /// Nota di credito: fattura da stornare, tutta, solo alcune righe o solo come riferimento.
    fn credit_dialog(&mut self, ctx: &egui::Context, store: &Store, doc: &mut Document, msgs: &mut Msgs) -> bool {
        let Some(cs) = &mut self.credit else { return false };
        let mut close = false;
        let mut changed = false;
        let purchase = doc.kind.is_purchase();
        let who = if purchase { "fornitore" } else { "cliente" };
        crate::ui::theme::window("Fattura da stornare").default_width(780.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(RichText::new(match doc.party_id {
                Some(_) => format!("Fatture emesse di {}", doc.party.display_name()),
                None => format!("Fatture di tutti: il {} della nota di credito sarà quello della fattura scelta", who),
            }).color(GRAY));
            ui.horizontal(|ui| {
                ui.label("Cerca");
                widgets::sized(ui, egui::TextEdit::singleline(&mut cs.search).hint_text(format!("numero, {} o descrizione", who)), 260.0);
            });
            ui.add_space(4.0);
            theme::columns(ui, 2, |cols| {
                egui::ScrollArea::vertical().id_salt("credit_docs").max_height(360.0).show(&mut cols[0], |ui| {
                    let search = super::settled(ctx, "credit_search", &cs.search);
                    let (list, _) = super::memo(ctx, "creditable_docs", store.generation(), (doc.kind, doc.party_id, search.clone()), || store.creditable_documents(doc.kind, doc.party_id, &search).unwrap_or_default());
                    if list.is_empty() {
                        ui.label(RichText::new("Nessuna fattura emessa").color(GRAY));
                    }
                    for d in list.iter() {
                        let sel = cs.doc.as_ref().map(|x| x.id) == Some(d.id);
                        let number = if purchase && !d.external_number.trim().is_empty() { d.external_number.trim().to_string() } else { d.number_label.clone() };
                        let cited = doc.related.iter().any(|r| r.kind == "FATTURA" && r.number.trim() == number && r.date == Some(d.date));
                        let mut label = format!("{} {} · {} · € {}", d.kind.label(), number, d.date.format("%d/%m/%Y"), eur(d.total));
                        if doc.party_id.is_none() {
                            label.push_str(&format!(" · {}", widgets::truncate(&d.party_name, 24)));
                        }
                        if cited {
                            label.push_str("  (già citata)");
                        }
                        if ui.selectable_label(sel, label).clicked() {
                            if let Ok(full) = store.document(d.id) {
                                cs.checked = vec![true; full.lines.len()];
                                cs.doc = Some(full);
                            }
                        }
                    }
                });
                let ui = &mut cols[1];
                match &cs.doc {
                    None => {
                        ui.label(RichText::new("Scegliere la fattura a sinistra").color(GRAY));
                    }
                    Some(src) => {
                        ui.label(theme::medium(src.title()));
                        ui.horizontal(|ui| {
                            if ui.small_button("Tutte").clicked() {
                                cs.checked.iter_mut().for_each(|c| *c = true);
                            }
                            if ui.small_button("Nessuna").clicked() {
                                cs.checked.iter_mut().for_each(|c| *c = false);
                            }
                        });
                        egui::ScrollArea::vertical().id_salt("credit_lines").max_height(310.0).show(ui, |ui| {
                            for (i, l) in src.lines.iter().enumerate() {
                                let t = match l.kind {
                                    LineKind::Item => format!("{} x {}  € {}", fmt_it_trim(l.qty, 0, 3), widgets::truncate(&l.description, 40), eur(l.unit_price)),
                                    LineKind::Text => format!("(testo) {}", widgets::truncate(&l.description, 50)),
                                    LineKind::Subtotal => "(subtotale)".into(),
                                };
                                ui.checkbox(&mut cs.checked[i], t);
                            }
                        });
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let id = cs.doc.as_ref().map(|d| d.id);
                let n = cs.checked.iter().filter(|c| **c).count();
                let all = cs.doc.as_ref().map(|d| cs.checked.len() == d.lines.len() && cs.checked.iter().all(|c| *c)).unwrap_or(false);
                let mut pick: Option<Option<Vec<usize>>> = None;
                if theme::primary_enabled(ui, id.is_some() && n > 0, icon::ARROW_U_UP_LEFT, if all { "Storna tutta la fattura".to_string() } else { format!("Storna {}", widgets::count(n, "riga", "righe")) }.as_str())
                    .on_hover_text("Si aggiunge il riferimento alla fattura (DatiFattureCollegate), la riga \"Storno fattura n. ... del ...\" e le righe spuntate: quantità e prezzi si possono poi correggere")
                    .clicked()
                {
                    pick = Some(if all { None } else { Some(cs.checked.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i).collect()) });
                }
                if theme::button_enabled(ui, id.is_some(), icon::LINK, "Solo riferimento").on_hover_text("Per una rettifica di prezzo o uno sconto: la fattura viene citata, le righe si scrivono a mano").clicked() {
                    pick = Some(Some(Vec::new()));
                }
                if let (Some(sel), Some(id)) = (pick, id) {
                    if msgs.check(store.credit_invoice(doc, id, sel.as_deref()), "Fattura da stornare indicata").is_some() {
                        changed = true;
                        close = true;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, icon::X, "Chiudi").clicked() {
                        close = true;
                    }
                });
            });
        });
        if close {
            self.credit = None;
        }
        changed
    }

    /// Fattura di saldo: fatture d'acconto del cliente da detrarre.
    fn down_dialog(&mut self, ctx: &egui::Context, store: &Store, doc: &mut Document, msgs: &mut Msgs) -> bool {
        let Some(ds) = &mut self.down else { return false };
        if !ds.loaded {
            ds.loaded = true;
            if let Some(p) = doc.party_id {
                let here: Vec<i64> = doc.lines.iter().filter_map(openfatt_store::deducted_down_payment).collect();
                ds.list = store.open_down_payments(p, doc.id).unwrap_or_default().into_iter().filter(|d| !here.contains(&d.id)).collect();
                ds.checked = vec![true; ds.list.len()];
            }
        }
        let mut close = false;
        let mut changed = false;
        crate::ui::theme::window("Detrai fatture d'acconto").default_width(640.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            if doc.party_id.is_none() {
                ui.label(RichText::new("Scegliere prima il cliente della fattura di saldo.").color(GRAY));
            } else if ds.list.is_empty() {
                ui.label(RichText::new(format!("Nessuna fattura d'acconto da detrarre per {}", doc.party.display_name())).color(GRAY));
            } else {
                ui.label(RichText::new("Per ogni acconto spuntato si aggiunge il riferimento alla fattura d'acconto (anche nella fattura elettronica) e una riga con l'imponibile in negativo per ogni aliquota: il totale da pagare diventa il saldo.").color(GRAY));
                ui.add_space(6.0);
                egui::Grid::new("down_grid").striped(true).num_columns(7).spacing([14.0, 4.0]).show(ui, |ui| {
                    widgets::heads(ui, &["", "Fattura d'acconto", ">Imponibile", ">Totale", ">Già detratto", ">Da detrarre"]);
                    for (i, d) in ds.list.iter().enumerate() {
                        ui.checkbox(&mut ds.checked[i], "");
                        ui.label(format!("n. {} del {}", d.number_label, d.date.format("%d/%m/%Y")));
                        widgets::right(ui, format!("€ {}", eur(d.taxable)));
                        widgets::right(ui, format!("€ {}", eur(d.total)));
                        widgets::right(ui, if d.deducted.is_zero() { "-".to_string() } else { format!("€ {}", eur(d.deducted)) });
                        widgets::right(ui, theme::medium(format!("€ {}", eur(d.residual))));
                        ui.end_row();
                    }
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ds.list.is_empty() {
                    if theme::button(ui, icon::X, "Chiudi").clicked() {
                        close = true;
                    }
                    return;
                }
                let ids: Vec<i64> = ds.list.iter().zip(ds.checked.iter()).filter(|(_, c)| **c).map(|(d, _)| d.id).collect();
                let total: Decimal = ds.list.iter().zip(ds.checked.iter()).filter(|(_, c)| **c).map(|(d, _)| d.residual).sum();
                let label = if ids.len() == 1 { format!("Detrai l'acconto (€ {})", eur(total)) } else { format!("Detrai {} acconti (€ {})", ids.len(), eur(total)) };
                if theme::primary_enabled(ui, !ids.is_empty(), icon::MINUS_CIRCLE, &label).clicked() && msgs.check(store.deduct_down_payments(doc, &ids), "Acconti detratti").is_some() {
                    changed = true;
                    close = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, icon::X, "Chiudi").clicked() {
                        close = true;
                    }
                });
            });
        });
        if close {
            self.down = None;
        }
        changed
    }

    fn last_prices_dialog(&mut self, ctx: &egui::Context, doc: &mut Document) -> bool {
        let Some((i, list)) = &self.last_prices else { return false };
        let i = *i;
        let mut close = false;
        let mut changed = false;
        crate::ui::theme::window("Ultimi prezzi praticati").default_width(560.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            if list.is_empty() {
                ui.label(RichText::new("Nessun documento emesso con questo articolo per il soggetto.").color(GRAY));
            }
            egui::Grid::new("lp").striped(true).num_columns(7).spacing([16.0, 4.0]).show(ui, |ui| {
                if !list.is_empty() {
                    widgets::heads(ui, &["Documento", ">Quantità", ">Prezzo", "Sconti", ">Netto", ""]);
                }
                for lp in list {
                    ui.label(&lp.title);
                    widgets::right(ui, fmt_it_trim(lp.qty, 0, 3));
                    widgets::right(ui, format!("{}{}", fmt_it_trim(lp.unit_price, 2, 6), if lp.prices_include_vat { " ivato" } else { "" }));
                    ui.label(if lp.discounts.is_empty() { "-".to_string() } else { lp.discounts.clone() });
                    widgets::right(ui, theme::medium(fmt_it_trim(lp.net, 2, 4)));
                    if ui.button("Usa").clicked() {
                        if let Some(l) = doc.lines.get_mut(i) {
                            let m = Decimal::ONE + l.vat.rate / Decimal::ONE_HUNDRED;
                            l.unit_price = match (lp.prices_include_vat, doc.prices_include_vat) {
                                (true, false) => openfatt_core::money::round_dp(lp.unit_price / m, 6),
                                (false, true) => openfatt_core::money::round_dp(lp.unit_price * m, 6),
                                _ => lp.unit_price,
                            };
                            l.discounts = lp.discounts.clone();
                            l.price_note = openfatt_core::pricing::last_price_note(lp.date);
                            changed = true;
                        }
                        close = true;
                    }
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            if theme::button(ui, icon::X, "Chiudi").clicked() {
                close = true;
            }
        });
        if close {
            self.last_prices = None;
        }
        changed
    }

    fn packs_dialog(&mut self, ctx: &egui::Context, store: &Store, doc: &mut Document) -> bool {
        let Some((i, text)) = &mut self.packs else { return false };
        let i = *i;
        let mut close = false;
        let mut changed = false;
        let product = doc.lines.get(i).and_then(|l| l.product_id).and_then(|id| store.product(id).ok().flatten());
        let size = product.as_ref().map(|p| p.pack_size).unwrap_or_default();
        crate::ui::theme::window("Quantità a confezioni").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            match &product {
                Some(p) if !size.is_zero() => {
                    let unit = if p.pack_unit.is_empty() { "confezioni".to_string() } else { p.pack_unit.clone() };
                    ui.label(format!("{}: {} {} per {}", p.description, fmt_it_trim(size, 0, 3), p.unit, unit));
                    ui.horizontal(|ui| {
                        ui.label(format!("Numero di {}", unit));
                        widgets::sized(ui, egui::TextEdit::singleline(text), 80.0).request_focus();
                        if let Some(n) = parse_dec(text) {
                            ui.label(RichText::new(format!("= {} {}", fmt_it_trim(n * size, 0, 3), p.unit)).color(GRAY));
                        }
                    });
                    ui.horizontal(|ui| {
                        if theme::primary_enabled(ui, parse_dec(text).is_some(), icon::CHECK, "Applica").clicked() {
                            if let (Some(n), Some(l)) = (parse_dec(text), doc.lines.get_mut(i)) {
                                l.packs = Some(n);
                                self.qty_changed = Some((i, l.qty));
                                l.qty = n * size;
                                changed = true;
                            }
                            close = true;
                        }
                        if theme::button(ui, icon::X, "Annulla").clicked() {
                            close = true;
                        }
                    });
                }
                _ => {
                    ui.label("L'articolo non ha i pezzi per confezione: indicarli nella scheda articolo.");
                    if theme::button(ui, icon::X, "Chiudi").clicked() {
                        close = true;
                    }
                }
            }
        });
        if close {
            self.packs = None;
        }
        changed
    }

    fn percent_dialog(&mut self, ctx: &egui::Context, doc: &mut Document, msgs: &mut Msgs) -> bool {
        let Some((desc, pct)) = &mut self.percent else { return false };
        let mut close = false;
        let mut changed = false;
        crate::ui::theme::window("Riga calcolata").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(RichText::new("L'importo è una percentuale della somma delle righe precedenti e si aggiorna da solo (spese di trasporto, imballo, contributi...).").small().color(GRAY));
            egui::Grid::new("pct").num_columns(2).show(ui, |ui| {
                ui.label("Descrizione");
                widgets::sized(ui, egui::TextEdit::singleline(desc), 260.0);
                ui.end_row();
                ui.label("Percentuale");
                widgets::sized(ui, egui::TextEdit::singleline(pct).hint_text("es. 3"), 70.0);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                let p = parse_dec(pct);
                if theme::primary_enabled(ui, p.is_some() && !desc.trim().is_empty(), icon::PLUS, "Aggiungi").clicked() {
                    let vat = doc.lines.iter().rev().find(|l| l.kind == LineKind::Item).map(|l| l.vat.clone()).unwrap_or_default();
                    doc.lines.push(DocLine { description: desc.trim().to_string(), calc_percent: p, vat, qty: Decimal::ONE, ..Default::default() });
                    msgs.ok("Riga calcolata aggiunta");
                    changed = true;
                    close = true;
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.percent = None;
        }
        changed
    }

    fn recurring_dialog(&mut self, ctx: &egui::Context, store: &Store, msgs: &mut Msgs, doc: &Document) {
        let Some(r) = &mut self.recurring else { return };
        let mut close = false;
        let mut ask = None;
        crate::ui::theme::window("Documento ricorrente").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(RichText::new("Questo documento resta in bozza come modello: alle date previste se ne crea una copia. Nelle descrizioni si possono usare {mese}, {anno} e {periodo}.").small().color(GRAY));
            ui.add_space(4.0);
            egui::Grid::new("rec").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Descrizione");
                widgets::sized(ui, egui::TextEdit::singleline(&mut r.description), 260.0);
                ui.end_row();
                ui.label("Ogni");
                egui::ComboBox::from_id_salt("rec_every").selected_text(every_label(r.every_months)).show_ui(ui, |ui| {
                    for m in [1, 2, 3, 4, 6, 12] {
                        ui.selectable_value(&mut r.every_months, m, every_label(m));
                    }
                });
                ui.end_row();
                ui.label("Prossimo documento");
                widgets::date_field(ui, "rec_next", &mut r.next_date);
                ui.end_row();
                ui.label("Fino al");
                widgets::opt_date_field(ui, "rec_end", &mut r.end_date);
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut r.issue, "Emetti subito i documenti generati");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut r.active, "Attivo");
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if theme::primary_enabled(ui, doc.id != 0 && doc.status == DocStatus::Draft, icon::CHECK, "Salva").clicked() {
                    r.template_id = doc.id;
                    if msgs.check(store.save_recurrence(r), "Documento ricorrente salvato").is_some() {
                        close = true;
                    }
                }
                if r.id != 0 && theme::button(ui, icon::TRASH, "Elimina la ricorrenza").clicked() {
                    ask = Some((r.id, "Eliminare la ricorrenza? Il documento modello e quelli già generati restano.".to_string()));
                }
                if theme::button(ui, icon::X, "Chiudi").clicked() {
                    close = true;
                }
            });
            if doc.id == 0 || doc.status != DocStatus::Draft {
                ui.label(RichText::new("Salvare il documento in bozza prima di renderlo ricorrente.").color(super::widgets::ORANGE));
            }
        });
        if let Some(id) = widgets::ask_first(ctx, "Elimina ricorrenza", ask) {
            close |= msgs.check(store.delete_recurrence(id), "Ricorrenza eliminata").is_some();
        }
        if close {
            self.recurring = None;
        }
    }
}

pub fn every_label(m: u32) -> String {
    match m {
        1 => "mese".into(),
        2 => "2 mesi (bimestrale)".into(),
        3 => "3 mesi (trimestrale)".into(),
        6 => "6 mesi (semestrale)".into(),
        12 => "anno".into(),
        n => format!("{} mesi", n),
    }
}

/// Finestra degli allegati di un documento, soggetto o articolo.
pub struct Attachments {
    pub entity: String,
    pub id: i64,
    pub title: String,
}

impl Attachments {
    pub fn new(entity: &str, id: i64, title: impl Into<String>) -> Self {
        Attachments { entity: entity.into(), id, title: title.into() }
    }

    /// Restituisce false quando la finestra va chiusa.
    pub fn show(&mut self, ctx: &egui::Context, store: &Store, msgs: &mut Msgs) -> bool {
        let mut open = true;
        let mut ask = None;
        crate::ui::theme::window(format!("Allegati - {}", self.title)).default_width(520.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            let list = store.attachments(&self.entity, self.id).unwrap_or_default();
            if list.is_empty() {
                ui.label(RichText::new("Nessun allegato. Si possono allegare PDF, immagini e documenti acquisiti con lo scanner.").color(GRAY));
            }
            egui::Grid::new("att").striped(true).num_columns(4).spacing([10.0, 4.0]).show(ui, |ui| {
                for a in &list {
                    ui.label(widgets::truncate(&a.name, 40));
                    ui.label(RichText::new(format!("{} kB", (a.size + 1023) / 1024)).color(GRAY));
                    if ui.small_button("Apri").clicked() {
                        if let Ok((name, data)) = store.attachment_content(a.id) {
                            if let Err(e) = crate::services::open_untrusted(&name, &data) {
                                msgs.err(e);
                            }
                        }
                    }
                    if theme::row_button(ui, icon::TRASH, "Elimina l'allegato").clicked() {
                        ask = Some((a.id, format!("Eliminare l'allegato «{}»? Non si potrà recuperare.", a.name)));
                    }
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::PAPERCLIP, "Aggiungi file...").clicked() {
                    if let Some(files) = rfd::FileDialog::new().add_filter("Documenti e immagini", &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "xml", "p7m", "txt", "csv", "docx", "xlsx"]).pick_files() {
                        for f in files {
                            match std::fs::read(&f) {
                                Ok(data) => {
                                    let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "allegato".into());
                                    msgs.check(store.add_attachment(&self.entity, self.id, &name, &data), &format!("{} allegato", name));
                                }
                                Err(e) => msgs.err(e.to_string()),
                            }
                        }
                    }
                }
                if theme::button(ui, icon::SCAN, "Da scanner...").on_hover_text("Apre l'acquisizione immagini di Windows; poi si allega il file salvato").clicked() {
                    // Acquisizione fax e scanner di Windows: il file acquisito si allega con "Aggiungi file"
                    let _ = std::process::Command::new("wfs.exe").spawn().or_else(|_| std::process::Command::new("mspaint.exe").spawn());
                    msgs.ok("Acquisire il documento e salvarlo, poi allegarlo con \"Aggiungi file\"");
                }
                if theme::button(ui, icon::X, "Chiudi").clicked() {
                    open = false;
                }
            });
        });
        if let Some(id) = widgets::ask_first(ctx, "Elimina allegato", ask) {
            msgs.check(store.delete_attachment(id), "Allegato eliminato");
        }
        open
    }
}
