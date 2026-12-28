//! Documenti: salvataggio, emissione con numerazione, effetti (scadenze, magazzino),
//! trasformazioni ed evasioni parziali.

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, NaiveDate};
use rusqlite::{params, OptionalExtension};
use rust_decimal::Decimal;

use openfatt_core::calc;
use openfatt_core::model::*;

use crate::{date_from_sql, date_to_sql, dec_from_sql, dec_to_sql, now, now_sql, Result, Store, StoreError};

#[derive(Debug, Clone)]
pub struct DocSummary {
    pub id: i64,
    pub kind: DocKind,
    pub status: DocStatus,
    pub number: Option<i64>,
    pub number_label: String,
    pub series: String,
    pub year: i32,
    pub date: NaiveDate,
    pub party_id: Option<i64>,
    pub party_name: String,
    pub external_number: String,
    pub total: Decimal,
    pub net_to_pay: Decimal,
    /// Stato dell'ultima fattura elettronica collegata.
    pub fe_status: Option<String>,
    /// Residuo da incassare/pagare sulle scadenze.
    pub open_amount: Decimal,
    /// Ordini: stato scelto, data prevista di conclusione e commento interno.
    pub order_status: OrderStatus,
    pub expected_date: Option<NaiveDate>,
    pub comment: String,
    /// Dati del soggetto e del documento, per filtrare gli elenchi.
    pub party_city: String,
    pub party_province: String,
    pub party_vat: String,
    pub payment_name: String,
    pub agent_id: Option<i64>,
}

/// Evasione di un ordine: righe evase e documenti che le hanno evase.
#[derive(Debug, Clone, Default)]
pub struct OrderProgress {
    pub any: bool,
    pub all: bool,
    /// Pezzi ordinati e pezzi arrivati (o evasi), somma delle righe.
    pub ordered: Decimal,
    pub arrived: Decimal,
    /// (id del documento, etichetta "Arrivo 5 del 24/2/22")
    pub targets: Vec<(i64, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct DocFilter {
    pub kinds: Vec<DocKind>,
    pub year: Option<i32>,
    pub party_id: Option<i64>,
    pub search: String,
    pub status: Option<DocStatus>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Al massimo questo numero di documenti (i più recenti), per le ricerche mentre si scrive.
    pub limit: Option<usize>,
}

/// DDT di provenienza delle righe di una fattura differita.
#[derive(Debug, Clone)]
pub struct DdtSource {
    pub doc_id: i64,
    pub number: String,
    pub date: NaiveDate,
    pub line_indexes: Vec<usize>,
}

impl Store {
    /// Documenti dal più recente. La ricerca capisce tipo, numero, data, importo, cliente e
    /// contenuto delle righe: "fattura 3", "ddt rossi", "278,16", "27/12/2026".
    pub fn documents(&self, f: &DocFilter) -> Result<Vec<DocSummary>> {
        let found = self.documents_where(f, false)?;
        // "scrivania 160": nessun documento ha quel numero, lo si cerca anche nei testi
        if found.is_empty() && openfatt_core::find::Query::new(&f.search).has_short_numbers() {
            return self.documents_where(f, true);
        }
        Ok(found)
    }

    fn documents_where(&self, f: &DocFilter, loose: bool) -> Result<Vec<DocSummary>> {
        let mut sql = String::from(
            "SELECT d.id, d.kind, d.status, d.number, d.series, d.year, d.date, d.party_id, d.party_name, d.external_number,
                    d.total, d.net_to_pay,
                    (SELECT e.status FROM einvoices e WHERE e.document_id = d.id AND e.direction = 'OUT' ORDER BY e.id DESC LIMIT 1),
                    d.s_legacy_fe, d.s_order_status, d.s_expected_date, d.s_notes,
                    d.s_city, d.s_province, d.s_vat, d.s_payment, d.agent_id
             FROM documents d WHERE 1=1",
        );
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if !f.kinds.is_empty() {
            let marks: Vec<String> = f
                .kinds
                .iter()
                .map(|k| {
                    args.push(k.code().to_string().into());
                    format!("?{}", args.len())
                })
                .collect();
            sql.push_str(&format!(" AND d.kind IN ({})", marks.join(",")));
        }
        if let Some(y) = f.year {
            args.push((y as i64).into());
            sql.push_str(&format!(" AND d.year = ?{}", args.len()));
        }
        if let Some(p) = f.party_id {
            args.push(p.into());
            sql.push_str(&format!(" AND d.party_id = ?{}", args.len()));
        }
        if let Some(s) = f.status {
            args.push(s.code().to_string().into());
            sql.push_str(&format!(" AND d.status = ?{}", args.len()));
        }
        if let Some(d) = f.from {
            args.push(date_to_sql(d).into());
            sql.push_str(&format!(" AND d.date >= ?{}", args.len()));
        }
        if let Some(d) = f.to {
            args.push(date_to_sql(d).into());
            sql.push_str(&format!(" AND d.date <= ?{}", args.len()));
        }
        if !f.search.trim().is_empty() {
            args.push(f.search.trim().to_string().into());
            args.push(i64::from(loose).into());
            sql.push_str(&format!(" AND trova_doc(?{}, ?{}, d.data, d.kind, d.number, d.series, d.external_number, d.date, d.total, d.net_to_pay, d.party_name)", args.len() - 1, args.len()));
        }
        sql.push_str(" ORDER BY d.date DESC, d.number DESC, d.id DESC");
        if let Some(n) = f.limit {
            sql.push_str(&format!(" LIMIT {}", n));
        }
        let mut st = self.conn().prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<i64>>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, Option<String>>(10)?,
                r.get::<_, Option<String>>(11)?,
                r.get::<_, Option<String>>(12)?,
                r.get::<_, i64>(13)?,
                r.get::<_, String>(14)?,
                r.get::<_, Option<String>>(15)?,
                r.get::<_, String>(16)?,
                r.get::<_, String>(17)?,
                r.get::<_, String>(18)?,
                r.get::<_, String>(19)?,
                r.get::<_, String>(20)?,
                r.get::<_, Option<i64>>(21)?,
            ))
        })?;
        let rows: Vec<_> = rows.collect::<std::result::Result<_, _>>()?;
        // residui da incassare: per pochi documenti si leggono solo le loro scadenze,
        // per elenchi lunghi conviene una sola lettura di tutto lo scadenzario
        let open = if rows.len() < 2000 { self.open_amounts_of(rows.iter().map(|r| r.0))? } else { self.open_amounts_by_doc()? };
        let mut out = Vec::new();
        for row in rows {
            let row: std::result::Result<_, rusqlite::Error> = Ok(row);
            let (id, kind, status, number, series, year, date, party_id, party_name, ext, total, net, fe, legacy, order_status, expected, comment, party_city, party_province, party_vat, payment_name, agent_id) = row?;
            let kind = DocKind::from_code(&kind).unwrap_or_default();
            let mut ext = ext.unwrap_or_default();
            let original = if legacy == 1 && !kind.is_purchase() { std::mem::take(&mut ext) } else { String::new() };
            let number_label = match crate::ledger::number_text(number, &series, original.trim()) {
                n if n.is_empty() => "(bozza)".into(),
                n => n,
            };
            out.push(DocSummary {
                id,
                kind,
                status: DocStatus::from_code(&status),
                number,
                number_label,
                series,
                year: year as i32,
                date: date_from_sql(&date),
                party_id,
                party_name: party_name.unwrap_or_default(),
                external_number: ext,
                total: dec_from_sql(total),
                net_to_pay: dec_from_sql(net),
                fe_status: if fe.is_none() && legacy == 1 { Some("PRECEDENTE".into()) } else { fe },
                open_amount: open.get(&id).copied().unwrap_or_default(),
                order_status: OrderStatus::from_name(&order_status),
                expected_date: expected.filter(|e| !e.is_empty()).map(|e| date_from_sql(&e)),
                comment,
                party_city,
                party_province,
                party_vat,
                payment_name,
                agent_id,
            });
        }
        Ok(out)
    }

    /// Evasione degli ordini di questi tipi: stato delle righe e documenti generati.
    pub fn order_progress(&self, kinds: &[DocKind]) -> Result<HashMap<i64, OrderProgress>> {
        let mut out: HashMap<i64, OrderProgress> = HashMap::new();
        if kinds.is_empty() {
            return Ok(out);
        }
        let marks = kinds.iter().map(|k| format!("'{}'", k.code())).collect::<Vec<_>>().join(",");
        // quantità evasa per riga d'origine e documenti che l'hanno evasa
        let mut done: HashMap<i64, Decimal> = HashMap::new();
        let mut targets: HashMap<i64, BTreeMap<i64, String>> = HashMap::new();
        {
            let sql = format!(
                "SELECT l.source_doc_id, l.source_line_id, l.qty, d.id, d.kind, d.number, d.series, d.date
                 FROM doc_lines l JOIN documents d ON d.id = l.document_id
                 JOIN documents o ON o.id = l.source_doc_id
                 WHERE o.kind IN ({}) AND d.status <> 'ANNULLATO' AND l.source_line_id IS NOT NULL",
                marks
            );
            let mut st = self.conn().prepare(&sql)?;
            let rows = st.query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<i64>>(5)?, r.get::<_, String>(6)?, r.get::<_, String>(7)?))
            })?;
            for row in rows {
                let (src, line, qty, id, kind, number, series, date) = row?;
                *done.entry(line).or_default() += dec_from_sql(Some(qty));
                let kind = DocKind::from_code(&kind).unwrap_or_default();
                let short = match kind {
                    DocKind::GoodsReceipt => "Arrivo",
                    DocKind::SupplierOrder => "Ordine",
                    DocKind::DeliveryNote => "DDT",
                    k => k.label(),
                };
                let num = number.map(|n| if series.is_empty() { n.to_string() } else { format!("{}/{}", n, series) }).unwrap_or_default();
                targets.entry(src).or_default().insert(id, format!("{} {} del {}", short, num, date_from_sql(&date).format("%-d/%-m/%y")));
            }
        }
        let sql = format!(
            "SELECT d.id, json_extract(j.value, '$.id'), json_extract(j.value, '$.kind'), json_extract(j.value, '$.qty'), json_extract(j.value, '$.arrived_qty')
             FROM documents d, json_each(d.data, '$.lines') j WHERE d.kind IN ({})",
            marks
        );
        let mut st = self.conn().prepare(&sql)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?)))?;
        let mut seen: HashMap<i64, (bool, bool, Decimal, Decimal)> = HashMap::new();
        for row in rows {
            let (doc, line, kind, qty, arrived) = row?;
            let qty = dec_from_sql(Some(qty));
            if kind != "Item" || qty.is_zero() {
                continue;
            }
            let f = done.get(&line).copied().unwrap_or_default() + dec_from_sql(arrived);
            let e = seen.entry(doc).or_insert((false, true, Decimal::ZERO, Decimal::ZERO));
            e.0 |= !f.is_zero();
            e.1 &= crate::flow::left_of(qty, f).is_zero();
            e.2 += qty;
            e.3 += f;
        }
        for (doc, (any, all, ordered, arrived)) in seen {
            let list = targets.remove(&doc).unwrap_or_default();
            out.insert(doc, OrderProgress { any, all: any && all, ordered, arrived, targets: list.into_iter().collect() });
        }
        Ok(out)
    }

    fn open_amounts_of(&self, ids: impl Iterator<Item = i64>) -> Result<HashMap<i64, Decimal>> {
        let mut st = self.conn().prepare_cached("SELECT amount, paid, writeoff FROM due_dates WHERE document_id = ?1")?;
        let mut m: HashMap<i64, Decimal> = HashMap::new();
        for id in ids {
            let rows = st.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for r in rows {
                let (a, p, w) = r?;
                *m.entry(id).or_default() += dec_from_sql(Some(a)) - dec_from_sql(Some(p)) - dec_from_sql(Some(w));
            }
        }
        Ok(m)
    }

    fn open_amounts_by_doc(&self) -> Result<HashMap<i64, Decimal>> {
        let mut st = self.conn().prepare("SELECT document_id, amount, paid, writeoff FROM due_dates")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?;
        let mut m: HashMap<i64, Decimal> = HashMap::new();
        for r in rows {
            let (id, a, p, w) = r?;
            *m.entry(id).or_default() += dec_from_sql(Some(a)) - dec_from_sql(Some(p)) - dec_from_sql(Some(w));
        }
        Ok(m)
    }

    pub fn document(&self, id: i64) -> Result<Document> {
        let (version, data): (i64, String) = self
            .conn()
            .query_row("SELECT version, data FROM documents WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("documento {}", id)))?;
        let mut d: Document = serde_json::from_str(&data)?;
        d.id = id;
        d.version = version;
        d.due_dates = self.due_dates_of(id)?;
        Ok(d)
    }

    pub(crate) fn due_dates_of(&self, doc_id: i64) -> Result<Vec<DueDate>> {
        let mut st = self.conn().prepare("SELECT id, date, amount, mp_code, paid, paid_date, writeoff FROM due_dates WHERE document_id = ?1 ORDER BY date, id")?;
        let rows = st.query_map([doc_id], |r| {
            Ok(DueDate {
                id: r.get(0)?,
                date: date_from_sql(&r.get::<_, String>(1)?),
                amount: dec_from_sql(r.get(2)?),
                mp_code: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                paid: dec_from_sql(r.get(4)?),
                writeoff: dec_from_sql(r.get(6)?),
                paid_date: r.get::<_, Option<String>>(5)?.map(|s| date_from_sql(&s)),
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Motivo per cui il documento non è più modificabile, se esiste.
    pub fn document_lock_reason(&self, id: i64) -> Result<Option<String>> {
        let kind: Option<String> = self.conn().query_row("SELECT kind FROM documents WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        let year: Option<i32> = self.conn().query_row("SELECT year FROM documents WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        if let Some(y) = year {
            if self.year_is_closed(y)? {
                return Ok(Some(format!("l'anno {} è chiuso (Strumenti > Operazioni di fine anno per riaprirlo)", y)));
            }
        }
        if kind.as_deref() == Some("BAN") {
            let d = self.document(id)?;
            if d.retail.as_ref().map(|r| matches!(r.rt_status, RtStatus::Printed | RtStatus::Manual)).unwrap_or(false) {
                return Ok(Some("documento commerciale emesso dal registratore: per correggere registrare un reso".into()));
            }
        }
        let legacy: Option<i64> = self.conn().query_row("SELECT COALESCE(json_extract(data, '$.legacy_fe'), 0) FROM documents WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        if legacy == Some(1) {
            return Ok(Some("documento importato: la fattura elettronica è stata gestita dal programma precedente".into()));
        }
        let fe: Option<String> = self
            .conn()
            .query_row(
                "SELECT status FROM einvoices WHERE document_id = ?1 AND direction = 'OUT' AND status NOT IN ('DA_INVIARE','SCARTATA') ORDER BY id DESC LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(s) = fe {
            return Ok(Some(format!("fattura elettronica già trasmessa (stato {}): per correggerla emettere una nota di credito", s)));
        }
        if self.maybe_sent(id)? {
            return Ok(Some(crate::einvoices::MAYBE_SENT.into()));
        }
        let paid: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM due_dates WHERE document_id = ?1 AND (paid <> '0' OR writeoff <> '0')",
            [id],
            |r| r.get(0),
        )?;
        if paid > 0 {
            return Ok(Some("ci sono pagamenti registrati sulle scadenze: annullarli prima di modificare".into()));
        }
        if self.document_in_batch(id)? {
            return Ok(Some("le scadenze sono in una distinta bancaria: annullare prima la distinta".into()));
        }
        Ok(None)
    }

    fn assign_line_ids(&self, doc: &mut Document) -> Result<()> {
        for l in doc.lines.iter_mut() {
            if l.id == 0 {
                l.id = self.next_counter("line_id")? as i64 + 1_000_000;
            }
        }
        Ok(())
    }

    fn write_document_row(&self, doc: &mut Document, totals: Option<&calc::Totals>) -> Result<()> {
        doc.year = doc.date.year();
        doc.updated_at = Some(now());
        if doc.created_at.is_none() {
            doc.created_at = doc.updated_at;
        }
        let mut stored = doc.clone();
        stored.due_dates.clear();
        let data = serde_json::to_string(&stored)?;
        let total = totals.map(|t| dec_to_sql(t.total)).unwrap_or_else(|| "0".into());
        let net = totals.map(|t| dec_to_sql(t.net_to_pay)).unwrap_or_else(|| "0".into());
        let party_name = doc.party.display_name();
        let register = doc.kind.numbering_register();
        if doc.id == 0 {
            let id = self.new_row_id("documents")?;
            self.conn().execute(
                "INSERT INTO documents(kind, status, register, series, year, number, date, party_id, party_name, external_number,
                 total, net_to_pay, version, data, created_at, updated_at, agent_id, id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1, ?13, ?14, ?14, ?15, ?16)",
                params![
                    doc.kind.code(),
                    doc.status.code(),
                    register,
                    doc.series.trim(),
                    doc.year,
                    doc.number,
                    date_to_sql(doc.date),
                    doc.party_id,
                    party_name,
                    doc.external_number,
                    total,
                    net,
                    data,
                    now_sql(),
                    doc.agent_id,
                    id
                ],
            )
            .map_err(map_unique)?;
            doc.id = id;
            doc.version = 1;
        } else {
            self.keep_version(doc.id, &data)?;
            let n = self
                .conn()
                .execute(
                    "UPDATE documents SET kind=?1, status=?2, register=?3, series=?4, year=?5, number=?6, date=?7, party_id=?8,
                     party_name=?9, external_number=?10, total=?11, net_to_pay=?12, version=version+1, data=?13, updated_at=?14, agent_id=?17
                     WHERE id=?15 AND version=?16",
                    params![
                        doc.kind.code(),
                        doc.status.code(),
                        register,
                        doc.series.trim(),
                        doc.year,
                        doc.number,
                        date_to_sql(doc.date),
                        doc.party_id,
                        party_name,
                        doc.external_number,
                        total,
                        net,
                        data,
                        now_sql(),
                        doc.id,
                        doc.version,
                        doc.agent_id
                    ],
                )
                .map_err(map_unique)?;
            if n == 0 {
                return Err(StoreError::Conflict("il documento è stato modificato in un'altra finestra o postazione: riaprirlo".into()));
            }
            doc.version += 1;
        }
        // indice delle righe (per evasioni e magazzino)
        self.conn().execute("DELETE FROM doc_lines WHERE document_id = ?1", [doc.id])?;
        for (i, l) in doc.lines.iter().enumerate() {
            self.conn().execute(
                "INSERT INTO doc_lines(id, document_id, position, product_id, qty, source_line_id, source_doc_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![l.id, doc.id, i as i64, l.product_id, dec_to_sql(l.qty), l.source_line_id, l.source_doc_id],
            )?;
        }
        Ok(())
    }

    /// Salva un documento (nuovo o esistente). Se è già emesso, ne rigenera gli effetti.
    pub fn save_document(&self, doc: &Document) -> Result<Document> {
        // un documento esistente non si cambia "travestendolo" da un tipo permesso: servono
        // i permessi sia del tipo nuovo sia di quello salvato
        let old = if doc.id != 0 { self.document(doc.id).ok() } else { None };
        let mut areas = vec![crate::kind_area(doc.kind)];
        areas.extend(old.as_ref().map(|o| crate::kind_area(o.kind)));
        let _g = self.need_all(&areas)?;
        let mut doc = doc.clone();
        if doc.id != 0 {
            if let Some(reason) = self.document_lock_reason(doc.id)? {
                return Err(StoreError::Invalid(format!("Documento non modificabile: {}", reason)));
            }
        }
        if old.as_ref().is_none_or(|o| o.date.year() != doc.date.year()) {
            self.check_year_open(doc.date.year())?;
        }
        // il numero di un documento fiscale emesso vale per il suo registro, la sua serie e il
        // suo anno: spostandolo resterebbe un buco (o due documenti con lo stesso numero)
        let issued_before = old.as_ref().filter(|o| o.status == DocStatus::Issued && doc.status == DocStatus::Issued && (o.kind.is_fiscal() || doc.kind.is_fiscal()));
        if let Some(o) = issued_before {
            if o.date.year() != doc.date.year() || o.series.trim() != doc.series.trim() || o.kind.numbering_register() != doc.kind.numbering_register() {
                return Err(StoreError::Invalid(format!("{} è già emesso: non può passare a un altro anno, serie o registro. Riportarlo in bozza, correggerlo ed emetterlo di nuovo: prenderà un numero nuovo.", o.title())));
            }
        }
        let renumbered = issued_before.is_some_and(|o| o.date != doc.date || o.number != doc.number);
        if let Some(pid) = doc.party_id {
            if doc.party.id != pid {
                if let Some(p) = self.party(pid)? {
                    doc.party = p;
                }
            }
        }
        if doc.lines.iter().any(|l| l.vat.split) {
            doc.vat_liability = "S".into();
        }
        // regime dell'azienda (forfettario, IVA per cassa) anche sui documenti creati
        // dall'archivio: trasformazioni, fatturazione differita, ricorrenti, importazioni,
        // fatture ricevute. Non sui documenti importati da altri programmi.
        let regime = self.regime();
        if doc.id == 0 && !doc.legacy_fe {
            let purchase = matches!(doc.kind, DocKind::PurchaseInvoice | DocKind::PurchaseCreditNote);
            if regime != crate::Regime::Ordinary && (doc.status == DocStatus::Draft || purchase) {
                let status = doc.status;
                doc.status = DocStatus::Draft;
                crate::apply_regime(regime, &mut doc, &self.vat_codes()?);
                doc.status = status;
            }
        }
        if regime == crate::Regime::Flat && !doc.legacy_fe {
            crate::fiscal::flat_lines(&mut doc, &self.vat_codes()?);
        }
        let tx = self.begin()?;
        self.assign_line_ids(&mut doc)?;
        self.number_draft(&mut doc)?;
        if let Some(n) = doc.number.filter(|_| renumbered) {
            self.check_chronology(&doc, n)?;
        }
        let totals = calc::compute(&doc).ok();
        let issued = doc.status == DocStatus::Issued;
        if doc.id != 0 && self.content_changes(&doc)? {
            self.drop_unsent_einvoice(doc.id)?;
        }
        self.write_document_row(&mut doc, totals.as_ref())?;
        if doc.kind == DocKind::DeliveryNote && old.as_ref().is_some_and(|o| o.date != doc.date) {
            // la data della consegna decide il periodo dell'IVA della fattura che la contiene
            self.conn().execute("UPDATE documents SET s_rev = s_rev + 1 WHERE id IN (SELECT document_id FROM doc_lines WHERE source_doc_id = ?1)", [doc.id])?;
        }
        if issued {
            self.apply_effects(&mut doc, totals.as_ref(), old.as_ref())?;
        } else if doc.status == DocStatus::Draft {
            // anche in bozza il documento ha numero e scadenze: servono per le Ri.Ba.
            self.write_dues(&doc, totals.as_ref(), old.as_ref())?;
        }
        self.audit("document", doc.id, "save", &doc.title())?;
        tx.commit()?;
        doc.due_dates = self.due_dates_of(doc.id)?;
        Ok(doc)
    }

    /// Numera il documento già al primo salvataggio, anche in bozza (se data o serie
    /// cambiano si riprende il primo numero libero del nuovo registro).
    fn number_draft(&self, doc: &mut Document) -> Result<()> {
        if doc.status != DocStatus::Draft || doc.kind == DocKind::RetailSale {
            return Ok(());
        }
        // il modello di un documento ricorrente non è un documento vero: niente numero
        if doc.id != 0 && self.is_recurring_template(doc.id)? {
            doc.number = None;
            return Ok(());
        }
        let year = doc.date.year();
        if doc.id != 0 {
            let old: Option<(i32, String, Option<i64>, String)> =
                self.conn().query_row("SELECT year, series, number, register FROM documents WHERE id = ?1", [doc.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?;
            if let Some((y, s, n, register)) = old {
                if (y != year || s != doc.series.trim() || register != doc.kind.numbering_register()) && doc.number == n {
                    doc.number = None;
                }
            }
        }
        if doc.number.is_none() {
            doc.number = Some(self.next_number(doc.kind, &doc.series, year)?);
        }
        Ok(())
    }

    fn check_year_open(&self, year: i32) -> Result<()> {
        if self.year_is_closed(year)? {
            return Err(StoreError::Invalid(format!("L'anno {} è chiuso: per aggiungere o emettere documenti riaprirlo da Strumenti > Operazioni di fine anno", year)));
        }
        Ok(())
    }

    /// Numerazione progressiva per anno con date non decrescenti. È sempre tenuta in ordine di
    /// data: basta confrontare il numero precedente e il successivo (due letture sull'indice,
    /// anche con molte fatture).
    fn check_chronology(&self, doc: &Document, number: i64) -> Result<()> {
        let near = |cmp: &str, order: &str| -> Result<Option<(i64, String)>> {
            Ok(self
                .conn()
                .query_row(
                    &format!(
                        "SELECT number, date FROM documents WHERE register = ?1 AND series = ?2 AND year = ?3 AND id <> ?4
                         AND status = 'EMESSO' AND number IS NOT NULL AND number {} ?5 ORDER BY number {} LIMIT 1",
                        cmp, order
                    ),
                    params![doc.kind.numbering_register(), doc.series.trim(), doc.date.year(), doc.id, number],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        };
        let d = date_to_sql(doc.date);
        let later = near("<", "DESC")?.filter(|(_, pd)| *pd > d).or(near(">", "ASC")?.filter(|(_, nd)| *nd < d));
        if let Some((n, d)) = later {
            return Err(StoreError::Invalid(format!(
                "Numerazione non cronologica: il documento n. {} ha data {}. Correggere data o numero.",
                n,
                date_from_sql(&d).format("%d/%m/%Y")
            )));
        }
        Ok(())
    }

    /// Il file della fattura elettronica è in corso di invio, o non si sa se è partito.
    fn maybe_sent(&self, doc_id: i64) -> Result<bool> {
        let n: i64 = self.conn().query_row("SELECT COUNT(*) FROM einvoices WHERE document_id = ?1 AND direction = 'OUT' AND status = 'DA_INVIARE' AND unsure = 1", [doc_id], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// Fattura elettronica generata ma non ancora inviata: non corrisponde più al documento.
    pub(crate) fn drop_unsent_einvoice(&self, doc_id: i64) -> Result<()> {
        if self.maybe_sent(doc_id)? {
            return Err(StoreError::Invalid(format!("Documento non modificabile: {}", crate::einvoices::MAYBE_SENT)));
        }
        self.conn().execute("DELETE FROM einvoices WHERE document_id = ?1 AND direction = 'OUT' AND status = 'DA_INVIARE'", [doc_id])?;
        Ok(())
    }

    fn is_recurring_template(&self, doc_id: i64) -> Result<bool> {
        let n: i64 = self.conn().query_row("SELECT COUNT(*) FROM recurring WHERE template_id = ?1", [doc_id], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// Scadenze già pagate o presentate in banca: non si possono rigenerare.
    fn dues_frozen(&self, doc_id: i64) -> Result<bool> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM due_dates s WHERE s.document_id = ?1 AND (s.paid <> '0' OR s.writeoff <> '0' OR EXISTS (
                SELECT 1 FROM bank_batch_items bi JOIN bank_batches b ON b.id = bi.batch_id WHERE bi.due_id = s.id AND b.status <> 'ANNULLATA'))",
            [doc_id],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Scadenze presentate in una distinta non annullata.
    pub fn document_in_batch(&self, doc_id: i64) -> Result<bool> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM due_dates s JOIN bank_batch_items bi ON bi.due_id = s.id JOIN bank_batches b ON b.id = bi.batch_id WHERE s.document_id = ?1 AND b.status <> 'ANNULLATA'",
            [doc_id],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Rigenera le scadenze del documento secondo il pagamento scelto.
    pub(crate) fn write_dues(&self, doc: &Document, totals: Option<&calc::Totals>, old: Option<&Document>) -> Result<()> {
        if self.dues_frozen(doc.id)? {
            return Ok(());
        }
        self.conn().execute("DELETE FROM due_dates WHERE document_id = ?1", [doc.id])?;
        // fattura di una vendita al banco: già incassata alla cassa
        if !doc.kind.has_due_dates() || doc.from_receipt_id.is_some() || doc.status == DocStatus::Draft && (doc.party_id.is_none() || self.is_recurring_template(doc.id)?) {
            return Ok(());
        }
        if let Some(totals) = totals.filter(|t| !t.net_to_pay.is_zero()) {
            for d in &planned_dues(doc, totals.net_to_pay, old) {
                self.conn().execute(
                    "INSERT INTO due_dates(document_id, date, amount, mp_code, paid) VALUES (?1, ?2, ?3, ?4, '0')",
                    params![doc.id, date_to_sql(d.date), dec_to_sql(d.amount), d.mp_code],
                )?;
            }
        }
        Ok(())
    }

    fn clear_effects(&self, doc_id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM stock_moves WHERE document_id = ?1", [doc_id])?;
        if !self.dues_frozen(doc_id)? {
            self.conn().execute("DELETE FROM due_dates WHERE document_id = ?1", [doc_id])?;
        }
        Ok(())
    }

    pub(crate) fn kind_of(&self, doc_id: i64) -> Result<Option<DocKind>> {
        let k: Option<String> = self.conn().query_row("SELECT kind FROM documents WHERE id = ?1", [doc_id], |r| r.get(0)).optional()?;
        Ok(k.and_then(|k| DocKind::from_code(&k)))
    }

    /// Scadenze e movimenti di magazzino di un documento emesso.
    fn apply_effects(&self, doc: &mut Document, totals: Option<&calc::Totals>, old: Option<&Document>) -> Result<()> {
        self.clear_effects(doc.id)?;
        if doc.kind == DocKind::StockTransfer {
            return self.apply_transfer(doc);
        }
        let totals = match totals {
            Some(t) => Some(t.clone()),
            None if doc.kind.is_internal() => None,
            None => Some(calc::compute(doc).map_err(|e| StoreError::Invalid(e.0))?),
        };
        self.write_dues(doc, totals.as_ref(), old)?;
        // magazzino
        let warehouse = self.resolve_warehouse(&doc.warehouse)?;
        // la merce di una vendita al banco poi fatturata è già stata scaricata dallo scontrino
        let effect = if doc.from_receipt_id.is_some() { 0 } else { doc.kind.stock_effect() };
        if effect != 0 {
            let mut source_kinds: HashMap<i64, Option<DocKind>> = HashMap::new();
            for (pos, l) in doc.lines.iter().enumerate().filter(|(_, l)| l.kind == LineKind::Item) {
                let Some(pid) = l.product_id else { continue };
                let Some(product) = self.product(pid)? else { continue };
                // al banco il gruppo (kit) resta una riga sola: i componenti si scaricano qui
                // (negli altri documenti sono righe a parte)
                let kit = doc.kind == DocKind::RetailSale && product.kind == ProductKind::Kit && !product.components.is_empty();
                if !product.manage_stock && !kit {
                    continue;
                }
                // una fattura che evade un DDT non scarica di nuovo la merce
                if let Some(src) = l.source_doc_id {
                    let k = match source_kinds.get(&src) {
                        Some(k) => *k,
                        None => {
                            let k = self.kind_of(src)?;
                            source_kinds.insert(src, k);
                            k
                        }
                    };
                    if k.map(|k| k.stock_effect() == effect).unwrap_or(false) {
                        continue;
                    }
                }
                let unit_value = if doc.kind.is_purchase() {
                    calc::apply_cascade(l.unit_price, &calc::parse_discounts(&l.discounts).unwrap_or_default())
                } else if doc.kind == DocKind::Production && !product.components.is_empty() {
                    self.bom_cost(&product)?
                } else {
                    product.cost
                };
                let base = StockMove {
                    id: 0,
                    date: doc.date,
                    product_id: pid,
                    qty: l.qty * Decimal::from(effect),
                    warehouse: warehouse.clone(),
                    unit_value,
                    reason: format!("{} {}", doc.kind.label(), doc.number_label()),
                    document_id: Some(doc.id),
                    line_id: Some(l.id),
                    lot: l.lot.trim().to_string(),
                    variant: l.variant.trim().to_string(),
                    expiry: l.lot_expiry,
                    serial: String::new(),
                };
                let reason = base.reason.clone();
                if product.manage_stock {
                    self.post_tracked_move(&product, base, &l.serials, pos + 1)?;
                }
                // produzione: si scaricano i componenti della distinta base
                if doc.kind == DocKind::Production || kit {
                    for (cp, q) in self.production_components(&product, l.qty)? {
                        if !cp.manage_stock || q.is_zero() {
                            continue;
                        }
                        // al banco non si sa quale pezzo del gruppo è uscito: non si blocca la vendita
                        if kit && (cp.tracking == Tracking::Serial || !cp.variants.is_empty()) {
                            continue;
                        }
                        let m = StockMove {
                            id: 0,
                            date: doc.date,
                            product_id: cp.id,
                            qty: -q,
                            warehouse: warehouse.clone(),
                            unit_value: cp.cost,
                            reason: format!("{} - componente di {}", reason, product.code),
                            document_id: Some(doc.id),
                            line_id: Some(l.id),
                            lot: String::new(),
                            variant: String::new(),
                            expiry: None,
                            serial: String::new(),
                        };
                        self.post_tracked_move(&cp, m, &[], pos + 1)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Prossimo numero libero nel registro/serie/anno.
    pub fn next_number(&self, kind: DocKind, series: &str, year: i32) -> Result<i64> {
        let max: Option<i64> = self.conn().query_row(
            "SELECT MAX(number) FROM documents WHERE register = ?1 AND series = ?2 AND year = ?3",
            params![kind.numbering_register(), series.trim(), year],
            |r| r.get(0),
        )?;
        Ok(max.unwrap_or(0) + 1)
    }

    /// Emette il documento: numera, storicizza i dati, genera scadenze e movimenti.
    pub fn issue_document(&self, id: i64) -> Result<Document> {
        let mut doc = self.document(id)?;
        let _g = self.need_kind(doc.kind)?;
        if doc.status == DocStatus::Cancelled {
            return Err(StoreError::Invalid("Documento annullato".into()));
        }
        if doc.status == DocStatus::Issued {
            return Ok(doc);
        }
        let before = doc.clone();
        // dati storicizzati aggiornati al momento dell'emissione
        match doc.party_id {
            Some(pid) => {
                if let Some(p) = self.party(pid)? {
                    doc.party = p;
                }
            }
            None if doc.kind.is_internal() => {}
            None => return Err(StoreError::Invalid("Selezionare il cliente/fornitore prima di emettere".into())),
        }
        if let Some(pay) = doc.payment_id {
            doc.payment = self.payment_method(pay)?;
        }
        if doc.lines.is_empty() {
            return Err(StoreError::Invalid("Il documento non ha righe".into()));
        }
        // cliente segnato come Pubblica Amministrazione dopo questa bozza (o dopo lo scarto della
        // fattura): ci vuole la scissione dei pagamenti. Le note di credito ripetono la fattura
        // che stornano, e quello che è già stato pagato non cambia importo
        let now_pa = doc.party.is_pa && !before.party.is_pa;
        if now_pa && !doc.kind.is_credit() && !doc.legacy_fe && doc.from_receipt_id.is_none() && !self.dues_frozen(id)? {
            crate::propose_split(self.regime(), &mut doc, &self.vat_codes()?);
        }
        // bozze salvate prima di entrare nel regime forfettario, emesse dall'elenco
        if self.regime() == crate::Regime::Flat && !doc.legacy_fe {
            crate::fiscal::flat_lines(&mut doc, &self.vat_codes()?);
        }
        let totals = if doc.kind.is_internal() {
            calc::compute(&doc).ok()
        } else {
            Some(calc::compute(&doc).map_err(|e| StoreError::Invalid(e.0))?)
        };
        let year = doc.date.year();
        doc.year = year;
        self.check_year_open(year)?;

        let tx = self.begin()?;
        let number = match doc.number {
            Some(n) => n,
            None => self.next_number(doc.kind, &doc.series, year)?,
        };
        if doc.kind.is_fiscal() {
            self.check_chronology(&doc, number)?;
        }
        doc.number = Some(number);
        doc.status = DocStatus::Issued;
        self.drop_unsent_einvoice(id)?;
        self.write_document_row(&mut doc, totals.as_ref())?;
        self.apply_effects(&mut doc, totals.as_ref(), Some(&before))?;
        self.audit("document", doc.id, "issue", &doc.title())?;
        tx.commit()?;
        self.document(id)
    }

    /// Riporta in bozza un documento emesso (se non trasmesso e senza pagamenti).
    pub fn revert_to_draft(&self, id: i64) -> Result<Document> {
        let _g = { let k = self.document(id)?.kind; self.need_kind(k)? };
        if let Some(r) = self.document_lock_reason(id)? {
            return Err(StoreError::Invalid(format!("Impossibile riportare in bozza: {}", r)));
        }
        let used = self.children_count(id)?;
        if used > 0 {
            return Err(StoreError::Invalid(format!("Il documento è già stato trasformato in {}, che vanno eliminati prima", openfatt_core::count(used as usize, "altro documento", "altri documenti"))));
        }
        let mut doc = self.document(id)?;
        let before = doc.clone();
        let tx = self.begin()?;
        self.clear_effects(id)?;
        self.drop_unsent_einvoice(id)?;
        doc.status = DocStatus::Draft;
        // il numero resta riservato per evitare buchi nella numerazione
        let totals = calc::compute(&doc).ok();
        self.write_document_row(&mut doc, totals.as_ref())?;
        self.write_dues(&doc, totals.as_ref(), Some(&before))?;
        self.audit("document", id, "revert", &doc.title())?;
        tx.commit()?;
        self.document(id)
    }

    /// Documenti non annullati che riprendono righe di questo.
    fn children(&self, id: i64) -> Result<Vec<String>> {
        let mut st = self.conn().prepare(
            "SELECT DISTINCT d.id FROM doc_lines l JOIN documents d ON d.id = l.document_id
             WHERE l.source_doc_id = ?1 AND d.status <> 'ANNULLATO' ORDER BY d.date, d.id",
        )?;
        let ids: Vec<i64> = st.query_map([id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
        ids.into_iter().map(|id| self.document(id).map(|d| d.title())).collect()
    }

    fn children_count(&self, id: i64) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT COUNT(DISTINCT l.document_id) FROM doc_lines l JOIN documents d ON d.id = l.document_id
             WHERE l.source_doc_id = ?1 AND d.status <> 'ANNULLATO'",
            [id],
            |r| r.get(0),
        )?)
    }

    /// Annulla: il documento resta (con il suo numero) ma non produce effetti.
    pub fn cancel_document(&self, id: i64) -> Result<Document> {
        let _g = { let k = self.document(id)?.kind; self.need_kind(k)? };
        if let Some(r) = self.document_lock_reason(id)? {
            return Err(StoreError::Invalid(format!("Impossibile annullare: {}", r)));
        }
        let mut doc = self.document(id)?;
        // merce e importi di un documento già ripreso contano lì: annullandolo la fattura di un
        // DDT non scaricherebbe più il magazzino. Preventivi e ordini non hanno effetti propri.
        if doc.kind.stock_effect() != 0 || doc.kind.has_due_dates() {
            let used = self.children(id)?;
            if !used.is_empty() {
                return Err(StoreError::Invalid(format!("Impossibile annullare: è ripreso in {}. Annullare o eliminare prima {}", used.join(", "), if used.len() == 1 { "quel documento" } else { "quei documenti" })));
            }
        }
        let tx = self.begin()?;
        self.clear_effects(id)?;
        self.drop_unsent_einvoice(id)?;
        if doc.kind == DocKind::RetailSale {
            self.clear_retail_effects(id)?;
        }
        doc.status = DocStatus::Cancelled;
        let totals = calc::compute(&doc).ok();
        self.write_document_row(&mut doc, totals.as_ref())?;
        self.audit("document", id, "cancel", &doc.title())?;
        tx.commit()?;
        self.document(id)
    }

    /// Elimina un documento (resta nel cestino, da dove si può ripristinare). I documenti
    /// fiscali numerati si eliminano solo se sono l'ultimo numero del registro e non sono stati
    /// trasmessi.
    pub fn delete_document(&self, id: i64) -> Result<()> {
        let _g = { let k = self.document(id)?.kind; self.need_kind(k)? };
        if let Some(r) = self.document_lock_reason(id)? {
            return Err(StoreError::Invalid(format!("Impossibile eliminare: {}", r)));
        }
        if self.children_count(id)? > 0 {
            return Err(StoreError::Invalid("Il documento è stato evaso in altri documenti".into()));
        }
        let doc = self.document(id)?;
        if doc.kind.is_fiscal() {
            if let Some(n) = doc.number {
                let next = self.next_number(doc.kind, &doc.series, doc.year)?;
                if n + 1 != next {
                    return Err(StoreError::Invalid(
                        "Non è l'ultimo numero del registro: eliminarlo creerebbe un buco nella numerazione. Usare 'Annulla'.".into(),
                    ));
                }
            }
        }
        let tx = self.begin()?;
        self.drop_unsent_einvoice(id)?;
        self.trash_document(&doc)?;
        // la fattura ricevuta di un acquisto eliminato torna da registrare
        self.conn().execute("UPDATE einvoices SET document_id = NULL, status = CASE WHEN direction = 'IN' AND status = 'REGISTRATA' THEN 'RICEVUTA' ELSE status END WHERE document_id = ?1", [id])?;
        if doc.kind == DocKind::RetailSale {
            self.clear_retail_effects(id)?;
        }
        self.conn().execute("DELETE FROM documents WHERE id = ?1", [id])?;
        self.audit("document", id, "delete", &doc.title())?;
        tx.commit()?;
        Ok(())
    }

    /// Copia un documento in una nuova bozza.
    pub fn duplicate_document(&self, id: i64, kind: Option<DocKind>) -> Result<Document> {
        let src = self.document(id)?;
        let mut d = fresh_copy(&src, kind.unwrap_or(src.kind), chrono::Local::now().date_naive());
        if d.kind != src.kind {
            crate::propose_split(self.regime(), &mut d, &self.vat_codes()?);
        }
        self.save_document(&d)
    }

    /// Note ad uso interno del documento (non vanno in stampa né nella fattura
    /// elettronica): si possono cambiare anche a documento emesso, dall'elenco.
    pub fn set_internal_notes(&self, id: i64, notes: &str) -> Result<()> {
        let _g = { let k = self.document(id)?.kind; self.need_kind(k)? };
        let new: String = self.conn().query_row("SELECT json_set(data, '$.internal_notes', ?2) FROM documents WHERE id = ?1", params![id, notes.trim()], |r| r.get(0))?;
        self.keep_version(id, &new)?;
        let n = self.conn().execute("UPDATE documents SET data = json_set(data, '$.internal_notes', ?2) WHERE id = ?1", rusqlite::params![id, notes.trim()])?;
        if n == 0 {
            return Err(StoreError::NotFound(format!("documento {}", id)));
        }
        self.audit("document", id, "notes", "note interne")?;
        Ok(())
    }

    /// Quantità già evasa di una riga (somma delle righe derivate non annullate).
    pub fn fulfilled_qty(&self, line_id: i64) -> Result<Decimal> {
        let mut st = self.conn().prepare(
            "SELECT l.qty FROM doc_lines l JOIN documents d ON d.id = l.document_id WHERE l.source_line_id = ?1 AND d.status <> 'ANNULLATO'",
        )?;
        let rows = st.query_map([line_id], |r| r.get::<_, String>(0))?;
        let mut t = Decimal::ZERO;
        for r in rows {
            t += dec_from_sql(Some(r?));
        }
        Ok(t)
    }

    /// Quantità arrivata tramite documenti collegati, riga per riga, per le righe di un ordine.
    pub fn linked_arrivals(&self, document_id: i64) -> Result<HashMap<i64, Decimal>> {
        let mut st = self.conn().prepare(
            "SELECT l.source_line_id, l.qty FROM doc_lines l JOIN documents d ON d.id = l.document_id
             WHERE l.source_doc_id = ?1 AND l.source_line_id IS NOT NULL AND d.status <> 'ANNULLATO'",
        )?;
        let rows = st.query_map([document_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut m: HashMap<i64, Decimal> = HashMap::new();
        for row in rows {
            let (line, qty) = row?;
            *m.entry(line).or_default() += dec_from_sql(Some(qty));
        }
        Ok(m)
    }

    /// Stato di evasione: (evaso completamente, evaso parzialmente).
    pub fn fulfillment_state(&self, doc: &Document) -> Result<(bool, bool)> {
        let mut any = false;
        let mut all = true;
        for l in doc.lines.iter().filter(|l| l.kind == LineKind::Item && !l.qty.is_zero()) {
            let f = self.fulfilled_qty(l.id)? + l.arrived_qty;
            any |= !f.is_zero();
            all &= crate::flow::left_of(l.qty, f).is_zero();
        }
        Ok((any && all, any && !all))
    }

    /// Crea una nuova bozza di tipo `target` da uno o più documenti (stesso soggetto),
    /// riportando le quantità residue e i collegamenti riga per riga.
    pub fn transform(&self, source_ids: &[i64], target: DocKind) -> Result<Document> {
        self.transform_on(source_ids, target, chrono::Local::now().date_naive())
    }

    /// Come [`Store::transform`], con la data del documento nuovo.
    pub(crate) fn transform_on(&self, source_ids: &[i64], target: DocKind, date: NaiveDate) -> Result<Document> {
        if source_ids.is_empty() {
            return Err(StoreError::Invalid("Nessun documento selezionato".into()));
        }
        let mut sources: Vec<Document> = source_ids.iter().map(|id| self.document(*id)).collect::<Result<_>>()?;
        sources.sort_by(|a, b| a.date.cmp(&b.date).then(a.number.cmp(&b.number)));
        let first = sources[0].clone();
        for s in &sources {
            if s.status == DocStatus::Cancelled {
                return Err(StoreError::Invalid(format!("{} è annullato", s.title())));
            }
            if !s.kind.transform_targets().contains(&target) {
                return Err(StoreError::Invalid(format!("Da {} non si può generare {}", s.kind.label(), target.label())));
            }
            if s.party_id != first.party_id {
                return Err(StoreError::Invalid("I documenti selezionati devono avere lo stesso cliente/fornitore".into()));
            }
            if s.currency_code() != first.currency_code() {
                return Err(StoreError::Invalid(format!("I documenti selezionati devono essere nella stessa valuta: {} è in {}, {} in {}", first.title(), first.currency_code(), s.title(), s.currency_code())));
            }
            if s.kind == DocKind::DeliveryNote && s.status != DocStatus::Issued {
                return Err(StoreError::Invalid(format!("{} deve essere emesso prima della fatturazione", s.title())));
            }
        }
        let mut d = Document::new(target);
        d.date = date;
        d.party_id = first.party_id;
        // l'anagrafica di adesso: dal preventivo possono essere cambiati indirizzo, codice SdI...
        d.party = first.party_id.map(|id| self.party(id)).transpose()?.flatten().unwrap_or_else(|| first.party.clone());
        d.payment_id = first.payment_id;
        d.payment = first.payment.clone();
        d.prices_include_vat = first.prices_include_vat;
        // la valuta con il cambio più recente (i documenti sono in ordine di data)
        d.currency = first.currency.clone();
        d.exchange_rate = sources.last().map(|s| s.exchange_rate).unwrap_or(first.exchange_rate);
        // quello che è uguale in tutti i documenti di partenza; se cambia da uno all'altro si
        // lascia vuoto (una fattura di DDT consegnati in posti diversi non ha una destinazione)
        let common = |f: fn(&Document) -> &str| {
            let v = f(&first).trim();
            if sources.iter().all(|s| f(s).trim() == v) { v.to_string() } else { String::new() }
        };
        d.destination = common(|s| &s.destination);
        d.project = common(|s| &s.project);
        d.warehouse = common(|s| &s.warehouse);
        d.intent_protocol = common(|s| &s.intent_protocol);
        if target.is_sale() && target.is_fiscal() && !target.is_credit() {
            // ordini e DDT non la portano, e quella di un documento vecchio può essere scaduta
            d.intent_protocol = d.party.intent_on(d.date, &d.intent_protocol);
        }
        d.price_list_id = first.price_list_id.filter(|id| sources.iter().all(|s| s.price_list_id == Some(*id)));
        if d.destination.is_empty() && target.has_transport() {
            // come scegliendo il cliente: la sua sede con "destinazione proposta"
            d.destination = d.party.sites.iter().find(|s| s.default_destination).map(|s| s.destination_text()).unwrap_or_default();
        }
        if let Some(s) = sources.iter().find(|s| s.agent_id.is_some()) {
            d.agent_id = s.agent_id;
            d.commission_rate = s.commission_rate;
        }
        d.pension_fund = first.pension_fund.clone();
        d.withholdings = first.withholdings.clone();
        d.stamp = first.stamp.clone();
        d.vat_liability = first.vat_liability.clone();
        d.series = if target.numbering_register() == first.kind.numbering_register() { first.series.clone() } else { String::new() };
        d.related = sources.iter().flat_map(|s| s.related.iter().filter(|r| r.kind != "FATTURA").cloned()).collect();
        let credit = target.is_credit();
        let all_ddt = sources.iter().all(|s| s.kind == DocKind::DeliveryNote);
        if target == DocKind::Invoice && all_ddt {
            d.fe_type = "TD24".into();
        }
        // nota di credito: storno di ogni fattura, citata in testa alle sue righe e nei
        // riferimenti (DatiFattureCollegate)
        if credit {
            for s in &sources {
                self.append_credit_source(&mut d, s, None)?;
            }
            return self.save_document(&d);
        }
        // fattura di saldo dalle fatture d'acconto: si detraggono; se erano su un preventivo o
        // un ordine, si riprende anche il lavoro ancora da fatturare e si detraggono tutti i
        // suoi acconti aperti
        if sources.iter().all(|s| s.kind == DocKind::DownPaymentInvoice) {
            self.settle_down_payments(&mut d, &sources)?;
            return self.save_document(&d);
        }
        for s in &sources {
            let with_ref = sources.len() > 1 || s.kind == DocKind::DeliveryNote || s.kind == DocKind::GoodsReceipt;
            self.append_source_lines(&mut d, s, with_ref)?;
        }
        if d.lines.iter().all(|l| l.kind == LineKind::Text) {
            return Err(StoreError::Invalid("Tutte le righe risultano già evase".into()));
        }
        // acconti emessi sui documenti di partenza o su quelli da cui derivano (anche fatturando
        // un DDT nato da un ordine o da un preventivo con l'acconto): si detraggono
        let origins: Vec<i64> = sources.iter().map(|s| s.id).collect();
        self.deduct_linked_down_payments(&mut d, &origins)?;
        if target == DocKind::SelfInvoice {
            self.prepare_self_invoice(&mut d, &sources)?;
        } else {
            // DDT, ordini e preventivi non portano la scissione: la fattura alla PA la vuole
            crate::propose_split(self.regime(), &mut d, &self.vat_codes()?);
        }
        self.save_document(&d)
    }

    /// Autofattura o integrazione da fatture del fornitore: tipo proposto secondo il paese
    /// del fornitore e la natura delle righe, estremi della fattura originale, IVA da integrare.
    fn prepare_self_invoice(&self, d: &mut Document, sources: &[Document]) -> Result<()> {
        let country = d.party.country.trim().to_uppercase();
        let items: Vec<&DocLine> = d.lines.iter().filter(|l| l.kind == LineKind::Item).collect();
        let with_vat = items.iter().any(|l| !l.vat.rate.is_zero());
        let mut goods = false;
        for l in items {
            if let Some(p) = l.product_id {
                goods |= self.product(p)?.map(|x| !x.is_service).unwrap_or(false);
            }
        }
        d.fe_type = match country.as_str() {
            "" | "IT" => "TD16",
            // da San Marino il TD28 è per le fatture di carta con l'IVA addebitata; senza IVA
            // si integra come per gli altri paesi fuori dall'Unione
            "SM" if with_vat => "TD28",
            c if openfatt_core::codes::PAESI_UE.contains(&c) => {
                if goods {
                    "TD18"
                } else {
                    "TD17"
                }
            }
            _ => {
                if goods {
                    "TD19"
                } else {
                    "TD17"
                }
            }
        }
        .into();
        d.payment_id = None;
        d.payment = None;
        d.withholdings.clear();
        d.pension_fund = None;
        d.stamp = Stamp::default();
        d.vat_liability = "I".into();
        d.destination.clear();
        d.intent_protocol.clear();
        d.related = sources
            .iter()
            .map(|s| RelatedDoc { kind: "FATTURA".into(), number: if s.external_number.trim().is_empty() { s.number_label() } else { s.external_number.trim().to_string() }, date: Some(s.date), ..Default::default() })
            .collect();
        d.causale = sources
            .iter()
            .map(|s| format!("{} n. {} del {} di {}", if d.fe_type == "TD28" { "Fattura con IVA" } else { "Integrazione fattura" }, if s.external_number.trim().is_empty() { s.number_label() } else { s.external_number.trim().to_string() }, s.date.format("%d/%m/%Y"), s.party.display_name()))
            .collect::<Vec<_>>()
            .join("; ");
        // le righe arrivano senza IVA (reverse charge): si propone l'aliquota ordinaria
        let vats = self.vat_codes()?;
        let ordinary = vats.iter().find(|v| v.code == "22" && v.active).map(VatRef::from_code).unwrap_or(VatRef { vat_id: None, rate: Decimal::from(22), natura: None, legal_ref: String::new(), split: false });
        for l in d.lines.iter_mut().filter(|l| l.kind == LineKind::Item && l.vat.rate.is_zero()) {
            l.vat = ordinary.clone();
        }
        Ok(())
    }

    /// DDT d'origine delle righe (per i DatiDDT della fattura elettronica differita).
    pub fn ddt_sources(&self, doc: &Document) -> Result<Vec<DdtSource>> {
        let mut map: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for (i, l) in doc.lines.iter().enumerate() {
            if let Some(src) = l.source_doc_id {
                if l.kind == LineKind::Item {
                    map.entry(src).or_default().push(i);
                }
            }
        }
        let mut out = Vec::new();
        for (src, idx) in map {
            if self.kind_of(src)? != Some(DocKind::DeliveryNote) {
                continue;
            }
            let s = self.document(src)?;
            out.push(DdtSource { doc_id: src, number: s.number_label(), date: s.date, line_indexes: idx });
        }
        Ok(out)
    }

    /// Importa un documento storico così com'è (numero, stato emesso, scadenze e pagamenti
    /// del file d'origine). Non applica il controllo cronologico della numerazione.
    pub fn import_document(&self, doc: &Document) -> Result<Document> {
        let _g = self.need_kind(doc.kind)?;
        let mut doc = doc.clone();
        doc.id = 0;
        doc.version = 0;
        if doc.lines.iter().any(|l| l.vat.split) {
            doc.vat_liability = "S".into();
        }
        if doc.number.is_some() && doc.status == DocStatus::Draft {
            doc.status = DocStatus::Issued;
        }
        let dues = std::mem::take(&mut doc.due_dates);
        let tx = self.begin()?;
        self.assign_line_ids(&mut doc)?;
        let totals = calc::compute(&doc).ok();
        self.write_document_row(&mut doc, totals.as_ref())?;
        if doc.status == DocStatus::Issued {
            self.apply_effects(&mut doc, totals.as_ref(), None)?;
            if !dues.is_empty() {
                self.conn().execute("DELETE FROM due_dates WHERE document_id = ?1", [doc.id])?;
                for d in &dues {
                    self.conn().execute(
                        "INSERT INTO due_dates(document_id, date, amount, mp_code, paid, paid_date) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![doc.id, date_to_sql(d.date), dec_to_sql(d.amount), if d.mp_code.is_empty() { "MP05" } else { d.mp_code.as_str() }, dec_to_sql(d.paid), d.paid_date.map(date_to_sql)],
                    )?;
                }
            }
        }
        self.audit("document", doc.id, "import", &doc.title())?;
        tx.commit()?;
        self.document(doc.id)
    }

    /// Anni presenti in archivio (per i filtri).
    pub fn document_years(&self) -> Result<Vec<i32>> {
        let mut st = self.conn().prepare("SELECT DISTINCT year FROM documents ORDER BY year DESC")?;
        let rows = st.query_map([], |r| r.get::<_, i64>(0))?;
        Ok(rows.filter_map(|r| r.ok()).map(|y| y as i32).collect())
    }
}

impl Store {
    /// Trasferimento: per ogni riga scarico dal magazzino d'origine e carico identico
    /// (stesso lotto, scadenza e seriali) nel magazzino di destinazione, nella stessa transazione.
    fn apply_transfer(&self, doc: &mut Document) -> Result<()> {
        let from = self.resolve_warehouse(&doc.warehouse)?;
        let to = self.resolve_warehouse(&doc.to_warehouse)?;
        if doc.to_warehouse.trim().is_empty() {
            return Err(StoreError::Invalid("Indicare il magazzino di destinazione".into()));
        }
        if from == to {
            return Err(StoreError::Invalid("Il magazzino di destinazione deve essere diverso da quello d'origine".into()));
        }
        for (pos, l) in doc.lines.iter().enumerate().filter(|(_, l)| l.kind == LineKind::Item) {
            let Some(pid) = l.product_id else { continue };
            let Some(product) = self.product(pid)? else { continue };
            if !product.manage_stock {
                continue;
            }
            if l.qty <= Decimal::ZERO {
                return Err(StoreError::Invalid(format!("Riga {}: la quantità da trasferire deve essere positiva", pos + 1)));
            }
            if product.tracking == openfatt_core::model::Tracking::None && self.stock_in(pid, &from)? < l.qty {
                return Err(StoreError::Invalid(format!(
                    "Riga {}: nel magazzino {} la giacenza di {} è di {}",
                    pos + 1,
                    from,
                    product.code,
                    openfatt_core::money::fmt_it_trim(self.stock_in(pid, &from)?, 0, 3)
                )));
            }
            let base = StockMove {
                id: 0,
                date: doc.date,
                product_id: pid,
                qty: -l.qty,
                warehouse: from.clone(),
                unit_value: product.cost,
                reason: format!("{} {} verso {}", doc.kind.label(), doc.number_label(), to),
                document_id: Some(doc.id),
                line_id: Some(l.id),
                lot: l.lot.trim().to_string(),
                variant: l.variant.trim().to_string(),
                expiry: None,
                serial: String::new(),
            };
            let outs = self.post_tracked_move(&product, base, &l.serials, pos + 1)?;
            for o in outs {
                self.insert_stock_move(&StockMove {
                    id: 0,
                    qty: -o.qty,
                    warehouse: to.clone(),
                    reason: format!("{} {} da {}", doc.kind.label(), doc.number_label(), from),
                    ..o
                })?;
            }
        }
        Ok(())
    }
}

/// Scadenze di un documento che si salva. Quelle che aveva (indicate dal fornitore nella sua
/// fattura, o spostate a mano) restano finché non cambiano data, netto o condizione di
/// pagamento. Senza una condizione, un importo corretto si ripartisce sulle stesse date.
fn planned_dues(doc: &Document, net: Decimal, old: Option<&Document>) -> Vec<DueDate> {
    let fresh = || calc::due_dates(doc.date, net, &doc.payment.clone().unwrap_or_default());
    let Some(o) = old.filter(|o| !o.due_dates.is_empty() && o.date == doc.date && o.payment == doc.payment && o.kind.is_credit() == doc.kind.is_credit()) else { return fresh() };
    let Ok(before) = calc::compute(o).map(|t| t.net_to_pay) else { return fresh() };
    if before == net {
        // bozza di una versione precedente, con il "fine mese" contato a giorni: si rifà
        let same = |list: &[DueDate]| list.len() == o.due_dates.len() && list.iter().zip(&o.due_dates).all(|(a, b)| a.date == b.date && a.amount == b.amount);
        let old_rule = o.status == DocStatus::Draft && same(&calc::due_dates_by_days(o.date, before, &o.payment.clone().unwrap_or_default()));
        return if old_rule { fresh() } else { o.due_dates.clone() };
    }
    let sum: Decimal = o.due_dates.iter().map(|d| d.amount).sum();
    if doc.payment.is_some() || o.due_dates.len() < 2 && o.due_dates[0].date == doc.date || sum.is_zero() || (before > Decimal::ZERO) != (net > Decimal::ZERO) {
        return fresh();
    }
    let mut dues = o.due_dates.clone();
    let last = dues.len() - 1;
    let mut left = net;
    for (i, d) in dues.iter_mut().enumerate() {
        d.amount = if i == last { left } else { openfatt_core::money::round2(d.amount * net / sum) };
        left -= d.amount;
    }
    dues
}

/// Copia di un documento da salvare come nuovo: senza numero, stato e scadenze e senza quello
/// che riguarda solo l'originale (scontrino, acconto, ordine del negozio online, spedizione,
/// evasione, numeri di serie).
pub(crate) fn fresh_copy(src: &Document, kind: DocKind, date: NaiveDate) -> Document {
    let mut d = src.clone();
    d.id = 0;
    d.version = 0;
    d.number = None;
    d.status = DocStatus::Draft;
    d.kind = kind;
    d.date = date;
    d.year = date.year();
    d.due_dates.clear();
    d.created_at = None;
    d.updated_at = None;
    d.external_number.clear();
    // né la fattura del fornitore: riepilogo IVA e data di registrazione erano di quella
    d.declared_vat.clear();
    d.registered = None;
    // la copia non è la fattura di quello scontrino
    d.from_receipt = None;
    d.from_receipt_id = None;
    // nemmeno l'acconto di quel preventivo
    d.down_payment_of = None;
    // la fattura elettronica di un documento importato l'ha fatta l'altro programma, questa no
    d.legacy_fe = false;
    d.exact_gross = true;
    d.shop_order.clear();
    d.retail = None;
    d.order_status = Document::new(kind).order_status;
    d.expected_date = None;
    // senza più i DDT da cui veniva non è una fattura differita
    if kind != src.kind || matches!(d.fe_type.trim(), "TD24" | "TD25") {
        d.fe_type.clear();
    }
    if kind.has_transport() {
        let t = d.transport.get_or_insert_with(Transport::default);
        t.start = None;
        t.tracking.clear();
    }
    for l in d.lines.iter_mut() {
        l.id = 0;
        l.source_line_id = None;
        l.source_doc_id = None;
        l.arrived_qty = Decimal::ZERO;
        l.not_incoming = false;
        // un numero di serie è di un solo pezzo
        l.serials.clear();
    }
    d
}

fn map_unique(e: rusqlite::Error) -> StoreError {
    match &e {
        rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
            StoreError::Invalid("Numero già utilizzato nello stesso registro, serie e anno".into())
        }
        _ => StoreError::Db(e),
    }
}
