//! Lettura dei messaggi del Sistema di Interscambio (schema MessaggiTypes v1.x).

use roxmltree::Node;

use crate::parse::{child, children, text, ParseError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationKind {
    /// RC - Ricevuta di consegna
    Delivered,
    /// NS - Notifica di scarto
    Rejected,
    /// MC - Mancata consegna (la fattura è comunque emessa ed è nel cassetto fiscale)
    NotDelivered,
    /// NE - Esito committente (PA): accettazione o rifiuto
    Outcome,
    /// DT - Decorrenza termini (PA)
    Expired,
    /// AT - Attestazione di avvenuta trasmissione con impossibilità di recapito (PA)
    TransmittedUndeliverable,
    /// MT - File dei metadati (fatture ricevute)
    Metadata,
    /// EC - Esito committente inviato dal destinatario
    RecipientOutcome,
    /// SE - Scarto esito committente
    OutcomeRejected,
}

impl NotificationKind {
    pub fn code(self) -> &'static str {
        match self {
            NotificationKind::Delivered => "RC",
            NotificationKind::Rejected => "NS",
            NotificationKind::NotDelivered => "MC",
            NotificationKind::Outcome => "NE",
            NotificationKind::Expired => "DT",
            NotificationKind::TransmittedUndeliverable => "AT",
            NotificationKind::Metadata => "MT",
            NotificationKind::RecipientOutcome => "EC",
            NotificationKind::OutcomeRejected => "SE",
        }
    }
    pub fn from_code(c: &str) -> Option<Self> {
        Some(match c {
            "RC" => NotificationKind::Delivered,
            "NS" => NotificationKind::Rejected,
            "MC" => NotificationKind::NotDelivered,
            "NE" => NotificationKind::Outcome,
            "DT" => NotificationKind::Expired,
            "AT" => NotificationKind::TransmittedUndeliverable,
            "MT" => NotificationKind::Metadata,
            "EC" => NotificationKind::RecipientOutcome,
            "SE" => NotificationKind::OutcomeRejected,
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            NotificationKind::Delivered => "Consegnata",
            NotificationKind::Rejected => "Scartata",
            NotificationKind::NotDelivered => "Mancata consegna (disponibile nel cassetto fiscale)",
            NotificationKind::Outcome => "Esito del committente",
            NotificationKind::Expired => "Decorrenza termini",
            NotificationKind::TransmittedUndeliverable => "Trasmessa, impossibile recapitare",
            NotificationKind::Metadata => "Metadati fattura ricevuta",
            NotificationKind::RecipientOutcome => "Esito committente",
            NotificationKind::OutcomeRejected => "Scarto esito committente",
        }
    }
    fn from_root(name: &str) -> Option<Self> {
        Some(match name {
            "RicevutaConsegna" => NotificationKind::Delivered,
            "NotificaScarto" => NotificationKind::Rejected,
            "NotificaMancataConsegna" => NotificationKind::NotDelivered,
            "NotificaEsito" => NotificationKind::Outcome,
            "NotificaDecorrenzaTermini" => NotificationKind::Expired,
            "AttestazioneTrasmissioneFattura" => NotificationKind::TransmittedUndeliverable,
            "MetadatiInvioFile" => NotificationKind::Metadata,
            "NotificaEsitoCommittente" => NotificationKind::RecipientOutcome,
            "ScartoEsitoCommittente" => NotificationKind::OutcomeRejected,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdiError {
    pub code: String,
    pub description: String,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub kind: NotificationKind,
    pub sdi_id: String,
    /// Nome del file fattura a cui si riferisce.
    pub file_name: String,
    pub received_at: Option<String>,
    pub delivered_at: Option<String>,
    pub errors: Vec<SdiError>,
    /// Per NE/EC: EC01 accettazione, EC02 rifiuto.
    pub outcome: Option<String>,
    pub outcome_description: Option<String>,
    pub message_id: Option<String>,
    pub note: Option<String>,
    /// Per MT: codice destinatario e formato.
    pub recipient_code: Option<String>,
    pub format: Option<String>,
    pub hash: Option<String>,
}

impl Notification {
    /// Riassunto leggibile, con elenco degli errori di scarto.
    pub fn summary(&self) -> String {
        let mut s = format!("{} - file {} (id SdI {})", self.kind.label(), self.file_name, self.sdi_id);
        if let Some(o) = &self.outcome {
            let o_label = match o.as_str() {
                "EC01" => "accettata",
                "EC02" => "rifiutata",
                _ => o.as_str(),
            };
            s.push_str(&format!(" - esito: {}", o_label));
        }
        for e in &self.errors {
            s.push_str(&format!("\n  {} {}", e.code, e.description));
            if let Some(sg) = &e.suggestion {
                s.push_str(&format!(" ({})", sg));
            }
        }
        if let Some(n) = &self.note {
            s.push_str(&format!("\n  Note: {}", n));
        }
        s
    }
}

fn errors(n: Node) -> Vec<SdiError> {
    match child(n, "ListaErrori") {
        None => Vec::new(),
        Some(le) => children(le, "Errore")
            .map(|e| SdiError {
                code: text(e, "Codice").unwrap_or_default(),
                description: text(e, "Descrizione").unwrap_or_default(),
                suggestion: text(e, "Suggerimento"),
            })
            .collect(),
    }
}

/// Legge una notifica SdI. Restituisce errore se il file non è un messaggio SdI noto.
pub fn parse_notification(xml: &str) -> Result<Notification, ParseError> {
    let opts = roxmltree::ParsingOptions { allow_dtd: false, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(xml.trim_start_matches('\u{feff}'), opts)
        .map_err(|e| ParseError(format!("XML non valido: {}", e)))?;
    let root = doc.root_element();
    let kind = NotificationKind::from_root(root.tag_name().name())
        .ok_or_else(|| ParseError(format!("'{}' non è un messaggio SdI riconosciuto", root.tag_name().name())))?;

    // NotificaEsito contiene l'esito in EsitoCommittente
    let esito = child(root, "EsitoCommittente");
    let outcome = esito.and_then(|e| text(e, "Esito")).or_else(|| text(root, "Esito"));
    let outcome_description = esito.and_then(|e| text(e, "Descrizione")).or_else(|| text(root, "Descrizione"));

    Ok(Notification {
        kind,
        sdi_id: text(root, "IdentificativoSdI").unwrap_or_default(),
        file_name: text(root, "NomeFile").unwrap_or_default(),
        received_at: text(root, "DataOraRicezione"),
        delivered_at: text(root, "DataOraConsegna"),
        errors: errors(root),
        outcome,
        outcome_description,
        message_id: text(root, "MessageId"),
        note: text(root, "Note"),
        recipient_code: text(root, "CodiceDestinatario"),
        format: text(root, "Formato"),
        hash: text(root, "Hash"),
    })
}

pub fn parse_notification_bytes(bytes: &[u8]) -> Result<Notification, ParseError> {
    parse_notification(&crate::parse::decode_xml_bytes(bytes))
}

/// Consegna di una fattura, dai metadati che accompagnano i file scaricati dal portale.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliveryInfo {
    /// Nome del file fattura (può mancare: allora vale il nome del file dei metadati)
    pub file_name: String,
    pub sdi_id: String,
    pub received: Option<chrono::NaiveDateTime>,
}

/// Data, con l'ora se c'è, in una delle forme usate dai file del portale: "2026-03-10",
/// "2026-03-10T09:15:00.000+01:00", "10/03/2026 09:15".
pub fn parse_when(text: &str) -> Option<chrono::NaiveDateTime> {
    use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
    let t = text.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(t) {
        return Some(d.naive_local());
    }
    // l'ora può avere decimi e fuso, che qui non servono
    let long: String = t.chars().take(19).collect();
    for f in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%d/%m/%Y %H:%M:%S", "%d-%m-%Y %H:%M:%S"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(&long, f) {
            return Some(d);
        }
    }
    let short: String = t.chars().take(16).collect();
    if let Ok(d) = NaiveDateTime::parse_from_str(&short, "%d/%m/%Y %H:%M") {
        return Some(d);
    }
    let day: String = t.chars().take(10).collect();
    ["%Y-%m-%d", "%d/%m/%Y", "%d-%m-%Y"].iter().find_map(|f| NaiveDate::parse_from_str(&day, f).ok()).map(|d| d.and_time(NaiveTime::MIN))
}

/// Legge i metadati di una fattura scaricata dal portale. Il loro tracciato non è pubblicato: si
/// riconoscono i campi dal nome (nome del file, identificativo SdI, data di consegna o di presa
/// visione), dovunque siano. None se non è un file di metadati.
pub fn delivery_info(bytes: &[u8]) -> Option<DeliveryInfo> {
    let xml = crate::parse::decode_xml_bytes(bytes);
    let opts = roxmltree::ParsingOptions { allow_dtd: false, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(xml.trim_start_matches('\u{feff}'), opts).ok()?;
    if doc.root_element().tag_name().name().starts_with("FatturaElettronica") {
        return None;
    }
    let mut out = DeliveryInfo::default();
    // la ricezione può essere quella dello SdI, prima della consegna: vale solo se manca l'altra
    let mut taken_in = None;
    let mut field = |name: &str, value: &str| {
        let n: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        let v = value.trim();
        if v.is_empty() {
        } else if n.contains("nomefile") && out.file_name.is_empty() {
            out.file_name = v.to_string();
        } else if (n.contains("identificativosdi") || n.contains("idsdi") || n == "idfile") && out.sdi_id.is_empty() {
            out.sdi_id = v.to_string();
        } else if n.contains("data") && (n.contains("consegna") || n.contains("visione")) && out.received.is_none() {
            out.received = parse_when(v);
        } else if n.contains("data") && n.contains("ricezione") && taken_in.is_none() {
            taken_in = parse_when(v);
        }
    };
    for e in doc.descendants().filter(|e| e.is_element()) {
        for a in e.attributes() {
            field(a.name(), a.value());
        }
        if !e.children().any(|c| c.is_element()) {
            // anche nella forma chiave e valore: <campo nome="DataConsegna">...</campo>
            let named = e.attributes().find(|a| matches!(a.name().to_lowercase().as_str(), "nome" | "name" | "key" | "chiave")).map(|a| a.value().to_string());
            field(named.as_deref().unwrap_or(e.tag_name().name()), e.text().unwrap_or_default());
        }
    }
    out.received = out.received.or(taken_in);
    (!out.sdi_id.is_empty() || out.received.is_some()).then_some(out)
}
