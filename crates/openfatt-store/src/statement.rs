//! Estratto conto di un cliente o fornitore: documenti, incassi e saldo progressivo, partite
//! aperte a una data, abitudini di pagamento.
//!
//! Il saldo è lo stesso dello scadenzario: i documenti contano per le loro scadenze e ogni
//! incasso per quanto ha coperto. Le compensazioni fra nota di credito e fatture non
//! compaiono, perché la nota è già un movimento a favore. I pagamenti segnati sulla
//! scadenza senza una registrazione (archivi importati) diventano movimenti a parte, così il
//! saldo torna sempre. Gli importi dei documenti in valuta sono in euro, al loro cambio.

use std::collections::{BTreeMap, HashMap};

use chrono::{Duration, NaiveDate};
use rusqlite::params;
use rust_decimal::Decimal;

use openfatt_core::model::DocKind;

use crate::{date_from_sql, dec_from_sql, method_text, DueRow, Result, Store, COMPENSATION};

/// Movimento dell'estratto conto.
#[derive(Debug, Clone, PartialEq)]
pub struct StatementRow {
    pub date: NaiveDate,
    /// Documento da aprire (quello del movimento, o il primo coperto dall'incasso).
    pub document_id: i64,
    pub text: String,
    /// Aumenta quanto resta da saldare: fatture, rimborsi di note di credito.
    pub charge: Decimal,
    /// Lo riduce: incassi, note di credito, abbuoni.
    pub credit: Decimal,
    /// Saldo dopo il movimento.
    pub balance: Decimal,
}

/// Scadenza ancora aperta alla data dell'estratto conto.
#[derive(Debug, Clone)]
pub struct OpenItem {
    pub due: DueRow,
    /// Residuo alla data in euro, con il segno (le note di credito in negativo).
    pub residual: Decimal,
    /// Giorni di ritardo alla data (0 se non è ancora scaduta).
    pub days: i64,
}

/// Estratto conto di un soggetto.
#[derive(Debug, Clone)]
pub struct Statement {
    /// Lato cliente (vendite) o fornitore (acquisti).
    pub customer: bool,
    pub from: Option<NaiveDate>,
    pub to: NaiveDate,
    /// Saldo prima del periodo.
    pub opening: Decimal,
    pub rows: Vec<StatementRow>,
    /// Saldo alla fine: positivo = il cliente deve ancora pagare (o si deve al fornitore).
    pub closing: Decimal,
    pub open: Vec<OpenItem>,
    /// Ci sono documenti in valuta estera, convertiti in euro.
    pub foreign: bool,
}

impl Statement {
    pub fn charges(&self) -> Decimal {
        self.rows.iter().map(|r| r.charge).sum()
    }
    pub fn credits(&self) -> Decimal {
        self.rows.iter().map(|r| r.credit).sum()
    }
    /// Già scaduto alla data, note di credito escluse.
    pub fn overdue(&self) -> Decimal {
        self.open.iter().filter(|o| o.days > 0 && o.residual > Decimal::ZERO).map(|o| o.residual).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.open.is_empty() && self.opening.is_zero()
    }
}

/// Come paga un soggetto, dalle scadenze già saldate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaymentHabits {
    /// Scadenze saldate considerate.
    pub settled: usize,
    /// Giorni medi fra scadenza e saldo, pesati sugli importi (negativi = in anticipo).
    pub average_days: i64,
    /// Quante saldate entro la scadenza (con tre giorni di tolleranza per la valuta).
    pub on_time: usize,
    pub worst_days: i64,
}

impl PaymentHabits {
    /// "paga in media 12 giorni dopo la scadenza (8 scadenze, 3 puntuali)"
    pub fn text(&self) -> String {
        let when = match self.average_days {
            0 => "paga in media alla scadenza".to_string(),
            d => format!("paga in media {} {}", openfatt_core::count(d.unsigned_abs() as usize, "giorno", "giorni"), if d > 0 { "dopo la scadenza" } else { "prima della scadenza" }),
        };
        let base = openfatt_core::count(self.settled, "scadenza saldata", "scadenze saldate");
        format!("{} ({}, {} nei termini)", when, base, self.on_time)
    }
}

/// Giorni di tolleranza oltre la scadenza: valuta della banca e fine settimana.
const ON_TIME_DAYS: i64 = 3;
/// Quanto indietro si guarda per le abitudini di pagamento.
const HABIT_DAYS: i64 = 730;

/// Abitudini di pagamento dalle scadenze di uno stesso soggetto (e dello stesso lato).
pub fn habits_of<'a>(dues: impl IntoIterator<Item = &'a DueRow>, today: NaiveDate) -> Option<PaymentHabits> {
    let from = today - Duration::days(HABIT_DAYS);
    let mut h = PaymentHabits { worst_days: i64::MIN, ..Default::default() };
    let (mut weighted, mut total) = (Decimal::ZERO, Decimal::ZERO);
    for d in dues {
        let Some(paid) = d.paid_date else { continue };
        // solo denaro arrivato davvero: niente compensazioni, abbuoni totali e note di credito
        if d.draft || d.is_credit() || d.compensated || d.paid <= Decimal::ZERO || d.residual() > Decimal::ZERO || paid < from {
            continue;
        }
        let days = (paid - d.date).num_days();
        h.settled += 1;
        h.on_time += usize::from(days <= ON_TIME_DAYS);
        h.worst_days = h.worst_days.max(days);
        weighted += d.paid * Decimal::from(days);
        total += d.paid;
    }
    if h.settled == 0 || total.is_zero() {
        return None;
    }
    use rust_decimal::prelude::ToPrimitive;
    h.average_days = openfatt_core::money::round_dp(weighted / total, 0).to_i64().unwrap_or(0);
    Some(h)
}

/// Quota di un incasso su una scadenza.
struct Share {
    payment: i64,
    date: NaiveDate,
    amount: Decimal,
    writeoff: Decimal,
    /// Modalità e riferimento; vuoto per le compensazioni.
    method: Option<String>,
}

struct DocHead {
    kind: DocKind,
    date: NaiveDate,
    label: String,
    /// Netto a pagare in euro.
    net: Decimal,
    foreign: bool,
    /// Fattura di una vendita al banco, già incassata alla cassa.
    from_receipt: bool,
}

impl Store {
    /// Estratto conto del soggetto fino a `to` (compreso), dal lato cliente o fornitore. Con
    /// `from` i movimenti precedenti diventano il saldo iniziale.
    pub fn statement(&self, party_id: i64, customer: bool, from: Option<NaiveDate>, to: NaiveDate) -> Result<Statement> {
        let docs = self.statement_docs(party_id, customer)?;
        let dues: Vec<DueRow> = self.query_dues("WHERE d.status = 'EMESSO' AND d.party_id = ?1 ORDER BY s.date, s.id", &[&party_id])?.into_iter().filter(|d| d.customer_side() == customer && docs.contains_key(&d.document_id)).collect();
        let shares = self.statement_shares(party_id)?;
        let none: Vec<Share> = Vec::new();
        let shares_of = |due: i64| shares.get(&due).unwrap_or(&none);

        // con l'ordine nel giorno: prima i documenti, poi gli incassi, poi gli abbuoni
        let mut moves: Vec<((NaiveDate, u8, i64), StatementRow)> = Vec::new();
        let mut add = |key: (NaiveDate, u8, i64), document_id: i64, text: String, effect: Decimal| {
            if !effect.is_zero() {
                moves.push((key, StatementRow { date: key.0, document_id, text, charge: effect.max(Decimal::ZERO), credit: (-effect).max(Decimal::ZERO), balance: Decimal::ZERO }));
            }
        };

        for (id, d) in &docs {
            let sign = if d.kind.is_credit() { Decimal::NEGATIVE_ONE } else { Decimal::ONE };
            let mut own = dues.iter().filter(|x| x.document_id == *id).peekable();
            let amount: Decimal = if own.peek().is_some() { own.map(|x| x.eur(x.amount)).sum() } else { d.net };
            add((d.date, 0, *id), *id, d.label.clone(), amount * sign);
            if d.from_receipt && !dues.iter().any(|x| x.document_id == *id) {
                add((d.date, 1, *id), *id, format!("Pagata alla cassa con la vendita al banco ({})", d.label), -amount * sign);
            }
        }

        // un incasso su più scadenze è un movimento solo
        struct Paid {
            date: NaiveDate,
            document: i64,
            method: String,
            effect: Decimal,
            docs: Vec<String>,
        }
        let mut payments: BTreeMap<i64, Paid> = BTreeMap::new();
        for due in &dues {
            let label = &docs[&due.document_id].label;
            let (mut amounts, mut writeoffs) = (Decimal::ZERO, Decimal::ZERO);
            // in euro per differenza dal totale convertito: più acconti di una fattura in valuta
            // danno insieme lo stesso importo della fattura
            let mut done = Decimal::ZERO;
            let mut eur = |amount: Decimal| {
                let before = due.eur(done);
                done += amount;
                due.eur(done) - before
            };
            for s in shares_of(due.id) {
                amounts += s.amount;
                writeoffs += s.writeoff;
                if let Some(method) = &s.method {
                    let p = payments.entry(s.payment).or_insert_with(|| Paid { date: s.date, document: due.document_id, method: method.clone(), effect: Decimal::ZERO, docs: Vec::new() });
                    p.effect -= eur(s.amount) * due.sign();
                    if !p.docs.contains(label) {
                        p.docs.push(label.clone());
                    }
                } else {
                    eur(s.amount);
                }
                add((s.date, 3, due.id), due.document_id, format!("Abbuono su {}", label), -eur(s.writeoff) * due.sign());
            }
            // pagamenti e abbuoni segnati sulla scadenza senza una registrazione
            let when = due.paid_date.unwrap_or(due.date);
            add((when, 4, due.id), due.document_id, format!("{} registrato su {}", if customer { "Incasso" } else { "Pagamento" }, label), -eur(due.paid - amounts) * due.sign());
            add((when, 5, due.id), due.document_id, format!("Abbuono su {}", label), -eur(due.writeoff - writeoffs) * due.sign());
        }
        for (id, p) in payments {
            // un movimento che aumenta il saldo è il rimborso di una nota di credito
            let verb = match (p.effect > Decimal::ZERO, customer) {
                (true, true) => "Rimborso",
                (true, false) => "Rimborso ricevuto",
                (false, true) => "Incasso",
                (false, false) => "Pagamento",
            };
            add((p.date, 2, id), p.document, format!("{} {} ({})", verb, p.method, p.docs.join(", ")), p.effect);
        }

        moves.sort_by_key(|(key, _)| *key);
        let mut opening = Decimal::ZERO;
        let mut balance = Decimal::ZERO;
        let mut rows = Vec::new();
        for (_, mut r) in moves {
            if r.date > to {
                break;
            }
            balance += r.charge - r.credit;
            if from.is_some_and(|f| r.date < f) {
                opening = balance;
                continue;
            }
            r.balance = balance;
            rows.push(r);
        }

        let mut open = Vec::new();
        for due in dues {
            if docs[&due.document_id].date > to {
                continue;
            }
            let (mut registered, mut settled) = (Decimal::ZERO, Decimal::ZERO);
            for s in shares_of(due.id) {
                registered += s.amount + s.writeoff;
                if s.date <= to {
                    settled += s.amount + s.writeoff;
                }
            }
            if due.paid_date.unwrap_or(due.date) <= to {
                settled += due.paid + due.writeoff - registered;
            }
            let residual = due.eur(due.amount) - due.eur(settled);
            if residual > Decimal::ZERO {
                open.push(OpenItem { days: (to - due.date).num_days().max(0), residual: residual * due.sign(), due });
            }
        }
        let foreign = docs.values().any(|d| d.foreign && d.date <= to);
        Ok(Statement { customer, from, to, opening, rows, closing: balance, open, foreign })
    }

    /// Documenti emessi del soggetto che fanno credito o debito.
    fn statement_docs(&self, party_id: i64, customer: bool) -> Result<BTreeMap<i64, DocHead>> {
        let mut st = self.conn().prepare(
            "SELECT id, kind, number, series, date, external_number, net_to_pay, json_extract(data, '$.from_receipt_id') IS NOT NULL, s_legacy_fe
             FROM documents WHERE party_id = ?1 AND status = 'EMESSO'",
        )?;
        let rows = st.query_map(params![party_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, bool>(7)?, r.get::<_, bool>(8)?))
        })?;
        let currencies = self.foreign_documents()?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (id, kind, number, series, date, external, net, from_receipt, legacy) = row?;
            let Some(kind) = DocKind::from_code(&kind).filter(|k| k.has_due_dates() && k.is_sale() == customer) else { continue };
            let external = external.unwrap_or_default().trim().to_string();
            let number = crate::ledger::number_text(number, &series, if legacy && !kind.is_purchase() { &external } else { "" });
            // il fornitore riconosce il proprio numero: il nostro resta come protocollo
            let mut label = match (customer, external.is_empty()) {
                (false, false) => format!("{} {} (prot. {})", if kind.is_credit() { "Nota di credito" } else { "Fattura" }, external, number),
                _ => format!("{} {}", kind.label(), number),
            };
            let mut net = dec_from_sql(net);
            let foreign = currencies.get(&id);
            if let Some(f) = foreign {
                label = format!("{} ({})", label, f.text(net));
                net = f.eur(net);
            }
            out.insert(id, DocHead { kind, date: date_from_sql(&date), label, net, foreign: foreign.is_some(), from_receipt });
        }
        Ok(out)
    }

    /// Quote degli incassi sulle scadenze del soggetto, per scadenza e in ordine di data.
    fn statement_shares(&self, party_id: i64) -> Result<HashMap<i64, Vec<Share>>> {
        let mut st = self.conn().prepare(
            "SELECT a.due_id, a.payment_id, p.date, a.amount, a.writeoff, p.mp_code, p.reference
             FROM payment_allocations a JOIN payments p ON p.id = a.payment_id JOIN due_dates s ON s.id = a.due_id JOIN documents d ON d.id = s.document_id
             WHERE d.party_id = ?1 AND d.status = 'EMESSO' ORDER BY p.date, a.id",
        )?;
        let rows = st.query_map(params![party_id], |r| {
            let code: String = r.get(5)?;
            let method = (code != COMPENSATION).then_some(method_text(&code, &r.get::<_, String>(6)?));
            Ok((r.get::<_, i64>(0)?, Share { payment: r.get(1)?, date: date_from_sql(&r.get::<_, String>(2)?), amount: dec_from_sql(r.get(3)?), writeoff: dec_from_sql(r.get(4)?), method }))
        })?;
        let mut out: HashMap<i64, Vec<Share>> = HashMap::new();
        for row in rows {
            let (due, share) = row?;
            out.entry(due).or_default().push(share);
        }
        Ok(out)
    }

    /// Abitudini di pagamento di tutti i clienti (o fornitori), per soggetto.
    pub fn payment_habits(&self, customer: bool, today: NaiveDate) -> Result<HashMap<i64, PaymentHabits>> {
        let mut by_party: HashMap<i64, Vec<DueRow>> = HashMap::new();
        for d in self.query_dues("WHERE d.status = 'EMESSO' AND d.party_id IS NOT NULL AND s.paid_date IS NOT NULL", &[])? {
            if d.customer_side() == customer {
                by_party.entry(d.party_id.unwrap_or_default()).or_default().push(d);
            }
        }
        Ok(by_party.into_iter().filter_map(|(id, dues)| habits_of(&dues, today).map(|h| (id, h))).collect())
    }

    /// Abitudini di pagamento di un soggetto.
    pub fn payment_habits_of(&self, party_id: i64, customer: bool, today: NaiveDate) -> Result<Option<PaymentHabits>> {
        let dues = self.query_dues("WHERE d.status = 'EMESSO' AND d.party_id = ?1 AND s.paid_date IS NOT NULL", &[&party_id])?;
        Ok(habits_of(dues.iter().filter(|d| d.customer_side() == customer), today))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Allocation, NewPayment};
    use openfatt_core::dec;
    use openfatt_core::model::*;

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    struct Fixture {
        s: Store,
        party: Party,
        vat: VatRef,
        pay: i64,
    }

    fn fixture() -> Fixture {
        let s = Store::open_in_memory().unwrap();
        let vat = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let party = s.save_party(&Party { name: "Rossi Arredi".into(), role: PartyRole::Both, vat_number: "12345678903".into(), ..Default::default() }).unwrap();
        let pay = s.save_payment_method(&PaymentMethod { name: "30 gg".into(), mp_code: "MP05".into(), installments: vec![Installment { days: 30, percent: dec!(100), ..Default::default() }], active: true, ..Default::default() }).unwrap();
        Fixture { s, party, vat, pay }
    }

    impl Fixture {
        fn doc(&self, kind: DocKind, date: NaiveDate, net: Decimal) -> Document {
            let mut d = Document::new(kind);
            d.date = date;
            d.party_id = Some(self.party.id);
            d.payment_id = Some(self.pay);
            d.external_number = if kind.is_purchase() { "345/A".into() } else { String::new() };
            d.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: net, vat: self.vat.clone(), ..Default::default() });
            self.s.issue_document(self.s.save_document(&d).unwrap().id).unwrap()
        }
        fn pay(&self, date: NaiveDate, reference: &str, parts: &[(&Document, Decimal, bool)]) {
            let allocations = parts.iter().map(|(d, amount, writeoff)| Allocation { due_id: d.due_dates[0].id, amount: *amount, writeoff: *writeoff }).collect();
            self.s.register_payment(&NewPayment { date, mp_code: "MP05".into(), account: "Banca".into(), reference: reference.into(), notes: String::new(), allocations }).unwrap();
        }
        fn exposure(&self) -> Decimal {
            self.s.credit_status(&self.party, day(12, 31), None).unwrap().exposure
        }
    }

    /// Fatture in valuta: movimenti, saldi, fido, solleciti e previsione in euro al loro cambio;
    /// gli incassi si registrano nella valuta della fattura.
    #[test]
    fn documenti_in_valuta_in_euro() {
        let f = fixture();
        f.doc(DocKind::Invoice, day(1, 5), dec!(100)); // 122 euro
        let mut usd = Document::new(DocKind::Invoice);
        (usd.date, usd.party_id, usd.payment_id) = (day(1, 10), Some(f.party.id), Some(f.pay));
        (usd.currency, usd.exchange_rate) = ("USD".into(), dec!(1.1));
        let export = VatRef { vat_id: None, rate: Decimal::ZERO, natura: Some("N3.1".into()), legal_ref: String::new(), split: false };
        usd.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(1000), vat: export, ..Default::default() });
        let model = usd.clone();
        let usd = f.s.issue_document(f.s.save_document(&usd).unwrap().id).unwrap();

        let closing = |to: NaiveDate| f.s.statement(f.party.id, true, None, to).unwrap();
        let st = closing(day(1, 31));
        assert_eq!((st.closing, f.exposure(), st.foreign), (dec!(1031.09), dec!(1031.09), true));
        assert_eq!((st.rows[1].charge, st.rows[1].text.ends_with("(USD 1.000,00)")), (dec!(909.09), true), "{}", st.rows[1].text);
        // tre acconti uguali più il resto danno insieme l'importo convertito, al centesimo
        for (n, amount) in [dec!(333.33), dec!(333.33), dec!(333.34)].into_iter().enumerate() {
            let left = f.s.dues_of_document(usd.id).unwrap().remove(0);
            assert_eq!(left.residual(), dec!(1000) - dec!(333.33) * Decimal::from(n as i64));
            f.pay(day(2, 1 + n as u32), "", &[(&usd, amount, false)]);
        }
        let st = closing(day(12, 31));
        assert_eq!((st.closing, f.exposure(), st.open.len()), (dec!(122), dec!(122), 1));
        assert_eq!(closing(day(2, 1)).open.iter().map(|o| o.residual).collect::<Vec<_>>(), [dec!(122), dec!(606.06)]);

        // un'altra in valuta ancora aperta: previsione, home e solleciti contano gli euro
        let open = f.s.save_document(&Document { date: day(3, 10), ..model }).unwrap();
        let open = f.s.issue_document(open.id).unwrap();
        let settings = crate::ForecastSettings { days: 90, include_overdue: true, ..Default::default() };
        let item = f.s.forecast(day(3, 15), &settings).unwrap().items.into_iter().find(|i| i.document_id == Some(open.id)).unwrap();
        assert!(item.amount == dec!(909.09) && item.text.contains("USD 1.000,00"), "{:?}", item);
        assert_eq!(f.s.reminder_candidates(day(6, 30), 0, 0).unwrap()[0].overdue_total, dec!(1031.09));
        // in una distinta o in una registrazione sola non si mescolano le valute
        assert!(f.s.bank_pending(crate::BankKind::Sct).unwrap().is_empty());
        let both: Vec<Allocation> = f.s.open_dues_of_party(Some(f.party.id), "", true).unwrap().iter().map(|d| Allocation { due_id: d.id, amount: dec!(1), writeoff: false }).collect();
        let e = f.s.register_payment(&NewPayment { date: day(4, 1), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: both }).unwrap_err();
        assert!(e.to_string().contains("valute diverse"), "{}", e);
        // le poche fatture in valuta si trovano con il loro indice, senza rileggere le altre
        let plan: String = f.s.conn().query_row("EXPLAIN QUERY PLAN SELECT id FROM documents WHERE COALESCE(json_extract(data, '$.currency'), '') NOT IN ('', 'EUR')", [], |r| r.get(3)).unwrap();
        assert!(plan.contains("ix_documents_foreign"), "{}", plan);
        let plan: String = f.s.conn().query_row("EXPLAIN QUERY PLAN SELECT id FROM documents WHERE json_extract(data, '$.registered') BETWEEN 'a' AND 'b'", [], |r| r.get(3)).unwrap();
        assert!(plan.contains("ix_documents_registered"), "{}", plan);
    }

    #[test]
    fn saldo_progressivo_uguale_allo_scadenzario() {
        let f = fixture();
        let a = f.doc(DocKind::Invoice, day(1, 10), dec!(100)); // 122
        let b = f.doc(DocKind::Invoice, day(2, 10), dec!(200)); // 244
        let c = f.doc(DocKind::Invoice, day(3, 10), dec!(50)); // 61
        // un bonifico solo per la prima e parte della seconda; il resto con un abbuono
        f.pay(day(2, 20), "CRO 1", &[(&a, dec!(122), false), (&b, dec!(100), false)]);
        f.pay(day(4, 1), "CRO 2", &[(&b, dec!(143), true)]);
        // nota di credito da 36,60: 30 compensati con la terza fattura, il resto rimborsato
        let n = f.doc(DocKind::CreditNote, day(4, 5), dec!(30));
        f.s.compensate(&[n.due_dates[0].id], day(4, 6), &[Allocation { due_id: c.due_dates[0].id, amount: dec!(30), writeoff: false }], "").unwrap();
        f.pay(day(4, 10), "CRO 3", &[(&n, dec!(6.60), false)]);

        let st = f.s.statement(f.party.id, true, None, day(12, 31)).unwrap();
        let got: Vec<(u32, u32, Decimal, Decimal, Decimal)> = st.rows.iter().map(|r| { use chrono::Datelike; (r.date.month(), r.date.day(), r.charge, r.credit, r.balance) }).collect();
        assert_eq!(
            got,
            vec![
                (1, 10, dec!(122.00), dec!(0), dec!(122.00)),
                (2, 10, dec!(244.00), dec!(0), dec!(366.00)),
                (2, 20, dec!(0), dec!(222), dec!(144.00)),
                (3, 10, dec!(61.00), dec!(0), dec!(205.00)),
                (4, 1, dec!(0), dec!(143), dec!(62.00)),
                (4, 1, dec!(0), dec!(1.00), dec!(61.00)),
                (4, 5, dec!(0), dec!(36.60), dec!(24.40)),
                (4, 10, dec!(6.60), dec!(0), dec!(31.00)),
            ]
        );
        assert_eq!(st.rows[2].text, "Incasso Bonifico CRO 1 (Fattura 1, Fattura 2)");
        assert!(st.rows[5].text.starts_with("Abbuono su Fattura 2"));
        assert!(st.rows[7].text.starts_with("Rimborso"), "{}", st.rows[7].text);
        assert_eq!(st.closing, f.exposure());
        assert_eq!(st.open.len(), 1);
        assert_eq!((st.open[0].residual, st.open[0].due.document_id), (dec!(31.00), c.id));

        // un periodo: i movimenti di prima diventano il saldo iniziale
        let p = f.s.statement(f.party.id, true, Some(day(3, 1)), day(4, 4)).unwrap();
        assert_eq!((p.opening, p.rows.len(), p.closing), (dec!(144.00), 3, dec!(61.00)));
        assert_eq!(p.opening + p.charges() - p.credits(), p.closing);
        // a quella data la terza fattura era tutta aperta e non ancora scaduta
        assert_eq!(p.open.iter().map(|o| (o.residual, o.days)).collect::<Vec<_>>(), vec![(dec!(61.00), 0)]);
        // al 25 febbraio la seconda fattura aveva 144 euro aperti
        let q = f.s.statement(f.party.id, true, None, day(2, 25)).unwrap();
        assert_eq!((q.closing, q.open.iter().map(|o| o.residual).sum::<Decimal>()), (dec!(144.00), dec!(144.00)));
        // il lato fornitore è separato
        assert!(f.s.statement(f.party.id, false, None, day(12, 31)).unwrap().is_empty());
    }

    #[test]
    fn pagamenti_senza_registrazione_e_vendite_al_banco() {
        let f = fixture();
        let a = f.doc(DocKind::Invoice, day(1, 10), dec!(100));
        // come in un archivio importato: pagato sulla scadenza, senza registrazione
        f.s.conn().execute("UPDATE due_dates SET paid = '100', writeoff = '2', paid_date = '2026-02-05' WHERE id = ?1", [a.due_dates[0].id]).unwrap();
        // fattura di una vendita già incassata alla cassa: nessuna scadenza, saldo invariato
        let b = f.doc(DocKind::Invoice, day(1, 20), dec!(10));
        f.s.conn().execute("DELETE FROM due_dates WHERE document_id = ?1", [b.id]).unwrap();
        f.s.conn().execute("UPDATE documents SET data = json_set(data, '$.from_receipt_id', 7) WHERE id = ?1", [b.id]).unwrap();
        let st = f.s.statement(f.party.id, true, None, day(12, 31)).unwrap();
        let texts: Vec<&str> = st.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, vec!["Fattura 1", "Fattura 2", "Pagata alla cassa con la vendita al banco (Fattura 2)", "Incasso registrato su Fattura 1", "Abbuono su Fattura 1"]);
        assert_eq!(st.closing, dec!(20.00));
        assert_eq!(st.closing, f.exposure());
        assert_eq!(st.overdue(), dec!(20.00));
    }

    #[test]
    fn lato_fornitore_con_il_suo_numero() {
        let f = fixture();
        let a = f.doc(DocKind::PurchaseInvoice, day(5, 1), dec!(100));
        f.doc(DocKind::Invoice, day(5, 2), dec!(10));
        f.pay(day(5, 31), "", &[(&a, dec!(22), false)]);
        let st = f.s.statement(f.party.id, false, None, day(6, 30)).unwrap();
        assert_eq!(st.rows.len(), 2);
        assert_eq!(st.rows[0].text, "Fattura 345/A (prot. 1)");
        assert!(st.rows[1].text.starts_with("Pagamento Bonifico"));
        assert_eq!((st.closing, st.overdue()), (dec!(100.00), dec!(100.00)));
        assert_eq!(st.open[0].days, 30);
    }

    #[test]
    fn abitudini_di_pagamento() {
        let f = fixture();
        let today = day(12, 31);
        assert_eq!(f.s.payment_habits_of(f.party.id, true, today).unwrap(), None);
        // scadenza il 9/2: pagata 20 giorni dopo; scadenza il 12/3: pagata il giorno prima
        let a = f.doc(DocKind::Invoice, day(1, 10), dec!(300));
        let b = f.doc(DocKind::Invoice, day(2, 10), dec!(100));
        f.pay(day(3, 1), "", &[(&a, dec!(366), false)]);
        f.pay(day(3, 11), "", &[(&b, dec!(122), false)]);
        // pagata solo in parte: non conta
        let c = f.doc(DocKind::Invoice, day(6, 1), dec!(100));
        f.pay(day(8, 1), "", &[(&c, dec!(1), false)]);
        let h = f.s.payment_habits_of(f.party.id, true, today).unwrap().unwrap();
        // media pesata: (366 x 20 - 122 x 1) / 488 = 14,75
        assert_eq!(h, PaymentHabits { settled: 2, average_days: 15, on_time: 1, worst_days: 20 });
        assert_eq!(h.text(), "paga in media 15 giorni dopo la scadenza (2 scadenze saldate, 1 nei termini)");
        assert_eq!(f.s.payment_habits(true, today).unwrap()[&f.party.id], h);
        assert!(f.s.payment_habits(false, today).unwrap().is_empty());
        // le vecchie abitudini non contano più
        assert_eq!(f.s.payment_habits_of(f.party.id, true, today + Duration::days(900)).unwrap(), None);
    }
}
