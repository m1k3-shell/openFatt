//! Anagrafica clienti e fornitori.

use eframe::egui::{self, RichText};
use openfatt_core::codes;
use openfatt_core::model::{DocKind, Party, PartyRole, PartySite, SiteKind};
use openfatt_core::money::fmt_it_trim;
use rust_decimal::Decimal;
use openfatt_store::PartyFilter;

use super::grid::{Col, Grid, Val};
use super::theme::{self, icon};
use super::widgets::{self, eur, GRAY, RED};
use super::{Ctx, Nav};

pub struct State {
    new_rule: Option<openfatt_core::pricing::PartyPrice>,
    search: String,
    selected: Option<i64>,
    editing: Option<Party>,
    confirm_delete: Option<i64>,
    show_inactive: bool,
    grid: Grid,
    data: super::Cache<(PartyRole, String, bool), Vec<Party>>,
    bulk: Option<Bulk>,
    attachments: Option<super::linetools::Attachments>,
    /// Scheda laterale: copia in modifica del soggetto selezionato.
    panel: Option<Party>,
    panel_dirty: bool,
    panel_gen: u64,
    panel_tab: u8,
    related: Option<Related>,
    /// Controllo della partita IVA nel VIES, per la scheda aperta.
    vies: Option<super::vies::Check>,
    /// Note fissate: finestra aperta e ultimo soggetto di cui si è mostrato l'avviso.
    pin_notes: Option<super::pinned::NotesDialog>,
    pin_seen: Option<i64>,
}

/// Finestra dei documenti, dei pagamenti e dell'estratto conto di un cliente o fornitore.
struct Related {
    party: Party,
    tab: u8,
    kind: Option<DocKind>,
    grid: Grid,
    due_grid: Grid,
    docs: super::Cache<i64, Vec<openfatt_store::DocSummary>>,
    dues: super::Cache<i64, Vec<openfatt_store::DueRow>>,
    statement: super::statement::View,
}

impl Related {
    fn new(p: &Party, tab: u8) -> Self {
        Related {
            party: p.clone(),
            tab,
            kind: None,
            grid: Grid::new("soggetto-documenti").empty("Nessun documento"),
            due_grid: Grid::new("soggetto-pagamenti").empty("Nessuna scadenza"),
            docs: Default::default(),
            dues: Default::default(),
            statement: super::statement::View::new(p),
        }
    }
}

impl Default for State {
    fn default() -> Self {
        State { new_rule: None, search: String::new(), selected: None, editing: None, confirm_delete: None, show_inactive: false, grid: Grid::new("soggetti"), data: Default::default(), bulk: None, attachments: None, panel: None, panel_dirty: false, panel_gen: 0, panel_tab: 0, related: None, vies: None, pin_notes: None, pin_seen: None }
    }
}

/// Modifica di più soggetti: ogni campo si applica solo se spuntato.
#[derive(Default)]
struct Bulk {
    payment: (bool, Option<i64>),
    vat: (bool, Option<i64>),
    price_list: (bool, Option<i64>),
    discount: (bool, String),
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
        self.panel_dirty && self.panel.as_ref().is_some_and(|p| p.id != 0 || *p != Party { role: p.role, ..Default::default() })
    }

    /// Salva la scheda a destra.
    fn save_panel(&mut self, cx: &mut Ctx) -> bool {
        let Some(p) = self.panel.as_ref().filter(|_| self.touched()) else { return true };
        let Some(saved) = cx.msgs.check(cx.store.save_party(p), "Scheda salvata") else { return false };
        if p.id == 0 {
            self.selected = Some(saved.id);
            self.grid.select_only(saved.id);
        }
        self.panel = Some(saved);
        self.panel_dirty = false;
        true
    }

    /// Chiude la scheda a destra prima di aprirne un'altra: le modifiche si salvano da sole; se
    /// non si può, o se è una scheda nuova con dei dati, resta aperta e si restituisce false.
    pub fn leave(&mut self, cx: &mut Ctx) -> bool {
        if self.touched() {
            if self.panel.as_ref().is_some_and(|p| p.id == 0) {
                cx.msgs.warn("Prima salva o annulla la scheda nuova");
                return false;
            }
            if !self.save_panel(cx) {
                return false;
            }
        }
        self.panel = None;
        self.panel_dirty = false;
        true
    }

    /// Apre la finestra con tutti i dati di un soggetto. Quello appena scritto nella scheda a
    /// destra si salva prima: la finestra mostrerebbe i dati vecchi e salvandola andrebbe perso.
    fn open_full(&mut self, cx: &mut Ctx, id: i64) {
        if self.panel.as_ref().is_some_and(|p| p.id == id) && !self.save_panel(cx) {
            return;
        }
        self.editing = cx.store.party(id).ok().flatten();
    }

    /// Rinuncia alle modifiche della scheda a destra.
    pub fn discard(&mut self) {
        self.panel = None;
        self.panel_dirty = false;
        self.editing = None;
    }

    /// Schede con modifiche che si perderebbero chiudendo il programma o l'archivio.
    pub fn unsaved(&self, store: &openfatt_store::Store) -> Option<String> {
        let name = |p: &Party| if p.display_name().is_empty() { "scheda nuova".to_string() } else { format!("scheda di {}", p.display_name()) };
        if let Some(p) = self.panel.as_ref().filter(|_| self.touched()) {
            return Some(name(p));
        }
        let e = self.editing.as_ref()?;
        let same = if e.id == 0 { *e == Party { role: e.role, ..Default::default() } } else { store.party(e.id).ok().flatten().is_some_and(|p| p == *e) };
        (!same).then(|| name(e))
    }

    /// Salva le schede aperte (alla chiusura).
    pub fn save_open(&mut self, cx: &mut Ctx) -> bool {
        if !self.save_panel(cx) {
            return false;
        }
        match &self.editing {
            Some(e) => {
                let ok = cx.msgs.check(cx.store.save_party(e), "Scheda salvata").is_some();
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

    /// Collaudi e catture: finestra dei documenti collegati aperta su una scheda.
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn with_related(store: &openfatt_store::Store, id: i64, tab: u8) -> Self {
        let mut st = State::default();
        if let Ok(Some(p)) = store.party(id) {
            st.selected = Some(id);
            st.pin_seen = Some(id);
            let mut r = Related::new(&p, tab);
            r.statement = super::statement::View::with_interest(&p);
            st.related = Some(r);
        }
        st
    }

    /// Collaudi e catture: scheda di un cliente tedesco con il controllo VIES aperto.
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn with_vies(what: &str) -> Self {
        use openfatt_core::model::ViesCheck;
        let p = Party { name: if what == "iscritta" { String::new() } else { "Muster Maschinenbau GmbH".into() }, vat_country: "DE".into(), vat_number: "123456789".into(), country: "DE".into(), ..Default::default() };
        let c = ViesCheck { number: "DE123456789".into(), at: chrono::NaiveDate::from_ymd_opt(2026, 12, 27).and_then(|d| d.and_hms_opt(10, 0, 0)), valid: what == "iscritta", name: "MUSTER MASCHINENBAU GMBH & CO. KG VERTRIEBSGESELLSCHAFT FÜR SONDERANLAGEN".into(), address: "AN DER ALTEN ZIEGELEI 114\n70565 STUTTGART VAIHINGEN".into(), receipt: "WAPIAAAAZ1x2y3z4".into() };
        let outcome = match what {
            "in corso" => None,
            "non controllata" => Some(crate::vies::Outcome::Unchecked("il servizio di quel paese in questo momento non risponde: riprovare più tardi".into())),
            _ => Some(crate::vies::Outcome::Known(c)),
        };
        let check = super::vies::Check::demo(&p, outcome);
        State { panel: Some(p), panel_dirty: true, vies: Some(check), ..Default::default() }
    }

    /// Collaudi: apre la finestra delle note fissate del soggetto, senza l'avviso.
    pub fn open_pin_notes(&mut self, id: i64, title: &str) {
        self.discard();
        self.selected = Some(id);
        self.pin_seen = Some(id);
        self.pin_notes = Some(super::pinned::NotesDialog::new("party", id, title));
    }
}

fn checks(p: &Party) -> Vec<&'static str> {
    let mut v = openfatt_store::wrong_data(p);
    if p.vat_number.is_empty() && p.tax_code.is_empty() && (p.country.is_empty() || p.country == "IT") {
        v.push("Per la fattura elettronica serve partita IVA o codice fiscale");
    }
    v
}

/// Larghezze della scheda completa: nomi della prima e della terza colonna, campi della seconda.
const NAMES: f32 = 146.0;
const NAMES_2: f32 = 112.0;
const FIELD: f32 = 328.0;

/// Titolo di un gruppo di dati della scheda completa.
fn group(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(theme::medium(title).size(14.5).color(theme::tint().dark));
    ui.add_space(2.0);
}

/// Chi è il soggetto. Restituisce il controllo VIES chiesto con il pulsante accanto alla partita IVA.
fn edit_form(ui: &mut egui::Ui, p: &mut Party) -> Option<crate::vies::Query> {
    let mut ask = None;
    egui::Grid::new("party_form").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
        let mut rows = widgets::Rows::new(ui);
        theme::field_name(ui, NAMES, "Tipo");
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("role").selected_text(p.role.label()).show_ui(ui, |ui| {
                for r in [PartyRole::Customer, PartyRole::Supplier, PartyRole::Both] {
                    ui.selectable_value(&mut p.role, r, r.label());
                }
            });
            ui.checkbox(&mut p.active, "Attivo");
        });
        rows.next(ui);
        theme::field_name(ui, NAMES_2, "Codice");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.code).hint_text("automatico"), 120.0);
        rows.next(ui);

        ui.label("Ragione sociale");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.name).hint_text("per le società"), FIELD - 8.0);
        rows.next(ui);
        ui.label("");
        ui.checkbox(&mut p.is_pa, "Pubblica Amministrazione");
        rows.next(ui);

        ui.label("Nome");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.first_name).hint_text("persona fisica"), 200.0);
        rows.next(ui);
        ui.label("Cognome");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.last_name), 200.0);
        rows.next(ui);

        ui.label("Partita IVA");
        theme::row(ui, theme::BUTTON, |ui| {
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.vat_country), 28.0);
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.vat_number), 150.0);
            ask = super::vies::button(ui, p);
        });
        rows.next(ui);
        ui.label("Codice fiscale");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.tax_code), 200.0);
        rows.next(ui);

        ui.label("Indirizzo");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.address), FIELD - 8.0);
        rows.next(ui);
        ui.label("N. civico");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.civic), 80.0);
        rows.next(ui);

        ui.label("CAP / Comune");
        ui.horizontal(|ui| {
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.zip), 56.0);
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.city), 248.0);
        });
        rows.next(ui);
        ui.label("Prov. / Nazione");
        ui.horizontal(|ui| {
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.province).char_limit(2), 36.0);
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.country).char_limit(2), 36.0);
        });
        rows.next(ui);

        ui.label("Email");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.email), 250.0);
        rows.next(ui);
        ui.label("Telefono / cell.");
        ui.horizontal(|ui| {
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.phone), 110.0);
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.mobile), 110.0);
        });
        rows.next(ui);

        ui.label("Codice destinatario");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.sdi_code).char_limit(7).hint_text("0000000"), 100.0);
        rows.next(ui);
        ui.label("PEC");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.pec), 230.0);
        rows.next(ui);

        ui.label("Codice EORI");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.eori), 160.0).on_hover_text("Codice doganale, per chi compra o vende fuori dall'Unione Europea");
        ui.end_row();
    });
    for i in checks(p) {
        ui.label(RichText::new(format!("{} {}", icon::WARNING, i)).color(RED));
    }
    ask
}

/// Condizioni proposte nei documenti: pagamento, IVA, listino, agente, ritenute, fido.
fn commercial(ui: &mut egui::Ui, cx: &mut Ctx, p: &mut Party) {
    let pays = cx.store.payment_methods().unwrap_or_default();
    let vats = cx.store.vat_codes().unwrap_or_default();
    let lists = cx.store.price_lists().unwrap_or_default();
    let customer = p.role.is_customer();
    group(ui, "Rapporti commerciali");
    egui::Grid::new("party_commercial").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
        let mut rows = widgets::Rows::new(ui);
        theme::field_name(ui, NAMES, "Pagamento abituale");
        widgets::payment_combo(ui, "party_pay", &mut p.default_payment_id, &pays, FIELD);
        rows.next(ui);
        theme::field_name(ui, NAMES_2, "IVA abituale");
        let text = p.default_vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| format!("{} {}", v.code, v.description)).unwrap_or_else(|| "-".into());
        egui::ComboBox::from_id_salt("party_vat").width(242.0).truncate().selected_text(text).show_ui(ui, |ui| {
            ui.selectable_value(&mut p.default_vat_id, None, "-");
            for v in &vats {
                ui.selectable_value(&mut p.default_vat_id, Some(v.id), format!("{} {}", v.code, v.description));
            }
        });
        rows.next(ui);

        ui.label("Listino prezzi");
        let text = p.price_list_id.and_then(|id| lists.iter().find(|l| l.id == id)).map(|l| l.name.clone()).unwrap_or_else(|| "prezzo base degli articoli".into());
        egui::ComboBox::from_id_salt("party_list").width(FIELD).truncate().selected_text(text).show_ui(ui, |ui| {
            ui.selectable_value(&mut p.price_list_id, None, "prezzo base degli articoli");
            for l in lists.iter().filter(|l| l.active) {
                ui.selectable_value(&mut p.price_list_id, Some(l.id), &l.name);
            }
        });
        rows.next(ui);
        ui.label("Sconto abituale");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.default_discount).hint_text("es. 10+5"), 80.0);
        rows.next(ui);

        if customer {
            let agents = cx.store.agents(false).unwrap_or_default();
            ui.label("Agente");
            let name = p.agent_id.and_then(|id| agents.iter().find(|a| a.id == id)).map(|a| a.name.clone()).unwrap_or_else(|| "nessuno".into());
            egui::ComboBox::from_id_salt("party_agent").width(FIELD).truncate().selected_text(name).show_ui(ui, |ui| {
                ui.selectable_value(&mut p.agent_id, None, "nessuno");
                for a in &agents {
                    ui.selectable_value(&mut p.agent_id, Some(a.id), &a.name);
                }
            });
            rows.next(ui);
            ui.label("Carta fedeltà");
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.loyalty_card).hint_text("numero della carta"), 160.0);
            rows.next(ui);

            ui.label("Ritenute nei documenti");
            let label = |c: &str| match c {
                "rt20" => "Ritenuta d'acconto 20%",
                "agente" => "Agente di commercio (23% sul 50% + Enasarco)",
                _ => "nessuna",
            };
            egui::ComboBox::from_id_salt("party_wh")
                .width(FIELD)
                .truncate()
                .selected_text(label(&p.withholding_profile))
                .show_ui(ui, |ui| {
                    for c in ["", "rt20", "agente"] {
                        ui.selectable_value(&mut p.withholding_profile, c.to_string(), label(c));
                    }
                })
                .response
                .on_hover_text("Ritenute proposte nelle nuove fatture e parcelle a questo cliente (sostituto d'imposta)");
            rows.next(ui);
            ui.label("Fido €");
            ui.horizontal(|ui| {
                let mut has = p.credit_limit.is_some();
                let mut v = p.credit_limit.unwrap_or_default();
                let text = if has { "" } else { "nessun limite" };
                if ui.checkbox(&mut has, text).on_hover_text("Esposizione massima: scadenze aperte meno note di credito").changed() {
                    p.credit_limit = if has { Some(v) } else { None };
                }
                if has && widgets::money_field(ui, "party_fido", &mut v, 100.0, 2) {
                    p.credit_limit = Some(v);
                }
            });
            rows.next(ui);

            ui.label("Blocco");
            ui.horizontal(|ui| {
                let col = if p.blocked { RED } else { theme::INK };
                ui.checkbox(&mut p.blocked, RichText::new("Cliente bloccato").color(col)).on_hover_text("Insolvente: i nuovi documenti di vendita chiedono conferma");
                if p.blocked {
                    widgets::sized(ui, egui::TextEdit::singleline(&mut p.block_reason).hint_text("motivo (es. insoluto RiBa)"), 180.0);
                }
            });
            ui.end_row();
        }
    });
    if customer && p.id != 0 && (p.credit_limit.is_some() || p.blocked) {
        let today = chrono::Local::now().date_naive();
        if let Ok(st) = cx.store.credit_status(p, today, None) {
            let mut t = format!("Da incassare € {} · scaduto € {}", widgets::eur(st.exposure), widgets::eur(st.overdue));
            if let Some(a) = st.available() {
                t.push_str(&format!(" · fido {} € {}", if a < Decimal::ZERO { "superato di" } else { "disponibile" }, widgets::eur(a.abs())));
            }
            let bad = st.blocked || st.available().map(|a| a < Decimal::ZERO).unwrap_or(false);
            ui.label(RichText::new(t).color(if bad { RED } else { GRAY }));
        }
    }
}

/// Coordinate bancarie e mandato per gli addebiti SEPA.
fn bank_data(ui: &mut egui::Ui, p: &mut Party) {
    group(ui, "Banca");
    egui::Grid::new("party_bank").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
        let mut rows = widgets::Rows::new(ui);
        theme::field_name(ui, NAMES, "IBAN");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.iban), FIELD - 8.0);
        rows.next(ui);
        theme::field_name(ui, NAMES_2, "ABI / CAB");
        ui.horizontal(|ui| {
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.bank_abi).char_limit(5), 60.0).on_hover_text("Solo se manca l'IBAN: servono per le Ri.Ba.");
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.bank_cab).char_limit(5), 60.0);
        });
        rows.next(ui);
        ui.label("Banca d'appoggio");
        widgets::sized(ui, egui::TextEdit::singleline(&mut p.bank_name).hint_text("es. Banca di Trento, filiale centro"), FIELD - 8.0);
        ui.end_row();
    });
    egui::CollapsingHeader::new("Addebito diretto SEPA (SDD)").default_open(!p.sdd_mandate_id.is_empty()).show(ui, |ui| {
        egui::Grid::new("party_sdd").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
            let mut rows = widgets::Rows::new(ui);
            ui.label("Riferimento mandato");
            widgets::sized(ui, egui::TextEdit::singleline(&mut p.sdd_mandate_id).char_limit(35), 200.0);
            rows.next(ui);
            ui.label("Firmato il");
            ui.horizontal(|ui| widgets::opt_date_field(ui, "sdd_date", &mut p.sdd_mandate_date));
            rows.next(ui);
            ui.label("Schema");
            ui.horizontal(|ui| {
                let mut b2b = p.sdd_scheme == "B2B";
                theme::choice(ui, &mut b2b, false, "Core (consumatori e imprese)");
                theme::choice(ui, &mut b2b, true, "B2B (solo imprese)");
                p.sdd_scheme = if b2b { "B2B".into() } else { "CORE".into() };
            });
            rows.next(ui);
            ui.label("");
            ui.checkbox(&mut p.sdd_first_done, "primo addebito già presentato").on_hover_text("Il programma lo spunta da solo dopo la prima distinta SDD");
            rows.next(ui);
        });
        ui.label(theme::muted("L'addebito usa l'IBAN dell'anagrafica. Il mandato firmato dal cliente va conservato: la banca può chiederlo."));
    });
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, role: PartyRole) {
    let title = if role == PartyRole::Supplier { "Fornitori" } else { "Clienti" };

    // finestra di modifica
    if let Some(p) = &mut st.editing {
        let mut open = true;
        let mut save = false;
        let mut close = false;
        let mut ask = None;
        crate::ui::theme::window(if p.id == 0 { "Nuovo soggetto" } else { "Modifica soggetto" })
            .open(&mut open)
            .default_width(820.0)
            .show(ui.ctx(), |ui| {
                egui::ScrollArea::vertical().max_height((ui.ctx().screen_rect().height() - 180.0).max(220.0)).show(ui, |ui| {
                    ask = edit_form(ui, p);
                    commercial(ui, cx, p);
                    bank_data(ui, p);
                    group(ui, "Note");
                    ui.add(egui::TextEdit::multiline(&mut p.notes).desired_rows(3).desired_width(f32::INFINITY));
                    ui.add_space(6.0);
                    extra_sections(ui, cx, p, &mut st.attachments);
                    conditions(ui, cx, p, &mut st.new_rule);
                });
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
        if let Some(q) = ask {
            st.vies = Some(super::vies::Check::start(p.id, q, &cx.store.company().unwrap_or_default()));
        }
        if save {
            if let Some(saved) = cx.msgs.check(cx.store.save_party(p), "Soggetto salvato") {
                if st.panel.as_ref().is_some_and(|x| x.id == p.id) {
                    st.panel = None;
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

    // il controllo riguarda la scheda completa se è aperta, altrimenti quella a destra
    if let Some(v) = &mut st.vies {
        let (open, changed) = match (&mut st.editing, &mut st.panel) {
            (Some(p), _) => (v.show(ui.ctx(), p).0, false),
            (None, Some(p)) => v.show(ui.ctx(), p),
            _ => (false, false),
        };
        st.panel_dirty |= changed;
        if !open {
            st.vies = None;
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
        let name = cx.store.party(id).ok().flatten().map(|p| p.display_name()).unwrap_or_default();
        match widgets::confirm(ui.ctx(), "Elimina", &format!("Eliminare «{}»?\n\n{}", name, super::history::trash_note())) {
            Some(true) => {
                if cx.msgs.check(cx.store.delete_party(id), "Eliminato: è nel cestino").is_some() {
                    // anche le modifiche in sospeso della sua scheda non servono più
                    st.panel = None;
                    st.panel_dirty = false;
                    st.selected = None;
                }
                st.confirm_delete = None;
            }
            Some(false) => st.confirm_delete = None,
            None => {}
        }
    }

    let key = (role, super::settled(ui.ctx(), ("parties_search", role == PartyRole::Supplier), &st.search), st.show_inactive);
    let list_rc = st.data.get(cx.store.generation(), &key, || cx.store.parties(&PartyFilter { role: Some(role), search: key.1.clone(), include_inactive: key.2 }).unwrap_or_default());
    let list: &Vec<Party> = &list_rc;
    // elenco con colonne, ordinamento, gruppi ed esportazione
    let pays = cx.store.payment_methods().unwrap_or_default();
    let lists = cx.store.price_lists().unwrap_or_default();
    let vats = cx.store.vat_codes().unwrap_or_default();
    if let Some(id) = st.selected {
        if !st.grid.selected.contains(&id) {
            st.grid.select_only(id);
        }
    }
    let pays_c = pays.clone();
    let lists_c = lists.clone();
    let cols: Vec<Col<Party>> = vec![
        Col::text("code", "Codice", 80.0, |p: &Party| p.code.clone()),
        Col::text("name", "Denominazione", 260.0, |p: &Party| p.display_name()),
        Col::text("vat", "P.IVA", 120.0, |p: &Party| p.vat_number.clone()),
        Col::text("cf", "Cod. fiscale", 150.0, |p: &Party| p.tax_code.clone()),
        Col::text("address", "Indirizzo", 200.0, |p: &Party| p.full_address()).hidden(),
        Col::text("zip", "CAP", 60.0, |p: &Party| p.zip.clone()).hidden(),
        Col::text("city", "Comune", 150.0, |p: &Party| p.city.clone()).group(),
        Col::text("prov", "Prov.", 55.0, |p: &Party| p.province.clone()).group(),
        Col::text("country", "Nazione", 70.0, |p: &Party| p.country.clone()).hidden().group(),
        Col::text("sdi", "SdI", 90.0, |p: &Party| p.sdi_code.clone()),
        Col::text("email", "Email", 210.0, |p: &Party| p.email.clone()),
        Col::text("pec", "PEC", 210.0, |p: &Party| p.pec.clone()).hidden(),
        Col::text("phone", "Telefono", 120.0, |p: &Party| p.phone.clone()).hidden(),
        Col::text("mobile", "Cellulare", 120.0, |p: &Party| p.mobile.clone()).hidden(),
        Col::text("pay", "Pagamento", 180.0, move |p: &Party| p.default_payment_id.and_then(|id| pays_c.iter().find(|x| x.id == id)).map(|x| x.name.clone()).unwrap_or_default()).hidden().group(),
        Col::text("list", "Listino", 140.0, move |p: &Party| p.price_list_id.and_then(|id| lists_c.iter().find(|x| x.id == id)).map(|x| x.name.clone()).unwrap_or_default()).hidden().group(),
        Col::text("discount", "Sconto", 70.0, |p: &Party| p.default_discount.clone()).hidden(),
        Col::text("iban", "IBAN", 230.0, |p: &Party| p.iban.clone()).hidden(),
        Col::new("pa", "PA", 45.0, |p: &Party| Val::Bool(p.is_pa)).hidden().group(),
        Col::new("active", "Attivo", 60.0, |p: &Party| Val::Bool(p.active)).hidden().group(),
        Col::text("bank", "Banca", 160.0, |p: &Party| p.bank_name.clone()).hidden().group(),
        Col::text("notes", "Note", 200.0, |p: &Party| p.notes.clone()).hidden(),
    ];
    theme::title_row(ui, &[], title, Some(theme::subline(&[(&widgets::count(list.len(), "voce", "voci"), false)])), |ui| {
        st.grid.toolbar(ui, cx.store, cx.msgs, &cols, list, title);
        widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text(format!("{}  Nome, P.IVA, città, telefono", icon::MAGNIFYING_GLASS)), 230.0).on_hover_text("Anche più parole insieme, in qualunque ordine. Se non trova niente cerca anche in indirizzo, PEC, referenti e note");
        ui.checkbox(&mut st.show_inactive, "non attivi");
        if theme::primary(ui, icon::PLUS, if role == PartyRole::Supplier { "Nuovo fornitore" } else { "Nuovo cliente" }).clicked() && st.leave(cx) {
            st.grid.selected.clear();
            st.selected = None;
            st.panel = Some(Party { role, ..Default::default() });
            st.panel_dirty = true;
            st.panel_tab = 0;
        }
        theme::menu_with(ui, theme::button_widget(icon::DOTS_THREE, "Altro"), |ui| {
            // "tutti" sono quelli che si vedono: un filtro attivo restringe anche l'invio
            let by_id: std::collections::HashMap<i64, &Party> = list.iter().map(|p| (p.id, p)).collect();
            let shown: Vec<&Party> = st.grid.visible_keys().iter().filter_map(|id| by_id.get(id).copied()).collect();
            let with_mail: Vec<&Party> = shown.iter().copied().filter(|p| !p.email.trim().is_empty() || !p.pec.trim().is_empty()).collect();
            let addr: Vec<&Party> = if st.grid.selected.is_empty() { shown.iter().copied().filter(|p| !p.city.trim().is_empty()).collect() } else { shown.iter().copied().filter(|p| st.grid.selected.contains(&p.id)).collect() };
            if ui.button(format!("{}  Etichette indirizzi ({})", icon::TAG, addr.len())).clicked() {
                ui.close_menu();
                cx.nav.push(Nav::Labels(addr.iter().map(|p| crate::printing::address_item(p)).collect()));
            }
            let tpl = crate::mailer::templates(cx.store).communication;
            if !st.grid.selected.is_empty() {
                let sel: Vec<&Party> = list.iter().filter(|p| st.grid.selected.contains(&p.id)).collect();
                if ui.button(format!("{}  {}", icon::ENVELOPE_SIMPLE, if sel.len() == 1 { "Comunicazione al selezionato...".to_string() } else { format!("Comunicazione ai {} selezionati...", sel.len()) })).clicked() {
                    ui.close_menu();
                    cx.nav.push(Nav::Mail(sel.iter().map(|p| crate::mailer::for_communication(cx.store, p, &tpl.subject, &tpl.body)).collect()));
                }
            }
            if ui.add_enabled(!with_mail.is_empty(), egui::Button::new(format!("{}  Comunicazione a tutti ({})...", icon::ENVELOPE_SIMPLE, with_mail.len()))).clicked() {
                ui.close_menu();
                cx.nav.push(Nav::Mail(with_mail.iter().map(|p| crate::mailer::for_communication(cx.store, p, &tpl.subject, &tpl.body)).collect()));
            }
            if st.grid.selected.len() > 1 && ui.button(format!("{}  Modifica i {} selezionati...", icon::PENCIL_SIMPLE_LINE, st.grid.selected.len())).clicked() {
                ui.close_menu();
                if st.leave(cx) {
                    st.bulk = Some(Bulk { active: (false, true), ..Default::default() });
                }
            }
        });
    });
    let side = egui::SidePanel::right(if role == PartyRole::Supplier { "party_panel_s" } else { "party_panel_c" }).resizable(false).exact_width(390.0);
    theme::panel(ui, side, egui::Frame::new().fill(theme::SURFACE).inner_margin(8), |ui| {
        // con una finestra di modifica aperta si scrive lì
        let free = st.editing.is_none() && st.bulk.is_none();
        theme::contained(ui, |ui| ui.add_enabled_ui(free, |ui| side_panel(ui, cx, st, role)))
    });
    if let Some(r) = &mut st.related {
        if !related_window(ui.ctx(), cx, r) {
            st.related = None;
        }
    }
    theme::panel(ui, egui::CentralPanel::default(), egui::Frame::new().fill(theme::SURFACE), |ui| {
        let avail = ui.available_height();
        st.grid.version = st.data.version;
        st.grid.empty = match (key.1.trim().is_empty(), role) {
            (false, _) => "Nessun risultato: prova con meno parole, o cerca anche fra i non attivi",
            (true, PartyRole::Supplier) => "Ancora nessun fornitore: si aggiunge con «Nuovo fornitore», o registrando la sua prima fattura ricevuta",
            (true, _) => "Ancora nessun cliente: si aggiunge con «Nuovo cliente», o mentre si scrive il suo primo documento",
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
    if let Some(b) = &mut st.bulk {
        let ids: Vec<i64> = st.grid.selected.iter().copied().collect();
        crate::ui::theme::window(format!("Modifica {}", widgets::count(ids.len(), "soggetto", "soggetti"))).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
            ui.label(RichText::new("Spuntare i dati da cambiare: gli altri restano come sono.").color(GRAY));
            ui.add_space(4.0);
            egui::Grid::new("bulk_party").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.checkbox(&mut b.payment.0, "Pagamento abituale");
                widgets::payment_combo(ui, "bulk_pay", &mut b.payment.1, &pays, 240.0);
                ui.end_row();
                ui.checkbox(&mut b.vat.0, "IVA abituale");
                let text = b.vat.1.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| format!("{} {}", v.code, v.description)).unwrap_or_else(|| "-".into());
                egui::ComboBox::from_id_salt("bulk_vat").width(240.0).selected_text(text).show_ui(ui, |ui| {
                    ui.selectable_value(&mut b.vat.1, None, "-");
                    for v in &vats {
                        ui.selectable_value(&mut b.vat.1, Some(v.id), format!("{} {}", v.code, v.description));
                    }
                });
                ui.end_row();
                ui.checkbox(&mut b.price_list.0, "Listino");
                let text = b.price_list.1.and_then(|id| lists.iter().find(|l| l.id == id)).map(|l| l.name.clone()).unwrap_or_else(|| "nessuno".into());
                egui::ComboBox::from_id_salt("bulk_list").width(240.0).selected_text(text).show_ui(ui, |ui| {
                    ui.selectable_value(&mut b.price_list.1, None, "nessuno");
                    for l in &lists {
                        ui.selectable_value(&mut b.price_list.1, Some(l.id), &l.name);
                    }
                });
                ui.end_row();
                ui.checkbox(&mut b.discount.0, "Sconto abituale");
                widgets::sized(ui, egui::TextEdit::singleline(&mut b.discount.1).hint_text("es. 10+5"), 100.0);
                ui.end_row();
                ui.checkbox(&mut b.active.0, "Stato");
                ui.horizontal(|ui| {
                    theme::choice(ui, &mut b.active.1, true, "attivi");
                    theme::choice(ui, &mut b.active.1, false, "non attivi");
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let any = b.payment.0 || b.vat.0 || b.price_list.0 || b.discount.0 || b.active.0;
                if super::theme::primary_enabled(ui, any, super::theme::icon::CHECK, &format!("Applica a {}", widgets::count(ids.len(), "soggetto", "soggetti"))).clicked() {
                    let (pay, vat, pl, disc, act) = (b.payment, b.vat, b.price_list, b.discount.clone(), b.active);
                    let r = cx.store.update_parties(&ids, |p| {
                        if pay.0 {
                            p.default_payment_id = pay.1;
                        }
                        if vat.0 {
                            p.default_vat_id = vat.1;
                        }
                        if pl.0 {
                            p.price_list_id = pl.1;
                        }
                        if disc.0 {
                            p.default_discount = disc.1.trim().to_string();
                        }
                        if act.0 {
                            p.active = act.1;
                        }
                    });
                    if let Some(n) = cx.msgs.check(r, "") {
                        cx.msgs.ok(widgets::count(n, "soggetto aggiornato", "soggetti aggiornati"));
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
        st.bulk = None;
    }
}

/// Riga etichetta + campo della scheda laterale.
fn lab(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).size(12.5));
}

/// Titolo di un gruppo di campi: può essere più lungo della colonna delle etichette senza
/// allargarla (altrimenti i campi finirebbero oltre il bordo della scheda).
fn head(ui: &mut egui::Ui, t: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
    ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, t, egui::FontId::new(12.5, theme::bold_family()), theme::INK);
}

fn field(ui: &mut egui::Ui, v: &mut String, changed: &mut bool) {
    if widgets::sized(ui, egui::TextEdit::singleline(v), 246.0).changed() {
        *changed = true;
    }
}

/// Scheda a destra dell'elenco: si modifica direttamente e si salva da sola
/// quando si passa a un altro soggetto.
fn side_panel(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, role: PartyRole) {
    let gen = cx.store.generation();
    // una scheda nuova ancora vuota lascia il posto al soggetto scelto; con dei dati resta
    if st.selected.is_some() && st.panel.as_ref().is_some_and(|p| p.id == 0) && !st.leave(cx) {
        st.selected = None;
        st.grid.selected.clear();
    }
    let current = st.panel.as_ref().map(|p| p.id);
    let new_unsaved = current == Some(0);
    if !new_unsaved && (current != st.selected || (st.panel_gen != gen && !st.panel_dirty)) {
        if st.leave(cx) {
            st.panel = st.selected.and_then(|id| cx.store.party(id).ok().flatten());
        } else if let Some(id) = current {
            // non si può salvare: si resta sulla scheda, con i dati da correggere
            st.selected = Some(id);
            st.grid.select_only(id);
        }
    }
    let wanted = st.selected;
    st.panel_gen = gen;
    // note fissate: si mostrano quando si sceglie un soggetto, non a ogni ricaricamento
    if !new_unsaved && wanted != st.pin_seen {
        st.pin_seen = wanted;
        if let Some(p) = &st.panel {
            cx.msgs.pin("party", p.id, p.display_name());
        }
    }
    let Some(mut p) = st.panel.take() else {
        ui.centered_and_justified(|ui| {
            ui.label(theme::muted(if role == PartyRole::Supplier { "Seleziona un fornitore dall'elenco" } else { "Seleziona un cliente dall'elenco" }));
        });
        return;
    };
    let mut changed = false;
    let mut save = false;
    let mut cancel = false;
    let mut remove = false;
    let mut full = false;
    let mut new_doc = None;
    theme::panel(ui, egui::TopBottomPanel::bottom("party_actions"), egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 0, top: 6, bottom: 0 }), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if p.id != 0 {
                let n = cx.store.attachments("party", p.id).map(|a| a.len()).unwrap_or(0);
                if theme::button(ui, icon::PAPERCLIP, &if n > 0 { format!("Allegati ({})", n) } else { "Allegati...".to_string() }).clicked() {
                    st.attachments = Some(super::linetools::Attachments::new("party", p.id, p.display_name()));
                }
                if super::pinned::button(ui, cx.store, "party", p.id) {
                    st.pin_notes = Some(super::pinned::NotesDialog::new("party", p.id, p.display_name()));
                }
                theme::menu_with(ui, theme::button_widget(icon::PLUS, "Nuovo Doc."), |ui| {
                    let kinds: &[DocKind] = if role == PartyRole::Supplier {
                        &[DocKind::SupplierQuote, DocKind::SupplierOrder, DocKind::GoodsReceipt, DocKind::PurchaseInvoice]
                    } else {
                        &[DocKind::Quote, DocKind::CustomerOrder, DocKind::DeliveryNote, DocKind::Invoice, DocKind::AccompanyingInvoice, DocKind::CreditNote, DocKind::Proforma]
                    };
                    for k in kinds {
                        if ui.button(k.label()).clicked() {
                            ui.close_menu();
                            new_doc = Some(*k);
                        }
                    }
                });
                let mut open = |tab: u8| {
                    st.related = Some(Related::new(&p, tab));
                };
                if theme::button(ui, icon::FILES, "Documenti").clicked() {
                    open(0);
                }
                if theme::button(ui, icon::CURRENCY_CIRCLE_DOLLAR, "Pagamenti").clicked() {
                    open(1);
                }
                if theme::button(ui, icon::SCROLL, "Estratto conto").on_hover_text("Movimenti e saldo del periodo, da stampare o inviare per email").clicked() {
                    open(2);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if st.panel_dirty && theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() {
                save = true;
            }
            if st.panel_dirty && theme::button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Annulla").on_hover_text("Rinuncia alle modifiche di questa scheda").clicked() {
                cancel = true;
            }
            if p.id != 0 {
                full = theme::button(ui, icon::PENCIL_SIMPLE, "Scheda completa...").on_hover_text("Referenti, dichiarazioni d'intento, mandato SDD, prezzi particolari").clicked();
                if theme::ghost_colored(ui, true, icon::TRASH, "Elimina", theme::NEGATIVE).clicked() {
                    remove = true;
                }
            }
        });
    });
    ui.horizontal_wrapped(|ui| {
        for (i, t) in ["Anagrafica", "Rapporti commerciali", "Varie"].iter().enumerate() {
            ui.selectable_value(&mut st.panel_tab, i as u8, *t);
        }
    });
    ui.add_space(2.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width() - 8.0);
        let w = 270.0_f32;
        match st.panel_tab {
            0 => {
                egui::Grid::new("pp_ana").num_columns(2).spacing([6.0, 4.0]).min_col_width(80.0).max_col_width(w.max(100.0)).show(ui, |ui| {
                    lab(ui, "Codice");
                    ui.horizontal(|ui| {
                        if widgets::sized(ui, egui::TextEdit::singleline(&mut p.code).hint_text("automatico"), 90.0).changed() {
                            changed = true;
                        }
                        let mut c = p.role.is_customer();
                        let mut f = p.role.is_supplier();
                        let a = ui.checkbox(&mut c, "Cliente").changed();
                        let b = ui.checkbox(&mut f, "Fornitore").changed();
                        if a || b {
                            p.role = match (c, f) {
                                (true, true) => PartyRole::Both,
                                (false, true) => PartyRole::Supplier,
                                _ => PartyRole::Customer,
                            };
                            changed = true;
                        }
                    });
                    ui.end_row();
                    lab(ui, "Cod. fiscale");
                    field(ui, &mut p.tax_code, &mut changed);
                    ui.end_row();
                    lab(ui, "Part. Iva");
                    // stessa disposizione con e senza pulsante: compare mentre si scrive il numero
                    let european = crate::vies::Query::new(&p).is_ok();
                    theme::row(ui, if european { theme::BUTTON } else { 24.0 }, |ui| {
                        let w = if european { 168.0 } else { 246.0 };
                        changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.vat_number), w).changed();
                        if let Some(q) = super::vies::button(ui, &p) {
                            st.vies = Some(super::vies::Check::start(p.id, q, &cx.store.company().unwrap_or_default()));
                        }
                    });
                    ui.end_row();
                    head(ui, "Sede operativa");
                    ui.label("");
                    ui.end_row();
                    lab(ui, "Denominaz.");
                    field(ui, &mut p.name, &mut changed);
                    ui.end_row();
                    lab(ui, "Nome");
                    field(ui, &mut p.first_name, &mut changed);
                    ui.end_row();
                    lab(ui, "Cognome");
                    field(ui, &mut p.last_name, &mut changed);
                    ui.end_row();
                    lab(ui, "Indirizzo");
                    ui.horizontal(|ui| {
                        if widgets::sized(ui, egui::TextEdit::singleline(&mut p.address), 184.0).changed() {
                            changed = true;
                        }
                        if widgets::sized(ui, egui::TextEdit::singleline(&mut p.civic).hint_text("n."), 46.0).changed() {
                            changed = true;
                        }
                    });
                    ui.end_row();
                    lab(ui, "CAP / Città");
                    ui.horizontal(|ui| {
                        changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.zip), 50.0).changed();
                        changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.city), 138.0).changed();
                        changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.province).char_limit(2), 30.0).changed();
                    });
                    ui.end_row();
                    lab(ui, "Nazione");
                    ui.horizontal(|ui| {
                        changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.country).char_limit(2), 40.0).changed();
                        changed |= ui.checkbox(&mut p.is_pa, "Pubblica Amministrazione").changed();
                    });
                    ui.end_row();
                    head(ui, "Fattura elettronica");
                    ui.label("");
                    ui.end_row();
                    lab(ui, "Recapito");
                    ui.horizontal(|ui| {
                        changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.sdi_code).char_limit(7).hint_text("Cod. destinatario"), 130.0).changed();
                    });
                    ui.end_row();
                    lab(ui, "Pec");
                    field(ui, &mut p.pec, &mut changed);
                    ui.end_row();
                    head(ui, "Contatti");
                    ui.label("");
                    ui.end_row();
                    lab(ui, "Referente");
                    let mut r = p.contacts.first().map(|c| c.name.clone()).unwrap_or_default();
                    if widgets::sized(ui, egui::TextEdit::singleline(&mut r), 246.0).changed() {
                        if p.contacts.is_empty() {
                            p.contacts.push(Default::default());
                        }
                        p.contacts[0].name = r;
                        changed = true;
                    }
                    ui.end_row();
                    lab(ui, "Telefono");
                    field(ui, &mut p.phone, &mut changed);
                    ui.end_row();
                    lab(ui, "Cell.");
                    field(ui, &mut p.mobile, &mut changed);
                    ui.end_row();
                    lab(ui, "e-mail");
                    field(ui, &mut p.email, &mut changed);
                    ui.end_row();
                });
                ui.add_space(4.0);
                lab(ui, "Note");
                changed |= ui.add(egui::TextEdit::multiline(&mut p.notes).desired_rows(4).desired_width(336.0)).changed();
            }
            1 => {
                let pays = cx.store.payment_methods().unwrap_or_default();
                let vats = cx.store.vat_codes().unwrap_or_default();
                let lists = cx.store.price_lists().unwrap_or_default();
                let agents = cx.store.agents(false).unwrap_or_default();
                egui::Grid::new("pp_com").num_columns(2).spacing([6.0, 4.0]).min_col_width(80.0).show(ui, |ui| {
                    lab(ui, "Pagamento");
                    changed |= widgets::payment_combo(ui, "pp_pay", &mut p.default_payment_id, &pays, 230.0);
                    ui.end_row();
                    lab(ui, "IVA");
                    let before = p.default_vat_id;
                    let text = p.default_vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| format!("{} {}", v.code, v.description)).unwrap_or_else(|| "-".into());
                    egui::ComboBox::from_id_salt("pp_vat").width(230.0).selected_text(text).show_ui(ui, |ui| {
                        ui.selectable_value(&mut p.default_vat_id, None, "-");
                        for v in &vats {
                            ui.selectable_value(&mut p.default_vat_id, Some(v.id), format!("{} {}", v.code, v.description));
                        }
                    });
                    changed |= before != p.default_vat_id;
                    ui.end_row();
                    lab(ui, "Listino");
                    let before = p.price_list_id;
                    let text = p.price_list_id.and_then(|id| lists.iter().find(|l| l.id == id)).map(|l| l.name.clone()).unwrap_or_else(|| "prezzo base".into());
                    egui::ComboBox::from_id_salt("pp_list").width(230.0).selected_text(text).show_ui(ui, |ui| {
                        ui.selectable_value(&mut p.price_list_id, None, "prezzo base");
                        for l in lists.iter().filter(|l| l.active) {
                            ui.selectable_value(&mut p.price_list_id, Some(l.id), &l.name);
                        }
                    });
                    changed |= before != p.price_list_id;
                    ui.end_row();
                    if p.role.is_customer() {
                        lab(ui, "Agente");
                        let before = p.agent_id;
                        let name = p.agent_id.and_then(|id| agents.iter().find(|a| a.id == id)).map(|a| a.name.clone()).unwrap_or_else(|| "nessuno".into());
                        egui::ComboBox::from_id_salt("pp_agent").width(230.0).selected_text(name).show_ui(ui, |ui| {
                            ui.selectable_value(&mut p.agent_id, None, "nessuno");
                            for a in &agents {
                                ui.selectable_value(&mut p.agent_id, Some(a.id), &a.name);
                            }
                        });
                        changed |= before != p.agent_id;
                        ui.end_row();
                    }
                    lab(ui, "Sconto");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.default_discount).hint_text("es. 10+5"), 90.0).changed();
                    ui.end_row();
                    lab(ui, "Banca");
                    field(ui, &mut p.bank_name, &mut changed);
                    ui.end_row();
                    lab(ui, "IBAN");
                    field(ui, &mut p.iban, &mut changed);
                    ui.end_row();
                    lab(ui, "ABI / CAB");
                    ui.horizontal(|ui| {
                        changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.bank_abi).char_limit(5), 60.0).changed();
                        changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut p.bank_cab).char_limit(5), 60.0).changed();
                    });
                    ui.end_row();
                });
            }
            _ => {
                egui::Grid::new("pp_var").num_columns(2).spacing([6.0, 4.0]).min_col_width(80.0).show(ui, |ui| {
                    lab(ui, "Stato");
                    changed |= ui.checkbox(&mut p.active, "Attivo").changed();
                    ui.end_row();
                    lab(ui, "Cod. EORI");
                    field(ui, &mut p.eori, &mut changed);
                    ui.end_row();
                    if p.role.is_customer() {
                        lab(ui, "Carta fedeltà");
                        field(ui, &mut p.loyalty_card, &mut changed);
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                ui.label(theme::muted(format!("{} referenti, {} dichiarazioni d'intento: da \"Scheda completa\".", p.contacts.len(), p.intents.len())));
            }
        }
        for i in checks(&p) {
            ui.label(RichText::new(format!("{} {}", icon::WARNING, i)).size(12.0).color(RED));
        }
    });
    if changed {
        st.panel_dirty = true;
    }
    if remove {
        st.confirm_delete = Some(p.id);
    }
    if cancel {
        // la scheda si rilegge dall'archivio (quella nuova si chiude)
        st.panel_dirty = false;
        return;
    }
    let id = p.id;
    st.panel = Some(p);
    if save {
        st.save_panel(cx);
    } else if full {
        st.open_full(cx, id);
    } else if let Some(k) = new_doc {
        // il documento prende i dati della scheda, anche quelli appena scritti
        if st.save_panel(cx) {
            cx.nav.push(Nav::NewDocumentFor(k, id));
        }
    }
}

/// Documenti e pagamenti collegati al soggetto.
fn related_window(ctx: &egui::Context, cx: &mut Ctx, r: &mut Related) -> bool {
    use openfatt_store::{DocFilter, DocSummary, DueRow};
    let mut open = true;
    let gen = cx.store.generation();
    let id = r.party.id;
    let screen = ctx.screen_rect();
    let size = [(screen.width() * 0.8).max((screen.width() - 60.0).min(880.0)).min(1150.0), (screen.height() * 0.76).min(720.0)];
    crate::ui::theme::window(format!("{} - documenti e pagamenti", r.party.display_name())).open(&mut open).fixed_size(size).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        let top = ui.cursor().top();
        ui.horizontal(|ui| {
            ui.selectable_value(&mut r.tab, 0, "Documenti");
            ui.selectable_value(&mut r.tab, 1, "Pagamenti");
            ui.selectable_value(&mut r.tab, 2, "Estratto conto");
        });
        if r.tab == 2 {
            let height = size[1] - (ui.cursor().top() - top);
            super::statement::show(ui, cx, &r.party, &mut r.statement, height);
        } else if r.tab == 0 {
            let all_rc = r.docs.get(gen, &id, || cx.store.documents(&DocFilter { party_id: Some(id), ..Default::default() }).unwrap_or_default());
            let mut kinds: Vec<DocKind> = Vec::new();
            for d in all_rc.iter() {
                if !kinds.contains(&d.kind) {
                    kinds.push(d.kind);
                }
            }
            let list: Vec<&DocSummary> = all_rc.iter().filter(|d| r.kind.is_none_or(|k| k == d.kind)).collect();
            let cols: Vec<Col<&DocSummary>> = vec![
                Col::new("date", "Data", 90.0, |d: &&DocSummary| Val::Date(Some(d.date))),
                Col::text("kind", "Tipo", 190.0, |d: &&DocSummary| d.kind.label().to_string()).group(),
                Col::text("num", "N.", 70.0, |d: &&DocSummary| d.number_label.clone()),
                Col::text("status", "Stato", 80.0, |d: &&DocSummary| d.status.label().to_string()).group(),
                Col::money("total", "Tot. documento", 120.0, |d: &&DocSummary| d.total).total(),
                Col::money("open", "Da saldare", 110.0, |d: &&DocSummary| d.open_amount).total(),
            ];
            super::theme::split_row(ui, "parties:810", |ui| {
                egui::ComboBox::from_id_salt("rel_kind").width(220.0).selected_text(r.kind.map(|k| k.plural()).unwrap_or("Tutti i documenti")).show_ui(ui, |ui| {
                    ui.selectable_value(&mut r.kind, None, "Tutti i documenti");
                    for k in &kinds {
                        ui.selectable_value(&mut r.kind, Some(*k), k.plural());
                    }
                });
                ui.label(theme::muted(format!("{} · doppio clic per aprire", widgets::count(list.len(), "documento", "documenti"))));
                }, |ui| {
                    r.grid.toolbar(ui, cx.store, cx.msgs, &cols, &list, "Documenti");
                });
            let h = ui.available_height();
            r.grid.version = r.docs.version.wrapping_mul(31).wrapping_add(r.kind.map(|k| k as u64 + 1).unwrap_or(0));
            let ev = r.grid.show(ui, cx.store, &cols, &list, |d| d.id, h, false, 24.0);
            if let Some(doc) = ev.opened {
                cx.nav.push(Nav::OpenDocument(doc));
            }
        } else {
            let list_rc = r.dues.get(gen, &id, || cx.store.due_list_with_drafts(false, None).unwrap_or_default().into_iter().filter(|d| d.party_id == Some(id)).collect());
            let list: Vec<&DueRow> = list_rc.iter().collect();
            let today = chrono::Local::now().date_naive();
            // le note di credito aperte riducono il saldo
            let overdue: rust_decimal::Decimal = list.iter().filter(|d| d.date < today && !d.is_credit()).map(|d| d.residual_eur()).sum();
            let open: rust_decimal::Decimal = list.iter().map(|d| d.signed_residual()).sum();
            let pay = std::cell::Cell::new(None);
            let pay_ref = &pay;
            let cols: Vec<Col<&DueRow>> = vec![
                Col::new("date", "Scadenza", 90.0, |d: &&DueRow| Val::Date(Some(d.date))),
                Col::text("doc", "Documento", 300.0, |d: &&DueRow| d.doc_label.clone()),
                Col::text("mp", "Modalità", 170.0, |d: &&DueRow| codes::describe(codes::MODALITA_PAGAMENTO, &d.mp_code).to_string()),
                Col::money("amount", "Importo", 110.0, |d: &&DueRow| d.signed_amount()).total(),
                Col::money("paid", "Pagato", 110.0, |d: &&DueRow| d.signed_paid()).total(),
                Col::money("res", "Da saldare", 110.0, |d: &&DueRow| d.signed_residual()).total(),
                Col::text("act", "", 110.0, |_: &&DueRow| String::new()).render(move |ui: &mut egui::Ui, d: &&DueRow| {
                    if d.residual() > rust_decimal::Decimal::ZERO && !d.draft && ui.small_button(if d.is_credit() { format!("{} Compensa", icon::ARROWS_LEFT_RIGHT) } else { format!("{} {}", icon::HAND_COINS, if d.receivable { "Incassa" } else { "Paga" }) }).on_hover_text(if d.is_credit() { "Apre la nota di credito per compensarla con le fatture" } else { "Apre il documento sulla sezione Pagamento: saldo o acconto" }).clicked() {
                        pay_ref.set(Some(d.document_id));
                    }
                }),
            ];
            ui.label(theme::muted(format!("Da saldare € {}   ·   di cui scaduto € {}", eur(open), eur(overdue))));
            let h = ui.available_height();
            r.due_grid.version = r.dues.version;
            let by_doc: Vec<i64> = list.iter().map(|d| d.document_id).collect();
            let ev = r.due_grid.show(ui, cx.store, &cols, &list, |d| d.id, h, false, 24.0);
            let _ = by_doc;
            if let Some(doc) = pay.get() {
                cx.nav.push(Nav::DocumentPayment(doc, true));
            }
            if let Some(due) = ev.opened {
                if let Some(d) = list.iter().find(|d| d.id == due) {
                    cx.nav.push(Nav::OpenDocument(d.document_id));
                }
            }
        }
    });
    open
}

/// Ruoli tipici dei referenti.
const CONTACT_ROLES: [&str; 9] = ["Titolare", "Amministrazione", "Pagamenti", "Acquisti", "Commerciale", "Logistica", "Magazzino", "Tecnico", "Qualità"];

/// Referenti, dichiarazioni d'intento e allegati del soggetto.
fn extra_sections(ui: &mut egui::Ui, cx: &mut Ctx, p: &mut Party, attachments: &mut Option<super::linetools::Attachments>) {
    egui::CollapsingHeader::new(format!("Referenti ({})", p.contacts.len())).default_open(!p.contacts.is_empty()).show(ui, |ui| {
        let mut remove = None;
        egui::Grid::new("contacts").num_columns(6).spacing([8.0, 4.0]).show(ui, |ui| {
            if !p.contacts.is_empty() {
                widgets::heads(ui, &["Nome", "Ruolo", "Telefono", "Email", "Documenti", ""]);
            }
            for (i, c) in p.contacts.iter_mut().enumerate() {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.name), 150.0);
                ui.horizontal(|ui| {
                    widgets::sized(ui, egui::TextEdit::singleline(&mut c.role).hint_text("amministrazione"), 110.0);
                    theme::menu(ui, super::theme::icon::CARET_DOWN, |ui| {
                        for r in CONTACT_ROLES {
                            if ui.button(r).clicked() {
                                c.role = r.to_string();
                                ui.close_menu();
                            }
                        }
                    });
                });
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.phone), 110.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.email), 190.0);
                ui.checkbox(&mut c.gets_documents, "").on_hover_text("Riceve in copia i documenti inviati per email");
                if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            p.contacts.remove(i);
        }
        if theme::button(ui, icon::PLUS, "Referente").clicked() {
            p.contacts.push(Default::default());
        }
    });
    egui::CollapsingHeader::new(format!("Sedi e destinazioni ({})", p.sites.len())).default_open(false).show(ui, |ui| {
        ui.label(RichText::new("Sede legale, operativa, amministrativa e destinazioni della merce. La destinazione proposta compare da sola nei nuovi DDT; le altre si scelgono nella scheda Indirizzi del documento.").small().color(GRAY));
        let mut remove = None;
        egui::ScrollArea::horizontal().id_salt("sites_area").auto_shrink([false, true]).show(ui, |ui| egui::Grid::new("sites").num_columns(9).spacing([6.0, 4.0]).show(ui, |ui| {
            if !p.sites.is_empty() {
                widgets::heads(ui, &["Tipo", "Nome", "Indirizzo", "N.", "CAP", "Comune", "Prov.", "Proposta", ""]);
            }
            let mut make_default = None;
            for (i, s) in p.sites.iter_mut().enumerate() {
                egui::ComboBox::from_id_salt(("site_kind", i)).width(150.0).selected_text(s.kind.label()).show_ui(ui, |ui| {
                    for k in SiteKind::ALL {
                        ui.selectable_value(&mut s.kind, k, k.label());
                    }
                });
                widgets::sized(ui, egui::TextEdit::singleline(&mut s.name).hint_text("es. Magazzino"), 140.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut s.address), 170.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut s.civic), 40.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut s.zip), 50.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut s.city), 120.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut s.province), 32.0);
                if ui.checkbox(&mut s.default_destination, "").on_hover_text("Destinazione proposta nei nuovi documenti con trasporto").changed() && s.default_destination {
                    make_default = Some(i);
                }
                if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
            if let Some(i) = make_default {
                for (j, s) in p.sites.iter_mut().enumerate() {
                    s.default_destination = i == j;
                }
            }
        }));
        if let Some(i) = remove {
            p.sites.remove(i);
        }
        if theme::button(ui, icon::PLUS, "Sede").clicked() {
            p.sites.push(PartySite { country: "IT".into(), ..Default::default() });
        }
    });
    if p.role.is_customer() {
        egui::CollapsingHeader::new(format!("Dichiarazioni d'intento ({})", p.intents.len())).default_open(!p.intents.is_empty()).show(ui, |ui| {
            ui.label(RichText::new("Esportatore abituale: le fatture con natura N3.5 riportano protocollo e data della ricevuta (AltriDatiGestionali INTENTO). Il plafond si controlla sulle fatture emesse.").small().color(GRAY));
            let mut remove = None;
            egui::ScrollArea::horizontal().id_salt("intents_area").auto_shrink([false, true]).show(ui, |ui| egui::Grid::new("intents").num_columns(7).spacing([8.0, 4.0]).show(ui, |ui| {
                if !p.intents.is_empty() {
                    widgets::heads(ui, &["Protocollo", "Data ricevuta", "Anno", ">Importo massimo", "Utilizzato", "Note", ""]);
                }
                for (i, d) in p.intents.iter_mut().enumerate() {
                    widgets::sized(ui, egui::TextEdit::singleline(&mut d.protocol).hint_text("17 cifre-6 cifre"), 190.0);
                    ui.horizontal(|ui| widgets::opt_date_field(ui, &format!("int_d{}", i), &mut d.date));
                    widgets::year_field(ui, &mut d.year);
                    widgets::money_field(ui, ("int_l", i), &mut d.limit, 100.0, 2);
                    let used = if p.id != 0 && !d.protocol.is_empty() { cx.store.intent_usage(p.id, &d.protocol, None).ok() } else { None };
                    match used {
                        Some(u) => {
                            let over = u.residual().map(|r| r < rust_decimal::Decimal::ZERO).unwrap_or(false);
                            ui.label(RichText::new(format!("€ {} ({} doc.)", widgets::eur(u.used), u.documents)).color(if over { RED } else { GRAY }));
                        }
                        None => {
                            ui.label("-");
                        }
                    }
                    widgets::sized(ui, egui::TextEdit::singleline(&mut d.note), 120.0);
                    if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            }));
            if let Some(i) = remove {
                p.intents.remove(i);
            }
            if theme::button(ui, icon::PLUS, "Dichiarazione").clicked() {
                p.intents.push(openfatt_core::model::IntentDeclaration { year: chrono::Datelike::year(&chrono::Local::now().date_naive()), ..Default::default() });
            }
        });
    }
    if p.id != 0 {
        let n = cx.store.attachments("party", p.id).map(|a| a.len()).unwrap_or(0);
        ui.add_space(4.0);
        if theme::button(ui, icon::PAPERCLIP, &format!("Allegati ({})...", n)).on_hover_text("Contratti, mandati SDD firmati, visure").clicked() {
            *attachments = Some(super::linetools::Attachments::new("party", p.id, p.display_name()));
        }
    }
}

/// Condizioni particolari (prezzi e sconti) del soggetto, per articolo o per categoria.
fn conditions(ui: &mut egui::Ui, cx: &mut Ctx, p: &Party, new_rule: &mut Option<openfatt_core::pricing::PartyPrice>) {
    use openfatt_core::pricing::PartyPrice;
    use rust_decimal::Decimal;
    egui::CollapsingHeader::new("Prezzi e sconti particolari").default_open(false).show(ui, |ui| {
        if p.id == 0 {
            ui.label(RichText::new("Salvare il soggetto per inserire condizioni particolari").color(GRAY));
            return;
        }
        let rules = cx.store.party_prices(p.id).unwrap_or_default();
        let mut ask = None;
        egui::Grid::new("rules").striped(true).num_columns(7).spacing([18.0, 4.0]).show(ui, |ui| {
            if !rules.is_empty() {
                widgets::heads(ui, &["Articolo / categoria", ">Da quantità", ">Prezzo netto", "Sconto %", "Validità", ""]);
            }
            for r in &rules {
                let what = match r.product_id {
                    Some(id) => cx.store.product(id).ok().flatten().map(|x| format!("{} {}", x.code, x.description)).unwrap_or_default(),
                    None => format!("Categoria {}", r.category),
                };
                ui.label(&what);
                widgets::right(ui, if r.min_qty > Decimal::ONE { fmt_it_trim(r.min_qty, 0, 3) } else { String::new() });
                widgets::right(ui, r.price.map(|v| fmt_it_trim(v, 2, 4)).unwrap_or_default());
                ui.label(&r.discount);
                ui.label(format!(
                    "{}{}",
                    r.valid_from.map(|d| format!("dal {} ", d.format("%d/%m/%Y"))).unwrap_or_default(),
                    r.valid_to.map(|d| format!("al {}", d.format("%d/%m/%Y"))).unwrap_or_default()
                ));
                if theme::row_button(ui, icon::TRASH, "Elimina la condizione").clicked() {
                    ask = Some((r.id, format!("Eliminare la condizione particolare per «{}»?", widgets::truncate(&what, 80))));
                }
                ui.end_row();
            }
        });
        if let Some(id) = widgets::ask_first(ui.ctx(), "Elimina condizione", ask) {
            cx.msgs.check(cx.store.delete_party_price(id), "Condizione eliminata");
        }
        let mut saved = false;
        let r = new_rule.get_or_insert_with(|| PartyPrice { party_id: p.id, ..Default::default() });
        r.party_id = p.id;
        ui.horizontal_wrapped(|ui| {
            let current = r.product_id.and_then(|id| cx.store.product(id).ok().flatten()).map(|x| format!("{} {}", x.code, x.description));
            let search_id = ui.make_persistent_id("rule_prod_search");
            let mut search: String = ui.data_mut(|d| d.get_temp(search_id)).unwrap_or_default();
            egui::ComboBox::from_id_salt("rule_prod").width(220.0).selected_text(current.unwrap_or_else(|| if r.category.is_empty() { "articolo...".into() } else { format!("Categoria {}", r.category) })).show_ui(ui, |ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut search).hint_text("cerca"), 200.0).request_focus();
                let categories = widgets::product_categories(ui.ctx(), cx.store);
                let q = openfatt_core::find::Query::new(&search);
                for c in categories.iter().filter(|c| q.matches(&[c.as_str()])) {
                    if ui.selectable_label(false, format!("Categoria {}", c)).clicked() {
                        r.category = c.clone();
                        r.product_id = None;
                    }
                }
                for x in widgets::found_products(ui.ctx(), cx.store, "condizioni", &search, 40).iter() {
                    if ui.selectable_label(false, format!("{} {}", x.code, x.description)).clicked() {
                        r.product_id = Some(x.id);
                        r.category.clear();
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(search_id, search));
            ui.label("da q.tà");
            widgets::dec_field(ui, "rule_q", &mut r.min_qty, 50.0, 3);
            ui.label("prezzo netto");
            let mut price = r.price.unwrap_or_default();
            if widgets::money_field(ui, "rule_p", &mut price, 80.0, 4) {
                r.price = if price.is_zero() { None } else { Some(price) };
            }
            ui.label("sconto");
            widgets::sized(ui, egui::TextEdit::singleline(&mut r.discount).hint_text("10+5"), 60.0);
            widgets::opt_date(ui, "rule_to", "fino al", &mut r.valid_to);
            if theme::button(ui, icon::PLUS, "Aggiungi").clicked() && cx.msgs.check(cx.store.save_party_price(r), "Condizione aggiunta").is_some() {
                saved = true;
            }
        });
        if saved {
            *new_rule = None;
        }
        ui.label(RichText::new("Le condizioni per articolo prevalgono su quelle per categoria, che prevalgono sul listino.").small().color(GRAY));
    });
}

#[cfg(test)]
mod tests_scheda {
    use super::*;
    use crate::ui::headless::Headless;
    use crate::ui::{MsgKind, Msgs};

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
                egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }, &mut *st, PartyRole::Customer));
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
        fn select(&mut self, name: &str) -> i64 {
            let id = self.store.parties(&PartyFilter { search: name.into(), ..Default::default() }).unwrap()[0].id;
            self.st.selected = Some(id);
            self.st.grid.select_only(id);
            self.settle();
            assert_eq!(self.st.panel.as_ref().map(|p| p.id), Some(id));
            id
        }
        fn change(&mut self, f: impl FnOnce(&mut Party)) {
            f(self.st.panel.as_mut().unwrap());
            self.st.panel_dirty = true;
        }
        fn card(&self, id: i64) -> Party {
            self.store.party(id).unwrap().unwrap()
        }
        fn errors(&self) -> Vec<String> {
            self.msgs.list.iter().filter(|m| m.kind != MsgKind::Ok).map(|m| m.text.clone()).collect()
        }
    }

    /// Quello scritto nella scheda a destra non si perde aprendo la scheda completa o un
    /// documento nuovo: prima la finestra partiva dai dati vecchi e, salvandola, li rimetteva.
    #[test]
    fn modifiche_in_sospeso() {
        let mut b = Bench::new();
        let id = b.select("Rossi");
        b.change(|p| p.phone = "0461 123456".into());
        b.settle();
        b.click("Scheda completa...");
        assert_eq!(b.card(id).phone, "0461 123456");
        assert_eq!(b.st.editing.as_ref().unwrap().phone, "0461 123456");
        b.st.editing.as_mut().unwrap().mobile = "333 1234567".into();
        b.click("\u{E248}  Salva");
        let p = b.card(id);
        assert_eq!((p.phone.as_str(), p.mobile.as_str()), ("0461 123456", "333 1234567"));
        assert!(b.st.editing.is_none() && b.st.panel.as_ref().unwrap().mobile == "333 1234567", "la scheda si è riletta");

        b.change(|p| p.default_discount = "7".into());
        b.settle();
        b.click("Nuovo Doc.");
        b.click("Preventivo");
        assert_eq!(b.card(id).default_discount, "7", "il documento parte dai dati appena scritti");
        assert!(matches!(b.nav.as_slice(), [Nav::NewDocumentFor(DocKind::Quote, x)] if *x == id));
        assert!(b.errors().is_empty(), "{:?}", b.errors());
    }

    /// Un cliente eliminato non resta aperto con le sue modifiche a metà; se non si può
    /// eliminare, invece, resta dov'è.
    #[test]
    fn eliminazione() {
        let mut b = Bench::new();
        let used = b.select("Rossi");
        b.change(|p| p.notes = "a metà".into());
        b.settle();
        b.click("  Elimina");
        b.click("  Conferma");
        assert!(b.store.party(used).unwrap().is_some() && b.st.selected == Some(used), "ha dei documenti: resta");
        assert_eq!(b.st.panel.as_ref().unwrap().notes, "a metà");
        assert_eq!(b.errors().len(), 1);
        b.msgs.list.clear();

        let spare = b.store.save_party(&Party { name: "Cliente di passaggio".into(), role: PartyRole::Customer, ..Default::default() }).unwrap().id;
        b.select("Cliente di passaggio");
        b.change(|p| p.notes = "a metà".into());
        b.settle();
        b.click("  Elimina");
        b.click("  Conferma");
        assert!(b.store.party(spare).unwrap().is_none() && b.st.panel.is_none() && b.st.selected.is_none());
        assert!(b.errors().is_empty(), "{:?}", b.errors());
    }

    /// "Tutti" sono quelli che si vedono: con un filtro attivo la comunicazione partiva anche
    /// per i clienti nascosti.
    #[test]
    fn comunicazione_a_chi_si_vede() {
        let mut b = Bench::new();
        let all: Vec<i64> = b.store.parties(&PartyFilter { role: Some(PartyRole::Customer), ..Default::default() }).unwrap().iter().map(|p| p.id).collect();
        b.store.update_parties(&all, |p| p.email = format!("cliente{}@example.it", p.id)).unwrap();
        b.settle();
        b.click("Altro");
        assert!(b.ui.shows(&format!("Comunicazione a tutti ({})...", all.len())) && all.len() > 1);
        b.click("Altro");
        b.st.grid.filter_by("Rossi");
        b.settle();
        b.click("Altro");
        assert!(b.ui.shows("Etichette indirizzi (1)"));
        b.click("Comunicazione a tutti (1)...");
        assert!(matches!(b.nav.as_slice(), [Nav::Mail(list)] if list.len() == 1));
    }
}
