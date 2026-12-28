//! Raccolta dei dati per registri IVA e liquidazioni (il calcolo è in openfatt_core::vat).

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use openfatt_core::calc;
use openfatt_core::model::{DocKind, DocStatus, Document};
use openfatt_core::vat::{DeferredRow, Liquidation, Period, PeriodInputs, PeriodTotals, Periodicity, RateAmount, Register, RegisterRow, RetailRow};

use rusqlite::params;

use crate::{date_from_sql, date_to_sql, dec_from_sql, Result, Store};

/// Liquidazioni di un anno, un periodo dopo l'altro.
pub type Liquidations = Vec<(Period, Liquidation)>;

/// Impostazioni IVA dell'azienda.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VatSettings {
    pub periodicity: Periodicity,
    /// Dichiarante della Comunicazione (per le società: es. il legale rappresentante).
    pub declarant_cf: String,
    pub declarant_role: u8,
    /// Credito IVA dell'anno precedente risultante dalla dichiarazione annuale (promemoria).
    pub prev_year_credit: Decimal,
}

const SALES: [DocKind; 7] = [DocKind::Invoice, DocKind::AccompanyingInvoice, DocKind::CreditNote, DocKind::DebitNote, DocKind::DownPaymentInvoice, DocKind::Fee, DocKind::SelfInvoice];
const PURCHASES: [DocKind; 2] = [DocKind::PurchaseInvoice, DocKind::PurchaseCreditNote];

/// Autofatture TD20-TD23 e TD29: l'imposta si versa direttamente, fuori dalla liquidazione.
const SELF_OUTSIDE: [&str; 5] = ["TD20", "TD21", "TD22", "TD23", "TD29"];
/// Integrazioni e autofatture in reverse charge: imposta a debito e detratta.
const SELF_REVERSE: [&str; 5] = ["TD16", "TD17", "TD18", "TD19", "TD28"];

/// Le regole corrette dopo che i periodi precedenti erano già stati liquidati e comunicati
/// valgono per i documenti con data da qui in poi: rifare i conti dell'anno passato con regole
/// nuove cambierebbe liquidazioni già versate.
const CORRECTED_FROM: NaiveDate = match NaiveDate::from_ymd_opt(2027, 1, 1) {
    Some(d) => d,
    None => panic!("data non valida"),
};

fn fe_type(d: &Document) -> String {
    if d.fe_type.trim().is_empty() {
        d.kind.default_fe_type().unwrap_or("").to_string()
    } else {
        d.fe_type.trim().to_string()
    }
}

/// IVA degli acquisti in reverse charge di un forfettario, per trimestre: la versa e non la
/// detrae (legge 190/2014, art. 1, commi 58-60; dal 1° ottobre 2025 ogni trimestre, d.lgs. 81/2025).
#[derive(Debug, Clone, PartialEq)]
pub struct FlatVat {
    pub year: i32,
    /// Da 1 a 4.
    pub quarter: u32,
    /// Integrazioni e autofatture del trimestre.
    pub count: usize,
    pub taxable: Decimal,
    pub tax: Decimal,
    /// Giorno del versamento F24 registrato.
    pub paid_on: Option<NaiveDate>,
}

impl FlatVat {
    fn period(&self) -> Period {
        Period::new(self.year, self.quarter, Periodicity::Quarterly)
    }

    pub fn last(&self) -> NaiveDate {
        self.period().last()
    }

    pub fn label(&self) -> String {
        self.period().label()
    }

    /// Il 16 del secondo mese dopo il trimestre: 16 maggio, 20 agosto, 16 novembre e 16
    /// febbraio, spostati al primo giorno lavorativo.
    pub fn due(&self) -> NaiveDate {
        let (y, m) = if self.quarter == 4 { (self.year + 1, 2) } else { (self.year, self.quarter * 3 + 2) };
        openfatt_core::calendar::payment_day(NaiveDate::from_ymd_opt(y, m, 16).unwrap_or_default())
    }

    /// Codice tributo del trimestre. L'Agenzia non ne ha indicato uno per i forfettari: si usano
    /// quelli dell'IVA trimestrale, senza gli interessi.
    pub fn f24_code(&self) -> &'static str {
        ["6031", "6032", "6033", "6034"][(self.quarter.clamp(1, 4) - 1) as usize]
    }
}

fn period_key(p: Period) -> String {
    format!("{}-{}{:02}", p.year, if p.quarterly { "T" } else { "M" }, p.index)
}

impl Store {
    pub fn vat_settings(&self) -> Result<VatSettings> {
        let mut s: VatSettings = self.get_setting("vat")?;
        if s.declarant_role == 0 {
            s.declarant_role = 1;
        }
        Ok(s)
    }

    pub fn set_vat_settings(&self, s: &VatSettings) -> Result<()> {
        self.set_setting("vat", s)
    }

    pub fn vat_inputs(&self, p: Period) -> Result<PeriodInputs> {
        let all: BTreeMap<String, PeriodInputs> = self.get_setting("vat_inputs")?;
        Ok(all.get(&period_key(p)).cloned().unwrap_or_default())
    }

    pub fn set_vat_inputs(&self, p: Period, i: &PeriodInputs) -> Result<()> {
        let mut all: BTreeMap<String, PeriodInputs> = self.get_setting("vat_inputs")?;
        all.insert(period_key(p), i.clone());
        self.set_setting("vat_inputs", &all)
    }

    fn row_from(&self, d: &Document, register: Register) -> Option<RegisterRow> {
        let t = calc::compute(d).ok()?;
        let sign = if d.kind.is_credit() { Decimal::NEGATIVE_ONE } else { Decimal::ONE };
        let td = fe_type(d);
        let rates = t
            .vat_rows
            .iter()
            .map(|r| RateAmount { rate: r.rate, natura: r.natura.clone(), taxable: d.to_eur(r.taxable) * sign, tax: d.to_eur(r.tax) * sign, liability: if r.liability.is_empty() { "I".into() } else { r.liability.clone() } })
            .collect();
        let party = d.party.display_name();
        let vat = if d.party.vat_number.trim().is_empty() { d.party.tax_code.trim().to_string() } else { format!("{}{}", d.party.vat_country.trim(), d.party.vat_number.trim()) };
        let reverse_charge = register == Register::Sales && d.kind == DocKind::SelfInvoice && SELF_REVERSE.contains(&td.as_str());
        let delivered = if register == Register::Sales { self.delivered_before(d, &td) } else { None };
        let kind_label = match delivered {
            Some(day) => format!("{} (consegne di {})", d.kind.label(), Period::containing(day, Periodicity::Monthly).label()),
            None => d.kind.label().to_string(),
        };
        Some(RegisterRow {
            document_id: d.id,
            date: if register == Register::Purchases { d.registered.unwrap_or(d.date) } else { d.date },
            doc_date: d.date,
            chosen_date: register == Register::Purchases && d.registered.is_some(),
            number: d.number_label(),
            external_number: d.external_number.clone(),
            kind_label,
            fe_type: td,
            party,
            party_vat: vat,
            rates,
            total: d.to_eur(t.total) * sign,
            integrates: if reverse_charge { self.integrated_purchases(d).unwrap_or_default() } else { Vec::new() },
            reverse_charge,
            delivered,
        })
    }

    /// Fatture d'acquisto registrate da cui nasce l'autofattura.
    fn integrated_purchases(&self, d: &Document) -> Result<Vec<i64>> {
        let sources: std::collections::BTreeSet<i64> = d.lines.iter().filter_map(|l| l.source_doc_id).collect();
        let mut st = self.conn().prepare_cached("SELECT COUNT(*) FROM documents WHERE id = ?1 AND status = ?2 AND kind IN (?3, ?4)")?;
        let mut out = Vec::new();
        for id in sources {
            if st.query_row(params![id, DocStatus::Issued.code(), PURCHASES[0].code(), PURCHASES[1].code()], |r| r.get::<_, i64>(0))? > 0 {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// Data dell'ultima consegna (DDT) fatturata con il documento.
    pub fn last_delivery(&self, id: i64) -> Result<Option<NaiveDate>> {
        let day: Option<String> = self.conn().query_row(
            "SELECT MAX(s.date) FROM doc_lines l JOIN documents s ON s.id = l.source_doc_id WHERE l.document_id = ?1 AND s.kind = ?2",
            params![id, DocKind::DeliveryNote.code()],
            |r| r.get(0),
        )?;
        Ok(day.map(|s| date_from_sql(&s)))
    }

    /// Fattura differita (TD24) emessa nei primi giorni del mese per consegne del mese prima:
    /// data dell'ultima consegna.
    fn delivered_before(&self, d: &Document, td: &str) -> Option<NaiveDate> {
        if td != "TD24" || d.date < CORRECTED_FROM {
            return None;
        }
        let first = d.date.with_day(1)?;
        self.last_delivery(d.id).ok().flatten().filter(|day| *day < first)
    }

    /// Acquisto da San Marino con l'IVA in fattura (TD28): si comunica, ma l'imposta l'ha già
    /// addebitata il fornitore e si detrae dalla sua fattura. Senza la fattura d'acquisto
    /// collegata resta com'era, a debito e a credito.
    fn only_communicated(&self, d: &Document) -> bool {
        fe_type(d) == "TD28" && d.date >= CORRECTED_FROM && self.integrated_purchases(d).is_ok_and(|v| !v.is_empty())
    }

    /// Data di registrazione di un acquisto, se non è stata scelta a mano: quella di ricezione
    /// della fattura elettronica, se collegata, altrimenti la data del documento.
    pub fn purchase_date(&self, id: i64, date: NaiveDate) -> NaiveDate {
        let received: Option<String> = self
            .conn()
            .query_row("SELECT created_at FROM einvoices WHERE document_id = ?1 AND direction = 'IN' ORDER BY id LIMIT 1", [id], |r| r.get(0))
            .ok();
        received.map(|s| date_from_sql(&s)).filter(|r| *r >= date).unwrap_or(date)
    }

    /// Registro IVA del periodo (documenti emessi o registrati). Nel registro acquisti
    /// compaiono anche le integrazioni in reverse charge, segnate e fuori dai totali.
    pub fn vat_register(&self, register: Register, from: NaiveDate, to: NaiveDate) -> Result<Vec<RegisterRow>> {
        let mut out = Vec::new();
        match register {
            Register::Sales => out = self.sales_rows(&SALES, from, to)?,
            Register::Purchases => {
                // la registrazione può essere anche molto dopo la data del documento
                let old = from - chrono::Duration::days(400);
                let mut keys = self.issued_keys(&PURCHASES, old, to)?;
                keys.extend(self.late_purchase_keys(old, from, to)?);
                for (id, key) in keys {
                    let Some(mut r) = self.cached_row(id, key, true, |d| self.row_from(d, Register::Purchases))? else { continue };
                    if !r.chosen_date {
                        r.date = self.purchase_date(id, r.doc_date);
                    }
                    if r.date >= from && r.date <= to {
                        out.push(r);
                    }
                }
                // autofatture per acquisti da produttori agricoli esonerati: IVA detraibile
                for (id, key) in self.issued_keys(&[DocKind::SelfInvoice], from, to)? {
                    let Some(mut r) = self.cached_row(id, key, true, |d| if d.is_agri_self_invoice() { self.row_from(d, Register::Purchases) } else { None })? else { continue };
                    r.kind_label = "Autofattura agricoltore esonerato".into();
                    out.push(r);
                }
                // le integrazioni in reverse charge sono solo autofatture: non serve rileggere tutte le vendite
                for mut r in self.sales_rows(&[DocKind::SelfInvoice], from, to)?.into_iter().filter(|r| r.reverse_charge) {
                    r.kind_label = format!("{} (integrazione)", r.kind_label);
                    out.push(r);
                }
            }
        }
        out.sort_by(|a, b| a.date.cmp(&b.date).then(a.number.cmp(&b.number)));
        Ok(out)
    }

    /// Righe del registro vendite per i tipi di documento indicati.
    fn sales_rows(&self, kinds: &[DocKind], from: NaiveDate, to: NaiveDate) -> Result<Vec<RegisterRow>> {
        let mut out = Vec::new();
        // anche il mese dopo: le differite dei primi giorni appartengono alle consegne di prima
        let near = to + chrono::Duration::days(31);
        let mut keys = self.issued_keys(kinds, from, near)?;
        keys.extend(self.late_deferred_keys(kinds, near, from, to)?);
        for (id, key) in keys {
            let row = self.cached_row(id, key, false, |d| {
                // TD20-TD23/TD29 fuori liquidazione; l'autofattura per l'agricoltore esonerato è
                // un acquisto e va nel registro acquisti
                if d.kind == DocKind::SelfInvoice && (SELF_OUTSIDE.contains(&fe_type(d).as_str()) || d.is_agri_self_invoice() || self.only_communicated(d)) {
                    None
                } else {
                    self.row_from(d, Register::Sales)
                }
            })?;
            out.extend(row.filter(|r| r.period_day() >= from && r.period_day() <= to));
        }
        Ok(out)
    }

    /// Documenti emessi del periodo con una chiave che cambia a ogni loro modifica (per le
    /// autofatture anche a ogni modifica delle fatture d'acquisto che integrano).
    pub(crate) fn issued_keys(&self, kinds: &[DocKind], from: NaiveDate, to: NaiveDate) -> Result<Vec<(i64, u64)>> {
        self.keys_where(kinds, "date >= ?1 AND date <= ?2", &[date_to_sql(from), date_to_sql(to)])
    }

    /// Fatture con data dopo `after` per consegne (DDT) fatte fra `from` e `to`: chi fattura in
    /// ritardo deve comunque l'IVA nel mese della consegna.
    fn late_deferred_keys(&self, kinds: &[DocKind], after: NaiveDate, from: NaiveDate, to: NaiveDate) -> Result<Vec<(i64, u64)>> {
        let after = date_to_sql(after.max(CORRECTED_FROM - chrono::Duration::days(1)));
        if !kinds.contains(&DocKind::Invoice) || !self.conn().query_row("SELECT EXISTS (SELECT 1 FROM documents WHERE date > ?1)", [&after], |r| r.get(0))? {
            return Ok(Vec::new());
        }
        let billed = format!("SELECT l.document_id FROM documents s JOIN doc_lines l ON l.source_doc_id = s.id WHERE s.kind = '{}' AND s.date >= ?2 AND s.date <= ?3", DocKind::DeliveryNote.code());
        self.keys_where(kinds, &format!("date > ?1 AND id IN ({})", billed), &[after, date_to_sql(from), date_to_sql(to)])
    }

    /// Acquisti con data prima di `old`, registrati o arrivati fra `from` e `to`.
    fn late_purchase_keys(&self, old: NaiveDate, from: NaiveDate, to: NaiveDate) -> Result<Vec<(i64, u64)>> {
        let late = "date < ?1 AND id IN (SELECT id FROM documents WHERE json_extract(data, '$.registered') BETWEEN ?2 AND ?3
                    UNION SELECT document_id FROM einvoices WHERE direction = 'IN' AND created_at >= ?2 AND created_at < ?4 AND document_id IS NOT NULL)";
        self.keys_where(&PURCHASES, late, &[date_to_sql(old), date_to_sql(from), date_to_sql(to), date_to_sql(to + chrono::Duration::days(1))])
    }

    fn keys_where(&self, kinds: &[DocKind], filter: &str, args: &[String]) -> Result<Vec<(i64, u64)>> {
        let marks: Vec<String> = kinds.iter().map(|k| format!("'{}'", k.code())).collect();
        let mut st = self.conn().prepare_cached(&format!(
            "SELECT id, version, s_rev, kind, date, total, created_at,
                    CASE WHEN kind = '{}' THEN (SELECT group_concat(s.id || s.status || s.version) FROM doc_lines l JOIN documents s ON s.id = l.source_doc_id WHERE l.document_id = d.id) END
             FROM documents d WHERE status = '{}' AND kind IN ({}) AND {}
             ORDER BY date, number, id",
            DocKind::SelfInvoice.code(),
            DocStatus::Issued.code(),
            marks.join(","),
            filter
        ))?;
        let rows = st.query_map(rusqlite::params_from_iter(args), |r| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            r.get::<_, i64>(1)?.hash(&mut h);
            r.get::<_, i64>(2)?.hash(&mut h);
            r.get::<_, String>(3)?.hash(&mut h);
            r.get::<_, String>(4)?.hash(&mut h);
            r.get::<_, Option<String>>(5)?.hash(&mut h);
            r.get::<_, Option<String>>(6)?.hash(&mut h);
            r.get::<_, Option<String>>(7)?.hash(&mut h);
            Ok((r.get::<_, i64>(0)?, h.finish()))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Riga del registro calcolata una volta per versione del documento.
    fn cached_row(&self, id: i64, key: u64, purchase: bool, make: impl FnOnce(&Document) -> Option<RegisterRow>) -> Result<Option<RegisterRow>> {
        if let Some((k, row)) = self.vat_rows.borrow().get(&(id, purchase)) {
            if *k == key {
                return Ok(row.clone());
            }
        }
        let d = self.document(id)?;
        let row = make(&d);
        self.vat_rows.borrow_mut().insert((id, purchase), (key, row.clone()));
        Ok(row)
    }

    /// Registro dei corrispettivi: vendite al banco per giorno e aliquota.
    pub fn retail_register(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<RetailRow>> {
        Ok(self
            .retail_summary(from, to)?
            .into_iter()
            .filter_map(|d| {
                Some(RetailRow { date: d.date?, count: d.count, gross: d.gross, rates: d.by_rate.into_iter().map(|(l, taxable, tax, _)| (l, taxable, tax)).collect() })
            })
            .collect())
    }

    /// Imposta ad esigibilità differita che diventa esigibile (vendite) o detraibile
    /// (acquisti) nel periodo: in proporzione agli incassi/pagamenti, oppure per intero
    /// (il residuo) quando è trascorso un anno dall'operazione.
    pub fn deferred_vat(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<DeferredRow>> {
        let mut out = Vec::new();
        let kinds: Vec<DocKind> = SALES.iter().chain(PURCHASES.iter()).copied().collect();
        // solo i documenti a esigibilità differita (colonna di riepilogo): prima si
        // rileggevano per intero tutti i documenti degli ultimi tredici mesi
        let marks: Vec<String> = kinds.iter().map(|k| format!("'{}'", k.code())).collect();
        let ids: Vec<i64> = {
            let mut st = self.conn().prepare_cached(&format!(
                "SELECT id FROM documents WHERE status = ?1 AND s_liability = 'D' AND kind IN ({}) AND date >= ?2 AND date <= ?3 ORDER BY date, id",
                marks.join(",")
            ))?;
            let rows = st.query_map(params![DocStatus::Issued.code(), date_to_sql(from - chrono::Duration::days(370)), date_to_sql(to)], |r| r.get(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        for id in ids {
            let d = self.document(id)?;
            let Ok(t) = calc::compute(&d) else { continue };
            let tax_d: Decimal = d.to_eur(t.vat_rows.iter().filter(|r| r.liability == "D").map(|r| r.tax).sum());
            if tax_d.is_zero() || t.total.is_zero() {
                continue;
            }
            let register = if d.kind.is_purchase() { Register::Purchases } else { Register::Sales };
            let sign = if d.kind.is_credit() { Decimal::NEGATIVE_ONE } else { Decimal::ONE };
            // un anno dall'operazione; con la ritenuta il cliente paga meno del totale, e con
            // quel pagamento il corrispettivo è incassato per intero
            let corrected = d.date >= CORRECTED_FROM;
            let expiry = if corrected { d.date + chrono::Months::new(12) } else { d.date + chrono::Duration::days(365) };
            let whole = if corrected && !t.net_to_pay.is_zero() { d.to_eur(t.net_to_pay).abs() } else { t.total.abs() };
            let mut st = self.conn().prepare("SELECT date, amount FROM cash_entries WHERE document_id = ?1")?;
            let mut moves: Vec<(NaiveDate, Decimal)> = st.query_map([d.id], |r| Ok((date_from_sql(&r.get::<_, String>(0)?), dec_from_sql(Some(r.get::<_, String>(1)?)))))?.collect::<std::result::Result<_, _>>()?;
            if !d.is_foreign_currency() {
                moves.extend(self.unrecorded_payments(d.id, moves.iter().map(|m| m.1.abs()).sum())?);
            }
            let share = |a: Decimal| (a.abs() / whole).min(Decimal::ONE) * tax_d;
            let before: Decimal = moves.iter().filter(|(dt, _)| *dt < from && *dt < expiry).map(|(_, a)| share(*a)).sum();
            let within: Decimal = moves.iter().filter(|(dt, _)| *dt >= from && *dt <= to && *dt < expiry).map(|(_, a)| share(*a)).sum();
            let mut tax = within;
            if expiry >= from && expiry <= to {
                tax = (tax_d - before).max(Decimal::ZERO);
            }
            let tax = openfatt_core::money::round2(tax.min(tax_d - before).max(Decimal::ZERO)) * sign;
            if !tax.is_zero() {
                out.push(DeferredRow { document_id: d.id, label: format!("{} {} del {} - {}", d.kind.label(), d.number_label(), d.date.format("%d/%m/%Y"), d.party.display_name()), register: Some(register), tax });
            }
        }
        Ok(out)
    }

    /// Pagamenti segnati sulle scadenze di un documento senza un movimento di prima nota (fatture
    /// di un altro programma importate già saldate): `recorded` è la somma dei movimenti che ci sono.
    fn unrecorded_payments(&self, doc_id: i64, mut recorded: Decimal) -> Result<Vec<(NaiveDate, Decimal)>> {
        let mut st = self.conn().prepare_cached("SELECT COALESCE(paid_date, date), paid FROM due_dates WHERE document_id = ?1 AND paid <> '0' ORDER BY 1, id")?;
        let paid: Vec<(NaiveDate, Decimal)> = st.query_map([doc_id], |r| Ok((date_from_sql(&r.get::<_, String>(0)?), dec_from_sql(Some(r.get::<_, String>(1)?)).abs())))?.collect::<std::result::Result<_, _>>()?;
        Ok(paid
            .into_iter()
            .filter_map(|(day, amount)| {
                let known = amount.min(recorded);
                recorded -= known;
                (amount > known).then_some((day, amount - known))
            })
            .collect())
    }

    /// Anno in regime forfettario: l'azienda lo è adesso e in quell'anno non ha addebitato IVA. Chi
    /// è passato al forfettario quest'anno ha ancora da chiudere le liquidazioni di quello prima.
    pub fn flat_year(&self, year: i32) -> Result<bool> {
        if self.regime() != crate::Regime::Flat {
            return Ok(false);
        }
        let (from, to) = (Period::new(year, 1, Periodicity::Monthly).first(), Period::new(year, 12, Periodicity::Monthly).last());
        let charged = self.sales_rows(&SALES, from, to)?.iter().any(|r| !r.reverse_charge && !r.tax().is_zero());
        Ok(!charged && !self.retail_register(from, to)?.iter().any(|r| r.rates.iter().any(|(_, _, tax)| !tax.is_zero())))
    }

    /// IVA degli acquisti in reverse charge che un forfettario versa ogni trimestre (vuoto per
    /// gli altri regimi e prima del 2026, quando si versava ogni mese).
    pub fn flat_vat(&self, year: i32) -> Result<Vec<FlatVat>> {
        if year < 2026 || !self.flat_year(year)? {
            return Ok(Vec::new());
        }
        let mut payments = self.f24_payments(year)?;
        payments.extend(self.f24_payments(year + 1)?);
        (1..=4)
            .map(|quarter| {
                let p = Period::new(year, quarter, Periodicity::Quarterly);
                let rows: Vec<RegisterRow> = self.sales_rows(&[DocKind::SelfInvoice], p.first(), p.last())?.into_iter().filter(|r| r.reverse_charge).collect();
                let mut q = FlatVat { year, quarter, count: rows.len(), taxable: rows.iter().map(|r| r.taxable()).sum(), tax: openfatt_core::money::round2(rows.iter().map(|r| r.tax()).sum()), paid_on: None };
                q.paid_on = payments.iter().find(|f| f.items.iter().any(|i| i.year == year && i.code.trim() == q.f24_code())).map(|f| f.date);
                Ok(q)
            })
            .collect()
    }

    /// Fatture differite che mettono la loro IVA in un periodo dopo che era scaduto il suo
    /// versamento: la differenza va versata con il ravvedimento.
    pub fn late_deferred(&self, p: Period) -> Result<Vec<RegisterRow>> {
        Ok(self.sales_rows(&[DocKind::Invoice, DocKind::AccompanyingInvoice], p.first(), p.last())?.into_iter().filter(|r| r.delivered.is_some() && r.date > p.payment_due() && !r.tax().is_zero()).collect())
    }

    /// Totali dei righi VP2-VP5 per il periodo.
    pub fn vat_period_totals(&self, p: Period) -> Result<PeriodTotals> {
        let (from, to) = (p.first(), p.last());
        let sales = self.vat_register(Register::Sales, from, to)?;
        let purchases = self.vat_register(Register::Purchases, from, to)?;
        let retail = self.retail_register(from, to)?;
        let deferred = self.deferred_vat(from, to)?;
        let mut t = PeriodTotals::compute(&sales, &purchases, &retail, &deferred);
        if self.flat_year(p.year)? {
            t.vat_deducted = Decimal::ZERO;
        }
        Ok(t)
    }

    /// Liquidazioni dell'anno fino al periodo indicato (compreso), con i riporti.
    /// La scrivania, l'agenda e la previsione le chiedono una dopo l'altra: finché l'archivio
    /// non cambia si ricalcolano una volta sola.
    pub fn vat_liquidations(&self, year: i32, upto: u32) -> Result<Liquidations> {
        // dentro un'operazione non ancora conclusa non si ricorda niente: potrebbe essere annullata
        let now = self.conn().is_autocommit().then(|| self.generation());
        if let Some((g, y, known)) = self.liquidations.borrow().as_ref() {
            if Some(*g) == now && *y == year && known.len() >= upto as usize {
                return Ok(known[..upto as usize].to_vec());
            }
        }
        let s = self.vat_settings()?;
        let mut out: Liquidations = Vec::new();
        for i in 1..=upto {
            let p = Period::new(year, i, s.periodicity);
            let l = openfatt_core::vat::liquidate(p, self.vat_period_totals(p)?, self.vat_inputs(p)?, out.last().map(|x| &x.1));
            out.push((p, l));
        }
        if let Some(g) = now {
            *self.liquidations.borrow_mut() = Some((g, year, out.clone()));
        }
        Ok(out)
    }
}

/// Riga del prospetto del regime del margine (beni usati, art. 36 DL 41/1995, metodo analitico).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MarginRow {
    pub document_id: i64,
    pub date: NaiveDate,
    pub document: String,
    pub description: String,
    /// Prezzo di vendita (con il segno: negativo per le note di credito).
    pub sale: Decimal,
    /// Prezzo di acquisto del bene (costo della riga).
    pub cost: Decimal,
    /// Margine che entra nel calcolo: per le vendite sotto costo è zero.
    pub margin: Decimal,
    pub note: String,
}

/// Prospetto del margine di un periodo.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MarginReport {
    pub rows: Vec<MarginRow>,
    pub margin: Decimal,
    /// Margine al netto dell'imposta (scorporo con l'aliquota indicata) e imposta.
    pub taxable: Decimal,
    pub tax: Decimal,
    pub rate: Decimal,
    pub warnings: Vec<String>,
}

impl Store {
    /// Prospetto del regime del margine con il metodo analitico: per ogni riga venduta con
    /// natura N5 il margine è il prezzo di vendita meno il prezzo di acquisto (il costo della
    /// riga); l'imposta si ottiene per scorporo dal margine. Le vendite sotto costo non
    /// riducono gli altri margini; le note di credito sì, perché annullano la vendita.
    /// È un prospetto di lavoro: l'imposta così calcolata non entra da sola nella
    /// liquidazione periodica e va riportata con il commercialista.
    pub fn margin_scheme(&self, from: NaiveDate, to: NaiveDate, rate: Decimal) -> Result<MarginReport> {
        let kinds = [DocKind::Invoice, DocKind::AccompanyingInvoice, DocKind::CreditNote, DocKind::DebitNote, DocKind::RetailSale];
        let mut rep = MarginReport { rate, ..Default::default() };
        for (id, _) in self.issued_keys(&kinds, from, to)? {
            let d = self.document(id)?;
            let Ok(t) = calc::compute(&d) else { continue };
            let sign = if d.kind.is_credit() { Decimal::NEGATIVE_ONE } else { Decimal::ONE };
            for lc in t.lines.iter().filter(|l| !l.is_text && !l.is_generated && l.vat.natura.as_deref() == Some("N5")) {
                let Some(line) = lc.index.and_then(|i| d.lines.get(i)) else { continue };
                let sale = d.to_eur(lc.total) * sign;
                let cost = openfatt_core::money::round2(line.unit_cost * line.qty) * sign;
                let raw = sale - cost;
                let mut note = String::new();
                if line.unit_cost.is_zero() {
                    note = "prezzo di acquisto mancante: margine pari all'intero prezzo".into();
                    rep.warnings.push(format!("{} {}: {} senza prezzo di acquisto", d.kind.label(), d.number_label(), line.description));
                }
                let margin = if sign == Decimal::ONE && raw < Decimal::ZERO {
                    note = "venduto sotto costo: margine zero".into();
                    Decimal::ZERO
                } else {
                    raw
                };
                rep.margin += margin;
                rep.rows.push(MarginRow { document_id: d.id, date: d.date, document: format!("{} {}", d.kind.label(), d.number_label()), description: line.description.clone(), sale, cost, margin, note });
            }
        }
        let base = rep.margin.max(Decimal::ZERO);
        let divisor = Decimal::ONE + rate / Decimal::from(100);
        rep.taxable = openfatt_core::money::round2(base / divisor);
        rep.tax = base - rep.taxable;
        if rep.margin < Decimal::ZERO {
            rep.warnings.push("Margine complessivo negativo nel periodo: con il metodo analitico non dà credito d'imposta.".into());
        }
        Ok(rep)
    }
}
