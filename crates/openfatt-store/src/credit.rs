//! Fido, clienti bloccati e posizioni aperte.
//!
//! L'esposizione di un cliente è quanto deve ancora pagare: residuo delle scadenze aperte
//! dei documenti emessi meno le note di credito non ancora compensate. Superato il fido, o
//! con il cliente bloccato (insolvente), i nuovi documenti di vendita chiedono conferma.
//!
//! Le posizioni aperte sono tutto ciò che conviene sapere di un cliente prima di mandargli
//! altra merce: insoluti, scadenze non pagate, fido, importi in banca, merce da fatturare.

use chrono::{Duration, NaiveDate};
use rusqlite::params;
use rust_decimal::Decimal;

use openfatt_core::model::Party;
use openfatt_core::money::fmt_eur;

use crate::{DueRow, PendingDdt, Result, Store};

/// Situazione del credito verso un cliente.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CreditStatus {
    /// Da incassare (al netto delle note di credito).
    pub exposure: Decimal,
    /// Parte già scaduta alla data.
    pub overdue: Decimal,
    pub limit: Option<Decimal>,
    pub blocked: bool,
}

impl CreditStatus {
    /// Quanto resta del fido (negativo se superato).
    pub fn available(&self) -> Option<Decimal> {
        self.limit.map(|l| l - self.exposure)
    }
}

impl Store {
    /// Esposizione del cliente alla data, escluso il documento `exclude`.
    pub fn credit_status(&self, p: &Party, today: NaiveDate, exclude: Option<i64>) -> Result<CreditStatus> {
        let mut st = CreditStatus { limit: p.credit_limit, blocked: p.blocked, ..Default::default() };
        if p.id == 0 {
            return Ok(st);
        }
        for r in self.customer_dues(p, exclude)? {
            st.exposure += r.signed_residual();
            if !r.is_credit() && r.date < today {
                st.overdue += r.residual_eur();
            }
        }
        Ok(st)
    }

    /// Scadenze aperte del cliente (fatture e note di credito), escluso il documento `exclude`.
    fn customer_dues(&self, p: &Party, exclude: Option<i64>) -> Result<Vec<DueRow>> {
        let mut out = Vec::new();
        for receivable in [true, false] {
            out.extend(self.open_dues_of_party(Some(p.id), &p.display_name(), receivable)?.into_iter().filter(|r| r.customer_side() && Some(r.document_id) != exclude));
        }
        Ok(out)
    }

    /// Posizioni aperte del cliente alla data, escluso il documento `exclude`.
    pub fn open_positions(&self, p: &Party, today: NaiveDate, exclude: Option<i64>) -> Result<OpenPositions> {
        let mut pos = OpenPositions { blocked: p.blocked, block_reason: p.block_reason.trim().to_string(), limit: p.credit_limit, ..Default::default() };
        if p.id == 0 {
            return Ok(pos);
        }
        // ricevute e addebiti tornati insoluti e non ancora pagati
        let mut st = self.conn().prepare(
            "SELECT DISTINCT bi.due_id FROM bank_batch_items bi JOIN bank_batches b ON b.id = bi.batch_id
             JOIN due_dates s ON s.id = bi.due_id JOIN documents d ON d.id = s.document_id
             WHERE bi.status = 'INSOLUTO' AND b.status <> 'ANNULLATA' AND d.party_id = ?1",
        )?;
        let returned = st.query_map(params![p.id], |r| r.get::<_, i64>(0))?.collect::<std::result::Result<Vec<_>, _>>()?;
        for due in self.customer_dues(p, exclude)? {
            pos.exposure += due.signed_residual();
            if due.is_credit() {
                pos.credits += due.residual_eur();
                continue;
            }
            let days = (today - due.date).num_days();
            let state = if returned.contains(&due.id) {
                DueState::Returned
            } else if days <= 0 {
                DueState::Upcoming
            } else if due.batch_id.is_some() {
                DueState::InBank
            } else {
                DueState::Overdue
            };
            pos.dues.push(OpenDue { due, state, days: days.max(0) });
        }
        pos.dues.sort_by(|a, b| a.state.cmp(&b.state).then(a.due.date.cmp(&b.due.date)).then(a.due.id.cmp(&b.due.id)));
        // merce già consegnata e non ancora fatturata (conto visione, resi e simili esclusi)
        pos.to_invoice = self.pending_delivery_notes(Some(today - Duration::days(DDT_DAYS)), today, Some(p.id))?.into_iter().filter(|d| d.suggested && Some(d.id) != exclude).collect();
        Ok(pos)
    }

    /// Avviso per un nuovo documento di vendita di `amount` al cliente: bloccato o fido
    /// superato. None se non c'è nulla da segnalare.
    pub fn credit_warning(&self, p: &Party, amount: Decimal, exclude: Option<i64>) -> Result<Option<String>> {
        if !p.blocked && p.credit_limit.is_none() {
            return Ok(None);
        }
        let today = chrono::Local::now().date_naive();
        let st = self.credit_status(p, today, exclude)?;
        Ok(credit_text(p, &st, amount))
    }
}

/// I DDT più vecchi di così non contano come merce da fatturare: di solito arrivano da un
/// programma precedente, che non collegava la fattura al DDT.
const DDT_DAYS: i64 = 365;

/// Situazione di una scadenza aperta, dalla più grave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DueState {
    /// Ri.Ba. o addebito SDD tornato insoluto.
    Returned,
    /// Scaduta e non pagata.
    Overdue,
    /// Scaduta ma presentata in banca, senza ancora un esito registrato.
    InBank,
    /// Non ancora scaduta.
    Upcoming,
}

impl DueState {
    pub fn label(self) -> &'static str {
        match self {
            DueState::Returned => "insoluto",
            DueState::Overdue => "scaduta",
            DueState::InBank => "in banca",
            DueState::Upcoming => "da scadere",
        }
    }
}

#[derive(Debug, Clone)]
pub struct OpenDue {
    pub due: DueRow,
    pub state: DueState,
    /// Giorni di ritardo (0 se non è scaduta).
    pub days: i64,
}

/// Posizioni aperte di un cliente (vedi `Store::open_positions`).
#[derive(Debug, Clone, Default)]
pub struct OpenPositions {
    pub blocked: bool,
    pub block_reason: String,
    pub limit: Option<Decimal>,
    /// Da incassare, al netto delle note di credito.
    pub exposure: Decimal,
    /// Note di credito non ancora compensate.
    pub credits: Decimal,
    /// Scadenze da incassare, dalla più grave e poi dalla più vecchia.
    pub dues: Vec<OpenDue>,
    /// DDT consegnati e non ancora fatturati.
    pub to_invoice: Vec<PendingDdt>,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {}", one)
    } else {
        format!("{} {}", n, many)
    }
}

impl OpenPositions {
    /// Numero, importo e ritardo massimo delle scadenze in questa situazione.
    pub fn total(&self, state: DueState) -> (usize, Decimal, i64) {
        self.dues.iter().filter(|d| d.state == state).fold((0, Decimal::ZERO, 0), |(n, t, g), d| (n + 1, t + d.due.residual_eur(), g.max(d.days)))
    }

    /// Quanto il cliente avrebbe già dovuto pagare: insoluti e scadenze passate, al netto
    /// delle note di credito ancora da compensare.
    pub fn arrears(&self) -> Decimal {
        (self.total(DueState::Returned).1 + self.total(DueState::Overdue).1 - self.credits).max(Decimal::ZERO)
    }

    /// Di quanto è superato il fido.
    pub fn over_limit(&self) -> Option<Decimal> {
        self.limit.map(|l| self.exposure - l).filter(|x| *x > Decimal::ZERO)
    }

    /// Da sapere prima di mandare altra merce.
    pub fn urgent(&self) -> bool {
        self.blocked || self.arrears() > Decimal::ZERO || self.over_limit().is_some()
    }

    pub fn is_empty(&self) -> bool {
        !self.blocked && self.dues.is_empty() && self.to_invoice.is_empty() && self.credits.is_zero() && self.over_limit().is_none()
    }

    /// Cosa non va (vuoto se non c'è nulla di urgente), una frase per voce.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.blocked {
            out.push(if self.block_reason.is_empty() { "Cliente bloccato".to_string() } else { format!("Cliente bloccato: {}", self.block_reason) });
        }
        if self.arrears() > Decimal::ZERO {
            let (n, t, _) = self.total(DueState::Returned);
            if n > 0 {
                out.push(format!("{} per € {}", plural(n, "insoluto", "insoluti"), fmt_eur(t)));
            }
            let (n, t, days) = self.total(DueState::Overdue);
            if n > 0 {
                out.push(format!("{} per € {}, {} {}", plural(n, "scadenza non pagata", "scadenze non pagate"), fmt_eur(t), if n == 1 { "in ritardo di" } else { "la più vecchia in ritardo di" }, plural(days as usize, "giorno", "giorni")));
            }
        }
        if let (Some(over), Some(limit)) = (self.over_limit(), self.limit) {
            out.push(format!("Fido di € {} superato di € {}", fmt_eur(limit), fmt_eur(over)));
        }
        out
    }

    /// Il resto delle posizioni aperte, senza urgenza.
    pub fn notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        let (n, t, _) = self.total(DueState::Upcoming);
        if n > 0 {
            out.push(format!("€ {} da incassare, non ancora scaduti", fmt_eur(t)));
        }
        let (n, t, _) = self.total(DueState::InBank);
        if n > 0 {
            out.push(format!("€ {} presentati in banca, esito da registrare", fmt_eur(t)));
        }
        if !self.to_invoice.is_empty() {
            let t: Decimal = self.to_invoice.iter().map(|d| d.amount).sum();
            out.push(format!("{} da fatturare (€ {} + IVA)", plural(self.to_invoice.len(), "DDT", "DDT"), fmt_eur(t)));
        }
        if self.credits > Decimal::ZERO {
            out.push(format!("€ {} di note di credito da compensare", fmt_eur(self.credits)));
            // scadenze passate coperte dalle note di credito: non sono un problema, ma vanno dette
            let late = self.total(DueState::Returned).1 + self.total(DueState::Overdue).1;
            if late > Decimal::ZERO && self.arrears().is_zero() {
                out.push(format!("€ {} scaduti, coperti dalle note di credito", fmt_eur(late)));
            }
        }
        out
    }
}

/// Testo dell'avviso (vedi `Store::credit_warning`).
pub fn credit_text(p: &Party, st: &CreditStatus, amount: Decimal) -> Option<String> {
    if st.blocked {
        let why = if p.block_reason.trim().is_empty() { String::new() } else { format!(": {}", p.block_reason.trim()) };
        return Some(format!("{} è bloccato{} (da incassare € {}, scaduto € {})", p.display_name(), why, fmt_eur(st.exposure), fmt_eur(st.overdue)));
    }
    let limit = st.limit?;
    let after = st.exposure + amount;
    if after > limit {
        return Some(format!(
            "Fido di {} superato: da incassare € {}{} su un fido di € {}{}",
            p.display_name(),
            fmt_eur(st.exposure),
            if amount.is_zero() { String::new() } else { format!(" + € {} di questo documento", fmt_eur(amount)) },
            fmt_eur(limit),
            if st.overdue.is_zero() { String::new() } else { format!(", di cui € {} scaduti", fmt_eur(st.overdue)) }
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_core::dec;
    use openfatt_core::model::*;

    #[test]
    fn fido_al_netto_delle_note_di_credito_e_blocco() {
        let s = Store::open_in_memory().unwrap();
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let mut c = s.save_party(&Party { name: "Cliente Rischioso".into(), vat_number: "12345678903".into(), credit_limit: Some(dec!(1000)), ..Default::default() }).unwrap();
        let mk = |kind: DocKind, amount: Decimal, date: NaiveDate| {
            let mut doc = Document::new(kind);
            doc.date = date;
            doc.party_id = Some(c.id);
            doc.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: amount, vat: v.clone(), ..Default::default() });
            s.issue_document(s.save_document(&doc).unwrap().id).unwrap()
        };
        let today = chrono::Local::now().date_naive();
        assert_eq!(s.credit_warning(&c, dec!(500), None).unwrap(), None);
        // 610 + 488 = 1.098 da incassare: oltre il fido di 1.000
        let a = mk(DocKind::Invoice, dec!(500), today - chrono::Duration::days(90));
        mk(DocKind::Invoice, dec!(400), today);
        let st = s.credit_status(&c, today, None).unwrap();
        assert_eq!(st.exposure, dec!(1098.00));
        assert!(st.overdue >= dec!(610.00));
        assert!(s.credit_warning(&c, Decimal::ZERO, None).unwrap().unwrap().contains("superato"));
        // escludendo la prima fattura (in modifica) si rientra
        assert_eq!(s.credit_warning(&c, Decimal::ZERO, Some(a.id)).unwrap(), None);
        // la nota di credito riduce l'esposizione
        mk(DocKind::CreditNote, dec!(100), today);
        assert_eq!(s.credit_status(&c, today, None).unwrap().exposure, dec!(976.00));
        assert_eq!(s.credit_warning(&c, Decimal::ZERO, None).unwrap(), None);
        assert!(s.credit_warning(&c, dec!(50), None).unwrap().unwrap().contains("50,00"));
        // cliente bloccato: avviso anche senza fido
        c.credit_limit = None;
        c.blocked = true;
        c.block_reason = "insoluto RiBa di marzo".into();
        let w = s.credit_warning(&c, Decimal::ZERO, None).unwrap().unwrap();
        assert!(w.contains("bloccato: insoluto RiBa di marzo"), "{}", w);
    }

    #[test]
    fn posizioni_aperte_del_cliente() {
        let s = Store::open_in_memory().unwrap();
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let c = s.save_party(&Party { name: "Cliente Normale".into(), vat_number: "12345678903".into(), ..Default::default() }).unwrap();
        // Ri.Ba. a vista: la scadenza è la data della fattura
        let riba = s.save_payment_method(&PaymentMethod { name: "Ri.Ba. a vista".into(), mp_code: "MP12".into(), installments: vec![Installment { days: 0, percent: dec!(100), ..Default::default() }], active: true, ..Default::default() }).unwrap();
        let today = chrono::Local::now().date_naive();
        let mk = |kind: DocKind, amount: Decimal, days_ago: i64| {
            let mut doc = Document::new(kind);
            doc.date = today - Duration::days(days_ago);
            doc.party_id = Some(c.id);
            doc.payment_id = Some(riba);
            doc.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: amount, vat: v.clone(), ..Default::default() });
            s.issue_document(s.save_document(&doc).unwrap().id).unwrap()
        };
        let pos = |exclude: Option<i64>| s.open_positions(&c, today, exclude).unwrap();

        // niente da segnalare: né al cliente senza movimenti né a uno non ancora registrato
        assert!(pos(None).is_empty() && !pos(None).urgent());
        assert!(s.open_positions(&Party::default(), today, None).unwrap().is_empty());

        // una fattura non pagata da 40 giorni: il controllo del solo fido non la segnalava
        let old = mk(DocKind::Invoice, dec!(200), 40);
        assert_eq!(s.credit_warning(&c, Decimal::ZERO, None).unwrap(), None);
        let p = pos(None);
        assert!(p.urgent());
        assert_eq!(p.arrears(), dec!(244.00));
        assert_eq!(p.dues[0].due.document_id, old.id);
        assert!(p.problems()[0].contains("1 scadenza non pagata per € 244,00, in ritardo di 40 giorni"), "{:?}", p.problems());

        // il documento su cui si lavora non conta; la fattura di oggi è aperta ma non urgente
        let recent = mk(DocKind::Invoice, dec!(100), 0);
        let p = pos(Some(old.id));
        assert!(!p.urgent() && !p.is_empty());
        assert_eq!(p.problems(), Vec::<String>::new());
        assert!(p.notes()[0].contains("122,00"), "{:?}", p.notes());

        // presentata in banca: in attesa di esito, non è un arretrato
        let due = s.dues_of_document(old.id).unwrap()[0].id;
        let b = s.create_batch(crate::BankKind::Riba, 2026, 1, today, "riba.txt", "x", &[(due, dec!(244), "1".into())]).unwrap();
        let p = pos(None);
        assert!(!p.urgent());
        assert_eq!(p.total(DueState::InBank).0, 1);
        // tornata insoluta
        let item = s.batch(b.id).unwrap().1[0].id;
        s.mark_batch_item_unpaid(item, "").unwrap();
        let p = pos(None);
        assert!(p.urgent());
        assert!(p.problems()[0].contains("1 insoluto per € 244,00"), "{:?}", p.problems());
        // ripresentata resta un insoluto finché non è pagata
        s.create_batch(crate::BankKind::Riba, 2026, 2, today, "riba2.txt", "x", &[(due, dec!(244), "1".into())]).unwrap();
        assert_eq!(pos(None).total(DueState::Returned).0, 1);

        // una nota di credito che copre l'arretrato toglie l'urgenza ma resta scritta
        let credit = mk(DocKind::CreditNote, dec!(200), 0);
        let p = pos(None);
        assert!(!p.urgent(), "{:?}", p.problems());
        assert!(p.notes().iter().any(|n| n.contains("coperti dalle note di credito")), "{:?}", p.notes());
        s.cancel_document(credit.id).unwrap();

        // pagata: non c'è più
        s.pay_due(due, today, dec!(244), "Cassa", false).unwrap();
        assert!(!pos(None).urgent());

        // merce consegnata e non fatturata; il conto visione non conta
        mk(DocKind::DeliveryNote, dec!(50), 5);
        let mut ddt = Document::new(DocKind::DeliveryNote);
        ddt.party_id = Some(c.id);
        ddt.date = today;
        ddt.transport.as_mut().unwrap().reason = "Conto visione".into();
        ddt.lines.push(DocLine { description: "Campione".into(), qty: dec!(1), unit_price: dec!(10), vat: v.clone(), ..Default::default() });
        s.issue_document(s.save_document(&ddt).unwrap().id).unwrap();
        let p = pos(Some(recent.id));
        assert_eq!(p.to_invoice.len(), 1);
        assert!(p.notes().iter().any(|n| n.contains("1 DDT da fatturare (€ 50,00 + IVA)")), "{:?}", p.notes());

        // bloccato: urgente anche senza importi
        let b = Party { blocked: true, block_reason: "in concordato".into(), ..c.clone() };
        let p = s.open_positions(&b, today, None).unwrap();
        assert!(p.urgent());
        assert_eq!(p.problems()[0], "Cliente bloccato: in concordato");
    }
}
