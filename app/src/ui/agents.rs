//! Agenti e provvigioni: anagrafica, provvigioni maturate, insoluti e liquidazioni.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, RichText};
use openfatt_core::money::fmt_it_trim;
use openfatt_store::{Agent, CommissionRow};
use rust_decimal::Decimal;

use super::grid::{Col, Grid, Val};
use super::theme::{self, icon, Tone};
use super::widgets::{self, eur, GRAY, RED};
use super::{Ctx, Nav};

pub struct State {
    grid: Grid,
    selected: Option<i64>,
    editing: Option<Agent>,
    from: NaiveDate,
    to: NaiveDate,
    confirm_settle: bool,
    cat: (String, Decimal),
}

impl Default for State {
    fn default() -> Self {
        let today = chrono::Local::now().date_naive();
        State {
            grid: Grid::new("agente-provvigioni").empty("Nessuna provvigione nel periodo"), selected: None, editing: None, from: NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap(), to: today, confirm_settle: false, cat: (String::new(), Decimal::ZERO) }
    }
}

/// "Fattura n. 1" di "Fattura n. 1 del 18/09/2026": la data ha già la sua colonna.
fn short_title(r: &CommissionRow) -> &str {
    r.title.rsplit_once(" del ").map(|x| x.0).unwrap_or(&r.title)
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let today = chrono::Local::now().date_naive();
    theme::title_row(ui, &["Analisi"], "Agenti e provvigioni", None, |ui| {
        if theme::primary(ui, icon::PLUS, "Nuovo agente").clicked() {
            st.editing = Some(Agent::default());
        }
    });
    edit_window(ui, cx, st);
    let agents = cx.store.agents(true).unwrap_or_default();
    if agents.is_empty() {
        ui.label(RichText::new("Nessun agente. L'agente si indica nella scheda del cliente (passa da solo nei documenti) o direttamente nel documento.").color(GRAY));
        return;
    }
    if st.selected.is_none() {
        st.selected = agents.iter().find(|a| a.active).map(|a| a.id);
    }
    // nelle finestre strette l'elenco sta sopra: di fianco toglierebbe spazio alle provvigioni
    let narrow = ui.available_width() < 1000.0;
    let list = |ui: &mut egui::Ui, selected: &mut Option<i64>| {
        for a in &agents {
            let label = format!("{}  ·  {}%{}", a.name, fmt_it_trim(a.rate, 0, 2), if a.active { "" } else { "  (non attivo)" });
            if ui.selectable_label(*selected == Some(a.id), label).clicked() {
                *selected = Some(a.id);
            }
        }
    };
    if narrow {
        ui.horizontal_wrapped(|ui| list(ui, &mut st.selected));
        ui.add_space(6.0);
        detail(ui, cx, st, &agents, today);
        return;
    }
    ui.horizontal_top(|ui| {
        theme::card_frame().show(ui, |ui| ui.vertical(|ui| {
            ui.set_width(260.0);
            ui.label(theme::medium("Agenti"));
            list(ui, &mut st.selected);
        }));
        ui.add_space(12.0);
        ui.vertical(|ui| detail(ui, cx, st, &agents, today));
    });
}

/// Provvigioni dell'agente scelto nel periodo.
fn detail(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, agents: &[Agent], today: NaiveDate) {
    let Some(agent) = st.selected.and_then(|id| agents.iter().find(|a| a.id == id)).cloned() else {
        ui.label(RichText::new("Scegliere un agente.").color(GRAY));
        return;
    };
    ui.horizontal(|ui| {
        ui.label(theme::bold(&agent.name).size(20.0));
        theme::pill(ui, if agent.on_collected { "Sull'incassato" } else { "Sul fatturato" }, Tone::Neutral);
        if theme::button(ui, icon::PENCIL_SIMPLE, "Modifica").clicked() {
            st.editing = Some(agent.clone());
        }
    });
    ui.horizontal(|ui| {
        ui.label("Dal");
        let a = widgets::date_field(ui, "ag_from", &mut st.from);
        ui.label("al");
        let b = widgets::date_field(ui, "ag_to", &mut st.to);
        let _ = (a, b);
    });
    let (from, to) = (st.from, st.to);
    let (rows, rows_version) = super::memo(ui.ctx(), "commissions", cx.store.generation(), (agent.id, from, to, today), || cx.store.commissions(agent.id, from, to, today).unwrap_or_default());
    let tot = |f: fn(&CommissionRow) -> Decimal| -> Decimal { rows.iter().map(f).sum() };
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for (l, v) in [("Imponibile", tot(|r| r.base)), ("Provvigioni", tot(|r| r.commission)), ("Maturate", tot(|r| r.matured)), ("Già liquidate", tot(|r| r.settled)), ("Da liquidare", tot(|r| r.to_settle())), ("Insoluti dei clienti", tot(|r| r.overdue))] {
            theme::room_for(ui, 150.0);
            theme::card_frame().show(ui, |ui| {
                widgets::figure(ui, l, format!("€ {}", eur(v)), if l.starts_with("Insoluti") && v > Decimal::ZERO { RED } else { theme::INK });
            });
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let due = tot(|r| r.to_settle());
        if theme::primary_enabled(ui, !due.is_zero(), icon::CHECK, &format!("Liquida € {}", eur(due))).clicked() {
            st.confirm_settle = true;
        }
        if theme::button(ui, icon::FILE_PDF, "Estratto conto PDF").clicked() {
            match crate::reports::commissions_pdf(cx.store, &agent, st.from, st.to, &rows) {
                Ok(pdf) => {
                    if let Err(e) = crate::services::open_bytes(&format!("provvigioni_{}.pdf", agent.name.replace(' ', "_")), &pdf) {
                        cx.msgs.err(e);
                    }
                }
                Err(e) => cx.msgs.err(e),
            }
        }
        if theme::button(ui, icon::FILE_XLS, "Excel").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Excel", &["xlsx"]).set_file_name(format!("provvigioni_{}.xlsx", agent.name.replace(' ', "_"))).save_file() {
                cx.msgs.check(crate::reports::commissions_xlsx(&p, &agent, &rows), "Esportazione completata");
            }
        }
    });
    let open_req = std::cell::Cell::new(None);
    let open_ref = &open_req;
    let cols: Vec<Col<CommissionRow>> = vec![
        Col::new("date", "Data", 90.0, |r: &CommissionRow| Val::Date(Some(r.date))),
        Col::text("doc", "Documento", 150.0, |r: &CommissionRow| short_title(r).to_string()).render(move |ui: &mut egui::Ui, r: &CommissionRow| {
            if ui.link(short_title(r)).clicked() {
                open_ref.set(Some(r.document_id));
            }
        }),
        Col::text("party", "Cliente", 210.0, |r: &CommissionRow| r.party.clone()).group(),
        Col::money("base", "Imponibile", 90.0, |r: &CommissionRow| r.base).total(),
        Col::money("comm", "Provvigione", 90.0, |r: &CommissionRow| r.commission).total(),
        Col::new("collected", "Incassato %", 80.0, |r: &CommissionRow| Val::Num(r.collected * Decimal::ONE_HUNDRED, 0)).right(),
        Col::money("matured", "Maturata", 90.0, |r: &CommissionRow| r.matured).total(),
        Col::money("settled", "Liquidata", 90.0, |r: &CommissionRow| r.settled).total(),
        Col::money("overdue", "Insoluti", 90.0, |r: &CommissionRow| r.overdue).total(),
    ];
    super::theme::split_row(ui, "agents:134", |_| {}, |ui| {
            st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &rows, "Provvigioni");
        });
    // l'elenco arriva in fondo alla finestra; se ci sono liquidazioni lascia il posto per vederle
    let (settl, _) = super::memo(ui.ctx(), "liquidazioni_agente", cx.store.generation(), agent.id, || cx.store.settlements(agent.id).unwrap_or_default());
    let h = (ui.available_height() - if settl.is_empty() { 4.0 } else { 110.0 }).max(140.0);
    st.grid.version = rows_version;
    st.grid.show(ui, cx.store, &cols, &rows, |r| r.document_id, h, false, 22.0);
    if let Some(d) = open_req.get() {
        cx.nav.push(Nav::OpenDocument(d));
    }
    let mut ask = None;
    egui::ScrollArea::vertical().id_salt("comm").show(ui, |ui| {
        if !settl.is_empty() {
            ui.add_space(10.0);
            ui.label(theme::medium("Liquidazioni registrate"));
            for s in settl.iter().rev() {
                ui.horizontal(|ui| {
                    ui.label(format!("{} · periodo {} - {} · € {} · {}", widgets::moment(&s.created_at), s.date_from.map(|d| d.format("%d/%m/%Y").to_string()).unwrap_or_default(), s.date_to.map(|d| d.format("%d/%m/%Y").to_string()).unwrap_or_default(), eur(s.total), widgets::count(s.rows.len(), "documento", "documenti")));
                    if theme::row_button(ui, icon::TRASH, "Annulla la liquidazione").clicked() {
                        ask = Some((s.id, format!("Annullare la liquidazione di € {}? Le provvigioni di {} tornano da liquidare.", eur(s.total), widgets::count(s.rows.len(), "documento", "documenti"))));
                    }
                });
            }
        }
    });
    if let Some(id) = widgets::ask_first(ui.ctx(), "Annulla liquidazione", ask) {
        cx.msgs.check(cx.store.delete_settlement(id), "Liquidazione annullata");
    }
    if st.confirm_settle {
        match widgets::confirm(ui.ctx(), "Liquidazione provvigioni", "Registrare come liquidate le provvigioni maturate del periodo?") {
            Some(true) => {
                if let Some(s) = cx.msgs.check(cx.store.settle_commissions(agent.id, st.from, st.to, today), "") {
                    cx.msgs.ok(format!("Liquidate provvigioni per € {}", eur(s.total)));
                }
                st.confirm_settle = false;
            }
            Some(false) => st.confirm_settle = false,
            None => {}
        }
    }
}

fn edit_window(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let Some(a) = &mut st.editing else { return };
    let mut close = false;
    let mut ask = None;
    crate::ui::theme::window(if a.id == 0 { "Nuovo agente" } else { "Modifica agente" }).default_width(520.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
        egui::Grid::new("agent_form").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Nome");
            widgets::sized(ui, egui::TextEdit::singleline(&mut a.name), 280.0);
            ui.end_row();
            ui.label("Email");
            widgets::sized(ui, egui::TextEdit::singleline(&mut a.email), 280.0);
            ui.end_row();
            ui.label("Telefono");
            widgets::sized(ui, egui::TextEdit::singleline(&mut a.phone), 160.0);
            ui.end_row();
            ui.label("P.IVA / Cod. fiscale");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut a.vat_number), 120.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut a.tax_code), 160.0);
            });
            ui.end_row();
            ui.label("Provvigione %");
            widgets::dec_field(ui, "ag_rate", &mut a.rate, 70.0, 2);
            ui.end_row();
            ui.label("Maturazione");
            ui.horizontal(|ui| {
                theme::choice(ui, &mut a.on_collected, true, "sull'incassato");
                theme::choice(ui, &mut a.on_collected, false, "sul fatturato");
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut a.active, "Attivo");
            ui.end_row();
        });
        ui.label(RichText::new("Provvigioni per categoria di articoli (sostituiscono quella predefinita; la provvigione indicata nell'articolo o nella riga ha la precedenza)").small().color(GRAY));
        let mut remove = None;
        for (i, (c, r)) in a.category_rates.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("{}: {}%", c, fmt_it_trim(*r, 0, 2)));
                if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            a.category_rates.remove(i);
        }
        ui.horizontal(|ui| {
            widgets::sized(ui, egui::TextEdit::singleline(&mut st.cat.0).hint_text("categoria"), 160.0);
            widgets::dec_field(ui, "ag_cat_rate", &mut st.cat.1, 60.0, 2);
            if theme::button(ui, icon::PLUS, "Aggiungi").clicked() && !st.cat.0.trim().is_empty() {
                a.category_rates.push((st.cat.0.trim().to_string(), st.cat.1));
                st.cat = (String::new(), Decimal::ZERO);
            }
        });
        ui.label("Note");
        ui.add(egui::TextEdit::multiline(&mut a.notes).desired_rows(2).desired_width(f32::INFINITY));
        ui.separator();
        theme::footer(ui, |ui| {
            if theme::primary(ui, icon::CHECK, "Salva").clicked() {
                if let Some(saved) = cx.msgs.check(cx.store.save_agent(a), "Agente salvato") {
                    st.selected = Some(saved.id);
                    close = true;
                }
            }
            if a.id != 0 && theme::button(ui, icon::TRASH, "Elimina").clicked() {
                ask = Some((a.id, format!("Eliminare l'agente «{}»?", a.name)));
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if let Some(id) = widgets::ask_first(ui.ctx(), "Elimina agente", ask) {
        if cx.msgs.check(cx.store.delete_agent(id), "Agente eliminato").is_some() {
            st.selected = None;
            close = true;
        }
    }
    if close {
        st.editing = None;
    }
}
