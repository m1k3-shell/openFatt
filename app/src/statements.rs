//! Estratto conto di clienti e fornitori: stampa con QR del bonifico, Excel e interessi di
//! mora. I movimenti e i saldi li calcola l'archivio (`Store::statement`).

use std::path::Path;

use chrono::NaiveDate;
use openfatt_core::late::{half_of, halves_between, LateInterest, LateRates, MARGIN};
use openfatt_core::model::Party;
use openfatt_core::money::{fmt_eur, fmt_it_trim};
use openfatt_interop::table::{export_table, XColumn, XValue};
use openfatt_pdf::statement::{render_statement, OpenLine, StatementDoc, StatementLine};
use openfatt_store::{Statement, Store};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;

use crate::printing;

/// Cosa mettere nell'estratto conto.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// Lato cliente (vendite) o fornitore (acquisti).
    pub customer: bool,
    /// Senza inizio si parte dal primo movimento.
    pub from: Option<NaiveDate>,
    pub to: NaiveDate,
    /// Aggiunge gli interessi di mora sulle scadenze passate.
    pub interest: bool,
    /// Codice QR per pagare con bonifico.
    pub qr: bool,
}

/// Estratto conto pronto da mostrare, stampare o inviare.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub statement: Statement,
    /// Interessi di mora di ogni scadenza aperta, nello stesso ordine.
    pub interest: Vec<LateInterest>,
}

impl Prepared {
    pub fn interest_total(&self) -> Decimal {
        self.interest.iter().map(|i| i.amount).sum()
    }

    /// Saldo compresi gli interessi.
    pub fn total(&self) -> Decimal {
        self.statement.closing + self.interest_total()
    }

    /// Quanto va pagato adesso: lo scaduto, al netto delle note di credito aperte, più gli
    /// interessi; se niente è scaduto, tutto il saldo.
    pub fn to_pay_now(&self) -> Decimal {
        let overdue = self.statement.overdue().min(self.statement.closing);
        if overdue > Decimal::ZERO { overdue + self.interest_total() } else { self.total() }
    }
}

/// Gli interessi del D.Lgs. 231/2002 spettano fra imprese, professionisti e Pubblica
/// Amministrazione: non a chi compra come consumatore.
pub fn interest_allowed(p: &Party) -> bool {
    p.is_pa || !p.vat_number.trim().is_empty()
}

pub fn late_rates(store: &Store) -> LateRates {
    store.get_setting("late_rates").unwrap_or_default()
}

pub fn prepare(store: &Store, party: &Party, o: &Options) -> Result<Prepared, String> {
    let statement = store.statement(party.id, o.customer, o.from, o.to).map_err(|e| e.to_string())?;
    let interest = if o.interest && o.customer && interest_allowed(party) {
        let rates = late_rates(store);
        statement.open.iter().map(|x| rates.interest(x.residual, x.due.date, o.to)).collect()
    } else {
        vec![LateInterest::default(); statement.open.len()]
    };
    Ok(Prepared { statement, interest })
}

fn date(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}

/// "dal 01/01/2026 al 31/12/2026" o "al 31/12/2026".
pub fn period(o: &Options) -> String {
    match o.from {
        Some(f) => format!("dal {} al {}", date(f), date(o.to)),
        None => format!("al {}", date(o.to)),
    }
}

/// Semestri toccati dai ritardi con interessi, dal più vecchio.
fn late_halves(p: &Prepared) -> Vec<(i32, u32)> {
    let first = p.statement.open.iter().zip(&p.interest).filter(|(_, i)| i.days > 0).map(|(o, _)| o.due.date).min();
    first.map(|f| halves_between(f, p.statement.to)).unwrap_or_default()
}

/// Semestri di cui mostrare il tasso: quello di chiusura e tutti quelli toccati che il programma
/// non conosce. Il secondo valore dice se ci sono ritardi di prima del 2013, quando la legge
/// aggiungeva sette punti e non otto: per quelli il conto è solo indicativo.
pub fn halves_to_check(rates: &LateRates, p: &Prepared) -> (Vec<(i32, u32)>, bool) {
    let touched = late_halves(p);
    let old = touched.first().is_some_and(|h| h.0 < 2013);
    let mut list: Vec<(i32, u32)> = touched.into_iter().filter(|h| h.0 >= 2013 && !rates.reference_of(*h).1).collect();
    let last = half_of(p.statement.to);
    if !list.contains(&last) {
        list.push(last);
    }
    (list, old)
}

/// Come sono calcolati gli interessi, con i tassi dei semestri toccati.
fn interest_note(store: &Store, p: &Prepared) -> Option<String> {
    let rates = late_rates(store);
    let list: Vec<String> = late_halves(p)
        .into_iter()
        .map(|half| {
            let (rate, known) = rates.rate_of(half);
            format!("{}% nel {}° semestre {}{}", fmt_it_trim(rate, 2, 2), half.1, half.0, if known { "" } else { " (stimato)" })
        })
        .collect();
    if list.is_empty() {
        return None;
    }
    // con ritardi di anni l'elenco dei tassi non finirebbe più
    let shown = if list.len() > 4 { format!("gli ultimi {}", list[list.len() - 4..].join(", ")) } else { list.join(", ") };
    Some(format!("Interessi di mora ai sensi del D.Lgs. 231/2002: tasso di riferimento della Banca Centrale Europea più {} punti, dal giorno successivo alla scadenza, sull'importo ancora da saldare ({}).", MARGIN, shown))
}

pub fn document(store: &Store, party: &Party, o: &Options, p: &Prepared) -> StatementDoc {
    let company = store.company().unwrap_or_default();
    let st = &p.statement;
    let money = |d: Decimal| if d.is_zero() { String::new() } else { fmt_eur(d) };

    let mut lines = Vec::new();
    if o.from.is_some() || !st.opening.is_zero() {
        lines.push(StatementLine { date: o.from.map(date).unwrap_or_default(), text: "Saldo iniziale".into(), balance: fmt_eur(st.opening), strong: true, ..Default::default() });
    }
    lines.extend(st.rows.iter().map(|r| StatementLine { date: date(r.date), text: r.text.clone(), charge: money(r.charge), credit: money(r.credit), balance: fmt_eur(r.balance), strong: false }));
    lines.push(StatementLine { date: date(o.to), text: "Totali e saldo finale".into(), charge: money(st.charges()), credit: money(st.credits()), balance: fmt_eur(st.closing), strong: true });

    let open = st.open.iter().zip(&p.interest).map(|(x, i)| OpenLine {
        due: date(x.due.date),
        text: x.due.doc_label.clone(),
        late: if x.days > 0 && x.residual > Decimal::ZERO { format!("{} gg", x.days) } else { String::new() },
        amount: fmt_eur(x.residual),
        interest: money(i.amount),
    });

    let overdue = st.overdue();
    let credits: Decimal = st.open.iter().map(|x| x.residual.min(Decimal::ZERO)).sum();
    let interest = p.interest_total();
    let coming = st.closing - overdue - credits;
    let mut totals = Vec::new();
    for (label, v) in [("Scaduto", overdue), ("Non ancora scaduto", coming), ("Note di credito", credits), ("Interessi di mora", interest)] {
        if !v.is_zero() {
            totals.push((label.to_string(), fmt_eur(v), false));
        }
    }
    let total = p.total();
    let label = match (o.customer, total < Decimal::ZERO) {
        (true, false) => "Totale da saldare",
        (true, true) => "Saldo a Vostro credito",
        (false, false) => "Totale da pagare",
        (false, true) => "Saldo a nostro credito",
    };
    totals.push((label.to_string(), format!("EUR {}", fmt_eur(total.abs())), true));

    let mut info = Vec::new();
    if !party.code.trim().is_empty() {
        info.push((if o.customer { "Codice cliente" } else { "Codice fornitore" }.to_string(), party.code.trim().to_string()));
    }
    if o.customer && !company.iban.trim().is_empty() {
        info.push(("IBAN".to_string(), format!("{} {}", company.iban.trim(), company.bank_name.trim()).trim().to_string()));
    }

    let pay = p.to_pay_now();
    // il bonifico SEPA è in euro: niente codice se resta da saldare una fattura in un'altra valuta
    let foreign = st.open.iter().any(|x| x.due.foreign.is_some());
    let pay_qr = if o.qr && o.customer && pay > Decimal::ZERO && !foreign {
        let who = if party.code.trim().is_empty() { String::new() } else { format!(" cliente {}", party.code.trim()) };
        let what = if overdue > Decimal::ZERO { "Scaduto" } else { "Importo" };
        printing::transfer_qr(&company, pay, &format!("Estratto conto {}{}", period(o), who), format!("{}: € {}", what, fmt_eur(pay)))
    } else {
        None
    };

    let mut notes = Vec::new();
    if st.foreign {
        notes.push("Gli importi dei documenti in valuta estera sono convertiti in euro al cambio indicato nel documento.".into());
    }
    notes.extend(interest_note(store, p));
    if o.customer {
        notes.push("Se il pagamento è già stato disposto, La preghiamo di non tenere conto di questo estratto conto. Restiamo a disposizione per verificare eventuali differenze con la Sua contabilità.".to_string());
    }

    let s = printing::settings(store);
    StatementDoc {
        title: "Estratto conto".into(),
        period: period(o),
        issuer: openfatt_pdf::company_lines(&company),
        recipient_title: if o.customer { "SPETT.LE".into() } else { "FORNITORE".into() },
        recipient: openfatt_pdf::party_lines(party),
        info,
        intro: Vec::new(),
        lines,
        open_title: if o.customer { "Scadenze ancora aperte".into() } else { "Scadenze da pagare".into() },
        open: open.collect(),
        show_interest: !interest.is_zero(),
        totals,
        pay_qr,
        notes,
        footer: company.invoice_footer.clone(),
        style: printing::style(store, &s),
    }
}

pub fn pdf(store: &Store, party: &Party, o: &Options) -> Result<Vec<u8>, String> {
    let p = prepare(store, party, o)?;
    Ok(render_statement(&document(store, party, o, &p)))
}

/// "Estratto conto Bianchi S.r.l. al 31-12-2026.pdf"
pub fn file_name(party: &Party, o: &Options, ext: &str) -> String {
    let name: String = party.display_name().chars().map(|c| if c.is_alphanumeric() || " .,&-'".contains(c) { c } else { '-' }).collect();
    format!("Estratto conto {} al {}.{}", name.trim(), o.to.format("%d-%m-%Y"), ext)
}

pub fn xlsx(path: &Path, party: &Party, o: &Options, p: &Prepared) -> Result<(), String> {
    let f = |d: Decimal| d.to_f64().unwrap_or(0.0);
    let money = |d: Decimal| if d.is_zero() { XValue::Empty } else { XValue::Money(f(d)) };
    let cols = [("Data", 11.0, false), ("Movimento", 60.0, false), ("Dare", 14.0, true), ("Avere", 14.0, true), ("Saldo", 14.0, false)].map(|(title, width, total)| XColumn { title: title.into(), width, total });
    let mut rows = Vec::new();
    if o.from.is_some() || !p.statement.opening.is_zero() {
        rows.push(vec![o.from.map(XValue::Date).unwrap_or(XValue::Empty), XValue::Text("Saldo iniziale".into()), XValue::Empty, XValue::Empty, XValue::Money(f(p.statement.opening))]);
    }
    rows.extend(p.statement.rows.iter().map(|r| vec![XValue::Date(r.date), XValue::Text(r.text.clone()), money(r.charge), money(r.credit), XValue::Money(f(r.balance))]));
    export_table(path, "Estratto conto", &format!("Estratto conto {} {}", party.display_name(), period(o)), &cols, &rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_store::PartyFilter;

    fn today() -> NaiveDate {
        chrono::Local::now().date_naive()
    }

    /// Clienti dell'archivio dimostrativo con qualcosa di scaduto.
    fn late_customers(s: &Store) -> Vec<Party> {
        s.parties(&PartyFilter::default()).unwrap().into_iter().filter(|p| p.role.is_customer() && s.statement(p.id, true, None, today()).unwrap().overdue() > Decimal::ZERO).collect()
    }

    /// Una fattura in valuta aperta: importi in euro, detti come convertiti, e niente QR (il
    /// bonifico SEPA è in euro). Un ritardo che tocca semestri sconosciuti li chiede tutti.
    #[test]
    fn valuta_estera_e_semestri_sconosciuti() {
        use openfatt_core::dec;
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let party = s.parties(&PartyFilter { search: "Rossi".into(), ..Default::default() }).unwrap().remove(0);
        let o = Options { customer: true, from: None, to: day(2029, 3, 31), interest: true, qr: true };
        let first = prepare(&s, &party, &o).unwrap();
        assert!(document(&s, &party, &o, &first).pay_qr.is_some() && !first.statement.foreign);
        let (halves, old) = halves_to_check(&late_rates(&s), &first);
        assert_eq!((halves, old), (vec![(2027, 2), (2028, 1), (2028, 2), (2029, 1)], false));
        let note = interest_note(&s, &first).unwrap();
        assert!(note.contains("1° semestre 2029 (stimato)") && !note.contains("2026 (stimato)"), "{}", note);

        let mut doc = s.documents(&openfatt_store::DocFilter { kinds: vec![openfatt_core::model::DocKind::Invoice], party_id: Some(party.id), ..Default::default() }).unwrap().iter().find_map(|x| s.document(x.id).ok()).unwrap();
        (doc.id, doc.number, doc.status, doc.date) = (0, None, openfatt_core::model::DocStatus::Draft, today());
        (doc.currency, doc.exchange_rate) = ("USD".into(), dec!(1.25));
        doc.due_dates.clear();
        doc.lines.iter_mut().for_each(|l| l.id = 0);
        let doc = s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
        let x = prepare(&s, &party, &o).unwrap();
        let d = document(&s, &party, &o, &x);
        assert!(x.statement.foreign && d.pay_qr.is_none() && d.notes.iter().any(|n| n.contains("valuta estera")));
        let total: Decimal = doc.due_dates.iter().map(|x| x.amount).sum();
        let added = x.statement.closing - first.statement.closing;
        assert!((added - total / dec!(1.25)).abs() <= dec!(0.02) && x.statement.closing == s.credit_status(&party, today(), None).unwrap().exposure, "{} {}", added, total);
        assert!(d.open.iter().any(|l| l.text.contains("(USD ")), "{:?}", d.open);
    }

    #[test]
    fn estratto_conto_del_cliente_in_ritardo() {
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let mut c = s.company().unwrap();
        c.iban = "IT60X0542811101000000123456".into();
        s.set_company(&c).unwrap();
        let late = late_customers(&s);
        assert!(!late.is_empty());
        for p in &late {
            let o = Options { customer: true, from: None, to: today(), interest: true, qr: true };
            let x = prepare(&s, p, &o).unwrap();
            let status = s.credit_status(p, today(), None).unwrap();
            assert_eq!(x.statement.closing, status.exposure, "{}", p.display_name());
            assert_eq!(x.interest.len(), x.statement.open.len());
            assert_eq!(x.interest_total() > Decimal::ZERO, interest_allowed(p), "{}", p.display_name());
            assert_eq!(x.to_pay_now(), x.statement.overdue().min(x.statement.closing) + x.interest_total());
            let d = document(&s, p, &o, &x);
            assert_eq!(d.show_interest, interest_allowed(p));
            assert_eq!(d.lines.last().unwrap().balance, fmt_eur(status.exposure));
            // il codice chiede esattamente lo scaduto con gli interessi
            let qr = d.pay_qr.clone().expect("QR del bonifico");
            assert!(qr.payload.contains(&format!("\nEUR{:.2}\n", x.to_pay_now())), "{}", qr.payload);
            assert!(d.notes.iter().any(|n| n.contains("231/2002")) == interest_allowed(p));
            // senza interessi e senza codice
            let plain = Options { interest: false, qr: false, ..o.clone() };
            let y = prepare(&s, p, &plain).unwrap();
            assert_eq!(y.interest_total(), Decimal::ZERO);
            assert!(document(&s, p, &plain, &y).pay_qr.is_none());
        }
        let o = Options { customer: true, from: NaiveDate::from_ymd_opt(2000, 1, 1), to: today(), interest: true, qr: true };
        let bytes = pdf(&s, &late[0], &o).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/pdf-samples");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("estratto-conto-demo.pdf"), bytes).unwrap();
        xlsx(&out.join("estratto-conto-demo.xlsx"), &late[0], &o, &prepare(&s, &late[0], &o).unwrap()).unwrap();
    }

    #[test]
    fn estratto_conto_del_fornitore_senza_codice() {
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        for p in s.parties(&PartyFilter::default()).unwrap().iter().filter(|p| p.role.is_supplier()) {
            let o = Options { customer: false, from: None, to: today(), interest: true, qr: true };
            let x = prepare(&s, p, &o).unwrap();
            let d = document(&s, p, &o, &x);
            assert!(d.pay_qr.is_none() && !d.show_interest);
            assert_eq!(d.recipient_title, "FORNITORE");
            assert_eq!(d.totals.last().unwrap().0, if x.total() < Decimal::ZERO { "Saldo a nostro credito" } else { "Totale da pagare" });
        }
        let p = Party { name: "Rossi / Figli: \"Arredo\"".into(), ..Default::default() };
        let o = Options { customer: true, from: None, to: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(), interest: false, qr: false };
        assert_eq!(file_name(&p, &o, "pdf"), "Estratto conto Rossi - Figli- -Arredo- al 31-12-2026.pdf");
    }
}
