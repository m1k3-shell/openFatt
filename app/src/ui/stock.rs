//! Magazzino: giacenze, impegni, movimenti e rettifiche.

use eframe::egui::{self, RichText};
use openfatt_core::model::{DocKind, StockMove, Warehouse};
use openfatt_core::money::fmt_it_trim;
use rust_decimal::Decimal;

use super::grid::{Col, Grid, Val};
use super::quick::{self, MoveKind, Ref};
use super::theme::{self, icon};
use super::widgets::{self, eur, GRAY, GREEN, ORANGE, RED};
use super::{Cache, Ctx, Nav};
use openfatt_store::StockRow;

#[derive(Default)]
pub struct State {
    search: String,
    selected: Option<i64>,
    only_under_min: bool,
    grid: Grid,
    moves_grid: Grid,
    data: Cache<(String, Option<String>), Vec<StockRow>>,
    moves: Cache<Option<i64>, Vec<(StockMove, String, String)>>,
    trace_code: String,
    trace: Option<Vec<openfatt_store::TraceRow>>,
    expiring_days: u32,
    warehouse_filter: Option<String>,
    managing: bool,
    wh_edit: Option<Warehouse>,
    /// Finestra del riordino sotto scorta: proposte (con spunta) aperte.
    reorder: Option<Vec<(bool, openfatt_store::ReorderLine)>>,
}

impl State {
    /// Stato con la finestra del riordino aperta (collaudi e catture dello schermo).
    pub fn with_reorder(store: &openfatt_store::Store) -> Self {
        State { reorder: Some(store.reorder_proposals().unwrap_or_default().into_iter().map(|l| (l.supplier_id.is_some(), l)).collect()), ..Default::default() }
    }

    /// Stato con articolo selezionato e/o ricerca di tracciabilità già eseguita.
    pub fn preset(store: &openfatt_store::Store, product_code: Option<&str>, trace: Option<&str>) -> Self {
        let mut st = State::default();
        if let Some(c) = product_code {
            st.selected = store.product_by_code(c).ok().flatten().map(|p| p.id);
        }
        if let Some(t) = trace {
            st.trace_code = t.to_string();
            st.trace = Some(store.trace(t).unwrap_or_default());
        }
        st
    }
}

/// Giacenze di un articolo divise per magazzino, variante, lotto e numero di serie.
#[derive(Default)]
struct Split {
    warehouses: Vec<(String, Decimal)>,
    /// None = l'articolo non ha varianti
    variants: Option<Vec<(String, Decimal)>>,
    lots: Option<Vec<openfatt_store::LotRow>>,
    /// numero di serie e variante
    serials: Option<Vec<(String, String)>>,
}

fn split_of(store: &openfatt_store::Store, id: i64, warehouse: Option<&str>) -> Option<Split> {
    use openfatt_core::model::Tracking;
    let p = store.product(id).ok().flatten()?;
    let warehouses = store.stock_by_warehouse(id).unwrap_or_default();
    if p.variants.is_empty() && p.tracking == Tracking::None && warehouses.len() < 2 {
        return None;
    }
    Some(Split {
        warehouses,
        variants: (!p.variants.is_empty()).then(|| store.stock_by_variant(id).unwrap_or_default()),
        lots: (p.tracking == Tracking::Lot).then(|| store.lots_available(id, None, warehouse).unwrap_or_default()),
        serials: (p.tracking == Tracking::Serial).then(|| store.serials_in_stock(id, warehouse).unwrap_or_default()),
    })
}

/// Dettaglio dell'articolo scelto. Un articolo può avere centinaia di lotti o di numeri di serie:
/// ogni elenco scorre nel suo spazio, così i movimenti restano sempre in vista.
fn tracking_details(ui: &mut egui::Ui, cx: &mut Ctx, product_id: i64, warehouse: Option<&str>) {
    const TALLEST: f32 = 104.0;
    let key = (product_id, warehouse.map(str::to_string));
    let (split, _) = super::memo(ui.ctx(), "stock_split", cx.store.generation(), key, || split_of(cx.store, product_id, warehouse));
    let Some(d) = split.as_ref() else { return };
    let today = chrono::Local::now().date_naive();
    let quantities = |ui: &mut egui::Ui, id: &str, title: &str, none: &str, rows: &[(String, Decimal)]| {
        ui.vertical(|ui| {
            ui.label(theme::medium(title));
            egui::ScrollArea::vertical().id_salt((id, "area")).max_height(TALLEST).show(ui, |ui| {
                egui::Grid::new(id).striped(true).num_columns(3).spacing([14.0, 4.0]).show(ui, |ui| {
                    for (name, q) in rows {
                        ui.label(if name.is_empty() { none } else { name.as_str() });
                        widgets::right(ui, fmt_it_trim(*q, 0, 3));
                        ui.end_row();
                    }
                });
            });
        });
        ui.add_space(30.0);
    };
    ui.horizontal_top(|ui| {
        if d.warehouses.len() > 1 || warehouse.is_some() {
            quantities(ui, "by_wh", "Giacenza per magazzino", "(senza magazzino)", &d.warehouses);
        }
        if let Some(rows) = &d.variants {
            quantities(ui, "by_var", "Giacenza per variante", "(senza variante)", rows);
        }
        if let Some(lots) = &d.lots {
            ui.vertical(|ui| {
                ui.label(theme::medium(if lots.len() > 1 { format!("Lotti disponibili ({})", lots.len()) } else { "Lotti disponibili".to_string() }));
                egui::ScrollArea::vertical().id_salt("lots_area").max_height(TALLEST).show(ui, |ui| {
                    egui::Grid::new("lots").striped(true).num_columns(5).spacing([14.0, 4.0]).show(ui, |ui| {
                        for l in lots {
                            ui.label(&l.lot);
                            ui.label(&l.variant);
                            widgets::right(ui, fmt_it_trim(l.qty, 0, 3));
                            match l.expiry {
                                Some(e) => {
                                    let c = if e < today { RED } else if e <= today + chrono::Duration::days(30) { ORANGE } else { ui.visuals().text_color() };
                                    ui.label(RichText::new(format!("scad. {}", e.format("%d/%m/%Y"))).color(c));
                                }
                                None => {
                                    ui.label("");
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
            });
        }
        if let Some(list) = &d.serials {
            ui.vertical(|ui| {
                ui.label(theme::medium(format!("Numeri di serie a magazzino ({})", list.len())));
                egui::ScrollArea::vertical().id_salt("serials_area").max_height(TALLEST).show(ui, |ui| {
                    let text: Vec<String> = list.iter().map(|(s, v)| if v.is_empty() { s.clone() } else { format!("{} ({})", s, v) }).collect();
                    ui.label(text.join(", "));
                });
            });
        }
    });
    ui.add_space(6.0);
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let gen = cx.store.generation();
    let ctx = ui.ctx().clone();
    let (warehouses, _) = super::memo(&ctx, "warehouses", gen, (), || cx.store.warehouses().unwrap_or_default());
    let mut reorder = false;
    theme::title_row(ui, &[], "Magazzino", None, |ui| {
        reorder = theme::button(ui, icon::SHOPPING_CART, "Riordina sotto scorta...").on_hover_text("Propone gli ordini a fornitore per riportare gli articoli alla scorta minima").clicked();
        if warehouses.len() > 1 && theme::button(ui, icon::ARROWS_LEFT_RIGHT, "Trasferimento").on_hover_text("Sposta merce tra due magazzini").clicked() {
            cx.nav.push(Nav::NewDocument(DocKind::StockTransfer));
        }
        if theme::button(ui, icon::WAREHOUSE, "Magazzini...").clicked() {
            st.managing = true;
        }
    });
    if reorder {
        match cx.store.reorder_proposals() {
            Ok(v) if v.is_empty() => cx.msgs.ok("Nessun articolo da riordinare: disponibilità e merce in arrivo coprono le scorte minime"),
            Ok(v) => st.reorder = Some(v.into_iter().map(|l| (l.supplier_id.is_some(), l)).collect()),
            Err(e) => cx.msgs.err(e.to_string()),
        }
    }
    manage_window(ui, cx, st, &warehouses);
    reorder_window(ui.ctx(), cx, st);

    st.grid.name = "magazzino";
    st.moves_grid.name = "magazzino-movimenti";
    let key = (super::settled(&ctx, "stock_search", &st.search), st.warehouse_filter.clone());
    let rows_rc = st.data.get(cx.store.generation(), &key, || cx.store.stock_report(&key.0, key.1.as_deref()).unwrap_or_default());
    let rows: Vec<&StockRow> = rows_rc.iter().filter(|r| !st.only_under_min || r.under_min).collect();
    let cols: Vec<Col<&StockRow>> = vec![
        Col::text("code", "Codice", 110.0, |r: &&StockRow| r.product.code.clone()).opens(|r: &&StockRow| Some(Ref::Product(r.product.id))),
        Col::text("desc", "Descrizione", 300.0, |r: &&StockRow| r.product.description.clone()).opens(|r: &&StockRow| Some(Ref::Product(r.product.id))),
        Col::text("cat", "Categoria", 180.0, |r: &&StockRow| r.product.category.clone()).hidden().group(),
        Col::text("producer", "Produttore", 130.0, |r: &&StockRow| r.product.producer.clone()).hidden().group(),
        Col::text("location", "Ubicazione", 100.0, |r: &&StockRow| r.product.location.clone()).hidden().group(),
        Col::new("stock", "Giacenza", 85.0, |r: &&StockRow| Val::Num(r.stock, 3)).right(),
        Col::new("committed", "Impegnato", 85.0, |r: &&StockRow| Val::Num(r.ordered_by_customers, 3)).right(),
        Col::new("incoming", "In arrivo", 85.0, |r: &&StockRow| Val::Num(r.incoming, 3)).right(),
        Col::new("available", "Disponibile", 90.0, |r: &&StockRow| Val::Num(r.stock - r.ordered_by_customers, 3)).right(),
        Col::new("min", "Scorta min.", 85.0, |r: &&StockRow| Val::Num(r.product.min_stock, 3)).right(),
        Col::new("under", "Sotto scorta", 80.0, |r: &&StockRow| Val::Bool(r.under_min)).hidden().group(),
        Col::money("cost", "Costo", 85.0, |r: &&StockRow| r.product.cost).hidden(),
        Col::money("value", "Valore", 100.0, |r: &&StockRow| r.value).total(),
    ];
    let value: Decimal = rows.iter().filter(|r| st.grid.accepts(&cols, r)).map(|r| r.value).sum();
    theme::split_row(
        ui,
        "magazzino:elenco",
        |ui| {
            widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text("\u{E30C} articolo"), 200.0);
            let text = st.warehouse_filter.clone().unwrap_or_else(|| "Tutti i magazzini".into());
            theme::room_for(ui, 160.0);
            egui::ComboBox::from_id_salt("wh_filter").width(160.0).selected_text(text).show_ui(ui, |ui| {
                ui.selectable_value(&mut st.warehouse_filter, None, "Tutti i magazzini");
                for w in warehouses.iter() {
                    ui.selectable_value(&mut st.warehouse_filter, Some(w.name.clone()), &w.name);
                }
            });
            ui.checkbox(&mut st.only_under_min, "Solo sotto scorta");
            ui.add(egui::Label::new(theme::muted(format!("{} · valore al costo € {}", widgets::count(rows.len(), "articolo gestito", "articoli gestiti"), eur(value)))).extend());
        },
        |ui| st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &rows, "Magazzino"),
    );
    if let (Some(id), true) = (st.selected, st.grid.selected.is_empty()) {
        st.grid.select_only(id);
    }
    // la stessa altezza con e senza il dettaglio sotto: se cambiasse alla scelta di un articolo,
    // la riga appena scelta in fondo all'elenco sparirebbe
    // (con il percorso di un lotto aperto l'elenco gli lascia il posto)
    let h = if st.trace.is_some() { (ui.available_height() - 210.0) * 0.4 } else { ui.available_height() * 0.45 };
    st.grid.min_body = if st.trace.is_some() { 120.0 } else { 0.0 };
    st.grid.version = st.data.version.wrapping_mul(2).wrapping_add(st.only_under_min as u64);
    st.grid.empty = if !st.search.trim().is_empty() {
        "Nessun articolo trovato"
    } else if st.only_under_min {
        "Nessun articolo sotto la scorta minima"
    } else {
        "Nessun articolo con la gestione del magazzino"
    };
    st.grid.show(ui, cx.store, &cols, &rows, |r| r.product.id, h, false, 22.0);
    st.selected = st.grid.single();

    ui.add_space(6.0);
    if let Some(id) = st.selected {
        tracking_details(ui, cx, id, st.warehouse_filter.as_deref());
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(theme::medium("Tracciabilità"));
        let r = widgets::sized(ui, egui::TextEdit::singleline(&mut st.trace_code).hint_text("lotto o numero di serie"), 180.0);
        if theme::button(ui, icon::MAGNIFYING_GLASS, "Cerca").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
            st.trace = Some(cx.store.trace(&st.trace_code).unwrap_or_default());
        }
        ui.add_space(8.0);
        if st.expiring_days == 0 {
            st.expiring_days = 30;
        }
        let until = chrono::Local::now().date_naive() + chrono::Duration::days(st.expiring_days as i64);
        let (exp, _) = super::memo(&ctx, "expiring_lots", gen, until, || cx.store.expiring_lots(until).unwrap_or_default());
        ui.label(RichText::new(format!("Lotti scaduti o in scadenza entro {} giorni: {}", st.expiring_days, exp.len())).color(if exp.is_empty() { GRAY } else { ORANGE }))
            .on_hover_text(exp.iter().map(|(p, l)| format!("{} lotto {} ({}) scad. {}", p.code, l.lot, fmt_it_trim(l.qty, 0, 3), l.expiry.map(|e| e.format("%d/%m/%Y").to_string()).unwrap_or_default())).collect::<Vec<_>>().join("\n"));
    });
    let mut close_trace = false;
    if let Some(rows) = &st.trace {
        let title = format!("Percorso di «{}»: {}", st.trace_code.trim(), widgets::count(rows.len(), "movimento", "movimenti"));
        theme::card(ui, &title, |ui| close_trace = theme::ghost(ui, true, icon::X, "Chiudi").clicked(), |ui| {
            if rows.is_empty() {
                ui.label(theme::muted("Nessun movimento con questo lotto o numero di serie."));
                return;
            }
            egui::ScrollArea::vertical().id_salt("trace_area").max_height(150.0).show(ui, |ui| {
                egui::Grid::new("trace").striped(true).num_columns(7).spacing([16.0, 5.0]).show(ui, |ui| {
                    widgets::heads(ui, &["Data", "Articolo", "Variante", "Lotto / serie", ">Quantità", "Documento", "Soggetto"]);
                    for r in rows {
                        ui.label(r.date.format("%d/%m/%Y").to_string());
                        ui.label(widgets::truncate(&format!("{} {}", r.product_code, r.product_description), 44));
                        ui.label(&r.variant);
                        ui.label(format!("{}{}", r.lot, if r.serial.is_empty() { String::new() } else { format!(" S/N {}", r.serial) }));
                        widgets::right(ui, RichText::new(fmt_it_trim(r.qty, 0, 3)).color(if r.qty.is_sign_negative() { RED } else { GREEN }));
                        match r.document_id {
                            Some(d) => {
                                if ui.link(&r.reason).clicked() {
                                    cx.nav.push(Nav::OpenDocument(d));
                                }
                            }
                            None => {
                                ui.label(&r.reason);
                            }
                        }
                        ui.label(&r.party_name);
                        ui.end_row();
                    }
                });
            });
        });
        ui.add_space(6.0);
    }
    if close_trace {
        st.trace = None;
    }
    let selected = st.selected;
    let moves_rc = st.moves.get(cx.store.generation(), &selected, || {
        let moves = cx.store.stock_moves(selected, 2000).unwrap_or_default();
        // codice e descrizione dei soli articoli presenti nei movimenti
        let ids: Vec<i64> = moves.iter().map(|m| m.product_id).collect();
        let names = cx.store.product_labels(&ids).unwrap_or_default();
        moves.into_iter().map(|m| {
            let (code, desc) = names.get(&m.product_id).cloned().unwrap_or_default();
            (m, code, desc)
        }).collect()
    });
    type MoveRow = (StockMove, String, String);
    let delete_req = std::cell::Cell::new(None);
    let open_req = std::cell::Cell::new(None);
    let (delete_ref, open_ref) = (&delete_req, &open_req);
    let cols: Vec<Col<MoveRow>> = vec![
        Col::new("date", "Data", 90.0, |r: &MoveRow| Val::Date(Some(r.0.date))),
        Col::text("code", "Articolo", 110.0, |r: &MoveRow| r.1.clone()).opens(|r: &MoveRow| Some(Ref::Product(r.0.product_id))),
        Col::text("desc", "Descrizione", 240.0, |r: &MoveRow| r.2.clone()).opens(|r: &MoveRow| Some(Ref::Product(r.0.product_id))),
        Col::new("qty", "Quantità", 80.0, |r: &MoveRow| Val::Num(r.0.qty, 3)).right().render(|ui: &mut egui::Ui, r: &MoveRow| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(fmt_it_trim(r.0.qty, 0, 3)).color(if r.0.qty.is_sign_negative() { RED } else { GREEN }));
            });
        }),
        Col::text("reason", "Causale", 260.0, |r: &MoveRow| r.0.reason.clone()).render(move |ui: &mut egui::Ui, r: &MoveRow| match r.0.document_id {
            Some(d) => {
                if ui.link(&r.0.reason).clicked() {
                    open_ref.set(Some(d));
                }
            }
            None => {
                ui.label(&r.0.reason);
            }
        }),
        Col::text("wh", "Magazzino", 110.0, |r: &MoveRow| r.0.warehouse.clone()).group(),
        Col::text("track", "Variante / lotto / serie", 160.0, |r: &MoveRow| [r.0.variant.as_str(), r.0.lot.as_str(), r.0.serial.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" · ")),
        Col::money("value", "Valore unit.", 90.0, |r: &MoveRow| r.0.unit_value).hidden(),
        Col::text("act", "", 34.0, |_: &MoveRow| String::new()).render(move |ui: &mut egui::Ui, r: &MoveRow| {
            if r.0.document_id.is_none() && theme::row_button(ui, icon::TRASH, "Elimina il movimento").clicked() {
                delete_ref.set(Some(r.0.id));
            }
        }),
    ];
    // i comandi dell'articolo scelto stanno accanto ai suoi movimenti
    let chosen = selected.and_then(|id| rows.iter().find(|r| r.product.id == id)).map(|r| widgets::truncate(&format!("{} {}", r.product.code, r.product.description), 40));
    theme::split_row(
        ui,
        "magazzino:movimenti",
        |ui| match selected {
            Some(id) => {
                ui.label(theme::medium(match &chosen {
                    Some(name) => format!("Movimenti di {}", name),
                    None => "Movimenti dell'articolo scelto".to_string(),
                }));
                for (kind, t) in [(MoveKind::Load, "Carica"), (MoveKind::Unload, "Scarica"), (MoveKind::Adjust, "Rettifica")] {
                    if theme::button(ui, "", t).clicked() {
                        quick::open_move(ui.ctx(), kind, id);
                    }
                }
            }
            None => {
                ui.label(theme::medium("Ultimi movimenti"));
            }
        },
        |ui| st.moves_grid.toolbar(ui, cx.store, cx.msgs, &cols, &moves_rc, "Movimenti di magazzino"),
    );
    let h = ui.available_height() - 4.0;
    st.moves_grid.version = st.moves.version;
    st.moves_grid.empty = "Nessun movimento di magazzino";
    // in un riquadro suo: due tabelle nello stesso riquadro condividono le maniglie con cui si
    // allargano le colonne, e trascinarne una muoveva anche l'altra
    ui.push_id("movimenti", |ui| st.moves_grid.show(ui, cx.store, &cols, &moves_rc, |r| r.0.id, h, false, 22.0));
    if let Some(d) = open_req.get() {
        cx.nav.push(Nav::OpenDocument(d));
    }
    let ask = delete_req.get().and_then(|id| moves_rc.iter().find(|r| r.0.id == id)).map(|r| {
        let what = widgets::truncate(&format!("{} {}", r.1, r.2), 60);
        (r.0.id, format!("Eliminare il movimento del {} di {} ({})? La giacenza torna com'era prima.", r.0.date.format("%d/%m/%Y"), what.trim(), fmt_it_trim(r.0.qty, 0, 3)))
    });
    if let Some(id) = widgets::ask_first(ui.ctx(), "Elimina movimento", ask) {
        cx.msgs.check(cx.store.delete_manual_stock_move(id), "Movimento eliminato");
    }
}

fn manage_window(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, warehouses: &[Warehouse]) {
    if !st.managing {
        return;
    }
    let mut open = true;
    let mut ask = None;
    crate::ui::theme::window("Magazzini").open(&mut open).default_width(560.0).show(ui.ctx(), |ui| {
        egui::Grid::new("whs").striped(true).num_columns(5).spacing([16.0, 5.0]).show(ui, |ui| {
            widgets::heads(ui, &["Nome", "Indirizzo", "Predefinito", "Attivo", ""]);
            for w in warehouses {
                ui.label(&w.name);
                ui.label(&w.address);
                ui.label(if w.is_default { "sì" } else { "" });
                ui.label(if w.active { "sì" } else { "no" });
                ui.horizontal(|ui| {
                    if theme::row_button(ui, icon::PENCIL_SIMPLE, "Modifica").clicked() {
                        st.wh_edit = Some(w.clone());
                    }
                    if !w.is_default && theme::row_button(ui, icon::TRASH, "Elimina il magazzino").clicked() {
                        ask = Some((w.id, format!("Eliminare il magazzino «{}»?", w.name)));
                    }
                });
                ui.end_row();
            }
        });
        ui.add_space(6.0);
        if theme::button(ui, icon::PLUS, "Nuovo magazzino").clicked() {
            st.wh_edit = Some(Warehouse { active: true, ..Default::default() });
        }
        let mut done = false;
        if let Some(w) = &mut st.wh_edit {
            ui.separator();
            egui::Grid::new("wh_form").num_columns(2).spacing([12.0, 7.0]).show(ui, |ui| {
                ui.label("Nome");
                widgets::sized(ui, egui::TextEdit::singleline(&mut w.name).hint_text("es. Negozio, Deposito esterno"), 220.0);
                ui.end_row();
                ui.label("Indirizzo");
                widgets::sized(ui, egui::TextEdit::singleline(&mut w.address), 300.0);
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut w.is_default, "Predefinito (usato quando il documento non indica un magazzino)");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut w.active, "Attivo");
                ui.end_row();
                ui.label("Note");
                widgets::sized(ui, egui::TextEdit::singleline(&mut w.notes), 300.0);
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() && cx.msgs.check(cx.store.save_warehouse(w), "Magazzino salvato").is_some() {
                    done = true;
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    done = true;
                }
            });
            ui.label(theme::muted("Rinominando un magazzino si aggiornano anche movimenti e documenti che lo citano."));
        }
        if done {
            st.wh_edit = None;
        }
        ui.separator();
        ui.label(theme::medium("Ultimi trasferimenti"));
        let (list, _) = super::memo(ui.ctx(), "ultimi_trasferimenti", cx.store.generation(), (), || {
            cx.store.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::StockTransfer], limit: Some(15), ..Default::default() }).unwrap_or_default()
        });
        for d in list.iter() {
            if ui.link(format!("{} n. {} del {} · {}", d.kind.label(), d.number_label, d.date.format("%d/%m/%Y"), d.status.label())).clicked() {
                cx.nav.push(Nav::OpenDocument(d.id));
            }
        }
        if list.is_empty() {
            ui.label(theme::muted("Nessun trasferimento"));
        }
    });
    if let Some(id) = widgets::ask_first(ui.ctx(), "Elimina magazzino", ask) {
        cx.msgs.check(cx.store.delete_warehouse(id), "Magazzino eliminato");
    }
    if !open {
        st.managing = false;
    }
}

/// Proposta di riordino: quantità e fornitore modificabili, poi un ordine in bozza per
/// fornitore.
fn reorder_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let Some(rows) = st.reorder.as_mut() else { return };
    let mut close = false;
    let mut create = false;
    let mut change: Option<(usize, i64)> = None;
    crate::ui::theme::window(format!("{}  Riordino degli articoli sotto scorta", icon::SHOPPING_CART))
        .id(egui::Id::new("reorder_window"))
        .resizable(true)
        .default_size([980.0, 520.0])
        .show(ctx, |ui| {
            if rows.is_empty() {
                ui.label("Nessun articolo da riordinare: disponibilità e merce in arrivo coprono le scorte minime.");
                ui.add_space(8.0);
                close = theme::button(ui, icon::X, "Chiudi").clicked();
                return;
            }
            // nelle finestre strette articolo e fornitore cedono spazio ai numeri
            let room = ctx.screen_rect().width() - 64.0;
            let (article_w, supplier_w) = if room < 940.0 { (180.0, 150.0) } else { (260.0, 200.0) };
            ui.set_min_width(room.min(940.0));
            ui.label(theme::muted("Disponibile previsto = giacenza − impegnato dai clienti + in arrivo dai fornitori. Si propone quanto manca alla scorta minima, al multiplo d'ordine dell'articolo."));
            ui.add_space(6.0);
            let table = egui::ScrollArea::both().max_height(400.0).show(ui, |ui| {
                egui::Grid::new("reorder_grid").striped(true).num_columns(10).spacing([12.0, 5.0]).show(ui, |ui| {
                    widgets::heads(ui, &["", "Articolo", ">Giacenza", ">Impegnato", ">In arrivo", ">Minima", ">Da ordinare", "Fornitore", ">Prezzo"]);
                    for (i, (on, l)) in rows.iter_mut().enumerate() {
                        ui.checkbox(on, "");
                        ui.horizontal(|ui| {
                            ui.set_width(article_w);
                            ui.add(egui::Label::new(format!("{}  {}", l.code, l.description)).truncate()).on_hover_text(&l.description);
                        });
                        for v in [l.stock, l.committed, l.incoming, l.min_stock] {
                            widgets::right(ui, fmt_it_trim(v, 0, 3));
                        }
                        super::grid::right_cell(ui, |ui| {
                            widgets::dec_field(ui, ("reorder_qty", i), &mut l.qty, 70.0, 3);
                        });
                        let name = if l.supplier_name.is_empty() { "scegli...".to_string() } else { l.supplier_name.clone() };
                        if let Some(p) = widgets::party_picker(ui, cx.store, &format!("reorder_sup_{}", i), &name, Some(openfatt_core::model::PartyRole::Supplier), supplier_w) {
                            change = Some((i, p.id));
                        }
                        widgets::right(ui, eur(l.price));
                        ui.end_row();
                    }
                });
            });
            super::grid::note_sideways(&table);
            ui.add_space(8.0);
            let chosen: Vec<&openfatt_store::ReorderLine> = rows.iter().filter(|(on, l)| *on && l.qty > Decimal::ZERO).map(|(_, l)| l).collect();
            let suppliers: std::collections::BTreeSet<i64> = chosen.iter().filter_map(|l| l.supplier_id).collect();
            let missing = chosen.iter().filter(|l| l.supplier_id.is_none()).count();
            ui.horizontal(|ui| {
                let label = if suppliers.is_empty() { "Crea gli ordini a fornitore".to_string() } else { format!("Crea {}", widgets::count(suppliers.len(), "ordine a fornitore", "ordini a fornitore")) };
                if theme::primary_enabled(ui, !suppliers.is_empty(), icon::CHECK, &label).clicked() {
                    create = true;
                }
                if theme::button(ui, icon::X, "Chiudi").clicked() {
                    close = true;
                }
                if missing > 0 {
                    ui.label(RichText::new(if missing == 1 { "1 articolo senza fornitore: sceglierlo o resterà fuori".to_string() } else { format!("{} articoli senza fornitore: sceglierlo o resteranno fuori", missing) }).color(theme::WARNING));
                }
            });
        });
    if let Some((i, sup)) = change {
        if let Some((_, l)) = rows.get_mut(i) {
            match cx.store.reorder_with_supplier(l, sup) {
                Ok(n) => *l = n,
                Err(e) => cx.msgs.err(e.to_string()),
            }
        }
    }
    if create {
        let lines: Vec<openfatt_store::ReorderLine> = rows.iter().filter(|(on, _)| *on).map(|(_, l)| l.clone()).collect();
        match cx.store.create_reorder_orders(&lines) {
            Ok((docs, skipped)) => {
                cx.msgs.ok(format!("{}{}", widgets::count(docs.len(), "ordine a fornitore creato in bozza", "ordini a fornitore creati in bozza"), if skipped.is_empty() { String::new() } else { format!(" ({})", widgets::count(skipped.len(), "articolo senza fornitore escluso", "articoli senza fornitore esclusi")) }));
                cx.nav.push(Nav::Go(super::Screen::Documents(super::DocGroup::SupplierOrders)));
                close = true;
            }
            Err(e) => cx.msgs.err(e.to_string()),
        }
    }
    if close {
        st.reorder = None;
    }
}
