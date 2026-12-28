//! Statistiche di vendita e acquisto, confronto con l'anno precedente e flussi di cassa previsti.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, RichText};
use openfatt_core::money::fmt_it_trim;
use openfatt_store::{FlowRow, StatBy, StatRow};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;

use super::grid::{right_cell, Col, Grid, Val};
use super::quick::Ref;
use super::theme::{self, icon};
use super::widgets::{self, eur, GRAY, RED};
use super::Ctx;

pub struct State {
    by: StatBy,
    from: NaiveDate,
    to: NaiveDate,
    year: i32,
    months: Option<(u64, i32, Vec<(u32, Decimal, Decimal)>)>,
    flows: Option<(u64, Vec<FlowRow>)>,
    tab: u8,
    grid: Grid,
    pub forecast: super::forecast::State,
    codes: super::Cache<(), std::collections::HashMap<String, i64>>,
}

impl State {
    /// Statistiche su una scheda precisa.
    pub fn on_tab(tab: u8) -> Self {
        State { tab, ..Default::default() }
    }
}

impl Default for State {
    fn default() -> Self {
        let today = chrono::Local::now().date_naive();
        State { by: StatBy::Customer, from: NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap(), to: today, year: today.year(), months: None, flows: None, tab: 0, grid: Grid::new("statistiche").empty("Nessun documento nel periodo"), forecast: Default::default(), codes: Default::default() }
    }
}

fn by_label(b: StatBy) -> &'static str {
    match b {
        StatBy::Month => "Mese",
        StatBy::Customer => "Cliente",
        StatBy::Product => "Articolo",
        StatBy::Category => "Categoria",
        StatBy::Agent => "Agente",
        StatBy::Supplier => "Fornitore (acquisti)",
        StatBy::Project => "Commessa",
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let gen = cx.store.generation();
    theme::title_row(ui, &["Analisi"], "Statistiche e flussi", None, |_| {});
    ui.horizontal(|ui| {
        for (i, t) in ["Andamento mensile", "Vendite per voce", "Flussi di cassa previsti", "Previsione di liquidità"].iter().enumerate() {
            if ui.selectable_label(st.tab == i as u8, *t).clicked() {
                st.tab = i as u8;
            }
        }
    });
    ui.add_space(8.0);
    match st.tab {
        0 => monthly(ui, cx, st, gen),
        1 => breakdown(ui, cx, st, gen),
        2 => flows(ui, cx, st, gen),
        _ => super::forecast::show(ui, cx, &mut st.forecast),
    }
}

/// Importo senza decimali, per la scala dei grafici.
fn whole(v: f64) -> String {
    format!("€ {}", openfatt_core::money::fmt_it(Decimal::from_f64_retain(v).unwrap_or_default(), 0))
}

fn amount(ui: &mut egui::Ui, v: Decimal, color: egui::Color32) {
    widgets::right(ui, RichText::new(eur(v)).color(color));
}

fn change(ui: &mut egui::Ui, now: Decimal, before: Decimal) {
    right_cell(ui, |ui| {
        if before.is_zero() {
            ui.label(theme::muted("-"));
            return;
        }
        let v = (now - before) / before.abs() * Decimal::ONE_HUNDRED;
        ui.label(RichText::new(format!("{}{}%", if v > Decimal::ZERO { "+" } else { "" }, fmt_it_trim(v, 0, 1))).color(if v < Decimal::ZERO { RED } else { theme::POSITIVE }));
    });
}

fn monthly(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, gen: u64) {
    ui.horizontal(|ui| {
        ui.label("Anno");
        widgets::year_field(ui, &mut st.year);
    });
    ui.add_space(4.0);
    if st.months.as_ref().map(|(g, y, _)| *g != gen || *y != st.year).unwrap_or(true) {
        st.months = Some((gen, st.year, cx.store.sales_by_month(st.year).unwrap_or_default()));
    }
    let data = st.months.as_ref().map(|(_, _, d)| d.clone()).unwrap_or_default();
    let names = openfatt_core::calendar::MONTHS_SHORT;
    let labels: Vec<String> = data.iter().map(|d| names[(d.0 - 1) as usize].to_string()).collect();
    let cur: Vec<f64> = data.iter().map(|d| d.1.to_f64().unwrap_or(0.0)).collect();
    let tot: Decimal = data.iter().map(|d| d.1).sum();
    let prev: Decimal = data.iter().map(|d| d.2).sum();
    let today = chrono::Local::now().date_naive();
    let now = (st.year == today.year()).then_some(today.month0() as usize);
    let year = st.year;
    egui::ScrollArea::vertical().id_salt("months_scroll").auto_shrink([false, false]).show(ui, |ui| {
        theme::main_and_side(ui, 400.0, 560.0, |ui, part| {
            if part == 0 {
                theme::card(ui, &format!("Venduto {}", year), |ui| {
                    ui.label(RichText::new(format!("€ {} · anno precedente € {}", eur(tot), eur(prev))).color(GRAY));
                }, |ui| {
                    ui.label(theme::muted("Imponibile, al netto delle note di credito").size(12.5));
                    ui.add_space(4.0);
                    theme::bar_chart(ui, &labels, &cur, now, 262.0, whole);
                });
                return;
            }
            theme::card(ui, "Mese per mese", |_| {}, |ui| {
                egui::Grid::new("months").striped(true).num_columns(5).spacing([14.0, 4.0]).min_col_width(68.0).show(ui, |ui| {
                    widgets::heads(ui, &["Mese", &format!(">{}", year), &format!(">{}", year - 1), ">Variazione"]);
                    for (m, a, b) in &data {
                        ui.label(openfatt_core::calendar::capital(openfatt_core::calendar::MONTHS[(*m - 1) as usize]));
                        amount(ui, *a, theme::INK);
                        amount(ui, *b, GRAY);
                        change(ui, *a, *b);
                        ui.end_row();
                    }
                    ui.label(theme::medium("Totale"));
                    amount(ui, tot, theme::INK);
                    amount(ui, prev, GRAY);
                    change(ui, tot, prev);
                    ui.end_row();
                });
            });
        });
    });
}

fn breakdown(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, gen: u64) {
    ui.horizontal(|ui| {
        ui.label("Per");
        egui::ComboBox::from_id_salt("stat_by").selected_text(by_label(st.by)).show_ui(ui, |ui| {
            for b in [StatBy::Customer, StatBy::Product, StatBy::Category, StatBy::Agent, StatBy::Month, StatBy::Supplier, StatBy::Project] {
                ui.selectable_value(&mut st.by, b, by_label(b));
            }
        });
        ui.label("dal");
        widgets::date_field(ui, "st_from", &mut st.from);
        ui.label("al");
        widgets::date_field(ui, "st_to", &mut st.to);
    });
    let (by, from, to) = (st.by, st.from, st.to);
    let (rows, rows_version) = super::memo(ui.ctx(), "statistics", gen, (format!("{:?}", by), from, to), || cx.store.statistics(by, from, to).unwrap_or_default());
    let total: Decimal = rows.iter().map(|r| r.revenue).sum();
    let margin: Decimal = rows.iter().map(|r| r.margin()).sum();
    ui.add_space(4.0);
    let top: Vec<(String, f64)> = rows.iter().filter(|r| r.revenue > Decimal::ZERO).take(if ui.ctx().screen_rect().height() < 700.0 { 5 } else { 8 }).map(|r| (r.label.clone(), r.revenue.to_f64().unwrap_or(0.0))).collect();
    let bought = st.by == StatBy::Supplier;
    let title = format!("{} per {}", if bought { "Acquistato" } else { "Venduto" }, by_label(st.by).split(" (").next().unwrap_or_default().to_lowercase());
    let sum = if bought { format!("Totale € {}", eur(total)) } else { format!("Totale € {} · margine stimato € {}", eur(total), eur(margin)) };
    theme::card(ui, &title, |ui| {
        if theme::button(ui, icon::FILE_XLS, "Excel").on_hover_text("La statistica del periodo in un foglio di Excel").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Excel", &["xlsx"]).set_file_name("statistica.xlsx").save_file() {
                let title = format!("Statistica per {} dal {} al {}", by_label(st.by).to_lowercase(), st.from.format("%d/%m/%Y"), st.to.format("%d/%m/%Y"));
                cx.msgs.check(crate::reports::stats_xlsx(&p, &title, &rows), "Esportazione completata");
            }
        }
        ui.label(theme::medium(&sum));
    }, |ui| {
        if st.by == StatBy::Month {
            let months: Vec<&StatRow> = rows.iter().rev().take(24).rev().collect();
            let labels: Vec<String> = months.iter().map(|r| r.label.clone()).collect();
            let values: Vec<f64> = months.iter().map(|r| r.revenue.to_f64().unwrap_or(0.0)).collect();
            theme::bar_chart(ui, &labels, &values, None, 160.0, whole);
        } else if top.is_empty() {
            ui.label(theme::muted("Nessun documento nel periodo"));
        } else {
            theme::ranking(ui, &top, whole);
        }
    });
    ui.add_space(6.0);
    let by = st.by;
    let codes_rc = st.codes.get(cx.store.generation(), &(), || cx.store.products("", true).unwrap_or_default().into_iter().map(|p| (p.code, p.id)).collect());
    let codes: &std::collections::HashMap<String, i64> = &codes_rc;
    let abc_rc = std::rc::Rc::new(openfatt_store::abc_classes(&rows));
    let abc = abc_rc.clone();
    let abc2 = abc_rc.clone();
    let pareto = matches!(by, StatBy::Customer | StatBy::Product | StatBy::Category | StatBy::Supplier);
    let mut cols: Vec<Col<StatRow>> = vec![
        Col::text("label", by_label(by), 320.0, |r: &StatRow| r.label.clone()).opens(move |r: &StatRow| match by {
            StatBy::Customer | StatBy::Supplier => r.key.parse().ok().map(Ref::Party),
            StatBy::Product => codes.get(&r.key).copied().map(Ref::Product),
            _ => None,
        }),
        Col::new("qty", "Quantità", 90.0, |r: &StatRow| Val::Num(r.qty, 2)).right().total(),
        Col::money("revenue", if by == StatBy::Supplier { "Acquistato" } else { "Venduto" }, 110.0, |r: &StatRow| r.revenue).total(),
        Col::money("cost", "Costo", 100.0, |r: &StatRow| r.cost).total(),
        Col::money("margin", "Margine", 100.0, |r: &StatRow| r.margin()).total(),
        Col::new("margin_pct", "Margine %", 80.0, |r: &StatRow| r.margin_pct().map(|m| Val::Num(m, 1)).unwrap_or(Val::Text(String::new()))).right(),
        Col::new("docs", "Documenti", 80.0, |r: &StatRow| Val::Num(Decimal::from(r.documents as i64), 0)).right(),
    ];
    if pareto {
        cols.push(Col::text("abc", "Classe ABC", 80.0, move |r: &StatRow| abc.get(&r.key).map(|x| x.0.to_string()).unwrap_or_default()).group());
        cols.push(Col::new("abc_cum", "Cumulato %", 90.0, move |r: &StatRow| abc2.get(&r.key).map(|x| Val::Num(x.1, 1)).unwrap_or(Val::Text(String::new()))).right());
    }
    theme::split_row(ui, "stats:179", |ui| {
        if pareto && !rows.is_empty() {
            let count = |c: char| abc_rc.values().filter(|(x, _)| *x == c).count();
            ui.label(RichText::new(format!("Analisi ABC: {} in classe A (80% del valore), {} in B (fino al 95%), {} in C.", count('A'), count('B'), count('C'))).color(GRAY));
        }
    }, |ui| st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &rows, "Statistiche"));
    let h = ui.available_height() - 4.0;
    st.grid.version = rows_version;
    st.grid.show(ui, cx.store, &cols, &rows, |r| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        r.key.hash(&mut h);
        (h.finish() >> 1) as i64
    }, h, false, 22.0);
}

fn flows(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, gen: u64) {
    let today = chrono::Local::now().date_naive();
    if st.flows.as_ref().map(|(g, _)| *g != gen).unwrap_or(true) {
        st.flows = Some((gen, cx.store.cash_flow(today, 12).unwrap_or_default()));
    }
    let rows = st.flows.as_ref().map(|(_, r)| r.clone()).unwrap_or_default();
    let balance: Decimal = cx.store.account_balances().unwrap_or_default().iter().map(|b| b.balance).sum();
    ui.label(RichText::new(format!("Incassi e pagamenti attesi dallo scadenzario, a partire dal saldo attuale di cassa e banche (€ {}). Le scadenze già passate e non saldate sono nel primo mese come arretrati.", eur(balance))).color(GRAY));
    ui.add_space(6.0);
    let labels: Vec<String> = rows.iter().map(|r| r.month.clone()).collect();
    let mut running = balance;
    let mut series = Vec::new();
    for r in &rows {
        running += r.incoming + r.overdue_in - r.outgoing - r.overdue_out;
        series.push(running);
    }
    egui::ScrollArea::vertical().id_salt("flows_scroll").auto_shrink([false, false]).show(ui, |ui| {
        theme::main_and_side(ui, 660.0, 480.0, |ui, part| {
            if part == 0 {
                theme::card(ui, "Saldo previsto a fine mese", |_| {}, |ui| {
                    let values: Vec<f64> = series.iter().map(|v| v.to_f64().unwrap_or(0.0)).collect();
                    theme::bar_chart(ui, &labels, &values, None, 262.0, whole);
                });
                return;
            }
            theme::card(ui, "Entrate e uscite attese", |_| {}, |ui| {
                egui::Grid::new("flows").striped(true).num_columns(7).spacing([14.0, 4.0]).min_col_width(74.0).show(ui, |ui| {
                    widgets::heads(ui, &["Mese", ">Da incassare", ">Da pagare", ">Arretrati attivi", ">Arretrati passivi", ">Saldo previsto"]);
                    let or_gray = |v: Decimal| if v.is_zero() { GRAY } else { RED };
                    for (r, saldo) in rows.iter().zip(&series) {
                        ui.label(&r.month);
                        amount(ui, r.incoming, theme::INK);
                        amount(ui, r.outgoing, theme::INK);
                        amount(ui, r.overdue_in, or_gray(r.overdue_in));
                        amount(ui, r.overdue_out, or_gray(r.overdue_out));
                        amount(ui, *saldo, if *saldo < Decimal::ZERO { RED } else { theme::INK });
                        ui.end_row();
                    }
                });
            });
        });
    });
}
