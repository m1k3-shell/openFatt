//! Codici a barre letti con la pistola (lettore USB o Bluetooth che funziona come una
//! tastiera: manda le cifre e poi Invio). Campo del codice con il pulsante per la lettura,
//! controllo del codice letto e finestra per i codici che non sono in anagrafica.

use eframe::egui::{self, RichText};
use openfatt_core::model::Product;
use openfatt_core::scan::{gtin_check, gtin_name};
use openfatt_store::Store;
use rust_decimal::Decimal;

use super::theme::{self, icon};
use super::widgets::{self, GRAY};
use super::Msgs;

/// Stato del campo: richiesta di attivarlo e ultimo controllo fatto (per non interrogare
/// l'archivio a ogni fotogramma).
#[derive(Default)]
pub struct Field {
    pub focus: bool,
    checked: Option<(String, i64, u64, Option<(String, bool)>)>,
}

/// Esito del controllo di un codice: testo e se è un problema.
pub fn check(store: &Store, code: &str, except: i64) -> Option<(String, bool)> {
    let code = code.trim();
    if code.is_empty() {
        return None;
    }
    if let Ok(Some(o)) = store.barcode_owner(code, except) {
        return Some((format!("Già usato da {} {}", o.code, o.description), true));
    }
    match gtin_check(code) {
        Some(true) => Some((format!("{} valido", gtin_name(code)), false)),
        Some(false) => Some(("Cifra di controllo sbagliata: rileggi il codice".into(), true)),
        None => None,
    }
}

/// Campo del codice a barre con il pulsante della pistola. Restituisce la risposta del
/// campo di testo (per sapere se è cambiato o se è arrivato l'Invio del lettore).
pub fn field(ui: &mut egui::Ui, code: &mut String, width: f32, st: &mut Field) -> egui::Response {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let r = widgets::sized(ui, egui::TextEdit::singleline(code).hint_text("spara con la pistola o scrivi"), (width - 34.0).max(80.0));
        if st.focus {
            r.request_focus();
            st.focus = false;
        }
        if ui.add(egui::Button::new(RichText::new(icon::BARCODE).size(16.0))).on_hover_text("Leggi con la pistola: si attiva il campo e si spara il codice").clicked() {
            st.focus = true;
        }
        out = Some(r);
    });
    out.unwrap()
}

/// Riga sotto il campo: pronto per la lettura, oppure com'è il codice letto.
pub fn status(ui: &mut egui::Ui, store: &Store, code: &str, except: i64, focused: bool, st: &mut Field) {
    let gen = store.generation();
    let fresh = matches!(&st.checked, Some((c, e, g, _)) if c == code && *e == except && *g == gen);
    if !fresh {
        st.checked = Some((code.to_string(), except, gen, check(store, code, except)));
    }
    let result = st.checked.as_ref().and_then(|c| c.3.clone());
    match result {
        Some((text, true)) => {
            ui.label(RichText::new(format!("{}  {}", icon::WARNING, text)).size(12.0).color(theme::NEGATIVE));
        }
        Some((text, false)) => {
            ui.label(RichText::new(format!("{}  {}", icon::CHECK, text)).size(12.0).color(widgets::GREEN));
        }
        None if focused && code.trim().is_empty() => {
            ui.label(RichText::new(format!("{}  Pronto: spara il codice con la pistola", icon::BARCODE)).size(12.0).color(widgets::GREEN));
        }
        None => {
            ui.label("");
        }
    }
}

/// Segnale acustico di Windows per un codice letto ma non riconosciuto: chi conta la merce
/// guarda lo scaffale, non lo schermo.
pub fn beep_error() {
    #[cfg(all(windows, not(test)))]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONEXCLAMATION;
        MessageBeep(MB_ICONEXCLAMATION);
    }
}

/// Finestra per un codice letto che non è in anagrafica: si crea l'articolo con quel codice
/// o lo si assegna a un articolo che ancora non lo aveva.
pub struct Unknown {
    pub code: String,
    /// Quantità della lettura (inventario), da contare una volta sistemato il codice.
    pub qty: Decimal,
    tab: u8,
    description: String,
    unit: String,
    price: Decimal,
    cost: Decimal,
    vat_id: Option<i64>,
    search: String,
    found: Option<(String, Vec<Product>)>,
    focus: bool,
    /// Articolo che ha già un codice a barre: si chiede conferma prima di sostituirlo.
    replace: Option<i64>,
}

impl Unknown {
    pub fn new(store: &Store, code: &str, qty: Decimal) -> Self {
        let vat_id = store.vat_codes().unwrap_or_default().iter().find(|v| v.code == "22").map(|v| v.id);
        Unknown { code: code.trim().to_string(), qty, tab: 0, description: String::new(), unit: "pz".into(), price: Decimal::ZERO, cost: Decimal::ZERO, vat_id, search: String::new(), found: None, focus: true, replace: None }
    }

    /// Finestra già sulla ricerca dell'articolo a cui assegnare il codice (catture e prove).
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn assigning(mut self, search: &str) -> Self {
        self.tab = 1;
        self.search = search.into();
        self
    }

    /// Restituisce Some(Some(articolo)) quando il codice è sistemato, Some(None) se si annulla.
    pub fn show(&mut self, ctx: &egui::Context, store: &Store, msgs: &mut Msgs) -> Option<Option<Product>> {
        let mut out = None;
        theme::window("Codice a barre sconosciuto").id(egui::Id::new("codice_sconosciuto")).default_width(470.0).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_max_width(ui.available_width().min(470.0));
            ui.label(RichText::new(format!("{}  {}", icon::BARCODE, self.code)).size(17.0).strong());
            ui.label("Questo codice non corrisponde a nessun articolo.");
            if gtin_check(&self.code) == Some(false) {
                ui.label(RichText::new(format!("{}  La cifra di controllo non torna: forse la lettura è sbagliata, conviene rileggerlo.", icon::WARNING)).color(theme::NEGATIVE));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, 0, "Nuovo articolo");
                if ui.selectable_value(&mut self.tab, 1, "Assegna a un articolo esistente").clicked() {
                    self.focus = true;
                }
            });
            ui.separator();
            if self.tab == 0 {
                let vats = store.vat_codes().unwrap_or_default();
                egui::Grid::new("nuovo_da_codice").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Descrizione");
                    let r = widgets::sized(ui, egui::TextEdit::singleline(&mut self.description), 300.0);
                    if self.focus {
                        r.request_focus();
                        self.focus = false;
                    }
                    ui.end_row();
                    ui.label("Unità di misura");
                    widgets::sized(ui, egui::TextEdit::singleline(&mut self.unit), 60.0);
                    ui.end_row();
                    ui.label("Aliquota IVA");
                    let text = self.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| format!("{}  {}", v.code, v.description)).unwrap_or_else(|| "-".into());
                    egui::ComboBox::from_id_salt("nuovo_da_codice_iva").width(220.0).selected_text(text).show_ui(ui, |ui| {
                        for v in vats.iter().filter(|v| v.active) {
                            ui.selectable_value(&mut self.vat_id, Some(v.id), format!("{}  {}", v.code, v.description));
                        }
                    });
                    ui.end_row();
                    ui.label("Prezzo (IVA esclusa)");
                    widgets::money_field(ui, "nuovo_da_codice_prezzo", &mut self.price, 90.0, 2);
                    ui.end_row();
                    ui.label("Costo");
                    widgets::money_field(ui, "nuovo_da_codice_costo", &mut self.cost, 90.0, 2);
                    ui.end_row();
                });
                ui.label(RichText::new("Gli altri dati (categoria, fornitore, listini) si completano poi nella scheda dell'articolo.").small().color(GRAY));
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let ready = !self.description.trim().is_empty();
                    if theme::primary_enabled(ui, ready, icon::CHECK, "Crea l'articolo").clicked() {
                        let p = Product { description: self.description.trim().to_string(), unit: self.unit.trim().to_string(), price: self.price, cost: self.cost, vat_id: self.vat_id, barcode: self.code.clone(), manage_stock: true, ..Default::default() };
                        if let Some(p) = msgs.check(store.save_product(&p), "") {
                            out = Some(Some(p));
                        }
                    }
                    if theme::button(ui, icon::X, "Annulla").clicked() {
                        out = Some(None);
                    }
                });
            } else {
                let r = widgets::sized(ui, egui::TextEdit::singleline(&mut self.search).hint_text(format!("{}  cerca codice o descrizione", icon::MAGNIFYING_GLASS)), 300.0);
                if self.focus {
                    r.request_focus();
                    self.focus = false;
                }
                if self.found.as_ref().is_none_or(|(s, _)| *s != self.search) {
                    let list = if self.search.trim().is_empty() { Vec::new() } else { store.products_page(&self.search, false, 8).unwrap_or_default() };
                    self.found = Some((self.search.clone(), list));
                }
                let list = self.found.as_ref().map(|f| f.1.clone()).unwrap_or_default();
                ui.add_space(4.0);
                if self.search.trim().is_empty() {
                    ui.label(RichText::new("Scrivi il codice o la descrizione dell'articolo a cui dare questo codice a barre.").color(GRAY));
                } else if list.is_empty() {
                    ui.label(RichText::new("Nessun articolo trovato.").color(GRAY));
                }
                for p in &list {
                    let asking = self.replace == Some(p.id);
                    ui.horizontal(|ui| {
                        // pulsanti larghi uguali solo se nell'elenco ce n'è uno lungo: i nomi restano in colonna
                        let label = if p.barcode.is_empty() { "Assegna" } else { "Sostituisci il codice" };
                        let wide = if list.iter().all(|p| p.barcode.is_empty()) { 0.0 } else { 178.0 };
                        let b = ui.add_enabled(!asking, theme::button_widget(icon::LINK, label).min_size(egui::vec2(wide, 27.0)));
                        if b.on_hover_text(format!("{} diventa il codice a barre di {}", self.code, p.code)).clicked() {
                            if p.barcode.is_empty() {
                                if let Some(p) = msgs.check(store.set_product_barcode(p.id, &self.code), "") {
                                    out = Some(Some(p));
                                }
                            } else {
                                self.replace = Some(p.id);
                            }
                        }
                        let name = format!("{}  {}", p.code, widgets::truncate(&p.description, 48));
                        if p.barcode.is_empty() {
                            ui.add(egui::Label::new(name).truncate());
                        } else {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.add(egui::Label::new(name).truncate());
                                ui.label(theme::muted(format!("ha già il codice {}", p.barcode)).size(12.0));
                            });
                        }
                    });
                    if asking {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("{}  Il codice {} di {} sarà sostituito da {}.", icon::WARNING, p.barcode, p.code, self.code)).color(theme::NEGATIVE));
                            if theme::primary(ui, icon::CHECK, "Sostituisci").clicked() {
                                if let Some(p) = msgs.check(store.set_product_barcode(p.id, &self.code), "") {
                                    out = Some(Some(p));
                                }
                            }
                            if theme::button(ui, icon::X, "No").clicked() {
                                self.replace = None;
                            }
                        });
                    }
                    ui.add_space(2.0);
                }
                ui.add_space(8.0);
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    out = Some(None);
                }
            }
        });
        out
    }
}
