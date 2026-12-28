//! Flusso dei documenti: documenti in sospeso da includere, acconti su preventivi e ordini,
//! fattura di saldo.
//!
//! Le righe riprese da un altro documento restano collegate alla riga di origine
//! (`source_doc_id`/`source_line_id`): così il documento di origine risulta evaso (in tutto o
//! in parte), la merce di un DDT non si scarica una seconda volta in fattura e la fattura
//! differita porta i DatiDDT.

use rusqlite::OptionalExtension;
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
            parts.push(format!("{} da {}", openfatt_core::count(self.lines, "riga", "righe"), self.documents.join(", ")));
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

/// Quantità ancora da riprendere di una riga. Vale il segno della riga: un reso in un ordine o in
/// un DDT è una quantità negativa, e si riprende come le altre.
pub(crate) fn left_of(qty: Decimal, taken: Decimal) -> Decimal {
    let left = qty - taken;
    if qty.is_sign_negative() {
        left.min(Decimal::ZERO)
    } else {
        left.max(Decimal::ZERO)
    }
}

/// Lo sconto di testata passa sulle righe, dopo il loro ("10" e "5" diventano "10+5"). Gli
/// importi restano gli stessi: il calcolo lo applica comunque riga per riga.
fn spread_discount(lines: &mut [DocLine], discount: &str) {
    let extra = discount.trim();
    if extra.is_empty() {
        return;
    }
    for l in lines.iter_mut().filter(|l| l.kind == LineKind::Item && l.calc_percent.is_none() && crate::deducted_down_payment(l).is_none()) {
        l.discounts = if l.discounts.trim().is_empty() { extra.to_string() } else { format!("{}+{}", l.discounts.trim(), extra) };
    }
}

/// Toglie lo sconto di testata portandolo sulle righe: serve prima di aggiungere importi a cui
/// non si applica (un acconto da detrarre, righe di un altro documento).
pub(crate) fn discount_on_lines(d: &mut Document) {
    let discount = std::mem::take(&mut d.discount);
    spread_discount(&mut d.lines, &discount);
}

pub(crate) fn same_discount(a: &str, b: &str) -> bool {
    calc::parse_discounts(a).ok() == calc::parse_discounts(b).ok()
}

/// Rimette in testata lo sconto scritto a mano, dopo aver incluso altri documenti: i loro sconti
/// di testata restano sulle loro righe.
pub(crate) fn put_back_discount(d: &mut Document, own: String) {
    if !own.is_empty() {
        discount_on_lines(d);
        d.discount = own;
    }
}

/// Aggiunge a `d` le righe riprese dal documento `s` (già con le quantità da riprendere) in modo
/// che valgano quanto valevano lì.
///
/// Con sconti di testata diversi, ognuno passa sulle sue righe. Le righe a percentuale
/// ("trasporto 5%") si calcolano su tutte quelle che le precedono: insieme a righe di altri
/// documenti cambierebbero importo, quindi diventano l'importo che avevano.
pub(crate) fn merge_lines(d: &mut Document, mut added: Vec<DocLine>, s: &Document) {
    let first = !d.lines.iter().any(|l| l.kind == LineKind::Item);
    let theirs = !s.discount.trim().is_empty();
    if first {
        if theirs {
            d.discount = s.discount.clone();
        }
    } else {
        let percent = added.iter().any(|l| l.calc_percent.is_some());
        if !same_discount(&d.discount, &s.discount) || percent && !d.discount.trim().is_empty() {
            discount_on_lines(d);
            spread_discount(&mut added, &s.discount);
        }
        if percent {
            // quanto valgono qui, con gli sconti di adesso
            let alone = Document { lines: added.clone(), discount: d.discount.clone(), prices_include_vat: d.prices_include_vat, ..s.clone() };
            if let Ok(t) = calc::compute(&alone) {
                for lc in &t.lines {
                    let Some(l) = lc.index.and_then(|i| added.get_mut(i)).filter(|l| l.calc_percent.is_some()) else { continue };
                    l.calc_percent = None;
                    l.qty = Decimal::ONE;
                    l.discounts.clear();
                    l.unit_price = if d.prices_include_vat { round2(lc.total + lc.total * l.vat.rate / Decimal::ONE_HUNDRED) } else { lc.total };
                }
            }
        }
    }
    d.lines.append(&mut added);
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
        Ok(left_of(l.qty, self.taken_qty(l.id, d.id)? + l.arrived_qty + here))
    }

    /// Aggiunge a `d` le righe ancora da riprendere di `s`, collegate riga per riga, con la
    /// riga "Rif." se richiesta. Restituisce le righe d'articolo aggiunte.
    pub(crate) fn append_source_lines(&self, d: &mut Document, s: &Document, with_ref: bool) -> Result<usize> {
        let mut added = Vec::new();
        if with_ref {
            added.push(DocLine {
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
                if residual.is_zero() {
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
            added.push(nl);
        }
        // niente da riprendere: non restano né il riferimento né le sole righe di testo
        if items > 0 {
            merge_lines(d, added, s);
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
                    if !residual.is_zero() {
                        open_lines += 1;
                    }
                    partial |= residual != l.qty;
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

    /// Toglie dalla testata lo sconto scritto a mano, che vale per tutto il documento, anche per le
    /// righe da includere. Quello che avevano tutti i documenti già inclusi resta: è il loro.
    pub(crate) fn take_own_discount(&self, d: &mut Document) -> Result<String> {
        if d.discount.trim().is_empty() {
            return Ok(String::new());
        }
        let sources: std::collections::BTreeSet<i64> = d.lines.iter().filter(|l| l.source_line_id.is_some()).filter_map(|l| l.source_doc_id).collect();
        let mut st = self.conn().prepare_cached("SELECT COALESCE(json_extract(data, '$.discount'), '') FROM documents WHERE id = ?1")?;
        let mut theirs = !sources.is_empty();
        for id in sources {
            theirs &= st.query_row([id], |r| r.get::<_, String>(0)).optional()?.is_some_and(|s| same_discount(&s, &d.discount));
        }
        Ok(if theirs { String::new() } else { std::mem::take(&mut d.discount) })
    }

    /// Include nel documento i documenti scelti: le righe ancora da riprendere, collegate a
    /// quelle di origine, e le fatture d'acconto come detrazione. Con un preventivo o un
    /// ordine si detraggono anche gli acconti emessi su di esso.
    pub fn include_documents(&self, d: &mut Document, ids: &[i64]) -> Result<IncludeReport> {
        let own = self.take_own_discount(d)?;
        let done = self.include_sources(d, ids, &own);
        put_back_discount(d, own);
        let (mut rep, deduct) = done?;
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

    /// Righe dei documenti scelti, e gli acconti da detrarre. `own` è lo sconto di testata del
    /// documento: a chi aveva lo stesso non si ripete sulle righe.
    fn include_sources(&self, d: &mut Document, ids: &[i64], own: &str) -> Result<(IncludeReport, Vec<i64>)> {
        let mut rep = IncludeReport::default();
        let mut sources: Vec<Document> = ids.iter().map(|id| self.document(*id)).collect::<Result<_>>()?;
        sources.sort_by(|a, b| a.date.cmp(&b.date).then(a.number.cmp(&b.number)));
        for s in sources.iter_mut().filter(|s| !own.is_empty() && same_discount(&s.discount, own)) {
            s.discount.clear();
        }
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
                                if !self.residual_for(l, d)?.is_zero() {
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
        Ok((rep, deduct))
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
        let own = self.take_own_discount(d)?;
        if !own.is_empty() && same_discount(&only.discount, &own) {
            only.discount.clear();
        }
        let done = self.append_source_lines(d, &only, with_ref);
        put_back_discount(d, own);
        let n = done?;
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
        d.intent_protocol = d.party.intent_on(d.date, if d.intent_protocol.is_empty() { &s.intent_protocol } else { &d.intent_protocol });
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
                description.push_str(&if vat.rate.is_zero() { format!(" ({})", vat.natura.clone().unwrap_or_default()) } else { format!(" (IVA {}%)", openfatt_core::money::fmt_it_trim(vat.rate, 0, 2)) });
            }
            d.lines.push(DocLine { kind: LineKind::Item, description, qty: Decimal::ONE, unit_price: unit, vat, withholding, pension_fund, ..Default::default() });
        }
        crate::propose_split(self.regime(), d, &self.vat_codes()?);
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

#[cfg(test)]
mod tests_conversioni {
    use super::*;
    use chrono::NaiveDate;
    use openfatt_core::dec;
    use openfatt_core::model::{IntentDeclaration, Party, RelatedDoc, PartySite, Transport, VatCode};

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn setup() -> (Store, Party, VatRef) {
        let s = Store::open_in_memory().unwrap();
        let c = s.save_party(&Party { name: "Rossi S.r.l.".into(), vat_number: "12345678903".into(), city: "Trento".into(), sdi_code: "ABCDEFG".into(), ..Default::default() }).unwrap();
        let v: VatCode = s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap();
        (s, c, VatRef::from_code(&v))
    }

    fn row(what: &str, qty: Decimal, price: Decimal, v: &VatRef) -> DocLine {
        DocLine { description: what.into(), qty, unit_price: price, vat: v.clone(), ..Default::default() }
    }

    fn doc(s: &Store, kind: DocKind, c: &Party, date: NaiveDate, lines: Vec<DocLine>, change: impl FnOnce(&mut Document)) -> Document {
        let mut d = Document { date, party_id: Some(c.id), lines, ..Document::new(kind) };
        if kind.has_transport() {
            d.transport = Some(Transport { reason: "Vendita".into(), ..Default::default() });
        }
        change(&mut d);
        s.save_document(&d).unwrap()
    }

    fn net(d: &Document) -> Decimal {
        calc::compute(d).unwrap().taxable
    }

    /// Ordine → DDT → fattura: destinazione, valuta, agente, commessa, magazzino e sconto di
    /// testata arrivano fino in fondo, e la riga di reso (negativa) non si perde.
    #[test]
    fn non_si_perde_niente_per_strada() {
        let (s, c, v) = setup();
        let agent = s.save_agent(&crate::Agent { name: "Verdi".into(), active: true, ..Default::default() }).unwrap();
        let order = doc(&s, DocKind::CustomerOrder, &c, day(3, 1), vec![row("Sedia", dec!(10), dec!(50), &v), row("Reso sedia difettosa", dec!(-1), dec!(50), &v)], |d| {
            d.destination = "Cantiere di via Roma 1".into();
            d.currency = "USD".into();
            d.exchange_rate = dec!(1.1);
            d.agent_id = Some(agent.id);
            d.commission_rate = Some(dec!(7));
            d.project = "C-12".into();
            d.warehouse = "Principale".into();
            d.discount = "10".into();
            d.related.push(RelatedDoc { kind: "ORDINE".into(), number: "PO-7".into(), ..Default::default() });
        });
        assert_eq!(net(&order), dec!(405));
        let ddt = s.transform(&[order.id], DocKind::DeliveryNote).unwrap();
        assert_eq!(net(&ddt), dec!(405));
        let ddt = s.issue_document(ddt.id).unwrap();
        // una riga negativa ripresa per intero: l'ordine è concluso
        assert_eq!(s.fulfillment_state(&order).unwrap(), (true, false));
        assert!(s.order_progress(&[DocKind::CustomerOrder]).unwrap()[&order.id].all);
        let pending = s.pending_delivery_notes(None, day(12, 31), None).unwrap();
        assert_eq!((pending[0].amount, pending[0].partial), (dec!(405), false));
        let inv = s.transform(&[ddt.id], DocKind::Invoice).unwrap();
        for d in [&ddt, &inv] {
            assert_eq!(d.destination, "Cantiere di via Roma 1");
            assert_eq!((d.currency.as_str(), d.exchange_rate), ("USD", dec!(1.1)));
            assert_eq!((d.agent_id, d.commission_rate), (Some(agent.id), Some(dec!(7))));
            assert_eq!((d.project.as_str(), d.warehouse.as_str(), d.discount.as_str()), ("C-12", "Principale", "10"));
            assert_eq!(d.related[0].number, "PO-7");
            assert_eq!(d.lines.iter().filter(|l| l.kind == LineKind::Item).map(|l| l.qty).collect::<Vec<_>>(), [dec!(10), dec!(-1)]);
        }
        assert_eq!(net(&inv), dec!(405));
        // la nota di credito rientra nello stesso magazzino
        let inv = s.issue_document(inv.id).unwrap();
        let nc = s.transform(&[inv.id], DocKind::CreditNote).unwrap();
        assert_eq!((nc.warehouse.as_str(), nc.project.as_str(), nc.currency.as_str(), net(&nc)), ("Principale", "C-12", "USD", dec!(405)));
        // valute diverse non si sommano
        let eur = doc(&s, DocKind::CustomerOrder, &c, day(3, 2), vec![row("Tavolo", dec!(1), dec!(100), &v)], |_| {});
        let usd = doc(&s, DocKind::CustomerOrder, &c, day(3, 2), vec![row("Tavolo", dec!(1), dec!(100), &v)], |d| d.currency = "USD".into());
        assert!(s.transform(&[eur.id, usd.id], DocKind::Invoice).unwrap_err().to_string().contains("nella stessa valuta"));
    }

    /// Destinazioni diverse: la fattura unica non ne ha una; l'agente resta.
    #[test]
    fn documenti_con_dati_diversi() {
        let (s, c, v) = setup();
        let mk = |place: &str, project: &str| doc(&s, DocKind::CustomerOrder, &c, day(4, 1), vec![row("Posa", dec!(1), dec!(100), &v)], |d| {
            d.destination = place.into();
            d.project = project.into();
        });
        let (a, b) = (mk("Trento", "C-1"), mk("Bolzano", "C-1"));
        let inv = s.transform(&[a.id, b.id], DocKind::Invoice).unwrap();
        assert_eq!((inv.destination.as_str(), inv.project.as_str()), ("", "C-1"));
        // un DDT senza destinazione nell'ordine: la sede proposta del cliente, e i dati di oggi
        let mut c2 = c.clone();
        c2.address = "Via Nuova".into();
        c2.sites = vec![PartySite { name: "Deposito".into(), address: "Via del Lavoro 3".into(), city: "Rovereto".into(), default_destination: true, ..Default::default() }];
        s.save_party(&c2).unwrap();
        let o = mk("", "");
        let mut old = o.clone();
        old.party = c.clone();
        let ddt = s.transform(&[s.save_document(&old).unwrap().id], DocKind::DeliveryNote).unwrap();
        assert!(ddt.destination.contains("Via del Lavoro 3") && ddt.party.address == "Via Nuova", "{:?}", ddt.destination);
    }

    /// Sconti di testata diversi: il totale è la somma dei documenti, non il primo sconto
    /// applicato a tutto.
    #[test]
    fn sconti_di_testata_diversi() {
        let (s, c, v) = setup();
        let mk = |discount: &str, price: Decimal| doc(&s, DocKind::Quote, &c, day(5, 1), vec![DocLine { discounts: "5".into(), ..row("Lavoro", dec!(2), price, &v) }], |d| d.discount = discount.into());
        let (a, b, n, same) = (mk("10", dec!(100)), mk("20+5", dec!(33.33)), mk("", dec!(70)), mk("10%", dec!(12)));
        let sum = net(&a) + net(&b) + net(&n);
        let inv = s.transform(&[a.id, b.id, n.id], DocKind::Invoice).unwrap();
        assert_eq!(net(&inv), sum);
        assert_eq!(inv.discount, "");
        assert_eq!(inv.lines.iter().filter(|l| l.kind == LineKind::Item).map(|l| l.discounts.as_str()).collect::<Vec<_>>(), ["5+10", "5+20+5", "5"]);
        // sconto uguale: resta in testata
        s.delete_document(inv.id).unwrap();
        let inv = s.transform(&[a.id, same.id], DocKind::Proforma).unwrap();
        s.delete_document(inv.id).unwrap();
        assert_eq!((inv.discount.as_str(), net(&inv)), ("10", net(&a) + net(&same)));
        // lo stesso includendo i documenti in una fattura già aperta
        let mut d = Document { date: day(5, 2), party_id: Some(c.id), party: c.clone(), ..Document::new(DocKind::Proforma) };
        s.include_documents(&mut d, &[a.id]).unwrap();
        assert_eq!(d.discount, "10");
        s.include_documents(&mut d, &[b.id, n.id]).unwrap();
        assert_eq!(net(&d), sum);
        // uno sconto scritto a mano in fattura vale per tutto quello che si include
        let mut d = Document { date: day(5, 2), party_id: Some(c.id), party: c.clone(), discount: "50".into(), ..Document::new(DocKind::Proforma) };
        s.include_documents(&mut d, &[n.id]).unwrap();
        assert_eq!((d.discount.as_str(), net(&d)), ("50", net(&n) / dec!(2)));
        // anche quando i documenti sono due, insieme o uno dopo l'altro, e con una riga alla volta
        let n2 = mk("", dec!(1000));
        let empty = || Document { date: day(5, 2), party_id: Some(c.id), party: c.clone(), discount: "10".into(), ..Document::new(DocKind::Proforma) };
        let tenth_off = (net(&n) + net(&n2)) * dec!(0.9);
        let (mut one, mut two, mut three) = (empty(), empty(), empty());
        s.include_documents(&mut one, &[n.id, n2.id]).unwrap();
        for id in [n.id, n2.id] {
            s.include_documents(&mut two, &[id]).unwrap();
            s.include_lines(&mut three, id, &[0]).unwrap();
        }
        for d in [&one, &two, &three] {
            assert_eq!((d.discount.as_str(), net(d)), ("10", tenth_off), "{:?}", d.lines);
        }
        // chi aveva lo stesso sconto non lo riceve due volte; uno diverso resta sulle sue righe
        s.include_documents(&mut one, &[a.id]).unwrap();
        assert_eq!((one.discount.as_str(), net(&one)), ("10", tenth_off + net(&a)));
        s.include_documents(&mut one, &[b.id]).unwrap();
        assert_eq!(one.lines.last().unwrap().discounts, "5+20+5");
        assert!((net(&one) - tenth_off - net(&a) - net(&b) * dec!(0.9)).abs() <= dec!(0.01), "{}", net(&one));
        // se non si può includere, lo sconto resta dov'era
        assert!(s.include_documents(&mut two, &[n.id]).is_err() && two.discount == "10");
        // e la nota di credito su due fatture
        let inv: Vec<i64> = [a.id, b.id].iter().map(|id| s.issue_document(s.transform(&[*id], DocKind::Invoice).unwrap().id).unwrap().id).collect();
        assert_eq!(net(&s.transform(&inv, DocKind::CreditNote).unwrap()), net(&a) + net(&b));
        // lo storno vale quanto la fattura, anche se la nota aveva uno sconto; con righe proprie
        // e uno sconto scritto a mano, lo sconto è di tutta la nota
        let mut nc = Document { date: day(5, 3), discount: "50".into(), ..Document::new(DocKind::CreditNote) };
        s.credit_invoice(&mut nc, inv[0], None).unwrap();
        assert_eq!((nc.discount.as_str(), net(&nc)), ("10", net(&a)));
        let mut nc = Document { date: day(5, 3), discount: "50".into(), lines: vec![row("Abbuono", dec!(1), dec!(10), &v)], ..Document::new(DocKind::CreditNote) };
        s.credit_invoice(&mut nc, inv[0], None).unwrap();
        assert_eq!((nc.discount.as_str(), net(&nc)), ("50", (net(&a) + dec!(10)) / dec!(2)));
    }

    /// "Trasporto 5%" del secondo documento: insieme alle righe del primo resta quello che era.
    #[test]
    fn righe_a_percentuale() {
        let (s, c, v) = setup();
        let mk = |price: Decimal, discount: &str| {
            let pct = DocLine { calc_percent: Some(dec!(5)), ..row("Trasporto 5%", dec!(1), dec!(0), &v) };
            doc(&s, DocKind::Quote, &c, day(6, 1), vec![row("Merce", dec!(1), price, &v), pct], |d| d.discount = discount.into())
        };
        for (x, y) in [("", ""), ("10", "10"), ("10", "")] {
            let (a, b) = (mk(dec!(1000), x), mk(dec!(100), y));
            let inv = s.transform(&[a.id, b.id], DocKind::Invoice).unwrap();
            assert_eq!(net(&inv), net(&a) + net(&b), "sconti {:?}", (x, y));
        }
    }

    /// Preventivo con lo sconto in testata e acconto del 30%: l'acconto si detrae per intero
    /// (lo sconto lo riduceva, e il cliente pagava di più).
    #[test]
    fn acconto_con_sconto_di_testata() {
        let (s, c, v) = setup();
        let quote = doc(&s, DocKind::Quote, &c, day(7, 1), vec![row("Cucina", dec!(1), dec!(1000), &v)], |d| d.discount = "10".into());
        let dp = s.down_payment_from(quote.id, dec!(30), true).unwrap();
        let dp = s.issue_document(dp.id).unwrap();
        assert_eq!(net(&dp), dec!(270));
        let inv = s.transform(&[quote.id], DocKind::Invoice).unwrap();
        assert_eq!(net(&inv), dec!(630));
        assert_eq!(s.deducted_amount(dp.id, 0).unwrap(), dec!(270));
        s.delete_document(inv.id).unwrap();
        // lo stesso partendo dall'acconto, o includendo il preventivo
        let inv = s.transform(&[dp.id], DocKind::Invoice).unwrap();
        assert_eq!(net(&inv), dec!(630));
        s.delete_document(inv.id).unwrap();
        let mut d = Document { date: day(7, 9), party_id: Some(c.id), party: c.clone(), ..Document::new(DocKind::Invoice) };
        s.include_documents(&mut d, &[quote.id]).unwrap();
        assert_eq!((net(&d), d.discount.as_str()), (dec!(630), ""));
    }

    /// Consegne di mesi diversi: una fattura differita per mese.
    #[test]
    fn differita_un_mese_per_fattura() {
        let (s, c, v) = setup();
        let mk = |m: u32, d: u32| {
            let x = doc(&s, DocKind::DeliveryNote, &c, day(m, d), vec![row("Merce", dec!(1), dec!(10), &v)], |_| {});
            s.issue_document(x.id).unwrap().id
        };
        let ids = [mk(9, 3), mk(9, 20), mk(10, 5)];
        let run = s.deferred_invoices(&ids, day(10, 31), true).unwrap();
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(run.created.iter().map(|d| (net(d), d.date, d.fe_type.as_str())).collect::<Vec<_>>(), [(dec!(20), day(10, 31), "TD24"), (dec!(10), day(10, 31), "TD24")]);
    }

    /// La dichiarazione d'intento segue la data della fattura, non quella dell'ordine.
    #[test]
    fn dichiarazione_d_intento_valida() {
        let (s, mut c, v) = setup();
        let one = |protocol: &str, year: i32| IntentDeclaration { protocol: protocol.into(), year, ..Default::default() };
        c.intents = vec![one("P-2025", 2025), one("P-2026", 2026)];
        let c = s.save_party(&c).unwrap();
        let o = doc(&s, DocKind::CustomerOrder, &c, day(1, 10), vec![row("Merce", dec!(1), dec!(10), &v)], |_| {});
        assert_eq!(s.transform_on(&[o.id], DocKind::Invoice, day(2, 1)).unwrap().intent_protocol, "P-2026");
        assert_eq!(c.intent_on(NaiveDate::from_ymd_opt(2027, 1, 2).unwrap(), "P-2026"), "");
        assert_eq!(c.intent_on(NaiveDate::from_ymd_opt(2025, 6, 2).unwrap(), "P-2026"), "P-2025");
    }
}
