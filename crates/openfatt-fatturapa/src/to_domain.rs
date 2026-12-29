//! Conversione di una fattura elettronica nel modello del gestionale: quelle ricevute diventano
//! acquisti, quelle emesse con un altro programma documenti di vendita già emessi.

use openfatt_core::model::*;
use rust_decimal::Decimal;

use crate::model::*;

/// Soggetto fornitore ricavato dal cedente/prestatore.
pub fn supplier_from(c: &CedentePrestatore) -> Party {
    let a = &c.anagrafica;
    Party {
        role: PartyRole::Supplier,
        name: a.denominazione.clone().unwrap_or_default(),
        first_name: if a.denominazione.is_none() { a.nome.clone().unwrap_or_default() } else { String::new() },
        last_name: if a.denominazione.is_none() { a.cognome.clone().unwrap_or_default() } else { String::new() },
        vat_country: c.id_fiscale_iva.paese.clone(),
        vat_number: c.id_fiscale_iva.codice.clone(),
        tax_code: c.codice_fiscale.clone().unwrap_or_default(),
        address: c.sede.indirizzo.clone(),
        civic: c.sede.numero_civico.clone().unwrap_or_default(),
        zip: c.sede.cap.clone(),
        city: c.sede.comune.clone(),
        province: c.sede.provincia.clone().unwrap_or_default(),
        country: c.sede.nazione.clone(),
        email: c.contatti.as_ref().and_then(|x| x.email.clone()).unwrap_or_default(),
        phone: c.contatti.as_ref().and_then(|x| x.telefono.clone()).unwrap_or_default(),
        ..Default::default()
    }
}

/// Tipo di documento del gestionale per un TipoDocumento ricevuto.
pub fn purchase_kind(td: &str) -> DocKind {
    match td {
        "TD04" | "TD08" => DocKind::PurchaseCreditNote,
        _ => DocKind::PurchaseInvoice,
    }
}

/// Integrazioni e autofatture (TD16-TD23, TD26-TD29): le prepara chi compra, e lo SdI gliene
/// restituisce una copia fra le fatture ricevute. Non sono acquisti da registrare.
pub fn is_self_issued(td: &str) -> bool {
    matches!(td, "TD16" | "TD17" | "TD18" | "TD19" | "TD20" | "TD21" | "TD22" | "TD23" | "TD27" | "TD28" | "TD29")
}

/// IBAN indicati per il pagamento, senza spazi e senza ripetizioni.
pub fn payment_ibans(b: &Body) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in b.pagamenti.iter().flat_map(|p| p.dettagli.iter()).filter_map(|d| d.iban.as_deref()) {
        let i: String = i.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
        if !i.is_empty() && !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

fn sum<'a>(lines: impl Iterator<Item = &'a DocLine>) -> Decimal {
    use openfatt_core::calc::{apply_cascade, parse_discounts};
    lines.map(|l| openfatt_core::money::round2(l.qty * apply_cascade(l.unit_price, &parse_discounts(&l.discounts).unwrap_or_default()))).sum()
}

/// Righe su cui il fornitore ha calcolato il contributo della cassa: la fattura dice solo
/// l'imponibile, non quali righe comprende (di solito tutte meno le spese anticipate).
/// Restituisce false se nessuna scelta dà quell'imponibile.
fn mark_fund_lines(lines: &mut [DocLine], c: &DatiCassaPrevidenziale) -> bool {
    let cent = Decimal::new(5, 2);
    let wanted = match c.imponibile_cassa {
        Some(b) => b,
        None if c.al_cassa.is_zero() => return false,
        None => c.importo_contributo_cassa * Decimal::ONE_HUNDRED / c.al_cassa,
    };
    // senza imponibile dichiarato lo si ricava dal contributo, arrotondato al centesimo
    let tolerance = if c.imponibile_cassa.is_some() { cent } else { cent + Decimal::ONE / c.al_cassa.max(Decimal::ONE) };
    let advanced = |l: &DocLine| l.vat.natura.as_deref() == Some("N1");
    let same_vat = |l: &DocLine| l.vat.rate == c.aliquota_iva && l.vat.natura == c.natura;
    let choices: [&dyn Fn(&DocLine) -> bool; 4] = [&|_| true, &|l| !advanced(l), &same_vat, &|l| l.withholding];
    for pick in choices {
        if (sum(lines.iter().filter(|l| pick(l))) - wanted).abs() <= tolerance {
            let marks: Vec<bool> = lines.iter().map(pick).collect();
            for (l, m) in lines.iter_mut().zip(marks) {
                l.pension_fund = m;
            }
            return true;
        }
    }
    false
}

/// Parte dell'imponibile soggetta a ritenuta (100%, 50% per gli agenti...), ricavata
/// dall'importo trattenuto che il fornitore ha dichiarato.
fn withheld_share(base: Decimal, r: &DatiRitenuta) -> Decimal {
    let full = base * r.aliquota_ritenuta / Decimal::ONE_HUNDRED;
    if full.is_zero() || r.importo_ritenuta.is_zero() {
        return Decimal::ONE_HUNDRED;
    }
    let share = r.importo_ritenuta * Decimal::ONE_HUNDRED / full;
    let near = |p: &Decimal| (full * *p / Decimal::ONE_HUNDRED - r.importo_ritenuta).abs() <= Decimal::new(2, 2);
    if let Some(p) = [100, 50, 20, 40, 60, 67, 78].into_iter().map(Decimal::from).find(near) {
        return p;
    }
    if share > Decimal::ZERO && share < Decimal::ONE_HUNDRED {
        openfatt_core::money::round_dp(share, 6)
    } else {
        Decimal::ONE_HUNDRED
    }
}

/// Quantità, prezzo unitario e sconti di una riga, tali che il totale sia il PrezzoTotale.
/// Con `as_written` si tengono il prezzo e gli sconti in percentuale scritti nella fattura, se
/// rifacendo il conto si ritrova quel totale; altrimenti vale il prezzo già scontato.
fn line_amounts(l: &DettaglioLinee, as_written: bool) -> (Decimal, Decimal, String) {
    use openfatt_core::money::{round2, round_dp};
    let qty = l.quantita.unwrap_or(Decimal::ONE);
    if qty.is_zero() {
        return (Decimal::ONE, round_dp(l.prezzo_totale, 8), String::new());
    }
    if as_written {
        let percents: Vec<Decimal> = l.sconto_maggiorazione.iter().filter_map(|s| s.percentuale.filter(|p| s.tipo == "SC" && s.importo.is_none_or(|i| i.is_zero()) && !p.is_zero())).collect();
        if percents.len() == l.sconto_maggiorazione.len() && round2(openfatt_core::calc::apply_cascade(l.prezzo_unitario, &percents) * qty) == round2(l.prezzo_totale) {
            let text: Vec<String> = percents.iter().map(|p| p.normalize().to_string().replace('.', ",")).collect();
            return (qty, l.prezzo_unitario, text.join("+"));
        }
    }
    (qty, round_dp(l.prezzo_totale / qty, 8), String::new())
}

/// Documento di acquisto da un corpo fattura. Le righe riportano importi e aliquote
/// così come ricevuti; le scadenze derivano dai DettaglioPagamento.
pub fn purchase_document(f: &FatturaElettronica, body: usize) -> Option<Document> {
    let b = f.bodies.get(body)?;
    let d = &b.dati_generali.documento;
    let mut doc = document_from(b, purchase_kind(&d.tipo_documento));
    doc.external_number = d.numero.clone();
    doc.party = supplier_from(&f.header.cedente);
    doc.fe_type = d.tipo_documento.clone();
    Some(doc)
}

/// Giorno di scadenza di un pagamento: la data indicata o, se la fattura dà solo i termini, i
/// giorni contati dalla data di riferimento (senza, dalla data del documento).
fn due_day(p: &DettaglioPagamento, doc_date: chrono::NaiveDate) -> chrono::NaiveDate {
    let start = p.data_riferimento_termini.unwrap_or(doc_date);
    let from_terms = p.giorni_termini.and_then(|n| start.checked_add_days(chrono::Days::new(n.into())));
    p.data_scadenza.or(from_terms).unwrap_or(doc_date)
}

/// Quello che un acquisto e una vendita ricavano allo stesso modo dal corpo della fattura.
fn document_from(b: &Body, kind: DocKind) -> Document {
    let d = &b.dati_generali.documento;
    let mut doc = Document::new(kind);
    doc.date = d.data.unwrap_or_else(|| chrono::Local::now().date_naive());
    doc.causale = d.causale.join(" ");
    doc.stamp.mode = StampMode::No;
    for l in &b.linee {
        let (qty, unit_price, discounts) = line_amounts(l, !kind.is_purchase());
        doc.lines.push(DocLine {
            kind: LineKind::Item,
            code: l.codice_articolo.first().map(|c| c.valore.clone()).unwrap_or_default(),
            description: l.descrizione.clone(),
            qty,
            unit: l.unita_misura.clone().unwrap_or_default(),
            unit_price,
            discounts,
            vat: VatRef { vat_id: None, rate: l.aliquota_iva, natura: l.natura.clone(), legal_ref: String::new(), split: false },
            withholding: l.ritenuta,
            period_start: l.data_inizio_periodo,
            period_end: l.data_fine_periodo,
            ..Default::default()
        });
    }
    // ritenuta senza indicare le righe: vale per tutte, meno le spese anticipate
    if !d.dati_ritenuta.is_empty() && !doc.lines.iter().any(|l| l.withholding) {
        for l in doc.lines.iter_mut().filter(|l| l.vat.natura.as_deref() != Some("N1")) {
            l.withholding = true;
        }
    }
    for c in &d.dati_cassa_previdenziale {
        let vat = VatRef { vat_id: None, rate: c.aliquota_iva, natura: c.natura.clone(), legal_ref: String::new(), split: false };
        if doc.pension_fund.is_none() && mark_fund_lines(&mut doc.lines, c) {
            doc.pension_fund = Some(PensionFund { kind: c.tipo_cassa.clone(), rate: c.al_cassa, vat, subject_to_withholding: c.ritenuta });
        } else if !c.importo_contributo_cassa.is_zero() {
            // una seconda cassa, o un imponibile che non corrisponde alle righe: una riga con il
            // contributo dichiarato, così il totale resta quello della fattura
            let name = openfatt_core::codes::describe(openfatt_core::codes::TIPO_CASSA, &c.tipo_cassa);
            doc.lines.push(DocLine {
                kind: LineKind::Item,
                description: format!("Contributo {} {}%", if name.is_empty() { &c.tipo_cassa } else { name }, openfatt_core::money::fmt_it_trim(c.al_cassa, 0, 2)),
                qty: Decimal::ONE,
                unit_price: c.importo_contributo_cassa,
                vat,
                withholding: c.ritenuta,
                ..Default::default()
            });
        }
    }
    let fund = match &doc.pension_fund {
        Some(p) if p.subject_to_withholding => openfatt_core::money::round2(sum(doc.lines.iter().filter(|l| l.pension_fund)) * p.rate / Decimal::ONE_HUNDRED),
        _ => Decimal::ZERO,
    };
    let base = sum(doc.lines.iter().filter(|l| l.withholding)) + fund;
    for r in &d.dati_ritenuta {
        doc.withholdings.push(Withholding {
            kind: r.tipo_ritenuta.clone(),
            rate: r.aliquota_ritenuta,
            base_percent: withheld_share(base, r),
            payment_reason: r.causale_pagamento.clone(),
            max_base: None,
        });
    }
    doc.declared_vat = b.riepilogo.iter().map(|r| DeclaredVat { rate: r.aliquota_iva, natura: r.natura.clone(), taxable: r.imponibile_importo, tax: r.imposta }).collect();
    let currency = d.divisa.trim().to_ascii_uppercase();
    if !currency.is_empty() && currency != "EUR" {
        doc.currency = currency;
    }
    if b.riepilogo.iter().any(|r| r.esigibilita_iva.as_deref() == Some("S")) {
        doc.vat_liability = "S".into();
    }
    for p in &b.pagamenti {
        for dp in &p.dettagli {
            doc.due_dates.push(DueDate {
                id: 0,
                date: due_day(dp, doc.date),
                amount: dp.importo,
                mp_code: dp.modalita_pagamento.clone(),
                paid: Decimal::ZERO,
                writeoff: Decimal::ZERO,
                paid_date: None,
            });
        }
    }
    // nota di credito con gli importi in negativo: è lo stesso storno scritto due volte
    if doc.kind.is_credit() && b.riepilogo.iter().map(|r| r.imponibile_importo + r.imposta).sum::<Decimal>() < Decimal::ZERO {
        for l in doc.lines.iter_mut() {
            l.qty = -l.qty;
        }
        for v in doc.declared_vat.iter_mut() {
            v.taxable = -v.taxable;
            v.tax = -v.tax;
        }
        for p in doc.due_dates.iter_mut() {
            p.amount = p.amount.abs();
        }
    }
    for f in b.dati_generali.fatture_collegate.iter().filter(|_| doc.kind.is_credit()) {
        doc.related.push(RelatedDoc { kind: "FATTURA".into(), number: f.id_documento.clone(), date: f.data, ..Default::default() });
    }
    for o in &b.dati_generali.ordini_acquisto {
        doc.related.push(reference("ORDINE", o));
    }
    doc
}

fn reference(kind: &str, o: &DatiDocumentiCorrelati) -> RelatedDoc {
    RelatedDoc { kind: kind.into(), number: o.id_documento.clone(), date: o.data, cig: o.codice_cig.clone().unwrap_or_default(), cup: o.codice_cup.clone().unwrap_or_default(), commessa: o.codice_commessa_convenzione.clone().unwrap_or_default() }
}

/// Tipo di documento del gestionale per una fattura emessa da questa azienda. None per le
/// integrazioni e le autofatture, che non sono vendite.
pub fn sales_kind(td: &str) -> Option<DocKind> {
    Some(match td {
        "TD01" | "TD07" | "TD24" | "TD25" | "TD26" => DocKind::Invoice,
        "TD02" => DocKind::DownPaymentInvoice,
        "TD03" | "TD06" => DocKind::Fee,
        "TD04" | "TD08" => DocKind::CreditNote,
        "TD05" | "TD09" => DocKind::DebitNote,
        _ => return None,
    })
}

/// Cliente ricavato dal cessionario/committente e dai dati di trasmissione.
pub fn customer_from(h: &Header) -> Party {
    let (c, t) = (&h.cessionario, &h.dati_trasmissione);
    let a = &c.anagrafica;
    let code = t.codice_destinatario.trim().to_ascii_uppercase();
    let person = a.denominazione.as_deref().unwrap_or_default().trim().is_empty();
    Party {
        role: PartyRole::Customer,
        name: a.denominazione.clone().unwrap_or_default(),
        first_name: if person { a.nome.clone().unwrap_or_default() } else { String::new() },
        last_name: if person { a.cognome.clone().unwrap_or_default() } else { String::new() },
        vat_country: c.id_fiscale_iva.as_ref().map(|i| i.paese.clone()).filter(|p| !p.trim().is_empty()).unwrap_or_else(|| c.sede.nazione.clone()),
        vat_number: c.id_fiscale_iva.as_ref().map(|i| i.codice.clone()).unwrap_or_default(),
        tax_code: c.codice_fiscale.clone().unwrap_or_default(),
        address: c.sede.indirizzo.clone(),
        civic: c.sede.numero_civico.clone().unwrap_or_default(),
        zip: c.sede.cap.clone(),
        city: c.sede.comune.clone(),
        province: c.sede.provincia.clone().unwrap_or_default(),
        country: c.sede.nazione.clone(),
        // 0000000 e XXXXXXX non sono codici: dicono che il cliente non ne ha indicato uno
        sdi_code: if code.chars().all(|x| x == '0') || code.chars().all(|x| x == 'X') { String::new() } else { code },
        pec: t.pec_destinatario.clone().unwrap_or_default(),
        is_pa: t.formato_trasmissione.trim() == "FPA12",
        ..Default::default()
    }
}

/// Parole che nei numeri di fattura non distinguono niente ("FT 12/2026", "N. 12").
const PLAIN_PREFIXES: [&str; 10] = ["FPR", "FT", "FATT", "FATTURA", "FE", "FV", "N", "NR", "NUM", "INV"];

/// Numero progressivo e serie da un numero di fattura scritto come capita: "12/A", "FPR 12/26",
/// "2026-0012", "PA/7". L'anno e le sigle comuni si tolgono; quello che resta è la serie. None
/// se non c'è un progressivo riconoscibile.
pub fn split_number(text: &str, year: i32) -> (Option<i64>, String) {
    // gruppi di sole cifre o di sole lettere
    let mut parts: Vec<String> = Vec::new();
    let mut last: Option<bool> = None;
    for c in text.chars() {
        let kind = if c.is_ascii_digit() { Some(true) } else { c.is_alphabetic().then_some(false) };
        match (kind, last) {
            (Some(k), Some(l)) if k == l => parts.last_mut().unwrap().extend(c.to_uppercase()),
            (Some(_), _) => parts.push(c.to_uppercase().collect()),
            (None, _) => {}
        }
        last = kind;
    }
    let digits = |p: &String| p.starts_with(|c: char| c.is_ascii_digit());
    let (long, short) = (year.to_string(), format!("{:02}", year.rem_euclid(100)));
    if parts.iter().filter(|p| digits(p)).count() > 1 {
        // l'anno, di solito in fondo ("12/2026", "12/26") o davanti ("2026-12")
        let at = parts.iter().rposition(|p| *p == long).or_else(|| (parts.last() == Some(&short)).then(|| parts.len() - 1)).or_else(|| (parts.first() == Some(&short)).then_some(0));
        if let Some(i) = at {
            parts.remove(i);
        }
    } else if let Some(p) = parts.iter_mut().find(|p| digits(p) && p.len() > 5 && p.starts_with(&long)) {
        // anno e progressivo attaccati: 20260012
        *p = p[long.len()..].to_string();
    }
    let Some(at) = parts.iter().position(digits) else { return (None, String::new()) };
    let number = parts.remove(at).parse::<i64>().ok().filter(|n| (1..=99_999_999).contains(n));
    let series: Vec<String> = parts.into_iter().filter(|p| !PLAIN_PREFIXES.contains(&p.as_str())).collect();
    (number, series.join("-"))
}

/// Documento di vendita già emesso, da una fattura di questa azienda trasmessa con un altro
/// programma: numero, importi, IVA e scadenze come nella fattura. None per i tipi che non sono
/// vendite (integrazioni e autofatture).
pub fn sales_document(f: &FatturaElettronica, body: usize) -> Option<Document> {
    let b = f.bodies.get(body)?;
    let g = &b.dati_generali;
    let d = &g.documento;
    let kind = sales_kind(d.tipo_documento.trim())?;
    let mut doc = document_from(b, kind);
    let (number, series) = split_number(&d.numero, chrono::Datelike::year(&doc.date));
    doc.number = number;
    doc.series = series;
    doc.external_number = d.numero.trim().to_string();
    doc.status = DocStatus::Issued;
    doc.legacy_fe = true;
    doc.party = customer_from(&f.header);
    if kind.default_fe_type() != Some(d.tipo_documento.trim()) {
        doc.fe_type = d.tipo_documento.trim().to_string();
    }
    if let Some(e) = b.riepilogo.iter().find_map(|r| r.esigibilita_iva.as_deref().map(str::trim).filter(|e| matches!(*e, "S" | "D"))) {
        doc.vat_liability = e.into();
    }
    let split = doc.vat_liability == "S";
    for l in doc.lines.iter_mut() {
        // righe di solo testo ("Rif. DDT 12...")
        if l.unit_price.is_zero() && l.code.is_empty() && l.unit.is_empty() && l.qty == Decimal::ONE {
            l.kind = LineKind::Text;
        }
        l.vat.split = split && l.vat.natura.is_none();
        l.vat.legal_ref = b.riepilogo.iter().find(|r| r.aliquota_iva == l.vat.rate && r.natura == l.vat.natura).and_then(|r| r.riferimento_normativo.clone()).unwrap_or_default();
    }
    // il bollo addebitato al cliente è già fra le righe: qui resta solo che è dovuto
    if let Some(s) = d.dati_bollo.as_ref().filter(|s| s.bollo_virtuale) {
        doc.stamp = Stamp { mode: StampMode::Yes, charge_to_customer: false, ..Default::default() };
        if let Some(a) = s.importo_bollo.filter(|a| !a.is_zero()) {
            doc.stamp.amount = a;
        }
    }
    if !kind.is_credit() {
        doc.related.extend(g.fatture_collegate.iter().map(|o| reference("FATTURA", o)));
    }
    doc.related.extend(g.contratti.iter().map(|o| reference("CONTRATTO", o)));
    doc.related.extend(g.convenzioni.iter().map(|o| reference("CONVENZIONE", o)));
    doc.related.extend(g.ricezioni.iter().map(|o| reference("RICEZIONE", o)));
    if !g.ddt.is_empty() {
        let list: Vec<String> = g.ddt.iter().map(|x| format!("{} del {}", x.numero_ddt, x.data_ddt.format("%d/%m/%Y"))).collect();
        doc.internal_notes = format!("DDT: {}", list.join(", "));
    }
    Some(doc)
}

/// Totale dichiarato del corpo fattura (ImportoTotaleDocumento o somma del riepilogo).
pub fn declared_total(b: &Body) -> Decimal {
    b.dati_generali
        .documento
        .importo_totale_documento
        .unwrap_or_else(|| b.riepilogo.iter().map(|r| r.imponibile_importo + r.imposta).sum())
}
