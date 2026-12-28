//! Scheda "Estratto conto" di un cliente o fornitore: movimenti con saldo progressivo nel
//! periodo scelto, interessi di mora, stampa, Excel ed email.

use chrono::{Datelike, Duration, NaiveDate};
use eframe::egui::{self, RichText};
use openfatt_core::late::{LateRates, MARGIN};
use openfatt_core::model::Party;
use openfatt_core::money::fmt_it_trim;
use openfatt_store::{PaymentHabits, StatementRow};
use rust_decimal::Decimal;

use super::grid::{Col, Grid, Val};
use super::theme::{self, icon};
use super::widgets::{self, eur, RED};
use super::{Cache, Ctx, Nav};
use crate::mailer;
use crate::services;
use crate::statements::{self, Options, Prepared};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Period {
    ThisYear,
    LastYear,
    Months12,
    All,
    Custom,
}

impl Period {
    const ALL: [Period; 5] = [Period::ThisYear, Period::LastYear, Period::Months12, Period::All, Period::Custom];

    fn label(self) -> &'static str {
        match self {
            Period::ThisYear => "Quest'anno",
            Period::LastYear => "Anno scorso",
            Period::Months12 => "Ultimi 12 mesi",
            Period::All => "Tutti i movimenti",
            Period::Custom => "Periodo a scelta",
        }
    }

    fn dates(self, today: NaiveDate) -> Option<(Option<NaiveDate>, NaiveDate)> {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d);
        match self {
            Period::ThisYear => Some((day(today.year(), 1, 1), today)),
            Period::LastYear => Some((day(today.year() - 1, 1, 1), day(today.year() - 1, 12, 31)?)),
            Period::Months12 => Some((Some(today - Duration::days(365)), today)),
            Period::All => Some((None, today)),
            Period::Custom => None,
        }
    }
}

type Loaded = Result<(Prepared, Option<PaymentHabits>), String>;

/// Scelte e dati della scheda.
pub struct View {
    period: Period,
    opts: Options,
    grid: Grid,
    data: Cache<(i64, Options, String), Loaded>,
}

impl View {
    pub fn new(party: &Party) -> Self {
        let today = chrono::Local::now().date_naive();
        let (from, to) = Period::ThisYear.dates(today).unwrap_or((None, today));
        View {
            period: Period::ThisYear,
            opts: Options { customer: party.role.is_customer(), from, to, interest: false, qr: true },
            grid: Grid::new("estratto-conto").empty("Nessun movimento nel periodo"),
            data: Default::default(),
        }
    }

    /// Con gli interessi di mora già accesi (collaudi e catture dello schermo).
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn with_interest(party: &Party) -> Self {
        let mut v = View::new(party);
        v.opts.interest = true;
        v
    }
}

/// `height` è lo spazio della finestra: non lo si chiede a `ui`, perché su schermi bassi la
/// finestra scorre e lo spazio libero cambierebbe a ogni ridisegno.
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, party: &Party, v: &mut View, height: f32) {
    let top = ui.cursor().top();
    let today = chrono::Local::now().date_naive();
    options(ui, party, v, today);
    let gen = cx.store.generation();
    let rates_key = if v.opts.interest { format!("{:?}", statements::late_rates(cx.store).reference) } else { String::new() };
    let data = v.data.get(gen, &(party.id, v.opts.clone(), rates_key), || {
        let p = statements::prepare(cx.store, party, &v.opts)?;
        let habits = cx.store.payment_habits_of(party.id, v.opts.customer, today).ok().flatten();
        Ok((p, habits))
    });
    let (p, habits) = match data.as_ref() {
        Ok(x) => x,
        Err(e) => {
            ui.label(RichText::new(e).color(RED));
            return;
        }
    };
    if v.opts.interest {
        rates_line(ui, cx, p);
    }
    let st = &p.statement;

    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        if v.opts.from.is_some() {
            widgets::figure(ui, "Saldo iniziale", format!("€ {}", eur(st.opening)), theme::INK);
        }
        widgets::figure(ui, "Dare", format!("€ {}", eur(st.charges())), theme::INK);
        widgets::figure(ui, "Avere", format!("€ {}", eur(st.credits())), theme::INK);
        widgets::figure(ui, "Saldo finale", format!("€ {}", eur(st.closing)), theme::INK);
        let overdue = st.overdue();
        widgets::figure(ui, "di cui scaduto", format!("€ {}", eur(overdue)), if overdue > Decimal::ZERO { RED } else { theme::INK });
        let interest = p.interest_total();
        if !interest.is_zero() {
            widgets::figure(ui, "Interessi di mora", format!("€ {}", eur(interest)), theme::WARNING);
        }
    });
    if let Some(h) = habits {
        ui.label(theme::muted(format!("{}: {}.", if v.opts.customer { "Abitudini di pagamento" } else { "Come paghiamo" }, h.text())));
    }
    if st.foreign {
        ui.label(theme::muted("I documenti in valuta estera sono convertiti in euro al loro cambio."));
    }
    ui.add_space(4.0);

    let list: Vec<(i64, &StatementRow)> = st.rows.iter().enumerate().map(|(i, r)| (i as i64, r)).collect();
    let cols: Vec<Col<(i64, &StatementRow)>> = vec![
        Col::new("date", "Data", 90.0, |r: &(i64, &StatementRow)| Val::Date(Some(r.1.date))),
        Col::text("text", "Movimento", 430.0, |r: &(i64, &StatementRow)| r.1.text.clone()),
        Col::money("charge", "Dare", 110.0, |r: &(i64, &StatementRow)| r.1.charge).total().render(|ui: &mut egui::Ui, r: &(i64, &StatementRow)| amount(ui, r.1.charge)),
        Col::money("credit", "Avere", 110.0, |r: &(i64, &StatementRow)| r.1.credit).total().render(|ui: &mut egui::Ui, r: &(i64, &StatementRow)| amount(ui, r.1.credit)),
        Col::money("balance", "Saldo", 120.0, |r: &(i64, &StatementRow)| r.1.balance),
    ];
    let empty = st.is_empty();
    ui.horizontal_wrapped(|ui| {
        if theme::primary_enabled(ui, !empty, icon::FILE_PDF, "Apri il PDF").on_hover_text("Estratto conto da stampare o salvare, con le scadenze aperte").clicked() {
            let bytes = statements::pdf(cx.store, party, &v.opts).and_then(|b| services::open_bytes(&statements::file_name(party, &v.opts, "pdf"), &b));
            cx.msgs.check(bytes, "");
        }
        if theme::button_enabled(ui, !empty, icon::ENVELOPE_SIMPLE, "Invia per email").clicked() {
            match mailer::for_statement(cx.store, party, &v.opts) {
                Ok(m) => cx.nav.push(Nav::Mail(vec![m])),
                Err(e) => cx.msgs.err(e),
            }
        }
        if theme::button_enabled(ui, !empty, icon::MICROSOFT_EXCEL_LOGO, "Excel").on_hover_text("Salva i movimenti del periodo in un foglio di calcolo").clicked() {
            if let Some(path) = rfd::FileDialog::new().add_filter("Excel", &["xlsx"]).set_file_name(statements::file_name(party, &v.opts, "xlsx")).save_file() {
                cx.msgs.check(statements::xlsx(&path, party, &v.opts, p), "Estratto conto salvato");
            }
        }
        ui.label(theme::muted(match list.len() {
            0 => "nessun movimento nel periodo".to_string(),
            1 => "1 movimento".to_string(),
            n => format!("{} movimenti · doppio clic per aprire il documento", n),
        }));
    });
    ui.add_space(4.0);
    let h = (height - (ui.cursor().top() - top)).max(140.0);
    v.grid.version = v.data.version;
    let ev = v.grid.show(ui, cx.store, &cols, &list, |r| r.0, h, false, 24.0);
    if let Some(r) = ev.opened.and_then(|i| st.rows.get(i as usize)) {
        cx.nav.push(Nav::OpenDocument(r.document_id));
    }
}

/// Importo della cella, vuoto se è zero.
fn amount(ui: &mut egui::Ui, v: Decimal) {
    if !v.is_zero() {
        super::grid::right_cell(ui, |ui| {
            ui.label(eur(v));
        });
    }
}

/// Lato, periodo, interessi e codice QR.
fn options(ui: &mut egui::Ui, party: &Party, v: &mut View, today: NaiveDate) {
    ui.horizontal_wrapped(|ui| {
        if party.role.is_customer() && party.role.is_supplier() {
            ui.selectable_value(&mut v.opts.customer, true, "Come cliente");
            ui.selectable_value(&mut v.opts.customer, false, "Come fornitore");
            ui.add_space(8.0);
        }
        let before = v.period;
        egui::ComboBox::from_id_salt("stmt_period").width(150.0).selected_text(v.period.label()).show_ui(ui, |ui| {
            for p in Period::ALL {
                ui.selectable_value(&mut v.period, p, p.label());
            }
        });
        if v.period != before {
            if let Some((from, to)) = v.period.dates(today) {
                v.opts.from = from;
                v.opts.to = to;
            }
        }
        if v.period == Period::Custom {
            widgets::opt_date(ui, "stmt_from", "dal", &mut v.opts.from);
            ui.label("al");
            widgets::date_field(ui, "stmt_to", &mut v.opts.to);
            if v.opts.from.is_some_and(|f| f > v.opts.to) {
                v.opts.from = Some(v.opts.to);
            }
        } else {
            ui.label(theme::muted(statements::period(&v.opts)));
        }
        if v.opts.customer {
            let allowed = statements::interest_allowed(party);
            v.opts.interest &= allowed;
            ui.add_enabled(allowed, egui::Checkbox::new(&mut v.opts.interest, "interessi di mora"))
                .on_hover_text("Aggiunge gli interessi del D.Lgs. 231/2002 sulle scadenze passate: tasso della Banca Centrale Europea più 8 punti")
                .on_disabled_hover_text("Gli interessi del D.Lgs. 231/2002 spettano solo fra imprese, professionisti e Pubblica Amministrazione: questo cliente non ha la partita IVA");
            ui.checkbox(&mut v.opts.qr, "QR per il bonifico").on_hover_text("Stampa il codice per pagare lo scaduto con l'app della banca (serve l'IBAN dell'azienda)");
        } else {
            v.opts.interest = false;
        }
    });
}

/// Tasso del semestre di chiusura e di quelli toccati che il programma non conosce ancora, da
/// correggere a mano.
fn rates_line(ui: &mut egui::Ui, cx: &mut Ctx, p: &Prepared) {
    let mut rates = statements::late_rates(cx.store);
    let (halves, old) = statements::halves_to_check(&rates, p);
    for half in halves {
        let (mut reference, known) = rates.reference_of(half);
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Tasso BCE del {}° semestre {}", half.1, half.0));
            if widgets::dec_field(ui, ("late_rate", half), &mut reference, 54.0, 2) && reference >= Decimal::ZERO {
                rates.reference.insert(LateRates::key(half), reference);
                cx.msgs.check(cx.store.set_setting("late_rates", &rates), "");
            }
            ui.label(format!("% più {} punti = {}% l'anno", MARGIN, fmt_it_trim(reference + MARGIN, 2, 2)));
            if rates.awaiting_notice(half) {
                ui.label(theme::muted("tasso della BCE dal 23/12/2026: l'avviso del Ministero esce a gennaio"));
            } else if known {
                ui.label(theme::muted("Ministero dell'Economia, Gazzetta Ufficiale"));
            } else {
                ui.label(RichText::new("tasso non ancora noto al programma: si usa l'ultimo conosciuto, da controllare").color(theme::WARNING));
            }
        });
    }
    if old {
        ui.add(egui::Label::new(RichText::new("Ci sono scadenze di prima del 2013, quando i punti da aggiungere erano sette: per quegli anni il conto è solo indicativo.").color(theme::WARNING)).wrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{headless::Headless, Msgs};
    use openfatt_store::{PartyFilter, Store};

    struct Bench {
        store: Store,
        ui: Headless,
        msgs: Msgs,
        nav: Vec<Nav>,
        party: Party,
        view: View,
    }

    impl Bench {
        fn new(name: &str) -> Self {
            let store = Store::open_in_memory().unwrap();
            crate::demo::populate(&store).unwrap();
            let party = store.parties(&PartyFilter { search: name.into(), ..Default::default() }).unwrap().remove(0);
            let mut view = View::new(&party);
            view.period = Period::All;
            view.opts.from = None;
            Bench { store, ui: Headless::new(), msgs: Msgs::default(), nav: Vec::new(), party, view }
        }
        fn run(&mut self, click: Option<&str>) {
            let Bench { store, ui, msgs, nav, party, view } = self;
            let mut draw = |x: &egui::Context| {
                egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }, party, view, 600.0));
            };
            match click {
                Some(t) => ui.click(t, &mut draw),
                None => ui.settle(&mut draw),
            }
        }
    }

    #[test]
    fn interessi_solo_se_richiesti_e_solo_fra_imprese() {
        let mut b = Bench::new("Rossi");
        b.run(None);
        assert!(b.ui.shows("Saldo finale") && b.ui.shows("di cui scaduto") && b.ui.shows("movimenti"));
        assert!(!b.ui.shows("Tasso BCE") && !b.ui.shows("Interessi di mora"));
        b.run(Some("interessi di mora"));
        assert!(b.view.opts.interest && b.ui.shows("Tasso BCE") && b.ui.shows("Interessi di mora"));
        // un privato non ha la partita IVA: la spunta non si può mettere
        b.party.vat_number.clear();
        b.run(None);
        assert!(!b.view.opts.interest);
        b.run(Some("interessi di mora"));
        assert!(!b.view.opts.interest && !b.ui.shows("Tasso BCE"));
    }

    /// I semestri che il programma non conosce si correggono uno per uno: ognuno vale per i suoi
    /// giorni di ritardo.
    #[test]
    fn tassi_di_ogni_semestre() {
        use openfatt_core::late::half_of;
        let next = |h: (i32, u32)| if h.1 == 1 { (h.0, 2) } else { (h.0 + 1, 1) };
        let mut half = half_of(chrono::Local::now().date_naive());
        while LateRates::default().reference_of(half).1 {
            half = next(half);
        }
        let second = next(half);
        let mut b = Bench::new("Rossi");
        b.view.opts.interest = true;
        b.view.opts.to = chrono::NaiveDate::from_ymd_opt(second.0, second.1 * 6 - 3, 15).unwrap();
        b.run(None);
        let label = |h: (i32, u32)| format!("Tasso BCE del {}° semestre {}", h.1, h.0);
        assert!(b.ui.shows(&label(half)) && b.ui.shows(&label(second)) && b.ui.shows("tasso non ancora noto"));
        let total = |b: &Bench| statements::prepare(&b.store, &b.party, &b.view.opts).unwrap().interest_total();
        let before = total(&b);
        // il campo è subito a destra della scritta
        let at = crate::ui::headless::find_text(&b.ui.shapes, &label(half)).unwrap();
        let field = b.ui.shapes.iter().filter_map(|s| match s {
            egui::Shape::Text(t) if (t.pos.y - at.y).abs() < 12.0 && t.pos.x > at.x && t.galley.text().parse::<f32>().is_err() && t.galley.text().replace(',', ".").parse::<f32>().is_ok() => Some(t.pos + t.galley.size() / 2.0),
            _ => None,
        });
        let field = field.min_by(|a, b| a.x.total_cmp(&b.x)).expect("campo del tasso");
        let Bench { store, ui, msgs, nav, party, view } = &mut b;
        let mut draw = |x: &egui::Context| {
            egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }, party, view, 600.0));
        };
        ui.click_at(field, &mut draw);
        ui.held = egui::Modifiers::COMMAND;
        ui.key(egui::Key::A, &mut draw);
        ui.held = Default::default();
        ui.type_text("9,5", &mut draw);
        let saved = statements::late_rates(&b.store);
        assert_eq!(saved.reference.iter().map(|(k, v)| (k.clone(), *v)).collect::<Vec<_>>(), [(LateRates::key(half), openfatt_core::dec!(9.5))]);
        assert!(total(&b) > before, "gli interessi di quel semestre crescono");
        // l'altro parte da quello appena scritto, ed è ancora da controllare
        b.run(None);
        assert!(!b.ui.shows(&label(half)) && b.ui.shows(&label(second)) && b.ui.shows("tasso non ancora noto"));
    }

    #[test]
    fn invia_l_estratto_conto_per_email() {
        let mut b = Bench::new("Rossi");
        b.run(Some("Invia per email"));
        match b.nav.as_slice() {
            [Nav::Mail(list)] => assert!(list.len() == 1 && list[0].attachments.len() == 1 && list[0].subject.starts_with("Estratto conto")),
            other => panic!("{} azioni", other.len()),
        }
    }
}
