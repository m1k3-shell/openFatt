//! Prima nota avanzata: piano dei conti con transcodifica per lo studio, saldi iniziali,
//! giroconti, riconciliazione dell'estratto conto (camt.053 o CSV), versamenti F24 ed
//! esportazione per il commercialista.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, RichText};
use openfatt_store::{AccountKind, ChartOfAccounts, F24Item, LedgerAccount, ReconLine, ReconMatch};
use rust_decimal::Decimal;

use super::theme::{self, icon, Tone};
use super::widgets::{self, eur, GRAY, RED};
use super::{Ctx, Nav};

fn month_name(m: u32) -> &'static str {
    openfatt_core::calendar::MONTHS.get((m.max(1) - 1) as usize).copied().unwrap_or("")
}

#[derive(Default)]
pub struct State {
    chart: Option<ChartOfAccounts>,
    transfer: Option<(String, String, NaiveDate, Decimal, String)>,
    opening: Option<(String, NaiveDate, Decimal)>,
    recon: Option<(String, Vec<(bool, ReconLine)>, String)>,
    f24: Option<(i32, u32, Vec<F24Item>, NaiveDate, String)>,
    export: Option<(NaiveDate, NaiveDate)>,
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

impl State {
    /// Riconciliazione già aperta su un estratto conto (collaudi e catture dello schermo).
    pub fn with_statement(store: &openfatt_store::Store, file: &std::path::Path, account: &str) -> Self {
        let mut st = State::default();
        if let Ok(s) = openfatt_bank::movements::read_file(file) {
            if let Ok(r) = store.reconcile(account, &s.lines) {
                st.recon = Some((account.to_string(), r.into_iter().map(|l| (!matches!(l.matched, ReconMatch::Recorded(_)), l)).collect(), statement_info(&s)));
            }
        }
        st
    }

    /// Finestra per lo studio già aperta dall'inizio dell'anno (catture dello schermo).
    pub fn with_export() -> Self {
        let t = chrono::Local::now().date_naive();
        State { export: Some((NaiveDate::from_ymd_opt(t.year(), 1, 1).unwrap(), t)), ..Default::default() }
    }

    pub fn with_chart(store: &openfatt_store::Store) -> Self {
        State { chart: Some(store.chart_of_accounts().unwrap_or_default()), ..Default::default() }
    }

    pub fn with_f24(store: &openfatt_store::Store, cx_year: i32, month: u32) -> Self {
        let bank = store.chart_of_accounts().unwrap_or_default().accounts.iter().find(|a| a.name.to_lowercase().contains("banc")).map(|a| a.name.clone()).unwrap_or_else(|| "Banca".into());
        let mut st = State { f24: Some((cx_year, month, Vec::new(), chrono::Local::now().date_naive(), bank)), ..Default::default() };
        if let Ok(p) = store.f24_proposals(cx_year, month) {
            if let Some((_, _, items, date, _)) = st.f24.as_mut() {
                *items = p.iter().flat_map(|x| x.items.clone()).collect();
                if let Some(f) = p.first() {
                    *date = f.due;
                }
            }
        }
        st
    }
}

/// Cosa c'è nell'estratto conto letto: movimenti, conto e saldi, se il file li dice.
fn statement_info(s: &openfatt_bank::camt::Statement) -> String {
    format!(
        "{}{}{}",
        widgets::count(s.lines.len(), "movimento", "movimenti"),
        if s.iban.is_empty() { String::new() } else { format!(" · IBAN {}", s.iban) },
        match (s.opening, s.closing) {
            (Some(o), Some(c)) => format!(" · saldo iniziale € {} finale € {}", eur(o), eur(c)),
            _ => String::new(),
        }
    )
}

/// Pulsanti della barra della prima nota, nell'ordine di una barra che si riempie da destra.
pub fn toolbar(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, accounts: &[String]) {
    let first = accounts.first().cloned().unwrap_or_else(|| "Cassa".into());
    let bank = accounts.iter().find(|a| a.to_lowercase().contains("banc")).cloned().unwrap_or_else(|| "Banca".into());
    if theme::button(ui, icon::ARROWS_LEFT_RIGHT, "Giroconto").on_hover_text("Prelievo, versamento, ricarica: da un conto all'altro").clicked() {
        st.transfer = Some((first.clone(), bank.clone(), today(), Decimal::ZERO, String::new()));
    }
    if theme::button(ui, "", "Saldo iniziale").on_hover_text("Saldo di un conto alla data di inizio").clicked() {
        st.opening = Some((first.clone(), NaiveDate::from_ymd_opt(today().year(), 1, 1).unwrap(), Decimal::ZERO));
    }
    if theme::button(ui, icon::BANK, "Estratto conto...").on_hover_text("Riconcilia i movimenti scaricati dalla banca: Excel, CSV o camt.053 (XML)").clicked() {
        if let Some(p) = rfd::FileDialog::new().add_filter("Estratto conto", &["xlsx", "xls", "ods", "csv", "txt", "xml"]).pick_file() {
            match openfatt_bank::movements::read_file(&p) {
                Ok(s) => {
                    let chart = cx.store.chart_of_accounts().unwrap_or_default();
                    let account = chart.accounts.iter().find(|a| !a.iban.trim().is_empty() && a.iban.replace(' ', "").eq_ignore_ascii_case(&s.iban)).map(|a| a.name.clone()).unwrap_or(bank.clone());
                    let info = statement_info(&s);
                    match cx.store.reconcile(&account, &s.lines) {
                        Ok(r) => st.recon = Some((account, r.into_iter().map(|l| (!matches!(l.matched, ReconMatch::Recorded(_)), l)).collect(), info)),
                        Err(e) => cx.msgs.err(e.to_string()),
                    }
                }
                Err(e) => cx.msgs.err(e),
            }
        }
    }
    if theme::button(ui, "", "F24").on_hover_text("Ritenute e IVA da versare, registro dei versamenti").clicked() {
        let t = today();
        let (y, m) = if t.month() == 1 { (t.year() - 1, 12) } else { (t.year(), t.month() - 1) };
        st.f24 = Some((y, m, Vec::new(), t, bank.clone()));
        load_f24(cx, st);
    }
    if theme::button(ui, "", "Piano dei conti").clicked() {
        st.chart = Some(cx.store.chart_of_accounts().unwrap_or_default());
    }
    if theme::button(ui, icon::EXPORT, "Per lo studio...").on_hover_text("Fatture elettroniche del periodo (ZIP), prima nota e registri IVA in CSV con i codici del commercialista").clicked() {
        let t = today();
        st.export = Some((NaiveDate::from_ymd_opt(t.year(), 1, 1).unwrap(), t));
    }
}

fn load_f24(cx: &mut Ctx, st: &mut State) {
    if let Some((y, m, items, date, _)) = st.f24.as_mut() {
        match cx.store.f24_proposals(*y, *m) {
            Ok(p) => {
                *items = p.iter().flat_map(|x| x.items.clone()).collect();
                if let Some(first) = p.first() {
                    *date = first.due;
                }
            }
            Err(e) => cx.msgs.err(e.to_string()),
        }
    }
}

/// Categorie proposte per i movimenti (voci del piano dei conti).
pub fn category_menu(ui: &mut egui::Ui, store: &openfatt_store::Store, value: &mut String) {
    let chart = store.chart_of_accounts().unwrap_or_default();
    theme::menu(ui, icon::CARET_DOWN, |ui| {
        for kind in [AccountKind::Income, AccountKind::Expense] {
            ui.label(RichText::new(kind.label()).small().color(GRAY));
            for a in chart.accounts.iter().filter(|a| a.kind == kind) {
                if ui.button(&a.name).clicked() {
                    *value = a.name.clone();
                    ui.close_menu();
                }
            }
        }
    });
}

pub fn windows(ctx: &egui::Context, cx: &mut Ctx, st: &mut State, accounts: &[String]) {
    transfer_window(ctx, cx, st, accounts);
    opening_window(ctx, cx, st, accounts);
    recon_window(ctx, cx, st);
    f24_window(ctx, cx, st, accounts);
    chart_window(ctx, cx, st);
    export_window(ctx, cx, st);
}

fn account_combo(ui: &mut egui::Ui, id: &str, value: &mut String, accounts: &[String]) {
    egui::ComboBox::from_id_salt(id).width(160.0).selected_text(value.clone()).show_ui(ui, |ui| {
        for a in accounts {
            ui.selectable_value(value, a.clone(), a);
        }
    });
}

fn transfer_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State, accounts: &[String]) {
    let Some((from, to, date, amount, text)) = st.transfer.as_mut() else { return };
    let mut close = false;
    crate::ui::theme::window("Giroconto").resizable(false).show(ctx, |ui| {
        egui::Grid::new("giro").num_columns(2).spacing([12.0, 7.0]).show(ui, |ui| {
            ui.label("Data");
            widgets::date_field(ui, "giro_date", date);
            ui.end_row();
            ui.label("Dal conto");
            account_combo(ui, "giro_from", from, accounts);
            ui.end_row();
            ui.label("Al conto");
            widgets::account_field(ui, to, accounts, 160.0);
            ui.end_row();
            ui.label("Importo");
            widgets::money_field(ui, "giro_amount", amount, 100.0, 2);
            ui.end_row();
            ui.label("Descrizione");
            widgets::sized(ui, egui::TextEdit::singleline(text).hint_text("es. versamento contanti"), 260.0);
            ui.end_row();
        });
        ui.add_space(4.0);
        ui.label(theme::muted("Due movimenti che si annullano: non sono né entrate né uscite."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::CHECK, "Registra").clicked() && cx.msgs.check(cx.store.transfer(from, to, *date, *amount, text), "Giroconto registrato").is_some() {
                close = true;
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if close {
        st.transfer = None;
    }
}

fn opening_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State, accounts: &[String]) {
    let Some((account, date, amount)) = st.opening.as_mut() else { return };
    let mut close = false;
    crate::ui::theme::window("Saldo iniziale").resizable(false).show(ctx, |ui| {
        ui.set_max_width(ui.available_width().min(380.0));
        egui::Grid::new("opening").num_columns(2).spacing([12.0, 7.0]).show(ui, |ui| {
            ui.label("Conto");
            widgets::account_field(ui, account, accounts, 160.0);
            ui.end_row();
            ui.label("Alla data");
            widgets::date_field(ui, "op_date", date);
            ui.end_row();
            ui.label("Saldo €");
            widgets::money_field(ui, "op_amount", amount, 110.0, 2);
            ui.end_row();
        });
        ui.add_space(4.0);
        ui.label(theme::muted("Negativo se il conto è in rosso. Sostituisce il saldo iniziale già inserito per il conto."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::CHECK, "Salva").clicked() && cx.msgs.check(cx.store.set_opening_balance(account, *date, *amount), "Saldo iniziale salvato").is_some() {
                close = true;
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if close {
        st.opening = None;
    }
}

fn recon_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let Some((account, rows, info)) = st.recon.as_mut() else { return };
    let mut close = false;
    let mut apply = false;
    let chart = cx.store.chart_of_accounts().unwrap_or_default();
    crate::ui::theme::window(format!("{}  Riconciliazione dell'estratto conto", icon::BANK)).id(egui::Id::new("recon")).resizable(true).default_size([1200.0, 560.0]).show(ctx, |ui| {
        let narrow = ui.ctx().screen_rect().width() < 1100.0;
        if !narrow {
            ui.set_min_width(1000.0);
        }
        ui.horizontal(|ui| {
            ui.label("Conto in prima nota:");
            ui.label(theme::medium(account.as_str()));
            ui.label(theme::muted(format!("· {}", info)));
        });
        ui.label(theme::muted("Le righe già in prima nota restano come sono. Per le altre si propone l'incasso o il pagamento della scadenza aperta con lo stesso importo, oppure un movimento nuovo con la voce scelta."));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            // causale e proposta si dividono il posto che le altre colonne lasciano libero
            let (gap, entry_w) = if narrow { (8.0, 110.0) } else { (12.0, 150.0) };
            let free = if narrow { (ui.available_width() - 392.0).max(320.0) } else { (ui.available_width() - 490.0).max(420.0) };
            let (text_w, note_w) = ((free * 0.46).floor(), (free * 0.54).floor());
            egui::Grid::new("recon_grid").striped(true).num_columns(6).spacing([gap, 6.0]).show(ui, |ui| {
                widgets::heads(ui, &["", "Data", ">Importo", "Controparte e causale", "Proposta", "Voce"]);
                for (i, (on, r)) in rows.iter_mut().enumerate() {
                    let recorded = matches!(r.matched, ReconMatch::Recorded(_));
                    ui.add_enabled(!recorded, egui::Checkbox::new(on, ""));
                    ui.label(r.line.date.format("%d/%m/%Y").to_string());
                    widgets::right(ui, RichText::new(eur(r.line.amount)).color(if r.line.amount < Decimal::ZERO { RED } else { theme::INK }));
                    ui.horizontal(|ui| {
                        ui.set_width(text_w);
                        let text = format!("{}  {}", r.line.counterparty, r.line.remittance);
                        let whole = [&r.line.counterparty, &r.line.remittance, &r.line.reference].into_iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join("\n");
                        ui.add(egui::Label::new(text.trim()).truncate()).on_hover_text(whole);
                    });
                    ui.horizontal(|ui| {
                        ui.set_width(note_w);
                        let (what, tone) = match &r.matched {
                            ReconMatch::Recorded(_) => ("già registrato", Tone::Positive),
                            ReconMatch::Dues(_) if r.line.amount > Decimal::ZERO => ("incasso", Tone::Neutral),
                            ReconMatch::Dues(_) => ("pagamento", Tone::Neutral),
                            ReconMatch::New(_) => ("nuovo movimento", Tone::Warning),
                        };
                        theme::pill(ui, what, tone);
                        if !r.note.is_empty() && !matches!(r.matched, ReconMatch::New(_)) {
                            let note = if recorded { theme::muted(r.note.as_str()) } else { RichText::new(r.note.as_str()) };
                            ui.add(egui::Label::new(note).truncate()).on_hover_text(r.note.as_str());
                        }
                    });
                    match &mut r.matched {
                        ReconMatch::Recorded(_) => {
                            ui.label("");
                        }
                        ReconMatch::Dues(_) => {
                            if theme::ghost(ui, true, "", "Movimento libero").on_hover_text("Non è il pagamento di questa scadenza").clicked() {
                                r.matched = ReconMatch::New(String::new());
                            }
                        }
                        ReconMatch::New(cat) => {
                            ui.horizontal(|ui| {
                                widgets::sized(ui, egui::TextEdit::singleline(cat).hint_text("voce"), entry_w);
                                let mut c = cat.clone();
                                ui.push_id(("recon_cat", i), |ui| {
                                    theme::menu(ui, icon::CARET_DOWN, |ui| {
                                        for a in chart.accounts.iter().filter(|a| matches!(a.kind, AccountKind::Income | AccountKind::Expense)) {
                                            if ui.button(&a.name).clicked() {
                                                c = a.name.clone();
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                });
                                *cat = c;
                            });
                        }
                    }
                    ui.end_row();
                }
            });
        });
        let n = rows.iter().filter(|(on, r)| *on && !matches!(r.matched, ReconMatch::Recorded(_))).count();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::primary_enabled(ui, n > 0, icon::CHECK, &format!("Registra {}", widgets::count(n, "movimento", "movimenti"))).clicked() {
                apply = true;
            }
            if theme::button(ui, icon::X, "Chiudi").clicked() {
                close = true;
            }
        });
    });
    if apply {
        let chosen: Vec<ReconLine> = rows.iter().filter(|(on, _)| *on).map(|(_, r)| r.clone()).collect();
        if let Some(n) = cx.msgs.check(cx.store.apply_reconciliation(account, &chosen), "") {
            cx.msgs.ok(format!("{} in {}", widgets::count(n, "movimento registrato", "movimenti registrati"), account));
            close = true;
        }
    }
    if close {
        st.recon = None;
    }
}

fn f24_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State, accounts: &[String]) {
    if st.f24.is_none() {
        return;
    }
    let mut close = false;
    let mut reload = false;
    let mut record = false;
    let mut delete = None;
    let year = st.f24.as_ref().map(|f| f.0).unwrap_or_default();
    let (register, _) = super::memo(ctx, "f24_register", cx.store.generation(), year, || cx.store.f24_payments(year).unwrap_or_default());
    let Some((y, m, items, date, account)) = st.f24.as_mut() else { return };
    crate::ui::theme::window("Versamenti F24").resizable(true).default_width(720.0).show(ctx, |ui| {
        ui.set_min_width(700.0);
        ui.horizontal(|ui| {
            ui.label("Pagamenti e liquidazione del mese");
            egui::ComboBox::from_id_salt("f24_m").width(110.0).selected_text(month_name(*m)).show_ui(ui, |ui| {
                for i in 1..=12u32 {
                    reload |= ui.selectable_value(m, i, month_name(i)).changed();
                }
            });
            reload |= widgets::year_field(ui, y);
        });
        ui.add_space(4.0);
        ui.label(theme::muted("Ritenute operate sui compensi pagati nel mese (codice 1040, lavoro autonomo e provvigioni) e IVA del periodo che si chiude, se va versata: il commercialista o l'home banking compilano il modello con questi importi. Nei mesi di fine trimestre anche l'imposta di bollo delle fatture elettroniche (2521-2524), con la scadenza che tiene conto della soglia di 5.000 €: confrontarla con l'importo calcolato dall'Agenzia nel portale Fatture e Corrispettivi prima di versare."));
        ui.add_space(8.0);
        let mut remove = None;
        egui::Grid::new("f24_items").striped(true).num_columns(6).spacing([12.0, 5.0]).show(ui, |ui| {
            widgets::heads(ui, &["Codice tributo", "Descrizione", "Rif. (mese)", "Anno", ">Importo", ""]);
            for (i, it) in items.iter_mut().enumerate() {
                widgets::sized(ui, egui::TextEdit::singleline(&mut it.code), 60.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut it.label), 260.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut it.period), 50.0);
                ui.label(it.year.to_string());
                widgets::money_field(ui, ("f24_amt", i), &mut it.amount, 100.0, 2);
                if theme::row_button(ui, icon::TRASH, "Togli la voce").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            items.remove(i);
        }
        ui.add_space(4.0);
        if theme::button(ui, icon::PLUS, "Voce").clicked() {
            items.push(F24Item { year: *y, ..Default::default() });
        }
        let total: Decimal = items.iter().map(|i| i.amount).sum();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.set_min_height(theme::BUTTON);
            ui.label(theme::bold(format!("Totale € {}", eur(total))));
            ui.label("versato il");
            widgets::date_field(ui, "f24_date", date);
            ui.label("dal conto");
            account_combo(ui, "f24_acc", account, accounts);
            if theme::primary_enabled(ui, total > Decimal::ZERO, icon::CHECK, "Registra versamento").clicked() {
                record = true;
            }
        });
        ui.add_space(10.0);
        theme::rule(ui);
        ui.add_space(8.0);
        ui.label(theme::medium(format!("Versamenti registrati nel {}", y)));
        if register.is_empty() {
            ui.label(theme::muted("Nessuno."));
        } else {
            egui::ScrollArea::vertical().id_salt("f24_done").max_height(170.0).show(ui, |ui| {
                egui::Grid::new("f24_register").striped(true).num_columns(5).spacing([14.0, 5.0]).show(ui, |ui| {
                    widgets::heads(ui, &["Data", ">Importo", "Conto", "", "Voci"]);
                    for p in register.iter() {
                        ui.label(p.date.format("%d/%m/%Y").to_string());
                        widgets::right(ui, eur(p.total));
                        ui.label(&p.account);
                        if theme::row_button(ui, icon::TRASH, "Annulla il versamento e il movimento di prima nota").clicked() {
                            delete = Some(p.id);
                        }
                        ui.add(egui::Label::new(theme::muted(p.items.iter().map(|i| format!("{} {}", i.code, eur(i.amount))).collect::<Vec<_>>().join(" · "))).truncate());
                        ui.end_row();
                    }
                });
            });
        }
        ui.add_space(8.0);
        close = theme::footer(ui, |ui| theme::button(ui, icon::X, "Chiudi").clicked());
    });
    if record {
        let (d, a, it) = (*date, account.clone(), items.clone());
        if cx.msgs.check(cx.store.record_f24(d, &a, &it), "Versamento F24 registrato in prima nota").is_some() {
            items.clear();
        }
    }
    let ask = delete.and_then(|id| register.iter().find(|p| p.id == id)).map(|p| (p.id, format!("Annullare il versamento F24 del {} di € {}? Si elimina anche il movimento di prima nota.", p.date.format("%d/%m/%Y"), eur(p.total))));
    if let Some(id) = widgets::ask_first(ctx, "Annulla versamento", ask) {
        cx.msgs.check(cx.store.delete_f24(id), "Versamento annullato");
    }
    if reload {
        load_f24(cx, st);
    }
    if close {
        st.f24 = None;
    }
}

fn chart_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let Some(c) = st.chart.as_mut() else { return };
    let mut close = false;
    let mut save = false;
    crate::ui::theme::window("Piano dei conti").resizable(true).default_size([980.0, 560.0]).show(ctx, |ui| {
        let narrow = ui.ctx().screen_rect().width() < 1010.0;
        if !narrow {
            ui.set_min_width(940.0);
        }
        // codice, nome, tipo, gruppo, codice dello studio, IBAN
        let w = if narrow { [44.0, 130.0, 112.0, 120.0, 74.0, 146.0] } else { [50.0, 170.0, 130.0, 196.0, 90.0, 200.0] };
        ui.label(theme::muted("Conti finanziari (cassa, banche) e voci di entrata e di uscita della prima nota, con il codice del conto nel programma del commercialista per l'esportazione."));
        ui.add_space(4.0);
        let mut remove = None;
        // il resto della finestra (codici IVA, studio, pulsanti) deve restare in vista
        let room = (ui.ctx().screen_rect().height() - 500.0).clamp(150.0, 330.0);
        egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
            egui::Grid::new("chart").striped(true).num_columns(7).spacing([8.0, 4.0]).show(ui, |ui| {
                widgets::heads(ui, &["Codice", "Nome", "Tipo", "Gruppo", "Codice studio", "IBAN (banche)", ""]);
                for (i, a) in c.accounts.iter_mut().enumerate() {
                    ui.add_sized([w[0], 20.0], egui::TextEdit::singleline(&mut a.code));
                    ui.add_sized([w[1], 20.0], egui::TextEdit::singleline(&mut a.name));
                    egui::ComboBox::from_id_salt(("chart_kind", i)).width(w[2]).truncate().selected_text(a.kind.label()).show_ui(ui, |ui| {
                        for k in [AccountKind::Resource, AccountKind::Income, AccountKind::Expense, AccountKind::Technical] {
                            ui.selectable_value(&mut a.kind, k, k.label());
                        }
                    });
                    ui.add_sized([w[3], 20.0], egui::TextEdit::singleline(&mut a.group));
                    ui.add_sized([w[4], 20.0], egui::TextEdit::singleline(&mut a.export_code));
                    ui.add_enabled_ui(a.kind == AccountKind::Resource, |ui| ui.add_sized([w[5], 20.0], egui::TextEdit::singleline(&mut a.iban)));
                    if theme::row_button(ui, icon::TRASH, "Togli il conto").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(i) = remove {
            c.accounts.remove(i);
        }
        ui.add_space(6.0);
        if theme::button(ui, icon::PLUS, "Conto").clicked() {
            c.accounts.push(LedgerAccount { kind: AccountKind::Expense, ..Default::default() });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Conto studio incassi da clienti");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.customers_code), 90.0);
            ui.label("pagamenti a fornitori");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.suppliers_code), 90.0);
        });
        ui.horizontal(|ui| {
            ui.label("Email dello studio");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.accountant_email).hint_text("per mandare fatture e registri del periodo"), 260.0);
        });
        ui.label(theme::medium("Codici IVA dello studio"));
        let vats = cx.store.vat_codes().unwrap_or_default();
        egui::Grid::new("chart_vat").num_columns(6).spacing([10.0, 4.0]).show(ui, |ui| {
            let mut n = 0;
            for v in vats.iter().filter(|v| v.active) {
                let key = v.natura.clone().filter(|_| v.rate.is_zero()).unwrap_or_else(|| v.rate.normalize().to_string());
                if c.vat_codes.iter().filter(|(k, _)| *k == key).count() == 0 {
                    c.vat_codes.push((key.clone(), String::new()));
                }
                if let Some(slot) = c.vat_codes.iter_mut().find(|(k, _)| *k == key) {
                    ui.label(format!("{}  {}", v.code, widgets::truncate(&v.description, 26)));
                    widgets::sized(ui, egui::TextEdit::singleline(&mut slot.1).hint_text(key.as_str()), 70.0);
                    n += 1;
                    if n % if narrow { 2 } else { 3 } == 0 {
                        ui.end_row();
                    }
                }
            }
        });
        ui.add_space(4.0);
        theme::footer(ui, |ui| {
            if theme::primary(ui, icon::CHECK, "Salva").clicked() {
                save = true;
            }
            if theme::button(ui, icon::X, "Chiudi").clicked() {
                close = true;
            }
        });
    });
    if save {
        let mut c = c.clone();
        c.vat_codes.retain(|(_, v)| !v.trim().is_empty());
        if cx.msgs.check(cx.store.set_chart_of_accounts(&c), "Piano dei conti salvato").is_some() {
            close = true;
        }
    }
    if close {
        st.chart = None;
    }
}

fn export_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let Some((from, to)) = st.export.as_mut() else { return };
    let mut close = false;
    crate::ui::theme::window("Esportazione per il commercialista").resizable(false).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Dal");
            widgets::date_field(ui, "exp_from", from);
            ui.label("al");
            widgets::date_field(ui, "exp_to", to);
        });
        ui.add_space(4.0);
        ui.label(theme::muted("File CSV (separatore punto e virgola) con i codici del piano dei conti: lo studio li importa con il tracciato libero del suo programma."));
        ui.horizontal(|ui| {
            let save = |name: &str, data: Result<String, openfatt_store::StoreError>, cx: &mut Ctx| {
                match data {
                    Ok(text) => {
                        if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(name).save_file() {
                            cx.msgs.check(std::fs::write(&p, openfatt_interop::csv::for_excel(&text)), "File esportato");
                        }
                    }
                    Err(e) => cx.msgs.err(e.to_string()),
                }
            };
            if theme::button(ui, icon::FILE_CSV, "Prima nota").clicked() {
                save(&format!("prima_nota_{}_{}.csv", from.format("%Y%m%d"), to.format("%Y%m%d")), cx.store.ledger_export_csv(*from, *to), cx);
            }
            if theme::button(ui, icon::FILE_CSV, "Registri IVA").clicked() {
                save(&format!("registri_iva_{}_{}.csv", from.format("%Y%m%d"), to.format("%Y%m%d")), cx.store.vat_export_csv(*from, *to), cx);
            }
        });
        ui.separator();
        ui.label(theme::medium("Fatture elettroniche del periodo"));
        ui.label(theme::muted("Un file ZIP con le fatture emesse (già valide per lo SdI, con le ricevute) e quelle ricevute nel periodo, così come sono arrivate (anche firmate .p7m), l'elenco in CSV, la prima nota e i registri IVA: lo studio lo importa come i file scaricati dal cassetto fiscale."));
        ui.horizontal(|ui| {
            let pkg = |cx: &mut Ctx| match cx.store.accountant_package(*from, *to, true) {
                Ok(p) => {
                    if !p.left_out.is_empty() {
                        cx.msgs.warn(match p.left_out.len() {
                            1 => "1 fattura emessa del periodo non inclusa perché ancora senza esito valido: è indicata in LEGGIMI.txt".to_string(),
                            n => format!("{} fatture emesse del periodo non incluse perché ancora senza esito valido: sono elencate in LEGGIMI.txt", n),
                        });
                    }
                    Some(p)
                }
                Err(e) => {
                    cx.msgs.err(e.to_string());
                    None
                }
            };
            if theme::primary(ui, icon::ARCHIVE, "Salva ZIP...").clicked() {
                if let Some(p) = pkg(cx) {
                    if let Some(path) = rfd::FileDialog::new().add_filter("ZIP", &["zip"]).set_file_name(&p.file_name).save_file() {
                        cx.msgs.check(std::fs::write(&path, &p.zip), &format!("Fatture emesse: {}, ricevute: {}. Pacchetto salvato in {}", p.issued, p.received, path.display()));
                    }
                }
            }
            if theme::button(ui, icon::ENVELOPE_SIMPLE, "Invia allo studio...").on_hover_text("Prepara l'email allo studio con lo ZIP allegato, da rivedere prima dell'invio").clicked() {
                if let Some(p) = pkg(cx) {
                    cx.nav.push(Nav::Mail(vec![crate::mailer::for_accountant(cx.store, *from, *to, &p)]));
                }
            }
        });
        ui.separator();
        ui.label(theme::medium("Entrate e uscite per voce nel periodo"));
        let (rows, _) = super::memo(ui.ctx(), "category_totals", cx.store.generation(), (*from, *to), || cx.store.category_totals(*from, *to).unwrap_or_default());
        if rows.is_empty() {
            ui.label(theme::muted("Nessun movimento nel periodo."));
        } else {
            egui::ScrollArea::vertical().id_salt("cat_tot").max_height(200.0).show(ui, |ui| {
                egui::Grid::new("cat_tot").striped(true).num_columns(5).spacing([16.0, 4.0]).show(ui, |ui| {
                    widgets::heads(ui, &["Voce", "Gruppo", ">Entrate", ">Uscite"]);
                    for r in rows.iter() {
                        ui.label(&r.category);
                        ui.label(theme::muted(r.group.as_str()));
                        widgets::right(ui, eur(r.income));
                        widgets::right(ui, eur(r.expense));
                        ui.end_row();
                    }
                });
            });
        }
        ui.add_space(8.0);
        close = theme::footer(ui, |ui| theme::button(ui, icon::X, "Chiudi").clicked());
    });
    if close {
        st.export = None;
    }
}
