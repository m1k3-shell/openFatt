//! Vendita al banco: cassa, vendite del giorno, corrispettivi e impostazioni del registratore.

use std::sync::mpsc::{channel, Receiver};

use chrono::NaiveDate;
use eframe::egui::{self, Color32, RichText, Stroke};
use openfatt_core::calc;
use openfatt_core::model::*;
use openfatt_core::money::{fmt_it_trim, round2};
use openfatt_pos::{Driver, PayKind, Receipt, ReceiptLine, ReceiptPayment, RtConfig, RtError, RtOutcome};
use rust_decimal::Decimal;

use super::edited::Edited;
use super::grid::{Col, Grid, Val};
use super::theme::{self, icon};
use super::widgets::{self, eur, GRAY, GREEN, ORANGE, RED};
use super::{Ctx, Nav};

#[derive(PartialEq, Clone, Copy, Default)]
enum Tab {
    #[default]
    Till,
    Sales,
    Summary,
}

pub struct State {
    sales_grid: Grid,
    tab: Tab,
    cart: Vec<DocLine>,
    code: String,
    party: Option<Party>,
    customer_tax_code: String,
    lottery_code: String,
    cash_given: Decimal,
    electronic: Decimal,
    refund: bool,
    refund_ref: RetailRef,
    last: Option<(String, Decimal)>,
    pending: Option<(i64, Receiver<Result<RtOutcome, RtError>>)>,
    manual: Option<(i64, String, String, String)>,
    confirm_cancel: Option<i64>,
    /// Vendita con esito incerto da rimandare al registratore, in attesa di conferma.
    confirm_emit: Option<i64>,
    /// Reso chiesto mentre c'è una vendita in corso, che verrebbe persa.
    confirm_refund: Option<i64>,
    confirm_closure: bool,
    /// Chiusura giornaliera in corso sul registratore.
    closing: Option<Receiver<Result<String, RtError>>>,
    /// Fattura richiesta per una vendita già certificata: (vendita, cliente scelto).
    invoice: Option<(i64, Option<Party>)>,
    from: NaiveDate,
    to: NaiveDate,
    focus_code: bool,
    /// Carta fedeltà o buono regalo letto al banco
    card_code: String,
    gift_use: Decimal,
    /// Tastierino numerico a video (schermi touch)
    touch: bool,
    /// Riga dello scontrino scelta (si modifica sotto l'elenco)
    sel: Option<usize>,
    /// Cifre battute sul tastierino, in attesa di un tasto d'azione
    pad: String,
    /// Categoria del catalogo a tasselli ("" = tutte)
    cat: String,
    /// Articoli di cui si sono già mostrate le note fissate in questa vendita.
    pins_shown: std::collections::HashSet<i64>,
}

/// Vendita al banco non ancora conclusa, per riprenderla dopo una chiusura improvvisa.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Draft {
    pub cart: Vec<DocLine>,
    pub party: Option<Party>,
    pub customer_tax_code: String,
    pub lottery_code: String,
    pub refund: bool,
    pub refund_ref: RetailRef,
}

impl Default for State {
    fn default() -> Self {
        let today = chrono::Local::now().date_naive();
        State {
            sales_grid: Grid::new("banco-vendite"),
            tab: Tab::Till,
            cart: Vec::new(),
            pins_shown: Default::default(),
            code: String::new(),
            party: None,
            customer_tax_code: String::new(),
            lottery_code: String::new(),
            cash_given: Decimal::ZERO,
            electronic: Decimal::ZERO,
            refund: false,
            refund_ref: RetailRef::default(),
            invoice: None,
            last: None,
            pending: None,
            manual: None,
            confirm_cancel: None,
            confirm_emit: None,
            confirm_refund: None,
            confirm_closure: false,
            closing: None,
            from: today,
            to: today,
            focus_code: true,
            card_code: String::new(),
            gift_use: Decimal::ZERO,
            touch: false,
            sel: None,
            pad: String::new(),
            cat: String::new(),
        }
    }
}

/// Codice fiscale (o partita IVA) del cliente, per il documento commerciale.
fn tax_code_of(p: &Party) -> String {
    if p.tax_code.trim().is_empty() { p.vat_number.clone() } else { p.tax_code.clone() }
}

impl State {
    /// Cassa pronta per la vendita successiva: resta quello che riguarda il programma e non la
    /// vendita (scheda, tastierino, categoria, periodo) e i lavori in corso sul registratore.
    fn next_sale(&mut self) -> Self {
        State {
            touch: self.touch,
            cat: std::mem::take(&mut self.cat),
            last: self.last.take(),
            pending: self.pending.take(),
            closing: self.closing.take(),
            manual: self.manual.take(),
            from: self.from,
            to: self.to,
            ..Default::default()
        }
    }

    /// Cliente della vendita: il codice fiscale proposto segue il cliente, quello scritto a
    /// mano resta.
    fn set_party(&mut self, party: Option<Party>) {
        let before = self.party.as_ref().map(tax_code_of).unwrap_or_default();
        if self.customer_tax_code.trim().is_empty() || self.customer_tax_code == before {
            self.customer_tax_code = party.as_ref().map(tax_code_of).unwrap_or_default();
        }
        self.party = party;
    }

    /// Stato vuoto che porta con sé solo lo scontrino in invio al registratore e gli estremi
    /// da inserire (cambio utente: questi lavori non vanno persi).
    pub fn carry_over(&mut self) -> Self {
        State { pending: self.pending.take(), closing: self.closing.take(), manual: self.manual.take(), ..Default::default() }
    }

    /// Stato con una scheda già aperta: "vendite" o "corrispettivi".
    pub fn on_tab(name: &str) -> Self {
        let mut st = State::default();
        st.show_tab(name);
        st
    }

    /// Passa a una scheda ("cassa", "vendite" o "corrispettivi") senza toccare la vendita in
    /// corso né lo scontrino in invio al registratore.
    pub fn show_tab(&mut self, name: &str) {
        self.tab = match name {
            "vendite" => Tab::Sales,
            "corrispettivi" => Tab::Summary,
            _ => Tab::Till,
        };
    }

    /// La vendita in corso, da mettere da parte (vedi recovery.rs).
    pub fn draft(&self) -> Option<Draft> {
        (!self.cart.is_empty()).then(|| Draft {
            cart: self.cart.clone(),
            party: self.party.clone(),
            customer_tax_code: self.customer_tax_code.clone(),
            lottery_code: self.lottery_code.clone(),
            refund: self.refund,
            refund_ref: self.refund_ref.clone(),
        })
    }

    /// Riprende una vendita messa da parte.
    pub fn resume(&mut self, d: Draft) {
        self.tab = Tab::Till;
        self.cart = d.cart;
        self.party = d.party;
        self.customer_tax_code = d.customer_tax_code;
        self.lottery_code = d.lottery_code;
        self.refund = d.refund;
        self.refund_ref = d.refund_ref;
        self.sel = None;
    }

    /// Una domanda della cassa già aperta (prove a tutte le dimensioni).
    #[cfg(test)]
    pub fn asking(store: &openfatt_store::Store, what: &str) -> Self {
        let mut st = Self::demo(store);
        let id = store.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::RetailSale], ..Default::default() }).unwrap().first().map(|d| d.id).unwrap_or(0);
        match what {
            "annulla" => st.confirm_cancel = Some(id),
            "incerto" => st.confirm_emit = Some(id),
            "reso" => st.confirm_refund = Some(id),
            "chiusura" => st.confirm_closure = true,
            _ => unreachable!("{}", what),
        }
        st
    }

    /// Rinuncia alla vendita in corso.
    pub fn clear_cart(&mut self) {
        self.cart.clear();
        self.sel = None;
    }

    /// Righe della vendita in corso.
    pub fn cart_len(&self) -> usize {
        self.cart.len()
    }

    /// Il registratore sta lavorando: l'esito di uno scontrino va scritto in questo archivio, e
    /// quello della chiusura giornaliera va letto.
    pub fn sending(&self) -> Option<&'static str> {
        if self.pending.is_some() {
            Some("Invio dello scontrino al registratore di cassa...")
        } else {
            self.closing.is_some().then_some("Chiusura giornaliera del registratore di cassa...")
        }
    }
}

impl State {
    /// Cassa già avviata con qualche articolo e il tastierino (collaudi e immagini).
    pub fn demo(store: &openfatt_store::Store) -> Self {
        let vats = store.vat_codes().unwrap_or_default();
        let mut st = State { touch: true, ..Default::default() };
        for (code, qty) in [("SED01", 1), ("LED10", 4), ("COL01", 2)] {
            if let Some(p) = store.product_by_code(code).ok().flatten() {
                let i = add_product(&mut st, &p, &vats);
                st.cart[i].qty = Decimal::from(qty);
                st.sel = Some(i);
            }
        }
        st.cash_given = Decimal::from(250);
        // un cliente in ritardo con i pagamenti, per vedere anche l'avviso
        let today = chrono::Local::now().date_naive();
        st.party = store.parties(&Default::default()).unwrap_or_default().into_iter().find(|p| store.open_positions(p, today, None).is_ok_and(|x| x.urgent()));
        st
    }
}

pub fn rt_config(store: &openfatt_store::Store) -> RtConfig {
    store.get_setting("rt").unwrap_or_default()
}

/// Aliquote della cassa: i forfettari vendono senza IVA anche al banco, qualunque sia
/// l'aliquota nella scheda dell'articolo.
fn till_vats(store: &openfatt_store::Store) -> Vec<VatCode> {
    let vats = store.vat_codes().unwrap_or_default();
    if store.regime() == openfatt_store::Regime::Flat {
        let flat: Vec<VatCode> = vats.iter().filter(|v| v.active && v.natura.as_deref() == Some("N2.2")).cloned().collect();
        if !flat.is_empty() {
            return flat;
        }
    }
    vats
}

/// Aliquota di chi non ne ha una propria: la 22%, o quella dei forfettari.
fn usual_vat(vats: &[VatCode]) -> VatRef {
    vats.iter().find(|v| v.code == "22").or(vats.first().filter(|v| v.rate.is_zero())).map(VatRef::from_code).unwrap_or(VatRef { vat_id: None, rate: Decimal::from(22), natura: None, legal_ref: String::new(), split: false })
}

fn gross_price(p: &Product, vats: &[VatCode]) -> (Decimal, VatRef) {
    let v = p.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(VatRef::from_code).unwrap_or_else(|| usual_vat(vats));
    (round2(p.price * (Decimal::ONE + v.rate / Decimal::ONE_HUNDRED)), v)
}

/// Note fissate dell'articolo, la prima volta che entra nella vendita.
fn pin_product(st: &mut State, msgs: &mut super::Msgs, p: &Product) {
    if st.cart.is_empty() {
        st.pins_shown.clear();
    }
    if st.pins_shown.insert(p.id) {
        msgs.pin("product", p.id, format!("{} {}", p.code, p.description).trim().to_string());
    }
}

fn add_product(st: &mut State, p: &Product, vats: &[VatCode]) -> usize {
    add_product_variant(st, p, "", vats)
}

/// Prezzo IVA inclusa e sconti per il cliente della vendita (listino e condizioni).
fn retail_price(store: &openfatt_store::Store, party: Option<&Party>, p: &Product, qty: Decimal, rate: Decimal) -> Option<(Decimal, String, String)> {
    let party = party?;
    let q = store.quote(Some(party), p, qty, chrono::Local::now().date_naive(), false).ok()?;
    Some((round2(q.price * (Decimal::ONE + rate / Decimal::ONE_HUNDRED)), q.discounts, q.source))
}

/// Ricalcola i prezzi del carrello dopo la scelta del cliente. I prezzi e gli sconti battuti
/// dal cassiere, le etichette della bilancia e i resi restano come sono.
fn reprice_cart(store: &openfatt_store::Store, st: &mut State) {
    let vats = till_vats(store);
    for l in st.cart.iter_mut().filter(|l| !l.keeps_price()) {
        let Some(pid) = l.product_id else { continue };
        let Some(p) = store.product(pid).ok().flatten() else { continue };
        match retail_price(store, st.party.as_ref(), &p, l.qty, l.vat.rate) {
            Some((g, d, n)) => {
                l.unit_price = g;
                l.discounts = d;
                l.price_note = n;
            }
            None => {
                l.unit_price = gross_price(&p, &vats).0;
                l.discounts.clear();
                l.price_note.clear();
            }
        }
    }
}

/// Aggiunge l'articolo (o un pezzo alla riga uguale già presente); restituisce la riga.
/// Una riga con il prezzo o lo sconto battuto a mano, o di un lotto preciso, resta a sé.
fn add_product_variant(st: &mut State, p: &Product, variant: &str, vats: &[VatCode]) -> usize {
    if p.tracking != Tracking::Serial {
        if let Some(i) = st.cart.iter().rposition(|l| l.product_id == Some(p.id) && !l.keeps_price() && l.variant == variant && l.lot.is_empty()) {
            st.cart[i].qty += Decimal::ONE;
            return i;
        }
    }
    let (gross, vat) = gross_price(p, vats);
    st.cart.push(DocLine {
        product_id: Some(p.id),
        code: p.code.clone(),
        description: p.description.clone(),
        qty: Decimal::ONE,
        unit: p.unit.clone(),
        unit_price: gross,
        vat,
        unit_cost: p.cost,
        variant: variant.to_string(),
        ..Default::default()
    });
    st.cart.len() - 1
}

/// Articolo scelto o letto al banco. Un gruppo (kit) senza prezzo proprio si vende nei suoi
/// componenti, ognuno al suo prezzo: come riga sola varrebbe zero.
fn add_sold(store: &openfatt_store::Store, st: &mut State, p: &Product, variant: &str, qty: Decimal, vats: &[VatCode]) -> usize {
    if p.kind == ProductKind::Kit && p.price.is_zero() && !p.components.is_empty() {
        let mut last = None;
        for c in &p.components {
            let Some(cp) = store.product(c.product_id).ok().flatten() else { continue };
            let i = add_product(st, &cp, vats);
            st.cart[i].qty += c.qty * qty - Decimal::ONE;
            last = Some(i);
        }
        if let Some(i) = last {
            return i;
        }
    }
    let i = add_product_variant(st, p, variant, vats);
    st.cart[i].qty += qty - Decimal::ONE;
    i
}

/// Riga da un codice con dati variabili: peso o pezzi come quantità, prezzo dell'etichetta
/// (IVA compresa) come prezzo, lotto e seriale.
fn add_scanned(st: &mut State, hit: &openfatt_store::ScanHit, typed: Decimal, vats: &[VatCode]) -> usize {
    let p = &hit.product;
    let (gross, vat) = gross_price(p, vats);
    let mut l = DocLine {
        product_id: Some(p.id),
        code: p.code.clone(),
        description: p.description.clone(),
        qty: hit.qty(typed),
        unit: p.unit.clone(),
        unit_price: gross,
        vat,
        unit_cost: p.cost,
        variant: hit.variant.clone(),
        ..Default::default()
    };
    if let Some(price) = hit.label_unit_price() {
        l.unit_price = price;
        l.price_note = openfatt_core::scan::LABEL_PRICE_NOTE.into();
    }
    hit.apply_tracking(&mut l);
    st.cart.push(l);
    st.cart.len() - 1
}

/// Costruisce il documento della vendita dal carrello.
fn build_doc(st: &State) -> Document {
    let mut d = Document::new(DocKind::RetailSale);
    d.prices_include_vat = true;
    // niente bollo sul documento commerciale: con le operazioni esenti il totale a video
    // avrebbe 2 euro in più di quello registrato, e la vendita non si chiuderebbe
    d.stamp.mode = StampMode::No;
    d.lines = st.cart.clone();
    if st.refund {
        for l in d.lines.iter_mut() {
            l.qty = -l.qty.abs();
        }
    }
    if let Some(p) = &st.party {
        d.party_id = Some(p.id);
        d.party = p.clone();
    }
    d
}

/// Dati per il registratore a partire dalla vendita registrata.
pub fn receipt_from(doc: &Document, cfg: &RtConfig) -> Receipt {
    let info = doc.retail.clone().unwrap_or_default();
    let mut lines = Vec::new();
    for l in doc.lines.iter().filter(|l| l.kind == LineKind::Item) {
        let qty = l.qty.abs();
        let discounts = calc::parse_discounts(&l.discounts).unwrap_or_default();
        let full = round2(l.unit_price * qty);
        let net = round2(calc::apply_cascade(l.unit_price, &discounts) * qty);
        lines.push(ReceiptLine {
            description: l.description.clone(),
            qty,
            unit_price: l.unit_price,
            discount: full - net,
            discount_label: if l.discounts.is_empty() { String::new() } else { format!("SC {}%", l.discounts) },
            vat_rate: l.vat.rate,
            natura: l.vat.natura.clone(),
            department: cfg.department_for(l.vat.rate, l.vat.natura.as_deref()),
            refund: l.qty.is_sign_negative(),
        });
    }
    let mut payments = Vec::new();
    for p in &info.payments {
        let (kind, mut amount) = match p.method {
            RetailPayMethod::Cash => (PayKind::Cash, p.amount),
            RetailPayMethod::Electronic => (PayKind::Electronic, p.amount),
            RetailPayMethod::Ticket => (PayKind::Ticket, p.amount),
            RetailPayMethod::NotCollected => (PayKind::NotCollected, p.amount),
        };
        // il registratore calcola il resto sui contanti ricevuti
        if kind == PayKind::Cash && info.cash_given > amount {
            amount = info.cash_given;
        }
        payments.push(ReceiptPayment { kind, description: p.method.label().to_string(), amount: amount.abs() });
    }
    let total = calc::compute(doc).map(|t| t.total).unwrap_or_default();
    Receipt {
        lines,
        payments,
        total: total.abs(),
        change: info.change,
        customer_tax_code: info.customer_tax_code.clone(),
        lottery_code: info.lottery_code.clone(),
        courtesy_message: cfg.courtesy_message.clone(),
        refund_of: info.refund_of.as_ref().map(|r| (r.rt_serial.clone(), r.z_number.clone(), r.receipt_number.clone(), r.date.map(|d| d.format("%d-%m-%Y").to_string()).unwrap_or_default())),
        operator: cfg.operator,
    }
}

fn start_emission(cx: &mut Ctx, st: &mut State, doc: &Document) {
    let cfg = rt_config(cx.store);
    if matches!(cfg.driver, Driver::Manual) {
        st.manual = Some((doc.id, String::new(), String::new(), String::new()));
        return;
    }
    // il collegamento al registratore viene dall'archivio condiviso: parte solo se autorizzato
    // su questo computer (la vendita resta registrata, da emettere)
    if let Err(e) = crate::postazione::driver_approved(&cfg.driver) {
        let _ = cx.store.set_retail_outcome(doc.id, RtStatus::Failed, "", "", "", &e);
        cx.msgs.err(format!("Registratore: {}. La vendita è registrata: emetterla da 'Vendite' dopo l'autorizzazione.", e));
        return;
    }
    // si annota prima di mandarla: se il programma si ferma a metà, alla riapertura la vendita
    // è da controllare e non da emettere di nuovo a occhi chiusi
    if let Err(e) = cx.store.set_retail_unconfirmed(doc.id, "invio al registratore iniziato, esito non ricevuto") {
        cx.msgs.err(e.to_string());
        return;
    }
    let receipt = receipt_from(doc, &cfg);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(openfatt_pos::emit(&cfg, &receipt));
    });
    st.pending = Some((doc.id, rx));
}

/// Cosa fare con una vendita di cui il registratore non ha dato l'esito.
const UNCONFIRMED_HELP: &str = "Guardare se il documento commerciale è uscito: se sì, da 'Vendite' inserire i suoi estremi con 'Estremi a mano'; se no, premere 'Emetti'.";

/// Raccoglie l'esito dello scontrino in invio al registratore. Si chiama a ogni ridisegno del
/// programma, qualunque sia la schermata: altrimenti, cambiando schermata prima della risposta,
/// la vendita resterebbe "da emettere" anche se il documento commerciale è stato stampato.
pub fn poll_emission(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    if let Some(rx) = &st.closing {
        match rx.try_recv() {
            Ok(r) => {
                st.closing = None;
                match r {
                    Ok(m) => cx.msgs.ok(m),
                    Err(e) if e.unconfirmed() => cx.msgs.err(format!("Chiusura giornaliera non confermata: {}. Controllare sul registratore se il rapporto è stato stampato prima di ripeterla.", e)),
                    Err(e) => cx.msgs.err(format!("Chiusura giornaliera non eseguita: {}", e)),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            Err(_) => {
                st.closing = None;
                cx.msgs.err("Chiusura giornaliera interrotta: controllare sul registratore se il rapporto è stato stampato");
            }
        }
    }
    let Some((id, rx)) = &st.pending else { return };
    match rx.try_recv() {
        Ok(result) => {
            let id = *id;
            st.pending = None;
            match result {
                Ok(o) => {
                    let status = if o.simulated { RtStatus::Simulated } else { RtStatus::Printed };
                    // esito di un invio autorizzato quando è partito: si annota comunque
                    let r = cx.store.as_system(|| cx.store.set_retail_outcome(id, status, &o.serial, &o.z_number, &o.receipt_number, &o.message));
                    if cx.msgs.check(r, "").is_some() {
                        if o.simulated {
                            cx.msgs.warn(format!("Simulazione: {} (nessun documento fiscale emesso)", o.message));
                        } else {
                            cx.msgs.ok(format!("Documento commerciale emesso. {}", o.message));
                        }
                    }
                }
                Err(e) if e.unconfirmed() => {
                    let _ = cx.store.as_system(|| cx.store.set_retail_unconfirmed(id, e.message()));
                    cx.msgs.err(format!("Il registratore non ha confermato lo scontrino: {}. {}", e, UNCONFIRMED_HELP));
                }
                Err(e) => {
                    let _ = cx.store.as_system(|| cx.store.set_retail_outcome(id, RtStatus::Failed, "", "", "", e.message()));
                    cx.msgs.err(format!("Registratore: {}. La vendita è registrata: riprovare da 'Vendite' o inserire gli estremi a mano.", e));
                }
            }
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        Err(_) => {
            // l'invio si è fermato senza dire nulla: la vendita resta segnata come incerta
            st.pending = None;
            cx.msgs.err(format!("Invio al registratore interrotto. {}", UNCONFIRMED_HELP));
        }
    }
}

/// Avvia la chiusura giornaliera: la stampa può durare decine di secondi, il programma resta
/// usabile.
fn start_closure(cx: &mut Ctx, st: &mut State) {
    let cfg = rt_config(cx.store);
    if let Err(e) = crate::postazione::driver_approved(&cfg.driver) {
        cx.msgs.err(e);
        return;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(openfatt_pos::daily_closure(&cfg));
    });
    st.closing = Some(rx);
}

/// Prepara nella cassa il reso di una vendita: stesse righe e stessi prezzi, stesso cliente.
fn start_refund(cx: &mut Ctx, st: &mut State, id: i64) {
    let Some(d) = cx.msgs.check(cx.store.document(id), "") else { return };
    let r = d.retail.clone().unwrap_or_default();
    // reso già fatto (anche in parte) per lo stesso scontrino: si dice, decide il cassiere
    if !r.receipt_number.trim().is_empty() {
        let same = |x: &RetailRef| x.rt_serial == r.rt_serial && x.z_number == r.z_number && x.receipt_number == r.receipt_number;
        let today = chrono::Local::now().date_naive();
        let done: Decimal = cx.store.retail_sales(d.date, today).unwrap_or_default().iter().filter(|x| x.status != DocStatus::Cancelled && x.retail.as_ref().and_then(|r| r.refund_of.as_ref()).is_some_and(same)).filter_map(|x| calc::compute(x).ok()).map(|t| t.total.abs()).sum();
        if !done.is_zero() {
            cx.msgs.warn(format!("Per lo scontrino {} risultano già resi per € {}", r.reference(), eur(done)));
        }
    }
    let cart = d
        .lines
        .iter()
        .filter(|l| l.kind == LineKind::Item)
        .cloned()
        .map(|mut l| {
            l.id = 0;
            if l.product_id.is_some() {
                l.price_note = openfatt_core::pricing::SOLD_PRICE.into();
            }
            l
        })
        .collect();
    *st = State {
        cart,
        party: d.party_id.map(|_| d.party.clone()),
        customer_tax_code: r.customer_tax_code.clone(),
        refund: true,
        refund_ref: RetailRef { rt_serial: r.rt_serial.clone(), z_number: r.z_number.clone(), receipt_number: r.receipt_number.clone(), date: Some(d.date) },
        ..st.next_sale()
    };
}

fn windows(ui: &egui::Ui, cx: &mut Ctx, st: &mut State) {
    let mut close = false;
    if let Some((id, serial, z, n)) = &mut st.manual {
        crate::ui::theme::window("Estremi del documento commerciale").anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
            ui.label("Battere la vendita sul registratore telematico e riportare i dati stampati sul documento commerciale.");
            egui::Grid::new("manual_rt").num_columns(2).show(ui, |ui| {
                ui.label("Matricola RT");
                ui.text_edit_singleline(serial);
                ui.end_row();
                ui.label("N. chiusura (Z)");
                ui.text_edit_singleline(z);
                ui.end_row();
                ui.label("N. documento");
                ui.text_edit_singleline(n);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::CHECK, "Registra").clicked() {
                    if n.trim().is_empty() {
                        cx.msgs.warn("Indicare almeno il numero del documento");
                    } else if cx.msgs.check(cx.store.set_retail_outcome(*id, RtStatus::Manual, serial, z, n, "Inserito manualmente"), "Estremi registrati").is_some() {
                        close = true;
                    }
                }
                if theme::button(ui, "", "Più tardi").clicked() {
                    close = true;
                }
            });
        });
    }
    if close {
        st.manual = None;
    }
    let mut close_inv = false;
    if let Some((id, party)) = &mut st.invoice {
        crate::ui::theme::window("Fattura per una vendita al banco").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            ui.label("La fattura riprende righe e data della vendita e riporta gli estremi del documento commerciale. La vendita esce dai corrispettivi del giorno (l'imposta va con la fattura); merce e incasso restano quelli del banco.");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Cliente");
                let cur = party.as_ref().map(|p| p.display_name()).unwrap_or_default();
                if let Some(p) = widgets::party_picker(ui, cx.store, "receipt_invoice_party", &cur, Some(PartyRole::Customer), 320.0) {
                    *party = Some(p);
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let ready = party.is_some();
                if theme::primary_enabled(ui, ready, icon::CHECK, "Crea fattura").clicked() {
                    if let Some(p) = party.as_ref() {
                        if let Some(inv) = cx.msgs.check(cx.store.invoice_from_receipt(*id, p), "Fattura creata in bozza: controllarla ed emetterla") {
                            cx.nav.push(Nav::OpenDocument(inv.id));
                            close_inv = true;
                        }
                    }
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close_inv = true;
                }
            });
        });
    }
    if close_inv {
        st.invoice = None;
    }
    if let Some(id) = st.confirm_cancel {
        let sale = cx.store.document(id).ok();
        let name = sale.as_ref().map(|d| format!("n. {} del {}", d.number_label(), d.date.format("%d/%m/%Y"))).unwrap_or_default();
        let mut text = format!("Annullare la vendita {}? Merce, incasso, punti e buoni vengono stornati. Possibile solo se il documento commerciale non è stato emesso.", name);
        if sale.and_then(|d| d.retail).is_some_and(|r| r.unconfirmed()) {
            text.push_str("\n\nIl registratore non ha confermato lo scontrino: controllare prima che non sia uscito.");
        }
        match widgets::confirm(ui.ctx(), "Annulla vendita", &text) {
            Some(true) => {
                cx.msgs.check(cx.store.cancel_retail_sale(id), "Vendita annullata");
                st.confirm_cancel = None;
            }
            Some(false) => st.confirm_cancel = None,
            None => {}
        }
    }
    if let Some(id) = st.confirm_emit {
        match widgets::confirm(ui.ctx(), "Esito incerto", "L'invio precedente non ha avuto conferma: il documento commerciale può essere già uscito. Se è uscito, annullare qui e usare 'Estremi a mano'.\n\nMandare di nuovo la vendita al registratore?") {
            Some(true) => {
                st.confirm_emit = None;
                if let Some(d) = cx.msgs.check(cx.store.document(id), "") {
                    start_emission(cx, st, &d);
                }
            }
            Some(false) => st.confirm_emit = None,
            None => {}
        }
    }
    if let Some(id) = st.confirm_refund {
        let n = st.cart.len();
        match widgets::confirm(ui.ctx(), "Vendita in corso", &format!("Alla cassa c'è una vendita non chiusa ({}): iniziando il reso si perde. Iniziare il reso?", widgets::count(n, "riga", "righe"))) {
            Some(true) => start_refund(cx, st, id),
            Some(false) => st.confirm_refund = None,
            None => {}
        }
    }
    if st.confirm_closure {
        match widgets::confirm(ui.ctx(), "Chiusura giornaliera", "Il registratore stampa il rapporto Z, azzera i totali del giorno e trasmette i corrispettivi all'Agenzia delle Entrate: non si può annullare. Eseguirla adesso?") {
            Some(true) => {
                st.confirm_closure = false;
                start_closure(cx, st);
            }
            Some(false) => st.confirm_closure = false,
            None => {}
        }
    }
}

/// Display del totale: fondo scuro come il visore di una cassa.
struct Display {
    back: Color32,
    label: Color32,
    amount: Color32,
    refund: Color32,
}

/// (con il tema scuro si disegnano i colori che alla fine diventano gli stessi, vedi dark.rs)
fn display() -> Display {
    let c = Color32::from_rgb;
    if super::dark::active() {
        Display { back: Color32::WHITE, label: theme::MUTED, amount: c(0x00, 0x7a, 0x36), refund: c(0x8a, 0x4f, 0x00) }
    } else {
        Display { back: c(0x17, 0x1b, 0x22), label: c(0x9a, 0xa3, 0xaf), amount: c(0x6e, 0xe7, 0xa0), refund: c(0xfb, 0xbf, 0x72) }
    }
}

/// Colori per riconoscere a colpo d'occhio le categorie del catalogo.
const CAT_COLORS: [Color32; 8] = [
    Color32::from_rgb(0x3b, 0x82, 0xf6),
    Color32::from_rgb(0x10, 0xb9, 0x81),
    Color32::from_rgb(0xf5, 0x9e, 0x0b),
    Color32::from_rgb(0x8b, 0x5c, 0xf6),
    Color32::from_rgb(0xef, 0x44, 0x44),
    Color32::from_rgb(0x06, 0xb6, 0xd4),
    Color32::from_rgb(0xec, 0x48, 0x99),
    Color32::from_rgb(0x84, 0xcc, 0x16),
];

/// Categoria "tutti gli articoli" del catalogo.
const ALL: &str = "*";

fn top_category(p: &Product) -> String {
    p.category.split('>').next().unwrap_or("").trim().to_string()
}

fn cat_color(cats: &[String], cat: &str) -> Color32 {
    match cats.iter().position(|c| c == cat) {
        Some(i) => CAT_COLORS[i % CAT_COLORS.len()],
        None => theme::CONTROL,
    }
}

/// Codice letto o battuto nel campo in alto (Invio): codice a barre, codice articolo o,
/// se la ricerca trova un solo articolo, quello. "3*codice" = quantità 3.
fn enter_code(cx: &mut Ctx, st: &mut State, vats: &[VatCode]) {
    let (qty, code) = match st.code.split_once('*') {
        Some((q, c)) => (openfatt_core::money::parse_dec(q).unwrap_or(Decimal::ONE), c.trim().to_string()),
        None => (Decimal::ONE, st.code.trim().to_string()),
    };
    let idx = match cx.store.find_scanned(&code) {
        Ok(Some(hit)) if hit.distinct_line() => {
            // etichetta della bilancia o GS1-128: una riga per lettura
            pin_product(st, cx.msgs, &hit.product);
            Some(add_scanned(st, &hit, qty, vats))
        }
        Ok(Some(hit)) => {
            pin_product(st, cx.msgs, &hit.product);
            Some(add_sold(cx.store, st, &hit.product, &hit.variant, hit.qty(qty), vats))
        }
        // un codice di sole cifre viene dal lettore: se non c'è, non si cerca per somiglianza
        _ if code.chars().all(|c| c.is_ascii_digit()) => {
            cx.msgs.warn(format!("Articolo '{}' non trovato", code));
            None
        }
        _ => match cx.store.products_page(&code, false, 2).unwrap_or_default().as_slice() {
            [p] => {
                pin_product(st, cx.msgs, p);
                Some(add_sold(cx.store, st, p, "", qty, vats))
            }
            [] => {
                cx.msgs.warn(format!("Articolo '{}' non trovato", code));
                None
            }
            _ => {
                // più articoli: la ricerca resta e si tocca quello giusto fra i tasselli
                cx.msgs.warn("Più articoli corrispondono: toccare quello giusto");
                st.focus_code = true;
                return;
            }
        },
    };
    if let Some(i) = idx {
        if st.party.is_some() {
            reprice_cart(cx.store, st);
        }
        st.sel = Some(i);
    }
    st.code.clear();
    st.focus_code = true;
}

/// Articolo toccato nel catalogo.
fn pick(cx: &mut Ctx, st: &mut State, p: &Product, vats: &[VatCode]) {
    pin_product(st, cx.msgs, p);
    let i = add_sold(cx.store, st, p, "", Decimal::ONE, vats);
    if st.party.is_some() {
        reprice_cart(cx.store, st);
    }
    st.sel = Some(i);
    st.focus_code = true;
    if !p.variants.is_empty() {
        cx.msgs.warn("Articolo con varianti: scegliere la variante nella riga dello scontrino");
    }
}

fn till(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let vats = till_vats(cx.store);
    if st.sel.is_some_and(|i| i >= st.cart.len()) {
        st.sel = None;
    }
    let right = (ui.available_width() * 0.36).clamp(380.0, 520.0);
    let side = egui::SidePanel::right("banco_conto").resizable(false).exact_width(right).show_separator_line(false);
    theme::panel(ui, side, egui::Frame::new().inner_margin(egui::Margin { left: 14, ..Default::default() }), |ui| bill(ui, cx, st, &vats));
    theme::panel(ui, egui::CentralPanel::default(), egui::Frame::new(), |ui| catalog(ui, cx, st, &vats));
}

/// Parte sinistra: campo del codice, categorie e tasselli degli articoli, tastierino.
fn catalog(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, vats: &[VatCode]) {
    let t = theme::tint();
    // icona a sinistra, pulsanti a destra e il campo del codice in tutto lo spazio che resta
    // (con una larghezza fissa, a finestra stretta finiva sopra i pulsanti): se è poco, i
    // pulsanti restano con la sola icona, perché il campo è quello che serve di più
    let tight = ui.available_width() < 560.0;
    let name = |text: &'static str| if tight { "" } else { text };
    ui.horizontal(|ui| {
        ui.set_min_height(39.0);
        ui.label(RichText::new(icon::BARCODE).size(26.0).color(t.main));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.scope(|ui| {
                theme::tool_visuals(ui);
                ui.toggle_value(&mut st.touch, RichText::new(if tight { icon::NUMPAD.to_string() } else { format!("{}  Tastierino", icon::NUMPAD) }).family(theme::medium_family()))
                    .on_hover_text("Tastierino numerico a video per schermi touch: quantità, prezzo, sconto e contanti");
            });
            if theme::ghost(ui, !st.cart.is_empty(), icon::TRASH, name("Svuota")).on_hover_text("Svuota: toglie tutte le righe e ricomincia la vendita").clicked() {
                // l'invio in corso al registratore della vendita precedente non va perso
                *st = st.next_sale();
            }
            if theme::ghost(ui, true, icon::PLUS, name("Voce libera")).on_hover_text("Voce libera: una riga senza articolo, con descrizione e prezzo a mano").clicked() {
                st.cart.push(DocLine { description: "Vendita".into(), qty: Decimal::ONE, vat: usual_vat(vats), ..Default::default() });
                st.sel = Some(st.cart.len() - 1);
            }
            if !st.code.is_empty() && theme::icon_button(ui, icon::X, "Cancella la ricerca").clicked() {
                st.code.clear();
                st.focus_code = true;
            }
            // il margine interno del campo (10 + 10) è in più rispetto alla larghezza chiesta
            let w = (ui.available_width() - 20.0).max(80.0);
            let font = egui::TextStyle::Heading.resolve(ui.style());
            let fits = |t: &str| ui.fonts(|f| f.layout_no_wrap(t.into(), font.clone(), theme::INK).size().x) <= w;
            let hint = ["Leggi il codice a barre o scrivi per cercare", "Codice o ricerca"].into_iter().find(|t| fits(t)).unwrap_or("Codice");
            let r = widgets::sized(ui, egui::TextEdit::singleline(&mut st.code).hint_text(hint).font(egui::TextStyle::Heading).margin(egui::vec2(10.0, 7.0)), w).on_hover_text("Leggi il codice a barre o scrivi per cercare: Invio aggiunge l'articolo");
            if st.focus_code {
                r.request_focus();
                st.focus_code = false;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !st.code.trim().is_empty() {
                enter_code(cx, st, vats);
            }
        });
    });
    ui.add_space(10.0);

    let search = st.code.split_once('*').map(|(_, c)| c).unwrap_or(&st.code).trim().to_string();
    let (all, _) = super::memo(ui.ctx(), "banco_catalogo", cx.store.generation(), (), || {
        cx.store.products_page("", false, 2000).unwrap_or_default().into_iter().filter(|p| p.price > Decimal::ZERO).collect::<Vec<_>>()
    });
    let (found, _) = super::memo(ui.ctx(), "banco_ricerca", cx.store.generation(), search.clone(), || {
        if search.is_empty() {
            Vec::new()
        } else {
            cx.store.products_page(&search, false, 120).unwrap_or_default()
        }
    });
    let mut cats: Vec<String> = all.iter().map(top_category).filter(|c| !c.is_empty()).collect();
    cats.sort();
    cats.dedup();
    if st.cat != ALL && !cats.contains(&st.cat) {
        st.cat = ALL.to_string();
    }

    // a finestra stretta le categorie diventano un menu: accanto al tastierino non resterebbe
    // spazio per gli articoli
    let room = ui.available_width() - if st.touch { 262.0 } else { 0.0 };
    let side_cats = room >= 190.0 + 170.0;
    if st.touch {
        let side = egui::SidePanel::right("banco_tastierino").resizable(false).exact_width(250.0).show_separator_line(false);
        theme::panel(ui, side, egui::Frame::new().inner_margin(egui::Margin { left: 12, ..Default::default() }), |ui| keypad(ui, cx, st));
    }
    if search.is_empty() && !cats.is_empty() && side_cats {
        let side = egui::SidePanel::left("banco_categorie").resizable(false).exact_width(180.0).show_separator_line(false);
        theme::panel(ui, side, egui::Frame::new().inner_margin(egui::Margin { right: 10, ..Default::default() }), |ui| {
            egui::ScrollArea::vertical().id_salt("banco_cat").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let n_all = all.len();
                if category_button(ui, "Tutti", n_all, theme::INK_SOFT, st.cat == ALL).clicked() {
                    st.cat = ALL.to_string();
                }
                for c in &cats {
                    let n = all.iter().filter(|p| top_category(p) == *c).count();
                    if category_button(ui, c, n, cat_color(&cats, c), st.cat == *c).clicked() {
                        st.cat = c.clone();
                    }
                }
            });
        });
    }
    theme::panel(ui, egui::CentralPanel::default(), egui::Frame::new(), |ui| {
        if search.is_empty() && !cats.is_empty() && !side_cats {
            let shown = if st.cat == ALL { "Tutte le categorie" } else { st.cat.as_str() }.to_string();
            egui::ComboBox::from_id_salt("banco_categoria").width((ui.available_width() - 8.0).max(60.0)).selected_text(shown).truncate().show_ui(ui, |ui| {
                ui.selectable_value(&mut st.cat, ALL.to_string(), "Tutte le categorie");
                for c in &cats {
                    ui.selectable_value(&mut st.cat, c.clone(), c);
                }
            });
            ui.add_space(4.0);
        }
        let list: Vec<&Product> = if !search.is_empty() {
            found.iter().collect()
        } else {
            all.iter().filter(|p| st.cat == ALL || top_category(p) == st.cat).collect()
        };
        if !search.is_empty() {
            ui.label(theme::muted(format!("{} per «{}» · Invio aggiunge il codice letto o l'unico trovato", widgets::count(list.len(), "articolo", "articoli"), search)).size(12.0));
            ui.add_space(4.0);
        }
        if list.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(icon::SQUARES_FOUR).size(40.0).color(theme::CONTROL));
                ui.label(theme::muted(if search.is_empty() { "Nessun articolo con prezzo di vendita: aggiungerli in Prodotti" } else { "Nessun articolo trovato" }));
            });
            return;
        }
        const LIMIT: usize = 240;
        let mut picked = None;
        egui::ScrollArea::vertical().id_salt("banco_tasselli").auto_shrink([false, false]).show(ui, |ui| {
            let gap = 8.0;
            let avail = ui.available_width() - 4.0;
            let cols = ((avail + gap) / (150.0 + gap)).floor().max(1.0) as usize;
            let w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(60.0);
            for row in list.chunks(cols).take(LIMIT.div_ceil(cols)) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for p in row {
                        let (g, _) = gross_price(p, vats);
                        if tile(ui, p, g, cat_color(&cats, &top_category(p)), egui::vec2(w, 96.0)).clicked() {
                            picked = Some((*p).clone());
                        }
                    }
                });
                ui.add_space(gap - ui.spacing().item_spacing.y);
            }
            if list.len() > LIMIT {
                ui.label(theme::muted(match list.len() - LIMIT {
                    1 => "Un altro articolo: scegliere una categoria o cercare".to_string(),
                    n => format!("Altri {} articoli: scegliere una categoria o cercare", n),
                }));
            }
        });
        if let Some(p) = picked {
            pick(cx, st, &p, vats);
        }
    });
}

/// Voce dell'elenco delle categorie: filo colorato, nome e numero di articoli.
fn category_button(ui: &mut egui::Ui, name: &str, n: usize, color: Color32, selected: bool) -> egui::Response {
    let t = theme::tint();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 48.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if selected { t.soft } else if resp.hovered() { t.hover } else { theme::SURFACE };
        let stroke = Stroke::new(1.0_f32, if selected { t.main } else { theme::BORDER });
        let p = ui.painter();
        p.rect(rect, 6, fill, stroke, egui::StrokeKind::Inside);
        p.rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 10.0), egui::vec2(4.0, rect.height() - 20.0)), 2, color);
        let count = p.layout_no_wrap(n.to_string(), egui::FontId::proportional(12.0), theme::MUTED);
        let max_w = rect.width() - 30.0 - count.size().x - 8.0;
        let mut job = egui::text::LayoutJob::single_section(name.to_string(), egui::TextFormat { font_id: egui::FontId::new(15.0, theme::medium_family()), color: theme::INK, ..Default::default() });
        job.wrap = egui::text::TextWrapping { max_width: max_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let text = ui.fonts(|f| f.layout_job(job));
        p.galley(egui::pos2(rect.left() + 18.0, rect.center().y - text.size().y / 2.0), text, theme::INK);
        p.galley(egui::pos2(rect.right() - 10.0 - count.size().x, rect.center().y - count.size().y / 2.0), count, theme::MUTED);
    }
    resp.on_hover_text(name)
}

/// Tassello di un articolo: banda della categoria, codice, prezzo IVA compresa e descrizione.
fn tile(ui: &mut egui::Ui, p: &Product, price: Decimal, color: Color32, size: egui::Vec2) -> egui::Response {
    let t = theme::tint();
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let pressed = resp.is_pointer_button_down_on();
        let fill = if pressed { t.soft } else if resp.hovered() { t.hover } else { theme::SURFACE };
        let stroke = Stroke::new(1.0_f32, if resp.hovered() { t.main } else { theme::BORDER });
        let pt = ui.painter();
        pt.rect(rect, 8, fill, stroke, egui::StrokeKind::Inside);
        pt.rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 5.0)), egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, color);
        let price = pt.layout_no_wrap(format!("€ {}", eur(price)), egui::FontId::new(16.0, theme::bold_family()), theme::INK);
        let price_w = price.size().x;
        pt.galley(egui::pos2(rect.right() - 10.0 - price_w, rect.top() + 12.0), price, theme::INK);
        let mut job = egui::text::LayoutJob::single_section(p.code.clone(), egui::TextFormat { font_id: egui::FontId::proportional(11.0), color: theme::MUTED, ..Default::default() });
        job.wrap = egui::text::TextWrapping { max_width: (rect.width() - price_w - 28.0).max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let code = ui.fonts(|f| f.layout_job(job));
        pt.galley(egui::pos2(rect.left() + 10.0, rect.top() + 15.0), code, theme::MUTED);
        let mut job = egui::text::LayoutJob::single_section(p.description.clone(), egui::TextFormat { font_id: egui::FontId::new(13.0, theme::medium_family()), color: theme::INK_SOFT, ..Default::default() });
        job.wrap = egui::text::TextWrapping { max_width: rect.width() - 20.0, max_rows: 3, break_anywhere: false, overflow_character: Some('…') };
        let desc = ui.fonts(|f| f.layout_job(job));
        pt.galley(egui::pos2(rect.left() + 10.0, rect.bottom() - 9.0 - desc.size().y), desc, theme::INK_SOFT);
    }
    resp.on_hover_text(format!("{} {}", p.code, p.description))
}

/// Tasto del tastierino.
fn pad_key(ui: &mut egui::Ui, label: &str, size: egui::Vec2, action: bool) -> egui::Response {
    ui.scope(|ui| {
        theme::tool_visuals(ui);
        let t = theme::tint();
        let text = if action { RichText::new(label).size(15.0).family(theme::medium_family()).color(t.dark) } else { RichText::new(label).size(22.0).family(theme::medium_family()).color(theme::INK) };
        ui.add(egui::Button::new(text).min_size(size))
    })
    .inner
}

/// Tastierino a video: si battono le cifre, poi il tasto dice dove vanno.
fn keypad(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let screen = display();
    egui::Frame::new().fill(screen.back).corner_radius(8).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
        let w = ui.available_width();
        ui.allocate_ui_with_layout(egui::vec2(w, 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.set_min_size(egui::vec2(w, 40.0));
            ui.label(RichText::new(if st.pad.is_empty() { "0" } else { st.pad.as_str() }).size(30.0).family(theme::bold_family()).color(screen.amount));
        });
    });
    let target = match st.sel.and_then(|i| st.cart.get(i)) {
        Some(l) => format!("Riga: {}", widgets::truncate(&l.description, 30)),
        None => "Toccare una riga dello scontrino".to_string(),
    };
    ui.label(theme::muted(target).size(12.0));
    ui.add_space(4.0);
    let gap = 6.0;
    ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
    let w = (ui.available_width() - 2.0 * gap) / 3.0;
    let mut key: Option<&str> = None;
    for row in [["7", "8", "9"], ["4", "5", "6"], ["1", "2", "3"], [",", "0", "back"]] {
        ui.horizontal(|ui| {
            for k in row {
                let label = if k == "back" { icon::BACKSPACE } else { k };
                if pad_key(ui, label, egui::vec2(w, 52.0), false).clicked() {
                    key = Some(k);
                }
            }
        });
    }
    ui.add_space(6.0);
    let w2 = (ui.available_width() - gap) / 2.0;
    for row in [[("Quantità", "qty"), ("Prezzo", "price")], [("Sconto %", "disc"), ("Contanti", "cash")], [("Cancella", "clear"), ("Togli riga", "del")]] {
        ui.horizontal(|ui| {
            for (label, k) in row {
                if pad_key(ui, label, egui::vec2(w2, 46.0), true).clicked() {
                    key = Some(k);
                }
            }
        });
    }
    let Some(k) = key else { return };
    match k {
        "back" => {
            st.pad.pop();
        }
        "clear" => st.pad.clear(),
        "," => {
            if !st.pad.contains(',') && st.pad.len() < 10 {
                if st.pad.is_empty() {
                    st.pad.push('0');
                }
                st.pad.push(',');
            }
        }
        d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => {
            if st.pad.len() < 10 {
                st.pad.push_str(d);
            }
        }
        "cash" => {
            st.cash_given = openfatt_core::money::parse_dec(&st.pad).unwrap_or_default();
            st.pad.clear();
        }
        "del" => match st.sel {
            Some(i) if i < st.cart.len() => {
                st.cart.remove(i);
                st.sel = None;
            }
            _ => cx.msgs.warn("Toccare prima la riga dello scontrino da togliere"),
        },
        action => {
            let Some(l) = st.sel.and_then(|i| st.cart.get_mut(i)) else {
                cx.msgs.warn("Toccare prima una riga dello scontrino");
                return;
            };
            let v = openfatt_core::money::parse_dec(&st.pad);
            match (action, v) {
                ("disc", _) => {
                    l.discounts = st.pad.trim_end_matches(',').to_string();
                    l.discount_by_hand();
                }
                ("qty", Some(v)) if v > Decimal::ZERO => l.qty = v,
                ("price", Some(v)) => {
                    l.unit_price = v;
                    l.price_by_hand();
                }
                _ => {
                    cx.msgs.warn("Battere prima il numero sul tastierino");
                    return;
                }
            }
            st.pad.clear();
        }
    }
}

/// Parte destra: display del totale, scontrino, riga scelta, pagamento e chiusura.
fn bill(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, vats: &[VatCode]) {
    let t = theme::tint();
    let mut doc = build_doc(st);
    let totals = calc::compute(&doc);
    let total = totals.as_ref().map(|t| t.total).unwrap_or_default();
    let due = total.abs();
    // carta fedeltà o buono regalo
    let card = if st.card_code.trim().is_empty() { None } else { cx.store.card_by_code(&st.card_code).ok().flatten() };
    let (points, credit) = card.as_ref().map(|c| cx.store.card_balance(c.id).unwrap_or_default()).unwrap_or_default();
    let is_gift = card.as_ref().map(|c| c.kind == openfatt_store::CardKind::Gift).unwrap_or(false);
    let today = chrono::Local::now().date_naive();
    let card_off = card.as_ref().and_then(|c| match c.expiry {
        _ if !c.active => Some("non attiva".to_string()),
        Some(e) if e < today => Some(format!("scaduta il {}", e.format("%d/%m/%Y"))),
        _ => None,
    });
    if is_gift {
        // in un reso il credito torna sul buono; in una vendita si spende quello che c'è
        let max = if st.refund { due } else if card_off.is_some() { Decimal::ZERO } else { credit.max(Decimal::ZERO).min(due) };
        st.gift_use = st.gift_use.min(max);
    }
    let gift = if is_gift { st.gift_use.min(due) } else { Decimal::ZERO };
    let due_before_gift = due;
    let due = due - gift;
    let cash_part = (due - st.electronic.min(due)).max(Decimal::ZERO);
    let change = if st.cash_given > cash_part { st.cash_given - cash_part } else { Decimal::ZERO };
    let missing = if st.cash_given.is_zero() { Decimal::ZERO } else { (cash_part - st.cash_given).max(Decimal::ZERO) };

    // --- display ---
    let low = ui.available_height() < 560.0;
    let screen = display();
    egui::Frame::new().fill(screen.back).corner_radius(10).inner_margin(egui::Margin::symmetric(18, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(if st.refund { "DA RESTITUIRE" } else { "TOTALE" }).size(13.0).family(theme::medium_family()).color(screen.label));
                let pieces: Decimal = st.cart.iter().map(|l| l.qty.abs()).sum();
                let n = st.cart.len();
                ui.label(RichText::new(format!("{} {} · {} pz", n, if n == 1 { "riga" } else { "righe" }, fmt_it_trim(pieces, 0, 3))).size(12.0).color(screen.label));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("€ {}", eur(due_before_gift))).size(if low { 36.0 } else { 44.0 }).family(theme::bold_family()).color(if st.refund { screen.refund } else { screen.amount }));
            });
        });
        match &totals {
            Ok(tt) if !tt.vat_rows.is_empty() => {
                let rows: Vec<String> = tt.vat_rows.iter().map(|r| format!("{} imp. {} IVA {}", r.natura.clone().unwrap_or_else(|| format!("{}%", fmt_it_trim(r.rate, 0, 2))), eur(r.taxable.abs()), eur(r.tax.abs()))).collect();
                ui.label(RichText::new(rows.join("   ·   ")).size(11.0).color(screen.label));
            }
            Ok(_) => {}
            Err(e) => {
                ui.label(RichText::new(e.to_string()).color(screen.refund));
            }
        }
        if !gift.is_zero() {
            ui.label(RichText::new(format!("Buono − € {}   ·   da pagare € {}", eur(gift), eur(due))).size(14.0).family(theme::medium_family()).color(screen.amount));
        }
    });
    ui.add_space(10.0);

    // --- in basso: pagamento, cliente, chiusura ---
    // a finestra bassa la parte del pagamento scorre (lasciando spazio allo scontrino, alla riga
    // che si sta modificando e a "Chiudi vendita"): nulla finisce sotto la barra di stato. Il
    // resto da dare si legge sempre: sopra "Chiudi vendita" o, se manca il posto, nel pulsante
    let avail = ui.available_height();
    let roomy = avail > 330.0;
    let receipt_min = match (st.sel.is_some(), roomy) {
        (true, true) => 200.0,
        (true, false) => 110.0,
        _ => 90.0,
    };
    let pay_max = (avail - if roomy { 146.0 } else { 90.0 } - receipt_min).max(48.0);
    let change_box = |ui: &mut egui::Ui| {
        egui::Frame::new().fill(theme::RAISED).stroke(Stroke::new(1.0_f32, theme::BORDER)).corner_radius(8).inner_margin(egui::Margin::symmetric(14, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                let (label, amount, color) = if missing > Decimal::ZERO { ("Mancano", missing, RED) } else { ("Resto", change, GREEN) };
                ui.label(theme::medium(label).size(17.0).color(color));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(theme::bold(format!("€ {}", eur(amount))).size(28.0).color(color));
                });
            });
        });
    };
    let bottom = egui::TopBottomPanel::bottom("banco_pagamento").resizable(false).show_separator_line(false);
    theme::panel(ui, bottom, egui::Frame::new().inner_margin(egui::Margin { top: 8, ..Default::default() }), |ui| {
            egui::ScrollArea::vertical().id_salt("banco_pagamento_scorre").max_height(pay_max).auto_shrink([false, true]).show(ui, |ui| {
            let gap = 8.0;
            ui.spacing_mut().item_spacing.x = gap;
            let half = (ui.available_width() - gap) / 2.0;
            ui.horizontal(|ui| {
                let cash_on = st.electronic.is_zero() && !st.cash_given.is_zero();
                if pay_button(ui, icon::MONEY, "Contanti esatti", cash_on, egui::vec2(half, 46.0)).clicked() {
                    st.electronic = Decimal::ZERO;
                    st.cash_given = due;
                }
                let card_on = !due.is_zero() && st.electronic >= due;
                if pay_button(ui, icon::CREDIT_CARD, "Carta / bancomat", card_on, egui::vec2(half, 46.0)).clicked() {
                    st.electronic = due;
                    st.cash_given = Decimal::ZERO;
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let notes = [5, 10, 20, 50, 100];
                let w = (ui.available_width() - gap * notes.len() as f32 - 36.0) / notes.len() as f32;
                for v in notes {
                    let r = ui.scope(|ui| {
                        theme::tool_visuals(ui);
                        // nel pannello più stretto «100 €» con i margini normali allargava la riga
                        ui.spacing_mut().button_padding.x = 2.0;
                        ui.add(egui::Button::new(RichText::new(format!("{} €", v)).size(15.0).family(theme::medium_family())).min_size(egui::vec2(w, 34.0)))
                    });
                    if r.inner.on_hover_text("Aggiunge la banconota ai contanti ricevuti").clicked() {
                        st.cash_given += Decimal::from(v);
                    }
                }
                if theme::icon_button(ui, icon::X, "Azzera contanti ed elettronico").clicked() {
                    st.cash_given = Decimal::ZERO;
                    st.electronic = Decimal::ZERO;
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                // nel pannello più stretto i due campi da 90 non entrano
                let w = if ui.available_width() < 390.0 { 80.0 } else { 90.0 };
                ui.label("Contanti ricevuti");
                widgets::money_field(ui, "pos_cash", &mut st.cash_given, w, 2);
                ui.add_space(6.0);
                ui.label("Elettronico");
                widgets::money_field(ui, "pos_el", &mut st.electronic, w, 2);
            });
            ui.add_space(6.0);
            if !roomy {
                change_box(ui);
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                ui.set_min_height(36.0);
                ui.label(RichText::new(icon::USER).size(17.0).color(t.main));
                ui.label("Cliente");
                let current = st.party.as_ref().map(|p| p.display_name()).unwrap_or_default();
                // da destra: prima il pulsante, al nome resta lo spazio che avanza
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if st.party.is_some() && theme::icon_button(ui, icon::X, "Vendita senza cliente").clicked() {
                        st.set_party(None);
                        reprice_cart(cx.store, st);
                    }
                    let w = ui.available_width() - 4.0;
                    if let Some(p) = widgets::party_picker(ui, cx.store, "pos_party", &current, Some(PartyRole::Customer), w) {
                        if st.party.as_ref().map(|x| x.id) != Some(p.id) {
                            cx.msgs.pin("party", p.id, p.display_name());
                        }
                        st.set_party(Some(p));
                        reprice_cart(cx.store, st);
                    }
                });
            });
            // solo quello che conviene sapere prima di consegnare la merce
            if let Some(id) = st.party.as_ref().map(|p| p.id).filter(|id| *id != 0) {
                let pos = super::positions::of_party(ui.ctx(), cx.store, "banco", id, None);
                if pos.urgent() && super::positions::band(ui, &pos) {
                    super::quick::open(ui.ctx(), super::quick::Ref::Party(id));
                }
            }
            let mut head = String::from("Carta o buono, lotteria, codice fiscale, reso");
            let set: Vec<&str> = [(!st.card_code.trim().is_empty(), "carta"), (!st.lottery_code.trim().is_empty(), "lotteria"), (!st.customer_tax_code.trim().is_empty(), "C.F."), (st.refund, "RESO")].iter().filter(|(on, _)| *on).map(|(_, s)| *s).collect();
            if !set.is_empty() {
                head = format!("{}  ·  {}", head, set.join(", "));
            }
            egui::CollapsingHeader::new(RichText::new(head).size(13.0)).id_salt("banco_altro").default_open(false).show(ui, |ui| {
                egui::Grid::new("banco_altri_dati").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Carta / buono");
                    ui.horizontal(|ui| {
                        widgets::sized(ui, egui::TextEdit::singleline(&mut st.card_code).hint_text("leggi la carta"), 140.0);
                        match &card {
                            Some(_) if card_off.is_some() && !st.refund => {
                                ui.label(RichText::new(card_off.clone().unwrap_or_default()).color(RED));
                            }
                            Some(_) if is_gift => {
                                ui.label(RichText::new(format!("credito € {}", eur(credit))).color(GREEN));
                                ui.label("usa €");
                                widgets::money_field(ui, "gift_use", &mut st.gift_use, 70.0, 2);
                            }
                            Some(_) => {
                                ui.label(RichText::new(format!("{} punti, +{}", fmt_it_trim(points, 0, 0), fmt_it_trim(cx.store.loyalty_points_for(due_before_gift).unwrap_or_default(), 0, 0))).color(GREEN));
                            }
                            None if !st.card_code.trim().is_empty() => {
                                ui.label(RichText::new("non trovata").color(RED));
                            }
                            None => {}
                        }
                    });
                    ui.end_row();
                    ui.label("C.F./P.IVA sul documento");
                    widgets::sized(ui, egui::TextEdit::singleline(&mut st.customer_tax_code), 180.0);
                    ui.end_row();
                    ui.label("Codice lotteria");
                    widgets::sized(ui, egui::TextEdit::singleline(&mut st.lottery_code), 140.0);
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut st.refund, "Reso (restituzione merce)");
                    ui.end_row();
                    if let Some(m) = rt_config(cx.store).cannot_send(&st.lottery_code, st.refund) {
                        ui.label("");
                        ui.add(egui::Label::new(RichText::new(m).size(12.0).color(ORANGE)).wrap());
                        ui.end_row();
                    }
                    if st.refund {
                        ui.label("Matricola RT originale");
                        ui.text_edit_singleline(&mut st.refund_ref.rt_serial);
                        ui.end_row();
                        ui.label("N. chiusura / n. documento");
                        ui.horizontal(|ui| {
                            widgets::sized(ui, egui::TextEdit::singleline(&mut st.refund_ref.z_number), 60.0);
                            widgets::sized(ui, egui::TextEdit::singleline(&mut st.refund_ref.receipt_number), 60.0);
                        });
                        ui.end_row();
                        ui.label("Data");
                        let mut d = st.refund_ref.date;
                        widgets::opt_date_field(ui, "refund_date", &mut d);
                        st.refund_ref.date = d;
                        ui.end_row();
                    }
                });
            });
            });
            // "Chiudi vendita" resta sempre visibile, fuori dalla parte che scorre
            ui.add_space(6.0);
            if roomy {
                change_box(ui);
                ui.add_space(6.0);
            }
            let busy = st.pending.is_some() || st.closing.is_some();
            // articolo con varianti toccato nel catalogo: la variante si sceglie nella riga
            let no_variant = st.cart.iter().find(|l| l.variant.trim().is_empty() && l.product_id.and_then(|id| cx.store.product(id).ok().flatten()).is_some_and(|p| !p.variants.is_empty()));
            if let Some(l) = no_variant {
                ui.label(RichText::new(format!("Scegliere la variante di «{}»: toccare la riga dello scontrino", widgets::truncate(&l.description, 30))).color(ORANGE));
            }
            let can_close = !st.cart.is_empty() && totals.is_ok() && missing.is_zero() && !busy && !due_before_gift.is_zero() && no_variant.is_none();
            let close_key = ui.input(|i| i.key_pressed(egui::Key::F12));
            let mut label = format!("{}   {}   € {}", icon::CHECK_CIRCLE, if st.refund { "Chiudi reso" } else { "Chiudi vendita" }, eur(due));
            let with_change = !roomy && change > Decimal::ZERO;
            if with_change {
                label.push_str(&format!("   ·   resto € {}", eur(change)));
            }
            let btn = ui
                .scope(|ui| {
                    if can_close {
                        theme::flat_visuals(ui, t.main, theme::mix(t.main, Color32::BLACK, 0.15), t.dark);
                    }
                    let text = RichText::new(label).size(if with_change { 15.0 } else { 20.0 }).family(theme::medium_family());
                    let text = if can_close { text.color(Color32::WHITE) } else { text };
                    ui.add_enabled(can_close, egui::Button::new(text).min_size(egui::vec2(ui.available_width(), 56.0)))
                })
                .inner
                .on_hover_text("F12");
            if btn.clicked() || (close_key && can_close) {
                // pagamenti: elettronico fino al totale, il resto in contanti
                let sign = if st.refund { Decimal::NEGATIVE_ONE } else { Decimal::ONE };
                let el = st.electronic.min(due);
                let mut payments = Vec::new();
                if !el.is_zero() {
                    payments.push(RetailPayment { method: RetailPayMethod::Electronic, amount: el * sign });
                }
                if !cash_part.is_zero() {
                    payments.push(RetailPayment { method: RetailPayMethod::Cash, amount: cash_part * sign });
                }
                // buono multiuso speso: pagamento con buoni sul documento commerciale
                if !gift.is_zero() {
                    payments.push(RetailPayment { method: RetailPayMethod::Ticket, amount: gift * sign });
                }
                doc.retail = Some(RetailInfo {
                    payments,
                    cash_given: if st.cash_given.is_zero() { cash_part } else { st.cash_given },
                    change,
                    customer_tax_code: st.customer_tax_code.trim().to_uppercase(),
                    lottery_code: st.lottery_code.trim().to_uppercase(),
                    refund_of: if st.refund { Some(st.refund_ref.clone()) } else { None },
                    ..Default::default()
                });
                let cfg = rt_config(cx.store);
                doc.warehouse = cfg.warehouse.clone();
                // buono e punti si registrano insieme alla vendita: o tutto o niente
                let used = card.as_ref().map(|c| {
                    let points = if is_gift || card_off.is_some() { Decimal::ZERO } else { cx.store.loyalty_points_for(due_before_gift).unwrap_or_default().min(if st.refund { points.max(Decimal::ZERO) } else { Decimal::MAX }) * sign };
                    openfatt_store::CardUse { card_id: c.id, points, credit: -gift * sign }
                });
                match cx.store.record_retail_sale_with_card(&doc, &cfg.cash_account, &cfg.electronic_account, used) {
                    Ok(saved) => {
                        st.last = Some((saved.number_label(), change));
                        start_emission(cx, st, &saved);
                        *st = st.next_sale();
                    }
                    Err(e) => cx.msgs.err(e.to_string()),
                }
            }
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(if st.closing.is_some() { "Chiusura giornaliera in corso..." } else { "Invio al registratore..." });
                });
            }
            if let Some((n, ch)) = &st.last {
                ui.label(theme::muted(format!("Ultima vendita n. {} · resto € {}", n, eur(*ch))).size(12.0));
            }
        });

    // --- scontrino: occupa lo spazio rimasto ---
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon::RECEIPT).size(17.0).color(t.main));
        ui.label(theme::medium(if st.refund { "Scontrino di reso" } else { "Scontrino" }).size(15.0));
        if let Some(p) = &st.party {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let _ = theme::pill(ui, &widgets::truncate(&p.display_name(), 32), theme::Tone::Neutral);
            });
        }
    });
    ui.add_space(4.0);
    let mut clicked = None;
    theme::card_frame().inner_margin(egui::Margin::ZERO).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("banco_scontrino").auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if st.cart.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(icon::SHOPPING_CART).size(40.0).color(theme::CONTROL));
                    ui.add_space(6.0);
                    ui.label(theme::medium("Scontrino vuoto").size(15.0).color(theme::MUTED));
                    ui.label(theme::muted("Leggere un codice a barre o toccare un articolo").size(12.0));
                });
            }
            // la riga scelta si modifica al suo posto, dentro lo scontrino
            let shown_id = egui::Id::new("banco_riga_in_vista");
            let before: Option<usize> = ui.data(|d| d.get_temp(shown_id)).flatten();
            for i in 0..st.cart.len() {
                let row = receipt_row(ui, i, &st.cart[i], st.sel == Some(i), st.refund);
                if row.clicked() {
                    clicked = Some(i);
                }
                if st.sel == Some(i) {
                    let form = line_editor(ui, cx, st, vats, i);
                    if before != Some(i) {
                        ui.scroll_to_rect(row.rect.union(form), None);
                    }
                    if st.sel != Some(i) {
                        break;
                    }
                }
            }
            ui.data_mut(|d| d.insert_temp(shown_id, st.sel));
        });
    });
    if let Some(i) = clicked {
        st.sel = if st.sel == Some(i) { None } else { Some(i) };
    }
}

/// Pulsante grande di pagamento; pieno nel colore della sezione quando è il metodo scelto.
fn pay_button(ui: &mut egui::Ui, icon: &str, text: &str, active: bool, size: egui::Vec2) -> egui::Response {
    ui.scope(|ui| {
        let t = theme::tint();
        if active {
            theme::flat_visuals(ui, t.main, theme::mix(t.main, Color32::BLACK, 0.15), t.dark);
        } else {
            theme::tool_visuals(ui);
        }
        let color = if active { Color32::WHITE } else { theme::INK };
        ui.add(egui::Button::new(RichText::new(format!("{}  {}", icon, text)).size(16.0).family(theme::medium_family()).color(color)).min_size(size))
    })
    .inner
}

/// Riga dello scontrino: descrizione e importo, sotto quantità, prezzo, sconto e variante.
fn receipt_row(ui: &mut egui::Ui, i: usize, l: &DocLine, selected: bool, refund: bool) -> egui::Response {
    let t = theme::tint();
    let disc = calc::parse_discounts(&l.discounts).unwrap_or_default();
    let amount = round2(calc::apply_cascade(l.unit_price, &disc) * l.qty);
    let mut prep = egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 12, top: 8, bottom: 8 }).begin(ui);
    {
        let ui = &mut prep.content_ui;
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(theme::bold(format!("€ {}", eur(if refund { -amount } else { amount }))).size(15.0));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let desc = if l.description.trim().is_empty() { "(senza descrizione)" } else { l.description.as_str() };
                    ui.add(egui::Label::new(theme::medium(desc).size(14.0)).truncate().selectable(false));
                });
            });
        });
        let mut sub = format!("{} × € {}", fmt_it_trim(l.qty, 0, 3), eur(l.unit_price));
        if !l.discounts.trim().is_empty() {
            sub.push_str(&format!("   sconto {}%", l.discounts.trim()));
        }
        let mut extra: Vec<String> = [l.variant.trim(), l.lot.trim()].into_iter().filter(|s| !s.is_empty()).map(String::from).collect();
        if !l.serials.is_empty() {
            extra.push(format!("s/n {}", l.serials.join(", ")));
        }
        if !extra.is_empty() {
            sub.push_str(&format!("   ·   {}", extra.join(" · ")));
        }
        ui.add(egui::Label::new(RichText::new(sub).size(12.0).color(theme::MUTED)).truncate().selectable(false));
    }
    let area = prep.allocate_space(ui);
    let resp = ui.interact(area.rect, ui.id().with(("banco_riga", i)), egui::Sense::click());
    prep.frame.fill = if selected { t.soft } else if resp.hovered() { t.hover } else { Color32::TRANSPARENT };
    prep.paint(ui);
    if selected {
        ui.painter().rect_filled(egui::Rect::from_min_size(resp.rect.min, egui::vec2(4.0, resp.rect.height())), 0, t.main);
    }
    ui.painter().hline(resp.rect.x_range(), resp.rect.bottom() - 0.5, Stroke::new(1.0_f32, theme::RULE));
    resp
}

/// Sotto la riga scelta: descrizione, quantità, prezzo, sconto, IVA e variante.
fn line_editor(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, vats: &[VatCode], i: usize) -> egui::Rect {
    let t = theme::tint();
    let product = st.cart[i].product_id.and_then(|id| cx.store.product(id).ok().flatten());
    let sale_wh = cx.store.resolve_warehouse(&rt_config(cx.store).warehouse).ok();
    let refund = st.refund;
    let mut remove = false;
    let mut close = false;
    let form = egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 12, top: 4, bottom: 8 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 5.0;
        let l = &mut st.cart[i];
        // prima i pulsanti, da destra: la descrizione prende quello che resta (con una misura
        // calcolata la riga era più larga del pannello e tagliava il bordo destro di tutto il resto)
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close = theme::row_button(ui, icon::X, "Chiudi la modifica").clicked();
            remove = theme::row_button(ui, icon::TRASH, "Togli la riga dallo scontrino").clicked();
            ui.add(egui::TextEdit::singleline(&mut l.description).desired_width(f32::INFINITY));
        });
        ui.horizontal(|ui| {
            ui.set_min_height(30.0);
            ui.label("Quantità");
            let step = |ui: &mut egui::Ui, ic: &str| {
                ui.scope(|ui| {
                    theme::tool_visuals(ui);
                    ui.add(egui::Button::new(RichText::new(ic).size(16.0)).min_size(egui::vec2(34.0, 30.0)))
                })
                .inner
                .clicked()
            };
            if step(ui, icon::MINUS) && l.qty > Decimal::ONE {
                l.qty -= Decimal::ONE;
            }
            widgets::dec_field(ui, ("pq", i), &mut l.qty, 56.0, 3);
            if step(ui, icon::PLUS) {
                l.qty += Decimal::ONE;
            }
            ui.add_space(8.0);
            ui.label("Prezzo €");
            if widgets::money_field(ui, ("pp", i), &mut l.unit_price, 80.0, 2) {
                l.price_by_hand();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Sconto %");
            if widgets::sized(ui, egui::TextEdit::singleline(&mut l.discounts), 50.0).changed() {
                l.discount_by_hand();
            }
            ui.add_space(8.0);
            ui.label("IVA");
            widgets::vat_combo(ui, ("pv", i), &mut l.vat, vats, 70.0);
        });
        if product.as_ref().is_some_and(|p| !p.variants.is_empty() || p.tracking != Tracking::None) {
            ui.horizontal(|ui| {
                super::tracking::cell(ui, cx.store, product.as_ref(), l, i + 1000, refund, sale_wh.as_deref(), false);
            });
        }
    });
    let area = form.response.rect;
    ui.painter().rect_filled(egui::Rect::from_min_size(area.min, egui::vec2(4.0, area.height())), 0, t.main);
    ui.painter().hline(area.x_range(), area.bottom() - 0.5, Stroke::new(1.0_f32, theme::RULE));
    if remove {
        st.cart.remove(i);
        st.sel = None;
    } else if close {
        st.sel = None;
    }
    area
}

fn sales(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let (list, list_version) = super::memo(ui.ctx(), "retail_sales", cx.store.generation(), (st.from, st.to), || cx.store.retail_sales(st.from, st.to).unwrap_or_default());
    let busy = st.pending.is_some() || st.closing.is_some();
    let sending = st.pending.as_ref().map(|(id, _)| *id);
    #[derive(Clone, Copy)]
    enum Act {
        Emit(i64),
        Manual(i64),
        Cancel(i64),
        Refund(i64),
        Open(i64),
        Invoice(i64),
    }
    let (invoiced, _) = super::memo(ui.ctx(), "receipts_invoiced", cx.store.generation(), (), || cx.store.invoiced_receipts(false).unwrap_or_default());
    let invoiced_ref = &invoiced;
    let action = std::cell::Cell::new(None);
    let act = &action;
    let total_of = |d: &Document| calc::compute(d).map(|t| t.total).unwrap_or_default();
    let cols: Vec<Col<Document>> = vec![
        Col::text("num", "N.", 70.0, |d: &Document| d.number_label()),
        Col::new("date", "Data", 90.0, |d: &Document| Val::Date(Some(d.date))),
        Col::text("time", "Ora", 60.0, |d: &Document| d.created_at.map(|t| t.format("%H:%M").to_string()).unwrap_or_default()),
        Col::money("total", "Totale", 90.0, move |d: &Document| total_of(d)).total(),
        Col::text("pay", "Pagamento", 200.0, |d: &Document| d.retail.clone().unwrap_or_default().payments.iter().map(|p| format!("{} {}", p.method.label(), eur(p.amount))).collect::<Vec<_>>().join(" + ")).group(),
        Col::text("rt", "Registratore", 175.0, |d: &Document| if d.status == DocStatus::Cancelled { "Annullata".to_string() } else { d.retail.clone().unwrap_or_default().rt_label().to_string() }).group().render(move |ui: &mut egui::Ui, d: &Document| {
            let r = d.retail.clone().unwrap_or_default();
            let (txt, col) = if d.status == DocStatus::Cancelled {
                ("Annullata".to_string(), GRAY)
            } else if sending == Some(d.id) {
                ("In invio...".to_string(), ORANGE)
            } else {
                let c = match r.rt_status {
                    RtStatus::Printed | RtStatus::Manual => GREEN,
                    RtStatus::Simulated => ORANGE,
                    _ => RED,
                };
                (r.rt_label().to_string(), if r.unconfirmed() { ORANGE } else { c })
            };
            ui.label(RichText::new(txt).color(col)).on_hover_text(&r.rt_message);
        }),
        Col::text("ref", "Estremi", 180.0, |d: &Document| {
            let r = d.retail.clone().unwrap_or_default();
            format!("{} {}", r.rt_serial, r.reference())
        }),
        Col::text("act", "", 330.0, |_: &Document| String::new()).render(move |ui: &mut egui::Ui, d: &Document| {
            let r = d.retail.clone().unwrap_or_default();
            if d.status != DocStatus::Cancelled && sending != Some(d.id) && matches!(r.rt_status, RtStatus::Pending | RtStatus::Failed) {
                if ui.add_enabled(!busy, egui::Button::new("Emetti")).clicked() {
                    act.set(Some(Act::Emit(d.id)));
                }
                if ui.small_button("Estremi a mano").clicked() {
                    act.set(Some(Act::Manual(d.id)));
                }
                if ui.small_button("Annulla").clicked() {
                    act.set(Some(Act::Cancel(d.id)));
                }
            }
            // una vendita fatturata si storna con nota di credito sulla fattura
            if d.status != DocStatus::Cancelled && matches!(r.rt_status, RtStatus::Printed | RtStatus::Manual) && total_of(d) > Decimal::ZERO && !invoiced_ref.contains(&d.id) && ui.small_button("Reso").clicked() {
                act.set(Some(Act::Refund(d.id)));
            }
            if d.status != DocStatus::Cancelled && matches!(r.rt_status, RtStatus::Printed | RtStatus::Manual) && r.refund_of.is_none() && total_of(d) > Decimal::ZERO {
                if invoiced_ref.contains(&d.id) {
                    ui.label(RichText::new("fatturata").color(GRAY));
                } else if ui.small_button("Fattura").on_hover_text("Il cliente chiede la fattura per questa vendita").clicked() {
                    act.set(Some(Act::Invoice(d.id)));
                }
            }
            if ui.small_button("Apri").clicked() {
                act.set(Some(Act::Open(d.id)));
            }
        }),
    ];
    st.sales_grid.name = "banco-vendite";
    theme::split_row(
        ui,
        "banco:vendite",
        |ui| {
            ui.label("Dal");
            widgets::date_field(ui, "pos_from", &mut st.from);
            ui.label("al");
            widgets::date_field(ui, "pos_to", &mut st.to);
        },
        |ui| st.sales_grid.toolbar(ui, cx.store, cx.msgs, &cols, &list, "Vendite al banco"),
    );
    let avail = ui.available_height() - 4.0;
    st.sales_grid.version = list_version;
    st.sales_grid.empty = "Nessuna vendita nel periodo";
    st.sales_grid.show(ui, cx.store, &cols, &list, |d| d.id, avail, false, 26.0);
    drop(cols);
    match action.get() {
        Some(Act::Emit(id)) => {
            if let Some(d) = list.iter().find(|d| d.id == id) {
                if d.retail.as_ref().is_some_and(|r| r.unconfirmed()) {
                    st.confirm_emit = Some(id);
                } else {
                    start_emission(cx, st, d);
                }
            }
        }
        Some(Act::Manual(id)) => st.manual = Some((id, String::new(), String::new(), String::new())),
        Some(Act::Cancel(id)) => st.confirm_cancel = Some(id),
        Some(Act::Refund(id)) if st.cart.is_empty() => start_refund(cx, st, id),
        Some(Act::Refund(id)) => st.confirm_refund = Some(id),
        Some(Act::Open(id)) => cx.nav.push(Nav::OpenDocument(id)),
        Some(Act::Invoice(id)) => {
            let party = list.iter().find(|d| d.id == id).and_then(|d| d.party_id).and_then(|pid| cx.store.party(pid).ok().flatten());
            st.invoice = Some((id, party));
        }
        None => {}
    }
}

fn summary(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let busy = st.pending.is_some() || st.closing.is_some();
    theme::split_row(
        ui,
        "banco:corrispettivi",
        |ui| {
            ui.label("Dal");
            widgets::date_field(ui, "sum_from", &mut st.from);
            ui.label("al");
            widgets::date_field(ui, "sum_to", &mut st.to);
            if theme::button(ui, "", "Questo mese").clicked() {
                let t = chrono::Local::now().date_naive();
                st.from = NaiveDate::from_ymd_opt(chrono::Datelike::year(&t), chrono::Datelike::month(&t), 1).unwrap();
                st.to = t;
            }
        },
        |ui| {
            if theme::button_enabled(ui, !busy, icon::RECEIPT, "Chiusura giornaliera del registratore").on_hover_text("Rapporto Z: il registratore trasmette i corrispettivi all'Agenzia delle Entrate").clicked() {
                st.confirm_closure = true;
            }
            if st.closing.is_some() {
                ui.label("Chiusura in corso...");
                ui.spinner();
            }
        },
    );
    ui.add_space(4.0);
    let (days, _) = super::memo(ui.ctx(), "retail_summary", cx.store.generation(), (st.from, st.to), || cx.store.retail_summary(st.from, st.to).unwrap_or_default());
    let sum = |of: fn(&openfatt_store::RetailDay) -> Decimal| days.iter().map(of).sum::<Decimal>();
    let mut export = false;
    let head = |ui: &mut egui::Ui| export = theme::button_enabled(ui, !days.is_empty(), icon::FILE_CSV, "Esporta CSV").clicked();
    theme::card(ui, "Corrispettivi per giorno e aliquota", head, |ui| {
        ui.label(theme::muted("Riepilogo per il registro dei corrispettivi e la liquidazione IVA. La trasmissione all'Agenzia la esegue il registratore telematico con la chiusura giornaliera."));
        ui.add_space(6.0);
        if days.is_empty() {
            ui.label("Nessuna vendita nel periodo.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 24.0;
            let other = sum(|d| d.other);
            widgets::figure(ui, "Totale corrispettivi", format!("€ {}", eur(sum(|d| d.gross))), theme::INK);
            widgets::figure(ui, "Vendite", days.iter().map(|d| d.count).sum::<usize>().to_string(), theme::INK);
            widgets::figure(ui, "Contanti", format!("€ {}", eur(sum(|d| d.cash))), theme::INK);
            widgets::figure(ui, "Elettronico", format!("€ {}", eur(sum(|d| d.electronic))), theme::INK);
            if !other.is_zero() {
                widgets::figure(ui, "Altro", format!("€ {}", eur(other)), theme::INK);
            }
            let waiting: usize = days.iter().map(|d| d.pending_rt).sum();
            if waiting > 0 {
                widgets::figure(ui, "Da emettere", waiting.to_string(), theme::NEGATIVE);
            }
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical().id_salt("pos_sum_area").auto_shrink([false, true]).max_height((ui.available_height() - 14.0).max(160.0)).show(ui, |ui| {
            egui::Grid::new("pos_sum").striped(true).num_columns(10).spacing([18.0, 6.0]).show(ui, |ui| {
                widgets::heads(ui, &["Data", ">Vendite", ">Totale", ">Contanti", ">Elettronico", ">Altro", "Aliquota", ">Imponibile", ">Imposta"]);
                for d in days.iter() {
                    // un giorno di sole vendite poi fatturate non ha imposta, ma l'incasso c'è stato
                    let rates = d.by_rate.iter().map(Some).chain(d.by_rate.is_empty().then_some(None));
                    for (i, rate) in rates.enumerate() {
                        if i == 0 {
                            ui.label(theme::medium(d.date.map(|x| x.format("%d/%m/%Y").to_string()).unwrap_or_default()));
                            widgets::right(ui, format!("{}{}", if d.pending_rt > 0 { format!("({} da emettere)  ", d.pending_rt) } else { String::new() }, d.count));
                            let total = widgets::right(ui, theme::medium(eur(d.gross)));
                            if !d.invoiced.is_zero() {
                                total.on_hover_text(format!("Escluse le vendite poi fatturate: € {}", eur(d.invoiced)));
                            }
                            for v in [d.cash, d.electronic, d.other] {
                                widgets::right(ui, eur(v));
                            }
                        } else {
                            for _ in 0..6 {
                                ui.label("");
                            }
                        }
                        match rate {
                            Some((k, taxable, tax, _)) => {
                                ui.label(k);
                                widgets::right(ui, eur(*taxable));
                                widgets::right(ui, eur(*tax));
                            }
                            None => {
                                ui.label(theme::muted("fatturate"));
                            }
                        }
                        ui.end_row();
                    }
                }
            });
        });
    });
    if export {
        if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(format!("Corrispettivi {} {}.csv", st.from, st.to)).save_file() {
            cx.msgs.check(std::fs::write(p, openfatt_interop::csv::for_excel(&openfatt_store::retail_csv(&days))), "Riepilogo esportato");
        }
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    windows(ui, cx, st);
    // la barra del titolo occupa tutta la riga: schede e registratore stanno dentro, a destra
    // (prima erano accodate dopo la barra e finivano fuori dalla finestra)
    let full = ui.available_rect_before_wrap();
    let cfg = rt_config(cx.store);
    theme::title_row(ui, &[], "Vendita al banco", None, |ui| {
        ui.add_space(8.0);
        ui.label(RichText::new(format!("Registratore: {}", cfg.driver_label())).small().color(if matches!(cfg.driver, Driver::Simulator { .. }) { ORANGE } else { GRAY }));
        ui.add_space(16.0);
        for (tab, label) in [(Tab::Summary, "\u{E150}  Corrispettivi"), (Tab::Sales, "\u{E3EC}  Vendite"), (Tab::Till, "\u{ED80}  Cassa")] {
            ui.selectable_value(&mut st.tab, tab, RichText::new(label).family(theme::medium_family()));
        }
    });
    // la barra del titolo sborda dei margini: il contenuto resta nello spazio della schermata
    let mut rect = ui.available_rect_before_wrap();
    rect.max.x = rect.max.x.min(full.max.x);
    rect.min.x = rect.min.x.max(full.min.x);
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    let ui = &mut ui;
    match st.tab {
        Tab::Till => till(ui, cx, st),
        Tab::Sales => sales(ui, cx, st),
        Tab::Summary => summary(ui, cx, st),
    }
}

/// Scheda "Registratore di cassa" delle impostazioni.
pub fn save_settings(cx: &mut Ctx, d: &mut Edited<RtConfig>) -> bool {
    let Some((before, cfg)) = d.both() else { return true };
    if let openfatt_pos::Driver::Template { transport: openfatt_pos::template::Transport::File { path, .. }, .. } = &cfg.driver {
        if let Err(e) = openfatt_pos::template::check_command_file(path) {
            cx.msgs.err(e.to_string());
            return false;
        }
    }
    if cx.msgs.check(cx.store.set_setting("rt", cfg), "Impostazioni del registratore salvate").is_none() {
        return false;
    }
    // chi sceglie il collegamento su questo computer lo autorizza salvandolo; le altre postazioni
    // dovranno autorizzarlo ciascuna. Uno arrivato da un'altra postazione e qui non toccato si
    // autorizza solo con il suo pulsante, dopo averlo guardato
    if before.driver != cfg.driver {
        crate::postazione::approve_driver(&cfg.driver);
    }
    d.close();
    true
}

pub fn settings_tab(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut Edited<RtConfig>) {
    theme::card(ui, "Collegamento del registratore", |_| {}, |ui| {
        let cfg = st.edit(cx.store.generation(), || rt_config(cx.store));
        ui.label("Il documento commerciale e l'invio dei corrispettivi all'Agenzia delle Entrate sono fatti dal registratore telematico omologato: il programma gli trasmette la vendita.");
        ui.add_space(6.0);
        driver_form(ui, cfg);
        driver_approval(ui, cx, cfg);
    });
    ui.add_space(8.0);
    // (i dati della vendita sono larghi 530 punti)
    theme::side_by_side(ui, 535.0, |ui, part| {
        let cfg = st.now();
        if part == 0 {
            theme::card(ui, "Reparti per aliquota", |_| {}, |ui| departments_form(ui, cfg));
        } else {
            theme::card(ui, "Vendita al banco", |_| {}, |ui| sale_form(ui, cx, cfg));
        }
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() && save_settings(cx, st) {
            ui.data_mut(|d| d.remove::<(String, bool, String)>(egui::Id::new("rt_autorizzazione")));
        }
        st.status(ui);
    });
}

/// Come si parla con il registratore.
fn driver_form(ui: &mut egui::Ui, cfg: &mut RtConfig) {
    let mut kind = match cfg.driver {
        Driver::Manual => 0,
        Driver::IniAdapter { .. } => 1,
        Driver::EpsonXml { .. } => 2,
        Driver::Simulator { .. } => 3,
        Driver::Template { .. } => 4,
    };
    let before = kind;
    ui.horizontal_wrapped(|ui| {
        theme::choice(ui, &mut kind, 0, "Manuale (battuta sul registratore)");
        theme::choice(ui, &mut kind, 1, "Adattatore del produttore (file INI)");
        theme::choice(ui, &mut kind, 2, "Epson in rete (XML)");
        theme::choice(ui, &mut kind, 4, "Comandi a modelli (file o HTTP)");
        theme::choice(ui, &mut kind, 3, "Simulatore (prove)");
    });
    if kind != before {
        cfg.driver = match kind {
            0 => Driver::Manual,
            1 => Driver::IniAdapter { exe: String::new(), port: "Ethernet".into(), ip: String::new() },
            2 => Driver::EpsonXml { host: String::new(), port: 80, timeout_ms: 10000 },
            4 => Driver::Template { transport: openfatt_pos::template::Transport::File { path: String::new(), response: String::new(), timeout_ms: 15000 }, templates: Default::default() },
            _ => Driver::Simulator { folder: crate::config::documents_dir().join("Simulatore registratore").display().to_string() },
        };
    }
    match &mut cfg.driver {
        Driver::Manual => {
            ui.label(RichText::new("Dopo ogni vendita il programma chiede gli estremi (matricola, numero chiusura e numero documento) del documento commerciale battuto sul registratore.").color(GRAY));
        }
        Driver::IniAdapter { exe, port, ip } => {
            ui.horizontal(|ui| {
                ui.label("Eseguibile dell'adattatore");
                widgets::sized(ui, egui::TextEdit::singleline(exe), 380.0);
                if theme::button(ui, icon::FOLDER_OPEN, "Scegli...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Programma", &["exe", "bat", "cmd"]).pick_file() {
                        *exe = p.display().to_string();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Porta");
                widgets::sized(ui, egui::TextEdit::singleline(port).hint_text("COM1 o Ethernet"), 100.0);
                ui.label("Indirizzo IP");
                widgets::sized(ui, egui::TextEdit::singleline(ip), 140.0);
            });
            ui.label(RichText::new("Formato di interscambio INI versione 2: il file viene scritto nella cartella dell'adattatore e il suo percorso passato come argomento. Codice di uscita 0 = documento emesso.").small().color(GRAY));
        }
        Driver::EpsonXml { host, port, timeout_ms } => {
            ui.horizontal(|ui| {
                ui.label("Indirizzo IP");
                widgets::sized(ui, egui::TextEdit::singleline(host), 160.0);
                ui.label("Porta");
                let mut p = Decimal::from(*port);
                if widgets::dec_field(ui, "rt_port", &mut p, 60.0, 0) {
                    *port = rust_decimal::prelude::ToPrimitive::to_u16(&p).unwrap_or(80);
                }
                ui.label("Attesa massima (ms)");
                let mut t = Decimal::from(*timeout_ms);
                if widgets::dec_field(ui, "rt_to", &mut t, 70.0, 0) {
                    *timeout_ms = rust_decimal::prelude::ToPrimitive::to_u32(&t).unwrap_or(10000);
                }
            });
            ui.label(RichText::new("Protocollo XML su HTTP (cgi-bin/fpmate.cgi) dei registratori telematici Epson. Da collaudare sul proprio modello prima dell'uso in negozio.").small().color(ORANGE));
        }
        Driver::Template { transport, templates } => {
            use openfatt_pos::template::Transport;
            ui.label(RichText::new("Per i registratori che si collegano con un programma del produttore o del rivenditore (Ditron, RCH, Micrelec e altri) o che ricevono comandi via rete. I comandi vanno scritti secondo il manuale tecnico del registratore: il gestionale non li conosce e non li inventa. In alternativa, quasi tutti i produttori forniscono un adattatore per il formato INI.").small().color(ORANGE));
            let mut http = matches!(transport, Transport::Http { .. });
            ui.horizontal(|ui| {
                if theme::choice(ui, &mut http, false, "File in una cartella").changed() {
                    *transport = Transport::File { path: String::new(), response: String::new(), timeout_ms: 15000 };
                }
                if theme::choice(ui, &mut http, true, "Richiesta HTTP").changed() {
                    *transport = Transport::Http { host: String::new(), port: 80, path: "/".into(), content_type: "text/plain".into(), timeout_ms: 10000 };
                }
            });
            match transport {
                Transport::File { path, response, .. } => {
                    ui.horizontal(|ui| {
                        ui.label("File dei comandi");
                        widgets::sized(ui, egui::TextEdit::singleline(path).hint_text("C:\\Collegamento\\scontrino.txt"), 360.0);
                    });
                    ui.horizontal(|ui| {
                        ui.label("File di risposta (facoltativo)");
                        widgets::sized(ui, egui::TextEdit::singleline(response), 300.0);
                    });
                }
                Transport::Http { host, port, path, content_type, .. } => {
                    ui.horizontal(|ui| {
                        ui.label("Indirizzo");
                        widgets::sized(ui, egui::TextEdit::singleline(host), 140.0);
                        ui.label("Porta");
                        let mut p = Decimal::from(*port);
                        if widgets::dec_field(ui, "tpl_port", &mut p, 60.0, 0) {
                            *port = rust_decimal::prelude::ToPrimitive::to_u16(&p).unwrap_or(80);
                        }
                        ui.label("Percorso");
                        widgets::sized(ui, egui::TextEdit::singleline(path), 160.0);
                        ui.label("Tipo");
                        widgets::sized(ui, egui::TextEdit::singleline(content_type), 120.0);
                    });
                }
            }
            egui::Grid::new("tpl").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                for (label, v) in [("Apertura", &mut templates.begin), ("Riga", &mut templates.line), ("Sconto di riga", &mut templates.discount), ("Pagamento", &mut templates.payment), ("Chiusura documento", &mut templates.end), ("Chiusura giornaliera", &mut templates.closure), ("Segnale di errore", &mut templates.error_marker)] {
                    ui.label(label);
                    widgets::sized(ui, egui::TextEdit::singleline(v).font(egui::TextStyle::Monospace), 460.0);
                    ui.end_row();
                }
                ui.label("Codici pagamento");
                ui.horizontal(|ui| {
                    for (i, l) in ["contanti", "elettronico", "buoni", "non riscosso"].iter().enumerate() {
                        ui.label(*l);
                        widgets::sized(ui, egui::TextEdit::singleline(&mut templates.tenders[i]), 40.0);
                    }
                });
                ui.end_row();
                ui.label("Separatore decimale");
                widgets::sized(ui, egui::TextEdit::singleline(&mut templates.decimal_sep), 30.0);
                ui.end_row();
            });
            ui.label(RichText::new("Segnaposto: {desc} {qty} {price} {price_cents} {total} {dept} {vat} {disc} {tender} {amount} {amount_cents} {cf} {lottery}").small().color(GRAY));
        }
        Driver::Simulator { folder } => {
            ui.horizontal(|ui| {
                ui.label("Cartella");
                widgets::sized(ui, egui::TextEdit::singleline(folder), 420.0);
            });
            ui.label(RichText::new("Il simulatore scrive i file INI e XML che verrebbero inviati e assegna numeri fittizi. NON emette documenti fiscali.").small().color(ORANGE));
        }
    }
}

fn departments_form(ui: &mut egui::Ui, cfg: &mut RtConfig) {
    let mut remove = None;
    egui::Grid::new("deps").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
        if !cfg.departments.is_empty() {
            ui.label(theme::muted("Aliquota o natura"));
            ui.label(theme::muted("Reparto"));
            ui.label("");
            ui.end_row();
        }
        for (i, d) in cfg.departments.iter_mut().enumerate() {
            widgets::sized(ui, egui::TextEdit::singleline(&mut d.key), 112.0);
            let mut v = Decimal::from(d.department);
            if widgets::dec_field(ui, ("dep", i), &mut v, 60.0, 0) {
                d.department = rust_decimal::prelude::ToPrimitive::to_u32(&v).unwrap_or(1);
            }
            if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
        ui.label("Reparto predefinito");
        let mut v = Decimal::from(cfg.default_department);
        if widgets::dec_field(ui, "dep_def", &mut v, 60.0, 0) {
            cfg.default_department = rust_decimal::prelude::ToPrimitive::to_u32(&v).unwrap_or(1);
        }
        ui.end_row();
    });
    if let Some(i) = remove {
        cfg.departments.remove(i);
    }
    ui.add_space(4.0);
    if theme::button(ui, icon::PLUS, "Reparto").clicked() {
        cfg.departments.push(openfatt_pos::DepartmentMap { key: String::new(), department: cfg.departments.len() as u32 + 1 });
    }
}

fn sale_form(ui: &mut egui::Ui, cx: &Ctx, cfg: &mut RtConfig) {
    egui::Grid::new("rt_misc").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Operatore");
        let mut v = Decimal::from(cfg.operator);
        if widgets::dec_field(ui, "rt_op", &mut v, 60.0, 0) {
            cfg.operator = rust_decimal::prelude::ToPrimitive::to_u32(&v).unwrap_or(1);
        }
        ui.end_row();
        ui.label("Messaggio di cortesia");
        let width = (ui.available_width() - 8.0).clamp(160.0, 300.0);
        widgets::sized(ui, egui::TextEdit::singleline(&mut cfg.courtesy_message), width);
        ui.end_row();
        ui.label("Magazzino del punto vendita");
        let whs = cx.store.warehouses().unwrap_or_default();
        widgets::warehouse_combo(ui, "rt_wh", &mut cfg.warehouse, &whs, true, 200.0);
        ui.end_row();
        ui.label("Conto prima nota contanti");
        widgets::sized(ui, egui::TextEdit::singleline(&mut cfg.cash_account), 192.0);
        ui.end_row();
        ui.label("Conto prima nota elettronici");
        widgets::sized(ui, egui::TextEdit::singleline(&mut cfg.electronic_account), 192.0);
        ui.end_row();
    });
}

/// Il collegamento salvato è autorizzato su questo computer? Se no, lo si può autorizzare.
fn driver_approval(ui: &mut egui::Ui, cx: &mut Ctx, cfg: &RtConfig) {
    // autorizzazione su questo computer (vedi postazione.rs). L'esito si calcola solo quando
    // cambia il collegamento salvato: l'impronta legge tutto l'eseguibile, e un percorso di
    // rete irraggiungibile bloccherebbe la finestra a ogni ridisegno.
    let saved: RtConfig = rt_config(cx.store);
    if crate::postazione::driver_needs_approval(&saved.driver) || crate::postazione::driver_needs_approval(&cfg.driver) {
        let key = serde_json::to_string(&saved.driver).unwrap_or_default();
        let id = egui::Id::new("rt_autorizzazione");
        let cached: Option<(String, bool, String)> = ui.data(|d| d.get_temp(id));
        let (approved, shown) = match cached {
            Some((k, ok, shown)) if k == key => (ok, shown),
            _ => {
                let ok = crate::postazione::driver_approved(&saved.driver).is_ok();
                let shown = crate::postazione::driver_summary(&saved.driver).unwrap_or_default();
                ui.data_mut(|d| d.insert_temp(id, (key.clone(), ok, shown.clone())));
                (ok, shown)
            }
        };
        let can = cx.store.logged_user().is_none_or(|u| u.can_write(openfatt_store::Area::Settings));
        if saved.driver != cfg.driver {
            ui.label(RichText::new("Modifiche non salvate: salvando, il collegamento viene autorizzato su questo computer.").color(ORANGE));
        } else if approved {
            ui.label(RichText::new(format!("{} Collegamento autorizzato su questo computer", super::theme::icon::SHIELD_CHECK)).color(GREEN));
        } else {
            ui.label(RichText::new(format!("{} Questo computer non ha ancora autorizzato il collegamento salvato nell'archivio. Controllare che sia quello atteso prima di autorizzarlo: un programma indicato qui viene avviato a ogni scontrino.", super::theme::icon::WARNING)).color(RED));
            ui.label(RichText::new(&shown).monospace().small());
            if ui.add_enabled(can, egui::Button::new(format!("{} Autorizza su questo computer", super::theme::icon::SHIELD_CHECK))).on_hover_text(&shown).clicked() {
                crate::postazione::approve_driver(&saved.driver);
                ui.data_mut(|d| d.remove::<(String, bool, String)>(id));
                cx.msgs.ok("Collegamento al registratore autorizzato su questo computer");
            }
        }
    }
    if let openfatt_pos::Driver::Template { transport: openfatt_pos::template::Transport::File { path, .. }, .. } = &cfg.driver {
        if let Err(e) = openfatt_pos::template::check_command_file(path) {
            ui.label(RichText::new(e.message()).color(RED));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_core::dec;

    fn texts(shapes: &[egui::epaint::Shape], out: &mut Vec<(String, egui::Rect)>) {
        for s in shapes {
            match s {
                egui::epaint::Shape::Text(t) => out.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))),
                egui::epaint::Shape::Vec(v) => texts(v, out),
                _ => {}
            }
        }
    }

    /// Cassa disegnata senza finestra: si legge cosa c'è a video e si clicca davvero.
    struct Till {
        store: openfatt_store::Store,
        st: State,
        msgs: super::super::Msgs,
        ctx: egui::Context,
        shown: Vec<(String, egui::Rect)>,
    }

    impl Till {
        const W: f32 = 1280.0;
        fn new() -> Self {
            let store = openfatt_store::Store::open_in_memory().unwrap();
            crate::demo::populate(&store).unwrap();
            let ctx = egui::Context::default();
            theme::install(&ctx);
            Till { store, st: State::default(), msgs: Default::default(), ctx, shown: Vec::new() }
        }
        fn frame(&mut self, events: Vec<egui::Event>) {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(Self::W, 800.0))), events, ..Default::default() };
            let (store, st, msgs) = (&self.store, &mut self.st, &mut self.msgs);
            let mut nav = Vec::new();
            let out = self.ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| show(ui, &mut Ctx { store, msgs, nav: &mut nav }, st));
            });
            let shapes: Vec<_> = out.shapes.into_iter().map(|c| c.shape).collect();
            self.shown.clear();
            texts(&shapes, &mut self.shown);
        }
        fn settle(&mut self) {
            self.frame(vec![]);
            self.frame(vec![]);
        }
        fn find(&self, text: &str) -> egui::Rect {
            // prima il testo identico, poi quello che lo contiene; fra più copie la più a sinistra (il catalogo)
            let pick = |exact: bool| self.shown.iter().filter(|(s, _)| if exact { s.trim() == text } else { s.contains(text) }).map(|(_, r)| *r).min_by(|a, b| a.min.x.total_cmp(&b.min.x));
            pick(true).or_else(|| pick(false)).unwrap_or_else(|| panic!("manca «{}»", text))
        }
        fn click(&mut self, text: &str) {
            self.settle();
            // al primo disegno i pannelli prendono la loro altezza in qualche fotogramma
            let mut p = self.find(text).center();
            for _ in 0..8 {
                self.settle();
                let now = self.find(text).center();
                if now == p {
                    break;
                }
                p = now;
            }
            let btn = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![egui::Event::PointerMoved(p)]);
            self.frame(vec![btn(true)]);
            self.frame(vec![btn(false)]);
            self.settle();
        }
    }

    #[test]
    fn cassa_a_tasselli_tocca_paga_chiudi() {
        // cassa avviata (tre righe, tastierino aperto, riga scelta)
        let mut t = Till::new();
        t.st = State::demo(&t.store);
        t.settle();
        // schede, catalogo e conto stanno tutti dentro la finestra
        // tutto dentro la finestra; sotto la barra del titolo anche dentro il margine di 8 della
        // schermata (un elemento troppo largo allargherebbe il conto e taglierebbe i bordi a destra)
        for (s, r) in &t.shown {
            let limit = if r.min.y < 40.0 { Till::W } else { Till::W - 8.0 - 6.0 };
            assert!(r.max.x <= limit + 0.5, "«{}» esce a destra: {:?}", s, r);
        }
        assert!(t.shown.iter().any(|(s, _)| s.contains("Corrispettivi")));

        // vendita nuova
        t.st = State::default();
        t.settle();
        assert!(t.shown.iter().any(|(s, _)| s.contains("Scontrino vuoto")));

        // si tocca un articolo: entra nello scontrino, due tocchi = 2 pezzi
        t.click("Colla vinilica 1 kg");
        t.click("Colla vinilica 1 kg");
        assert_eq!(t.st.cart.len(), 1);
        assert_eq!(t.st.cart[0].qty, Decimal::from(2));
        assert!(t.shown.iter().any(|(s, _)| s.contains("€ 15,86")));

        // tastierino: 3 poi «Quantità» sulla riga scelta
        t.click("Tastierino");
        t.click("3");
        t.click("Quantità");
        assert_eq!(t.st.cart[0].qty, Decimal::from(3));

        // banconota da 50: si somma ai contanti senza toccare l'elettronico (pagamenti misti)
        t.st.electronic = Decimal::from(10);
        t.click("50 €");
        assert_eq!(t.st.electronic, Decimal::from(10));
        assert_eq!(t.st.cash_given, Decimal::from(50));
        t.st.electronic = Decimal::ZERO;
        t.settle();
        // il resto è 50 - 3 x 7,93
        assert!(t.shown.iter().any(|(s, _)| s.contains("€ 26,21")), "{:?}", t.shown.iter().map(|x| &x.0).collect::<Vec<_>>());
        let today = chrono::Local::now().date_naive();
        let before = t.store.retail_sales(today, today).unwrap().len();
        t.click("Chiudi vendita");
        assert_eq!(t.store.retail_sales(today, today).unwrap().len(), before + 1);
        assert!(t.st.cart.is_empty());
        assert!(t.shown.iter().any(|(s, _)| s.contains("Scontrino vuoto")));

        // registratore manuale: chiede gli estremi del documento, si rimanda
        t.click("Più tardi");
        // articolo con varianti: la riga entra, ma si chiude solo dopo aver scelto la variante
        t.click("Maglia da lavoro");
        t.click("Contanti esatti");
        assert!(t.shown.iter().any(|(s, _)| s.contains("Scegliere la variante")));
        t.click("Chiudi vendita");
        assert_eq!(t.store.retail_sales(today, today).unwrap().len(), before + 1);
        t.st.cart[0].variant = "M/Blu".into();
        t.click("Chiudi vendita");
        assert_eq!(t.store.retail_sales(today, today).unwrap().len(), before + 2);
    }

    /// Trascina le pagine finché la scritta non sparisce o compare (invii su un altro thread).
    fn wait_for(t: &mut Till, mut done: impl FnMut(&Till) -> bool) {
        for _ in 0..100 {
            let (store, st, msgs, ctx) = (&t.store, &mut t.st, &mut t.msgs, t.ctx.clone());
            poll_emission(&ctx, &mut Ctx { store, msgs, nav: &mut Vec::new() }, st);
            t.settle();
            if done(t) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        panic!("l'invio non è finito: {:?}", t.msgs.list.iter().map(|m| &m.text).collect::<Vec<_>>());
    }

    #[test]
    fn prezzi_battuti_a_mano_e_cliente() {
        let mut t = Till::new();
        let vats = till_vats(&t.store);
        let get = |t: &Till, c: &str| t.store.product_by_code(c).unwrap().unwrap();
        let (sedia, colla, kit) = (get(&t, "SED01"), get(&t, "COL01"), get(&t, "KIT01"));
        add_product(&mut t.st, &sedia, &vats);
        t.st.cart[0].unit_price = dec!(150);
        t.st.cart[0].price_by_hand();
        // un altro pezzo non eredita il prezzo concordato: riga nuova
        add_product(&mut t.st, &sedia, &vats);
        add_product(&mut t.st, &colla, &vats);
        t.st.cart[2].discounts = "10".into();
        t.st.cart[2].discount_by_hand();
        assert_eq!(t.st.cart.len(), 3);
        let parties = t.store.parties(&openfatt_store::PartyFilter::default()).unwrap();
        let rossi = parties.iter().find(|p| p.name.starts_with("Rossi")).unwrap().clone();
        let bianchi = parties.iter().find(|p| p.last_name == "Bianchi").unwrap().clone();
        t.st.set_party(Some(rossi.clone()));
        reprice_cart(&t.store, &mut t.st);
        assert_eq!(t.st.cart[0].unit_price, dec!(150));
        assert_eq!(t.st.cart[1].unit_price, dec!(154.57), "listino del cliente, IVA compresa");
        assert_eq!(t.st.cart[2].discounts, "10");
        // il codice fiscale segue il cliente, quello scritto a mano resta
        assert_eq!(t.st.customer_tax_code, tax_code_of(&rossi));
        t.st.set_party(Some(bianchi.clone()));
        assert_eq!(t.st.customer_tax_code, tax_code_of(&bianchi));
        t.st.customer_tax_code = "ALTRO".into();
        t.st.set_party(None);
        assert_eq!(t.st.customer_tax_code, "ALTRO");
        reprice_cart(&t.store, &mut t.st);
        assert_eq!(t.st.cart[1].unit_price, dec!(181.78));
        // gruppo senza prezzo: si vendono i componenti, ognuno al suo prezzo
        t.st.cart.clear();
        let free = Product { price: Decimal::ZERO, ..kit };
        add_sold(&t.store, &mut t.st, &free, "", dec!(2), &vats);
        assert_eq!(t.st.cart.len(), 3);
        assert!(t.st.cart.iter().all(|l| l.qty == dec!(2) && l.unit_price > Decimal::ZERO));
    }

    /// Lo scontrino in invio e la chiusura giornaliera vanno aspettati prima di uscire.
    #[test]
    fn registratore_al_lavoro() {
        let mut t = Till::new();
        assert_eq!(t.st.sending(), None);
        let (tx, rx) = channel();
        t.st.closing = Some(rx);
        assert!(t.st.sending().unwrap().contains("Chiusura giornaliera"));
        // cambiando schermate o utente il lavoro in corso resta
        t.st = t.st.carry_over();
        assert!(t.st.sending().is_some());
        tx.send(Ok("Rapporto stampato".into())).unwrap();
        wait_for(&mut t, |t| t.st.sending().is_none());
        assert!(t.msgs.list.iter().any(|m| m.text == "Rapporto stampato"));
    }

    #[test]
    fn reso_e_vendita_in_corso() {
        let mut t = Till::new();
        let vats = till_vats(&t.store);
        let sedia = t.store.product_by_code("SED01").unwrap().unwrap();
        add_product(&mut t.st, &sedia, &vats);
        t.st.cart[0].unit_price = dec!(120);
        t.click("Contanti esatti");
        t.click("Chiudi vendita");
        t.click("Più tardi");
        let today = chrono::Local::now().date_naive();
        let sale = t.store.retail_sales(today, today).unwrap().into_iter().max_by_key(|d| d.id).unwrap();
        t.store.set_retail_outcome(sale.id, RtStatus::Manual, "99MEX000001", "0012", "0034", "").unwrap();
        // un'altra vendita in corso: il reso chiede prima di prenderne il posto
        add_product(&mut t.st, &sedia, &vats);
        t.st.confirm_refund = Some(sale.id);
        t.click("Annulla");
        assert_eq!((t.st.cart.len(), t.st.refund, t.st.confirm_refund), (1, false, None));
        t.st.confirm_refund = Some(sale.id);
        t.click("Conferma");
        assert!(t.st.refund && t.st.confirm_refund.is_none());
        assert_eq!(t.st.refund_ref.receipt_number, "0034");
        // il prezzo è quello della vendita anche scegliendo un cliente con un suo listino
        let rossi = t.store.parties(&Default::default()).unwrap().into_iter().find(|p| p.name.starts_with("Rossi")).unwrap();
        t.st.set_party(Some(rossi));
        reprice_cart(&t.store, &mut t.st);
        assert_eq!(t.st.cart[0].unit_price, dec!(120));
        t.click("Contanti esatti");
        t.click("Chiudi reso");
        t.click("Più tardi");
        // stesso scontrino una seconda volta: si avvisa
        let (store, st, msgs) = (&t.store, &mut t.st, &mut t.msgs);
        start_refund(&mut Ctx { store, msgs, nav: &mut Vec::new() }, st, sale.id);
        assert!(t.msgs.list.iter().any(|m| m.text.contains("già resi per € 120,00")), "{:?}", t.msgs.list.iter().map(|m| &m.text).collect::<Vec<_>>());
    }

    #[test]
    fn scontrino_senza_risposta_e_poi_ripetuto() {
        use std::io::{Read, Write};
        let mut t = Till::new();
        // registratore di prova: la prima volta non risponde, la seconda conferma
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let rt = std::thread::spawn(move || {
            for reply in ["", "HTTP/1.1 200 OK\r\n\r\n<response success=\"true\" code=\"\"><addInfo><fiscalReceiptNumber>34</fiscalReceiptNumber><zRepNumber>12</zRepNumber><serialNumber>99MEX1</serialNumber></addInfo></response>"] {
                let (mut c, _) = server.accept().unwrap();
                let mut b = [0u8; 65536];
                let _ = c.read(&mut b);
                let _ = c.write_all(reply.as_bytes());
            }
        });
        let cfg = RtConfig { driver: Driver::EpsonXml { host: "127.0.0.1".into(), port, timeout_ms: 2000 }, ..Default::default() };
        t.store.set_setting("rt", &cfg).unwrap();
        crate::postazione::approve_driver(&cfg.driver);
        let vats = till_vats(&t.store);
        let sedia = t.store.product_by_code("SED01").unwrap().unwrap();
        add_product(&mut t.st, &sedia, &vats);
        t.click("Contanti esatti");
        t.click("Chiudi vendita");
        let today = chrono::Local::now().date_naive();
        let last = |t: &Till| t.store.retail_sales(today, today).unwrap().into_iter().max_by_key(|d| d.id).unwrap();
        let sale = last(&t);
        // già prima della risposta l'archivio sa che l'invio è partito
        assert!(sale.retail.as_ref().unwrap().unconfirmed());
        wait_for(&mut t, |t| t.st.pending.is_none());
        let info = last(&t).retail.unwrap();
        assert_eq!((info.unconfirmed(), info.rt_label()), (true, "Esito incerto"));
        assert!(t.msgs.list.iter().any(|m| m.text.contains("non ha confermato lo scontrino")));
        // ripetere l'invio chiede conferma
        t.st.show_tab("vendite");
        t.click("Emetti");
        assert!(t.st.pending.is_none() && t.st.confirm_emit == Some(sale.id));
        t.click("Conferma");
        wait_for(&mut t, |t| t.st.pending.is_none());
        let info = last(&t).retail.unwrap();
        assert_eq!((info.unconfirmed(), info.rt_status, info.reference().as_str()), (false, RtStatus::Printed, "12-34"));
        rt.join().unwrap();
    }

    #[test]
    fn forfettario_senza_iva_al_banco() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let mut c = s.company().unwrap();
        c.regime_fiscale = "RF19".into();
        s.set_company(&c).unwrap();
        let vats = till_vats(&s);
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let mut st = State::default();
        add_product(&mut st, &sedia, &vats);
        assert_eq!((st.cart[0].unit_price, st.cart[0].vat.rate, st.cart[0].vat.natura.as_deref()), (dec!(149), dec!(0), Some("N2.2")));
        let t = calc::compute(&build_doc(&st)).unwrap();
        assert_eq!((t.total, t.tax), (dec!(149), dec!(0)));
    }

    #[test]
    fn sale_to_register_end_to_end() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let vats = s.vat_codes().unwrap();
        let sedia = s.product_by_code("SED01").unwrap().unwrap();
        let libro = s.product_by_code("LIB01").unwrap().unwrap();
        let mut st = State::default();
        add_product(&mut st, &sedia, &vats);
        add_product(&mut st, &sedia, &vats); // stessa riga: quantità 2
        add_product(&mut st, &libro, &vats);
        assert_eq!(st.cart.len(), 2);
        assert_eq!(st.cart[0].qty, dec!(2));
        assert_eq!(st.cart[0].unit_price, dec!(181.78)); // 149 + 22%
        st.cart[0].discounts = "10".into();
        let mut doc = build_doc(&st);
        let total = calc::compute(&doc).unwrap().total;
        // 181,78 x 0,9 x 2 = 327,20 ; libro 18 + 10% = 19,80
        assert_eq!(total, dec!(347.00));
        doc.retail = Some(RetailInfo {
            payments: vec![RetailPayment { method: RetailPayMethod::Electronic, amount: dec!(100) }, RetailPayment { method: RetailPayMethod::Cash, amount: dec!(247.00) }],
            cash_given: dec!(250),
            change: dec!(3),
            ..Default::default()
        });
        let saved = s.record_retail_sale(&doc, "Cassa", "POS").unwrap();
        let dir = std::env::temp_dir().join(format!("openfatt-pos-e2e-{}", std::process::id()));
        let cfg = RtConfig { driver: Driver::Simulator { folder: dir.display().to_string() }, ..Default::default() };
        let r = receipt_from(&saved, &cfg);
        // il totale inviato al registratore coincide con quello registrato
        let sum: Decimal = r.lines.iter().map(|l| l.total()).sum();
        assert_eq!(sum, dec!(347.00));
        assert_eq!(r.lines[0].discount, dec!(36.36));
        assert_eq!(r.lines[0].department, 1);
        assert_eq!(r.lines[1].department, 2);
        // contanti: al registratore si passano i 250 ricevuti (calcola il resto)
        assert!(r.payments.iter().any(|p| p.kind == PayKind::Cash && p.amount == dec!(250)));
        let ini = openfatt_pos::ini::to_ini(&r, "Ethernet", "");
        assert!(ini.contains("TotScontrino=347.00"));
        assert!(ini.contains("TotResto=3.00"));
        let o = openfatt_pos::emit(&cfg, &r).unwrap();
        let done = s.set_retail_outcome(saved.id, RtStatus::Simulated, &o.serial, &o.z_number, &o.receipt_number, &o.message).unwrap();
        assert_eq!(done.retail.unwrap().rt_status, RtStatus::Simulated);
        let _ = std::fs::remove_dir_all(dir);
    }
}
