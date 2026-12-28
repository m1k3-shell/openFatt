//! Fatture elettroniche inviate e ricevute, con la cronologia delle notifiche SdI.

use rusqlite::{params, OptionalExtension, Row};
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};

use openfatt_core::model::{DocKind, DocStatus, Document};
use openfatt_core::money::round2;
use openfatt_fatturapa::notify::{Notification, NotificationKind};
use openfatt_fatturapa::FatturaElettronica;

use crate::{dec_from_sql, dec_to_sql, now_sql, Result, Store, StoreError};

/// Esito di un invio via PEC, dalle ricevute del gestore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PecReceipt {
    /// Accettata dal gestore del mittente
    Accepted,
    /// Consegnata nella casella dello SdI
    Delivered,
    /// Preavviso: dopo 12 ore non è ancora consegnata
    Late,
    /// Non accettata o non consegnata
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Out,
    In,
}

/// Di chi è una fattura elettronica rispetto a questa azienda.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvoiceSide {
    /// Ricevuta: siamo il cliente (o i dati dell'azienda non ci sono ancora)
    Received,
    /// Emessa da questa azienda
    Issued,
    /// Integrazione o autofattura preparata da questa azienda come cliente
    OwnCopy,
    /// Fra altri soggetti
    Stranger,
}

impl Direction {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Direction::Out => "OUT",
            Direction::In => "IN",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EInvoiceStatus {
    ToSend,
    Sent,
    Delivered,
    Rejected,
    NotDelivered,
    Accepted,
    Refused,
    Expired,
    Undeliverable,
    Received,
    Registered,
}

impl EInvoiceStatus {
    pub fn code(self) -> &'static str {
        match self {
            EInvoiceStatus::ToSend => "DA_INVIARE",
            EInvoiceStatus::Sent => "INVIATA",
            EInvoiceStatus::Delivered => "CONSEGNATA",
            EInvoiceStatus::Rejected => "SCARTATA",
            EInvoiceStatus::NotDelivered => "MANCATA_CONSEGNA",
            EInvoiceStatus::Accepted => "ACCETTATA",
            EInvoiceStatus::Refused => "RIFIUTATA",
            EInvoiceStatus::Expired => "DECORRENZA_TERMINI",
            EInvoiceStatus::Undeliverable => "NON_RECAPITABILE",
            EInvoiceStatus::Received => "RICEVUTA",
            EInvoiceStatus::Registered => "REGISTRATA",
        }
    }
    pub fn from_code(s: &str) -> Self {
        match s {
            "INVIATA" => EInvoiceStatus::Sent,
            "CONSEGNATA" => EInvoiceStatus::Delivered,
            "SCARTATA" => EInvoiceStatus::Rejected,
            "MANCATA_CONSEGNA" => EInvoiceStatus::NotDelivered,
            "ACCETTATA" => EInvoiceStatus::Accepted,
            "RIFIUTATA" => EInvoiceStatus::Refused,
            "DECORRENZA_TERMINI" => EInvoiceStatus::Expired,
            "NON_RECAPITABILE" => EInvoiceStatus::Undeliverable,
            "RICEVUTA" => EInvoiceStatus::Received,
            "REGISTRATA" => EInvoiceStatus::Registered,
            _ => EInvoiceStatus::ToSend,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            EInvoiceStatus::ToSend => "Da inviare",
            EInvoiceStatus::Sent => "Inviata, in attesa di esito",
            EInvoiceStatus::Delivered => "Consegnata",
            EInvoiceStatus::Rejected => "Scartata",
            EInvoiceStatus::NotDelivered => "Non consegnata (nel cassetto fiscale)",
            EInvoiceStatus::Accepted => "Accettata dalla PA",
            EInvoiceStatus::Refused => "Rifiutata dalla PA",
            EInvoiceStatus::Expired => "Decorrenza termini",
            EInvoiceStatus::Undeliverable => "Trasmessa, non recapitabile",
            EInvoiceStatus::Received => "Ricevuta, da registrare",
            EInvoiceStatus::Registered => "Registrata",
        }
    }
    /// La fattura è considerata emessa ai fini fiscali.
    pub fn is_final_ok(self) -> bool {
        matches!(
            self,
            EInvoiceStatus::Delivered | EInvoiceStatus::NotDelivered | EInvoiceStatus::Accepted | EInvoiceStatus::Expired | EInvoiceStatus::Undeliverable
        )
    }
}

/// Dati di una fattura elettronica senza i file: gli elenchi, la Home e i promemoria non
/// tengono in memoria gli XML (con gli allegati possono essere centinaia di MB).
#[derive(Debug, Clone)]
pub struct EInvoiceInfo {
    pub id: i64,
    pub direction: Direction,
    pub document_id: Option<i64>,
    pub file_name: String,
    pub sdi_id: String,
    pub status: EInvoiceStatus,
    pub hash: String,
    pub party_name: String,
    pub party_vat: String,
    pub doc_type: String,
    pub doc_number: String,
    pub doc_date: String,
    pub total: Decimal,
    pub created_at: String,
    pub sent_at: Option<String>,
    pub last_message: String,
    /// Verso la Pubblica Amministrazione (formato FPA12)
    pub pa: bool,
    /// C'è il file firmato
    pub signed: bool,
    /// Invio interrotto senza sapere se il messaggio è partito
    pub unsure: bool,
}

/// Fattura elettronica con i file.
#[derive(Debug, Clone)]
pub struct EInvoice {
    pub info: EInvoiceInfo,
    pub xml: Vec<u8>,
    pub original: Option<Vec<u8>>,
}

impl std::ops::Deref for EInvoice {
    type Target = EInvoiceInfo;
    fn deref(&self) -> &EInvoiceInfo {
        &self.info
    }
}

#[derive(Debug, Clone)]
pub struct EInvoiceEvent {
    pub id: i64,
    pub kind: String,
    pub sdi_id: String,
    pub received_at: String,
    pub description: String,
    pub file_name: String,
}

const INFO: &str = "id, direction, document_id, file_name, sdi_id, status, hash, party_name, party_vat, doc_type, doc_number, doc_date, total, created_at, sent_at, last_message,
    instr(substr(xml, 1, 600), CAST('versione=\"FPA12\"' AS BLOB)) > 0, original IS NOT NULL, unsure";

fn row_to_info(r: &Row) -> rusqlite::Result<EInvoiceInfo> {
    Ok(EInvoiceInfo {
        id: r.get(0)?,
        direction: if r.get::<_, String>(1)? == "IN" { Direction::In } else { Direction::Out },
        document_id: r.get(2)?,
        file_name: r.get(3)?,
        sdi_id: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
        status: EInvoiceStatus::from_code(&r.get::<_, String>(5)?),
        hash: r.get(6)?,
        party_name: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
        party_vat: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
        doc_type: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
        doc_number: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
        doc_date: r.get::<_, Option<String>>(11)?.unwrap_or_default(),
        total: dec_from_sql(r.get(12)?),
        created_at: r.get(13)?,
        sent_at: r.get(14)?,
        last_message: r.get::<_, Option<String>>(15)?.unwrap_or_default(),
        pa: r.get(16)?,
        signed: r.get(17)?,
        unsure: r.get(18)?,
    })
}

impl EInvoiceInfo {
    pub fn is_signed(&self) -> bool {
        self.signed && self.file_name.to_ascii_lowercase().ends_with(".p7m")
    }
    /// Fattura verso la Pubblica Amministrazione (formato FPA12).
    pub fn is_pa(&self) -> bool {
        self.pa
    }
    /// Segnata a mano come già registrata.
    pub fn is_marked_by_hand(&self) -> bool {
        self.direction == Direction::In && self.status == EInvoiceStatus::Registered && self.last_message == BY_HAND
    }
    /// Risulta registrata ma il suo acquisto non c'è (segnata a mano, o acquisto eliminato con
    /// una versione precedente): si può riportare fra quelle da registrare.
    pub fn can_go_back(&self) -> bool {
        self.is_marked_by_hand() || (self.direction == Direction::In && self.status == EInvoiceStatus::Registered && self.document_id.is_none() && !self.is_own_copy())
    }
    /// Si può inviare subito: firmata se serve, e senza un invio precedente da verificare.
    pub fn can_send(&self) -> bool {
        self.direction == Direction::Out && self.status == EInvoiceStatus::ToSend && !self.unsure && (!self.pa || self.is_signed())
    }
    /// Un invio in corso, o di esito incerto: finché non si chiarisce il file non si tocca.
    fn check_not_leaving(&self, what: &str) -> Result<()> {
        if self.unsure && self.status == EInvoiceStatus::ToSend {
            return Err(StoreError::Invalid(format!("Non si può {}: {}", what, MAYBE_SENT)));
        }
        Ok(())
    }
    /// Copia, restituita dallo SdI, di un'integrazione o autofattura: non è un acquisto.
    pub fn is_own_copy(&self) -> bool {
        self.direction == Direction::In && openfatt_fatturapa::to_domain::is_self_issued(&self.doc_type)
    }
}

impl EInvoice {
    /// File da trasmettere: la versione firmata se presente, altrimenti l'XML.
    pub fn payload(&self) -> (&str, &[u8]) {
        match &self.original {
            Some(o) if self.direction == Direction::Out => (&self.file_name, o),
            _ => (&self.file_name, &self.xml),
        }
    }
    /// File così come è stato emesso o ricevuto, per l'archivio: la busta firmata `.p7m`
    /// se c'è (anche per le fatture ricevute), altrimenti l'XML.
    pub fn stored_file(&self) -> (&str, &[u8]) {
        match &self.original {
            Some(o) => (&self.file_name, o),
            None => (&self.file_name, &self.xml),
        }
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let h = Sha256::digest(data);
    h.iter().map(|b| format!("{:02x}", b)).collect()
}

pub(crate) fn stem(name: &str) -> String {
    let n = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let n = n.strip_suffix(".p7m").or_else(|| n.strip_suffix(".P7M")).unwrap_or(n);
    let n = n.strip_suffix(".xml").or_else(|| n.strip_suffix(".XML")).unwrap_or(n);
    n.to_ascii_uppercase()
}

/// Quello che distingue una fattura ricevuta dalle altre.
struct IncomingKey {
    hash: String,
    number: String,
    date: String,
    supplier: String,
    total: Decimal,
}

fn incoming_key(xml: &[u8], f: &FatturaElettronica) -> Result<IncomingKey> {
    let body = f.bodies.first().ok_or_else(|| StoreError::Invalid("fattura senza corpo".into()))?;
    let d = &body.dati_generali.documento;
    let ced = &f.header.cedente.id_fiscale_iva;
    Ok(IncomingKey {
        hash: sha256_hex(xml),
        // un file può contenere più fatture (un lotto): si vede subito quante sono
        number: if f.bodies.len() > 1 { format!("{} (+{})", d.numero, f.bodies.len() - 1) } else { d.numero.clone() },
        date: d.data.map(|x| x.format("%Y-%m-%d").to_string()).unwrap_or_default(),
        supplier: format!("{}{}", ced.paese, ced.codice),
        total: f.bodies.iter().map(openfatt_fatturapa::to_domain::declared_total).sum(),
    })
}

/// Nota sulle copie di integrazioni e autofatture restituite dallo SdI.
const OWN_COPY: &str = "Copia della propria integrazione, restituita dallo SdI";
/// Nota scritta un attimo prima di inviare: se resta, l'invio è in corso o si è interrotto.
const SENDING: &str = "Invio in corso";
/// Dopo questi minuti un invio rimasto "in corso" si è di certo interrotto.
const SENDING_MINUTES: i64 = 10;
/// Nota sulle fatture caricate a mano sul portale.
const ON_PORTAL: &str = "Caricata manualmente sul portale";
/// Perché una fattura in corso di invio, o partita non si sa, non si tocca.
pub(crate) const MAYBE_SENT: &str = "la fattura elettronica è in corso di invio allo SdI, o l'invio si è interrotto e non si sa se è partita. «Ricevi dalla PEC» lo chiarisce con le ricevute del gestore; se nella casella PEC non risulta inviata, «Non è partita» in Fatture elettr. > Fatture inviate la riporta fra quelle da inviare";
/// Nota sulle fatture ricevute tolte a mano da quelle da registrare.
const BY_HAND: &str = "Segnata come già registrata";

/// "DDT 77", "N. 0077", "77": stesso numero.
pub(crate) fn same_number(s: &str) -> String {
    let t: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
    let mut t = t.as_str();
    for p in ["DDT", "NR", "N"] {
        if let Some(rest) = t.strip_prefix(p) {
            if rest.starts_with(|c: char| c.is_ascii_digit()) {
                t = rest;
                break;
            }
        }
    }
    t.trim_start_matches('0').to_string()
}

/// Differenze fra una fattura ricevuta com'è registrata e quello che il fornitore ha dichiarato:
/// non si correggono da sole, si segnalano.
fn declared_differences(doc: &Document, body: &openfatt_fatturapa::model::Body, dues: &[openfatt_core::model::DueDate]) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(t) = openfatt_core::calc::compute(doc) else {
        return vec!["Attenzione: gli importi di questa fattura non si riescono a ricalcolare: controllare aliquote e nature delle righe.".into()];
    };
    let eur = |d: Decimal| openfatt_core::money::fmt_eur(d);
    let (taxable, tax) = body.riepilogo.iter().fold((Decimal::ZERO, Decimal::ZERO), |a, r| (a.0 + r.imponibile_importo, a.1 + r.imposta));
    if !body.riepilogo.is_empty() && ((t.taxable - taxable.abs()).abs() >= Decimal::ONE || (t.tax - tax.abs()).abs() >= Decimal::ONE) {
        out.push(format!("Attenzione: dalle righe risultano imponibile {} e IVA {}, ma il fornitore ha dichiarato {} e {}: controllare prima di registrare l'IVA.", eur(t.taxable), eur(t.tax), eur(taxable.abs()), eur(tax.abs())));
    }
    let withheld: Decimal = body.dati_generali.documento.dati_ritenuta.iter().map(|r| r.importo_ritenuta).sum();
    if (t.withholding_total - withheld).abs() > Decimal::new(5, 2) {
        out.push(format!("Attenzione: la ritenuta ricalcolata è {}, quella indicata dal fornitore {}.", eur(t.withholding_total), eur(withheld)));
    }
    let sum: Decimal = dues.iter().map(|d| d.amount).sum();
    if !dues.is_empty() && (sum - t.net_to_pay).abs() >= Decimal::ONE {
        out.push(format!("Attenzione: le scadenze indicate dal fornitore fanno {}, il netto a pagare è {}.", eur(sum), eur(t.net_to_pay)));
    }
    out
}

impl Store {
    /// Registra la fattura elettronica generata per un documento (sostituisce una
    /// precedente versione non ancora inviata).
    pub fn create_outgoing_einvoice(&self, doc: &Document, file_name: &str, xml: &str, fattura: &FatturaElettronica) -> Result<EInvoice> {
        let _g = self.need(crate::Area::EInvoice)?;
        if doc.status != DocStatus::Issued {
            return Err(StoreError::Invalid("Il documento deve essere emesso".into()));
        }
        let tx = self.begin()?;
        self.drop_unsent_einvoice(doc.id)?;
        let active: Option<String> = self
            .conn()
            .query_row(
                "SELECT status FROM einvoices WHERE document_id = ?1 AND direction = 'OUT' AND status NOT IN ('SCARTATA') LIMIT 1",
                [doc.id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(s) = active {
            return Err(StoreError::Invalid(format!("Per questo documento esiste già una fattura elettronica in stato {}", s)));
        }
        let cess = &fattura.header.cessionario;
        let body = &fattura.bodies[0];
        let total = openfatt_fatturapa::to_domain::declared_total(body);
        self.conn().execute(
            "INSERT INTO einvoices(direction, document_id, file_name, status, xml, hash, party_name, party_vat, doc_type, doc_number, doc_date, total, created_at)
             VALUES ('OUT', ?1, ?2, 'DA_INVIARE', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                doc.id,
                file_name,
                xml.as_bytes(),
                sha256_hex(xml.as_bytes()),
                cess.anagrafica.display(),
                cess.id_fiscale_iva.as_ref().map(|i| format!("{}{}", i.paese, i.codice)).or(cess.codice_fiscale.clone()).unwrap_or_default(),
                body.dati_generali.documento.tipo_documento,
                body.dati_generali.documento.numero,
                body.dati_generali.documento.data.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
                dec_to_sql(total),
                now_sql()
            ],
        )?;
        let id = self.conn().last_insert_rowid();
        self.audit("einvoice", id, "create", file_name)?;
        tx.commit()?;
        self.einvoice(id)
    }

    pub fn einvoice(&self, id: i64) -> Result<EInvoice> {
        self.conn()
            .query_row(&format!("SELECT {}, xml, original FROM einvoices WHERE id = ?1", INFO), [id], |r| Ok(EInvoice { info: row_to_info(r)?, xml: r.get(19)?, original: r.get(20)? }))
            .optional()?
            .ok_or_else(|| StoreError::NotFound("fattura elettronica".into()))
    }

    /// Elenco delle fatture elettroniche, senza i file (vedi [`Store::einvoice`]).
    pub fn einvoices(&self, dir: Direction, search: &str, year: Option<i32>) -> Result<Vec<EInvoiceInfo>> {
        let found = self.einvoices_where(dir, search, year, false)?;
        if found.is_empty() && openfatt_core::find::Query::new(search).has_short_numbers() {
            return self.einvoices_where(dir, search, year, true);
        }
        Ok(found)
    }

    fn einvoices_where(&self, dir: Direction, search: &str, year: Option<i32>, loose: bool) -> Result<Vec<EInvoiceInfo>> {
        let mut st = self.conn().prepare(&format!(
            "SELECT {} FROM einvoices WHERE direction = ?1
             AND (?2 = '' OR trova_num(?2, ?4, doc_number, party_name, file_name, party_vat))
             AND (?3 IS NULL OR substr(doc_date, 1, 4) = ?3)
             ORDER BY doc_date DESC, id DESC",
            INFO
        ))?;
        let rows = st.query_map(params![dir.code(), search.trim(), year.map(|y| y.to_string()), loose], row_to_info)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Fatture negli stati indicati, qualunque sia l'anno. Con `sent_after` quelle consegnate o
    /// trasmesse prima di quella data non si leggono nemmeno.
    pub fn einvoices_in(&self, dir: Direction, statuses: &[EInvoiceStatus], sent_after: Option<chrono::NaiveDate>) -> Result<Vec<EInvoiceInfo>> {
        let marks: Vec<String> = statuses.iter().map(|s| format!("'{}'", s.code())).collect();
        let mut st = self.conn().prepare(&format!(
            "SELECT {} FROM einvoices WHERE direction = ?1 AND status IN ({}) AND (?2 IS NULL OR substr(COALESCE(sent_at, created_at), 1, 10) >= ?2) ORDER BY doc_date DESC, id DESC",
            INFO,
            marks.join(",")
        ))?;
        let rows = st.query_map(params![dir.code(), sent_after.map(|d| d.format("%Y-%m-%d").to_string())], row_to_info)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Fatture ricevute arrivate nell'archivio fra le due date (comprese), qualunque sia la
    /// loro data.
    pub fn einvoices_received_between(&self, from: chrono::NaiveDate, to: chrono::NaiveDate) -> Result<Vec<EInvoiceInfo>> {
        let mut st = self.conn().prepare(&format!(
            "SELECT {} FROM einvoices WHERE direction = 'IN' AND substr(created_at, 1, 10) BETWEEN ?1 AND ?2 ORDER BY created_at, id",
            INFO
        ))?;
        let rows = st.query_map(params![from.format("%Y-%m-%d").to_string(), to.format("%Y-%m-%d").to_string()], row_to_info)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Numero di fatture elettroniche per stato, senza leggere i file (per i contatori dei menu).
    pub fn einvoice_count(&self, dir: Direction, status: EInvoiceStatus) -> Result<usize> {
        Ok(self.conn().query_row("SELECT COUNT(*) FROM einvoices WHERE direction = ?1 AND status = ?2", params![dir.code(), status.code()], |r| r.get::<_, i64>(0))? as usize)
    }

    pub fn einvoice_for_document(&self, doc_id: i64) -> Result<Option<EInvoice>> {
        let id: Option<i64> = self
            .conn()
            .query_row("SELECT id FROM einvoices WHERE document_id = ?1 AND direction = 'OUT' ORDER BY id DESC LIMIT 1", [doc_id], |r| r.get(0))
            .optional()?;
        match id {
            Some(id) => Ok(Some(self.einvoice(id)?)),
            None => Ok(None),
        }
    }

    pub fn einvoice_events(&self, id: i64) -> Result<Vec<EInvoiceEvent>> {
        let mut st = self.conn().prepare("SELECT id, kind, sdi_id, received_at, description, file_name FROM einvoice_events WHERE einvoice_id = ?1 ORDER BY id")?;
        let rows = st.query_map([id], |r| {
            Ok(EInvoiceEvent {
                id: r.get(0)?,
                kind: r.get(1)?,
                sdi_id: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                received_at: r.get(3)?,
                description: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                file_name: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// La fattura è partita. Errore se nel frattempo non c'è più: va annotato altrove. Una che
    /// ha già avuto una ricevuta resta com'è.
    pub fn mark_einvoice_sent(&self, id: i64, channel_note: &str) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        let n = self.conn().execute(
            "UPDATE einvoices SET status = 'INVIATA', sent_at = ?1, updated_at = ?1, last_message = ?2, unsure = 0 WHERE id = ?3 AND status IN ('DA_INVIARE','INVIATA')",
            params![now_sql(), channel_note, id],
        )?;
        if n == 0 {
            self.einvoice(id)?;
        }
        self.audit("einvoice", id, "sent", channel_note)?;
        Ok(())
    }

    /// Caricata a mano sul portale Fatture e Corrispettivi.
    pub fn mark_einvoice_on_portal(&self, id: i64) -> Result<()> {
        self.mark_einvoice_sent(id, ON_PORTAL)
    }

    /// Si sta per inviare. Si scrive prima: se il computer si spegne a metà resta il dubbio.
    /// Errore se intanto la fattura non è più da inviare (l'ha mandata un'altra postazione), o se
    /// il suo invio precedente è in dubbio e l'utente non ha deciso di ripeterlo (`again`).
    pub fn begin_einvoice_sending(&self, id: i64, again: bool) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        let n = self.conn().execute(
            "UPDATE einvoices SET unsure = 1, updated_at = ?1, last_message = ?2 WHERE id = ?3 AND direction = 'OUT' AND status = 'DA_INVIARE' AND (unsure = 0 OR ?4)",
            params![now_sql(), SENDING, id, again],
        )?;
        if n == 0 {
            let e = self.einvoice(id)?;
            return Err(StoreError::Invalid(if e.unsure && e.status == EInvoiceStatus::ToSend { MAYBE_SENT.to_string() } else { "non è più fra quelle da inviare".into() }));
        }
        self.audit("einvoice", id, "unsure", SENDING)
    }

    /// L'invio ripetuto di una fattura in dubbio non è riuscito: questo di certo non è partito,
    /// ma del precedente non si sa ancora.
    pub fn einvoice_retry_failed(&self, id: i64, error: &str) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        let note = format!("Invio precedente da verificare. L'ultimo tentativo non è riuscito: {}", error);
        self.conn().execute("UPDATE einvoices SET updated_at = ?1, last_message = ?2 WHERE id = ?3 AND status = 'DA_INVIARE' AND unsure = 1", params![now_sql(), note, id])?;
        self.audit("einvoice", id, "retry_failed", error)
    }

    /// L'utente ha controllato nella casella PEC che un invio interrotto era partito.
    pub fn einvoice_did_leave(&self, id: i64) -> Result<()> {
        let e = self.einvoice(id)?;
        if !e.unsure || e.status != EInvoiceStatus::ToSend {
            return Err(StoreError::Invalid("L'invio di questa fattura non è in dubbio".into()));
        }
        self.mark_einvoice_sent(id, "Partita: controllato nella casella PEC")
    }

    /// L'utente ha controllato nella casella PEC che un invio interrotto non era partito.
    pub fn einvoice_did_not_leave(&self, id: i64) -> Result<()> {
        let e = self.einvoice(id)?;
        if !e.unsure || e.status != EInvoiceStatus::ToSend {
            return Err(StoreError::Invalid("L'invio di questa fattura non è in dubbio".into()));
        }
        let since: String = self.conn().query_row("SELECT COALESCE(updated_at, '') FROM einvoices WHERE id = ?1", [id], |r| r.get(0))?;
        let since = chrono::NaiveDateTime::parse_from_str(&since, "%Y-%m-%d %H:%M:%S").unwrap_or_default();
        if e.last_message == SENDING && (crate::now() - since).num_minutes().abs() < SENDING_MINUTES {
            return Err(StoreError::Invalid(format!("L'invio è cominciato da poco, forse su un altro computer: attendere {} minuti", SENDING_MINUTES)));
        }
        self.mark_einvoice_not_sent(id, "nella casella PEC non risulta inviata")
    }

    /// Fattura trasmessa con un altro programma e importata: la data che ha qui è quella della
    /// consegna, che viene dopo la ricezione da parte dello SdI.
    fn sent_by_another_program(&self, id: i64) -> Result<bool> {
        let last: Option<String> = self.conn().query_row("SELECT action FROM audit WHERE entity = 'einvoice' AND entity_id = ?1 AND action IN ('create', 'import') ORDER BY id DESC LIMIT 1", [id], |r| r.get(0)).optional()?;
        Ok(last.as_deref() == Some("import"))
    }

    /// Quante volte il file è partito verso lo SdI, per quel che risulta qui: gli invii dalla
    /// PEC, anche di esito incerto, e quelli segnati a mano.
    fn times_sent(&self, id: i64) -> Result<usize> {
        let mut st = self.conn().prepare("SELECT action, COALESCE(details, '') FROM audit WHERE entity = 'einvoice' AND entity_id = ?1 ORDER BY id")?;
        let rows = st.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        // `open`: invii cominciati di cui non si sa ancora l'esito
        let (mut times, mut open) = (0usize, 0usize);
        for row in rows {
            let (action, note) = row?;
            match action.as_str() {
                "unsure" if note == SENDING => (times, open) = (times + 1, open + 1),
                "retry_failed" => (times, open) = (times.saturating_sub(1), open.saturating_sub(1)),
                // l'esito degli invii cominciati sopra
                "sent" if open > 0 && note != ON_PORTAL => open = 0,
                "sent" => times += 1,
                "not_sent" => (times, open) = (times.saturating_sub(open.max(1)), 0),
                "unsent" => (times, open) = (times.saturating_sub(1), 0),
                // il numero interno di una fattura eliminata si riusa
                "create" | "delete" => (times, open) = (0, 0),
                _ => {}
            }
        }
        Ok(times)
    }

    /// Non si sa se il messaggio è partito: il collegamento è caduto durante l'invio. La fattura
    /// resta da inviare, ma con un avviso; una ricevuta della PEC o una notifica dello SdI lo
    /// risolve.
    pub fn mark_einvoice_unsure(&self, id: i64, note: &str) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        self.conn().execute("UPDATE einvoices SET unsure = 1, updated_at = ?1, last_message = ?2 WHERE id = ?3 AND status = 'DA_INVIARE'", params![now_sql(), note, id])?;
        self.audit("einvoice", id, "unsure", note)?;
        Ok(())
    }

    /// L'invio non è riuscito, e di sicuro non è partito niente.
    pub fn mark_einvoice_not_sent(&self, id: i64, error: &str) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        self.conn().execute("UPDATE einvoices SET unsure = 0, updated_at = ?1, last_message = ?2 WHERE id = ?3 AND status = 'DA_INVIARE'", params![now_sql(), format!("Invio non riuscito: {}", error), id])?;
        self.audit("einvoice", id, "not_sent", error)
    }

    /// Riporta a "da inviare" una fattura segnata come inviata ma mai arrivata allo SdI (invio
    /// segnato per sbaglio, PEC non consegnata). Non se lo SdI ha già risposto.
    pub fn mark_einvoice_unsent(&self, id: i64, reason: &str) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        let n = self.conn().execute(
            "UPDATE einvoices SET status = 'DA_INVIARE', sent_at = NULL, unsure = 0, updated_at = ?1, last_message = ?2
             WHERE id = ?3 AND direction = 'OUT' AND status = 'INVIATA' AND COALESCE(sdi_id, '') = ''",
            params![now_sql(), reason, id],
        )?;
        if n == 0 {
            return Err(StoreError::Invalid("Lo SdI ha già risposto per questa fattura: non si può riportare a da inviare".into()));
        }
        self.audit("einvoice", id, "unsent", reason)?;
        Ok(())
    }

    /// Ricevuta del gestore PEC per l'invio di una fattura. Quelle negative riportano la fattura
    /// a "da inviare"; quelle positive tolgono il dubbio a un invio interrotto. Restituisce la
    /// fattura, o None se la ricevuta non riguarda nessun invio (o era già registrata). `when` è
    /// il momento della ricevuta, se si sa.
    pub fn apply_pec_receipt(&self, file_name: &str, r: PecReceipt, message_id: &str, text: &str, when: Option<chrono::NaiveDateTime>) -> Result<Option<i64>> {
        let _g = self.need(crate::Area::EInvoice)?;
        let key = format!("pec:{}", message_id);
        let seen: i64 = self.conn().query_row("SELECT COUNT(*) FROM einvoice_events WHERE file_name = ?1", [&key], |r| r.get(0))?;
        // una ricevuta di prima che la fattura venisse creata è di un altro file con lo stesso nome
        // (archivio ripristinato da una copia)
        let limit = when.map_or("9999".into(), |w| (w + chrono::Duration::days(1)).format("%Y-%m-%d %H:%M:%S").to_string());
        let found: Option<(i64, String, bool, String)> = self
            .conn()
            .query_row(
                "SELECT id, status, unsure, COALESCE(sdi_id, '') FROM einvoices WHERE direction = 'OUT' AND file_name = ?1 AND COALESCE(created_at, '') <= ?2",
                params![file_name.trim(), limit],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((id, status, unsure, sdi)) = found.filter(|_| seen == 0) else { return Ok(None) };
        let sent = status == EInvoiceStatus::Sent.code();
        // una fattura mai inviata da qui non cambia stato per una ricevuta: potrebbe essere finta
        if !(sent || unsure || !sdi.is_empty()) {
            return Ok(None);
        }
        let tx = self.begin()?;
        let (kind, description) = match r {
            PecReceipt::Accepted => ("PEC", "Ricevuta PEC: invio accettato dal gestore".to_string()),
            PecReceipt::Delivered => ("PEC", "Ricevuta PEC: consegnata allo SdI".to_string()),
            PecReceipt::Late => ("PEC", format!("Avviso PEC: consegna allo SdI in ritardo. {}", text)),
            PecReceipt::Failed => ("PEC-KO", format!("Avviso PEC: NON consegnata allo SdI. {}", text)),
        };
        self.conn().execute(
            "INSERT INTO einvoice_events(einvoice_id, file_name, kind, sdi_id, received_at, description) VALUES (?1, ?2, ?3, '', ?4, ?5)",
            params![id, key, kind, now_sql(), description.trim()],
        )?;
        match r {
            PecReceipt::Failed if sent && sdi.is_empty() => self.mark_einvoice_unsent(id, description.trim())?,
            PecReceipt::Accepted | PecReceipt::Delivered if unsure && !sent => self.mark_einvoice_sent(id, description.trim())?,
            _ => {}
        }
        tx.commit()?;
        Ok(Some(id))
    }

    /// La notifica o la ricevuta PEC è già stata registrata.
    pub fn einvoice_event_known(&self, file_name: &str) -> Result<bool> {
        Ok(self.conn().query_row("SELECT EXISTS(SELECT 1 FROM einvoice_events WHERE file_name = ?1)", [file_name], |r| r.get(0))?)
    }

    /// Applica una notifica SdI. Restituisce l'id della fattura aggiornata, oppure None
    /// se la notifica era già stata acquisita o non corrisponde a nessuna fattura.
    pub fn apply_notification(&self, notification_file: &str, n: &Notification, raw: &[u8]) -> Result<Option<i64>> {
        let _g = self.need(crate::Area::EInvoice)?;
        let already: Option<i64> = self.conn().query_row("SELECT id FROM einvoice_events WHERE file_name = ?1", [notification_file], |r| r.get(0)).optional()?;
        if already.is_some() {
            return Ok(None);
        }
        let target_stem = stem(&n.file_name);
        let mut st = self.conn().prepare("SELECT id, file_name FROM einvoices WHERE direction = 'OUT'")?;
        let candidates: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.filter_map(|r| r.ok()).collect();
        let Some((inv_id, _)) = candidates.into_iter().find(|(_, f)| stem(f) == target_stem) else {
            return Ok(None);
        };
        // lo SdI dà un solo identificativo per file: una notifica con un altro numero non è sua
        let (known, created): (String, String) = self.conn().query_row("SELECT COALESCE(sdi_id, ''), COALESCE(created_at, '') FROM einvoices WHERE id = ?1", [inv_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if !known.trim().is_empty() && !n.sdi_id.trim().is_empty() && known.trim() != n.sdi_id.trim() {
            return Err(StoreError::OtherFile(format!("notifica ignorata: IdentificativoSdI {} diverso da quello della fattura ({})", n.sdi_id.trim(), known.trim())));
        }
        // né può avere ricevuto il file prima che venisse creato: dopo il ripristino di una copia i
        // nomi si ripetono, e le ricevute del vecchio file non sono di questa fattura
        let day = |s: &str| s.get(..10).and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        if let (Some(got), Some(made)) = (n.received_at.as_deref().and_then(day), day(&created)) {
            if got + chrono::Duration::days(2) < made && !self.sent_by_another_program(inv_id)? {
                return Err(StoreError::OtherFile(format!("notifica ignorata: lo SdI ha ricevuto il file {} il {}, prima che questa fattura venisse creata ({}): riguarda un altro file con lo stesso nome", n.file_name, got.format("%d/%m/%Y"), made.format("%d/%m/%Y"))));
            }
        }
        let new_status = match n.kind {
            NotificationKind::Delivered => Some(EInvoiceStatus::Delivered),
            NotificationKind::Rejected => Some(EInvoiceStatus::Rejected),
            NotificationKind::NotDelivered => Some(EInvoiceStatus::NotDelivered),
            NotificationKind::Outcome => match n.outcome.as_deref() {
                Some("EC01") => Some(EInvoiceStatus::Accepted),
                Some("EC02") => Some(EInvoiceStatus::Refused),
                _ => None,
            },
            NotificationKind::Expired => Some(EInvoiceStatus::Expired),
            NotificationKind::TransmittedUndeliverable => Some(EInvoiceStatus::Undeliverable),
            _ => None,
        };
        // nome del file già usato: se è lo stesso file inviato due volte, lo SdI scarta il secondo e
        // il primo è buono; se era partito una volta sola, il nome era di un altro invio e la
        // fattura è scartata davvero. Con 00404 invece il doppione è un'altra fattura con lo stesso
        // numero.
        let same_name = n.kind == NotificationKind::Rejected && !n.errors.is_empty() && n.errors.iter().all(|e| e.code.trim() == "00002");
        let duplicate = same_name && self.times_sent(inv_id)? > 1;
        let new_status = if duplicate { None } else { new_status };
        let summary = match (same_name, duplicate) {
            (_, true) => format!("Secondo invio dello stesso file, scartato perché duplicato: resta valido il primo.\n{}", n.summary()),
            (true, _) => format!("Il nome del file era già stato usato in un invio che in questo archivio non risulta, per esempio prima di ripristinare una copia: la fattura NON è stata accettata. «Rigenera» la prepara con un altro nome; se capita ancora, aumentare «Ultimo usato» in Opzioni > Fattura elettronica > Progressivo di invio.\n{}", n.summary()),
            _ => n.summary(),
        };
        // l'identificativo dello scarto è dell'invio doppio, non di quello eventualmente buono
        let sdi_id = if same_name { "" } else { n.sdi_id.as_str() };
        let tx = self.begin()?;
        self.conn().execute(
            "INSERT INTO einvoice_events(einvoice_id, file_name, kind, sdi_id, received_at, description, raw) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![inv_id, notification_file, if duplicate { "DUP" } else { n.kind.code() }, n.sdi_id, now_sql(), summary, raw],
        )?;
        if duplicate {
            // se la credevamo da inviare, evidentemente era già arrivata
            self.conn().execute("UPDATE einvoices SET status = 'INVIATA', sent_at = COALESCE(sent_at, ?1), unsure = 0, updated_at = ?1, last_message = ?2 WHERE id = ?3 AND status = 'DA_INVIARE'", params![now_sql(), summary, inv_id])?;
        }
        if let Some(s) = new_status {
            // gli esiti finali della PA non vengono sovrascritti da notifiche arrivate fuori ordine
            let current = EInvoiceStatus::from_code(
                &self.conn().query_row("SELECT status FROM einvoices WHERE id = ?1", [inv_id], |r| r.get::<_, String>(0))?,
            );
            let keep = matches!(current, EInvoiceStatus::Accepted | EInvoiceStatus::Refused | EInvoiceStatus::Expired)
                && matches!(s, EInvoiceStatus::Delivered | EInvoiceStatus::NotDelivered);
            if !keep {
                self.conn().execute(
                    "UPDATE einvoices SET status = ?1, sdi_id = COALESCE(NULLIF(?2, ''), sdi_id), updated_at = ?3, last_message = ?4, unsure = 0 WHERE id = ?5",
                    params![s.code(), sdi_id, now_sql(), summary, inv_id],
                )?;
            }
        }
        self.audit("einvoice", inv_id, "notification", n.kind.label())?;
        tx.commit()?;
        Ok(Some(inv_id))
    }

    /// Acquisisce una fattura ricevuta. Restituisce None se già presente (stesso file o contenuto).
    pub fn import_incoming(&self, file_name: &str, xml: &[u8], original: Option<&[u8]>, f: &FatturaElettronica, sdi_id: &str) -> Result<Option<i64>> {
        self.import_incoming_at(file_name, xml, original, f, sdi_id, None)
    }

    /// Come [`Store::import_incoming`], con il momento in cui la fattura è arrivata (quello del
    /// messaggio PEC): da lì si può detrarre l'IVA, anche se la si importa giorni dopo.
    pub fn import_incoming_at(&self, file_name: &str, xml: &[u8], original: Option<&[u8]>, f: &FatturaElettronica, sdi_id: &str, received: Option<chrono::NaiveDateTime>) -> Result<Option<i64>> {
        let _g = self.need(crate::Area::EInvoice)?;
        if self.incoming_twin(file_name, xml, f)?.is_some() {
            return Ok(None);
        }
        let IncomingKey { hash, number, date, supplier, total } = incoming_key(xml, f)?;
        let ced = &f.header.cedente;
        let d = &f.bodies[0].dati_generali.documento;
        let tx = self.begin()?;
        self.conn().execute(
            "INSERT INTO einvoices(direction, file_name, sdi_id, status, xml, original, hash, party_name, party_vat, doc_type, doc_number, doc_date, total, created_at)
             VALUES ('IN', ?1, ?2, 'RICEVUTA', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                file_name,
                sdi_id,
                xml,
                original,
                hash,
                ced.anagrafica.display(),
                supplier,
                d.tipo_documento,
                number,
                date,
                dec_to_sql(total),
                received.filter(|r| *r <= crate::now()).map(|r| r.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_else(now_sql)
            ],
        )?;
        let id = self.conn().last_insert_rowid();
        // copia di una nostra integrazione o autofattura: si collega a quella
        if self.issued_here(f)? {
            if let Some(doc) = self.own_self_invoice(&d.tipo_documento, &d.numero, d.data)? {
                self.conn().execute("UPDATE einvoices SET status = 'REGISTRATA', document_id = ?1, last_message = ?2 WHERE id = ?3", params![doc, OWN_COPY, id])?;
            }
        }
        self.audit("einvoice", id, "import", file_name)?;
        tx.commit()?;
        Ok(Some(id))
    }

    /// Fattura ricevuta che c'è già: stesso file, stesso contenuto, o la stessa fattura in un
    /// altro file (firmata dalla PEC, senza firma dal portale). In quest'ultimo caso fornitore,
    /// tipo, numero, data e importo sono gli stessi: due fatture così lo SdI non le accetta.
    pub(crate) fn incoming_twin(&self, file_name: &str, xml: &[u8], f: &FatturaElettronica) -> Result<Option<i64>> {
        let k = incoming_key(xml, f)?;
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT id FROM einvoices WHERE direction = 'IN' AND file_name = ?1
                 UNION ALL SELECT id FROM einvoices WHERE direction = 'IN' AND hash = ?2
                 UNION ALL SELECT id FROM einvoices WHERE direction = 'IN' AND doc_number = ?3 AND doc_date = ?4 AND doc_type = ?5 AND party_vat = ?6 AND total = ?7 AND ?3 <> '' LIMIT 1",
            )?
            .query_row(params![file_name, k.hash, k.number, k.date, f.bodies[0].dati_generali.documento.tipo_documento, k.supplier, dec_to_sql(k.total)], |r| r.get(0))
            .optional()?)
    }

    /// Fattura preparata da questa azienda come cliente (soggetto emittente CC): integrazioni,
    /// autofatture, acquisti dagli agricoltori esonerati.
    fn issued_here(&self, f: &FatturaElettronica) -> Result<bool> {
        let td = f.bodies.first().map(|b| b.dati_generali.documento.tipo_documento.as_str()).unwrap_or_default();
        if !openfatt_fatturapa::to_domain::is_self_issued(td) && f.header.soggetto_emittente.as_deref() != Some("CC") {
            return Ok(false);
        }
        let us = self.our_ids()?;
        let ours = |x: &str| us.iter().any(|u| u.eq_ignore_ascii_case(x.trim()));
        let c = &f.header.cessionario;
        Ok(c.id_fiscale_iva.as_ref().is_some_and(|i| ours(&i.codice)) || c.codice_fiscale.as_deref().is_some_and(ours))
    }

    /// Partita IVA (senza il paese, che si può essere scritto davanti) e codice fiscale
    /// dell'azienda, se ci sono.
    fn our_ids(&self) -> Result<Vec<String>> {
        let c = self.company()?;
        let vat = c.vat_number.trim().to_uppercase();
        let vat = vat.strip_prefix("IT").unwrap_or(&vat).trim().to_string();
        Ok([vat, c.tax_code.trim().to_uppercase()].into_iter().filter(|x| !x.is_empty()).collect())
    }

    /// Di chi è la fattura: ricevuta, emessa da noi, copia di una nostra integrazione, o fra altri.
    pub fn invoice_side(&self, f: &FatturaElettronica) -> Result<InvoiceSide> {
        if self.issued_here(f)? {
            return Ok(InvoiceSide::OwnCopy);
        }
        let us = self.our_ids()?;
        if us.is_empty() {
            return Ok(InvoiceSide::Received);
        }
        let ours = |x: &str| us.iter().any(|u| u.eq_ignore_ascii_case(x.trim()));
        let (ced, ces) = (&f.header.cedente, &f.header.cessionario);
        let seller = ours(&ced.id_fiscale_iva.codice) || ced.codice_fiscale.as_deref().is_some_and(ours);
        let buyer = ces.id_fiscale_iva.as_ref().is_some_and(|i| ours(&i.codice)) || ces.codice_fiscale.as_deref().is_some_and(ours);
        Ok(match (seller, buyer) {
            (true, false) => InvoiceSide::Issued,
            (false, true) => InvoiceSide::Received,
            // da noi a noi: autoconsumo, omaggi
            (true, true) => InvoiceSide::OwnCopy,
            (false, false) => InvoiceSide::Stranger,
        })
    }

    /// Autofattura di questo archivio trasmessa con quel tipo, numero e data.
    fn own_self_invoice(&self, td: &str, number: &str, date: Option<chrono::NaiveDate>) -> Result<Option<i64>> {
        let date = date.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
        Ok(self
            .conn()
            .query_row(
                "SELECT document_id FROM einvoices WHERE direction = 'OUT' AND document_id IS NOT NULL AND doc_type = ?1 AND doc_number = ?2 AND doc_date = ?3 AND status <> 'SCARTATA' ORDER BY id DESC LIMIT 1",
                params![td, number, date],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Toglie una fattura ricevuta da quelle da registrare senza creare l'acquisto: è già stata
    /// registrata a mano, o non va registrata. Se nell'archivio c'è l'acquisto con lo stesso
    /// numero e la stessa data, si collega. Restituisce l'acquisto trovato.
    pub fn mark_incoming_registered(&self, id: i64) -> Result<Option<i64>> {
        let _g = self.need(crate::Area::EInvoice)?;
        let tx = self.begin()?;
        let e = self.einvoice(id)?;
        if e.direction != Direction::In || e.status != EInvoiceStatus::Received {
            return Err(StoreError::Invalid("Si può segnare come registrata solo una fattura ricevuta ancora da registrare".into()));
        }
        let f = openfatt_fatturapa::parse_bytes(&e.xml).map_err(|x| StoreError::Invalid(x.0))?;
        let d = &f.bodies[0].dati_generali.documento;
        let supplier = openfatt_fatturapa::to_domain::supplier_from(&f.header.cedente);
        let found = match self.find_party_by_tax_id(&supplier.vat_number, &supplier.tax_code)? {
            Some(p) => self.registered_purchase(p.id, &d.numero, d.data, openfatt_fatturapa::to_domain::purchase_kind(&d.tipo_documento).is_credit())?,
            None => None,
        };
        self.conn().execute("UPDATE einvoices SET status = 'REGISTRATA', document_id = ?1, updated_at = ?2, last_message = ?4 WHERE id = ?3", params![found, now_sql(), id, BY_HAND])?;
        self.audit("einvoice", id, "register", "a mano")?;
        tx.commit()?;
        Ok(found)
    }

    /// Riporta fra quelle da registrare una fattura segnata a mano come già registrata, o
    /// rimasta senza il suo acquisto.
    pub fn mark_incoming_received(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        if !self.einvoice(id)?.can_go_back() {
            return Err(StoreError::Invalid("La fattura è stata registrata dal programma: per registrarla di nuovo eliminare l'acquisto".into()));
        }
        self.conn().execute("UPDATE einvoices SET status = 'RICEVUTA', document_id = NULL, updated_at = ?1, last_message = '' WHERE id = ?2", params![now_sql(), id])?;
        self.audit("einvoice", id, "unregister", "a mano")?;
        Ok(())
    }

    /// Acquisto non annullato di un fornitore con quel numero e quella data. Una nota di credito
    /// può avere numero e data di una fattura: sono due documenti.
    fn registered_purchase(&self, supplier: i64, number: &str, date: Option<chrono::NaiveDate>, credit: bool) -> Result<Option<i64>> {
        let f = crate::DocFilter { kinds: vec![if credit { DocKind::PurchaseCreditNote } else { DocKind::PurchaseInvoice }], party_id: Some(supplier), ..Default::default() };
        let n = same_number(number);
        Ok(self.documents(&f)?.into_iter().find(|s| s.status != DocStatus::Cancelled && !n.is_empty() && Some(s.date) == date && same_number(&s.external_number) == n).map(|s| s.id))
    }

    /// Articolo di una riga di una fattura ricevuta. I codici sono del fornitore: si cercano fra
    /// i codici fornitore degli articoli e fra i codici a barre. Un nostro codice uguale non
    /// basta ("001" ce l'hanno tutti): vale per gli articoli di quel fornitore, o se anche la
    /// descrizione è la stessa cosa.
    fn incoming_product(&self, codes: &[&str], description: &str, supplier: i64) -> Result<Option<openfatt_core::model::Product>> {
        let codes: Vec<&str> = codes.iter().map(|c| c.trim()).filter(|c| !c.is_empty()).collect();
        for c in &codes {
            let mut st = self.conn().prepare_cached("SELECT id FROM products WHERE json_extract(data, '$.supplier_code') = ?1 AND json_extract(data, '$.supplier_id') = ?2 ORDER BY id LIMIT 1")?;
            if let Some(id) = st.query_row(params![c, supplier], |r| r.get::<_, i64>(0)).optional()? {
                return self.product(id);
            }
        }
        for c in codes.iter().filter(|c| openfatt_core::scan::gtin_check(c) == Some(true)) {
            if let Some(p) = self.barcode_owner(c, 0)? {
                return Ok(Some(p));
            }
        }
        let words = |s: &str| -> std::collections::HashSet<String> { s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 3).map(str::to_string).collect() };
        for c in &codes {
            let Some(p) = self.product_by_code(c)? else { continue };
            let alike = || !words(description).is_disjoint(&words(&p.description));
            if p.supplier_id == Some(supplier) || p.supplier_id.is_none() && alike() {
                return Ok(Some(p));
            }
        }
        Ok(None)
    }

    /// Registra una fattura ricevuta come documento di acquisto (crea il fornitore se nuovo).
    pub fn register_incoming(&self, einvoice_id: i64) -> Result<Vec<i64>> {
        let _g = self.need(crate::Area::EInvoice)?;
        // prima di leggere: due postazioni insieme la registrerebbero due volte
        let tx = self.begin()?;
        let e = self.einvoice(einvoice_id)?;
        if e.direction != Direction::In {
            return Err(StoreError::Invalid("Non è una fattura ricevuta".into()));
        }
        if e.status == EInvoiceStatus::Registered {
            return Err(StoreError::Invalid("Fattura già registrata".into()));
        }
        let f = openfatt_fatturapa::parse_bytes(&e.xml).map_err(|x| StoreError::Invalid(x.0))?;
        if self.issued_here(&f)? {
            let td = &f.bodies[0].dati_generali.documento.tipo_documento;
            return Err(StoreError::Invalid(format!(
                "{} {}: è la copia di un documento preparato da questa azienda, non un acquisto. L'acquisto è la fattura del fornitore; l'integrazione si crea da quella. Se è già tutto registrato, segnarla come già registrata.",
                td,
                openfatt_core::codes::document_type(td)
            )));
        }
        let vats = self.vat_codes()?;
        let supplier_tpl = openfatt_fatturapa::to_domain::supplier_from(&f.header.cedente);
        // conto per i bonifici: quello della fattura vale solo per un fornitore nuovo
        let ibans: Vec<String> = f.bodies.iter().flat_map(openfatt_fatturapa::to_domain::payment_ibans).collect();
        let good = ibans.iter().find(|i| openfatt_core::fiscal::iban_valido(i));
        let supplier = match self.find_party_by_tax_id(&supplier_tpl.vat_number, &supplier_tpl.tax_code)? {
            Some(mut p) => {
                if !p.role.is_supplier() {
                    p.role = openfatt_core::model::PartyRole::Both;
                    p = self.save_party(&p)?;
                }
                p
            }
            None => self.save_party(&openfatt_core::model::Party { iban: good.cloned().unwrap_or_default(), ..supplier_tpl })?,
        };
        let known = openfatt_bank::normalize_iban(&supplier.iban);
        let mut warnings = Vec::new();
        if !ibans.is_empty() && !known.is_empty() && !ibans.contains(&known) {
            warnings.push(format!("ATTENZIONE: la fattura chiede di pagare sul conto {}, diverso da quello in anagrafica ({}). Le finte comunicazioni di cambio IBAN sono una truffa comune: prima di pagare verificare con il fornitore a un numero già conosciuto.", ibans.join(", "), known));
        }
        let mut ids = Vec::new();
        for bi in 0..f.bodies.len() {
            let Some(mut doc) = openfatt_fatturapa::to_domain::purchase_document(&f, bi) else { continue };
            // di un lotto si registrano solo le fatture che mancano
            if f.bodies.len() > 1 && self.registered_purchase(supplier.id, &doc.external_number, Some(doc.date), doc.kind.is_credit())?.is_some() {
                continue;
            }
            doc.party_id = Some(supplier.id);
            doc.party = supplier.clone();
            for (li, l) in doc.lines.iter_mut().enumerate() {
                if let Some(v) = vats.iter().find(|v| v.rate == l.vat.rate && v.natura == l.vat.natura) {
                    l.vat.vat_id = Some(v.id);
                    l.vat.legal_ref = v.legal_ref.clone();
                }
                let codes: Vec<&str> = f.bodies[bi].linee.get(li).map(|x| x.codice_articolo.iter().map(|c| c.valore.as_str()).collect()).unwrap_or_default();
                if let Some(p) = self.incoming_product(&codes, &l.description, supplier.id)? {
                    // articoli con varianti o seriali: il collegamento richiede dati che la fattura non porta
                    if p.variants.is_empty() && p.tracking != openfatt_core::model::Tracking::Serial {
                        l.product_id = Some(p.id);
                    }
                }
            }
            // merce già entrata con l'arrivo dello stesso DDT: le righe si collegano all'arrivo
            // e non caricano di nuovo il magazzino
            let mut notes = warnings.clone();
            notes.extend(self.link_goods_receipts(&mut doc, &f.bodies[bi], supplier.id)?);
            let dues = std::mem::take(&mut doc.due_dates);
            notes.extend(declared_differences(&doc, &f.bodies[bi], &dues));
            if doc.is_foreign_currency() {
                notes.push(format!("Fattura in {}: indicare il cambio, altrimenti nei registri IVA gli importi valgono come euro.", doc.currency_code()));
            }
            if !notes.is_empty() {
                doc.internal_notes = notes.join("\n");
            }
            // la bozza prende il numero di protocollo, che resta quello
            doc.status = DocStatus::Draft;
            let mut issued = self.save_document(&doc)?;
            issued.status = DocStatus::Issued;
            let issued = self.save_document(&issued)?;
            // scadenze come indicate dal fornitore, se presenti
            if !dues.is_empty() {
                self.conn().execute("DELETE FROM due_dates WHERE document_id = ?1", [issued.id])?;
                for d in dues {
                    self.conn().execute(
                        "INSERT INTO due_dates(document_id, date, amount, mp_code, paid) VALUES (?1, ?2, ?3, ?4, '0')",
                        params![issued.id, d.date.format("%Y-%m-%d").to_string(), dec_to_sql(d.amount), d.mp_code],
                    )?;
                }
            }
            ids.push(issued.id);
        }
        if ids.is_empty() {
            return Err(StoreError::Invalid("Le fatture di questo file risultano già registrate".into()));
        }
        self.conn().execute(
            "UPDATE einvoices SET status = 'REGISTRATA', document_id = ?1, updated_at = ?2 WHERE id = ?3",
            params![ids.first(), now_sql(), einvoice_id],
        )?;
        self.audit("einvoice", einvoice_id, "register", &format!("{}: {}", supplier.display_name(), openfatt_core::count(ids.len(), "documento d'acquisto", "documenti d'acquisto")))?;
        tx.commit()?;
        Ok(ids)
    }

    /// Collega le righe della fattura del fornitore agli arrivi merce già registrati per i
    /// DDT che cita (DatiDDT): stesso fornitore, stesso numero (nel campo "N. DDT fornitore"
    /// dell'arrivo) e data vicina. Per ogni DDT valgono le righe indicate in
    /// RiferimentoNumeroLinea (tutte se non ce ne sono); una riga si collega a una riga
    /// dell'arrivo con lo stesso articolo e quantità ancora da fatturare. Restituisce le note
    /// per il documento: arrivi collegati, o arrivi aperti del fornitore non citati.
    pub(crate) fn link_goods_receipts(&self, doc: &mut Document, body: &openfatt_fatturapa::model::Body, supplier_id: i64) -> Result<Vec<String>> {
        let norm = same_number;
        let f = crate::DocFilter { kinds: vec![DocKind::GoodsReceipt], party_id: Some(supplier_id), status: Some(DocStatus::Issued), ..Default::default() };
        let receipts: Vec<Document> = self.documents(&f)?.into_iter().filter_map(|s| self.document(s.id).ok()).collect();
        let mut notes = Vec::new();
        let mut linked: Vec<i64> = Vec::new();
        for ddt in &body.dati_generali.ddt {
            let n = norm(&ddt.numero_ddt);
            // stesso numero; fra più arrivi con quel numero si sceglie quello con la data più vicina
            let Some(r) = receipts.iter().filter(|r| !n.is_empty() && norm(&r.external_number) == n && r.date.signed_duration_since(ddt.data_ddt).num_days().abs() <= 15).min_by_key(|r| r.date.signed_duration_since(ddt.data_ddt).num_days().abs()) else { continue };
            let wanted: Vec<usize> = if ddt.riferimento_numero_linea.is_empty() {
                (0..doc.lines.len()).collect()
            } else {
                body.linee.iter().enumerate().filter(|(_, l)| ddt.riferimento_numero_linea.contains(&l.numero_linea)).map(|(i, _)| i).collect()
            };
            let mut hits = 0;
            for i in wanted {
                let Some(pid) = doc.lines.get(i).and_then(|l| l.product_id) else { continue };
                if doc.lines[i].source_line_id.is_some() {
                    continue;
                }
                // riga dell'arrivo con lo stesso articolo e quantità ancora da fatturare
                let mut target = None;
                for rl in r.lines.iter().filter(|rl| rl.kind == openfatt_core::model::LineKind::Item && rl.product_id == Some(pid)) {
                    let residual = rl.qty - self.fulfilled_qty(rl.id)? - doc.lines.iter().filter(|x| x.source_line_id == Some(rl.id)).map(|x| x.qty).sum::<Decimal>();
                    if residual > Decimal::ZERO {
                        target = Some((rl.id, residual));
                        break;
                    }
                }
                let Some((line_id, residual)) = target else { continue };
                let qty = doc.lines[i].qty;
                if qty > residual {
                    // arrivata solo una parte: la parte arrivata si collega all'arrivo, il resto
                    // carica il magazzino; gli importi restano quelli della fattura
                    let unit = doc.lines[i].unit_price;
                    let whole = round2(qty * unit);
                    let part = round2(residual * unit);
                    let mut rest = doc.lines[i].clone();
                    rest.qty = qty - residual;
                    rest.unit_price = openfatt_core::money::round_dp((whole - part) / rest.qty, 8);
                    doc.lines[i].qty = residual;
                    doc.lines.push(rest);
                    notes.push(format!("{}: la fattura riporta {} ma con il DDT {} ne erano arrivati {}; la differenza carica il magazzino ora.", doc.lines[i].description, openfatt_core::money::fmt_it_trim(qty, 0, 3), ddt.numero_ddt, openfatt_core::money::fmt_it_trim(residual, 0, 3)));
                }
                doc.lines[i].source_doc_id = Some(r.id);
                doc.lines[i].source_line_id = Some(line_id);
                hits += 1;
            }
            if hits > 0 && !linked.contains(&r.id) {
                linked.push(r.id);
                notes.push(format!("Merce già caricata con l'arrivo n. {} del {} (DDT {} del {}): righe collegate, il magazzino non si carica di nuovo.", r.number_label(), r.date.format("%d/%m/%Y"), ddt.numero_ddt, ddt.data_ddt.format("%d/%m/%Y")));
            }
        }
        // arrivi del fornitore con merce non ancora fatturata e non citati: non si indovina,
        // si avvisa
        if doc.lines.iter().any(|l| l.product_id.is_some() && l.source_line_id.is_none()) {
            let mut open = Vec::new();
            for r in receipts.iter().filter(|r| !linked.contains(&r.id)) {
                let mut pending = false;
                for rl in r.lines.iter().filter(|rl| rl.kind == openfatt_core::model::LineKind::Item && rl.product_id.is_some()) {
                    if self.fulfilled_qty(rl.id)? < rl.qty {
                        pending = true;
                        break;
                    }
                }
                if pending {
                    open.push(format!("n. {} del {}", r.number_label(), r.date.format("%d/%m/%Y")));
                }
            }
            if !open.is_empty() {
                notes.push(format!("Attenzione: ci sono arrivi merce del fornitore non ancora fatturati ({}) e la fattura non cita i loro DDT. Se è la stessa merce, la giacenza va corretta: annullare la fattura registrata e crearla dagli arrivi.", open.join(", ")));
            }
        }
        // fattura già registrata a mano dagli arrivi (stesso numero e data): si avvisa
        let dup = crate::DocFilter { kinds: vec![DocKind::PurchaseInvoice], party_id: Some(supplier_id), ..Default::default() };
        for s in self.documents(&dup)? {
            if s.status != DocStatus::Cancelled && s.date == doc.date && norm(&s.external_number) == norm(&doc.external_number) && !doc.external_number.trim().is_empty() {
                notes.push(format!("Attenzione: la fattura n. {} del {} di questo fornitore è già registrata (protocollo {}): controllare che non sia un doppione.", doc.external_number, doc.date.format("%d/%m/%Y"), s.number_label));
                break;
            }
        }
        Ok(notes)
    }

    /// Associa la versione firmata (.p7m) a una fattura da inviare. Il contenuto firmato
    /// deve coincidere byte per byte con l'XML generato.
    pub fn attach_signed_file(&self, id: i64, p7m: &[u8]) -> Result<EInvoice> {
        let _g = self.need(crate::Area::EInvoice)?;
        let e = self.einvoice(id)?;
        if e.direction != Direction::Out || e.status != EInvoiceStatus::ToSend {
            return Err(StoreError::Invalid("Si può firmare solo una fattura emessa non ancora inviata".into()));
        }
        e.check_not_leaving("firmare")?;
        let content = openfatt_fatturapa::p7m::extract(p7m).map_err(|x| StoreError::Invalid(format!("File firmato non leggibile: {}", x)))?;
        if content != e.xml {
            return Err(StoreError::Invalid(
                "Il file firmato non contiene esattamente questa fattura: firmare il file XML salvato da questa schermata senza modificarlo".into(),
            ));
        }
        let base = e.file_name.trim_end_matches(".p7m").to_string();
        let name = format!("{}.p7m", base);
        self.conn().execute(
            "UPDATE einvoices SET original = ?1, file_name = ?2, updated_at = ?3, last_message = 'Firmata digitalmente (CAdES)' WHERE id = ?4",
            params![p7m, name, now_sql(), id],
        )?;
        self.audit("einvoice", id, "signed", &name)?;
        self.einvoice(id)
    }

    /// Rimuove la firma (prima dell'invio), tornando all'XML semplice.
    pub fn remove_signature(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        let e = self.einvoice(id)?;
        if e.status != EInvoiceStatus::ToSend {
            return Err(StoreError::Invalid("La fattura è già stata inviata".into()));
        }
        e.check_not_leaving("togliere la firma")?;
        let name = e.file_name.trim_end_matches(".p7m").to_string();
        self.conn().execute("UPDATE einvoices SET original = NULL, file_name = ?1, last_message = '' WHERE id = ?2", params![name, id])?;
        self.audit("einvoice", id, "unsigned", &name)?;
        Ok(())
    }

    pub fn delete_einvoice(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::EInvoice)?;
        let tx = self.begin()?;
        let e = self.einvoice(id)?;
        if e.direction == Direction::Out && !matches!(e.status, EInvoiceStatus::ToSend | EInvoiceStatus::Rejected) {
            return Err(StoreError::Invalid("Una fattura trasmessa allo SdI non può essere eliminata".into()));
        }
        e.check_not_leaving("eliminare")?;
        self.conn().execute("DELETE FROM einvoices WHERE id = ?1", [id])?;
        self.audit("einvoice", id, "delete", &e.file_name)?;
        tx.commit()
    }

    /// Messaggi email già elaborati (per non rielaborarli).
    pub fn mail_already_seen(&self, message_id: &str) -> Result<bool> {
        let n: i64 = self.conn().query_row("SELECT COUNT(*) FROM mail_seen WHERE message_id = ?1", [message_id], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// Messaggi della casella PEC già elaborati.
    pub fn mails_seen(&self) -> Result<std::collections::HashSet<String>> {
        let mut st = self.conn().prepare("SELECT message_id FROM mail_seen")?;
        let ids = st.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
        Ok(ids)
    }

    pub fn mark_mail_seen(&self, message_id: &str, outcome: &str) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO mail_seen(message_id, seen_at, outcome) VALUES (?1, ?2, ?3)",
            params![message_id, now_sql(), outcome],
        )?;
        Ok(())
    }

    /// Documenti emessi per cui il file della fattura elettronica non è ancora stato creato.
    /// Quelli con il file pronto sono già fra le fatture da inviare: contarli anche qui li
    /// farebbe risultare due volte.
    pub fn documents_without_einvoice(&self) -> Result<Vec<i64>> {
        let kinds: Vec<String> = DocKind::ALL.iter().filter(|k| k.is_fiscal()).map(|k| format!("'{}'", k.code())).collect();
        let mut st = self.conn().prepare(&format!(
            "SELECT d.id FROM documents d WHERE d.status = 'EMESSO' AND d.kind IN ({}) AND d.s_legacy_fe = 0
             AND NOT EXISTS (SELECT 1 FROM einvoices e WHERE e.document_id = d.id AND e.direction = 'OUT')
             ORDER BY d.date",
            kinds.join(",")
        ))?;
        let rows = st.query_map([], |r| r.get::<_, i64>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
}
