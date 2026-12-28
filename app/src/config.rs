//! Preferenze locali dell'applicazione (archivi recenti), cartelle dei dati, copie di
//! sicurezza automatiche e password PEC nel Gestore credenziali di Windows.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub recent: Vec<PathBuf>,
    pub last: Option<PathBuf>,
    /// Animazioni dell'interfaccia spente (transizioni, menu che scendono).
    #[serde(default)]
    pub still: bool,
    /// Tema dell'interfaccia: chiaro, scuro o come Windows.
    pub look: crate::ui::dark::Look,
}

/// Nome di questo computer, com'è scritto fra le postazioni collegate all'archivio.
pub fn host() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "postazione".into())
}

/// Dove stanno i dati (vedi anche README, sezione "Dove sono i dati"):
///
/// - **archivi**: un file `.gadb` per azienda, per impostazione in `Documenti\openFatt`
///   (si può aprire o creare un archivio in qualunque cartella, anche di rete);
/// - **copie di sicurezza automatiche**: `Documenti\openFatt\Copie di sicurezza`, una al
///   giorno alla chiusura del programma, conservate le ultime 15 per archivio;
/// - **preferenze del programma** (archivi recenti): `%APPDATA%\openFatt\config.json`;
/// - **lavoro non salvato** e registro degli errori: `%APPDATA%\openFatt` (vedi recovery.rs);
/// - **password** di PEC, email e negozio online: Gestore credenziali di Windows, mai nel file.
///
/// La variabile d'ambiente OPENFATT_DATA sostituisce la cartella dei documenti.
pub fn config_dir() -> PathBuf {
    let base = if cfg!(test) { test_dir() } else { std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")) };
    let d = base.join("openFatt");
    // prima versione: preferenze in %APPDATA%\openFatt
    let old = base.join("GestionaleAperto");
    if !d.exists() && old.join("config.json").exists() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::copy(old.join("config.json"), d.join("config.json"));
    }
    d
}

/// Nei test preferenze, archivi e copie stanno in una cartella provvisoria: le prove non
/// toccano mai quelli veri di questo computer.
fn test_dir() -> PathBuf {
    std::env::temp_dir().join(format!("openfatt-prove-{}", std::process::id()))
}

pub fn documents_dir() -> PathBuf {
    let d = match std::env::var_os("OPENFATT_DATA") {
        _ if cfg!(test) => test_dir().join("Documenti"),
        Some(p) => PathBuf::from(p),
        None => {
            let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
            home.join("Documents").join("openFatt")
        }
    };
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn backup_dir() -> PathBuf {
    let d = documents_dir().join("Copie di sicurezza");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Nome con cui si riconoscono le copie di un archivio: quello del file. Se un altro archivio
/// con lo stesso nome (in un'altra cartella) ha già le sue copie, si aggiunge la cartella:
/// altrimenti le copie dell'uno prenderebbero il posto di quelle dell'altro.
pub fn copy_name(archive: &Path) -> Option<String> {
    let stem = archive.file_stem()?.to_string_lossy().to_string();
    if stem == ":memory:" {
        return None;
    }
    let list = backup_dir().join("archivi delle copie.json");
    let mut owners: BTreeMap<String, PathBuf> = std::fs::read(&list).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let same = |a: &Path| a.to_string_lossy().to_lowercase() == archive.to_string_lossy().to_lowercase();
    if let Some((name, _)) = owners.iter().find(|(_, p)| same(p)) {
        return Some(name.clone());
    }
    let folder = archive.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "disco".into());
    let name = std::iter::once(stem.clone()).chain((1..).map(|n| if n == 1 { format!("{} ({})", stem, folder) } else { format!("{} ({} {})", stem, folder, n) })).find(|n| !owners.contains_key(n))?;
    owners.insert(name.clone(), archive.to_path_buf());
    if let Ok(t) = serde_json::to_vec_pretty(&owners) {
        let _ = std::fs::write(&list, t);
    }
    Some(name)
}

/// Copia di sicurezza automatica: una al giorno per archivio, rinfrescata a ogni chiusura (vale
/// l'ultimo lavoro della giornata, non solo quello della mattina); si tengono le ultime `keep`.
/// La copia di prima resta finché quella nuova non è pronta. Restituisce il file creato.
pub fn auto_backup(store: &openfatt_store::Store, keep: usize) -> Option<PathBuf> {
    let name = copy_name(store.path())?;
    let dir = backup_dir();
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let target = dir.join(format!("{} {}.gadb", name, today));
    let fresh = target.with_extension("nuova");
    if let Err(e) = store.backup_to(&fresh).map_err(|e| e.to_string()).and_then(|_| std::fs::rename(&fresh, &target).map_err(|e| e.to_string())) {
        let _ = std::fs::remove_file(&fresh);
        crate::recovery::log(&format!("copia di sicurezza della chiusura non riuscita: {}", e));
        return target.exists().then_some(target);
    }
    let prefix = format!("{} ", name);
    let mut copies: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            n.starts_with(&prefix) && n.ends_with(".gadb") && n.len() == prefix.len() + 15
        })
        .collect();
    copies.sort();
    while copies.len() > keep {
        let old = copies.remove(0);
        let _ = std::fs::remove_file(old);
    }
    Some(target)
}

/// Copia dell'archivio com'è adesso, prima di un'operazione che lo cambia molto (`what`, per
/// esempio "prima dell'importazione"); si tengono le ultime tre. None per un archivio che non è
/// su disco.
pub fn copy_before(store: &openfatt_store::Store, what: &str) -> Result<Option<PathBuf>, String> {
    let Some(name) = copy_name(store.path()) else { return Ok(None) };
    let dir = backup_dir();
    let prefix = format!("{} {} ", name, what);
    let target = dir.join(format!("{}{}.gadb", prefix, chrono::Local::now().format("%Y-%m-%d %H%M%S")));
    store.backup_to(&target).map_err(|e| e.to_string())?;
    let mut copies: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|l| l.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.starts_with(&prefix) && n.ends_with(".gadb") && n.len() == prefix.len() + 22 })).collect())
        .unwrap_or_default();
    copies.sort();
    while copies.len() > 3 {
        let _ = std::fs::remove_file(copies.remove(0));
    }
    Ok(Some(target))
}

impl AppConfig {
    pub fn load() -> Self {
        std::fs::read_to_string(config_dir().join("config.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let d = config_dir();
        let _ = std::fs::create_dir_all(&d);
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(d.join("config.json"), s);
        }
    }

    pub fn touch(&mut self, p: &PathBuf) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.clone());
        self.recent.truncate(8);
        self.last = Some(p.clone());
        self.save();
    }
}

const KEYRING_SERVICE: &str = "gestionale-aperto-pec";

pub fn load_password(address: &str) -> Option<String> {
    if address.is_empty() {
        return None;
    }
    #[cfg(test)]
    return tests_password::get(address);
    #[cfg(not(test))]
    keyring::Entry::new(KEYRING_SERVICE, address).ok()?.get_password().ok()
}

pub fn store_password(address: &str, password: &str) -> Result<(), String> {
    #[cfg(test)]
    return tests_password::set(address, Some(password));
    #[cfg(not(test))]
    store_in_windows(address, password)
}

#[cfg_attr(test, allow(dead_code))]
fn store_in_windows(address: &str, password: &str) -> Result<(), String> {
    let e = keyring::Entry::new(KEYRING_SERVICE, address).map_err(|e| e.to_string())?;
    e.set_password(password).map_err(|e| e.to_string())
}

/// Server a cui va la password della PEC (lettura e invio).
pub fn pec_server(c: &openfatt_pec::PecConfig) -> String {
    format!("{}:{} {}:{}", c.imap_host.trim(), c.imap_port, c.smtp_host.trim(), c.smtp_port)
}

/// Password salvata, solo se va agli stessi server con cui è stata salvata su questo PC.
/// I server sono scritti nell'archivio condiviso: chi lo modifica non deve poter dirottare
/// la password verso un suo server (vedi postazione.rs).
pub fn bound_password(key: &str, server: &str) -> Option<String> {
    let pw = load_password(key)?;
    crate::postazione::server_check(key, server).ok().map(|_| pw)
}

/// Salva la password e la lega ai server con cui si usa.
pub fn save_bound_password(key: &str, server: &str, password: &str) -> Result<(), String> {
    store_password(key, password)?;
    crate::postazione::bind_server(key, server);
    Ok(())
}

/// Server di prima, se la password salvata era legata a server diversi da quelli attuali.
pub fn server_changed(key: &str, server: &str) -> Option<String> {
    load_password(key)?;
    crate::postazione::server_check(key, server).err()
}

pub fn pec_password(c: &openfatt_pec::PecConfig) -> Option<String> {
    bound_password(&c.address, &pec_server(c))
}

pub fn save_pec_password(c: &openfatt_pec::PecConfig, password: &str) -> Result<(), String> {
    save_bound_password(&c.address, &pec_server(c), password)
}

pub fn delete_password(address: &str) {
    #[cfg(test)]
    let _ = tests_password::set(address, None);
    #[cfg(not(test))]
    if let Ok(e) = keyring::Entry::new(KEYRING_SERVICE, address) {
        let _ = e.delete_credential();
    }
    crate::postazione::forget_server(address);
}

/// Nelle prove le password stanno in memoria: il Gestore credenziali di questo computer non si
/// tocca e non si legge.
#[cfg(test)]
mod tests_password {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};

    static SAVED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

    pub fn get(address: &str) -> Option<String> {
        SAVED.lock().unwrap().get(address).cloned()
    }

    pub fn set(address: &str, password: Option<&str>) -> Result<(), String> {
        let mut all = SAVED.lock().unwrap();
        match password {
            Some(p) => all.insert(address.to_string(), p.to_string()),
            None => all.remove(address),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests_copie {
    use super::*;
    use openfatt_store::Store;

    /// La copia del giorno si rinfresca a ogni chiusura, e due archivi con lo stesso nome in
    /// cartelle diverse hanno copie separate.
    #[test]
    fn copia_del_giorno() {
        let dir = test_dir().join("copie");
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["prima", "seconda"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let a = Store::open(dir.join("prima").join("Stessa azienda.gadb")).unwrap();
        let b = Store::open(dir.join("seconda").join("Stessa azienda.gadb")).unwrap();
        let ca = auto_backup(&a, 15).unwrap();
        let cb = auto_backup(&b, 15).unwrap();
        assert_ne!(ca, cb);
        assert!(cb.to_string_lossy().contains("Stessa azienda (seconda) "));
        let names = |p: &PathBuf| Store::open(p).unwrap().parties(&Default::default()).unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert!(names(&ca).is_empty());
        // più tardi, lo stesso giorno
        a.save_party(&openfatt_core::model::Party { name: "Cliente del pomeriggio".into(), ..Default::default() }).unwrap();
        assert_eq!(auto_backup(&a, 15).unwrap(), ca);
        assert_eq!(names(&ca), ["Cliente del pomeriggio"]);
        assert!(names(&cb).is_empty());
        // si tengono le ultime
        for d in 1..=5 {
            std::fs::copy(&ca, ca.with_file_name(format!("Stessa azienda 2020-01-0{}.gadb", d))).unwrap();
        }
        auto_backup(&a, 3).unwrap();
        let left = std::fs::read_dir(backup_dir()).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("Stessa azienda 20") && n.ends_with(".gadb")).count();
        assert_eq!(left, 3);
        assert!(cb.exists());
    }
}
