//! Importazione in blocco di fatture elettroniche: gli ZIP scaricati dal portale Fatture e
//! Corrispettivi (fatture e metadati insieme) e i file esportati da un altro programma.
//!
//! I file che accompagnano le fatture sono descritti solo in parte dalle specifiche: si
//! riconoscono dal contenuto, non dal nome, e quelli che non si riconoscono si contano senza
//! farne un errore.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use rusqlite::{params, OptionalExtension};
use rust_decimal::Decimal;

use openfatt_core::model::{DocKind, Document, Party, PartyRole, VatCode};
use openfatt_core::money::fmt_eur;
use openfatt_fatturapa::notify::{delivery_info, parse_notification_bytes, parse_when, NotificationKind};
use openfatt_fatturapa::{to_domain, FatturaElettronica};

use crate::einvoices::{sha256_hex, stem, InvoiceSide};
use crate::{date_to_sql, dec_from_sql, dec_to_sql, Area, Result, Store, StoreError};

/// Limiti di lettura: uno ZIP di pochi byte può dichiarare un contenuto enorme.
const MAX_FILES: usize = 100_000;
const MAX_FILE: u64 = 30 * 1024 * 1024;
const MAX_INNER_ZIP: u64 = 300 * 1024 * 1024;
const MAX_DEPTH: usize = 3;

trait Source: Read + Seek {}
impl<T: Read + Seek> Source for T {}

struct Level {
    zip: zip::ZipArchive<Box<dyn Source>>,
    next: usize,
}

/// Un file da importare, o il motivo per cui non si legge.
enum Entry {
    File(String, Vec<u8>),
    Problem(String, String),
}

/// Legge uno alla volta i file scelti dall'utente, entrando negli ZIP (anche uno dentro l'altro).
struct Reader {
    paths: VecDeque<PathBuf>,
    stack: Vec<Level>,
    read: usize,
    known: usize,
}

fn base_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

fn is_zip(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zip")
}

impl Reader {
    fn new(paths: Vec<PathBuf>) -> Reader {
        Reader { known: paths.len(), paths: paths.into(), stack: Vec::new(), read: 0 }
    }

    fn enter(&mut self, name: &str, source: Box<dyn Source>) -> Option<Entry> {
        match zip::ZipArchive::new(source) {
            Ok(zip) => {
                self.known += zip.len();
                self.stack.push(Level { zip, next: 0 });
                None
            }
            Err(e) => Some(Entry::Problem(name.to_string(), format!("ZIP non leggibile: {}", e))),
        }
    }

    fn next(&mut self) -> Option<Entry> {
        loop {
            if self.read >= MAX_FILES && (!self.stack.is_empty() || !self.paths.is_empty()) {
                self.stack.clear();
                self.paths.clear();
                return Some(Entry::Problem("ZIP".into(), format!("più di {} file: importarne una parte alla volta", MAX_FILES)));
            }
            let depth = self.stack.len();
            if let Some(level) = self.stack.last_mut() {
                if level.next >= level.zip.len() {
                    self.stack.pop();
                    continue;
                }
                let i = level.next;
                level.next += 1;
                self.read += 1;
                // un nome che non si decodifica non impedisce di leggere la fattura
                let path = level.zip.name_for_index(i).and_then(|n| n.ok()).map(|n| n.to_string()).unwrap_or_else(|| format!("file {}.xml", i + 1));
                let name = base_name(&path);
                let mut file = match level.zip.by_index(i) {
                    Ok(f) => f,
                    Err(e) => return Some(Entry::Problem(name, format!("non si legge dallo ZIP ({})", e))),
                };
                // cartelle e file che i sistemi aggiungono da soli
                if file.is_dir() || name.is_empty() || name.starts_with('.') || path.starts_with("__MACOSX") || name.eq_ignore_ascii_case("thumbs.db") {
                    continue;
                }
                let inner = is_zip(&name);
                let limit = if inner { MAX_INNER_ZIP } else { MAX_FILE };
                let mut bytes = Vec::new();
                // la dimensione dichiarata nello ZIP non fa fede: si conta quello che si legge
                if let Err(e) = (&mut file).take(limit + 1).read_to_end(&mut bytes) {
                    return Some(Entry::Problem(name, format!("non si legge dallo ZIP ({})", e)));
                }
                drop(file);
                if bytes.len() as u64 > limit {
                    return Some(Entry::Problem(name, "troppo grande per essere una fattura".into()));
                }
                if !inner {
                    return Some(Entry::File(name, bytes));
                }
                if depth >= MAX_DEPTH {
                    return Some(Entry::Problem(name, "troppi ZIP uno dentro l'altro".into()));
                }
                if let Some(p) = self.enter(&name, Box::new(std::io::Cursor::new(bytes))) {
                    return Some(p);
                }
                continue;
            }
            let path = self.paths.pop_front()?;
            self.read += 1;
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
            let file = match std::fs::File::open(&path) {
                Ok(f) => f,
                Err(e) => return Some(Entry::Problem(name, e.to_string())),
            };
            if is_zip(&name) {
                if let Some(p) = self.enter(&name, Box::new(std::io::BufReader::new(file))) {
                    return Some(p);
                }
                continue;
            }
            let mut bytes = Vec::new();
            return Some(match file.take(MAX_FILE + 1).read_to_end(&mut bytes) {
                Ok(n) if n as u64 > MAX_FILE => Entry::Problem(name, "troppo grande per essere una fattura".into()),
                Ok(_) => Entry::File(name, bytes),
                Err(e) => Entry::Problem(name, e.to_string()),
            });
        }
    }
}

/// Scelte dell'importazione in blocco.
#[derive(Debug, Clone, PartialEq)]
pub struct BulkOptions {
    /// Registra subito fra gli acquisti le fatture ricevute (altrimenti restano da registrare)
    pub register: bool,
    /// Aggiunge ai documenti le fatture emesse con un altro programma
    pub issued: bool,
    /// Le scadenze prima di questo giorno risultano già incassate o pagate
    pub settled_before: Option<NaiveDate>,
    /// Quando i file non dicono il giorno di consegna vale la data della fattura, non oggi
    pub date_from_invoice: bool,
}

impl Default for BulkOptions {
    fn default() -> Self {
        BulkOptions { register: false, issued: true, settled_before: None, date_from_invoice: true }
    }
}

/// Quello che è successo, da mostrare alla fine.
#[derive(Debug, Clone, Default)]
pub struct BulkReport {
    /// Fatture ricevute messe in archivio, e quante registrate fra gli acquisti
    pub received: usize,
    pub registered: usize,
    /// Fatture emesse con un altro programma aggiunte ai documenti
    pub issued: usize,
    /// File collegati a documenti che c'erano già (archivio importato da un altro programma)
    pub linked: usize,
    /// Clienti e fornitori nuovi
    pub parties: usize,
    pub notifications: usize,
    /// Notifiche di fatture che non sono in archivio
    pub unknown: usize,
    pub duplicates: usize,
    /// Fatture emesse lasciate fuori per scelta
    pub issued_skipped: usize,
    /// Integrazioni e autofatture preparate da questa azienda
    pub own_copies: usize,
    /// Fatture fra altre aziende
    pub strangers: usize,
    /// File che non sono fatture (PDF, metadati, elenchi)
    pub others: usize,
    /// Fatture ricevute di cui non si sa quando sono arrivate
    pub undated: usize,
    /// Prossimo numero di fattura dell'anno, se la numerazione continua da qui
    pub next_number: Option<i64>,
    pub errors: Vec<String>,
    /// Cose importate ma da controllare
    pub checks: Vec<String>,
}

impl BulkReport {
    /// Fatture che ora sono in archivio e prima non c'erano.
    pub fn added(&self) -> usize {
        self.received + self.issued + self.linked
    }

    /// Righe del riepilogo: che cosa e quante. Solo quelle con qualcosa da dire.
    pub fn rows(&self) -> Vec<(&'static str, usize)> {
        [
            ("Fatture ricevute aggiunte", self.received),
            ("di cui registrate fra gli acquisti", self.registered),
            ("Fatture emesse aggiunte ai documenti", self.issued),
            ("Fatture emesse collegate a documenti già in archivio", self.linked),
            ("Clienti e fornitori nuovi", self.parties),
            ("Notifiche SdI acquisite", self.notifications),
            ("Notifiche di fatture che non sono in archivio", self.unknown),
            ("Già in archivio, saltate", self.duplicates),
            ("Fatture emesse lasciate fuori", self.issued_skipped),
            ("Integrazioni e autofatture di questa azienda, non importate", self.own_copies),
            ("Fatture fra altre aziende, non importate", self.strangers),
            ("Altri file (metadati, elenchi, PDF)", self.others),
            ("File non letti", self.errors.len()),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .collect()
    }
}

/// Importazione in corso: si porta avanti un pezzo alla volta con [`Store::bulk_slice`].
pub struct BulkImport {
    pub options: BulkOptions,
    pub report: BulkReport,
    files: Reader,
    today: NaiveDate,
    /// Consegne lette prima della loro fattura: file -> giorno e identificativo SdI
    deliveries: HashMap<String, (Option<NaiveDateTime>, String)>,
    /// Fatture ricevute di cui non si sa ancora quando sono arrivate, con la data della fattura
    undated: HashMap<String, (i64, NaiveDate)>,
    /// Acquisti da registrare dopo aver letto tutto, quando le date di consegna si sanno
    to_register: Vec<(NaiveDate, i64)>,
    registering: Option<usize>,
    /// Anagrafiche create qui, con la data della fattura da cui vengono i dati
    created: HashMap<i64, NaiveDate>,
    parties_before: Option<i64>,
    vats: Vec<VatCode>,
    done: bool,
}

/// Chiave che un file di metadati e la sua fattura hanno in comune: le prime due parti del nome
/// SdI ("IT01234567890_00001"), o il nome intero se il file ha un altro nome.
fn key(name: &str) -> String {
    match openfatt_fatturapa::naming::parse_file_name(name) {
        Some(p) if p.code.len() >= 8 && p.code.chars().any(|c| c.is_ascii_digit()) => format!("{}{}_{}", p.country, p.code, p.progressive).to_ascii_uppercase(),
        _ => stem(name),
    }
}

/// Errori che riguardano un solo file: si annotano e si continua. Gli altri (disco pieno,
/// archivio occupato) fermano l'importazione.
fn soft<T>(r: Result<T>, name: &str, errors: &mut Vec<String>) -> Result<Option<T>> {
    match r {
        Ok(x) => Ok(Some(x)),
        Err(StoreError::Db(e)) => Err(StoreError::Db(e)),
        Err(e) => {
            errors.push(format!("{}: {}", name, e));
            Ok(None)
        }
    }
}

fn midnight(d: NaiveDate) -> NaiveDateTime {
    d.and_time(NaiveTime::MIN)
}

impl BulkImport {
    pub fn new(paths: Vec<PathBuf>, options: BulkOptions) -> BulkImport {
        BulkImport {
            options,
            report: BulkReport::default(),
            files: Reader::new(paths),
            today: crate::now().date(),
            deliveries: HashMap::new(),
            undated: HashMap::new(),
            to_register: Vec::new(),
            registering: None,
            created: HashMap::new(),
            parties_before: None,
            vats: Vec::new(),
            done: false,
        }
    }

    pub fn finished(&self) -> bool {
        self.done
    }

    /// Fatto e da fare, e che cosa si sta facendo.
    pub fn progress(&self) -> (usize, usize, &'static str) {
        match self.registering {
            Some(total) => (total - self.to_register.len(), total, "Registrazione degli acquisti"),
            None => (self.files.read, self.files.known.max(self.files.read), "Lettura dei file"),
        }
    }

    /// Un passo: un file, o un acquisto da registrare. False quando è finita.
    fn step(&mut self, s: &Store) -> Result<bool> {
        if self.done {
            return Ok(false);
        }
        if self.parties_before.is_none() {
            self.parties_before = Some(s.count_parties()?);
            self.vats = s.vat_codes()?;
        }
        if let Some(e) = self.files.next() {
            match e {
                Entry::Problem(name, text) => self.report.errors.push(format!("{}: {}", name, text)),
                Entry::File(name, bytes) => self.file(s, &name, &bytes)?,
            }
            return Ok(true);
        }
        if self.registering.is_none() {
            // dalla più vecchia: i protocolli vengono in ordine di data
            self.to_register.sort_by(|a, b| b.cmp(a));
            self.to_register.dedup();
            self.registering = Some(self.to_register.len());
        }
        if let Some((_, id)) = self.to_register.pop() {
            self.register(s, id)?;
            return Ok(true);
        }
        self.finish(s)?;
        self.done = true;
        Ok(false)
    }

    fn file(&mut self, s: &Store, name: &str, bytes: &[u8]) -> Result<()> {
        // un file firmato comincia con 0x30; il contenuto di una notifica firmata è la notifica
        let raw = if bytes.first() == Some(&0x30) { openfatt_fatturapa::p7m::extract(bytes).unwrap_or_else(|_| bytes.to_vec()) } else { bytes.to_vec() };
        if let Ok(n) = parse_notification_bytes(&raw) {
            if n.kind == NotificationKind::Metadata {
                let when = n.received_at.as_deref().or(n.delivered_at.as_deref()).and_then(parse_when);
                return self.delivered(s, if n.file_name.trim().is_empty() { name } else { &n.file_name }, when, n.sdi_id.trim());
            }
            match soft(s.apply_notification(name, &n, &raw), name, &mut self.report.errors)? {
                Some(Some(_)) => self.report.notifications += 1,
                Some(None) if s.einvoice_event_known(name)? => self.report.duplicates += 1,
                Some(None) => self.report.unknown += 1,
                None => {}
            }
            return Ok(());
        }
        match openfatt_fatturapa::read_any(bytes) {
            Ok((f, xml)) => self.invoice(s, name, bytes, &xml, &f),
            Err(e) => {
                if let Some(d) = delivery_info(&raw) {
                    let file = if d.file_name.is_empty() { name.to_string() } else { d.file_name };
                    return self.delivered(s, &file, d.received, &d.sdi_id);
                }
                if let Some(rows) = deliveries_from_list(name, bytes) {
                    self.report.others += 1;
                    for (file, when, sdi) in rows {
                        self.note(s, &file, when, &sdi)?;
                    }
                    return Ok(());
                }
                // un XML o un file firmato che non si legge è un problema, un PDF no
                let low = name.to_ascii_lowercase();
                if low.ends_with(".xml") || low.ends_with(".p7m") {
                    self.report.errors.push(format!("{}: {}", name, e));
                } else {
                    self.report.others += 1;
                }
                Ok(())
            }
        }
    }

    fn delivered(&mut self, s: &Store, file: &str, when: Option<NaiveDateTime>, sdi: &str) -> Result<()> {
        self.report.others += 1;
        self.note(s, file, when, sdi)
    }

    /// Giorno di consegna e identificativo SdI di una fattura, già importata o ancora da leggere.
    fn note(&mut self, s: &Store, file: &str, when: Option<NaiveDateTime>, sdi: &str) -> Result<()> {
        let k = key(file);
        // una consegna nel futuro non è una consegna
        let when = when.filter(|w| w.date() <= self.today);
        if let Some((id, _)) = self.undated.get(&k).copied() {
            s.set_incoming_delivery(id, when, sdi)?;
            if when.is_some() {
                self.undated.remove(&k);
            }
            return Ok(());
        }
        let e = self.deliveries.entry(k).or_default();
        if e.0.is_none() {
            e.0 = when;
        }
        if e.1.is_empty() {
            e.1 = sdi.to_string();
        }
        Ok(())
    }

    fn invoice(&mut self, s: &Store, name: &str, bytes: &[u8], xml: &[u8], f: &FatturaElettronica) -> Result<()> {
        match s.invoice_side(f)? {
            InvoiceSide::Received => self.received(s, name, bytes, xml, f),
            InvoiceSide::Issued => self.issued(s, name, bytes, xml, f),
            InvoiceSide::OwnCopy => {
                self.report.own_copies += 1;
                Ok(())
            }
            InvoiceSide::Stranger => {
                self.report.strangers += 1;
                Ok(())
            }
        }
    }

    fn received(&mut self, s: &Store, name: &str, bytes: &[u8], xml: &[u8], f: &FatturaElettronica) -> Result<()> {
        let k = key(name);
        let (when, sdi) = self.deliveries.get(&k).cloned().unwrap_or_default();
        let date = f.bodies.first().and_then(|b| b.dati_generali.documento.data).unwrap_or(self.today);
        let arrived = when.or_else(|| self.options.date_from_invoice.then(|| midnight(date.min(self.today))));
        let file = s.free_file_name("IN", name, &sha256_hex(xml))?;
        if let Some(Some(id)) = soft(s.incoming_twin(&file, xml, f), name, &mut self.report.errors)? {
            self.report.duplicates += 1;
            // importata un'altra volta ma ancora da registrare: adesso lo si chiede
            if self.options.register && s.einvoice(id)?.info.status == crate::EInvoiceStatus::Received {
                self.to_register.push((date, id));
            }
            return Ok(());
        }
        let saved = soft(s.import_incoming_at(&file, xml, (xml != bytes).then_some(bytes), f, &sdi, arrived), name, &mut self.report.errors)?;
        match saved {
            Some(Some(id)) => {
                self.report.received += 1;
                if when.is_none() {
                    // due file con lo stesso nome qualsiasi non hanno la consegna in comune
                    let k = if self.undated.contains_key(&k) { format!("{}#{}", k, id) } else { k };
                    self.undated.insert(k, (id, date));
                }
                if self.options.register {
                    self.to_register.push((date, id));
                }
            }
            Some(None) => self.report.duplicates += 1,
            None => {}
        }
        Ok(())
    }

    fn register(&mut self, s: &Store, id: i64) -> Result<()> {
        let info = s.einvoice(id)?.info;
        let label = format!("{} n. {} del {}", info.party_name, info.doc_number, NaiveDate::parse_from_str(&info.doc_date, "%Y-%m-%d").map(|d| d.format("%d/%m/%Y").to_string()).unwrap_or_default());
        let Some(docs) = soft(s.register_incoming(id), &format!("{} (resta fra quelle da registrare)", label), &mut self.report.errors)? else { return Ok(()) };
        self.report.registered += 1;
        for doc in docs {
            if let Some(day) = self.options.settled_before {
                s.settle_old_dues(doc, day)?;
            }
            for note in s.document(doc)?.internal_notes.lines().filter(|l| l.to_uppercase().starts_with("ATTENZIONE")) {
                self.report.checks.push(format!("{}: {}", label, note.split_once(':').map(|x| x.1.trim()).unwrap_or(note)));
            }
        }
        Ok(())
    }

    fn issued(&mut self, s: &Store, name: &str, bytes: &[u8], xml: &[u8], f: &FatturaElettronica) -> Result<()> {
        if !self.options.issued {
            self.report.issued_skipped += 1;
            return Ok(());
        }
        let hash = sha256_hex(xml);
        if s.outgoing_known(name, &hash)? {
            self.report.duplicates += 1;
            return Ok(());
        }
        let mut first = None;
        let (mut known, mut missing) = (false, false);
        for i in 0..f.bodies.len() {
            let d = &f.bodies[i].dati_generali.documento;
            let label = format!("Fattura n. {} del {}", d.numero.trim(), d.data.map(|x| x.format("%d/%m/%Y").to_string()).unwrap_or_default());
            let Some(doc) = to_domain::sales_document(f, i) else {
                self.report.checks.push(format!("{}: il tipo {} ({}) non è una vendita, non è stata aggiunta.", label, d.tipo_documento, openfatt_core::codes::document_type(&d.tipo_documento)));
                continue;
            };
            if let Some((id, sent)) = s.same_issued(&doc)? {
                if sent {
                    known = true;
                } else {
                    // documento importato da un archivio precedente, senza la sua fattura elettronica
                    first.get_or_insert(id);
                    self.report.linked += 1;
                }
                continue;
            }
            let Some(party) = soft(self.customer(s, &doc), &label, &mut self.report.errors)? else {
                missing = true;
                continue;
            };
            let declared = to_domain::declared_total(&f.bodies[i]);
            let Some(saved) = soft(s.add_issued(doc, &party, &self.vats), &label, &mut self.report.errors)? else {
                missing = true;
                continue;
            };
            first.get_or_insert(saved.id);
            self.report.issued += 1;
            if let Some(day) = self.options.settled_before {
                s.settle_old_dues(saved.id, day)?;
            }
            let total = openfatt_core::calc::compute(&saved).map(|t| t.total).unwrap_or_default();
            if (total - declared.abs()).abs() > Decimal::new(2, 2) {
                self.report.checks.push(format!("{} a {}: dalle righe risulta un totale di {}, nella fattura è {}.", label, saved.party.display_name(), fmt_eur(total), fmt_eur(declared)));
            }
        }
        match first {
            // una fattura del file non è entrata: il file si aggiunge quando ci sono tutte, così
            // importandolo di nuovo si riprende quella che manca
            Some(_) if missing => {}
            Some(doc) => {
                let (when, sdi) = self.deliveries.get(&key(name)).cloned().unwrap_or_default();
                let file = s.free_file_name("OUT", name, &hash)?;
                s.attach_issued(doc, &file, (xml != bytes).then_some(bytes), xml, f, &sdi, when)?;
            }
            None if known => self.report.duplicates += 1,
            None => {}
        }
        Ok(())
    }

    /// Cliente della fattura: quello già in archivio, o uno nuovo con i dati della fattura. Se in
    /// questa importazione arriva una fattura più recente, i dati nuovi valgono per l'anagrafica.
    fn customer(&mut self, s: &Store, doc: &Document) -> Result<Party> {
        let data = &doc.party;
        let Some(mut p) = s.same_party(data)? else {
            let p = s.save_party(data)?;
            self.created.insert(p.id, doc.date);
            return Ok(p);
        };
        let newer = self.created.get(&p.id).is_some_and(|d| doc.date > *d);
        if newer {
            self.created.insert(p.id, doc.date);
            let Party { address, civic, zip, city, province, country, sdi_code, pec, .. } = data.clone();
            p = Party { address, civic, zip, city, province, country, ..p };
            if !sdi_code.is_empty() || !pec.is_empty() {
                (p.sdi_code, p.pec) = (sdi_code, pec);
            }
        }
        let role = !p.role.is_customer();
        if role {
            p.role = PartyRole::Both;
        }
        if newer || role {
            p = s.save_party(&p)?;
        }
        Ok(p)
    }

    fn finish(&mut self, s: &Store) -> Result<()> {
        let r = &mut self.report;
        r.parties = (s.count_parties()? - self.parties_before.unwrap_or_default()).max(0) as usize;
        r.undated = self.undated.len();
        if self.options.date_from_invoice {
            // chi riceve a gennaio una fattura di dicembre ne detrae l'IVA nel nuovo anno
            let late = self.undated.values().filter(|(_, d)| d.year() == self.today.year() - 1 && d.month() == 12 && d.day() >= 17).count();
            if late > 0 {
                r.checks.push(format!(
                    "{} con la data dal 17 al 31 dicembre {}: {} a gennaio l'IVA si detrae nel nuovo anno. Il giorno di consegna si legge sul portale, e si indica nella fattura d'acquisto alla voce Registrazione IVA.",
                    openfatt_core::count(late, "fattura ricevuta", "fatture ricevute"),
                    self.today.year() - 1,
                    if late == 1 { "se è arrivata" } else { "se sono arrivate" }
                ));
            }
        }
        if r.issued > 0 {
            r.next_number = Some(s.next_number(DocKind::Invoice, "", self.today.year())?).filter(|n| *n > 1);
        }
        let text: Vec<String> = r.rows().iter().map(|(k, n)| format!("{}: {}", k, n)).collect();
        s.audit("archive", 0, "bulk_import", &text.join("; "))
    }
}

/// Elenco delle fatture del portale (CSV con "Nome file", "IdSdI" e "Data Consegna/presa
/// visione"): dice quando sono arrivate. None se il file non è quell'elenco.
fn deliveries_from_list(name: &str, bytes: &[u8]) -> Option<Vec<(String, Option<NaiveDateTime>, String)>> {
    let low = name.to_ascii_lowercase();
    if !low.ends_with(".csv") && !low.ends_with(".txt") {
        return None;
    }
    let rows = openfatt_interop::csv::parse_csv(&openfatt_interop::csv::decode(bytes));
    let plain = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let head: Vec<String> = rows.first()?.iter().map(|c| plain(c)).collect();
    let col = |f: &dyn Fn(&str) -> bool| head.iter().position(|h| f(h));
    let file = col(&|h| h.contains("nomefile"))?;
    let sdi = col(&|h| h.contains("idsdi") || h.contains("identificativosdi"))?;
    let when = col(&|h| h.contains("data") && (h.contains("consegna") || h.contains("presavisione")));
    let cell = |r: &[String], i: usize| r.get(i).map(|c| c.trim().to_string()).unwrap_or_default();
    Some(rows[1..].iter().filter(|r| !cell(r, file).is_empty()).map(|r| (cell(r, file), when.and_then(|w| parse_when(&cell(r, w))), cell(r, sdi))).collect())
}

/// Partite IVA che non identificano nessuno: quelle che si scrivono per i clienti esteri senza.
fn generic_id(v: &str) -> bool {
    let v = v.trim();
    v.is_empty() || v.chars().all(|c| c == '0') || v.chars().all(|c| c == '9') || v.eq_ignore_ascii_case("OO99999999999") || v.eq_ignore_ascii_case("CEE") || v.eq_ignore_ascii_case("ESTERO")
}

impl Store {
    /// Porta avanti l'importazione per il tempo indicato, in una sola transazione (scrivere
    /// una fattura alla volta su disco è molto più lento). True se c'è ancora da fare. Con un
    /// errore resta quello che è stato importato con le chiamate precedenti: ripetendo
    /// l'importazione si riprende da lì, perché le fatture già presenti si saltano.
    pub fn bulk_slice(&self, job: &mut BulkImport, budget: Duration) -> Result<bool> {
        let mut areas = vec![Area::EInvoice];
        if job.options.issued {
            areas.push(crate::kind_area(DocKind::Invoice));
        }
        if job.options.register {
            areas.push(crate::kind_area(DocKind::PurchaseInvoice));
        }
        let _g = self.need_all(&areas)?;
        let start = Instant::now();
        let tx = self.begin()?;
        let mut more = true;
        while more && start.elapsed() < budget {
            more = job.step(self)?;
        }
        tx.commit()?;
        Ok(more)
    }

    fn count_parties(&self) -> Result<i64> {
        Ok(self.conn().query_row("SELECT COUNT(*) FROM parties", [], |r| r.get(0))?)
    }

    /// Consegna di una fattura ricevuta ancora da registrare: da quel giorno si detrae l'IVA.
    fn set_incoming_delivery(&self, id: i64, when: Option<NaiveDateTime>, sdi: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE einvoices SET created_at = COALESCE(?1, created_at), sdi_id = CASE WHEN COALESCE(sdi_id, '') = '' THEN ?2 ELSE sdi_id END WHERE id = ?3 AND direction = 'IN'",
            params![when.map(|w| w.format("%Y-%m-%d %H:%M:%S").to_string()), sdi, id],
        )?;
        Ok(())
    }

    /// Nome con cui salvare un file: il suo, o con un numero in più se un'altra fattura ha già
    /// quel nome (fuori dallo SdI capita: ogni cartella ha la sua "fattura.xml"). Un nome dello
    /// SdI non si cambia: due file con lo stesso nome sono la stessa fattura.
    fn free_file_name(&self, direction: &str, name: &str, hash: &str) -> Result<String> {
        let sdi = key(name) != stem(name) || openfatt_fatturapa::naming::parse_file_name(name).is_some_and(|p| p.code.len() >= 8);
        let mut st = self.conn().prepare_cached("SELECT hash FROM einvoices WHERE direction = ?1 AND file_name = ?2")?;
        let mut taken = |n: &str| -> Result<bool> { Ok(st.query_row(params![direction, n], |r| r.get::<_, String>(0)).optional()?.is_some_and(|h| h != hash)) };
        if sdi || !taken(name)? {
            return Ok(name.to_string());
        }
        let (base, ext) = name.split_once('.').map(|(a, b)| (a, format!(".{}", b))).unwrap_or((name, String::new()));
        for i in 2.. {
            let n = format!("{} ({}){}", base, i, ext);
            if !taken(&n)? {
                return Ok(n);
            }
        }
        unreachable!()
    }

    /// Fattura emessa già in archivio, con quel file (firmato o no) o quel contenuto.
    fn outgoing_known(&self, name: &str, hash: &str) -> Result<bool> {
        let plain = name.strip_suffix(".p7m").or_else(|| name.strip_suffix(".P7M")).unwrap_or(name);
        let mut st = self.conn().prepare_cached("SELECT COUNT(*) FROM einvoices WHERE direction = 'OUT' AND (hash = ?3 OR file_name IN (?1, ?2))")?;
        // un nome qualsiasi ("fattura.xml") non basta: vale il contenuto
        let sdi = openfatt_fatturapa::naming::parse_file_name(name).is_some_and(|p| p.code.len() >= 8);
        let (plain, signed) = if sdi { (plain.to_string(), format!("{}.p7m", plain)) } else { Default::default() };
        let n: i64 = st.query_row(params![plain, signed, hash], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// Documento di vendita già emesso con quel numero, quella data e lo stesso cliente o lo
    /// stesso importo; e se ha già la sua fattura elettronica. Una nota di credito numerata a
    /// parte può avere numero e data di una fattura: non è la stessa cosa.
    fn same_issued(&self, doc: &Document) -> Result<Option<(i64, bool)>> {
        let total = openfatt_core::calc::compute(doc).map(|t| t.total).unwrap_or_default();
        let mut st = self.conn().prepare_cached(
            "SELECT d.id, d.number, TRIM(COALESCE(d.external_number, '')), d.s_legacy_fe, d.total, d.s_vat, COALESCE(json_extract(d.data, '$.party.tax_code'), ''),
                    EXISTS (SELECT 1 FROM einvoices e WHERE e.document_id = d.id AND e.direction = 'OUT' AND e.status <> 'SCARTATA')
             FROM documents d WHERE d.date = ?1 AND d.status = 'EMESSO' AND d.kind IN ('FAT', 'FAC', 'FAA', 'PAR', 'NDC', 'NDD') AND (d.kind = 'NDC') = ?2",
        )?;
        let rows = st
            .query_map(params![date_to_sql(doc.date), doc.kind.is_credit()], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, String>(2)?, r.get::<_, bool>(3)?, dec_from_sql(r.get(4)?), r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, bool>(7)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let same = |a: &str, b: &str| !generic_id(a) && a.trim().eq_ignore_ascii_case(b.trim());
        Ok(rows
            .into_iter()
            .find(|(_, number, original, legacy, t, vat, cf, _)| {
                let same_number = if *legacy && !original.is_empty() { original.eq_ignore_ascii_case(&doc.external_number) } else { number.is_some() && *number == doc.number };
                same_number && ((*t - total).abs() <= Decimal::new(5, 2) || same(&doc.party.vat_number, vat) || same(&doc.party.tax_code, cf))
            })
            .map(|r| (r.0, r.7)))
    }

    /// Cliente o fornitore con gli stessi dati fiscali. Per chi non ha un identificativo
    /// italiano valgono il paese con la partita IVA, o il nome.
    fn same_party(&self, p: &Party) -> Result<Option<Party>> {
        let italian = matches!(p.vat_country.trim().to_ascii_uppercase().as_str(), "" | "IT");
        let vat = if generic_id(&p.vat_number) { "" } else { p.vat_number.trim() };
        let cf = if generic_id(&p.tax_code) { "" } else { p.tax_code.trim() };
        if italian && !(vat.is_empty() && cf.is_empty()) {
            return self.find_party_by_tax_id(vat, cf);
        }
        let id: Option<i64> = if vat.is_empty() {
            let mut st = self.conn().prepare_cached("SELECT id FROM parties WHERE name = ?1 COLLATE NOCASE AND COALESCE(json_extract(data, '$.country'), '') = ?2 ORDER BY id LIMIT 1")?;
            st.query_row(params![p.display_name(), p.country], |r| r.get(0)).optional()?
        } else {
            let mut st = self.conn().prepare_cached("SELECT id FROM parties WHERE vat_number = ?1 AND COALESCE(json_extract(data, '$.vat_country'), '') = ?2 ORDER BY id LIMIT 1")?;
            st.query_row(params![vat.to_uppercase(), p.vat_country], |r| r.get(0)).optional()?
        };
        match id {
            Some(id) => self.party(id),
            None => Ok(None),
        }
    }

    /// Salva una fattura emessa con un altro programma: resta com'è scritta, con i dati che il
    /// cliente aveva allora. Se il suo progressivo è già di un altro documento resta senza: il
    /// numero che si vede è comunque quello della fattura.
    fn add_issued(&self, mut doc: Document, party: &Party, vats: &[VatCode]) -> Result<Document> {
        doc.party_id = Some(party.id);
        let printed = std::mem::take(&mut doc.party);
        doc.party = Party { id: party.id, code: party.code.clone(), version: party.version, ..printed };
        for l in doc.lines.iter_mut() {
            if let Some(v) = vats.iter().find(|v| v.rate == l.vat.rate && v.natura == l.vat.natura) {
                l.vat.vat_id = Some(v.id);
                if l.vat.legal_ref.trim().is_empty() {
                    l.vat.legal_ref = v.legal_ref.clone();
                }
            }
        }
        match self.import_document(&doc) {
            Err(StoreError::Invalid(e)) if doc.number.is_some() && e.contains("Numero già utilizzato") => self.import_document(&Document { number: None, series: String::new(), ..doc }),
            r => r,
        }
    }

    /// Scadenze di un documento anteriori al giorno indicato: risultano saldate il giorno in cui
    /// scadevano. Se una non lo era, dallo scadenzario si riapre.
    fn settle_old_dues(&self, doc: i64, before: NaiveDate) -> Result<()> {
        self.conn().execute("UPDATE due_dates SET paid = amount, paid_date = date WHERE document_id = ?1 AND date < ?2 AND paid = '0'", params![doc, date_to_sql(before)])?;
        Ok(())
    }

    /// Fattura elettronica di un documento emesso con un altro programma, che l'ha già trasmessa.
    #[allow(clippy::too_many_arguments)]
    fn attach_issued(&self, doc: i64, name: &str, original: Option<&[u8]>, xml: &[u8], f: &FatturaElettronica, sdi: &str, when: Option<NaiveDateTime>) -> Result<()> {
        let c = &f.header.cessionario;
        let d = &f.bodies[0].dati_generali.documento;
        let number = if f.bodies.len() > 1 { format!("{} (+{})", d.numero, f.bodies.len() - 1) } else { d.numero.clone() };
        let total: Decimal = f.bodies.iter().map(to_domain::declared_total).sum();
        let day = d.data.unwrap_or_else(|| crate::now().date());
        let when = when.unwrap_or_else(|| midnight(day)).format("%Y-%m-%d %H:%M:%S").to_string();
        self.conn().execute(
            "INSERT INTO einvoices(direction, document_id, file_name, sdi_id, status, xml, original, hash, party_name, party_vat, doc_type, doc_number, doc_date, total, created_at, sent_at, last_message)
             VALUES ('OUT', ?1, ?2, ?3, 'CONSEGNATA', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, 'Trasmessa con un altro programma')",
            params![
                doc,
                name,
                sdi,
                xml,
                original,
                sha256_hex(xml),
                c.anagrafica.display(),
                c.id_fiscale_iva.as_ref().map(|i| format!("{}{}", i.paese, i.codice)).or(c.codice_fiscale.clone()).unwrap_or_default(),
                d.tipo_documento,
                number,
                date_to_sql(day),
                dec_to_sql(total),
                when
            ],
        )?;
        self.audit("einvoice", self.conn().last_insert_rowid(), "import", name)?;
        Ok(())
    }

    /// Primo progressivo di invio libero, da `from` in poi: lo SdI scarta un file con un nome già
    /// usato, anche se l'aveva trasmesso un altro programma. `name` dà il nome del file.
    pub fn free_file_number(&self, from: u64, name: impl Fn(u64) -> String) -> Result<u64> {
        let mut st = self.conn().prepare("SELECT file_name FROM einvoices WHERE direction = 'OUT'")?;
        let used = st.query_map([], |r| r.get::<_, String>(0))?.map(|n| n.map(|n| stem(&n))).collect::<std::result::Result<std::collections::HashSet<_>, _>>()?;
        Ok((from..).find(|n| !used.contains(&stem(&name(*n)))).unwrap_or(from))
    }
}
