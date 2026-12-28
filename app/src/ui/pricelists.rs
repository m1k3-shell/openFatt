//! Listini prezzi: definizione, prezzi specifici per articolo, scaglioni di quantità.

use std::collections::HashMap;

use eframe::egui::{self, RichText};
use openfatt_core::model::Product;
use openfatt_core::money::{fmt_it_trim, round2};
use openfatt_core::pricing::{PriceBase, PriceList, PriceListItem, PriceListKind};
use rust_decimal::Decimal;

use super::grid::{right_cell, Col, Grid, Val};
use super::quick::Ref;
use super::theme::{self, icon};
use super::widgets::{self, eur, GRAY, ORANGE};
use super::Ctx;

#[derive(Default)]
pub struct State {
    selected: Option<i64>,
    editing: Option<PriceList>,
    search: String,
    breaks_for: Option<i64>,
    new_break: (Decimal, Decimal),
    confirm_delete: Option<i64>,
    grid: Grid,
}

impl State {
    /// Stato con un listino già selezionato (per nome).
    pub fn preset(store: &openfatt_store::Store, name: &str) -> Self {
        let l = store.price_lists().unwrap_or_default().into_iter().find(|l| l.name.eq_ignore_ascii_case(name));
        State { selected: l.as_ref().map(|l| l.id), editing: l, ..Default::default() }
    }
}

/// Un articolo nella tabella dei prezzi.
struct PriceRow {
    product: Product,
    /// Aliquota IVA dell'articolo.
    rate: Decimal,
    /// Prezzo di partenza della formula: di vendita, costo o di un altro listino.
    base: Option<Decimal>,
    /// Prezzo netto nel listino.
    net: Option<Decimal>,
    /// Prezzo scritto a mano al posto della formula, con la soglia sotto cui è salvato.
    specific: Option<PriceListItem>,
    /// Prezzi per quantità.
    breaks: Vec<PriceListItem>,
}

impl PriceRow {
    fn gross(&self) -> Option<Decimal> {
        self.net.map(|v| round2(v * (Decimal::ONE + self.rate / Decimal::ONE_HUNDRED)))
    }
}

/// Quello che mostra la tabella dei prezzi, letto una volta e non a ogni disegno.
fn load_prices(store: &openfatt_store::Store, list: &PriceList, search: &str) -> Vec<PriceRow> {
    let products = store.products(search, false).unwrap_or_default();
    let mut items: HashMap<i64, Vec<PriceListItem>> = HashMap::new();
    for i in store.price_list_items(list.id).unwrap_or_default() {
        items.entry(i.product_id).or_default().push(i);
    }
    let net = store.list_prices_for(list.id, &products).unwrap_or_default();
    let base = match list.base {
        PriceBase::List(id) => store.list_prices_for(id, &products).unwrap_or_default(),
        _ => HashMap::new(),
    };
    let rates: HashMap<i64, Decimal> = store.vat_codes().unwrap_or_default().into_iter().map(|v| (v.id, v.rate)).collect();
    products
        .into_iter()
        .map(|p| {
            let (specific, breaks): (Vec<_>, Vec<_>) = items.remove(&p.id).unwrap_or_default().into_iter().partition(|i| i.min_qty <= Decimal::ONE);
            PriceRow {
                rate: p.vat_id.and_then(|id| rates.get(&id)).copied().unwrap_or(Decimal::from(22)),
                base: match list.base {
                    PriceBase::Cost => Some(p.cost),
                    PriceBase::SalePrice => Some(p.price),
                    PriceBase::List(_) => base.get(&p.id).copied(),
                },
                net: net.get(&p.id).copied(),
                specific: specific.into_iter().next(),
                breaks,
                product: p,
            }
        })
        .collect()
}

/// Arrotondamenti proposti per i prezzi: testo, valore e decimali.
const ROUNDINGS: [(&str, i64, u32); 6] = [("nessuno", 0, 0), ("0,01", 1, 2), ("0,05", 5, 2), ("0,10", 10, 2), ("0,50", 50, 2), ("1,00", 100, 2)];

fn rounding_label(d: Decimal) -> String {
    ROUNDINGS.iter().find(|(_, n, s)| Decimal::new(*n, *s) == d).map(|(l, _, _)| l.to_string()).unwrap_or_else(|| openfatt_core::money::fmt_it_trim(d, 0, 2))
}

/// Scelta dell'arrotondamento di un prezzo.
pub fn rounding_combo(ui: &mut egui::Ui, id: &str, step: &mut Decimal) {
    egui::ComboBox::from_id_salt(id).selected_text(rounding_label(*step)).show_ui(ui, |ui| {
        for (lab, n, sc) in ROUNDINGS {
            ui.selectable_value(step, Decimal::new(n, sc), lab);
        }
    });
}

fn list_form(ui: &mut egui::Ui, l: &mut PriceList, all: &[PriceList]) {
    egui::Grid::new("pl_form").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Nome");
        widgets::sized(ui, egui::TextEdit::singleline(&mut l.name).hint_text("es. Rivenditori"), 240.0);
        ui.end_row();
        ui.label("Tipo");
        ui.vertical(|ui| {
            theme::choice(ui, &mut l.kind, PriceListKind::Derived, "Calcolato con una formula");
            theme::choice(ui, &mut l.kind, PriceListKind::Manual, "Prezzi inseriti a mano");
        });
        ui.end_row();
        if l.kind == PriceListKind::Derived {
            ui.label("Calcolato da");
            let base_text = match l.base {
                PriceBase::SalePrice => "Prezzo di vendita".to_string(),
                PriceBase::Cost => "Costo d'acquisto".to_string(),
                PriceBase::List(id) => format!("Listino {}", all.iter().find(|x| x.id == id).map(|x| x.name.clone()).unwrap_or_default()),
            };
            egui::ComboBox::from_id_salt("pl_base").width(248.0).selected_text(base_text).show_ui(ui, |ui| {
                ui.selectable_value(&mut l.base, PriceBase::SalePrice, "Prezzo di vendita");
                ui.selectable_value(&mut l.base, PriceBase::Cost, "Costo d'acquisto");
                for o in all.iter().filter(|o| o.id != l.id) {
                    ui.selectable_value(&mut l.base, PriceBase::List(o.id), format!("Listino {}", o.name));
                }
            });
            ui.end_row();
            ui.label("Variazione %");
            ui.horizontal(|ui| {
                widgets::dec_field(ui, "pl_pct", &mut l.percent, 70.0, 3);
                ui.label(RichText::new("− sconto, + ricarico").small().color(GRAY));
            });
            ui.end_row();
            ui.label("Arrotondamento");
            rounding_combo(ui, "pl_round", &mut l.round_to);
            ui.end_row();
        }
        ui.label("Prezzi");
        ui.checkbox(&mut l.vat_included, "IVA inclusa (listino al pubblico)");
        ui.end_row();
        ui.label("Valido dal / al");
        ui.horizontal(|ui| {
            widgets::opt_date_field(ui, "pl_from", &mut l.valid_from);
            ui.label("–");
            widgets::opt_date_field(ui, "pl_to", &mut l.valid_to);
        });
        ui.end_row();
        ui.label("");
        ui.checkbox(&mut l.active, "Attivo");
        ui.end_row();
        ui.label("Note");
        widgets::sized(ui, egui::TextEdit::singleline(&mut l.notes), 240.0);
        ui.end_row();
    });
}

/// Un listino dell'elenco: nome, com'è calcolato e quanti soggetti lo usano. Vero quando lo si sceglie.
fn list_row(ui: &mut egui::Ui, l: &PriceList, about: &str, users: usize, selected: bool) -> bool {
    let t = theme::tint();
    let (fill, border) = if selected { (t.soft, t.main) } else { (theme::SURFACE, theme::BORDER) };
    let r = egui::Frame::new().fill(fill).stroke(egui::Stroke::new(1.0_f32, border)).corner_radius(3).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !l.active {
                    theme::pill(ui, "non attivo", theme::Tone::Neutral);
                }
                ui.label(RichText::new(widgets::count(users, "soggetto", "soggetti")).size(12.5).color(theme::INK_SOFT));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(theme::medium(&l.name)).truncate());
                });
            });
        });
        ui.add(egui::Label::new(RichText::new(about).size(12.5).color(theme::INK_SOFT)).truncate());
    });
    r.response.interact(egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let mut new = false;
    theme::title_row(ui, &[], "Listini", None, |ui| new = theme::primary(ui, icon::PLUS, "Nuovo listino").clicked());
    let gen = cx.store.generation();
    let ctx = ui.ctx().clone();
    let (known, _) = super::memo(&ctx, "listini", gen, (), || {
        let lists = cx.store.price_lists().unwrap_or_default();
        let usage: HashMap<i64, usize> = lists.iter().map(|l| (l.id, cx.store.price_list_usage(l.id).unwrap_or(0))).collect();
        (lists, usage)
    });
    let (lists, usage) = &*known;

    if let Some(id) = st.confirm_delete {
        match widgets::confirm(ui.ctx(), "Elimina listino", "Eliminare il listino e i suoi prezzi specifici?") {
            Some(true) => {
                if cx.msgs.check(cx.store.delete_price_list(id), "Listino eliminato").is_some() {
                    st.selected = None;
                    st.editing = None;
                }
                st.confirm_delete = None;
            }
            Some(false) => st.confirm_delete = None,
            None => {}
        }
    }

    // appena entrati si vede già il primo, invece di una pagina vuota
    if let (None, None, Some(l)) = (st.selected, &st.editing, lists.first()) {
        (st.selected, st.editing) = (Some(l.id), Some(l.clone()));
    }
    if new {
        st.editing = Some(PriceList { name: "Nuovo listino".into(), percent: Decimal::from(-10), ..Default::default() });
        st.selected = None;
        st.breaks_for = None;
    }

    // (accanto ai dati la tabella dei prezzi deve starci senza scorrere di lato)
    if ui.available_width() < 1212.0 {
        definition(ui, cx, st, lists, usage);
        ui.add_space(8.0);
        prices(ui, cx, st, lists);
    } else {
        let side = egui::SidePanel::left("listini").resizable(false).exact_width(410.0).show_separator_line(false);
        theme::panel(ui, side, egui::Frame::new().inner_margin(egui::Margin { right: 8, ..egui::Margin::ZERO }), |ui| {
            egui::ScrollArea::vertical().id_salt("listini_dati").show(ui, |ui| definition(ui, cx, st, lists, usage));
        });
        theme::panel(ui, egui::CentralPanel::default(), egui::Frame::new(), |ui| prices(ui, cx, st, lists));
    }
}

/// Elenco dei listini e dati di quello scelto.
fn definition(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, lists: &[PriceList], usage: &HashMap<i64, usize>) {
    if lists.is_empty() {
        theme::card(ui, "Nessun listino", |_| {}, |ui| {
            ui.label("Con i listini lo stesso articolo ha prezzi diversi per gruppi di clienti. Esempi: «Rivenditori» = prezzo di vendita −15%; «Ingrosso» = costo +30%; «Pubblico» IVA inclusa, arrotondato a 0,10.");
        });
    } else {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            // tanti listini scorrono per conto loro: i dati di quello scelto restano sotto
            egui::ScrollArea::vertical().id_salt("listini_elenco").auto_shrink([false, true]).max_height(260.0).show(ui, |ui| {
                for l in lists {
                    let base_name = match l.base {
                        PriceBase::List(id) => lists.iter().find(|x| x.id == id).map(|x| x.name.as_str()).unwrap_or_default(),
                        _ => "",
                    };
                    if list_row(ui, l, &l.describe(base_name), usage.get(&l.id).copied().unwrap_or(0), st.selected == Some(l.id)) {
                        st.selected = Some(l.id);
                        st.editing = Some(l.clone());
                        st.breaks_for = None;
                    }
                }
            });
        });
    }
    let Some(l) = &mut st.editing else { return };
    ui.add_space(8.0);
    theme::card(ui, if l.id == 0 { "Listino nuovo" } else { "Dati del listino" }, |_| {}, |ui| {
        list_form(ui, l, lists);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::FLOPPY_DISK, "Salva listino").clicked() {
                if let Some(saved) = cx.msgs.check(cx.store.save_price_list(l), "Listino salvato") {
                    st.selected = Some(saved.id);
                    *l = saved;
                }
            }
            if l.id != 0 && theme::button(ui, icon::TRASH, "Elimina").clicked() {
                st.confirm_delete = Some(l.id);
            }
        });
        ui.add_space(4.0);
        ui.label(theme::muted("Il listino si assegna al cliente o al fornitore nella sua scheda. Le condizioni particolari del soggetto hanno la precedenza sul listino."));
    });
}

/// Prezzi degli articoli nel listino scelto.
fn prices(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, lists: &[PriceList]) {
    let Some(list) = st.selected.and_then(|id| lists.iter().find(|l| l.id == id)).cloned() else {
        theme::card(ui, "Prezzi del listino", |_| {}, |ui| {
            ui.label(theme::muted(if st.editing.is_some() { "Salvare il listino per vedere e modificare i prezzi degli articoli" } else { "Selezionare un listino per vedere e modificare i prezzi degli articoli" }));
        });
        return;
    };
    let search = super::settled(ui.ctx(), "listino_articoli", &st.search);
    let (rows, version) = super::memo(ui.ctx(), "listino_articoli", cx.store.generation(), (list.id, search.clone()), || load_prices(cx.store, &list, &search));
    let mut export = false;
    let title = format!("Prezzi del listino {}", list.name);
    theme::card(ui, &title, |ui| export = theme::button(ui, icon::FILE_CSV, "Esporta CSV").on_hover_text("Tutti gli articoli dell'elenco, con gli scaglioni di quantità").clicked(), |ui| {
        ui.label(theme::muted("Il prezzo specifico sostituisce la formula per quell'articolo; lasciandolo vuoto torna a valere la formula."));
        ui.add_space(2.0);
        let changes = std::cell::RefCell::new(Vec::new());
        let breaks = std::cell::Cell::new(None);
        let (changes_ref, breaks_ref) = (&changes, &breaks);
        let vat_in = list.vat_included;
        let cols: Vec<Col<PriceRow>> = vec![
            Col::text("code", "Codice", 80.0, |r: &PriceRow| r.product.code.clone()).opens(|r: &PriceRow| Some(Ref::Product(r.product.id))),
            Col::text("desc", "Descrizione", 230.0, |r: &PriceRow| r.product.description.clone()).opens(|r: &PriceRow| Some(Ref::Product(r.product.id))),
            Col::text("cat", "Categoria", 130.0, |r: &PriceRow| r.product.category.clone()).hidden().group(),
            Col::new(
                "base",
                match list.base {
                    PriceBase::SalePrice => "Vendita",
                    PriceBase::Cost => "Costo",
                    PriceBase::List(_) => "Partenza",
                },
                75.0,
                |r: &PriceRow| r.base.map(Val::Money).unwrap_or(Val::Text(String::new())),
            )
            .right(),
            Col::new("price", "Nel listino", 85.0, |r: &PriceRow| r.net.map(|v| Val::Money(round2(v))).unwrap_or(Val::Text(String::new()))).right().render(|ui, r: &PriceRow| {
                right_cell(ui, |ui| {
                    match r.net {
                        Some(v) => ui.label(theme::medium(eur(round2(v)))),
                        None => ui.label(RichText::new("—").color(ORANGE)).on_hover_text("Nessun prezzo: vale il prezzo base dell'articolo"),
                    };
                });
            }),
            Col::new("gross", "IVA inclusa", 85.0, |r: &PriceRow| r.gross().map(Val::Money).unwrap_or(Val::Text(String::new()))).right(),
            Col::new("special", if vat_in { "Specifico (ivato)" } else { "Specifico (netto)" }, 130.0, |r: &PriceRow| r.specific.as_ref().map(|i| Val::Money(i.price)).unwrap_or(Val::Text(String::new()))).right().render(move |ui, r: &PriceRow| {
                if let Some(v) = special_field(ui, r) {
                    changes_ref.borrow_mut().push(v);
                }
            }),
            Col::new("breaks", "Scaglioni", 95.0, |r: &PriceRow| Val::Num(Decimal::from(r.breaks.len()), 0)).render(move |ui, r: &PriceRow| {
                let n = r.breaks.len();
                if ui.link(if n == 0 { "aggiungi".to_string() } else { widgets::count(n, "scaglione", "scaglioni") }).on_hover_text("Prezzi diversi per quantità").clicked() {
                    breaks_ref.set(Some((r.product.id, r.net.map(round2).unwrap_or_default())));
                }
            }),
        ];
        theme::split_row(
            ui,
            "listino:elenco",
            |ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text(format!("{}  articolo", icon::MAGNIFYING_GLASS)), 200.0);
            },
            |ui| st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &rows, &title),
        );
        st.grid.name = "listino";
        st.grid.version = version;
        st.grid.empty = if search.trim().is_empty() { "Ancora nessun articolo in anagrafica" } else { "Nessun articolo trovato" };
        let h = ui.available_height() - 4.0;
        st.grid.show(ui, cx.store, &cols, &rows, |r| r.product.id, h, false, 26.0);
        drop(cols);
        if let Some((id, price)) = breaks.get() {
            st.breaks_for = Some(id);
            st.new_break = (Decimal::from(10), price);
        }
        for (product, min_qty, price) in changes.into_inner() {
            cx.msgs.check(cx.store.set_price_list_item(list.id, product, min_qty, price), "");
        }
    });
    if export {
        export_csv(cx, &list, &rows);
    }
    breaks_window(ui, cx, st, &list, &rows);
}

/// Prezzo scritto a mano per un articolo. Restituisce articolo, soglia e prezzo da registrare.
fn special_field(ui: &mut egui::Ui, r: &PriceRow) -> Option<(i64, Decimal, Option<Decimal>)> {
    let id = ui.make_persistent_id(("plspec", r.product.id));
    let now = r.specific.as_ref().map(|i| i.price);
    let min_qty = r.specific.as_ref().map(|i| i.min_qty).unwrap_or_default();
    let mut out = None;
    right_cell(ui, |ui| {
        // il posto del pulsante c'è sempre: i campi restano incolonnati
        let back = ui.add_visible(now.is_some(), egui::Button::new(RichText::new(icon::X).size(13.0)).frame(false)).on_hover_text("Torna alla formula").clicked();
        let mut buf: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| now.map(|v| fmt_it_trim(v, 2, 4)).unwrap_or_default());
        let valid = buf.trim().is_empty() || openfatt_core::money::parse_dec(&buf).is_some_and(|v| !v.is_sign_negative());
        let field = egui::TextEdit::singleline(&mut buf).horizontal_align(egui::Align::RIGHT).hint_text("formula").text_color(if valid { theme::INK } else { theme::NEGATIVE });
        let f = widgets::sized(ui, field, 78.0);
        widgets::choose_on_click(ui, &f);
        if f.lost_focus() {
            let value = if buf.trim().is_empty() { None } else { openfatt_core::money::parse_dec(&buf) };
            if valid && value != now {
                out = Some((r.product.id, min_qty, value));
            }
            ui.data_mut(|d| d.remove::<String>(id));
        } else if f.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, buf));
        }
        if back {
            ui.data_mut(|d| d.remove::<String>(id));
            out = Some((r.product.id, min_qty, None));
        }
    });
    out
}

/// Il listino in CSV: una riga per articolo e una per ogni scaglione di quantità.
fn list_csv(store: &openfatt_store::Store, list: &PriceList, rows: &[PriceRow]) -> String {
    use openfatt_interop::csv::{amount, field};
    let mut csv = String::from("Codice;Descrizione;U.M.;Prezzo netto;IVA;Prezzo IVA inclusa;Da quantità\r\n");
    for r in rows {
        let p = &r.product;
        for q in std::iter::once(Decimal::ONE).chain(r.breaks.iter().map(|i| i.min_qty)) {
            let Ok(Some((net, _))) = store.list_price_of(list.id, p, q) else { continue };
            let gross = net * (Decimal::ONE + r.rate / Decimal::ONE_HUNDRED);
            let plain = |d: Decimal| d.normalize().to_string().replace('.', ",");
            csv.push_str(&[field(&p.code), field(&p.description), field(&p.unit), amount(net), plain(r.rate), amount(gross), plain(q)].join(";"));
            csv.push_str("\r\n");
        }
    }
    csv
}

fn export_csv(cx: &mut Ctx, list: &PriceList, rows: &[PriceRow]) {
    if let Some(path) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(format!("Listino {}.csv", crate::services::safe_name(&list.name))).save_file() {
        cx.msgs.check(std::fs::write(path, openfatt_interop::csv::for_excel(&list_csv(cx.store, list, rows))), "Listino esportato");
    }
}

/// Prezzi per quantità di un articolo.
fn breaks_window(ui: &egui::Ui, cx: &mut Ctx, st: &mut State, list: &PriceList, rows: &[PriceRow]) {
    let Some(pid) = st.breaks_for else { return };
    let row = rows.iter().find(|r| r.product.id == pid);
    let mut close = false;
    let mut remove = None;
    theme::window("Scaglioni di quantità").id(egui::Id::new("scaglioni")).resizable(false).show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        if let Some(r) = row {
            ui.label(theme::medium(format!("{} {}", r.product.code, r.product.description).trim()));
        }
        ui.label(theme::muted(format!("Prezzo {} per quantità uguali o superiori alla soglia.", if list.vat_included { "IVA inclusa" } else { "netto" })));
        ui.add_space(6.0);
        match row.map(|r| r.breaks.as_slice()).unwrap_or_default() {
            [] => {
                ui.label("Ancora nessuno scaglione: vale lo stesso prezzo per ogni quantità.");
            }
            breaks => {
                egui::Grid::new("breaks").striped(true).num_columns(4).spacing([24.0, 5.0]).show(ui, |ui| {
                    widgets::heads(ui, &[">Da quantità", ">Prezzo", ""]);
                    for i in breaks {
                        widgets::right(ui, fmt_it_trim(i.min_qty, 0, 3));
                        widgets::right(ui, theme::medium(fmt_it_trim(i.price, 2, 4)));
                        if theme::row_button(ui, icon::TRASH, "Togli lo scaglione").clicked() {
                            remove = Some(i.min_qty);
                        }
                        ui.end_row();
                    }
                });
            }
        }
        ui.add_space(6.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Da");
            widgets::dec_field(ui, "nb_q", &mut st.new_break.0, 60.0, 3);
            ui.label("pezzi, prezzo €");
            widgets::money_field(ui, "nb_p", &mut st.new_break.1, 80.0, 4);
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::PLUS, "Aggiungi").clicked() {
                if st.new_break.0 <= Decimal::ONE {
                    cx.msgs.warn("La soglia deve essere superiore a 1");
                } else {
                    cx.msgs.check(cx.store.set_price_list_item(list.id, pid, st.new_break.0, Some(st.new_break.1)), "Scaglione aggiunto");
                }
            }
            if theme::button(ui, icon::X, "Chiudi").clicked() {
                close = true;
            }
        });
    });
    if let Some(q) = remove {
        cx.msgs.check(cx.store.set_price_list_item(list.id, pid, q, None), "");
    }
    if close {
        st.breaks_for = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::headless::Headless;
    use super::*;
    use openfatt_core::dec;

    fn store() -> openfatt_store::Store {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        s
    }

    fn load(s: &openfatt_store::Store) -> (PriceList, Vec<PriceRow>) {
        let l = s.price_lists().unwrap().into_iter().find(|l| l.name == "Rivenditori").unwrap();
        let rows = load_prices(s, &l, "");
        (l, rows)
    }

    /// Prezzo scritto a mano nella tabella: vale al posto della formula, e svuotandolo la formula
    /// torna; gli scaglioni restano dove sono.
    #[test]
    fn prezzo_specifico_scritto_e_tolto() {
        let s = store();
        let (mut ui, mut msgs, mut nav, mut st) = (Headless::new(), super::super::Msgs::default(), Vec::new(), State { search: "Colla".into(), ..State::preset(&s, "Rivenditori") });
        macro_rules! draw {
            () => {
                &mut |x: &egui::Context| {
                    theme::install(x);
                    egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &mut st));
                }
            };
        }
        ui.settle(draw!());
        let price = |s: &openfatt_store::Store, code: &str| {
            let r = load(s).1.into_iter().find(|r| r.product.code == code).unwrap();
            (r.net, r.specific.map(|i| i.price), r.breaks.len())
        };
        assert_eq!(price(&s, "COL01").1, None);
        let formula = price(&s, "COL01").0;
        ui.click_on_top("formula", draw!());
        ui.type_text("5,25", draw!());
        ui.key(egui::Key::Tab, draw!());
        ui.settle(draw!());
        assert_eq!(price(&s, "COL01"), (Some(dec!(5.25)), Some(dec!(5.25)), 0));
        ui.click("5,25", draw!());
        ui.key(egui::Key::Tab, draw!());
        assert_eq!(price(&s, "COL01").1, Some(dec!(5.25)), "senza cambiare niente resta com'era");
        ui.click(icon::X, draw!());
        ui.settle(draw!());
        assert_eq!(price(&s, "COL01"), (formula, None, 0));
        assert_eq!(price(&s, "SED01").2, 1, "gli scaglioni non si toccano");
    }

    /// Il file del listino ha i decimali con la virgola, nessun punto delle migliaia e una riga
    /// per ogni scaglione.
    #[test]
    fn listino_in_csv() {
        let s = store();
        let mut p = s.product_by_code("SCR01").unwrap().unwrap();
        (p.price, p.description) = (dec!(12500), "=Scrivania; grande".into());
        s.save_product(&p).unwrap();
        let (l, rows) = load(&s);
        let csv = list_csv(&s, &l, &rows);
        assert!(csv.lines().any(|r| r.starts_with("SCR01;\"'=Scrivania; grande\";") && r.contains(";10625,00;22;12962,50;1")), "{}", csv);
        let chairs: Vec<&str> = csv.lines().filter(|r| r.starts_with("SED01;")).collect();
        assert_eq!(chairs.len(), 2, "{:?}", chairs);
        assert!(chairs[1].contains(";119,00;22;145,18;10"), "{}", chairs[1]);
    }
}
