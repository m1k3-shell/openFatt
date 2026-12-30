//! Stampe personalizzate dei documenti ed etichette.

use std::collections::BTreeMap;

use openfatt_core::calc;
use openfatt_core::model::{Company, DocKind, DocStatus, Document, LineKind, Party, Product};
use openfatt_core::money::fmt_eur;
use openfatt_pdf::labels::LabelContent;
use openfatt_pdf::freeform::{self, FreeLayout};
use openfatt_pdf::{Image, PayQr, PrintDoc, PrintStyle, RowStyle, Template};
use openfatt_store::Store;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Impostazioni per un tipo di documento.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KindPrint {
    /// Titolo stampato al posto di quello predefinito (es. "Offerta" per i preventivi).
    pub title: String,
    /// Mostra i prezzi (es. DDT valorizzato); None = comportamento predefinito.
    pub prices: Option<bool>,
    /// Testo aggiunto in fondo (es. condizioni di vendita).
    pub note: String,
    /// Copie da stampare, ciascuna con la sua dicitura (es. "Copia per il destinatario",
    /// "Copia per il mittente"). Vuoto = una sola copia senza dicitura.
    pub copies: Vec<String>,
    /// Stampa su rotolo per stampante termica: larghezza in mm (80 o 58), 0 = foglio A4.
    pub roll_mm: u32,
}

/// Diciture proposte per le copie dei DDT (destinatario, mittente, vettore).
pub const DDT_COPIES: [&str; 3] = ["Copia per il destinatario", "Copia per il mittente", "Copia per il vettore"];

/// Le copie di un documento: lo stesso documento con la dicitura di ciascuna copia.
pub fn with_copies(p: PrintDoc, copies: &[String]) -> Vec<PrintDoc> {
    let labels: Vec<&String> = copies.iter().filter(|c| !c.trim().is_empty()).collect();
    if labels.is_empty() {
        return vec![p];
    }
    labels
        .into_iter()
        .map(|c| {
            let mut d = p.clone();
            d.watermark = Some(match &p.watermark {
                Some(w) => format!("{} - {}", w, c.trim().to_uppercase()),
                None => c.trim().to_uppercase(),
            });
            d
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PrintSettings {
    /// "classico", "moderno", "essenziale"
    pub template: String,
    /// Colore aziendale (#rrggbb) per il modello moderno.
    pub accent: String,
    /// Colori (#rrggbb) di testi, linee e fondi; vuoto = quelli del modello.
    pub ink: String,
    pub line: String,
    pub fill: String,
    /// "linee", "alternate", "nessuna"
    pub rows: String,
    /// Corpo del titolo in punti; 0 = quello del modello.
    pub title_size: f32,
    pub text_size: f32,
    pub show_logo: bool,
    /// Misura del logo in percentuale di quella normale.
    pub logo_percent: u32,
    pub logo_right: bool,
    pub show_codes: bool,
    pub show_discount: bool,
    pub show_vat: bool,
    pub page_numbers: bool,
    /// Codice QR per pagare con bonifico su fatture e proforma da incassare. Spento negli
    /// archivi nati prima di questa funzione, acceso in quelli nuovi.
    pub pay_qr: bool,
    /// Per tipo di documento (codice del tipo).
    pub kinds: BTreeMap<String, KindPrint>,
    pub label_format: String,
    pub label_border: bool,
    pub label_vat_included: bool,
}

impl Default for PrintSettings {
    fn default() -> Self {
        PrintSettings {
            template: "classico".into(),
            accent: "#1d5fbf".into(),
            ink: String::new(),
            line: String::new(),
            fill: String::new(),
            rows: "linee".into(),
            title_size: 0.0,
            text_size: 8.0,
            show_logo: true,
            logo_percent: 100,
            logo_right: false,
            show_codes: true,
            show_discount: true,
            show_vat: true,
            page_numbers: true,
            pay_qr: false,
            kinds: BTreeMap::new(),
            label_format: "a4-3x8".into(),
            label_border: false,
            label_vat_included: true,
        }
    }
}

pub fn settings(store: &Store) -> PrintSettings {
    store.get_setting("print").unwrap_or_default()
}

/// Scelte di stampa degli archivi creati da qui in avanti.
pub fn set_up_new_archive(store: &Store) {
    let _ = store.set_setting("print", &PrintSettings { pay_qr: true, ..settings(store) });
}

pub fn parse_hex(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    Some((u8::from_str_radix(&h[0..2], 16).ok()?, u8::from_str_radix(&h[2..4], 16).ok()?, u8::from_str_radix(&h[4..6], 16).ok()?))
}

/// Contrasto fra due colori secondo le WCAG: da 1 (uguali) a 21 (nero su bianco).
pub fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    let channel = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let light = |(r, g, b): (u8, u8, u8)| 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Avvisi sui colori scelti che si leggono male, soprattutto stampati in bianco e nero.
pub fn color_warnings(s: &PrintSettings) -> Vec<&'static str> {
    let white = (255, 255, 255);
    let ink = parse_hex(&s.ink).unwrap_or((0, 0, 0));
    let mut out = Vec::new();
    if contrast(ink, white) < 4.5 {
        out.push("Il colore dei testi è troppo chiaro per il foglio bianco.");
    }
    if s.template != "essenziale" && parse_hex(&s.fill).is_some_and(|f| contrast(ink, f) < 4.5) {
        out.push("I testi si leggono male sul colore dei fondi.");
    }
    // il titolo è grande: basta un contrasto minore
    if s.template == "moderno" && parse_hex(&s.accent).is_some_and(|a| contrast(a, white) < 3.0) {
        out.push("Il colore aziendale è troppo chiaro per il titolo.");
    }
    out
}

pub fn logo_image(store: &Store) -> Option<Image> {
    store.logo().ok().flatten().and_then(|b| Image::from_bytes(&b).ok())
}

pub fn style(store: &Store, s: &PrintSettings) -> PrintStyle {
    PrintStyle {
        template: match s.template.as_str() {
            "moderno" => Template::Modern,
            "essenziale" => Template::Essential,
            _ => Template::Classic,
        },
        accent: parse_hex(&s.accent).unwrap_or((0x1d, 0x5f, 0xbf)),
        ink: parse_hex(&s.ink),
        line: parse_hex(&s.line),
        fill: parse_hex(&s.fill),
        rows: match s.rows.as_str() {
            "alternate" => RowStyle::Striped,
            "nessuna" => RowStyle::Plain,
            _ => RowStyle::Lines,
        },
        title_size: (s.title_size > 0.0).then_some(s.title_size),
        text_size: s.text_size,
        logo_scale: s.logo_percent as f32 / 100.0,
        logo_right: s.logo_right,
        logo: if s.show_logo { logo_image(store) } else { None },
        show_codes: s.show_codes,
        show_discount: s.show_discount,
        show_vat: s.show_vat,
        page_numbers: s.page_numbers,
    }
}

/// QR per pagare l'azienda con un bonifico già compilato; None se manca l'IBAN o l'importo non
/// si può bonificare. `detail` è la riga che dice cosa si paga.
pub fn transfer_qr(c: &Company, amount: Decimal, text: &str, detail: String) -> Option<PayQr> {
    let t = openfatt_bank::epc::Transfer { name: c.display_name(), iban: c.iban.clone(), bic: c.bic.clone(), amount, text: text.to_string() };
    let payload = openfatt_bank::epc::payload(&t).ok()?;
    Some(PayQr { payload, lines: vec!["Paga con il QR".into(), "Inquadra il codice con l'app della tua banca: beneficiario, IBAN, importo e causale sono già scritti.".into(), detail] })
}

/// L'azienda ha un IBAN valido su cui ricevere i bonifici.
pub fn can_pay_by_qr(store: &Store) -> bool {
    store.company().is_ok_and(|c| transfer_qr(&c, Decimal::ONE, "", String::new()).is_some())
}

/// QR del bonifico di un documento da incassare: la prossima rata ancora aperta, oppure il
/// netto a pagare delle proforma. Solo documenti emessi in euro da pagare con bonifico.
fn document_qr(c: &Company, doc: &Document, totals: &calc::Totals) -> Option<PayQr> {
    let transfer = |mp: &str| mp == "MP05";
    if doc.status != DocStatus::Issued || doc.is_foreign_currency() || !doc.kind.is_sale() || doc.kind.is_credit() {
        return None;
    }
    let text = format!("{} {} del {}", doc.kind.label(), doc.number_label(), doc.date.format("%d/%m/%Y"));
    if doc.kind == DocKind::Proforma {
        let by_transfer = doc.payment.as_ref().is_some_and(|p| transfer(&p.mp_code));
        return if by_transfer { transfer_qr(c, totals.net_to_pay, &text, format!("Importo: € {}", fmt_eur(totals.net_to_pay))) } else { None };
    }
    let next = doc.due_dates.iter().filter(|d| !d.is_paid() && transfer(&d.mp_code)).min_by_key(|d| d.date)?;
    let what = if doc.due_dates.len() > 1 { "Rata del" } else { "Scadenza" };
    transfer_qr(c, next.residual(), &text, format!("{} {}: € {}", what, next.date.format("%d/%m/%Y"), fmt_eur(next.residual())))
}

/// Stampa del documento con il modello e le scelte dell'azienda.
pub fn print_doc(store: &Store, doc: &Document, s: &PrintSettings, st: &PrintStyle) -> Result<PrintDoc, String> {
    let company = store.company().map_err(|e| e.to_string())?;
    let totals = calc::compute(doc).map_err(|e| e.0)?;
    let mut p = openfatt_pdf::from_document(&company, doc, &totals);
    p.style = st.clone();
    if s.pay_qr {
        p.pay_qr = document_qr(&company, doc, &totals);
    }
    if let Some(k) = s.kinds.get(doc.kind.code()) {
        if !k.title.trim().is_empty() {
            p.title = k.title.trim().to_string();
        }
        if let Some(prices) = k.prices {
            p.show_prices = prices;
        }
        if !k.note.trim().is_empty() {
            p.notes.push(k.note.trim().to_string());
        }
    }
    Ok(p)
}

/// Modelli di stampa liberi (anche per moduli prestampati).
pub fn layouts(store: &Store) -> Vec<FreeLayout> {
    store.get_setting("print_layouts").unwrap_or_default()
}

pub fn save_layouts(store: &Store, l: &[FreeLayout]) -> Result<(), String> {
    store.set_setting("print_layouts", &l).map_err(|e| e.to_string())
}

/// Modello libero assegnato a un tipo di documento, se c'è.
pub fn layout_for(store: &Store, kind: DocKind) -> Option<FreeLayout> {
    layouts(store).into_iter().find(|l| l.applies_to(kind.code()))
}

/// PDF di un documento con un modello libero.
pub fn free_pdf(store: &Store, l: &FreeLayout, doc: &Document) -> Result<Vec<u8>, String> {
    let s = settings(store);
    let st = style(store, &s);
    let p = print_doc(store, doc, &s, &st)?;
    Ok(freeform::render(l, &[&p], logo_image(store).as_ref()))
}

pub fn document_pdf(store: &Store, doc: &Document) -> Result<Vec<u8>, String> {
    if let Some(l) = layout_for(store, doc.kind) {
        return free_pdf(store, &l, doc);
    }
    let s = settings(store);
    let st = style(store, &s);
    let k = s.kinds.get(doc.kind.code()).cloned().unwrap_or_default();
    let docs = with_copies(print_doc(store, doc, &s, &st)?, &k.copies);
    Ok(if k.roll_mm > 0 { openfatt_pdf::receipt::render_roll(&docs, k.roll_mm as f32) } else { openfatt_pdf::render_many(&docs) })
}

/// Più documenti in un solo PDF (stampa in blocco).
pub fn documents_pdf(store: &Store, ids: &[i64]) -> Result<Vec<u8>, String> {
    let s = settings(store);
    let st = style(store, &s);
    let mut docs = Vec::new();
    for id in ids {
        let d = store.document(*id).map_err(|e| e.to_string())?;
        let copies = s.kinds.get(d.kind.code()).map(|k| k.copies.clone()).unwrap_or_default();
        docs.extend(with_copies(print_doc(store, &d, &s, &st)?, &copies));
    }
    if docs.is_empty() {
        return Err("Nessun documento".into());
    }
    // tutti dello stesso tipo con un modello libero: un solo PDF con quel modello
    let kinds: Vec<DocKind> = ids.iter().filter_map(|id| store.document(*id).ok().map(|d| d.kind)).collect();
    if let Some(l) = kinds.first().and_then(|k| layout_for(store, *k)) {
        if kinds.iter().all(|k| l.applies_to(k.code())) {
            let refs: Vec<&PrintDoc> = docs.iter().collect();
            return Ok(freeform::render(&l, &refs, logo_image(store).as_ref()));
        }
    }
    Ok(openfatt_pdf::render_many(&docs))
}

// ----------------------------------------------------------------------
// Etichette
// ----------------------------------------------------------------------

/// Un'etichetta da stampare con la sua quantità.
#[derive(Debug, Clone)]
pub struct LabelItem {
    pub label: String,
    pub content: LabelContent,
    pub qty: u32,
}

fn vat_rate(store: &Store, p: &Product) -> Decimal {
    let vats = store.vat_codes().unwrap_or_default();
    p.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| v.rate).unwrap_or_default()
}

pub fn product_label(store: &Store, p: &Product, s: &PrintSettings) -> LabelContent {
    let price = if s.label_vat_included { (p.price * (Decimal::ONE + vat_rate(store, p) / Decimal::ONE_HUNDRED)).round_dp(2) } else { p.price };
    let code = if p.barcode.trim().is_empty() { p.code.trim().to_string() } else { p.barcode.trim().to_string() };
    LabelContent::Product {
        title: p.description.clone(),
        code: p.code.clone(),
        price: (!price.is_zero()).then(|| format!("€ {}", fmt_eur(price))),
        barcode: (!code.is_empty()).then_some(code),
        note: String::new(),
    }
}

pub fn product_items(store: &Store, products: &[Product]) -> Vec<LabelItem> {
    let s = settings(store);
    products.iter().map(|p| LabelItem { label: format!("{} - {}", p.code, p.description), content: product_label(store, p, &s), qty: 1 }).collect()
}

/// Etichette degli articoli di un documento (es. arrivo merce): quantità dalle righe.
pub fn document_items(store: &Store, doc: &Document) -> Vec<LabelItem> {
    use rust_decimal::prelude::ToPrimitive;
    let s = settings(store);
    let mut out = Vec::new();
    for l in &doc.lines {
        if l.kind != LineKind::Item {
            continue;
        }
        let Some(pid) = l.product_id else { continue };
        let Ok(Some(p)) = store.product(pid) else { continue };
        if p.is_service {
            continue;
        }
        let mut content = product_label(store, &p, &s);
        if let LabelContent::Product { note, barcode, .. } = &mut content {
            let mut extra = Vec::new();
            if !l.variant.is_empty() {
                extra.push(l.variant.clone());
                if let Some(vb) = p.variants.barcodes.iter().find(|b| b.variant == l.variant) {
                    *barcode = Some(vb.barcode.clone());
                }
            }
            if !l.lot.is_empty() {
                extra.push(format!("lotto {}", l.lot));
            }
            *note = extra.join(" ");
        }
        let qty = l.qty.ceil().to_u32().unwrap_or(1).clamp(1, 999);
        out.push(LabelItem { label: format!("{} - {}{}", p.code, p.description, if l.variant.is_empty() { String::new() } else { format!(" ({})", l.variant) }), content, qty });
    }
    out
}

pub fn address_item(p: &Party) -> LabelItem {
    let mut lines = vec![p.display_name(), p.full_address(), p.city_line()];
    if !p.country.is_empty() && p.country != "IT" {
        lines.push(p.country.clone());
    }
    lines.retain(|l| !l.trim().is_empty());
    LabelItem { label: p.display_name(), content: LabelContent::Address { heading: "Spett.le".into(), lines }, qty: 1 }
}

/// Etichetta di spedizione di un documento di vendita (una per collo): DDT, fattura
/// accompagnatoria, fattura (anche differita, con i DDT citati), ordine, pro forma.
pub fn shipping_item(store: &Store, doc: &Document) -> LabelItem {
    let c = store.company().unwrap_or_default();
    let p = &doc.party;
    let mut recipient = vec![p.display_name()];
    let dest: Vec<String> = doc.destination.lines().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if dest.is_empty() {
        recipient.push(p.full_address());
        recipient.push(p.city_line());
    } else {
        recipient.extend(dest);
    }
    recipient.retain(|l| !l.trim().is_empty());
    let packages = doc.transport.as_ref().and_then(|t| t.packages).unwrap_or(1).max(1);
    let mut info = vec![format!("{} n. {} del {}", doc.kind.label(), doc.number_label(), doc.date.format("%d/%m/%Y"))];
    // fattura differita: i DDT con cui è partita la merce
    let ddts = store.ddt_sources(doc).unwrap_or_default();
    if !ddts.is_empty() {
        info.push(format!("DDT n. {}", ddts.iter().map(|d| d.number.clone()).collect::<Vec<_>>().join(", ")));
    }
    if let Some(t) = &doc.transport {
        if let Some(w) = t.gross_weight.filter(|w| !w.is_zero()) {
            info.push(format!("Peso lordo {} kg", openfatt_core::money::fmt_it_trim(w, 0, 3)));
        }
    }
    LabelItem {
        label: format!("Spedizione {} {}", doc.kind.label(), doc.number_label()),
        content: LabelContent::Shipping { sender: vec![c.display_name(), format!("{} {}", c.address, c.civic).trim().to_string(), format!("{} {} {}", c.zip, c.city, c.province).trim().to_string()], recipient, info },
        qty: packages,
    }
}

/// PDF delle etichette: ogni elemento ripetuto per la sua quantità; per le spedizioni si
/// indica anche "collo n di N".
pub fn labels_pdf(items: &[LabelItem], format: &str, skip: usize, border: bool) -> Vec<u8> {
    let mut list = Vec::new();
    for it in items {
        for n in 0..it.qty {
            let mut c = it.content.clone();
            if let LabelContent::Shipping { info, .. } = &mut c {
                info.push(format!("Collo {} di {}", n + 1, it.qty));
            }
            list.push(c);
        }
    }
    openfatt_pdf::labels::render_labels(&openfatt_pdf::labels::format_by_id(format), &list, skip, border)
}

/// Documenti per cui si stampa l'etichetta di spedizione.
pub fn is_shipping_doc(k: DocKind) -> bool {
    matches!(k, DocKind::DeliveryNote | DocKind::AccompanyingInvoice | DocKind::Invoice | DocKind::CustomerOrder | DocKind::Proforma | DocKind::CreditNote)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_logo() -> Vec<u8> {
        // 3x2 RGBA con trasparenza
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 3, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[29, 95, 191, 255, 29, 95, 191, 255, 0, 0, 0, 0, 20, 20, 20, 255, 20, 20, 20, 255, 0, 0, 0, 0]).unwrap();
        }
        out
    }

    #[test]
    fn stampe_personalizzate_e_etichette() {
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        s.set_logo(Some(&png_logo())).unwrap();
        let mut ps = settings(&s);
        ps.template = "moderno".into();
        ps.accent = "#0a7d4b".into();
        ps.show_codes = false;
        ps.kinds.insert("DDT".into(), KindPrint { title: "Documento di trasporto".into(), prices: Some(true), note: "Merce viaggiante a rischio del destinatario.".into(), ..Default::default() });
        s.set_setting("print", &ps).unwrap();
        let docs = s.documents(&openfatt_store::DocFilter::default()).unwrap();
        let d = docs
            .iter()
            .filter(|d| d.kind == DocKind::DeliveryNote && d.number.is_some())
            .map(|d| s.document(d.id).unwrap())
            .find(|d| d.transport.as_ref().and_then(|t| t.packages) == Some(4))
            .expect("DDT con 4 colli");
        let st = style(&s, &ps);
        assert!(st.logo.is_some());
        assert_eq!(st.accent, (0x0a, 0x7d, 0x4b));
        let pd = print_doc(&s, &d, &ps, &st).unwrap();
        assert_eq!(pd.title, "Documento di trasporto");
        assert!(pd.show_prices);
        assert!(pd.notes.iter().any(|n| n.contains("rischio")));
        let pdf = document_pdf(&s, &d).unwrap();
        let txt = String::from_utf8_lossy(&pdf);
        assert!(txt.contains("/Subtype /Image") && txt.contains("/SMask"));
        // tre copie del DDT, ciascuna con la sua dicitura; poi su rotolo da 80 mm
        let mut ps3 = ps.clone();
        ps3.kinds.get_mut("DDT").unwrap().copies = DDT_COPIES.iter().map(|c| c.to_string()).collect();
        s.set_setting("print", &ps3).unwrap();
        let three = String::from_utf8_lossy(&document_pdf(&s, &d).unwrap()).to_string();
        assert!(three.contains("/Count 3"), "tre pagine");
        assert!(three.contains("(COPIA PER IL VETTORE)"));
        ps3.kinds.get_mut("DDT").unwrap().roll_mm = 80;
        s.set_setting("print", &ps3).unwrap();
        let roll = String::from_utf8_lossy(&document_pdf(&s, &d).unwrap()).to_string();
        assert!(roll.contains("226.77") && roll.contains("/Count 3"));
        s.set_setting("print", &ps).unwrap();
        let ids: Vec<i64> = docs.iter().filter(|d| d.number.is_some()).map(|d| d.id).take(3).collect();
        let all = documents_pdf(&s, &ids).unwrap();
        assert!(String::from_utf8_lossy(&all).matches("/Type /Page ").count() >= 3);
        // etichette: articoli del DDT, indirizzo e spedizione
        let items = document_items(&s, &d);
        assert!(!items.is_empty());
        let ship = shipping_item(&s, &d);
        assert_eq!(ship.qty, 4); // 4 colli nei dati dimostrativi
        let addr = address_item(&d.party);
        let mut all_items = items.clone();
        all_items.push(ship);
        all_items.push(addr);
        let lp = labels_pdf(&all_items, "a4-3x8", 2, true);
        assert!(lp.starts_with(b"%PDF"));
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/pdf-samples");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("ddt-moderno.pdf"), &pdf).unwrap();
        std::fs::write(out.join("etichette-ddt.pdf"), &lp).unwrap();
        // modello classico e essenziale per confronto
        for t in ["classico", "essenziale"] {
            ps.template = t.into();
            ps.show_codes = true;
            s.set_setting("print", &ps).unwrap();
            let inv = docs.iter().find(|d| d.kind == DocKind::Invoice && d.number.is_some()).unwrap();
            std::fs::write(out.join(format!("fattura-{}.pdf", t)), document_pdf(&s, &s.document(inv.id).unwrap()).unwrap()).unwrap();
        }
        std::fs::write(out.join("etichette-rotolo.pdf"), labels_pdf(&product_items(&s, &s.products("", false).unwrap().into_iter().take(3).collect::<Vec<_>>()), "roll-50x30", 0, false)).unwrap();
    }

    #[test]
    fn colori_e_misure_dalle_impostazioni() {
        let s = Store::open_in_memory().unwrap();
        // impostazioni salvate da una versione precedente: l'aspetto non cambia
        let old: PrintSettings = serde_json::from_str(r##"{"template":"moderno","accent":"#0a7d4b"}"##).unwrap();
        let st = style(&s, &old);
        assert_eq!(st, PrintStyle { template: Template::Modern, accent: (0x0a, 0x7d, 0x4b), ..Default::default() });
        let new = PrintSettings { ink: "#1f1917".into(), rows: "alternate".into(), title_size: 20.0, logo_percent: 150, ..old };
        let st = style(&s, &new);
        assert_eq!((st.ink, st.line, st.rows, st.title_size, st.logo_scale), (Some((0x1f, 0x19, 0x17)), None, RowStyle::Striped, Some(20.0), 1.5));
    }

    #[test]
    fn avvisi_sui_colori_poco_leggibili() {
        assert!((contrast((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
        let s = PrintSettings::default();
        assert!(color_warnings(&s).is_empty());
        let bad = PrintSettings { template: "moderno".into(), accent: "#ffe03a".into(), ink: "#bbbbbb".into(), fill: "#999999".into(), ..s };
        assert_eq!(color_warnings(&bad).len(), 3);
    }

    /// Il QR del bonifico chiede la prossima rata ancora aperta; dove non c'è un bonifico da
    /// fare non c'è nemmeno il codice.
    #[test]
    fn qr_del_bonifico_sui_documenti() {
        use openfatt_core::model::{DocLine, Installment, PaymentMethod, VatRef};
        use rust_decimal_macros::dec;
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        set_up_new_archive(&s);
        let company = s.company().unwrap();
        let today = chrono::Local::now().date_naive();
        let party = s.parties(&openfatt_store::PartyFilter { search: "Rossi Arredamenti".into(), ..Default::default() }).unwrap().remove(0);
        let vat = s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap();
        // due rate, 40% a 30 giorni e 60% a 60; numerazione a parte da quella dei dati dimostrativi
        let made = |kind: DocKind, mp: &str, series: &str| {
            let mut d = Document::new(kind);
            d.series = series.into();
            d.date = today;
            d.party_id = Some(party.id);
            d.party = party.clone();
            let part = |days, percent| Installment { days, percent, ..Default::default() };
            d.payment = Some(PaymentMethod { name: "30/60 giorni".into(), mp_code: mp.into(), installments: vec![part(30, dec!(40)), part(60, dec!(60))], active: true, ..Default::default() });
            d.lines = vec![DocLine { description: "Allestimento ufficio".into(), qty: dec!(1), unit_price: dec!(1000), vat: VatRef::from_code(&vat), ..Default::default() }];
            s.save_document(&d).unwrap()
        };
        let qr = |id: i64| {
            let d = s.document(id).unwrap();
            let ps = settings(&s);
            print_doc(&s, &d, &ps, &style(&s, &ps)).unwrap().pay_qr
        };
        let pay = |id: i64, amount: Decimal| {
            let due = s.document(id).unwrap().due_dates.into_iter().find(|x| !x.is_paid()).unwrap();
            let allocations = vec![openfatt_store::Allocation { due_id: due.id, amount, writeoff: false }];
            s.register_payment(&openfatt_store::NewPayment { date: today, mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations }).unwrap();
        };

        let inv = made(DocKind::Invoice, "MP05", "Q").id;
        assert!(qr(inv).is_none(), "una bozza non si paga");
        s.issue_document(inv).unwrap();
        let first = qr(inv).expect("fattura da pagare con bonifico");
        let line = |p: &PayQr| p.payload.split('\n').map(|x| x.trim_end_matches('\r').to_string()).collect::<Vec<_>>();
        let x = line(&first);
        assert_eq!((x[0].as_str(), x[3].as_str(), x[5].as_str(), x[6].as_str(), x[7].as_str()), ("BCD", "SCT", company.display_name().as_str(), company.iban.replace(' ', "").as_str(), "EUR488.00"));
        let what = format!("Fattura {} del {}", s.document(inv).unwrap().number_label(), today.format("%d/%m/%Y"));
        assert_eq!(x[10], what, "causale leggibile per l'abbinamento dell'incasso");
        assert!(first.lines[2].starts_with("Rata del") && first.lines[2].ends_with("€ 488,00"), "{:?}", first.lines);
        // il PDF da guardare (e da rileggere con tools/verifica-qr.py)
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/pdf-samples");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("fattura-qr.pdf"), document_pdf(&s, &s.document(inv).unwrap()).unwrap()).unwrap();

        // pagata in parte, poi tutta la prima rata, poi tutto
        pay(inv, dec!(88));
        assert_eq!(line(&qr(inv).unwrap())[7], "EUR400.00");
        pay(inv, dec!(400));
        assert_eq!(line(&qr(inv).unwrap())[7], "EUR732.00");
        pay(inv, dec!(732));
        assert!(qr(inv).is_none(), "già pagata");

        // proforma: il netto a pagare; con la Ri.Ba. pensa la banca
        let pro = made(DocKind::Proforma, "MP05", "Q").id;
        s.issue_document(pro).unwrap();
        assert_eq!(line(&qr(pro).unwrap())[7], "EUR1220.00");
        let riba = made(DocKind::Invoice, "MP12", "Q").id;
        s.issue_document(riba).unwrap();
        assert!(qr(riba).is_none());
        // una nota di credito non la paga il cliente
        let mut credit = made(DocKind::CreditNote, "MP05", "Q");
        s.credit_invoice(&mut credit, inv, None).unwrap();
        let credit = s.save_document(&credit).unwrap().id;
        s.issue_document(credit).unwrap();
        assert!(qr(credit).is_none());
        // senza IBAN, o se l'azienda non lo vuole, niente codice
        let other = made(DocKind::Invoice, "MP05", "Q").id;
        s.issue_document(other).unwrap();
        assert!(qr(other).is_some());
        s.set_setting("print", &PrintSettings { pay_qr: false, ..settings(&s) }).unwrap();
        assert!(qr(other).is_none());
        set_up_new_archive(&s);
        s.set_company(&Company { iban: String::new(), ..company }).unwrap();
        assert!(qr(other).is_none() && !can_pay_by_qr(&s));
    }

    #[test]
    fn etichetta_di_spedizione_della_fattura_differita() {
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        // un DDT emesso fatturato in differita: l'etichetta della fattura cita il DDT
        let ddt = s
            .documents(&openfatt_store::DocFilter { kinds: vec![DocKind::DeliveryNote], status: Some(openfatt_core::model::DocStatus::Issued), ..Default::default() })
            .unwrap()
            .into_iter()
            .map(|d| s.document(d.id).unwrap())
            .find(|d| s.pending_delivery_notes(None, d.date, d.party_id).map(|p| p.iter().any(|x| x.id == d.id)).unwrap_or(false))
            .expect("DDT da fatturare");
        let mut inv = s.transform(&[ddt.id], DocKind::Invoice).unwrap();
        inv.date = chrono::Local::now().date_naive().max(ddt.date);
        let inv = s.save_document(&inv).unwrap();
        assert!(is_shipping_doc(inv.kind));
        let it = shipping_item(&s, &inv);
        let LabelContent::Shipping { recipient, info, .. } = &it.content else { panic!("non è un'etichetta di spedizione") };
        assert_eq!(recipient[0], inv.party.display_name());
        assert!(info.iter().any(|l| l == &format!("DDT n. {}", ddt.number_label())), "{:?}", info);
    }
}
