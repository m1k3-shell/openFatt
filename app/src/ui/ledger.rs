//! Scadenzario (incassi e pagamenti) e prima nota.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use super::grid::{Col, Grid, Val};
use super::quick::{self, Ref};
use openfatt_store::{DueRow, PaymentRow};
use openfatt_core::codes;
use openfatt_core::model::CashEntry;
use rust_decimal::Decimal;

use std::collections::BTreeSet;

use openfatt_core::mailtext::{self, MailTemplates};
use openfatt_store::ReminderCandidate;

use super::theme::{self, icon, Tone};
use super::widgets::{self, eur, GRAY, GREEN, ORANGE, RED};
use super::{Ctx, Nav};
use crate::mailer;

#[derive(PartialEq, Clone, Copy, Default)]
enum DuesView {
    #[default]
    Dues,
    Receipts,
    Reminders,
}

/// Voci del menu Pagamenti.
#[derive(PartialEq, Clone, Copy, Debug)]
pub enum PayView {
    All,
    In,
    Out,
    Until,
    /// Incassi e pagamenti registrati.
    Receipts,
    /// Nuovo incasso (finestra di registrazione).
    Register,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DueFilter {
    Receivable,
    Payable,
    All,
}

/// Solleciti in preparazione, un po' alla volta: con molti clienti i PDF richiedono parecchi
/// secondi, e intanto la finestra deve restare viva.
struct Preparing {
    queue: std::collections::VecDeque<ReminderCandidate>,
    done: Vec<mailer::Compose>,
}

pub struct State {
    view: DuesView,
    rem_sel: BTreeSet<String>,
    rem_init: bool,
    preparing: Option<Preparing>,
    attach_pdfs: bool,
    attach_statement: bool,
    due_filter: DueFilter,
    only_open: bool,
    until: Option<NaiveDate>,
    search: String,
    pay: Option<super::payments::PayForm>,
    comp: Option<super::payments::CompForm>,
    history: Option<super::payments::History>,
    confirm_cancel: Option<i64>,
    rec_from: NaiveDate,
    rec_to: NaiveDate,
    rec_grid: Grid,
    cash_from: NaiveDate,
    cash_to: NaiveDate,
    cash_account: Option<String>,
    new_entry: Option<(CashEntry, bool)>,
    pub acc: super::accounting::State,
    due_grid: Grid,
    cash_grid: Grid,
}

impl Default for State {
    fn default() -> Self {
        let today = chrono::Local::now().date_naive();
        State {
            view: DuesView::Dues,
            rem_sel: BTreeSet::new(),
            rem_init: false,
            preparing: None,
            attach_pdfs: true,
            attach_statement: false,
            due_filter: DueFilter::Receivable,
            only_open: true,
            until: None,
            search: String::new(),
            pay: None,
            comp: None,
            history: None,
            confirm_cancel: None,
            rec_from: NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap(),
            rec_to: NaiveDate::from_ymd_opt(today.year(), 12, 31).unwrap(),
            rec_grid: Grid::new("incassi-registrati").empty("Nessun incasso o pagamento registrato nel periodo"),
            cash_from: NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap(),
            cash_to: NaiveDate::from_ymd_opt(today.year(), 12, 31).unwrap(),
            cash_account: None,
            new_entry: None,
            acc: Default::default(),
            due_grid: Grid::new("scadenzario").soft(),
            cash_grid: Grid::new("prima-nota").empty("Nessun movimento nel periodo"),
        }
    }
}

impl State {
    /// Apre lo scadenzario sulla vista scelta dal menu Pagamenti.
    pub fn show_view(&mut self, v: PayView) {
        self.view = DuesView::Dues;
        self.until = None;
        match v {
            PayView::All => {
                self.due_filter = DueFilter::All;
                self.only_open = false;
            }
            PayView::In => {
                self.due_filter = DueFilter::Receivable;
                self.only_open = false;
            }
            PayView::Out => {
                self.due_filter = DueFilter::Payable;
                self.only_open = false;
            }
            PayView::Until => {
                self.due_filter = DueFilter::All;
                self.only_open = true;
                self.until = Some(chrono::Local::now().date_naive());
            }
            PayView::Receipts => {
                self.view = DuesView::Receipts;
                self.due_filter = DueFilter::All;
            }
            PayView::Register => {
                self.due_filter = DueFilter::Receivable;
                self.only_open = true;
                self.pay = Some(super::payments::PayForm::empty(true));
            }
        }
    }

    /// Apre la finestra di incasso (o pagamento) su una scadenza, con le altre scadenze
    /// aperte dello stesso cliente o fornitore.
    pub fn pay_due(&mut self, store: &openfatt_store::Store, due_id: i64) {
        if let Some(d) = store.dues_by_id(&[due_id]).ok().and_then(|mut v| v.pop()) {
            self.view = DuesView::Dues;
            self.due_filter = if d.receivable { DueFilter::Receivable } else { DueFilter::Payable };
            self.pay = Some(super::payments::PayForm::for_party(store, d.party_id, &d.party_name, d.receivable, &[d.id]));
        }
    }

    /// Apre lo scadenzario sulla scheda dei solleciti, con la selezione proposta.
    pub fn show_reminders(&mut self) {
        self.view = DuesView::Reminders;
        self.rem_init = false;
    }
}

fn rem_key(c: &ReminderCandidate) -> String {
    match c.party_id {
        Some(id) => id.to_string(),
        None => format!("n:{}", c.party_name),
    }
}

pub fn show_dues(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let title = match st.view {
        DuesView::Reminders => "Invio solleciti",
        DuesView::Receipts => "Incassi e pagamenti registrati",
        DuesView::Dues if st.until.is_some() => "Da saldare",
        DuesView::Dues => match st.due_filter {
            DueFilter::All => "Pagamenti",
            DueFilter::Receivable => "Pagamenti: entrate",
            DueFilter::Payable => "Pagamenti: uscite",
        },
    };
    super::title(ui, title);
    let today = chrono::Local::now().date_naive();
    let gen = cx.store.generation();
    let ctx = ui.ctx().clone();
    // schede della schermata
    ui.horizontal(|ui| {
        for (v, ic, t) in [(DuesView::Dues, icon::CALENDAR_CHECK, "Scadenze"), (DuesView::Receipts, icon::HAND_COINS, "Incassi registrati"), (DuesView::Reminders, icon::ENVELOPE_SIMPLE, "Solleciti")] {
            if ui.selectable_label(st.view == v, format!("{}  {}", ic, t)).clicked() {
                st.view = v;
                if v == DuesView::Reminders {
                    st.rem_init = false;
                }
            }
        }
    });
    ui.add_space(4.0);
    let (tpl, _) = super::memo(&ctx, "mail_templates", gen, (), || mailer::templates(cx.store));
    if st.view == DuesView::Reminders {
        let (candidates, _) = super::memo(&ctx, "reminder_candidates", gen, (today, tpl.grace_days, tpl.min_days_between), || cx.store.reminder_candidates(today, tpl.grace_days, tpl.min_days_between).unwrap_or_default());
        reminders(ui, cx, st, &candidates, &tpl);
        return;
    }
    let (accounts, _) = super::memo(&ctx, "accounts", gen, (), || cx.store.accounts().unwrap_or_default());
    let (all, _) = super::memo(&ctx, "due_list", gen, (st.only_open, st.until), || cx.store.due_list_with_drafts(st.only_open, st.until).unwrap_or_default());

    // finestre: registrazione e storico
    if let Some(f) = &mut st.pay {
        let receivable = f.receivable;
        let (parties, _) = super::memo(&ctx, "pay_parties", gen, receivable, || {
            let open = cx.store.due_list(true, None).unwrap_or_default();
            let mut v: Vec<(Option<i64>, String)> = open.into_iter().filter(|d| d.receivable == receivable).map(|d| (d.party_id, d.party_name)).collect();
            v.sort_by_key(|a| a.1.to_lowercase());
            v.dedup();
            v
        });
        if super::payments::form_window(&ctx, cx, f, &accounts, &parties) {
            st.pay = None;
            st.due_grid.selected.clear();
        }
    }
    if let Some(c) = &mut st.comp {
        if super::payments::comp_window(&ctx, cx, c) {
            st.comp = None;
            st.due_grid.selected.clear();
        }
    }
    if let Some(h) = &mut st.history {
        if super::payments::history_window(&ctx, cx, h) {
            st.history = None;
        }
    }
    if st.view == DuesView::Receipts {
        receipts(ui, cx, st);
        return;
    }

    let receivable_view = st.due_filter != DueFilter::Payable;
    ui.horizontal(|ui| {
        widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text(format!("{}  {}, documento, importo", icon::MAGNIFYING_GLASS, match st.due_filter { DueFilter::All => "Nome", DueFilter::Receivable => "Cliente", DueFilter::Payable => "Fornitore" })), 240.0);
        ui.selectable_value(&mut st.due_filter, DueFilter::All, "Tutti");
        ui.selectable_value(&mut st.due_filter, DueFilter::Receivable, "Entrate");
        ui.selectable_value(&mut st.due_filter, DueFilter::Payable, "Uscite");
        ui.separator();
        ui.checkbox(&mut st.only_open, "solo da saldare");
        ui.separator();
        widgets::opt_date(ui, "due_until", "fino al", &mut st.until);
    });
    let search = super::settled(&ctx, "due_search", &st.search);
    let (list, list_version) = super::memo(&ctx, "due_list_view", gen, (st.only_open, st.until, st.due_filter, search.clone()), || {
        let q = openfatt_core::find::Query::new(&search);
        let side: Vec<&DueRow> = all
            .iter()
            .filter(|d| match st.due_filter {
                DueFilter::Receivable => d.customer_side(),
                DueFilter::Payable => !d.customer_side(),
                DueFilter::All => true,
            })
            .collect();
        // anche per importo: chi legge un accredito in banca scrive la cifra e trova la scadenza
        openfatt_core::find::strict_then_loose(&q, side.into_iter(), |d, loose| {
            let number = d.doc_label.split(" del ").next().unwrap_or_default();
            q.matches_numbered(loose, number, &[&d.party_name, &d.doc_label], &[d.amount, d.residual()])
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>()
    });
    #[derive(Clone, Copy)]
    enum DueAction {
        Open(i64),
        Pay(i64),
        Compensate(i64),
        History(i64),
    }
    let action = std::cell::Cell::new(None);
    let act = &action;
    let color = move |d: &DueRow| if d.residual() <= Decimal::ZERO { GREEN } else if d.date < today { RED } else if d.date <= today + chrono::Duration::days(7) { ORANGE } else { ui_text() };
    let cols: Vec<Col<DueRow>> = vec![
        Col::new("date", "Scadenza", 90.0, |d: &DueRow| Val::Date(Some(d.date))).render(move |ui: &mut egui::Ui, d: &DueRow| {
            ui.label(RichText::new(d.date.format("%d/%m/%Y").to_string()).color(color(d)));
        }),
        Col::text("doc", "Documento", 290.0, |d: &DueRow| d.doc_label.clone()).render(move |ui: &mut egui::Ui, d: &DueRow| {
            if ui.link(&d.doc_label).clicked() {
                act.set(Some(DueAction::Open(d.document_id)));
            }
            if d.draft {
                theme::pill(ui, "bozza", Tone::Warning);
            }
        }),
        Col::text("party", "Soggetto", 240.0, |d: &DueRow| d.party_name.clone()).group().opens(|d: &DueRow| d.party_id.map(Ref::Party)),
        Col::text("dir", "Tipo", 80.0, |d: &DueRow| if d.customer_side() { "Cliente".to_string() } else { "Fornitore".to_string() }).hidden().group(),
        Col::text("kind", "Documento di", 140.0, |d: &DueRow| d.kind.label().to_string()).hidden().group(),
        Col::text("mp", "Modalità", 140.0, |d: &DueRow| codes::describe(codes::MODALITA_PAGAMENTO, &d.mp_code).to_string()).group().render(|ui: &mut egui::Ui, d: &DueRow| {
            if d.is_credit() {
                // la modalità della nota non conta: si compensa o si rimborsa
                theme::pill(ui, "nota di credito", Tone::Positive).on_hover_text("Riduce il saldo del soggetto: si compensa con le fatture o si rimborsa");
                return;
            }
            ui.label(codes::describe(codes::MODALITA_PAGAMENTO, &d.mp_code));
            if d.batch_id.is_some() {
                theme::pill(ui, "in distinta", Tone::Neutral).on_hover_text("Presentata in banca con una distinta (Pagamenti > Distinte emesse)");
            }
        }),
        Col::money("amount", "Importo", 95.0, |d: &DueRow| d.signed_amount()).total(),
        Col::money("paid", "Pagato", 95.0, |d: &DueRow| d.signed_paid()).total(),
        Col::new("paid_date", "Ultimo pagamento", 100.0, |d: &DueRow| Val::Date(d.paid_date)).hidden(),
        Col::money("res", "Residuo", 110.0, |d: &DueRow| d.signed_residual()).total().render(move |ui: &mut egui::Ui, d: &DueRow| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(eur(d.signed_residual())).color(if d.is_credit() && d.residual() > Decimal::ZERO { theme::POSITIVE } else { color(d) }));
                if d.is_credit() && d.residual().is_zero() {
                    theme::pill(ui, if d.compensated { "compensata" } else { "rimborsata" }, Tone::Positive);
                } else if !d.writeoff.is_zero() {
                    ui.label(RichText::new(format!("(abbuono {})", eur(d.writeoff))).small().color(GRAY));
                } else if !d.paid.is_zero() && d.residual() > Decimal::ZERO {
                    theme::pill(ui, "acconto", Tone::Warning).on_hover_text(format!("Pagati € {}{}", eur(d.paid), d.paid_date.map(|x| format!(", ultimo il {}", x.format("%d/%m/%Y"))).unwrap_or_default()));
                }
            });
        }),
        Col::new("late", "Giorni di ritardo", 90.0, move |d: &DueRow| Val::Num(Decimal::from((today - d.date).num_days().max(0)), 0)).hidden().right(),
        Col::text("act", "", 205.0, |_: &DueRow| String::new()).render(move |ui: &mut egui::Ui, d: &DueRow| {
            if d.residual() > Decimal::ZERO && !d.draft && d.is_credit() {
                if ui.small_button(format!("{} Compensa", icon::ARROWS_LEFT_RIGHT)).on_hover_text("Scala la nota di credito dalle fatture aperte dello stesso soggetto").clicked() {
                    act.set(Some(DueAction::Compensate(d.id)));
                }
                if ui.small_button(icon::HAND_COINS).on_hover_text(if d.receivable { "Rimborso: il fornitore restituisce l'importo" } else { "Rimborso: l'importo viene restituito al cliente" }).clicked() {
                    act.set(Some(DueAction::Pay(d.id)));
                }
            } else if d.residual() > Decimal::ZERO && !d.draft && ui.small_button(format!("{} {}", icon::HAND_COINS, if d.receivable { "Incassa" } else { "Paga" })).clicked() {
                act.set(Some(DueAction::Pay(d.id)));
            }
            if (!d.paid.is_zero() || !d.writeoff.is_zero() || (d.residual() > Decimal::ZERO && !d.is_credit())) && ui.small_button(icon::CLOCK_COUNTER_CLOCKWISE).on_hover_text("Pagamenti registrati, annullamento, sposta il residuo").clicked() {
                act.set(Some(DueAction::History(d.id)));
            }
        }),
    ];
    // scadenze spuntate (quelle ancora in elenco)
    let ticked: Vec<&DueRow> = list.iter().filter(|d| st.due_grid.selected.contains(&d.id)).collect();
    // totali e pulsante di registrazione a sinistra, comandi dell'elenco a destra (sotto, se
    // non c'è spazio); i dati si preparano prima, l'azione del pulsante si esegue dopo
    let visible: Vec<&DueRow> = list.iter().filter(|d| st.due_grid.accepts(&cols, d)).collect();
    // le note di credito aperte riducono il residuo
    let overdue: Decimal = visible.iter().filter(|d| d.date < today && !d.is_credit()).map(|d| d.residual_eur()).sum();
    let total: Decimal = visible.iter().map(|d| d.signed_residual()).sum();
    let credits: Decimal = visible.iter().filter(|d| d.is_credit()).map(|d| d.residual_eur()).sum();
    drop(visible);
    let verb = if receivable_view { "Registra incasso" } else { "Registra pagamento" };
    let payable: Vec<&&DueRow> = ticked.iter().filter(|d| d.residual() > Decimal::ZERO && !d.draft).collect();
    let label = if payable.is_empty() { verb.to_string() } else { format!("{} su {}", verb, widgets::count(payable.len(), "spuntata", "spuntate")) };
    let mut register = false;
    super::theme::split_row(ui, "ledger:scadenze", |ui| {
        register = theme::primary(ui, icon::HAND_COINS, &label).on_hover_text("Un incasso (anche un acconto) su una o più fatture dello stesso cliente: si sceglie modalità, conto e riferimento, e quanto resta da saldare").clicked();
        ui.add_space(8.0);
        ui.label(RichText::new(format!("Residuo totale € {}   ·   di cui scaduto € {}", eur(total), eur(overdue))).strong());
        if !credits.is_zero() {
            ui.label(theme::muted(format!("· note di credito da compensare € {}", eur(credits))));
        }
    }, |ui| {
        st.due_grid.toolbar(ui, cx.store, cx.msgs, &cols, &list, "Scadenzario");
    });
    if register {
        let credit = payable.iter().find(|d| d.is_credit());
        if let Some(c) = credit {
            // nota di credito spuntata con delle fatture: si compensano
            let others: Vec<i64> = payable.iter().filter(|d| !d.is_credit()).map(|d| d.id).collect();
            st.comp = Some(super::payments::CompForm::new(cx.store, (**c).clone(), &others));
        } else if payable.is_empty() {
            st.pay = Some(super::payments::PayForm::empty(receivable_view));
        } else {
            let first = payable[0];
            let same = payable.iter().all(|d| d.receivable == first.receivable && d.party_id == first.party_id && d.party_name == first.party_name);
            if same {
                let ids: Vec<i64> = payable.iter().map(|d| d.id).collect();
                st.pay = Some(super::payments::PayForm::for_party(cx.store, first.party_id, &first.party_name, first.receivable, &ids));
            } else {
                cx.msgs.warn("Spuntare scadenze dello stesso cliente o fornitore (tutte entrate o tutte uscite)".to_string());
            }
        }
    }
    let avail = ui.available_height() - 4.0;
    st.due_grid.version = list_version;
    st.due_grid.empty = if !search.trim().is_empty() || st.until.is_some() {
        "Nessuna scadenza trovata"
    } else if st.only_open {
        "Niente da saldare: nessuna scadenza aperta"
    } else {
        "Nessuna scadenza"
    };
    let ev = st.due_grid.show(ui, cx.store, &cols, &list, |d| d.id, avail, true, 24.0);
    if let Some(d) = ev.opened.and_then(|id| list.iter().find(|d| d.id == id)) {
        cx.nav.push(Nav::OpenDocument(d.document_id));
    }
    match action.get() {
        Some(DueAction::Open(id)) => cx.nav.push(Nav::OpenDocument(id)),
        Some(DueAction::Pay(id)) => {
            if let Some(d) = list.iter().find(|d| d.id == id) {
                st.pay = Some(super::payments::PayForm::for_party(cx.store, d.party_id, &d.party_name, d.receivable, &[d.id]));
            }
        }
        Some(DueAction::Compensate(id)) => {
            if let Some(d) = list.iter().find(|d| d.id == id) {
                st.comp = Some(super::payments::CompForm::new(cx.store, d.clone(), &[]));
            }
        }
        Some(DueAction::History(id)) => {
            if let Some(d) = list.iter().find(|d| d.id == id) {
                st.history = Some(super::payments::History::new(d.clone()));
            }
        }
        None => {}
    }
}

/// Incassi e pagamenti registrati nel periodo, con annullamento.
fn receipts(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let gen = cx.store.generation();
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        ui.selectable_value(&mut st.due_filter, DueFilter::All, "Tutti");
        ui.selectable_value(&mut st.due_filter, DueFilter::Receivable, "Incassi");
        ui.selectable_value(&mut st.due_filter, DueFilter::Payable, "Pagamenti");
        ui.separator();
        ui.label("Dal");
        widgets::date_field(ui, "rec_from", &mut st.rec_from);
        ui.label("al");
        widgets::date_field(ui, "rec_to", &mut st.rec_to);
    });
    let (list, version) = super::memo(&ctx, "payments_list", gen, (st.rec_from, st.rec_to, st.due_filter), || {
        cx.store
            .payments(Some(st.rec_from), Some(st.rec_to))
            .unwrap_or_default()
            .into_iter()
            .filter(|p| match st.due_filter {
                DueFilter::Receivable => p.receivable,
                DueFilter::Payable => !p.receivable,
                DueFilter::All => true,
            })
            .collect::<Vec<_>>()
    });
    let cancel = std::cell::Cell::new(None);
    let open = std::cell::Cell::new(None);
    let (cancel_ref, open_ref) = (&cancel, &open);
    let cols: Vec<Col<PaymentRow>> = vec![
        Col::new("date", "Data", 90.0, |p: &PaymentRow| Val::Date(Some(p.date))),
        Col::text("dir", "Tipo", 80.0, |p: &PaymentRow| if p.receivable { "Incasso".to_string() } else { "Pagamento".to_string() }).group(),
        Col::text("party", "Soggetto", 220.0, |p: &PaymentRow| p.party_name.clone()).group().opens(|p: &PaymentRow| p.party_id.map(Ref::Party)),
        Col::text("mp", "Modalità", 120.0, |p: &PaymentRow| if p.mp_code.is_empty() { "Non indicata".to_string() } else if p.mp_code == openfatt_store::COMPENSATION { "Compensazione".to_string() } else { codes::describe(codes::MODALITA_PAGAMENTO, &p.mp_code).to_string() }).group(),
        Col::text("ref", "Riferimento", 150.0, |p: &PaymentRow| p.reference.clone()),
        Col::text("account", "Conto", 90.0, |p: &PaymentRow| p.account.clone()).group(),
        Col::text("docs", "Documenti", 300.0, super::payments::docs_text).render(move |ui: &mut egui::Ui, p: &PaymentRow| {
            for l in &p.lines {
                if ui.link(l.doc_label.split(" del ").next().unwrap_or(&l.doc_label)).on_hover_text(format!("{} · € {}", l.doc_label, eur(l.amount))).clicked() {
                    open_ref.set(Some(l.document_id));
                }
            }
        }),
        Col::text("notes", "Note", 160.0, |p: &PaymentRow| p.notes.clone()).hidden(),
        Col::money("amount", "Importo", 100.0, |p: &PaymentRow| p.total).total(),
        Col::text("act", "", 90.0, |_: &PaymentRow| String::new()).render(move |ui: &mut egui::Ui, p: &PaymentRow| {
            if ui.small_button(format!("{} Annulla", icon::ARROW_COUNTER_CLOCKWISE)).clicked() {
                cancel_ref.set(Some(p.id));
            }
        }),
    ];
    let visible: Vec<&PaymentRow> = list.iter().filter(|p| st.rec_grid.accepts(&cols, p)).collect();
    let money = |p: &&&PaymentRow| p.mp_code != openfatt_store::COMPENSATION;
    let ins: Decimal = visible.iter().filter(money).filter(|p| p.receivable).map(|p| p.total).sum();
    let outs: Decimal = visible.iter().filter(money).filter(|p| !p.receivable).map(|p| p.total).sum();
    super::theme::split_row(ui, "ledger:448", |ui| {
        ui.label(RichText::new(format!("{} registrazioni · incassati € {} · pagati € {}", visible.len(), eur(ins), eur(outs))).strong());
        }, |ui| {
            st.rec_grid.toolbar(ui, cx.store, cx.msgs, &cols, &list, "Incassi e pagamenti");
        });
    let avail = ui.available_height() - 4.0;
    st.rec_grid.version = version;
    st.rec_grid.show(ui, cx.store, &cols, &list, |p| p.id, avail, false, 26.0);
    if let Some(d) = open.get() {
        cx.nav.push(Nav::OpenDocument(d));
    }
    if let Some(id) = cancel.get() {
        st.confirm_cancel = Some(id);
    }
    if let Some(id) = st.confirm_cancel {
        let text = list
            .iter()
            .find(|p| p.id == id)
            .map(|p| format!("Annullare la registrazione del {} di € {} ({})? Le scadenze tornano da saldare per la loro quota e i movimenti di prima nota vengono eliminati.", p.date.format("%d/%m/%Y"), eur(p.total), p.party_name))
            .unwrap_or_else(|| "Annullare la registrazione?".into());
        match widgets::confirm(ui.ctx(), "Annulla registrazione", &text) {
            Some(true) => {
                cx.msgs.check(cx.store.cancel_payment(id), "Registrazione annullata");
                st.confirm_cancel = None;
            }
            Some(false) => st.confirm_cancel = None,
            None => {}
        }
    }
}

/// Clienti con pagamenti scaduti: scelta e preparazione dei solleciti.
fn reminders(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, list: &[ReminderCandidate], tpl: &MailTemplates) {
    if !st.rem_init {
        // proposta: chi ha un indirizzo e non è stato sollecitato da poco
        st.rem_sel = list.iter().filter(|c| (!c.email.is_empty() || !c.pec.is_empty()) && !c.recently_reminded).map(rem_key).collect();
        st.rem_init = true;
    }
    // insieme delle chiavi (prima un doppio ciclo: con migliaia di clienti bloccava la finestra)
    let keys: std::collections::HashSet<String> = list.iter().map(rem_key).collect();
    st.rem_sel.retain(|k| keys.contains(k));
    let total: Decimal = list.iter().map(|c| c.overdue_total).sum();
    ui.label(theme::muted(format!(
        "Clienti con pagamenti scaduti da più di {} giorni: {} · totale scaduto € {}. Il livello sale a ogni sollecito: promemoria, secondo sollecito, ultimo avviso (via PEC se il cliente ne ha una).",
        tpl.grace_days,
        list.len(),
        eur(total)
    )));
    ui.add_space(6.0);
    if list.is_empty() {
        theme::card(ui, "Nessun sollecito da inviare", |_| {}, |ui| {
            ui.label(theme::muted("Tutte le scadenze dei clienti sono incassate o entro la tolleranza impostata (Opzioni > Email e solleciti)."));
        });
        return;
    }
    if let Some(p) = &mut st.preparing {
        let start = std::time::Instant::now();
        while start.elapsed().as_millis() < 80 {
            let Some(c) = p.queue.pop_front() else { break };
            p.done.push(mailer::for_reminder(cx.store, &c, c.next_level, st.attach_pdfs, st.attach_statement));
        }
        if p.queue.is_empty() {
            cx.nav.push(Nav::Mail(std::mem::take(&mut p.done)));
            st.preparing = None;
        } else {
            widgets::working(ui.ctx(), "Preparazione dei solleciti", &format!("Pronti {} di {}", p.done.len(), p.done.len() + p.queue.len()));
        }
    }
    let selected: Vec<&ReminderCandidate> = list.iter().filter(|c| st.rem_sel.contains(&rem_key(c))).collect();
    ui.horizontal(|ui| {
        let n = selected.len();
        if theme::primary_enabled(ui, n > 0, icon::PAPER_PLANE_TILT, &format!("Prepara {} {}", n, if n == 1 { "sollecito" } else { "solleciti" })).clicked() {
            st.preparing = Some(Preparing { queue: selected.iter().map(|c| (*c).clone()).collect(), done: Vec::new() });
        }
        ui.checkbox(&mut st.attach_pdfs, "allega i PDF delle fatture scadute");
        ui.checkbox(&mut st.attach_statement, "allega l'estratto conto").on_hover_text("Tutti i movimenti con il saldo e il codice QR per pagare lo scaduto con un solo bonifico");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::ghost(ui, true, icon::GEAR, "Testi e tolleranza").clicked() {
                cx.nav.push(Nav::MailSettings);
            }
            if theme::ghost(ui, true, icon::SQUARE, "Nessuno").clicked() {
                st.rem_sel.clear();
            }
            if theme::ghost(ui, true, icon::CHECK_SQUARE, "Tutti").clicked() {
                st.rem_sel = list.iter().map(rem_key).collect();
            }
        });
    });
    ui.add_space(6.0);
    let avail = ui.available_height();
    let today = chrono::Local::now().date_naive();
    let mut toggle = None;
    let mut single = None;
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        TableBuilder::new(ui)
            .striped(false)
            .resizable(false)
            .max_scroll_height((avail - 40.0).max(120.0))
            .sense(egui::Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(34.0))
            .column(Column::remainder().at_least(180.0))
            .column(Column::initial(240.0))
            .column(Column::initial(80.0))
            .column(Column::initial(120.0))
            .column(Column::initial(80.0))
            .column(Column::initial(200.0))
            .column(Column::initial(150.0))
            .column(Column::initial(120.0))
            .header(30.0, |mut h| {
                for t in ["", "Cliente", "Indirizzo", ">Scadenze", ">Scaduto", ">Ritardo", "Ultimo sollecito", "Prossimo", ""] {
                    let name = |t: &str| theme::medium(t).size(13.0).color(theme::MUTED);
                    h.col(|ui| match t.strip_prefix('>') {
                        Some(t) => {
                            widgets::right(ui, name(t));
                        }
                        None => {
                            ui.label(name(t));
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(44.0, list.len(), |mut row| {
                    let c = &list[row.index()];
                    let key = rem_key(c);
                    let mut on = st.rem_sel.contains(&key);
                    row.set_selected(on);
                    row.col(|ui| {
                        if ui.checkbox(&mut on, "").changed() {
                            toggle = Some(key.clone());
                        }
                    });
                    row.col(|ui| {
                        match c.party_id {
                            Some(id) => {
                                quick::link(ui, c.party_name.clone(), Ref::Party(id));
                            }
                            None => {
                                ui.label(theme::medium(&c.party_name));
                            }
                        }
                    });
                    row.col(|ui| {
                        if !c.email.is_empty() {
                            ui.label(&c.email);
                        } else if !c.pec.is_empty() {
                            ui.label(format!("PEC {}", c.pec));
                        } else {
                            ui.label(RichText::new("nessun indirizzo").color(theme::NEGATIVE));
                        }
                    });
                    row.col(|ui| {
                        let tip: Vec<String> = c.dues.iter().map(|d| format!("{} - scad. {} - € {}", d.doc_label, d.date.format("%d/%m/%Y"), eur(d.residual_eur()))).collect();
                        widgets::right(ui, c.dues.len().to_string()).on_hover_text(tip.join("\n"));
                    });
                    row.col(|ui| {
                        widgets::right(ui, theme::medium(format!("€ {}", eur(c.overdue_total))));
                    });
                    row.col(|ui| {
                        widgets::right(ui, RichText::new(format!("{} gg", c.days_late)).color(if c.days_late > 60 { theme::NEGATIVE } else { theme::INK }));
                    });
                    row.col(|ui| match c.last_reminder {
                        Some((ts, lvl)) => {
                            let days = (today - ts.date()).num_days();
                            ui.label(RichText::new(format!("{} · {}", ts.format("%d/%m/%Y"), mailtext::reminder_level_label(lvl).to_lowercase())).color(if c.recently_reminded { theme::WARNING } else { theme::INK }))
                                .on_hover_text(format!("{}{}", match days { ..=0 => "oggi".to_string(), 1 => "ieri".to_string(), n => format!("{} giorni fa", n) }, if c.recently_reminded { ": ancora presto per un nuovo sollecito" } else { "" }));
                        }
                        None => {
                            ui.label(theme::muted("mai"));
                        }
                    });
                    row.col(|ui| {
                        let tone = match c.next_level {
                            1 => Tone::Neutral,
                            2 => Tone::Warning,
                            _ => Tone::Negative,
                        };
                        theme::pill(ui, mailtext::reminder_level_label(c.next_level), tone);
                    });
                    row.col(|ui| {
                        if theme::ghost(ui, true, icon::ENVELOPE_SIMPLE, "Sollecita").clicked() {
                            single = Some(key.clone());
                        }
                    });
                    if row.response().clicked() {
                        toggle = Some(key);
                    }
                });
            });
    });
    if let Some(k) = toggle {
        if !st.rem_sel.remove(&k) {
            st.rem_sel.insert(k);
        }
    }
    if let Some(k) = single {
        if let Some(c) = list.iter().find(|c| rem_key(c) == k) {
            cx.nav.push(Nav::Mail(vec![mailer::for_reminder(cx.store, c, c.next_level, st.attach_pdfs, st.attach_statement)]));
        }
    }
}

fn ui_text() -> egui::Color32 {
    egui::Color32::from_rgb(40, 40, 40)
}

pub fn show_cash(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let gen = cx.store.generation();
    let ctx = ui.ctx().clone();
    let (accounts, _) = super::memo(&ctx, "accounts", gen, (), || cx.store.accounts().unwrap_or_default());
    theme::title_row(ui, &[], "Prima nota", None, |ui| {
        if theme::primary(ui, icon::PLUS, "Movimento").on_hover_text("Entrata o uscita scritta a mano").clicked() {
            st.new_entry = Some((CashEntry::default(), false));
        }
        super::accounting::toolbar(ui, cx, &mut st.acc, &accounts);
    });

    let mut close = false;
    if let Some((e, is_out)) = &mut st.new_entry {
        crate::ui::theme::window("Nuovo movimento").resizable(false).show(ui.ctx(), |ui| {
            egui::Grid::new("cash_new").num_columns(2).spacing([12.0, 7.0]).show(ui, |ui| {
                ui.label("Data");
                widgets::date_field(ui, "ce_date", &mut e.date);
                ui.end_row();
                ui.label("Tipo");
                ui.horizontal(|ui| {
                    theme::choice(ui, is_out, false, "Entrata");
                    theme::choice(ui, is_out, true, "Uscita");
                });
                ui.end_row();
                ui.label("Descrizione");
                widgets::sized(ui, egui::TextEdit::singleline(&mut e.description), 300.0);
                ui.end_row();
                ui.label("Importo");
                widgets::money_field(ui, "ce_amount", &mut e.amount, 100.0, 2);
                ui.end_row();
                ui.label("Conto");
                widgets::account_field(ui, &mut e.account, &accounts, 200.0);
                ui.end_row();
                ui.label("Voce");
                ui.horizontal(|ui| {
                    widgets::sized(ui, egui::TextEdit::singleline(&mut e.category).hint_text("es. Affitto, Utenze"), 200.0);
                    super::accounting::category_menu(ui, cx.store, &mut e.category);
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::CHECK, "Registra").clicked() {
                    let mut entry = e.clone();
                    entry.amount = if *is_out { -entry.amount.abs() } else { entry.amount.abs() };
                    if cx.msgs.check(cx.store.add_cash_entry(&entry), "Movimento registrato").is_some() {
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
        st.new_entry = None;
    }

    super::accounting::windows(ui.ctx(), cx, &mut st.acc, &accounts);
    let (balances, _) = super::memo(&ctx, "account_balances", gen, (), || cx.store.account_balances().unwrap_or_default());
    // periodo e conto, poi il saldo di ogni conto a oggi: nome e importo vanno a capo insieme
    ui.horizontal_wrapped(|ui| {
        ui.label("Dal");
        widgets::date_field(ui, "cash_from", &mut st.cash_from);
        ui.label("al");
        widgets::date_field(ui, "cash_to", &mut st.cash_to);
        egui::ComboBox::from_id_salt("cash_acc_f").width(150.0).selected_text(st.cash_account.clone().unwrap_or_else(|| "Tutti i conti".into())).show_ui(ui, |ui| {
            ui.selectable_value(&mut st.cash_account, None, "Tutti i conti");
            for a in accounts.iter() {
                ui.selectable_value(&mut st.cash_account, Some(a.clone()), a);
            }
        });
        for b in balances.iter() {
            let mut j = theme::subline(&[(&format!("{}  ", b.account), false)]);
            let color = if b.balance.is_sign_negative() { theme::NEGATIVE } else { theme::INK };
            j.append(&format!("€ {}", eur(b.balance)), 0.0, egui::TextFormat { font_id: egui::FontId::new(14.0, theme::medium_family()), color, valign: egui::Align::Center, ..Default::default() });
            ui.add_space(10.0);
            ui.add(egui::Label::new(j).extend()).on_hover_text("Saldo del conto a oggi, con il saldo iniziale");
        }
    });
    ui.add_space(4.0);
    let (list, list_version) = super::memo(&ctx, "cash_entries", gen, (st.cash_from, st.cash_to, st.cash_account.clone()), || cx.store.cash_entries(Some(st.cash_from), Some(st.cash_to), st.cash_account.as_deref()).unwrap_or_default());
    let delete_req = std::cell::Cell::new(None);
    let open_req = std::cell::Cell::new(None);
    let (delete_ref, open_ref) = (&delete_req, &open_req);
    let cols: Vec<Col<CashEntry>> = vec![
        Col::new("date", "Data", 90.0, |e: &CashEntry| Val::Date(Some(e.date))),
        Col::text("desc", "Descrizione", 380.0, |e: &CashEntry| e.description.clone()).render(move |ui: &mut egui::Ui, e: &CashEntry| match e.document_id {
            Some(d) => {
                if ui.link(&e.description).clicked() {
                    open_ref.set(Some(d));
                }
            }
            None => {
                ui.label(&e.description);
            }
        }),
        Col::text("account", "Conto", 110.0, |e: &CashEntry| e.account.clone()).group(),
        Col::text("cat", "Categoria", 130.0, |e: &CashEntry| e.category.clone()).group(),
        Col::text("how", "Modalità", 170.0, |e: &CashEntry| if e.payment_id.is_some() { openfatt_store::method_text(&e.method, &e.reference) } else { String::new() }),
        Col::text("month", "Mese", 80.0, |e: &CashEntry| e.date.format("%Y-%m").to_string()).hidden().group(),
        Col::money("in", "Entrate", 100.0, |e: &CashEntry| e.amount.max(Decimal::ZERO)).total(),
        Col::money("out", "Uscite", 100.0, |e: &CashEntry| (-e.amount).max(Decimal::ZERO)).total(),
        Col::text("act", "", 34.0, |_: &CashEntry| String::new()).render(move |ui: &mut egui::Ui, e: &CashEntry| {
            if e.due_date_id.is_none() && e.payment_id.is_none() && theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                delete_ref.set(Some(e.id));
            }
        }),
    ];
    let visible: Vec<&CashEntry> = list.iter().filter(|e| st.cash_grid.accepts(&cols, e)).collect();
    let ins: Decimal = visible.iter().filter(|e| e.amount > Decimal::ZERO).map(|e| e.amount).sum();
    let outs: Decimal = visible.iter().filter(|e| e.amount < Decimal::ZERO).map(|e| -e.amount).sum();
    super::theme::split_row(ui, "ledger:754", |ui| {
        ui.label(format!("Nel periodo: entrate € {} · uscite € {} · saldo € {}", eur(ins), eur(outs), eur(ins - outs)));
        }, |ui| {
            st.cash_grid.toolbar(ui, cx.store, cx.msgs, &cols, &list, "Prima nota");
        });
    let avail = ui.available_height() - 4.0;
    st.cash_grid.version = list_version;
    st.cash_grid.show(ui, cx.store, &cols, &list, |e| e.id, avail, false, 22.0);
    if let Some(d) = open_req.get() {
        cx.nav.push(Nav::OpenDocument(d));
    }
    let ask = delete_req.get().and_then(|id| list.iter().find(|e| e.id == id)).map(|e| (e.id, format!("Eliminare il movimento del {} «{}» di € {}?", e.date.format("%d/%m/%Y"), widgets::truncate(&e.description, 80), eur(e.amount))));
    if let Some(id) = widgets::ask_first(&ctx, "Elimina movimento", ask) {
        cx.msgs.check(cx.store.delete_cash_entry_linked(id), "Movimento eliminato");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::headless::Headless;

    /// Chi legge un accredito in banca scrive la cifra e trova la scadenza; con il numero del
    /// documento si trova quel documento e non tutti quelli che contengono la cifra.
    #[test]
    fn scadenza_cercata_per_importo_e_numero() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let open = s.due_list(true, None).unwrap();
        let mut st = State { due_filter: DueFilter::All, ..Default::default() };
        let (mut nav, mut msgs) = (Vec::new(), crate::ui::Msgs::default());
        let mut x = Headless::new();
        macro_rules! shown {
            ($text:expr) => {{
                st.search = $text;
                for _ in 0..2 {
                    x.settle(&mut |c: &egui::Context| {
                        egui::CentralPanel::default().show(c, |ui| show_dues(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &mut st));
                    });
                }
                open.iter().filter(|d| x.shows(&d.doc_label)).map(|d| d.doc_label.clone()).collect::<BTreeSet<_>>()
            }};
        }
        let everything = shown!(String::new());
        assert!(everything.len() > 2, "{:?}", everything);
        let one = open.iter().find(|d| open.iter().filter(|x| x.residual() == d.residual() || x.amount == d.residual()).count() == 1).unwrap();
        assert_eq!(shown!(eur(one.residual())), BTreeSet::from([one.doc_label.clone()]));
        // per nome, con le parole al contrario e senza badare alle maiuscole
        let words: Vec<&str> = one.party_name.split_whitespace().collect();
        let back = words.iter().rev().copied().collect::<Vec<_>>().join(" ").to_uppercase();
        let found = shown!(back.clone());
        assert!(found.contains(&one.doc_label) && open.iter().filter(|d| found.contains(&d.doc_label)).all(|d| d.party_name == one.party_name), "{}: {:?}", back, found);
        assert!(shown!("nessuno si chiama così".into()).is_empty());
    }
}
