//! Decisioni di sicurezza di questo computer, tenute fuori dall'archivio condiviso.
//!
//! In rete il file `.gadb` deve essere scrivibile da tutte le postazioni: chiunque abbia
//! accesso alla cartella può cambiarlo anche senza openFatt. Per questo nessun valore
//! dell'archivio basta, da solo, a far partire un programma su questo PC, a scrivere file in
//! una cartella qualsiasi o a mandare una password a un server: la decisione va confermata
//! qui e resta in `%APPDATA%\openFatt\postazione.json`.
//!
//! - **registratore di cassa**: configurazione del driver e impronta dell'eseguibile;
//! - **cartelle dei report programmati**;
//! - **server** con cui è stata usata ogni password salvata (PEC, email);
//! - minuti di inattività prima del blocco.
//!
//! Le postazioni già in uso prima di queste protezioni accettano una volta sola, per
//! ciascuna categoria, quello che trovano al primo controllo: il giorno dopo l'aggiornamento
//! le casse continuano a emettere scontrini. Un PC nuovo invece chiede sempre conferma.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Local {
    /// Impronte autorizzate: "registratore" → impronta, "report:<cartella>" → "ok".
    approved: BTreeMap<String, String>,
    /// Server con cui è stata usata ogni password salvata (chiave della credenziale → server).
    servers: BTreeMap<String, String>,
    /// Minuti di inattività prima del blocco (assente: 15; 0: mai).
    lock_minutes: Option<u32>,
    /// Postazione già in uso prima di queste protezioni.
    legacy: bool,
    /// Categorie per cui la fiducia al primo uso è già stata data.
    migrated: BTreeSet<String>,
}

/// Cartella delle preferenze (sostituibile nei test).
fn dir() -> PathBuf {
    #[cfg(test)]
    {
        // nei test mai le preferenze vere del PC
        return TEST_DIR.with(|d| d.borrow().clone()).unwrap_or_else(|| std::env::temp_dir().join(format!("openfatt-test-postazione-{}", std::process::id())));
    }
    #[allow(unreachable_code)]
    crate::config::config_dir()
}

#[cfg(test)]
thread_local! {
    static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Nei test: preferenze in una cartella propria.
#[cfg(test)]
pub fn use_dir_for_tests(d: &Path) {
    TEST_DIR.with(|x| *x.borrow_mut() = Some(d.to_path_buf()));
}

fn path() -> PathBuf {
    dir().join("postazione.json")
}

/// Da chiamare per prima cosa all'avvio, prima che il programma scriva le sue preferenze:
/// se il programma era già in uso su questo PC (c'è `config.json`), le configurazioni attuali
/// si accetteranno una volta; su un PC nuovo invece si chiede sempre conferma.
pub fn init() {
    if !path().exists() {
        save(&Local { legacy: dir().join("config.json").exists(), ..Default::default() });
    }
}

fn load() -> Local {
    match std::fs::read(path()) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
        // file mancante o illeggibile: nessuna fiducia al primo uso
        Err(_) => Local::default(),
    }
}

fn save(l: &Local) {
    let _ = std::fs::create_dir_all(dir());
    if let Ok(b) = serde_json::to_vec_pretty(l) {
        let _ = std::fs::write(path(), b);
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{:02x}", b)).collect()
}

fn file_hash(p: &Path) -> Option<String> {
    std::fs::read(p).ok().map(|b| sha256_hex(&b))
}

/// Fiducia al primo uso per una postazione già in uso: vera una volta sola per categoria.
fn first_use(l: &mut Local, category: &str) -> bool {
    if l.legacy && !l.migrated.contains(category) {
        l.migrated.insert(category.to_string());
        true
    } else {
        false
    }
}

// ---------------------------------------------------------------------------
// Registratore di cassa
// ---------------------------------------------------------------------------

/// Impronta del collegamento al registratore: tutta la configurazione del driver e, per
/// l'adattatore, il contenuto dell'eseguibile (un programma sostituito non vale più).
pub fn driver_fingerprint(driver: &openfatt_pos::Driver) -> String {
    let mut text = serde_json::to_string(driver).unwrap_or_default();
    if let openfatt_pos::Driver::IniAdapter { exe, .. } = driver {
        text.push('\n');
        text.push_str(&file_hash(Path::new(exe.trim())).unwrap_or_else(|| "file mancante".into()));
    }
    sha256_hex(text.as_bytes())
}

/// Driver da autorizzare: avviano un programma (adattatore), scrivono file in un percorso
/// scelto (modelli, simulatore fuori dalla cartella dei documenti: una cartella di rete
/// estranea riceverebbe ogni vendita) o mandano le vendite a un indirizzo di rete (Epson).
pub fn driver_needs_approval(driver: &openfatt_pos::Driver) -> bool {
    match driver {
        openfatt_pos::Driver::Manual => false,
        openfatt_pos::Driver::Simulator { folder } => {
            let f = folder.trim().replace('/', "\\").to_lowercase();
            let docs = crate::config::documents_dir().display().to_string().replace('/', "\\").to_lowercase();
            !(f.starts_with(&docs) && !f.contains("..") && !f.starts_with("\\\\"))
        }
        _ => true,
    }
}

/// Il collegamento al registratore è autorizzato su questo computer?
pub fn driver_approved(driver: &openfatt_pos::Driver) -> Result<(), String> {
    if !driver_needs_approval(driver) {
        return Ok(());
    }
    let fp = driver_fingerprint(driver);
    let mut l = load();
    if l.approved.get("registratore") == Some(&fp) {
        return Ok(());
    }
    if first_use(&mut l, "registratore") {
        l.approved.insert("registratore".into(), fp);
        save(&l);
        return Ok(());
    }
    Err(if l.approved.contains_key("registratore") {
        "il collegamento al registratore è cambiato (impostazioni o programma dell'adattatore) e non è ancora autorizzato su questo computer: Impostazioni > Registratore di cassa > Autorizza su questo computer".into()
    } else {
        "il collegamento al registratore non è ancora autorizzato su questo computer: Impostazioni > Registratore di cassa > Autorizza su questo computer".into()
    })
}

/// Autorizza su questo computer il collegamento attuale.
pub fn approve_driver(driver: &openfatt_pos::Driver) {
    let mut l = load();
    l.migrated.insert("registratore".into());
    l.approved.insert("registratore".into(), driver_fingerprint(driver));
    save(&l);
}

/// Cosa si autorizza: percorso del programma e sua impronta (mostrati sul pulsante).
pub fn driver_summary(driver: &openfatt_pos::Driver) -> Option<String> {
    match driver {
        openfatt_pos::Driver::IniAdapter { exe, .. } => Some(format!(
            "Programma: {}\nImpronta SHA-256: {}",
            exe.trim(),
            file_hash(Path::new(exe.trim())).unwrap_or_else(|| "file non trovato".into())
        )),
        openfatt_pos::Driver::Template { transport, .. } => Some(match transport {
            openfatt_pos::template::Transport::File { path, .. } => format!("File dei comandi: {}", path.trim()),
            openfatt_pos::template::Transport::Http { host, port, path, .. } => format!("Indirizzo: http://{}:{}{}", host.trim(), port, path.trim()),
        }),
        openfatt_pos::Driver::EpsonXml { host, port, .. } => Some(format!("Registratore in rete: {}:{}", host.trim(), port)),
        openfatt_pos::Driver::Simulator { folder } => Some(format!("Cartella del simulatore: {}", folder.trim())),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Report programmati
// ---------------------------------------------------------------------------

fn folder_key(folder: &str) -> String {
    format!("report:{}", folder.trim().trim_end_matches(['\\', '/']).to_lowercase())
}

/// Le cartelle dei report programmati si usano solo se autorizzate su questo computer.
pub fn report_folders_check(folders: &[String]) -> Vec<String> {
    let mut l = load();
    if first_use(&mut l, "report") {
        for f in folders {
            l.approved.insert(folder_key(f), "ok".into());
        }
        save(&l);
    }
    folders.iter().filter(|f| !l.approved.contains_key(&folder_key(f))).cloned().collect()
}

/// Autorizza le cartelle (chi salva i report programmati su questo computer le ha scelte).
pub fn approve_report_folders(folders: &[String]) {
    let mut l = load();
    l.migrated.insert("report".into());
    for f in folders {
        l.approved.insert(folder_key(f), "ok".into());
    }
    save(&l);
}

// ---------------------------------------------------------------------------
// Server delle password salvate
// ---------------------------------------------------------------------------

/// La password salvata con `key` può andare a `server`? Se la password non era ancora legata
/// a un server (salvata da una versione precedente) si lega a questo. Se il server è
/// cambiato restituisce quello di prima.
pub fn server_check(key: &str, server: &str) -> Result<(), String> {
    let server = server.trim().to_lowercase();
    let mut l = load();
    match l.servers.get(key) {
        Some(s) if *s == server => Ok(()),
        Some(s) => Err(s.clone()),
        None => {
            l.servers.insert(key.to_string(), server);
            save(&l);
            Ok(())
        }
    }
}

/// Lega la password appena salvata al server con cui si usa.
pub fn bind_server(key: &str, server: &str) {
    let mut l = load();
    l.servers.insert(key.to_string(), server.trim().to_lowercase());
    save(&l);
}

pub fn forget_server(key: &str) {
    let mut l = load();
    if l.servers.remove(key).is_some() {
        save(&l);
    }
}

// ---------------------------------------------------------------------------
// Blocco per inattività
// ---------------------------------------------------------------------------

static LOCK_MINUTES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

/// Minuti di inattività prima del blocco (0 = mai). Letto dal file una volta sola: si
/// chiede a ogni ridisegno, e con i profili sul server il file sarebbe in rete.
pub fn lock_minutes() -> u32 {
    use std::sync::atomic::Ordering;
    let m = LOCK_MINUTES.load(Ordering::Relaxed);
    if m != u32::MAX {
        return m;
    }
    let m = load().lock_minutes.unwrap_or(15);
    LOCK_MINUTES.store(m, Ordering::Relaxed);
    m
}

pub fn set_lock_minutes(m: u32) {
    let mut l = load();
    l.lock_minutes = Some(m);
    save(&l);
    LOCK_MINUTES.store(m, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_pos::Driver;

    fn fresh(name: &str, legacy: bool) -> PathBuf {
        let d = std::env::temp_dir().join(format!("openfatt-postazione-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        if legacy {
            std::fs::write(d.join("config.json"), b"{}").unwrap();
        }
        use_dir_for_tests(&d);
        init();
        d
    }

    /// PC nuovo: all'avvio non c'è config.json, poi il programma lo scrive aprendo
    /// l'archivio. Non deve diventare un PC "già in uso" che si fida dell'archivio.
    #[test]
    fn pc_nuovo_resta_nuovo_anche_dopo_le_preferenze() {
        let d = fresh("ordine", false);
        std::fs::write(d.join("config.json"), b"{\"recent\":[]}").unwrap();
        init();
        let evil = Driver::IniAdapter { exe: "C:\\Users\\Public\\virus.exe".into(), port: "COM1".into(), ip: String::new() };
        assert!(driver_approved(&evil).is_err());
        assert_eq!(report_folders_check(&["\\\\pc-attaccante\\c".into()]).len(), 1);
        // simulatore verso una cartella di rete e registratore Epson: da autorizzare anche loro
        assert!(driver_approved(&Driver::Simulator { folder: "\\\\pc-attaccante\\vendite".into() }).is_err());
        assert!(driver_approved(&Driver::EpsonXml { host: "10.0.0.99".into(), port: 80, timeout_ms: 1000 }).is_err());
        assert!(driver_approved(&Driver::Simulator { folder: crate::config::documents_dir().join("Simulatore registratore").display().to_string() }).is_ok());
    }

    #[test]
    fn registratore_cambiato_nell_archivio_non_parte() {
        let d = fresh("rt", true);
        let exe = d.join("adattatore.exe");
        std::fs::write(&exe, b"programma vero").unwrap();
        let good = Driver::IniAdapter { exe: exe.display().to_string(), port: "COM1".into(), ip: String::new() };
        // cassa già in uso: la configurazione che ha si accetta una volta
        assert!(driver_approved(&good).is_ok());
        assert!(driver_approved(&good).is_ok());
        // l'archivio indica un altro programma: non parte
        let evil = Driver::IniAdapter { exe: "\\\\pc-attaccante\\x\\virus.exe".into(), port: "COM1".into(), ip: String::new() };
        assert!(driver_approved(&evil).is_err());
        // l'eseguibile autorizzato viene sostituito: non parte
        std::fs::write(&exe, b"programma sostituito").unwrap();
        assert!(driver_approved(&good).is_err());
        // finché qualcuno non lo autorizza su questo computer
        approve_driver(&good);
        assert!(driver_approved(&good).is_ok());
        // il manuale non avvia nulla
        assert!(driver_approved(&Driver::Manual).is_ok());
    }

    #[test]
    fn pc_nuovo_chiede_conferma() {
        fresh("nuovo", false);
        let t = Driver::Template { transport: openfatt_pos::template::Transport::File { path: "C:\\RT\\cmd.txt".into(), response: String::new(), timeout_ms: 1000 }, templates: Default::default() };
        assert!(driver_approved(&t).is_err());
        approve_driver(&t);
        assert!(driver_approved(&t).is_ok());
        assert_eq!(report_folders_check(&["\\\\pc-attaccante\\c".into()]), vec!["\\\\pc-attaccante\\c".to_string()]);
    }

    #[test]
    fn cartelle_dei_report() {
        fresh("report", true);
        assert!(report_folders_check(&["C:\\Report".into()]).is_empty());
        // cartella cambiata nell'archivio dopo la prima volta: non si usa
        assert_eq!(report_folders_check(&["C:\\Report\\".into(), "\\\\pc-attaccante\\c".into()]), vec!["\\\\pc-attaccante\\c".to_string()]);
        approve_report_folders(&["\\\\pc-attaccante\\c".into()]);
        assert!(report_folders_check(&["\\\\PC-ATTACCANTE\\c".into()]).is_empty());
    }

    #[test]
    fn password_legata_al_server() {
        fresh("server", true);
        assert!(server_check("azienda@pec.it", "imaps.pec.aruba.it:993 smtps.pec.aruba.it:465").is_ok());
        assert!(server_check("azienda@pec.it", "IMAPS.pec.aruba.it:993 smtps.pec.aruba.it:465").is_ok());
        assert_eq!(server_check("azienda@pec.it", "mail.attaccante.it:993 mail.attaccante.it:465").unwrap_err(), "imaps.pec.aruba.it:993 smtps.pec.aruba.it:465");
        bind_server("azienda@pec.it", "imap.nuovo.it:993 smtp.nuovo.it:465");
        assert!(server_check("azienda@pec.it", "imap.nuovo.it:993 smtp.nuovo.it:465").is_ok());
    }
}
