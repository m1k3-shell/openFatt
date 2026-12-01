//! Flusso dei documenti: documenti in sospeso da includere, acconti su preventivi e ordini,
//! fattura di saldo.
//!
//! Le righe riprese da un altro documento restano collegate alla riga di origine
//! (`source_doc_id`/`source_line_id`): così il documento di origine risulta evaso (in tutto o
//! in parte), la merce di un DDT non si scarica una seconda volta in fattura e la fattura
//! differita porta i DatiDDT.

use rust_decimal::Decimal;

use openfatt_core::calc;
use openfatt_core::model::{DocKind, DocLine, DocStatus, Document, LineKind, OrderStatus, VatRef};
use openfatt_core::money::round2;

use crate::{can_deduct_down_payments, not_for_sale, DocFilter, Result, Store, StoreError};

/// Documento che si può includere in quello in lavorazione.
#[derive(Debug, Clone, PartialEq)]
pub struct Includable {
    pub id: i64,
    pub kind: DocKind,
    pub number_label: String,
    pub date: chrono::NaiveDate,
    pub total: Decimal,
    /// Righe con quantità ancora da riprendere.
    pub open_lines: usize,
    /// Già ripreso in parte da altri documenti.
    pub partial: bool,
    /// Fattura d'acconto: imponibile ancora da detrarre.
    pub down_payment: Option<Decimal>,
    /// Per un acconto: il documento su cui è stato emesso ("acconto su preventivo n. 1 del ...").
    pub note: String,
}

impl Includable {
    pub fn title(&self) -> String {
        format!("{} {} del {}", self.kind.label(), self.number_label, self.date.format("%d/%m/%Y"))
    }
}

/// Esito dell'inclusione: righe riprese e acconti detratti.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IncludeReport {
    pub lines: usize,
    pub documents: Vec<String>,
    pub deducted: Vec<String>,
}

impl IncludeReport {
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        if self.lines > 0 {
            parts.push(format!("{} righe da {}", self.lines, self.documents.join(", ")));
        }
        if !self.deducted.is_empty() {
            parts.push(format!("detratti gli acconti {}", self.deducted.join(", ")));
        }
        if parts.is_empty() {
            "Nessuna riga da riprendere".into()
        } else {
            format!("Inclusi: {}", parts.join("; "))
        }
    }
}

/// Tipi di documento da cui si riprendono le righe in un documento di questo tipo (le note
/// di credito hanno il loro "Storna fattura", gli acconti si detraggono).
pub fn source_kinds(target: DocKind) -> Vec<DocKind> {
    if target.is_credit() {
        return Vec::new();
    }
    DocKind::ALL.iter().copied().filter(|k| *k != DocKind::DownPaymentInvoice && k.transform_targets().contains(&target)).collect()
}

/// Descrizione breve del documento per la riga d'acconto: "preventivo n. 84 del 15/11/2026".
fn origin_text(s: &Document) -> String {
    format!("{} n. {} del {}", s.kind.label().to_lowercase(), s.number_label(), s.date.format("%d/%m/%Y"))
}

impl Store {
    /// Quantità della riga già ripresa da documenti non annullati, tranne `exclude_doc`.
    fn taken_qty(&self, line_id: i64, exclude_doc: i64) -> Result<Decimal> {
        let mut st = self.conn().prepare_cached(
            "SELECT l.qty FROM doc_lines l JOIN documents d ON d.id = l.document_id WHERE l.source_line_id = ?1 AND d.status <> 'ANNULLATO' AND d.id <> ?2",
        )?;
        let rows = st.query_map([line_id, exclude_doc], |r| r.get::<_, String>(0))?;
        let mut t = Decimal::ZERO;
        for r in rows {
            t += crate::dec_from_sql(Some(r?));
        }
        Ok(t)
    }

    /// Quantità ancora da riprendere della riga `l`, tenendo conto delle righe già nel
    /// documento in lavorazione (anche non ancora salvate).
    fn residual_for(&self, l: &DocLine, d: &Document) -> Result<Decimal> {
        let here: Decimal = d.lines.iter().filter(|x| x.source_line_id == Some(l.id)).map(|x| x.qty).sum();
        Ok(l.qty - self.taken_qty(l.id, d.id)? - l.arrived_qty - here)
    }

    /// Aggiunge a `d` le righe ancora da riprendere di `s`, collegate riga per riga, con la
    /// riga "Rif." se richiesta. Restituisce le righe d'articolo aggiunte.
    pub(crate) fn append_source_lines(&self, d: &mut Document, s: &Document, with_ref: bool) -> Result<usize> {
        let start = d.lines.len();
        if with_ref {
            d.lines.push(DocLine {
                kind: LineKind::Text,
                description: format!("Rif. {} n. {} del {}", s.kind.label(), s.number_label(), s.date.format("%d/%m/%Y")),
                source_doc_id: Some(s.id),
                ..Default::default()
            });
        }
        let mut items = 0;
        for l in &s.lines {
            let mut nl = l.clone();
            nl.id = 0;
            nl.source_doc_id = Some(s.id);
            nl.source_line_id = if l.kind == LineKind::Item { Some(l.id) } else { None };
            if l.kind == LineKind::Item {
                let residual = self.residual_for(l, d)?;
                if residual <= Decimal::ZERO {
                    continue;
                }
                nl.qty = residual;
                items += 1;
                // prezzi IVA compresa in un documento a prezzi netti, o viceversa
                if s.prices_include_vat != d.prices_include_vat {
                    let m = Decimal::ONE + nl.vat.rate / Decimal::ONE_HUNDRED;
                    nl.unit_price = openfatt_core::money::round_dp(if d.prices_include_vat { nl.unit_price * m } else { nl.unit_price / m }, 6);
                }
            }
            nl.arrived_qty = Decimal::ZERO;
            nl.not_incoming = false;
            d.lines.push(nl);
        }
        // niente da riprendere: non restano né il riferimento né le sole righe di testo
        if items == 0 {
            d.lines.truncate(start);
        }
        Ok(items)
    }

    /// Fatture d'acconto emesse su questo preventivo o ordine.
    pub fn down_payments_of(&self, origin_id: i64) -> Result<Vec<i64>> {
        let mut st = self.conn().prepare(
            "SELECT id FROM documents WHERE kind = ?1 AND status <> 'ANNULLATO' AND json_extract(data, '$.down_payment_of') = ?2 ORDER BY date, id",
        )?;
        let ids = st.query_map(rusqlite::params![DocKind::DownPaymentInvoice.code(), origin_id], |r| r.get(0))?.collect::<std::result::Result<Vec<i64>, _>>()?;
        Ok(ids)
    }

    /// I documenti indicati e quelli da cui derivano, risalendo le righe collegate (fattura
    /// ← DDT ← ordine ← preventivo), fino a quattro passaggi.
    pub(crate) fn with_ancestors(&self, ids: &[i64]) -> Result<Vec<i64>> {
        let mut all: Vec<i64> = ids.to_vec();
        let mut frontier: Vec<i64> = ids.to_vec();
        let mut st = self.conn().prepare_cached("SELECT DISTINCT source_doc_id FROM doc_lines WHERE document_id = ?1 AND source_line_id IS NOT NULL AND source_doc_id IS NOT NULL")?;
        for _ in 0..4 {
            let mut next = Vec::new();
            for id in &frontier {
                let parents: Vec<i64> = st.query_map([id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
                for p in parents {
                    if !all.contains(&p) {
                        all.push(p);
                        next.push(p);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        Ok(all)
    }

    /// Acconti ancora da detrarre (emessi, con residuo) fra quelli indicati.
    fn still_open(&self, d: &Document, ids: &[i64]) -> Result<Vec<i64>> {
        let Some(party) = d.party_id else { return Ok(Vec::new()) };
        let open = self.open_down_payments(party, d.id)?;
        Ok(ids.iter().copied().filter(|id| open.iter().any(|o| o.id == *id) && !d.lines.iter().any(|l| crate::deducted_down_payment(l) == Some(*id))).collect())
    }

    /// Documenti in sospeso del soggetto del documento, da includere: preventivi, ordini,
    /// DDT e arrivi con righe non ancora riprese, e per le fatture gli acconti da detrarre.
    pub fn includable_documents(&self, d: &Document) -> Result<Vec<Includable>> {
        let Some(party) = d.party_id else { return Ok(Vec::new()) };
        // nella fattura d'acconto si sceglie il preventivo (o l'ordine) su cui è l'acconto
        let kinds = if d.kind == DocKind::DownPaymentInvoice {
            if d.down_payment_of.is_some() {
                return Ok(Vec::new());
            }
            vec![DocKind::Quote, DocKind::CustomerOrder]
        } else {
            source_kinds(d.kind)
        };
        let mut out = Vec::new();
        if !kinds.is_empty() {
            let f = DocFilter { kinds: kinds.clone(), party_id: Some(party), ..Default::default() };
            for s in self.documents(&f)? {
                if s.id == d.id || s.status == DocStatus::Cancelled {
                    continue;
                }
                // DDT e arrivi si riprendono solo se emessi
                if matches!(s.kind, DocKind::DeliveryNote | DocKind::GoodsReceipt) && s.status != DocStatus::Issued {
                    continue;
                }
                if s.order_status == OrderStatus::Concluded && s.kind.has_order_state() {
                    continue;
                }
                let src = self.document(s.id)?;
                // merce in conto visione, riparazione, reso...: non si fattura
                if src.kind == DocKind::DeliveryNote && d.kind.is_sale() && src.transport.as_ref().is_some_and(|t| not_for_sale(&t.reason)) {
                    continue;
                }
                let mut open_lines = 0;
                let mut partial = false;
                for l in src.lines.iter().filter(|l| l.kind == LineKind::Item && !l.qty.is_zero()) {
                    let residual = self.residual_for(l, d)?;
                    if residual > Decimal::ZERO {
                        open_lines += 1;
                    }
                    partial |= residual < l.qty;
                }
                if open_lines == 0 {
                    continue;
                }
                out.push(Includable { id: s.id, kind: s.kind, number_label: s.number_label.clone(), date: s.date, total: s.total, open_lines, partial, down_payment: None, note: String::new() });
            }
        }
        if can_deduct_down_payments(d.kind) {
            for dp in self.open_down_payments(party, d.id)? {
                if d.lines.iter().any(|l| crate::deducted_down_payment(l) == Some(dp.id)) {
                    continue;
                }
                let note = match self.document(dp.id)?.down_payment_of.and_then(|o| self.document(o).ok()) {
                    Some(o) => format!("acconto su {}", origin_text(&o)),
                    None => String::new(),
                };
                out.push(Includable { id: dp.id, kind: DocKind::DownPaymentInvoice, number_label: dp.number_label.clone(), date: dp.date, total: dp.total, open_lines: 0, partial: !dp.deducted.is_zero(), down_payment: Some(dp.residual), note });
            }
        }
        out.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
        Ok(out)
    }

    /// Include nel documento i documenti scelti: le righe ancora da riprendere, collegate a
    /// quelle di origine, e le fatture d'acconto come detrazione. Con un preventivo o un
    /// ordine si detraggono anche gli acconti emessi su di esso.
    pub fn include_documents(&self, d: &mut Document, ids: &[i64]) -> Result<IncludeReport> {
        let mut rep = IncludeReport::default();
        let mut sources: Vec<Document> = ids.iter().map(|id| self.document(*id)).collect::<Result<_>>()?;
        sources.sort_by(|a, b| a.date.cmp(&b.date).then(a.number.cmp(&b.number)));
        let mut deduct: Vec<i64> = Vec::new();
        let kinds = source_kinds(d.kind);
        for s in &sources {
            if s.status == DocStatus::Cancelled {
                return Err(StoreError::Invalid(format!("{} è annullato", s.title())));
            }
            match d.party_id {
                Some(p) if s.party_id.is_some() && s.party_id != Some(p) => {
                    return Err(StoreError::Invalid(format!("{} è intestato a {}", s.title(), s.party.display_name())));
                }
                None => {
                    d.party_id = s.party_id;
                    d.party = s.party.clone();
                    d.payment_id = s.payment_id;
                    d.payment = s.payment.clone();
                }
                _ => {}
            }
            if s.kind == DocKind::DownPaymentInvoice {
                if !can_deduct_down_payments(d.kind) {
                    return Err(StoreError::Invalid(format!("{} si detrae in una fattura di saldo", s.title())));
                }
                // acconto su un preventivo (o ordine) ancora da fatturare: si sceglie il
                // preventivo, che porta con sé il lavoro e l'acconto
                if let Some(o) = s.down_payment_of.filter(|o| !ids.contains(o)) {
                    if let Ok(origin) = self.document(o) {
                        let mut pending = false;
                        if origin.status != DocStatus::Cancelled && !(origin.order_status == OrderStatus::Concluded && origin.kind.has_order_state()) {
                            for l in origin.lines.iter().filter(|l| l.kind == LineKind::Item && !l.qty.is_zero()) {
                                if self.residual_for(l, d)? > Decimal::ZERO {
                                    pending = true;
                                    break;
                                }
                            }
                        }
                        if pending {
                            return Err(StoreError::Invalid(format!(
                                "La fattura d'acconto n. {} del {} è un acconto su {}: selezionare il {}, che porta con sé il lavoro e l'acconto",
                                s.number_label(),
                                s.date.format("%d/%m/%Y"),
                                origin_text(&origin),
                                origin.kind.label().to_lowercase()
                            )));
                        }
                    }
                }
                // già aggiunto dal suo preventivo, se scelti insieme
                if !deduct.contains(&s.id) {
                    deduct.push(s.id);
                }
                continue;
            }
            if !kinds.contains(&s.kind) {
                return Err(StoreError::Invalid(format!("Da {} non si riprendono righe in {}", s.kind.label(), d.kind.label().to_lowercase())));
            }
            if s.currency_code() != d.currency_code() {
                return Err(StoreError::Invalid(format!("{} è in {}, il documento in {}", s.title(), s.currency_code(), d.currency_code())));
            }
            if matches!(s.kind, DocKind::DeliveryNote | DocKind::GoodsReceipt) && s.status != DocStatus::Issued {
                return Err(StoreError::Invalid(format!("{} deve essere emesso", s.title())));
            }
            // sempre il riferimento al documento ripreso ("Rif. Preventivo n. 1 del ...")
            let n = self.append_source_lines(d, s, true)?;
            if n > 0 {
                rep.lines += n;
                rep.documents.push(format!("{} {}", s.kind.label(), s.number_label()));
                for r in s.related.iter().filter(|r| r.kind != "FATTURA") {
                    if !d.related.contains(r) {
                        d.related.push(r.clone());
                    }
                }
            }
            // acconti emessi su questo documento o su quelli da cui deriva (DDT ← ordine ←
            // preventivo): si detraggono anche fatturando il DDT
            if can_deduct_down_payments(d.kind) {
                for origin in self.with_ancestors(&[s.id])? {
                    for dp in self.down_payments_of(origin)? {
                        if !deduct.contains(&dp) {
                            deduct.push(dp);
                        }
                    }
                }
            }
        }
        // fattura fatta solo di DDT: fattura differita (TD24, con i DatiDDT)
        if d.kind == DocKind::Invoice && d.fe_type.trim().is_empty() && rep.lines > 0 {
            let mut all_ddt = true;
            for l in d.lines.iter().filter(|l| l.kind == LineKind::Item && crate::deducted_down_payment(l).is_none()) {
                let k = match l.source_doc_id {
                    Some(id) => self.kind_of(id)?,
                    None => None,
                };
                all_ddt &= k == Some(DocKind::DeliveryNote);
            }
            if all_ddt {
                d.fe_type = "TD24".into();
            }
        }
        let open = self.still_open(d, &deduct)?;
        if !open.is_empty() {
            self.deduct_down_payments(d, &open)?;
            for id in &open {
                if let Ok(dp) = self.document(*id) {
                    rep.deducted.push(dp.number_label());
                }
            }
        }
        if rep.lines == 0 && rep.deducted.is_empty() {
            return Err(StoreError::Invalid("I documenti scelti non hanno righe da riprendere né acconti da detrarre".into()));
        }
        Ok(rep)
    }

    /// Come `include_documents` per un solo documento, ma solo per le righe indicate (indici
    /// nelle righe del documento di origine). Restituisce le righe d'articolo riprese.
    pub fn include_lines(&self, d: &mut Document, source_id: i64, lines: &[usize]) -> Result<usize> {
        let s = self.document(source_id)?;
        if !source_kinds(d.kind).contains(&s.kind) {
            return Err(StoreError::Invalid(format!("Da {} non si riprendono righe in {}", s.kind.label(), d.kind.label().to_lowercase())));
        }
        if d.party_id.is_some() && s.party_id.is_some() && d.party_id != s.party_id {
            return Err(StoreError::Invalid(format!("{} è intestato a {}", s.title(), s.party.display_name())));
        }
        if matches!(s.kind, DocKind::DeliveryNote | DocKind::GoodsReceipt) && s.status != DocStatus::Issued {
            return Err(StoreError::Invalid(format!("{} deve essere emesso", s.title())));
        }
        if s.currency_code() != d.currency_code() {
            return Err(StoreError::Invalid(format!("{} è in {}, il documento in {}", s.title(), s.currency_code(), d.currency_code())));
        }
        if d.party_id.is_none() {
            d.party_id = s.party_id;
            d.party = s.party.clone();
            d.payment_id = s.payment_id;
            d.payment = s.payment.clone();
        }
        let mut only = s.clone();
        only.lines = s.lines.iter().enumerate().filter(|(i, _)| lines.contains(i)).map(|(_, l)| l.clone()).collect();
        let with_ref = d.lines.iter().any(|l| l.kind == LineKind::Item) || matches!(s.kind, DocKind::DeliveryNote | DocKind::GoodsReceipt);
        let n = self.append_source_lines(d, &only, with_ref)?;
        if n == 0 {
            return Err(StoreError::Invalid("Le righe scelte sono già state riprese".into()));
        }
        Ok(n)
    }

    /// Fattura d'acconto (bozza) su un preventivo o un ordine del cliente: una riga
    /// "Acconto su preventivo n. ... del ..." per aliquota, in proporzione all'imponibile del
    /// documento, con la ritenuta e la cassa delle sue righe. `amount` è l'imponibile
    /// dell'acconto oppure, con `percent`, la percentuale dell'imponibile del documento.
    pub fn down_payment_from(&self, origin_id: i64, amount: Decimal, percent: bool) -> Result<Document> {
        let mut d = Document::new(DocKind::DownPaymentInvoice);
        self.fill_down_payment(&mut d, origin_id, amount, percent)?;
        self.save_document(&d)
    }

    /// Completa una fattura d'acconto (anche già aperta, da "Includi documenti") con
    /// l'acconto sul preventivo o sull'ordine indicato: collegamento, dati del cliente e
    /// righe "Acconto su preventivo n. ... del ...".
    pub fn fill_down_payment(&self, d: &mut Document, origin_id: i64, amount: Decimal, percent: bool) -> Result<()> {
        if d.kind != DocKind::DownPaymentInvoice {
            return Err(StoreError::Invalid(format!("L'acconto su un preventivo si fattura con una fattura d'acconto, non con {}", d.kind.label().to_lowercase())));
        }
        if let Some(prev) = d.down_payment_of {
            if prev != origin_id {
                let t = self.document(prev).map(|p| p.title()).unwrap_or_default();
                return Err(StoreError::Invalid(format!("Questa fattura d'acconto è già su {}", t)));
            }
            return Err(StoreError::Invalid("Questa fattura d'acconto ha già le righe dell'acconto: modificare l'importo nella riga".into()));
        }
        let s = self.document(origin_id)?;
        if d.party_id.is_some() && s.party_id.is_some() && d.party_id != s.party_id {
            return Err(StoreError::Invalid(format!("{} è intestato a {}", s.title(), s.party.display_name())));
        }
        if !matches!(s.kind, DocKind::Quote | DocKind::CustomerOrder) {
            return Err(StoreError::Invalid(format!("L'acconto si fattura da un preventivo o da un ordine, non da {}", s.kind.label().to_lowercase())));
        }
        if s.status == DocStatus::Cancelled {
            return Err(StoreError::Invalid(format!("{} è annullato", s.title())));
        }
        if s.party_id.is_none() {
            return Err(StoreError::Invalid(format!("{} non ha il cliente", s.title())));
        }
        let t = calc::compute(&s).map_err(|e| StoreError::Invalid(format!("{}: {}", s.title(), e.0)))?;
        let mut groups: Vec<(VatRef, bool, bool, Decimal)> = Vec::new();
        for lc in t.lines.iter().filter(|l| !l.is_text && !l.is_generated) {
            match groups.iter_mut().find(|g| g.0 == lc.vat && g.1 == lc.withholding && g.2 == lc.pension_fund) {
                Some(g) => g.3 += lc.total,
                None => groups.push((lc.vat.clone(), lc.withholding, lc.pension_fund, lc.total)),
            }
        }
        groups.retain(|g| !g.3.is_zero());
        let base: Decimal = groups.iter().map(|g| g.3).sum();
        if base <= Decimal::ZERO {
            return Err(StoreError::Invalid(format!("{} non ha un imponibile da cui calcolare l'acconto", s.title())));
        }
        let total = if percent { round2(base * amount / Decimal::ONE_HUNDRED) } else { round2(amount) };
        if total <= Decimal::ZERO {
            return Err(StoreError::Invalid("L'acconto deve essere maggiore di zero".into()));
        }
        if total > base {
            return Err(StoreError::Invalid(format!("L'acconto di € {} supera l'imponibile del documento (€ {})", total, base)));
        }
        d.party_id = s.party_id;
        d.party = s.party.clone();
        d.payment_id = s.payment_id;
        d.payment = s.payment.clone();
        d.prices_include_vat = s.prices_include_vat;
        d.pension_fund = s.pension_fund.clone();
        d.withholdings = s.withholdings.clone();
        d.stamp = s.stamp.clone();
        d.vat_liability = s.vat_liability.clone();
        d.currency = s.currency.clone();
        d.exchange_rate = s.exchange_rate;
        d.agent_id = s.agent_id;
        d.commission_rate = s.commission_rate;
        d.project = s.project.clone();
        d.related = s.related.iter().filter(|r| r.kind != "FATTURA").cloned().collect();
        d.down_payment_of = Some(s.id);
        let what = format!("Acconto su {}", origin_text(&s));
        d.causale = what.clone();
        // ripartizione per aliquota; l'ultima prende il resto, così la somma torna esatta
        let multi = groups.len() > 1;
        let mut left = total;
        let n = groups.len();
        for (i, (vat, withholding, pension_fund, taxable)) in groups.into_iter().enumerate() {
            let part = if i + 1 == n { left } else { round2(total * taxable / base) };
            left -= part;
            if part.is_zero() {
                continue;
            }
            let unit = if d.prices_include_vat { round2(part + part * vat.rate / Decimal::ONE_HUNDRED) } else { part };
            let mut description = what.clone();
            if multi {
                description.push_str(&if vat.rate.is_zero() { format!(" ({})", vat.natura.clone().unwrap_or_default()) } else { format!(" (IVA {}%)", vat.rate.normalize()) });
            }
            d.lines.push(DocLine { kind: LineKind::Item, description, qty: Decimal::ONE, unit_price: unit, vat, withholding, pension_fund, ..Default::default() });
        }
        Ok(())
    }

    /// Fattura di saldo da fatture d'acconto: si riprende il lavoro del preventivo o
    /// dell'ordine su cui erano state emesse (righe non ancora fatturate) e si detraggono
    /// tutti i suoi acconti aperti, oltre a quelli scelti.
    pub(crate) fn settle_down_payments(&self, d: &mut Document, sources: &[Document]) -> Result<()> {
        let mut ids: Vec<i64> = sources.iter().map(|s| s.id).collect();
        let mut origins: Vec<i64> = Vec::new();
        for s in sources {
            if let Some(o) = s.down_payment_of {
                if !origins.contains(&o) {
                    origins.push(o);
                }
            }
        }
        let mut extra = Vec::new();
        for o in origins {
            let Ok(src) = self.document(o) else { continue };
            if src.status == DocStatus::Cancelled || src.party_id != d.party_id {
                continue;
            }
            self.append_source_lines(d, &src, true)?;
            extra.extend(self.down_payments_of(o)?.into_iter().filter(|id| !ids.contains(id)));
        }
        // gli acconti scelti si detraggono comunque (errore se già detratti); gli altri dello
        // stesso preventivo solo se hanno ancora un residuo
        let more = self.still_open(d, &extra)?;
        ids.extend(more);
        self.deduct_down_payments(d, &ids)
    }

    /// Dopo la trasformazione di preventivi o ordini in una fattura: detrae gli acconti
    /// emessi su di essi e ancora aperti.
    pub(crate) fn deduct_linked_down_payments(&self, d: &mut Document, origins: &[i64]) -> Result<()> {
        if !can_deduct_down_payments(d.kind) {
            return Ok(());
        }
        let mut ids = Vec::new();
        for o in self.with_ancestors(origins)? {
            for dp in self.down_payments_of(o)? {
                if !ids.contains(&dp) {
                    ids.push(dp);
                }
            }
        }
        let open = self.still_open(d, &ids)?;
        if !open.is_empty() {
            self.deduct_down_payments(d, &open)?;
        }
        Ok(())
    }
}
