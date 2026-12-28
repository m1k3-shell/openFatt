//! Articoli, servizi e listini.

use std::collections::HashMap;

use eframe::egui::{self, RichText};
use openfatt_core::model::{Component, PartyRole, Product, ProductKind, Tracking, VariantBarcode};
use openfatt_core::money::fmt_it_trim;
use rust_decimal::Decimal;

use super::grid::{Col, Grid, Val};
use super::theme::{self, icon};
use super::widgets::{self, GRAY, ORANGE};
use super::Ctx;

pub struct State {
    search: String,
    selected: Option<i64>,
    editing: Option<Product>,
    confirm_delete: Option<i64>,
    show_inactive: bool,
    reprice: Option<Reprice>,
    /// Listino Metel letto, da scrivere nell'archivio appena l'avviso è sullo schermo.
    metel: Option<openfatt_interop::metel::MetelList>,
    grid: Grid,
    multi: Option<Multi>,
    comp_search: String,
    data: super::Cache<(String, bool), Vec<Product>>,
    stock_cache: super::Cache<(), HashMap<i64, Decimal>>,
    suppliers: super::Cache<(), Suppliers>,
    attachments: Option<super::linetools::Attachments>,
    /// Foto della scheda completa, con la versione dei dati da cui viene.
    photo: Option<((i64, u64), Option<egui::TextureHandle>)>,
    /// Listino mostrato nell'elenco (vuoto = prezzo base) e prezzi netti o ivati
    list_sel: Option<i64>,
    ivati: bool,
    list_prices: super::Cache<Option<i64>, HashMap<i64, Decimal>>,
    price_title: (String, &'static str),
    /// Scheda laterale
    panel: Option<Product>,
    panel_dirty: bool,
    panel_gen: u64,
    panel_tab: u8,
    panel_rows: Vec<ListRow>,
    stock_info: super::quick::StockInfoCache,
    /// Note fissate: finestra aperta e ultimo articolo di cui si è mostrato l'avviso.
    pin_notes: Option<super::pinned::NotesDialog>,
    pin_seen: Option<i64>,
    /// Codice a barre della scheda (pistola) e descrizione da attivare dopo la lettura.
    barcode: super::barcode::Field,
    focus_description: bool,
}

/// Prezzo di un listino nella scheda dell'articolo.
struct ListRow {
    list: openfatt_core::pricing::PriceList,
    net: Option<Decimal>,
    overridden: bool,
    dirty: bool,
}

impl Default for State {
    fn default() -> Self {
        State { search: String::new(), selected: None, editing: None, confirm_delete: None, show_inactive: false, reprice: None, metel: None, grid: Grid::new("articoli"), multi: None, comp_search: String::new(), data: Default::default(), stock_cache: Default::default(), suppliers: Default::default(), attachments: None, photo: None, list_sel: None, ivati: false, list_prices: Default::default(), price_title: (String::new(), ""), panel: None, panel_dirty: false, panel_gen: 0, panel_tab: 0, panel_rows: Vec::new(), stock_info: Default::default(), pin_notes: None, pin_seen: None, barcode: Default::default(), focus_description: false }
    }
}

/// Fornitori in ordine alfabetico e per numero di scheda.
#[derive(Default)]
struct Suppliers {
    list: Vec<(i64, String)>,
    by_id: HashMap<i64, String>,
}

impl Suppliers {
    fn read(store: &openfatt_store::Store) -> Self {
        let list: Vec<(i64, String)> = store.parties(&openfatt_store::PartyFilter { role: Some(PartyRole::Supplier), ..Default::default() }).unwrap_or_default().iter().map(|p| (p.id, p.display_name())).collect();
        Suppliers { by_id: list.iter().cloned().collect(), list }
    }
    fn name(&self, id: Option<i64>) -> &str {
        id.and_then(|id| self.by_id.get(&id)).map(String::as_str).unwrap_or_default()
    }
}

/// Variazione dei prezzi degli articoli che si vedono in elenco, o di quelli selezionati.
struct Reprice {
    /// Articoli selezionati all'apertura della finestra: un clic sull'elenco dietro non cambia
    /// quali si modificano.
    selected: Vec<i64>,
    selected_only: bool,
    /// Il costo d'acquisto invece del prezzo di vendita.
    cost: bool,
    percent: Decimal,
    round_to: Decimal,
    /// L'arrotondamento si fa sul prezzo IVA inclusa.
    gross: bool,
    /// Confermata: si lavora appena l'avviso è sullo schermo.
    go: bool,
}

impl Reprice {
    fn new_value(&self, p: &Product, rate: Decimal) -> Decimal {
        let from = if self.cost { p.cost } else { p.price };
        openfatt_core::pricing::varied_price(from, self.percent, self.round_to, (self.gross && !self.cost).then_some(rate))
    }
}

/// Modifica di più articoli: ogni campo si applica solo se spuntato.
#[derive(Default)]
struct Multi {
    category: (bool, String),
    vat: (bool, Option<i64>),
    unit: (bool, String),
    supplier: (bool, Option<i64>),
    min_stock: (bool, Decimal),
    manage_stock: (bool, bool),
    active: (bool, bool),
}

impl State {
    /// Mostra un elemento trovato con la ricerca generale (se la scheda aperta si può lasciare).
    pub fn focus(&mut self, cx: &mut Ctx, id: i64, search: &str) -> bool {
        if !self.leave(cx) {
            return false;
        }
        self.search = search.to_string();
        self.selected = Some(id);
        self.editing = None;
        // aperto dalla ricerca: le note fissate si mostrano di nuovo
        self.pin_seen = None;
        true
    }

    /// La scheda a destra contiene modifiche (una nuova ancora vuota non conta).
    fn touched(&self) -> bool {
        self.panel_dirty && self.panel.as_ref().is_some_and(|p| p.id != 0 || *p != blank(p) || self.panel_rows.iter().any(|r| r.dirty))
    }

    /// Salva la scheda a destra con i prezzi dei listini.
    fn save_card(&mut self, cx: &mut Ctx) -> bool {
        let Some(p) = self.panel.clone().filter(|_| self.touched()) else { return true };
        let Some(saved) = save_panel(cx, &p, &mut self.panel_rows) else { return false };
        if p.id == 0 {
            self.selected = Some(saved.id);
            self.grid.select_only(saved.id);
        }
        self.panel = Some(saved);
        self.panel_dirty = false;
        true
    }

    /// Chiude la scheda a destra prima di aprirne un'altra: le modifiche si salvano da sole; se
    /// non si può, o se è un articolo nuovo con dei dati, resta aperta e si restituisce false.
    pub fn leave(&mut self, cx: &mut Ctx) -> bool {
        if self.touched() {
            if self.panel.as_ref().is_some_and(|p| p.id == 0) {
                cx.msgs.warn("Prima salva o annulla l'articolo nuovo");
                return false;
            }
            if !self.save_card(cx) {
                return false;
            }
        }
        self.discard_card();
        true
    }

    /// Apre la finestra con tutti i dati di un articolo. Quello appena scritto nella scheda a
    /// destra si salva prima: finestra e scheda sono lo stesso articolo.
    fn open_full(&mut self, cx: &mut Ctx, id: i64) {
        if self.panel.as_ref().is_some_and(|p| p.id == id) && !self.save_card(cx) {
            return;
        }
        self.editing = if id == 0 { self.panel.clone() } else { cx.store.product(id).ok().flatten() };
    }

    /// Articolo nuovo con i dati di un altro. I codici sono suoi e non si copiano: due articoli
    /// con lo stesso codice a barre renderebbero incerto il lettore.
    fn duplicate(&mut self, cx: &mut Ctx, id: i64) {
        self.open_full(cx, id);
        if let Some(p) = &mut self.editing {
            p.id = 0;
            p.version = 0;
            p.code.clear();
            p.barcode.clear();
            p.variants.barcodes.clear();
        }
    }

    fn discard_card(&mut self) {
        self.panel = None;
        self.panel_rows.clear();
        self.panel_dirty = false;
    }

    /// Rinuncia alle modifiche delle schede aperte.
    pub fn discard(&mut self) {
        self.discard_card();
        self.editing = None;
    }

    /// Schede con modifiche che si perderebbero chiudendo il programma o l'archivio.
    pub fn unsaved(&self, store: &openfatt_store::Store) -> Option<String> {
        let name = |p: &Product| if p.description.trim().is_empty() { "articolo nuovo".to_string() } else { format!("articolo {}", p.description.trim()) };
        if let Some(p) = self.panel.as_ref().filter(|_| self.touched()) {
            return Some(name(p));
        }
        let e = self.editing.as_ref()?;
        let same = if e.id == 0 { *e == blank(e) } else { store.product(e.id).ok().flatten().is_some_and(|p| p == *e) };
        (!same).then(|| name(e))
    }

    /// Salva le schede aperte (alla chiusura).
    pub fn save_open(&mut self, cx: &mut Ctx) -> bool {
        if !self.save_card(cx) {
            return false;
        }
        match &self.editing {
            Some(e) => {
                let ok = cx.msgs.check(cx.store.save_product(e), "Articolo salvato").is_some();
                if ok {
                    self.editing = None;
                }
                ok
            }
            None => true,
        }
    }

    /// Tornando alla schermata le note fissate ancora attive si mostrano di nuovo.
    pub fn rearm_pins(&mut self) {
        self.pin_seen = None;
    }
}

/// Ricalcola i prezzi dei listini dell'articolo (quelli inseriti a mano restano).
fn refresh_rows(cx: &Ctx, p: &Product, rows: &mut [ListRow]) {
    for r in rows.iter_mut().filter(|r| !r.overridden) {
        r.net = cx.store.list_price_of(r.list.id, p, Decimal::ZERO).ok().flatten().map(|x| x.0);
    }
}

fn load_rows(cx: &Ctx, p: &Product, lists: &[openfatt_core::pricing::PriceList]) -> Vec<ListRow> {
    let over = if p.id != 0 { cx.store.product_list_overrides(p.id).unwrap_or_default() } else { HashMap::new() };
    let mut rows: Vec<ListRow> = lists.iter().filter(|l| l.active).map(|l| ListRow { list: l.clone(), net: over.get(&l.id).copied(), overridden: over.contains_key(&l.id), dirty: false }).collect();
    // i prezzi specifici possono essere IVA inclusa: si legge sempre il netto calcolato
    for r in rows.iter_mut() {
        r.net = cx.store.list_price_of(r.list.id, p, Decimal::ZERO).ok().flatten().map(|x| x.0).or(r.net);
    }
    rows
}

fn save_panel(cx: &mut Ctx, p: &Product, rows: &mut [ListRow]) -> Option<Product> {
    let saved = cx.msgs.check(cx.store.save_product(p), "Prodotto salvato")?;
    save_rows(cx, &saved, rows);
    Some(saved)
}

/// Prezzi dei listini cambiati nella scheda.
fn save_rows(cx: &mut Ctx, saved: &Product, rows: &mut [ListRow]) {
    for r in rows.iter_mut().filter(|r| r.dirty) {
        let price = if r.overridden { r.net.map(|n| if r.list.vat_included { n * (Decimal::ONE + vat_of(cx, saved) / Decimal::ONE_HUNDRED) } else { n }) } else { None };
        cx.msgs.check(cx.store.set_price_list_item(r.list.id, saved.id, Decimal::ZERO, price), "");
        r.dirty = false;
    }
}

fn vat_of(cx: &Ctx, p: &Product) -> Decimal {
    p.vat_id.and_then(|id| cx.store.vat_codes().ok()?.into_iter().find(|v| v.id == id)).map(|v| v.rate).unwrap_or_default()
}

fn lab(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).size(12.5));
}

/// Campo di testo con menu a tendina delle voci già usate.
fn combo_text(ui: &mut egui::Ui, id: &str, v: &mut String, options: &[String], width: f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        changed |= widgets::sized(ui, egui::TextEdit::singleline(v), width).changed();
        ui.push_id(id, |ui| {
            // senza voci già usate si aprirebbe un menu vuoto
            ui.add_enabled_ui(!options.is_empty(), |ui| {
                theme::menu(ui, icon::CARET_DOWN, |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for o in options {
                            if ui.button(o).clicked() {
                                *v = o.clone();
                                changed = true;
                                ui.close_menu();
                            }
                        }
                    });
                });
            });
        });
    });
    changed
}

/// La scheda vuota di un articolo dello stesso tipo: serve a capire se una scheda nuova
/// contiene già dei dati.
fn blank(p: &Product) -> Product {
    let unit = if p.is_service { String::new() } else { Product::default().unit };
    Product { is_service: p.is_service, manage_stock: p.manage_stock, unit, vat_id: p.vat_id, ..Default::default() }
}

/// Apre a destra la scheda di un articolo o servizio nuovo.
fn new_card(st: &mut State, p: Product) {
    st.panel = Some(p);
    st.panel_dirty = true;
    st.panel_tab = 0;
    st.panel_rows.clear();
    st.selected = None;
    st.grid.selected.clear();
}

/// Scheda di un articolo nuovo, con il campo del codice a barre pronto per la pistola.
fn new_article(st: &mut State, vats: &[openfatt_core::model::VatCode], barcode: String) {
    let filled = !barcode.is_empty();
    new_card(st, Product { vat_id: vats.iter().find(|v| v.code == "22").map(|v| v.id), manage_stock: true, barcode, ..Default::default() });
    st.barcode.focus = !filled;
    st.focus_description = filled;
}

/// Invio nella ricerca (scritta o letta con la pistola): il codice a barre o il codice
/// dell'articolo lo apre; un solo articolo trovato si apre; un codice numerico che non c'è
/// apre un articolo nuovo con quel codice a barre.
fn on_search_enter(cx: &mut Ctx, st: &mut State, vats: &[openfatt_core::model::VatCode], found: &[i64]) {
    let code = st.search.trim().to_string();
    let new_unsaved = st.panel.as_ref().is_some_and(|p| p.id == 0);
    let open = |st: &mut State, id: i64| {
        st.selected = Some(id);
        st.grid.select_only(id);
    };
    if let Ok(Some(hit)) = cx.store.find_scanned(&code) {
        if new_unsaved {
            cx.msgs.warn(format!("{} è già l'articolo {} {}: prima salva o annulla l'articolo nuovo", code, hit.product.code, hit.product.description));
            return;
        }
        st.search.clear();
        open(st, hit.product.id);
        return;
    }
    match found {
        [id] if !new_unsaved => open(st, *id),
        // solo un codice numerico come quelli delle etichette (EAN, UPC, GTIN): una parola
        // scritta male non deve diventare un articolo
        [] if (6..=14).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit()) => {
            match st.panel.as_mut().filter(|p| p.id == 0) {
                // articolo nuovo ancora senza codice a barre: il codice letto è il suo
                Some(p) if p.barcode.trim().is_empty() => {
                    p.barcode = code.clone();
                    st.panel_dirty = true;
                    cx.msgs.ok(format!("Codice a barre {} nell'articolo nuovo", code));
                }
                Some(_) => {
                    cx.msgs.warn("Prima salva o annulla l'articolo nuovo");
                    return;
                }
                None => {
                    if !st.leave(cx) {
                        return;
                    }
                    new_article(st, vats, code.clone());
                    cx.msgs.ok(format!("Nessun articolo con codice {}: nuovo articolo con questo codice a barre", code));
                }
            }
            st.search.clear();
        }
        _ => {}
    }
}

/// Scheda a destra dell'elenco: si modifica direttamente e si salva da sola
/// quando si passa a un altro articolo.
fn side_panel(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, vats: &[openfatt_core::model::VatCode], lists: &[openfatt_core::pricing::PriceList], base_name: &str, stock: &HashMap<i64, Decimal>) {
    let gen = cx.store.generation();
    // un articolo nuovo ancora vuoto lascia il posto a quello scelto; con dei dati resta
    if st.selected.is_some() && st.panel.as_ref().is_some_and(|p| p.id == 0) && !st.leave(cx) {
        st.selected = None;
        st.grid.selected.clear();
    }
    let current = st.panel.as_ref().map(|p| p.id);
    let new_unsaved = current == Some(0);
    if !new_unsaved && (current != st.selected || (st.panel_gen != gen && !st.panel_dirty)) {
        if st.leave(cx) {
            st.panel = st.selected.and_then(|id| cx.store.product(id).ok().flatten());
            st.panel_rows = st.panel.as_ref().map(|p| load_rows(cx, p, lists)).unwrap_or_default();
        } else if let Some(id) = current {
            // non si può salvare: si resta sulla scheda, con i dati da correggere
            st.selected = Some(id);
            st.grid.select_only(id);
        }
    } else if new_unsaved && st.panel_rows.is_empty() {
        if let Some(p) = st.panel.clone() {
            st.panel_rows = load_rows(cx, &p, lists);
        }
    }
    let wanted = st.selected;
    st.panel_gen = cx.store.generation();
    // note fissate: si mostrano quando si sceglie un articolo, non a ogni ricaricamento
    if !new_unsaved && wanted != st.pin_seen {
        st.pin_seen = wanted;
        if let Some(p) = &st.panel {
            cx.msgs.pin("product", p.id, format!("{} {}", p.code, p.description).trim().to_string());
        }
    }
    let Some(mut p) = st.panel.take() else {
        ui.centered_and_justified(|ui| {
            ui.label(theme::muted("Seleziona un prodotto dall'elenco"));
        });
        return;
    };
    let mut changed = false;
    let mut prices_changed = false;
    let mut save = false;
    let mut cancel = false;
    let mut full = false;
    let mut duplicate = false;
    theme::panel(ui, egui::TopBottomPanel::bottom("product_actions"), egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 0, top: 6, bottom: 0 }), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // un pulsante che non ci sta va a capo intero, senza spezzare la scritta
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            if st.panel_dirty && theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() {
                save = true;
            }
            if st.panel_dirty && theme::button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Annulla").on_hover_text("Rinuncia alle modifiche di questa scheda").clicked() {
                cancel = true;
            }
            if p.id != 0 {
                let n = cx.store.attachments("product", p.id).map(|a| a.len()).unwrap_or(0);
                if theme::button(ui, icon::PAPERCLIP, &if n > 0 { format!("Allegati ({})", n) } else { "Allegati...".to_string() }).clicked() {
                    st.attachments = Some(super::linetools::Attachments::new("product", p.id, p.description.clone()));
                }
                if super::pinned::button(ui, cx.store, "product", p.id) {
                    st.pin_notes = Some(super::pinned::NotesDialog::new("product", p.id, p.description.clone()));
                }
                ui.end_row();
                full |= theme::button(ui, icon::IMAGE, "Scheda...").on_hover_text("Foto, varianti, lotti, distinta base").clicked();
                duplicate = theme::button(ui, icon::COPY, "Duplica").on_hover_text("Articolo nuovo con gli stessi dati, da completare con i suoi codici").clicked();
                if theme::ghost_colored(ui, true, icon::TRASH, "Elimina", theme::NEGATIVE).clicked() {
                    st.confirm_delete = Some(p.id);
                }
            }
        });
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (i, t) in ["Prodotto", "Caratteristiche", "Dim. e peso", "Magazzino", "Fornitori"].iter().enumerate() {
            ui.selectable_value(&mut st.panel_tab, i as u8, *t);
        }
    });
    ui.add_space(2.0);
    let w = 268.0_f32;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width() - 8.0);
        match st.panel_tab {
            0 => {
                let cats = widgets::product_categories(ui.ctx(), cx.store);
                let mut mains: Vec<String> = Vec::new();
                for c in cats.iter().filter_map(|c| c.split(" > ").next()).filter(|c| !c.is_empty()) {
                    // "Vini", "Vini (offerte)", "Vini > Rossi": in ordine alfabetico non sono vicini
                    if !mains.iter().any(|m| m == c) {
                        mains.push(c.to_string());
                    }
                }
                let (mut cat, mut sub) = match p.category.split_once(" > ") {
                    Some((a, b)) => (a.to_string(), b.to_string()),
                    None => (p.category.clone(), String::new()),
                };
                let subs: Vec<String> = cats.iter().filter_map(|c| c.split_once(" > ")).filter(|(a, _)| *a == cat).map(|(_, b)| b.to_string()).collect();
                egui::Grid::new("pr_main").num_columns(2).spacing([6.0, 4.0]).min_col_width(92.0).show(ui, |ui| {
                    lab(ui, "Cod. prodotto");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.code).hint_text("automatico"), w).changed();
                    ui.end_row();
                    lab(ui, "Cod. a barre");
                    let r = super::barcode::field(ui, &mut p.barcode, w, &mut st.barcode);
                    changed |= r.changed();
                    // Invio del lettore: si passa alla descrizione se è ancora da scrivere
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && p.description.trim().is_empty() {
                        st.focus_description = true;
                    }
                    let focused = r.has_focus();
                    ui.end_row();
                    ui.label("");
                    super::barcode::status(ui, cx.store, &p.barcode, p.id, focused, &mut st.barcode);
                    ui.end_row();
                    lab(ui, "Descrizione");
                    let r = ui.add(egui::TextEdit::multiline(&mut p.description).desired_rows(3).desired_width(w));
                    changed |= r.changed();
                    if st.focus_description {
                        r.request_focus();
                        st.focus_description = false;
                    }
                    ui.end_row();
                    lab(ui, "Tipologia");
                    let current = if p.is_service { 2 } else if p.manage_stock { 0 } else { 1 };
                    let names = ["Art. con magazzino", "Art. senza magazzino", "Servizio"];
                    let mut sel = current;
                    egui::ComboBox::from_id_salt("pr_type").width(w - 8.0).selected_text(names[sel]).show_ui(ui, |ui| {
                        for (i, n) in names.iter().enumerate() {
                            ui.selectable_value(&mut sel, i, *n);
                        }
                    });
                    if sel != current {
                        p.is_service = sel == 2;
                        p.manage_stock = sel == 0;
                        changed = true;
                    }
                    ui.end_row();
                    lab(ui, "Categoria");
                    let c1 = combo_text(ui, "pr_cat", &mut cat, &mains, w - 34.0);
                    ui.end_row();
                    lab(ui, "Sottocategoria");
                    let c2 = combo_text(ui, "pr_sub", &mut sub, &subs, w - 34.0);
                    ui.end_row();
                    if c1 || c2 {
                        // com'è scritto, spazi compresi ("Vini rossi" passa da "Vini "): lo sistema
                        // l'archivio salvando
                        p.category = if sub.is_empty() { cat } else { format!("{} > {}", cat, sub) };
                        changed = true;
                    }
                    lab(ui, "U.m.");
                    let ums: Vec<String> = ["pz", "kg", "g", "m", "mq", "mc", "lt", "h", "cf", "ct"].iter().map(|x| x.to_string()).collect();
                    changed |= combo_text(ui, "pr_um", &mut p.unit, &ums, 70.0);
                    ui.end_row();
                    lab(ui, "Aliquota Iva");
                    let before = p.vat_id;
                    let text = p.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| format!("{}  {}", v.code, v.description)).unwrap_or_else(|| "-".into());
                    egui::ComboBox::from_id_salt("pr_vat").width(w - 8.0).selected_text(text).show_ui(ui, |ui| {
                        for v in vats.iter().filter(|v| v.active) {
                            ui.selectable_value(&mut p.vat_id, Some(v.id), format!("{}  {}", v.code, v.description));
                        }
                    });
                    if before != p.vat_id {
                        changed = true;
                        prices_changed = true;
                    }
                    ui.end_row();
                });
                // ---- prezzi per listino
                let rate = p.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| v.rate).unwrap_or_default();
                let k = Decimal::ONE + rate / Decimal::ONE_HUNDRED;
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(theme::bold("Prezzi").size(12.5));
                    ui.scope(|ui| {
                        ui.visuals_mut().button_frame = false;
                        theme::menu(ui, RichText::new(format!("{} {}", if st.ivati { "Ivati" } else { "Netti" }, icon::CARET_DOWN)).color(ui.visuals().hyperlink_color), |ui| {
                            if ui.selectable_label(!st.ivati, "Netti").clicked() {
                                st.ivati = false;
                                ui.close_menu();
                            }
                            if ui.selectable_label(st.ivati, "Ivati").clicked() {
                                st.ivati = true;
                                ui.close_menu();
                            }
                        });
                    });
                });
                let ivati = st.ivati;
                let margin_txt = |net: Decimal, cost: Decimal| {
                    if net.is_zero() || cost.is_zero() {
                        String::new()
                    } else {
                        format!("{}%", fmt_it_trim(((net - cost) / net * Decimal::ONE_HUNDRED).round_dp(1), 0, 1))
                    }
                };
                let shown = |net: Decimal| if ivati { openfatt_core::money::round2(net * k) } else { net };
                let back = |v: Decimal| if ivati { openfatt_core::money::round_dp(v / k, 6) } else { v };
                egui::Grid::new("pr_prices").num_columns(4).spacing([4.0, 3.0]).min_col_width(40.0).max_col_width(112.0).show(ui, |ui| {
                    lab(ui, "Prezzo acquisto");
                    if widgets::money_field(ui, "pr_cost", &mut p.cost, 100.0, 4) {
                        changed = true;
                        prices_changed = true;
                    }
                    ui.label("");
                    ui.label(theme::muted("Margine").size(11.5));
                    ui.end_row();
                    let base = p.price;
                    let cost = p.cost;
                    lab(ui, base_name);
                    let mut v = shown(base);
                    if widgets::money_field(ui, ("pr_base", ivati), &mut v, 100.0, 4) {
                        p.price = back(v);
                        changed = true;
                        prices_changed = true;
                    }
                    let mut set_base: Option<Decimal> = None;
                    theme::menu(ui, icon::CARET_DOWN, |ui| {
                        for pct in [10, 20, 30, 40, 50, 80, 100] {
                            if ui.add_enabled(!cost.is_zero(), egui::Button::new(format!("Prezzo acquisto + {}%", pct))).clicked() {
                                set_base = Some(openfatt_core::money::round2(cost * (Decimal::ONE + Decimal::from(pct) / Decimal::ONE_HUNDRED)));
                                ui.close_menu();
                            }
                        }
                    });
                    if let Some(x) = set_base {
                        p.price = x;
                        changed = true;
                        prices_changed = true;
                    }
                    ui.label(theme::muted(margin_txt(p.price, cost)).size(12.0));
                    ui.end_row();
                    let base = p.price;
                    for (i, r) in st.panel_rows.iter_mut().enumerate() {
                        lab(ui, &r.list.name);
                        let net = r.net.unwrap_or(base);
                        let mut v = shown(net);
                        if widgets::money_field(ui, ("pr_list", r.list.id, ivati), &mut v, 100.0, 4) {
                            r.net = Some(back(v));
                            r.overridden = true;
                            r.dirty = true;
                            changed = true;
                        }
                        let mut set: Option<Option<Decimal>> = None;
                        ui.push_id(("pr_list_menu", i), |ui| {
                            theme::menu(ui, icon::CARET_DOWN, |ui| {
                                if r.list.kind == openfatt_core::pricing::PriceListKind::Derived && ui.button("Formula del listino").clicked() {
                                    set = Some(None);
                                    ui.close_menu();
                                }
                                for pct in [5, 10, 15, 20, 25, 30, 40] {
                                    if ui.button(format!("{} - {}%", base_name, pct)).clicked() {
                                        set = Some(Some(openfatt_core::money::round2(base * (Decimal::ONE - Decimal::from(pct) / Decimal::ONE_HUNDRED))));
                                        ui.close_menu();
                                    }
                                }
                                ui.separator();
                                for pct in [10, 20, 30, 50, 80] {
                                    if ui.add_enabled(!cost.is_zero(), egui::Button::new(format!("Prezzo acquisto + {}%", pct))).clicked() {
                                        set = Some(Some(openfatt_core::money::round2(cost * (Decimal::ONE + Decimal::from(pct) / Decimal::ONE_HUNDRED))));
                                        ui.close_menu();
                                    }
                                }
                            });
                        });
                        match set {
                            Some(Some(x)) => {
                                r.net = Some(x);
                                r.overridden = true;
                                r.dirty = true;
                                changed = true;
                            }
                            Some(None) => {
                                r.overridden = false;
                                r.dirty = true;
                                changed = true;
                                prices_changed = true;
                            }
                            None => {}
                        }
                        ui.label(theme::muted(margin_txt(r.net.unwrap_or(base), cost)).size(12.0));
                        ui.end_row();
                    }
                });
                if lists.is_empty() {
                    ui.label(theme::muted("Nessun listino: si creano da Strumenti > Listini prezzi.").size(12.0));
                }
                ui.add_space(4.0);
                lab(ui, "Note");
                changed |= ui.add(egui::TextEdit::multiline(&mut p.notes).desired_rows(4).desired_width(410.0)).changed();
            }
            1 => {
                egui::Grid::new("pr_car").num_columns(2).spacing([6.0, 4.0]).min_col_width(92.0).show(ui, |ui| {
                    lab(ui, "Produttore");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.producer), w).changed();
                    ui.end_row();
                    lab(ui, "Sito web");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.url), w).changed();
                    ui.end_row();
                    lab(ui, "Eco-contributo");
                    changed |= widgets::money_field(ui, "pr_eco", &mut p.eco_fee, 90.0, 4);
                    ui.end_row();
                    lab(ui, "Stato");
                    ui.horizontal(|ui| {
                        changed |= ui.checkbox(&mut p.active, "Attivo").changed();
                        changed |= ui.checkbox(&mut p.online, "Pubblica sul negozio").changed();
                    });
                    ui.end_row();
                });
            }
            2 => {
                egui::Grid::new("pr_dim").num_columns(4).spacing([6.0, 4.0]).min_col_width(70.0).show(ui, |ui| {
                    lab(ui, "U.m. dimens.");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.dim_unit).hint_text("cm"), 60.0).changed();
                    ui.label("");
                    ui.label("");
                    ui.end_row();
                    for (name, id, vals) in [("Netto (L A P)", "pr_dn", &mut p.dim_net), ("Imballo (L A P)", "pr_dp", &mut p.dim_pack)] {
                        lab(ui, name);
                        for (i, x) in vals.iter_mut().enumerate() {
                            changed |= widgets::dec_field(ui, (id, i), x, 66.0, 3);
                        }
                        ui.end_row();
                    }
                    lab(ui, "U.m. peso");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.weight_unit).hint_text("kg"), 60.0).changed();
                    ui.label("");
                    ui.label("");
                    ui.end_row();
                    lab(ui, "Peso netto");
                    changed |= widgets::dec_field(ui, "pr_wn", &mut p.weight_net, 66.0, 3);
                    ui.label("");
                    ui.label("");
                    ui.end_row();
                    lab(ui, "Peso lordo");
                    changed |= widgets::dec_field(ui, "pr_wg", &mut p.weight_gross, 66.0, 3);
                    ui.label("");
                    ui.label("");
                    ui.end_row();
                });
            }
            3 => {
                if p.id != 0 && p.manage_stock {
                    let info = st.stock_info.get(cx, &p);
                    super::quick::stock_status(ui, &p, &info);
                    ui.add_space(4.0);
                    theme::rule(ui);
                    ui.add_space(4.0);
                }
                egui::Grid::new("pr_stock").num_columns(2).spacing([6.0, 4.0]).min_col_width(120.0).show(ui, |ui| {
                    lab(ui, "Ordina multipli di");
                    changed |= widgets::dec_field(ui, "pr_mult", &mut p.order_multiple, 90.0, 3);
                    ui.end_row();
                    lab(ui, "Riordino (gg.)");
                    let mut d = Decimal::from(p.order_days);
                    if widgets::dec_field(ui, "pr_days", &mut d, 90.0, 0) {
                        p.order_days = rust_decimal::prelude::ToPrimitive::to_u32(&d).unwrap_or(0);
                        changed = true;
                    }
                    ui.end_row();
                    lab(ui, "Scorta minima");
                    changed |= widgets::dec_field(ui, "pr_min", &mut p.min_stock, 90.0, 3);
                    ui.end_row();
                    lab(ui, "Ubicazione");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.location), 150.0).changed();
                    ui.end_row();
                    let qty = stock.get(&p.id).copied().unwrap_or_default();
                    lab(ui, "Valore al costo");
                    ui.label(format!("€ {}", widgets::eur((qty * p.cost).round_dp(2))));
                    ui.end_row();
                });
            }
            _ => {
                let name = |id: Option<i64>| id.and_then(|i| cx.store.party(i).ok().flatten()).map(|x| x.display_name()).unwrap_or_default();
                if p.supplier_id.is_none() && p.other_suppliers.is_empty() {
                    ui.label(theme::muted("Nessun fornitore indicato."));
                }
                egui::Grid::new("pr_sup").num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                    if p.supplier_id.is_some() {
                        ui.label(RichText::new(format!("{} {}", icon::STAR, widgets::truncate(&name(p.supplier_id), 34))));
                        ui.label(&p.supplier_code);
                        ui.label(format!("€ {}", widgets::eur(p.supplier_price)));
                        ui.end_row();
                    }
                    for s in &p.other_suppliers {
                        ui.label(widgets::truncate(&name(Some(s.supplier_id)), 36));
                        ui.label(&s.code);
                        ui.label(format!("€ {}", widgets::eur(s.price)));
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                full |= theme::button(ui, icon::PENCIL_SIMPLE, "Gestisci i fornitori...").clicked();
            }
        }
    });
    if prices_changed {
        refresh_rows(cx, &p, &mut st.panel_rows);
    }
    if changed {
        st.panel_dirty = true;
    }
    if cancel {
        // la scheda si rilegge dall'archivio (quella nuova si chiude)
        st.discard_card();
        return;
    }
    let id = p.id;
    st.panel = Some(p);
    if save {
        st.save_card(cx);
    } else if duplicate {
        st.duplicate(cx, id);
    } else if full {
        st.open_full(cx, id);
    }
}

/// Fornitori dell'articolo: il principale e gli altri, ciascuno con codice, prezzo e note.
fn suppliers_section(ui: &mut egui::Ui, cx: &mut Ctx, p: &mut Product) {
    use openfatt_core::model::ProductSupplier;
    let n = p.supplier_id.is_some() as usize + p.other_suppliers.len();
    egui::CollapsingHeader::new(format!("Fornitori ({})", n)).default_open(true).show(ui, |ui| {
        let name = |store: &openfatt_store::Store, id: Option<i64>| id.and_then(|i| store.party(i).ok().flatten()).map(|x| x.display_name()).unwrap_or_default();
        let mut main_to: Option<usize> = None;
        let mut remove: Option<usize> = None;
        egui::ScrollArea::horizontal().id_salt("prod_suppliers_x").show(ui, |ui| {
            egui::Grid::new("prod_suppliers").num_columns(6).spacing([8.0, 4.0]).show(ui, |ui| {
                widgets::heads(ui, &["Fornitore", "Cod. prod. forn.", ">Prezzo fornitore", "Note fornitura", "Principale", ""]);
                let current = name(cx.store, p.supplier_id);
                if let Some(s) = widgets::party_picker(ui, cx.store, "prod_supplier", &current, Some(PartyRole::Supplier), 230.0) {
                    p.supplier_id = Some(s.id);
                }
                widgets::sized(ui, egui::TextEdit::singleline(&mut p.supplier_code), 120.0);
                widgets::money_field(ui, "sup_price", &mut p.supplier_price, 90.0, 4);
                widgets::sized(ui, egui::TextEdit::singleline(&mut p.supplier_notes), 180.0);
                ui.label(RichText::new(icon::STAR).color(theme::ACCENT));
                ui.label("");
                ui.end_row();
                for (i, s) in p.other_suppliers.iter_mut().enumerate() {
                    let current = name(cx.store, (s.supplier_id != 0).then_some(s.supplier_id));
                    if let Some(x) = widgets::party_picker(ui, cx.store, &format!("prod_supplier{}", i), &current, Some(PartyRole::Supplier), 230.0) {
                        s.supplier_id = x.id;
                    }
                    widgets::sized(ui, egui::TextEdit::singleline(&mut s.code), 120.0);
                    widgets::money_field(ui, ("sup_price", i), &mut s.price, 90.0, 4);
                    widgets::sized(ui, egui::TextEdit::singleline(&mut s.notes), 180.0);
                    if ui.small_button("Usa come principale").clicked() {
                        main_to = Some(i);
                    }
                    if theme::row_button(ui, icon::TRASH, "Rimuovi").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(i) = remove {
            p.other_suppliers.remove(i);
        }
        if let Some(i) = main_to {
            let s = p.other_suppliers.remove(i);
            if let Some(old) = p.supplier_id {
                p.other_suppliers.push(ProductSupplier { supplier_id: old, code: std::mem::take(&mut p.supplier_code), price: p.supplier_price, notes: std::mem::take(&mut p.supplier_notes) });
            }
            p.supplier_id = Some(s.supplier_id);
            p.supplier_code = s.code;
            p.supplier_price = s.price;
            p.supplier_notes = s.notes;
        }
        if theme::button(ui, icon::PLUS, "Aggiungi fornitore").clicked() {
            p.other_suppliers.push(ProductSupplier::default());
        }
    });
}

/// Variazione dei prezzi: quali articoli, quale prezzo, di quanto, con qualche esempio di come
/// diventano. Si cambiano tutti insieme o nessuno, dopo una copia di sicurezza dell'archivio.
fn reprice_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State, list: &[Product], vats: &[openfatt_core::model::VatCode]) {
    const TITLE: &str = "Variazione prezzi";
    let State { reprice, grid, .. } = st;
    let Some(r) = reprice else { return };
    let rate = |p: &Product| p.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| v.rate).unwrap_or_default();
    let chosen = r.selected.len();
    let ids: Vec<i64> = if r.selected_only && chosen > 0 { r.selected.clone() } else { grid.visible_keys().to_vec() };
    let how_many = widgets::count(ids.len(), "articolo", "articoli");
    if r.go {
        if !widgets::ready_to_work(ctx, TITLE, &format!("Copia di sicurezza dell'archivio e aggiornamento di {}.", how_many)) {
            return;
        }
        let done = crate::config::copy_before(cx.store, "prima della variazione dei prezzi")
            .map_err(|e| format!("La copia di sicurezza dell'archivio non è riuscita, non è stato cambiato niente: {}", e))
            .and_then(|_| {
                cx.store
                    .update_products(&ids, |p| {
                        let v = r.new_value(p, rate(p));
                        if r.cost {
                            p.cost = v;
                        } else {
                            p.price = v;
                        }
                    })
                    .map_err(|e| e.to_string())
            });
        match done {
            Ok(n) => {
                cx.msgs.ok(if r.cost { widgets::count(n, "costo aggiornato", "costi aggiornati") } else { widgets::count(n, "prezzo aggiornato", "prezzi aggiornati") });
                *reprice = None;
            }
            Err(e) => {
                cx.msgs.err(e);
                r.go = false;
            }
        }
        return;
    }
    let mut close = false;
    crate::ui::theme::window(TITLE).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        egui::Grid::new("reprice").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            ui.label("Articoli");
            ui.vertical(|ui| {
                theme::choice(ui, &mut r.selected_only, false, format!("tutti quelli che si vedono in elenco ({})", grid.visible_keys().len()));
                if chosen > 0 {
                    theme::choice(ui, &mut r.selected_only, true, if chosen == 1 { "solo quello selezionato".to_string() } else { format!("solo i {} selezionati", chosen) });
                }
            });
            ui.end_row();
            ui.label("Da cambiare");
            ui.horizontal(|ui| {
                theme::choice(ui, &mut r.cost, false, "prezzo di vendita");
                theme::choice(ui, &mut r.cost, true, "costo d'acquisto");
            });
            ui.end_row();
            ui.label("Variazione %");
            ui.horizontal(|ui| {
                widgets::dec_field(ui, "reprice_pct", &mut r.percent, 80.0, 3);
                ui.label(theme::muted("positiva = aumento, negativa = sconto").size(12.5));
            });
            ui.end_row();
            ui.label("Arrotondamento");
            ui.horizontal(|ui| {
                super::pricelists::rounding_combo(ui, "reprice_round", &mut r.round_to);
                if !r.cost && !r.round_to.is_zero() {
                    ui.checkbox(&mut r.gross, "sul prezzo IVA inclusa");
                }
            });
            ui.end_row();
        });
        let moves = !r.percent.is_zero() || !r.round_to.is_zero();
        if moves {
            // qualche articolo com'è e come diventa
            ui.add_space(8.0);
            let gross = !r.cost && r.gross && !r.round_to.is_zero();
            egui::Grid::new("reprice_sample").num_columns(5).striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
                widgets::heads(ui, &["Per esempio", ">Adesso", ">Dopo", if gross { ">IVA inclusa" } else { "" }]);
                for p in ids.iter().filter_map(|id| list.iter().find(|p| p.id == *id)).filter(|p| !if r.cost { p.cost } else { p.price }.is_zero()).take(4) {
                    let (was, now) = (if r.cost { p.cost } else { p.price }, r.new_value(p, rate(p)));
                    ui.label(widgets::truncate(format!("{}  {}", p.code, p.description.lines().next().unwrap_or_default()).trim(), 42));
                    widgets::right(ui, fmt_it_trim(was, 2, 4));
                    widgets::right(ui, theme::medium(fmt_it_trim(now, 2, 4)));
                    widgets::right(ui, if gross { widgets::eur(openfatt_core::money::round2(now * (Decimal::ONE + rate(p) / Decimal::ONE_HUNDRED))) } else { String::new() });
                    ui.end_row();
                }
            });
        }
        ui.add_space(6.0);
        ui.add(egui::Label::new(theme::muted("I listini calcolati con una formula seguono da soli; i prezzi scritti a mano nei listini restano com'erano. Prima di cambiare si fa una copia di sicurezza dell'archivio.").size(12.5)).wrap());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let ok = moves && !ids.is_empty() && r.percent > -Decimal::ONE_HUNDRED;
            if theme::primary_enabled(ui, ok, icon::CHECK, &format!("Applica a {}", how_many)).clicked() {
                r.go = true;
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if close {
        *reprice = None;
    }
}

/// Scrive nell'archivio il listino Metel letto: con decine di migliaia di articoli la finestra
/// resta ferma qualche secondo, e prima lo si dice.
fn metel_import(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let Some(n) = st.metel.as_ref().map(|l| l.items.len()) else { return };
    if !widgets::ready_to_work(ctx, "Importazione del listino Metel", &format!("Copia di sicurezza e scrittura di {} nell'archivio.", widgets::count(n, "articolo", "articoli"))) {
        return;
    }
    let Some(list) = st.metel.take() else { return };
    let supplier = cx.store.find_party_by_tax_id(&list.header.vat_number, "").ok().flatten().map(|p| p.id);
    let done = crate::config::copy_before(cx.store, "prima dell'importazione")
        .map_err(|e| format!("La copia di sicurezza dell'archivio non è riuscita, non è stato importato niente: {}", e))
        .and_then(|_| cx.store.import_metel(&list, supplier, Decimal::ZERO, true).map_err(|e| format!("Importazione non riuscita (nessun articolo modificato): {}", e)));
    match done {
        Ok(r) => cx.msgs.info_dialog(
            "Listino Metel importato",
            format!(
                "{} {}{}: {}, {} e {}.{}\n\nPrezzo di vendita = prezzo al pubblico; costo = prezzo al rivenditore (applicare gli sconti del fornitore con la variazione prezzi, sul costo d'acquisto).",
                list.header.brand,
                list.header.description,
                list.header.valid_from.map(|d| format!(" (decorrenza {})", d.format("%d/%m/%Y"))).unwrap_or_default(),
                widgets::count(r.created, "articolo nuovo", "articoli nuovi"),
                widgets::count(r.updated, "aggiornato", "aggiornati"),
                widgets::count(r.skipped, "saltato", "saltati"),
                if list.warnings.is_empty() { String::new() } else { format!("\n\nAvvisi:\n{}", list.warnings.iter().take(20).cloned().collect::<Vec<_>>().join("\n")) }
            ),
        ),
        Err(e) => cx.msgs.err(e),
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let vats = cx.store.vat_codes().unwrap_or_default();

    if let Some(p) = &mut st.editing {
        let mut open = true;
        let mut save = false;
        let mut close = false;
        crate::ui::theme::window(if p.id == 0 { "Nuovo articolo" } else { "Modifica articolo" }).open(&mut open).default_width(700.0).show(ui.ctx(), |ui| {
            egui::Grid::new("prod_form").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
                let mut rows = widgets::Rows::new(ui);
                ui.label("Codice");
                widgets::sized(ui, egui::TextEdit::singleline(&mut p.code).hint_text("automatico"), 140.0);
                rows.next(ui);
                ui.label("Codice a barre");
                widgets::sized(ui, egui::TextEdit::singleline(&mut p.barcode), 160.0);
                rows.next(ui);
                ui.label("Descrizione");
                widgets::sized(ui, egui::TextEdit::singleline(&mut p.description), 320.0);
                rows.next(ui);
                ui.label("Categoria");
                widgets::sized(ui, egui::TextEdit::singleline(&mut p.category), 160.0);
                rows.next(ui);
                ui.label("Unità di misura");
                widgets::sized(ui, egui::TextEdit::singleline(&mut p.unit), 60.0);
                rows.next(ui);
                ui.label("Aliquota IVA");
                let mut vr = p.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(openfatt_core::model::VatRef::from_code).unwrap_or_default();
                if widgets::vat_combo(ui, "prod_vat", &mut vr, &vats, 180.0) {
                    p.vat_id = vr.vat_id;
                }
                rows.next(ui);
                ui.label("Prezzo di vendita (netto IVA)");
                widgets::money_field(ui, "price", &mut p.price, 110.0, 6);
                rows.next(ui);
                if let Some(v) = p.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)) {
                    ui.label("Prezzo IVA inclusa");
                    let mut gross = openfatt_core::money::round2(p.price * (Decimal::ONE + v.rate / Decimal::ONE_HUNDRED));
                    if widgets::money_field(ui, "gross", &mut gross, 110.0, 2) {
                        p.price = openfatt_core::money::round_dp(gross / (Decimal::ONE + v.rate / Decimal::ONE_HUNDRED), 6);
                    }
                    rows.next(ui);
                }
                ui.label("Costo d'acquisto");
                widgets::money_field(ui, "cost", &mut p.cost, 110.0, 6);
                rows.next(ui);
                ui.label("Scorta minima");
                widgets::dec_field(ui, "minstock", &mut p.min_stock, 80.0, 3);
                rows.next(ui);
                ui.label("Tipo");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut p.is_service, "Servizio");
                    ui.add_enabled(!p.is_service, egui::Checkbox::new(&mut p.manage_stock, "Gestisci magazzino"));
                });
                rows.next(ui);
            });
            ui.label(theme::muted("I prezzi dei listini si scrivono nella scheda a destra o nella pagina Listini."));
            ui.add_space(4.0);
            suppliers_section(ui, cx, p);
            ui.add_enabled_ui(!p.is_service, |ui| {
                egui::CollapsingHeader::new("Varianti, lotti e numeri di serie").default_open(!p.variants.is_empty() || p.tracking != Tracking::None).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Tracciabilità");
                        for t in [Tracking::None, Tracking::Lot, Tracking::Serial] {
                            theme::choice(ui, &mut p.tracking, t, t.label());
                        }
                    });
                    egui::Grid::new("variants").num_columns(3).show(ui, |ui| {
                        ui.label("Primo asse");
                        widgets::sized(ui, egui::TextEdit::singleline(&mut p.variants.axis1).hint_text("Taglia"), 90.0);
                        let ink = ui.visuals().text_color();
                        widgets::list_field(ui, "valori1", &mut p.variants.values1, &[','], 320.0, "S, M, L, XL", ink);
                        ui.end_row();
                        ui.label("Secondo asse");
                        widgets::sized(ui, egui::TextEdit::singleline(&mut p.variants.axis2).hint_text("Colore"), 90.0);
                        widgets::list_field(ui, "valori2", &mut p.variants.values2, &[','], 320.0, "Rosso, Blu", ink);
                        ui.end_row();
                    });
                    let combos = p.variants.combinations();
                    if !combos.is_empty() {
                        ui.label(RichText::new(format!("{} varianti. Codici a barre per variante (facoltativi):", combos.len())).color(GRAY));
                        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                            egui::Grid::new("vbarcodes").striped(true).num_columns(2).show(ui, |ui| {
                                for c in &combos {
                                    ui.label(c);
                                    let pos = match p.variants.barcodes.iter().position(|b| &b.variant == c) {
                                        Some(i) => i,
                                        None => {
                                            p.variants.barcodes.push(VariantBarcode { variant: c.clone(), barcode: String::new() });
                                            p.variants.barcodes.len() - 1
                                        }
                                    };
                                    let b = &mut p.variants.barcodes[pos].barcode;
                                    let bad = b.len() == 13 && b.bytes().all(|x| x.is_ascii_digit()) && !openfatt_core::model::ean13_valid(b);
                                    widgets::sized(ui, egui::TextEdit::singleline(b).text_color(if bad { widgets::RED } else { ui.visuals().text_color() }), 160.0);
                                    ui.end_row();
                                }
                            });
                        });
                        if theme::button(ui, icon::BARCODE, "Genera codici EAN-13 interni (prefisso 2)").on_hover_text("Codici per uso interno al negozio, non validi fuori dal punto vendita").clicked() {
                            let base = if p.id == 0 { chrono::Local::now().timestamp() % 100_000 } else { p.id };
                            for (i, c) in combos.iter().enumerate() {
                                let first12 = format!("2{:06}{:05}", base % 1_000_000, i + 1);
                                let check = openfatt_core::model::ean13_check_digit(&first12).unwrap_or(0);
                                if let Some(b) = p.variants.barcodes.iter_mut().find(|b| &b.variant == c) {
                                    if b.barcode.is_empty() {
                                        b.barcode = format!("{}{}", first12, check);
                                    }
                                }
                            }
                        }
                    }
                });
            });
            egui::CollapsingHeader::new("Gruppo, distinta base, confezioni e contributi").default_open(p.kind != ProductKind::Simple || !p.pack_size.is_zero() || !p.eco_fee.is_zero()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for k in [ProductKind::Simple, ProductKind::Kit, ProductKind::Assembled] {
                        theme::choice(ui, &mut p.kind, k, k.label());
                    }
                });
                if p.kind != ProductKind::Simple {
                    ui.label(RichText::new(if p.kind == ProductKind::Kit {
                        "Il gruppo inserito in un documento si espande nei componenti. Con un prezzo proprio i componenti vanno a prezzo zero."
                    } else {
                        "Il prodotto si carica a magazzino con un documento di Produzione, che scarica i componenti."
                    }).small().color(GRAY));
                    let mut remove = None;
                    egui::Grid::new("components").num_columns(5).spacing([10.0, 4.0]).show(ui, |ui| {
                        if !p.components.is_empty() {
                            widgets::heads(ui, &["Componente", ">Quantità", ">Costo", "Note", ""]);
                        }
                        for (i, c) in p.components.iter_mut().enumerate() {
                            let cp = cx.store.product(c.product_id).ok().flatten();
                            ui.label(cp.as_ref().map(|x| format!("{}  {}", x.code, widgets::truncate(&x.description, 34))).unwrap_or_else(|| "(eliminato)".into()));
                            widgets::dec_field(ui, ("cq", i), &mut c.qty, 70.0, 4);
                            widgets::right(ui, cp.as_ref().map(|x| widgets::eur(x.cost * c.qty)).unwrap_or_default());
                            widgets::sized(ui, egui::TextEdit::singleline(&mut c.note), 140.0);
                            if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                                remove = Some(i);
                            }
                            ui.end_row();
                        }
                    });
                    if let Some(i) = remove {
                        p.components.remove(i);
                    }
                    ui.horizontal(|ui| {
                        let mut picked = None;
                        egui::ComboBox::from_id_salt("comp_add").width(300.0).selected_text("aggiungi un componente...").show_ui(ui, |ui| {
                            widgets::sized(ui, egui::TextEdit::singleline(&mut st.comp_search).hint_text("codice o descrizione"), 280.0).request_focus();
                            for c in widgets::found_products(ui.ctx(), cx.store, "componenti", &st.comp_search, 40).iter() {
                                if c.id != p.id && ui.selectable_label(false, format!("{}  {}", c.code, c.description)).clicked() {
                                    picked = Some(c.id);
                                }
                            }
                        });
                        if let Some(id) = picked {
                            p.components.push(Component { product_id: id, qty: Decimal::ONE, note: String::new() });
                        }
                        if p.kind == ProductKind::Assembled && !p.components.is_empty() {
                            let tmp = Product { components: p.components.clone(), ..Default::default() };
                            let c = cx.store.bom_cost(&tmp).unwrap_or_default();
                            ui.label(RichText::new(format!("Costo da distinta € {}", widgets::eur(c))).color(GRAY));
                            if ui.small_button("Usa come costo").clicked() {
                                p.cost = c;
                            }
                            if let Ok(Some(n)) = cx.store.producible(&tmp) {
                                ui.label(RichText::new(format!("· producibili con le giacenze: {}", fmt_it_trim(n, 0, 0))).color(GRAY));
                            }
                        }
                    });
                }
                egui::Grid::new("packs_eco").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Pezzi per confezione");
                    widgets::dec_field(ui, "pack_size", &mut p.pack_size, 80.0, 3);
                    ui.label("Unità della confezione");
                    widgets::sized(ui, egui::TextEdit::singleline(&mut p.pack_unit).hint_text("CF"), 60.0);
                    ui.end_row();
                    ui.label("Contributo ambientale per unità");
                    widgets::money_field(ui, "eco_fee", &mut p.eco_fee, 80.0, 4);
                    ui.label("Descrizione del contributo");
                    widgets::sized(ui, egui::TextEdit::singleline(&mut p.eco_label).hint_text("Contributo RAEE"), 200.0);
                    ui.end_row();
                    ui.label("Provvigione agenti %");
                    let mut has = p.commission.is_some();
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut has, "specifica").changed() {
                            p.commission = if has { Some(Decimal::ZERO) } else { None };
                        }
                        if let Some(c) = &mut p.commission {
                            widgets::dec_field(ui, "prod_comm", c, 60.0, 2);
                        }
                    });
                    ui.label("Negozio online");
                    ui.checkbox(&mut p.online, "pubblicato");
                    ui.end_row();
                });
            });
            if p.id != 0 {
                ui.horizontal(|ui| {
                    // la foto si rilegge quando cambia l'archivio, non a ogni ridisegno
                    let (photo, ver) = super::memo(ui.ctx(), "foto_articolo", cx.store.generation(), p.id, || cx.store.product_photo(p.id).ok().flatten());
                    if let Some(bytes) = &*photo {
                        if st.photo.as_ref().is_none_or(|(k, _)| *k != (p.id, ver)) {
                            st.photo = Some(((p.id, ver), load_texture(ui.ctx(), bytes)));
                        }
                        if let Some((_, Some(t))) = &st.photo {
                            let r = ui.add(egui::Image::new(t).max_size(egui::vec2(96.0, 96.0)).corner_radius(6.0));
                            super::dark::keep(ui, r.rect, 6.0);
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        if theme::button(ui, icon::IMAGE, if photo.is_some() { "Cambia foto..." } else { "Aggiungi foto..." }).clicked() {
                            if let Some(f) = rfd::FileDialog::new().add_filter("Immagini", &["png", "jpg", "jpeg"]).pick_file() {
                                if let Ok(data) = std::fs::read(&f) {
                                    let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                    cx.msgs.check(cx.store.set_product_photo(p.id, &name, Some(&data)), "Foto salvata");
                                    st.photo = None;
                                }
                            }
                        }
                        if photo.is_some() && theme::button(ui, "", "Rimuovi la foto").clicked() {
                            cx.msgs.check(cx.store.set_product_photo(p.id, "", None), "Foto rimossa");
                            st.photo = None;
                        }
                        let n = cx.store.attachments("product", p.id).map(|a| a.len()).unwrap_or(0);
                        if theme::button(ui, icon::PAPERCLIP, &format!("Allegati ({})...", n)).on_hover_text("Schede tecniche, certificati, manuali").clicked() {
                            st.attachments = Some(super::linetools::Attachments::new("product", p.id, p.description.clone()));
                        }
                    });
                });
            }
            ui.checkbox(&mut p.active, "Attivo");
            ui.label("Note");
            ui.add(egui::TextEdit::multiline(&mut p.notes).desired_rows(2).desired_width(f32::INFINITY));
            if p.price > Decimal::ZERO && p.cost > Decimal::ZERO {
                let margin = (p.price - p.cost) / p.price * Decimal::ONE_HUNDRED;
                ui.label(RichText::new(format!("Margine sul prezzo: {}%   Ricarico: {}%", fmt_it_trim(margin, 0, 2), fmt_it_trim((p.price - p.cost) / p.cost * Decimal::ONE_HUNDRED, 0, 2))).color(GRAY));
            }
            ui.separator();
            theme::footer(ui, |ui| {
                if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() {
                    save = true;
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
        if save {
            p.extra_prices.retain(|x| !x.is_zero());
            if let Some(saved) = cx.msgs.check(cx.store.save_product(p), "Articolo salvato") {
                // la scheda a destra dello stesso articolo si rilegge (anche quella di un
                // articolo nuovo completato qui, con i prezzi dei listini già scritti)
                if st.panel.as_ref().is_some_and(|x| x.id == p.id) {
                    save_rows(cx, &saved, &mut st.panel_rows);
                    st.panel = None;
                    st.panel_rows.clear();
                    st.panel_dirty = false;
                }
                st.selected = Some(saved.id);
                close = true;
            }
        }
        if !open || close {
            st.editing = None;
        }
    }

    if let Some(a) = &mut st.attachments {
        if !a.show(ui.ctx(), cx.store, cx.msgs) {
            st.attachments = None;
        }
    }
    if let Some(n) = &mut st.pin_notes {
        if !n.show(ui.ctx(), cx.store, cx.msgs) {
            st.pin_notes = None;
        }
    }
    if let Some(id) = st.confirm_delete {
        let name = cx.store.product(id).ok().flatten().map(|p| format!("{} {}", p.code, p.description.lines().next().unwrap_or(""))).unwrap_or_default();
        match widgets::confirm(ui.ctx(), "Elimina", &format!("Eliminare l'articolo «{}»?\n\n{}", name.trim(), super::history::trash_note())) {
            Some(true) => {
                if cx.msgs.check(cx.store.delete_product(id), "Articolo eliminato: è nel cestino").is_some() {
                    // anche le modifiche in sospeso della sua scheda non servono più
                    st.discard_card();
                    st.selected = None;
                }
                st.confirm_delete = None;
            }
            Some(false) => st.confirm_delete = None,
            None => {}
        }
    }

    let gen = cx.store.generation();
    // la ricerca parte quando si smette di scrivere: con molti articoli non si rilegge a ogni lettera
    let key = (super::settled(ui.ctx(), "products_search", &st.search), st.show_inactive);
    let list_rc = st.data.get(gen, &key, || cx.store.products(&key.0, key.1).unwrap_or_default());
    let list: &Vec<Product> = &list_rc;

    reprice_window(ui.ctx(), cx, st, list, &vats);
    metel_import(ui.ctx(), cx, st);

    // elenco con colonne, ordinamento, gruppi ed esportazione
    let stock_rc = st.stock_cache.get(gen, &(), || cx.store.stock_levels().unwrap_or_default());
    let stock: &HashMap<i64, Decimal> = &stock_rc;
    let suppliers_rc = st.suppliers.get(gen, &(), || Suppliers::read(cx.store));
    let suppliers: &Suppliers = &suppliers_rc;
    if let Some(id) = st.selected {
        if !st.grid.selected.contains(&id) {
            st.grid.select_only(id);
        }
    }
    let vat_label = |id: Option<i64>| id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| v.code.clone()).unwrap_or_default();
    let vat_rate = |id: Option<i64>| id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| v.rate).unwrap_or_default();
    let base_name = cx.store.base_list_name();
    let lists = cx.store.price_lists().unwrap_or_default();
    if st.list_sel.is_some_and(|id| !lists.iter().any(|l| l.id == id)) {
        st.list_sel = None;
    }
    let sel_name = st.list_sel.and_then(|id| lists.iter().find(|l| l.id == id)).map(|l| l.name.clone()).unwrap_or_else(|| base_name.clone());
    let wanted_title = format!("{}{}", sel_name, if st.ivati { " (ivato)" } else { "" });
    if st.price_title.0 != wanted_title {
        // i titoli delle colonne vivono quanto il programma: pochi nomi di listino
        st.price_title = (wanted_title.clone(), Box::leak(wanted_title.into_boxed_str()));
    }
    let price_title = st.price_title.1;
    let sel = st.list_sel;
    let prices_rc = st.list_prices.get(gen, &sel, || match sel {
        Some(id) => cx.store.list_prices_for(id, list).unwrap_or_default(),
        None => HashMap::new(),
    });
    let prices: &HashMap<i64, Decimal> = &prices_rc;
    let ivati = st.ivati;
    let net_of = move |p: &Product| if sel.is_some() { prices.get(&p.id).copied().unwrap_or(p.price) } else { p.price };
    let cols: Vec<Col<Product>> = vec![
        Col::text("cat", "Categoria", 210.0, |p: &Product| p.category.replace(" > ", "  »  ")).group(),
        Col::text("code", "Cod.", 90.0, |p: &Product| p.code.clone()),
        Col::text("desc", "Descrizione", 400.0, |p: &Product| p.description.clone()),
        Col::money("price", price_title, 100.0, move |p: &Product| if ivati { (net_of(p) * (Decimal::ONE + vat_rate(p.vat_id) / Decimal::ONE_HUNDRED)).round_dp(2) } else { net_of(p) }),
        Col::text("producer", "Produttore", 130.0, |p: &Product| p.producer.clone()).group(),
        Col::text("unit", "U.M.", 50.0, |p: &Product| p.unit.clone()).hidden().group(),
        Col::money("price_vat", "Prezzo IVA incl.", 110.0, move |p: &Product| (p.price * (Decimal::ONE + vat_rate(p.vat_id) / Decimal::ONE_HUNDRED)).round_dp(2)).hidden(),
        Col::text("vat", "IVA", 55.0, move |p: &Product| vat_label(p.vat_id)).group(),
        Col::new("stock", "Giacenza", 85.0, move |p: &Product| if p.manage_stock { Val::Num(stock.get(&p.id).copied().unwrap_or_default(), 3) } else { Val::Text(String::new()) })
            .right()
            .render(move |ui: &mut egui::Ui, p: &Product| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    if p.manage_stock {
                        let q = stock.get(&p.id).copied().unwrap_or_default();
                        let t = fmt_it_trim(q, 0, 3);
                        if !p.min_stock.is_zero() && q < p.min_stock {
                            ui.label(RichText::new(t).color(ORANGE)).on_hover_text("Sotto la scorta minima");
                        } else {
                            ui.label(t);
                        }
                    } else {
                        ui.label(RichText::new("-").color(GRAY));
                    }
                });
            }),
        Col::money("cost", "Costo", 85.0, |p: &Product| p.cost),
        Col::new("margin", "Margine %", 80.0, move |p: &Product| if net_of(p).is_zero() || p.cost.is_zero() { Val::Text(String::new()) } else { Val::Num(((net_of(p) - p.cost) / net_of(p) * Decimal::ONE_HUNDRED).round_dp(1), 1) }).right(),
        Col::money("value", "Valore magazzino", 120.0, move |p: &Product| if p.manage_stock { (stock.get(&p.id).copied().unwrap_or_default() * p.cost).round_dp(2) } else { Decimal::ZERO }).total().hidden(),
        Col::new("min", "Scorta min.", 80.0, |p: &Product| Val::Num(p.min_stock, 3)).right().hidden(),
        Col::text("barcode", "Codice a barre", 130.0, |p: &Product| p.barcode.clone()).hidden(),
        Col::text("supplier", "Fornitore", 180.0, |p: &Product| suppliers.name(p.supplier_id).to_string()).hidden().group().opens(|p: &Product| p.supplier_id.map(super::quick::Ref::Party)),
        Col::text("sup_code", "Cod. fornitore", 110.0, |p: &Product| p.supplier_code.clone()).hidden(),
        Col::text("kind", "Tipo", 80.0, |p: &Product| if p.is_service { "servizio".into() } else { "articolo".into() }).hidden().group(),
        Col::new("active", "Attivo", 60.0, |p: &Product| Val::Bool(p.active)).hidden().group(),
        Col::text("location", "Ubicazione", 100.0, |p: &Product| p.location.clone()).hidden().group(),
        Col::text("notes", "Note", 200.0, |p: &Product| p.notes.clone()).hidden(),
        Col::text("tracking", "Tracciabilità", 110.0, |p: &Product| p.tracking.label().to_string()).hidden().group(),
    ];
    let n_voci = widgets::count(list.len(), "voce", "voci");
    let mut search_enter = false;
    theme::title_row(ui, &[], "Prodotti", Some(theme::subline(&[(&n_voci, false)])), |ui| {
        st.grid.toolbar(ui, cx.store, cx.msgs, &cols, list, "Articoli");
        let r = widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text(format!("{}  Codice, descrizione, barcode", icon::MAGNIFYING_GLASS)), 230.0).on_hover_text("Si può leggere anche il codice a barre con la pistola: Invio apre l'articolo; un codice numerico che non c'è crea un articolo nuovo con quel codice");
        search_enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !st.search.trim().is_empty();
        ui.checkbox(&mut st.show_inactive, "non attivi");
        theme::room_for(ui, 78.0);
        egui::ComboBox::from_id_salt("prod_mode").width(70.0).selected_text(if st.ivati { "Ivati" } else { "Netti" }).show_ui(ui, |ui| {
            ui.selectable_value(&mut st.ivati, false, "Netti");
            ui.selectable_value(&mut st.ivati, true, "Ivati");
        });
        theme::room_for(ui, 138.0);
        egui::ComboBox::from_id_salt("prod_list").width(130.0).selected_text(&sel_name).show_ui(ui, |ui| {
            ui.selectable_value(&mut st.list_sel, None, &base_name);
            for l in lists.iter().filter(|l| l.active) {
                ui.selectable_value(&mut st.list_sel, Some(l.id), &l.name);
            }
        });
        ui.label("Listino");
        theme::menu_with(ui, theme::button_widget(icon::PLUS, "Nuovo"), |ui| {
            if ui.button("Articolo").clicked() {
                ui.close_menu();
                if st.leave(cx) {
                    new_article(st, &vats, String::new());
                }
            }
            if ui.button("Servizio").clicked() {
                ui.close_menu();
                if st.leave(cx) {
                    new_card(st, Product { is_service: true, manage_stock: false, unit: String::new(), vat_id: vats.iter().find(|v| v.code == "22").map(|v| v.id), ..Default::default() });
                }
            }
        });
        theme::menu_with(ui, theme::button_widget(icon::DOTS_THREE, "Altro"), |ui| {
            if ui.button("Variazione prezzi...").clicked() {
                ui.close_menu();
                if st.leave(cx) {
                    let selected: Vec<i64> = st.grid.selected.iter().copied().collect();
                    st.reprice = Some(Reprice { selected_only: selected.len() > 1, selected, cost: false, percent: Decimal::ZERO, round_to: Decimal::ZERO, gross: true, go: false });
                }
            }
            if ui.button("Importa listino Metel...").clicked() {
                ui.close_menu();
                if let Some(f) = rfd::FileDialog::new().add_filter("Listino Metel", &["txt", "lsp", "dat", "*"]).pick_file() {
                    match std::fs::read(&f).map_err(|e| e.to_string()).and_then(|b| openfatt_interop::metel::parse(&openfatt_interop::metel::decode(&b))) {
                        Ok(list) if st.leave(cx) => st.metel = Some(list),
                        Ok(_) => {}
                        Err(e) => cx.msgs.err(e),
                    }
                }
            }
            // le etichette dell'articolo scelto, dei selezionati o di tutti quelli che si vedono,
            // nell'ordine dell'elenco
            let wanted: std::collections::HashSet<i64> = match st.selected {
                Some(id) if st.grid.selected.len() < 2 => [id].into(),
                _ if !st.grid.selected.is_empty() => st.grid.selected.iter().copied().collect(),
                _ => st.grid.visible_keys().iter().copied().collect(),
            };
            let goods: HashMap<i64, &Product> = list.iter().filter(|p| !p.is_service && wanted.contains(&p.id)).map(|p| (p.id, p)).collect();
            let lbl = if goods.len() == 1 { "Etichette dell'articolo...".to_string() } else { format!("Etichette ({})...", goods.len()) };
            if ui.add_enabled(!goods.is_empty(), egui::Button::new(lbl)).clicked() {
                ui.close_menu();
                let items: Vec<Product> = st.grid.visible_keys().iter().filter_map(|id| goods.get(id)).map(|p| (*p).clone()).collect();
                cx.nav.push(super::Nav::Labels(crate::printing::product_items(cx.store, &items)));
            }
            if st.grid.selected.len() > 1 && ui.button(format!("Modifica i {} selezionati...", st.grid.selected.len())).clicked() {
                ui.close_menu();
                if st.leave(cx) {
                    st.multi = Some(Multi { manage_stock: (false, true), active: (false, true), ..Default::default() });
                }
            }
        });
    });
    if search_enter {
        // la pistola batte il codice e l'Invio insieme: l'elenco si rilegge con il codice letto
        let ids: Vec<i64> = cx.store.products(&st.search, st.show_inactive).unwrap_or_default().iter().map(|p| p.id).collect();
        on_search_enter(cx, st, &vats, &ids);
    }
    let side = egui::SidePanel::right("product_panel").resizable(false).exact_width(452.0);
    theme::panel(ui, side, egui::Frame::new().fill(theme::SURFACE).inner_margin(8), |ui| {
        // con una finestra di modifica aperta si scrive lì: due modifiche insieme dello stesso
        // articolo si annullerebbero
        let free = st.editing.is_none() && st.reprice.is_none() && st.multi.is_none();
        theme::contained(ui, |ui| ui.add_enabled_ui(free, |ui| side_panel(ui, cx, st, &vats, &lists, &base_name, stock)))
    });
    theme::panel(ui, egui::CentralPanel::default(), egui::Frame::new().fill(theme::SURFACE), |ui| {
        let avail = ui.available_height();
        st.grid.version = st.data.version.wrapping_mul(31).wrapping_add(st.stock_cache.version).wrapping_mul(31).wrapping_add(st.list_prices.version).wrapping_mul(2).wrapping_add(st.ivati as u64);
        st.grid.empty = if st.search.trim().is_empty() {
            "Ancora nessun articolo: si aggiunge con «Nuovo», o si importa un listino da «Altro»"
        } else {
            "Nessun risultato: prova con meno parole, o cerca anche fra i non attivi"
        };
        let ev = st.grid.show(ui, cx.store, &cols, list, |p| p.id, avail, false, 22.0);
        st.selected = st.grid.single().or(if st.panel.as_ref().map(|p| p.id == 0).unwrap_or(false) { None } else { st.selected.filter(|id| st.grid.selected.contains(id)) });
        if let Some(id) = ev.opened {
            st.open_full(cx, id);
        }
        // un clic sulla riga, anche già scelta, rimostra le note fissate ancora attive
        if ev.clicked.is_some() {
            st.pin_seen = None;
        }
    });

    // modifica multipla
    let mut close = false;
    if let Some(m) = &mut st.multi {
        let ids: Vec<i64> = st.grid.selected.iter().copied().collect();
        let cats = widgets::product_categories(ui.ctx(), cx.store);
        crate::ui::theme::window(format!("Modifica {}", widgets::count(ids.len(), "articolo", "articoli"))).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
            ui.label(RichText::new("Spuntare i dati da cambiare: gli altri restano come sono. Per i prezzi c'è Altro > Variazione prezzi.").color(GRAY));
            ui.add_space(4.0);
            egui::Grid::new("multi_prod").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.checkbox(&mut m.category.0, "Categoria");
                ui.horizontal(|ui| {
                    widgets::sized(ui, egui::TextEdit::singleline(&mut m.category.1), 180.0);
                    egui::ComboBox::from_id_salt("multi_cat").width(30.0).selected_text("").show_ui(ui, |ui| {
                        for c in cats.iter() {
                            if ui.selectable_label(false, c).clicked() {
                                m.category.1 = c.clone();
                                m.category.0 = true;
                            }
                        }
                    });
                });
                ui.end_row();
                ui.checkbox(&mut m.vat.0, "Aliquota IVA");
                let text = m.vat.1.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| format!("{} {}", v.code, v.description)).unwrap_or_else(|| "-".into());
                egui::ComboBox::from_id_salt("multi_vat").width(240.0).selected_text(text).show_ui(ui, |ui| {
                    for v in &vats {
                        ui.selectable_value(&mut m.vat.1, Some(v.id), format!("{} {}", v.code, v.description));
                    }
                });
                ui.end_row();
                ui.checkbox(&mut m.unit.0, "Unità di misura");
                widgets::sized(ui, egui::TextEdit::singleline(&mut m.unit.1), 80.0);
                ui.end_row();
                ui.checkbox(&mut m.supplier.0, "Fornitore abituale");
                let text = if m.supplier.1.is_some() { suppliers.name(m.supplier.1) } else { "nessuno" };
                egui::ComboBox::from_id_salt("multi_sup").width(240.0).selected_text(text).show_ui(ui, |ui| {
                    ui.selectable_value(&mut m.supplier.1, None, "nessuno");
                    for (id, name) in &suppliers.list {
                        ui.selectable_value(&mut m.supplier.1, Some(*id), name);
                    }
                });
                ui.end_row();
                ui.checkbox(&mut m.min_stock.0, "Scorta minima");
                widgets::dec_field(ui, "multi_min", &mut m.min_stock.1, 80.0, 3);
                ui.end_row();
                ui.checkbox(&mut m.manage_stock.0, "Magazzino");
                ui.horizontal(|ui| {
                    theme::choice(ui, &mut m.manage_stock.1, true, "gestito");
                    theme::choice(ui, &mut m.manage_stock.1, false, "non gestito");
                });
                ui.end_row();
                ui.checkbox(&mut m.active.0, "Stato");
                ui.horizontal(|ui| {
                    theme::choice(ui, &mut m.active.1, true, "attivi");
                    theme::choice(ui, &mut m.active.1, false, "non attivi");
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let any = m.category.0 || m.vat.0 || m.unit.0 || m.supplier.0 || m.min_stock.0 || m.manage_stock.0 || m.active.0;
                if super::theme::primary_enabled(ui, any, super::theme::icon::CHECK, &format!("Applica a {}", widgets::count(ids.len(), "articolo", "articoli"))).clicked() {
                    let (cat, vat, unit, sup, min, ms, act) = (m.category.clone(), m.vat, m.unit.clone(), m.supplier, m.min_stock, m.manage_stock, m.active);
                    let r = cx.store.update_products(&ids, |p| {
                        if cat.0 {
                            p.category = cat.1.trim().to_string();
                        }
                        if vat.0 && vat.1.is_some() {
                            p.vat_id = vat.1;
                        }
                        if unit.0 {
                            p.unit = unit.1.trim().to_string();
                        }
                        if sup.0 {
                            p.supplier_id = sup.1;
                        }
                        if min.0 {
                            p.min_stock = min.1;
                        }
                        if ms.0 && !p.is_service {
                            p.manage_stock = ms.1;
                        }
                        if act.0 {
                            p.active = act.1;
                        }
                    });
                    if let Some(n) = cx.msgs.check(r, "") {
                        cx.msgs.ok(widgets::count(n, "articolo aggiornato", "articoli aggiornati"));
                        close = true;
                    }
                }
                if super::theme::button(ui, super::theme::icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
    }
    if close {
        st.multi = None;
    }
}


/// Decodifica una foto (PNG o JPEG) in una texture per l'anteprima.
pub fn load_texture(ctx: &egui::Context, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.thumbnail(256, 256).to_rgba8();
    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
    Some(ctx.load_texture(format!("foto-{}", bytes.len()), ci, egui::TextureOptions::LINEAR))
}

/// Immagine a grandezza utile per lo sfondo dell'editor delle stampe (lato massimo 1600 px).
pub fn load_texture_full(ctx: &egui::Context, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width().max(img.height()) > 1600 { img.thumbnail(1600, 1600) } else { img };
    let img = img.to_rgba8();
    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
    Some(ctx.load_texture(format!("sfondo-{}", bytes.len()), ci, egui::TextureOptions::LINEAR))
}


#[cfg(any(test, feature = "strumenti-prova"))]
pub(crate) fn with_new_article(store: &openfatt_store::Store, barcode: &str) -> State {
    let mut st = State::default();
    new_article(&mut st, &store.vat_codes().unwrap_or_default(), barcode.to_string());
    st
}

#[cfg(test)]
mod tests_lettore {
    use super::*;
    use crate::ui::headless::Headless;
    use crate::ui::Msgs;

    const EAN: &str = "8001234567897";

    struct Bench {
        store: openfatt_store::Store,
        ui: Headless,
        msgs: Msgs,
        nav: Vec<super::super::Nav>,
        st: State,
    }

    impl Bench {
        fn new() -> Self {
            Bench { store: openfatt_store::Store::open_in_memory().unwrap(), ui: Headless::new(), msgs: Msgs::default(), nav: Vec::new(), st: State::default() }
        }
        fn run(&mut self, what: &str, arg: &str) {
            let (store, msgs, nav, st) = (&self.store, &mut self.msgs, &mut self.nav, &mut self.st);
            let mut draw = |x: &egui::Context| {
                egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }, &mut *st));
            };
            match what {
                "scan" => self.ui.scan(arg, &mut draw),
                "type" => self.ui.type_text(arg, &mut draw),
                "click" => self.ui.click(arg, &mut draw),
                _ => self.ui.settle(&mut draw),
            }
        }
        fn panel(&self) -> &Product {
            self.st.panel.as_ref().expect("scheda aperta")
        }
    }

    /// Articolo nuovo: il campo del codice a barre è pronto, il codice letto con la pistola ci
    /// entra e il suo Invio non salva né chiude l'articolo, ma passa alla descrizione.
    #[test]
    fn nuovo_articolo_con_la_pistola() {
        let mut b = Bench::new();
        b.st = with_new_article(&b.store, "");
        b.run("settle", "");
        assert!(b.ui.shows("Pronto: spara il codice con la pistola"));
        b.run("scan", EAN);
        assert_eq!(b.panel().barcode, EAN);
        assert_eq!(b.panel().id, 0, "l'Invio del lettore non deve salvare");
        assert!(b.st.panel_dirty);
        assert!(b.store.products("", true).unwrap().is_empty());
        assert!(b.ui.shows("EAN-13 valido"));
        // dopo la lettura si scrive subito la descrizione
        b.run("type", "Colla vinilica");
        assert_eq!(b.panel().description, "Colla vinilica");
        b.run("click", "Salva");
        let saved = b.store.product_by_code(EAN).unwrap().expect("articolo salvato col codice a barre");
        assert_eq!(saved.description, "Colla vinilica");

        // un secondo articolo con lo stesso codice: avviso subito, non al salvataggio
        b.st = with_new_article(&b.store, "");
        b.run("settle", "");
        b.run("scan", EAN);
        assert!(b.ui.shows(&format!("Già usato da {} Colla vinilica", saved.code)));
        // una lettura sbagliata
        b.st = with_new_article(&b.store, "");
        b.run("settle", "");
        b.run("scan", "8001234567896");
        assert!(b.ui.shows("Cifra di controllo sbagliata"));
    }

    /// Ricerca dei prodotti letta con la pistola: il codice noto apre l'articolo, quello che
    /// non c'è apre un articolo nuovo con quel codice a barre.
    #[test]
    fn ricerca_con_la_pistola() {
        let mut b = Bench::new();
        let lamp = b.store.save_product(&Product { code: "LAM01".into(), description: "Lampada".into(), barcode: EAN.into(), ..Default::default() }).unwrap();
        b.store.save_product(&Product { code: "SED01".into(), description: "Sedia".into(), ..Default::default() }).unwrap();
        b.run("click", "Codice, descrizione, barcode");
        b.run("scan", EAN);
        assert_eq!(b.st.selected, Some(lamp.id));
        assert_eq!(b.panel().id, lamp.id);
        assert!(b.st.search.is_empty());
        // codice sconosciuto: articolo nuovo con il codice già scritto, pronto per la descrizione
        b.run("click", "Codice, descrizione, barcode");
        b.run("scan", "96385074");
        assert_eq!((b.panel().id, b.panel().barcode.as_str()), (0, "96385074"));
        b.run("type", "Cacciavite");
        assert_eq!(b.panel().description, "Cacciavite");
        // una parola scritta a mano che trova un solo articolo lo apre
        b.st = State::default();
        b.run("click", "Codice, descrizione, barcode");
        b.run("scan", "Sedia");
        assert_eq!(b.panel().code, "SED01");
        // una parola scritta male non crea un articolo
        b.st = State::default();
        b.run("click", "Codice, descrizione, barcode");
        b.run("scan", "Sediaa");
        assert!(b.st.panel.is_none() && b.st.search == "Sediaa");
    }
}

#[cfg(test)]
mod tests_scheda {
    use super::*;
    use crate::ui::headless::Headless;
    use crate::ui::{Msgs, Nav};
    use openfatt_core::dec;

    struct Bench {
        store: openfatt_store::Store,
        ui: Headless,
        msgs: Msgs,
        nav: Vec<Nav>,
        st: State,
    }

    impl Bench {
        fn new() -> Self {
            let store = openfatt_store::Store::open_in_memory().unwrap();
            crate::demo::populate(&store).unwrap();
            Bench { store, ui: Headless::new(), msgs: Msgs::default(), nav: Vec::new(), st: State::default() }
        }
        fn run(&mut self, act: impl FnOnce(&mut Headless, &mut dyn FnMut(&egui::Context))) {
            let (store, msgs, nav, st) = (&self.store, &mut self.msgs, &mut self.nav, &mut self.st);
            let mut draw = |x: &egui::Context| {
                egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }, &mut *st));
            };
            act(&mut self.ui, &mut draw);
        }
        fn settle(&mut self) {
            self.run(|x, d| x.settle(d));
        }
        fn click(&mut self, what: &str) {
            self.run(|x, d| {
                x.click(what, d);
                x.settle(d);
            });
        }
        fn select(&mut self, code: &str) -> i64 {
            let id = self.store.product_by_code(code).unwrap().unwrap().id;
            self.st.selected = Some(id);
            self.st.grid.select_only(id);
            self.settle();
            id
        }
        fn change(&mut self, f: impl FnOnce(&mut Product)) {
            f(self.st.panel.as_mut().unwrap());
            self.st.panel_dirty = true;
        }
        fn article(&self, id: i64) -> Product {
            self.store.product(id).unwrap().unwrap()
        }
        fn errors(&self) -> Vec<String> {
            self.msgs.list.iter().filter(|m| m.kind != crate::ui::MsgKind::Ok).map(|m| m.text.clone()).collect()
        }
    }

    /// La scheda completa aperta con modifiche in sospeso nella scheda a destra: prima, salvando,
    /// le due copie dello stesso articolo si contendevano la modifica («modificato altrove»), e
    /// un articolo nuovo completato nella finestra restava anche nella scheda, pronto per essere
    /// creato una seconda volta.
    #[test]
    fn scheda_completa_e_scheda_a_destra() {
        let mut b = Bench::new();
        let id = b.select("SED01");
        b.change(|p| p.price = dec!(155));
        b.settle();
        b.click("Scheda...");
        assert_eq!(b.article(id).price, dec!(155), "quello scritto nella scheda è già salvo");
        assert_eq!(b.st.editing.as_ref().unwrap().price, dec!(155));
        b.st.editing.as_mut().unwrap().location = "Scaffale 4".into();
        b.click("\u{E248}  Salva");
        let p = b.article(id);
        assert_eq!((p.price, p.location.as_str()), (dec!(155), "Scaffale 4"));
        assert_eq!(b.st.panel.as_ref().unwrap().location, "Scaffale 4", "la scheda si è riletta");
        b.change(|p| p.min_stock = dec!(3));
        assert!(b.st.leave(&mut Ctx { store: &b.store, msgs: &mut b.msgs, nav: &mut b.nav }));
        assert_eq!(b.article(id).min_stock, dec!(3));
        assert!(b.errors().is_empty(), "{:?}", b.errors());

        // articolo nuovo cominciato nella scheda, con un prezzo di listino, e completato nella finestra
        let list = b.store.price_lists().unwrap().into_iter().find(|l| l.name == "Rivenditori").unwrap();
        let before = b.store.products("", true).unwrap().len();
        b.st = with_new_article(&b.store, "");
        b.settle();
        b.change(|p| {
            p.description = "Panca in rovere".into();
            p.price = dec!(200);
        });
        let r = b.st.panel_rows.iter_mut().find(|r| r.list.id == list.id).unwrap();
        (r.net, r.overridden, r.dirty) = (Some(dec!(170)), true, true);
        b.st.panel_tab = 4;
        b.settle();
        b.click("Gestisci i fornitori...");
        assert_eq!(b.st.editing.as_ref().unwrap().description, "Panca in rovere");
        b.click("\u{E248}  Salva");
        let found = b.store.products("Panca in rovere", true).unwrap();
        assert_eq!((found.len(), b.store.products("", true).unwrap().len()), (1, before + 1));
        assert_eq!(b.store.product_list_overrides(found[0].id).unwrap().get(&list.id), Some(&dec!(170)));
        assert!(!b.st.touched() && b.st.panel.as_ref().is_some_and(|p| p.id == found[0].id), "la scheda è quella dell'articolo creato");
        assert!(b.errors().is_empty(), "{:?}", b.errors());
    }

    /// Una copia non prende codice né codici a barre dell'originale; un articolo eliminato non
    /// resta aperto con le sue modifiche in sospeso.
    #[test]
    fn duplica_ed_elimina() {
        let mut b = Bench::new();
        let id = b.select("SED01");
        b.change(|p| p.barcode = "8001234567897".into());
        b.settle();
        b.click("Duplica");
        let c = b.st.editing.clone().unwrap();
        assert_eq!((c.id, c.code.as_str(), c.barcode.as_str(), c.description == b.article(id).description), (0, "", "", true));
        assert_eq!(b.article(id).barcode, "8001234567897", "l'originale tiene quello appena letto");
        b.click("\u{E248}  Salva");
        assert!(b.errors().is_empty() && b.st.editing.is_none(), "{:?}", b.errors());
        assert_ne!(b.st.selected, Some(id));
        // la copia non è mai stata usata: si può eliminare, anche con una modifica a metà
        let copy = b.st.selected.unwrap();
        b.change(|p| p.price = dec!(1));
        b.settle();
        b.click("  Elimina");
        b.click("  Conferma");
        assert!(b.store.product(copy).unwrap().is_none() && b.st.panel.is_none() && b.st.selected.is_none());
        assert!(b.errors().is_empty(), "{:?}", b.errors());
    }

    /// La variazione dei prezzi vale per gli articoli che si vedono: prima cambiava anche quelli
    /// nascosti da un filtro. Tutti insieme o nessuno, con l'arrotondamento scelto.
    #[test]
    fn variazione_dei_prezzi() {
        let mut b = Bench::new();
        b.settle();
        let (sedia, lampada) = (b.store.product_by_code("SED01").unwrap().unwrap(), b.store.product_by_code("LAM01").unwrap().unwrap());
        b.st.grid.filter_by("SED01");
        b.settle();
        assert_eq!(b.st.grid.visible_keys(), [sedia.id]);
        b.click("Altro");
        b.click("Variazione prezzi...");
        assert!(b.ui.shows("tutti quelli che si vedono in elenco (1)"));
        // senza una variazione non c'è niente da applicare
        b.click("Applica a 1 articolo");
        assert!(b.st.reprice.is_some() && b.article(sedia.id).price == sedia.price);
        let r = b.st.reprice.as_mut().unwrap();
        (r.percent, r.round_to) = (dec!(5), dec!(1));
        b.settle();
        b.click("Applica a 1 articolo");
        b.settle();
        assert!(b.st.reprice.is_none(), "{:?}", b.errors());
        // 149 + 5% + 22% = 190,87, arrotondato a 191,00 IVA inclusa
        assert_eq!(openfatt_core::money::round2(b.article(sedia.id).price * dec!(1.22)), dec!(191.00));
        assert_eq!(b.article(lampada.id).price, lampada.price, "nascosta dal filtro: non si tocca");
        assert!(b.msgs.list.iter().any(|m| m.text == "1 prezzo aggiornato"));

        // solo i selezionati: sono quelli di quando si è aperta la finestra, anche se poi si
        // sceglie altro nell'elenco dietro
        b.st.grid.filter_by("");
        b.st.grid.selected = [sedia.id, lampada.id].into();
        b.settle();
        b.click("Altro");
        b.click("Variazione prezzi...");
        assert!(b.ui.shows("solo i 2 selezionati"));
        b.st.grid.selected = b.st.grid.visible_keys().iter().copied().filter(|id| ![sedia.id, lampada.id].contains(id)).collect();
        let others = b.st.grid.selected.len();
        assert!(others > 2);
        b.st.reprice.as_mut().unwrap().percent = dec!(10);
        b.settle();
        b.click("Applica a 2 articoli");
        b.settle();
        assert!(b.msgs.list.iter().any(|m| m.text == "2 prezzi aggiornati"));
        assert_eq!(b.article(lampada.id).price, openfatt_core::money::round_dp(lampada.price * dec!(1.1), 4));
        let lampada = b.article(lampada.id);

        // tutti, sul costo; uno che non si può salvare li ferma tutti
        b.st.grid.selected.clear();
        b.settle();
        b.click("Altro");
        b.click("Variazione prezzi...");
        let r = b.st.reprice.as_mut().unwrap();
        (r.percent, r.cost) = (dec!(-10), true);
        b.settle();
        let user = openfatt_store::User { username: "capo".into(), admin: true, ..Default::default() };
        b.store.save_user(&user, Some("una password lunga")).unwrap();
        b.settle();
        let n = b.st.grid.visible_keys().len();
        b.click(&format!("Applica a {} articoli", n));
        b.settle();
        assert!(b.st.reprice.as_ref().is_some_and(|r| !r.go) && b.article(sedia.id).cost == sedia.cost, "chi non può scrivere non cambia niente, e la finestra resta");
        b.store.login("capo", "una password lunga").unwrap();
        b.settle();
        b.click(&format!("Applica a {} articoli", n));
        b.settle();
        assert!(b.st.reprice.is_none());
        assert_eq!(b.article(sedia.id).cost, openfatt_core::money::round_dp(sedia.cost * dec!(0.9), 4));
        assert_eq!(b.article(lampada.id).price, lampada.price);
    }
}
