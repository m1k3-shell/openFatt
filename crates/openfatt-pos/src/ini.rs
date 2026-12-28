//! File di interscambio in formato INI (versione 2) per gli adattatori dei registratori.
//! Struttura pubblica: sezione [General], sezioni [PagamN] e [RigaN]; decimali con il punto;
//! i ritorni a capo nei messaggi si scrivono #0D#0A.

use std::process::Command;

use crate::{amount, printable, PayKind, Receipt, Result, RtError, RtOutcome};

/// Tempo massimo per l'adattatore: comprende la stampa e la risposta del registratore.
const ADAPTER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

fn pay_tender(k: PayKind) -> u32 {
    match k {
        PayKind::Cash => 1,
        PayKind::Electronic => 2,
        PayKind::Ticket => 3,
        PayKind::NotCollected => 4,
    }
}

/// Produce il file di interscambio.
pub fn to_ini(r: &Receipt, port: &str, ip: &str) -> String {
    let mut o = String::new();
    o.push_str("[General]\r\n");
    o.push_str("Versione=2\r\n");
    o.push_str("Note=File creato da openFatt\r\n");
    let mut msg: Vec<String> = r.courtesy_message.lines().map(|l| printable(l, 46)).filter(|l| !l.is_empty()).collect();
    // il formato non ha un campo per il documento reso: gli estremi vanno in stampa
    if let Some((serial, z, n, date)) = r.refund_of.as_ref().filter(|(s, z, n, _)| !(s.is_empty() && z.is_empty() && n.is_empty())) {
        msg.insert(0, printable(&format!("RESO DOC. {}-{} DEL {} {}", z, n, date, serial), 46));
    }
    o.push_str(&format!("MsgCortesia={}\r\n", msg.join("#0D#0A")));
    o.push_str(&format!("Porta={}\r\n", if port.is_empty() { "Ethernet" } else { port }));
    o.push_str(&format!("IndirizzoIP={}\r\n", ip));
    o.push_str(&format!("CodFiscalePartitaIva={}\r\n", r.customer_tax_code.trim().to_uppercase()));
    o.push_str(&format!("TotResto={}\r\n", amount(r.change, '.')));
    o.push_str(&format!("TotScontrino={}\r\n", amount(r.total, '.')));
    o.push_str(&format!("NumRighe={}\r\n", r.lines.len()));
    o.push_str(&format!("NumPagam={}\r\n", r.payments.len()));
    for (i, p) in r.payments.iter().enumerate() {
        o.push_str(&format!("[Pagam{}]\r\n", i + 1));
        o.push_str(&format!("Desc={}\r\n", printable(&p.description, 30)));
        o.push_str(&format!("Importo={}\r\n", amount(p.amount, '.')));
        o.push_str(&format!("Tender={}\r\n", pay_tender(p.kind)));
    }
    for (i, l) in r.lines.iter().enumerate() {
        let (qty, unit, desc) = l.exact(openfatt_core::money::round2(l.unit_price * l.qty.abs()));
        o.push_str(&format!("[Riga{}]\r\n", i + 1));
        o.push_str(&format!("Desc={}\r\n", printable(&desc, 40)));
        o.push_str(&format!("PercIva={}\r\n", l.vat_rate.normalize()));
        o.push_str(&format!("Reparto={}\r\n", l.department));
        o.push_str(&format!("Reso={}\r\n", if l.refund { "True" } else { "False" }));
        o.push_str(&format!("Qta={}\r\n", qty.normalize()));
        o.push_str(&format!("PrezzoUnitario={}\r\n", amount(unit, '.')));
        if !l.discount.is_zero() {
            o.push_str(&format!("DescSconto={}\r\n", printable(&l.discount_label, 30)));
            o.push_str(&format!("ImportoSconto={}\r\n", amount(l.discount, '.')));
        }
    }
    o
}

/// Scrive il file e lancia l'adattatore passandogli il percorso. Codice di uscita 0 = emesso.
pub fn run_adapter(exe: &str, port: &str, ip: &str, r: &Receipt) -> Result<RtOutcome> {
    let exe_path = std::path::Path::new(exe);
    if !exe_path.exists() {
        return Err(RtError::Refused(format!("Adattatore non trovato: {}", exe)));
    }
    let dir = exe_path.parent().unwrap_or(std::path::Path::new("."));
    let file = dir.join("SCONTR.TXT");
    // il file è in codifica Windows-1252 come i file INI di Windows
    let content: Vec<u8> = to_ini(r, port, ip).chars().map(|c| if (c as u32) < 256 { c as u32 as u8 } else { b'?' }).collect();
    std::fs::write(&file, content).map_err(|e| RtError::Refused(format!("Scrittura di {}: {}", file.display(), e)))?;
    let mut child = Command::new(exe_path).arg(&file).current_dir(dir).spawn().map_err(|e| RtError::Refused(format!("Avvio dell'adattatore: {}", e)))?;
    // un adattatore che non finisce mai terrebbe la cassa occupata per sempre. Non si chiude:
    // può essere in attesa del registratore
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > ADAPTER_TIMEOUT => {
                return Err(RtError::Unconfirmed(format!("l'adattatore non ha finito entro {} secondi", ADAPTER_TIMEOUT.as_secs())));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(e) => return Err(RtError::Unconfirmed(format!("adattatore: {}", e))),
        }
    };
    if status.success() {
        Ok(RtOutcome { message: "Documento inviato al registratore tramite adattatore".into(), ..Default::default() })
    } else {
        Err(RtError::Refused(format!("L'adattatore ha restituito il codice {}", status.code().unwrap_or(-1))))
    }
}
