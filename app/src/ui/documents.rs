//! Elenchi dei documenti con filtri, selezione multipla e operazioni.

use std::collections::BTreeSet;

use chrono::Datelike;
use eframe::egui::{self, RichText, Vec2};
use openfatt_core::model::{DocKind, DocStatus, Document};
use openfatt_store::{DocFilter, DocSummary};
use rust_decimal::Decimal;

use super::grid::{Col, Grid, Val};
use super::theme::{self, icon, Tone, MUTED};
use super::widgets::{self, eur};
use super::{Ctx, DocGroup, Nav};
use crate::services;

pub struct State {
    pub dirty: bool,
    search: String,
    year: Option<i32>,
    year_checked: bool,
    pub(super) selected: BTreeSet<i64>,
    last_group: Option<DocGroup>,
    confirm: Option<(String, Action)>,
    status: Option<DocStatus>,
    quick: Quick,
    grids: Vec<(DocGroup, Grid)>,
    data: super::Cache<(String, Option<i32>, String, Option<&'static str>), Vec<DocSummary>>,
    progress: super::Cache<String, std::collections::HashMap<i64, openfatt_store::OrderProgress>>,
    agents: super::Cache<(), Vec<openfatt_store::Agent>>,
    /// Ultimo invio per email di ogni documento.
    mailed: super::Cache<(), std::collections::HashMap<i64, chrono::NaiveDate>>,
    /// Finestra della fatturazione differita dei DDT.
    pub deferred: Option<super::deferred::Window>,
    /// Stato di fatturazione dei DDT (fattura che li ha ripresi).
    billing: super::Cache<(), std::collections::HashMap<i64, openfatt_store::DdtBillingInfo>>,
    /// Note interne in modifica: (documento, titolo, testo).
    note_edit: Option<(i64, String, String)>,
    /// L'utente può modificare i documenti di questo elenco (note interne).
    pub can_write: bool,
}

fn grid_name(g: DocGroup) -> &'static str {
    match g {
        DocGroup::Quotes => "doc-preventivi",
        DocGroup::Orders => "doc-ordini",
        DocGroup::DeliveryNotes => "doc-ddt",
        DocGroup::Invoices => "doc-fatture",
        DocGroup::Proforma => "doc-proforma",
        DocGroup::SelfInvoices => "doc-autofatture",
        DocGroup::SupplierQuotes => "doc-preventivi-fornitori",
        DocGroup::SupplierOrders => "doc-ordini-fornitori",
        DocGroup::GoodsReceipts => "doc-arrivi",
        DocGroup::PurchaseInvoices => "doc-acquisti",
        DocGroup::Production => "doc-produzione",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quick {
    All,
    Open,
    ToSend,
    Drafts,
}

impl Default for State {
    fn default() -> Self {
        State {
            dirty: true,
            search: String::new(),
            year: Some(chrono::Local::now().year()),
            year_checked: false,
            selected: BTreeSet::new(),
            last_group: None,
            confirm: None,
            status: None,
            quick: Quick::All,
            grids: Vec::new(),
            data: Default::default(),
            progress: Default::default(),
            agents: Default::default(),
            deferred: None,
            billing: Default::default(),
            mailed: Default::default(),
            note_edit: None,
            can_write: true,
        }
    }
}

#[cfg(test)]
impl State {
    /// Spunta questi documenti nell'elenco.
    pub fn select(&mut self, ids: &[i64]) {
        self.selected = ids.iter().copied().collect();
        self.year = None;
    }
}

#[derive(Clone)]
enum Action {
    Delete(Vec<i64>),
    Cancel(Vec<i64>),
    Issue(Vec<i64>),
}

/// Fa la stessa operazione su più documenti e la riassume in un messaggio solo, con il motivo
/// per ogni documento su cui non è riuscita. `note` completa il messaggio di quelli riusciti,
/// sapendo quanti sono.
fn for_each<T>(cx: &mut Ctx, ids: &[i64], one: &str, many: &str, note: impl Fn(usize) -> String, f: impl Fn(&openfatt_store::Store, i64) -> openfatt_store::Result<T>) {
    let mut failed = Vec::new();
    for id in ids {
        let title = cx.store.document(*id).map(|d| d.title()).unwrap_or_default();
        if let Err(e) = f(cx.store, *id) {
            failed.push(format!("{}: {}", title, e));
        }
    }
    match ids.len() - failed.len() {
        0 => {}
        1 => cx.msgs.ok(format!("{}{}", one, note(1))),
        n => cx.msgs.ok(format!("{} {}{}", n, many, note(n))),
    }
    match failed.len() {
        0 => {}
        1 => cx.msgs.err(failed.remove(0)),
        n => {
            cx.msgs.err(format!("Operazione non riuscita su {} documenti", n));
            cx.msgs.info_dialog(&format!("Operazione non riuscita su {} documenti", n), failed.join("\n\n"));
        }
    }
}

/// Emettendo la bozza si è aggiunta la scissione dei pagamenti: il cliente è stato segnato come
/// ente pubblico dopo averla scritta, e l'importo da pagare è cambiato.
pub fn split_added(draft: &Document, issued: &Document) -> bool {
    issued.vat_liability == "S" && draft.vat_liability != "S"
}

/// Emette le bozze nell'ordine dato.
fn issue_all(cx: &mut Ctx, ids: &[i64]) {
    let split = std::cell::Cell::new(0);
    let note = |done: usize| match (split.get(), done) {
        (0, _) => String::new(),
        (_, 1) => ", con la scissione dei pagamenti (cliente PA)".into(),
        (n, _) => format!(", {} con la scissione dei pagamenti (cliente PA)", n),
    };
    for_each(cx, ids, "Documento emesso", "documenti emessi", note, |s, id| {
        let draft = s.document(id)?;
        let doc = s.issue_document(id)?;
        split.set(split.get() + usize::from(split_added(&draft, &doc)));
        Ok(doc)
    });
}

/// I documenti scelti, da nominare nelle domande: il titolo se è uno, altrimenti quanti sono.
fn named(docs: &[&DocSummary]) -> String {
    match docs {
        [d] => format!("«{} {}{}»", d.kind.label(), if d.number_label.is_empty() { "in bozza" } else { &d.number_label }, if d.party_name.is_empty() { String::new() } else { format!(" di {}", d.party_name) }),
        _ => format!("{} documenti", docs.len()),
    }
}

/// Clienti bloccati, oltre il fido o con arretrati a cui queste bozze manderebbero merce.
fn risky_customers(store: &openfatt_store::Store, drafts: &[&DocSummary]) -> Vec<String> {
    let today = chrono::Local::now().date_naive();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for d in drafts.iter().filter(|d| super::positions::ships(d.kind)) {
        let Some(id) = d.party_id.filter(|id| seen.insert(*id)) else { continue };
        let Some(p) = store.party(id).ok().flatten() else { continue };
        if let Some(pos) = store.open_positions(&p, today, None).ok().filter(|x| x.urgent()) {
            out.push(format!("{}: {}", p.display_name(), pos.problems().join("; ")));
        }
    }
    out
}

/// Genera la fattura elettronica di uno o più documenti emessi. Gli avvisi vanno nella finestra
/// dei messaggi: si leggono subito, anche se intanto si passa a un'altra schermata.
pub fn generate_einvoices(cx: &mut Ctx, ids: &[i64]) {
    let mut ok = 0;
    let (mut errors, mut warned) = (Vec::new(), Vec::new());
    for id in ids {
        match services::create_einvoice(cx.store, *id) {
            Ok((e, issues)) => {
                ok += 1;
                let warns: Vec<_> = issues.iter().filter(|i| i.severity == openfatt_fatturapa::Severity::Warning).map(|i| format!("•  {}", i)).collect();
                if !warns.is_empty() {
                    warned.push(format!("Fattura {} di {} ({})\n{}", e.doc_number, e.party_name, e.file_name, warns.join("\n")));
                }
            }
            Err(e) => errors.push(e),
        }
    }
    if ok > 0 {
        cx.msgs.ok(match ok {
            1 => "Fattura elettronica generata: si invia da 'Fatture elettr. > Fatture inviate'".to_string(),
            n => format!("{} fatture elettroniche generate: si inviano da 'Fatture elettr. > Fatture inviate'", n),
        });
    }
    if !warned.is_empty() {
        cx.msgs.info_dialog(if warned.len() == 1 { "Fattura elettronica generata con avvisi" } else { "Fatture elettroniche generate con avvisi" }, warned.join("\n\n"));
    }
    if !errors.is_empty() {
        cx.msgs.err(errors.join("\n\n"));
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, group: DocGroup) {
    if st.last_group != Some(group) {
        st.selected.clear();
        st.last_group = Some(group);
    }
    let kinds = group.kinds();

    if let Some((text, action)) = st.confirm.clone() {
        let title = match action {
            Action::Delete(_) => "Elimina documenti",
            Action::Cancel(_) => "Annulla documenti",
            Action::Issue(_) => "Emetti documenti",
        };
        match widgets::confirm(ui.ctx(), title, &text) {
            Some(true) => {
                match action {
                    Action::Delete(ids) => for_each(cx, &ids, "Documento eliminato: è nel cestino", "documenti eliminati: sono nel cestino", |_| String::new(), |s, id| s.delete_document(id)),
                    Action::Cancel(ids) => for_each(cx, &ids, "Documento annullato", "documenti annullati", |_| String::new(), |s, id| s.cancel_document(id)),
                    Action::Issue(ids) => issue_all(cx, &ids),
                }
                st.selected.clear();
                st.confirm = None;
            }
            Some(false) => st.confirm = None,
            None => {}
        }
    }

    if let Some(w) = &mut st.deferred {
        if !w.show(ui.ctx(), cx) {
            st.deferred = None;
        }
    }

    let years = cx.store.document_years().unwrap_or_default();
    // archivio senza documenti nell'anno corrente (es. appena importato): si parte dall'ultimo anno con documenti
    if !st.year_checked {
        st.year_checked = true;
        if let (Some(y), Some(last)) = (st.year, years.iter().max()) {
            if !years.contains(&y) && *last < y {
                st.year = Some(*last);
            }
        }
    }
    // un filtro sulla data deve poter uscire dall'anno scelto
    let date_filtered = st.grids.iter().any(|(g, grid)| *g == group && grid.has_filter("date"));
    let year = if date_filtered { None } else { st.year };
    let search = super::settled(ui.ctx(), ("documents_search", format!("{:?}", group)), &st.search);
    let filter = DocFilter { kinds: kinds.clone(), year, search, status: st.status, ..Default::default() };
    let fkey = (format!("{:?}", filter.kinds), filter.year, filter.search.clone(), filter.status.map(|s| s.code()));
    let all_rc = st.data.get(cx.store.generation(), &fkey, || cx.store.documents(&filter).unwrap_or_default());
    let all: &Vec<DocSummary> = &all_rc;
    let fiscal_group = kinds.iter().any(|k| k.is_fiscal());
    let purchase = DocGroup::PURCHASES.contains(&group);
    let needs_fe = |d: &DocSummary| !purchase && d.kind.is_fiscal() && d.status == DocStatus::Issued && (d.fe_status.is_none() || matches!(d.fe_status.as_deref(), Some("SCARTATA") | Some("DA_INVIARE")));
    let count_open = all.iter().filter(|d| d.open_amount > Decimal::ZERO).count();
    let count_send = all.iter().filter(|d| needs_fe(d)).count();
    let count_drafts = all.iter().filter(|d| d.status == DocStatus::Draft).count();
    let list: Vec<&DocSummary> = all
        .iter()
        .filter(|d| match st.quick {
            Quick::All => true,
            Quick::Open => d.open_amount > Decimal::ZERO,
            Quick::ToSend => needs_fe(d),
            Quick::Drafts => d.status == DocStatus::Draft,
        })
        .collect();
    st.selected.retain(|id| list.iter().any(|d| d.id == *id));
    let selected: Vec<&DocSummary> = list.iter().copied().filter(|d| st.selected.contains(&d.id)).collect();

    // ---- titolo ----
    let open: Decimal = all.iter().map(|d| d.open_amount).sum();
    let open_txt = format!("€ {} {}", eur(open), if purchase { "da pagare" } else { "da incassare" });
    let n_txt = widgets::count(all.len(), "voce", "voci");
    let mut parts: Vec<(&str, bool)> = vec![(&n_txt, false)];
    if open > Decimal::ZERO {
        parts.push((" · ", false));
        parts.push((&open_txt, true));
    }
    theme::title_row(ui, &[], group.label(), Some(theme::subline(&parts)), |ui| {
        if group == DocGroup::SelfInvoices {
            theme::menu_with(ui, theme::button_widget(icon::PLUS, "Nuova autofattura"), |ui| {
                if ui.button("TD01  Acquisto da produttore agricolo esonerato (art. 34 c. 6)").on_hover_text("La emette l'acquirente per conto dell'agricoltore, con le percentuali di compensazione come aliquote (da aggiungere in Opzioni > Aliquote IVA)").clicked() {
                    let mut d = openfatt_core::model::Document::new(DocKind::SelfInvoice);
                    d.fe_type = "TD01".into();
                    d.causale = openfatt_core::model::AGRI_SELF_INVOICE_NOTE.into();
                    cx.nav.push(Nav::EditDocument(d));
                    ui.close_menu();
                }
                ui.separator();
                for (code, desc) in openfatt_core::codes::TIPO_DOCUMENTO.iter().filter(|(c, _)| ("TD16".."TD30").contains(c) && !matches!(*c, "TD24" | "TD25")) {
                    if ui.button(format!("{}  {}", code, desc)).clicked() {
                        let mut d = openfatt_core::model::Document::new(DocKind::SelfInvoice);
                        d.fe_type = code.to_string();
                        cx.nav.push(Nav::EditDocument(d));
                        ui.close_menu();
                    }
                }
            });
        } else {
            if theme::primary(ui, icon::PLUS, &new_label(kinds[0])).on_hover_text("Ctrl+N").clicked() {
                cx.nav.push(Nav::NewDocument(kinds[0]));
            }
            if matches!(group, DocGroup::DeliveryNotes | DocGroup::Invoices) && theme::button(ui, icon::CALENDAR_CHECK, "Fatturazione differita...").on_hover_text("Fatture dai DDT non ancora fatturati: di un cliente o di tutti (fine mese)").clicked() {
                st.deferred = Some(super::deferred::Window::new(None));
            }
            if kinds.len() > 1 {
                theme::menu_with(ui, theme::button_widget(icon::CARET_DOWN, "Altri"), |ui| {
                    for k in kinds.iter().skip(1) {
                        if ui.button(format!("{}  {}", icon::PLUS, k.label())).clicked() {
                            cx.nav.push(Nav::NewDocument(*k));
                            ui.close_menu();
                        }
                    }
                });
            }
        }
    });

    theme::card_frame().inner_margin(0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let show_kind = kinds.len() > 1;
        let party_title: &'static str = if purchase { "Fornitore" } else { "Cliente" };
        let internal = group == DocGroup::Production;
        let open_title: &'static str = if purchase { "Da pagare" } else { "Da incassare" };
        let orders = kinds.iter().all(|k| k.has_order_state());
        let has_dues = kinds.iter().any(|k| k.has_due_dates());
        let prog_rc = st.progress.get(cx.store.generation(), &format!("{:?}", kinds), || if orders { cx.store.order_progress(&kinds).unwrap_or_default() } else { Default::default() });
        let prog: &std::collections::HashMap<i64, openfatt_store::OrderProgress> = &prog_rc;
        let open_req: std::cell::Cell<Option<i64>> = std::cell::Cell::new(None);
        let open_ref = &open_req;
        // note interne da scrivere (clic sulla cella della colonna Note)
        let note_req: std::cell::Cell<Option<i64>> = std::cell::Cell::new(None);
        let note_ref = if st.can_write { Some(&note_req) } else { None };
        let ddt = group == DocGroup::DeliveryNotes;
        let billing_rc = st.billing.get(cx.store.generation(), &(), || if ddt { cx.store.delivery_billing().unwrap_or_default() } else { Default::default() });
        let billing: &std::collections::HashMap<i64, openfatt_store::DdtBillingInfo> = &billing_rc;
        let today = chrono::Local::now().date_naive();
        let agents_rc = st.agents.get(cx.store.generation(), &(), || cx.store.agents(true).unwrap_or_default());
        let agents: &Vec<openfatt_store::Agent> = &agents_rc;
        let mailed_rc = st.mailed.get(cx.store.generation(), &(), || cx.store.mailed_documents().unwrap_or_default());
        let mailed: &std::collections::HashMap<i64, chrono::NaiveDate> = &mailed_rc;
        let effective = move |d: &DocSummary| {
            let p = prog.get(&d.id);
            d.order_status.effective(p.map(|x| x.any).unwrap_or(false), p.map(|x| x.all).unwrap_or(false))
        };
        let cols: Vec<Col<&DocSummary>> = {
            let mut kind_col = Col::text("kind", "Tipo", 170.0, |d: &&DocSummary| d.kind.label().to_string()).group();
            if !show_kind {
                kind_col = kind_col.hidden();
            }
            let mut v = vec![
                Col::new("date", "Data", 90.0, |d: &&DocSummary| Val::Date(Some(d.date))),
                Col::new("num", "N.", 70.0, |d: &&DocSummary| d.number.map(|n| Val::Num(Decimal::from(n), 0)).unwrap_or(Val::Text(String::new()))).render(|ui: &mut egui::Ui, d: &&DocSummary| {
                    ui.label(if d.number_label.is_empty() { "-".to_string() } else { d.number_label.clone() });
                }),
                kind_col,
                Col::text("month", "Mese", 90.0, |d: &&DocSummary| d.date.format("%Y-%m").to_string()).hidden().group(),
                Col::text("party", party_title, 300.0, |d: &&DocSummary| d.party_name.clone()).group().opens(|d: &&DocSummary| d.party_id.map(super::quick::Ref::Party)),
                Col::text("city", "Comune", 130.0, |d: &&DocSummary| d.party_city.clone()).hidden().group(),
                Col::text("province", "Prov.", 55.0, |d: &&DocSummary| d.party_province.clone()).hidden().group(),
                Col::text("vat", "P.IVA", 120.0, |d: &&DocSummary| d.party_vat.clone()).hidden(),
                Col::text("payment", "Pagamento", 170.0, |d: &&DocSummary| d.payment_name.clone()).hidden().group(),
                Col::text("year", "Anno", 60.0, |d: &&DocSummary| d.year.to_string()).hidden().group(),
                Col::text("agent", "Agente", 140.0, move |d: &&DocSummary| d.agent_id.and_then(|id| agents.iter().find(|a| a.id == id)).map(|a| a.name.clone()).unwrap_or_default()).hidden().group(),
                Col::money("net", "Netto a pagare", 110.0, |d: &&DocSummary| d.net_to_pay).hidden(),
            ];
            if group == DocGroup::SupplierOrders || group == DocGroup::Orders {
                let (o_t, a_t, r_t): (&'static str, &'static str, &'static str) = if purchase { ("Ordinati", "Arrivati", "Da arrivare") } else { ("Ordinati", "Evasi", "Da evadere") };
                let pcs = |x: Decimal| Val::Num(x, 3);
                let mut a = Col::new("pcs", o_t, 75.0, move |d: &&DocSummary| pcs(prog.get(&d.id).map(|p| p.ordered).unwrap_or_default())).right();
                let mut b = Col::new("arrived", a_t, 75.0, move |d: &&DocSummary| pcs(prog.get(&d.id).map(|p| p.arrived).unwrap_or_default())).right();
                let mut c = Col::new("missing", r_t, 85.0, move |d: &&DocSummary| pcs(prog.get(&d.id).map(|p| (p.ordered - p.arrived).max(Decimal::ZERO)).unwrap_or_default())).right();
                if !purchase {
                    a = a.hidden();
                    b = b.hidden();
                    c = c.hidden();
                }
                v.extend([a, b, c]);
            }
            if orders {
                v.push(Col::text("order", "Stato", 320.0, move |d: &&DocSummary| effective(d).label().to_string()).group().render(move |ui: &mut egui::Ui, d: &&DocSummary| {
                    let label = effective(d).label();
                    let targets = prog.get(&d.id).map(|p| p.targets.as_slice()).unwrap_or(&[]);
                    match targets {
                        [] => {
                            ui.label(label);
                        }
                        [(id, t)] => {
                            if ui.link(format!("{}  {}  {}", label, icon::ARROW_RIGHT, t)).clicked() {
                                open_ref.set(Some(*id));
                            }
                        }
                        many => {
                            ui.visuals_mut().button_frame = false;
                            let txt = RichText::new(format!("{}  {}  {} {}", label, icon::ARROW_RIGHT, widgets::count(many.len(), "documento", "documenti"), icon::CARET_DOWN)).color(ui.visuals().hyperlink_color);
                            theme::menu(ui, txt, |ui| {
                                for (id, t) in many {
                                    if ui.button(t).clicked() {
                                        open_ref.set(Some(*id));
                                        ui.close_menu();
                                    }
                                }
                            });
                        }
                    }
                }));
                v.push(notes_col("comment", "Note interne", 240.0, note_ref));
                v.push(Col::new("expected", "Concl. prevista", 110.0, |d: &&DocSummary| Val::Date(d.expected_date)).render(move |ui: &mut egui::Ui, d: &&DocSummary| {
                    if let Some(x) = d.expected_date {
                        let late = x < today && matches!(effective(d), openfatt_core::model::OrderStatus::Partial | openfatt_core::model::OrderStatus::Confirmed);
                        let t = x.format("%d/%m/%Y").to_string();
                        if late {
                            ui.label(theme::bold(t).color(theme::NEGATIVE));
                        } else {
                            ui.label(t);
                        }
                    }
                }));
            }
            v.push(Col::text("ext", "N. fornitore", 110.0, |d: &&DocSummary| d.external_number.clone()).hidden());
            v.push(Col::money("total", "Tot. documento", 110.0, |d: &&DocSummary| d.total).total());
            let mut open_col = Col::money("open", open_title, 110.0, |d: &&DocSummary| d.open_amount).total().render(move |ui: &mut egui::Ui, d: &&DocSummary| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    if d.open_amount > Decimal::ZERO {
                        ui.label(eur(d.open_amount));
                    } else if d.kind.has_due_dates() && d.status == DocStatus::Issued {
                        ui.label(if purchase { "Pagata" } else { "Incassata" });
                    }
                });
            });
            if !has_dues {
                open_col = open_col.hidden();
            }
            v.push(open_col);
            let mut status_col = Col::text("status", "Stato doc.", 80.0, |d: &&DocSummary| d.status.label().to_string()).group().render(|ui: &mut egui::Ui, d: &&DocSummary| {
                let tone = match d.status {
                    DocStatus::Draft => Tone::Warning,
                    DocStatus::Issued => Tone::Neutral,
                    DocStatus::Cancelled => Tone::Negative,
                };
                theme::pill(ui, d.status.label(), tone);
            });
            if orders {
                status_col = status_col.hidden();
            }
            // DDT: fatturato (con la fattura), da fatturare o merce che non si fattura
            if ddt {
                status_col = Col::text("status", "Stato", 230.0, move |d: &&DocSummary| ddt_state_text(d, billing)).group().render(move |ui: &mut egui::Ui, d: &&DocSummary| {
                    match d.status {
                        DocStatus::Draft => {
                            theme::pill(ui, d.status.label(), Tone::Warning);
                        }
                        DocStatus::Cancelled => {
                            theme::pill(ui, d.status.label(), Tone::Negative);
                        }
                        DocStatus::Issued => match billing.get(&d.id) {
                            Some(b) => match b.state {
                                openfatt_store::DdtBilling::ToInvoice => {
                                    ui.label(RichText::new(b.text()).color(theme::WARNING));
                                }
                                openfatt_store::DdtBilling::NotForSale => {}
                                openfatt_store::DdtBilling::Invoiced | openfatt_store::DdtBilling::Partial => {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    if b.state == openfatt_store::DdtBilling::Partial {
                                        ui.label(RichText::new("In parte:").color(theme::WARNING));
                                    }
                                    for (id, t) in &b.documents {
                                        if ui.link(t).on_hover_text("Apri il documento").clicked() {
                                            open_ref.set(Some(*id));
                                        }
                                    }
                                }
                            },
                            None => {}
                        },
                    }
                });
            }
            v.push(status_col);
            let mut fe_col = Col::text("fe", if fiscal_group && !purchase { "Fattura elettronica" } else { "Note" }, if fiscal_group { 260.0 } else { 180.0 }, |d: &&DocSummary| d.fe_status.clone().unwrap_or_default())
                .group()
                .render(move |ui: &mut egui::Ui, d: &&DocSummary| {
                    if fiscal_group && !purchase && d.kind.is_fiscal() && d.status == DocStatus::Issued {
                        theme::sdi_steps(ui, d.fe_status.as_deref());
                    } else if !d.external_number.is_empty() {
                        ui.label(RichText::new(format!("n. fornitore {}", d.external_number)).color(MUTED));
                    }
                });
            if orders || !(fiscal_group || purchase) {
                fe_col = fe_col.hidden();
            }
            if fiscal_group || purchase || orders {
                v.push(fe_col);
                if !orders {
                    v.push(notes_col("notes", "Note interne", 220.0, note_ref).hidden());
                }
            } else {
                // preventivi, DDT, proforma...: al posto della colonna della fattura elettronica
                v.push(notes_col("notes", "Note interne", 260.0, note_ref));
            }
            v.push(Col::new("mailed", "Email inviata", 105.0, move |d: &&DocSummary| Val::Date(mailed.get(&d.id).copied())).hidden());
            v
        };
        // la produzione non ha cliente né importi
        let cols: Vec<Col<&DocSummary>> = cols.into_iter().map(|c| if internal && matches!(c.id, "party" | "total" | "open") { c.hidden() } else { c }).collect();
        let gi = match st.grids.iter().position(|(g, _)| *g == group) {
            Some(i) => i,
            None => {
                // DDT: colonne cambiate (Stato più larga, Note interne), larghezze da capo
                st.grids.push((group, Grid::new(grid_name(group)).widths_rev(if group == DocGroup::DeliveryNotes { 2 } else { 0 })));
                st.grids.len() - 1
            }
        };
        let grid = &mut st.grids[gi].1;
        // ---- filtri ----
        egui::Frame::new().inner_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 4 }).show(ui, |ui| {
            // filtri a sinistra, comandi dell'elenco a destra (sotto, se non c'è spazio)
            super::theme::split_row(ui, ("doc_filters", group.label()), |ui| {
                // l'altezza dei filtri rapidi, i più alti: così campo e tendine restano a metà riga
                ui.set_min_height(28.0);
                let hint = if internal { "Numero, articolo" } else if purchase { "Fornitore, numero, articolo, importo" } else { "Cliente, numero, articolo, importo" };
                widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text(format!("{}  {}", icon::MAGNIFYING_GLASS, hint)), 260.0).on_hover_text("Anche più parole insieme, in qualunque ordine: \"rossi sedia\", \"3/2026\", \"278,16\", \"27/12/2026\"");
                egui::ComboBox::from_id_salt("doc_year").height(300.0).selected_text(format!("{}  {}", icon::CALENDAR_BLANK, st.year.map(|y| y.to_string()).unwrap_or_else(|| "Tutti gli anni".into()))).show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.year, None, "Tutti gli anni");
                    let mut ys = years.clone();
                    let cur = chrono::Local::now().year();
                    if !ys.contains(&cur) {
                        ys.insert(0, cur);
                    }
                    for y in ys {
                        ui.selectable_value(&mut st.year, Some(y), y.to_string());
                    }
                });
                egui::ComboBox::from_id_salt("doc_status").selected_text(st.status.map(|s| s.label()).unwrap_or("Tutti gli stati")).show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.status, None, "Tutti gli stati");
                    for s in [DocStatus::Draft, DocStatus::Issued, DocStatus::Cancelled] {
                        ui.selectable_value(&mut st.status, Some(s), s.label());
                    }
                });
                ui.add_space(8.0);
                // filtri rapidi
                let mut seg = vec![(Quick::All, "Tutti".to_string(), all.len())];
                if kinds.iter().any(|k| k.has_due_dates()) {
                    seg.push((Quick::Open, if purchase { "Da pagare".into() } else { "Da incassare".into() }, count_open));
                }
                if fiscal_group && !purchase {
                    seg.push((Quick::ToSend, "Da inviare allo SdI".into(), count_send));
                }
                seg.push((Quick::Drafts, "Bozze".into(), count_drafts));
                let seg: Vec<_> = seg
                    .into_iter()
                    .map(|(q, label, n)| {
                        let on = st.quick == q;
                        let mut job = egui::text::LayoutJob::default();
                        job.append(&label, 0.0, egui::TextFormat { font_id: egui::FontId::new(14.0, theme::medium_family()), color: if on { theme::INK } else { MUTED }, ..Default::default() });
                        job.append(&n.to_string(), 6.0, egui::TextFormat { font_id: egui::FontId::new(12.0, egui::FontFamily::Proportional), color: MUTED, ..Default::default() });
                        (q, on, ui.fonts(|f| f.layout_job(job)))
                    })
                    .collect();
                // stanno in un riquadro solo: se non entra in questa riga va tutto su quella sotto
                let padding = 2.0 * ui.spacing().button_padding.x + 2.0;
                theme::room_for(ui, seg.iter().map(|(_, _, g)| g.size().x + padding).sum::<f32>() + 8.0);
                egui::Frame::new().fill(theme::RAISED).stroke(egui::Stroke::new(1.0_f32, theme::BORDER)).corner_radius(6).inner_margin(2).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (q, on, text) in seg {
                        let r = ui
                            .scope(|ui| {
                                theme::flat_visuals(ui, if on { theme::SURFACE } else { egui::Color32::TRANSPARENT }, if on { theme::SURFACE } else { theme::ACTIVE }, theme::ACTIVE);
                                ui.add(egui::Button::new(text).min_size(Vec2::new(0.0, 22.0)))
                            })
                            .inner;
                        if r.clicked() {
                            st.quick = q;
                        }
                    }
                });
            }, |ui| {
                grid.toolbar(ui, cx.store, cx.msgs, &cols, &list, group.label());
            });
        });
        theme::rule(ui);

        // ---- barra delle azioni sulla selezione ----
        let bar_fill = if selected.is_empty() { theme::SURFACE } else { egui::Color32::from_rgb(0xf5, 0xf8, 0xfc) };
        egui::Frame::new().fill(bar_fill).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.set_min_height(theme::BUTTON);
                ui.spacing_mut().item_spacing.x = 2.0;
                // con un filtro attivo "tutti" sono quelli che si vedono
                let shown = grid.visible_keys().len();
                let all_sel = shown > 0 && selected.len() >= shown;
                let mut chk = all_sel;
                let text = if selected.is_empty() { theme::muted("Seleziona tutti") } else { RichText::new("") };
                if ui.add_enabled(!list.is_empty(), egui::Checkbox::new(&mut chk, text)).on_hover_text("Seleziona tutti").changed() {
                    if chk {
                        st.selected = list.iter().map(|d| d.id).collect();
                    } else {
                        st.selected.clear();
                    }
                }
                if selected.is_empty() {
                    if !list.is_empty() {
                        ui.add_space(6.0);
                        ui.label(theme::muted("·  un clic sceglie un documento, con Ctrl se ne aggiungono altri, doppio clic per aprirlo"));
                    }
                    return;
                }
                let sel_total: Decimal = selected.iter().map(|d| d.total).sum();
                ui.label(format!("{} selezionat{} · € {}", selected.len(), if selected.len() == 1 { "o" } else { "i" }, eur(sel_total)));
                ui.add_space(10.0);
                let one = if selected.len() == 1 { Some(selected[0]) } else { None };
                if theme::ghost(ui, one.is_some(), icon::PENCIL_SIMPLE, "Apri").clicked() {
                    cx.nav.push(Nav::OpenDocument(one.unwrap().id));
                }
                let drafts: Vec<&DocSummary> = selected.iter().copied().filter(|d| d.status == DocStatus::Draft).collect();
                if !drafts.is_empty() && theme::ghost(ui, true, icon::CHECK, "Emetti").clicked() {
                    let mut sorted = drafts.clone();
                    sorted.sort_by_key(|d| (d.date, d.id));
                    let ids: Vec<i64> = sorted.iter().map(|d| d.id).collect();
                    let risky = risky_customers(cx.store, &sorted);
                    if risky.is_empty() {
                        issue_all(cx, &ids);
                    } else {
                        let more = match risky.len().saturating_sub(6) {
                            0 => String::new(),
                            1 => "\n\ne un altro cliente".to_string(),
                            n => format!("\n\ne altri {} clienti", n),
                        };
                        st.confirm = Some((format!("Clienti con posizioni aperte:\n\n{}{}\n\nEmettere comunque?", risky.iter().take(6).cloned().collect::<Vec<_>>().join("\n\n"), more), Action::Issue(ids)));
                    }
                }
                let fiscal: Vec<i64> = selected.iter().filter(|d| d.kind.is_fiscal() && d.status == DocStatus::Issued && (d.fe_status.is_none() || d.fe_status.as_deref() == Some("SCARTATA"))).map(|d| d.id).collect();
                if !fiscal.is_empty() && !purchase && theme::ghost(ui, true, icon::FILE_ARROW_UP, "Genera fattura elettronica").clicked() {
                    generate_einvoices(cx, &fiscal);
                }
                let pdf_label = if selected.len() > 1 { format!("Stampa {} in un PDF", selected.len()) } else { "PDF".to_string() };
                if theme::ghost(ui, true, icon::FILE_PDF, &pdf_label).on_hover_text("Più documenti: un unico PDF, ciascuno da una nuova pagina").clicked() {
                    let ids: Vec<i64> = selected.iter().map(|d| d.id).collect();
                    let name = match one {
                        Some(d) => format!("{}_{}.pdf", d.kind.code(), d.number_label.replace('/', "-")),
                        None => format!("{} documenti.pdf", ids.len()),
                    };
                    if let Err(e) = crate::printing::documents_pdf(cx.store, &ids).and_then(|pdf| services::open_bytes(&name, &pdf)) {
                        cx.msgs.err(e);
                    }
                }
                if !purchase && theme::ghost(ui, true, icon::ENVELOPE_SIMPLE, "Invia per email").on_hover_text("Un messaggio per ogni documento, al cliente del documento, con il PDF allegato").clicked() {
                    let mut list = Vec::new();
                    for d in &selected {
                        match cx.store.document(d.id).map_err(|e| e.to_string()).and_then(|doc| crate::mailer::for_document(cx.store, &doc)) {
                            Ok(c) => list.push(c),
                            Err(e) => cx.msgs.err(format!("{}: {}", d.number_label, e)),
                        }
                    }
                    cx.nav.push(Nav::Mail(list));
                }
                if theme::ghost(ui, one.is_some(), icon::COPY, "Duplica").clicked() {
                    if let Some(d) = cx.msgs.check(cx.store.duplicate_document(one.unwrap().id, None), "Copia creata") {
                        cx.nav.push(Nav::OpenDocument(d.id));
                    }
                }
                // trasformazioni (anche da più documenti dello stesso tipo)
                let k0 = selected[0].kind;
                let one_party = selected.iter().all(|d| d.party_id == selected[0].party_id);
                if k0 == DocKind::DeliveryNote && selected.iter().all(|d| d.kind == k0) && !one_party {
                    // DDT di clienti diversi: una fattura per cliente
                    if theme::ghost(ui, true, icon::ARROW_RIGHT, &format!("Fatture da {} DDT", selected.len())).on_hover_text("Una fattura differita per ogni cliente").clicked() {
                        let ids: Vec<i64> = selected.iter().map(|d| d.id).collect();
                        st.deferred = Some(super::deferred::Window::with_selection(cx.store, &ids));
                    }
                } else if selected.iter().all(|d| d.kind == k0) {
                    for t in k0.transform_targets() {
                        let name = if k0 == DocKind::DownPaymentInvoice && *t == DocKind::Invoice { "Fattura di saldo" } else { t.label() };
                        let label = if selected.len() > 1 { format!("{} da {} documenti", name, selected.len()) } else { name.to_string() };
                        if theme::ghost(ui, true, icon::ARROW_RIGHT, &label).clicked() {
                            let ids: Vec<i64> = selected.iter().map(|d| d.id).collect();
                            if let Some(d) = cx.msgs.check(cx.store.transform(&ids, *t), "") {
                                cx.msgs.ok(format!("Nuovo documento in bozza: {}", t.label()));
                                cx.nav.push(Nav::OpenDocument(d.id));
                            }
                        }
                    }
                }
                if theme::ghost(ui, true, icon::PROHIBIT, "Annulla").on_hover_text("Annulla il documento: resta in archivio con il suo numero").clicked() {
                    st.confirm = Some((
                        format!("Annullare {}?\n\nIn archivio resta con il suo numero, senza effetti su magazzino e scadenze.", named(&selected)),
                        Action::Cancel(selected.iter().map(|d| d.id).collect()),
                    ));
                }
                if theme::ghost_colored(ui, true, icon::TRASH, "Elimina", theme::NEGATIVE).clicked() {
                    st.confirm = Some((format!("Eliminare {}?\n\n{}", named(&selected), super::history::trash_note()), Action::Delete(selected.iter().map(|d| d.id).collect())));
                }
            });
        });
        theme::rule(ui);

        // ---- tabella ----
        grid.selected = st.selected.clone();
        let avail = ui.available_height() - 4.0;
        grid.version = st.data.version.wrapping_mul(7).wrapping_add(st.quick as u64 + 1);
        grid.empty = if !all.is_empty() {
            "Nessun documento in questa vista"
        } else if !filter.search.trim().is_empty() || st.status.is_some() {
            "Nessun documento con questi filtri"
        } else {
            "Nessun documento: si crea con il pulsante in alto a destra"
        };
        let ev = grid.show(ui, cx.store, &cols, &list, |d| d.id, avail, false, 24.0);
        st.selected = grid.selected.clone();
        if let Some(id) = open_req.get() {
            cx.nav.push(Nav::OpenDocument(id));
        }
        if let Some(id) = ev.opened {
            cx.nav.push(Nav::OpenDocument(id));
        }
        if let Some(id) = note_req.get() {
            if let Some(d) = list.iter().find(|d| d.id == id) {
                let title = format!("{} {} del {}{}", d.kind.label(), if d.number_label.is_empty() { "in bozza".to_string() } else { d.number_label.clone() }, d.date.format("%d/%m/%Y"), if d.party_name.is_empty() { String::new() } else { format!(" · {}", d.party_name) });
                st.note_edit = Some((id, title, d.comment.clone()));
            }
        }
    });
    note_window(ui.ctx(), cx, st);
}

/// Colonna delle note ad uso interno: si scrivono con un clic sulla cella (`req` = None
/// per chi ha i documenti in sola lettura).
fn notes_col<'a>(id: &'static str, title: &'static str, width: f32, req: Option<&'a std::cell::Cell<Option<i64>>>) -> Col<'a, &'a DocSummary> {
    Col::text(id, title, width, |d: &&DocSummary| d.comment.clone()).render(move |ui: &mut egui::Ui, d: &&DocSummary| {
        let size = Vec2::new(ui.available_width().max(40.0), ui.available_height().max(18.0));
        let (rect, resp) = ui.allocate_exact_size(size, if req.is_some() { egui::Sense::click() } else { egui::Sense::hover() });
        let hover = resp.hovered() && req.is_some();
        let p = ui.painter_at(rect);
        let font = egui::FontId::proportional(13.0);
        if d.comment.is_empty() {
            if hover {
                p.text(rect.left_center(), egui::Align2::LEFT_CENTER, format!("{}  Scrivi una nota", icon::PENCIL_SIMPLE), font, MUTED);
            }
        } else {
            let first = d.comment.lines().next().unwrap_or_default();
            p.text(rect.left_center(), egui::Align2::LEFT_CENTER, first, font.clone(), theme::INK);
            if hover {
                let r = egui::Rect::from_min_size(egui::pos2(rect.right() - 22.0, rect.top()), Vec2::new(22.0, rect.height()));
                p.rect_filled(r, 0, theme::SURFACE);
                p.text(r.center(), egui::Align2::CENTER_CENTER, icon::PENCIL_SIMPLE, font, theme::tint().main);
            }
        }
        let Some(req) = req else {
            if !d.comment.is_empty() {
                resp.on_hover_text(d.comment.as_str());
            }
            return;
        };
        let resp = resp.on_hover_cursor(egui::CursorIcon::Text);
        let resp = if d.comment.is_empty() { resp.on_hover_text("Clic per scrivere una nota ad uso interno") } else { resp.on_hover_text(format!("{}\n\nClic per modificare", d.comment)) };
        if resp.clicked() {
            req.set(Some(d.id));
        }
    })
}

/// Testo della colonna Stato dei DDT (per ordinare, raggruppare ed esportare).
fn ddt_state_text(d: &DocSummary, billing: &std::collections::HashMap<i64, openfatt_store::DdtBillingInfo>) -> String {
    match d.status {
        DocStatus::Issued => billing.get(&d.id).map(|b| b.text()).unwrap_or_default(),
        s => s.label().to_string(),
    }
}

/// Finestra per scrivere le note ad uso interno di un documento (anche emesso).
fn note_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let Some((id, title, text)) = st.note_edit.as_mut() else { return };
    let mut close = false;
    let mut save = false;
    crate::ui::theme::window(format!("{}  Note ad uso interno", icon::NOTE_PENCIL))
        .id(egui::Id::new("note_documento"))
        .resizable(false)
        .default_pos(ctx.screen_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(theme::medium(title.as_str()));
            ui.label(RichText::new("Non vanno in stampa né nella fattura elettronica; si possono cambiare anche a documento emesso.").size(12.5).color(MUTED));
            ui.add_space(6.0);
            let r = ui.add(egui::TextEdit::multiline(text).desired_rows(5).desired_width(f32::INFINITY).hint_text("Scrivi qui la nota..."));
            if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::CHECK, "Salva").clicked() || ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Enter)) {
                    save = true;
                }
                if theme::button(ui, icon::X, "Annulla").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                ui.label(RichText::new("Ctrl+Invio per salvare").size(12.0).color(MUTED));
            });
        });
    if save {
        match cx.store.set_internal_notes(*id, text) {
            Ok(()) => {
                cx.msgs.ok("Nota salvata");
                close = true;
            }
            Err(e) => cx.msgs.err(format!("Impossibile salvare la nota: {}", e)),
        }
    }
    if close {
        st.note_edit = None;
    }
}

/// Testo del pulsante "Nuovo/Nuova ..." con l'articolo giusto.
fn new_label(k: DocKind) -> String {
    let l = k.label();
    let l = if l == "DDT" { l.to_string() } else { l.to_lowercase() };
    format!("{} {}", if k.feminine() { "Nuova" } else { "Nuovo" }, l)
}

#[cfg(test)]
mod tests {
    use super::super::editor::Editor;
    use super::super::headless::Headless;
    use super::super::Msgs;
    use super::*;
    use openfatt_core::dec;
    use openfatt_core::model::{DocLine, Party, VatRef};

    /// Cliente segnato come ente pubblico dopo la bozza: emettendola l'importo da pagare cambia, e
    /// lo si dice sia dall'elenco sia dal documento aperto.
    #[test]
    fn scissione_aggiunta_emettendo() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        let vat = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let party = |name: &str| s.save_party(&Party { name: name.into(), ..Default::default() }).unwrap();
        let (town, shop) = (party("Comune di Prova"), party("Bar Sport"));
        let draft = |p: &Party| {
            let lines = vec![DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat: vat.clone(), ..Default::default() }];
            s.save_document(&Document { party_id: Some(p.id), lines, ..Document::new(DocKind::Invoice) }).unwrap().id
        };
        let ids = [draft(&town), draft(&shop), draft(&town), draft(&town), draft(&shop)];
        s.save_party(&Party { is_pa: true, ..town }).unwrap();

        let (mut ui, mut msgs, mut nav, mut st) = (Headless::new(), Msgs::default(), Vec::new(), State::default());
        let mut list = |st: &mut State, chosen: &[i64]| {
            let mut draw = |x: &egui::Context| {
                egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, st, DocGroup::Invoices));
            };
            ui.settle(&mut draw);
            // l'elenco si apre senza nulla di selezionato
            st.selected = chosen.iter().copied().collect();
            let mut draw = |x: &egui::Context| {
                egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, st, DocGroup::Invoices));
            };
            ui.click("Emetti", &mut draw);
            msgs.list.last().map(|m| m.text.clone()).unwrap_or_default()
        };
        assert_eq!(list(&mut st, &ids[..1]), "Documento emesso, con la scissione dei pagamenti (cliente PA)");
        assert_eq!(list(&mut st, &ids[1..3]), "2 documenti emessi, 1 con la scissione dei pagamenti (cliente PA)");

        let open = |id: i64| {
            let (mut ui, mut msgs, mut nav) = (Headless::new(), Msgs::default(), Vec::new());
            let mut e = Editor::new(&s, s.document(id).unwrap());
            let mut draw = |x: &egui::Context| {
                egui::CentralPanel::default().show(x, |ui| e.show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }));
            };
            ui.settle(&mut draw);
            ui.click("Emetti", &mut draw);
            let net = openfatt_core::calc::compute(&e.doc).unwrap().net_to_pay;
            (msgs.list.last().map(|m| m.text.clone()).unwrap_or_default(), net)
        };
        let (text, net) = open(ids[3]);
        assert!(text.starts_with("Fattura emessa con numero 4") && text.ends_with(", con la scissione dei pagamenti (cliente PA)"), "{}", text);
        assert_eq!(net, dec!(100));
        let (text, net) = open(ids[4]);
        assert!(text.starts_with("Fattura emessa con numero 5") && !text.contains("scissione"), "{}", text);
        assert_eq!(net, dec!(122));
    }
}
