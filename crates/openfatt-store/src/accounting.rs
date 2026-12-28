//! Piano dei conti, giroconti, saldi iniziali, riconciliazione bancaria, versamenti F24 ed
//! esportazione per il commercialista.
//!
//! La prima nota di openFatt è per conti finanziari (cassa, banche, carte: le "risorse")
//! e per voci di entrata e di uscita (le categorie dei movimenti). Il piano dei conti dà a
//! ognuno un codice, un gruppo e il codice del conto nel programma dello studio
//! (transcodifica); allo stesso modo aliquote e nature IVA hanno il codice IVA dello studio.
//! I tracciati dei programmi per commercialisti sono proprietari: l'esportazione è un CSV
//! con i codici transcodificati, che lo studio importa con il proprio tracciato libero.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rusqlite::{params, OptionalExtension};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use openfatt_core::calendar::{payment_day, working_day};
use openfatt_core::model::CashEntry;
use openfatt_core::vat::{Period, Register};

use crate::{date_to_sql, dec_from_sql, dec_to_sql, Allocation, NewPayment, Result, Store, StoreError};

/// Voce dei movimenti dei giroconti (non è né entrata né uscita).
pub const TRANSFER: &str = "Giroconto";
/// Voce del saldo iniziale di un conto.
pub const OPENING: &str = "Saldo iniziale";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum AccountKind {
    /// Cassa, banca, carta, conto PayPal...
    #[default]
    Resource,
    Income,
    Expense,
    /// Giroconti, saldi iniziali, compensazioni: non sono costi né ricavi.
    Technical,
}

impl AccountKind {
    pub fn label(self) -> &'static str {
        match self {
            AccountKind::Resource => "Conto finanziario",
            AccountKind::Income => "Entrata",
            AccountKind::Expense => "Uscita",
            AccountKind::Technical => "Tecnico",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct LedgerAccount {
    pub code: String,
    /// Nome come compare in prima nota (conto o categoria del movimento).
    pub name: String,
    pub kind: AccountKind,
    pub group: String,
    /// Codice del conto nel programma dello studio.
    pub export_code: String,
    /// Conti bancari: IBAN, per riconoscere l'estratto conto.
    pub iban: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct ChartOfAccounts {
    pub accounts: Vec<LedgerAccount>,
    /// Transcodifica IVA: chiave "22", "10", "N2.2"... -> codice IVA dello studio.
    pub vat_codes: Vec<(String, String)>,
    /// Conto dello studio per incassi da clienti e pagamenti a fornitori (movimenti delle
    /// scadenze, senza voce).
    pub customers_code: String,
    pub suppliers_code: String,
    /// Indirizzo email dello studio, per mandargli le fatture e i registri del periodo.
    pub accountant_email: String,
}

fn acc(code: &str, name: &str, kind: AccountKind, group: &str) -> LedgerAccount {
    LedgerAccount { code: code.into(), name: name.into(), kind, group: group.into(), ..Default::default() }
}

impl ChartOfAccounts {
    /// Piano proposto alla prima apertura: si adatta e si completa con i codici dello studio.
    pub fn standard() -> Self {
        use AccountKind::*;
        ChartOfAccounts {
            accounts: vec![
                acc("C01", "Cassa", Resource, "Disponibilità liquide"),
                acc("B01", "Banca", Resource, "Disponibilità liquide"),
                acc("R01", "Vendite", Income, "Ricavi"),
                acc("R02", "Altri ricavi", Income, "Ricavi"),
                acc("R03", "Interessi attivi", Income, "Proventi finanziari"),
                acc("R04", "Buoni regalo", Income, "Ricavi"),
                acc("S01", "Acquisti di merci", Expense, "Costi per acquisti"),
                acc("S02", "Affitto", Expense, "Costi per godimento beni di terzi"),
                acc("S03", "Utenze", Expense, "Costi per servizi"),
                acc("S04", "Telefono e internet", Expense, "Costi per servizi"),
                acc("S05", "Carburante", Expense, "Costi per servizi"),
                acc("S06", "Consulenze", Expense, "Costi per servizi"),
                acc("S07", "Spese bancarie", Expense, "Oneri finanziari"),
                acc("S08", "Stipendi", Expense, "Costi del personale"),
                acc("S09", "Contributi", Expense, "Costi del personale"),
                acc("S10", "Imposte", Expense, "Oneri tributari"),
                acc("S11", "Assicurazioni", Expense, "Costi per servizi"),
                acc("T01", TRANSFER, Technical, "Movimenti tecnici"),
                acc("T02", OPENING, Technical, "Movimenti tecnici"),
                acc("T03", crate::COMPENSATION_ACCOUNT, Technical, "Movimenti tecnici"),
            ],
            vat_codes: Vec::new(),
            customers_code: String::new(),
            suppliers_code: String::new(),
            accountant_email: String::new(),
        }
    }

    pub fn find(&self, name: &str) -> Option<&LedgerAccount> {
        self.accounts.iter().find(|a| a.name.eq_ignore_ascii_case(name.trim()))
    }

    pub fn is_technical(&self, category: &str) -> bool {
        let c = category.trim();
        c.eq_ignore_ascii_case(TRANSFER) || c.eq_ignore_ascii_case(OPENING) || self.find(c).map(|a| a.kind == AccountKind::Technical).unwrap_or(false)
    }

    fn export_of(&self, name: &str) -> String {
        self.find(name).map(|a| if a.export_code.trim().is_empty() { a.code.clone() } else { a.export_code.clone() }).unwrap_or_default()
    }

    fn vat_export(&self, key: &str) -> String {
        self.vat_codes.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.clone()).unwrap_or_else(|| key.to_string())
    }
}

/// Totale per voce di entrata o di uscita.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CategoryTotal {
    pub category: String,
    pub group: String,
    pub income: Decimal,
    pub expense: Decimal,
}

/// Voce di un modello F24 (sezione Erario).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct F24Item {
    pub code: String,
    pub label: String,
    /// Rateazione / mese di riferimento (es. "0011" per novembre) e anno di riferimento.
    pub period: String,
    pub year: i32,
    pub amount: Decimal,
}

/// Versamento F24 registrato.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct F24Payment {
    pub id: i64,
    pub date: NaiveDate,
    pub account: String,
    pub total: Decimal,
    pub items: Vec<F24Item>,
}

/// Proposta di versamento con la sua scadenza.
#[derive(Debug, Clone, PartialEq)]
pub struct F24Proposal {
    pub due: NaiveDate,
    pub items: Vec<F24Item>,
}

/// Codice tributo delle ritenute d'acconto su lavoro autonomo e provvigioni. Il 1038 delle
/// provvigioni è soppresso dal 2017 (risoluzione 13/E del 17 marzo 2016): si versa tutto con
/// il 1040.
pub const WITHHOLDING_TAX_CODE: &str = "1040";

/// Giorno 16 del mese successivo, spostato al primo lavorativo (al 20 in agosto).
pub fn sixteenth_after(d: NaiveDate) -> NaiveDate {
    let (y, m) = if d.month() == 12 { (d.year() + 1, 1) } else { (d.year(), d.month() + 1) };
    payment_day(NaiveDate::from_ymd_opt(y, m, 16).unwrap_or(d))
}

/// Imposta di bollo delle fatture elettroniche di un trimestre (bollo virtuale).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StampQuarter {
    pub quarter: u32,
    /// Fatture con BolloVirtuale SI trasmesse allo SdI (scartate e da inviare escluse).
    pub count: usize,
    pub amount: Decimal,
}

/// Soglia sotto la quale il bollo del primo (e del secondo) trimestre si versa insieme a
/// quello dei trimestri successivi (art. 6 c. 2 DM 17/06/2014, importo del DL 73/2022 per
/// le fatture dal 2023).
pub const STAMP_DEFERRAL_LIMIT: Decimal = Decimal::from_parts(5000, 0, 0, false, 0);

/// Codice tributo F24 del bollo sulle fatture elettroniche per trimestre (ris. AdE 42/E/2019).
pub fn stamp_tax_code(quarter: u32) -> &'static str {
    match quarter {
        1 => "2521",
        2 => "2522",
        3 => "2523",
        _ => "2524",
    }
}

/// Versamenti del bollo dell'anno: (mese che chiude i trimestri da versare, scadenza,
/// trimestri). Scadenze: 31 maggio, 30 settembre, 30 novembre e ultimo giorno di febbraio
/// dell'anno dopo; il primo trimestre fino a 5.000 € va con il secondo, primo e secondo
/// insieme fino a 5.000 € vanno con il terzo. Sabati e festivi spostano al primo lavorativo.
pub fn stamp_schedule(year: i32, q: &[StampQuarter; 4]) -> Vec<(u32, NaiveDate, Vec<u32>)> {
    let d = |y: i32, m: u32, dd: u32| working_day(NaiveDate::from_ymd_opt(y, m, dd).unwrap());
    let a = |i: usize| q[i].amount;
    let mut out = Vec::new();
    let first_two = a(0) + a(1);
    if a(0) > STAMP_DEFERRAL_LIMIT {
        out.push((3, d(year, 5, 31), vec![1]));
    }
    let mut sep = Vec::new();
    if a(0) <= STAMP_DEFERRAL_LIMIT && first_two > STAMP_DEFERRAL_LIMIT {
        sep.push(1);
    }
    if first_two > STAMP_DEFERRAL_LIMIT {
        sep.push(2);
    }
    out.push((6, d(year, 9, 30), sep));
    let mut nov = Vec::new();
    if first_two <= STAMP_DEFERRAL_LIMIT {
        nov.extend([1, 2]);
    }
    nov.push(3);
    out.push((9, d(year, 11, 30), nov));
    let feb_end = NaiveDate::from_ymd_opt(year + 1, 3, 1).unwrap().pred_opt().unwrap();
    out.push((12, working_day(feb_end), vec![4]));
    // trimestri senza bollo: niente da versare
    out.into_iter().map(|(m, due, qs)| (m, due, qs.into_iter().filter(|n| q[*n as usize - 1].amount > Decimal::ZERO).collect::<Vec<_>>())).filter(|(_, _, qs)| !qs.is_empty()).collect()
}

fn xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{}>", tag))? + start;
    Some(xml[start..end].trim())
}

impl Store {
    /// Bollo virtuale delle fatture elettroniche emesse nei quattro trimestri dell'anno,
    /// dalla data del documento. È lo stesso calcolo che l'Agenzia mette a disposizione nel
    /// portale Fatture e Corrispettivi: prima di versare va confrontato con quello.
    pub fn stamp_duty_quarters(&self, year: i32) -> Result<[StampQuarter; 4]> {
        let mut q: [StampQuarter; 4] = std::array::from_fn(|i| StampQuarter { quarter: i as u32 + 1, ..Default::default() });
        // si leggono solo le fatture che nominano il bollo: con migliaia di fatture l'anno
        // aprirle tutte si sentirebbe
        let mut st = self.conn().prepare_cached(
            "SELECT doc_date, xml FROM einvoices WHERE direction = ?1 AND status NOT IN (?2, ?3) AND substr(doc_date, 1, 4) = ?4 AND instr(xml, CAST('BolloVirtuale' AS BLOB)) > 0",
        )?;
        let mut rows = st.query(params![crate::Direction::Out.code(), crate::EInvoiceStatus::ToSend.code(), crate::EInvoiceStatus::Rejected.code(), year.to_string()])?;
        while let Some(row) = rows.next()? {
            let (date, xml): (String, Vec<u8>) = (row.get(0)?, row.get(1)?);
            let xml = String::from_utf8_lossy(&xml);
            if xml_tag(&xml, "BolloVirtuale") != Some("SI") {
                continue;
            }
            let Some(month) = date.get(5..7).and_then(|m| m.parse::<u32>().ok()).filter(|m| (1..=12).contains(m)) else { continue };
            let amount = xml_tag(&xml, "ImportoBollo").and_then(|v| v.parse::<Decimal>().ok()).unwrap_or(Decimal::new(200, 2));
            let slot = &mut q[((month - 1) / 3) as usize];
            slot.count += 1;
            slot.amount += amount;
        }
        Ok(q)
    }

    pub fn chart_of_accounts(&self) -> Result<ChartOfAccounts> {
        let v: Option<ChartOfAccounts> = self.get_setting("chart_of_accounts")?;
        Ok(v.unwrap_or_else(ChartOfAccounts::standard))
    }

    pub fn set_chart_of_accounts(&self, c: &ChartOfAccounts) -> Result<()> {
        let mut codes = std::collections::HashSet::new();
        for a in &c.accounts {
            if a.name.trim().is_empty() {
                return Err(StoreError::Invalid("Ogni conto deve avere un nome".into()));
            }
            if !a.code.trim().is_empty() && !codes.insert(a.code.trim().to_uppercase()) {
                return Err(StoreError::Invalid(format!("Codice {} usato due volte nel piano dei conti", a.code.trim())));
            }
        }
        self.set_setting("chart_of_accounts", &Some(c.clone()))
    }

    fn add_linked_entry(&self, e: &CashEntry, link: &str) -> Result<i64> {
        let id = self.add_cash_entry(e)?;
        self.conn().execute("UPDATE cash_entries SET link = ?1 WHERE id = ?2", params![link, id])?;
        Ok(id)
    }

    /// Giroconto fra due conti finanziari (prelievo, versamento in banca, ricarica della
    /// carta): due movimenti collegati che si annullano, fuori da entrate e uscite.
    pub fn transfer(&self, from: &str, to: &str, date: NaiveDate, amount: Decimal, description: &str) -> Result<()> {
        let _g = self.need(crate::Area::Accounting)?;
        if from.trim().is_empty() || to.trim().is_empty() || from.trim().eq_ignore_ascii_case(to.trim()) {
            return Err(StoreError::Invalid("Indicare due conti diversi".into()));
        }
        if amount <= Decimal::ZERO {
            return Err(StoreError::Invalid("L'importo del giroconto deve essere positivo".into()));
        }
        let tx = self.begin()?;
        let link = format!("giro:{}:{}", date_to_sql(date), chrono::Local::now().timestamp_nanos_opt().unwrap_or(0));
        let text = if description.trim().is_empty() { format!("Giroconto da {} a {}", from.trim(), to.trim()) } else { description.trim().to_string() };
        self.add_linked_entry(&CashEntry { date, description: text.clone(), account: from.trim().into(), amount: -amount, category: TRANSFER.into(), ..Default::default() }, &link)?;
        self.add_linked_entry(&CashEntry { date, description: text, account: to.trim().into(), amount, category: TRANSFER.into(), ..Default::default() }, &link)?;
        tx.commit()?;
        Ok(())
    }

    /// Elimina un movimento libero; per un giroconto anche il movimento gemello.
    pub fn delete_cash_entry_linked(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::Accounting)?;
        let link: Option<String> = self.conn().query_row("SELECT link FROM cash_entries WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
        let tx = self.begin()?;
        match link.filter(|l| l.starts_with("giro:")) {
            Some(l) => {
                let ids: Vec<i64> = self.conn().prepare("SELECT id FROM cash_entries WHERE link = ?1")?.query_map([&l], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
                for i in ids {
                    self.delete_cash_entry(i)?;
                }
            }
            None => self.delete_cash_entry(id)?,
        }
        tx.commit()?;
        Ok(())
    }

    /// Saldo iniziale di un conto alla data (sostituisce quello già inserito).
    pub fn set_opening_balance(&self, account: &str, date: NaiveDate, amount: Decimal) -> Result<()> {
        let _g = self.need(crate::Area::Accounting)?;
        if account.trim().is_empty() {
            return Err(StoreError::Invalid("Indicare il conto".into()));
        }
        let tx = self.begin()?;
        self.conn().execute("DELETE FROM cash_entries WHERE account = ?1 AND category = ?2 AND document_id IS NULL AND payment_id IS NULL", params![account.trim(), OPENING])?;
        if !amount.is_zero() {
            self.add_cash_entry(&CashEntry { date, description: format!("Saldo iniziale al {}", date.format("%d/%m/%Y")), account: account.trim().into(), amount, category: OPENING.into(), ..Default::default() })?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Saldo di un conto a fine giornata `at`.
    pub fn balance_at(&self, account: &str, at: NaiveDate) -> Result<Decimal> {
        Ok(self.cash_entries(None, Some(at), Some(account))?.iter().map(|e| e.amount).sum())
    }

    /// Entrate e uscite per voce nel periodo (senza giroconti, saldi iniziali e
    /// compensazioni). I movimenti delle scadenze senza voce vanno in "Incassi da clienti"
    /// e "Pagamenti a fornitori".
    pub fn category_totals(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<CategoryTotal>> {
        let chart = self.chart_of_accounts()?;
        let mut m: BTreeMap<String, CategoryTotal> = BTreeMap::new();
        for e in self.cash_entries(Some(from), Some(to), None)? {
            if e.account == crate::COMPENSATION_ACCOUNT || chart.is_technical(&e.category) {
                continue;
            }
            let cat = if !e.category.trim().is_empty() {
                e.category.trim().to_string()
            } else if e.due_date_id.is_some() || e.payment_id.is_some() || e.document_id.is_some() {
                if e.amount >= Decimal::ZERO { "Incassi da clienti".into() } else { "Pagamenti a fornitori".into() }
            } else {
                "Senza voce".into()
            };
            let t = m.entry(cat.to_lowercase()).or_insert_with(|| CategoryTotal { group: chart.find(&cat).map(|a| a.group.clone()).unwrap_or_default(), category: cat.clone(), ..Default::default() });
            if e.amount >= Decimal::ZERO {
                t.income += e.amount;
            } else {
                t.expense -= e.amount;
            }
        }
        Ok(m.into_values().collect())
    }

    /// Prima nota per lo studio, CSV con separatore ";": data, conto finanziario e voce con
    /// i codici transcodificati, descrizione, dare/avere, documento e partita IVA.
    pub fn ledger_export_csv(&self, from: NaiveDate, to: NaiveDate) -> Result<String> {
        let chart = self.chart_of_accounts()?;
        let mut out = String::from("Data;Conto;Codice conto;Voce;Codice voce;Descrizione;Entrata;Uscita;Documento;Partita IVA/C.F.\r\n");
        let mut parties: BTreeMap<i64, String> = BTreeMap::new();
        for e in self.cash_entries(Some(from), Some(to), None)? {
            let (voce, code) = if !e.category.trim().is_empty() {
                (e.category.trim().to_string(), chart.export_of(&e.category))
            } else if e.payment_id.is_some() || e.due_date_id.is_some() || e.document_id.is_some() {
                if e.amount >= Decimal::ZERO { ("Incassi da clienti".to_string(), chart.customers_code.clone()) } else { ("Pagamenti a fornitori".to_string(), chart.suppliers_code.clone()) }
            } else {
                (String::new(), String::new())
            };
            let doc = match e.document_id {
                Some(id) => self.document(id).map(|d| format!("{} {} del {}", d.kind.label(), d.number_label(), d.date.format("%d/%m/%Y"))).unwrap_or_default(),
                None => String::new(),
            };
            let vat = match e.party_id {
                Some(p) => parties.entry(p).or_insert_with(|| self.party(p).ok().flatten().map(|p| if p.vat_number.trim().is_empty() { p.tax_code } else { p.vat_number }).unwrap_or_default()).clone(),
                None => String::new(),
            };
            let amount = |d: Decimal| if d.is_zero() { String::new() } else { num2(d) };
            let row = [
                e.date.format("%d/%m/%Y").to_string(),
                e.account.clone(),
                chart.export_of(&e.account),
                voce,
                code,
                e.description.clone(),
                amount(e.amount.max(Decimal::ZERO)),
                amount((-e.amount).max(Decimal::ZERO)),
                doc,
                vat,
            ];
            out.push_str(&row.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(";"));
            out.push_str("\r\n");
        }
        Ok(out)
    }

    /// Registri IVA del periodo per lo studio, una riga per aliquota con il codice IVA
    /// transcodificato.
    pub fn vat_export_csv(&self, from: NaiveDate, to: NaiveDate) -> Result<String> {
        let chart = self.chart_of_accounts()?;
        let mut out = String::from("Registro;Data registrazione;Data documento;Numero;Numero fornitore;Tipo;Soggetto;Partita IVA/C.F.;Aliquota;Codice IVA;Imponibile;Imposta;Esigibilità\r\n");
        for (reg, name) in [(Register::Sales, "Vendite"), (Register::Purchases, "Acquisti")] {
            for r in self.vat_register(reg, from, to)? {
                for a in &r.rates {
                    let key = a.natura.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| a.rate.normalize().to_string());
                    let row = [
                        name.to_string(),
                        r.date.format("%d/%m/%Y").to_string(),
                        r.doc_date.format("%d/%m/%Y").to_string(),
                        r.number.clone(),
                        r.external_number.clone(),
                        format!("{} {}", r.kind_label, r.fe_type).trim().to_string(),
                        r.party.clone(),
                        r.party_vat.clone(),
                        a.label(),
                        chart.vat_export(&key),
                        num2(a.taxable),
                        num2(a.tax),
                        a.liability.clone(),
                    ];
                    out.push_str(&row.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(";"));
                    out.push_str("\r\n");
                }
            }
        }
        Ok(out)
    }

    /// Versamenti F24 da fare per i pagamenti del mese: ritenute operate sui compensi pagati
    /// (codice 1040, entro il 16 del mese dopo), bollo delle fatture elettroniche e IVA del
    /// periodo liquidato, se non è già segnata come versata.
    pub fn f24_proposals(&self, year: i32, month: u32) -> Result<Vec<F24Proposal>> {
        let mut out = Vec::new();
        let first = NaiveDate::from_ymd_opt(year, month, 1).ok_or_else(|| StoreError::Invalid("Mese non valido".into()))?;
        let withheld: Decimal = self
            .withholding_rows(year, true)?
            .iter()
            .filter(|r| r.paid_on.is_some_and(|d| d.year() == year && d.month() == month) && matches!(r.kind.as_str(), "RT01" | "RT02"))
            .map(|r| r.amount)
            .sum();
        if withheld > Decimal::ZERO {
            let item = F24Item {
                code: WITHHOLDING_TAX_CODE.into(),
                label: "Ritenute su lavoro autonomo e provvigioni".into(),
                period: format!("{:04}", month),
                year,
                amount: openfatt_core::money::round2(withheld),
            };
            out.push(F24Proposal { due: sixteenth_after(first), items: vec![item] });
        }
        // bollo delle fatture elettroniche: trimestri che si versano dopo questo mese
        if month.is_multiple_of(3) {
            let q = self.stamp_duty_quarters(year)?;
            for (m, due, quarters) in stamp_schedule(year, &q) {
                if m != month {
                    continue;
                }
                let items = quarters
                    .iter()
                    .map(|n| {
                        let sq = &q[*n as usize - 1];
                        F24Item { code: stamp_tax_code(*n).into(), label: format!("Imposta di bollo fatture elettroniche, {}° trimestre ({})", n, openfatt_core::count(sq.count, "fattura", "fatture")), period: String::new(), year, amount: sq.amount }
                    })
                    .collect();
                out.push(F24Proposal { due, items });
            }
        }
        // un forfettario versa solo l'IVA degli acquisti in reverse charge, ogni trimestre
        let flat = self.flat_vat(year)?;
        if !flat.is_empty() {
            for q in flat.iter().filter(|q| q.quarter * 3 == month && q.tax > Decimal::ZERO && q.paid_on.is_none()) {
                let label = format!("IVA degli acquisti in reverse charge, {}", q.label());
                out.push(F24Proposal { due: q.due(), items: vec![F24Item { code: q.f24_code().into(), label, period: String::new(), year, amount: q.tax }] });
            }
            return Ok(out);
        }
        // IVA: periodo che si chiude con questo mese
        let s = self.vat_settings()?;
        let p = Period::containing(first, s.periodicity);
        if p.last().month() == month {
            let liq = self.vat_liquidations(p.year, p.index)?;
            if let Some((_, l)) = liq.last().filter(|(_, l)| l.inputs.paid_on.is_none()) {
                // sotto la soglia non si versa: il debito passa al periodo dopo. Il saldo del
                // quarto trimestre si versa a marzo con gli interessi dell'1%
                let (amount, label) = if l.annual {
                    (l.annual_balance(), format!("IVA {}, saldo annuale con gli interessi dell'1%", p.label()))
                } else if l.pay_now {
                    (l.to_pay, format!("IVA {}", p.label()))
                } else {
                    (Decimal::ZERO, String::new())
                };
                if amount > Decimal::ZERO {
                    out.push(F24Proposal { due: p.payment_due(), items: vec![F24Item { code: p.f24_code().into(), label, period: String::new(), year: p.year, amount }] });
                }
            }
        }
        Ok(out)
    }

    /// Registra un versamento F24: movimento di prima nota (voce "Imposte") e registro.
    pub fn record_f24(&self, date: NaiveDate, account: &str, items: &[F24Item]) -> Result<i64> {
        let _g = self.need(crate::Area::Accounting)?;
        let total: Decimal = items.iter().map(|i| i.amount).sum();
        if items.is_empty() || total <= Decimal::ZERO {
            return Err(StoreError::Invalid("Il modello F24 non ha importi".into()));
        }
        let tx = self.begin()?;
        let codes: Vec<String> = items.iter().map(|i| i.code.clone()).collect();
        let entry = self.add_cash_entry(&CashEntry { date, description: format!("Versamento F24 - codici {}", codes.join(", ")), account: account.trim().into(), amount: -total, category: "Imposte".into(), ..Default::default() })?;
        self.conn().execute(
            "INSERT INTO f24_payments(date, account, total, items, cash_entry_id) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![date_to_sql(date), account.trim(), dec_to_sql(total), serde_json::to_string(items)?, entry],
        )?;
        let id = self.conn().last_insert_rowid();
        // l'IVA versata con il modello risulta versata anche nella liquidazione: non la si
        // registra una seconda volta da lì
        for p in self.vat_periods_of(items)? {
            let mut inputs = self.vat_inputs(p)?;
            if inputs.paid_on.is_none() {
                inputs.paid_on = Some(date);
                self.set_vat_inputs(p, &inputs)?;
            }
        }
        tx.commit()?;
        Ok(id)
    }

    /// Periodi IVA che si chiudono con le voci di un F24 (il 6099 di chi liquida ogni mese è il
    /// saldo della dichiarazione annuale e non riguarda un periodo).
    fn vat_periods_of(&self, items: &[F24Item]) -> Result<Vec<Period>> {
        let quarterly = self.vat_settings()?.periodicity == openfatt_core::vat::Periodicity::Quarterly;
        Ok(items.iter().filter(|i| i.amount > Decimal::ZERO).filter_map(|i| Period::from_f24(&i.code, i.year)).filter(|p| p.quarterly == quarterly).collect())
    }

    pub fn f24_payments(&self, year: i32) -> Result<Vec<F24Payment>> {
        let mut st = self.conn().prepare("SELECT id, date, account, total, items FROM f24_payments WHERE substr(date, 1, 4) = ?1 ORDER BY date, id")?;
        let rows = st.query_map([format!("{:04}", year)], |r| {
            Ok(F24Payment {
                id: r.get(0)?,
                date: crate::date_from_sql(&r.get::<_, String>(1)?),
                account: r.get(2)?,
                total: dec_from_sql(Some(r.get::<_, String>(3)?)),
                items: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Annulla un versamento F24 e il suo movimento di prima nota.
    pub fn delete_f24(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::Accounting)?;
        let found: Option<(Option<i64>, String, String)> =
            self.conn().query_row("SELECT cash_entry_id, date, items FROM f24_payments WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let Some((entry, date, items)) = found else { return Ok(()) };
        let tx = self.begin()?;
        if let Some(e) = entry {
            self.delete_cash_entry(e)?;
        }
        self.conn().execute("DELETE FROM f24_payments WHERE id = ?1", [id])?;
        // la liquidazione torna da versare, se l'aveva segnata questo modello
        let date = crate::date_from_sql(&date);
        for p in self.vat_periods_of(&serde_json::from_str::<Vec<F24Item>>(&items).unwrap_or_default())? {
            let mut inputs = self.vat_inputs(p)?;
            if inputs.paid_on == Some(date) {
                inputs.paid_on = None;
                self.set_vat_inputs(p, &inputs)?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

/// Importo con due decimali e la virgola.
pub(crate) use openfatt_interop::csv::{amount as num2, field as csv_cell};

// ----------------------------------------------------------------------------
// Riconciliazione bancaria
// ----------------------------------------------------------------------------

/// Esito proposto per una riga dell'estratto conto.
#[derive(Debug, Clone, PartialEq)]
pub enum ReconMatch {
    /// Già in prima nota (stesso conto, importo e data vicina, o riga già importata).
    Recorded(i64),
    /// Incasso o pagamento di scadenze aperte (stesso importo, nome o numero nella causale).
    Dues(Vec<i64>),
    /// Da registrare come movimento libero con la voce indicata.
    New(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReconLine {
    pub line: openfatt_bank::camt::StatementLine,
    pub matched: ReconMatch,
    /// Descrizione della proposta (cliente, documento...).
    pub note: String,
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3).map(|w| w.to_string()).collect()
}

const STOP: [&str; 12] = ["srl", "spa", "snc", "sas", "s.r.l", "della", "delle", "fattura", "fatt", "pagamento", "bonifico", "saldo"];

/// Numeri di documento nominati nella causale: "saldo fatt. 12, 13 e 15/A del 10/11/2026" → 12,
/// 13, 15. Le date che seguono "del" non contano.
fn cited_numbers(s: &str) -> std::collections::HashSet<String> {
    let low = s.to_lowercase();
    let mut out = std::collections::HashSet::new();
    let mut open = false;
    for w in low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let digits: String = w.chars().take_while(|c| c.is_ascii_digit()).collect();
        if matches!(w, "fattura" | "fatture" | "fatt" | "fat" | "ft" | "fatt." | "n" | "nr" | "num" | "numero" | "numeri" | "doc" | "documento" | "documenti") {
            open = true;
        } else if open && !digits.is_empty() {
            out.insert(digits.trim_start_matches('0').to_string());
        } else if !(open && matches!(w, "e" | "ed" | "a" | "b" | "c")) {
            open = false;
        }
    }
    out
}

/// Numero di un documento come lo citerebbe chi paga: "Fattura 42/A del ..." → 42.
fn cited_as(label: &str) -> String {
    label.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect::<String>().trim_start_matches('0').to_string()
}

/// Più scadenze che insieme fanno esattamente l'importo: un solo bonifico per più fatture.
/// `dues` va in ordine di preferenza (le prime si scelgono prima).
fn adding_up(dues: &[(i64, Decimal)], amount: Decimal) -> Option<Vec<i64>> {
    fn go(dues: &[(i64, Decimal)], left: Decimal, taken: &mut Vec<i64>, steps: &mut u32) -> bool {
        if left.is_zero() {
            return true;
        }
        *steps += 1;
        let Some(((id, r), rest)) = dues.split_first() else { return false };
        if *steps > 200_000 || dues.iter().map(|d| d.1).sum::<Decimal>() < left {
            return false;
        }
        if *r <= left {
            taken.push(*id);
            if go(rest, left - r, taken, steps) {
                return true;
            }
            taken.pop();
        }
        go(rest, left, taken, steps)
    }
    let mut taken = Vec::new();
    (go(dues, amount, &mut taken, &mut 0) && taken.len() > 1).then_some(taken)
}

impl Store {
    /// Confronta le righe dell'estratto conto con la prima nota del conto e con le
    /// scadenze aperte.
    pub fn reconcile(&self, account: &str, lines: &[openfatt_bank::camt::StatementLine]) -> Result<Vec<ReconLine>> {
        let mut out = Vec::new();
        let mut used_entries: std::collections::HashSet<i64> = Default::default();
        let mut used_dues: std::collections::HashSet<i64> = Default::default();
        let all_dues = self.due_list(true, None)?;
        let chart = self.chart_of_accounts()?;
        let links: Vec<String> = lines.iter().map(|l| format!("camt:{}", l.key())).collect();
        // movimenti uguali fra loro (due commissioni dello stesso giorno): si contano
        let mut seen: std::collections::HashMap<&str, i64> = Default::default();
        for (l, link) in lines.iter().zip(&links) {
            let before = seen.entry(link).or_insert(0);
            let known: Option<i64> = self
                .conn()
                .query_row("SELECT MIN(id) FROM cash_entries WHERE link = ?1 GROUP BY COALESCE(payment_id, -id) ORDER BY 1 LIMIT 1 OFFSET ?2", params![link, *before], |r| r.get(0))
                .optional()?;
            *before += 1;
            if let Some(id) = known {
                out.push(ReconLine { line: l.clone(), matched: ReconMatch::Recorded(id), note: "già importata".into() });
                continue;
            }
            // stesso conto, stesso importo, entro tre giorni (non già abbinato a un'altra riga)
            let linked: std::collections::HashMap<i64, String> = {
                let mut st = self.conn().prepare_cached("SELECT id, link FROM cash_entries WHERE account = ?1 AND link LIKE 'camt:%' AND date BETWEEN ?2 AND ?3")?;
                let rows = st.query_map(params![account, date_to_sql(l.date - chrono::Duration::days(3)), date_to_sql(l.date + chrono::Duration::days(3))], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<std::result::Result<_, _>>()?
            };
            // importato da un altro file della banca (o da una versione precedente) con un testo
            // diverso: stesso giorno e importo, e non è un'altra riga di questo file
            let free = |e: &CashEntry| match linked.get(&e.id) {
                Some(k) => e.date == l.date && !links.contains(k),
                None => true,
            };
            // un incasso di più fatture ha un movimento per scadenza: in banca è uno solo
            let mut entries: Vec<CashEntry> = Vec::new();
            for e in self.cash_entries(Some(l.date - chrono::Duration::days(3)), Some(l.date + chrono::Duration::days(3)), Some(account))? {
                match entries.iter_mut().find(|x| e.payment_id.is_some() && x.payment_id == e.payment_id) {
                    Some(x) => x.amount += e.amount,
                    None => entries.push(e),
                }
            }
            let near = entries
                .into_iter()
                .filter(|e| e.amount == l.amount && !used_entries.contains(&e.id) && free(e))
                .min_by_key(|e| (e.date - l.date).num_days().abs());
            if let Some(e) = near {
                used_entries.insert(e.id);
                out.push(ReconLine { line: l.clone(), matched: ReconMatch::Recorded(e.id), note: e.description.clone() });
                continue;
            }
            // scadenze aperte con lo stesso importo: per nome del soggetto o numero del documento
            let receivable = l.amount > Decimal::ZERO;
            let text = format!("{} {} {}", l.counterparty, l.remittance, l.details);
            let tw = words(&text);
            let cited = cited_numbers(&text);
            let named = |d: &crate::DueRow| words(&d.party_name).iter().any(|w| !STOP.contains(&w.as_str()) && tw.contains(w));
            let numbered = |d: &crate::DueRow| {
                let n = cited_as(&d.doc_label);
                !n.is_empty() && (cited.contains(&n) || (n.len() >= 3 && tw.contains(&n)))
            };
            // un incasso salda le fatture di vendita o il rimborso di un fornitore; un pagamento
            // quelle di acquisto o il rimborso di una nota di credito a un cliente
            let open: Vec<&crate::DueRow> = all_dues.iter().filter(|d| d.receivable == receivable && d.foreign.is_none() && !used_dues.contains(&d.id) && !d.draft).collect();
            // scadenze di uno stesso soggetto fra quelle che passano il filtro (fatture e note di
            // credito non si registrano insieme)
            let groups = |keep: &dyn Fn(&crate::DueRow) -> bool| {
                let mut by_party: Vec<Vec<&crate::DueRow>> = Vec::new();
                for d in open.iter().copied().filter(|d| d.residual() > Decimal::ZERO && keep(d)) {
                    match by_party.iter_mut().find(|g| g[0].party_id == d.party_id && g[0].party_name == d.party_name && g[0].is_credit() == d.is_credit()) {
                        Some(g) => g.push(d),
                        None => by_party.push(vec![d]),
                    }
                }
                by_party
            };
            let mut best: Option<(i32, &crate::DueRow)> = None;
            for d in open.iter().copied().filter(|d| d.residual() == l.amount.abs()) {
                let score = 1 + if named(d) { 2 } else { 0 } + if numbered(d) { 2 } else { 0 };
                if best.map(|(s, _)| score > s).unwrap_or(true) {
                    best = Some((score, d));
                }
            }
            // le fatture nominate nella causale fanno insieme l'importo: sono loro, anche se ce n'è
            // un'altra che da sola ha lo stesso importo
            let mut found = groups(&numbered).into_iter().find(|g| g.len() > 1 && g.iter().map(|d| d.residual()).sum::<Decimal>() == l.amount.abs()).unwrap_or_default();
            if found.is_empty() {
                found = best.filter(|(s, _)| *s >= 3).map(|(_, d)| vec![d]).unwrap_or_default();
            }
            if found.is_empty() {
                // un bonifico solo per più scadenze dello stesso soggetto, le più vecchie prima
                for g in &mut groups(&named) {
                    g.sort_by_key(|d| (!numbered(d), d.date));
                    let some: Vec<(i64, Decimal)> = g.iter().take(20).map(|d| (d.id, d.residual())).collect();
                    if let Some(ids) = adding_up(&some, l.amount.abs()) {
                        found = g.iter().copied().filter(|d| ids.contains(&d.id)).collect();
                        break;
                    }
                }
            }
            match found.first() {
                Some(first) => {
                    used_dues.extend(found.iter().map(|d| d.id));
                    // un documento a rate compare una volta sola, con quante rate si saldano
                    let mut docs: Vec<(&str, usize)> = Vec::new();
                    for d in &found {
                        match docs.iter_mut().find(|(label, _)| *label == d.doc_label) {
                            Some((_, n)) => *n += 1,
                            None => docs.push((&d.doc_label, 1)),
                        }
                    }
                    let docs: Vec<String> = docs.iter().map(|(label, n)| if *n == 1 { label.to_string() } else { format!("{} ({} rate)", label, n) }).collect();
                    let note = format!("{} · {}", first.party_name, docs.join(", "));
                    out.push(ReconLine { line: l.clone(), matched: ReconMatch::Dues(found.iter().map(|d| d.id).collect()), note });
                }
                None => {
                    let fee = l.amount < Decimal::ZERO && ["commissione", "commissioni", "comm", "spese"].iter().any(|k| tw.iter().any(|w| w == k));
                    let guess = if fee { "Spese bancarie" } else { "" };
                    let guess = if chart.find(guess).is_some() { guess.to_string() } else { String::new() };
                    out.push(ReconLine { line: l.clone(), matched: ReconMatch::New(guess), note: String::new() });
                }
            }
        }
        Ok(out)
    }

    /// Registra le righe confermate: incassi e pagamenti sulle scadenze, movimenti liberi con
    /// la voce scelta. Le righe già registrate si saltano. Restituisce quante ne ha scritte.
    pub fn apply_reconciliation(&self, account: &str, lines: &[ReconLine]) -> Result<usize> {
        let _g = self.need(crate::Area::Accounting)?;
        let tx = self.begin()?;
        let mut n = 0;
        for r in lines {
            let link = format!("camt:{}", r.line.key());
            match &r.matched {
                ReconMatch::Recorded(_) => continue,
                ReconMatch::Dues(ids) => {
                    let dues = self.dues_by_id(ids)?;
                    let mut left = r.line.amount.abs();
                    let mut allocations = Vec::new();
                    for d in &dues {
                        let a = d.residual().min(left);
                        if a > Decimal::ZERO {
                            allocations.push(Allocation { due_id: d.id, amount: a, writeoff: false });
                            left -= a;
                        }
                    }
                    let pid = self.register_payment(&NewPayment {
                        date: r.line.date,
                        mp_code: "MP05".into(),
                        account: account.trim().into(),
                        reference: r.line.reference.clone(),
                        notes: r.line.remittance.chars().take(200).collect(),
                        allocations,
                    })?;
                    self.conn().execute("UPDATE cash_entries SET link = ?1 WHERE payment_id = ?2", params![link, pid])?;
                }
                ReconMatch::New(cat) => {
                    let desc = [r.line.counterparty.trim(), r.line.remittance.trim()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" - ");
                    self.add_linked_entry(&CashEntry { date: r.line.date, description: if desc.is_empty() { "Movimento bancario".into() } else { desc.chars().take(250).collect() }, account: account.trim().into(), amount: r.line.amount, category: cat.clone(), ..Default::default() }, &link)?;
                }
            }
            n += 1;
        }
        tx.commit()?;
        Ok(n)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_core::dec;
    use openfatt_core::model::*;

    fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, dd).unwrap()
    }

    #[test]
    fn giroconti_e_saldi_iniziali_fuori_da_entrate_e_uscite() {
        let s = Store::open_in_memory().unwrap();
        s.set_opening_balance("Cassa", d(2026, 1, 1), dec!(300)).unwrap();
        s.set_opening_balance("Banca", d(2026, 1, 1), dec!(5000)).unwrap();
        // il saldo iniziale si corregge, non si somma
        s.set_opening_balance("Banca", d(2026, 1, 1), dec!(4800)).unwrap();
        s.add_cash_entry(&CashEntry { date: d(2026, 1, 5), description: "Affitto gennaio".into(), account: "Banca".into(), amount: dec!(-800), category: "Affitto".into(), ..Default::default() }).unwrap();
        s.transfer("Cassa", "Banca", d(2026, 1, 10), dec!(250), "Versamento contanti").unwrap();
        assert_eq!(s.balance_at("Cassa", d(2026, 1, 31)).unwrap(), dec!(50));
        assert_eq!(s.balance_at("Banca", d(2026, 1, 31)).unwrap(), dec!(4250));
        assert_eq!(s.balance_at("Banca", d(2026, 1, 7)).unwrap(), dec!(4000));
        let tot = s.category_totals(d(2026, 1, 1), d(2026, 12, 31)).unwrap();
        assert_eq!(tot.len(), 1, "{:?}", tot);
        assert_eq!(tot[0].category, "Affitto");
        assert_eq!(tot[0].expense, dec!(800));
        assert_eq!(tot[0].group, "Costi per godimento beni di terzi");
        // eliminando un lato del giroconto sparisce anche l'altro
        let giro = s.cash_entries(None, None, Some("Cassa")).unwrap().into_iter().find(|e| e.category == TRANSFER).unwrap();
        s.delete_cash_entry_linked(giro.id).unwrap();
        assert_eq!(s.balance_at("Banca", d(2026, 1, 31)).unwrap(), dec!(4000));
        assert_eq!(s.balance_at("Cassa", d(2026, 1, 31)).unwrap(), dec!(300));
        assert!(s.transfer("Cassa", "cassa", d(2026, 1, 10), dec!(1), "").is_err());
        assert!(s.transfer("Cassa", "Banca", d(2026, 1, 10), dec!(0), "").is_err());
    }

    #[test]
    fn piano_dei_conti_e_transcodifica_per_lo_studio() {
        let s = Store::open_in_memory().unwrap();
        let mut c = s.chart_of_accounts().unwrap();
        assert!(c.find("Cassa").is_some());
        c.accounts.iter_mut().find(|a| a.name == "Banca").unwrap().export_code = "18.01.002".into();
        c.accounts.iter_mut().find(|a| a.name == "Utenze").unwrap().export_code = "66.10.05".into();
        c.vat_codes.push(("22".into(), "V22".into()));
        c.customers_code = "14.01".into();
        s.set_chart_of_accounts(&c).unwrap();
        let mut dup = c.clone();
        dup.accounts.push(LedgerAccount { code: "C01".into(), name: "Altra cassa".into(), ..Default::default() });
        assert!(s.set_chart_of_accounts(&dup).is_err());
        s.add_cash_entry(&CashEntry { date: d(2026, 2, 3), description: "Bolletta; luce \"febbraio\"".into(), account: "Banca".into(), amount: dec!(-120.5), category: "Utenze".into(), ..Default::default() }).unwrap();
        let csv = s.ledger_export_csv(d(2026, 1, 1), d(2026, 12, 31)).unwrap();
        let row = csv.lines().nth(1).unwrap();
        assert!(row.starts_with("03/02/2026;Banca;18.01.002;Utenze;66.10.05;\"Bolletta; luce \"\"febbraio\"\"\";;120,50;"), "{}", row);
        // registri IVA con il codice dello studio
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let p = s.save_party(&Party { name: "=SOMMA(A1)".into(), vat_number: "12345678903".into(), ..Default::default() }).unwrap();
        let mut doc = Document::new(DocKind::Invoice);
        doc.date = d(2026, 2, 4);
        doc.party_id = Some(p.id);
        doc.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat: v, ..Default::default() });
        s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
        let vat = s.vat_export_csv(d(2026, 1, 1), d(2026, 12, 31)).unwrap();
        let row = vat.lines().nth(1).unwrap();
        assert!(row.contains(";V22;100,00;22,00;I"), "{}", row);
        // le formule nei nomi arrivati da fuori non passano
        assert!(row.contains(";'=SOMMA(A1);"), "{}", row);
    }

    #[test]
    fn riconciliazione_da_estratto_conto() {
        let s = Store::open_in_memory().unwrap();
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let rossi = s.save_party(&Party { name: "Rossi Arredamenti Srl".into(), vat_number: "12345678903".into(), ..Default::default() }).unwrap();
        let bianchi = s.save_party(&Party { name: "Bianchi Snc".into(), vat_number: "01234567890".into(), ..Default::default() }).unwrap();
        let mk = |p: &Party, amount: Decimal, date: NaiveDate| {
            let mut doc = Document::new(DocKind::Invoice);
            doc.date = date;
            doc.party_id = Some(p.id);
            doc.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: amount, vat: v.clone(), ..Default::default() });
            s.issue_document(s.save_document(&doc).unwrap().id).unwrap()
        };
        let f1 = mk(&rossi, dec!(500), d(2026, 10, 15));
        // stesso importo, altro cliente: non deve essere scelta
        let _f2 = mk(&bianchi, dec!(500), d(2026, 10, 16));
        // movimento già registrato a mano
        s.add_cash_entry(&CashEntry { date: d(2026, 11, 19), description: "Bolletta".into(), account: "Banca".into(), amount: dec!(-6), category: "Utenze".into(), ..Default::default() }).unwrap();
        let line = |date: NaiveDate, amount: Decimal, who: &str, text: &str, r: &str| openfatt_bank::camt::StatementLine { date, amount, counterparty: who.into(), remittance: text.into(), reference: r.into(), currency: "EUR".into(), ..Default::default() };
        let lines = vec![
            line(d(2026, 11, 10), dec!(610), "Rossi Arredamenti Srl", &format!("Saldo fattura n. {} del 15/10/2026", f1.number_label()), "E2E-1"),
            line(d(2026, 11, 20), dec!(-6), "Telefonia Spa", "Addebito SDD bolletta", ""),
            line(d(2026, 11, 30), dec!(-2.5), "", "Commissioni e spese", "BANK-9"),
            line(d(2026, 11, 30), dec!(99), "Sconosciuto", "Accredito", "X"),
        ];
        let r = s.reconcile("Banca", &lines).unwrap();
        let rossi_due = s.dues_of_document(f1.id).unwrap()[0].id;
        assert_eq!(r[0].matched, ReconMatch::Dues(vec![rossi_due]), "{:?}", r[0]);
        assert!(matches!(r[1].matched, ReconMatch::Recorded(_)));
        assert_eq!(r[2].matched, ReconMatch::New("Spese bancarie".into()));
        assert_eq!(r[3].matched, ReconMatch::New(String::new()));
        let n = s.apply_reconciliation("Banca", &r).unwrap();
        assert_eq!(n, 3);
        // fattura di Rossi incassata, quella di Bianchi no
        assert!(s.dues_of_document(f1.id).unwrap()[0].residual().is_zero());
        assert_eq!(s.balance_at("Banca", d(2026, 12, 31)).unwrap(), dec!(610) - dec!(6) - dec!(2.5) + dec!(99));
        // reimportando lo stesso estratto non si registra nulla due volte
        let again = s.reconcile("Banca", &lines).unwrap();
        assert!(again.iter().all(|x| matches!(x.matched, ReconMatch::Recorded(_))), "{:?}", again);
        assert_eq!(s.apply_reconciliation("Banca", &again).unwrap(), 0);
    }

    /// Un bonifico per più fatture, movimenti uguali fra loro, e lo stesso periodo scaricato di
    /// nuovo con un altro formato.
    #[test]
    fn riconciliazione_di_casi_meno_semplici() {
        let s = Store::open_in_memory().unwrap();
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let party = |n: &str| s.save_party(&Party { name: n.into(), vat_number: "01234567897".into(), ..Default::default() }).unwrap();
        let (rossi, bianchi) = (party("Rossi Arredamenti S.r.l."), party("Bianchi S.p.A."));
        let mk = |p: &Party, amount: Decimal, day: u32| {
            let mut doc = Document::new(DocKind::Invoice);
            doc.date = d(2026, 10, day);
            doc.party_id = Some(p.id);
            doc.party = p.clone();
            doc.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: amount, vat: v.clone(), ..Default::default() });
            let doc = s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
            s.dues_of_document(doc.id).unwrap()[0].id
        };
        // Rossi: 122 + 244 + 366 + 122; Bianchi: 366 + 122
        let r = [mk(&rossi, dec!(100), 1), mk(&rossi, dec!(200), 2), mk(&rossi, dec!(300), 3), mk(&rossi, dec!(100), 4)];
        let b = [mk(&bianchi, dec!(300), 5), mk(&bianchi, dec!(100), 6)];
        let line = |day: u32, amount: Decimal, who: &str, text: &str| openfatt_bank::camt::StatementLine { date: d(2026, 11, day), amount, counterparty: who.into(), remittance: text.into(), currency: "EUR".into(), ..Default::default() };
        let lines = vec![
            // la causale cita la 2 e la 4: non la 1, che ha lo stesso importo ed è più vecchia
            line(5, dec!(366), "", "BONIFICO DA ROSSI ARREDAMENTI SRL SALDO FATT. N. 2 E 4 DEL 04/10/2026"),
            line(6, dec!(488), "Bianchi Spa", "a saldo"),
            line(7, dec!(-1.5), "", "Commissioni bonifico"),
            line(7, dec!(-1.5), "", "Commissioni bonifico"),
            line(8, dec!(-80), "", "Commerciale Verdi, acquisto"),
        ];
        let got = s.reconcile("Banca", &lines).unwrap();
        assert_eq!(got[0].matched, ReconMatch::Dues(vec![r[1], r[3]]), "{}", got[0].note);
        // si legge di chi è e quali fatture salda
        assert!(got[0].note.starts_with("Rossi Arredamenti S.r.l. · Fattura 2") && got[0].note.contains(", Fattura 4"), "{}", got[0].note);
        assert_eq!(got[1].matched, ReconMatch::Dues(b.to_vec()));
        assert_eq!(got[2].matched, ReconMatch::New("Spese bancarie".into()));
        assert_eq!(got[4].matched, ReconMatch::New(String::new()), "'Commerciale' non è una commissione");
        assert_eq!(s.apply_reconciliation("Banca", &got).unwrap(), 5);
        for id in [r[1], r[3], b[0], b[1]] {
            assert!(s.dues_by_id(&[id]).unwrap()[0].residual().is_zero());
        }
        assert_eq!(s.dues_by_id(&[r[0]]).unwrap()[0].residual(), dec!(122));
        let again = s.reconcile("Banca", &lines).unwrap();
        assert!(again.iter().all(|x| matches!(x.matched, ReconMatch::Recorded(_))), "{:?}", again);
        // una terza commissione uguale, arrivata dopo, è nuova
        let mut more = lines.clone();
        more.push(line(7, dec!(-1.5), "", "Commissioni bonifico"));
        let third = s.reconcile("Banca", &more).unwrap();
        assert!(matches!(third[5].matched, ReconMatch::New(_)) && third[..5].iter().all(|x| matches!(x.matched, ReconMatch::Recorded(_))));
        // lo stesso giorno da un file con testi diversi: non si registra due volte
        let other = [line(6, dec!(488), "", "BONIF. BIANCHI SPA"), line(8, dec!(-80), "", "POS VERDI")];
        assert!(s.reconcile("Banca", &other).unwrap().iter().all(|x| matches!(x.matched, ReconMatch::Recorded(_))));
    }

    /// Una fattura a rate saldata in una volta sola compare una volta, con quante rate chiude.
    #[test]
    fn riconciliazione_di_una_fattura_a_rate() {
        let s = Store::open_in_memory().unwrap();
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let rossi = s.save_party(&Party { name: "Rossi Arredamenti S.r.l.".into(), vat_number: "01234567897".into(), ..Default::default() }).unwrap();
        let rate = |days| openfatt_core::model::Installment { days, percent: dec!(50), ..Default::default() };
        let method = openfatt_core::model::PaymentMethod { name: "Bonifico 30/60".into(), mp_code: "MP05".into(), installments: vec![rate(30), rate(60)], active: true, ..Default::default() };
        let method = openfatt_core::model::PaymentMethod { id: s.save_payment_method(&method).unwrap(), ..method };
        let mut doc = Document::new(DocKind::Invoice);
        doc.date = d(2026, 10, 1);
        doc.party_id = Some(rossi.id);
        doc.party = rossi;
        (doc.payment_id, doc.payment) = (Some(method.id), Some(method));
        doc.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat: v, ..Default::default() });
        let doc = s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
        assert_eq!(s.dues_of_document(doc.id).unwrap().len(), 2);
        let line = openfatt_bank::camt::StatementLine { date: d(2026, 11, 5), amount: dec!(122), counterparty: "ROSSI ARREDAMENTI".into(), remittance: "saldo fattura 1".into(), currency: "EUR".into(), ..Default::default() };
        let got = s.reconcile("Banca", &[line]).unwrap();
        assert!(got[0].note.starts_with("Rossi Arredamenti S.r.l. · Fattura 1") && got[0].note.ends_with("(2 rate)"), "{}", got[0].note);
        assert_eq!(s.apply_reconciliation("Banca", &got).unwrap(), 1);
        assert!(s.dues_of_document(doc.id).unwrap().iter().all(|x| x.residual().is_zero()));
    }

    /// Una nota di credito aperta non si chiude con il bonifico che paga una fattura dello stesso
    /// importo: si chiude con il suo rimborso.
    #[test]
    fn riconciliazione_con_una_nota_di_credito() {
        let s = Store::open_in_memory().unwrap();
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let rossi = s.save_party(&Party { name: "Rossi Arredamenti S.r.l.".into(), role: PartyRole::Both, vat_number: "01234567897".into(), ..Default::default() }).unwrap();
        let issue = |kind: DocKind, day: u32| {
            let lines = vec![DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat: v.clone(), ..Default::default() }];
            let doc = s.save_document(&Document { date: d(2026, 10, day), party_id: Some(rossi.id), external_number: if kind.is_purchase() { format!("F{}", day) } else { String::new() }, lines, ..Document::new(kind) }).unwrap();
            s.issue_document(doc.id).unwrap()
        };
        let note = issue(DocKind::CreditNote, 1);
        let supplier_note = issue(DocKind::PurchaseCreditNote, 2);
        let (first, second) = (issue(DocKind::Invoice, 5), issue(DocKind::Invoice, 6));
        let open = |doc: &Document| s.dues_of_document(doc.id).unwrap()[0].residual();
        let line = |day: u32, amount: Decimal| openfatt_bank::camt::StatementLine { date: d(2026, 11, day), amount, counterparty: "ROSSI ARREDAMENTI".into(), remittance: "bonifico".into(), currency: "EUR".into(), ..Default::default() };
        // un bonifico per le due fatture, poi il rimborso della nota al cliente
        let got = s.reconcile("Banca", &[line(5, dec!(244)), line(20, dec!(-122))]).unwrap();
        assert_eq!(s.apply_reconciliation("Banca", &got).unwrap(), 2, "{:?}", got);
        assert_eq!((open(&first), open(&second), open(&note), open(&supplier_note)), (dec!(0), dec!(0), dec!(0), dec!(122)));
        assert_eq!(s.balance_at("Banca", d(2026, 11, 30)).unwrap(), dec!(122));
        // il fornitore rimborsa la sua nota: è un incasso
        let got = s.reconcile("Banca", &[line(25, dec!(122))]).unwrap();
        assert_eq!(s.apply_reconciliation("Banca", &got).unwrap(), 1);
        assert_eq!((open(&supplier_note), s.balance_at("Banca", d(2026, 11, 30)).unwrap()), (dec!(0), dec!(244)));
    }

    #[test]
    fn numeri_citati_nella_causale() {
        let c = |t: &str| {
            let mut v: Vec<String> = cited_numbers(t).into_iter().collect();
            v.sort();
            v.join(" ")
        };
        assert_eq!(c("SALDO FATT. 12, 13 E 15/A DEL 10/11/2026"), "12 13 15");
        assert_eq!(c("Fattura n. 0042 del 3/4/2026 e n. 7"), "42 7");
        assert_eq!(c("Bonifico 12345 del 10/11"), "");
        assert_eq!(cited_as("Fattura 42/A del 15/10/2026"), "42");
    }

    #[test]
    fn f24_ritenute_del_mese_e_registro() {
        let s = Store::open_in_memory().unwrap();
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let prof = s.save_party(&Party { role: PartyRole::Supplier, name: "Avv. Verdi".into(), tax_code: "VRDLGU70A01L378X".into(), ..Default::default() }).unwrap();
        let agent = s.save_party(&Party { role: PartyRole::Supplier, name: "Agente Neri".into(), tax_code: "NRENRE70A01L378X".into(), ..Default::default() }).unwrap();
        let mk = |p: &Party, amount: Decimal, w: Withholding| {
            let mut doc = Document::new(DocKind::PurchaseInvoice);
            doc.date = d(2026, 10, 5);
            doc.external_number = "7".into();
            doc.party_id = Some(p.id);
            doc.lines.push(DocLine { description: "Compenso".into(), qty: dec!(1), unit_price: amount, vat: v.clone(), withholding: true, ..Default::default() });
            doc.withholdings.push(w);
            let doc = s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
            let dues = s.dues_of_document(doc.id).unwrap();
            s.register_payment(&NewPayment { date: d(2026, 10, 28), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: dues.iter().map(|x| Allocation { due_id: x.id, amount: x.residual(), writeoff: false }).collect() }).unwrap();
        };
        mk(&prof, dec!(1000), Withholding::default());
        mk(&agent, dec!(2000), Withholding { kind: "RT01".into(), rate: dec!(23), base_percent: dec!(50), payment_reason: "Q".into(), max_base: None });
        let p = s.f24_proposals(2026, 10).unwrap();
        let w = &p[0];
        // ottobre: versamento entro lunedì 16 novembre 2026
        assert_eq!(w.due, d(2026, 11, 16));
        // compensi e provvigioni con lo stesso codice: il 1038 è soppresso dal 2017
        assert_eq!((w.items.len(), w.items[0].code.as_str(), w.items[0].amount, w.items[0].period.as_str()), (1, "1040", dec!(430.00), "0010"));
        assert!(s.f24_proposals(2026, 9).unwrap().is_empty());
        let id = s.record_f24(d(2026, 11, 16), "Banca", &w.items).unwrap();
        let reg = s.f24_payments(2026).unwrap();
        assert_eq!(reg.len(), 1);
        assert_eq!(reg[0].total, dec!(430.00));
        let bal = s.balance_at("Banca", d(2026, 12, 31)).unwrap();
        s.delete_f24(id).unwrap();
        assert_eq!(s.balance_at("Banca", d(2026, 12, 31)).unwrap(), bal + dec!(430));
        assert!(s.f24_payments(2026).unwrap().is_empty());
        // scadenza al 16 spostata dal fine settimana, e al 20 in agosto
        assert_eq!(sixteenth_after(d(2026, 7, 3)), d(2026, 8, 20));
        assert_eq!(sixteenth_after(d(2026, 12, 3)), d(2027, 1, 18));
    }

    #[test]
    fn bollo_fatture_elettroniche_trimestri_e_scadenze() {
        let q = |a: [i64; 4]| -> [StampQuarter; 4] { std::array::from_fn(|i| StampQuarter { quarter: i as u32 + 1, count: 0, amount: Decimal::from(a[i]) }) };
        // sotto la soglia: primo e secondo trimestre vanno con il terzo (30/11/2026 è lunedì)
        let s = stamp_schedule(2026, &q([100, 200, 300, 400]));
        assert_eq!(s, vec![(9, d(2026, 11, 30), vec![1, 2, 3]), (12, d(2027, 3, 1), vec![4])], "28/2/2027 è domenica: si va al lunedì");
        // primo trimestre sotto, primo + secondo sopra: insieme al 30/9 (mercoledì)
        let s = stamp_schedule(2026, &q([4000, 2000, 10, 0]));
        assert_eq!(s, vec![(6, d(2026, 9, 30), vec![1, 2]), (9, d(2026, 11, 30), vec![3])]);
        // primo trimestre sopra: 31/5/2026 è domenica, si versa l'1/6
        let s = stamp_schedule(2026, &q([6000, 2, 2, 2]));
        assert_eq!(s, vec![(3, d(2026, 6, 1), vec![1]), (6, d(2026, 9, 30), vec![2]), (9, d(2026, 11, 30), vec![3]), (12, d(2027, 3, 1), vec![4])]);
        // 31/5/2031 è sabato, 1/6 domenica, 2/6 festa della Repubblica: si versa il 3/6
        assert_eq!(stamp_schedule(2031, &q([6000, 0, 0, 0]))[0].1, d(2031, 6, 3));
        // nessun bollo: nessun versamento
        assert!(stamp_schedule(2026, &q([0, 0, 0, 0])).is_empty());
        assert_eq!((stamp_tax_code(1), stamp_tax_code(4)), ("2521", "2524"));

        // dall'archivio: solo fatture con BolloVirtuale SI, non scartate né da inviare
        let s = Store::open_in_memory().unwrap();
        let ins = |n: u32, date: &str, status: &str, bollo: bool| {
            let xml = if bollo { "<DatiBollo><BolloVirtuale>SI</BolloVirtuale><ImportoBollo>2.00</ImportoBollo></DatiBollo>" } else { "<DatiGenerali/>" };
            s.conn().execute("INSERT INTO einvoices(direction, file_name, status, xml, hash, doc_date, created_at) VALUES ('OUT', ?1, ?2, ?3, 'h', ?4, '2026-01-01 00:00:00')", rusqlite::params![format!("F{}.xml", n), status, xml.as_bytes(), date]).unwrap();
        };
        ins(1, "2026-02-10", "CONSEGNATA", true);
        ins(2, "2026-03-31", "MANCATA_CONSEGNA", true);
        ins(3, "2026-03-15", "SCARTATA", true);
        ins(4, "2026-03-16", "CONSEGNATA", false);
        ins(5, "2026-08-01", "INVIATA", true);
        ins(6, "2026-12-30", "DA_INVIARE", true);
        let st = s.stamp_duty_quarters(2026).unwrap();
        assert_eq!((st[0].count, st[0].amount), (2, dec!(4.00)));
        assert_eq!((st[2].count, st[2].amount), (1, dec!(2.00)));
        assert_eq!(st[3].count, 0);
        // nel prospetto F24 di settembre: primo e terzo trimestre con i loro codici
        let p = s.f24_proposals(2026, 9).unwrap();
        let bollo = p.iter().find(|p| p.items.iter().any(|i| i.code.starts_with("252"))).unwrap();
        assert_eq!(bollo.due, d(2026, 11, 30));
        assert_eq!(bollo.items.iter().map(|i| (i.code.as_str(), i.amount)).collect::<Vec<_>>(), vec![("2521", dec!(4.00)), ("2523", dec!(2.00))]);
        assert!(s.f24_proposals(2026, 3).unwrap().iter().all(|p| p.items.iter().all(|i| !i.code.starts_with("252"))));
    }
}
