//! Controllo generale dell'archivio: cerca errori e dimenticanze in ogni parte (file,
//! numerazione, fatture, scadenze, anagrafiche, magazzino) e dice che cosa fare.
//!
//! Legge soltanto, non modifica niente. I documenti si guardano dall'inizio dell'anno scorso:
//! più indietro è raro che ci sia ancora qualcosa da fare.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use chrono::{Datelike, Days, Months, NaiveDate};
use rusqlite::params;
use rust_decimal::Decimal;

use openfatt_core::{calc, dec};
use openfatt_core::fiscal;
use openfatt_core::model::{DocKind, DocStatus, Document, Party, Product};

use crate::einvoices::same_number;
use crate::ledger::doc_label;
use crate::{date_from_sql, date_to_sql, dec_from_sql, Direction, DocFilter, EInvoiceStatus, PartyFilter, Result, SdiAction, Store};

/// Che cosa si controlla.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Check {
    File,
    Records,
    Settings,
    Company,
    Numbering,
    NotSent,
    Deliveries,
    Totals,
    Split,
    Dues,
    Purchases,
    Incoming,
    Till,
    Drafts,
    Dates,
    Parties,
    Twins,
    Barcodes,
    Stock,
    Prices,
}

impl Check {
    pub const ALL: [Check; 20] = [
        Check::File,
        Check::Records,
        Check::Settings,
        Check::Company,
        Check::Numbering,
        Check::NotSent,
        Check::Deliveries,
        Check::Totals,
        Check::Split,
        Check::Dues,
        Check::Purchases,
        Check::Incoming,
        Check::Till,
        Check::Drafts,
        Check::Dates,
        Check::Parties,
        Check::Twins,
        Check::Barcodes,
        Check::Stock,
        Check::Prices,
    ];

    /// Che cosa si guarda.
    pub fn title(self) -> &'static str {
        match self {
            Check::File => "File dell'archivio",
            Check::Records => "Schede e documenti leggibili",
            Check::Settings => "Impostazioni",
            Check::Company => "Dati dell'azienda",
            Check::Numbering => "Numerazione dei documenti",
            Check::NotSent => "Invio delle fatture allo SdI",
            Check::Deliveries => "Fatturazione dei DDT",
            Check::Totals => "Totali dei documenti e delle fatture elettroniche",
            Check::Split => "Scissione dei pagamenti",
            Check::Dues => "Scadenze e pagamenti",
            Check::Purchases => "Acquisti doppi",
            Check::Incoming => "Registrazione delle fatture ricevute",
            Check::Till => "Documenti commerciali del banco",
            Check::Drafts => "Bozze dimenticate",
            Check::Dates => "Date dei documenti",
            Check::Parties => "Dati di clienti e fornitori",
            Check::Twins => "Schede doppie",
            Check::Barcodes => "Codici a barre",
            Check::Stock => "Giacenze",
            Check::Prices => "Prezzi e costi",
        }
    }

    /// Che cosa non va, quando si trova qualcosa.
    pub fn problem(self) -> &'static str {
        match self {
            Check::File => "Il file dell'archivio è danneggiato",
            Check::Records => "Dati che non si riescono a leggere",
            Check::Settings => "Impostazioni ripartite da quelle iniziali",
            Check::Company => "Dati dell'azienda da correggere",
            Check::Numbering => "Numeri mancanti o fuori ordine",
            Check::NotSent => "Fatture non inviate entro il termine",
            Check::Deliveries => "Consegne mai fatturate",
            Check::Totals => "Totali che non corrispondono",
            Check::Split => "Fatture alla PA senza scissione dei pagamenti",
            Check::Dues => "Scadenze che non tornano",
            Check::Purchases => "Acquisti che sembrano registrati due volte",
            Check::Incoming => "Fatture ricevute segnate come registrate, ma senza acquisto",
            Check::Till => "Vendite al banco senza documento commerciale",
            Check::Drafts => "Bozze ferme da più di un mese",
            Check::Dates => "Date improbabili",
            Check::Parties => "Dati sbagliati di clienti e fornitori",
            Check::Twins => "Più schede per la stessa partita IVA",
            Check::Barcodes => "Lo stesso codice a barre su più articoli",
            Check::Stock => "Giacenze negative",
            Check::Prices => "Articoli con il prezzo più basso del costo",
        }
    }

    /// Perché conta e che cosa fare.
    pub fn advice(self) -> &'static str {
        match self {
            Check::File => "Conviene smettere di usarlo e aprire l'ultima copia di sicurezza buona, tenendo da parte questo file.",
            Check::Records => "Finché restano così, gli elenchi che li contengono possono risultare vuoti. Si recuperano da una copia di sicurezza.",
            Check::Settings => "Il loro contenuto non si leggeva più: vanno guardate e salvate di nuovo.",
            Check::Company => "Si correggono in Opzioni > Azienda. Con questi dati lo SdI può scartare le fatture, o i clienti pagare su un conto sbagliato.",
            Check::Numbering => "La numerazione deve essere progressiva. Un documento eliminato per sbaglio si riprende dal cestino; altrimenti conviene annotare il motivo per il commercialista.",
            Check::NotSent => "Lo SdI le accetta anche in ritardo, e prima si rimedia meno costa: inviarle subito e chiedere al commercialista del ravvedimento.",
            Check::Deliveries => "La fattura differita si emette entro il 15 del mese dopo la consegna: questi DDT sono merce uscita e non ancora incassata.",
            Check::Totals => "Il documento o il modo di calcolarlo sono cambiati dopo: vale la fattura inviata, e se il documento è diverso va corretto o stornato.",
            Check::Split => "L'IVA delle fatture alla Pubblica Amministrazione la versa l'ente. Se è un caso escluso non c'è niente da fare. Altrimenti una fattura non inviata, o scartata dallo SdI, si riporta in bozza e si mette la scissione in Proprietà fattura elettr.; per le altre servono una nota di credito e una fattura nuova.",
            Check::Dues => "Il da incassare e il da pagare partono da qui: aprire il documento e sistemare scadenze e pagamenti.",
            Check::Purchases => "Registrato due volte, un acquisto si paga due volte e la sua IVA si detrae due volte: se è un doppione, eliminarne uno.",
            Check::Incoming => "L'acquisto è stato eliminato, o non è mai entrato: da Fatture ricevute si può riportarle fra quelle da registrare.",
            Check::Till => "La vendita è registrata ma il registratore non l'ha emessa: si completa da Vendita al banco, scheda Vendite.",
            Check::Drafts => "Vanno emesse, oppure eliminate se non servono più.",
            Check::Dates => "Spesso è un anno scritto male: falsa statistiche, IVA e scadenze.",
            Check::Parties => "Con questi dati lo SdI può scartare la fattura, o la banca rifiutare la distinta.",
            Check::Twins => "Vendite, scadenze e fido restano divisi fra le schede. Se sono davvero lo stesso soggetto conviene usarne una sola e disattivare le altre.",
            Check::Barcodes => "Il lettore ne trova uno solo: togliere il codice dagli articoli sbagliati.",
            Check::Stock => "È uscita più merce di quanta ne risulta entrata: manca un carico, o serve un inventario.",
            Check::Prices => "Prezzo di listino e costo sono senza IVA. Se il costo è giusto, ogni vendita è in perdita.",
        }
    }

    /// Va corretto; altrimenti è qualcosa da guardare, che può anche andare bene così.
    pub fn is_error(self) -> bool {
        matches!(self, Check::File | Check::Records | Check::Company | Check::Numbering | Check::NotSent | Check::Deliveries | Check::Totals | Check::Dues | Check::Purchases | Check::Incoming)
    }
}

/// Che cosa si può aprire per rimediare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Nothing,
    Document(i64),
    Party(i64),
    Product(i64),
    EInvoice(i64),
    Settings,
}

/// Una cosa trovata.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub text: String,
    pub target: Target,
}

/// Esito di un controllo.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub check: Check,
    pub found: Vec<Finding>,
    /// Il controllo non è riuscito, e perché.
    pub error: String,
}

/// Controllo in corso: va avanti un po' alla volta, così il programma non si ferma.
pub struct Checkup {
    today: NaiveDate,
    next: usize,
    outcomes: Vec<Outcome>,
    /// Schede da leggere: tabella e ultima riga già vista.
    reading: (usize, i64),
    records: Vec<Finding>,
    /// Documenti da ricalcolare: servono a due controlli, si leggono una volta sola.
    queue: Option<Vec<i64>>,
    pos: usize,
    totals: Vec<Finding>,
    split: Vec<Finding>,
}

impl Checkup {
    pub fn new(today: NaiveDate) -> Self {
        Checkup { today, next: 0, outcomes: Vec::new(), reading: (0, 0), records: Vec::new(), queue: None, pos: 0, totals: Vec::new(), split: Vec::new() }
    }

    pub fn finished(&self) -> bool {
        self.next >= Check::ALL.len()
    }

    /// (controlli fatti, quanti sono, quello in corso)
    pub fn progress(&self) -> (usize, usize, &'static str) {
        (self.next, Check::ALL.len(), Check::ALL.get(self.next).map(|c| c.title()).unwrap_or_default())
    }

    /// Esiti, nell'ordine dei controlli.
    pub fn outcomes(&self) -> &[Outcome] {
        &self.outcomes
    }

    /// Tutto in un testo, da mandare a chi può aiutare.
    pub fn text(&self) -> String {
        let mut t = format!("Controllo dell'archivio del {}\n", self.today.format("%d/%m/%Y"));
        for o in self.outcomes.iter().filter(|o| !o.found.is_empty() || !o.error.is_empty()) {
            t.push_str(&format!("\n{}{}\n", o.check.problem(), if o.found.is_empty() { String::new() } else { format!(" ({})", o.found.len()) }));
            for f in &o.found {
                t.push_str(&format!("- {}\n", f.text));
            }
            if !o.error.is_empty() {
                t.push_str(&format!("- controllo non riuscito: {}\n", o.error));
            }
        }
        t
    }

    /// Primo giorno dei documenti che si guardano.
    fn since(&self) -> NaiveDate {
        NaiveDate::from_ymd_opt(self.today.year() - 1, 1, 1).unwrap()
    }
}

fn euro(v: Decimal) -> String {
    openfatt_core::money::fmt_it(v, 2)
}

fn day(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}

/// "12, 15-18" da un elenco di numeri mancanti fra due numeri usati.
fn missing(gaps: &[(i64, i64)]) -> String {
    let mut out: Vec<String> = gaps.iter().take(8).map(|(a, b)| if a == b { a.to_string() } else { format!("{}-{}", a, b) }).collect();
    if gaps.len() > 8 {
        out.push(format!("e altri {}", gaps.len() - 8));
    }
    out.join(", ")
}

/// Dati di un cliente o fornitore che si sa essere sbagliati (quelli mancanti non contano).
pub fn wrong_data(p: &Party) -> Vec<&'static str> {
    let mut v = Vec::new();
    let it = p.country.is_empty() || p.country == "IT";
    if it && !p.vat_number.trim().is_empty() && !fiscal::partita_iva_valida(&fiscal::tidy_vat(&p.vat_number)) {
        v.push("Partita IVA non valida (controllo del carattere finale)");
    }
    if it && !p.tax_code.is_empty() && !fiscal::codice_fiscale_valido(&p.tax_code) {
        v.push("Codice fiscale non valido");
    }
    if it && !p.zip.is_empty() && !fiscal::cap_valido(&p.zip) {
        v.push("CAP di 5 cifre");
    }
    if !p.sdi_code.is_empty() && !fiscal::codice_destinatario_valido(&p.sdi_code, p.is_pa) {
        v.push(if p.is_pa {
            "Codice ufficio PA di 6 caratteri"
        } else if it && fiscal::codice_ufficio_pa(&p.sdi_code) {
            "Codice destinatario di 6 caratteri: se è un ente pubblico spuntare Pubblica Amministrazione, altrimenti ne serve uno di 7"
        } else {
            "Codice destinatario di 7 caratteri"
        });
    }
    if !p.iban.is_empty() && !fiscal::iban_valido(&p.iban) {
        v.push("IBAN non valido");
    }
    v
}

/// Dati dell'azienda sbagliati, o che mancano e servono alla fattura elettronica.
pub fn company_problems(c: &openfatt_core::model::Company) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |bad: bool, text: String| {
        if bad {
            out.push(text);
        }
    };
    let vat = fiscal::tidy_vat(&c.vat_number);
    let it = matches!(c.country.trim(), "" | "IT" | "it");
    let it_vat = matches!(c.vat_country.trim(), "" | "IT" | "it");
    add(it_vat && !vat.is_empty() && !fiscal::partita_iva_valida(&vat), format!("Partita IVA non valida: {}", c.vat_number.trim()));
    add(it_vat && !c.tax_code.trim().is_empty() && !fiscal::codice_fiscale_valido(c.tax_code.trim()), format!("Codice fiscale non valido: {}", c.tax_code.trim()));
    add(!c.iban.trim().is_empty() && !fiscal::iban_valido(&c.iban), format!("IBAN non valido: {}", c.iban.trim()));
    add(it && !c.zip.trim().is_empty() && !fiscal::cap_valido(c.zip.trim()), format!("CAP non valido: {}", c.zip.trim()));
    for (v, name) in [(&c.address, "l'indirizzo"), (&c.zip, "il CAP"), (&c.city, "il comune")] {
        add(v.trim().is_empty(), format!("Manca {} della sede", name));
    }
    out
}

impl Store {
    /// Porta avanti il controllo per il tempo indicato. Un controllo che non riesce lo dice nel
    /// suo esito, senza fermare gli altri.
    pub fn checkup_slice(&self, job: &mut Checkup, budget: Duration) {
        let start = Instant::now();
        while !job.finished() {
            let check = Check::ALL[job.next];
            let r = match check {
                Check::Records => match self.check_records(job, start, budget) {
                    Ok(false) => return,
                    Ok(true) => Ok(std::mem::take(&mut job.records)),
                    Err(e) => Err(e),
                },
                Check::Totals => match self.check_totals(job, start, budget) {
                    // il tempo è finito: si continua la prossima volta
                    Ok(false) => return,
                    Ok(true) => Ok(std::mem::take(&mut job.totals)),
                    Err(e) => Err(e),
                },
                Check::Split => Ok(std::mem::take(&mut job.split)),
                c => self.run_check(c, job),
            };
            let (found, error) = match r {
                Ok(f) => (f, String::new()),
                Err(e) => (Vec::new(), e.to_string()),
            };
            job.outcomes.push(Outcome { check, found, error });
            job.next += 1;
            if start.elapsed() >= budget {
                return;
            }
        }
    }

    fn run_check(&self, c: Check, job: &Checkup) -> Result<Vec<Finding>> {
        let (today, since) = (job.today, job.since());
        match c {
            Check::File => self.check_file(),
            Check::Settings => Ok(self.unreadable_settings()?.iter().map(|k| Finding { text: setting_name(k), target: Target::Settings }).collect()),
            Check::Company => self.check_company(),
            Check::Numbering => self.check_numbering(since),
            Check::NotSent => self.check_not_sent(since, today),
            Check::Deliveries => self.check_deliveries(since, today),
            Check::Records | Check::Totals | Check::Split => Ok(Vec::new()),
            Check::Dues => self.check_dues(since),
            Check::Purchases => self.check_purchases(since),
            Check::Incoming => self.check_incoming(since),
            Check::Till => self.check_till(since, today),
            Check::Drafts => self.check_drafts(today),
            Check::Dates => self.check_dates(today),
            Check::Parties => self.check_parties(),
            Check::Twins => self.check_twins(),
            Check::Barcodes => self.check_barcodes(),
            Check::Stock => self.check_stock(),
            Check::Prices => self.check_prices(),
        }
    }

    fn check_file(&self) -> Result<Vec<Finding>> {
        let plain = |text: String| Finding { text, target: Target::Nothing };
        let mut st = self.conn().prepare("PRAGMA integrity_check")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        let mut out: Vec<Finding> = rows.filter_map(|r| r.ok()).filter(|t| t != "ok").map(plain).collect();
        let mut st = self.conn().prepare("PRAGMA foreign_key_check")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(2)?)))?;
        let mut broken: BTreeMap<(String, String), usize> = BTreeMap::new();
        for r in rows {
            *broken.entry(r?).or_default() += 1;
        }
        out.extend(broken.into_iter().map(|((table, parent), n)| plain(format!("{} di «{}» {} a righe di «{}» che non ci sono", openfatt_core::count(n, "riga", "righe"), table, if n == 1 { "rimanda" } else { "rimandano" }, parent))));
        Ok(out)
    }

    /// Righe il cui contenuto non si legge più (file rovinato, o scritte da un'altra versione).
    /// `false` = il tempo è finito, si continua dopo.
    fn check_records(&self, job: &mut Checkup, start: Instant, budget: Duration) -> Result<bool> {
        type Readable = fn(&str) -> bool;
        const TABLES: [(&str, &str, &str, Readable); 3] = [
            ("documents", "kind || ' ' || COALESCE(number, '') || series || ' del ' || date || ' ' || COALESCE(party_name, '')", "Documento", |t| serde_json::from_str::<Document>(t).is_ok()),
            ("parties", "name", "Cliente o fornitore", |t| serde_json::from_str::<Party>(t).is_ok()),
            ("products", "code || ' ' || description", "Articolo", |t| serde_json::from_str::<Product>(t).is_ok()),
        ];
        const PAGE: usize = 200;
        while let Some((table, name, what, readable)) = TABLES.get(job.reading.0) {
            let mut st = self.conn().prepare_cached(&format!("SELECT id, COALESCE({}, ''), CAST(data AS BLOB) FROM {} WHERE id > ?1 ORDER BY id LIMIT {}", name, table, PAGE))?;
            let mut rows = st.query([job.reading.1])?;
            let mut n = 0;
            while let Some(r) = rows.next()? {
                (n, job.reading.1) = (n + 1, r.get(0)?);
                let data: Option<Vec<u8>> = r.get(2)?;
                if !data.as_deref().and_then(|d| std::str::from_utf8(d).ok()).is_some_and(readable) {
                    let name: String = r.get(1).unwrap_or_default();
                    job.records.push(Finding { text: format!("{} «{}» (riga {})", what, name.trim(), job.reading.1), target: Target::Nothing });
                }
            }
            if n < PAGE {
                job.reading = (job.reading.0 + 1, 0);
            }
            if start.elapsed() >= budget {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn check_company(&self) -> Result<Vec<Finding>> {
        let c = self.company()?;
        // un archivio appena creato non ha ancora i dati: lo dice già la pagina iniziale
        if c.vat_number.trim().is_empty() && c.name.is_empty() && c.last_name.is_empty() {
            return Ok(Vec::new());
        }
        Ok(company_problems(&c).into_iter().map(|text| Finding { text, target: Target::Settings }).collect())
    }

    fn check_numbering(&self, since: NaiveDate) -> Result<Vec<Finding>> {
        let mut st = self.conn().prepare(
            "SELECT register, series, year, number, date, id, kind, COALESCE(party_name, '') FROM documents
             WHERE number IS NOT NULL AND register IN ('VEN', 'AUT', 'DDT', 'FAQ', 'NCF') AND year >= ?1
             ORDER BY register, series, year, number",
        )?;
        type Row = (String, String, i64, i64, String, i64, String, String);
        let rows = st.query_map([since.year()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?;
        let rows: Vec<Row> = rows.collect::<std::result::Result<_, _>>()?;
        let mut out = Vec::new();
        for g in rows.chunk_by(|a, b| (&a.0, &a.1, a.2) == (&b.0, &b.1, b.2)) {
            let name = match g[0].0.as_str() {
                "VEN" => "Fatture e note",
                "AUT" => "Autofatture",
                "DDT" => "DDT",
                "FAQ" => "Fatture di acquisto (protocollo)",
                _ => "Note di credito dei fornitori (protocollo)",
            };
            let of = if g[0].1.is_empty() { g[0].2.to_string() } else { format!("{}, serie {}", g[0].2, g[0].1) };
            let gaps: Vec<(i64, i64)> = g.windows(2).filter(|w| w[1].3 > w[0].3 + 1).map(|w| (w[0].3 + 1, w[1].3 - 1)).collect();
            if !gaps.is_empty() {
                let one = gaps.len() == 1 && gaps[0].0 == gaps[0].1;
                out.push(Finding { text: format!("{} {}: {} {}", name, of, if one { "manca il numero" } else { "mancano i numeri" }, missing(&gaps)), target: Target::Nothing });
            }
            // il protocollo degli acquisti segue la registrazione, non la data del fornitore
            if matches!(g[0].0.as_str(), "FAQ" | "NCF") {
                continue;
            }
            // si segnala solo dove l'ordine si rompe, non tutti i documenti che vengono dopo
            for w in g.windows(2).filter(|w| w[1].4 < w[0].4) {
                let Some(kind) = DocKind::from_code(&w[1].6) else { continue };
                let d = date_from_sql(&w[1].4);
                let text = format!("{}: ha una data precedente al numero {}, che è del {}", doc_label(kind, Some(w[1].3), &w[1].1, "", d), w[0].3, day(date_from_sql(&w[0].4)));
                out.push(Finding { text, target: Target::Document(w[1].5) });
            }
        }
        Ok(out)
    }

    fn check_not_sent(&self, since: NaiveDate, today: NaiveDate) -> Result<Vec<Finding>> {
        let mut out = Vec::new();
        let mut listed = BTreeSet::new();
        for t in self.sdi_tasks(today)?.into_iter().filter(|t| t.overdue(today) && matches!(t.action, SdiAction::Send | SdiAction::Resend) && t.deadline.is_some_and(|d| d >= since)) {
            let what = if t.action == SdiAction::Send { "da inviare" } else { "scartata, da correggere e inviare di nuovo" };
            listed.extend(t.document_id);
            out.push(Finding {
                text: format!("Fattura {} di {}: {} entro il {}", t.doc_number, t.party_name, what, day(t.deadline.unwrap_or(today))),
                target: t.document_id.map(Target::Document).unwrap_or(Target::EInvoice(t.einvoice_id)),
            });
        }
        // quelle di cui non c'è nemmeno il file
        for id in self.documents_without_einvoice()? {
            if listed.contains(&id) {
                continue;
            }
            let d = self.document(id)?;
            let deadline = match self.last_delivery(id)? {
                Some(x) => x.with_day(15).unwrap_or(x) + Months::new(1),
                None => d.date + Days::new(12),
            };
            if d.date >= since && deadline < today {
                out.push(Finding { text: format!("{} di {}: la fattura elettronica non è mai stata creata, andava inviata entro il {}", d.title(), d.party.display_name(), day(deadline)), target: Target::Document(id) });
            }
        }
        Ok(out)
    }

    fn check_deliveries(&self, since: NaiveDate, today: NaiveDate) -> Result<Vec<Finding>> {
        let late = |d: NaiveDate| d.with_day(15).unwrap_or(d) + Months::new(1) < today;
        let mut list: Vec<_> = self.pending_delivery_notes(Some(since), today, None)?.into_iter().filter(|d| d.suggested && late(d.date)).collect();
        list.sort_by_key(|d| (d.date, d.id));
        Ok(list
            .into_iter()
            .map(|d| Finding {
                text: format!("DDT {} del {} a {}: {}{} € + IVA", d.number_label, day(d.date), d.party_name, if d.partial { "restano " } else { "" }, euro(d.amount)),
                target: Target::Document(d.id),
            })
            .collect())
    }

    /// Ricalcola i documenti emessi e li confronta con il totale salvato e con quello della
    /// fattura elettronica. `false` = il tempo è finito, si continua dopo.
    fn check_totals(&self, job: &mut Checkup, start: Instant, budget: Duration) -> Result<bool> {
        if job.queue.is_none() {
            let kinds: Vec<String> = DocKind::ALL.iter().filter(|k| k.is_fiscal() || k.has_due_dates()).map(|k| format!("'{}'", k.code())).collect();
            let mut st = self.conn().prepare(&format!("SELECT id FROM documents WHERE status = 'EMESSO' AND year >= ?1 AND kind IN ({}) ORDER BY date, id", kinds.join(",")))?;
            let rows = st.query_map([job.since().year()], |r| r.get(0))?;
            job.queue = Some(rows.collect::<std::result::Result<_, _>>()?);
        }
        let regime = self.regime();
        let first = job.pos;
        while let Some(id) = job.queue.as_ref().and_then(|q| q.get(job.pos)).copied() {
            // almeno uno per volta, altrimenti non si finirebbe mai
            if job.pos > first && start.elapsed() >= budget {
                return Ok(false);
            }
            job.pos += 1;
            // quelli che non si leggono li elenca già il controllo delle schede
            let Ok(doc) = self.document(id) else { continue };
            let who = || format!("{} di {}", doc.title(), doc.party.display_name());
            let totals = match calc::compute(&doc) {
                Ok(t) => t,
                Err(e) => {
                    job.totals.push(Finding { text: format!("{}: non si riesce a calcolare ({})", who(), e), target: Target::Document(id) });
                    continue;
                }
            };
            let saved: Option<String> = self.conn().query_row("SELECT total FROM documents WHERE id = ?1", [id], |r| r.get(0))?;
            let saved = dec_from_sql(saved);
            let file = self.sent_total(id)?;
            if let Some((name, total)) = file.filter(|(_, t)| (*t - saved).abs() > dec!(0.01)) {
                job.totals.push(Finding { text: format!("{}: totale {} €, ma nella fattura elettronica {} è {} €", who(), euro(saved), name, euro(total)), target: Target::Document(id) });
            } else if (totals.total - saved).abs() > dec!(0.01) {
                job.totals.push(Finding { text: format!("{}: totale salvato {} €, ricalcolato oggi {} €", who(), euro(saved), euro(totals.total)), target: Target::Document(id) });
            }
            let split = doc.vat_liability.trim() == "S" || doc.lines.iter().any(|l| l.vat.split);
            if !doc.legacy_fe && !split && !totals.tax.is_zero() && crate::split_payment_due(regime, &doc) {
                job.split.push(Finding { text: format!("{}: IVA {} €", who(), euro(totals.tax)), target: Target::Document(id) });
            }
        }
        Ok(true)
    }

    /// Nome e totale dell'ultima fattura elettronica valida di un documento.
    fn sent_total(&self, doc: i64) -> Result<Option<(String, Decimal)>> {
        let mut st = self.conn().prepare_cached("SELECT file_name, total FROM einvoices WHERE document_id = ?1 AND direction = 'OUT' AND status <> ?2 ORDER BY id DESC LIMIT 1")?;
        let mut rows = st.query(params![doc, EInvoiceStatus::Rejected.code()])?;
        Ok(match rows.next()? {
            Some(r) => Some((r.get(0)?, dec_from_sql(r.get(1)?))),
            None => None,
        })
    }

    fn check_dues(&self, since: NaiveDate) -> Result<Vec<Finding>> {
        let kinds: Vec<String> = DocKind::ALL.iter().filter(|k| k.has_due_dates()).map(|k| format!("'{}'", k.code())).collect();
        let mut st = self.conn().prepare(&format!(
            "SELECT d.id, d.net_to_pay, s.amount, s.paid, s.writeoff,
                    (SELECT GROUP_CONCAT(a.amount, ' ') FROM payment_allocations a WHERE a.due_id = s.id),
                    s.id, d.s_legacy_fe, json_extract(d.data, '$.from_receipt_id')
             FROM documents d LEFT JOIN due_dates s ON s.document_id = d.id
             WHERE d.status = 'EMESSO' AND d.year >= ?1 AND d.kind IN ({}) ORDER BY d.date, d.id",
            kinds.join(",")
        ))?;
        struct Doc {
            id: i64,
            net: Decimal,
            sum: Decimal,
            dues: usize,
            over: Decimal,
            lost: Decimal,
            skip: bool,
        }
        let mut docs: Vec<Doc> = Vec::new();
        let mut rows = st.query([since.year()])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            if docs.last().is_none_or(|d| d.id != id) {
                let skip = r.get::<_, i64>(7)? != 0 || r.get::<_, Option<i64>>(8)?.is_some();
                docs.push(Doc { id, net: dec_from_sql(r.get(1)?).abs(), sum: Decimal::ZERO, dues: 0, over: Decimal::ZERO, lost: Decimal::ZERO, skip });
            }
            let Some(d) = docs.last_mut().filter(|_| r.get::<_, Option<i64>>(6).is_ok_and(|x| x.is_some())) else { continue };
            let (amount, paid, writeoff) = (dec_from_sql(r.get(2)?), dec_from_sql(r.get(3)?), dec_from_sql(r.get(4)?));
            let recorded: Decimal = r.get::<_, Option<String>>(5)?.unwrap_or_default().split(' ').map(|a| dec_from_sql(Some(a.to_string()))).sum();
            d.dues += 1;
            d.sum += amount.abs();
            d.over += (paid + writeoff - amount.abs()).max(Decimal::ZERO);
            d.lost += (recorded - paid).max(Decimal::ZERO);
        }
        let cent = dec!(0.01);
        let mut out = Vec::new();
        for d in docs {
            let what = if d.dues == 0 && !d.skip && d.net > cent {
                format!("{} € senza scadenze: non compare fra gli importi da saldare", euro(d.net))
            } else if d.dues > 0 && (d.sum - d.net).abs() > cent {
                format!("le scadenze fanno {} €, il documento {} €", euro(d.sum), euro(d.net))
            } else if d.over > cent {
                format!("risultano pagati {} € più del dovuto", euro(d.over))
            } else if d.lost > cent {
                format!("{} € di pagamenti registrati che la scadenza non conta", euro(d.lost))
            } else {
                continue;
            };
            let doc = self.document(d.id)?;
            out.push(Finding { text: format!("{} di {}: {}", doc.title(), doc.party.display_name(), what), target: Target::Document(d.id) });
        }
        Ok(out)
    }

    fn check_purchases(&self, since: NaiveDate) -> Result<Vec<Finding>> {
        let f = DocFilter { kinds: vec![DocKind::PurchaseInvoice, DocKind::PurchaseCreditNote], from: Some(since), ..Default::default() };
        let mut groups: BTreeMap<(&str, i32, i64, String), Vec<crate::DocSummary>> = BTreeMap::new();
        for d in self.documents(&f)?.into_iter().filter(|d| d.status != DocStatus::Cancelled) {
            let n = same_number(&d.external_number);
            // senza fornitore o senza numero non si può dire
            if let Some(p) = d.party_id.filter(|_| !n.is_empty()) {
                groups.entry((d.kind.code(), d.date.year(), p, n)).or_default().push(d);
            }
        }
        let mut out = Vec::new();
        for mut g in groups.into_values().filter(|g| g.len() > 1) {
            g.sort_by_key(|d| d.id);
            let last = g[g.len() - 1].clone();
            let list: Vec<String> = g.iter().map(|d| format!("{}{} del {} ({} €)", if d.number_label.is_empty() { "senza protocollo".to_string() } else { format!("protocollo {}", d.number_label) }, if d.status == DocStatus::Draft { " in bozza" } else { "" }, day(d.date), euro(d.total))).collect();
            out.push(Finding { text: format!("{} n. {}: {}", last.party_name, last.external_number, list.join(" e ")), target: Target::Document(last.id) });
        }
        Ok(out)
    }

    fn check_incoming(&self, since: NaiveDate) -> Result<Vec<Finding>> {
        let list = self.einvoices_in(Direction::In, &[EInvoiceStatus::Registered], None)?;
        Ok(list
            .into_iter()
            .filter(|e| e.document_id.is_none() && !e.is_marked_by_hand() && !e.is_own_copy() && e.doc_date.as_str() >= date_to_sql(since).as_str())
            .map(|e| Finding { text: format!("Fattura {} di {} del {}, {} €", e.doc_number, e.party_name, e.doc_date.get(..10).map(|d| day(date_from_sql(d))).unwrap_or_default(), euro(e.total)), target: Target::EInvoice(e.id) })
            .collect())
    }

    fn check_till(&self, since: NaiveDate, today: NaiveDate) -> Result<Vec<Finding>> {
        let mut st = self.conn().prepare(
            "SELECT id, number, series, date, total, COALESCE(json_extract(data, '$.retail.rt_uncertain'), 0) FROM documents
             WHERE kind = 'BAN' AND status = 'EMESSO' AND date >= ?1 AND date < ?2 AND json_extract(data, '$.retail.rt_status') IN ('Pending', 'Failed') ORDER BY date, id",
        )?;
        let rows = st.query_map(params![date_to_sql(since), date_to_sql(today)], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, bool>(5)?)))?;
        let mut out = Vec::new();
        for r in rows {
            let (id, number, series, date, total, uncertain) = r?;
            let label = doc_label(DocKind::RetailSale, number, &series, "", date_from_sql(&date));
            out.push(Finding { text: format!("{}: {} €{}", label, euro(dec_from_sql(total)), if uncertain { ", esito incerto: guardare se il registratore l'ha emesso" } else { "" }), target: Target::Document(id) });
        }
        Ok(out)
    }

    fn check_drafts(&self, today: NaiveDate) -> Result<Vec<Finding>> {
        let kinds: Vec<String> = DocKind::ALL.iter().filter(|k| k.is_fiscal() || **k == DocKind::DeliveryNote).map(|k| format!("'{}'", k.code())).collect();
        let mut st = self.conn().prepare(&format!(
            "SELECT id FROM documents WHERE status = 'BOZZA' AND kind IN ({}) AND date < ?1 AND COALESCE(updated_at, created_at, date) < ?1
             AND NOT EXISTS (SELECT 1 FROM recurring r WHERE r.template_id = documents.id) ORDER BY date, id",
            kinds.join(",")
        ))?;
        let ids: Vec<i64> = st.query_map([date_to_sql(today - Days::new(30))], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
        let mut out = Vec::new();
        for id in ids {
            let d = self.document(id)?;
            let who = d.party.display_name();
            let total = calc::compute(&d).map(|t| t.total).unwrap_or_default();
            out.push(Finding { text: format!("{} del {}{}, {} €", d.kind.label(), day(d.date), if who.is_empty() { String::new() } else { format!(" di {}", who) }, euro(total)), target: Target::Document(id) });
        }
        Ok(out)
    }

    fn check_dates(&self, today: NaiveDate) -> Result<Vec<Finding>> {
        let mut out = Vec::new();
        let mut add = |sql: &str, limit: NaiveDate, what: &str| -> Result<()> {
            let mut st = self.conn().prepare(sql)?;
            let rows: Vec<(i64, String)> = st.query_map([date_to_sql(limit)], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
            for (id, date) in rows {
                let d = self.document(id)?;
                let when = date.get(..10).and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok()).map(day).unwrap_or(date);
                let label = if d.number.is_some() { format!("{} {}", d.kind.label(), d.number_label()) } else { format!("{} in bozza", d.kind.label()) };
                out.push(Finding { text: format!("{} di {}: {} {}", label, d.party.display_name(), what, when), target: Target::Document(id) });
            }
            Ok(())
        };
        add("SELECT id, date FROM documents WHERE status <> 'ANNULLATO' AND (date > ?1 OR date < '2000-01-01') ORDER BY date, id", today + Months::new(2), "ha la data")?;
        add(
            "SELECT s.document_id, s.date FROM due_dates s JOIN documents d ON d.id = s.document_id WHERE d.status <> 'ANNULLATO' AND (s.date > ?1 OR s.date < '2000-01-01') GROUP BY s.document_id ORDER BY s.date",
            today + Months::new(120),
            "scade il",
        )?;
        Ok(out)
    }

    fn check_parties(&self) -> Result<Vec<Finding>> {
        let mut out = Vec::new();
        for p in self.parties(&PartyFilter::default())? {
            let bad = wrong_data(&p);
            if !bad.is_empty() {
                out.push(Finding { text: format!("{}: {}", p.display_name(), bad.join(", ")), target: Target::Party(p.id) });
            }
        }
        Ok(out)
    }

    fn check_twins(&self) -> Result<Vec<Finding>> {
        let mut groups: BTreeMap<String, Vec<Party>> = BTreeMap::new();
        for p in self.parties(&PartyFilter::default())? {
            let vat = fiscal::tidy_vat(&p.vat_number);
            let key = if vat.is_empty() { p.tax_code.trim().to_uppercase() } else { format!("{} {}", p.vat_country.trim().to_uppercase(), vat) };
            if !key.is_empty() {
                groups.entry(key).or_default().push(p);
            }
        }
        let mut out = Vec::new();
        for (key, g) in groups.into_iter().filter(|(_, g)| g.len() > 1) {
            // la stessa azienda può avere una scheda da cliente e una da fornitore
            let (customers, suppliers) = (g.iter().filter(|p| p.role.is_customer()).count(), g.iter().filter(|p| p.role.is_supplier()).count());
            if customers < 2 && suppliers < 2 {
                continue;
            }
            // e un ente pubblico una per ogni ufficio
            let offices: BTreeSet<&str> = g.iter().filter(|p| p.is_pa && fiscal::codice_ufficio_pa(&p.sdi_code)).map(|p| p.sdi_code.as_str()).collect();
            if offices.len() == g.len() {
                continue;
            }
            let names: Vec<String> = g.iter().map(|p| format!("{} ({})", p.display_name(), p.code)).collect();
            // di solito la scheda di troppo è l'ultima fatta
            let last = g.iter().map(|p| p.id).max().unwrap_or_default();
            out.push(Finding { text: format!("{}: {}", key, names.join(", ")), target: Target::Party(last) });
        }
        Ok(out)
    }

    fn check_barcodes(&self) -> Result<Vec<Finding>> {
        let mut st = self.conn().prepare(
            "SELECT TRIM(barcode), id, code FROM products WHERE active = 1 AND TRIM(COALESCE(barcode, '')) <> ''
             UNION SELECT TRIM(b.barcode), p.id, p.code FROM product_barcodes b JOIN products p ON p.id = b.product_id WHERE p.active = 1 AND TRIM(b.barcode) <> ''",
        )?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
        let mut groups: BTreeMap<String, BTreeMap<i64, String>> = BTreeMap::new();
        for r in rows {
            let (barcode, id, code) = r?;
            groups.entry(barcode).or_default().insert(id, code);
        }
        Ok(groups
            .into_iter()
            .filter(|(_, g)| g.len() > 1)
            .map(|(b, g)| Finding { text: format!("{}: {}", b, g.values().cloned().collect::<Vec<_>>().join(", ")), target: Target::Product(*g.keys().next_back().unwrap()) })
            .collect())
    }

    fn check_stock(&self) -> Result<Vec<Finding>> {
        let mut bad: HashMap<i64, Decimal> = self.stock_map()?;
        bad.retain(|_, q| *q < Decimal::ZERO);
        let mut out = Vec::new();
        for p in self.products("", false)?.into_iter().filter(|p| p.manage_stock) {
            if let Some(q) = bad.get(&p.id) {
                out.push(Finding { text: format!("{} {}: {} {}", p.code, p.description, openfatt_core::money::fmt_it_trim(*q, 0, 4), p.unit), target: Target::Product(p.id) });
            }
        }
        Ok(out)
    }

    fn check_prices(&self) -> Result<Vec<Finding>> {
        Ok(self
            .products("", false)?
            .into_iter()
            .filter(|p| p.price > Decimal::ZERO && p.cost > p.price)
            .map(|p| Finding { text: format!("{} {}: prezzo {} €, costo {} €", p.code, p.description, euro(p.price), euro(p.cost)), target: Target::Product(p.id) })
            .collect())
    }
}

/// Nome di un gruppo di impostazioni, come si chiama nel programma.
fn setting_name(key: &str) -> String {
    let base = key.split(['/', ':', '.']).next().unwrap_or(key);
    let name = match base {
        "bank" => "Banca",
        "carriers" => "Vettori",
        "chart_of_accounts" => "Piano dei conti",
        "company" => "Dati dell'azienda",
        "conservation_settings" => "Conservazione",
        "enasarco" => "Contributi Enasarco",
        "fe_options" => "Opzioni della fattura elettronica",
        "forecast" => "Previsione di liquidità",
        "late_rates" => "Tassi degli interessi di mora",
        "loyalty" => "Carta fedeltà",
        "mail" => "Posta per l'invio dei documenti",
        "mail_templates" => "Testi delle email",
        "pec" => "Casella PEC",
        "print" => "Opzioni di stampa",
        "print_layouts" => "Modelli di stampa",
        "rt" => "Registratore telematico",
        "scale_barcodes" => "Codici a barre della bilancia",
        "scheduled_reports" => "Report programmati",
        "shop" | "shops" => "Negozi online",
        "signature" => "Firma digitale",
        "tax_deadlines" => "Scadenze fiscali",
        "vat" => "IVA",
        "vat_inputs" => "Dati delle liquidazioni IVA",
        _ => return format!("Impostazioni «{}»", key),
    };
    name.to_string()
}
