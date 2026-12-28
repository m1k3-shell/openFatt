//! Editor del documento: testata, righe, fiscalità, trasporto, riferimenti, totali.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, RichText};
use openfatt_core::calc;
use openfatt_core::calendar::month_year;
use openfatt_core::codes;
use openfatt_core::model::*;
use openfatt_core::money::fmt_it_trim;
use rust_decimal::Decimal;

use super::theme::{self, icon, Tone};
use super::widgets::{self, eur, GRAY, ORANGE, RED};
use super::{Ctx, DocGroup, Nav, Screen};
use crate::services;

pub struct Editor {
    pub doc: Document,
    pub dirty: bool,
    lock: Option<String>,
    vats: Vec<VatCode>,
    payments: Vec<PaymentMethod>,
    quick_code: String,
    /// Casella da raggiungere al prossimo fotogramma: riga e colonna.
    focus: Option<(usize, Cell)>,
    /// Come se si fosse appena scritto nella casella (collaudi).
    #[cfg(any(test, feature = "strumenti-prova"))]
    typing: bool,
    /// Articoli di cui si sono già mostrate le note fissate in questo documento.
    pins_shown: std::collections::HashSet<i64>,
    pub manual_number: String,
    fe_status: Option<String>,
    fulfillment: (bool, bool),
    pub tools: super::linetools::Tools,
    intent_cache: Option<(u64, String, Option<openfatt_store::IntentUsage>)>,
    /// Scadenze già in una distinta: il documento resta bloccato ma si può emettere
    in_batch: bool,
    tab: DocTab,
    cols: LineCols,
    /// Ordini fornitore: generazione dell'archivio, pezzi arrivati da documenti collegati, avanzamento
    arrivals: (u64, std::collections::HashMap<i64, Decimal>, Option<openfatt_store::OrderProgress>),
    /// Finestre di incasso e dello storico dei pagamenti aperte dal documento.
    pay: Option<super::payments::PayForm>,
    pay_history: Option<super::payments::History>,
    pay_comp: Option<super::payments::CompForm>,
    /// L'utente può registrare incassi e pagamenti (permesso Contabilità).
    pub can_pay: bool,
    /// Regime fiscale dell'azienda (forfettario, IVA per cassa...).
    regime: openfatt_store::Regime,
    /// Massimale Enasarco del preponente: (soggetto, anno, generazione) e situazione.
    enasarco: Option<((Option<i64>, i32, u64), openfatt_store::EnasarcoUsage)>,
    /// Cliente bloccato o oltre il fido: avviso da confermare prima di emettere.
    credit_ask: Option<String>,
    credit_ok: bool,
    /// Cliente di cui si sono già guardate le posizioni aperte, finestra che le mostra e
    /// risposta «Ho visto».
    pos_party: Option<i64>,
    pos_open: bool,
    pos_seen: bool,
}

/// Ultimo invio per email in poche parole, colore e storia degli invii. Se l'ultimo tentativo
/// non è riuscito ma uno prima sì, conta quello riuscito.
fn mail_summary(mails: &[openfatt_store::MailLogEntry]) -> Option<(String, Tone, String)> {
    use openfatt_store::MailStatus;
    let m = mails.iter().find(|m| m.status != MailStatus::Failed).or(mails.first())?;
    let day = m.ts.format("%d/%m/%Y");
    let (text, tone) = match m.status {
        MailStatus::Sent => (format!("Email inviata il {}", day), Tone::Positive),
        MailStatus::Prepared => (format!("Email preparata il {}", day), Tone::Neutral),
        MailStatus::Failed => ("Email non inviata".to_string(), Tone::Negative),
    };
    let line = |m: &openfatt_store::MailLogEntry| {
        let why = if m.status == MailStatus::Failed && !m.detail.trim().is_empty() { format!(" ({})", widgets::truncate(m.detail.trim(), 80)) } else { String::new() };
        format!("{}  {} a {}{}", m.ts.format("%d/%m/%Y %H:%M"), m.status.label(), m.recipients, why)
    };
    let mut lines: Vec<String> = mails.iter().take(6).map(line).collect();
    if mails.len() > 6 {
        lines.push(format!("e altri {} prima", mails.len() - 6));
    }
    Some((text, tone, lines.join("\n")))
}

/// Caselle di una riga raggiunte da sole mentre si scrive.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cell {
    Code,
    Qty,
}

/// Comandi di una riga (menu, frecce, cestino). Un gruppo si sposta, si copia e si toglie con
/// i suoi componenti.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LineOp {
    Up,
    Down,
    Top,
    Bottom,
    Duplicate,
    /// Stessa merce con sconto del 100%.
    Gift,
    Subtotal,
    Remove,
}

/// Casella "Cod. barre + Invio" sotto le righe.
/// Riquadro senza sfondo con un margine sopra e sotto.
fn edge(top: i8, bottom: i8) -> egui::Frame {
    egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 0, top, bottom })
}

/// Altezza della barra dei comandi sotto le righe, misurata all'ultimo disegno.
fn line_bar_id() -> egui::Id {
    egui::Id::new("doc_line_bar")
}

fn quick_code_id() -> egui::Id {
    egui::Id::new("doc_quick_code")
}

/// Colonne facoltative delle righe, ricordate nell'archivio.
#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct LineCols {
    hide_cost: bool,
    hide_net: bool,
    hide_margin: bool,
}

/// Schede della finestra del documento.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DocTab {
    Lines,
    Payment,
    Transport,
    Notes,
    Addresses,
    FeProps,
    Options,
}

impl Editor {
    /// Nei test: apre la scheda numero `i` (righe, pagamento, trasporto, note, indirizzi,
    /// proprietà della fattura elettronica, opzioni).
    #[cfg(test)]
    pub fn set_tab_index(&mut self, i: usize) {
        self.tab = [DocTab::Lines, DocTab::Payment, DocTab::Transport, DocTab::Notes, DocTab::Addresses, DocTab::FeProps, DocTab::Options][i % 7];
    }
}

fn group_of(k: DocKind) -> DocGroup {
    match k {
        DocKind::Quote => DocGroup::Quotes,
        DocKind::CustomerOrder => DocGroup::Orders,
        DocKind::DeliveryNote => DocGroup::DeliveryNotes,
        DocKind::Proforma => DocGroup::Proforma,
        DocKind::SelfInvoice => DocGroup::SelfInvoices,
        DocKind::SupplierQuote => DocGroup::SupplierQuotes,
        DocKind::SupplierOrder => DocGroup::SupplierOrders,
        DocKind::GoodsReceipt => DocGroup::GoodsReceipts,
        DocKind::PurchaseInvoice | DocKind::PurchaseCreditNote => DocGroup::PurchaseInvoices,
        DocKind::Production => DocGroup::Production,
        _ => DocGroup::Invoices,
    }
}

impl Editor {
    pub fn new(store: &openfatt_store::Store, mut doc: Document) -> Self {
        let regime = store.regime();
        let vats = store.vat_codes().unwrap_or_default();
        if doc.id == 0 {
            openfatt_store::apply_regime(regime, &mut doc, &vats);
        }
        let lock = if doc.id != 0 { store.document_lock_reason(doc.id).ok().flatten() } else { None };
        let fe_status = if doc.id != 0 { store.einvoice_for_document(doc.id).ok().flatten().map(|e| e.status.label().to_string()) } else { None };
        let fulfillment = if doc.id != 0 { store.fulfillment_state(&doc).unwrap_or((false, false)) } else { (false, false) };
        let in_batch = doc.id != 0 && store.document_in_batch(doc.id).unwrap_or(false);
        Editor {
            manual_number: doc.number.map(|n| n.to_string()).unwrap_or_default(),
            doc,
            dirty: false,
            lock,
            vats,
            payments: store.payment_methods().unwrap_or_default(),
            quick_code: String::new(),
            focus: None,
            #[cfg(any(test, feature = "strumenti-prova"))]
            typing: false,
            pins_shown: Default::default(),
            fe_status,
            fulfillment,
            tools: Default::default(),
            intent_cache: None,
            in_batch,
            tab: DocTab::Lines,
            cols: store.get_setting("doc_line_columns").unwrap_or_default(),
            arrivals: Default::default(),
            pay: None,
            pay_history: None,
            pay_comp: None,
            can_pay: true,
            regime,
            enasarco: None,
            credit_ask: None,
            credit_ok: false,
            pos_party: None,
            pos_open: false,
            pos_seen: false,
        }
    }

    /// Apre il documento in sola lettura (altra postazione o permessi).
    pub fn set_readonly(&mut self, reason: &str) {
        self.lock = Some(reason.to_string());
    }

    pub fn back_screen(&self) -> Screen {
        if self.doc.kind == DocKind::RetailSale {
            return Screen::Counter;
        }
        if self.doc.kind == DocKind::StockTransfer {
            return Screen::Stock;
        }
        if self.doc.kind == DocKind::Production {
            return Screen::Documents(DocGroup::Production);
        }
        Screen::Documents(group_of(self.doc.kind))
    }

    fn default_vat(&self) -> VatRef {
        self.usual_vat(None)
    }

    /// Aliquota che una riga prende da sola: quella abituale del soggetto, altrimenti quella
    /// dell'articolo, altrimenti la ordinaria. Un forfettario vende senza IVA, salvo quello che
    /// ha già una sua natura (cliente estero, esportazioni).
    fn usual_vat(&self, product: Option<&Product>) -> VatRef {
        let by_id = |id: Option<i64>| id.and_then(|id| self.vats.iter().find(|v| v.id == id)).map(VatRef::from_code);
        let v = by_id(self.doc.party.default_vat_id)
            .or_else(|| by_id(product.and_then(|p| p.vat_id)))
            .or_else(|| self.vats.iter().find(|v| v.code == "22").map(VatRef::from_code))
            .unwrap_or(VatRef { vat_id: None, rate: Decimal::from(22), natura: None, legal_ref: String::new(), split: false });
        if self.regime == openfatt_store::Regime::Flat && self.doc.kind.is_sale() && self.doc.kind != DocKind::SelfInvoice {
            return openfatt_store::vat_in_flat_regime(v, &self.vats);
        }
        self.pa_vat(v)
    }

    /// Fatture alla Pubblica Amministrazione con scissione: si usa l'aliquota "sp" corrispondente.
    fn pa_vat(&self, v: VatRef) -> VatRef {
        if self.doc.party.is_pa && self.doc.kind.is_fiscal() && self.doc.vat_liability == "S" { openfatt_store::split_vat(v, &self.vats) } else { v }
    }

    /// Prezzo (con eventuale conversione a IVA inclusa), sconti e provenienza per l'articolo.
    fn priced(&self, store: &openfatt_store::Store, p: &Product, qty: Decimal, vat_rate: Decimal) -> (Decimal, String, String) {
        // il listino scelto nel documento vale al posto di quello del cliente
        let with_list = self.doc.price_list_id.filter(|_| self.doc.kind.is_sale()).map(|l| Party { price_list_id: if l == 0 { None } else { Some(l) }, ..self.doc.party.clone() });
        let party = with_list.as_ref().or(if self.doc.party_id.is_some() { Some(&self.doc.party) } else { None });
        let q = store.quote(party, p, qty, self.doc.date, self.doc.kind.is_purchase()).unwrap_or_default();
        let mut price = q.price;
        if self.doc.prices_include_vat {
            price = openfatt_core::money::round_dp(price * (Decimal::ONE + vat_rate / Decimal::ONE_HUNDRED), 4);
        }
        (openfatt_core::money::round_dp(price, 6), q.discounts, q.source)
    }

    /// Ricalcola prezzi e sconti delle righe di articolo secondo listini e condizioni.
    /// I prezzi concordati (scritti a mano, ripresi da un preventivo o dall'ultima vendita)
    /// restano come sono, salvo chiederlo con `agreed_too`; componenti dei gruppi, etichette
    /// e omaggi non si toccano mai. Restituisce le righe aggiornate e quelle concordate.
    fn reprice_all(&mut self, store: &openfatt_store::Store, agreed_too: bool) -> (usize, usize) {
        let (mut n, mut kept) = (0, 0);
        for i in 0..self.doc.lines.len() {
            if self.doc.lines[i].never_from_lists() {
                continue;
            }
            let Some(p) = self.product_of_line(store, i) else { continue };
            let l = &self.doc.lines[i];
            if l.keeps_price() && !agreed_too {
                kept += 1;
                continue;
            }
            let (price, disc, note) = self.priced(store, &p, l.qty, l.vat.rate);
            let code = self.supplier_code_of(&p);
            let l = &mut self.doc.lines[i];
            l.unit_price = price;
            l.discounts = disc;
            l.price_note = note;
            if !code.is_empty() {
                l.supplier_code = code;
            }
            n += 1;
        }
        (n, kept)
    }

    /// Articolo della riga `i`. Un gruppo (kit) con prezzo proprio che non si tiene a magazzino
    /// non è collegato all'articolo: si riconosce dai componenti che lo seguono.
    fn product_of_line(&self, store: &openfatt_store::Store, i: usize) -> Option<Product> {
        let l = self.doc.lines.get(i)?;
        match l.product_id {
            Some(id) => store.product(id).ok().flatten(),
            None if self.has_components(i) => store.product_by_code(&l.code).ok().flatten(),
            None => None,
        }
    }

    /// La riga `i` è un gruppo seguito dai suoi componenti?
    fn has_components(&self, i: usize) -> bool {
        let l = &self.doc.lines[i];
        !l.code.is_empty() && self.doc.lines.get(i + 1).is_some_and(|n| n.price_note == openfatt_core::pricing::component_note(&l.code))
    }

    /// Righe che si muovono insieme alla riga `i`: un gruppo con i suoi componenti, altrimenti
    /// la riga da sola.
    fn block(&self, i: usize) -> std::ops::Range<usize> {
        i..i + 1 + if self.has_components(i) { self.group_parts(i) } else { 0 }
    }

    /// Per un componente: riga del suo gruppo e ultima riga dei componenti.
    fn group_of_part(&self, i: usize) -> Option<(usize, usize)> {
        let note = self.doc.lines.get(i).map(|l| l.price_note.as_str()).filter(|n| openfatt_core::pricing::is_component(n))?;
        let head = self.doc.lines[..i].iter().rposition(|l| l.price_note != note).filter(|h| self.has_components(*h))?;
        Some((head, self.block(head).end - 1))
    }

    /// La riga si può spostare su o giù? Un componente resta dentro il suo gruppo.
    fn can_move(&self, i: usize, op: LineOp) -> bool {
        match (self.group_of_part(i), op) {
            (Some((head, _)), LineOp::Up) => i > head + 1,
            (Some((_, last)), LineOp::Down) => i < last,
            (Some(_), _) => false,
            (None, LineOp::Up | LineOp::Top) => i > 0,
            (None, _) => self.block(i).end < self.doc.lines.len(),
        }
    }

    fn line_op(&mut self, i: usize, op: LineOp) {
        if i >= self.doc.lines.len() || (matches!(op, LineOp::Up | LineOp::Down | LineOp::Top | LineOp::Bottom) && !self.can_move(i, op)) {
            return;
        }
        let part = self.group_of_part(i);
        let b = self.block(i);
        // quello che si aggiunge "sotto" non finisce in mezzo a un gruppo
        let below = part.map(|g| g.1 + 1).unwrap_or(b.end);
        let copies = |e: &Self| e.doc.lines[b.clone()].iter().map(openfatt_store::copy_line).collect::<Vec<_>>();
        match op {
            LineOp::Remove => drop(self.doc.lines.drain(b)),
            LineOp::Duplicate => {
                let c = copies(self);
                self.doc.lines.splice(b.end..b.end, c);
            }
            LineOp::Gift => {
                let mut c = copies(self);
                c.iter_mut().for_each(|l| l.eco_fee = Decimal::ZERO);
                c[0].discounts = "100".into();
                c[0].price_note = openfatt_core::pricing::FREE_GOODS.into();
                c[0].description = format!("{} - sconto merce", c[0].description.trim());
                self.doc.lines.splice(below..below, c);
            }
            LineOp::Subtotal => self.doc.lines.insert(below, DocLine { kind: LineKind::Subtotal, ..Default::default() }),
            LineOp::Up if part.is_some() => self.doc.lines.swap(i - 1, i),
            LineOp::Down if part.is_some() => self.doc.lines.swap(i, i + 1),
            LineOp::Up => {
                let before = self.group_of_part(i - 1).map(|g| g.0).unwrap_or(i - 1);
                self.doc.lines[before..b.end].rotate_left(i - before);
            }
            LineOp::Down => {
                let after = self.block(b.end).end;
                self.doc.lines[i..after].rotate_left(b.len());
            }
            LineOp::Top => self.doc.lines[..b.end].rotate_left(i),
            LineOp::Bottom => self.doc.lines[i..].rotate_left(b.len()),
        }
        self.dirty = true;
    }

    /// Dopo un cambio di quantità della riga `i`: gli scaglioni del listino valgono per i
    /// prezzi che vengono dal listino, non per quelli concordati, e un gruppo porta con sé i
    /// suoi componenti (tranne quelli con una quantità cambiata a mano).
    fn qty_changed(&mut self, store: &openfatt_store::Store, i: usize, before: Decimal) {
        let Some(l) = self.doc.lines.get(i) else { return };
        let (qty, rate) = (l.qty, l.vat.rate);
        let automatic = !l.price_note.is_empty() && !l.keeps_price();
        let group = self.has_components(i);
        if !automatic && !group {
            return;
        }
        let Some(p) = self.product_of_line(store, i) else { return };
        if automatic {
            let (price, disc, note) = self.priced(store, &p, qty, rate);
            let l = &mut self.doc.lines[i];
            l.unit_price = price;
            l.discounts = disc;
            l.price_note = note;
        }
        if group {
            let note = openfatt_core::pricing::component_note(&p.code);
            for l in self.doc.lines.iter_mut().skip(i + 1).take_while(|l| l.price_note == note) {
                if let Some(c) = p.components.iter().find(|c| Some(c.product_id) == l.product_id && l.qty == c.qty * before) {
                    l.qty = c.qty * qty;
                }
            }
        }
    }

    /// Passa da prezzi netti a prezzi IVA inclusa (o viceversa) convertendo le righe.
    fn set_price_mode(&mut self, include_vat: bool) {
        if self.doc.prices_include_vat == include_vat {
            return;
        }
        self.doc.prices_include_vat = include_vat;
        for l in self.doc.lines.iter_mut().filter(|l| l.kind == LineKind::Item && l.calc_percent.is_none()) {
            let k = Decimal::ONE + l.vat.rate / Decimal::ONE_HUNDRED;
            l.unit_price = openfatt_core::money::round_dp(if include_vat { l.unit_price * k } else { l.unit_price / k }, 6);
        }
        self.dirty = true;
    }

    /// Ricavo e costo delle righe con prezzo di acquisto, e quante righe ne sono prive.
    fn margin_totals(&self, t: &calc::Totals) -> (Decimal, Decimal, usize) {
        let (mut rev, mut cost, mut missing) = (Decimal::ZERO, Decimal::ZERO, 0);
        for lc in &t.lines {
            let Some(l) = lc.index.and_then(|i| self.doc.lines.get(i)).filter(|l| l.kind == LineKind::Item && l.calc_percent.is_none()) else { continue };
            if l.unit_cost.is_zero() {
                if !lc.total.is_zero() {
                    missing += 1;
                }
                continue;
            }
            rev += lc.total;
            cost += l.unit_cost * l.qty;
        }
        (rev, cost, missing)
    }

    /// Codice dell'articolo presso il fornitore del documento, se è un acquisto.
    fn supplier_code_of(&self, p: &Product) -> String {
        if self.doc.kind.is_purchase() {
            return self.doc.party_id.and_then(|id| p.supplier_terms(id)).map(|(c, _)| c).unwrap_or_default();
        }
        String::new()
    }

    /// Note fissate dell'articolo, la prima volta che entra nel documento.
    fn pin_product(&mut self, msgs: &mut super::Msgs, p: &Product) {
        if self.pins_shown.insert(p.id) {
            msgs.pin("product", p.id, format!("{} {}", p.code, p.description).trim().to_string());
        }
    }

    /// Fattura con una riga nuova in cui si sta scrivendo "la": articoli proposti (collaudi).
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn demo_typing(store: &openfatt_store::Store) -> Self {
        let mut e = Editor::new(store, Document::new(DocKind::Invoice));
        e.add_manual_line();
        e.doc.lines[0].code = "la".into();
        e.dirty = true;
        e.typing = true;
        e
    }

    /// Riga vuota da compilare a mano, con il cursore già sul codice.
    fn add_manual_line(&mut self) {
        let vat = self.default_vat();
        self.focus = Some((self.doc.lines.len(), Cell::Code));
        self.doc.lines.push(DocLine { vat, discounts: self.doc.party.default_discount.clone(), pension_fund: self.doc.pension_fund.is_some(), withholding: !self.doc.withholdings.is_empty(), ..Default::default() });
    }

    /// Righe per un codice letto o scritto: variante, peso, prezzo, lotto e seriale
    /// dell'etichetta compresi.
    fn lines_for_hit(&self, store: &openfatt_store::Store, hit: &openfatt_store::ScanHit) -> Vec<DocLine> {
        let mut lines = self.lines_for_product(store, &hit.product);
        let incl = self.doc.prices_include_vat;
        if let Some(l) = lines.first_mut() {
            l.variant = hit.variant.clone();
            l.qty = hit.qty(l.qty);
            if let Some(price) = hit.label_unit_price() {
                // prezzo dell'etichetta, IVA compresa: nei documenti a prezzi netti si scorpora
                let rate = l.vat.rate / Decimal::from(100);
                l.unit_price = if incl || rate.is_zero() { price } else { (price / (Decimal::ONE + rate)).round_dp(6) };
                l.price_note = openfatt_core::scan::LABEL_PRICE_NOTE.into();
            }
            hit.apply_tracking(l);
        }
        lines
    }

    /// Quante righe dopo la `i` sono i componenti del suo gruppo (0 se non è un gruppo).
    fn group_parts(&self, i: usize) -> usize {
        let lines = &self.doc.lines;
        match lines.get(i + 1).map(|l| &l.price_note) {
            Some(note) if openfatt_core::pricing::is_component(note) && lines[i].price_note != *note => lines[i + 1..].iter().take_while(|l| l.price_note == *note).count(),
            _ => 0,
        }
    }

    /// La riga `i` diventa quella dell'articolo: resta la quantità già scritta, se ne vanno i
    /// componenti dell'eventuale gruppo di prima.
    fn set_line_product(&mut self, cx: &mut Ctx, i: usize, hit: &openfatt_store::ScanHit) {
        self.pin_product(cx.msgs, &hit.product);
        let mut lines = self.lines_for_hit(cx.store, hit);
        let (id, qty) = (self.doc.lines[i].id, self.doc.lines[i].qty);
        let parts = self.group_parts(i);
        let header_only = lines.first().is_some_and(|l| l.kind == LineKind::Text);
        if let Some(l) = lines.first_mut() {
            l.id = id;
            if !hit.distinct_line() {
                l.qty = qty;
            }
        }
        if header_only {
            lines.iter_mut().skip(1).for_each(|l| l.qty *= qty);
        }
        self.doc.lines.splice(i..=i + parts, lines);
        if !header_only && !hit.distinct_line() {
            self.qty_changed(cx.store, i, Decimal::ONE);
        }
        self.dirty = true;
    }

    /// Codice scritto nella riga `i`: se è di un articolo la riga si compila. Non si toccano le
    /// righe con una descrizione scritta a mano (il codice è libero) né quelle riprese da un
    /// altro documento.
    fn code_typed(&mut self, cx: &mut Ctx, i: usize, enter: bool) {
        let Some(l) = self.doc.lines.get(i) else { return };
        let by_hand = l.product_id.is_none() && !l.description.trim().is_empty() && self.group_parts(i) == 0;
        let code = l.code.trim().to_string();
        if code.is_empty() || by_hand || l.source_line_id.is_some() {
            return;
        }
        let Ok(Some(hit)) = cx.store.find_scanned(&code) else { return };
        if l.product_id == Some(hit.product.id) && l.variant == hit.variant && !hit.distinct_line() {
            self.doc.lines[i].code = hit.product.code.clone();
        } else {
            self.set_line_product(cx, i, &hit);
        }
        if enter {
            // dopo una lettura con la pistola la prossima va nella casella dei codici (una
            // seconda lettura nella quantità sarebbe un disastro); dopo un codice scritto a
            // mano si passa alla quantità
            let read = !code.eq_ignore_ascii_case(&hit.product.code) || (code.len() >= 8 && code.chars().all(|c| c.is_ascii_digit()));
            if read {
                self.focus = Some((usize::MAX, Cell::Code));
            } else {
                self.focus = Some((i, Cell::Qty));
            }
        }
    }

    fn line_from_product(&self, store: &openfatt_store::Store, p: &Product) -> DocLine {
        let vat = self.usual_vat(Some(p));
        let (price, discounts, price_note) = self.priced(store, p, Decimal::ONE, vat.rate);
        DocLine {
            product_id: Some(p.id),
            code: p.code.clone(),
            supplier_code: self.supplier_code_of(p),
            description: p.description.clone(),
            qty: Decimal::ONE,
            unit: p.unit.clone(),
            unit_price: price,
            discounts,
            price_note,
            vat,
            withholding: !self.doc.withholdings.is_empty() && p.is_service,
            pension_fund: self.doc.pension_fund.is_some(),
            unit_cost: p.cost,
            ..Default::default()
        }
    }

    /// Righe per un articolo: un gruppo (kit) si espande nei componenti; il contributo
    /// ambientale dell'articolo passa sulla riga.
    pub fn lines_for_product(&self, store: &openfatt_store::Store, p: &Product) -> Vec<DocLine> {
        let mut first = self.line_from_product(store, p);
        first.eco_fee = p.eco_fee;
        first.eco_label = p.eco_label.clone();
        if p.kind != ProductKind::Kit || p.components.is_empty() || self.doc.kind.is_internal() {
            return vec![first];
        }
        let comps: Vec<(Product, Decimal)> = p.components.iter().filter_map(|c| store.product(c.product_id).ok().flatten().map(|x| (x, c.qty))).collect();
        let mut out = Vec::new();
        if p.price.is_zero() {
            // gruppo senza prezzo proprio: intestazione e componenti ai loro prezzi
            out.push(DocLine { kind: LineKind::Text, description: p.description.clone(), ..Default::default() });
            for (cp, q) in comps {
                let mut l = self.line_from_product(store, &cp);
                l.qty = q;
                l.eco_fee = cp.eco_fee;
                l.eco_label = cp.eco_label.clone();
                l.description = format!("  {}", l.description);
                out.push(l);
            }
        } else {
            // gruppo con prezzo: riga del gruppo e componenti a prezzo zero (scaricano il magazzino)
            first.product_id = if p.manage_stock { Some(p.id) } else { None };
            out.push(first.clone());
            for (cp, q) in comps {
                let mut l = self.line_from_product(store, &cp);
                l.qty = q;
                l.unit_price = Decimal::ZERO;
                l.discounts.clear();
                l.price_note = openfatt_core::pricing::component_note(&p.code);
                l.description = format!("  - {}", l.description);
                l.vat = first.vat.clone();
                out.push(l);
            }
        }
        out
    }

    /// Prepara il documento nuovo per un soggetto, come se lo si scegliesse nella testata.
    pub fn start_for(&mut self, store: &openfatt_store::Store, msgs: &mut super::Msgs, p: Party) {
        self.set_party(store, msgs, p);
        // finché non si scrive niente non c'è lavoro da salvare
        self.dirty = false;
    }

    /// Ritenute abituali di un cliente (professionista, agente di commercio) alla data del
    /// documento; a un forfettario resta solo il contributo Enasarco.
    fn usual_withholdings(&self, store: &openfatt_store::Store, msgs: &mut super::Msgs, p: &Party) -> Vec<Withholding> {
        if p.withholding_profile.is_empty() || !self.doc.kind.is_sale() || !self.doc.kind.is_fiscal() {
            return Vec::new();
        }
        let mut w = msgs.check(store.withholdings_for(&p.withholding_profile, Some(p.id), self.doc.date, (self.doc.id != 0).then_some(self.doc.id)), "").unwrap_or_default();
        w.retain(|w| self.regime != openfatt_store::Regime::Flat || !matches!(w.kind.as_str(), "RT01" | "RT02"));
        w
    }

    /// Righe con l'aliquota presa da sola (dal soggetto o dall'articolo) e non scelta a mano.
    /// I componenti di un gruppo seguono la sua riga.
    fn lines_with_usual_vat(&self, store: &openfatt_store::Store) -> Vec<bool> {
        let mut head = false;
        (0..self.doc.lines.len())
            .map(|i| {
                let l = &self.doc.lines[i];
                if l.kind != LineKind::Item || l.source_doc_id.is_some() {
                    return false;
                }
                if !openfatt_core::pricing::is_component(&l.price_note) {
                    head = l.vat == self.usual_vat(self.product_of_line(store, i).as_ref());
                }
                head
            })
            .collect()
    }

    fn set_party(&mut self, store: &openfatt_store::Store, msgs: &mut super::Msgs, p: Party) {
        let changed_party = self.doc.party_id != Some(p.id);
        if changed_party {
            msgs.pin("party", p.id, p.display_name());
        }
        let draft = self.doc.status == DocStatus::Draft;
        // cambiando soggetto a documento iniziato, quello che veniva dalla scheda di prima segue
        // la scheda nuova; quello scelto a mano resta
        let before = self.doc.party.clone();
        let moved = changed_party && draft && before.id != 0;
        let mut follow: Vec<String> = Vec::new();
        let usual_vat = if changed_party && draft { self.lines_with_usual_vat(store) } else { Vec::new() };
        self.doc.party_id = Some(p.id);
        if self.doc.payment_id.is_none() || (moved && self.doc.payment_id == before.default_payment_id) {
            if self.doc.payment_id.is_some() && self.doc.payment_id != p.default_payment_id {
                follow.push("pagamento".into());
            }
            self.doc.payment_id = p.default_payment_id;
        }
        if !p.is_pa && self.doc.vat_liability == "S" {
            self.doc.vat_liability = "I".into();
        }
        if changed_party && draft {
            let same = |a: &[Withholding], b: &[Withholding]| {
                let bare = |w: &Withholding| Withholding { max_base: None, ..w.clone() };
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| bare(x) == bare(y))
            };
            let had = self.doc.withholdings.clone();
            if moved && !had.is_empty() && same(&had, &self.usual_withholdings(store, msgs, &before)) {
                self.doc.withholdings.clear();
                self.doc.lines.iter_mut().for_each(|l| l.withholding = false);
            }
            if self.doc.withholdings.is_empty() {
                let w = self.usual_withholdings(store, msgs, &p);
                if !w.is_empty() {
                    self.doc.withholdings = w;
                    for l in self.doc.lines.iter_mut().filter(|l| l.kind == LineKind::Item) {
                        l.withholding = true;
                    }
                }
            }
            if !had.is_empty() && !same(&had, &self.doc.withholdings) {
                follow.push("ritenute".into());
            }
        }
        if self.doc.kind.is_sale() && (self.doc.agent_id.is_none() || (moved && self.doc.agent_id == before.agent_id)) {
            if self.doc.agent_id.is_some() && self.doc.agent_id != p.agent_id {
                follow.push("agente".into());
            }
            self.doc.agent_id = p.agent_id;
        }
        // dichiarazione d'intento valida alla data del documento; mai quella di un altro cliente
        if self.doc.kind.is_fiscal() {
            if changed_party && !self.doc.intent_protocol.is_empty() && !p.intents.iter().any(|i| i.protocol == self.doc.intent_protocol) {
                self.doc.intent_protocol.clear();
                follow.push("dichiarazione d'intento".into());
            }
            if self.doc.intent_protocol.is_empty() {
                self.doc.intent_protocol = p.intent_on(self.doc.date, "");
            }
        }
        // destinazione abituale (sede con "destinazione proposta")
        if changed_party && self.doc.kind.has_transport() && draft {
            self.doc.destination = p.sites.iter().find(|s| s.default_destination).map(|s| s.destination_text()).unwrap_or_default();
        }
        // sconto abituale sulle righe scritte a mano
        if moved && !before.default_discount.is_empty() && before.default_discount != p.default_discount {
            let mut n = 0;
            for l in self.doc.lines.iter_mut().filter(|l| l.kind == LineKind::Item && l.product_id.is_none() && l.source_doc_id.is_none() && l.calc_percent.is_none() && l.price_note.is_empty() && l.discounts == before.default_discount) {
                l.discounts = p.default_discount.clone();
                n += 1;
            }
            if n > 0 {
                follow.push(format!("sconto di {}", widgets::count(n, "riga", "righe")));
            }
        }
        self.doc.party = p;
        openfatt_store::propose_split(self.regime, &mut self.doc, &self.vats);
        // aliquote: quelle prese da sole seguono il nuovo soggetto (esente, estero, intento...)
        let mut n = 0;
        let mut head = None;
        for i in (0..usual_vat.len()).filter(|i| usual_vat[*i]) {
            let v = match head.clone().filter(|_| openfatt_core::pricing::is_component(&self.doc.lines[i].price_note)) {
                Some(v) => v,
                None => self.usual_vat(self.product_of_line(store, i).as_ref()),
            };
            head = Some(v.clone());
            let l = &mut self.doc.lines[i];
            n += usize::from((l.vat.rate, &l.vat.natura) != (v.rate, &v.natura));
            l.vat = v;
        }
        if n > 0 && moved {
            follow.push(format!("aliquota IVA di {}", widgets::count(n, "riga", "righe")));
        }
        openfatt_store::apply_regime(self.regime, &mut self.doc, &self.vats);
        self.dirty = true;
        if changed_party {
            self.doc.price_list_id = None;
        }
        if !follow.is_empty() {
            msgs.ok(format!("Aggiornati secondo la scheda di {}: {}", self.doc.party.display_name(), follow.join(", ")));
        }
        // in bozza i prezzi seguono listino e condizioni del nuovo soggetto
        if changed_party && draft && self.doc.lines.iter().any(|l| l.product_id.is_some()) {
            let (n, kept) = self.reprice_all(store, false);
            if let Some(m) = repriced_message(n, kept, &format!("secondo listino e condizioni di {}", self.doc.party.display_name())) {
                msgs.ok(m);
            }
        }
    }

    /// Data cambiata: la dichiarazione d'intento deve coprire il giorno del documento.
    fn date_changed(&mut self, msgs: &mut super::Msgs) {
        if self.doc.intent_protocol.is_empty() || self.doc.status != DocStatus::Draft {
            return;
        }
        let now = self.doc.party.intent_on(self.doc.date, &self.doc.intent_protocol);
        if now != self.doc.intent_protocol {
            let day = self.doc.date.format("%d/%m/%Y");
            msgs.warn(if now.is_empty() {
                format!("La dichiarazione d'intento {} non vale il {}: tolta dal documento, controllare l'aliquota IVA", self.doc.intent_protocol, day)
            } else {
                format!("La dichiarazione d'intento {} non vale il {}: messa la {}", self.doc.intent_protocol, day, now)
            });
            self.doc.intent_protocol = now;
        }
    }

    /// Posizioni aperte del cliente di questa bozza. Guarda il documento e non la scelta del
    /// cliente: così vale anche per quelli creati dalla scheda cliente, da un altro documento o
    /// duplicati. Con arretrati apre l'avviso, una volta per documento.
    fn positions(&mut self, ctx: &egui::Context, cx: &Ctx) -> Option<std::sync::Arc<openfatt_store::OpenPositions>> {
        if !super::positions::relevant(self.doc.kind) || self.doc.status != DocStatus::Draft {
            return None;
        }
        let party = self.doc.party_id?;
        let mut pos = super::positions::of_party(ctx, cx.store, "documento", party, (self.doc.id != 0).then_some(self.doc.id));
        // i DDT ripresi in questo documento si stanno fatturando adesso
        let here = |d: &openfatt_store::PendingDdt| self.doc.lines.iter().any(|l| l.source_doc_id == Some(d.id));
        if pos.to_invoice.iter().any(here) {
            let mut p = (*pos).clone();
            p.to_invoice.retain(|d| !here(d));
            pos = std::sync::Arc::new(p);
        }
        // le bozze già viste non riaprono l'avviso ogni volta che si riprendono
        let memory = egui::Id::new(("posizioni_viste", cx.store.path(), self.doc.id));
        let known = self.doc.id != 0 && ctx.data(|d| d.get_temp::<i64>(memory)) == Some(party);
        if self.pos_party != Some(party) {
            self.pos_party = Some(party);
            self.pos_seen = false;
            self.pos_open = pos.urgent() && !known && self.lock.is_none();
        }
        if self.pos_seen && self.doc.id != 0 && !known {
            ctx.data_mut(|d| d.insert_temp(memory, party));
        }
        Some(pos)
    }

    pub fn save(&mut self, cx: &mut Ctx) -> bool {
        if let Some(pid) = self.doc.payment_id {
            self.doc.payment = self.payments.iter().find(|p| p.id == pid).cloned();
        } else {
            self.doc.payment = None;
        }
        if self.doc.status == DocStatus::Draft {
            let typed = self.manual_number.trim();
            self.doc.number = match typed.parse::<i64>() {
                Ok(n) if n > 0 => Some(n),
                _ if typed.is_empty() => None,
                _ => {
                    cx.msgs.err(format!("Il numero \"{}\" non va bene: solo cifre (la serie si scrive accanto), oppure vuoto per la numerazione automatica", typed));
                    return false;
                }
            };
        }
        let to_send = |cx: &Ctx, id: i64| id != 0 && cx.store.einvoice_for_document(id).ok().flatten().is_some_and(|e| e.status == openfatt_store::EInvoiceStatus::ToSend);
        let had_fe = to_send(cx, self.doc.id);
        match cx.store.save_document(&self.doc) {
            Ok(d) => {
                self.manual_number = d.number.map(|n| n.to_string()).unwrap_or_default();
                self.doc = d;
                self.dirty = false;
                // l'archivio toglie il file XML non ancora inviato quando il documento cambia
                if had_fe && !to_send(cx, self.doc.id) {
                    cx.msgs.warn("Il documento è cambiato: la fattura elettronica non inviata è stata rimossa, rigenerarla");
                    self.fe_status = None;
                }
                true
            }
            Err(e) => {
                cx.msgs.err(e.to_string());
                false
            }
        }
    }

    fn title_bar(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let locked = self.lock.is_some();
        let save_shortcut = ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S));
        if save_shortcut && !locked && self.doc.status != DocStatus::Cancelled && self.save(cx) {
            cx.msgs.ok("Documento salvato");
        }
        let title = self.doc.short_title();
        // finestra bassa: i totali in fondo si raggiungono scorrendo, ma quanto fa il documento si
        // vede sempre
        let below: f32 = ui.data(|d| d.get_temp(egui::Id::new("doc_lack"))).unwrap_or(0.0);
        let total = if below > 1.0 && !self.doc.kind.is_internal() { calc::compute(&self.doc).ok().map(|t| self.total_text(&t)) } else { None };
        let mut sub = String::new();
        if let Some(l) = &self.lock {
            sub = format!("{}sola lettura: {}", if total.is_some() { " · " } else { "" }, l);
        }
        let job = theme::subline(&[(if total.is_some() { "Totale " } else { "" }, false), (total.as_deref().unwrap_or_default(), true), (sub.as_str(), false)]);
        let status = self.doc.status;
        let dirty = self.dirty;
        let ff = self.fulfillment;
        // invii per email di questo documento, l'ultimo per primo
        let mails = super::memo(ui.ctx(), "doc_mails", cx.store.generation(), self.doc.id, || {
            let id = self.doc.id;
            let list = if id == 0 { Vec::new() } else { cx.store.mail_log(None, Some(id), 20).unwrap_or_default() };
            list.into_iter().filter(|m| m.kind == openfatt_store::MailKind::Document).collect::<Vec<_>>()
        });
        theme::title_row(ui, &[], &title, Some(job), |ui| {
            let tone = match status {
                DocStatus::Draft => Tone::Warning,
                DocStatus::Issued => Tone::Positive,
                DocStatus::Cancelled => Tone::Negative,
            };
            theme::pill(ui, status.label(), tone);
            if dirty {
                theme::pill(ui, "Modifiche non salvate", Tone::Warning);
            }
            if ff.0 {
                theme::pill(ui, "Evaso", Tone::Positive);
            } else if ff.1 {
                theme::pill(ui, "Evaso in parte", Tone::Warning);
            }
            if let Some((text, tone, history)) = mail_summary(&mails.0) {
                theme::pill(ui, &text, tone).on_hover_text(history);
            }
        });
    }

    /// "€ 572,18", o nella valuta del documento.
    fn total_text(&self, t: &calc::Totals) -> String {
        format!("{} {}", if self.doc.is_foreign_currency() { self.doc.currency_code() } else { "€" }, eur(t.total))
    }

    fn issue(&mut self, cx: &mut Ctx) {
        if self.doc.kind.is_credit() && !self.doc.related.iter().any(|r| r.kind == "FATTURA" && !r.number.trim().is_empty()) {
            cx.msgs.warn("Nota di credito senza la fattura stornata: indicarla con \"Storna fattura...\" o nei Riferimenti");
        }
        // cliente bloccato o fido superato: si emette solo dopo conferma
        if self.doc.kind.is_sale() && !self.doc.kind.is_credit() && !self.credit_ok && self.doc.status == DocStatus::Draft {
            let amount = calc::compute(&self.doc).map(|t| t.net_to_pay).unwrap_or_default();
            let amount = if self.doc.kind.has_due_dates() { amount } else { Decimal::ZERO };
            let live = self.doc.party_id.and_then(|id| cx.store.party(id).ok().flatten()).unwrap_or_else(|| self.doc.party.clone());
            if let Ok(Some(w)) = cx.store.credit_warning(&live, amount, (self.doc.id != 0).then_some(self.doc.id)) {
                self.credit_ask = Some(w);
                return;
            }
            // merce in uscita verso chi ha insoluti o scadenze non pagate, se non lo si è già visto
            if super::positions::ships(self.doc.kind) && !self.pos_seen {
                let today = chrono::Local::now().date_naive();
                if let Ok(pos) = cx.store.open_positions(&live, today, (self.doc.id != 0).then_some(self.doc.id)) {
                    if pos.arrears() > Decimal::ZERO {
                        self.pos_open = false;
                        self.credit_ask = Some(format!("{}: {}", live.display_name(), pos.problems().join("; ")));
                        return;
                    }
                }
            }
        }
        let frozen = self.in_batch || self.doc.due_dates.iter().any(|d| !d.paid.is_zero() || !d.writeoff.is_zero());
        if !frozen && !self.save(cx) {
            return;
        }
        match cx.store.issue_document(self.doc.id) {
            Ok(d) => {
                let split = if super::documents::split_added(&self.doc, &d) { ", con la scissione dei pagamenti (cliente PA)" } else { "" };
                cx.msgs.ok(format!("{} {} con numero {}{}", d.kind.label(), if d.kind.feminine() { "emessa" } else { "emesso" }, d.number_label(), split));
                self.manual_number = d.number.map(|n| n.to_string()).unwrap_or_default();
                self.doc = d;
            }
            Err(e) => cx.msgs.err(e.to_string()),
        }
    }

    /// Pulsanti in fondo alla finestra del documento.
    fn action_bar(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let locked = self.lock.is_some();
        let group = group_of(self.doc.kind);
        let purchase = DocGroup::PURCHASES.contains(&group);
        let can_fe = self.doc.kind.is_fiscal() && self.doc.status == DocStatus::Issued && self.fe_status.is_none() && !purchase && !self.doc.legacy_fe;
        let can_save = !locked && self.doc.status != DocStatus::Cancelled;
        let saved = self.doc.id != 0 && !self.dirty;
        // Salva, Emetti e Chiudi a destra; se la finestra è stretta scendono sulla riga sotto
        // invece di finire sopra gli altri comandi. Le loro azioni si eseguono dopo la barra.
        let draft = self.doc.status == DocStatus::Draft;
        let frozen = self.in_batch || self.doc.due_dates.iter().any(|d| !d.paid.is_zero() || !d.writeoff.is_zero());
        let dirty = self.dirty;
        #[derive(PartialEq)]
        enum Main {
            Close,
            Issue,
            Save,
        }
        let mut main = None;
        theme::split_row(ui, "doc_actions", |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if theme::ghost(ui, true, icon::PRINTER, "Stampa").on_hover_text("Anteprima di stampa in PDF").clicked() {
                self.open_pdf(cx);
            }
            theme::tool_menu(ui, icon::TAG, "Etichette", |ui| {
                if ui.button("Etichette degli articoli...").clicked() {
                    ui.close_menu();
                    cx.nav.push(Nav::Labels(crate::printing::document_items(cx.store, &self.doc)));
                }
                if crate::printing::is_shipping_doc(self.doc.kind) && self.doc.party_id.is_some() && ui.button("Etichette di spedizione...").on_hover_text("Mittente, destinatario (o destinazione merce) e collo n di N").clicked() {
                    ui.close_menu();
                    cx.nav.push(Nav::Labels(vec![crate::printing::shipping_item(cx.store, &self.doc)]));
                }
            });
            if self.doc.id != 0 {
                let n = cx.store.attachments("document", self.doc.id).map(|a| a.len()).unwrap_or(0);
                if theme::ghost(ui, true, icon::PAPERCLIP, &if n > 0 { format!("Allegati ({})", n) } else { "Allegati...".to_string() }).clicked() {
                    self.tools.attachments = Some(super::linetools::Attachments::new("document", self.doc.id, self.doc.title()));
                }
                if super::pinned::button(ui, cx.store, "document", self.doc.id) {
                    self.tools.pin_notes = Some(super::pinned::NotesDialog::new("document", self.doc.id, self.doc.title()));
                }
            }
            if self.payable() && self.doc.due_dates.iter().any(|d| !d.is_paid()) && theme::ghost(ui, true, if self.doc.kind.is_credit() { icon::ARROWS_LEFT_RIGHT } else { icon::HAND_COINS }, if self.doc.kind.is_credit() { "Compensa" } else if self.receivable() { "Incasso" } else { "Pagamento" }).on_hover_text("Stato del pagamento: saldo, acconto o compensazione").clicked() {
                self.tab = DocTab::Payment;
            }
            if !purchase && self.doc.kind.is_fiscal() && !locked && theme::ghost(ui, true, icon::PERCENT, "Rit. acconto").clicked() {
                self.tab = DocTab::Payment;
            }
            // solo per i documenti che possono riprendere preventivi, ordini, DDT, arrivi o acconti
            let can_include = !openfatt_store::source_kinds(self.doc.kind).is_empty() || openfatt_store::can_deduct_down_payments(self.doc.kind) || self.doc.kind == DocKind::DownPaymentInvoice;
            if can_save && can_include && !self.doc.kind.is_internal() {
                // documenti in sospeso del cliente o fornitore: il numero si vede sul pulsante
                let linked = self.doc.lines.iter().filter(|l| l.source_doc_id.is_some()).count();
                let key = (self.doc.party_id, self.doc.kind, self.doc.id, linked, self.doc.lines.len());
                let n = if self.doc.party_id.is_some() {
                    let doc = &self.doc;
                    *super::memo(ui.ctx(), "includable_count", cx.store.generation(), key, || cx.store.includable_documents(doc).map(|l| l.len()).unwrap_or(0)).0
                } else {
                    0
                };
                let who = if purchase { "fornitore" } else { "cliente" };
                let r = if self.doc.party_id.is_none() {
                    theme::button_enabled(ui, false, icon::FILE_PLUS, "Includi documenti").on_disabled_hover_text(format!("Scegliere prima il {}", who))
                } else if n > 0 {
                    theme::primary(ui, icon::FILE_PLUS, &format!("Includi documenti ({})", n)).on_hover_text(format!("{} del {} ancora da riprendere: preventivi, ordini, DDT o acconti da detrarre", widgets::count(n, "documento", "documenti"), who))
                } else {
                    theme::button(ui, icon::FILE_PLUS, "Includi documenti").on_hover_text(format!("Nessun documento in sospeso per questo {}: si può cercare in tutto l'archivio", who))
                };
                if r.clicked() {
                    self.tools.include = Some(Default::default());
                }
            }
            if saved && matches!(self.doc.kind, DocKind::Quote | DocKind::CustomerOrder) && self.doc.status != DocStatus::Cancelled && theme::button(ui, icon::HAND_COINS, "Fattura d'acconto...").on_hover_text("Fattura d'acconto su questo documento, con il riferimento: si detrae poi nella fattura di saldo").clicked() {
                self.tools.down_payment = Some(("30".into(), true));
            }
            if saved && matches!(self.doc.kind, DocKind::SupplierOrder | DocKind::SupplierQuote) && self.doc.status != DocStatus::Cancelled && !self.fulfillment.0 && theme::primary(ui, icon::PACKAGE, "Arrivo merce").on_hover_text("La merce è arrivata con il DDT del fornitore: crea l'arrivo merce, che carica il magazzino subito, senza aspettare la fattura").clicked() {
                if let Some(d) = cx.msgs.check(cx.store.transform(&[self.doc.id], DocKind::GoodsReceipt), "") {
                    cx.msgs.ok("Nuovo arrivo merce: indicare il numero del DDT del fornitore ed emetterlo per caricare il magazzino");
                    cx.nav.push(Nav::OpenDocument(d.id));
                }
            }
            if can_save && !openfatt_store::creditable_kinds(self.doc.kind).is_empty() && theme::ghost(ui, true, icon::ARROW_U_UP_LEFT, "Storna fattura...").on_hover_text("Sceglie la fattura da stornare: viene citata nella nota (anche nella fattura elettronica) con le righe da stornare").clicked() {
                self.tools.credit = Some(Default::default());
            }
            if can_save && openfatt_store::can_deduct_down_payments(self.doc.kind) && theme::ghost(ui, true, icon::MINUS_CIRCLE, "Detrai acconti...").on_hover_text("Fattura di saldo: detrae una o più fatture d'acconto del cliente, con il riferimento e gli importi in negativo").clicked() {
                self.tools.down = Some(Default::default());
            }
            if saved && self.doc.status != DocStatus::Cancelled {
                let targets = self.doc.kind.transform_targets();
                if self.doc.kind.has_order_state() && !self.fulfillment.0 {
                    theme::tool_menu(ui, icon::CHECK_CIRCLE, "Concludi ordine", |ui| {
                        for t in targets {
                            if ui.button(t.label()).clicked() {
                                ui.close_menu();
                                if let Some(d) = cx.msgs.check(cx.store.transform(&[self.doc.id], *t), "") {
                                    cx.msgs.ok(transform_message(&d, *t));
                                    cx.nav.push(Nav::OpenDocument(d.id));
                                }
                            }
                        }
                        ui.separator();
                        if ui.button("Segna come concluso, senza altri documenti").clicked() {
                            ui.close_menu();
                            self.doc.order_status = OrderStatus::Concluded;
                            self.dirty = true;
                        }
                    });
                } else if !self.doc.kind.has_order_state() {
                    let label = |t: DocKind| match (self.doc.kind, t) {
                        (_, DocKind::SelfInvoice) => "Autofattura / integrazione",
                        (DocKind::DownPaymentInvoice, DocKind::Invoice) => "Fattura di saldo",
                        _ => t.label(),
                    };
                    let mut chosen = None;
                    // un preventivo può diventare sei documenti: sugli schermi piccoli i pulsanti
                    // andrebbero su due righe, e si raccolgono in un menu
                    if targets.len() > 3 && ui.max_rect().width() < 1650.0 {
                        theme::tool_menu(ui, icon::ARROW_RIGHT, "Trasforma in", |ui| {
                            for t in targets {
                                if ui.button(label(*t)).clicked() {
                                    ui.close_menu();
                                    chosen = Some(*t);
                                }
                            }
                        });
                    } else {
                        for t in targets {
                            if theme::ghost(ui, true, icon::ARROW_RIGHT, label(*t)).clicked() {
                                chosen = Some(*t);
                            }
                        }
                    }
                    if let Some(t) = chosen {
                        if let Some(d) = cx.msgs.check(cx.store.transform(&[self.doc.id], t), "") {
                            cx.msgs.ok(transform_message(&d, t));
                            cx.nav.push(Nav::OpenDocument(d.id));
                        }
                    }
                }
            }
            if can_fe && !self.dirty && theme::primary(ui, icon::FILE_ARROW_UP, "Fattura elettr.").on_hover_text("Genera la fattura elettronica").clicked() {
                self.generate_fe(cx);
            }
            theme::tool_menu(ui, icon::DOTS_THREE, "Altro", |ui| {
                if !purchase && self.doc.id != 0 && !self.dirty && self.doc.status != DocStatus::Cancelled && ui.button(format!("{}  Invia per email...", icon::ENVELOPE_SIMPLE)).clicked() {
                    ui.close_menu();
                    match crate::mailer::for_document(cx.store, &self.doc) {
                        Ok(c) => cx.nav.push(Nav::Mail(vec![c])),
                        Err(e) => cx.msgs.err(e),
                    }
                }
                if !purchase && self.doc.id != 0 && !self.dirty && self.doc.status != DocStatus::Cancelled && ui.button(format!("{}  Invia con WhatsApp...", icon::CHAT_CIRCLE)).on_hover_text("Apre la chat del cliente con il messaggio pronto e la cartella con il PDF da trascinare").clicked() {
                    ui.close_menu();
                    let live = self.doc.party_id.and_then(|id| cx.store.party(id).ok().flatten());
                    let phone = crate::whatsapp::phone_of(&self.doc.party).or_else(|| live.as_ref().and_then(crate::whatsapp::phone_of));
                    match phone {
                        None => cx.msgs.warn("Il cliente non ha un numero di cellulare o di telefono nell'anagrafica"),
                        Some(phone) => {
                            let name = format!("{} {}.pdf", self.doc.kind.label(), self.doc.number_label().replace(['/', '\\'], "-"));
                            match services::document_pdf(cx.store, &self.doc).and_then(|pdf| services::temp_file(&name, &pdf)) {
                                Ok(path) => {
                                    let company = cx.store.company().map(|c| c.display_name()).unwrap_or_default();
                                    let total = calc::compute(&self.doc).map(|t| eur(t.total)).unwrap_or_default();
                                    if let Some(dir) = path.parent() {
                                        services::open_path(dir);
                                    }
                                    services::open_path(std::path::Path::new(&crate::whatsapp::link(&phone, &crate::whatsapp::message(&company, &self.doc, &total))));
                                    cx.msgs.ok(format!("Chat aperta: trascinare nella conversazione il file {}", name));
                                }
                                Err(e) => cx.msgs.err(e),
                            }
                        }
                    }
                }
                if ui.button(format!("{}  Salva PDF in una cartella...", icon::DOWNLOAD_SIMPLE)).clicked() {
                    ui.close_menu();
                    if let Some(p) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(format!("{} {}.pdf", self.doc.kind.label(), self.doc.number_label().replace('/', "-"))).save_file() {
                        match services::document_pdf(cx.store, &self.doc).and_then(|pdf| std::fs::write(&p, pdf).map_err(|e| e.to_string())) {
                            Ok(_) => cx.msgs.ok(format!("PDF salvato in {}", p.display())),
                            Err(e) => cx.msgs.err(e),
                        }
                    }
                }
                if self.doc.kind.is_sale() && !self.doc.kind.is_internal() && self.doc.kind != DocKind::RetailSale && self.doc.status == DocStatus::Draft {
                    let existing = cx.store.recurrences().unwrap_or_default().into_iter().find(|r| r.template_id == self.doc.id && self.doc.id != 0);
                    let label = if existing.is_some() { "Modifica la ricorrenza..." } else { "Rendi ricorrente..." };
                    if ui.button(format!("{}  {}", icon::REPEAT, label)).clicked() {
                        ui.close_menu();
                        self.tools.recurring = Some(existing.unwrap_or_else(|| openfatt_store::Recurrence { template_id: self.doc.id, description: self.doc.party.display_name(), next_date: openfatt_store::add_months(self.doc.date, 1), ..Default::default() }));
                    }
                }
                if self.doc.kind.is_purchase() && self.doc.id != 0 && !self.dirty && ui.button(format!("{}  Carica gli articoli in anagrafica", icon::PACKAGE)).clicked() {
                    ui.close_menu();
                    if let Some(r) = cx.msgs.check(cx.store.import_products_from_purchase(self.doc.id, "", true), "") {
                        cx.msgs.ok(format!("{}, {}, {}", widgets::count(r.created, "articolo nuovo", "articoli nuovi"), widgets::count(r.updated, "aggiornato", "aggiornati"), widgets::count(r.skipped, "riga saltata", "righe saltate")));
                        if let Ok(d) = cx.store.document(self.doc.id) {
                            self.doc = d;
                        }
                    }
                }
                if ui.button(format!("{}  Personalizza la stampa...", icon::PAINT_BRUSH)).clicked() {
                    ui.close_menu();
                    cx.nav.push(Nav::PrintSettings);
                }
                if self.doc.status == DocStatus::Issued && !locked && ui.button(format!("{}  Riporta in bozza", icon::ARROW_COUNTER_CLOCKWISE)).clicked() {
                    ui.close_menu();
                    self.back_to_draft(cx);
                }
                if self.doc.id != 0 && ui.button(format!("{}  Cronologia delle modifiche...", icon::CLOCK_COUNTER_CLOCKWISE)).clicked() {
                    ui.close_menu();
                    self.show_history();
                }
                if self.doc.status != DocStatus::Draft && self.dirty && ui.button(format!("{}  Annulla le modifiche", icon::ARROW_COUNTER_CLOCKWISE)).clicked() {
                    ui.close_menu();
                    // si rilegge dall'archivio: le modifiche si lasciano di proposito
                    self.dirty = false;
                    cx.nav.push(Nav::OpenDocument(self.doc.id));
                }
            });
        }, |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if theme::ghost(ui, true, icon::X, "Chiudi").clicked() {
                main = Some(Main::Close);
            }
            if draft {
                if theme::primary_enabled(ui, can_save || frozen, icon::CHECK, "Emetti").on_hover_text("Conferma il documento: muove il magazzino e permette la fattura elettronica").clicked() {
                    main = Some(Main::Issue);
                }
                if theme::button_enabled(ui, can_save, icon::FLOPPY_DISK, "Salva").on_hover_text("Ctrl+S: registra numero, dati e scadenze").clicked() {
                    main = Some(Main::Save);
                }
            } else if dirty && theme::primary_enabled(ui, can_save, icon::FLOPPY_DISK, "Salva").on_hover_text("Ctrl+S").clicked() {
                main = Some(Main::Save);
            }
        });
        match main {
            // con modifiche non salvate chiede il programma (vale per ogni uscita)
            Some(Main::Close) => cx.nav.push(Nav::CloseEditor),
            Some(Main::Issue) => self.issue(cx),
            Some(Main::Save) => {
                if self.save(cx) {
                    cx.msgs.ok("Documento salvato");
                }
            }
            None => {}
        }
    }

    /// Riporta in bozza un documento emesso, con le modifiche fatte e non ancora salvate.
    fn back_to_draft(&mut self, cx: &mut Ctx) {
        let edited = self.dirty.then(|| self.doc.clone());
        let Some(d) = cx.msgs.check(cx.store.revert_to_draft(self.doc.id), "Documento riportato in bozza") else { return };
        self.fe_status = cx.store.einvoice_for_document(d.id).ok().flatten().map(|e| e.status.label().to_string());
        self.doc = match edited {
            Some(e) => Document { status: d.status, version: d.version, updated_at: d.updated_at, due_dates: d.due_dates, ..e },
            None => d,
        };
        self.manual_number = self.doc.number.map(|n| n.to_string()).unwrap_or_default();
    }

    pub fn show_history(&mut self) {
        self.tools.history = Some(super::history::Dialog::new(self.doc.id));
    }

    /// Finestra della cronologia: una versione vecchia torna nel documento come modifica da
    /// salvare.
    fn history_window(&mut self, ctx: &egui::Context, cx: &mut Ctx) {
        use super::history::Asked;
        let Some(mut h) = self.tools.history.take() else { return };
        let editable = self.lock.is_none() && self.doc.status != DocStatus::Cancelled;
        match h.show(ctx, cx, &self.doc.title(), editable, self.dirty) {
            Asked::Nothing => self.tools.history = Some(h),
            Asked::Close => {}
            Asked::Restore(version) => {
                if let Some((d, check)) = cx.msgs.check(cx.store.version_for(version, &self.doc), "") {
                    self.doc = d;
                    self.dirty = true;
                    self.pos_party = self.doc.party_id;
                    cx.msgs.ok("Il documento è tornato com'era: controllarlo e salvarlo");
                    if !check.is_empty() {
                        cx.msgs.info_dialog("Da controllare", check.iter().map(|c| format!("•  {}", c)).collect::<Vec<_>>().join("\n"));
                    }
                }
            }
        }
    }

    fn open_pdf(&self, cx: &mut Ctx) {
        if let Err(e) = services::document_pdf(cx.store, &self.doc).and_then(|pdf| services::open_bytes(&format!("{}_{}.pdf", self.doc.kind.code(), self.doc.number_label().replace(['/', '(', ')'], "-")), &pdf)) {
            cx.msgs.err(e);
        }
    }

    fn generate_fe(&mut self, cx: &mut Ctx) {
        if self.dirty && !self.save(cx) {
            return;
        }
        match services::create_einvoice(cx.store, self.doc.id) {
            Ok((e, issues)) => {
                self.fe_status = Some(e.status.label().to_string());
                let warns: Vec<String> = issues.iter().filter(|i| i.severity == openfatt_fatturapa::Severity::Warning).map(|i| i.to_string()).collect();
                if warns.is_empty() {
                    cx.msgs.ok(format!("Fattura elettronica {} pronta per l'invio", e.file_name));
                } else {
                    cx.msgs.info_dialog("Fattura elettronica generata con avvisi", format!("{}\n\n{}", e.file_name, warns.join("\n")));
                }
                self.lock = cx.store.document_lock_reason(self.doc.id).ok().flatten();
            }
            Err(e) => cx.msgs.err(e),
        }
    }

    /// Percorso della fattura elettronica: emessa, XML, invio, esito, incasso.
    fn sdi_track(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        if !(self.doc.kind.is_fiscal() && self.doc.kind.is_sale() && self.doc.status == DocStatus::Issued && self.doc.id != 0) {
            return;
        }
        let e = cx.store.einvoice_for_document(self.doc.id).ok().flatten();
        let code = e.as_ref().map(|e| e.status.code());
        let (done, _, ko, text) = theme::sdi_progress(code);
        let paid = !self.doc.due_dates.is_empty() && self.doc.due_dates.iter().all(|d| d.is_paid());
        let next_due = self.doc.due_dates.iter().find(|d| !d.is_paid()).map(|d| d.date.format("%d/%m/%Y").to_string());
        let sent = e.as_ref().and_then(|e| e.sent_at.clone()).unwrap_or_default();
        // (titolo, dettaglio, stato: 0 da fare, 1 fatto, 2 corrente, 3 errore)
        let steps: [(&str, String, u8); 5] = [
            ("Emessa", self.doc.date.format("%d/%m/%Y").to_string(), 1),
            ("XML generato", e.as_ref().map(|e| e.file_name.clone()).unwrap_or_else(|| "da generare".into()), if done >= 1 { 1 } else { 2 }),
            ("Inviata allo SdI", if done >= 2 { widgets::moment(&sent) } else { "via PEC".into() }, if done >= 2 { 1 } else if done == 1 { 2 } else { 0 }),
            (if ko { "Esito" } else { "Consegnata" }, if done >= 2 { text.to_string() } else { "ricevuta dello SdI".into() }, if ko { 3 } else if done >= 3 { 1 } else if done == 2 { 2 } else { 0 }),
            (if self.doc.kind.is_credit() { "Chiusa" } else if paid { "Incassata" } else { "Da incassare" }, if paid { "tutte le rate".into() } else { next_due.map(|d| format!("prossima rata {}", d)).unwrap_or_else(|| "-".into()) }, if paid { 1 } else if done >= 3 { 2 } else { 0 }),
        ];
        theme::card(
            ui,
            "Fattura elettronica",
            |ui| {
                if ko {
                    ui.label(RichText::new("correggere il documento e generare di nuovo l'XML").size(12.0).color(theme::NEGATIVE));
                }
            },
            |ui| {
                let w = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 58.0), egui::Sense::hover());
                let p = ui.painter();
                let n = steps.len() as f32;
                let col = w / n;
                for (i, (t, d, s)) in steps.iter().enumerate() {
                    let x = rect.left() + col * i as f32;
                    let y = rect.top() + 7.0;
                    let line_c = if *s == 1 { theme::PRIMARY } else { theme::TRACK };
                    p.hline(x..=x + col - 4.0, y, egui::Stroke::new(2.0_f32, line_c));
                    let (fill, stroke) = match s {
                        1 => (theme::PRIMARY, theme::PRIMARY),
                        2 => (theme::ACCENT, theme::ACCENT),
                        3 => (theme::NEGATIVE, theme::NEGATIVE),
                        _ => (theme::SURFACE, theme::CHART_MUTED),
                    };
                    p.circle(egui::pos2(x + 6.0, y), 6.0, fill, egui::Stroke::new(2.0_f32, stroke));
                    p.text(egui::pos2(x, y + 14.0), egui::Align2::LEFT_TOP, *t, egui::FontId::new(14.0, theme::medium_family()), if *s == 3 { theme::NEGATIVE } else { theme::INK });
                    let d: String = if d.chars().count() > 34 { format!("{}…", d.chars().take(33).collect::<String>()) } else { d.clone() };
                    p.text(egui::pos2(x, y + 33.0), egui::Align2::LEFT_TOP, d, egui::FontId::new(13.0, egui::FontFamily::Proportional), theme::MUTED);
                }
            },
        );
        ui.add_space(12.0);
    }

    /// Testata: soggetto a sinistra, agente, data e numero a destra.
    fn header_top(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let role = if self.doc.kind.is_purchase() || self.doc.kind == DocKind::SelfInvoice { Some(PartyRole::Supplier) } else { Some(PartyRole::Customer) };
        let warehouses = cx.store.warehouses().unwrap_or_default();
        let transfer = self.doc.kind == DocKind::StockTransfer;
        let production = self.doc.kind == DocKind::Production;
        let draft = self.doc.status == DocStatus::Draft;
        let mut changed = false;
        fn cap(ui: &mut egui::Ui, t: &str) {
            ui.label(theme::bold(t).size(12.0));
        }
        let total = ui.available_width();
        // nelle finestre strette si restringono le tendine: numero e numerazione restano in vista
        let sale = self.doc.kind.is_sale() && !transfer && !production;
        let combos = sale as u8 as f32 + (sale && self.doc.kind != DocKind::RetailSale) as u8 as f32;
        let others = 274.0 + if self.doc.kind.is_purchase() { 124.0 } else { 0.0 } + combos * 14.0;
        let combo_w = if combos > 0.0 { ((total - 290.0 - others) / combos).clamp(96.0, 150.0).floor() } else { 150.0 };
        let right_w = if total < 920.0 { others + combos * combo_w } else { 640.0 };
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width((total - right_w).max(280.0));
                ui.spacing_mut().item_spacing.y = 2.0;
                if transfer {
                    ui.horizontal(|ui| {
                        cap(ui, "Da magazzino");
                        changed |= widgets::warehouse_combo(ui, "doc_wh_from", &mut self.doc.warehouse, &warehouses, true, 200.0);
                        cap(ui, "A magazzino");
                        changed |= widgets::warehouse_combo(ui, "doc_wh_to", &mut self.doc.to_warehouse, &warehouses, false, 200.0);
                    });
                } else if production {
                    ui.horizontal(|ui| {
                        cap(ui, "Magazzino");
                        changed |= widgets::warehouse_combo(ui, "doc_wh_prod", &mut self.doc.warehouse, &warehouses, true, 200.0);
                    });
                } else {
                    cap(ui, if role == Some(PartyRole::Supplier) { "Fornitore" } else { "Cliente" });
                    let current = self.doc.party.display_name();
                    let party_id = self.doc.party_id;
                    let picked = ui.horizontal(|ui| {
                        let picked = widgets::party_picker_or_new(ui, cx.store, "doc_party", &current, role, (total - right_w - 44.0).clamp(240.0, 620.0), true);
                        if let Some(id) = party_id {
                            super::quick::info_button(ui, super::quick::Ref::Party(id));
                        }
                        picked
                    }).inner;
                    if let Some(p) = picked {
                        self.set_party(cx.store, cx.msgs, p);
                    }
                }
            });
            ui.spacing_mut().item_spacing.x = 8.0;
            fn stack<R>(ui: &mut egui::Ui, w: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
                ui.allocate_ui_with_layout(egui::vec2(w, 40.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    add(ui)
                })
                .inner
            }
            if self.doc.kind.is_purchase() {
                stack(ui, 116.0, |ui| {
                    // nell'arrivo merce è il DDT: serve a collegare poi la fattura del fornitore
                    cap(ui, if self.doc.kind == DocKind::GoodsReceipt { "N. DDT fornitore" } else { "N. doc. fornitore" });
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut self.doc.external_number), 110.0).changed();
                });
            }
            if self.doc.kind.is_sale() && !transfer && !production && self.doc.kind != DocKind::RetailSale {
                let lists = cx.store.price_lists().unwrap_or_default();
                let base = cx.store.base_list_name();
                let shown = match self.doc.price_list_id {
                    Some(0) => base.clone(),
                    Some(id) => lists.iter().find(|l| l.id == id).map(|l| l.name.clone()).unwrap_or_else(|| base.clone()),
                    None => self.doc.party.price_list_id.and_then(|id| lists.iter().find(|l| l.id == id)).map(|l| l.name.clone()).unwrap_or_else(|| base.clone()),
                };
                let before = self.doc.price_list_id;
                stack(ui, combo_w + 6.0, |ui| {
                    cap(ui, "Listino");
                    ui.add_enabled_ui(draft, |ui| {
                        egui::ComboBox::from_id_salt("doc_list").width(combo_w).truncate().selected_text(shown).show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.doc.price_list_id, Some(0), &base);
                            for l in lists.iter().filter(|l| l.active) {
                                ui.selectable_value(&mut self.doc.price_list_id, Some(l.id), &l.name);
                            }
                        });
                    });
                });
                if before != self.doc.price_list_id {
                    changed = true;
                    let (n, kept) = self.reprice_all(cx.store, false);
                    if let Some(m) = repriced_message(n, kept, "dal listino") {
                        cx.msgs.ok(m);
                    }
                }
            }
            if self.doc.kind.is_sale() && !transfer && !production {
                stack(ui, combo_w + 6.0, |ui| {
                    cap(ui, "Agente");
                    let agents = cx.store.agents(false).unwrap_or_default();
                    let name = self.doc.agent_id.and_then(|id| agents.iter().find(|a| a.id == id)).map(|a| a.name.clone()).unwrap_or_else(|| "nessuno".into());
                    egui::ComboBox::from_id_salt("doc_agent").width(combo_w).truncate().selected_text(name).show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut self.doc.agent_id, None, "nessuno").changed();
                        for a in &agents {
                            changed |= ui.selectable_value(&mut self.doc.agent_id, Some(a.id), format!("{} ({}%)", a.name, fmt_it_trim(a.rate, 0, 2))).changed();
                        }
                    });
                });
            }
            stack(ui, 124.0, |ui| {
                cap(ui, "Data");
                let picked = ui.horizontal(|ui| widgets::date_field(ui, "doc_date", &mut self.doc.date)).inner;
                if picked {
                    changed = true;
                    self.date_changed(cx.msgs);
                }
            });
            stack(ui, 66.0, |ui| {
                cap(ui, "Numero");
                ui.add_enabled_ui(draft, |ui| {
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut self.manual_number).hint_text("auto"), 60.0).changed();
                });
            });
            stack(ui, 60.0, |ui| {
                cap(ui, "Numeraz.");
                changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut self.doc.series), 50.0).changed();
            });
        });
        // l'indirizzo sotto a tutta la testata: anche nelle finestre strette sta su una riga
        let p = &self.doc.party;
        if !transfer && !production && !p.display_name().is_empty() {
            let mut t = format!("{} · {}", p.full_address(), p.city_line());
            if !p.vat_number.is_empty() {
                t.push_str(&format!(" · P.IVA {}", p.vat_number));
            } else if !p.tax_code.is_empty() {
                t.push_str(&format!(" · CF {}", p.tax_code));
            }
            ui.add_space(-2.0);
            ui.add(egui::Label::new(RichText::new(t).size(11.5).color(GRAY)).truncate());
        }
        if changed {
            self.dirty = true;
        }
    }

    /// Scheda Opzioni: tipo, prezzi, sconto, valuta, magazzino, provvigione, dichiarazione d'intento.
    fn tab_options(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let warehouses = cx.store.warehouses().unwrap_or_default();
        let draft = self.doc.status == DocStatus::Draft;
        let mut changed = false;
        egui::Grid::new("doc_opts").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Tipo documento");
            ui.add_enabled_ui(draft, |ui| {
                egui::ComboBox::from_id_salt("doc_kind").width(240.0).selected_text(self.doc.kind.label()).show_ui(ui, |ui| {
                    for k in DocKind::ALL {
                        let special = |x: DocKind| matches!(x, DocKind::RetailSale | DocKind::StockTransfer | DocKind::Production);
                        if special(k) || special(self.doc.kind) {
                            continue;
                        }
                        if k.is_purchase() == self.doc.kind.is_purchase() && ui.selectable_value(&mut self.doc.kind, k, k.label()).changed() {
                            changed = true;
                            if k.has_transport() && self.doc.transport.is_none() {
                                self.doc.transport = Some(Transport::default());
                            }
                        }
                    }
                });
            });
            ui.end_row();
            ui.label("Prezzi");
            let mut inc = self.doc.prices_include_vat;
            if ui.checkbox(&mut inc, "IVA inclusa").changed() {
                self.set_price_mode(inc);
            }
            ui.end_row();
            ui.label("Sconto documento %");
            changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut self.doc.discount).hint_text("es. 5 o 3+2"), 90.0).changed();
            ui.end_row();
            if matches!(self.doc.kind, DocKind::PurchaseInvoice | DocKind::PurchaseCreditNote) {
                ui.label("Registrazione IVA");
                changed |= self.vat_registration(ui, cx);
                ui.end_row();
            }
            ui.label("Commessa interna");
            changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut self.doc.project).hint_text("lavoro, cantiere, progetto"), 240.0).on_hover_text("Raggruppa ricavi e costi nelle statistiche per commessa (Analisi > Statistiche e flussi). Non va in fattura").changed();
            ui.end_row();
            if self.doc.kind.stock_effect() != 0 && warehouses.len() > 1 {
                ui.label("Magazzino");
                changed |= widgets::warehouse_combo(ui, "doc_wh", &mut self.doc.warehouse, &warehouses, true, 220.0);
                ui.end_row();
            }
            ui.label("Valuta");
            ui.horizontal(|ui| {
                let cur = self.doc.currency_code().to_string();
                egui::ComboBox::from_id_salt("doc_cur").width(70.0).selected_text(cur.clone()).show_ui(ui, |ui| {
                    for c in ["EUR", "USD", "GBP", "CHF", "JPY", "CNY", "CAD", "AUD", "SEK", "NOK", "DKK", "PLN", "CZK", "HUF", "RON", "TRY", "AED", "INR", "BRL"] {
                        if ui.selectable_label(cur == c, c).clicked() {
                            self.doc.currency = if c == "EUR" { String::new() } else { c.to_string() };
                            if c == "EUR" {
                                self.doc.exchange_rate = Decimal::ONE;
                            }
                            changed = true;
                        }
                    }
                });
                if self.doc.is_foreign_currency() {
                    ui.label("1 EUR =");
                    changed |= widgets::dec_field(ui, "doc_rate", &mut self.doc.exchange_rate, 70.0, 6);
                }
            });
            ui.end_row();
            if self.doc.kind.is_sale() && self.doc.agent_id.is_some() {
                ui.label("Provvigione %");
                ui.horizontal(|ui| {
                    let mut has = self.doc.commission_rate.is_some();
                    if ui.checkbox(&mut has, "specifica del documento").changed() {
                        self.doc.commission_rate = if has { Some(Decimal::ZERO) } else { None };
                        changed = true;
                    }
                    if let Some(r) = &mut self.doc.commission_rate {
                        changed |= widgets::dec_field(ui, "doc_comm", r, 60.0, 2);
                    }
                });
                ui.end_row();
            }
            if self.doc.kind.is_fiscal() && !self.doc.party.intents.is_empty() {
                ui.label("Dich. d'intento");
                let txt = if self.doc.intent_protocol.is_empty() { "nessuna".to_string() } else { self.doc.intent_protocol.clone() };
                ui.vertical(|ui| {
                    egui::ComboBox::from_id_salt("doc_intent").width(260.0).selected_text(txt).show_ui(ui, |ui| {
                        if ui.selectable_label(self.doc.intent_protocol.is_empty(), "nessuna").clicked() {
                            self.doc.intent_protocol.clear();
                            changed = true;
                        }
                        for i in &self.doc.party.intents {
                            if ui.selectable_label(self.doc.intent_protocol == i.protocol, format!("{} ({})", i.protocol, i.year)).clicked() {
                                self.doc.intent_protocol = i.protocol.clone();
                                changed = true;
                            }
                        }
                    });
                    if !self.doc.intent_protocol.is_empty() {
                        if let Some(pid) = self.doc.party_id {
                            let gen = cx.store.generation();
                            let fresh = matches!(&self.intent_cache, Some((g, p, _)) if *g == gen && *p == self.doc.intent_protocol);
                            if !fresh {
                                self.intent_cache = Some((gen, self.doc.intent_protocol.clone(), cx.store.intent_usage(pid, &self.doc.intent_protocol, Some(self.doc.id)).ok()));
                            }
                            if let Some(u) = self.intent_cache.as_ref().and_then(|c| c.2.clone()) {
                                let this = openfatt_store::intent_amount(&self.doc);
                                if let Some(res) = u.residual() {
                                    let left = res - this;
                                    let t = format!("plafond residuo € {} (questo documento € {})", eur(left), eur(this));
                                    ui.label(RichText::new(t).small().color(if left < Decimal::ZERO { RED } else { GRAY }));
                                }
                            }
                        }
                    }
                });
                ui.end_row();
            }
        });
        if changed {
            self.dirty = true;
        }
    }

    /// Data con cui un acquisto entra nel registro IVA, cioè in quale liquidazione si detrae
    /// l'imposta: di norma l'arrivo della fattura, ma si può scegliere.
    fn vat_registration(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) -> bool {
        let (id, date) = (self.doc.id, self.doc.date);
        let (auto, _) = super::memo(ui.ctx(), "vat_registration", cx.store.generation(), (id, date), || cx.store.purchase_date(id, date));
        let auto = *auto;
        let before = self.doc.registered;
        let mut chosen = before.unwrap_or(auto).max(date);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                if widgets::date_field(ui, "vat_registration", &mut chosen) {
                    self.doc.registered = Some(chosen.max(date)).filter(|d| *d != auto);
                }
                if let Some(end) = previous_month_allowed(date, auto).filter(|e| chosen != *e) {
                    if theme::ghost(ui, true, icon::CALENDAR_CHECK, &format!("Conta in {}", month_year(end))).on_hover_text("Una fattura arrivata e registrata entro il 15 si può detrarre nella liquidazione del mese prima, se l'operazione è di quel mese e dello stesso anno (art. 1, DPR 100/1998)").clicked() {
                        self.doc.registered = Some(end);
                    }
                }
                if self.doc.registered.is_some() && theme::ghost(ui, true, icon::ARROW_COUNTER_CLOCKWISE, "Torna automatica").clicked() {
                    self.doc.registered = None;
                }
            });
            let text = match self.doc.registered {
                Some(_) => "scelta a mano".to_string(),
                None if auto == date => "la data del documento".to_string(),
                None => format!("il giorno in cui è arrivata la fattura elettronica ({})", auto.format("%d/%m/%Y")),
            };
            ui.label(theme::muted(text).size(11.5));
        });
        before != self.doc.registered
    }

    /// Scheda Proprietà fattura elettronica.
    fn tab_fe(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        self.sdi_track(ui, cx);
        let mut changed = false;
        egui::Grid::new("doc_fe").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Tipo documento elettr.");
            let default = self.doc.kind.default_fe_type().unwrap_or("");
            let mut fe = if self.doc.fe_type.is_empty() { default.to_string() } else { self.doc.fe_type.clone() };
            if widgets::code_combo(ui, "fe_type", &mut fe, codes::TIPO_DOCUMENTO, 420.0, false) {
                self.doc.fe_type = if fe == default { String::new() } else { fe };
                changed = true;
            }
            ui.end_row();
            ui.label("Esigibilità IVA");
            if widgets::code_combo(ui, "esig", &mut self.doc.vat_liability, codes::ESIGIBILITA_IVA, 240.0, false) {
                changed = true;
            }
            ui.end_row();
            ui.label("Causale");
            changed |= ui.add(egui::TextEdit::multiline(&mut self.doc.causale).desired_rows(2).desired_width(620.0)).changed();
            ui.end_row();
        });
        if changed {
            self.dirty = true;
        }
        ui.add_space(6.0);
        self.refs_section(ui);
    }

    /// Stato dell'ordine e commento interno, sopra ai pulsanti.
    fn bottom_fields(&mut self, ui: &mut egui::Ui, totals: &Result<calc::Totals, calc::CalcError>) {
        let mut changed = false;
        let width = ui.available_width();
        let left = (width - 490.0).max(300.0);
        let order = self.doc.kind.has_order_state();
        let two_rows = order && left < 460.0;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing.y = 2.0;
                let note = |ui: &mut egui::Ui, text: &mut String| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new("Commento ad uso interno").size(11.5));
                        ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY)).changed()
                    })
                    .inner
                };
                ui.horizontal(|ui| {
                    if order {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new("Stato").size(11.5));
                            let eff = self.doc.order_status.effective(self.fulfillment.1 || self.fulfillment.0, self.fulfillment.0);
                            egui::ComboBox::from_id_salt("order_status").width(120.0).selected_text(eff.label()).show_ui(ui, |ui| {
                                for s in OrderStatus::ALL {
                                    changed |= ui.selectable_value(&mut self.doc.order_status, s, s.label()).changed();
                                }
                            });
                        });
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new("Data prevista concl.").size(11.5));
                            ui.horizontal(|ui| {
                                let before = self.doc.expected_date;
                                widgets::opt_date_field(ui, "order_expected", &mut self.doc.expected_date);
                                changed |= before != self.doc.expected_date;
                            });
                        });
                    }
                    if !two_rows {
                        changed |= note(ui, &mut self.doc.internal_notes);
                    }
                });
                if two_rows {
                    changed |= note(ui, &mut self.doc.internal_notes);
                }
            });
            let show_margin = self.doc.kind.is_sale() && !self.cols.hide_margin;
            let margin = totals.as_ref().ok().map(|t| self.margin_totals(t));
            ui.allocate_ui_with_layout(egui::vec2(180.0, 74.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(180.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                if let Some((rev, cost, missing)) = margin.filter(|_| show_margin) {
                    let m = rev - cost;
                    let pct = if rev.is_zero() { Decimal::ZERO } else { (m / rev * Decimal::ONE_HUNDRED).round_dp(1) };
                    let color = if m < Decimal::ZERO { RED } else { theme::INK };
                    if !cost.is_zero() || !rev.is_zero() {
                        ui.label(RichText::new(format!("Acquisto € {}", eur(cost))).size(12.0));
                        ui.label(RichText::new(format!("Margine € {}  ({}%)", eur(m), fmt_it_trim(pct, 0, 1))).size(12.5).strong().color(color));
                    }
                    if missing > 0 {
                        ui.label(RichText::new(format!("{} senza prezzo acquisto", widgets::count(missing, "riga", "righe"))).size(11.0).color(ORANGE));
                    }
                }
            });
            ui.allocate_ui_with_layout(egui::vec2(290.0, 74.0), egui::Layout::top_down(egui::Align::Max), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                fn row(ui: &mut egui::Ui, l: RichText, v: RichText) {
                    ui.allocate_ui_with_layout(egui::vec2(280.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_width(280.0);
                        ui.label(l);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(v));
                    });
                }
                match totals {
                    Err(e) => {
                        ui.label(RichText::new(e.to_string()).color(RED));
                    }
                    Ok(t) => {
                        let vat: Decimal = t.vat_rows.iter().map(|r| r.tax).sum();
                        row(ui, RichText::new("Tot. netto").size(12.0), RichText::new(format!("€ {}", eur(t.taxable))));
                        row(ui, RichText::new("Iva").size(12.0), RichText::new(format!("€ {}", eur(vat))));
                        row(ui, theme::bold("Totale documento").size(13.0), theme::bold(self.total_text(t)).size(14.0));
                        if t.net_to_pay != t.total {
                            row(ui, RichText::new("Netto a pagare").size(12.0), RichText::new(format!("€ {}", eur(t.net_to_pay))));
                        }
                    }
                }
            });
        });
        if changed {
            self.dirty = true;
        }
    }

    fn lines(&mut self, ui: &mut egui::Ui, cx: &mut Ctx, totals: &Option<calc::Totals>, height: f32) {
        let is_order = self.doc.kind == DocKind::SupplierOrder;
        let purchase = self.doc.kind.is_purchase();
        // spunta "in arrivo" negli ordini fornitore, "impegnata" negli ordini clienti
        let show_flag = self.doc.kind.has_order_state();
        let mut height = height;
        if is_order {
            let stamp = cx.store.generation().wrapping_add(1);
            if self.doc.id != 0 && self.arrivals.0 != stamp {
                self.arrivals = (stamp, cx.store.linked_arrivals(self.doc.id).unwrap_or_default(), cx.store.order_progress(&[DocKind::SupplierOrder]).ok().and_then(|mut m| m.remove(&self.doc.id)));
            }
            self.order_summary(ui, cx);
            height -= 30.0;
        }
        let arrivals = self.arrivals.1.clone();
        let mut op: Option<(usize, LineOp)> = None;
        let mut changed = false;
        let n = self.doc.lines.len();
        let vats = self.vats.clone();
        // righe con la quantità cambiata, e quella di prima
        let mut requote: Vec<(usize, Decimal)> = Vec::new();
        // articolo scelto fra i proposti, o codice scritto (riga, con Invio)
        let mut picked_line: Option<(usize, Product)> = None;
        let mut typed: Option<(usize, bool)> = None;
        let mut focus = self.focus.take();
        if focus.is_some_and(|f| f.0 == usize::MAX) {
            focus = None;
            ui.memory_mut(|m| m.request_focus(quick_code_id()));
        }
        // Ctrl Invio: riga nuova senza lasciare la tastiera
        let free = ui.is_enabled() && ui.memory(|m| m.allows_interaction(ui.layer_id()));
        let new_line = free && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        // articoli delle righe: si rileggono quando cambiano le righe o l'archivio
        let ids: Vec<Option<i64>> = self.doc.lines.iter().map(|l| l.product_id).collect();
        let (products, _) = super::memo(ui.ctx(), "editor_righe", cx.store.generation(), ids.clone(), || ids.iter().map(|id| id.and_then(|id| cx.store.product(id).ok().flatten())).collect::<Vec<Option<Product>>>());
        // documenti senza effetto sul magazzino: si mostra la scelta come per un'uscita
        let effect = if self.doc.kind.stock_effect() == 0 { -1 } else { self.doc.kind.stock_effect() };
        let out_wh = cx.store.resolve_warehouse(&self.doc.warehouse).ok();
        // colonne facoltative: compaiono solo se servono
        let show_track = products.iter().flatten().any(|p| p.tracking != Tracking::None || !p.variants.is_empty());
        let show_wh = !self.doc.withholdings.is_empty();
        let show_pf = self.doc.pension_fund.is_some();
        let sale = self.doc.kind.is_sale() && !self.doc.kind.is_internal();
        let show_cost = sale && !self.cols.hide_cost;
        let show_net = !self.doc.kind.is_internal() && !self.cols.hide_net;
        let show_margin = sale && !self.cols.hide_margin;
        let blanks = 5 + show_track as usize + show_wh as usize + show_pf as usize + show_cost as usize + show_net as usize + if is_order { 2 } else { 0 } + show_flag as usize;
        // la descrizione prende quello che resta: quanto occupano le altre colonne si misura al
        // disegno precedente, perché dipende dagli importi; la prima volta si stima. Se non resta
        // abbastanza le altre si stringono un po' (gradino 1), poi le frecce entrano nel menu della
        // riga (gradino 2), e solo dopo l'elenco scorre di lato
        const MIN_DESC: [f32; 3] = [150.0, 150.0, 130.0];
        let key = (purchase, is_order, show_flag, show_track, show_wh, show_pf, show_cost, show_net, show_margin);
        let others_id = |step: usize| egui::Id::new(("doc_lines_others", key, step));
        let measure = |step: usize| ui.data(|d| d.get_temp::<f32>(others_id(step)));
        let natural = measure(0).unwrap_or_else(|| {
            let extra = [(purchase, 116.0), (is_order, 238.0), (show_flag && !is_order, 66.0), (show_track, 216.0), (show_wh, 36.0), (show_pf, 36.0), (show_cost, 92.0), (show_net, 82.0), (show_margin, 116.0)];
            730.0 + extra.iter().filter(|(on, _)| *on).map(|(_, w)| w).sum::<f32>()
        });
        let room = ui.available_width() - ui.spacing().scroll.allocated_width() - 8.0;
        let closer = measure(1).unwrap_or(natural - 90.0);
        let needed = [natural, closer, measure(2).unwrap_or(closer - 62.0)];
        let step = (0..3).find(|k| room - needed[*k] >= MIN_DESC[*k]).unwrap_or(2);
        let (tight, others) = (step > 0, needed[step]);
        let desc_w = (room - others).max(MIN_DESC[step]).floor();
        #[cfg(test)]
        if room - others < MIN_DESC[step] {
            super::grid::SIDEWAYS.with_borrow_mut(|v| v.push(ui.available_rect_before_wrap()));
        }
        let fit = |w: f32, small: f32| if tight { small } else { w };
        let (code_w, unit_w, cost_w, price_w, disc_w, vat_w) = (fit(90.0, 72.0), fit(36.0, 30.0), fit(80.0, 64.0), fit(90.0, 72.0), fit(70.0, 52.0), fit(70.0, 62.0));
        let mut price_mode: Option<bool> = None;
        let include_vat = self.doc.prices_include_vat;
        egui::ScrollArea::both().id_salt("lines_scroll").max_height(height).auto_shrink([false, false]).show(ui, |ui| {
            let area = ui.max_rect();
            // importi incolonnati a destra, come si leggono su carta
            fn number(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(text)).inner
            }
            let mut desc_col = desc_w;
            let grid = egui::Grid::new("lines").striped(true).num_columns(13).spacing([6.0, 3.0]).show(ui, |ui| {
                // nome, larghezza (la stessa dei campi: senza righe le colonne sono già al loro
                // posto) e se contiene numeri
                let mut heads: Vec<(&str, f32, bool)> = vec![("Cod.", code_w + 28.0, false)];
                if purchase {
                    heads.push(("Cod. prod. forn.", 110.0, false));
                }
                heads.push(("Descrizione", desc_w, false));
                if show_track {
                    heads.push(("Variante / lotto / serie", 0.0, false));
                }
                heads.push((if is_order { "Q.tà ordinata" } else { "Q.tà" }, 66.0, true));
                if is_order {
                    heads.extend([("Q.tà arrivata", 66.0, true), ("Da arrivare", 0.0, false)]);
                }
                heads.push(("U.M.", unit_w + 8.0, false));
                if show_cost {
                    heads.push(("Prezzo acq.", cost_w + 8.0, true));
                }
                heads.extend([("#prezzo", price_w + 8.0, true), ("Sconti %", disc_w + 8.0, false)]);
                if show_net {
                    heads.push(("Netto sc.", 62.0, true));
                }
                heads.push(("IVA", vat_w, false));
                if show_flag {
                    heads.push((if is_order { "In arrivo" } else { "Impegna" }, 0.0, false));
                }
                if show_wh {
                    heads.push(("Rit.", 0.0, false));
                }
                if show_pf {
                    heads.push(("Cassa", 0.0, false));
                }
                heads.push(("Importo", fit(74.0, 60.0), true));
                if show_margin {
                    heads.push(("Margine", fit(86.0, 60.0), true));
                }
                heads.push(("", 0.0, false));
                for (h, w, right) in heads {
                    let left = ui.cursor().left();
                    if h == "#prezzo" {
                        // come nell'intestazione "Prezzo netto": si sceglie netto o ivato
                        ui.scope(|ui| {
                            ui.visuals_mut().button_frame = false;
                            theme::menu(ui, RichText::new(format!("{} {}", if include_vat { "Prezzo ivato" } else { "Prezzo netto" }, icon::CARET_DOWN)).strong().color(ui.visuals().hyperlink_color), |ui| {
                                if ui.selectable_label(!include_vat, "Prezzo netto (IVA esclusa)").clicked() {
                                    price_mode = Some(false);
                                    ui.close_menu();
                                }
                                if ui.selectable_label(include_vat, "Prezzo ivato (IVA inclusa)").clicked() {
                                    price_mode = Some(true);
                                    ui.close_menu();
                                }
                            });
                        });
                    } else {
                        let side = if right { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
                        ui.with_layout(side, |ui| {
                            ui.set_min_width(w);
                            ui.label(RichText::new(h).strong());
                        });
                    }
                    if h == "Descrizione" {
                        desc_col = ui.cursor().left() - left;
                    }
                }
                ui.end_row();
                for i in 0..n {
                    let total = totals.as_ref().and_then(|t| t.lines.iter().find(|l| l.index == Some(i))).map(|l| l.total);
                    let l = &mut self.doc.lines[i];
                    if l.kind == LineKind::Text || l.kind == LineKind::Subtotal {
                        let sub = l.kind == LineKind::Subtotal;
                        ui.label(RichText::new(if sub { "subtotale" } else { "testo" }).small().color(GRAY));
                        if purchase {
                            ui.label("");
                        }
                        if ui.add_sized([desc_w, 20.0], egui::TextEdit::singleline(&mut l.description).hint_text(if sub { "Subtotale" } else { "" })).changed() {
                            changed = true;
                        }
                        for _ in 0..blanks {
                            ui.label("");
                        }
                        let st = totals.as_ref().and_then(|t| t.lines.iter().find(|x| x.index == Some(i))).and_then(|x| x.subtotal);
                        number(ui, theme::medium(st.map(eur).unwrap_or_default()));
                        if show_margin {
                            ui.label("");
                        }
                    } else if let Some(pct) = l.calc_percent {
                        ui.label(RichText::new("calcolata").small().color(GRAY));
                        if purchase {
                            ui.label("");
                        }
                        if ui.add_sized([desc_w, 20.0], egui::TextEdit::singleline(&mut l.description)).changed() {
                            changed = true;
                        }
                        if show_track {
                            ui.label(RichText::new(format!("{}% delle righe sopra", fmt_it_trim(pct, 0, 4))).small().color(GRAY));
                        }
                        let mut p = pct;
                        if widgets::dec_field(ui, ("pc", i), &mut p, 70.0, 4) {
                            l.calc_percent = Some(p);
                            changed = true;
                        }
                        if is_order {
                            ui.label("");
                            ui.label("");
                        }
                        ui.label("%");
                        if show_cost {
                            ui.label("");
                        }
                        ui.label("");
                        ui.label("");
                        if show_net {
                            ui.label("");
                        }
                        if widgets::vat_combo(ui, ("v", i), &mut l.vat, &vats, vat_w) {
                            changed = true;
                        }
                        if show_flag {
                            ui.label("");
                        }
                        if show_wh && ui.checkbox(&mut l.withholding, "").changed() {
                            changed = true;
                        }
                        if show_pf && ui.checkbox(&mut l.pension_fund, "").changed() {
                            changed = true;
                        }
                        number(ui, total.map(eur).unwrap_or_else(|| "-".into()));
                        if show_margin {
                            ui.label("");
                        }
                    } else {
                        let pid = l.product_id;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let id = egui::Id::new(("doc_line_code", i));
                            let (r, p) = widgets::product_field(ui, cx.store, id, &mut l.code, code_w, l.source_line_id.is_none(), purchase);
                            if focus == Some((i, Cell::Code)) {
                                r.request_focus();
                                r.scroll_to_me(None);
                            }
                            // il cursore c'è solo quando la finestra è in primo piano
                            #[cfg(any(test, feature = "strumenti-prova"))]
                            if self.typing && r.has_focus() {
                                self.typing = false;
                                widgets::product_field_typed(ui.ctx(), id);
                            }
                            if r.changed() {
                                changed = true;
                                ui.data_mut(|d| d.insert_temp(id, true));
                            }
                            if let Some(p) = p {
                                picked_line = Some((i, p));
                            } else if r.lost_focus() && ui.data_mut(|d| d.remove_temp::<bool>(id)).is_some() {
                                typed = Some((i, ui.input(|i| i.key_pressed(egui::Key::Enter))));
                            }
                            match pid {
                                Some(id) => {
                                    if r.double_clicked() {
                                        super::quick::open(ui.ctx(), super::quick::Ref::Product(id));
                                    }
                                    super::quick::info_button(ui, super::quick::Ref::Product(id));
                                }
                                None => ui.add_space(18.0),
                            }
                        });
                        if purchase && ui.add_sized([110.0, 20.0], egui::TextEdit::singleline(&mut l.supplier_code)).changed() {
                            changed = true;
                        }
                        let free_line = pid.is_none() && l.code.trim().is_empty() && l.source_line_id.is_none();
                        let (r, p) = widgets::product_field(ui, cx.store, egui::Id::new(("doc_line_desc", i)), &mut l.description, desc_w, free_line, purchase);
                        if r.changed() {
                            changed = true;
                        }
                        if let Some(p) = p {
                            picked_line = Some((i, p));
                        }
                        if let (Some(id), true) = (pid, r.double_clicked()) {
                            super::quick::open(ui.ctx(), super::quick::Ref::Product(id));
                        }
                        let incoming = effect * if l.qty.is_sign_negative() { -1 } else { 1 } > 0;
                        if show_track && super::tracking::cell(ui, cx.store, products[i].as_ref(), l, i, incoming, out_wh.as_deref(), tight) {
                            changed = true;
                        }
                        let qty_before = l.qty;
                        if focus == Some((i, Cell::Qty)) {
                            widgets::focus_dec_field(ui, ("q", i));
                        }
                        if widgets::dec_field(ui, ("q", i), &mut l.qty, 58.0, 4) {
                            changed = true;
                            requote.push((i, qty_before));
                        }
                        if is_order {
                            let linked = arrivals.get(&l.id).copied().unwrap_or_default();
                            let mut shown = linked + l.arrived_qty;
                            let edit = ui.scope(|ui| widgets::dec_field(ui, ("arr", i), &mut shown, 58.0, 4));
                            if edit.inner {
                                l.arrived_qty = (shown - linked).max(Decimal::ZERO);
                                changed = true;
                            }
                            edit.response.on_hover_text(if linked.is_zero() { "Pezzi arrivati. Il numero scritto qui non carica il magazzino: per caricarlo si crea l'Arrivo merce dall'ordine." } else { "Comprende i pezzi degli arrivi merce collegati all'ordine." });
                            let rest = l.qty - shown;
                            if rest <= Decimal::ZERO && !l.qty.is_zero() {
                                let extra = if rest < Decimal::ZERO { format!(" +{}", fmt_it_trim(-rest, 0, 3)) } else { String::new() };
                                ui.label(RichText::new(format!("{}{}", icon::CHECK, extra)).color(theme::POSITIVE)).on_hover_text("Riga arrivata");
                            } else {
                                ui.label(if shown.is_zero() { RichText::new(fmt_it_trim(rest, 0, 3)) } else { theme::bold(fmt_it_trim(rest, 0, 3)).color(ORANGE) });
                            }
                        }
                        if widgets::sized(ui, egui::TextEdit::singleline(&mut l.unit), unit_w).changed() {
                            changed = true;
                        }
                        if show_cost && widgets::money_field(ui, ("c", i), &mut l.unit_cost, cost_w, 4) {
                            changed = true;
                        }
                        if widgets::money_field(ui, ("p", i), &mut l.unit_price, price_w, 6) {
                            changed = true;
                            l.price_by_hand();
                        }
                        let disc_ok = calc::parse_discounts(&l.discounts).is_ok();
                        if widgets::sized(ui, egui::TextEdit::singleline(&mut l.discounts).text_color(if disc_ok { ui.visuals().text_color() } else { RED }), disc_w).changed() {
                            changed = true;
                            l.discount_by_hand();
                        }
                        if show_net {
                            let net = totals.as_ref().and_then(|t| t.lines.iter().find(|x| x.index == Some(i))).map(|x| x.unit_discounted);
                            number(ui, net.map(|n| fmt_it_trim(n.round_dp(4), 2, 4)).unwrap_or_else(|| "-".into()));
                        }
                        if widgets::vat_combo(ui, ("v", i), &mut l.vat, &vats, vat_w) {
                            changed = true;
                        }
                        if show_flag {
                            let mut on = !l.not_incoming;
                            if ui.checkbox(&mut on, "").on_hover_text(if is_order { "La riga conta nella quantità in arrivo del magazzino" } else { "La riga conta nella quantità impegnata del magazzino" }).changed() {
                                l.not_incoming = !on;
                                changed = true;
                            }
                        }
                        if show_wh && ui.checkbox(&mut l.withholding, "").changed() {
                            changed = true;
                        }
                        if show_pf && ui.checkbox(&mut l.pension_fund, "").changed() {
                            changed = true;
                        }
                        let r = number(ui, total.map(eur).unwrap_or_else(|| "-".into()));
                        if !l.price_note.is_empty() {
                            r.on_hover_text(format!("Prezzo: {}", l.price_note));
                        }
                        if show_margin {
                            match total.filter(|_| !l.unit_cost.is_zero()) {
                                Some(t) => {
                                    let m = t - l.unit_cost * l.qty;
                                    let pct = if t.is_zero() { Decimal::ZERO } else { (m / t * Decimal::ONE_HUNDRED).round_dp(1) };
                                    let color = if m < Decimal::ZERO { RED } else { ui.visuals().text_color() };
                                    // staccato dall'importo che ha accanto
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(format!("{} ({}%)", eur(m), fmt_it_trim(pct, 0, 1))).color(color));
                                        ui.add_space(if step == 2 { 0.0 } else { 10.0 });
                                    });
                                }
                                None => {
                                    number(ui, RichText::new("-").color(GRAY));
                                }
                            }
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        theme::menu(ui, icon::DOTS_THREE, |ui| {
                            let item = self.doc.lines[i].kind == LineKind::Item && self.doc.lines[i].calc_percent.is_none();
                            if item && ui.button(format!("{}  Calcola il prezzo dal totale...", icon::CALCULATOR)).clicked() {
                                ui.close_menu();
                                self.tools.reverse_line = Some((i, String::new(), true));
                            }
                            if item && self.doc.lines[i].product_id.is_some() {
                                if ui.button(format!("{}  Ultimi prezzi praticati...", icon::CLOCK_COUNTER_CLOCKWISE)).clicked() {
                                    ui.close_menu();
                                    let lp = match (self.doc.party_id, self.doc.lines[i].product_id) {
                                        (Some(party), Some(pid)) => cx.store.last_prices(party, pid, self.doc.kind.is_purchase(), 10).unwrap_or_default(),
                                        _ => vec![],
                                    };
                                    self.tools.last_prices = Some((i, lp));
                                }
                                if ui.button(format!("{}  Quantità a confezioni...", icon::PACKAGE)).clicked() {
                                    ui.close_menu();
                                    let t = self.doc.lines[i].packs.map(|p| openfatt_core::money::fmt_edit(p, 3)).unwrap_or_default();
                                    self.tools.packs = Some((i, t));
                                }
                            }
                            // un gruppo si copia e si sposta con i suoi componenti
                            let group = self.has_components(i);
                            for (what, ic, text, tip) in [
                                (LineOp::Gift, icon::GIFT, "Sconto merce (omaggio)", "Aggiunge la stessa merce con sconto del 100%"),
                                (LineOp::Duplicate, icon::COPY, if group { "Duplica il gruppo" } else { "Duplica la riga" }, ""),
                                (LineOp::Subtotal, icon::LIST_PLUS, "Inserisci un subtotale qui sotto", ""),
                                (LineOp::Up, icon::ARROW_UP, "Sposta su", ""),
                                (LineOp::Down, icon::ARROW_DOWN, "Sposta giù", ""),
                                (LineOp::Top, icon::ARROW_LINE_UP, "Sposta in cima", ""),
                                (LineOp::Bottom, icon::ARROW_LINE_DOWN, "Sposta in fondo", ""),
                            ] {
                                let there = match what {
                                    LineOp::Gift => item,
                                    // di solito hanno le loro frecce sulla riga
                                    LineOp::Up | LineOp::Down => step == 2 && self.can_move(i, what),
                                    LineOp::Top | LineOp::Bottom => self.can_move(i, what),
                                    _ => true,
                                };
                                if !there {
                                    continue;
                                }
                                let mut r = ui.button(format!("{}  {}", ic, text));
                                if !tip.is_empty() {
                                    r = r.on_hover_text(tip);
                                }
                                if r.clicked() {
                                    ui.close_menu();
                                    op = Some((i, what));
                                }
                            }
                        });
                        // la prima e l'ultima riga lasciano vuoto il posto della freccia che non hanno:
                        // i pulsanti restano uno sotto l'altro
                        for (what, ic) in [(LineOp::Up, "\u{E08E}"), (LineOp::Down, "\u{E03E}")] {
                            if step < 2 && ui.add_visible(self.can_move(i, what), egui::Button::new(ic).small()).clicked() {
                                op = Some((i, what));
                            }
                        }
                        if ui.small_button("\u{E4A6}").on_hover_text(if self.has_components(i) { "Elimina il gruppo con i suoi componenti" } else { "Elimina riga" }).clicked() {
                            op = Some((i, LineOp::Remove));
                        }
                    });
                    ui.end_row();
                }
            });
            // (le colonne sono larghe come al disegno precedente: anche quella della descrizione va
            // misurata, non presa da `desc_w`, altrimenti la correzione inseguirebbe se stessa)
            let measured = grid.response.rect.width() - desc_col;
            if (measured - others).abs() > 0.5 && n > 0 {
                ui.data_mut(|d| d.insert_temp(others_id(step), measured));
                ui.ctx().request_repaint();
            }
            if n == 0 {
                let free = egui::Rect::from_min_max(egui::pos2(area.left(), grid.response.rect.bottom()), area.max);
                super::grid::nothing_here(ui, free, "Ancora nessuna riga: qui sotto si aggiungono scrivendo (Ctrl Invio), scegliendo un articolo o leggendo il codice a barre");
            }
        });
        if let Some(m) = price_mode {
            self.set_price_mode(m);
        }
        for (i, before) in requote {
            self.qty_changed(cx.store, i, before);
        }
        if let Some((i, p)) = picked_line {
            self.set_line_product(cx, i, &openfatt_store::ScanHit { product: p, variant: String::new(), scan: None });
            self.focus = Some((i, Cell::Qty));
            changed = true;
        } else if let Some((i, enter)) = typed {
            self.code_typed(cx, i, enter);
        }
        if new_line {
            self.add_manual_line();
            changed = true;
        }
        if self.focus.is_some() {
            ui.ctx().request_repaint();
        }
        if let Some((i, what)) = op {
            self.line_op(i, what);
            changed = true;
        }

        // la scelta delle colonne si fa su una copia e si applica dopo la barra
        let mut line_cols = self.cols;
        let bar_top = ui.cursor().top();
        super::theme::split_row(ui, "editor:1620", |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.label(theme::muted("Aggiungi riga:"));
            if theme::ghost(ui, true, icon::PENCIL_LINE, "Manuale").on_hover_text("Riga nuova (Ctrl Invio). Scrivendo il codice di un articolo la riga si compila da sola; scrivendo la descrizione si propongono gli articoli").clicked() {
                self.add_manual_line();
                changed = true;
            }
            let search_id = ui.make_persistent_id("prod_search");
            let mut search: String = ui.data_mut(|d| d.get_temp(search_id)).unwrap_or_default();
            let mut picked: Option<Product> = None;
            egui::ComboBox::from_id_salt("add_product").width(150.0).height(400.0).selected_text(format!("{}  Prodotti", icon::PACKAGE)).show_ui(ui, |ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut search).hint_text("codice o descrizione"), 240.0).request_focus();
                for p in widgets::found_products(ui.ctx(), cx.store, "editor_prodotti", &search, 60).iter() {
                    if ui.selectable_label(false, format!("{}  {}  € {}", p.code, p.description, eur(p.price))).clicked() {
                        picked = Some(p.clone());
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(search_id, search));
            if let Some(p) = picked {
                self.pin_product(cx.msgs, &p);
                let lines = self.lines_for_product(cx.store, &p);
                self.doc.lines.extend(lines);
                changed = true;
            }
            let r = widgets::sized_as(ui, egui::TextEdit::singleline(&mut self.quick_code).id(quick_code_id()).hint_text("Cod. barre + Invio"), 120.0);
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.quick_code.trim().is_empty() {
                match cx.store.find_scanned(&self.quick_code) {
                    Ok(Some(hit)) => {
                        let p = hit.product.clone();
                        let variant = hit.variant.clone();
                        // stesso articolo e variante come ultima riga: si incrementa la quantità
                        // (non per le etichette a peso o prezzo e i GS1-128 con lotto o seriale)
                        let same = self.doc.lines.last().filter(|l| !hit.distinct_line() && l.product_id == Some(p.id) && l.variant == variant && p.tracking != Tracking::Serial && !l.never_from_lists()).map(|l| l.qty);
                        if let Some(before) = same {
                            let i = self.doc.lines.len() - 1;
                            self.doc.lines[i].qty += hit.qty(Decimal::ONE);
                            self.qty_changed(cx.store, i, before);
                        } else {
                            self.pin_product(cx.msgs, &p);
                            let lines = self.lines_for_hit(cx.store, &hit);
                            self.doc.lines.extend(lines);
                        }
                        changed = true;
                    }
                    _ => cx.msgs.warn(format!("Nessun articolo con codice '{}'", self.quick_code.trim())),
                }
                self.quick_code.clear();
                r.request_focus();
            }
            if !self.doc.kind.is_internal() && theme::ghost(ui, true, icon::PERCENT, "Calcolata").on_hover_text("Percentuale delle righe precedenti: trasporto, imballo...").clicked() {
                self.tools.percent = Some(("Spese di trasporto".into(), String::new()));
            }
            if theme::ghost(ui, true, icon::NOTE, "Nota").clicked() {
                self.doc.lines.push(DocLine { kind: LineKind::Text, ..Default::default() });
                changed = true;
            }
            theme::tool_menu(ui, icon::WRENCH, "Utilità", |ui| {
                if !self.doc.kind.is_internal() {
                    if ui.button(format!("{}  Subtotale", icon::LIST_PLUS)).clicked() {
                        ui.close_menu();
                        self.doc.lines.push(DocLine { kind: LineKind::Subtotal, ..Default::default() });
                        changed = true;
                    }
                    if ui.button(format!("{}  Porta il totale a...", icon::CALCULATOR)).clicked() {
                        ui.close_menu();
                        self.tools.target_total = Some(String::new());
                    }
                }
                if self.doc.lines.iter().any(|l| l.product_id.is_some()) && ui.button(format!("{}  Prezzi da listino", icon::TAG)).on_hover_text("Riporta al listino anche i prezzi e gli sconti scritti a mano").clicked() {
                    ui.close_menu();
                    let (n, _) = self.reprice_all(cx.store, true);
                    cx.msgs.ok(format!("Prezzi ricalcolati su {}", widgets::count(n, "riga", "righe")));
                    changed = true;
                }
                if ui.button(format!("{}  Copia righe da...", icon::COPY)).clicked() {
                    ui.close_menu();
                    self.tools.copy = Some(Default::default());
                }
            });
            }, |ui| {
                theme::tool_menu(ui, icon::COLUMNS, "Colonne", |ui| {
                    let mut c = !line_cols.hide_cost;
                    let mut n = !line_cols.hide_net;
                    let mut m = !line_cols.hide_margin;
                    ui.checkbox(&mut c, "Prezzo di acquisto");
                    ui.checkbox(&mut n, "Prezzo netto scontato");
                    ui.checkbox(&mut m, "Margine");
                    line_cols = LineCols { hide_cost: !c, hide_net: !n, hide_margin: !m };
                });
            });
        let bar = ui.cursor().top() - bar_top;
        ui.data_mut(|d| d.insert_temp(line_bar_id(), bar));
        if line_cols != self.cols {
            self.cols = line_cols;
            let _ = cx.store.set_setting("doc_line_columns", &self.cols);
        }
        if changed {
            self.dirty = true;
            if self.doc.lines.iter().any(|l| l.vat.split) {
                self.doc.vat_liability = "S".into();
            }
        }
    }

    /// Riepilogo dell'ordine fornitore sopra le righe: pezzi e arrivi collegati.
    fn order_summary(&self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let items = self.doc.lines.iter().filter(|l| l.kind == LineKind::Item && l.calc_percent.is_none());
        let (mut ordered, mut arrived, mut missing, mut amount) = (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
        for l in items {
            let a = self.arrivals.1.get(&l.id).copied().unwrap_or_default() + l.arrived_qty;
            ordered += l.qty;
            arrived += a;
            missing += (l.qty - a).max(Decimal::ZERO);
            amount += a.min(l.qty) * calc::apply_cascade(l.unit_price, &calc::parse_discounts(&l.discounts).unwrap_or_default());
        }
        egui::Frame::new().fill(theme::tint().tint).corner_radius(4).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let stat = |ui: &mut egui::Ui, t: &str, v: String, c: egui::Color32| {
                    ui.label(theme::muted(t));
                    ui.label(theme::bold(v).color(c));
                    ui.add_space(12.0);
                };
                stat(ui, "Pezzi ordinati", fmt_it_trim(ordered, 0, 3), theme::INK);
                stat(ui, "Arrivati", fmt_it_trim(arrived, 0, 3), theme::POSITIVE);
                stat(ui, "Da arrivare", fmt_it_trim(missing, 0, 3), if missing.is_zero() { theme::INK } else { ORANGE });
                stat(ui, "Valore arrivato", format!("€ {}", eur(amount.round_dp(2))), theme::INK);
                if let Some(d) = self.doc.expected_date {
                    let late = d < chrono::Local::now().date_naive() && !missing.is_zero();
                    stat(ui, "Consegna prevista", d.format("%d/%m/%Y").to_string(), if late { RED } else { theme::INK });
                }
                if let Some(p) = &self.arrivals.2 {
                    for (id, t) in &p.targets {
                        if ui.link(t).clicked() {
                            cx.nav.push(Nav::OpenDocument(*id));
                        }
                    }
                }
            });
        });
    }

    fn fiscal_section(&mut self, ui: &mut egui::Ui, store: &openfatt_store::Store) {
        let mut changed = false;
        let excluded = self.doc.split_excluded();
        // situazione del massimale Enasarco del preponente (si rilegge se cambiano
        // soggetto, anno o archivio)
        let has_ena = self.doc.withholdings.iter().any(|w| w.kind == "RT04");
        if has_ena && self.doc.kind.is_sale() {
            let key = (self.doc.party_id, chrono::Datelike::year(&self.doc.date), store.generation());
            if self.enasarco.as_ref().map(|(k, _)| *k != key).unwrap_or(true) {
                if let Some(pid) = self.doc.party_id {
                    if let Ok(u) = store.enasarco_usage(pid, key.1, (self.doc.id != 0).then_some(self.doc.id)) {
                        self.enasarco = Some((key, u));
                    }
                }
            }
        }
        if self.regime == openfatt_store::Regime::Flat && self.doc.kind.is_sale() {
            ui.label(RichText::new("Regime forfettario: righe senza IVA (N2.2), bollo automatico oltre 77,47 €, nessuna ritenuta d'acconto.").color(GRAY));
        } else if self.regime == openfatt_store::Regime::CashVat && self.doc.vat_liability == "D" {
            ui.label(RichText::new("IVA per cassa: esigibilità differita, la dicitura dell'art. 32-bis è nella causale.").color(GRAY));
        }
        if self.doc.party.is_pa && excluded {
            ui.label(RichText::new("Compenso con ritenuta d'acconto: niente scissione dei pagamenti, l'ente paga anche l'IVA (art. 17-ter, comma 1-sexies, DPR 633/72).").color(GRAY));
        }
        egui::CollapsingHeader::new("Ritenute, cassa previdenziale e bollo").default_open(self.doc.pension_fund.is_some() || !self.doc.withholdings.is_empty()).show(ui, |ui| {
            // cassa
            let mut has_pf = self.doc.pension_fund.is_some();
            if ui.checkbox(&mut has_pf, "Contributo cassa previdenziale / rivalsa INPS").changed() {
                self.doc.pension_fund = if has_pf { Some(PensionFund { vat: self.default_vat(), ..Default::default() }) } else { None };
                for l in self.doc.lines.iter_mut() {
                    l.pension_fund = has_pf;
                }
                changed = true;
            }
            let vats = self.vats.clone();
            if let Some(pf) = &mut self.doc.pension_fund {
                ui.horizontal(|ui| {
                    ui.label("Cassa");
                    changed |= widgets::code_combo(ui, "pf_kind", &mut pf.kind, codes::TIPO_CASSA, 280.0, false);
                    ui.label("Aliquota %");
                    changed |= widgets::dec_field(ui, "pf_rate", &mut pf.rate, 60.0, 2);
                    ui.label("IVA sul contributo");
                    changed |= widgets::vat_combo(ui, "pf_vat", &mut pf.vat, &vats, 90.0);
                    changed |= ui.checkbox(&mut pf.subject_to_withholding, "soggetto a ritenuta").changed();
                });
            }
            ui.separator();
            // ritenute
            let mut remove = None;
            for (i, w) in self.doc.withholdings.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label("Ritenuta");
                    changed |= widgets::code_combo(ui, &format!("w_kind{}", i), &mut w.kind, codes::TIPO_RITENUTA, 220.0, false);
                    ui.label("Aliquota %");
                    changed |= widgets::dec_field(ui, ("w_rate", i), &mut w.rate, 60.0, 2);
                    ui.label("sul % dell'imponibile");
                    changed |= widgets::dec_field(ui, ("w_base", i), &mut w.base_percent, 60.0, 2);
                    ui.label("Causale");
                    changed |= widgets::code_combo(ui, &format!("w_caus{}", i), &mut w.payment_reason, codes::CAUSALE_PAGAMENTO, 260.0, false);
                    if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                        remove = Some(i);
                    }
                });
                if w.kind == "RT04" {
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        match &self.enasarco {
                            Some((_, u)) => {
                                let text = match (u.cap, u.residual) {
                                    (Some(cap), Some(res)) => format!("Massimale Enasarco {}: € {} · già assoggettati € {} · residuo € {}{}", u.year, eur(cap), eur(u.used), eur(res), if u.year_known { "" } else { " (valori dell'anno precedente: aggiornarli in Strumenti > Registri e liquidazione IVA > Ritenute)" }),
                                    _ => "Enasarco senza massimale (società di capitali)".to_string(),
                                };
                                ui.label(RichText::new(text).color(if u.year_known { GRAY } else { ORANGE }));
                                if w.max_base != u.residual && ui.small_button("Usa il residuo").on_hover_text("Limita l'imponibile del contributo al residuo del massimale").clicked() {
                                    w.max_base = u.residual;
                                    changed = true;
                                }
                            }
                            None => {
                                ui.label(RichText::new("Scegliere il preponente per il massimale").color(GRAY));
                            }
                        }
                    });
                }
            }
            if let Some(i) = remove {
                self.doc.withholdings.remove(i);
                changed = true;
            }
            ui.horizontal(|ui| {
                let mut add: Vec<Withholding> = Vec::new();
                if self.doc.withholdings.len() < 3 && theme::button(ui, icon::PLUS, "Ritenuta d'acconto").clicked() {
                    add.push(Withholding::default());
                }
                if self.doc.kind.is_sale() && !self.doc.withholdings.iter().any(|w| w.kind == "RT04") && theme::button(ui, icon::PLUS, "Contributo Enasarco").on_hover_text("Agente di commercio: contributo a carico dell'agente trattenuto dal preponente, entro il massimale annuo").clicked() {
                    match store.enasarco_withholding(self.doc.party_id, self.doc.date, (self.doc.id != 0).then_some(self.doc.id)) {
                        Ok(w) => add.push(w),
                        Err(_) => add.push(Withholding { kind: "RT04".into(), rate: Decimal::new(85, 1), payment_reason: "Q".into(), ..Default::default() }),
                    }
                }
                if !add.is_empty() {
                    self.doc.withholdings.extend(add);
                    for l in self.doc.lines.iter_mut().filter(|l| l.kind == LineKind::Item) {
                        l.withholding = true;
                    }
                    self.enasarco = None;
                    changed = true;
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Imposta di bollo");
                egui::ComboBox::from_id_salt("stamp_mode")
                    .selected_text(match self.doc.stamp.mode {
                        StampMode::Auto => "Automatica (oltre 77,47 € esenti)",
                        StampMode::Yes => "Sempre",
                        StampMode::No => "Mai",
                    })
                    .show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut self.doc.stamp.mode, StampMode::Auto, "Automatica (oltre 77,47 € esenti)").changed();
                        changed |= ui.selectable_value(&mut self.doc.stamp.mode, StampMode::Yes, "Sempre").changed();
                        changed |= ui.selectable_value(&mut self.doc.stamp.mode, StampMode::No, "Mai").changed();
                    });
                ui.label("Importo");
                changed |= widgets::money_field(ui, "stamp_amount", &mut self.doc.stamp.amount, 60.0, 2);
                changed |= ui.checkbox(&mut self.doc.stamp.charge_to_customer, "addebita al cliente").changed();
            });
        });
        if changed {
            // mettendo o togliendo la ritenuta d'acconto cambia anche la scissione con la PA
            if self.doc.split_excluded() != excluded {
                openfatt_store::propose_split(self.regime, &mut self.doc, &self.vats);
            }
            self.dirty = true;
        }
    }

    /// Pulsante per aprire la pagina di tracciamento del corriere (anche a documento emesso).
    fn tracking_row(&self, ui: &mut egui::Ui, carriers: &[openfatt_core::model::Carrier]) {
        let Some(t) = self.doc.transport.as_ref() else { return };
        if t.tracking.trim().is_empty() || t.carrier.trim().is_empty() {
            return;
        }
        let name = t.carrier.trim().to_lowercase();
        let link = carriers.iter().find(|c| c.name.to_lowercase() == name).and_then(|c| c.tracking_link(&t.tracking));
        ui.add_space(6.0);
        ui.horizontal(|ui| match link {
            Some(url) => {
                if ui.button(format!("{}  Traccia la spedizione", icon::TRUCK)).on_hover_text(&url).clicked() {
                    services::open_path(std::path::Path::new(&url));
                }
            }
            None => {
                ui.label(RichText::new("Per tracciare la spedizione da qui, indicare l'indirizzo di tracciamento del vettore in Opzioni > Vettori.").small().color(super::widgets::GRAY));
            }
        });
    }

    fn transport_section(&mut self, ui: &mut egui::Ui, carriers: &[openfatt_core::model::Carrier]) {
        if !self.doc.kind.has_transport() {
            return;
        }
        let mut changed = false;
        egui::CollapsingHeader::new("Trasporto").default_open(true).show(ui, |ui| {
            let t = self.doc.transport.get_or_insert_with(Transport::default);
            // a finestra stretta si stringono i menu, non i campi dell'ultima colonna
            let tight = ui.available_width() < 820.0;
            egui::Grid::new("transport").num_columns(6).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Causale");
                egui::ComboBox::from_id_salt("tr_reason").width(if tight { 140.0 } else { 180.0 }).selected_text(if t.reason.is_empty() { "-" } else { t.reason.as_str() }).show_ui(ui, |ui| {
                    for r in ["Vendita", "Reso", "Conto visione", "Conto lavorazione", "Riparazione", "Omaggio", "Trasferimento"] {
                        changed |= ui.selectable_value(&mut t.reason, r.to_string(), r).changed();
                    }
                });
                ui.label("A cura del");
                egui::ComboBox::from_id_salt("tr_by").width(if tight { 110.0 } else { 140.0 }).selected_text(if t.by.is_empty() { "-" } else { t.by.as_str() }).show_ui(ui, |ui| {
                    for r in ["Mittente", "Destinatario", "Vettore"] {
                        changed |= ui.selectable_value(&mut t.by, r.to_string(), r).changed();
                    }
                });
                ui.label("Vettore");
                ui.horizontal(|ui| {
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut t.carrier), 170.0).changed();
                    if !carriers.is_empty() {
                        egui::ComboBox::from_id_salt("tr_carrier").width(24.0).selected_text("").show_ui(ui, |ui| {
                            for c in carriers {
                                if ui.selectable_label(t.carrier == c.name, &c.name).clicked() {
                                    t.carrier = c.name.clone();
                                    t.carrier_vat = c.vat_number.clone();
                                    t.carrier_tax_code = c.tax_code.clone();
                                    if t.by.is_empty() {
                                        t.by = "Vettore".into();
                                    }
                                    changed = true;
                                }
                            }
                        })
                        .response
                        .on_hover_text("Scegli dall'anagrafica dei vettori (Opzioni > Vettori)");
                    }
                });
                ui.end_row();
                ui.label("P.IVA vettore");
                changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut t.carrier_vat), 140.0).on_hover_text("Con la partita IVA il vettore va anche nella fattura elettronica accompagnatoria").changed();
                ui.label("C.F. vettore");
                changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut t.carrier_tax_code), 140.0).changed();
                ui.label("");
                ui.label("");
                ui.end_row();
                ui.label("Colli");
                let mut colli = t.packages.map(Decimal::from).unwrap_or_default();
                if widgets::dec_field(ui, "colli", &mut colli, 60.0, 0) {
                    t.packages = rust_decimal::prelude::ToPrimitive::to_u32(&colli).filter(|n| *n > 0);
                    changed = true;
                }
                ui.label("Aspetto beni");
                changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut t.appearance), 140.0).changed();
                ui.label("Porto");
                changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut t.port).hint_text("franco / assegnato"), 134.0).changed();
                ui.end_row();
                ui.label("Peso lordo kg");
                let mut w = t.gross_weight.unwrap_or_default();
                if widgets::dec_field(ui, "peso", &mut w, 70.0, 3) {
                    t.gross_weight = if w.is_zero() { None } else { Some(w) };
                    changed = true;
                }
                ui.label("Inizio trasporto");
                let mut d = t.start.map(|x| x.date());
                widgets::opt_date_field(ui, "tr_start", &mut d);
                let nd = d.map(|x| x.and_hms_opt(8, 0, 0).unwrap());
                if nd.map(|x| x.date()) != t.start.map(|x| x.date()) {
                    t.start = nd;
                    changed = true;
                }
                ui.label("N. spedizione");
                changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut t.tracking).hint_text("lettera di vettura"), 140.0).on_hover_text("Numero assegnato dal corriere: va in stampa e sull'etichetta").changed();
                ui.end_row();
            });
        });
        if changed {
            self.dirty = true;
        }
    }

    fn refs_section(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        egui::CollapsingHeader::new("Riferimenti (ordine, contratto, CIG/CUP, fattura collegata)").default_open(!self.doc.related.is_empty() || self.doc.kind.is_credit()).show(ui, |ui| {
            let mut remove = None;
            for (i, r) in self.doc.related.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt(("rel_kind", i)).width(120.0).selected_text(r.kind.clone()).show_ui(ui, |ui| {
                        for k in ["ORDINE", "CONTRATTO", "CONVENZIONE", "RICEZIONE", "FATTURA"] {
                            changed |= ui.selectable_value(&mut r.kind, k.to_string(), k).changed();
                        }
                    });
                    ui.label("N.");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut r.number), 110.0).changed();
                    ui.label("Data");
                    let before = r.date;
                    widgets::opt_date_field(ui, &format!("rel_date{}", i), &mut r.date);
                    changed |= before != r.date;
                    ui.label("CIG");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut r.cig), 110.0).changed();
                    ui.label("CUP");
                    changed |= widgets::sized(ui, egui::TextEdit::singleline(&mut r.cup), 130.0).changed();
                    if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                self.doc.related.remove(i);
                changed = true;
            }
            ui.horizontal(|ui| {
                if theme::button(ui, icon::PLUS, "Riferimento").clicked() {
                    self.doc.related.push(RelatedDoc { kind: if self.doc.kind.is_credit() { "FATTURA".into() } else { "ORDINE".into() }, ..Default::default() });
                    changed = true;
                }
                if !openfatt_store::creditable_kinds(self.doc.kind).is_empty() && ui.button(format!("{} Scegli la fattura stornata...", icon::ARROW_U_UP_LEFT)).clicked() {
                    self.tools.credit = Some(Default::default());
                }
                if openfatt_store::can_deduct_down_payments(self.doc.kind) && ui.button(format!("{} Fatture d'acconto da detrarre...", icon::MINUS_CIRCLE)).clicked() {
                    self.tools.down = Some(Default::default());
                }
            });
        });
        if changed {
            self.dirty = true;
        }
    }

    fn totals_panel(&self, ui: &mut egui::Ui, cx: &mut Ctx, totals: &Result<calc::Totals, calc::CalcError>) {
        theme::card_frame().show(ui, |ui| ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::medium("Totali").size(16.0));
            ui.add_space(6.0);
            match totals {
                Err(e) => {
                    ui.label(RichText::new(format!("\u{E4E0} {}", e)).color(RED));
                }
                Ok(t) => {
                    egui::Grid::new("tot").num_columns(3).spacing([20.0, 4.0]).show(ui, |ui| {
                        for r in &t.vat_rows {
                            let label = match &r.natura {
                                Some(n) => format!("Imponibile {}", n),
                                None => format!("Imponibile {}%", fmt_it_trim(r.rate, 0, 2)),
                            };
                            ui.label(label);
                            widgets::right(ui, eur(r.taxable));
                            ui.end_row();
                            if !r.rate.is_zero() {
                                ui.label(format!("IVA {}%{}", fmt_it_trim(r.rate, 0, 2), if r.liability == "S" { " (scissione)" } else { "" }));
                                widgets::right(ui, eur(r.tax));
                                ui.end_row();
                            }
                        }
                        if let Some(pf) = &t.pension_fund {
                            ui.label(RichText::new(format!("di cui {} {}%", codes::pension_name(&pf.kind), fmt_it_trim(pf.rate, 0, 2))).color(GRAY));
                            widgets::right(ui, RichText::new(eur(pf.amount)).color(GRAY));
                            ui.end_row();
                        }
                        if let Some(s) = t.stamp {
                            ui.label(RichText::new(if t.stamp_charged { "Bollo (addebitato)" } else { "Bollo virtuale" }).color(GRAY));
                            widgets::right(ui, RichText::new(eur(s)).color(GRAY));
                            ui.end_row();
                        }
                        ui.label(theme::medium("Totale documento"));
                        widgets::right(ui, theme::bold(format!("{} {}", if self.doc.is_foreign_currency() { self.doc.currency_code() } else { "€" }, eur(t.total))).size(24.0));
                        ui.end_row();
                        for w in &t.withholdings {
                            ui.label(format!("{} {}% su {}", codes::withholding_name(&w.kind), fmt_it_trim(w.rate, 0, 2), eur(w.base)));
                            widgets::right(ui, format!("-{}", eur(w.amount)));
                            ui.end_row();
                        }
                        if self.doc.is_foreign_currency() {
                            ui.label(RichText::new("Controvalore in euro").color(GRAY));
                            widgets::right(ui, RichText::new(format!("€ {}", eur(self.doc.to_eur(t.total)))).color(GRAY));
                            ui.end_row();
                        }
                        if t.net_to_pay != t.total {
                            ui.label(theme::medium("Netto a pagare"));
                            widgets::right(ui, theme::bold(format!("€ {}", eur(t.net_to_pay))));
                            ui.end_row();
                        }
                    });
                    for w in &t.warnings {
                        ui.label(RichText::new(format!("\u{E4E0} {}", w)).color(ORANGE).small());
                    }
                    if self.doc.kind.is_sale() {
                        let (rev, cost, _) = self.margin_totals(t);
                        if !cost.is_zero() {
                            ui.label(RichText::new(format!("Margine € {}", eur(rev - cost))).small().color(GRAY));
                        }
                    }
                }
            }
            if !self.doc.due_dates.is_empty() {
                ui.add_space(6.0);
                theme::rule(ui);
                ui.add_space(6.0);
                ui.label(theme::medium("Scadenze"));
                for d in &self.doc.due_dates {
                    ui.horizontal(|ui| {
                        ui.label(format!("{}  € {}  {}", d.date.format("%d/%m/%Y"), eur(d.amount), codes::describe(codes::MODALITA_PAGAMENTO, &d.mp_code)));
                        if d.is_paid() {
                            theme::pill(ui, "pagata", Tone::Positive);
                        } else if !d.paid.is_zero() {
                            theme::pill(ui, &format!("acconto € {} · resta € {}", eur(d.paid), eur(d.residual())), Tone::Warning);
                        }
                    });
                }
                // incassi e pagamenti registrati sul documento (anche cumulativi con altri)
                if self.doc.id != 0 && self.doc.due_dates.iter().any(|d| !d.paid.is_zero()) {
                    let doc_id = self.doc.id;
                    let (payments, _) = super::memo(ui.ctx(), "editor_payments", cx.store.generation(), doc_id, || cx.store.payments_of_document(doc_id).unwrap_or_default());
                    if !payments.is_empty() {
                        ui.add_space(4.0);
                        ui.label(theme::medium(if self.doc.kind.is_purchase() != self.doc.kind.is_credit() { "Pagamenti registrati" } else { "Incassi registrati" }));
                        for p in payments.iter() {
                            let here: Decimal = p.lines.iter().filter(|l| l.document_id == doc_id).map(|l| l.amount).sum();
                            let r = ui.label(format!("{}  € {}  {}", p.date.format("%d/%m/%Y"), eur(here), p.method_text()));
                            if p.lines.len() > 1 {
                                r.on_hover_text(format!("Registrazione di € {} su {} documenti", eur(p.total), p.lines.len()));
                            }
                        }
                    }
                }
            } else if let (Some(pid), Ok(t)) = (self.doc.payment_id, totals) {
                if self.doc.kind.has_due_dates() {
                    if let Some(p) = self.payments.iter().find(|p| p.id == pid) {
                        ui.separator();
                        ui.label(RichText::new("Scadenze previste").strong());
                        for d in calc::due_dates(self.doc.date, t.net_to_pay, p) {
                            ui.label(RichText::new(format!("{}  € {}", d.date.format("%d/%m/%Y"), eur(d.amount))).color(GRAY));
                        }
                    }
                }
            }
        }));
    }

    /// Il documento può ricevere incassi o pagamenti: emesso, salvato, con scadenze.
    fn payable(&self) -> bool {
        self.doc.id != 0 && self.doc.kind.has_due_dates() && self.doc.status == DocStatus::Issued && !self.doc.due_dates.is_empty()
    }

    /// Clienti incassano, fornitori si pagano (le note di credito al contrario).
    fn receivable(&self) -> bool {
        self.doc.kind.is_sale() != self.doc.kind.is_credit()
    }

    /// Apre la finestra di incasso sulle scadenze aperte del documento: `full` le salda,
    /// altrimenti si scrive l'acconto ricevuto.
    fn open_payment(&mut self, cx: &mut Ctx, full: bool) {
        self.start_payment(cx.store, cx.msgs, full);
    }

    /// Rimborso di una nota di credito (denaro restituito al cliente o dal fornitore).
    fn open_refund(&mut self, cx: &mut Ctx) {
        let dues: Vec<i64> = cx.store.dues_of_document(self.doc.id).unwrap_or_default().into_iter().filter(|d| d.residual() > Decimal::ZERO).map(|d| d.id).collect();
        if !dues.is_empty() {
            let party = self.doc.party.display_name();
            self.pay = Some(super::payments::PayForm::for_party(cx.store, self.doc.party_id, &party, self.receivable(), &dues));
        }
    }

    /// Mostra la scheda Pagamento e apre la finestra di incasso (anche da fuori: scheda del
    /// cliente, collegamenti).
    pub fn start_payment(&mut self, store: &openfatt_store::Store, msgs: &mut super::Msgs, full: bool) {
        self.tab = DocTab::Payment;
        if !self.can_pay {
            msgs.warn("Per registrare incassi serve il permesso sulla Contabilità".to_string());
            return;
        }
        if self.doc.status != DocStatus::Issued {
            msgs.warn("Il documento è in bozza: emetterlo prima di registrare incassi".to_string());
            return;
        }
        let open: Vec<openfatt_store::DueRow> = store.dues_of_document(self.doc.id).unwrap_or_default().into_iter().filter(|d| d.residual() > Decimal::ZERO).collect();
        if open.is_empty() {
            msgs.warn(if self.doc.kind.is_credit() { "La nota di credito è già compensata o rimborsata" } else { "Il documento è già saldato" }.to_string());
            return;
        }
        if self.doc.kind.is_credit() && full {
            self.pay_comp = Some(super::payments::CompForm::new(store, open[0].clone(), &[]));
            return;
        }
        let dues: Vec<i64> = open.iter().map(|d| d.id).collect();
        let party = self.doc.party.display_name();
        let r = self.receivable();
        self.pay = Some(if full {
            super::payments::PayForm::for_party(store, self.doc.party_id, &party, r, &dues)
        } else {
            super::payments::PayForm::deposit(store, self.doc.party_id, &party, r, &dues)
        });
    }

    /// Fattura d'acconto su questo preventivo o ordine: percentuale o importo dell'imponibile.
    fn down_payment_window(&mut self, ctx: &egui::Context, cx: &mut Ctx) {
        let Some((value, percent)) = self.tools.down_payment.as_mut() else { return };
        let mut close = false;
        let base = calc::compute(&self.doc).map(|t| t.taxable).unwrap_or_default();
        crate::ui::theme::window(format!("{}  Fattura d'acconto", icon::HAND_COINS)).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(RichText::new(format!("Acconto su {} n. {} del {} (imponibile € {}). La riga sarà \"Acconto su {} n. {} del {}\", divisa per aliquota; nella fattura di saldo l'acconto si detrae da solo.", self.doc.kind.label().to_lowercase(), self.doc.number_label(), self.doc.date.format("%d/%m/%Y"), eur(base), self.doc.kind.label().to_lowercase(), self.doc.number_label(), self.doc.date.format("%d/%m/%Y"))).color(GRAY));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                theme::choice(ui, percent, true, "Percentuale");
                theme::choice(ui, percent, false, "Importo (imponibile)");
            });
            let parsed = openfatt_core::money::parse_dec(value);
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(value), 90.0);
                ui.label(if *percent { "%" } else { "€" });
                if let Some(v) = parsed {
                    let amount = if *percent { openfatt_core::money::round2(base * v / Decimal::ONE_HUNDRED) } else { v };
                    ui.label(RichText::new(format!("= € {} di imponibile", eur(amount))).color(GRAY));
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if theme::primary_enabled(ui, parsed.is_some_and(|v| v > Decimal::ZERO), icon::CHECK, "Crea la fattura d'acconto").clicked() {
                    if let Some(v) = parsed {
                        if let Some(d) = cx.msgs.check(cx.store.down_payment_from(self.doc.id, v, *percent), "") {
                            cx.msgs.ok(format!("Nuova fattura d'acconto su {} {}", self.doc.kind.label().to_lowercase(), self.doc.number_label()));
                            cx.nav.push(Nav::OpenDocument(d.id));
                            close = true;
                        }
                    }
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.tools.down_payment = None;
        }
    }

    /// Finestre di incasso e storico; quando i pagamenti cambiano si aggiornano le scadenze
    /// mostrate dal documento.
    fn payment_windows(&mut self, ctx: &egui::Context, cx: &mut Ctx) {
        let before = cx.store.generation();
        if let Some(c) = &mut self.pay_comp {
            if super::payments::comp_window(ctx, cx, c) {
                self.pay_comp = None;
            }
        }
        if let Some(f) = &mut self.pay {
            let gen = cx.store.generation();
            let (accounts, _) = super::memo(ctx, "accounts", gen, (), || cx.store.accounts().unwrap_or_default());
            let parties = vec![(self.doc.party_id, self.doc.party.display_name())];
            if super::payments::form_window(ctx, cx, f, &accounts, &parties) {
                self.pay = None;
            }
        }
        if let Some(h) = &mut self.pay_history {
            if super::payments::history_window(ctx, cx, h) {
                self.pay_history = None;
            }
        }
        if cx.store.generation() != before && self.doc.id != 0 {
            if let Ok(rows) = cx.store.dues_of_document(self.doc.id) {
                self.doc.due_dates = rows
                    .iter()
                    .map(|d| DueDate { id: d.id, date: d.date, amount: d.amount, mp_code: d.mp_code.clone(), paid: d.paid, writeoff: d.writeoff, paid_date: d.paid_date })
                    .collect();
            }
        }
    }

    /// Stato del pagamento del documento con i comandi per saldarlo o registrare un acconto.
    fn payment_status(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        if !self.doc.kind.has_due_dates() || self.doc.id == 0 {
            return;
        }
        let r = self.receivable();
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let credit = self.doc.kind.is_credit();
                ui.label(theme::medium(if credit { "Nota di credito: compensazione o rimborso" } else if r { "Stato dell'incasso" } else { "Stato del pagamento" }).size(16.0));
                let amount: Decimal = self.doc.due_dates.iter().map(|d| d.amount).sum();
                let paid: Decimal = self.doc.due_dates.iter().map(|d| d.paid).sum();
                let left: Decimal = self.doc.due_dates.iter().map(|d| d.residual()).sum();
                if self.doc.due_dates.is_empty() {
                } else if credit && left <= Decimal::ZERO {
                    theme::pill(ui, "Chiusa (compensata o rimborsata)", Tone::Positive);
                } else if credit {
                    theme::pill(ui, &format!("Da compensare € {}", eur(left)), Tone::Warning);
                } else if left <= Decimal::ZERO {
                    theme::pill(ui, if r { "Incassata" } else { "Pagata" }, Tone::Positive);
                } else if !paid.is_zero() {
                    theme::pill(ui, &format!("Acconto € {} · resta € {}", eur(paid), eur(left)), Tone::Warning);
                } else {
                    theme::pill(ui, &format!("{} € {}", if r { "Da incassare" } else { "Da pagare" }, eur(amount)), Tone::Neutral);
                }
            });
            ui.add_space(6.0);
            if self.doc.status != DocStatus::Issued {
                ui.label(theme::muted("Il documento è in bozza: emetterlo per registrare incassi e acconti."));
                return;
            }
            if self.doc.due_dates.is_empty() {
                ui.label(theme::muted("Nessuna scadenza: indicare il cliente e il pagamento, poi salvare."));
                return;
            }
            // rate del documento
            let mut history = None;
            egui::Grid::new("doc_pay_rows").num_columns(6).spacing([14.0, 6.0]).show(ui, |ui| {
                widgets::heads(ui, &["Scadenza", ">Importo", if r { ">Incassato" } else { ">Pagato" }, ">Resta", "", ""]);
                let today = chrono::Local::now().date_naive();
                for d in &self.doc.due_dates {
                    let late = !d.is_paid() && d.date < today;
                    ui.label(RichText::new(d.date.format("%d/%m/%Y").to_string()).color(if late { theme::NEGATIVE } else { theme::INK }));
                    widgets::right(ui, format!("€ {}", eur(d.amount)));
                    widgets::right(ui, format!("€ {}", eur(d.paid)));
                    widgets::right(ui, theme::medium(format!("€ {}", eur(d.residual()))));
                    if d.is_paid() {
                        theme::pill(ui, if d.writeoff.is_zero() { "saldata" } else { "saldata con abbuono" }, Tone::Positive);
                    } else if !d.paid.is_zero() {
                        theme::pill(ui, "acconto", Tone::Warning);
                    } else {
                        theme::pill(ui, if late { "scaduta" } else { "aperta" }, if late { Tone::Negative } else { Tone::Neutral });
                    }
                    if theme::ghost(ui, self.can_pay, icon::CLOCK_COUNTER_CLOCKWISE, "Storico").on_hover_text("Incassi registrati, annullamento, sposta il residuo").clicked() {
                        history = Some(d.id);
                    }
                    ui.end_row();
                }
            });
            if let Some(id) = history {
                if let Some(row) = cx.store.dues_by_id(&[id]).ok().and_then(|mut v| v.pop()) {
                    self.pay_history = Some(super::payments::History::new(row));
                }
            }
            ui.add_space(8.0);
            let open = self.doc.due_dates.iter().any(|d| !d.is_paid()) && self.can_pay;
            if !self.can_pay {
                ui.label(theme::muted("Per registrare incassi serve il permesso sulla Contabilità."));
            }
            if self.doc.kind.is_credit() {
                ui.horizontal(|ui| {
                    if theme::primary_enabled(ui, open, icon::ARROWS_LEFT_RIGHT, "Compensa con le fatture...").on_hover_text("Scala la nota dalle fatture aperte dello stesso soggetto, senza movimenti di denaro").clicked() {
                        self.open_payment(cx, true);
                    }
                    if theme::button_enabled(ui, open, icon::HAND_COINS, "Rimborsa...").on_hover_text("L'importo viene restituito (contanti, bonifico...)").clicked() {
                        self.open_refund(cx);
                    }
                });
            } else {
            ui.horizontal(|ui| {
                if theme::primary_enabled(ui, open, icon::CHECK_CIRCLE, if r { "Segna come incassata" } else { "Segna come pagata" })
                    .on_hover_text("Registra il saldo di tutto quello che resta: si sceglie data, modalità (contanti, assegno, bonifico...) e riferimento")
                    .clicked()
                {
                    self.open_payment(cx, true);
                }
                if theme::button_enabled(ui, open, icon::HAND_COINS, "Registra acconto").on_hover_text("Importo versato in parte: il resto rimane da saldare").clicked() {
                    self.open_payment(cx, false);
                }
            });
            }
            // incassi già registrati
            if self.doc.due_dates.iter().any(|d| !d.paid.is_zero()) {
                let doc_id = self.doc.id;
                let (payments, _) = super::memo(ui.ctx(), "editor_payments", cx.store.generation(), doc_id, || cx.store.payments_of_document(doc_id).unwrap_or_default());
                if !payments.is_empty() {
                    ui.add_space(10.0);
                    ui.label(theme::medium(if r { "Incassi registrati" } else { "Pagamenti registrati" }));
                    for p in payments.iter() {
                        let here: Decimal = p.lines.iter().filter(|l| l.document_id == doc_id).map(|l| l.amount).sum();
                        let row = ui.label(format!("{}   € {}   {} · {}", p.date.format("%d/%m/%Y"), eur(here), p.method_text(), p.account));
                        if p.lines.len() > 1 {
                            row.on_hover_text(format!("Registrazione di € {} su {} documenti", eur(p.total), p.lines.len()));
                        }
                    }
                }
            }
        });
    }

    /// Quantità e valore dei documenti interni (produzione e trasferimenti).
    fn internal_info(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
            if self.doc.kind == DocKind::Production {
                theme::card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(theme::medium("Componenti da scaricare").size(16.0));
                    // si rilegge quando cambiano articoli e quantità, non a ogni ridisegno
                    let made: Vec<(i64, Decimal)> = self.doc.lines.iter().filter(|l| l.kind == LineKind::Item).filter_map(|l| Some((l.product_id?, l.qty))).collect();
                    let (found, _) = super::memo(ui.ctx(), "editor_produzione", cx.store.generation(), made.clone(), || {
                        let mut need: Vec<(String, String, Decimal, Decimal)> = Vec::new();
                        let mut value = Decimal::ZERO;
                        for (id, qty) in &made {
                            let Some(p) = cx.store.product(*id).ok().flatten() else { continue };
                            value += cx.store.bom_cost(&p).unwrap_or_default() * qty;
                            for c in &p.components {
                                if let Some(cp) = cx.store.product(c.product_id).ok().flatten() {
                                    let q = c.qty * qty;
                                    if let Some(x) = need.iter_mut().find(|x| x.0 == cp.code) {
                                        x.2 += q;
                                    } else {
                                        need.push((cp.code.clone(), cp.description.clone(), q, cx.store.stock_of(cp.id).unwrap_or_default()));
                                    }
                                }
                            }
                        }
                        (need, value)
                    });
                    let (need, value) = &*found;
                    if need.is_empty() {
                        ui.label(RichText::new("Aggiungere i prodotti con distinta base da produrre.").color(GRAY));
                    }
                    egui::Grid::new("prod_need").striped(true).num_columns(5).spacing([16.0, 4.0]).show(ui, |ui| {
                        if !need.is_empty() {
                            widgets::heads(ui, &["Codice", "Componente", ">Da scaricare", ">Giacenza"]);
                        }
                        for (code, desc, q, stock) in need {
                            ui.label(code);
                            ui.label(desc);
                            widgets::right(ui, fmt_it_trim(*q, 0, 3));
                            widgets::right(ui, RichText::new(fmt_it_trim(*stock, 0, 3)).color(if stock < q { RED } else { GRAY }));
                            ui.end_row();
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(format!("Valore della produzione al costo dei componenti: € {}", eur(*value)));
                });
            }
            if self.doc.kind == DocKind::StockTransfer {
                // nessun valore fiscale: quantità e valore della merce al costo
                let qty: Decimal = self.doc.lines.iter().filter(|l| l.kind == LineKind::Item).map(|l| l.qty).sum();
                let moved: Vec<(Option<i64>, Decimal, Decimal)> = self.doc.lines.iter().filter(|l| l.kind == LineKind::Item).map(|l| (l.product_id, l.qty, l.unit_cost)).collect();
                let (value, _) = super::memo(ui.ctx(), "editor_trasferimento", cx.store.generation(), moved.clone(), || {
                    moved.iter().map(|(id, qty, cost)| qty * id.and_then(|id| cx.store.product(id).ok().flatten()).map(|p| p.cost).unwrap_or(*cost)).sum::<Decimal>()
                });
                egui::Frame::group(ui.style()).inner_margin(10.0).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("Quantità trasferita: {}", fmt_it_trim(qty, 0, 3))).strong());
                        ui.label(format!("Valore della merce al costo: € {}", eur(*value)));
                        ui.label(RichText::new("Il trasferimento non ha effetti fiscali: sposta la merce tra due magazzini dell'azienda in un'unica operazione.").small().color(GRAY));
                    });
                });
            }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        if let Some(w) = self.credit_ask.clone() {
            match widgets::confirm(ui.ctx(), "Cliente da verificare", &format!("{}.\n\nEmettere comunque il documento?", w)) {
                Some(true) => {
                    self.credit_ask = None;
                    self.credit_ok = true;
                    self.issue(cx);
                }
                Some(false) => self.credit_ask = None,
                None => {}
            }
        }
        self.payment_windows(ui.ctx(), cx);
        self.down_payment_window(ui.ctx(), cx);
        self.history_window(ui.ctx(), cx);
        let positions = self.positions(ui.ctx(), cx);
        // un avviso alla volta: prima la nota fissata o la finestra che è già a video
        let wait = super::pinned::showing(ui.ctx(), cx.msgs) || self.tools.history.is_some() || self.tools.down_payment.is_some();
        if let Some(pos) = positions.as_ref().filter(|_| self.pos_open && !wait) {
            if let Some(a) = super::positions::window(ui.ctx(), &self.doc.party.display_name(), pos) {
                self.pos_open = false;
                self.pos_seen = true;
                if let (super::positions::Answer::Card, Some(id)) = (a, self.doc.party_id) {
                    super::quick::open(ui.ctx(), super::quick::Ref::Party(id));
                }
            }
        }
        self.title_bar(ui, cx);
        if let super::linetools::LineAction::Changed = self.tools.show(ui.ctx(), cx.store, cx.msgs, &mut self.doc) {
            self.dirty = true;
        }
        if let Some((i, before)) = self.tools.qty_changed.take() {
            self.qty_changed(cx.store, i, before);
        }
        theme::panel(ui, egui::TopBottomPanel::bottom("doc_actions"), edge(4, 0), |ui| self.action_bar(ui, cx));
        // Finestra bassa: testata e totali hanno la loro altezza, e per le righe non resterebbe
        // niente. Il documento allora si allunga di quanto manca e scorre, con i comandi sempre
        // in vista.
        let lack_id = egui::Id::new("doc_lack");
        let lack: f32 = ui.data(|d| d.get_temp(lack_id)).unwrap_or(0.0);
        egui::ScrollArea::vertical().id_salt("doc_sheet").auto_shrink([false, false]).drag_to_scroll(false).show(ui, |ui| {
            let mut area = ui.available_rect_before_wrap();
            area.max.y += lack;
            let (room, wanted) = ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| self.sheet(ui, cx, positions.as_deref())).inner;
            let now = (wanted - (room - lack)).max(0.0).ceil();
            if (now - lack).abs() > 1.0 {
                ui.data_mut(|d| d.insert_temp(lack_id, now));
                ui.ctx().request_repaint();
            }
        });
    }

    /// Il documento: testata, schede e totali. Restituisce l'altezza rimasta alla scheda
    /// aperta e quella che le servirebbe almeno.
    fn sheet(&mut self, ui: &mut egui::Ui, cx: &mut Ctx, positions: Option<&openfatt_store::OpenPositions>) -> (f32, f32) {
        let totals = calc::compute(&self.doc);
        let locked = self.lock.is_some() || self.doc.status == DocStatus::Cancelled;
        let internal = self.doc.kind.is_internal();
        // la scheda aperta può non esserci in questo tipo di documento
        let missing = match self.tab {
            DocTab::Transport => !self.doc.kind.has_transport(),
            DocTab::FeProps => !(self.doc.kind.is_fiscal() || self.doc.kind.is_purchase()),
            _ => false,
        };
        if missing {
            self.tab = DocTab::Lines;
        }
        if !internal {
            theme::panel(ui, egui::TopBottomPanel::bottom("doc_bottom").exact_height(84.0), edge(4, 4), |ui| {
                ui.add_enabled_ui(!locked, |ui| self.bottom_fields(ui, &totals));
            });
        }
        theme::panel(ui, egui::TopBottomPanel::top("doc_head").show_separator_line(false), edge(0, 4), |ui| {
            ui.add_enabled_ui(!locked, |ui| self.header_top(ui, cx));
            if let Some(pos) = positions {
                if super::positions::band(ui, pos) {
                    self.pos_open = true;
                }
            }
            if !internal {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let mut tabs = vec![(DocTab::Lines, "Righe documento"), (DocTab::Payment, "Pagamento")];
                    if self.doc.kind.has_transport() {
                        tabs.push((DocTab::Transport, "Trasporto"));
                    }
                    tabs.push((DocTab::Notes, "Note"));
                    tabs.push((DocTab::Addresses, "Indirizzi"));
                    if self.doc.kind.is_fiscal() || self.doc.kind.is_purchase() {
                        tabs.push((DocTab::FeProps, "Proprietà fattura elettr."));
                    }
                    tabs.push((DocTab::Options, "Opzioni"));
                    for (t, label) in tabs {
                        ui.selectable_value(&mut self.tab, t, label);
                    }
                });
            }
        });
        theme::panel(ui, egui::CentralPanel::default(), egui::Frame::new().fill(theme::SURFACE).inner_margin(6), |ui| {
            if internal {
                self.tab = DocTab::Lines;
            }
            let room = ui.available_height();
            // comandi sotto le righe (vanno a capo se la finestra è stretta) e, nei documenti
            // interni, il riepilogo di componenti e valore
            let below = ui.data(|d| d.get_temp::<f32>(line_bar_id())).unwrap_or(34.0) + 6.0 + if internal { 170.0 } else { 0.0 };
            let wanted = if self.tab == DocTab::Lines { 104.0 + below } else { 190.0 };
            match self.tab {
                DocTab::Lines => {
                    let h = (room - below).max(60.0);
                    ui.add_enabled_ui(!locked, |ui| {
                        let t = totals.as_ref().ok().cloned();
                        self.lines(ui, cx, &t, h);
                    });
                    if internal {
                        self.internal_info(ui, cx);
                    }
                }
                other => {
                    egui::ScrollArea::vertical().id_salt("doc_tab_scroll").auto_shrink([false, false]).show(ui, |ui| match other {
                        DocTab::Payment => {
                            theme::main_and_side(ui, 346.0, 500.0, |ui, part| {
                                if part == 0 {
                                    ui.add_enabled_ui(!locked, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label("Pagamento");
                                            if widgets::payment_combo(ui, "doc_pay", &mut self.doc.payment_id, &self.payments, 300.0) {
                                                self.dirty = true;
                                            }
                                        });
                                        ui.add_space(4.0);
                                        self.fiscal_section(ui, cx.store);
                                    });
                                    // incassi e acconti: anche sui documenti bloccati (emessi, già trasmessi)
                                    ui.add_space(10.0);
                                    self.payment_status(ui, cx);
                                } else {
                                    self.totals_panel(ui, cx, &totals);
                                }
                            });
                        }
                        DocTab::Transport => {
                            let (carriers, _) = super::memo(ui.ctx(), "carriers", cx.store.generation(), (), || cx.store.carriers().unwrap_or_default());
                            ui.add_enabled_ui(!locked, |ui| self.transport_section(ui, &carriers));
                            self.tracking_row(ui, &carriers);
                        }
                        DocTab::Notes => {
                            ui.add_enabled_ui(!locked, |ui| {
                                ui.label("Note riportate in stampa");
                                if ui.add(egui::TextEdit::multiline(&mut self.doc.notes).desired_rows(8).desired_width(f32::INFINITY)).changed() {
                                    self.dirty = true;
                                }
                            });
                        }
                        DocTab::Addresses => {
                            ui.add_enabled_ui(!locked, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Destinazione (se diversa dalla sede)");
                                    let sites: Vec<PartySite> = self.doc.party.sites.clone();
                                    if !sites.is_empty() {
                                        theme::menu(ui, format!("{}  Sedi del cliente", icon::MAP_PIN), |ui| {
                                            for s in &sites {
                                                let t = s.destination_text();
                                                if ui.button(format!("{}: {}", s.kind.label(), t.replace('\n', ", "))).clicked() {
                                                    self.doc.destination = t;
                                                    self.dirty = true;
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                    }
                                });
                                if ui.add(egui::TextEdit::multiline(&mut self.doc.destination).desired_rows(4).desired_width(520.0)).changed() {
                                    self.dirty = true;
                                }
                            });
                        }
                        DocTab::FeProps => {
                            ui.add_enabled_ui(!locked, |ui| self.tab_fe(ui, cx));
                        }
                        DocTab::Options => {
                            ui.add_enabled_ui(!locked, |ui| self.tab_options(ui, cx));
                        }
                        DocTab::Lines => {}
                    });
                }
            }
            (room, wanted)
        })
    }
}

#[cfg(test)]
mod tests_registrazione {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    /// Una fattura di gennaio arrivata entro il 15 febbraio si può contare in gennaio; non se
    /// arriva il 16, se è di due mesi prima o se in mezzo cambia l'anno.
    #[test]
    fn mese_prima() {
        assert_eq!(previous_month_allowed(day(2026, 1, 20), day(2026, 2, 15)), Some(day(2026, 1, 31)));
        assert_eq!(previous_month_allowed(day(2026, 1, 20), day(2026, 2, 16)), None);
        assert_eq!(previous_month_allowed(day(2026, 1, 20), day(2026, 3, 10)), None);
        assert_eq!(previous_month_allowed(day(2026, 2, 3), day(2026, 2, 10)), None);
        assert_eq!(previous_month_allowed(day(2026, 12, 20), day(2027, 1, 10)), None);
        assert_eq!(previous_month_allowed(day(2028, 2, 1), day(2028, 3, 1)), Some(day(2028, 2, 29)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_core::dec;

    #[test]
    fn listino_del_documento_e_margine() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let parties = s.parties(&openfatt_store::PartyFilter::default()).unwrap();
        let rossi = parties.iter().find(|p| p.name.starts_with("Rossi")).unwrap().clone();
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let mut d = Document::new(DocKind::Quote);
        d.party_id = Some(rossi.id);
        d.party = rossi;
        let mut e = Editor::new(&s, d);
        let l = e.line_from_product(&s, &sedia);
        assert_eq!(l.unit_cost, sedia.cost);
        assert_eq!(l.unit_price, dec!(126.7), "listino del cliente");
        e.doc.lines.push(l);
        // listino scelto nel documento: prezzo base
        e.doc.price_list_id = Some(0);
        e.reprice_all(&s, false);
        assert_eq!(e.doc.lines[0].unit_price, sedia.price);
        // margine: ricavo meno prezzo di acquisto
        let t = calc::compute(&e.doc).unwrap();
        let (rev, cost, missing) = e.margin_totals(&t);
        assert_eq!(rev, t.lines[0].total);
        assert_eq!(cost, sedia.cost);
        assert_eq!(missing, 0);
        // riga senza prezzo di acquisto: non falsa il margine
        e.doc.lines.push(DocLine { description: "Manuale".into(), unit_price: dec!(50), vat: e.doc.lines[0].vat.clone(), ..Default::default() });
        let t = calc::compute(&e.doc).unwrap();
        let (_, cost2, missing) = e.margin_totals(&t);
        assert_eq!((cost2, missing), (sedia.cost, 1));
        // passaggio a prezzi ivati e ritorno: il totale non cambia
        let before = t.total;
        e.set_price_mode(true);
        assert_eq!(calc::compute(&e.doc).unwrap().total, before);
        e.set_price_mode(false);
        assert_eq!(calc::compute(&e.doc).unwrap().total, before);
    }

    #[test]
    fn prices_follow_lists_and_conditions() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let parties = s.parties(&openfatt_store::PartyFilter::default()).unwrap();
        let rossi = parties.iter().find(|p| p.name.starts_with("Rossi")).unwrap().clone();
        let bianchi = parties.iter().find(|p| p.last_name == "Bianchi").unwrap().clone();
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let lampada = s.product_by_code("LAM01").unwrap().unwrap();
        let mut d = Document::new(DocKind::Invoice);
        d.party_id = Some(rossi.id);
        d.party = rossi.clone();
        let mut e = Editor::new(&s, d);
        // listino Rivenditori: 149 -15% = 126,65 -> arrotondato 126,70
        let l = e.line_from_product(&s, &sedia);
        assert_eq!(l.unit_price, dec!(126.7));
        assert!(l.price_note.contains("Rivenditori"));
        // scaglione da 10 pezzi: 119
        let (p10, _, note) = e.priced(&s, &sedia, dec!(10), dec!(22));
        assert_eq!(p10, dec!(119));
        assert!(note.contains("da 10"));
        // cambio cliente su bozza: i prezzi seguono le condizioni del nuovo soggetto
        e.doc.lines.push(e.line_from_product(&s, &lampada));
        let mut msgs = crate::ui::Msgs::default();
        e.set_party(&s, &mut msgs, bianchi);
        assert_eq!(e.doc.lines[0].unit_price, dec!(39));
        assert_eq!(e.doc.lines[0].price_note, "Condizione particolare");
        // prezzi IVA inclusa: conversione dal netto
        e.doc.prices_include_vat = true;
        e.reprice_all(&s, false);
        assert_eq!(e.doc.lines[0].unit_price, dec!(47.58));
    }

    /// Scegliendo il cliente si propongono ritenute e scissione dei pagamenti, e la seconda
    /// cade quando arriva la ritenuta d'acconto.
    #[test]
    fn ritenute_e_scissione_scegliendo_il_cliente() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let mut msgs = crate::ui::Msgs::default();
        let mut pa = s.parties(&openfatt_store::PartyFilter::default()).unwrap().into_iter().find(|p| p.is_pa).unwrap();
        let choose = |s: &openfatt_store::Store, msgs: &mut crate::ui::Msgs, p: &Party| {
            let mut e = Editor::new(s, Document::new(DocKind::Fee));
            let vat = e.default_vat();
            e.doc.lines.push(DocLine { description: "Consulenza".into(), qty: dec!(1), unit_price: dec!(1000), vat, ..Default::default() });
            e.set_party(s, msgs, p.clone());
            e
        };
        let e = choose(&s, &mut msgs, &pa);
        assert_eq!((e.doc.vat_liability.as_str(), calc::compute(&e.doc).unwrap().net_to_pay), ("S", dec!(1000)));
        // professionista: l'ente trattiene il 20% e paga l'IVA
        pa.withholding_profile = "rt20".into();
        let mut e = choose(&s, &mut msgs, &pa);
        assert_eq!((e.doc.vat_liability.as_str(), calc::compute(&e.doc).unwrap().net_to_pay), ("I", dec!(1020)));
        assert!(e.doc.lines.iter().all(|l| !l.vat.split));
        // tolta la ritenuta dalla sezione fiscale la scissione torna, e viceversa
        let mut x = crate::ui::headless::Headless::new();
        let mut draw = |ctx: &egui::Context| {
            egui::CentralPanel::default().show(ctx, |ui| e.fiscal_section(ui, &s));
        };
        x.settle(&mut draw);
        assert!(x.shows("niente scissione dei pagamenti"));
        x.click("\u{E4A6}", &mut draw);
        x.settle(&mut draw);
        assert!(!x.shows("niente scissione dei pagamenti"));
        x.click("Ritenuta d'acconto", &mut draw);
        x.settle(&mut draw);
        assert!(x.shows("niente scissione dei pagamenti"));
        assert_eq!((e.doc.withholdings.len(), e.doc.vat_liability.as_str()), (1, "I"));
        // agente in regime forfettario: niente ritenuta d'acconto, l'Enasarco resta
        s.set_company(&openfatt_core::model::Company { regime_fiscale: "RF19".into(), ..s.company().unwrap() }).unwrap();
        let mut c = s.parties(&openfatt_store::PartyFilter::default()).unwrap().into_iter().find(|p| p.name.starts_with("Rossi")).unwrap();
        c.withholding_profile = "agente".into();
        let e = choose(&s, &mut msgs, &c);
        assert_eq!(e.doc.withholdings.iter().map(|w| w.kind.as_str()).collect::<Vec<_>>(), ["RT04"]);
        assert!(e.doc.lines[0].withholding && e.doc.lines[0].vat.natura.as_deref() == Some("N2.2"));
        assert!(msgs.list.is_empty(), "{:?}", msgs.list.iter().map(|m| m.text.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn invii_per_email_sul_documento() {
        use openfatt_store::{MailLogEntry, MailStatus};
        let at = |d: u32, status, to: &str| MailLogEntry { ts: NaiveDate::from_ymd_opt(2026, 12, d).unwrap().and_hms_opt(9, 30, 0).unwrap(), status, recipients: to.into(), detail: if status == MailStatus::Failed { "casella piena".into() } else { String::new() }, ..Default::default() };
        assert!(mail_summary(&[]).is_none());
        let (t, _, h) = mail_summary(&[at(12, MailStatus::Failed, "b@x.it"), at(10, MailStatus::Sent, "a@x.it")]).unwrap();
        assert_eq!(t, "Email inviata il 10/12/2026");
        assert_eq!(h, "12/12/2026 09:30  Non inviato a b@x.it (casella piena)\n10/12/2026 09:30  Inviato a a@x.it");
        assert_eq!(mail_summary(&[at(12, MailStatus::Failed, "b@x.it")]).unwrap().0, "Email non inviata");
        // l'elenco dei documenti conta solo gli invii riusciti dei documenti
        let s = openfatt_store::Store::open_in_memory().unwrap();
        for (doc, status) in [(1, MailStatus::Sent), (2, MailStatus::Failed), (3, MailStatus::Prepared)] {
            s.log_mail(&MailLogEntry { document_id: Some(doc), ..at(12, status, "a@x.it") }).unwrap();
        }
        s.log_mail(&MailLogEntry { document_id: Some(1), kind: openfatt_store::MailKind::Reminder, ..at(20, MailStatus::Sent, "a@x.it") }).unwrap();
        let mut got: Vec<_> = s.mailed_documents().unwrap().into_keys().collect();
        got.sort();
        assert_eq!(got, [1, 3]);
    }

    /// Le righe si scrivono dalla tastiera: codice e Invio compilano la riga, le parole della
    /// descrizione propongono gli articoli, e quello che è scritto a mano non si tocca.
    #[test]
    fn righe_dalla_tastiera() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let mut lampada = s.product_by_code("LAM01").unwrap().unwrap();
        lampada.barcode = "8001234567897".into();
        s.save_product(&lampada).unwrap();
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let kit = s.product_by_code("KIT01").unwrap().unwrap();
        let rossi = s.parties(&openfatt_store::PartyFilter::default()).unwrap().into_iter().find(|p| p.name.starts_with("Rossi")).unwrap();
        let mut d = Document::new(DocKind::Invoice);
        d.party_id = Some(rossi.id);
        d.party = rossi;
        let mut e = Editor::new(&s, d);
        let (mut msgs, mut nav) = (crate::ui::Msgs::default(), Vec::new());
        let mut x = crate::ui::headless::Headless::new();
        let key = |k: egui::Key, m: egui::Modifiers| vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m }];
        let none = egui::Modifiers::NONE;
        macro_rules! draw {
            () => {
                &mut |ctx: &egui::Context| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let t = calc::compute(&e.doc).ok();
                        e.lines(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &t, 500.0);
                    });
                }
            };
        }
        let codes = |e: &Editor| e.doc.lines.iter().map(|l| l.code.clone()).collect::<Vec<_>>();
        // riga nuova: il cursore è già sul codice; Invio compila e passa alla quantità
        x.click("Manuale", draw!());
        x.settle(draw!());
        x.type_text("sed01", draw!());
        x.frame(key(egui::Key::Enter, none), draw!());
        x.settle(draw!());
        assert_eq!((codes(&e), e.doc.lines[0].product_id, e.doc.lines[0].unit_price), (vec!["SED01".to_string()], Some(sedia.id), dec!(126.7)), "prezzo del listino del cliente");
        x.type_text("10", draw!());
        assert_eq!((e.doc.lines[0].qty, e.doc.lines[0].unit_price), (dec!(10), dec!(119)), "la quantità sostituisce l'1 e prende lo scaglione");
        // cambiando il codice cambia l'articolo, la quantità resta
        e.focus = Some((0, Cell::Code));
        x.settle(draw!());
        x.frame(key(egui::Key::A, egui::Modifiers::COMMAND), draw!());
        x.type_text("LAM01", draw!());
        x.frame(key(egui::Key::Tab, none), draw!());
        x.settle(draw!());
        assert_eq!((e.doc.lines[0].product_id, e.doc.lines[0].qty, e.doc.lines.len()), (Some(lampada.id), dec!(10), 1));
        assert_eq!(e.doc.lines[0].description, lampada.description);
        // Ctrl Invio: un'altra riga; parole della descrizione, freccia e Invio
        x.frame(key(egui::Key::Enter, egui::Modifiers::COMMAND), draw!());
        x.settle(draw!());
        assert_eq!(e.doc.lines.len(), 2);
        x.frame(key(egui::Key::Tab, none), draw!());
        x.settle(draw!());
        x.type_text("sedia", draw!());
        x.settle(draw!());
        assert!(x.shows("per scegliere l'articolo") && x.shows("SED01"));
        x.frame(key(egui::Key::ArrowDown, none), draw!());
        x.frame(key(egui::Key::Enter, none), draw!());
        x.settle(draw!());
        assert_eq!(e.doc.lines[1].product_id, Some(sedia.id), "{:?}", codes(&e));
        assert!(!x.shows("per scegliere l'articolo"));
        // un clic su un proposto vale come Invio; chi non sceglie tiene quello che ha scritto
        x.frame(key(egui::Key::Enter, egui::Modifiers::COMMAND), draw!());
        x.settle(draw!());
        x.type_text("lam", draw!());
        x.settle(draw!());
        x.click(&lampada.description, draw!());
        x.settle(draw!());
        assert_eq!(e.doc.lines[2].product_id, None, "il clic è sulla descrizione della prima riga: la tendina si chiude e il testo resta");
        assert_eq!(e.doc.lines[2].code, "lam");
        // descrizione scritta a mano: il codice di un articolo non la cancella
        e.doc.lines[2] = DocLine { description: "Montaggio".into(), unit_price: dec!(50), vat: e.doc.lines[0].vat.clone(), ..Default::default() };
        e.focus = Some((2, Cell::Code));
        x.settle(draw!());
        x.type_text("SED01", draw!());
        x.frame(key(egui::Key::Enter, none), draw!());
        x.settle(draw!());
        assert_eq!((e.doc.lines[2].description.as_str(), e.doc.lines[2].product_id, e.doc.lines[2].code.as_str()), ("Montaggio", None, "SED01"));
        // pistola nella casella del codice: la lettura dopo va nella casella sotto le righe
        x.frame(key(egui::Key::Enter, egui::Modifiers::COMMAND), draw!());
        x.settle(draw!());
        x.scan("8001234567897", draw!());
        assert_eq!((e.doc.lines[3].code.as_str(), e.doc.lines[3].qty), ("LAM01", dec!(1)));
        x.scan("8001234567897", draw!());
        assert_eq!((e.doc.lines.len(), e.doc.lines[3].qty), (4, dec!(2)), "seconda lettura: un pezzo in più, non una quantità di tredici cifre");
        // un gruppo porta i componenti; cambiando articolo se ne vanno
        e.doc.lines.truncate(1);
        e.doc.lines[0].code = "KIT01".into();
        e.doc.lines[0].qty = dec!(2);
        let mut cx = Ctx { store: &s, msgs: &mut msgs, nav: &mut nav };
        e.code_typed(&mut cx, 0, false);
        assert_eq!(e.doc.lines.len(), 1 + kit.components.len());
        assert_eq!((e.doc.lines[0].qty, e.doc.lines[1].qty), (dec!(2), kit.components[0].qty * dec!(2)));
        e.doc.lines[0].code = "SED01".into();
        e.code_typed(&mut cx, 0, false);
        assert_eq!((codes(&e), e.doc.lines[0].qty), (vec!["SED01".to_string()], dec!(2)));
        // riga ripresa da un altro documento: il legame non si tocca
        e.doc.lines[0].source_line_id = Some(7);
        e.doc.lines[0].code = "LAM01".into();
        e.code_typed(&mut cx, 0, false);
        assert_eq!(e.doc.lines[0].product_id, Some(sedia.id));
    }

    /// Un gruppo si sposta, si copia, si regala e si toglie con i suoi componenti: prima i
    /// componenti restavano indietro e il magazzino si scaricava di un gruppo solo.
    #[test]
    fn gruppi_tutti_interi() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let kit = s.product_by_code("KIT01").unwrap().unwrap();
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let lampada = s.product_by_code("LAM01").unwrap().unwrap();
        let start = || {
            let mut e = Editor::new(&s, Document::new(DocKind::Invoice));
            let (a, b) = (e.line_from_product(&s, &sedia), e.line_from_product(&s, &lampada));
            let group = e.lines_for_product(&s, &kit);
            e.doc.lines.push(a);
            e.doc.lines.extend(group);
            e.doc.lines.push(b);
            e
        };
        // S = sedia, L = lampada, G = gruppo, minuscole = componenti, * = omaggio, = subtotale
        let k = kit.components.len();
        assert_eq!(k, 3);
        let parts: Vec<i64> = kit.components.iter().map(|c| c.product_id).collect();
        let look = |e: &Editor| {
            e.doc
                .lines
                .iter()
                .map(|l| {
                    if l.kind == LineKind::Subtotal {
                        return "=".to_string();
                    }
                    if openfatt_core::pricing::is_component(&l.price_note) {
                        let c = parts.iter().position(|p| Some(*p) == l.product_id).unwrap();
                        return ["a", "b", "c"][c].to_string();
                    }
                    let gift = if l.discounts == "100" { "*" } else { "" };
                    format!("{}{}", if l.code == "KIT01" { "G" } else if l.code == "SED01" { "S" } else { "L" }, gift)
                })
                .collect::<String>()
        };
        let after = |i: usize, op: LineOp| {
            let mut e = start();
            e.line_op(i, op);
            assert!(e.dirty || look(&e) == "SGabcL");
            look(&e)
        };
        assert_eq!(look(&start()), "SGabcL");
        for (i, op, want) in [
            (1, LineOp::Duplicate, "SGabcGabcL"),
            (1, LineOp::Gift, "SGabcG*abcL"),
            (1, LineOp::Subtotal, "SGabc=L"),
            (1, LineOp::Remove, "SL"),
            (1, LineOp::Up, "GabcSL"),
            (1, LineOp::Down, "SLGabc"),
            (1, LineOp::Top, "GabcSL"),
            (1, LineOp::Bottom, "SLGabc"),
            // una riga normale scavalca tutto il gruppo
            (0, LineOp::Down, "GabcSL"),
            (5, LineOp::Up, "SLGabc"),
            (0, LineOp::Bottom, "GabcLS"),
            (5, LineOp::Top, "LSGabc"),
            (0, LineOp::Duplicate, "SSGabcL"),
            (0, LineOp::Gift, "SS*GabcL"),
            // un componente si muove solo nel suo gruppo; quello che gli si aggiunge sotto va
            // dopo il gruppo
            (3, LineOp::Up, "SGbacL"),
            (3, LineOp::Down, "SGacbL"),
            (2, LineOp::Up, "SGabcL"),
            (4, LineOp::Down, "SGabcL"),
            (3, LineOp::Top, "SGabcL"),
            (3, LineOp::Remove, "SGacL"),
            (3, LineOp::Subtotal, "SGabc=L"),
            // ai bordi non succede niente
            (0, LineOp::Up, "SGabcL"),
            (5, LineOp::Down, "SGabcL"),
            (9, LineOp::Remove, "SGabcL"),
        ] {
            assert_eq!(after(i, op), want, "{:?} sulla riga {}", op, i);
        }
        // l'omaggio non si paga, ma i suoi componenti escono dal magazzino come gli altri
        let mut e = start();
        let price = calc::compute(&e.doc).unwrap().taxable;
        e.line_op(1, LineOp::Gift);
        assert_eq!(calc::compute(&e.doc).unwrap().taxable, price);
        let out = |e: &Editor, p: i64| e.doc.lines.iter().filter(|l| l.product_id == Some(p)).map(|l| l.qty).sum::<Decimal>();
        assert_eq!(out(&e, parts[0]), kit.components[0].qty * dec!(2) + if parts[0] == sedia.id || parts[0] == lampada.id { dec!(1) } else { dec!(0) });
        // un componente rimasto senza la riga del suo gruppo (documenti vecchi) è una riga
        // qualunque: togliere quella prima non lo porta via
        let mut e = start();
        e.doc.lines.remove(1);
        assert_eq!(look(&e), "SabcL");
        e.line_op(0, LineOp::Remove);
        assert_eq!(look(&e), "abcL");
        // le stesse cose dai pulsanti
        let mut e = start();
        let (mut msgs, mut nav) = (crate::ui::Msgs::default(), Vec::new());
        let mut x = crate::ui::headless::Headless::new();
        macro_rules! draw {
            () => {
                &mut |ctx: &egui::Context| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let t = calc::compute(&e.doc).ok();
                        e.lines(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &t, 500.0);
                    });
                }
            };
        }
        x.settle(draw!());
        // la prima freccia in giù è quella della sedia
        x.click("\u{E03E}", draw!());
        x.settle(draw!());
        assert_eq!(look(&e), "GabcSL");
        x.click("\u{E4A6}", draw!());
        x.settle(draw!());
        assert_eq!(look(&e), "SL", "il cestino del gruppo toglie anche i componenti");
        x.click(icon::DOTS_THREE, draw!());
        x.settle(draw!());
        x.click("Duplica la riga", draw!());
        x.settle(draw!());
        assert_eq!(look(&e), "SSL");
    }

    /// Cambiando cliente a documento iniziato, quello che veniva dalla scheda di prima segue la
    /// nuova: prima restavano pagamento, agente, ritenute, aliquote e perfino la dichiarazione
    /// d'intento dell'altro cliente.
    #[test]
    fn cambiando_cliente_segue_la_sua_scheda() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let pays = s.payment_methods().unwrap();
        let vat = |code: &str| s.vat_codes().unwrap().into_iter().find(|v| v.code == code).unwrap();
        let agent = |name: &str| s.save_agent(&openfatt_store::Agent { name: name.into(), active: true, ..Default::default() }).unwrap().id;
        let (anna, bruno) = (agent("Anna"), agent("Bruno"));
        let today = chrono::Local::now().date_naive();
        let intent = openfatt_core::model::IntentDeclaration { protocol: "12345678901234567-000001".into(), year: today.year(), date: NaiveDate::from_ymd_opt(today.year(), 1, 2), ..Default::default() };
        let party = |name: &str, f: &dyn Fn(&mut Party)| {
            let mut p = Party { name: name.into(), vat_number: "06363391001".into(), ..Default::default() };
            f(&mut p);
            s.save_party(&p).unwrap()
        };
        // esportatore abituale: senza IVA con dichiarazione d'intento, con agente e ritenuta
        let export = party("Esportatore S.p.A.", &|p| {
            p.default_vat_id = Some(vat("N3.5").id);
            p.default_payment_id = Some(pays[0].id);
            p.default_discount = "10".into();
            p.agent_id = Some(anna);
            p.withholding_profile = "rt20".into();
            p.intents = vec![intent.clone()];
        });
        let shop = party("Negozio S.r.l.", &|p| {
            p.default_payment_id = Some(pays[1].id);
            p.agent_id = Some(bruno);
        });
        let private = party("Privato", &|_| {});
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let start = |msgs: &mut crate::ui::Msgs| {
            let mut e = Editor::new(&s, Document::new(DocKind::Invoice));
            e.set_party(&s, msgs, export.clone());
            let l = e.line_from_product(&s, &sedia);
            e.doc.lines.push(l);
            e.add_manual_line();
            e.doc.lines[1].description = "Consegna".into();
            e.doc.lines[1].unit_price = dec!(40);
            e
        };
        let nature = |e: &Editor| e.doc.lines.iter().map(|l| l.vat.natura.clone().unwrap_or_else(|| l.vat.rate.to_string())).collect::<Vec<_>>();
        let mut msgs = crate::ui::Msgs::default();
        let mut e = start(&mut msgs);
        assert_eq!((nature(&e), e.doc.intent_protocol.as_str(), e.doc.agent_id, e.doc.payment_id, e.doc.withholdings.len()), (vec!["N3.5".to_string(); 2], intent.protocol.as_str(), Some(anna), Some(pays[0].id), 1));
        assert!(msgs.list.is_empty(), "scegliendo il primo cliente non c'è niente da raccontare");
        // era il cliente sbagliato
        e.set_party(&s, &mut msgs, shop.clone());
        assert_eq!((nature(&e), e.doc.intent_protocol.as_str(), e.doc.agent_id, e.doc.payment_id, e.doc.withholdings.len()), (vec!["22".to_string(); 2], "", Some(bruno), Some(pays[1].id), 0));
        assert!(e.doc.lines.iter().all(|l| !l.withholding) && e.doc.lines[1].discounts.is_empty());
        let told = msgs.list.iter().map(|m| m.text.clone()).collect::<Vec<_>>().join("\n");
        assert!(told.contains("Aggiornati secondo la scheda di Negozio S.r.l.: pagamento, ritenute, agente, dichiarazione d'intento, sconto di 1 riga, aliquota IVA di 2 righe"), "{}", told);
        // e poi uno senza niente in scheda: non resta quello del secondo
        e.set_party(&s, &mut msgs, private.clone());
        assert_eq!((e.doc.agent_id, e.doc.payment_id), (None, None));
        // torna l'esportatore: tutto di nuovo come all'inizio, sconto a parte
        e.set_party(&s, &mut msgs, export.clone());
        assert_eq!((nature(&e), e.doc.intent_protocol.as_str(), e.doc.agent_id, e.doc.withholdings.len()), (vec!["N3.5".to_string(); 2], intent.protocol.as_str(), Some(anna), 1));
        // quello scelto a mano resta: pagamento, agente, aliquota di una riga, ritenuta corretta
        let mut msgs = crate::ui::Msgs::default();
        let mut e = start(&mut msgs);
        e.doc.payment_id = Some(pays[2].id);
        e.doc.agent_id = Some(bruno);
        e.doc.lines[1].vat = VatRef::from_code(&vat("10"));
        e.doc.lines[1].discounts = "3".into();
        e.doc.withholdings[0].rate = dec!(30);
        e.set_party(&s, &mut msgs, private.clone());
        assert_eq!((e.doc.payment_id, e.doc.agent_id, e.doc.withholdings.len(), nature(&e)), (Some(pays[2].id), Some(bruno), 1, vec!["22".to_string(), "10".to_string()]));
        assert_eq!(e.doc.lines[1].discounts, "3");
        // un documento emesso cambia solo il nome (e l'intento, che è del cliente)
        let mut e = start(&mut msgs);
        e.doc.status = DocStatus::Issued;
        e.set_party(&s, &mut msgs, shop.clone());
        assert_eq!((nature(&e), e.doc.agent_id, e.doc.intent_protocol.as_str()), (vec!["N3.5".to_string(); 2], Some(anna), ""));
        // la dichiarazione d'intento vale nel suo anno: con una data dell'anno dopo cade, con un
        // avviso
        let mut msgs = crate::ui::Msgs::default();
        let mut e = start(&mut msgs);
        e.date_changed(&mut msgs);
        assert!(msgs.list.is_empty() && !e.doc.intent_protocol.is_empty());
        e.doc.date = NaiveDate::from_ymd_opt(today.year() + 1, 1, 7).unwrap();
        e.date_changed(&mut msgs);
        assert!(e.doc.intent_protocol.is_empty() && msgs.list.iter().any(|m| m.text.contains("non vale il 07/01/")));
    }

    /// Un forfettario non addebita IVA: nemmeno su un articolo aggiunto a una bozza già salvata,
    /// né in un preventivo.
    #[test]
    fn forfettario_senza_iva_su_ogni_riga() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        s.set_company(&openfatt_core::model::Company { regime_fiscale: "RF19".into(), ..s.company().unwrap() }).unwrap();
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let rossi = s.parties(&openfatt_store::PartyFilter::default()).unwrap().into_iter().find(|p| p.name.starts_with("Rossi")).unwrap();
        for kind in [DocKind::Invoice, DocKind::Quote, DocKind::DeliveryNote, DocKind::Proforma] {
            let mut msgs = crate::ui::Msgs::default();
            let mut nav = Vec::new();
            let mut e = Editor::new(&s, Document::new(kind));
            e.set_party(&s, &mut msgs, rossi.clone());
            let l = e.line_from_product(&s, &sedia);
            e.doc.lines.push(l);
            assert!(e.save(&mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }), "{:?}", msgs.list.iter().map(|m| &m.text).collect::<Vec<_>>());
            // la bozza si riapre e si continua
            let mut e = Editor::new(&s, s.document(e.doc.id).unwrap());
            let l = e.line_from_product(&s, &sedia);
            e.doc.lines.push(l);
            assert!(e.doc.lines.iter().all(|l| l.vat.natura.as_deref() == Some("N2.2")), "{}", kind.label());
            let t = calc::compute(&e.doc).unwrap();
            assert!(t.tax.is_zero(), "{}: IVA {}", kind.label(), t.tax);
        }
        // un cliente estero con la sua natura la tiene
        let mut msgs = crate::ui::Msgs::default();
        let abroad = s.save_party(&Party { name: "Kunde GmbH".into(), country: "DE".into(), default_vat_id: s.vat_codes().unwrap().iter().find(|v| v.code == "N2.1").map(|v| v.id), ..Default::default() }).unwrap();
        let mut e = Editor::new(&s, Document::new(DocKind::Invoice));
        e.set_party(&s, &mut msgs, abroad);
        assert_eq!(e.line_from_product(&s, &sedia).vat.natura.as_deref(), Some("N2.1"));
    }

    #[test]
    fn prezzi_concordati_restano() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let parties = s.parties(&openfatt_store::PartyFilter::default()).unwrap();
        let rossi = parties.iter().find(|p| p.name.starts_with("Rossi")).unwrap().clone();
        let bianchi = parties.iter().find(|p| p.last_name == "Bianchi").unwrap().clone();
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let kit = s.product_by_code("KIT01").unwrap().unwrap();
        let mut d = Document::new(DocKind::Invoice);
        d.party_id = Some(rossi.id);
        d.party = rossi;
        let mut e = Editor::new(&s, d);
        // tre volte la stessa sedia: dal listino, con lo sconto e con il prezzo a mano
        for _ in 0..3 {
            let l = e.line_from_product(&s, &sedia);
            e.doc.lines.push(l);
        }
        e.doc.lines[1].discounts = "7".into();
        e.doc.lines[1].discount_by_hand();
        e.doc.lines[2].unit_price = dec!(100);
        e.doc.lines[2].price_by_hand();
        // omaggio, come dal menu della riga
        let mut gift = openfatt_store::copy_line(&e.doc.lines[0]);
        gift.discounts = "100".into();
        gift.price_note = openfatt_core::pricing::FREE_GOODS.into();
        e.doc.lines.push(gift);
        // gruppo con prezzo proprio: componenti a zero
        let group = e.doc.lines.len();
        let lines = e.lines_for_product(&s, &kit);
        assert_eq!(lines.len(), 4);
        e.doc.lines.extend(lines);
        // dieci pezzi: lo scaglione vale solo per la riga che segue il listino
        for i in 0..4 {
            let before = std::mem::replace(&mut e.doc.lines[i].qty, dec!(10));
            e.qty_changed(&s, i, before);
        }
        let of = |e: &Editor, i: usize| (e.doc.lines[i].unit_price, e.doc.lines[i].discounts.clone());
        assert_eq!(of(&e, 0), (dec!(119), String::new()));
        assert_eq!(of(&e, 1), (dec!(126.7), "7".to_string()));
        assert_eq!(of(&e, 2), (dec!(100), String::new()));
        assert_eq!(of(&e, 3).1, "100");
        // tre gruppi: tre pezzi di ogni componente, anche passando dal campo vuoto (zero);
        // una quantità scritta a mano resta
        e.doc.lines[group + 3].qty = dec!(5);
        let before = std::mem::replace(&mut e.doc.lines[group].qty, dec!(0));
        e.qty_changed(&s, group, before);
        let before = std::mem::replace(&mut e.doc.lines[group].qty, dec!(3));
        e.qty_changed(&s, group, before);
        let q: Vec<Decimal> = e.doc.lines[group..].iter().map(|l| l.qty).collect();
        assert_eq!(q, [dec!(3), dec!(3), dec!(3), dec!(5)]);
        // cambia il cliente: cambiano solo i prezzi di listino, e il messaggio dice il resto
        let mut msgs = crate::ui::Msgs::default();
        e.set_party(&s, &mut msgs, bianchi);
        assert_eq!(e.doc.lines[1].discounts, "7");
        assert_eq!(e.doc.lines[2].unit_price, dec!(100));
        assert_eq!(e.doc.lines[3].discounts, "100");
        assert!(e.doc.lines[group + 1..].iter().all(|l| l.unit_price.is_zero()), "i componenti restano a zero");
        assert!(msgs.list.iter().any(|m| m.text.contains("2 righe con il prezzo concordato sono rimaste com'erano")), "{:?}", msgs.list.iter().map(|m| &m.text).collect::<Vec<_>>());
        // chiedendolo si torna al listino, ma non per omaggi e componenti
        let (n, _) = e.reprice_all(&s, true);
        assert_eq!(n, 4);
        assert_eq!((e.doc.lines[1].discounts.as_str(), e.doc.lines[3].discounts.as_str()), ("", "100"));
        assert_ne!(e.doc.lines[2].unit_price, dec!(100));
        assert!(e.doc.lines[group + 1..].iter().all(|l| l.unit_price.is_zero()));
        // una riga presa da un preventivo tiene il prezzo del preventivo
        e.doc.lines[0].unit_price = dec!(77);
        e.doc.lines[0].source_doc_id = Some(1);
        let before = std::mem::replace(&mut e.doc.lines[0].qty, dec!(20));
        e.qty_changed(&s, 0, before);
        assert_eq!(e.doc.lines[0].unit_price, dec!(77));
    }
}

/// Ultimo giorno del mese prima, se una fattura del mese prima arrivata in `received` si può
/// ancora contare lì: arrivo entro il 15 del mese dopo l'operazione, stesso anno.
fn previous_month_allowed(date: NaiveDate, received: NaiveDate) -> Option<NaiveDate> {
    let end = received.with_day(1)?.pred_opt()?;
    (received.day() <= 15 && date.year() == received.year() && (date.year(), date.month()) == (end.year(), end.month())).then_some(end)
}

/// Cosa è cambiato con un altro listino o cliente (niente se il documento non ha articoli).
fn repriced_message(updated: usize, agreed: usize, how: &str) -> Option<String> {
    let rows = |n: usize| widgets::count(n, "riga", "righe");
    let kept = if agreed == 1 { "1 riga con il prezzo concordato è rimasta com'era" } else { "righe con il prezzo concordato sono rimaste com'erano" };
    let kept = if agreed > 1 { format!("{} {}", agreed, kept) } else { kept.to_string() };
    match (updated, agreed) {
        (0, 0) => None,
        (n, 0) => Some(format!("Prezzi di {} aggiornati {}", rows(n), how)),
        (0, _) => Some(format!("Prezzi non cambiati: {} (Utilità > Prezzi da listino per ricalcolarli)", kept)),
        (n, _) => Some(format!("Prezzi di {} aggiornati {}; {} (Utilità > Prezzi da listino per ricalcolarle)", rows(n), how, kept)),
    }
}

/// Messaggio dopo una trasformazione: tipo del nuovo documento e acconti detratti da soli.
fn transform_message(d: &Document, t: DocKind) -> String {
    let deducted: Vec<String> = d.related.iter().filter(|r| r.kind == "FATTURA").filter(|r| d.lines.iter().any(|l| openfatt_store::deducted_down_payment(l).is_some() && l.description.contains(&r.number))).map(|r| r.number.clone()).collect();
    if deducted.is_empty() {
        format!("Nuovo documento: {}", t.label())
    } else {
        format!("Nuovo documento: {}, con detratti gli acconti {}", t.label(), deducted.join(", "))
    }
}
