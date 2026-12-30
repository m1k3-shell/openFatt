//! Stampa PDF dei documenti (fatture, DDT, preventivi...) e delle fatture elettroniche ricevute.
//! Entrambe le stampe passano da `PrintDoc`, una rappresentazione neutra già calcolata.

pub mod barcode;
pub mod freeform;
pub mod labels;
pub mod qr;
pub mod receipt;
pub mod statement;
pub mod table;
pub mod writer;

use openfatt_core::calc::{describe_installments, Totals};
use openfatt_core::codes;
use openfatt_core::model::{Company, DocKind, Document, LineKind};
use openfatt_core::money::{fmt_eur, fmt_it_trim};
use rust_decimal::Decimal;

use writer::{fit, text_width, wrap, Align, Pdf, Rgb, A4_H, A4_W};
pub use writer::Image;

/// Impaginazione del documento.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Template {
    /// Riquadri grigi, come i moduli tradizionali.
    #[default]
    Classic,
    /// Colore aziendale su titolo, intestazione delle righe e totale.
    Modern,
    /// Solo linee sottili, nessun fondo.
    Essential,
}

/// Come si separano le righe di una tabella.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowStyle {
    /// Una linea sottile sotto ogni riga.
    #[default]
    Lines,
    /// Fondo colorato una riga sì e una no.
    Striped,
    Plain,
}

/// Corpo del testo con cui sono pensate le misure della pagina.
const TEXT_SIZE: f32 = 8.0;

/// Aspetto della stampa: modello, colori, misure, logo e colonne visibili.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintStyle {
    pub template: Template,
    pub accent: (u8, u8, u8),
    /// Colori di testi, linee e fondi; None = quelli del modello.
    pub ink: Option<(u8, u8, u8)>,
    pub line: Option<(u8, u8, u8)>,
    pub fill: Option<(u8, u8, u8)>,
    pub rows: RowStyle,
    /// Corpo del titolo; None = quello del modello.
    pub title_size: Option<f32>,
    /// Corpo del testo (da 7 a 10).
    pub text_size: f32,
    pub logo: Option<Image>,
    /// Ingrandimento del logo (1 = al massimo 6 x 1,8 cm).
    pub logo_scale: f32,
    /// Logo a destra, sopra il titolo, invece che a sinistra sopra l'azienda.
    pub logo_right: bool,
    pub show_codes: bool,
    pub show_discount: bool,
    pub show_vat: bool,
    pub page_numbers: bool,
}

impl Default for PrintStyle {
    fn default() -> Self {
        PrintStyle { template: Template::Classic, accent: (0x1d, 0x5f, 0xbf), ink: None, line: None, fill: None, rows: RowStyle::Lines, title_size: None, text_size: TEXT_SIZE, logo: None, logo_scale: 1.0, logo_right: false, show_codes: true, show_discount: true, show_vat: true, page_numbers: true }
    }
}

fn rgb_f(c: (u8, u8, u8)) -> Rgb {
    (c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0)
}

impl PrintStyle {
    fn accent_f(&self) -> Rgb {
        rgb_f(self.accent)
    }
    /// Ingrandimento del testo rispetto alla misura normale.
    fn text_k(&self) -> f32 {
        self.text_size.clamp(7.0, 10.0) / TEXT_SIZE
    }
    /// Come `text_k` ma più contenuto, per i riquadri che stanno fianco a fianco (IVA e totali).
    fn totals_k(&self) -> f32 {
        self.text_k().min(1.1)
    }
    /// Fondo delle righe alternate: più chiaro di quello delle intestazioni.
    fn stripe(&self) -> Rgb {
        let (r, g, b) = self.fill.map(rgb_f).unwrap_or(if self.template == Template::Modern { self.accent_light() } else { (0.9, 0.9, 0.9) });
        ((1.0 + r) / 2.0, (1.0 + g) / 2.0, (1.0 + b) / 2.0)
    }
    /// Colore aziendale schiarito (per i fondi).
    fn accent_light(&self) -> Rgb {
        let (r, g, b) = self.accent_f();
        (0.86 + r * 0.14, 0.86 + g * 0.14, 0.86 + b * 0.14)
    }
    /// Colore del testo sopra il colore aziendale: bianco, o nero se il colore è chiaro.
    fn on_accent(&self) -> Rgb {
        let (r, g, b) = self.accent_f();
        if 0.299 * r + 0.587 * g + 0.114 * b > 0.62 { (0.0, 0.0, 0.0) } else { (1.0, 1.0, 1.0) }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PrintLine {
    pub code: String,
    pub description: String,
    pub qty: String,
    pub unit: String,
    pub price: String,
    pub discount: String,
    pub total: String,
    pub vat: String,
    pub is_text: bool,
}

/// QR del bonifico stampato accanto alle scadenze.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PayQr {
    /// Contenuto del codice (bonifico SEPA, EPC069-12).
    pub payload: String,
    /// Righe accanto al codice; la prima in grassetto.
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PrintDoc {
    pub title: String,
    pub number: String,
    pub date: String,
    pub issuer: Vec<String>,
    pub recipient_title: String,
    pub recipient: Vec<String>,
    pub destination: Vec<String>,
    pub info: Vec<(String, String)>,
    pub lines: Vec<PrintLine>,
    /// aliquota/natura, imponibile, imposta, descrizione
    pub vat_rows: Vec<(String, String, String, String)>,
    pub totals: Vec<(String, String, bool)>,
    /// data, modalità, importo
    pub payments: Vec<(String, String, String)>,
    pub pay_qr: Option<PayQr>,
    pub notes: Vec<String>,
    pub footer: String,
    pub show_prices: bool,
    pub watermark: Option<String>,
    pub style: PrintStyle,
}

const M: f32 = 36.0; // margine
/// Fine dello spazio per il contenuto: sotto stanno "segue", piè di pagina e numero di pagina.
const BOTTOM: f32 = A4_H - 70.0;
/// Dal bordo superiore di una riga di tabella alla base del suo testo.
const ROW_TOP: f32 = 8.8;
/// Lato del QR del bonifico, zona di rispetto compresa (circa 3 cm: si legge dal telefono).
const QR_SIDE: f32 = 84.0;

/// Impaginazione comune: posizione corrente, cambio pagina, numerazione.
pub(crate) struct Layout {
    pdf: Pdf,
    y: f32,
    style: PrintStyle,
    logo: Option<usize>,
    /// Prima pagina del documento in corso.
    first_page: usize,
    /// "Fattura 12", accanto al numero di pagina.
    name: String,
    /// Titolo ripetuto in testa alle pagine successive.
    heading: String,
    footer: String,
}

impl Layout {
    fn new(title: &str) -> Layout {
        Layout { pdf: Pdf::new(title), y: M + 10.0, style: PrintStyle::default(), logo: None, first_page: 0, name: String::new(), heading: String::new(), footer: String::new() }
    }

    /// Comincia un documento; il primo usa la pagina già aperta.
    fn begin(&mut self, first: bool, style: &PrintStyle, name: String, heading: String, footer: &str) {
        if !first {
            self.pdf.new_page();
        }
        self.y = M + 10.0;
        self.style = style.clone();
        self.pdf.ink = style.ink.map(rgb_f);
        self.pdf.stroke = style.line.map(rgb_f);
        self.logo = style.logo.as_ref().map(|img| self.pdf.add_image(img));
        self.first_page = self.pdf.page_count() - 1;
        self.name = name;
        self.heading = heading;
        self.footer = footer.to_string();
    }

    /// Passa alla pagina successiva se restano meno di `h` punti; vero se l'ha fatto.
    fn ensure(&mut self, h: f32) -> bool {
        if self.y + h <= BOTTOM {
            return false;
        }
        self.pdf.text(A4_W - M, A4_H - 58.0, 7.0, false, "segue", Align::Right);
        self.pdf.new_page();
        self.y = M + 12.0;
        self.pdf.text(M, self.y, 9.0, true, &fit(&self.heading, A4_W - 2.0 * M, 9.0, true), Align::Left);
        self.y += 18.0;
        true
    }

    /// Piè di pagina e "pagina 1 di 3" su tutte le pagine del documento.
    fn end(&mut self) {
        let last = self.pdf.page_count() - 1;
        let pages = last - self.first_page + 1;
        let footer: Vec<String> = if self.footer.trim().is_empty() { Vec::new() } else { wrap(self.footer.trim(), A4_W - 2.0 * M, 6.5, false).into_iter().take(3).collect() };
        for page in self.first_page..=last {
            let label = format!("{} - pagina {} di {}", self.name, page - self.first_page + 1, pages);
            let numbers = self.style.page_numbers;
            self.pdf.on_page(page, |pdf| {
                for (i, line) in footer.iter().enumerate() {
                    pdf.text(A4_W / 2.0, A4_H - 28.0 - (footer.len() - 1 - i) as f32 * 7.5, 6.5, false, line, Align::Center);
                }
                if numbers {
                    pdf.text(A4_W - M, A4_H - 18.0, 6.5, false, &label, Align::Right);
                }
            });
        }
    }

    /// Fascia di intestazione di una tabella, secondo il modello scelto. `main` per la tabella
    /// principale (colore pieno nel modello moderno).
    fn band(&mut self, x: f32, w: f32, main: bool) {
        let y = self.y;
        match (self.style.template, main) {
            (Template::Classic, _) => self.gray_box(x, y - 10.0, w, 14.0, 0.90),
            (Template::Modern, true) => self.pdf.rect_rgb(x, y - 10.0, w, 14.0, self.style.accent_f()),
            (Template::Modern, false) => self.pdf.rect_rgb(x, y - 10.0, w, 14.0, self.style.fill.map_or(self.style.accent_light(), rgb_f)),
            (Template::Essential, _) => self.pdf.line(x, y + 4.0, x + w, y + 4.0, 0.6),
        }
    }

    /// Fondo grigio del modello classico, o del colore scelto per i fondi.
    fn gray_box(&mut self, x: f32, y: f32, w: f32, h: f32, gray: f32) {
        match self.style.fill {
            Some(c) => self.pdf.rect_rgb(x, y, w, h, rgb_f(c)),
            None => self.pdf.rect(x, y, w, h, Some(gray), false),
        }
    }

    /// Fondo della riga che comincia adesso, alta `h`, se il modello le alterna. Va chiamata
    /// prima di scriverne il testo.
    fn row_start(&mut self, index: usize, h: f32) {
        // una riga più alta della pagina continua nella successiva: resta senza fondo
        if self.style.rows == RowStyle::Striped && index % 2 == 1 && self.y + h <= BOTTOM {
            self.pdf.rect_rgb(M, self.y - ROW_TOP, A4_W - 2.0 * M, h, self.style.stripe());
        }
    }

    /// Fine di una riga: la linea sottile che la separa dalla successiva.
    fn row_end(&mut self) {
        if self.style.rows == RowStyle::Lines {
            let y = self.y - ROW_TOP;
            self.pdf.line_rgb(M, y, A4_W - M, y, 0.4, self.style.line.map_or((0.75, 0.75, 0.75), rgb_f));
        }
    }

    /// Testo sulla fascia di una tabella principale.
    fn band_text(&mut self, x: f32, s: &str, align: Align) {
        let size = 7.5 * self.style.text_k();
        if self.style.template == Template::Modern {
            self.pdf.text_rgb(x, self.y, size, true, s, align, self.style.on_accent());
        } else {
            self.pdf.text(x, self.y, size, true, s, align);
        }
    }

    /// Voci e importi in fondo a destra; l'ultima di solito è il totale in evidenza.
    fn amounts(&mut self, rows: &[(String, String, bool)], top: f32) -> f32 {
        let t = self.style.totals_k();
        let x = A4_W - M - 190.0 * t;
        // dentro la fascia colorata il totale non tocca il bordo, e gli altri importi gli stanno
        // in colonna
        let edge = A4_W - M - if self.style.template == Template::Essential { 0.0 } else { 4.0 };
        let mut y = top;
        for (k, v, strong) in rows {
            if *strong {
                y += 4.0;
                match self.style.template {
                    Template::Classic => self.gray_box(x - 4.0, y - 10.0 * t, A4_W - M - x + 4.0, 15.0 * t, 0.85),
                    Template::Modern => self.pdf.rect_rgb(x - 4.0, y - 10.0 * t, A4_W - M - x + 4.0, 15.0 * t, self.style.accent_f()),
                    Template::Essential => self.pdf.line(x - 4.0, y - 11.0 * t, A4_W - M, y - 11.0 * t, 0.8),
                }
            }
            let size = t * if *strong { 10.0 } else { 8.5 };
            let label_size = t * if *strong { 9.5 } else { 8.0 };
            let label = fit(k, edge - x - 6.0 - text_width(v, size, *strong), label_size, *strong);
            if *strong && self.style.template == Template::Modern {
                let ink = self.style.on_accent();
                self.pdf.text_rgb(x, y, label_size, true, &label, Align::Left, ink);
                self.pdf.text_rgb(edge, y, size, true, v, Align::Right, ink);
            } else {
                self.pdf.text(x, y, label_size, *strong, &label, Align::Left);
                self.pdf.text(edge, y, size, *strong, v, Align::Right);
            }
            y += t * if *strong { 16.0 } else { 11.0 };
        }
        y
    }

    /// QR del bonifico in alto a destra di un blocco che comincia in `top`, con le sue righe.
    fn pay_box(&mut self, code: &qr::Qr, lines: &[String], top: f32) {
        let x = A4_W - M - QR_SIDE;
        code.draw(&mut self.pdf, x, top, QR_SIDE);
        let (tx, tw) = (x - 128.0, 126.0);
        let mut y = top + 16.0;
        for (i, s) in lines.iter().enumerate() {
            let (size, bold) = if i == 0 { (8.0, true) } else { (7.0, false) };
            for part in wrap(s, tw, size, bold) {
                self.pdf.text(tx, y, size, bold, &part, Align::Left);
                y += if i == 0 { 10.0 } else { 8.5 };
            }
        }
    }

    fn notes(&mut self, notes: &[String]) {
        let k = self.style.text_k();
        for n in notes {
            for p in wrap(n, A4_W - 2.0 * M, 8.0 * k, false) {
                self.ensure(10.0 * k);
                self.pdf.text(M, self.y, 8.0 * k, false, &p, Align::Left);
                self.y += 10.0 * k;
            }
            self.y += 4.0;
        }
    }
}

/// Testata di un documento: azienda, titolo, destinatario, informazioni.
pub(crate) struct Head<'a> {
    pub title: &'a str,
    pub subtitle: String,
    pub issuer: &'a [String],
    pub watermark: Option<&'a str>,
    pub recipient_title: &'a str,
    pub recipient: &'a [String],
    pub destination: &'a [String],
    pub info: &'a [(String, String)],
}

/// Larghezza dei valori accanto al riquadro del destinatario.
const INFO_W: f32 = A4_W / 2.0 + 10.0 - M - 84.0;
/// Righe di riferimenti (pagamento, ordini, DDT) che stanno in testata.
const INFO_ROWS: usize = 24;

/// Riferimenti da scrivere in testata e quelli di troppo (una differita con decine di DDT), che
/// continuano fra le note: lì c'è il salto pagina.
fn head_info(info: &[(String, String)], size: f32) -> (Vec<(String, String)>, Vec<String>) {
    let mut used = 0;
    let mut shown: Vec<(String, String)> = Vec::new();
    let mut rest: Vec<(String, Vec<&str>)> = Vec::new();
    for (k, v) in info {
        used += wrap(v, INFO_W, size, false).len();
        if used <= INFO_ROWS {
            shown.push((k.clone(), v.clone()));
        } else {
            match rest.iter_mut().find(|(r, _)| r == k) {
                Some((_, l)) => l.push(v),
                None => rest.push((k.clone(), vec![v])),
            }
        }
    }
    (shown, rest.into_iter().map(|(k, l)| format!("{}: {}", k, l.join("; "))).collect())
}

fn letterhead(l: &mut Layout, h: &Head) {
    let room = A4_W - 2.0 * M;
    let k = l.style.text_k();
    // titolo del documento a destra: se è lungo si rimpicciolisce
    let modern = l.style.template == Template::Modern;
    let title = h.title.to_uppercase();
    let mut size = l.style.title_size.unwrap_or(if modern { 17.0 } else { 15.0 }).clamp(10.0, 24.0);
    while size > 10.0 && text_width(&title, size, true) > room * 0.6 {
        size -= 0.5;
    }
    let title = fit(&title, room * 0.6, size, true);
    let marks: Vec<String> = h.watermark.map(|w| wrap(w, room * 0.6, 9.0, true)).unwrap_or_default();
    let right = marks.iter().map(|w| text_width(w, 9.0, true)).chain([text_width(&title, size, true), text_width(&h.subtitle, 10.0, false)]).fold(0.0, f32::max);
    // logo sopra i dati dell'emittente, oppure a destra sopra il titolo
    let mut head = M;
    if let (Some(idx), Some(img)) = (l.logo, l.style.logo.as_ref()) {
        let ratio = img.width as f32 / img.height.max(1) as f32;
        let scale = l.style.logo_scale.clamp(0.5, 2.0);
        // a sinistra non deve arrivare al titolo
        let (mw, mh) = ((170.0 * scale).min(if l.style.logo_right { room * 0.6 } else { (room - right - 14.0).max(150.0) }), 52.0 * scale);
        let (w, h) = if mw / ratio <= mh { (mw, mw / ratio) } else { (mh * ratio, mh) };
        l.pdf.image(idx, if l.style.logo_right { A4_W - M - w } else { M }, M - 6.0, w, h);
        if l.style.logo_right {
            head = M - 6.0 + h + 10.0;
        } else {
            l.y = M - 6.0 + h + 14.0;
        }
    }
    let tx = A4_W - M;
    if modern {
        l.pdf.text_rgb(tx, head + 10.0, size, true, &title, Align::Right, l.style.accent_f());
    } else {
        l.pdf.text(tx, head + 10.0, size, true, &title, Align::Right);
    }
    l.pdf.text(tx, head + 28.0, 10.0, false, &h.subtitle, Align::Right);
    let mut title_bottom = head + 34.0;
    for (i, w) in marks.iter().enumerate() {
        l.pdf.text(tx, head + 42.0 + i as f32 * 10.0, 9.0, true, w, Align::Right);
        title_bottom = head + 48.0 + i as f32 * 10.0;
    }

    // intestazione emittente: accanto al titolo la riga è più corta
    for (i, s) in h.issuer.iter().enumerate() {
        let (size, bold, step) = if i == 0 { (13.0, true, 15.0) } else { (8.0 * k, false, 10.0 * k) };
        let width = if l.y - size < title_bottom { (room - right - 14.0).max(150.0) } else { room };
        for part in wrap(s, width, size, bold) {
            l.pdf.text(M, l.y, size, bold, &part, Align::Left);
            l.y += step;
        }
    }
    let top = l.y.max(M + 58.0).max(title_bottom + 4.0);

    // riquadro destinatario
    let box_x = A4_W / 2.0 + 10.0;
    let box_w = A4_W - M - box_x;
    let mut by = top + 6.0;
    let boxed = |l: &mut Layout, by: f32, title: &str, lines: &[String], strong: bool| -> f32 {
        let mut parts: Vec<(String, f32, bool)> = Vec::new();
        for (i, s) in lines.iter().enumerate() {
            let (size, bold) = if i == 0 && strong { (9.5 * k, true) } else { (8.5 * k, false) };
            parts.extend(wrap(s, box_w - 12.0, size, bold).into_iter().map(|p| (p, size, bold)));
        }
        let h = 19.0 + 10.0 * k * parts.len() as f32;
        l.pdf.rect(box_x, by, box_w, h, None, true);
        l.pdf.text(box_x + 6.0, by + 11.0, 7.0, true, title, Align::Left);
        let mut y = by + 12.0 + 10.0 * k;
        for (p, size, bold) in &parts {
            l.pdf.text(box_x + 6.0, y, *size, *bold, p, Align::Left);
            y += 10.0 * k;
        }
        by + h + 6.0
    };
    if !h.recipient.is_empty() {
        by = boxed(l, by, h.recipient_title, h.recipient, true);
    }
    if !h.destination.is_empty() {
        by = boxed(l, by, "DESTINAZIONE", h.destination, false);
    }
    // informazioni a sinistra (pagamento, riferimenti...)
    let mut iy = top + 14.0;
    for (label, v) in h.info {
        l.pdf.text(M, iy, 7.0 * k, true, label, Align::Left);
        for (j, part) in wrap(v, INFO_W, 8.0 * k, false).iter().enumerate() {
            if j > 0 {
                iy += 9.5 * k;
            }
            l.pdf.text(M + 78.0, iy, 8.0 * k, false, part, Align::Left);
        }
        iy += 11.0 * k;
    }
    l.y = by.max(iy) + 10.0;
}

/// Colonne delle righe del documento. Le posizioni sono quelle solite finché il contenuto ci
/// sta; con importi o codici lunghi le colonne si allargano a spese della descrizione.
struct LineCols {
    desc: f32,
    desc_w: f32,
    code: f32,
    /// Bordo destro della quantità e bordo sinistro dell'unità di misura.
    qty: f32,
    unit: f32,
    unit_w: f32,
    price: f32,
    discount: f32,
    total: f32,
    vat: f32,
    codes: bool,
    prices: bool,
}

impl LineCols {
    fn new(style: &PrintStyle, doc: &PrintDoc) -> LineCols {
        let k = style.text_k();
        let widest = |label: &str, size: f32, cell: fn(&PrintLine) -> &str| doc.lines.iter().filter(|l| !l.is_text).map(|l| text_width(cell(l), size * k, false)).fold(text_width(label, 7.5 * k, true), f32::max);
        // sulla fascia dell'intestazione il testo sta un poco dentro
        let pad = if style.template == Template::Essential { 0.0 } else { 3.0 };
        let edge = A4_W - M - pad;
        let unit_w = widest("U.M.", 7.5, |l| &l.unit).min(42.0 * k);
        let (mut price, mut discount, total, unit);
        if doc.show_prices {
            total = if style.show_vat { edge - widest("IVA", 7.5, |l| &l.vat).max(15.0) - 8.0 } else { edge };
            // la riga di subtotale ha solo l'importo
            discount = total - widest("Importo", 8.0, |l| &l.total) - 8.0;
            price = discount;
            if style.show_discount {
                discount = discount.min(total - 52.0 * k);
                price = (discount - widest("Sc.%", 7.5, |l| &l.discount) - 8.0).min(discount - 36.0 * k);
            }
            unit = (M + 336.0).min(price - widest("Prezzo", 8.0, |l| &l.price) - 8.0 - unit_w);
        } else {
            // senza prezzi la quantità sta in fondo a destra e la descrizione usa tutto il foglio
            (price, discount, total) = (edge, edge, edge);
            unit = edge - unit_w.max(30.0 * k);
        }
        let qty = unit - 6.0;
        let desc = if style.show_codes { M + 62.0 * k } else { M + pad };
        LineCols { code: M + pad, vat: edge, desc, desc_w: (qty - widest("Q.tà", 8.0, |l| &l.qty) - 8.0 - desc).max(100.0), qty, unit, unit_w, price, discount, total, codes: style.show_codes, prices: doc.show_prices }
    }

    fn header(&self, l: &mut Layout) {
        l.band(M, A4_W - 2.0 * M, true);
        let mut cols = vec![(self.desc, "Descrizione", Align::Left), (self.qty, "Q.tà", Align::Right), (self.unit, "U.M.", Align::Left)];
        if self.codes {
            cols.push((self.code, "Codice", Align::Left));
        }
        if self.prices {
            cols.push((self.price, "Prezzo", Align::Right));
            cols.push((self.total, "Importo", Align::Right));
            if l.style.show_discount {
                cols.push((self.discount, "Sc.%", Align::Right));
            }
            if l.style.show_vat {
                cols.push((self.vat, "IVA", Align::Right));
            }
        }
        for (x, label, align) in cols {
            l.band_text(x, label, align);
        }
        l.y += 14.0;
    }
}

/// Genera il PDF di un `PrintDoc`.
pub fn render(doc: &PrintDoc) -> Vec<u8> {
    render_many(std::slice::from_ref(doc))
}

/// Più documenti in un solo PDF, ciascuno a partire da una nuova pagina.
pub fn render_many(docs: &[PrintDoc]) -> Vec<u8> {
    let title = match docs {
        [d] => format!("{} {}", d.title, d.number),
        _ => format!("{} documenti", docs.len()),
    };
    let mut l = Layout::new(&title);
    for (i, d) in docs.iter().enumerate() {
        l.begin(i == 0, &d.style, format!("{} {}", d.title, d.number), format!("{} n. {} del {} (segue)", d.title, d.number, d.date), &d.footer);
        draw_doc(&mut l, d);
        l.end();
    }
    l.pdf.finish()
}

fn draw_doc(l: &mut Layout, doc: &PrintDoc) {
    let (k, t) = (l.style.text_k(), l.style.totals_k());
    let (info, more) = head_info(&doc.info, 8.0 * k);
    letterhead(
        l,
        &Head {
            title: &doc.title,
            subtitle: format!("N. {}   del {}", doc.number, doc.date),
            issuer: &doc.issuer,
            watermark: doc.watermark.as_deref(),
            recipient_title: &doc.recipient_title,
            recipient: &doc.recipient,
            destination: &doc.destination,
            info: &info,
        },
    );

    // righe
    let cols = LineCols::new(&l.style, doc);
    cols.header(l);
    for (i, line) in doc.lines.iter().enumerate() {
        // le righe di solo testo non hanno importi: possono arrivare al margine
        let width = if line.is_text { A4_W - M - cols.desc } else { cols.desc_w };
        let parts = wrap(&line.description, width, 8.0 * k, line.is_text);
        let codes = if cols.codes && !line.is_text { wrap(&line.code, cols.desc - cols.code - 4.0, 7.5 * k, false) } else { Vec::new() };
        let count = parts.len().max(codes.len());
        let h = 10.0 * k * count as f32 + 3.0;
        // una riga resta intera, se sta in una pagina
        if l.ensure(if h <= 400.0 { h } else { 40.0 }) {
            cols.header(l);
        }
        l.row_start(i, h);
        if !line.is_text {
            let y = l.y;
            l.pdf.text(cols.qty, y, 8.0 * k, false, &line.qty, Align::Right);
            l.pdf.text(cols.unit, y, 7.5 * k, false, &fit(&line.unit, cols.unit_w, 7.5 * k, false), Align::Left);
            if doc.show_prices {
                l.pdf.text(cols.price, y, 8.0 * k, false, &line.price, Align::Right);
                if l.style.show_discount {
                    l.pdf.text(cols.discount, y, 7.5 * k, false, &line.discount, Align::Right);
                }
                l.pdf.text(cols.total, y, 8.0 * k, false, &line.total, Align::Right);
                if l.style.show_vat {
                    l.pdf.text(cols.vat, y, 7.5 * k, false, &line.vat, Align::Right);
                }
            }
        }
        for j in 0..count {
            if l.ensure(10.0 * k) {
                cols.header(l);
            }
            if let Some(c) = codes.get(j) {
                l.pdf.text(cols.code, l.y, 7.5 * k, false, c, Align::Left);
            }
            if let Some(p) = parts.get(j) {
                l.pdf.text(cols.desc, l.y, 8.0 * k, line.is_text, p, Align::Left);
            }
            l.y += 10.0 * k;
        }
        l.y += 3.0;
        l.row_end();
    }
    l.y += 8.0;

    // riepilogo IVA e totali
    if doc.show_prices {
        let note_x = M + 218.0;
        let notes: Vec<Vec<String>> = doc.vat_rows.iter().map(|(_, _, _, d)| if d.trim().is_empty() { Vec::new() } else { wrap(d, A4_W - M - 190.0 * t - 14.0 - note_x, 6.5, false) }).collect();
        let row_h = |n: &Vec<String>| (n.len() as f32 * 7.5 + 3.5).max(11.0 * t);
        let vat_h: f32 = notes.iter().map(row_h).sum();
        let tot_h: f32 = doc.totals.iter().map(|r| if r.2 { 20.0 * t } else { 11.0 * t }).sum();
        l.ensure(vat_h.max(tot_h) + 24.0);
        let top = l.y;
        if !doc.vat_rows.is_empty() {
            l.band(M, 300.0, false);
            l.pdf.text(M + 4.0, top, 7.5 * t, true, "Aliquota", Align::Left);
            l.pdf.text(M + 150.0, top, 7.5 * t, true, "Imponibile", Align::Right);
            l.pdf.text(M + 210.0, top, 7.5 * t, true, "Imposta", Align::Right);
            l.pdf.text(note_x, top, 7.5 * t, true, "Note", Align::Left);
        }
        let mut vy = top + 13.0;
        for ((a, imp, iva, _), note) in doc.vat_rows.iter().zip(&notes) {
            l.pdf.text(M + 4.0, vy, 8.0 * t, false, &fit(a, 140.0 - text_width(imp, 8.0 * t, false), 8.0 * t, false), Align::Left);
            l.pdf.text(M + 150.0, vy, 8.0 * t, false, imp, Align::Right);
            l.pdf.text(M + 210.0, vy, 8.0 * t, false, iva, Align::Right);
            for (j, p) in note.iter().enumerate() {
                l.pdf.text(note_x, vy + j as f32 * 7.5, 6.5, false, p, Align::Left);
            }
            vy += row_h(note);
        }
        let ty = l.amounts(&doc.totals, top);
        l.y = vy.max(ty) + 10.0;
    }

    // scadenze, con il QR del bonifico accanto
    let code = doc.pay_qr.as_ref().and_then(|q| Some((qr::encode(q.payload.as_bytes())?, &q.lines)));
    if !doc.payments.is_empty() || code.is_some() {
        let list = 20.0 + 10.0 * k * doc.payments.len() as f32;
        l.ensure(list.min(400.0).max(if code.is_some() { QR_SIDE + 4.0 } else { 0.0 }));
        let (top, page) = (l.y, l.pdf.page_count());
        if let Some((code, lines)) = &code {
            l.pay_box(code, lines, top - 12.0);
        }
        if !doc.payments.is_empty() {
            l.pdf.text(M, l.y, 8.0 * k, true, "SCADENZE", Align::Left);
            l.y += 11.0 * k;
        }
        for (data, mode, amount) in &doc.payments {
            l.ensure(10.0 * k);
            l.pdf.text(M, l.y, 8.0 * k, false, data, Align::Left);
            l.pdf.text(M + 70.0, l.y, 8.0 * k, false, &fit(mode, 212.0 - text_width(amount, 8.0 * k, false), 8.0 * k, false), Align::Left);
            l.pdf.text(M + 290.0, l.y, 8.0 * k, false, amount, Align::Right);
            l.y += 10.0 * k;
        }
        l.y += 6.0;
        if code.is_some() && l.pdf.page_count() == page {
            l.y = l.y.max(top + QR_SIDE - 2.0);
        }
    }

    l.notes(&more);
    l.notes(&doc.notes);
}

/// Dati dell'azienda per l'intestazione delle stampe.
pub fn company_lines(c: &Company) -> Vec<String> {
    let mut v = vec![c.display_name()];
    let mut addr = c.address.clone();
    if !c.civic.is_empty() {
        addr.push_str(&format!(", {}", c.civic));
    }
    v.push(addr);
    v.push(format!("{} {} {}", c.zip, c.city, if c.province.is_empty() { String::new() } else { format!("({})", c.province) }).trim().to_string());
    let mut fisc = String::new();
    if !c.vat_number.is_empty() {
        fisc.push_str(&format!("P.IVA {}{}", if c.vat_country == "IT" { "" } else { &c.vat_country }, c.vat_number));
    }
    if !c.tax_code.is_empty() && c.tax_code != c.vat_number {
        fisc.push_str(&format!("  C.F. {}", c.tax_code));
    }
    if !fisc.is_empty() {
        v.push(fisc);
    }
    let mut contacts = Vec::new();
    if !c.phone.is_empty() {
        contacts.push(format!("Tel. {}", c.phone));
    }
    if !c.email.is_empty() {
        contacts.push(c.email.clone());
    }
    if !c.pec.is_empty() {
        contacts.push(format!("PEC {}", c.pec));
    }
    if !contacts.is_empty() {
        v.push(contacts.join("  "));
    }
    if !c.rea_number.is_empty() {
        v.push(format!(
            "REA {}-{}{}",
            c.rea_office,
            c.rea_number,
            c.share_capital.map(|cap| format!("  Cap. soc. {} i.v.", fmt_eur(cap))).unwrap_or_default()
        ));
    }
    v.retain(|s| !s.trim().is_empty());
    v
}

/// Nome, indirizzo e codici fiscali di un cliente o fornitore, come si stampano nel riquadro.
pub fn party_lines(p: &openfatt_core::model::Party) -> Vec<String> {
    let mut v = vec![p.display_name(), p.full_address(), p.city_line()];
    if !p.vat_number.is_empty() {
        v.push(format!("P.IVA {}{}", if p.vat_country == "IT" || p.vat_country.is_empty() { "" } else { &p.vat_country }, p.vat_number));
    }
    if !p.tax_code.is_empty() && p.tax_code != p.vat_number {
        v.push(format!("C.F. {}", p.tax_code));
    }
    v.retain(|s| !s.trim().is_empty());
    v
}

/// Prepara la stampa di un documento del gestionale.
pub fn from_document(company: &Company, doc: &Document, totals: &Totals) -> PrintDoc {
    let p = &doc.party;
    let mut recipient = party_lines(p);
    if doc.kind.is_fiscal() {
        if !p.sdi_code.is_empty() {
            recipient.push(format!("Codice destinatario {}", p.sdi_code));
        } else if !p.pec.is_empty() {
            recipient.push(format!("PEC {}", p.pec));
        }
    }
    recipient.retain(|s| !s.trim().is_empty());

    let mut info = Vec::new();
    if let Some(pay) = &doc.payment {
        let terms = describe_installments(pay);
        let known = pay.name.to_lowercase().contains(&terms.to_lowercase());
        info.push(("Pagamento".to_string(), if known { pay.name.clone() } else { format!("{} ({})", pay.name, terms) }));
        if pay.show_iban && !company.iban.is_empty() {
            info.push(("IBAN".to_string(), format!("{} {}", company.iban, company.bank_name).trim().to_string()));
        }
    }
    for r in &doc.related {
        let kind = match r.kind.as_str() {
            "FATTURA" => "Rif. fattura",
            "CONTRATTO" => "Contratto",
            _ => "Vs. ordine",
        };
        let mut s = r.number.clone();
        if let Some(d) = r.date {
            s.push_str(&format!(" del {}", d.format("%d/%m/%Y")));
        }
        if !r.cig.is_empty() {
            s.push_str(&format!(" CIG {}", r.cig));
        }
        if !r.cup.is_empty() {
            s.push_str(&format!(" CUP {}", r.cup));
        }
        info.push((kind.to_string(), s));
    }
    // in una fattura emessa con un altro programma quel campo è il suo stesso numero
    if !doc.external_number.is_empty() && doc.external_number.trim() != doc.number_label() {
        info.push((if doc.kind == DocKind::RetailSale { "Scontrino" } else { "Doc. fornitore" }.into(), doc.external_number.clone()));
    }
    if doc.kind == DocKind::StockTransfer {
        info.push(("Da magazzino".into(), if doc.warehouse.is_empty() { "predefinito".into() } else { doc.warehouse.clone() }));
        info.push(("A magazzino".into(), doc.to_warehouse.clone()));
    } else if !doc.warehouse.is_empty() && doc.kind.stock_effect() != 0 {
        info.push(("Magazzino".into(), doc.warehouse.clone()));
    }
    if let Some(t) = &doc.transport {
        if doc.kind.has_transport() {
            if !t.reason.is_empty() {
                info.push(("Causale trasp.".into(), t.reason.clone()));
            }
            if !t.by.is_empty() {
                info.push(("Trasporto a cura".into(), t.by.clone()));
            }
            if !t.carrier.is_empty() {
                let vat = t.carrier_vat.trim();
                info.push(("Vettore".into(), if vat.is_empty() { t.carrier.clone() } else { format!("{} - P.IVA {}", t.carrier, vat) }));
            }
            if let Some(n) = t.packages {
                info.push(("Colli".into(), n.to_string()));
            }
            if let Some(w) = t.gross_weight {
                info.push(("Peso lordo".into(), format!("{} kg", fmt_it_trim(w, 0, 3))));
            }
            if !t.appearance.is_empty() {
                info.push(("Aspetto beni".into(), t.appearance.clone()));
            }
            if !t.tracking.trim().is_empty() {
                info.push(("N. spedizione".into(), t.tracking.trim().to_string()));
            }
            if !t.port.is_empty() {
                info.push(("Porto".into(), t.port.clone()));
            }
            if let Some(s) = t.start {
                info.push(("Inizio trasporto".into(), s.format("%d/%m/%Y %H:%M").to_string()));
            }
        }
    }

    let show_prices = !matches!(doc.kind, DocKind::DeliveryNote | DocKind::StockTransfer | DocKind::Production);
    let cur = doc.currency_code().to_string();
    let mut lines = Vec::new();
    for lc in &totals.lines {
        let src = lc.index.and_then(|i| doc.lines.get(i));
        if let Some(v) = lc.subtotal {
            lines.push(PrintLine { description: lc.description.clone(), total: fmt_eur(v), ..Default::default() });
            continue;
        }
        if lc.is_text {
            lines.push(PrintLine { description: lc.description.clone(), is_text: true, ..Default::default() });
            continue;
        }
        let disc = src.map(|l| {
            let mut d = l.discounts.clone();
            if !doc.discount.trim().is_empty() {
                if !d.is_empty() {
                    d.push('+');
                }
                d.push_str(doc.discount.trim());
            }
            d
        });
        lines.push(PrintLine {
            // agli ordini verso il fornitore si stampa il suo codice
            code: src.map(|l| if l.supplier_code.trim().is_empty() { l.code.clone() } else { l.supplier_code.clone() }).unwrap_or_default(),
            description: src.map(|l| l.description_with_tracking()).unwrap_or_else(|| lc.description.clone()),
            qty: fmt_it_trim(lc.qty, 0, 4),
            unit: src.map(|l| l.unit.clone()).unwrap_or_default(),
            price: fmt_it_trim(src.map(|l| l.unit_price).unwrap_or(lc.unit_net), 2, 6),
            discount: disc.unwrap_or_default(),
            total: fmt_eur(lc.total),
            vat: lc.vat.label(),
            is_text: false,
        });
    }
    let _ = LineKind::Item;

    let vat_rows = totals
        .vat_rows
        .iter()
        .map(|r| {
            let label = match &r.natura {
                Some(n) => format!("{} {}", n, codes::describe(codes::NATURA, n)).chars().take(28).collect(),
                None => format!("{}%", fmt_it_trim(r.rate, 0, 2)),
            };
            let note = if r.liability == "S" { "Scissione pagamenti art. 17-ter".to_string() } else { r.legal_ref.clone() };
            (label, fmt_eur(r.taxable), fmt_eur(r.tax), note)
        })
        .collect();

    let mut tot = vec![("Imponibile".to_string(), fmt_eur(totals.taxable), false), ("IVA".to_string(), fmt_eur(totals.tax), false)];
    if let Some(pf) = &totals.pension_fund {
        tot.insert(0, (format!("{} {}%", codes::pension_name(&pf.kind), fmt_it_trim(pf.rate, 0, 2)), fmt_eur(pf.amount), false));
    }
    tot.push(("Totale documento".to_string(), format!("{} {}", cur, fmt_eur(totals.total)), true));
    for w in &totals.withholdings {
        tot.push((format!("{} {}%", codes::withholding_name(&w.kind), fmt_it_trim(w.rate, 0, 2)), format!("-{}", fmt_eur(w.amount)), false));
    }
    if doc.vat_liability == "S" {
        tot.push(("IVA in scissione".into(), format!("-{}", fmt_eur(totals.tax)), false));
    }
    if totals.net_to_pay != totals.total {
        tot.push(("Netto a pagare".to_string(), format!("{} {}", cur, fmt_eur(totals.net_to_pay)), true));
    }

    let payments = doc
        .due_dates
        .iter()
        .map(|d| (d.date.format("%d/%m/%Y").to_string(), codes::describe(codes::MODALITA_PAGAMENTO, &d.mp_code).to_string(), fmt_eur(d.amount)))
        .collect();

    let mut notes = Vec::new();
    if let Some(s) = totals.stamp {
        notes.push(format!("Imposta di bollo assolta in modo virtuale ai sensi del DM 17/06/2014 (EUR {}).", fmt_eur(s)));
    }
    if !doc.causale.trim().is_empty() {
        notes.push(doc.causale.clone());
    }
    if !doc.notes.trim().is_empty() {
        notes.push(doc.notes.clone());
    }
    if !doc.intent_protocol.trim().is_empty() {
        let d = doc.party.intents.iter().find(|i| i.protocol == doc.intent_protocol).and_then(|i| i.date);
        notes.push(format!(
            "Operazione non imponibile art. 8 c.1 lett. c DPR 633/72 - dichiarazione d'intento prot. {}{}",
            doc.intent_protocol.trim(),
            d.map(|d| format!(" del {}", d.format("%d/%m/%Y"))).unwrap_or_default()
        ));
    }
    if doc.is_foreign_currency() {
        notes.push(format!(
            "Importi in {}. Cambio 1 EUR = {} {}. Controvalore in euro: imponibile EUR {}, IVA EUR {}, totale EUR {}.",
            cur,
            fmt_it_trim(doc.exchange_rate, 0, 8),
            cur,
            fmt_eur(doc.to_eur(totals.taxable)),
            fmt_eur(doc.to_eur(totals.tax)),
            fmt_eur(doc.to_eur(totals.total))
        ));
    }
    if doc.kind.is_fiscal() {
        notes.push("Copia di cortesia: l'originale è la fattura elettronica trasmessa tramite il Sistema di Interscambio.".into());
    }

    PrintDoc {
        title: doc.kind.label().to_string(),
        number: doc.number_label(),
        date: doc.date.format("%d/%m/%Y").to_string(),
        issuer: company_lines(company),
        recipient_title: if doc.kind.is_purchase() { "FORNITORE".into() } else { "SPETT.LE".into() },
        recipient,
        destination: doc.destination.lines().map(|s| s.to_string()).filter(|s| !s.trim().is_empty()).collect(),
        info,
        lines,
        vat_rows,
        totals: tot,
        payments,
        pay_qr: None,
        notes,
        footer: company.invoice_footer.clone(),
        show_prices,
        style: PrintStyle::default(),
        watermark: match doc.status {
            openfatt_core::model::DocStatus::Draft => Some("BOZZA - documento non emesso".into()),
            openfatt_core::model::DocStatus::Cancelled => Some("ANNULLATO".into()),
            _ => None,
        },
    }
}

/// Prepara la stampa leggibile di una fattura elettronica (es. ricevuta da un fornitore).
pub fn from_einvoice(f: &openfatt_fatturapa::FatturaElettronica, body: usize) -> PrintDoc {
    use openfatt_fatturapa::model::*;
    let b = &f.bodies[body.min(f.bodies.len().saturating_sub(1))];
    let ced = &f.header.cedente;
    let cess = &f.header.cessionario;
    let addr = |i: &Indirizzo| {
        vec![
            format!("{}{}", i.indirizzo, i.numero_civico.as_ref().map(|c| format!(", {}", c)).unwrap_or_default()),
            format!("{} {} {} {}", i.cap, i.comune, i.provincia.as_ref().map(|p| format!("({})", p)).unwrap_or_default(), if i.nazione == "IT" { "" } else { &i.nazione }).trim().to_string(),
        ]
    };
    let mut issuer = vec![ced.anagrafica.display()];
    issuer.extend(addr(&ced.sede));
    issuer.push(format!(
        "P.IVA {}{}{}",
        ced.id_fiscale_iva.paese,
        ced.id_fiscale_iva.codice,
        ced.codice_fiscale.as_ref().map(|c| format!("  C.F. {}", c)).unwrap_or_default()
    ));
    issuer.push(format!("Regime fiscale {} {}", ced.regime_fiscale, codes::describe(codes::REGIME_FISCALE, &ced.regime_fiscale)));
    let mut recipient = vec![cess.anagrafica.display()];
    recipient.extend(addr(&cess.sede));
    if let Some(id) = &cess.id_fiscale_iva {
        recipient.push(format!("P.IVA {}{}", id.paese, id.codice));
    }
    if let Some(cf) = &cess.codice_fiscale {
        recipient.push(format!("C.F. {}", cf));
    }
    let d = &b.dati_generali.documento;
    let mut info = vec![
        ("Tipo documento".to_string(), format!("{} {}", d.tipo_documento, codes::document_type(&d.tipo_documento))),
        ("Trasmissione".to_string(), format!("{} - prog. {} - dest. {}", f.versione, f.header.dati_trasmissione.progressivo_invio, f.header.dati_trasmissione.codice_destinatario)),
    ];
    for o in &b.dati_generali.ordini_acquisto {
        info.push(("Ordine".into(), format!("{} {}", o.id_documento, o.data.map(|x| x.format("%d/%m/%Y").to_string()).unwrap_or_default())));
    }
    for ddt in &b.dati_generali.ddt {
        info.push(("DDT".into(), format!("{} del {}", ddt.numero_ddt, ddt.data_ddt.format("%d/%m/%Y"))));
    }
    for fc in &b.dati_generali.fatture_collegate {
        info.push(("Fattura collegata".into(), format!("{} {}", fc.id_documento, fc.data.map(|x| x.format("%d/%m/%Y").to_string()).unwrap_or_default())));
    }
    let lines = b
        .linee
        .iter()
        .map(|l| {
            let disc: Vec<String> = l
                .sconto_maggiorazione
                .iter()
                .map(|s| {
                    let sign = if s.tipo == "MG" { "+" } else { "" };
                    match (s.percentuale, s.importo) {
                        (Some(p), _) => format!("{}{}", sign, fmt_it_trim(p, 0, 2)),
                        (None, Some(i)) => format!("{}{}€", sign, fmt_it_trim(i, 2, 4)),
                        _ => String::new(),
                    }
                })
                .collect();
            PrintLine {
                code: l.codice_articolo.first().map(|c| c.valore.clone()).unwrap_or_default(),
                description: l.descrizione.clone(),
                qty: l.quantita.map(|q| fmt_it_trim(q, 0, 4)).unwrap_or_default(),
                unit: l.unita_misura.clone().unwrap_or_default(),
                price: fmt_it_trim(l.prezzo_unitario, 2, 6),
                discount: disc.join("+"),
                total: fmt_eur(l.prezzo_totale),
                vat: match &l.natura {
                    Some(n) => n.clone(),
                    None => format!("{}%", fmt_it_trim(l.aliquota_iva, 0, 2)),
                },
                is_text: false,
            }
        })
        .collect();
    let vat_rows = b
        .riepilogo
        .iter()
        .map(|r| {
            (
                r.natura.clone().unwrap_or_else(|| format!("{}%", fmt_it_trim(r.aliquota_iva, 0, 2))),
                fmt_eur(r.imponibile_importo),
                fmt_eur(r.imposta),
                r.riferimento_normativo.clone().unwrap_or_else(|| r.esigibilita_iva.clone().map(|e| format!("Esigibilità {}", e)).unwrap_or_default()),
            )
        })
        .collect();
    let taxable: Decimal = b.riepilogo.iter().map(|r| r.imponibile_importo).sum();
    let tax: Decimal = b.riepilogo.iter().map(|r| r.imposta).sum();
    let total = openfatt_fatturapa::to_domain::declared_total(b);
    let mut totals = vec![("Imponibile".into(), fmt_eur(taxable), false), ("IVA".into(), fmt_eur(tax), false), ("Totale documento".into(), format!("EUR {}", fmt_eur(total)), true)];
    for r in &d.dati_ritenuta {
        totals.push((format!("{} {}%", codes::withholding_name(&r.tipo_ritenuta), fmt_it_trim(r.aliquota_ritenuta, 0, 2)), format!("-{}", fmt_eur(r.importo_ritenuta)), false));
    }
    let payments = b
        .pagamenti
        .iter()
        .flat_map(|p| p.dettagli.iter())
        .map(|dp| {
            (
                dp.data_scadenza.map(|x| x.format("%d/%m/%Y").to_string()).unwrap_or_else(|| "-".into()),
                format!(
                    "{}{}",
                    codes::describe(codes::MODALITA_PAGAMENTO, &dp.modalita_pagamento),
                    dp.iban.as_ref().map(|i| format!(" IBAN {}", i)).unwrap_or_default()
                ),
                fmt_eur(dp.importo),
            )
        })
        .collect();
    let mut notes: Vec<String> = d.causale.clone();
    if let Some(bo) = &d.dati_bollo {
        notes.push(format!("Bollo virtuale: {}", bo.importo_bollo.map(fmt_eur).unwrap_or_default()));
    }
    if !b.allegati.is_empty() {
        notes.push(format!("Allegati: {}", b.allegati.iter().map(|a| a.nome.clone()).collect::<Vec<_>>().join(", ")));
    }
    PrintDoc {
        title: codes::document_type(&d.tipo_documento).to_string(),
        number: d.numero.clone(),
        date: d.data.map(|x| x.format("%d/%m/%Y").to_string()).unwrap_or_default(),
        issuer,
        recipient_title: "CESSIONARIO / COMMITTENTE".into(),
        recipient,
        destination: vec![],
        info,
        lines,
        vat_rows,
        totals,
        payments,
        pay_qr: None,
        notes,
        footer: "Rappresentazione leggibile della fattura elettronica".into(),
        show_prices: true,
        watermark: None,
        style: PrintStyle::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_pdf_multi_page() {
        let mut d = PrintDoc { title: "Fattura".into(), number: "1".into(), date: "01/01/2026".into(), show_prices: true, ..Default::default() };
        d.issuer = vec!["Azienda àèìòù €".into(), "Via (prova) \\ 1".into()];
        d.recipient = vec!["Cliente".into()];
        for i in 0..120 {
            d.lines.push(PrintLine { code: format!("A{}", i), description: "Descrizione molto lunga che deve andare a capo più volte per verificare il ritorno a capo automatico".into(), qty: "1".into(), price: "1,00".into(), total: "1,00".into(), vat: "22%".into(), ..Default::default() });
        }
        d.totals = vec![("Totale".into(), "120,00".into(), true)];
        let pdf = render(&d);
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.matches("/Type /Page ").count() > 2);
        // le parentesi nel testo sono protette
        assert!(s.contains("\\(prova\\)"));
    }

    /// Testo stampato: pagina, x, y dal basso, larghezza, corpo.
    #[derive(Debug, Clone)]
    pub(crate) struct Placed {
        pub page: usize,
        pub x: f32,
        pub y: f32,
        pub w: f32,
        pub size: f32,
        pub text: String,
    }

    /// Rilegge i testi dai comandi del PDF (i contenuti delle pagine non sono compressi).
    pub(crate) fn placed(pdf: &[u8]) -> Vec<Placed> {
        let s: String = pdf.iter().map(|&b| b as char).collect();
        let mut out = Vec::new();
        for (page, body) in s.split("stream\n").skip(1).step_by(2).enumerate() {
            for line in body.lines().filter(|l| l.starts_with("BT /F")) {
                let bold = line.starts_with("BT /F2");
                let n: Vec<f32> = line[6..line.find('(').unwrap()].split_whitespace().filter_map(|t| t.parse().ok()).collect();
                let text = line[line.find('(').unwrap() + 1..line.rfind(") Tj").unwrap()].replace("\\(", "(").replace("\\)", ")").replace("\\\\", "\\");
                let (size, x, y) = (n[0], n[1], n[2]);
                // byte cp1252 -> larghezza: i caratteri oltre l'ASCII qui servono solo per la misura
                let w = text.chars().map(|c| writer::text_width(&match c as u32 { 0x80 => "€".to_string(), 0x85 => "…".into(), 0x92 => "’".into(), _ => c.to_string() }, size, bold)).sum();
                out.push(Placed { page, x, y, w, size, text });
            }
        }
        out
    }

    /// Niente fuori dal foglio e niente testi uno sopra l'altro.
    pub(crate) fn assert_tidy(pdf: &[u8], what: &str) {
        let all = placed(pdf);
        assert!(!all.is_empty(), "{}: nessun testo", what);
        for t in &all {
            assert!(t.x >= 20.0 && t.x + t.w <= A4_W - 20.0 && t.y >= 14.0 && t.y <= A4_H - 14.0, "{}: fuori dal foglio {:?}", what, t);
        }
        for (i, a) in all.iter().enumerate() {
            for b in all[i + 1..].iter().filter(|b| b.page == a.page) {
                let x = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                let y = (a.y + a.size * 0.68).min(b.y + b.size * 0.68) - a.y.max(b.y);
                assert!(x <= 0.6 || y <= 0.6, "{}: {:?} sopra {:?}", what, a, b);
            }
        }
    }

    fn crowded(template: Template, prices: bool, codes: bool) -> PrintDoc {
        let mut d = PrintDoc { title: "Autofattura / integrazione".into(), number: "1234/ESTERO".into(), date: "31/12/2026".into(), show_prices: prices, ..Default::default() };
        d.issuer = vec!["Società Cooperativa Agricola Produttori Ortofrutticoli della Valle di Non e di Sole a responsabilità limitata".into(), "Via Alcide De Gasperi 118/A".into(), "38121 Trento (TN)".into(), "P.IVA 12345678903  C.F. RSSMRA80A01H501U".into(), "Tel. 0461 000000  amministrazione.contabilita@cooperativa-produttori-valle.example  PEC cooperativa-produttori-valle@pec.example".into()];
        d.watermark = Some("BOZZA - documento non emesso - COPIA PER IL DESTINATARIO".into());
        d.recipient_title = "SPETT.LE".into();
        d.recipient = vec!["Istituto Autonomo per l'Edilizia Residenziale Pubblica della Provincia di Reggio nell'Emilia".into(), "Strada Provinciale per Castelnovo di Sotto e Cadelbosco di Sopra 1024 interno 7".into(), "42121 Reggio nell'Emilia (RE)".into()];
        d.destination = vec!["Cantiere di via Monsignor Giovanni Battista Scalabrini angolo via dei Mille".into(), "20100 Milano".into()];
        d.info = vec![("Pagamento".into(), "Bonifico bancario 30-60-90 giorni data fattura fine mese con anticipo del trenta per cento all'ordine".into()), ("IBAN".into(), "IT60X0542811101000000123456 Banca Popolare di Prova".into())];
        for i in 0..70 {
            d.lines.push(PrintLine { code: format!("ART-SPECIALE-LUNGHISSIMO-{:04}", i), description: "Descrizione molto lunga che deve andare a capo più volte senza finire sopra la quantità né sopra il codice dell'articolo".into(), qty: "12.345,6789".into(), unit: "confezione".into(), price: "1.234,567891".into(), discount: "10+5+3".into(), total: "123.456,78".into(), vat: "N3.6".into(), is_text: false });
        }
        d.lines.push(PrintLine { description: "Capitolato. ".repeat(900), is_text: true, ..Default::default() });
        d.lines.push(PrintLine { description: "Ultima riga".into(), qty: "1".into(), unit: "pz".into(), price: "1,00".into(), total: "1,00".into(), vat: "22%".into(), ..Default::default() });
        for i in 0..6 {
            d.vat_rows.push((format!("N3.{} Non imponibili - a seguito", i + 1), "1.234.567,89".into(), "271.604,94".into(), "Operazione in franchigia da IVA ai sensi dell'art. 1, commi da 54 a 89, della Legge n. 190/2014 e successive modificazioni".into()));
        }
        d.totals = vec![("Contributo Cassa commercialisti 4%".into(), "1.000,00".into(), false), ("Imponibile".into(), "1.234.567,89".into(), false), ("IVA".into(), "271.604,94".into(), false), ("Totale documento".into(), "EUR 1.506.172,83".into(), true), ("Ritenuta d'acconto 20%".into(), "-246.913,58".into(), false), ("Netto a pagare".into(), "EUR 1.259.259,25".into(), true)];
        d.payments = (1..=4).map(|i| (format!("31/0{}/2027", i), "Bonifico IBAN IT60X0542811101000000123456 presso Banca Popolare".into(), "314.814,81".into())).collect();
        d.pay_qr = Some(PayQr { payload: "BCD\n002\n1\nSCT\n\nSocieta Prova\nIT60X0542811101000000123456\nEUR314814.81\n\n\nFattura 1234".into(), lines: vec!["Paga con il QR".into(), "Inquadra il codice con l'app della tua banca: beneficiario, IBAN, importo e causale sono già scritti.".into(), "Rata del 31/01/2027: € 314.814,81".into()] });
        d.notes = vec!["Nota molto lunga. ".repeat(40)];
        d.footer = "Società soggetta a direzione e coordinamento di Esempio Holding S.p.A. - Registro delle imprese di Trento - Capitale sociale € 1.000.000,00 interamente versato - Albo delle società cooperative n. A000000 - I dati personali sono trattati secondo il Regolamento UE 2016/679".into();
        d.style = PrintStyle { template, show_codes: codes, ..Default::default() };
        d
    }

    #[test]
    fn stampa_ordinata_anche_con_testi_lunghi() {
        for template in [Template::Classic, Template::Modern, Template::Essential] {
            for (prices, codes) in [(true, true), (true, false), (false, true)] {
                let pdf = render(&crowded(template, prices, codes));
                assert_tidy(&pdf, &format!("{:?} prezzi {} codici {}", template, prices, codes));
                let all = placed(&pdf);
                let pages = all.iter().map(|t| t.page).max().unwrap() + 1;
                assert!(pages > 3);
                // ogni pagina porta il suo numero e il totale delle pagine
                for p in 0..pages {
                    let label = format!("pagina {} di {}", p + 1, pages);
                    assert!(all.iter().any(|t| t.page == p && t.text.ends_with(&label)), "manca {}", label);
                }
                let has = |s: &str| all.iter().any(|t| t.text.contains(s));
                assert!(has("Ultima riga"));
                // il riferimento normativo esce per intero, su più righe
                assert_eq!(has("modificazioni"), prices);
            }
        }
    }

    /// Una differita con ottanta DDT: i riferimenti non escono dal foglio e ci sono tutti.
    #[test]
    fn differita_con_molti_ddt() {
        let mut d = crowded(Template::Classic, true, true);
        d.lines.truncate(2);
        d.info = vec![("Pagamento".into(), "Bonifico 30 gg".into())];
        d.info.extend((1..=80).map(|i| ("DDT".to_string(), format!("{} del 15/11/2026", 1000 + i))));
        d.info.push(("Vettore".into(), "Trasporti Prova S.r.l.".into()));
        let pdf = render(&d);
        assert_tidy(&pdf, "molti DDT");
        let text = placed(&pdf).iter().map(|t| t.text.clone()).collect::<Vec<_>>().join(" ");
        for i in 1..=80 {
            assert!(text.contains(&format!("{} del", 1000 + i)), "manca il DDT {}", 1000 + i);
        }
        assert!(text.contains("Trasporti Prova"));
    }

    #[test]
    fn documento_corto_con_qr_del_bonifico() {
        let mut d = crowded(Template::Classic, true, true);
        d.lines.truncate(2);
        d.vat_rows.truncate(1);
        d.payments.truncate(1);
        d.notes.clear();
        let with = render(&d);
        assert_tidy(&with, "corto");
        assert!(placed(&with).iter().any(|t| t.text.contains("Paga con il QR")));
        d.pay_qr = None;
        assert!(render(&d).len() + 5000 < with.len(), "il codice è disegnato");
    }

    /// Con ogni misura e ogni tipo di riga la pagina resta ordinata e non si perde niente.
    #[test]
    fn misure_e_righe_a_scelta() {
        let mut bytes = Vec::new();
        let mut enc = png::Encoder::new(&mut bytes, 30, 10);
        enc.set_color(png::ColorType::Grayscale);
        enc.write_header().unwrap().write_image_data(&[90; 300]).unwrap();
        let logo = Image::from_bytes(&bytes).unwrap();
        for template in [Template::Classic, Template::Modern, Template::Essential] {
            for (text_size, title_size, rows, logo_right, logo_scale) in [(7.0, 12.0, RowStyle::Plain, false, 0.5), (9.0, 20.0, RowStyle::Striped, true, 1.0), (10.0, 24.0, RowStyle::Striped, false, 2.0), (10.0, 24.0, RowStyle::Lines, true, 2.0)] {
                for (prices, codes) in [(true, true), (false, true)] {
                    let mut d = crowded(template, prices, codes);
                    d.style = PrintStyle { text_size, title_size: Some(title_size), rows, logo_right, logo_scale, logo: Some(logo.clone()), ..d.style };
                    let pdf = render(&d);
                    let what = format!("{:?} corpo {} logo a destra {} prezzi {}", template, text_size, logo_right, prices);
                    assert_tidy(&pdf, &what);
                    let all = placed(&pdf);
                    let has = |s: &str| all.iter().any(|t| t.text.contains(s));
                    assert!(has("Ultima riga"), "{}", what);
                    assert_eq!(has("modificazioni"), prices, "{}", what);
                    assert_eq!(has("Totale documento"), prices, "{}: voce del totale intera", what);
                }
            }
        }
    }

    #[test]
    fn colori_a_scelta() {
        let mut d = crowded(Template::Classic, true, true);
        let count = |d: &PrintDoc, s: &str| String::from_utf8_lossy(&render(d)).matches(s).count();
        // senza scelte il modello classico non usa colori per i testi
        assert_eq!(count(&d, " rg\n"), 0);
        d.style.ink = Some((255, 0, 0));
        d.style.line = Some((0, 255, 0));
        d.style.fill = Some((0, 0, 255));
        assert_eq!(count(&d, "1.000 0.000 0.000 rg\n"), count(&d, "BT /F"), "tutti i testi");
        assert!(count(&d, "0.000 1.000 0.000 RG") > 70, "linee e riquadri");
        assert!(count(&d, "0.000 0.000 1.000 rg") > 0, "fondi");
        // il QR resta nero, altrimenti non si legge
        assert!(count(&d, "0.000 g") > 100);
        // righe alternate: un fondo ogni due righe
        d.style = PrintStyle { rows: RowStyle::Striped, ..Default::default() };
        assert_eq!(count(&d, "0.950 0.950 0.950 rg"), 36);
    }

    #[test]
    fn testo_leggibile_sul_colore_aziendale() {
        let on = |c: (u8, u8, u8)| PrintStyle { accent: c, ..Default::default() }.on_accent();
        assert_eq!(on((0x1d, 0x5f, 0xbf)), (1.0, 1.0, 1.0));
        assert_eq!(on((0xff, 0xe0, 0x3a)), (0.0, 0.0, 0.0));
    }

    #[test]
    fn wrapping() {
        let w = wrap("uno due tre quattro cinque sei sette otto nove dieci", 60.0, 8.0, false);
        assert!(w.len() > 1);
        assert!(w.iter().all(|l| writer::text_width(l, 8.0, false) <= 60.0));
    }
}
