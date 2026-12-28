//! Canale PEC verso il Sistema di Interscambio.
//!
//! - Invio: messaggio PEC all'indirizzo dello SdI con la fattura in allegato. Il primo
//!   invio va a sdi01@pec.fatturapa.it; lo SdI risponde da un indirizzo dedicato
//!   (sdiNN@pec.fatturapa.it) da usare per gli invii successivi.
//! - Ricezione: lettura IMAP della casella PEC; le ricevute PEC contengono il messaggio
//!   originale in `postacert.eml`, dal quale si estraggono notifiche e fatture.
//!
//! La classificazione dei messaggi è una funzione pura (`classify_message`), testabile
//! senza rete.

pub mod mail;

use mail_parser::{Message, MessageParser, MimeHeaders, PartType};
use serde::{Deserialize, Serialize};

pub const SDI_FIRST_ADDRESS: &str = "sdi01@pec.fatturapa.it";
/// Dimensione massima del messaggio accettata dallo SdI via PEC.
pub const MAX_MESSAGE_BYTES: usize = 30 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum TlsMode {
    /// TLS implicito (porta 465 SMTP / 993 IMAP)
    #[default]
    Implicit,
    /// STARTTLS (porta 587 SMTP)
    StartTls,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PecConfig {
    /// Indirizzo PEC del mittente.
    pub address: String,
    /// Nome utente (di norma coincide con l'indirizzo).
    pub username: String,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_tls: TlsMode,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_folder: String,
    /// Indirizzo SdI a cui inviare (aggiornato automaticamente dopo la prima risposta).
    pub sdi_address: String,
    /// Giorni da rileggere nella casella a ogni controllo.
    pub fetch_days: u32,
}

impl Default for PecConfig {
    fn default() -> Self {
        PecConfig {
            address: String::new(),
            username: String::new(),
            smtp_host: String::new(),
            smtp_port: 465,
            smtp_tls: TlsMode::Implicit,
            imap_host: String::new(),
            imap_port: 993,
            imap_folder: "INBOX".into(),
            sdi_address: SDI_FIRST_ADDRESS.into(),
            fetch_days: 30,
        }
    }
}

/// Impostazioni note dei principali gestori PEC (da verificare con il proprio gestore).
pub fn provider_presets() -> Vec<(&'static str, &'static str, u16, &'static str, u16)> {
    vec![
        ("Aruba PEC", "smtps.pec.aruba.it", 465, "imaps.pec.aruba.it", 993),
        ("Legalmail (InfoCert)", "sendm.cert.legalmail.it", 465, "mbox.cert.legalmail.it", 993),
        ("Namirial / Sicurezza Postale", "smtps.sicurezzapostale.it", 465, "imaps.sicurezzapostale.it", 993),
        ("Register.it PEC", "smtps.pec.register.it", 465, "imaps.pec.register.it", 993),
    ]
}

#[derive(Debug)]
pub enum PecError {
    Config(String),
    Smtp(String),
    /// Collegamento caduto mentre il messaggio partiva: può essere arrivato oppure no
    Uncertain(String),
    /// Nome utente o password rifiutati dal server
    Auth(String),
    Imap(String),
    Message(String),
}

impl std::fmt::Display for PecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PecError::Config(s) => write!(f, "Configurazione PEC: {}", s),
            PecError::Smtp(s) => write!(f, "Invio PEC non riuscito: {}", s),
            PecError::Uncertain(s) => write!(f, "Il collegamento è caduto durante l'invio: {}", s),
            PecError::Auth(s) => write!(f, "Il server non accetta il nome utente o la password della casella: {}", s),
            PecError::Imap(s) => write!(f, "Lettura casella PEC non riuscita: {}", s),
            PecError::Message(s) => write!(f, "Messaggio non valido: {}", s),
        }
    }
}
impl std::error::Error for PecError {}

impl PecConfig {
    pub fn validate(&self) -> Result<(), PecError> {
        if !self.address.contains('@') {
            return Err(PecError::Config("indirizzo PEC mancante".into()));
        }
        if self.smtp_host.trim().is_empty() || self.imap_host.trim().is_empty() {
            return Err(PecError::Config("server SMTP/IMAP mancanti".into()));
        }
        if !self.sdi_address.ends_with("@pec.fatturapa.it") {
            return Err(PecError::Config("l'indirizzo SdI deve essere del dominio pec.fatturapa.it".into()));
        }
        Ok(())
    }
    fn user(&self) -> &str {
        if self.username.trim().is_empty() {
            self.address.trim()
        } else {
            self.username.trim()
        }
    }
}

/// Costruisce il messaggio di invio (senza spedirlo): utile per anteprima e test.
pub fn build_invoice_message(cfg: &PecConfig, file_name: &str, content: &[u8]) -> Result<lettre::Message, PecError> {
    use lettre::message::{header::ContentType, Attachment, MultiPart, SinglePart};
    if content.len() > MAX_MESSAGE_BYTES {
        return Err(PecError::Message("il file supera i 30 MB ammessi dallo SdI via PEC".into()));
    }
    let from = cfg.address.trim().parse().map_err(|e| PecError::Config(format!("mittente non valido: {}", e)))?;
    let to = cfg.sdi_address.trim().parse().map_err(|e| PecError::Config(format!("destinatario non valido: {}", e)))?;
    let ctype = if file_name.to_ascii_lowercase().ends_with(".p7m") { "application/pkcs7-mime" } else { "application/xml" };
    lettre::Message::builder()
        .from(from)
        .to(to)
        .subject(format!("{}{}", SUBJECT, file_name))
        .multipart(
            MultiPart::mixed()
                .singlepart(SinglePart::plain(format!("Trasmissione al Sistema di Interscambio del file {}.", file_name)))
                .singlepart(Attachment::new(file_name.to_string()).body(content.to_vec(), ContentType::parse(ctype).unwrap())),
        )
        .map_err(|e| PecError::Message(e.to_string()))
}

/// Invia una fattura allo SdI. Restituisce una descrizione dell'invio.
pub fn send_invoice(cfg: &PecConfig, password: &str, file_name: &str, content: &[u8]) -> Result<String, PecError> {
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::{SmtpTransport, Transport};
    cfg.validate()?;
    let msg = build_invoice_message(cfg, file_name, content)?;
    let builder = match cfg.smtp_tls {
        TlsMode::Implicit => SmtpTransport::relay(cfg.smtp_host.trim()),
        TlsMode::StartTls => SmtpTransport::starttls_relay(cfg.smtp_host.trim()),
    }
    .map_err(|e| PecError::Smtp(e.to_string()))?;
    let mailer = builder
        .port(cfg.smtp_port)
        .credentials(Credentials::new(cfg.user().to_string(), password.to_string()))
        .timeout(Some(std::time::Duration::from_secs(60)))
        .build();
    // prima il collegamento e l'accesso: se non riescono, di sicuro non è partito niente
    if !mailer.test_connection().map_err(smtp_error)? {
        return Err(PecError::Smtp("il server SMTP non risponde".into()));
    }
    mailer.send(&msg).map_err(|e| if refused(&e) { smtp_error(e) } else { PecError::Uncertain(e.to_string()) })?;
    Ok(format!("PEC inviata da {} a {}", cfg.address, cfg.sdi_address))
}

/// Il server ha rifiutato il messaggio (o il messaggio era sbagliato): non è partito.
fn refused(e: &lettre::transport::smtp::Error) -> bool {
    e.is_permanent() || e.is_transient() || e.is_client()
}

/// Errore del server SMTP, riconoscendo la password sbagliata.
fn smtp_error(e: lettre::transport::smtp::Error) -> PecError {
    match e.status().map(u16::from) {
        Some(530 | 534 | 535) => PecError::Auth(e.to_string()),
        _ => PecError::Smtp(e.to_string()),
    }
}

/// Verifica le credenziali collegandosi ai server SMTP e IMAP.
pub fn test_connection(cfg: &PecConfig, password: &str) -> Result<String, PecError> {
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::SmtpTransport;
    cfg.validate()?;
    let builder = match cfg.smtp_tls {
        TlsMode::Implicit => SmtpTransport::relay(cfg.smtp_host.trim()),
        TlsMode::StartTls => SmtpTransport::starttls_relay(cfg.smtp_host.trim()),
    }
    .map_err(|e| PecError::Smtp(e.to_string()))?;
    let mailer = builder.port(cfg.smtp_port).credentials(Credentials::new(cfg.user().to_string(), password.to_string())).build();
    let ok = mailer.test_connection().map_err(smtp_error)?;
    if !ok {
        return Err(PecError::Smtp("il server SMTP non risponde".into()));
    }
    let mut session = imap_session(cfg, password)?;
    let mbox = session.select(&cfg.imap_folder).map_err(|e| PecError::Imap(e.to_string()))?;
    let _ = session.logout();
    Ok(format!("Connessione riuscita: SMTP ok, IMAP ok ({} in {})", if mbox.exists == 1 { "1 messaggio".to_string() } else { format!("{} messaggi", mbox.exists) }, cfg.imap_folder))
}

/// Attesa massima per collegarsi alla casella e per ogni risposta del server.
const CONNECT: std::time::Duration = std::time::Duration::from_secs(20);
const ANSWER: std::time::Duration = std::time::Duration::from_secs(60);

fn imap_session(cfg: &PecConfig, password: &str) -> Result<imap::Session<native_tls::TlsStream<std::net::TcpStream>>, PecError> {
    let tls = native_tls::TlsConnector::builder().build().map_err(|e| PecError::Imap(e.to_string()))?;
    let host = cfg.imap_host.trim();
    // con un limite di tempo: un server che non risponde lascerebbe la lettura appesa per sempre
    let addrs: Vec<std::net::SocketAddr> = std::net::ToSocketAddrs::to_socket_addrs(&(host, cfg.imap_port)).map_err(|e| PecError::Imap(format!("server {} non trovato: {}", host, e)))?.collect();
    let mut last = format!("server {} non trovato", host);
    let mut stream = None;
    for a in &addrs {
        match std::net::TcpStream::connect_timeout(a, CONNECT) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = e.to_string(),
        }
    }
    let stream = stream.ok_or(PecError::Imap(last))?;
    let io = |e: std::io::Error| PecError::Imap(e.to_string());
    stream.set_read_timeout(Some(ANSWER)).map_err(io)?;
    stream.set_write_timeout(Some(ANSWER)).map_err(io)?;
    let secure = tls.connect(host, stream).map_err(|e| PecError::Imap(e.to_string()))?;
    let mut client = imap::Client::new(secure);
    client.read_greeting().map_err(|e| PecError::Imap(e.to_string()))?;
    imap_login(client, cfg.user(), password)
}

fn imap_login<S: std::io::Read + std::io::Write>(client: imap::Client<S>, user: &str, password: &str) -> Result<imap::Session<S>, PecError> {
    client.login(user, password).map_err(|(e, _)| match e {
        imap::Error::No(s) => PecError::Auth(s),
        e => PecError::Imap(format!("accesso non riuscito: {}", e)),
    })
}

/// Un file rilevante estratto da un messaggio PEC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundFile {
    pub file_name: String,
    pub content: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundMessage {
    pub message_id: String,
    pub subject: String,
    /// Mittente del messaggio originale (es. sdi23@pec.fatturapa.it).
    pub original_from: String,
    /// Notifiche SdI (RC, NS, MC, NE, DT, AT, ...).
    pub notifications: Vec<InboundFile>,
    /// Fatture ricevute (.xml o .xml.p7m).
    pub invoices: Vec<InboundFile>,
    /// File metadati (MT) che accompagnano le fatture ricevute.
    pub metadata: Vec<InboundFile>,
    /// È una ricevuta della PEC (accettazione/consegna del gestore), non un messaggio SdI.
    pub is_pec_receipt: bool,
    /// Mittente certificato dal gestore PEC (daticert.xml, o "Per conto di:" della busta):
    /// lo scrive il gestore, non chi spedisce. Vuoto se il messaggio non è posta certificata.
    pub certified_from: String,
    /// Ricevuta del gestore per un nostro invio.
    pub receipt: Option<Receipt>,
    /// Quando è arrivato il messaggio (data della busta del gestore, ora locale).
    pub date: Option<chrono::NaiveDateTime>,
}

/// Che cosa dice una ricevuta del gestore PEC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptKind {
    Accepted,
    Delivered,
    /// Dopo 12 ore non è ancora stata consegnata
    Late,
    /// Non accettata, o non consegnata
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub kind: ReceiptKind,
    /// Oggetto del messaggio a cui si riferisce
    pub about: String,
    /// Motivo, per gli esiti negativi
    pub error: String,
}

impl Receipt {
    /// File della fattura inviata, dall'oggetto che gli dà [`build_invoice_message`].
    pub fn invoice_file(&self) -> Option<&str> {
        let name = self.about.split_once(SUBJECT)?.1.trim();
        let low = name.to_ascii_lowercase();
        (low.ends_with(".xml") || low.ends_with(".p7m")).then_some(name)
    }
}

/// Inizio dell'oggetto dei messaggi inviati allo SdI, prima del nome del file.
const SUBJECT: &str = "Invio file ";

impl InboundMessage {
    pub fn is_from_sdi(&self) -> bool {
        self.original_from.to_ascii_lowercase().ends_with("@pec.fatturapa.it")
    }
    /// Arriva davvero dallo SdI: posta certificata il cui mittente, attestato dal gestore
    /// PEC, è una casella dello SdI. Chiunque abbia una PEC può scrivere all'azienda con
    /// allegati che sembrano notifiche o fatture: quelli non si acquisiscono da soli.
    pub fn is_certified_from_sdi(&self) -> bool {
        let sdi = |a: &str| {
            let a = a.trim().to_ascii_lowercase();
            a.ends_with("@pec.fatturapa.it") && a.len() > "@pec.fatturapa.it".len() && !a.contains(char::is_whitespace)
        };
        sdi(&self.certified_from) && (self.original_from.is_empty() || sdi(&self.original_from))
    }
    pub fn is_relevant(&self) -> bool {
        !self.notifications.is_empty() || !self.invoices.is_empty()
    }
}

fn first_address(m: &Message) -> String {
    m.from()
        .and_then(|a| a.first())
        .and_then(|a| a.address())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// Mittente certificato da daticert.xml, solo per i messaggi di posta certificata.
fn daticert_sender(xml: &[u8]) -> Option<String> {
    let t = String::from_utf8_lossy(xml);
    let tipo = t.split("tipo=\"").nth(1)?.split('"').next()?.trim().to_ascii_lowercase();
    if tipo != "posta-certificata" {
        return None;
    }
    let from = t.split("<mittente>").nth(1)?.split("</mittente>").next()?.trim().to_string();
    (!from.is_empty()).then_some(from)
}

/// "Per conto di: sdi23@pec.fatturapa.it" nel nome del mittente della busta del gestore.
fn on_behalf_of(m: &Message) -> Option<String> {
    let name = m.from()?.first()?.name()?.to_string();
    let rest = name.split_once("Per conto di:")?.1.trim();
    let addr = rest.trim_matches(|c: char| c == '<' || c == '>' || c == '"' || c.is_whitespace());
    addr.contains('@').then(|| addr.to_string())
}

fn collect_files(m: &Message, out: &mut Vec<InboundFile>, inner: &mut Option<String>, depth: usize) {
    if depth > 4 {
        return;
    }
    for part in m.attachments() {
        let name = part.attachment_name().unwrap_or("").to_string();
        if let PartType::Message(nested) = &part.body {
            // postacert.eml: messaggio originale incapsulato dal gestore PEC
            if inner.is_none() {
                *inner = Some(first_address(nested));
            }
            collect_files(nested, out, inner, depth + 1);
            continue;
        }
        if name.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower == "daticert.xml" || lower.ends_with(".p7s") || lower == "postacert.eml" {
            if lower == "postacert.eml" {
                if let Some(nested) = MessageParser::default().parse(part.contents()) {
                    if inner.is_none() {
                        *inner = Some(first_address(&nested));
                    }
                    collect_files(&nested, out, inner, depth + 1);
                }
            }
            continue;
        }
        out.push(InboundFile { file_name: name, content: part.contents().to_vec() });
    }
}

/// Analizza un messaggio (formato RFC 822) e ne estrae notifiche e fatture.
pub fn classify_message(raw: &[u8]) -> Result<InboundMessage, PecError> {
    let m = MessageParser::default().parse(raw).ok_or_else(|| PecError::Message("formato email non riconosciuto".into()))?;
    let message_id = m.message_id().map(|s| s.to_string()).unwrap_or_else(|| {
        // in assenza di Message-ID si usa un'impronta del contenuto
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        raw.hash(&mut h);
        format!("nomsgid-{:x}", h.finish())
    });
    let subject = m.subject().unwrap_or("").to_string();
    let mut files = Vec::new();
    let mut inner_from = None;
    collect_files(&m, &mut files, &mut inner_from, 0);
    // mittente certificato: solo dalla busta esterna del gestore, se è posta certificata
    let transport = m.header_raw("X-Trasporto").map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let certified_from = if transport == "posta-certificata" {
        m.attachments()
            .find(|p| p.attachment_name().is_some_and(|n| n.eq_ignore_ascii_case("daticert.xml")))
            .and_then(|p| daticert_sender(p.contents()))
            .or_else(|| on_behalf_of(&m))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let kind = match m.header_raw("X-Ricevuta").map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("accettazione") => Some(ReceiptKind::Accepted),
        Some("avvenuta-consegna") => Some(ReceiptKind::Delivered),
        Some("preavviso-errore-consegna") => Some(ReceiptKind::Late),
        Some("non-accettazione" | "errore-consegna" | "rilevazione-virus") => Some(ReceiptKind::Failed),
        _ => None,
    };
    let receipt = kind.map(|kind| {
        // l'oggetto originale e il motivo stanno in daticert.xml; l'oggetto della ricevuta lo
        // ripete dopo "ACCETTAZIONE:", "AVVISO DI MANCATA CONSEGNA:"...
        let cert = m.attachments().find(|p| p.attachment_name().is_some_and(|n| n.eq_ignore_ascii_case("daticert.xml"))).map(|p| String::from_utf8_lossy(p.contents()).into_owned()).unwrap_or_default();
        let tag = |t: &str| cert.split_once(&format!("<{}>", t)).and_then(|(_, r)| r.split_once(&format!("</{}>", t))).map(|(v, _)| v.trim().to_string()).unwrap_or_default();
        let about = Some(tag("oggetto")).filter(|o| o.contains(SUBJECT)).unwrap_or_else(|| subject.clone());
        Receipt { kind, about, error: tag("errore-esteso") }
    });
    let is_receipt = receipt.is_some() || m.header_raw("X-Ricevuta").is_some();
    let mut msg = InboundMessage {
        message_id,
        subject,
        original_from: inner_from.unwrap_or_else(|| first_address(&m)),
        notifications: vec![],
        invoices: vec![],
        metadata: vec![],
        is_pec_receipt: is_receipt,
        certified_from,
        receipt,
        date: m.date().and_then(|d| chrono::DateTime::from_timestamp(d.to_timestamp(), 0)).map(|d| d.with_timezone(&chrono::Local).naive_local()),
    };
    // la ricevuta di consegna riporta in allegato il messaggio inviato, con la nostra fattura:
    // non è una fattura ricevuta
    let files = if is_receipt { Vec::new() } else { files };
    for f in files {
        let lower = f.file_name.to_ascii_lowercase();
        if !(lower.ends_with(".xml") || lower.ends_with(".p7m") || lower.ends_with(".zip")) {
            continue;
        }
        match openfatt_fatturapa::naming::parse_file_name(&f.file_name).and_then(|p| p.message_type) {
            Some(t) if t == "MT" => msg.metadata.push(f),
            Some(_) => msg.notifications.push(f),
            None => msg.invoices.push(f),
        }
    }
    Ok(msg)
}

fn imap_date(days_ago: u32) -> String {
    let d = chrono::Local::now().date_naive() - chrono::Duration::days(days_ago as i64);
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    use chrono::Datelike;
    format!("{:02}-{}-{}", d.day(), M[d.month0() as usize], d.year())
}

/// Legge i messaggi degli ultimi `days` giorni della casella PEC (almeno quelli delle opzioni).
/// `seen` indica i Message-ID già elaborati.
pub fn fetch_messages(cfg: &PecConfig, password: &str, days: u32, seen: &dyn Fn(&str) -> bool) -> Result<Vec<InboundMessage>, PecError> {
    cfg.validate()?;
    let mut session = imap_session(cfg, password)?;
    let out = read_folder(&mut session, &cfg.imap_folder, cfg.fetch_days.max(days).max(1), seen)?;
    let _ = session.logout();
    Ok(out)
}

/// Messaggi nuovi di una cartella. Prima si leggono solo le intestazioni: i messaggi già
/// elaborati, con i loro allegati, non si scaricano di nuovo a ogni controllo.
fn read_folder<S: std::io::Read + std::io::Write>(session: &mut imap::Session<S>, folder: &str, days: u32, seen: &dyn Fn(&str) -> bool) -> Result<Vec<InboundMessage>, PecError> {
    let failed = |e: imap::Error| PecError::Imap(e.to_string());
    session.select(folder).map_err(failed)?;
    let uids = session.uid_search(format!("SINCE {}", imap_date(days))).map_err(failed)?;
    let mut uids: Vec<u32> = uids.into_iter().collect();
    uids.sort();
    let mut known = std::collections::HashSet::new();
    for chunk in uids.chunks(200) {
        // BODY.PEEK non modifica il flag "letto" sul server
        let heads = session.uid_fetch(uid_set(chunk), "(UID BODY.PEEK[HEADER])").map_err(failed)?;
        for f in heads.iter() {
            let id = f.header().and_then(|h| MessageParser::default().parse(h)).and_then(|m| m.message_id().map(str::to_string));
            if let (Some(uid), true) = (f.uid, id.is_some_and(|i| seen(&i))) {
                known.insert(uid);
            }
        }
    }
    uids.retain(|u| !known.contains(u));
    let mut out = Vec::new();
    for chunk in uids.chunks(10) {
        let fetched = session.uid_fetch(uid_set(chunk), "BODY.PEEK[]").map_err(failed)?;
        for f in fetched.iter() {
            let Some(body) = f.body() else { continue };
            match classify_message(body) {
                Ok(m) => {
                    if !seen(&m.message_id) {
                        out.push(m);
                    }
                }
                Err(_) => continue,
            }
        }
    }
    Ok(out)
}

fn uid_set(uids: &[u32]) -> String {
    uids.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pec_envelope(inner: &str) -> String {
        format!(
            "From: \"Per conto di: sdi23@pec.fatturapa.it\" <posta-certificata@pec.aruba.it>\r\n\
To: azienda@pec.example.it\r\n\
Subject: POSTA CERTIFICATA: Notifica di scarto\r\n\
Date: Tue, 10 Feb 2026 12:00:00 +0100\r\n\
Message-ID: <opec-123@pec.aruba.it>\r\n\
X-Trasporto: posta-certificata\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"OUTER\"\r\n\r\n\
--OUTER\r\nContent-Type: text/plain\r\n\r\nMessaggio di posta certificata\r\n\
--OUTER\r\nContent-Type: application/xml; name=\"daticert.xml\"\r\nContent-Disposition: attachment; filename=\"daticert.xml\"\r\n\r\n<postacert tipo=\"posta-certificata\" errore=\"nessuno\"><intestazione><mittente>sdi23@pec.fatturapa.it</mittente></intestazione></postacert>\r\n\
--OUTER\r\nContent-Type: message/rfc822; name=\"postacert.eml\"\r\nContent-Disposition: attachment; filename=\"postacert.eml\"\r\n\r\n{}\r\n\
--OUTER--\r\n",
            inner
        )
    }

    #[test]
    fn extracts_notification_from_pec_envelope() {
        let inner = "From: sdi23@pec.fatturapa.it\r\n\
To: azienda@pec.example.it\r\n\
Subject: Notifica di scarto\r\n\
Message-ID: <sdi-1@pec.fatturapa.it>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"INNER\"\r\n\r\n\
--INNER\r\nContent-Type: text/plain\r\n\r\nNotifica\r\n\
--INNER\r\nContent-Type: application/xml; name=\"IT01234567890_00001_NS_001.xml\"\r\nContent-Disposition: attachment; filename=\"IT01234567890_00001_NS_001.xml\"\r\nContent-Transfer-Encoding: base64\r\n\r\nPE5vdGlmaWNhU2NhcnRvLz4=\r\n\
--INNER--";
        let raw = pec_envelope(inner);
        let m = classify_message(raw.as_bytes()).unwrap();
        assert_eq!(m.original_from, "sdi23@pec.fatturapa.it");
        assert!(m.is_from_sdi());
        assert!(m.is_certified_from_sdi());
        assert_eq!(m.date.unwrap().date().to_string(), "2026-02-10");
        assert_eq!(m.notifications.len(), 1);
        assert_eq!(m.notifications[0].file_name, "IT01234567890_00001_NS_001.xml");
        assert_eq!(m.notifications[0].content, b"<NotificaScarto/>");
        assert!(m.invoices.is_empty());
    }

    /// Notifiche false: chiunque abbia una PEC (o una email normale) può scrivere alla casella.
    #[test]
    fn notifiche_false_non_risultano_dallo_sdi() {
        let inner = "From: sdi23@pec.fatturapa.it\r\nTo: azienda@pec.example.it\r\nSubject: Ricevuta di consegna\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"INNER\"\r\n\r\n\
--INNER\r\nContent-Type: application/xml; name=\"IT01234567890_00001_RC_001.xml\"\r\nContent-Disposition: attachment; filename=\"IT01234567890_00001_RC_001.xml\"\r\n\r\n<RicevutaConsegna/>\r\n\
--INNER--";
        // 1. PEC di un estraneo che nel messaggio interno si spaccia per lo SdI: il gestore
        //    certifica il vero mittente
        let forged = pec_envelope(inner).replace("<mittente>sdi23@pec.fatturapa.it</mittente>", "<mittente>truffatore@pec.it</mittente>").replace("Per conto di: sdi23@pec.fatturapa.it", "Per conto di: truffatore@pec.it");
        let m = classify_message(forged.as_bytes()).unwrap();
        assert!(m.is_from_sdi(), "il messaggio interno dice SdI...");
        assert!(!m.is_certified_from_sdi(), "...ma il gestore certifica un altro mittente");
        // 2. email normale (anomalia di trasporto) che finge di essere PEC dello SdI
        let plain = pec_envelope(inner).replace("X-Trasporto: posta-certificata", "X-Trasporto: errore");
        assert!(!classify_message(plain.as_bytes()).unwrap().is_certified_from_sdi());
        // 3. senza busta PEC: il solo messaggio interno
        assert!(!classify_message(inner.as_bytes()).unwrap().is_certified_from_sdi());
        // 4. busta senza daticert.xml: vale il "Per conto di" del gestore
        let no_cert = pec_envelope(inner);
        let start = no_cert.find("--OUTER\r\nContent-Type: application/xml; name=\"daticert.xml\"").unwrap();
        let end = no_cert[start..].find("--OUTER\r\nContent-Type: message/rfc822").unwrap() + start;
        let no_cert = format!("{}{}", &no_cert[..start], &no_cert[end..]);
        assert!(classify_message(no_cert.as_bytes()).unwrap().is_certified_from_sdi());
    }

    #[test]
    fn extracts_received_invoice_and_metadata() {
        let inner = "From: sdi05@pec.fatturapa.it\r\nTo: a@b.it\r\nSubject: Invio File 123\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"I\"\r\n\r\n\
--I\r\nContent-Type: application/octet-stream; name=\"IT09876543210_A1B2C.xml.p7m\"\r\nContent-Disposition: attachment; filename=\"IT09876543210_A1B2C.xml.p7m\"\r\nContent-Transfer-Encoding: base64\r\n\r\nAAEC\r\n\
--I\r\nContent-Type: application/xml; name=\"IT09876543210_A1B2C_MT_001.xml\"\r\nContent-Disposition: attachment; filename=\"IT09876543210_A1B2C_MT_001.xml\"\r\n\r\n<MetadatiInvioFile/>\r\n\
--I--";
        let m = classify_message(pec_envelope(inner).as_bytes()).unwrap();
        assert_eq!(m.invoices.len(), 1);
        assert_eq!(m.invoices[0].content, vec![0u8, 1, 2]);
        assert_eq!(m.metadata.len(), 1);
    }

    fn receipt(header: &str, extra: &str, inner: &str) -> String {
        format!(
            "From: posta-certificata@pec.aruba.it\r\n\
To: azienda@pec.example.it\r\n\
Subject: CONSEGNA: Invio file IT01234567890_00001.xml\r\n\
Message-ID: <{}@pec.aruba.it>\r\n\
X-Ricevuta: {}\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"OUTER\"\r\n\r\n\
--OUTER\r\nContent-Type: text/plain\r\n\r\nRicevuta\r\n\
--OUTER\r\nContent-Type: application/xml; name=\"daticert.xml\"\r\nContent-Disposition: attachment; filename=\"daticert.xml\"\r\n\r\n<postacert tipo=\"{}\"><intestazione><mittente>azienda@pec.example.it</mittente><oggetto>Invio file IT01234567890_00001.xml</oggetto></intestazione><dati>{}</dati></postacert>\r\n{}\
--OUTER--\r\n",
            header, header, header, extra, inner
        )
    }

    /// Le ricevute del gestore PEC per i nostri invii: quella di consegna riporta in allegato
    /// il messaggio con la nostra fattura, che non è una fattura ricevuta.
    #[test]
    fn ricevute_del_gestore() {
        let copy = "--OUTER\r\nContent-Type: message/rfc822; name=\"postacert.eml\"\r\nContent-Disposition: attachment; filename=\"postacert.eml\"\r\n\r\n\
From: azienda@pec.example.it\r\nTo: sdi01@pec.fatturapa.it\r\nSubject: Invio file IT01234567890_00001.xml\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"I\"\r\n\r\n\
--I\r\nContent-Type: application/xml; name=\"IT01234567890_00001.xml\"\r\nContent-Disposition: attachment; filename=\"IT01234567890_00001.xml\"\r\n\r\n<x/>\r\n\
--I--\r\n";
        let m = classify_message(receipt("avvenuta-consegna", "", copy).as_bytes()).unwrap();
        assert!(m.is_pec_receipt && !m.is_relevant(), "{:?}", m);
        let r = m.receipt.unwrap();
        assert_eq!((r.kind, r.invoice_file()), (ReceiptKind::Delivered, Some("IT01234567890_00001.xml")));
        let kind = |h: &str, e: &str| classify_message(receipt(h, e, "").as_bytes()).unwrap().receipt.unwrap();
        assert_eq!(kind("accettazione", "").kind, ReceiptKind::Accepted);
        assert_eq!(kind("preavviso-errore-consegna", "").kind, ReceiptKind::Late);
        let ko = kind("errore-consegna", "<errore-esteso>5.1.1 - casella inesistente</errore-esteso>");
        assert_eq!((ko.kind, ko.error.as_str()), (ReceiptKind::Failed, "5.1.1 - casella inesistente"));
        // la ricevuta di un'altra PEC non riguarda nessuna fattura
        let other = receipt("accettazione", "", "").replace("Invio file IT01234567890_00001.xml", "Disdetta contratto");
        assert_eq!(classify_message(other.as_bytes()).unwrap().receipt.unwrap().invoice_file(), None);
    }

    /// Server IMAP finto, senza TLS: tre messaggi, di cui il secondo già elaborato.
    fn imap_server() -> (std::net::SocketAddr, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let h = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            let mut log = Vec::new();
            let mail = |uid: u32| format!("From: a@b.it\r\nSubject: Messaggio {}\r\nMessage-ID: <m{}@b.it>\r\n\r\nTesto {}\r\n", uid, uid, uid);
            w.write_all(b"* OK pronto\r\n").unwrap();
            for line in BufReader::new(s).lines() {
                let Ok(line) = line else { break };
                let (tag, cmd) = line.split_once(' ').unwrap();
                log.push(cmd.to_string());
                let mut done = "OK fatto";
                if cmd.starts_with("LOGIN") && !cmd.contains("giusta") {
                    done = "NO [AUTHENTICATIONFAILED] credenziali errate";
                } else if cmd.starts_with("SELECT") {
                    w.write_all(b"* 3 EXISTS\r\n* OK [UIDVALIDITY 1] ok\r\n").unwrap();
                } else if cmd.starts_with("UID SEARCH") {
                    w.write_all(b"* SEARCH 11 12 13\r\n").unwrap();
                } else if let Some(rest) = cmd.strip_prefix("UID FETCH ") {
                    let (set, what) = rest.split_once(' ').unwrap();
                    for (i, uid) in set.split(',').map(|u| u.parse::<u32>().unwrap()).enumerate() {
                        let m = mail(uid);
                        let (name, body) = if what.contains("HEADER") { ("BODY[HEADER]", m.split_inclusive("\r\n\r\n").next().unwrap().to_string()) } else { ("BODY[]", m) };
                        w.write_all(format!("* {} FETCH (UID {} {} {{{}}}\r\n{})\r\n", i + 1, uid, name, body.len(), body).as_bytes()).unwrap();
                    }
                }
                w.write_all(format!("{} {}\r\n", tag, done).as_bytes()).unwrap();
            }
            log
        });
        (addr, h)
    }

    /// Dalla casella si scaricano per intero solo i messaggi nuovi, e una password sbagliata si
    /// distingue da un server che non risponde.
    #[test]
    fn lettura_della_casella() {
        let (addr, h) = imap_server();
        let mut c = imap::Client::new(std::net::TcpStream::connect(addr).unwrap());
        c.read_greeting().unwrap();
        let mut s = imap_login(c, "azienda", "giusta").unwrap();
        let got = read_folder(&mut s, "INBOX", 30, &|id| id == "m12@b.it").unwrap();
        assert_eq!(got.iter().map(|m| m.message_id.as_str()).collect::<Vec<_>>(), ["m11@b.it", "m13@b.it"]);
        assert_eq!(got[1].subject, "Messaggio 13");
        drop(s);
        let log = h.join().unwrap();
        assert!(log.iter().any(|c| c == "UID FETCH 11,13 BODY.PEEK[]"), "{:?}", log);

        let (addr, _) = imap_server();
        let mut c = imap::Client::new(std::net::TcpStream::connect(addr).unwrap());
        c.read_greeting().unwrap();
        assert!(matches!(imap_login(c, "azienda", "sbagliata"), Err(PecError::Auth(_))));
    }

    #[test]
    fn builds_outgoing_message() {
        let cfg = PecConfig { address: "azienda@pec.example.it".into(), smtp_host: "smtp".into(), imap_host: "imap".into(), ..Default::default() };
        let msg = build_invoice_message(&cfg, "IT01234567890_00001.xml", b"<x/>").unwrap();
        let raw = String::from_utf8(msg.formatted()).unwrap();
        assert!(raw.contains("To: sdi01@pec.fatturapa.it"));
        assert!(raw.contains("IT01234567890_00001.xml"));
        assert!(cfg.validate().is_ok());
    }
}
