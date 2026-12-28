//! Stampa su rotolo (stampanti termiche da 80 o 58 mm): lo stesso documento impaginato in
//! una colonna stretta, con la pagina alta quanto serve. Si stampa dal PDF con il driver
//! della stampante, senza comandi proprietari.

use crate::writer::{text_width, wrap, Align, Pdf};
use crate::PrintDoc;

const MM: f32 = 72.0 / 25.4;

/// Altezza minima di una pagina (rotolo), in punti.
const MIN_H: f32 = 200.0;

/// Una riga da disegnare: testo a sinistra, testo a destra, corpo, grassetto, separatore.
enum Row {
    Text { left: String, right: String, size: f32, bold: bool, center: bool },
    Rule,
    Gap(f32),
}

/// Testo a sinistra e valore a destra: se nella riga non ci stanno, il testo va a capo e il
/// valore resta accanto all'ultima parte, o da solo sotto.
fn pair(out: &mut Vec<Row>, left: &str, right: &str, size: f32, bold: bool, width: f32) {
    let row = |left: String, right: &str| Row::Text { left, right: right.to_string(), size, bold, center: false };
    let beside = |t: &str| text_width(t, size, bold) + 6.0 + text_width(right, size, bold) <= width;
    if beside(left) {
        return out.push(row(left.to_string(), right));
    }
    let mut parts = wrap(left, width, size, bold);
    let last = parts.pop().unwrap_or_default();
    out.extend(parts.into_iter().map(|p| row(p, "")));
    if right.is_empty() || beside(&last) {
        out.push(row(last, right));
    } else {
        out.push(row(last, ""));
        out.push(row(String::new(), right));
    }
}

fn rows(doc: &PrintDoc, width: f32) -> Vec<Row> {
    let mut out = Vec::new();
    let t = |left: &str, size: f32, bold: bool, center: bool| Row::Text { left: left.to_string(), right: String::new(), size, bold, center };
    for (i, s) in doc.issuer.iter().enumerate() {
        for w in wrap(s, width, if i == 0 { 10.0 } else { 8.0 }, i == 0) {
            out.push(t(&w, if i == 0 { 10.0 } else { 8.0 }, i == 0, true));
        }
    }
    out.push(Row::Rule);
    let mut centered = |s: &str, size: f32, bold: bool| out.extend(wrap(s, width, size, bold).iter().map(|w| t(w, size, bold, true)));
    centered(&doc.title.to_uppercase(), 10.0, true);
    centered(&format!("N. {} del {}", doc.number, doc.date), 8.5, false);
    if let Some(w) = &doc.watermark {
        centered(w, 8.0, true);
    }
    if !doc.recipient.is_empty() {
        out.push(Row::Gap(4.0));
        out.push(t(&doc.recipient_title, 7.0, true, false));
        for s in &doc.recipient {
            for w in wrap(s, width, 8.0, false) {
                out.push(t(&w, 8.0, false, false));
            }
        }
    }
    for (k, v) in &doc.info {
        for w in wrap(&format!("{}: {}", k, v), width, 7.5, false) {
            out.push(t(&w, 7.5, false, false));
        }
    }
    out.push(Row::Rule);
    for l in &doc.lines {
        if l.is_text {
            for w in wrap(&l.description, width, 8.0, false) {
                out.push(t(&w, 8.0, false, false));
            }
            continue;
        }
        let desc = if l.code.trim().is_empty() { l.description.clone() } else { format!("{} {}", l.code, l.description) };
        for w in wrap(&desc, width, 8.5, false) {
            out.push(t(&w, 8.5, false, false));
        }
        if doc.show_prices {
            let qty = format!("  {} {} x {}{}", l.qty, l.unit, l.price, if l.discount.is_empty() { String::new() } else { format!(" -{}", l.discount) });
            pair(&mut out, &qty, &l.total, 8.0, false, width);
        } else {
            pair(&mut out, &format!("  {} {}", l.qty, l.unit), "", 8.0, false, width);
        }
    }
    if doc.show_prices {
        out.push(Row::Rule);
        for (k, v, strong) in &doc.totals {
            pair(&mut out, k, v, if *strong { 10.0 } else { 8.5 }, *strong, width);
        }
        if !doc.vat_rows.is_empty() {
            out.push(Row::Gap(3.0));
            for (rate, taxable, tax, _) in &doc.vat_rows {
                pair(&mut out, &format!("IVA {} su {}", rate, taxable), tax, 7.5, false, width);
            }
        }
        for (date, how, amount) in &doc.payments {
            pair(&mut out, &format!("{} {}", date, how), amount, 7.5, false, width);
        }
    }
    if !doc.notes.is_empty() {
        out.push(Row::Rule);
        for n in &doc.notes {
            for part in n.lines() {
                for w in wrap(part, width, 7.5, false) {
                    out.push(t(&w, 7.5, false, false));
                }
            }
        }
    }
    if !doc.footer.trim().is_empty() {
        out.push(Row::Gap(4.0));
        for w in wrap(doc.footer.trim(), width, 7.0, false) {
            out.push(t(&w, 7.0, false, true));
        }
    }
    out
}

fn height_of(r: &Row) -> f32 {
    match r {
        Row::Text { size, .. } => size * 1.35,
        Row::Rule => 8.0,
        Row::Gap(g) => *g,
    }
}

/// PDF su rotolo largo `paper_mm` (80 o 58), margini di 4 mm.
pub fn render_roll(docs: &[PrintDoc], paper_mm: f32) -> Vec<u8> {
    let w = paper_mm * MM;
    let margin = 4.0 * MM;
    let width = w - 2.0 * margin;
    let all: Vec<Vec<Row>> = docs.iter().map(|d| rows(d, width)).collect();
    // una pagina per documento, alta quanto il documento più lungo
    let h = all.iter().map(|r| r.iter().map(height_of).sum::<f32>() + 2.0 * margin + 10.0).fold(MIN_H, f32::max);
    let title = docs.first().map(|d| format!("{} {}", d.title, d.number)).unwrap_or_default();
    let mut pdf = Pdf::with_size(&title, w, h);
    for (i, doc_rows) in all.iter().enumerate() {
        if i > 0 {
            pdf.new_page();
        }
        let mut y = margin + 8.0;
        for r in doc_rows {
            match r {
                Row::Text { left, right, size, bold, center } => {
                    if *center {
                        pdf.text(w / 2.0, y, *size, *bold, left, Align::Center);
                    } else {
                        pdf.text(margin, y, *size, *bold, left, Align::Left);
                        if !right.is_empty() {
                            pdf.text(w - margin, y, *size, *bold, right, Align::Right);
                        }
                    }
                    y += size * 1.35;
                }
                Row::Rule => {
                    pdf.line(margin, y - 4.0, w - margin, y - 4.0, 0.4);
                    y += 8.0;
                }
                Row::Gap(g) => y += g,
            }
        }
    }
    pdf.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PrintLine;

    #[test]
    fn rotolo_80mm_largo_giusto_e_con_tutte_le_righe() {
        let mut d = PrintDoc { title: "DDT".into(), number: "12".into(), date: "28/11/2026".into(), show_prices: true, ..Default::default() };
        d.issuer = vec!["Azienda Srl".into(), "Via Roma 1, Trento".into()];
        for i in 0..40 {
            d.lines.push(PrintLine { code: format!("A{}", i), description: "Articolo con una descrizione piuttosto lunga da andare a capo".into(), qty: "1".into(), unit: "pz".into(), price: "10,00".into(), total: "10,00".into(), ..Default::default() });
        }
        d.totals.push(("Totale".into(), "400,00".into(), true));
        let pdf = render_roll(&[d.clone(), d], 80.0);
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.starts_with("%PDF-1.4"));
        // 80 mm = 226,77 punti
        assert!(s.contains("226.77"), "larghezza della pagina");
        assert!(s.contains("/Count 2"));
        assert!(s.contains("(Totale)"));
        assert!(s.matches("(A39 ").count() >= 2 || s.contains("A39"));
    }

    /// Sul rotolo da 58 mm quantità, prezzo e sconto non si tagliano: vanno a capo.
    #[test]
    fn rotolo_58mm_senza_testi_tagliati() {
        let mut d = PrintDoc { title: "Fattura accompagnatoria".into(), number: "1234/A".into(), date: "28/11/2026".into(), show_prices: true, ..Default::default() };
        d.lines.push(PrintLine { code: "A1".into(), description: "Articolo".into(), qty: "1.250".into(), unit: "conf".into(), price: "1.234,56".into(), discount: "10%+5%+3%".into(), total: "1.279.875,50".into(), ..Default::default() });
        d.totals = vec![("Imponibile".into(), "1.279.875,50".into(), false), ("Totale documento".into(), "EUR 1.561.448,11".into(), true)];
        d.payments = vec![("31/12/2026".into(), "Ricevuta bancaria".into(), "1.561.448,11".into())];
        let width = 50.0 * MM;
        let all = rows(&d, width);
        let mut words = String::new();
        for r in &all {
            if let Row::Text { left, right, size, bold, .. } = r {
                let gap = if right.is_empty() { 0.0 } else { 6.0 };
                assert!(text_width(left, *size, *bold) + text_width(right, *size, *bold) + gap <= width + 0.1, "'{}' '{}'", left, right);
                words.push_str(&format!("{} {} ", left.trim(), right));
            }
        }
        for t in ["FATTURA ACCOMPAGNATORIA", "1.250 conf x 1.234,56 -10%+5%+3% 1.279.875,50", "Totale documento EUR 1.561.448,11", "Ricevuta bancaria 1.561.448,11"] {
            assert!(words.split_whitespace().collect::<Vec<_>>().join(" ").contains(t), "manca '{}' in {}", t, words);
        }
    }
}
