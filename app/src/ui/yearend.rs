//! Operazioni di fine anno: controlli, inventario al 31/12, copia di sicurezza e chiusura.

use chrono::Datelike;
use eframe::egui::{self, RichText};
use openfatt_store::YearCheck;

use super::theme::{self, icon, Tone};
use super::widgets::{self, eur, GRAY, ORANGE, RED};
use super::Ctx;

pub struct State {
    year: i32,
    check: Option<YearCheck>,
    confirm: bool,
    reopen: Option<i32>,
    fresh: (bool, bool, bool),
    reports: Option<Vec<openfatt_store::ScheduledReport>>,
}

impl Default for State {
    fn default() -> Self {
        let t = chrono::Local::now().date_naive();
        // a inizio anno si chiude l'anno precedente
        State { year: if t.month() <= 6 { t.year() - 1 } else { t.year() }, check: None, confirm: false, reopen: None, fresh: (true, true, true), reports: None }
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    theme::title_row(ui, &["Sistema"], "Operazioni di fine anno", None, |ui| {
        if theme::button(ui, icon::STETHOSCOPE, "Controllo dell'archivio").on_hover_text("Cerca numeri mancanti, consegne non fatturate, scadenze che non tornano: conviene farlo prima di chiudere l'anno").clicked() {
            cx.nav.push(super::Nav::Go(super::Screen::Extra(super::business::Extra::Checkup)));
        }
    });
    ui.label(RichText::new("La numerazione dei documenti riparte da sola con il nuovo anno; giacenze, scadenzario e saldi di cassa proseguono senza riporti. La chiusura fa una copia di sicurezza dell'archivio e blocca i documenti dell'anno, che restano consultabili.").color(GRAY));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Anno");
        if super::widgets::year_field(ui, &mut st.year) {
            st.check = None;
        }
        if theme::button(ui, icon::LIST_CHECKS, "Esegui i controlli").clicked() {
            st.check = cx.msgs.check(cx.store.year_check(st.year), "");
        }
    });
    let closed = cx.store.closed_years().unwrap_or_default();
    if closed.contains(&st.year) {
        ui.horizontal(|ui| {
            theme::pill(ui, &format!("Anno {} chiuso", st.year), Tone::Positive);
            if let Ok(Some(c)) = cx.store.year_closure(st.year) {
                ui.label(RichText::new(format!("il {} · copia: {}", widgets::moment(&c.closed_at), c.backup)).color(GRAY));
            }
            if theme::button(ui, icon::LOCK_SIMPLE_OPEN, "Riapri l'anno").clicked() {
                st.reopen = Some(st.year);
            }
        });
    }
    if st.check.is_none() {
        st.check = cx.store.year_check(st.year).ok();
    }
    let Some(c) = st.check.clone() else { return };
    ui.add_space(8.0);
    egui::ScrollArea::vertical().id_salt("ye").show(ui, |ui| {
        theme::card(ui, "Controlli", |_| {}, |ui| {
            let line = |ui: &mut egui::Ui, ok: bool, blocking: bool, text: String, items: &[String]| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if ok { icon::CHECK_CIRCLE } else { icon::WARNING }).color(if ok { theme::POSITIVE } else if blocking { RED } else { ORANGE }).size(18.0));
                    ui.label(text);
                });
                if !items.is_empty() {
                    egui::CollapsingHeader::new(format!("vedi ({})", items.len())).id_salt(items[0].clone()).show(ui, |ui| {
                        for i in items.iter().take(200) {
                            ui.label(RichText::new(i).small().color(GRAY));
                        }
                    });
                }
            };
            // «2 documenti in bozza: emetterli», o la frase di quando è tutto a posto
            let found = |n: usize, fine: &str, one: &str, many: &str| match n {
                0 => fine.to_string(),
                1 => format!("1 {}", one),
                n => format!("{} {}", n, many),
            };
            let n = c.drafts.len();
            line(ui, n == 0, true, found(n, "Nessun documento fiscale in bozza", "documento fiscale in bozza: emetterlo o eliminarlo", "documenti fiscali in bozza: emetterli o eliminarli"), &c.drafts);
            let n = c.rejected.len();
            line(ui, n == 0, true, found(n, "Nessuna fattura elettronica scartata", "fattura elettronica scartata", "fatture elettroniche scartate"), &c.rejected);
            let n = c.not_sent.len();
            line(ui, n == 0, false, found(n, "Tutte le fatture sono state trasmesse allo SdI", "fattura non ancora trasmessa allo SdI", "fatture non ancora trasmesse allo SdI"), &c.not_sent);
            let n = c.retail_pending;
            line(ui, n == 0, false, found(n, "Tutte le vendite al banco hanno il documento commerciale", "vendita al banco senza documento commerciale", "vendite al banco senza documento commerciale"), &[]);
            let n = c.open_inventories;
            line(ui, n == 0, true, found(n, "Nessun inventario aperto", "inventario fisico aperto: chiuderlo o applicarlo", "inventari fisici aperti: chiuderli o applicarli"), &[]);
            let n = c.negative_stock.len();
            line(ui, n == 0, false, found(n, "Nessuna giacenza negativa al 31/12", "articolo con giacenza negativa al 31/12", "articoli con giacenza negativa al 31/12"), &c.negative_stock);
        });
        ui.add_space(8.0);
        theme::card(ui, &format!("Situazione al 31/12/{}", st.year), |_| {}, |ui| {
            egui::Grid::new("ye_sum").num_columns(4).spacing([24.0, 5.0]).show(ui, |ui| {
                for (name, v, note) in [
                    ("Valore del magazzino al costo", c.stock_value, widgets::count(c.stock_items, "articolo", "articoli")),
                    ("Crediti verso clienti aperti", c.open_receivables, String::new()),
                    ("Debiti verso fornitori aperti", c.open_payables, String::new()),
                ] {
                    ui.label(name);
                    widgets::right(ui, theme::medium(format!("€ {}", eur(v))));
                    ui.label(theme::muted(note));
                    ui.end_row();
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if theme::button(ui, icon::FILE_PDF, "Inventario al 31/12 (PDF)").on_hover_text("Elenco valorizzato per il libro degli inventari").clicked() {
                    match crate::reports::inventory_valuation_pdf(cx.store, st.year).and_then(|pdf| crate::services::open_bytes(&format!("inventario_{}.pdf", st.year), &pdf)) {
                        Ok(_) => {}
                        Err(e) => cx.msgs.err(e),
                    }
                }
                if theme::button(ui, icon::FILE_XLS, "Excel").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Excel", &["xlsx"]).set_file_name(format!("inventario_{}.xlsx", st.year)).save_file() {
                        cx.msgs.check(crate::reports::inventory_valuation_xlsx(cx.store, st.year, &p), "Esportazione completata");
                    }
                }
            });
        });
        ui.add_space(8.0);
        let block = c.blocking();
        if !closed.contains(&st.year) {
            ui.horizontal(|ui| {
                if theme::primary_enabled(ui, block.is_empty(), icon::LOCK_SIMPLE, &format!("Chiudi l'anno {}", st.year)).clicked() {
                    st.confirm = true;
                }
                if !block.is_empty() {
                    ui.label(RichText::new(format!("Prima: {}", block.join("; "))).color(RED));
                }
            });
        }
    });
    if st.confirm {
        match widgets::confirm(ui.ctx(), "Chiusura dell'anno", &format!("Fare la copia di sicurezza e bloccare i documenti del {}? L'anno si potrà riaprire.", st.year)) {
            Some(true) => {
                st.confirm = false;
                let name = format!("{}_chiusura_{}.gadb", crate::config::copy_name(cx.store.path()).unwrap_or_else(|| "archivio".into()), st.year);
                let dir = crate::config::backup_dir();
                if let Some(c) = cx.msgs.check(cx.store.close_year(st.year, &dir.join(name)), "") {
                    cx.msgs.ok(format!("Anno {} chiuso; copia di sicurezza in {}", c.year, c.backup));
                }
            }
            Some(false) => st.confirm = false,
            None => {}
        }
    }
    ui.add_space(10.0);
    fresh_and_reports(ui, cx, st);
    if let Some(y) = st.reopen {
        match widgets::confirm(ui.ctx(), "Riapri l'anno", &format!("Riaprire il {}? I documenti tornano modificabili.", y)) {
            Some(true) => {
                cx.msgs.check(cx.store.reopen_year(y), "Anno riaperto");
                st.reopen = None;
            }
            Some(false) => st.reopen = None,
            None => {}
        }
    }
}

/// Archivio pulito per ripartire e report programmati.
fn fresh_and_reports(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    theme::columns(ui, 2, |cols| {
        theme::card(&mut cols[0], "Archivio pulito", |_| {}, |ui| {
            ui.label(RichText::new("Un nuovo archivio con clienti, fornitori, articoli, listini, impostazioni e utenti, ma senza documenti né movimenti: per ricominciare da zero o separare gli anni. Questo archivio resta com'è.").color(GRAY));
            ui.checkbox(&mut st.fresh.0, "Giacenze di magazzino come carico iniziale");
            ui.checkbox(&mut st.fresh.1, "Saldi di cassa e banche come saldo iniziale");
            ui.checkbox(&mut st.fresh.2, "Tieni gli utenti e le password");
            if theme::button(ui, icon::FILE_PLUS, "Crea archivio pulito...").clicked() {
                let start = chrono::NaiveDate::from_ymd_opt(st.year + 1, 1, 1).unwrap_or_else(|| chrono::Local::now().date_naive());
                if let Some(p) = rfd::FileDialog::new().add_filter("Archivio openFatt", &["gadb"]).set_directory(crate::config::documents_dir()).set_file_name(format!("Archivio {}.gadb", st.year + 1)).save_file() {
                    let o = openfatt_store::FreshOptions { start, opening_stock: st.fresh.0, opening_balances: st.fresh.1, keep_users: st.fresh.2 };
                    match cx.store.create_fresh_archive(&p, &o) {
                        Ok(r) => {
                            cx.msgs.info_dialog(
                                "Archivio pulito creato",
                                format!(
                                    "{}\n\nClienti e fornitori: {}\nArticoli: {}\nGiacenze iniziali: {}\nSaldi iniziali al {}: {}{}\n\nSi apre da Archivi > Apri un altro archivio.",
                                    p.display(),
                                    r.parties,
                                    r.products,
                                    r.stock_rows,
                                    start.format("%d/%m/%Y"),
                                    r.balances,
                                    match r.open_dues {
                                        0 => String::new(),
                                        1 => "\n\nUna scadenza ancora aperta resta in questo archivio: incassarla qui.".to_string(),
                                        n => format!("\n\n{} scadenze ancora aperte restano in questo archivio: incassarle qui.", n),
                                    }
                                ),
                            );
                        }
                        Err(e) => cx.msgs.err(e.to_string()),
                    }
                }
            }
        });
        theme::card(&mut cols[1], "Report programmati", |_| {}, |ui| {
            ui.label(RichText::new("All'apertura dell'archivio si preparano da soli nella cartella scelta, sul periodo appena chiuso (settimana o mese).").color(GRAY));
            let list = st.reports.get_or_insert_with(|| cx.store.scheduled_reports().unwrap_or_default());
            let mut save = false;
            let mut remove = None;
            for (i, r) in list.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    save |= ui.checkbox(&mut r.enabled, "").changed();
                    egui::ComboBox::from_id_salt(("rep_kind", i)).width(250.0).selected_text(r.kind.label()).show_ui(ui, |ui| {
                        for k in openfatt_store::ReportKind::ALL {
                            save |= ui.selectable_value(&mut r.kind, k, k.label()).changed();
                        }
                    });
                    egui::ComboBox::from_id_salt(("rep_every", i)).width(90.0).selected_text(if r.every == openfatt_store::Every::Weekly { "ogni settimana" } else { "ogni mese" }).show_ui(ui, |ui| {
                        save |= ui.selectable_value(&mut r.every, openfatt_store::Every::Weekly, "ogni settimana").changed();
                        save |= ui.selectable_value(&mut r.every, openfatt_store::Every::Monthly, "ogni mese").changed();
                    });
                    if theme::button(ui, icon::FOLDER_OPEN, &if r.folder.is_empty() { "Cartella...".to_string() } else { widgets::truncate(&r.folder, 28) }).on_hover_text(&r.folder).clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            r.folder = d.display().to_string();
                            save = true;
                        }
                    }
                    if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                        remove = Some(i);
                    }
                });
                if let Some(d) = r.last_period_end {
                    ui.label(RichText::new(format!("    ultimo periodo preparato: fino al {}", d.format("%d/%m/%Y"))).small().color(GRAY));
                }
            }
            if let Some(i) = remove {
                list.remove(i);
                save = true;
            }
            ui.horizontal(|ui| {
                if theme::button(ui, icon::PLUS, "Report").clicked() {
                    list.push(openfatt_store::ScheduledReport { enabled: true, ..Default::default() });
                    save = true;
                }
                if theme::button_enabled(ui, !list.is_empty(), icon::PLAY, "Prepara ora quelli in scadenza").clicked() {
                    let (files, errs) = crate::reports::run_scheduled(cx.store, chrono::Local::now().date_naive());
                    cx.msgs.ok(widgets::count(files.len(), "file preparato", "file preparati"));
                    for e in errs {
                        cx.msgs.warn(e);
                    }
                    st_reload(list, cx);
                }
            });
            if save && cx.msgs.check(cx.store.set_scheduled_reports(list), "").is_some() {
                // cartelle scelte su questo computer: autorizzate qui
                crate::postazione::approve_report_folders(&list.iter().map(|r| r.folder.trim().to_string()).collect::<Vec<_>>());
            }
        });
    });
    let _ = (eur, ORANGE, RED, Tone::Neutral);
}

fn st_reload(list: &mut Vec<openfatt_store::ScheduledReport>, cx: &mut Ctx) {
    *list = cx.store.scheduled_reports().unwrap_or_default();
}
