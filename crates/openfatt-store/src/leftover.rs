//! Modifiche rimaste in sospeso accanto all'archivio (`-wal`) dopo una chiusura improvvisa.
//!
//! All'apertura SQLite le riporta nel file che trova, senza guardare se sono sue. Se intanto
//! l'archivio è stato sostituito con una copia, a mano o da un programma che sincronizza le
//! cartelle, la copia ne esce rovinata, oppure senza nessun errore torna com'era l'archivio di
//! prima. Qui si controlla prima di aprirlo, senza scrivere niente: quelle di un altro file si
//! mettono da parte, e non si cancellano mai.

use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension};

use crate::{Result, StoreError};

/// Byte dell'intestazione del file, e di quella di ogni pagina che contiene.
const HEADER: usize = 32;
const FRAME: usize = 24;

fn beside(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(ext);
    PathBuf::from(s)
}

/// Mette da parte le modifiche in sospeso che non sono di questo archivio, e dice dove. Quelle
/// buone restano al loro posto: le riporta l'apertura, e non si perde niente.
pub(crate) fn set_aside_foreign(path: &Path) -> Result<Option<PathBuf>> {
    let len = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let wal = beside(path, "-wal");
    if len(&wal) <= HEADER as u64 {
        return Ok(None);
    }
    // senza più il suo archivio (spostato o eliminato) SQLite le cancellerebbe
    let orphan = len(path) == 0;
    if !orphan && !foreign(path, &wal) {
        return Ok(None);
    }
    let kept = beside(path, &format!("-in-sospeso-{}", chrono::Local::now().format("%Y-%m-%d-%H%M%S")));
    match std::fs::rename(&wal, &kept) {
        Ok(()) => {
            // (solo l'indice del file appena spostato)
            let _ = std::fs::remove_file(beside(path, "-shm"));
            Ok(Some(kept))
        }
        Err(_) if orphan => Ok(None),
        Err(e) => Err(StoreError::Invalid(format!(
            "accanto all'archivio c'è il file {}, con le modifiche in sospeso di un altro archivio: aprendolo così si rovinerebbe. Spostare quel file in un'altra cartella e riprovare ({})",
            wal.display(),
            e
        ))),
    }
}

/// Vero solo con la prova che le modifiche non sono di questo file, e se il file da solo è sano.
/// Nel dubbio no: dopo una semplice chiusura improvvisa sono l'ultimo lavoro fatto.
fn foreign(path: &Path, wal: &Path) -> bool {
    let sound = |c: &Connection| c.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0)).map(|s| s == "ok");
    let Some(together) = connect(path, false) else { return false };
    let good = match sound(&together) {
        Ok(ok) => ok,
        Err(rusqlite::Error::SqliteFailure(e, _)) if matches!(e.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => false,
        // archivio aperto anche da un'altra finestra: le modifiche sono le sue, di adesso
        Err(_) => return false,
    };
    let Some(alone) = connect(path, true) else { return false };
    (!good || !counter_fits(path, wal) || !same_history(&alone, &together)) && sound(&alone).unwrap_or(false)
}

/// Collegamento che guarda soltanto: nel file non riporta niente, nemmeno alla chiusura. Con
/// `alone` vede il file da solo, senza le modifiche in sospeso.
fn connect(path: &Path, alone: bool) -> Option<Connection> {
    let c = if alone {
        let name = path.to_str()?.replace('%', "%25").replace('?', "%3f").replace('#', "%23");
        Connection::open_with_flags(format!("file:{}?immutable=1", name), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?
    } else {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?
    };
    c.busy_timeout(std::time::Duration::ZERO).ok()?;
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true).ok()?;
    let _ = c.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true);
    let _ = c.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false);
    if !alone {
        // da soli: se l'archivio è aperto anche altrove il primo comando non riesce
        c.pragma_update(None, "locking_mode", "EXCLUSIVE").ok()?;
    }
    Some(c)
}

/// Il contatore scritto nella prima pagina, che chi la cambia aumenta di uno. Nel file c'è quello
/// di prima della prima modifica in sospeso, oppure uno di quelli in sospeso, se una parte era
/// già stata riportata.
fn counter_fits(path: &Path, wal: &Path) -> bool {
    let here = || -> std::io::Result<u32> {
        let mut f = std::fs::File::open(path)?;
        f.seek(SeekFrom::Start(24))?;
        let mut b = [0u8; 4];
        f.read_exact(&mut b)?;
        Ok(u32::from_be_bytes(b))
    };
    match (here(), pending_counters(wal)) {
        (Ok(n), Some((first, last))) => n.wrapping_add(1) >= first && n <= last,
        _ => true,
    }
}

/// Primo e ultimo contatore fra le modifiche confermate; None se nessuna tocca la prima pagina.
fn pending_counters(wal: &Path) -> Option<(u32, u32)> {
    let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let mut f = BufReader::with_capacity(1 << 20, std::fs::File::open(wal).ok()?);
    let mut head = [0u8; HEADER];
    f.read_exact(&mut head).ok()?;
    let big = match be(&head) {
        0x377f_0682 => false,
        0x377f_0683 => true,
        _ => return None,
    };
    let page = be(&head[8..]) as usize;
    let mut sum = checksum((0, 0), &head[..24], big);
    if !(512..=65536).contains(&page) || page % 8 != 0 || sum != (be(&head[24..]), be(&head[28..])) {
        return None;
    }
    let mut frame = vec![0u8; FRAME + page];
    let (mut sure, mut waiting) = (None::<(u32, u32)>, None::<(u32, u32)>);
    while f.read_exact(&mut frame).is_ok() {
        sum = checksum(checksum(sum, &frame[..8], big), &frame[FRAME..], big);
        // da qui in poi: pagine di un giro precedente, o scritte a metà quando si è spento
        if frame[8..16] != head[16..24] || sum != (be(&frame[16..]), be(&frame[20..])) {
            break;
        }
        if be(&frame) == 1 {
            let n = be(&frame[FRAME + 24..]);
            waiting = Some((waiting.map_or(n, |w| w.0), n));
        }
        // fine di una modifica confermata
        if be(&frame[4..]) != 0 {
            if let Some((a, b)) = waiting.take() {
                sure = Some((sure.map_or(a, |s| s.0), b));
            }
        }
    }
    sure
}

/// Somma di controllo del formato (https://www.sqlite.org/fileformat2.html, paragrafo 4.2).
fn checksum((mut a, mut b): (u32, u32), data: &[u8], big: bool) -> (u32, u32) {
    let word = |w: &[u8]| {
        let w = [w[0], w[1], w[2], w[3]];
        if big {
            u32::from_be_bytes(w)
        } else {
            u32::from_le_bytes(w)
        }
    };
    for p in data.chunks_exact(8) {
        a = a.wrapping_add(word(&p[..4])).wrapping_add(b);
        b = b.wrapping_add(word(&p[4..])).wrapping_add(a);
    }
    (a, b)
}

/// Il registro delle operazioni si allunga soltanto: l'ultima che c'è nel file deve esserci, uguale,
/// anche con le modifiche in sospeso.
fn same_history(alone: &Connection, together: &Connection) -> bool {
    type Row = (i64, String, String, Option<i64>, String, Option<String>);
    let read = |c: &Connection, which: &str| -> rusqlite::Result<Option<Row>> {
        c.query_row(&format!("SELECT id, ts, entity, entity_id, action, details FROM audit {}", which), [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))).optional()
    };
    match read(alone, "ORDER BY id DESC LIMIT 1") {
        Ok(Some(last)) => match read(together, &format!("WHERE id = {}", last.0)) {
            Ok(found) => found == Some(last),
            Err(_) => true,
        },
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La somma di controllo è quella di SQLite: si leggono tutte le pagine di un file vero, e se
    /// se ne cambia un byte ci si ferma lì.
    #[test]
    fn contatori_delle_modifiche_in_sospeso() {
        let dir = std::env::temp_dir().join(format!("openfatt-sospeso-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("prova.db");
        let c = Connection::open(&f).unwrap();
        c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0; CREATE TABLE t(x);").unwrap();
        for _ in 0..6 {
            // ogni volta pagine nuove: cambia anche la prima, che dice quante sono
            c.execute("INSERT INTO t VALUES (zeroblob(9000))", []).unwrap();
        }
        let wal = beside(&f, "-wal");
        let bytes = std::fs::read(&wal).unwrap();
        let (first, last) = pending_counters(&wal).unwrap();
        assert!(first <= last && counter_fits(&f, &wal), "{} {}", first, last);
        // una pagina scritta a metà quando si è spento il computer: valgono quelle prima
        let copy = dir.join("rovinato");
        let mut torn = bytes.clone();
        let at = torn.len() - 5;
        torn[at] ^= 1;
        std::fs::write(&copy, &torn).unwrap();
        assert_eq!(pending_counters(&copy).map(|p| p.0), Some(first));
        let page = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        torn = bytes.clone();
        torn[HEADER + FRAME + page / 2] ^= 1;
        std::fs::write(&copy, &torn).unwrap();
        assert_eq!(pending_counters(&copy), None, "rovinata la prima, non vale nessuna");
        for bad in [&bytes[..20], b"non e' un file di SQLite, ma e' lungo abbastanza".as_slice()] {
            std::fs::write(&copy, bad).unwrap();
            assert_eq!(pending_counters(&copy), None);
        }
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
