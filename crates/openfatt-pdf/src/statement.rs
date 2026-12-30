//! Stampa dell'estratto conto di un cliente o fornitore: movimenti con saldo progressivo,
//! scadenze aperte, riepilogo e QR del bonifico, con la stessa carta intestata dei documenti.

use crate::writer::{fit, text_width, wrap, Align, A4_W};
use crate::{letterhead, qr, Head, Layout, PayQr, PrintStyle, Template, M, QR_SIDE};

/// Movimento: gli importi vuoti non si stampano.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatementLine {
    pub date: String,
    pub text: String,
    pub charge: String,
    pub credit: String,
    pub balance: String,
    /// Saldo iniziale e totali.
    pub strong: bool,
}

/// Scadenza ancora aperta.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenLine {
    pub due: String,
    pub text: String,
    /// "32 gg", vuoto se non è scaduta.
    pub late: String,
    pub amount: String,
    /// Interessi di mora maturati (solo se richiesti).
    pub interest: String,
}

#[derive(Debug, Clone, Default)]
pub struct StatementDoc {
    pub title: String,
    /// "al 31/12/2026" o "dal 01/01/2026 al 31/12/2026".
    pub period: String,
    pub issuer: Vec<String>,
    pub recipient_title: String,
    pub recipient: Vec<String>,
    pub info: Vec<(String, String)>,
    /// Testo prima della tabella.
    pub intro: Vec<String>,
    pub lines: Vec<StatementLine>,
    pub open_title: String,
    pub open: Vec<OpenLine>,
    pub show_interest: bool,
    pub totals: Vec<(String, String, bool)>,
    pub pay_qr: Option<PayQr>,
    pub notes: Vec<String>,
    pub footer: String,
    pub style: PrintStyle,
}

struct Col {
    title: &'static str,
    x: f32,
    align: Align,
}

fn header(l: &mut Layout, cols: &[Col], main: bool) {
    l.band(M, A4_W - 2.0 * M, main);
    for c in cols {
        if main {
            l.band_text(c.x, c.title, c.align);
        } else {
            l.pdf.text(c.x, l.y, 7.5 * l.style.text_k(), true, c.title, c.align);
        }
    }
    l.y += 14.0;
}

pub fn render_statement(doc: &StatementDoc) -> Vec<u8> {
    let mut l = Layout::new(&format!("{} {}", doc.title, doc.recipient.first().map(String::as_str).unwrap_or_default()));
    l.begin(true, &doc.style, doc.title.clone(), format!("{} {} (segue)", doc.title, doc.period), &doc.footer);
    let k = doc.style.text_k();
    letterhead(
        &mut l,
        &Head { title: &doc.title, subtitle: doc.period.clone(), issuer: &doc.issuer, watermark: None, recipient_title: &doc.recipient_title, recipient: &doc.recipient, destination: &[], info: &doc.info },
    );
    l.notes(&doc.intro);
    if !doc.intro.is_empty() {
        l.y += 6.0;
    }
    let pad = if doc.style.template == Template::Essential { 0.0 } else { 3.0 };
    let (left, edge) = (M + pad, A4_W - M - pad);

    // movimenti
    let w = |title: &str, cell: fn(&StatementLine) -> &str| doc.lines.iter().map(|x| text_width(cell(x), 8.0 * k, x.strong)).fold(text_width(title, 7.5 * k, true).max(52.0 * k), f32::max) + 10.0;
    let credit = edge - w("Saldo", |x| &x.balance);
    let charge = credit - w("Avere", |x| &x.credit);
    let text_w = charge - w("Dare", |x| &x.charge) - (left + 56.0 * k);
    let cols = [
        Col { title: "Data", x: left, align: Align::Left },
        Col { title: "Movimento", x: left + 56.0 * k, align: Align::Left },
        Col { title: "Dare", x: charge, align: Align::Right },
        Col { title: "Avere", x: credit, align: Align::Right },
        Col { title: "Saldo", x: edge, align: Align::Right },
    ];
    if !doc.lines.is_empty() {
        header(&mut l, &cols, true);
    }
    for (i, r) in doc.lines.iter().enumerate() {
        let parts = wrap(&r.text, text_w, 8.0 * k, r.strong);
        let h = 10.0 * k * parts.len() as f32 + 3.0;
        if l.ensure(h.min(400.0)) {
            header(&mut l, &cols, true);
        }
        l.row_start(i, h);
        l.pdf.text(left, l.y, 8.0 * k, r.strong, &r.date, Align::Left);
        for (x, v) in [(charge, &r.charge), (credit, &r.credit), (edge, &r.balance)] {
            l.pdf.text(x, l.y, 8.0 * k, r.strong, v, Align::Right);
        }
        for p in &parts {
            l.pdf.text(left + 56.0 * k, l.y, 8.0 * k, r.strong, p, Align::Left);
            l.y += 10.0 * k;
        }
        l.y += 3.0;
        l.row_end();
    }
    l.y += 10.0;

    // scadenze aperte
    if !doc.open.is_empty() {
        let interest = if doc.show_interest { 62.0 * k } else { 0.0 };
        let cols = [
            Col { title: "Scadenza", x: left, align: Align::Left },
            Col { title: "Documento", x: left + 56.0 * k, align: Align::Left },
            Col { title: "Ritardo", x: edge - interest - 78.0 * k, align: Align::Right },
            Col { title: "Da saldare", x: edge - interest, align: Align::Right },
            Col { title: "Interessi", x: edge, align: Align::Right },
        ];
        let cols = &cols[..if doc.show_interest { 5 } else { 4 }];
        l.ensure(50.0);
        l.pdf.text(M, l.y, 9.0, true, &doc.open_title, Align::Left);
        l.y += 17.0;
        header(&mut l, cols, false);
        for (i, r) in doc.open.iter().enumerate() {
            if l.ensure(10.0 * k + 3.0) {
                header(&mut l, cols, false);
            }
            l.row_start(i, 10.0 * k + 3.0);
            l.pdf.text(left, l.y, 8.0 * k, false, &r.due, Align::Left);
            l.pdf.text(left + 56.0 * k, l.y, 8.0 * k, false, &fit(&r.text, edge - interest - 125.0 * k - left - 56.0 * k, 8.0 * k, false), Align::Left);
            l.pdf.text(edge - interest - 78.0 * k, l.y, 8.0 * k, !r.late.is_empty(), &r.late, Align::Right);
            l.pdf.text(edge - interest, l.y, 8.0 * k, false, &r.amount, Align::Right);
            if doc.show_interest {
                l.pdf.text(edge, l.y, 8.0 * k, false, &r.interest, Align::Right);
            }
            l.y += 10.0 * k + 3.0;
            l.row_end();
        }
        l.y += 10.0;
    }

    // totali a destra e QR del bonifico a sinistra
    let code = doc.pay_qr.as_ref().and_then(|q| Some((qr::encode(q.payload.as_bytes())?, &q.lines)));
    let t = l.style.totals_k();
    let h: f32 = doc.totals.iter().map(|r| t * if r.2 { 20.0 } else { 11.0 }).sum();
    l.ensure(if code.is_some() { h.max(QR_SIDE + 4.0) } else { h });
    let top = l.y;
    let mut bottom = l.amounts(&doc.totals, top);
    if let Some((code, lines)) = &code {
        code.draw(&mut l.pdf, M, top - 12.0, QR_SIDE);
        let mut y = top + 4.0;
        for (i, s) in lines.iter().enumerate() {
            let (size, bold, step) = if i == 0 { (8.5, true, 11.0) } else { (7.5, false, 9.5) };
            for part in wrap(s, 210.0, size, bold) {
                l.pdf.text(M + QR_SIDE + 6.0, y, size, bold, &part, Align::Left);
                y += step;
            }
        }
        bottom = bottom.max(top + QR_SIDE).max(y);
    }
    l.y = bottom + 8.0;
    l.notes(&doc.notes);
    l.end();
    l.pdf.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{assert_tidy, placed};

    fn sample(rows: usize, template: Template) -> StatementDoc {
        StatementDoc {
            title: "Estratto conto".into(),
            period: "dal 01/01/2026 al 31/12/2026".into(),
            issuer: vec!["Bottega Demo S.r.l.".into(), "Via delle Prove 1".into(), "38122 Trento (TN)".into()],
            recipient_title: "SPETT.LE".into(),
            recipient: vec!["Rossi Arredamenti S.p.A.".into(), "Viale Europa 10".into(), "00144 Roma (RM)".into()],
            info: vec![("Codice cliente".into(), "C0012".into())],
            intro: vec!["Gentile cliente, di seguito i movimenti registrati nel periodo e le scadenze ancora aperte.".into()],
            lines: std::iter::once(StatementLine { date: "01/01/2026".into(), text: "Saldo iniziale".into(), balance: "1.234.567,89".into(), strong: true, ..Default::default() })
                .chain((0..rows).map(|i| StatementLine { date: "15/03/2026".into(), text: format!("Incasso Bonifico CRO 00000000000{} (Fattura 12, Fattura 13, Fattura 14, Fattura accompagnatoria 15/B, Nota di credito 16)", i), charge: if i % 2 == 0 { "123.456,78".into() } else { String::new() }, credit: if i % 2 == 1 { "123.456,78".into() } else { String::new() }, balance: "-1.234.567,89".into(), strong: false }))
                .collect(),
            open_title: "Scadenze aperte".into(),
            open: (0..rows / 2).map(|i| OpenLine { due: "30/04/2026".into(), text: format!("Fattura accompagnatoria {}/MAGAZZINO", i), late: "245 gg".into(), amount: "123.456,78".into(), interest: "12.345,67".into() }).collect(),
            show_interest: true,
            totals: vec![("Scaduto".into(), "123.456,78".into(), false), ("Interessi di mora".into(), "1.234,56".into(), false), ("Totale da saldare".into(), "EUR 1.234.567,89".into(), true)],
            pay_qr: Some(PayQr { payload: "BCD\n002\n1\nSCT\n\nBottega Demo\nIT60X0542811101000000123456\nEUR100.00\n\n\nEstratto conto".into(), lines: vec!["Paga con il QR".into(), "Inquadra il codice con l'app della tua banca: beneficiario, IBAN, importo e causale sono già scritti.".into(), "IBAN IT60 X054 2811 1010 0000 0123 456".into()] }),
            notes: vec!["Se il pagamento è già stato disposto, questo estratto conto non va considerato.".into()],
            footer: "Dati dimostrativi".into(),
            style: PrintStyle { template, ..Default::default() },
        }
    }

    #[test]
    fn estratto_conto_ordinato_su_piu_pagine() {
        for template in [Template::Classic, Template::Modern, Template::Essential] {
            for rows in [0, 3, 90] {
                let pdf = render_statement(&sample(rows, template));
                assert_tidy(&pdf, &format!("{:?} con {} righe", template, rows));
                let all = placed(&pdf);
                assert!(all.iter().any(|t| t.text == "Paga con il QR"));
                assert_eq!(all.iter().map(|t| t.page).max().unwrap() > 0, rows == 90);
            }
        }
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/pdf-samples");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("estratto-conto.pdf"), render_statement(&sample(7, Template::Modern))).unwrap();
    }
}
