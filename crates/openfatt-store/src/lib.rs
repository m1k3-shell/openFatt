//! Archivio SQLite del gestionale: un file per azienda.
//!
//! Principi:
//! - ogni scrittura che tocca più tabelle avviene in una transazione;
//! - importi e quantità sono salvati come testo decimale esatto, mai in virgola mobile;
//! - le righe modificabili hanno un numero di versione: un salvataggio basato su una
//!   versione superata viene rifiutato (nessuna sovrascrittura silenziosa);
//! - le operazioni rilevanti sono registrate nel registro `audit`.

mod agenda;
mod annual;
mod agents;
mod archive;
mod bulk;
mod checkup;
mod import_easyfatt;
mod imports;
mod stats;
mod users;
mod yearend;
mod deadlines;
mod documents;
mod einvoices;
mod extras;
mod find;
mod schedule;
mod fresh;
mod flow;
mod history;
mod sdi;
mod accounting;
mod reorder;
mod credit;
mod fiscal;
mod inventory;
mod invoicing;
mod bank;
mod ledger;
mod leftover;
mod mail;
mod migrations;
mod parties;
mod pinned;
mod pricing;
mod products;
mod retail;
mod statement;
mod forecast;
mod tracking;
mod vat;
mod warehouses;

use std::path::{Path, PathBuf};
use std::str::FromStr;

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::{params, Connection, OptionalExtension};
use rust_decimal::Decimal;
use serde::{de::DeserializeOwned, Serialize};

pub use deadlines::{DeadlineSettings, TaxDeadline, TaxDuty};
pub use documents::{DocSummary, DocFilter, DdtSource, OrderProgress};
pub use invoicing::{can_deduct_down_payments, creditable_kinds, deducted_down_payment, not_for_sale, reference_number, DdtBilling, DdtBillingInfo, DeferredRun, DownPayment, PendingDdt};
pub use extras::{add_months, copy_line, intent_amount, period_text, Attachment, IntentUsage, LastPrice, ProductImport, Recurrence};
pub use annual::{region_of, AnnualVat, Quadro, Rigo, REGIONS};
pub use agenda::{AgendaItem, AgendaKind, Card, CardKind, CardMove, LoyaltySettings};
pub use bulk::{BulkImport, BulkOptions, BulkReport};
pub use checkup::{company_problems, wrong_data, Check, Checkup, Finding, Outcome, Target};
pub use archive::{conservation_manual, verify_conservation_package, AccountantPackage, ConservationPackage, ConservationRecord, ConservationSettings, PackageCheck};
pub use import_easyfatt::EasyfattImport;
pub use openfatt_fbread::Dump as EasyfattDump;
pub use imports::{FileImport, MetelImport, ShopImport};
pub use stats::{abc_classes, month_label, FlowRow, StatBy, StatRow};
pub use users::{hash_password, kind_area, verify_password, Access, Area, Grant, Session, User, SESSION_TIMEOUT_SECS};
pub use yearend::{YearCheck, YearClosure};
pub use agents::{Agent, CommissionRow, Settlement};
pub use einvoices::{EInvoice, EInvoiceEvent, EInvoiceInfo, EInvoiceStatus, Direction, InvoiceSide, PecReceipt};
pub use bank::{BankBatch, BankKind, BankSettings, BatchItem, BatchStatus, OldBatchItem};
pub use ledger::{default_account, distribute, method_text, AccountBalance, Allocation, DueRow, Foreign, NewPayment, PaymentLine, PaymentRow, COMMON_METHODS, COMPENSATION, COMPENSATION_ACCOUNT};
pub use mail::{MailKind, MailLogEntry, MailStatus, ReminderCandidate};
pub use inventory::{ga_core_count::CountRow, CountImport, InventoryApplied, InventoryLine, InventorySession, InventoryStatus, InventoryTotals};
pub use parties::PartyFilter;
pub use pinned::{PinnedNote, PIN_ENTITIES};
pub use products::{ScanHit, StockInfo, StockRow, StockState};
pub use retail::{retail_csv, CardUse, RetailDay};
pub use forecast::{merged, FlowSource, Forecast, ForecastCurve, ForecastItem, ForecastSettings, PlannedFlow, DOUBTFUL_DAYS};
pub use statement::{habits_of, OpenItem, PaymentHabits, Statement, StatementRow};
pub use tracking::{LotRow, TraceRow, LOT_UNKNOWN};
pub use warehouses::DEFAULT_WAREHOUSE;
pub use vat::{FlatVat, MarginReport, MarginRow, VatSettings};
pub use schedule::{last_closed_period, Every, ReportKind, ScheduledReport};
pub use fresh::{FreshOptions, FreshReport};
pub use flow::{source_kinds, Includable, IncludeReport};
pub use history::{document_changes, DocVersion, Restored, TrashItem, TRASH_DAYS};
pub use sdi::{SdiAction, SdiTask};
pub use accounting::{sixteenth_after, stamp_schedule, stamp_tax_code, WITHHOLDING_TAX_CODE, StampQuarter, STAMP_DEFERRAL_LIMIT, AccountKind, CategoryTotal, ChartOfAccounts, F24Item, F24Payment, F24Proposal, LedgerAccount, ReconLine, ReconMatch, OPENING, TRANSFER};
pub use reorder::{reorder_qty, ReorderLine};
pub use credit::{credit_text, CreditStatus, DueState, OpenDue, OpenPositions};
pub use fiscal::{apply_regime, flat_vat, vat_in_flat_regime, percipient_totals, propose_split, split_payment_due, split_vat, EnasarcoSettings, EnasarcoUsage, EnasarcoYear, PercipientTotal, Regime, WithholdingRow, CASH_VAT_NOTE, FLAT_NO_WITHHOLDING_NOTE};

pub use openfatt_core::model;

#[derive(Debug)]
pub enum StoreError {
    Db(rusqlite::Error),
    Json(serde_json::Error),
    /// Versione superata: un altro salvataggio è avvenuto nel frattempo.
    Conflict(String),
    /// Operazione non ammessa o dati non validi.
    Invalid(String),
    NotFound(String),
    /// Notifica dello SdI di un file diverso da quello che abbiamo, anche se il nome è lo stesso:
    /// non si applica, e riprovare non serve.
    OtherFile(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Db(e) => write!(f, "Errore archivio: {}", db_text(e)),
            StoreError::Json(e) => write!(f, "Errore dati: {}", e),
            StoreError::Conflict(s) => write!(f, "Conflitto: {}", s),
            StoreError::Invalid(s) | StoreError::OtherFile(s) => write!(f, "{}", s),
            StoreError::NotFound(s) => write!(f, "Non trovato: {}", s),
        }
    }
}
impl std::error::Error for StoreError {}

/// Gli errori del file che può incontrare chi usa il programma, in italiano e con il rimedio.
fn db_text(e: &rusqlite::Error) -> String {
    use rusqlite::ErrorCode::*;
    let why = match e.sqlite_error_code() {
        Some(DatabaseBusy | DatabaseLocked) => "è occupato da un'altra postazione o da un altro programma. Riprovare fra qualche secondo",
        Some(DatabaseCorrupt) => "il file è danneggiato. Non eliminarlo, e ripristinare l'ultima copia di sicurezza",
        Some(NotADatabase) => "il file non è un archivio di openFatt, oppure è danneggiato",
        Some(DiskFull) => "il disco è pieno. Liberare spazio e riprovare",
        Some(ReadOnly) => "il file si può solo leggere. Controllare i permessi della cartella",
        Some(CannotOpen) => "il file non si riesce ad aprire. Controllare che la cartella esista e sia raggiungibile",
        Some(SystemIoFailure) => "il disco non risponde. Se l'archivio è in rete o su un disco esterno, controllare il collegamento",
        _ => return e.to_string(),
    };
    format!("{} ({})", why, e)
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Db(e)
    }
}
impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        StoreError::Json(e)
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// Prefisso delle impostazioni che non si sono potute leggere, tenute da parte.
const UNREADABLE: &str = "illeggibile:";

/// Archivi aperti da quando il programma è partito.
static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// "€ 1.234,50", per i messaggi e il registro delle operazioni.
pub(crate) fn euro(d: Decimal) -> String {
    format!("€ {}", openfatt_core::money::fmt_it(d, 2))
}

/// "31/12/2026".
pub(crate) fn day(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}

/// Una riga del registro delle operazioni: chi ha fatto cosa e quando.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub id: i64,
    /// "AAAA-MM-GG HH:MM:SS".
    pub at: String,
    pub entity: String,
    pub entity_id: i64,
    pub action: String,
    pub details: String,
    pub user: String,
}

pub struct Store {
    conn: Connection,
    path: PathBuf,
    savepoints: std::cell::Cell<u64>,
    /// Utente collegato (vuoto senza gestione utenti)
    user: std::cell::RefCell<String>,
    /// Postazione registrata nella tabella sessions (0 = nessuna)
    session: std::cell::Cell<i64>,
    network: bool,
    /// Righe dei registri IVA già calcolate, per documento: si rifanno solo per i documenti
    /// cambiati (la chiave contiene versione e revisione del documento).
    pub(crate) vat_rows: std::cell::RefCell<std::collections::HashMap<(i64, bool), (u64, Option<openfatt_core::vat::RegisterRow>)>>,
    /// Ultime liquidazioni IVA calcolate, con la `generation` e l'anno a cui si riferiscono.
    pub(crate) liquidations: std::cell::RefCell<Option<(u64, i32, vat::Liquidations)>>,
    /// Dati dei documenti già ridotti per le statistiche, con la stessa regola.
    pub(crate) stat_docs: std::cell::RefCell<std::collections::HashMap<i64, (u64, std::sync::Arc<stats::StatDoc>)>>,
    /// Tentativi di accesso sbagliati di fila e fine dell'attesa obbligatoria.
    pub(crate) login_failures: std::cell::Cell<(u32, Option<std::time::Instant>)>,
    /// Utente collegato con i suoi permessi: ogni modifica controlla l'area (vedi `need`).
    pub(crate) logged: std::cell::RefCell<Option<User>>,
    /// Operazioni autorizzate in corso: quelle annidate non si ricontrollano.
    pub(crate) granted: std::cell::Cell<u32>,
    /// Record che sta tornando dal cestino: riprende il suo numero interno (vedi `history`).
    pub(crate) restoring: std::cell::Cell<Option<(&'static str, i64)>>,
    /// Trigger e viste estranei tolti all'apertura (vedi `migrations::repair_schema`).
    schema_repairs: Vec<String>,
    /// Modifiche in sospeso di un altro archivio messe da parte all'apertura (vedi `leftover`).
    set_aside: Option<PathBuf>,
    /// Numero d'ordine di questa apertura: due archivi (o due aperture dello stesso) non hanno
    /// mai la stessa `generation`, quindi gli elenchi in memoria dell'uno non valgono per l'altro.
    serial: u64,
}

/// Un archivio su una cartella di rete (\\server\cartella o unità di rete) non può usare
/// il registro WAL di SQLite, che richiede memoria condivisa sullo stesso computer.
pub fn is_network_path(p: &Path) -> bool {
    let s = p.to_string_lossy();
    if s.starts_with("\\\\") || s.starts_with("//") {
        return !s.starts_with("\\\\?\\") || s.to_uppercase().starts_with("\\\\?\\UNC\\");
    }
    #[cfg(windows)]
    {
        if let Some(c) = s.chars().next() {
            if s.chars().nth(1) == Some(':') && c.is_ascii_alphabetic() {
                return windows_drive_is_remote(c);
            }
        }
    }
    false
}

#[cfg(windows)]
fn windows_drive_is_remote(letter: char) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_REMOTE: u32 = 4;
    let root: Vec<u16> = format!("{}:\\", letter).encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

/// Transazione annidabile: se non confermata viene annullata. Quella esterna prende subito il
/// diritto di scrivere, così due postazioni non calcolano lo stesso numero o lo stesso saldo da
/// dati che l'altra sta cambiando; quelle interne sono punti di salvataggio.
pub(crate) struct Tx<'a> {
    conn: &'a Connection,
    /// Nome del punto di salvataggio; vuoto per la transazione esterna.
    name: Option<String>,
    done: bool,
}

impl<'a> Tx<'a> {
    pub(crate) fn commit(mut self) -> Result<()> {
        match &self.name {
            Some(n) => self.conn.execute_batch(&format!("RELEASE {}", n))?,
            None => self.conn.execute_batch("COMMIT")?,
        }
        self.done = true;
        Ok(())
    }
}

impl<'a> Drop for Tx<'a> {
    fn drop(&mut self) {
        if !self.done {
            let _ = match &self.name {
                Some(n) => self.conn.execute_batch(&format!("ROLLBACK TO {0}; RELEASE {0}", n)),
                None => self.conn.execute_batch("ROLLBACK"),
            };
        }
    }
}

pub(crate) fn dec_to_sql(d: Decimal) -> String {
    d.normalize().to_string()
}

pub(crate) fn dec_from_sql(s: Option<String>) -> Decimal {
    s.and_then(|v| Decimal::from_str(&v).ok()).unwrap_or_default()
}

pub(crate) fn date_to_sql(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

pub(crate) fn date_from_sql(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s.get(..10).unwrap_or(s), "%Y-%m-%d").unwrap_or_else(|_| NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
}

pub(crate) fn now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

pub(crate) fn now_sql() -> String {
    now().format("%Y-%m-%d %H:%M:%S").to_string()
}

impl Store {
    /// Apre (o crea) l'archivio e applica le migrazioni.
    pub fn open(path: impl AsRef<Path>) -> Result<Store> {
        let path = path.as_ref().to_path_buf();
        let foreign = leftover::set_aside_foreign(&path)?;
        let conn = Connection::open(&path)?;
        let mut s = Self::init(conn, path)?;
        if let Some(p) = &foreign {
            s.audit("archive", 0, "set_aside", &p.to_string_lossy())?;
        }
        s.set_aside = foreign;
        Ok(s)
    }

    /// File in cui si sono messe da parte, aprendo, le modifiche in sospeso di un altro archivio
    /// (da segnalare all'utente).
    pub fn set_aside(&self) -> Option<&Path> {
        self.set_aside.as_deref()
    }

    /// Trigger e viste estranei o modificati tolti all'apertura (da segnalare all'utente).
    pub fn schema_repairs(&self) -> &[String] {
        &self.schema_repairs
    }

    /// Archivio in memoria, per i test.
    pub fn open_in_memory() -> Result<Store> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn, PathBuf::from(":memory:"))
    }

    fn init(conn: Connection, path: PathBuf) -> Result<Store> {
        let network = is_network_path(&path) || std::env::var_os("OPENFATT_NETWORK").is_some();
        // se l'apertura non riesce il file resta com'era: chiudendo non ci si riporta niente
        let _ = conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
        conn.pragma_update(None, "foreign_keys", "ON")?;
        if network {
            // in rete: registro classico, scritture sincronizzate, attese più lunghe
            conn.pragma_update(None, "journal_mode", "DELETE")?;
            conn.pragma_update(None, "synchronous", "FULL")?;
            conn.busy_timeout(std::time::Duration::from_secs(30))?;
        } else {
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "synchronous", "NORMAL")?;
            conn.busy_timeout(std::time::Duration::from_secs(10))?;
        }
        conn.pragma_update(None, "cache_size", -32000)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        find::register(&conn)?;
        if !network {
            // lettura del file mappata in memoria: con archivi grandi gli elenchi sono più veloci
            // (non su cartelle di rete, dove non è affidabile)
            let _ = conn.query_row("PRAGMA mmap_size = 268435456", [], |_| Ok(()));
        }
        let mut s = Store { conn, path, savepoints: std::cell::Cell::new(0), user: Default::default(), session: Default::default(), network, vat_rows: Default::default(), liquidations: Default::default(), stat_docs: Default::default(), login_failures: Default::default(), logged: Default::default(), granted: Default::default(), restoring: Default::default(), schema_repairs: Vec::new(), set_aside: None, serial: OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) };
        // un archivio può arrivare da fuori: SQLite in modalità difensiva (niente modifiche
        // dirette allo schema) e senza fiducia nelle funzioni chiamate da trigger e viste
        let _ = s.conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true);
        let _ = s.conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false);
        migrations::migrate(&mut s.conn)?;
        s.schema_repairs = migrations::repair_schema(&mut s.conn)?;
        if !s.schema_repairs.is_empty() {
            s.audit("schema", 0, "repair", &s.schema_repairs.join(", "))?;
        }
        s.seed_defaults()?;
        s.seed_warehouses()?;
        s.purge_trash()?;
        let _ = s.conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false);
        Ok(s)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Archivio aperto da una cartella di rete.
    pub fn is_network(&self) -> bool {
        self.network
    }

    /// Contatore che cambia a ogni modifica dell'archivio, anche da altre postazioni:
    /// le schermate lo usano per sapere quando rileggere gli elenchi.
    pub fn generation(&self) -> u64 {
        let other: i64 = self.conn.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap_or(0);
        (self.serial << 48) ^ self.conn.total_changes().wrapping_mul(1_000_003).wrapping_add(other as u64)
    }

    /// Dimensione del file dell'archivio in byte.
    pub fn file_size(&self) -> u64 {
        std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0)
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Esegue più operazioni in un'unica transazione (importazioni massive): tutto o niente.
    pub fn with_transaction<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let tx = self.begin()?;
        let r = f()?;
        tx.commit()?;
        Ok(r)
    }

    pub(crate) fn begin(&self) -> Result<Tx<'_>> {
        if self.conn.is_autocommit() {
            self.conn.execute_batch("BEGIN IMMEDIATE")?;
            return Ok(Tx { conn: &self.conn, name: None, done: false });
        }
        let n = self.savepoints.get() + 1;
        self.savepoints.set(n);
        let name = format!("sp_{}", n);
        self.conn.execute_batch(&format!("SAVEPOINT {}", name))?;
        Ok(Tx { conn: &self.conn, name: Some(name), done: false })
    }

    // ------------------------------------------------------------------
    // Impostazioni
    // ------------------------------------------------------------------

    pub fn get_setting<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let v: Option<String> = self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
        match v {
            Some(s) => match serde_json::from_str(&s) {
                Ok(v) => Ok(v),
                Err(_) => {
                    // illeggibile (file rovinato, o scritto da un'altra versione): si riparte da
                    // quella iniziale, ma il testo resta da parte e il prossimo salvataggio non
                    // lo cancella
                    self.conn.execute("INSERT OR IGNORE INTO settings(key, value) VALUES (?1, ?2)", params![format!("{}{}", UNREADABLE, key), s])?;
                    Ok(T::default())
                }
            },
            None => Ok(T::default()),
        }
    }

    /// Impostazioni trovate illeggibili e messe da parte.
    pub fn unreadable_settings(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT substr(key, ?2) FROM settings WHERE key LIKE ?1 || '%' ORDER BY key")?;
        let rows = st.query_map(params![UNREADABLE, UNREADABLE.chars().count() as i64 + 1], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let _g = match users::setting_area(key) {
            Some(a) => Some(self.need(a)?),
            None => None,
        };
        let s = serde_json::to_string(value)?;
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, s],
        )?;
        self.audit("settings", 0, "update", key)?;
        Ok(())
    }

    /// Preferenze personali dell'utente collegato (aspetto dell'interfaccia, scrivania,
    /// post-it): ogni utente ha le sue; senza utenti valgono per tutto l'archivio.
    pub fn user_pref<T: DeserializeOwned + Default>(&self, name: &str) -> Result<T> {
        self.get_setting(&self.pref_key(name))
    }

    /// Salva una preferenza personale. Non entra nel registro delle modifiche: è
    /// l'aspetto del programma, non un dato dell'azienda.
    pub fn set_user_pref<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        let s = serde_json::to_string(value)?;
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![self.pref_key(name), s],
        )?;
        Ok(())
    }

    fn pref_key(&self, name: &str) -> String {
        let u = self.current_user();
        if u.is_empty() {
            format!("pref:{}", name)
        } else {
            format!("pref:{}:{}", name, u.to_lowercase())
        }
    }

    pub fn company(&self) -> Result<model::Company> {
        self.get_setting("company")
    }

    pub fn set_company(&self, c: &model::Company) -> Result<()> {
        self.set_setting("company", &model::Company { vat_number: openfatt_core::fiscal::tidy_vat(&c.vat_number), ..c.clone() })
    }

    /// Logo dell'azienda (immagine JPEG o PNG) salvato nell'archivio.
    pub fn logo(&self) -> Result<Option<Vec<u8>>> {
        use base64::Engine;
        let v: String = self.get_setting("logo")?;
        if v.is_empty() {
            return Ok(None);
        }
        Ok(base64::engine::general_purpose::STANDARD.decode(v).ok())
    }

    pub fn set_logo(&self, data: Option<&[u8]>) -> Result<()> {
        use base64::Engine;
        if let Some(d) = data {
            if d.len() > 2 * 1024 * 1024 {
                return Err(StoreError::Invalid("Il logo supera i 2 MB: usare un'immagine più leggera".into()));
            }
        }
        let v = data.map(|d| base64::engine::general_purpose::STANDARD.encode(d)).unwrap_or_default();
        self.set_setting("logo", &v)
    }

    // ------------------------------------------------------------------
    // Contatori e registro
    // ------------------------------------------------------------------

    /// Incrementa e restituisce un contatore (es. progressivo invio SdI).
    pub fn next_counter(&self, name: &str) -> Result<u64> {
        self.conn.execute(
            "INSERT INTO counters(name, value) VALUES (?1, 1) ON CONFLICT(name) DO UPDATE SET value = value + 1",
            [name],
        )?;
        let v: i64 = self.conn.query_row("SELECT value FROM counters WHERE name = ?1", [name], |r| r.get(0))?;
        Ok(v as u64)
    }

    pub fn peek_counter(&self, name: &str) -> Result<u64> {
        let v: Option<i64> = self.conn.query_row("SELECT value FROM counters WHERE name = ?1", [name], |r| r.get(0)).optional()?;
        Ok(v.unwrap_or(0) as u64)
    }

    pub fn set_counter(&self, name: &str, value: u64) -> Result<()> {
        let _g = self.need(crate::Area::Settings)?;
        self.conn.execute(
            "INSERT INTO counters(name, value) VALUES (?1, ?2) ON CONFLICT(name) DO UPDATE SET value = excluded.value",
            params![name, value as i64],
        )?;
        Ok(())
    }

    /// Un testo letto da una sola riga dell'archivio (per il registro delle operazioni); vuoto se
    /// non c'è.
    pub(crate) fn text_of(&self, sql: &str, id: i64) -> String {
        self.conn.query_row(sql, [id], |r| r.get::<_, Option<String>>(0)).ok().flatten().unwrap_or_default()
    }

    /// Il cliente, l'articolo o il documento a cui è legata una voce del registro.
    pub(crate) fn owner_name(&self, entity: &str, id: i64) -> String {
        match entity {
            "party" => self.party(id).ok().flatten().map(|p| p.display_name()),
            "product" => self.product(id).ok().flatten().map(|p| p.code),
            "document" => self.document(id).ok().map(|d| d.title()),
            _ => None,
        }
        .unwrap_or_default()
    }

    pub(crate) fn audit(&self, entity: &str, id: i64, action: &str, details: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO audit(ts, entity, entity_id, action, details, user) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![now_sql(), entity, id, action, details, self.user.borrow().as_str()],
        )?;
        Ok(())
    }

    /// Ultime operazioni registrate (più recenti prima).
    pub fn audit_log(&self, limit: usize) -> Result<Vec<AuditEntry>> {
        let mut st = self.conn.prepare("SELECT id, ts, entity, entity_id, action, details, user FROM audit ORDER BY id DESC LIMIT ?1")?;
        let rows = st.query_map([limit as i64], |r| Ok(AuditEntry { id: r.get(0)?, at: r.get(1)?, entity: r.get(2)?, entity_id: r.get(3)?, action: r.get(4)?, details: r.get(5)?, user: r.get(6)? }))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    // ------------------------------------------------------------------
    // Backup
    // ------------------------------------------------------------------

    /// Copia coerente dell'archivio (anche mentre è in uso) in un nuovo file.
    pub fn backup_to(&self, dest: impl AsRef<Path>) -> Result<()> {
        let dest = dest.as_ref();
        if dest.exists() {
            std::fs::remove_file(dest).map_err(|e| StoreError::Invalid(format!("Impossibile sovrascrivere {}: {}", dest.display(), e)))?;
        }
        self.conn.execute("VACUUM INTO ?1", [dest.to_string_lossy().to_string()])?;
        self.audit("archive", 0, "backup", &dest.to_string_lossy())?;
        Ok(())
    }

    /// Controllo di integrità del file.
    pub fn integrity_check(&self) -> Result<String> {
        let s: String = self.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        Ok(s)
    }

    // ------------------------------------------------------------------
    // Tabelle: aliquote IVA e pagamenti
    // ------------------------------------------------------------------

    fn seed_defaults(&mut self) -> Result<()> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM vat_codes", [], |r| r.get(0))?;
        if n == 0 {
            let d = |code: &str, desc: &str, rate: i64, natura: Option<&str>, rif: &str| model::VatCode {
                id: 0,
                code: code.into(),
                description: desc.into(),
                rate: Decimal::from(rate),
                natura: natura.map(|s| s.to_string()),
                legal_ref: rif.into(),
                active: true,
                split_payment: false,
            };
            let list = vec![
                d("22", "IVA 22%", 22, None, ""),
                d("10", "IVA 10%", 10, None, ""),
                d("5", "IVA 5%", 5, None, ""),
                d("4", "IVA 4%", 4, None, ""),
                d("N1", "Escluso art. 15", 0, Some("N1"), "Escluso art. 15 DPR 633/72"),
                d("N2.1", "Non soggetto artt. 7-7septies", 0, Some("N2.1"), "Non soggetto art. 7-ter DPR 633/72"),
                d("N2.2", "Non soggetto - forfettario/altri casi", 0, Some("N2.2"), "Operazione senza applicazione dell'IVA ai sensi dell'art. 1 c. 54-89 L. 190/2014"),
                d("N3.1", "Non imponibile esportazione", 0, Some("N3.1"), "Non imponibile art. 8 c. 1 DPR 633/72"),
                d("N3.2", "Non imponibile cessione intra UE", 0, Some("N3.2"), "Non imponibile art. 41 DL 331/93"),
                d("N3.5", "Non imponibile dichiarazione d'intento", 0, Some("N3.5"), "Non imponibile art. 8 c. 1 lett. c DPR 633/72"),
                d("N4", "Esente art. 10", 0, Some("N4"), "Esente art. 10 DPR 633/72"),
                d("N5", "Regime del margine", 0, Some("N5"), "Regime del margine art. 36 DL 41/95"),
                d("N6.3", "Reverse charge subappalto edile", 0, Some("N6.3"), "Inversione contabile art. 17 c. 6 lett. a DPR 633/72"),
                d("N6.7", "Reverse charge comparto edile", 0, Some("N6.7"), "Inversione contabile art. 17 c. 6 lett. a-ter DPR 633/72"),
                d("N6.9", "Reverse charge altri casi", 0, Some("N6.9"), "Inversione contabile art. 17 DPR 633/72"),
                d("N7", "IVA assolta in altro Stato UE", 0, Some("N7"), "IVA assolta in altro Stato UE"),
            ];
            let split = |code: &str, rate: i64| model::VatCode {
                id: 0,
                code: code.into(),
                description: format!("Imponibile {}% con scissione dei pagamenti", rate),
                rate: Decimal::from(rate),
                natura: None,
                legal_ref: "Scissione dei pagamenti art. 17-ter DPR 633/72".into(),
                active: true,
                split_payment: true,
            };
            let list: Vec<model::VatCode> = list.into_iter().chain([split("22sp", 22), split("10sp", 10), split("5sp", 5), split("4sp", 4)]).collect();
            for v in list {
                self.save_vat_code(&v)?;
            }
        }
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM payment_methods", [], |r| r.get(0))?;
        if n == 0 {
            use model::{Installment, PaymentMethod};
            let one = |days: u32, eom: bool| Installment { days, end_of_month: eom, extra_days: 0, percent: Decimal::ONE_HUNDRED };
            let list = vec![
                PaymentMethod { id: 0, name: "Rimessa diretta".into(), mp_code: "MP01".into(), installments: vec![one(0, false)], show_iban: false, active: true },
                PaymentMethod { id: 0, name: "Bonifico vista fattura".into(), mp_code: "MP05".into(), installments: vec![one(0, false)], show_iban: true, active: true },
                PaymentMethod { id: 0, name: "Bonifico 30 gg d.f.".into(), mp_code: "MP05".into(), installments: vec![one(30, false)], show_iban: true, active: true },
                PaymentMethod { id: 0, name: "Bonifico 30 gg d.f. f.m.".into(), mp_code: "MP05".into(), installments: vec![one(30, true)], show_iban: true, active: true },
                PaymentMethod {
                    id: 0,
                    name: "RiBa 30-60 gg d.f. f.m.".into(),
                    mp_code: "MP12".into(),
                    installments: vec![
                        Installment { days: 30, end_of_month: true, extra_days: 0, percent: Decimal::from(50) },
                        Installment { days: 60, end_of_month: true, extra_days: 0, percent: Decimal::from(50) },
                    ],
                    show_iban: false,
                    active: true,
                },
                PaymentMethod { id: 0, name: "SDD 30 gg d.f. f.m.".into(), mp_code: "MP19".into(), installments: vec![one(30, true)], show_iban: false, active: true },
                PaymentMethod { id: 0, name: "Carta di pagamento".into(), mp_code: "MP08".into(), installments: vec![one(0, false)], show_iban: false, active: true },
                PaymentMethod { id: 0, name: "Contanti".into(), mp_code: "MP01".into(), installments: vec![one(0, false)], show_iban: false, active: true },
            ];
            for p in list {
                self.save_payment_method(&p)?;
            }
        }
        Ok(())
    }

    pub fn vat_codes(&self) -> Result<Vec<model::VatCode>> {
        let mut st = self.conn.prepare("SELECT id, data FROM vat_codes ORDER BY id")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, data) = row?;
            let mut v: model::VatCode = serde_json::from_str(&data)?;
            v.id = id;
            out.push(v);
        }
        Ok(out)
    }

    pub fn vat_code(&self, id: i64) -> Result<Option<model::VatCode>> {
        Ok(self.vat_codes()?.into_iter().find(|v| v.id == id))
    }

    pub fn save_vat_code(&self, v: &model::VatCode) -> Result<i64> {
        let _g = self.need(crate::Area::Settings)?;
        if v.code.trim().is_empty() {
            return Err(StoreError::Invalid("Codice aliquota obbligatorio".into()));
        }
        if v.rate.is_zero() && v.natura.as_deref().unwrap_or("").is_empty() {
            return Err(StoreError::Invalid("Un'aliquota zero richiede la natura dell'operazione".into()));
        }
        if !v.rate.is_zero() && v.natura.as_deref().map(|n| !n.is_empty()).unwrap_or(false) {
            return Err(StoreError::Invalid("La natura si indica solo con aliquota zero".into()));
        }
        let data = serde_json::to_string(v)?;
        if v.id == 0 {
            self.conn.execute("INSERT INTO vat_codes(code, data) VALUES (?1, ?2)", params![v.code.trim(), data])?;
            Ok(self.conn.last_insert_rowid())
        } else {
            self.conn.execute("UPDATE vat_codes SET code = ?1, data = ?2 WHERE id = ?3", params![v.code.trim(), data, v.id])?;
            Ok(v.id)
        }
    }

    pub fn delete_vat_code(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::Settings)?;
        let (products, parties): (i64, i64) = self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM products WHERE json_extract(data, '$.vat_id') = ?1), (SELECT COUNT(*) FROM parties WHERE json_extract(data, '$.default_vat_id') = ?1)",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if products + parties > 0 {
            return Err(StoreError::Invalid(format!("L'aliquota è usata da {} e {}: si può solo disattivare", openfatt_core::count(products as usize, "articolo", "articoli"), openfatt_core::count(parties as usize, "cliente o fornitore", "clienti o fornitori"))));
        }
        self.conn.execute("DELETE FROM vat_codes WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn payment_methods(&self) -> Result<Vec<model::PaymentMethod>> {
        let mut st = self.conn.prepare("SELECT id, data FROM payment_methods ORDER BY name")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, data) = row?;
            let mut p: model::PaymentMethod = serde_json::from_str(&data)?;
            p.id = id;
            out.push(p);
        }
        Ok(out)
    }

    pub fn payment_method(&self, id: i64) -> Result<Option<model::PaymentMethod>> {
        Ok(self.payment_methods()?.into_iter().find(|p| p.id == id))
    }

    pub fn save_payment_method(&self, p: &model::PaymentMethod) -> Result<i64> {
        let _g = self.need(crate::Area::Settings)?;
        if p.name.trim().is_empty() {
            return Err(StoreError::Invalid("Nome del pagamento obbligatorio".into()));
        }
        let total: Decimal = p.installments.iter().map(|i| i.percent).sum();
        if !p.installments.is_empty() && total != Decimal::ONE_HUNDRED {
            return Err(StoreError::Invalid(format!("Le percentuali delle rate devono sommare a 100 (ora {})", total)));
        }
        let data = serde_json::to_string(p)?;
        if p.id == 0 {
            let tx = self.begin()?;
            let id = self.new_row_id("payment_methods")?;
            self.conn.execute("INSERT INTO payment_methods(id, name, data) VALUES (?1, ?2, ?3)", params![id, p.name.trim(), data])?;
            tx.commit()?;
            Ok(id)
        } else {
            self.conn.execute("UPDATE payment_methods SET name = ?1, data = ?2 WHERE id = ?3", params![p.name.trim(), data, p.id])?;
            Ok(p.id)
        }
    }

    pub fn delete_payment_method(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::Settings)?;
        // senza la condizione di pagamento un documento risalvato perderebbe le sue scadenze
        let (docs, parties): (i64, i64) = self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM documents WHERE json_extract(data, '$.payment_id') = ?1), (SELECT COUNT(*) FROM parties WHERE json_extract(data, '$.default_payment_id') = ?1)",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if docs + parties > 0 {
            return Err(StoreError::Invalid(format!("Il pagamento è usato in {} e da {}: si può solo disattivare", openfatt_core::count(docs as usize, "documento", "documenti"), openfatt_core::count(parties as usize, "cliente o fornitore", "clienti o fornitori"))));
        }
        self.conn.execute("DELETE FROM payment_methods WHERE id = ?1", [id])?;
        self.retire_row_id("payment_methods", id)
    }
}

/// Tabelle contate nelle copie di sicurezza.
const SNAPSHOT_TABLES: [&str; 5] = ["documents", "parties", "products", "due_dates", "attachments"];

/// Controlla che un file sia un archivio integro e ne restituisce i conteggi principali.
pub fn check_archive(path: &Path) -> Result<std::collections::BTreeMap<String, i64>> {
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI)?;
    let check: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(StoreError::Invalid(format!("integrità: {}", check)));
    }
    let mut out = std::collections::BTreeMap::new();
    for t in SNAPSHOT_TABLES {
        let n: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {}", t), [], |r| r.get(0))?;
        out.insert(t.to_string(), n);
    }
    Ok(out)
}

/// Istantanea coerente di un archivio, anche in uso: con una connessione propria, quindi
/// si può fare da un'altra attività. La copia viene controllata prima di restituirla.
pub fn snapshot_archive(source: &Path, dest: &Path) -> Result<std::collections::BTreeMap<String, i64>> {
    if dest.exists() {
        std::fs::remove_file(dest).map_err(|e| StoreError::Invalid(e.to_string()))?;
    }
    let c = Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_URI)?;
    c.busy_timeout(std::time::Duration::from_secs(60))?;
    c.execute("VACUUM INTO ?1", [dest.to_string_lossy().to_string()])?;
    drop(c);
    let counts = check_archive(dest);
    if counts.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    counts
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_archivio;
#[cfg(test)]
mod tests_blocco;
#[cfg(test)]
mod tests_controllo;
#[cfg(test)]
mod tests_fisco;
#[cfg(test)]
mod tests_ricerca;
#[cfg(test)]
mod tests_ricevute;
