//! Inventario fisico: sessioni, conteggio (anche con lettore di codici a barre),
//! esportazione/importazione Excel, differenze e chiusura con rettifiche.

use chrono::NaiveDate;
use eframe::egui::{self, RichText};
use super::grid::{Col, Grid, Val};
use super::quick::Ref;
use openfatt_core::money::{fmt_edit, fmt_it_trim, parse_dec};
use openfatt_interop::inventory::InventoryRow;
use openfatt_store::{CountRow, InventoryLine, InventoryStatus, InventoryTotals};
use rust_decimal::Decimal;

use super::theme::{self, icon};
use super::widgets::{self, eur, GRAY, GREEN, ORANGE, RED};
use super::Ctx;

#[derive(PartialEq, Clone, Copy, Default)]
enum Filter {
    #[default]
    All,
    Uncounted,
    Differences,
}

pub struct State {
    grid: Grid,
    selected: Option<i64>,
    new_date: NaiveDate,
    new_warehouse: String,
    new_description: String,
    new_category: String,
    creating: bool,
    filter: Filter,
    search: String,
    scan: String,
    scan_qty: Decimal,
    last_scan: Option<String>,
    confirm_close: bool,
    uncounted_as_zero: bool,
    confirm_delete: bool,
    adding: Option<(Option<i64>, String, String, String, Decimal)>,
    focus_scan: bool,
    /// Inventario per cui il campo del lettore è già stato reso pronto.
    scan_session: Option<i64>,
    /// Codice letto che non è in anagrafica.
    unknown: Option<super::barcode::Unknown>,
}

impl Default for State {
    fn default() -> Self {
        State {
            grid: Grid::new("inventario-righe"),
            selected: None,
            new_date: chrono::Local::now().date_naive(),
            new_warehouse: String::new(),
            new_description: String::new(),
            new_category: String::new(),
            creating: false,
            filter: Filter::All,
            search: String::new(),
            scan: String::new(),
            scan_qty: Decimal::ONE,
            last_scan: None,
            confirm_close: false,
            uncounted_as_zero: false,
            confirm_delete: false,
            adding: None,
            focus_scan: false,
            scan_session: None,
            unknown: None,
        }
    }
}

impl State {
    /// Stato con l'inventario più recente selezionato.
    pub fn latest(store: &openfatt_store::Store) -> Self {
        State { selected: store.inventory_sessions().ok().and_then(|v| v.first().map(|s| s.id)), ..Default::default() }
    }
}

fn to_rows(lines: &[InventoryLine]) -> Vec<InventoryRow> {
    lines
        .iter()
        .map(|l| InventoryRow {
            line_id: l.id,
            code: l.code.clone(),
            description: l.description.clone(),
            category: l.category.clone(),
            variant: l.variant.clone(),
            lot: l.lot.clone(),
            expiry: l.expiry.map(|e| e.format("%d/%m/%Y").to_string()).unwrap_or_default(),
            serial: l.serial.clone(),
            unit: l.unit.clone(),
            barcode: l.barcode.clone(),
            cost: l.cost,
            expected: l.expected,
            counted: l.counted,
            note: l.note.clone(),
        })
        .collect()
}

/// Campo della quantità contata: vuoto = non contato. Restituisce il nuovo valore se confermato.
fn count_field(ui: &mut egui::Ui, line: &InventoryLine, enabled: bool) -> Option<Option<Decimal>> {
    let id = ui.make_persistent_id(("invcount", line.id));
    let mut buf: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_else(|| line.counted.map(|c| fmt_edit(c, 3)).unwrap_or_default());
    let valid = buf.trim().is_empty() || parse_dec(&buf).map(|v| !v.is_sign_negative()).unwrap_or(false);
    let r = ui.add_enabled(
        enabled,
        egui::TextEdit::singleline(&mut buf)
            .desired_width(80.0)
            .horizontal_align(egui::Align::RIGHT)
            .hint_text("—")
            .text_color(if valid { ui.visuals().text_color() } else { RED }),
    );
    widgets::choose_on_click(ui, &r);
    let mut out = None;
    if r.lost_focus() {
        if valid {
            let v = if buf.trim().is_empty() { None } else { parse_dec(&buf) };
            if v != line.counted {
                out = Some(v);
            }
        }
        ui.data_mut(|d| d.remove::<String>(id));
    } else if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf));
    }
    out
}

fn new_session_window(ui: &egui::Ui, cx: &mut Ctx, st: &mut State) {
    if !st.creating {
        return;
    }
    let warehouses = cx.store.warehouses().unwrap_or_default();
    let categories = widgets::product_categories(ui.ctx(), cx.store);
    let mut close = false;
    crate::ui::theme::window("Nuovo inventario").anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
        egui::Grid::new("inv_new").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Data dell'inventario");
            widgets::date_field(ui, "inv_date", &mut st.new_date);
            ui.end_row();
            ui.label("Magazzino");
            widgets::warehouse_combo(ui, "inv_wh", &mut st.new_warehouse, &warehouses, true, 220.0);
            ui.end_row();
            ui.label("Categoria (facoltativa)");
            egui::ComboBox::from_id_salt("inv_cat").width(220.0).selected_text(if st.new_category.is_empty() { "tutte" } else { st.new_category.as_str() }).show_ui(ui, |ui| {
                ui.selectable_value(&mut st.new_category, String::new(), "tutte");
                for c in categories.iter() {
                    ui.selectable_value(&mut st.new_category, c.clone(), c);
                }
            });
            ui.end_row();
            ui.label("Descrizione");
            widgets::sized(ui, egui::TextEdit::singleline(&mut st.new_description).hint_text("es. Inventario di fine anno"), 220.0);
            ui.end_row();
        });
        ui.add_space(4.0);
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(420.0));
            ui.label(theme::muted("Saranno inclusi tutti gli articoli gestiti a magazzino, anche con giacenza zero o negativa, con una riga per ogni variante, lotto e numero di serie. La giacenza teorica è quella alla data indicata."));
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::CHECK, "Crea inventario").clicked() {
                let cat = if st.new_category.is_empty() { None } else { Some(st.new_category.as_str()) };
                if let Some(id) = cx.msgs.check(cx.store.create_inventory(st.new_date, &st.new_warehouse, &st.new_description, cat), "Inventario creato") {
                    st.selected = Some(id);
                    close = true;
                }
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if close {
        st.creating = false;
    }
}

fn add_line_window(ui: &egui::Ui, cx: &mut Ctx, st: &mut State, session_id: i64) {
    let mut close = false;
    if let Some((pid, variant, lot, serial, qty)) = &mut st.adding {
        crate::ui::theme::window("Aggiungi riga all'inventario").resizable(false).show(ui.ctx(), |ui| {
            let product = pid.and_then(|id| cx.store.product(id).ok().flatten());
            ui.horizontal(|ui| {
                theme::field_name(ui, 112.0, "Articolo");
                let search_id = ui.make_persistent_id("inv_add_search");
                let mut search: String = ui.data_mut(|d| d.get_temp(search_id)).unwrap_or_default();
                egui::ComboBox::from_id_salt("inv_add_prod")
                    .width(300.0)
                    .selected_text(product.as_ref().map(|p| format!("{} {}", p.code, p.description)).unwrap_or_else(|| "scegli...".into()))
                    .show_ui(ui, |ui| {
                        widgets::sized(ui, egui::TextEdit::singleline(&mut search).hint_text("cerca"), 280.0).request_focus();
                        for p in widgets::found_products(ui.ctx(), cx.store, "inventario", &search, 300).iter().filter(|p| p.manage_stock).take(50) {
                            if ui.selectable_label(false, format!("{} {}", p.code, p.description)).clicked() {
                                *pid = Some(p.id);
                            }
                        }
                    });
                ui.data_mut(|d| d.insert_temp(search_id, search));
            });
            if let Some(p) = &product {
                egui::Grid::new("inv_add").num_columns(2).spacing([8.0, 7.0]).show(ui, |ui| {
                    if !p.variants.is_empty() {
                        theme::field_name(ui, 112.0, "Variante");
                        egui::ComboBox::from_id_salt("inv_add_var").selected_text(if variant.is_empty() { "scegli..." } else { variant.as_str() }).show_ui(ui, |ui| {
                            for c in p.variants.combinations() {
                                ui.selectable_value(variant, c.clone(), c);
                            }
                        });
                        ui.end_row();
                    }
                    match p.tracking {
                        openfatt_core::model::Tracking::Lot => {
                            theme::field_name(ui, 112.0, "Lotto");
                            widgets::sized(ui, egui::TextEdit::singleline(lot), 200.0);
                            ui.end_row();
                        }
                        openfatt_core::model::Tracking::Serial => {
                            theme::field_name(ui, 112.0, "Numero di serie");
                            widgets::sized(ui, egui::TextEdit::singleline(serial), 200.0);
                            ui.end_row();
                        }
                        openfatt_core::model::Tracking::None => {}
                    }
                    theme::field_name(ui, 112.0, "Quantità contata");
                    widgets::dec_field(ui, "inv_add_q", qty, 80.0, 3);
                    ui.end_row();
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary_enabled(ui, product.is_some(), icon::CHECK, "Aggiungi").clicked() {
                    let r = cx.store.add_inventory_line(session_id, pid.unwrap(), variant, lot, None, serial, Some(*qty));
                    if cx.msgs.check(r, "Riga aggiunta").is_some() {
                        close = true;
                    }
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
    }
    if close {
        st.adding = None;
    }
}

/// Un inventario dell'elenco a sinistra. Vero quando lo si sceglie.
fn session_row(ui: &mut egui::Ui, s: &openfatt_store::InventorySession, (lines, counted): (usize, usize), selected: bool) -> bool {
    let open = s.status == InventoryStatus::Open;
    let t = theme::tint();
    let (fill, border) = if selected { (t.soft, t.main) } else { (theme::SURFACE, theme::BORDER) };
    let r = egui::Frame::new().fill(fill).stroke(egui::Stroke::new(1.0_f32, border)).corner_radius(3).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.label(theme::medium(format!("N. {} del {}", s.number, s.date.format("%d/%m/%Y"))));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                theme::pill(ui, if open { "aperto" } else { "chiuso" }, if open { theme::Tone::Warning } else { theme::Tone::Positive });
            });
        });
        ui.add(egui::Label::new(RichText::new(format!("{} · {} di {}", s.warehouse, counted, widgets::count(lines, "riga contata", "righe contate"))).size(12.5).color(theme::INK_SOFT)).truncate());
        if !s.description.is_empty() {
            ui.add(egui::Label::new(RichText::new(&s.description).size(12.5).color(theme::INK_SOFT)).truncate()).on_hover_text(&s.description);
        }
    });
    r.response.interact(egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    // letti quando l'archivio cambia, non a ogni disegno: con migliaia di articoli la pistola
    // deve restare pronta
    let (known, _) = super::memo(ui.ctx(), "inventari", cx.store.generation(), (), || (cx.store.inventory_sessions().unwrap_or_default(), cx.store.inventory_progress().unwrap_or_default()));
    let (sessions, progress) = &*known;
    theme::title_row(ui, &[], "Inventario", None, |ui| {
        if theme::primary(ui, icon::PLUS, "Nuovo inventario").clicked() {
            st.creating = true;
        }
    });
    new_session_window(ui, cx, st);
    // entrando si trova già scelto l'inventario che si sta contando, altrimenti l'ultimo fatto
    if !st.selected.is_some_and(|id| sessions.iter().any(|s| s.id == id)) {
        st.selected = sessions.iter().find(|s| s.status == InventoryStatus::Open).or(sessions.first()).map(|s| s.id);
    }
    let Some(session) = st.selected.and_then(|id| sessions.iter().find(|s| s.id == id)).cloned() else {
        theme::card(ui, "Nessun inventario", |_| {}, |ui| {
            ui.label("Con un inventario si conta la merce a mano, con il lettore di codici a barre o compilando il file Excel; alla chiusura il programma registra le differenze di magazzino.");
        });
        return;
    };

    // in una finestra stretta l'elenco degli inventari diventa una tendina: il posto va alle righe
    if ui.available_width() < 900.0 {
        let name = |s: &openfatt_store::InventorySession| format!("N. {} del {} · {} · {}", s.number, s.date.format("%d/%m/%Y"), s.warehouse, if s.status == InventoryStatus::Open { "aperto" } else { "chiuso" });
        if sessions.len() > 1 {
            ui.horizontal(|ui| {
                ui.label("Inventario");
                egui::ComboBox::from_id_salt("inv_sessions").width(340.0).selected_text(name(&session)).show_ui(ui, |ui| {
                    for s in sessions {
                        ui.selectable_value(&mut st.selected, Some(s.id), name(s));
                    }
                });
            });
            ui.add_space(4.0);
        }
        return session_view(ui, cx, st, &session);
    }
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(236.0);
            egui::ScrollArea::vertical().id_salt("inv_sessions").max_height(ui.available_height() - 4.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for s in sessions {
                    if session_row(ui, s, progress.get(&s.id).copied().unwrap_or_default(), st.selected == Some(s.id)) {
                        st.selected = Some(s.id);
                    }
                }
            });
        });
        ui.vertical(|ui| session_view(ui, cx, st, &session));
    });
}

/// Riga letta con la pistola, come conferma.
fn scanned_text(l: &InventoryLine) -> String {
    format!(
        "{} {} {} → contati {}",
        l.code,
        l.description,
        [l.variant.as_str(), l.lot.as_str(), l.serial.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" "),
        fmt_it_trim(l.counted.unwrap_or_default(), 0, 3)
    )
}

/// Codice letto in inventario: si conta; se non è in anagrafica si apre la finestra per
/// creare l'articolo o assegnare il codice a uno esistente.
fn read_code(cx: &mut Ctx, st: &mut State, session: i64, code: &str) {
    let code = code.trim().to_string();
    match cx.store.inventory_scan(session, &code, st.scan_qty) {
        Ok(l) => st.last_scan = Some(scanned_text(&l)),
        Err(openfatt_store::StoreError::NotFound(_)) if cx.store.find_scanned(&code).ok().flatten().is_none() => {
            super::barcode::beep_error();
            st.last_scan = None;
            st.unknown = Some(super::barcode::Unknown::new(cx.store, &code, st.scan_qty));
        }
        Err(e) => {
            super::barcode::beep_error();
            cx.msgs.warn(e.to_string());
        }
    }
}

fn session_view(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, s: &openfatt_store::InventorySession) {
    let open = s.status == InventoryStatus::Open;
    add_line_window(ui, cx, st, s.id);
    // codice sconosciuto: sistemato il codice (articolo nuovo o assegnato), la lettura si conta
    if let Some(u) = st.unknown.as_mut().filter(|_| open) {
        match u.show(ui.ctx(), cx.store, cx.msgs) {
            Some(Some(p)) => {
                let (code, qty) = (u.code.clone(), u.qty);
                st.unknown = None;
                match cx.store.inventory_scan(s.id, &code, qty) {
                    Ok(l) => {
                        cx.msgs.ok(format!("Codice {} assegnato a {} {}", code, p.code, p.description));
                        st.last_scan = Some(scanned_text(&l));
                    }
                    Err(e) => cx.msgs.warn(e.to_string()),
                }
                st.focus_scan = true;
            }
            Some(None) => {
                st.unknown = None;
                st.focus_scan = true;
            }
            None => {}
        }
    }
    let (loaded, lines_version) = super::memo(ui.ctx(), "inventario_righe", cx.store.generation(), s.id, || {
        let lines = cx.store.inventory_lines(s.id).unwrap_or_default();
        let totals = InventoryTotals::of(&lines);
        (lines, totals)
    });
    let (lines, totals) = &*loaded;

    if st.confirm_close {
        let mut close = false;
        crate::ui::theme::window("Chiudi inventario").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
            ui.set_max_width(ui.available_width().min(460.0));
            ui.label(format!("Si registrano le rettifiche di magazzino alla data {} nel magazzino {}.", s.date.format("%d/%m/%Y"), s.warehouse));
            ui.add_space(4.0);
            ui.label(format!("{} con differenza: € {} in più e € {} in meno, al costo.", widgets::count(totals.with_difference, "riga", "righe"), eur(totals.plus_value), eur(totals.minus_value)));
            let uncounted = totals.lines - totals.counted;
            if uncounted > 0 {
                ui.add_space(8.0);
                ui.label(RichText::new(if uncounted == 1 { "1 riga non è stata contata:".to_string() } else { format!("{} righe non sono state contate:", uncounted) }).color(ORANGE));
                theme::choice(ui, &mut st.uncounted_as_zero, false, "lasciare invariata la loro giacenza");
                theme::choice(ui, &mut st.uncounted_as_zero, true, "considerarle a zero (merce non trovata)");
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::CHECK, "Chiudi e registra le rettifiche").clicked() {
                    match cx.store.close_inventory(s.id, st.uncounted_as_zero) {
                        Ok(a) => cx.msgs.ok(format!(
                            "Inventario chiuso: {} (+{} / -{} pezzi)",
                            widgets::count(a.adjustments, "rettifica", "rettifiche"),
                            fmt_it_trim(a.plus_qty, 0, 3),
                            fmt_it_trim(a.minus_qty, 0, 3)
                        )),
                        Err(e) => cx.msgs.err(e.to_string()),
                    }
                    close = true;
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            st.confirm_close = false;
        }
    }
    if st.confirm_delete {
        match widgets::confirm(ui.ctx(), "Elimina inventario", "Eliminare l'inventario e tutti i conteggi inseriti?") {
            Some(true) => {
                if cx.msgs.check(cx.store.delete_inventory(s.id), "Inventario eliminato").is_some() {
                    st.selected = None;
                }
                st.confirm_delete = false;
                return;
            }
            Some(false) => st.confirm_delete = false,
            None => {}
        }
    }

    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::split_row(
            ui,
            "inventario:testata",
            |ui| {
                ui.label(theme::bold(format!("Inventario n. {} del {}", s.number, s.date.format("%d/%m/%Y"))).size(15.0));
                ui.label(theme::muted(format!("magazzino {}", s.warehouse)));
                theme::pill(ui, if open { "aperto" } else { "chiuso" }, if open { theme::Tone::Warning } else { theme::Tone::Positive });
            },
            |ui| {
                if open {
                    if theme::primary(ui, icon::CHECK, "Chiudi inventario").on_hover_text("Registra le differenze di magazzino").clicked() {
                        st.confirm_close = true;
                    }
                    if theme::button(ui, icon::TRASH, "Elimina").clicked() {
                        st.confirm_delete = true;
                    }
                } else if theme::button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Riapri").on_hover_text("Annulla le rettifiche registrate e permette di correggere i conteggi").clicked() {
                    if let Some(n) = cx.msgs.check(cx.store.reopen_inventory(s.id), "") {
                        cx.msgs.ok(format!("Inventario riaperto: {}", widgets::count(n, "rettifica annullata", "rettifiche annullate")));
                    }
                }
            },
        );
        ui.add_space(6.0);
        summary(ui, totals);
        ui.add_space(6.0);
        file_buttons(ui, cx, st, s, lines);
        if open {
            ui.add_space(6.0);
            theme::rule(ui);
            ui.add_space(6.0);
            scanner(ui, cx, st, s);
        }
    });
    ui.add_space(4.0);

    let filter = st.filter;
    let (shown, version) = super::memo(ui.ctx(), "inventario_mostrate", lines_version, (s.id, filter, st.search.clone()), || {
        let q = openfatt_core::find::Query::new(&st.search);
        lines
            .iter()
            .filter(|l| match filter {
                Filter::All => true,
                Filter::Uncounted => l.counted.is_none(),
                Filter::Differences => l.difference().map(|d| !d.is_zero()).unwrap_or(false),
            })
            .filter(|l| q.is_empty() || q.matches(&[&l.code, &l.description, &l.lot, &l.serial, &l.variant, &l.barcode]))
            .cloned()
            .collect::<Vec<_>>()
    });

    let updates_cell: std::cell::RefCell<Vec<(i64, Option<Decimal>)>> = Default::default();
    let updates_ref = &updates_cell;
    let track = |l: &InventoryLine| {
        let mut parts = Vec::new();
        if !l.variant.is_empty() {
            parts.push(l.variant.clone());
        }
        if !l.lot.is_empty() {
            parts.push(format!("lotto {}{}", l.lot, l.expiry.map(|e| format!(" ({})", e.format("%d/%m/%y"))).unwrap_or_default()));
        }
        if !l.serial.is_empty() {
            parts.push(format!("S/N {}", l.serial));
        }
        parts.join(" · ")
    };
    let cols: Vec<Col<InventoryLine>> = vec![
        Col::text("code", "Codice", 80.0, |l: &InventoryLine| l.code.clone()).opens(|l: &InventoryLine| Some(Ref::Product(l.product_id))),
        Col::text("desc", "Descrizione", 230.0, |l: &InventoryLine| l.description.clone()).opens(|l: &InventoryLine| Some(Ref::Product(l.product_id))),
        Col::text("cat", "Categoria", 150.0, |l: &InventoryLine| l.category.clone()).hidden().group(),
        Col::text("barcode", "Codice a barre", 130.0, |l: &InventoryLine| l.barcode.clone()).hidden(),
        Col::text("track", "Variante / lotto / serie", 150.0, move |l: &InventoryLine| track(l)),
        Col::new("expected", "Teorica", 70.0, |l: &InventoryLine| Val::Num(l.expected, 3)).right().render(|ui: &mut egui::Ui, l: &InventoryLine| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                let t = fmt_it_trim(l.expected, 0, 3);
                ui.label(if l.expected.is_sign_negative() { RichText::new(t).color(RED) } else { RichText::new(t).color(GRAY) });
            });
        }),
        Col::new("counted", "Contata", 100.0, |l: &InventoryLine| l.counted.map(|c| Val::Num(c, 3)).unwrap_or(Val::Text(String::new()))).right().render(move |ui: &mut egui::Ui, l: &InventoryLine| {
            if let Some(v) = count_field(ui, l, open) {
                updates_ref.borrow_mut().push((l.id, v));
            }
        }),
        Col::new("diff", "Differenza", 80.0, |l: &InventoryLine| l.difference().map(|d| Val::Num(d, 3)).unwrap_or(Val::Text(String::new()))).right().render(|ui: &mut egui::Ui, l: &InventoryLine| match l.difference() {
            Some(d) => super::grid::right_cell(ui, |ui| {
                let (text, color) = if d.is_zero() { ("\u{E182}".to_string(), GREEN) } else { (format!("{}{}", if d > Decimal::ZERO { "+" } else { "" }, fmt_it_trim(d, 0, 3)), if d > Decimal::ZERO { GREEN } else { RED }) };
                ui.label(RichText::new(text).strong().color(color));
            }),
            None => {}
        }),
        // le righe non ancora contate restano vuote: uno zero direbbe che la giacenza torna
        Col::new("diff_value", "Valore diff.", 85.0, |l: &InventoryLine| l.difference().map(|d| Val::Money(d * l.cost)).unwrap_or(Val::Text(String::new()))).right().total(),
        Col::text("note", "Note", 180.0, |l: &InventoryLine| l.note.clone()),
    ];
    theme::split_row(
        ui,
        "inventario:elenco",
        |ui| {
            widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text("\u{E30C} codice, descrizione, lotto, seriale"), 240.0);
            ui.selectable_value(&mut st.filter, Filter::All, "Tutte");
            ui.selectable_value(&mut st.filter, Filter::Uncounted, "Da contare");
            ui.selectable_value(&mut st.filter, Filter::Differences, "Con differenza");
        },
        |ui| st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &shown, "Inventario"),
    );
    let avail = ui.available_height() - 4.0;
    st.grid.version = version;
    st.grid.empty = "Nessuna riga con questa ricerca";
    st.grid.show(ui, cx.store, &cols, &shown, |l| l.id, avail, false, 26.0);
    drop(cols);
    let updates = updates_cell.into_inner();
    for (id, v) in updates {
        cx.msgs.check(cx.store.set_inventory_count(id, v, None), "");
    }
}

/// Quanto si è contato e quanto manca, con le differenze al costo.
fn summary(ui: &mut egui::Ui, t: &InventoryTotals) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 24.0;
        let done = if t.lines == 0 { 0.0 } else { t.counted as f32 / t.lines as f32 };
        widgets::figure(ui, "Righe contate", format!("{} di {}", t.counted, t.lines), theme::INK);
        // quanto manca, a colpo d'occhio
        theme::room_for(ui, 160.0);
        let (rect, r) = ui.allocate_exact_size(egui::vec2(140.0, 40.0), egui::Sense::hover());
        let bar = egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 8.0), egui::vec2(rect.width(), 7.0));
        ui.painter().rect_filled(bar, 3.5, theme::TRACK);
        if done > 0.0 {
            ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2((bar.width() * done).max(7.0), bar.height())), 3.5, theme::tint().main);
        }
        r.on_hover_text(format!("{}% delle righe", (done * 100.0).floor()));
        widgets::figure(ui, "Con differenza", t.with_difference.to_string(), if t.with_difference > 0 { theme::WARNING } else { theme::INK });
        widgets::figure(ui, "Eccedenze", format!("€ {}", eur(t.plus_value)), theme::INK);
        widgets::figure(ui, "Ammanchi", format!("€ {}", eur(t.minus_value)), if t.minus_value.is_zero() { theme::INK } else { theme::NEGATIVE });
        widgets::figure(ui, "Valore al costo", format!("€ {}", eur(t.stock_value)), theme::INK);
    });
}

/// File da compilare e da rileggere, righe aggiunte e giacenze teoriche.
fn file_buttons(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, s: &openfatt_store::InventorySession, lines: &[InventoryLine]) {
    let open = s.status == InventoryStatus::Open;
    ui.horizontal_wrapped(|ui| {
        if theme::button(ui, icon::UPLOAD_SIMPLE, "Esporta Excel").on_hover_text("Tutte le righe, anche con giacenza zero: compilare la colonna 'Contato' e reimportare").clicked() {
            let name = format!("Inventario {} {} {}.xlsx", s.number, s.date.format("%Y-%m-%d"), s.warehouse);
            if let Some(p) = rfd::FileDialog::new().add_filter("Excel", &["xlsx"]).set_file_name(name).save_file() {
                let title = format!("Inventario n. {} del {} - magazzino {}", s.number, s.date.format("%d/%m/%Y"), s.warehouse);
                match openfatt_interop::inventory::export_xlsx(&p, &title, &to_rows(lines)) {
                    Ok(_) => cx.msgs.ok(format!("{} in {}", widgets::count(lines.len(), "riga esportata", "righe esportate"), p.display())),
                    Err(e) => cx.msgs.err(e),
                }
            }
        }
        if theme::button(ui, icon::UPLOAD_SIMPLE, "Esporta CSV").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(format!("Inventario {}.csv", s.number)).save_file() {
                cx.msgs.check(std::fs::write(&p, openfatt_interop::inventory::export_csv(&to_rows(lines))), "File CSV esportato");
            }
        }
        if theme::button_enabled(ui, open, icon::DOWNLOAD_SIMPLE, "Importa conteggi").on_hover_text("File Excel (.xlsx, .xls), OpenDocument (.ods) o CSV con la colonna 'Contato'").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Foglio di calcolo", &["xlsx", "xlsm", "xls", "ods", "csv"]).pick_file() {
                match openfatt_interop::inventory::import_counts(&p) {
                    Ok(read) => {
                        let rows: Vec<CountRow> = read
                            .rows
                            .iter()
                            .map(|r| CountRow {
                                file_row: r.file_row,
                                line_id: r.line_id,
                                code: r.code.clone(),
                                variant: r.variant.clone(),
                                lot: r.lot.clone(),
                                expiry: r.expiry.clone(),
                                serial: r.serial.clone(),
                                counted: r.counted,
                                note: r.note.clone(),
                            })
                            .collect();
                        match cx.store.import_inventory_counts(s.id, &rows) {
                            Ok(res) => {
                                let mut errs = read.warnings.clone();
                                errs.extend(res.errors.clone());
                                let msg = format!("Conteggi importati: {}, {}", widgets::count(res.updated, "riga aggiornata", "righe aggiornate"), widgets::count(res.added, "aggiunta", "aggiunte"));
                                if errs.is_empty() {
                                    cx.msgs.ok(msg);
                                } else {
                                    cx.msgs.info_dialog("Importazione conteggi", format!("{}\n\nRighe non importate ({}):\n{}", msg, errs.len(), errs.join("\n")));
                                }
                            }
                            Err(e) => cx.msgs.err(e.to_string()),
                        }
                    }
                    Err(e) => cx.msgs.err(e),
                }
            }
        }
        if !open {
            return;
        }
        if theme::button(ui, icon::PLUS, "Riga").on_hover_text("Lotto, seriale o variante trovati ma non presenti nell'elenco").clicked() {
            st.adding = Some((None, String::new(), String::new(), String::new(), Decimal::ONE));
        }
        if theme::button(ui, icon::ARROW_CLOCKWISE, "Aggiorna giacenze").on_hover_text("Ricalcola la giacenza teorica alla data (dopo movimenti inseriti in ritardo)").clicked() {
            if let Some(n) = cx.msgs.check(cx.store.refresh_inventory_expected(s.id), "") {
                cx.msgs.ok(format!("Giacenze teoriche aggiornate su {}", widgets::count(n, "riga", "righe")));
            }
        }
    });
}

/// Lettore di codici a barre (pistola): il campo è pronto appena si apre l'inventario e torna
/// pronto dopo ogni lettura.
fn scanner(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, s: &openfatt_store::InventorySession) {
    if st.scan_session != Some(s.id) {
        st.scan_session = Some(s.id);
        st.focus_scan = true;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(theme::medium(format!("{}  Conteggio con lettore", icon::BARCODE)));
        let r = widgets::sized(ui, egui::TextEdit::singleline(&mut st.scan).hint_text("spara il codice a barre o il seriale"), 230.0);
        if st.focus_scan && st.unknown.is_none() {
            r.request_focus();
            st.focus_scan = false;
        }
        ui.label("quantità per lettura");
        widgets::dec_field(ui, "scan_qty", &mut st.scan_qty, 50.0, 3);
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !st.scan.trim().is_empty() {
            let code = std::mem::take(&mut st.scan);
            read_code(cx, st, s.id, &code);
            st.focus_scan = true;
        }
        if let Some(l) = &st.last_scan {
            ui.label(RichText::new(format!("{}  {}", icon::CHECK, l)).color(GREEN));
        } else if r.has_focus() {
            ui.label(RichText::new("Pronto: spara il codice con la pistola").color(GREEN));
        } else {
            ui.add(egui::Label::new(theme::muted("Clicca nel campo per leggere con la pistola")).extend());
        }
    });
}

/// Esportazione/importazione da riga di comando (sessione indicata con il suo numero).
pub fn cli(action: &str, archive: &str, number: &str, file: &str) -> Result<String, String> {
    let store = openfatt_store::Store::open(archive).map_err(|e| e.to_string())?;
    let n: i64 = number.parse().map_err(|_| "numero di inventario non valido".to_string())?;
    let session = store.inventory_sessions().map_err(|e| e.to_string())?.into_iter().find(|s| s.number == n).ok_or("inventario non trovato")?;
    let path = std::path::Path::new(file);
    if action == "--inventario-esporta" {
        let lines = store.inventory_lines(session.id).map_err(|e| e.to_string())?;
        if file.to_lowercase().ends_with(".csv") {
            std::fs::write(path, openfatt_interop::inventory::export_csv(&to_rows(&lines))).map_err(|e| e.to_string())?;
        } else {
            openfatt_interop::inventory::export_xlsx(path, &format!("Inventario n. {}", session.number), &to_rows(&lines))?;
        }
        Ok(widgets::count(lines.len(), "riga esportata", "righe esportate"))
    } else {
        let read = openfatt_interop::inventory::import_counts(path)?;
        let rows: Vec<CountRow> = read
            .rows
            .iter()
            .map(|r| CountRow { file_row: r.file_row, line_id: r.line_id, code: r.code.clone(), variant: r.variant.clone(), lot: r.lot.clone(), expiry: r.expiry.clone(), serial: r.serial.clone(), counted: r.counted, note: r.note.clone() })
            .collect();
        // da riga di comando lavora chi ha già il file dell'archivio: i permessi degli utenti
        // del programma non si applicano
        let res = store.as_system(|| store.import_inventory_counts(session.id, &rows)).map_err(|e| e.to_string())?;
        let t = store.inventory_totals(session.id).map_err(|e| e.to_string())?;
        Ok(format!(
            "{}, {}, {}{}; contate {} di {}",
            widgets::count(res.updated, "riga aggiornata", "righe aggiornate"),
            widgets::count(res.added, "aggiunta", "aggiunte"),
            widgets::count(res.errors.len() + read.warnings.len(), "errore", "errori"),
            if res.errors.is_empty() && read.warnings.is_empty() { String::new() } else { format!(" ({})", [read.warnings, res.errors].concat().join("; ")) },
            t.counted,
            t.lines
        ))
    }
}

#[cfg(any(test, feature = "strumenti-prova"))]
impl State {
    /// Inventario più recente con un codice letto sconosciuto (catture e prove delle dimensioni).
    pub fn with_unknown(store: &openfatt_store::Store, code: &str, assign: bool) -> Self {
        let mut st = State::latest(store);
        let mut u = super::barcode::Unknown::new(store, code, Decimal::ONE);
        if assign {
            u = u.assigning("Sedia");
        }
        st.unknown = Some(u);
        st
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_core::dec;

    fn draw(store: &openfatt_store::Store, ui: &mut crate::ui::headless::Headless, st: &mut State, msgs: &mut crate::ui::Msgs, what: &str, arg: &str) {
        let mut nav = Vec::new();
        let mut d = |x: &egui::Context| {
            egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut nav }, &mut *st));
        };
        match what {
            "scan" => ui.scan(arg, &mut d),
            "type" => ui.type_text(arg, &mut d),
            "click" => ui.click(arg, &mut d),
            _ => ui.settle(&mut d),
        }
    }

    /// Entrando si trova già scelto l'inventario che si sta contando, anche se dopo ne è stato
    /// chiuso un altro; senza inventari aperti si vede l'ultimo.
    #[test]
    fn inventario_aperto_gia_scelto() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        s.save_product(&openfatt_core::model::Product { code: "SED01".into(), description: "Sedia".into(), ..Default::default() }).unwrap();
        let today = chrono::Local::now().date_naive();
        let open = s.create_inventory(today, "", "Principale", None).unwrap();
        s.save_warehouse(&openfatt_core::model::Warehouse { name: "Negozio".into(), active: true, ..Default::default() }).unwrap();
        let done = s.create_inventory(today, "Negozio", "Negozio", None).unwrap();
        s.close_inventory(done, false).unwrap();
        let (mut ui, mut st, mut msgs) = (crate::ui::headless::Headless::new(), State::default(), crate::ui::Msgs::default());
        draw(&s, &mut ui, &mut st, &mut msgs, "settle", "");
        assert_eq!(st.selected, Some(open));
        s.close_inventory(open, false).unwrap();
        // quello scelto resta scelto anche dopo la chiusura
        draw(&s, &mut ui, &mut st, &mut msgs, "settle", "");
        assert_eq!(st.selected, Some(open));
        let mut st = State::default();
        draw(&s, &mut ui, &mut st, &mut msgs, "settle", "");
        assert_eq!(st.selected, Some(s.inventory_sessions().unwrap()[0].id));
    }

    /// Inventario con la pistola: il campo è pronto, ogni lettura conta; un codice che non è
    /// in anagrafica si trasforma in un articolo nuovo o si assegna a uno esistente, e conta.
    #[test]
    fn inventario_con_la_pistola() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        let sedia = s.save_product(&openfatt_core::model::Product { code: "SED01".into(), description: "Sedia".into(), barcode: "96385074".into(), ..Default::default() }).unwrap();
        s.save_product(&openfatt_core::model::Product { code: "TAV01".into(), description: "Tavolo".into(), ..Default::default() }).unwrap();
        let sid = s.create_inventory(chrono::Local::now().date_naive(), "", "Prova", None).unwrap();
        let (mut ui, mut st, mut msgs) = (crate::ui::headless::Headless::new(), State::latest(&s), crate::ui::Msgs::default());
        let counted = |code: &str| s.inventory_lines(sid).unwrap().into_iter().find(|l| l.code == code).and_then(|l| l.counted);
        draw(&s, &mut ui, &mut st, &mut msgs, "settle", "");
        assert!(ui.shows("Pronto: spara il codice con la pistola"));
        // codice noto: si conta, due letture fanno 2
        draw(&s, &mut ui, &mut st, &mut msgs, "scan", "96385074");
        draw(&s, &mut ui, &mut st, &mut msgs, "scan", "96385074");
        assert_eq!(counted("SED01"), Some(dec!(2)));
        assert!(ui.shows("SED01 Sedia") && ui.shows("contati 2"));
        // codice sconosciuto: articolo nuovo, contato 1
        draw(&s, &mut ui, &mut st, &mut msgs, "scan", "8001234567897");
        assert!(ui.shows("Codice a barre sconosciuto") && st.unknown.is_some());
        draw(&s, &mut ui, &mut st, &mut msgs, "type", "Colla vinilica");
        draw(&s, &mut ui, &mut st, &mut msgs, "click", "Crea l'articolo");
        assert!(st.unknown.is_none());
        let colla = s.product_by_code("8001234567897").unwrap().expect("articolo creato");
        assert_eq!((colla.description.as_str(), colla.manage_stock), ("Colla vinilica", true));
        assert_eq!(counted(&colla.code), Some(dec!(1)));
        // la lettura seguente lo trova già
        draw(&s, &mut ui, &mut st, &mut msgs, "scan", "8001234567897");
        assert_eq!(counted(&colla.code), Some(dec!(2)));
        // codice sconosciuto assegnato al tavolo, che non aveva codice a barre
        draw(&s, &mut ui, &mut st, &mut msgs, "scan", "036000291452");
        draw(&s, &mut ui, &mut st, &mut msgs, "click", "Assegna a un articolo esistente");
        draw(&s, &mut ui, &mut st, &mut msgs, "type", "Tavolo");
        draw(&s, &mut ui, &mut st, &mut msgs, "click", &format!("{}Assegna", super::super::theme::icon::LINK));
        assert_eq!(s.product_by_code("TAV01").unwrap().unwrap().barcode, "036000291452");
        assert_eq!(counted("TAV01"), Some(dec!(1)));
        // un articolo che ha già un codice: si sostituisce solo dopo la conferma
        draw(&s, &mut ui, &mut st, &mut msgs, "scan", "4006381333931");
        draw(&s, &mut ui, &mut st, &mut msgs, "click", "Assegna a un articolo esistente");
        draw(&s, &mut ui, &mut st, &mut msgs, "type", "Tavolo");
        draw(&s, &mut ui, &mut st, &mut msgs, "click", "Sostituisci il codice");
        assert!(ui.shows("Il codice 036000291452 di TAV01 sarà sostituito da 4006381333931"));
        assert_eq!(s.product_by_code("TAV01").unwrap().unwrap().barcode, "036000291452");
        draw(&s, &mut ui, &mut st, &mut msgs, "click", &format!("{}  Sostituisci", super::super::theme::icon::CHECK));
        assert_eq!(s.product_by_code("TAV01").unwrap().unwrap().barcode, "4006381333931");
        assert_eq!(counted("TAV01"), Some(dec!(2)));
        // annullando non si conta niente
        draw(&s, &mut ui, &mut st, &mut msgs, "scan", "5901234123457");
        draw(&s, &mut ui, &mut st, &mut msgs, "click", "Annulla");
        assert!(st.unknown.is_none() && s.product_by_code("5901234123457").unwrap().is_none());
        assert_eq!(s.product(sedia.id).unwrap().unwrap().barcode, "96385074");
    }

    /// Il caso segnalato: l'esportazione per l'aggiornamento in Excel deve contenere anche gli
    /// articoli a giacenza zero, e il file compilato deve rientrare aggiornando le giacenze.
    #[test]
    fn excel_round_trip_with_zero_stock_items() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        // un articolo mai caricato (giacenza zero)
        let nuovo = s.save_product(&openfatt_core::model::Product { code: "ZERO1".into(), description: "Articolo a giacenza zero".into(), cost: dec!(3), ..Default::default() }).unwrap();
        let today = chrono::Local::now().date_naive();
        let sid = s.create_inventory(today, "", "Prova Excel", None).unwrap();
        let lines = s.inventory_lines(sid).unwrap();
        let zero_line = lines.iter().find(|l| l.product_id == nuovo.id).expect("la riga a giacenza zero deve esserci");
        assert_eq!(zero_line.expected, dec!(0));

        let dir = std::env::temp_dir().join(format!("ga-inv-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exported = dir.join("inventario.xlsx");
        openfatt_interop::inventory::export_xlsx(&exported, "Prova", &to_rows(&lines)).unwrap();
        // il file esportato contiene tutte le righe, compresa quella a zero
        let read = openfatt_interop::inventory::import_counts(&exported).unwrap();
        assert_eq!(read.rows.len(), lines.len());
        assert!(read.rows.iter().any(|r| r.code == "ZERO1"));

        // l'utente compila il file: 6 pezzi trovati dell'articolo a zero, 10 sedie; righe in altro
        // ordine e solo una parte di esse (filtro di Excel)
        let mut filled: Vec<InventoryRow> = to_rows(&lines)
            .into_iter()
            .filter(|r| r.code == "ZERO1" || r.code == "SED01")
            .map(|mut r| {
                r.counted = Some(if r.code == "ZERO1" { dec!(6) } else { dec!(12) });
                r
            })
            .collect();
        filled.reverse();
        let compiled = dir.join("inventario compilato.xlsx");
        openfatt_interop::inventory::export_xlsx(&compiled, "Prova", &filled).unwrap();
        let read = openfatt_interop::inventory::import_counts(&compiled).unwrap();
        let rows: Vec<CountRow> = read.rows.iter().map(|r| CountRow { file_row: r.file_row, line_id: r.line_id, code: r.code.clone(), counted: r.counted, ..Default::default() }).collect();
        let res = s.import_inventory_counts(sid, &rows).unwrap();
        assert!(res.errors.is_empty(), "{:?}", res.errors);
        assert_eq!(res.updated, filled.len());

        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let before_sedia = s.stock_in(sedia.id, openfatt_store::DEFAULT_WAREHOUSE).unwrap();
        s.close_inventory(sid, false).unwrap();
        assert_eq!(s.stock_of(nuovo.id).unwrap(), dec!(6));
        assert_eq!(before_sedia, dec!(10));
        assert_eq!(s.stock_in(sedia.id, openfatt_store::DEFAULT_WAREHOUSE).unwrap(), dec!(12));
        let _ = std::fs::remove_dir_all(dir);
    }
}
