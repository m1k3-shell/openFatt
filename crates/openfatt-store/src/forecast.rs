//! Previsione di liquidità: il saldo dei conti giorno per giorno nei prossimi mesi.
//!
//! Parte dai saldi di prima nota e aggiunge quello che si sa già: scadenze aperte (spostate
//! del ritardo con cui ogni cliente paga di solito), documenti ricorrenti, versamenti F24 e
//! spese previste scritte dall'utente (affitto, stipendi, rate). È una stima prudente: gli
//! anticipi non si contano, il da pagare già scaduto esce oggi e i crediti fermi da molto
//! tempo restano fuori dal conto e si mostrano a parte.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use openfatt_core::calc;
use openfatt_core::model::DocKind;

use crate::{add_months, F24Item, Result, Store, StoreError, COMPENSATION_ACCOUNT};

/// Entro quanti giorni si conta di incassare quello che è già scaduto, se dal cliente non si
/// sa di meglio.
const OVERDUE_DAYS: i64 = 30;
/// Oltre questo ritardo un credito non si conta più fra le entrate.
pub const DOUBTFUL_DAYS: i64 = 180;
/// Ritardo massimo preso dalle abitudini del cliente.
const MAX_SHIFT_DAYS: i64 = 120;
/// Orizzonte massimo: due anni.
const MAX_DAYS: u32 = 730;

/// Da dove viene un movimento previsto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FlowSource {
    /// Scadenza aperta di un documento emesso.
    Due,
    /// La stessa, ma già scaduta.
    Overdue,
    /// Prossimi documenti ricorrenti, non ancora generati.
    Recurring,
    /// Entrata o uscita scritta dall'utente.
    Planned,
    /// Versamento F24.
    Tax,
}

impl FlowSource {
    pub fn label(self) -> &'static str {
        match self {
            FlowSource::Due => "Scadenza",
            FlowSource::Overdue => "Già scaduta",
            FlowSource::Recurring => "Ricorrente",
            FlowSource::Planned => "Prevista",
            FlowSource::Tax => "F24",
        }
    }
}

/// Movimento previsto.
#[derive(Debug, Clone, PartialEq)]
pub struct ForecastItem {
    /// Giorno in cui ci si aspetta il denaro.
    pub date: NaiveDate,
    /// Scadenza da cui nasce.
    pub due: NaiveDate,
    /// Positivo in entrata, negativo in uscita.
    pub amount: Decimal,
    pub source: FlowSource,
    pub text: String,
    pub party_name: String,
    pub document_id: Option<i64>,
}

/// Entrata o uscita che non nasce da un documento.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlannedFlow {
    pub text: String,
    /// Positivo in entrata, negativo in uscita.
    pub amount: Decimal,
    /// Prima data.
    pub from: NaiveDate,
    /// Ogni quanti mesi si ripete; 0 = una volta sola.
    pub every_months: u32,
    pub until: Option<NaiveDate>,
}

impl Default for PlannedFlow {
    fn default() -> Self {
        PlannedFlow { text: String::new(), amount: Decimal::ZERO, from: chrono::Local::now().date_naive(), every_months: 1, until: None }
    }
}

impl PlannedFlow {
    /// Date in cui cade, dopo `after` ed entro `to`.
    pub fn dates(&self, after: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
        let to = self.until.map_or(to, |u| u.min(to));
        let mut out = Vec::new();
        // sempre dalla prima data: "il 31" resta il 31 anche dopo un mese più corto
        for n in 0..1200u32 {
            let d = add_months(self.from, n * self.every_months);
            if d > to {
                break;
            }
            if d > after {
                out.push(d);
            }
            if self.every_months == 0 {
                break;
            }
        }
        out
    }
}

/// Scelte dell'utente, comuni a tutto l'archivio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForecastSettings {
    pub days: u32,
    /// Sposta gli incassi del ritardo medio di ogni cliente.
    pub use_habits: bool,
    /// Conta anche gli incassi già scaduti.
    pub include_overdue: bool,
    pub include_recurring: bool,
    pub include_taxes: bool,
    /// Saldo sotto il quale avvisare.
    pub minimum: Decimal,
    /// Conti da non contare (per esempio una carta o un conto vincolato).
    pub excluded_accounts: Vec<String>,
    pub planned: Vec<PlannedFlow>,
}

impl Default for ForecastSettings {
    fn default() -> Self {
        ForecastSettings { days: 90, use_habits: true, include_overdue: true, include_recurring: true, include_taxes: true, minimum: Decimal::ZERO, excluded_accounts: Vec::new(), planned: Vec::new() }
    }
}

impl ForecastSettings {
    /// Porta qui le scelte cambiate fra `was` e `now` (non le voci previste).
    pub fn take_options(&mut self, was: &ForecastSettings, now: &ForecastSettings) {
        fn changed<T: PartialEq + Clone>(to: &mut T, was: &T, now: &T) {
            if was != now {
                *to = now.clone();
            }
        }
        changed(&mut self.days, &was.days, &now.days);
        changed(&mut self.use_habits, &was.use_habits, &now.use_habits);
        changed(&mut self.include_overdue, &was.include_overdue, &now.include_overdue);
        changed(&mut self.include_recurring, &was.include_recurring, &now.include_recurring);
        changed(&mut self.include_taxes, &was.include_taxes, &now.include_taxes);
        changed(&mut self.minimum, &was.minimum, &now.minimum);
        self.excluded_accounts = merged(&was.excluded_accounts, &now.excluded_accounts, &self.excluded_accounts);
    }
}

/// Elenco modificato da due parti insieme: `mine` è come l'ho lasciato io partendo da `was`,
/// `other` com'è adesso nell'archivio. Restano le mie voci, senza quelle tolte dall'altro e con
/// quelle che ha aggiunto (una voce cambiata da entrambi compare due volte: niente si perde).
pub fn merged<T: PartialEq + Clone>(was: &[T], mine: &[T], other: &[T]) -> Vec<T> {
    // differenza che tiene conto delle voci ripetute
    let minus = |a: &[T], b: &[T]| -> Vec<T> {
        let mut b: Vec<&T> = b.iter().collect();
        a.iter()
            .filter(|x| match b.iter().position(|y| y == x) {
                Some(i) => {
                    b.swap_remove(i);
                    false
                }
                None => true,
            })
            .cloned()
            .collect()
    };
    let mut out = minus(mine, &minus(was, other));
    out.extend(minus(other, was));
    out
}

/// Quello che serve per il grafico e per l'elenco.
#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    pub today: NaiveDate,
    pub until: NaiveDate,
    /// Saldo dei conti oggi.
    pub start: Decimal,
    pub items: Vec<ForecastItem>,
    /// Crediti scaduti da troppo tempo per contarli.
    pub doubtful: Decimal,
}

/// Andamento del saldo.
#[derive(Debug, Clone, PartialEq)]
pub struct ForecastCurve {
    /// Saldo a fine giornata, da oggi all'ultimo giorno.
    pub days: Vec<(NaiveDate, Decimal)>,
    pub incoming: Decimal,
    pub outgoing: Decimal,
    /// Giorno con il saldo più basso.
    pub lowest: (NaiveDate, Decimal),
    /// Primo giorno sotto il minimo.
    pub first_below: Option<(NaiveDate, Decimal)>,
}

impl Forecast {
    /// Saldo giorno per giorno. `skip` toglie un movimento: serve per le ipotesi ("e se
    /// questo cliente non paga?").
    pub fn curve(&self, minimum: Decimal, skip: impl Fn(usize, &ForecastItem) -> bool) -> ForecastCurve {
        let mut by_day: BTreeMap<NaiveDate, Decimal> = BTreeMap::new();
        let (mut incoming, mut outgoing) = (Decimal::ZERO, Decimal::ZERO);
        for (n, i) in self.items.iter().enumerate() {
            if i.date > self.until || skip(n, i) {
                continue;
            }
            *by_day.entry(i.date.max(self.today)).or_default() += i.amount;
            if i.amount > Decimal::ZERO {
                incoming += i.amount;
            } else {
                outgoing -= i.amount;
            }
        }
        let mut days = Vec::new();
        let mut balance = self.start;
        let mut day = self.today;
        while day <= self.until {
            balance += by_day.get(&day).copied().unwrap_or_default();
            days.push((day, balance));
            let Some(next) = day.succ_opt() else { break };
            day = next;
        }
        let first_below = days.iter().find(|(_, b)| *b < minimum).copied();
        let lowest = days.iter().copied().min_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0))).unwrap_or((self.today, self.start));
        ForecastCurve { days, incoming, outgoing, lowest, first_below }
    }
}

impl Store {
    pub fn forecast_settings(&self) -> Result<ForecastSettings> {
        self.get_setting("forecast")
    }

    pub fn set_forecast_settings(&self, s: &ForecastSettings) -> Result<()> {
        if s.days == 0 || s.days > MAX_DAYS {
            return Err(StoreError::Invalid(format!("La previsione va da 1 a {} giorni", MAX_DAYS)));
        }
        for p in &s.planned {
            if p.text.trim().is_empty() || p.amount.is_zero() {
                return Err(StoreError::Invalid("Ogni movimento previsto deve avere una descrizione e un importo".into()));
            }
            if p.every_months > 24 {
                return Err(StoreError::Invalid(format!("{}: la periodicità va da 1 a 24 mesi", p.text.trim())));
            }
            if p.until.is_some_and(|u| u < p.from) {
                return Err(StoreError::Invalid(format!("{}: la data finale viene prima di quella iniziale", p.text.trim())));
            }
        }
        self.set_setting("forecast", s)
    }

    /// Cambia le impostazioni partendo da quelle che ci sono adesso nell'archivio: quello che ha
    /// scritto intanto un'altra postazione resta.
    pub fn update_forecast_settings(&self, change: impl FnOnce(&mut ForecastSettings)) -> Result<ForecastSettings> {
        let tx = self.begin()?;
        let mut s = self.forecast_settings()?;
        change(&mut s);
        self.set_forecast_settings(&s)?;
        tx.commit()?;
        Ok(s)
    }

    /// Previsione da `today` per i giorni scelti nelle impostazioni.
    pub fn forecast(&self, today: NaiveDate, s: &ForecastSettings) -> Result<Forecast> {
        let until = today + Duration::days(i64::from(s.days.clamp(1, MAX_DAYS)));
        let start = self.account_balances()?.into_iter().filter(|a| a.account != COMPENSATION_ACCOUNT && !s.excluded_accounts.contains(&a.account)).map(|a| a.balance).sum();
        let habits = if s.use_habits { self.payment_habits(true, today)? } else { Default::default() };
        let delay = |party: Option<i64>| party.and_then(|p| habits.get(&p)).map(|h| h.average_days.clamp(0, MAX_SHIFT_DAYS));
        let mut doubtful = Decimal::ZERO;
        let mut items = Vec::new();

        for d in self.due_list(true, None)? {
            let amount = if d.receivable { d.residual_eur() } else { -d.residual_eur() };
            let late = (today - d.date).num_days();
            let source = if late > 0 { FlowSource::Overdue } else { FlowSource::Due };
            let mut text = d.doc_label.clone();
            // le note di credito e il da pagare non aspettano: contano alla scadenza, o subito
            let date = if !d.receivable || d.is_credit() {
                d.date.max(today)
            } else if late > DOUBTFUL_DAYS {
                doubtful += amount;
                continue;
            } else if late > 0 {
                if !s.include_overdue {
                    continue;
                }
                let usual = d.date + Duration::days(delay(d.party_id).unwrap_or(0));
                if usual > today { usual } else { today + Duration::days(OVERDUE_DAYS) }
            } else {
                let days = delay(d.party_id).unwrap_or(0);
                if days > 0 {
                    text = format!("{} (di solito {} gg dopo)", text, days);
                }
                d.date + Duration::days(days)
            };
            items.push(ForecastItem { date, due: d.date, amount, source, text, party_name: d.party_name, document_id: Some(d.document_id) });
        }

        if s.include_recurring {
            for r in self.recurrences()?.into_iter().filter(|r| r.active) {
                let Ok(model) = self.document(r.template_id) else { continue };
                if !model.kind.has_due_dates() || model.party_id.is_none() {
                    continue;
                }
                let Ok(totals) = calc::compute(&model) else { continue };
                let sign = if matches!(model.kind, DocKind::PurchaseInvoice | DocKind::CreditNote) { Decimal::NEGATIVE_ONE } else { Decimal::ONE };
                let payment = model.payment.clone().unwrap_or_default();
                let mut next = r.next_date;
                for _ in 0..MAX_DAYS {
                    if next > until || r.end_date.is_some_and(|e| next > e) {
                        break;
                    }
                    for due in calc::due_dates(next, totals.net_to_pay, &payment) {
                        let days = if sign > Decimal::ZERO { delay(model.party_id).unwrap_or(0) } else { 0 };
                        items.push(ForecastItem {
                            date: (due.date + Duration::days(days)).max(today),
                            due: due.date,
                            amount: model.to_eur(due.amount) * sign,
                            source: FlowSource::Recurring,
                            text: if r.description.trim().is_empty() { model.kind.label().into() } else { r.description.trim().into() },
                            party_name: model.party.name.clone(),
                            document_id: Some(r.template_id),
                        });
                    }
                    next = add_months(next, r.every_months.max(1));
                }
            }
        }

        for p in &s.planned {
            for date in p.dates(today, until) {
                items.push(ForecastItem { date, due: date, amount: p.amount, source: FlowSource::Planned, text: p.text.clone(), party_name: String::new(), document_id: None });
            }
        }

        if s.include_taxes {
            for (due, i) in self.f24_open(today)? {
                items.push(ForecastItem { date: due, due, amount: -i.amount, source: FlowSource::Tax, text: format!("{} ({})", i.label, i.code), party_name: "Erario".into(), document_id: None });
            }
        }

        items.retain(|i| i.date <= until && !i.amount.is_zero());
        items.sort_by(|a, b| a.date.cmp(&b.date).then(b.amount.cmp(&a.amount)));
        Ok(Forecast { today, until, start, items, doubtful })
    }

    /// Versamenti F24 con scadenza da oggi in poi, calcolati dai dati registrati finora e
    /// senza quelli già versati.
    pub fn f24_open(&self, today: NaiveDate) -> Result<Vec<(NaiveDate, F24Item)>> {
        let mut paid = self.f24_payments(today.year())?;
        paid.extend(self.f24_payments(today.year() - 1)?);
        let mut out = Vec::new();
        let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
        // un versamento cade al massimo tre mesi dopo la fine del periodo a cui si riferisce
        for back in (0..=4u32).rev() {
            let total = first.year() * 12 + first.month0() as i32 - back as i32;
            for p in self.f24_proposals(total.div_euclid(12), total.rem_euclid(12) as u32 + 1)? {
                if p.due < today {
                    continue;
                }
                for i in p.items {
                    let done = paid.iter().flat_map(|x| &x.items).any(|x| x.code == i.code && x.year == i.year && x.period == i.period);
                    if !done && i.amount > Decimal::ZERO {
                        out.push((p.due, i));
                    }
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.code.cmp(&b.1.code)));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Allocation, NewPayment, Recurrence};
    use openfatt_core::dec;
    use openfatt_core::model::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn party(s: &Store, name: &str, vat: &str) -> Party {
        s.save_party(&Party { name: name.into(), role: PartyRole::Both, vat_number: vat.into(), ..Default::default() }).unwrap()
    }

    fn doc(s: &Store, kind: DocKind, party: &Party, date: NaiveDate, days: u32, net: Decimal) -> Document {
        let vat = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let mut d = Document::new(kind);
        d.date = date;
        d.party_id = Some(party.id);
        d.external_number = if kind.is_purchase() { format!("F{}", date.ordinal()) } else { String::new() };
        d.payment = Some(PaymentMethod { name: "x".into(), mp_code: "MP05".into(), installments: vec![Installment { days, percent: dec!(100), ..Default::default() }], active: true, ..Default::default() });
        d.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: net, vat, ..Default::default() });
        s.save_document(&d).unwrap()
    }

    fn issued(s: &Store, kind: DocKind, party: &Party, date: NaiveDate, days: u32, net: Decimal) -> Document {
        s.issue_document(doc(s, kind, party, date, days, net).id).unwrap()
    }

    fn plain(days: u32) -> ForecastSettings {
        ForecastSettings { days, include_taxes: false, ..Default::default() }
    }

    #[test]
    fn saldo_giorno_per_giorno_con_le_abitudini_dei_clienti() {
        let s = Store::open_in_memory().unwrap();
        let today = day(2026, 6, 1);
        let slow = party(&s, "Ritardatario", "12345678903");
        let supplier = party(&s, "Fornitore", "01234567890");
        s.add_cash_entry(&CashEntry { date: day(2026, 1, 1), description: "Saldo iniziale".into(), account: "Banca".into(), amount: dec!(1000), ..Default::default() }).unwrap();
        s.add_cash_entry(&CashEntry { date: day(2026, 1, 1), description: "Fondo".into(), account: "Vincolato".into(), amount: dec!(5000), ..Default::default() }).unwrap();
        // ha pagato la scorsa volta 20 giorni dopo la scadenza
        let old = issued(&s, DocKind::Invoice, &slow, day(2026, 2, 1), 0, dec!(100));
        s.register_payment(&NewPayment { date: day(2026, 2, 21), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: vec![Allocation { due_id: old.due_dates[0].id, amount: dec!(122), writeoff: false }] }).unwrap();
        issued(&s, DocKind::Invoice, &slow, day(2026, 5, 25), 15, dec!(1000)); // scade il 9/6: attesa il 29/6
        issued(&s, DocKind::PurchaseInvoice, &supplier, day(2026, 5, 10), 30, dec!(1500)); // 1830 il 9/6

        let mut set = plain(60);
        set.excluded_accounts.push("Vincolato".into());
        let f = s.forecast(today, &set).unwrap();
        assert_eq!(f.start, dec!(1122));
        assert_eq!(f.items.iter().map(|i| (i.date, i.amount)).collect::<Vec<_>>(), vec![(day(2026, 6, 9), dec!(-1830.00)), (day(2026, 6, 29), dec!(1220.00))]);
        assert!(f.items[1].text.contains("20 gg"), "{}", f.items[1].text);
        let c = f.curve(Decimal::ZERO, |_, _| false);
        assert_eq!(c.days.len(), 61);
        assert_eq!(c.first_below, Some((day(2026, 6, 9), dec!(-708.00))));
        assert_eq!(c.lowest, (day(2026, 6, 9), dec!(-708.00)));
        assert_eq!(c.days.last().unwrap().1, dec!(512.00));
        assert_eq!((c.incoming, c.outgoing), (dec!(1220.00), dec!(1830.00)));
        // senza le abitudini l'incasso arriva alla scadenza e il conto non va sotto
        let f = s.forecast(today, &ForecastSettings { use_habits: false, ..set.clone() }).unwrap();
        assert_eq!(f.curve(Decimal::ZERO, |_, _| false).first_below, None);
        // ipotesi: il cliente non paga
        assert_eq!(f.curve(Decimal::ZERO, |_, i| i.amount > Decimal::ZERO).days.last().unwrap().1, dec!(-708.00));
        // con un minimo più alto l'avviso arriva
        assert!(f.curve(dec!(600), |_, _| false).first_below.is_some());
    }

    #[test]
    fn scaduti_e_crediti_dubbi() {
        let s = Store::open_in_memory().unwrap();
        let today = day(2026, 12, 1);
        let a = party(&s, "Alfa", "12345678903");
        issued(&s, DocKind::Invoice, &a, day(2026, 3, 1), 0, dec!(100)); // 275 giorni: dubbio
        issued(&s, DocKind::Invoice, &a, day(2026, 11, 1), 0, dec!(200)); // 30 giorni di ritardo
        issued(&s, DocKind::PurchaseInvoice, &a, day(2026, 10, 1), 0, dec!(50)); // da pagare, scaduta
        let f = s.forecast(today, &plain(60)).unwrap();
        assert_eq!(f.doubtful, dec!(122.00));
        assert_eq!(f.items.iter().map(|i| (i.date, i.amount, i.source)).collect::<Vec<_>>(), vec![(today, dec!(-61.00), FlowSource::Overdue), (day(2026, 12, 31), dec!(244.00), FlowSource::Overdue)]);
        let f = s.forecast(today, &ForecastSettings { include_overdue: false, ..plain(60) }).unwrap();
        assert_eq!(f.items.len(), 1);
    }

    #[test]
    fn ricorrenti_e_spese_previste() {
        let s = Store::open_in_memory().unwrap();
        let today = day(2026, 1, 15);
        let a = party(&s, "Canone", "12345678903");
        let model = doc(&s, DocKind::Invoice, &a, day(2026, 1, 1), 30, dec!(100));
        s.save_recurrence(&Recurrence { template_id: model.id, description: "Canone assistenza".into(), every_months: 1, next_date: day(2026, 2, 1), end_date: Some(day(2026, 3, 15)), ..Default::default() }).unwrap();
        let mut set = plain(100);
        set.planned.push(PlannedFlow { text: "Affitto".into(), amount: dec!(-500), from: day(2025, 10, 31), every_months: 1, until: Some(day(2026, 3, 1)) });
        set.planned.push(PlannedFlow { text: "Rimborso".into(), amount: dec!(80), from: day(2026, 1, 20), every_months: 0, until: None });
        s.set_forecast_settings(&set).unwrap();
        assert_eq!(s.forecast_settings().unwrap(), set);
        let f = s.forecast(today, &set).unwrap();
        let got: Vec<_> = f.items.iter().map(|i| (i.date, i.amount, i.text.as_str())).collect();
        assert_eq!(
            got,
            vec![
                (day(2026, 1, 20), dec!(80), "Rimborso"),
                (day(2026, 1, 31), dec!(-500), "Affitto"),
                (day(2026, 2, 28), dec!(-500), "Affitto"),
                (day(2026, 3, 3), dec!(122.00), "Canone assistenza"),
                (day(2026, 3, 31), dec!(122.00), "Canone assistenza"),
            ]
        );
        // impostazioni non valide
        for bad in [PlannedFlow { text: " ".into(), amount: dec!(1), ..Default::default() }, PlannedFlow { text: "x".into(), ..Default::default() }, PlannedFlow { text: "x".into(), amount: dec!(1), from: day(2026, 2, 1), until: Some(day(2026, 1, 1)), every_months: 1 }] {
            assert!(s.set_forecast_settings(&ForecastSettings { planned: vec![bad], ..Default::default() }).is_err());
        }
        assert!(s.set_forecast_settings(&ForecastSettings { days: 0, ..Default::default() }).is_err());
    }

    #[test]
    fn f24_da_versare_senza_quelli_gia_versati() {
        let s = Store::open_in_memory().unwrap();
        let today = day(2026, 6, 1);
        let a = party(&s, "Alfa", "12345678903");
        // IVA di maggio 2026 (mensile): 220 euro, da versare il 16 giugno
        issued(&s, DocKind::Invoice, &a, day(2026, 5, 10), 0, dec!(1000));
        let open = s.f24_open(today).unwrap();
        assert_eq!(open.iter().map(|(d, i)| (*d, i.code.as_str(), i.amount)).collect::<Vec<_>>(), vec![(day(2026, 6, 16), "6005", dec!(220.00))]);
        let f = s.forecast(today, &ForecastSettings { include_taxes: true, ..plain(60) }).unwrap();
        assert!(f.items.iter().any(|i| i.source == FlowSource::Tax && i.amount == dec!(-220.00)));
        s.record_f24(today, "Banca", &[open[0].1.clone()]).unwrap();
        assert!(s.f24_open(today).unwrap().is_empty());
    }
}
