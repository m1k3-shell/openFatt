//! Operazioni applicative che combinano archivio, calcolo, FatturaPA, PDF e PEC.

use std::path::{Path, PathBuf};

use openfatt_core::calc;
use openfatt_core::model::{DocStatus, Document};
use openfatt_fatturapa::{naming, BuildOptions, DdtRef, Generated, Severity};
use openfatt_pec::{InboundMessage, PecConfig, PecError};
use openfatt_store::{EInvoice, Store};

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FeOptions {
    /// Allega il PDF di cortesia alla fattura elettronica.
    pub attach_pdf: bool,
    /// CodiceTipo per CodiceArticolo (vuoto = INTERNO).
    pub article_code_type: String,
}

pub fn fe_options(store: &Store) -> FeOptions {
    store.get_setting("fe_options").unwrap_or_default()
}

/// Impostazioni della firma digitale.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SignConfig {
    pub source: openfatt_sign::SignSource,
    /// Firma automaticamente le fatture verso la PA appena generate (solo certificati dell'archivio/smart card).
    pub auto_pa: bool,
    /// Firma automaticamente anche le fatture verso privati.
    pub auto_all: bool,
}

pub fn sign_config(store: &Store) -> SignConfig {
    store.get_setting("signature").unwrap_or_default()
}

/// Firma la fattura elettronica e ne salva la versione .p7m.
pub fn sign_einvoice(store: &Store, einvoice_id: i64, pfx_password: &str) -> Result<EInvoice, String> {
    let cfg = sign_config(store);
    let e = store.einvoice(einvoice_id).map_err(|e| e.to_string())?;
    let p7m = openfatt_sign::sign(&e.xml, &cfg.source, pfx_password).map_err(|e| e.0)?;
    // controllo immediato: la busta prodotta deve verificarsi e contenere esattamente l'XML
    let v = openfatt_sign::verify(&p7m).map_err(|e| format!("La firma prodotta non supera la verifica: {}", e))?;
    if v.content != e.xml || !v.cades {
        return Err("La firma prodotta non è conforme (CAdES-BES)".into());
    }
    store.attach_signed_file(einvoice_id, &p7m).map_err(|e| e.to_string())
}

/// Carica una fattura firmata con un programma esterno (Dike, ArubaSign, ...).
pub fn attach_external_signature(store: &Store, einvoice_id: i64, p7m: &[u8]) -> Result<String, String> {
    let note = match openfatt_sign::verify(p7m) {
        Ok(v) => format!("Firma verificata: {} (certificato valido fino al {})", v.signer.subject, v.signer.valid_to),
        Err(e) => return Err(format!("Firma non valida: {}", e)),
    };
    store.attach_signed_file(einvoice_id, p7m).map_err(|e| e.to_string())?;
    Ok(note)
}

pub fn pec_config(store: &Store) -> PecConfig {
    let c: PecConfig = store.get_setting("pec").unwrap_or_default();
    c
}

/// Genera (senza salvarla) la fattura elettronica di un documento emesso.
pub fn build_einvoice(store: &Store, doc: &Document, progressivo: &str) -> Result<Generated, String> {
    if doc.status != DocStatus::Issued {
        return Err("Emettere il documento prima di generare la fattura elettronica".into());
    }
    let company = store.company().map_err(|e| e.to_string())?;
    let totals = calc::compute(doc).map_err(|e| e.0)?;
    let ddt = store.ddt_sources(doc).map_err(|e| e.to_string())?;
    let opts = fe_options(store);
    let attachment = if opts.attach_pdf {
        let pdf = crate::printing::document_pdf(store, doc)?;
        Some((format!("{}_{}.pdf", doc.kind.code(), doc.number_label().replace('/', "-")), pdf))
    } else {
        None
    };
    let build = BuildOptions {
        progressivo: progressivo.to_string(),
        ddt_refs: ddt.into_iter().map(|d| DdtRef { number: d.number, date: Some(d.date), line_indexes: d.line_indexes }).collect(),
        attachment,
        article_code_type: opts.article_code_type,
    };
    openfatt_fatturapa::generate(&company, doc, &totals, &build).map_err(|e| e.0)
}

/// Identificativo del trasmittente usato nel nome file.
fn transmitter_id(store: &Store) -> (String, String) {
    let c = store.company().unwrap_or_default();
    if !c.transmitter_code.trim().is_empty() {
        let country = if c.transmitter_country.is_empty() { "IT".to_string() } else { c.transmitter_country.clone() };
        return (country, c.transmitter_code.trim().to_uppercase());
    }
    let cf = c.tax_code.trim().to_uppercase();
    if cf.len() == 16 {
        ("IT".into(), cf)
    } else {
        ("IT".into(), c.vat_number.trim().to_uppercase())
    }
}

/// Controlla, numera e registra la fattura elettronica di un documento.
pub fn create_einvoice(store: &Store, doc_id: i64) -> Result<(EInvoice, Vec<openfatt_fatturapa::Issue>), String> {
    let doc = store.document(doc_id).map_err(|e| e.to_string())?;
    let (country, code) = transmitter_id(store);
    let file_name = |n: u64| naming::invoice_file_name(&country, &code, &naming::progressive(n));
    let next = store.peek_counter("fe_progressivo").and_then(|n| store.free_file_number(n + 1, file_name)).map_err(|e| e.to_string())?;
    let prog = naming::progressive(next);
    let g = build_einvoice(store, &doc, &prog)?;
    if !g.is_sendable() {
        let list: Vec<String> = g.issues.iter().filter(|i| i.severity == Severity::Error).map(|i| i.to_string()).collect();
        return Err(format!("La fattura non supera i controlli SdI:\n{}", list.join("\n")));
    }
    while store.next_counter("fe_progressivo").map_err(|e| e.to_string())? < next {}
    let mut e = store.create_outgoing_einvoice(&doc, &file_name(next), &g.xml, &g.fattura).map_err(|e| e.to_string())?;
    let mut issues = g.issues;
    // firma automatica con certificato dell'archivio / smart card
    let sc = sign_config(store);
    if matches!(sc.source, openfatt_sign::SignSource::Store { .. }) && (sc.auto_all || (sc.auto_pa && e.is_pa())) {
        match sign_einvoice(store, e.id, "") {
            Ok(signed) => e = signed,
            Err(err) => issues.push(openfatt_fatturapa::Issue {
                severity: Severity::Warning,
                code: "GA-FIRMA".into(),
                path: "Firma".into(),
                message: format!("firma automatica non riuscita: {} (firmare da 'Fatture elettr. > Fatture inviate')", err),
            }),
        }
    } else if e.is_pa() {
        issues.push(openfatt_fatturapa::Issue {
            severity: Severity::Warning,
            code: "GA-FIRMA".into(),
            path: "Firma".into(),
            message: "le fatture verso la PA devono essere firmate digitalmente prima dell'invio".into(),
        });
    }
    let on_file = doc.party_id.and_then(|id| store.party(id).ok().flatten());
    if let Some(message) = crate::vies::warning(&doc, on_file.as_ref()) {
        issues.push(openfatt_fatturapa::Issue { severity: Severity::Warning, code: "GA-VIES".into(), path: "CessionarioCommittente".into(), message });
    }
    Ok((e, issues))
}

pub fn document_pdf(store: &Store, doc: &Document) -> Result<Vec<u8>, String> {
    crate::printing::document_pdf(store, doc)
}

/// PDF leggibile di una fattura elettronica; di un file con più fatture, tutte di seguito.
pub fn einvoice_pdf(xml: &[u8]) -> Result<Vec<u8>, String> {
    let f = openfatt_fatturapa::parse_bytes(xml).map_err(|e| e.0)?;
    let all: Vec<_> = (0..f.bodies.len()).map(|i| openfatt_pdf::from_einvoice(&f, i)).collect();
    Ok(openfatt_pdf::render_many(&all))
}

pub fn temp_file(name: &str, data: &[u8]) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("GestionaleAperto");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let p = dir.join(safe_name(name));
    std::fs::write(&p, data).map_err(|e| e.to_string())?;
    Ok(p)
}

/// Pagina Ko-fi per sostenere lo sviluppo di openFatt.
pub const KOFI_URL: &str = "https://ko-fi.com/P4P02BM5IS";

/// Apre la pagina Ko-fi nel browser predefinito.
pub fn open_kofi() {
    open_path(Path::new(KOFI_URL));
}

/// Apre un file (o un indirizzo web) con il programma predefinito di Windows.
///
/// Si usa direttamente ShellExecute: passare dal prompt dei comandi (`cmd /C start`) era
/// pericoloso, perché caratteri come `&` o `^` nel percorso venivano interpretati come
/// comandi.
pub fn open_path(p: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let file = wide(p.as_os_str());
        let verb = wide(std::ffi::OsStr::new("open"));
        // SAFETY: stringhe UTF-16 terminate da zero che vivono per tutta la chiamata
        unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    }
}

/// Apre un file prodotto dal programma (PDF, stampe, esportazioni).
pub fn open_bytes(name: &str, data: &[u8]) -> Result<(), String> {
    let p = temp_file(name, data)?;
    open_path(&p);
    Ok(())
}

/// Tipi di file che si possono aprire direttamente anche se arrivano da fuori (allegati delle
/// fatture ricevute, delle email, documenti allegati): non contengono programmi eseguibili.
const SAFE_TO_OPEN: &[&str] = &[
    "pdf", "xml", "txt", "csv", "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "docx", "xlsx", "pptx", "odt", "ods", "odp", "rtf", "p7m", "eml",
];

/// Vero se un file con questo nome si può aprire senza rischi.
pub fn safe_to_open(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.trim().to_ascii_lowercase()).unwrap_or_default();
    SAFE_TO_OPEN.contains(&ext.as_str())
}

/// Apre un file che arriva da fuori (allegato di una fattura o di un'email, file allegato
/// all'archivio). Il file viene segnato come "scaricato da Internet", così Windows e Office
/// lo aprono in modalità protetta; i tipi che possono contenere programmi (.exe, .js, .hta,
/// .lnk, .docm...) non vengono aperti: si propone di salvarli per farli controllare.
pub fn open_untrusted(name: &str, data: &[u8]) -> Result<(), String> {
    if !safe_to_open(name) || !safe_to_open(&safe_name(name)) {
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_else(|| "senza estensione".into());
        let save = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("File potenzialmente pericoloso")
            .set_description(format!(
                "Per sicurezza il file \"{}\" non viene aperto: i file di tipo .{} possono contenere programmi.\n\nSalvarlo in una cartella per farlo controllare dall'antivirus?",
                name, ext
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if save == rfd::MessageDialogResult::Yes {
            if let Some(p) = rfd::FileDialog::new().set_file_name(safe_name(name)).save_file() {
                std::fs::write(&p, data).map_err(|e| e.to_string())?;
                mark_from_internet(&p);
            }
        }
        return Ok(());
    }
    let p = temp_file(name, data)?;
    mark_from_internet(&p);
    open_path(&p);
    Ok(())
}

/// Segna un file come proveniente da Internet (Mark of the Web): Windows chiede conferma
/// prima di eseguirlo e Office lo apre in visualizzazione protetta.
pub fn mark_from_internet(p: &Path) {
    #[cfg(windows)]
    {
        let mut ads = p.as_os_str().to_os_string();
        ads.push(":Zone.Identifier");
        let _ = std::fs::write(ads, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(windows))]
    let _ = p;
}

/// Nome di file senza caratteri pericolosi o non validi.
pub fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || ".-_".contains(c) { c } else { '_' }).collect();
    // niente nomi fatti solo di punti (".." risalirebbe di cartella) né punti finali
    let s = s.trim_matches('.').to_string();
    if s.is_empty() {
        return "file".into();
    }
    if s.chars().count() <= 150 {
        return s;
    }
    // un nome lungo si accorcia nel mezzo: tagliando la coda cambierebbe l'estensione, cioè il
    // tipo di file ("fattura(...).exe.pdf" diventerebbe un .exe)
    let (stem, ext) = s.rsplit_once('.').filter(|(_, e)| e.chars().count() <= 10).map(|(a, e)| (a, format!(".{}", e))).unwrap_or((&s, String::new()));
    let keep = 150 - ext.chars().count();
    format!("{}{}", stem.chars().take(keep).collect::<String>().trim_end_matches('.'), ext)
}

/// Toglie i file temporanei del programma più vecchi di un giorno (stampe e allegati aperti
/// restano altrimenti nella cartella temporanea con i dati dei clienti).
pub fn clean_temp_files() {
    let dir = std::env::temp_dir().join("GestionaleAperto");
    let Ok(list) = std::fs::read_dir(&dir) else { return };
    let limit = std::time::SystemTime::now() - std::time::Duration::from_secs(24 * 3600);
    for e in list.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).map(|t| t < limit).unwrap_or(false);
        if old && e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct InboundSummary {
    pub notifications: usize,
    pub invoices: usize,
    pub duplicates: usize,
    pub errors: Vec<String>,
    pub sdi_address_changed: Option<String>,
    /// Messaggi con allegati da fattura che non arrivano dallo SdI: non acquisiti.
    pub untrusted: Vec<String>,
    /// Ricevute del gestore PEC per i nostri invii.
    pub receipts: usize,
    /// Fatture che la PEC non è riuscita a consegnare allo SdI: tornate "da inviare".
    pub undelivered: Vec<String>,
    /// File che non si riescono a leggere, messi da parte.
    pub unreadable: Vec<String>,
    /// Fatture emesse da questa azienda: non vanno fra quelle ricevute.
    pub issued: Vec<String>,
    /// Fatture acquisite che però sono intestate a un altro cliente.
    pub strangers: Vec<String>,
    /// Notifiche di un altro file con lo stesso nome di una nostra fattura: non applicate.
    pub other_files: Vec<String>,
    /// Notifiche di fatture che non sono in archivio (inviate con un altro programma, o prima di
    /// ripristinare una copia); quelle scartate o non consegnate vanno dette.
    pub unknown: usize,
    pub refused_elsewhere: Vec<String>,
}

impl InboundSummary {
    /// Niente da segnalare all'utente oltre ai conteggi.
    pub fn clean(&self) -> bool {
        self.errors.is_empty() && self.untrusted.is_empty() && self.undelivered.is_empty() && self.unreadable.is_empty() && self.strangers.is_empty() && self.other_files.is_empty() && self.refused_elsewhere.is_empty()
    }

    pub fn text(&self) -> String {
        let count = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {}", one) } else { format!("{} {}", n, many) };
        let mut s = format!("{}, {}", count(self.notifications, "notifica acquisita", "notifiche acquisite"), count(self.invoices, "fattura ricevuta", "fatture ricevute"));
        if self.receipts > 0 {
            s.push_str(&format!(", {}", count(self.receipts, "ricevuta PEC", "ricevute PEC")));
        }
        if self.duplicates > 0 {
            s.push_str(&format!(", {} già presenti", self.duplicates));
        }
        if self.unknown > 0 {
            s.push_str(&format!(", {} di fatture che non sono in questo archivio", count(self.unknown, "notifica", "notifiche")));
        }
        if !self.issued.is_empty() {
            s.push_str(&format!(", {} di questa azienda (non sono fra le ricevute)", count(self.issued.len(), "fattura emessa", "fatture emesse")));
        }
        if let Some(a) = &self.sdi_address_changed {
            s.push_str(&format!(". Indirizzo SdI aggiornato a {}", a));
        }
        if !self.errors.is_empty() {
            s.push_str(&format!(". {}:\n{}", count(self.errors.len(), "errore", "errori"), self.errors.join("\n")));
        }
        if !self.untrusted.is_empty() {
            s.push_str(&format!(". {} perché non dallo SdI", count(self.untrusted.len(), "messaggio NON acquisito", "messaggi NON acquisiti")));
        }
        if !self.unreadable.is_empty() {
            s.push_str(&format!(". {}", count(self.unreadable.len(), "file illeggibile messo da parte", "file illeggibili messi da parte")));
        }
        if !self.other_files.is_empty() {
            s.push_str(&format!(". {}", count(self.other_files.len(), "notifica non applicata", "notifiche non applicate")));
        }
        s
    }

    /// Quello che l'utente deve sapere e fare, per la finestra dopo la lettura della PEC.
    pub fn attention(&self) -> Option<(String, String)> {
        let mut parts = Vec::new();
        if !self.undelivered.is_empty() {
            parts.push(format!("La PEC NON ha consegnato queste fatture allo SdI. Sono tornate \"da inviare\": controllare il motivo e inviarle di nuovo.\n\n{}", self.undelivered.join("\n")));
        }
        if !self.untrusted.is_empty() {
            parts.push(format!(
                "Questi messaggi contengono file che sembrano notifiche SdI o fatture, ma il gestore PEC non certifica che arrivino dallo SdI. Potrebbero essere falsi (per esempio una finta ricevuta di consegna, o una fattura con un IBAN diverso): non sono stati acquisiti.\n\n{}\n\nSe si è certi che siano legittimi, importare i file da Fatture elettr. > Importa fatture.",
                self.untrusted.join("\n")
            ));
        }
        if !self.unreadable.is_empty() {
            parts.push(format!("Questi file non si riescono a leggere. Sono stati messi da parte: si possono aprire dal portale Fatture e Corrispettivi e reimportare.\n\n{}", self.unreadable.join("\n")));
        }
        if !self.strangers.is_empty() {
            parts.push(format!(
                "Queste fatture non sono intestate a questa azienda: la partita IVA e il codice fiscale del cliente sono diversi da quelli in Opzioni > Azienda. Sono comunque fra le ricevute; se sono arrivate per sbaglio conviene segnarle come già registrate, così non finiscono fra gli acquisti.\n\n{}",
                self.strangers.join("\n")
            ));
        }
        if !self.other_files.is_empty() {
            parts.push(format!(
                "Queste notifiche dello SdI hanno il nome di una nostra fattura ma riguardano un altro file, per esempio uno inviato prima di ripristinare una copia dell'archivio. Non sono state applicate: lo stato delle fatture resta com'era.\n\n{}",
                self.other_files.join("\n")
            ));
        }
        if !self.refused_elsewhere.is_empty() {
            parts.push(format!(
                "Queste fatture sono state scartate dallo SdI, o la PEC non le ha consegnate, ma non sono in questo archivio: sono state inviate con un altro programma, o prima di ripristinare una copia. Lo SdI le considera non emesse: vanno corrette e inviate di nuovo entro 5 giorni.\n\n{}",
                self.refused_elsewhere.join("\n")
            ));
        }
        let title = match () {
            _ if !self.undelivered.is_empty() => "Fatture non consegnate allo SdI",
            _ if parts.len() == 1 && !self.refused_elsewhere.is_empty() => "Fatture scartate che non sono in archivio",
            _ if !self.other_files.is_empty() && self.untrusted.is_empty() && self.unreadable.is_empty() && self.strangers.is_empty() => "Notifiche non applicate",
            _ if self.untrusted.is_empty() && self.unreadable.is_empty() => "Fatture intestate ad altri",
            _ => "Messaggi PEC da controllare",
        };
        (!parts.is_empty()).then(|| (title.to_string(), parts.join("\n\n\n")))
    }
}

/// Esito dell'acquisizione di un file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Imported {
    /// Acquisito (o già presente, o senza niente da acquisire)
    Done,
    /// Il file non si legge: riprovare non serve
    Unreadable,
    /// L'archivio non ha potuto registrarlo: si riprova alla prossima lettura
    NotSaved,
}

/// Acquisisce un singolo file (notifica SdI o fattura ricevuta).
pub fn import_file(store: &Store, file_name: &str, bytes: &[u8], sum: &mut InboundSummary) -> Imported {
    import_file_at(store, file_name, bytes, None, sum)
}

/// Come [`import_file`], con il momento in cui il file è arrivato.
fn import_file_at(store: &Store, file_name: &str, bytes: &[u8], received: Option<chrono::NaiveDateTime>, sum: &mut InboundSummary) -> Imported {
    use openfatt_fatturapa::notify::{parse_notification_bytes, NotificationKind};
    let fail = |sum: &mut InboundSummary, e: String, kind: Imported| {
        sum.errors.push(format!("{}: {}", file_name, e));
        kind
    };
    if naming::is_notification_name(file_name) || parse_notification_bytes(bytes).is_ok() {
        let raw = if bytes.first() == Some(&0x30) { openfatt_fatturapa::p7m::extract(bytes).unwrap_or_else(|_| bytes.to_vec()) } else { bytes.to_vec() };
        let n = match parse_notification_bytes(&raw) {
            Ok(n) if n.kind == NotificationKind::Metadata => return Imported::Done,
            Ok(n) => n,
            Err(e) => return fail(sum, e.to_string(), Imported::Unreadable),
        };
        match store.apply_notification(file_name, &n, &raw) {
            Ok(Some(_)) => sum.notifications += 1,
            Ok(None) if store.einvoice_event_known(file_name).unwrap_or(true) => sum.duplicates += 1,
            Ok(None) => {
                sum.unknown += 1;
                if n.kind == NotificationKind::Rejected {
                    let why: Vec<String> = n.errors.iter().map(|e| format!("{} {}", e.code, e.description)).collect();
                    sum.refused_elsewhere.push(format!("{}: {}", n.file_name, why.join("; ")));
                }
            }
            // di un altro file: rileggere il messaggio non cambierebbe niente
            Err(openfatt_store::StoreError::OtherFile(e)) => sum.other_files.push(format!("{}: {}", file_name, e)),
            Err(e) => return fail(sum, e.to_string(), Imported::NotSaved),
        }
        return Imported::Done;
    }
    let (f, xml) = match openfatt_fatturapa::read_any(bytes) {
        Ok(x) => x,
        Err(e) => return fail(sum, e.to_string(), Imported::Unreadable),
    };
    let label = || {
        let number = f.bodies.first().map(|b| b.dati_generali.documento.numero.trim().to_string()).unwrap_or_default();
        format!("n. {} di {}, intestata a {}", number, f.header.cedente.anagrafica.display(), f.header.cessionario.anagrafica.display())
    };
    let side = match store.invoice_side(&f) {
        Ok(openfatt_store::InvoiceSide::Issued) => {
            sum.issued.push(file_name.to_string());
            return Imported::Done;
        }
        Ok(x) => x,
        Err(e) => return fail(sum, e.to_string(), Imported::NotSaved),
    };
    let original = if xml != bytes { Some(bytes) } else { None };
    match store.import_incoming_at(file_name, &xml, original, &f, "", received) {
        Ok(Some(_)) => {
            sum.invoices += 1;
            if side == openfatt_store::InvoiceSide::Stranger {
                sum.strangers.push(label());
            }
        }
        Ok(None) => sum.duplicates += 1,
        Err(e) => return fail(sum, e.to_string(), Imported::NotSaved),
    }
    Imported::Done
}

/// Giorno dell'ultima lettura riuscita della casella PEC.
const LAST_READ: &str = "pec_last_read";

/// Quanti giorni di messaggi rileggere: dopo una pausa lunga (ferie, computer fermo) si torna
/// indietro fino all'ultima lettura, altrimenti le fatture arrivate nel frattempo si perdono.
pub fn fetch_window(store: &Store, today: chrono::NaiveDate) -> u32 {
    let last: Option<chrono::NaiveDate> = store.get_setting(LAST_READ).unwrap_or_default();
    last.map(|d| ((today - d).num_days().max(0) + 2).min(400) as u32).unwrap_or(0)
}

/// Elabora i messaggi letti dalla casella PEC.
pub fn process_inbound(store: &Store, msgs: Vec<InboundMessage>) -> InboundSummary {
    process_inbound_in(store, msgs, &crate::config::documents_dir().join("Da controllare"))
}

/// Come `process_inbound`; i file dei messaggi non certificati dallo SdI vanno in `quarantine`.
fn process_inbound_in(store: &Store, msgs: Vec<InboundMessage>, quarantine: &Path) -> InboundSummary {
    let mut sum = InboundSummary::default();
    let mut cfg = pec_config(store);
    let set_aside = |f: &openfatt_pec::InboundFile| {
        let _ = std::fs::create_dir_all(quarantine);
        let p = quarantine.join(safe_name(&f.file_name));
        if std::fs::write(&p, &f.content).is_ok() {
            mark_from_internet(&p);
        }
    };
    for m in msgs {
        if store.mail_already_seen(&m.message_id).unwrap_or(false) {
            continue;
        }
        if let Some(r) = &m.receipt {
            use openfatt_pec::ReceiptKind as K;
            use openfatt_store::PecReceipt as P;
            let kind = match r.kind {
                K::Accepted => P::Accepted,
                K::Delivered => P::Delivered,
                K::Late => P::Late,
                K::Failed => P::Failed,
            };
            // le ricevute degli altri messaggi (solleciti, disdette) non interessano
            let applied = r.invoice_file().map(|f| store.apply_pec_receipt(f, kind, &m.message_id, &r.error, m.date)).transpose();
            match applied.map(Option::flatten) {
                Ok(Some(id)) => {
                    sum.receipts += 1;
                    if kind == P::Failed {
                        let what = store.einvoice(id).map(|e| format!("{} del {} a {}", e.doc_number, e.doc_date, e.party_name)).unwrap_or_default();
                        sum.undelivered.push(format!("{}{}", what, if r.error.is_empty() { String::new() } else { format!(": {}", r.error) }));
                    }
                }
                Ok(None) => {
                    let known = store.einvoice_event_known(&format!("pec:{}", m.message_id)).unwrap_or(true);
                    if let (Some(file), P::Failed, false) = (r.invoice_file(), kind, known) {
                        sum.refused_elsewhere.push(format!("{}: non consegnata{}", file, if r.error.is_empty() { String::new() } else { format!(", {}", r.error) }));
                    }
                }
                Err(e) => {
                    sum.errors.push(format!("{}: {}", m.subject, e));
                    continue;
                }
            }
            let _ = store.mark_mail_seen(&m.message_id, "ricevuta PEC");
            continue;
        }
        if m.is_relevant() && !m.is_certified_from_sdi() {
            // notifiche o fatture che non arrivano dallo SdI: chiunque abbia una PEC può
            // mandarle. Non si acquisiscono da sole: i file restano in una cartella da
            // controllare e, se legittimi, si importano a mano (Fatture elettr. > Importa fatture)
            let who = if m.certified_from.is_empty() { format!("{} (non certificato dal gestore PEC)", m.original_from) } else { m.certified_from.clone() };
            m.notifications.iter().chain(m.invoices.iter()).for_each(set_aside);
            sum.untrusted.push(format!("«{}» da {}: allegati salvati in {}", m.subject, who, quarantine.display()));
            let _ = store.mark_mail_seen(&m.message_id, "non dallo SdI: da controllare");
            continue;
        }
        if m.is_certified_from_sdi() {
            // lo SdI comunica l'indirizzo dedicato rispondendo dal canale assegnato
            let from = m.original_from.to_ascii_lowercase();
            if from.starts_with("sdi") && from != cfg.sdi_address.to_ascii_lowercase() && from != openfatt_pec::SDI_FIRST_ADDRESS {
                cfg.sdi_address = from.clone();
                sum.sdi_address_changed = Some(from);
            }
        }
        let mut saved = true;
        for f in m.notifications.iter().chain(m.invoices.iter()) {
            match import_file_at(store, &f.file_name, &f.content, m.date, &mut sum) {
                Imported::Done => {}
                Imported::NotSaved => saved = false,
                Imported::Unreadable => {
                    set_aside(f);
                    let why = sum.errors.pop().unwrap_or_default();
                    sum.unreadable.push(format!("{} (salvato in {})", why, quarantine.display()));
                }
            }
        }
        // se l'archivio non ha potuto registrare qualcosa, il messaggio si rilegge la prossima volta
        if saved {
            let _ = store.mark_mail_seen(&m.message_id, if m.is_relevant() { "elaborato" } else { "ignorato" });
        }
    }
    if sum.errors.is_empty() {
        let _ = store.as_system(|| store.set_setting(LAST_READ, &chrono::Local::now().date_naive()));
    }
    if sum.sdi_address_changed.is_some() {
        // indirizzo comunicato dallo SdI stesso: lo aggiorna il programma
        let _ = store.as_system(|| store.set_setting("pec", &cfg));
    }
    sum
}

use crate::recovery::guarded;

/// Risultati dei lavori PEC eseguiti in un thread separato.
pub enum PecJobResult {
    Sent { einvoice_id: i64, result: Result<String, PecError> },
    Fetched(Result<Vec<InboundMessage>, PecError>),
    Tested(Result<String, String>),
}

/// Lavoro PEC in sottofondo: un errore imprevisto del programma diventa un esito come gli altri.
fn pec_job<T>(on_crash: fn(String) -> PecError, work: impl FnOnce() -> Result<T, PecError>) -> Result<T, PecError> {
    guarded(|| Ok(work())).unwrap_or_else(|e| Err(on_crash(e)))
}

pub fn spawn_send(cfg: PecConfig, password: String, einvoice_id: i64, file_name: String, xml: Vec<u8>, tx: std::sync::mpsc::Sender<PecJobResult>) {
    // nelle prove non parte niente: l'esito lo scrivono loro nel canale
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || {
        let r = pec_job(PecError::Uncertain, || openfatt_pec::send_invoice(&cfg, &password, &file_name, &xml));
        let _ = tx.send(PecJobResult::Sent { einvoice_id, result: r });
    });
}

/// Legge la casella. `days`: vedi [`fetch_window`]; `seen`: messaggi già elaborati.
pub fn spawn_fetch(cfg: PecConfig, password: String, days: u32, seen: std::collections::HashSet<String>, tx: std::sync::mpsc::Sender<PecJobResult>) {
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || {
        let r = pec_job(PecError::Imap, || openfatt_pec::fetch_messages(&cfg, &password, days, &|id| seen.contains(id)));
        let _ = tx.send(PecJobResult::Fetched(r));
    });
}

pub fn spawn_test(cfg: PecConfig, password: String, tx: std::sync::mpsc::Sender<PecJobResult>) {
    std::thread::spawn(move || {
        let r = guarded(|| openfatt_pec::test_connection(&cfg, &password).map_err(|e| e.to_string()));
        let _ = tx.send(PecJobResult::Tested(r));
    });
}

#[cfg(test)]
mod sicurezza {
    use super::*;

    /// Una PEC qualunque con una finta ricevuta di consegna e una finta fattura: non si
    /// acquisiscono; i file finiscono nella cartella da controllare. La stessa PEC certificata
    /// dallo SdI invece sì.
    #[test]
    fn pec_non_dallo_sdi_in_quarantena() {
        let store = Store::open_in_memory().unwrap();
        let dir = std::env::temp_dir().join(format!("openfatt-quarantena-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../specs/esempi/IT01234567890_FPR01.xml")).unwrap();
        let msg = |certified: &str, id: &str| InboundMessage {
            message_id: id.into(),
            subject: "Invio File".into(),
            original_from: "sdi23@pec.fatturapa.it".into(),
            notifications: vec![],
            invoices: vec![openfatt_pec::InboundFile { file_name: "IT01234567890_FPR01.xml".into(), content: xml.clone() }],
            metadata: vec![],
            is_pec_receipt: false,
            certified_from: certified.into(),
            receipt: None,
            date: None,
        };
        let sum = process_inbound_in(&store, vec![msg("truffatore@pec.it", "<1@x>"), msg("", "<2@x>")], &dir);
        assert_eq!(sum.invoices, 0);
        assert_eq!(sum.untrusted.len(), 2);
        assert!(store.einvoices(openfatt_store::Direction::In, "", None).unwrap().is_empty());
        assert!(dir.join("IT01234567890_FPR01.xml").exists());
        let sum = process_inbound_in(&store, vec![msg("sdi23@pec.fatturapa.it", "<3@x>")], &dir);
        assert_eq!((sum.invoices, sum.untrusted.len()), (1, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Le ricevute del gestore dicono se una fattura è partita; un allegato che non si legge va
    /// da parte senza fermare gli altri; quello che l'archivio non ha potuto scrivere si
    /// riprova alla lettura dopo.
    #[test]
    fn ricevute_e_messaggi_da_rileggere() {
        use openfatt_pec::{InboundFile, Receipt, ReceiptKind};
        use openfatt_store::{Direction, EInvoiceStatus};
        let store = Store::open_in_memory().unwrap();
        crate::demo::populate(&store).unwrap();
        let dir = std::env::temp_dir().join(format!("openfatt-ricevute-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = store.documents(&openfatt_store::DocFilter { kinds: vec![openfatt_core::model::DocKind::Invoice], ..Default::default() }).unwrap().into_iter().find(|d| d.number.is_some()).unwrap();
        let (e, _) = create_einvoice(&store, doc.id).unwrap();
        let sdi = |id: &str, files: Vec<(&str, &[u8])>| InboundMessage {
            message_id: id.into(),
            subject: "Invio File".into(),
            original_from: "sdi23@pec.fatturapa.it".into(),
            notifications: vec![],
            invoices: files.into_iter().map(|(n, c)| InboundFile { file_name: n.into(), content: c.to_vec() }).collect(),
            metadata: vec![],
            is_pec_receipt: false,
            certified_from: "sdi23@pec.fatturapa.it".into(),
            receipt: None,
            date: chrono::NaiveDate::from_ymd_opt(2026, 3, 14).and_then(|d| d.and_hms_opt(9, 30, 0)),
        };
        let receipt = |id: &str, kind: ReceiptKind, error: &str| InboundMessage {
            is_pec_receipt: true,
            // la ricevuta di consegna porta dentro la nostra fattura: non è una fattura ricevuta
            receipt: Some(Receipt { kind, about: format!("Invio file {}", e.file_name), error: error.into() }),
            certified_from: "posta-certificata@gestore.it".into(),
            original_from: "posta-certificata@gestore.it".into(),
            date: Some(chrono::Local::now().naive_local()),
            ..sdi(id, vec![(e.file_name.as_str(), &e.xml)])
        };
        // l'invio si era interrotto: la ricevuta dice che è partita, senza allarmi
        store.mark_einvoice_unsure(e.id, "Invio interrotto").unwrap();
        let sum = process_inbound_in(&store, vec![receipt("<r1>", ReceiptKind::Accepted, "")], &dir);
        assert_eq!((sum.receipts, sum.untrusted.len(), sum.invoices), (1, 0, 0), "{}", sum.text());
        let now = store.einvoice(e.id).unwrap();
        assert!(now.status == EInvoiceStatus::Sent && !now.unsure);
        // non consegnata: si dice quale fattura e perché
        let sum = process_inbound_in(&store, vec![receipt("<r2>", ReceiptKind::Failed, "casella dello SdI non trovata")], &dir);
        assert!(sum.undelivered.len() == 1 && sum.undelivered[0].contains("casella dello SdI non trovata") && sum.undelivered[0].contains(&now.doc_number), "{:?}", sum.undelivered);
        // un allegato illeggibile si mette da parte, la fattura buona nello stesso giro si acquisisce
        let good = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../specs/esempi/IT01234567890_FPR01.xml")).unwrap();
        let sum = process_inbound_in(&store, vec![sdi("<m1>", vec![("IT01234567890_00009.xml", b"non e' una fattura")]), sdi("<m2>", vec![("IT01234567890_FPR01.xml", &good)])], &dir);
        assert_eq!((sum.unreadable.len(), sum.invoices, sum.errors.len()), (1, 1, 0), "{}", sum.text());
        assert!(dir.join("IT01234567890_00009.xml").exists());
        let got = store.einvoices(Direction::In, "", None).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(store.purchase_date(0, chrono::NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()), chrono::NaiveDate::from_ymd_opt(2026, 3, 1).unwrap());
        assert!(store.mail_already_seen("<m1>").unwrap() && store.mail_already_seen("<m2>").unwrap());
        // una vecchia ricevuta con il nome di un file che adesso è un'altra fattura (archivio
        // ripristinato da una copia): si dice una volta, e il messaggio non si rilegge
        let old = format!(
            r#"<?xml version="1.0"?><types:RicevutaConsegna xmlns:types="http://www.fatturapa.gov.it/sdi/messaggi/v1.0" versione="1.0"><IdentificativoSdI>41</IdentificativoSdI><NomeFile>{}</NomeFile><DataOraRicezione>2020-01-01T10:00:00Z</DataOraRicezione><DataOraConsegna>2020-01-01T10:01:00Z</DataOraConsegna><MessageId>9</MessageId></types:RicevutaConsegna>"#,
            e.file_name
        );
        let m = InboundMessage { notifications: vec![InboundFile { file_name: e.file_name.replace(".xml", "_RC_001.xml"), content: old.into_bytes() }], ..sdi("<m0>", vec![]) };
        let sum = process_inbound_in(&store, vec![m], &dir);
        assert_eq!((sum.notifications, sum.other_files.len(), sum.errors.len(), sum.clean()), (0, 1, 0, false), "{}", sum.text());
        assert_eq!(sum.attention().unwrap().0, "Notifiche non applicate");
        assert!(store.mail_already_seen("<m0>").unwrap() && store.einvoice(e.id).unwrap().sdi_id.is_empty());
        // scarto di una fattura inviata con un altro programma: si dice, anche se qui non c'è
        let ns = r#"<?xml version="1.0"?><types:NotificaScarto xmlns:types="http://www.fatturapa.gov.it/sdi/messaggi/v1.0" versione="1.0"><IdentificativoSdI>42</IdentificativoSdI><NomeFile>IT12345678903_ALTRO.xml</NomeFile><DataOraRicezione>2026-12-01T10:00:00.000+01:00</DataOraRicezione><ListaErrori><Errore><Codice>00404</Codice><Descrizione>Fattura duplicata</Descrizione></Errore></ListaErrori></types:NotificaScarto>"#;
        let m = InboundMessage { notifications: vec![InboundFile { file_name: "IT12345678903_ALTRO_NS_001.xml".into(), content: ns.as_bytes().to_vec() }], ..sdi("<m9>", vec![]) };
        let sum = process_inbound_in(&store, vec![m], &dir);
        assert!((sum.unknown, sum.duplicates, sum.clean()) == (1, 0, false) && sum.text().contains("1 notifica di fatture che non sono in questo archivio"), "{}", sum.text());
        let (title, text) = sum.attention().unwrap();
        assert!(title == "Fatture scartate che non sono in archivio" && text.contains("IT12345678903_ALTRO.xml: 00404 Fattura duplicata"), "{} {}", title, text);
        // archivio che non accetta la fattura: il messaggio resta da leggere
        let two = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../specs/esempi/IT01234567890_FPR02.xml")).unwrap();
        let m3 = || vec![sdi("<m3>", vec![("IT01234567890_FPR02.xml", &two)])];
        store.set_setting(LAST_READ, &chrono::NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()).unwrap();
        // (qui: nessuno ha fatto l'accesso)
        store.save_user(&openfatt_store::User { username: "capo".into(), admin: true, ..Default::default() }, Some("una password lunga")).unwrap();
        let sum = process_inbound_in(&store, m3(), &dir);
        assert_eq!((sum.errors.len(), sum.invoices), (1, 0), "{}", sum.text());
        assert!(!store.mail_already_seen("<m3>").unwrap());
        // e la finestra di lettura non avanza: alla prossima si torna fin lì
        assert_eq!(fetch_window(&store, chrono::NaiveDate::from_ymd_opt(2026, 3, 31).unwrap()), 32);
        store.login("capo", "una password lunga").unwrap();
        assert_eq!(process_inbound_in(&store, m3(), &dir).invoices, 1);
        assert_eq!(fetch_window(&store, chrono::Local::now().date_naive()), 2);
        assert_eq!(fetch_window(&store, chrono::Local::now().date_naive() + chrono::Duration::days(1000)), 400);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn allegati_pericolosi_non_si_aprono() {
        for ok in ["fattura.pdf", "FOTO.JPG", "listino.xlsx", "IT01234567890_00001.xml", "contratto.p7m"] {
            assert!(safe_to_open(ok), "{}", ok);
        }
        for bad in ["fattura.pdf.exe", "documento.js", "avviso.hta", "collegamento.lnk", "macro.docm", "foglio.xlsm", "script.ps1", "pagina.html", "archivio.zip", "senza_estensione", "fattura.pdf.", "x.scr", "x.bat", "x.cmd", "x.vbs", "x.msi"] {
            assert!(!safe_to_open(bad), "{}", bad);
        }
    }

    #[test]
    fn nomi_dei_file_temporanei_sicuri() {
        assert_eq!(safe_name("..\\..\\Windows\\evil.dll"), "_.._Windows_evil.dll");
        assert_eq!(safe_name("../../x.pdf"), "_.._x.pdf");
        assert_eq!(safe_name("a&b^c%d.pdf"), "a_b_c_d.pdf");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name("fattura.pdf..."), "fattura.pdf");
        assert!(safe_name(&"a".repeat(500)).len() <= 150);
        // un nome lungo tiene la sua estensione, e quella che conta è l'ultima
        let long = safe_name(&format!("{}.pdf", "a".repeat(500)));
        assert!(long.len() == 150 && long.ends_with(".pdf"));
        assert!(safe_name(&format!("{}.exe{}.pdf", "a".repeat(146), "b".repeat(300))).ends_with(".pdf"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_core::dec;
    use openfatt_core::model::*;

    fn pfx_path() -> String {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/openfatt-sign/tests/data/test-firma.pfx").display().to_string()
    }

    /// Un ente pubblico in un file CSV si riconosce dal codice dell'ufficio, e la sua fattura è per
    /// la PA. Quello importato da una versione che non lo riconosceva riceve uno scarto dallo SdI:
    /// corretta la scheda, la stessa fattura si rifà giusta.
    #[test]
    fn ente_pubblico_dal_csv_alla_fattura() {
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let read = openfatt_interop::csv::parties_from_csv("Denominazione;Codice fiscale;Indirizzo;CAP;Comune;Provincia;Codice destinatario\nComune di Prova;00355870221;Piazza 1;38122;Trento;TN;ufabcd\n", PartyRole::Customer);
        assert_eq!((read.items.len(), read.warnings.len()), (1, 0));
        assert_eq!(s.import_parties(&read.items).unwrap().created, 1);
        let town = || s.find_party_by_tax_id("", "00355870221").unwrap().unwrap();
        let v22 = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        // come scegliendo il cliente in una fattura nuova
        let invoice = || {
            let mut e = crate::ui::editor::Editor::new(&s, Document::new(DocKind::Invoice));
            e.doc.lines = vec![DocLine { description: "Arredi".into(), qty: dec!(1), unit_price: dec!(500), vat: v22.clone(), ..Default::default() }];
            e.start_for(&s, &mut crate::ui::Msgs::default(), town());
            e.doc.payment_id = s.payment_methods().unwrap().first().map(|p| p.id);
            s.issue_document(s.save_document(&e.doc).unwrap().id).unwrap()
        };
        let sent = |id: i64| {
            let (e, issues) = create_einvoice(&s, id).unwrap();
            let xml = String::from_utf8_lossy(&e.xml).to_string();
            let tags = ["FormatoTrasmissione", "CodiceDestinatario", "EsigibilitaIVA", "ImportoPagamento"];
            let read = tags.map(|t| xml.split(&format!("<{}>", t)).nth(1).and_then(|x| x.split('<').next()).unwrap_or("-").to_string());
            (e, read, issues.into_iter().find(|i| i.code == "GA-DEST").map(|i| i.message).unwrap_or_default())
        };
        let right = ["FPA12", "UFABCD", "S", "500.00"].map(String::from);
        let (_, xml, warning) = sent(invoice().id);
        assert_eq!((xml, warning.as_str()), (right.clone(), ""));

        // importato quando il programma non lo riconosceva: ora lo dice, prima dell'invio
        s.save_party(&Party { is_pa: false, ..town() }).unwrap();
        let old = invoice();
        let (e, xml, warning) = sent(old.id);
        assert_eq!(xml, ["FPR12", "0000000", "I", "610.00"].map(String::from));
        assert!(warning.contains("(UFABCD) è di 6 caratteri, come quelli degli uffici pubblici") && warning.contains("00399"), "{}", warning);
        // inviata lo stesso: scartata
        s.mark_einvoice_sent(e.id, "test").unwrap();
        let ns = format!(
            r#"<?xml version="1.0"?><types:NotificaScarto xmlns:types="http://www.fatturapa.gov.it/sdi/messaggi/v1.0" versione="1.0"><IdentificativoSdI>9</IdentificativoSdI><NomeFile>{}</NomeFile><DataOraRicezione>{}T10:00:00.000+01:00</DataOraRicezione><ListaErrori><Errore><Codice>00399</Codice><Descrizione>CodiceFiscale del CessionarioCommittente presente nell'anagrafica IPA</Descrizione></Errore></ListaErrori></types:NotificaScarto>"#,
            e.file_name,
            chrono::Local::now().format("%Y-%m-%d")
        );
        let mut sum = InboundSummary::default();
        import_file(&s, &e.file_name.replace(".xml", "_NS_001.xml"), ns.as_bytes(), &mut sum);
        assert_eq!((sum.notifications, s.einvoice(e.id).unwrap().status), (1, openfatt_store::EInvoiceStatus::Rejected), "{:?}", sum.errors);
        // si corregge la scheda e si rifà la stessa fattura
        s.save_party(&Party { is_pa: true, ..town() }).unwrap();
        s.revert_to_draft(old.id).unwrap();
        let again = s.issue_document(old.id).unwrap();
        assert_eq!((again.number, again.date), (old.number, old.date));
        let (_, xml, warning) = sent(old.id);
        assert_eq!((xml, warning.as_str()), (right, ""));
    }

    /// Fattura alla PA: avviso di firma, firma con .pfx, payload .p7m, notifica abbinata.
    #[test]
    fn pa_invoice_signature_flow() {
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let pa = s
            .save_party(&Party {
                name: "Comune di Prova".into(),
                vat_number: "00355870221".into(),
                tax_code: "00355870221".into(),
                address: "Piazza Municipio 1".into(),
                zip: "38122".into(),
                city: "Trento".into(),
                province: "TN".into(),
                sdi_code: "UFABCD".into(),
                is_pa: true,
                ..Default::default()
            })
            .unwrap();
        let v22 = s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap();
        let mut d = Document::new(DocKind::Invoice);
        d.party_id = Some(pa.id);
        d.vat_liability = "S".into();
        d.related.push(RelatedDoc { kind: "ORDINE".into(), number: "DET-12".into(), cig: "Z0A1B2C3D4".into(), ..Default::default() });
        d.lines.push(DocLine { description: "Fornitura arredi".into(), qty: dec!(1), unit_price: dec!(500), vat: VatRef::from_code(&v22), ..Default::default() });
        let d = s.save_document(&d).unwrap();
        let d = s.issue_document(d.id).unwrap();

        // senza firma: generata con avviso, non firmata
        let (e, issues) = create_einvoice(&s, d.id).unwrap();
        assert!(e.is_pa());
        assert!(!e.is_signed());
        assert!(issues.iter().any(|i| i.code == "GA-FIRMA"));

        // un .p7m con contenuto diverso viene rifiutato
        let other = openfatt_sign::sign_with_pfx_bytes(b"<altro/>", &std::fs::read(pfx_path()).unwrap(), "prova").unwrap();
        assert!(attach_external_signature(&s, e.id, &other).is_err());

        // firma con certificato .pfx configurato
        s.set_setting("signature", &SignConfig { source: openfatt_sign::SignSource::Pfx { path: pfx_path() }, ..Default::default() }).unwrap();
        assert!(sign_einvoice(&s, e.id, "sbagliata").is_err());
        let signed = sign_einvoice(&s, e.id, "prova").unwrap();
        assert!(signed.is_signed());
        assert!(signed.file_name.ends_with(".xml.p7m"), "{}", signed.file_name);
        let (name, payload) = signed.payload();
        assert!(name.ends_with(".p7m"));
        assert_eq!(openfatt_fatturapa::p7m::extract(payload).unwrap(), signed.xml);
        let v = openfatt_sign::verify(payload).unwrap();
        assert!(v.cades && v.sha256);
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/xsd-samples-firma");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join(name), payload).unwrap();
        std::fs::write(out.join(name.trim_end_matches(".p7m")), &signed.xml).unwrap();

        // la notifica dello SdI riporta il nome .xml.p7m e va abbinata
        s.mark_einvoice_sent(e.id, "test").unwrap();
        let rc = format!(
            r#"<?xml version="1.0"?><types:RicevutaConsegna xmlns:types="http://www.fatturapa.gov.it/sdi/messaggi/v1.0" versione="1.0"><IdentificativoSdI>7</IdentificativoSdI><NomeFile>{}</NomeFile><DataOraRicezione>{today}T10:00:00Z</DataOraRicezione><DataOraConsegna>{today}T10:01:00Z</DataOraConsegna><MessageId>1</MessageId></types:RicevutaConsegna>"#,
            name,
            today = chrono::Local::now().format("%Y-%m-%d")
        );
        let mut sum = InboundSummary::default();
        import_file(&s, &name.replace(".xml.p7m", "_RC_001.xml"), rc.as_bytes(), &mut sum);
        assert_eq!(sum.notifications, 1, "{:?}", sum.errors);
        assert_eq!(s.einvoice(e.id).unwrap().status, openfatt_store::EInvoiceStatus::Delivered);
        // dopo l'invio la firma non si può più togliere
        assert!(s.remove_signature(e.id).is_err());
    }
}
