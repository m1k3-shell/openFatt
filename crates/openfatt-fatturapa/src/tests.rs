use std::path::PathBuf;

use chrono::NaiveDate;
use openfatt_core::calc::{compute, due_dates};
use openfatt_core::dec;
use openfatt_core::model::*;

use super::*;

pub fn sample_company() -> Company {
    Company {
        name: "Officina Rossi S.r.l.".into(),
        vat_number: "12345678903".into(),
        tax_code: "12345678903".into(),
        regime_fiscale: "RF01".into(),
        address: "Via Garibaldi".into(),
        civic: "12".into(),
        zip: "38122".into(),
        city: "Trento".into(),
        province: "TN".into(),
        rea_office: "TN".into(),
        rea_number: "123456".into(),
        share_capital: Some(dec!(10000)),
        sole_shareholder: "SM".into(),
        email: "info@officinarossi.example".into(),
        bank_name: "Banca di prova".into(),
        iban: "IT60X0542811101000000123456".into(),
        ..Default::default()
    }
}

pub fn sample_customer() -> Party {
    Party {
        id: 1,
        code: "C001".into(),
        name: "Città & Servizi S.p.A.".into(),
        vat_number: "06363391001".into(),
        address: "Viale Europa".into(),
        civic: "5/B".into(),
        zip: "00144".into(),
        city: "Roma".into(),
        province: "RM".into(),
        sdi_code: "ABC1234".into(),
        ..Default::default()
    }
}

fn v22() -> VatRef {
    VatRef { vat_id: Some(1), rate: dec!(22), natura: None, legal_ref: String::new(), split: false }
}

fn samples_dir() -> PathBuf {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/xsd-samples");
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn finalize(doc: &mut Document) -> openfatt_core::calc::Totals {
    doc.status = DocStatus::Issued;
    if doc.number.is_none() {
        doc.number = Some(7);
    }
    let t = compute(doc).unwrap();
    if let Some(p) = doc.payment.clone() {
        doc.due_dates = due_dates(doc.date, t.net_to_pay, &p);
    }
    t
}

fn assert_clean(name: &str, g: &Generated) {
    let errors: Vec<String> = g.issues.iter().filter(|i| i.severity == Severity::Error).map(|i| i.to_string()).collect();
    assert!(errors.is_empty(), "{}: {:#?}\n{}", name, errors, g.xml);
    std::fs::write(samples_dir().join(format!("{}.xml", name)), &g.xml).unwrap();
}

#[test]
fn invoice_full_roundtrip() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
    doc.party = sample_customer();
    doc.payment = Some(PaymentMethod {
        name: "Bonifico 30/60".into(),
        mp_code: "MP05".into(),
        installments: vec![
            Installment { days: 30, end_of_month: true, extra_days: 0, percent: dec!(50) },
            Installment { days: 60, end_of_month: true, extra_days: 0, percent: dec!(50) },
        ],
        show_iban: true,
        ..Default::default()
    });
    doc.causale = "Fornitura di marzo € 100 – materiale vario".into();
    doc.related.push(RelatedDoc { kind: "ORDINE".into(), number: "PO-77".into(), date: NaiveDate::from_ymd_opt(2026, 3, 1), ..Default::default() });
    doc.lines.push(DocLine { code: "ART-1".into(), description: "Bulloni zincati".into(), qty: dec!(100), unit: "pz".into(), unit_price: dec!(0.1234), discounts: "10+5".into(), vat: v22(), ..Default::default() });
    doc.lines.push(DocLine { kind: LineKind::Text, description: "Consegna al magazzino nord".into(), ..Default::default() });
    doc.lines.push(DocLine { description: "Trasporto".into(), qty: dec!(1), unit_price: dec!(25), vat: v22(), ..Default::default() });
    doc.lines.push(DocLine {
        description: "Reso imballi".into(),
        qty: dec!(-2),
        unit_price: dec!(1.5),
        vat: v22(),
        ..Default::default()
    });
    doc.lines.push(DocLine {
        description: "Servizio esente".into(),
        qty: dec!(1),
        unit_price: dec!(40),
        vat: VatRef { vat_id: None, rate: dec!(0), natura: Some("N4".into()), legal_ref: "Art. 10 DPR 633/72".into(), split: false },
        ..Default::default()
    });
    let t = finalize(&mut doc);
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "00001".into(), ..Default::default() }).unwrap();
    assert_clean("fattura_completa", &g);

    let back = parse(&g.xml).unwrap();
    assert_eq!(back, g.fattura, "la rilettura deve restituire lo stesso modello");
    let b = &back.bodies[0];
    assert_eq!(b.linee.len(), 5);
    assert_eq!(b.linee[3].quantita, Some(dec!(2)));
    assert_eq!(b.linee[3].prezzo_unitario, dec!(-1.5));
    assert_eq!(b.dati_generali.documento.causale[0], "Fornitura di marzo EUR 100 - materiale vario");
    assert_eq!(b.pagamenti[0].condizioni, "TP01");
    assert_eq!(b.pagamenti[0].dettagli.len(), 2);
    assert!(g.xml.contains("<Denominazione>Città &amp; Servizi S.p.A.</Denominazione>"));
}

#[test]
fn forfettario_bollo_inps() {
    let mut company = sample_company();
    company.name.clear();
    company.first_name = "Mario".into();
    company.last_name = "Rossi".into();
    company.tax_code = "RSSMRA85T10A562S".into();
    company.regime_fiscale = "RF19".into();
    company.rea_office.clear();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 2, 1).unwrap();
    let mut cust = sample_customer();
    cust.name.clear();
    cust.first_name = "Lucia".into();
    cust.last_name = "Bianchi".into();
    cust.vat_number.clear();
    cust.tax_code = "RSSMRA85T10A562S".into();
    cust.sdi_code.clear();
    cust.pec = "lucia@pec.example.it".into();
    doc.party = cust;
    let n22 = VatRef { vat_id: None, rate: dec!(0), natura: Some("N2.2".into()), legal_ref: "Operazione in franchigia art. 1 c. 54-89 L. 190/2014".into(), split: false };
    doc.lines.push(DocLine { description: "Consulenza".into(), qty: dec!(1), unit_price: dec!(800), vat: n22.clone(), pension_fund: true, ..Default::default() });
    doc.pension_fund = Some(PensionFund { kind: "TC22".into(), rate: dec!(4), vat: n22, subject_to_withholding: false });
    let t = finalize(&mut doc);
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "00002".into(), ..Default::default() }).unwrap();
    assert_clean("forfettario", &g);
    let d = &g.fattura.bodies[0].dati_generali.documento;
    assert_eq!(d.dati_bollo.as_ref().unwrap().importo_bollo, Some(dec!(2.00)));
    assert_eq!(d.importo_totale_documento, Some(dec!(834.00)));
    assert_eq!(g.fattura.header.dati_trasmissione.codice_destinatario, "0000000");
    assert_eq!(g.fattura.header.dati_trasmissione.pec_destinatario.as_deref(), Some("lucia@pec.example.it"));
    // il trasmittente persona fisica usa il codice fiscale
    assert_eq!(g.fattura.header.dati_trasmissione.id_trasmittente.codice, "RSSMRA85T10A562S");
}

#[test]
fn professional_withholding_pa_split() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::Fee);
    doc.date = NaiveDate::from_ymd_opt(2026, 4, 2).unwrap();
    let mut pa = sample_customer();
    pa.is_pa = true;
    pa.sdi_code = "UFY9MH".into();
    doc.party = pa;
    doc.vat_liability = "S".into();
    doc.related.push(RelatedDoc { kind: "ORDINE".into(), number: "123".into(), cig: "Z123456789".into(), ..Default::default() });
    doc.lines.push(DocLine { description: "Progettazione".into(), qty: dec!(1), unit_price: dec!(1000), vat: v22(), withholding: true, pension_fund: true, ..Default::default() });
    doc.pension_fund = Some(PensionFund { kind: "TC04".into(), rate: dec!(4), vat: v22(), subject_to_withholding: false });
    doc.withholdings.push(Withholding::default());
    doc.payment = Some(PaymentMethod { mp_code: "MP05".into(), installments: vec![Installment { days: 30, ..Default::default() }], show_iban: true, ..Default::default() });
    let t = finalize(&mut doc);
    assert_eq!(t.net_to_pay, dec!(840.00)); // 1040 - 200 ritenuta (IVA 228,80 versata dalla PA)
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "00003".into(), ..Default::default() }).unwrap();
    assert_clean("parcella_pa_split", &g);
    assert_eq!(g.fattura.versione, "FPA12");
    assert_eq!(g.fattura.bodies[0].riepilogo[0].esigibilita_iva.as_deref(), Some("S"));
    // non è uno scarto, ma per i professionisti con ritenuta la scissione non vale
    let warned = |g: &Generated| g.issues.iter().any(|i| i.code == "GA-SPLIT" && i.severity == Severity::Warning);
    assert!(warned(&g) && doc.split_excluded());
    doc.withholdings[0].payment_reason = "R".into();
    let t = finalize(&mut doc);
    assert!(!warned(&generate(&company, &doc, &t, &BuildOptions { progressivo: "00003".into(), ..Default::default() }).unwrap()) && !doc.split_excluded());
}

/// Un codice della lunghezza sbagliata non si può usare: prima la fattura partiva senza, in
/// silenzio, e a un ente pubblico lo SdI la rifiuta.
#[test]
fn codice_destinatario_scritto_male() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
    doc.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat: v22(), ..Default::default() });
    doc.party = sample_customer();
    let t = finalize(&mut doc);
    let warning = |doc: &Document| {
        let g = generate(&company, doc, &t, &BuildOptions { progressivo: "1".into(), ..Default::default() }).unwrap();
        let sent = g.fattura.header.dati_trasmissione.clone();
        let mut found: Vec<Issue> = g.issues.into_iter().filter(|i| i.code == "GA-DEST").collect();
        assert!(found.len() < 2 && found.iter().all(|i| i.severity == Severity::Warning));
        (sent.codice_destinatario, found.pop().map(|i| i.message).unwrap_or_default())
    };
    let with = |code: &str| Document { party: Party { sdi_code: code.into(), ..sample_customer() }, ..doc.clone() };
    // un ufficio pubblico senza la casella: per lo SdI è uno scarto
    let (code, text) = warning(&with("ufabcd"));
    assert_eq!(code, "0000000");
    assert!(text.contains("(UFABCD) è di 6 caratteri, come quelli degli uffici pubblici") && text.contains("00399") && text.contains("riportare il documento in bozza"), "{}", text);
    // codici troppo corti o di sole cifre: si dice dove va la fattura
    for code in ["ABC12", "123456"] {
        let (used, text) = warning(&with(code));
        assert!(used == "0000000" && text.contains(code) && text.contains("parte con il codice 0000000"), "{}", text);
    }
    let mut pec = with("ABC12");
    pec.party.pec = "cliente@pec.example.it".into();
    assert!(warning(&pec).1.contains("va alla sua PEC"));
    // niente da dire: codice giusto, assente, di soli zeri, o di un cliente estero
    for code in ["ABC1234", "", "0000000", "000000", "0"] {
        assert_eq!(warning(&with(code)).1, "", "{}", code);
    }
    let mut foreign = with("UFABCD");
    (foreign.party.country, foreign.party.vat_country) = ("DE".into(), "DE".into());
    assert_eq!(warning(&foreign), ("XXXXXXX".to_string(), String::new()));
    // con la casella il codice si usa; un'autofattura va a chi la emette, qualunque sia il fornitore
    let mut pa = with("UFABCD");
    pa.party.is_pa = true;
    assert_eq!(warning(&pa), ("UFABCD".to_string(), String::new()));
    let own = Document { kind: DocKind::SelfInvoice, fe_type: "TD16".into(), ..with("UFABCD") };
    assert_eq!(warning(&own), ("0000000".to_string(), String::new()));
}

#[test]
fn san_marino_e_ruoli_per_tipo_documento() {
    let company = sample_company();
    let opt = BuildOptions { progressivo: "1".into(), ..Default::default() };
    // vendita a un operatore di San Marino: codice destinatario dell'ufficio tributario
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
    doc.stamp.mode = StampMode::No;
    doc.party = Party { name: "Titano S.r.l.".into(), country: "SM".into(), vat_country: "SM".into(), vat_number: "SM03473".into(), address: "Via del Titano 1".into(), zip: "47890".into(), city: "San Marino".into(), ..Default::default() };
    doc.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat: VatRef { rate: dec!(0), natura: Some("N3.3".into()), legal_ref: "Art. 71 DPR 633/72".into(), ..Default::default() }, ..Default::default() });
    let t = finalize(&mut doc);
    let g = generate(&company, &doc, &t, &opt).unwrap();
    assert_clean("vendita_san_marino", &g);
    assert_eq!(g.fattura.header.dati_trasmissione.codice_destinatario, "2R4GTO8");
    // un privato di San Marino, e ogni altro paese, restano con le sette X
    doc.party.vat_number.clear();
    let g = generate(&company, &doc, &t, &opt).unwrap();
    assert_eq!(g.fattura.header.dati_trasmissione.codice_destinatario, "XXXXXXX");

    // controlli dello SdI sui ruoli: codici ed errori solo dove lo scarto c'è davvero
    let base = {
        let mut d = Document::new(DocKind::Invoice);
        d.date = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
        d.party = sample_customer();
        d.lines.push(DocLine { description: "x".into(), qty: dec!(1), unit_price: dec!(10), vat: v22(), ..Default::default() });
        let t = finalize(&mut d);
        build(&company, &d, &t, &opt).unwrap()
    };
    let check = |td: &str, ced: &str, same: bool| {
        let mut f = base.clone();
        f.bodies[0].dati_generali.documento.tipo_documento = td.into();
        f.header.cedente.id_fiscale_iva.paese = ced.into();
        if same {
            f.header.cessionario.id_fiscale_iva = Some(f.header.cedente.id_fiscale_iva.clone());
        }
        let v = validate(&f);
        let of = |s: Severity| v.iter().filter(|i| i.severity == s && (i.code.starts_with("0047") || i.code == "GA-TD")).map(|i| i.code.clone()).collect::<Vec<_>>();
        (of(Severity::Error), of(Severity::Warning))
    };
    let no: Vec<String> = Vec::new();
    let one = |c: &str| vec![c.to_string()];
    assert_eq!(check("TD01", "IT", false), (no.clone(), no.clone()));
    assert_eq!(check("TD01", "IT", true), (no.clone(), one("GA-TD")));
    assert_eq!(check("TD16", "IT", true), (one("00471"), no.clone()));
    assert_eq!(check("TD21", "IT", false), (one("00472"), no.clone()));
    assert_eq!(check("TD17", "IT", false), (one("00473"), no.clone()));
    assert_eq!(check("TD28", "IT", false), (one("00473"), no.clone()));
    assert_eq!(check("TD29", "DE", false), (one("00473"), no.clone()));
    assert_eq!(check("TD28", "SM", false), (no.clone(), no.clone()));
    assert_eq!(check("TD28", "DE", false), (no.clone(), one("GA-TD")));
    for country in ["DE", "EL", "GR", "XI"] {
        assert_eq!(check("TD18", country, false), (no.clone(), no.clone()), "{}", country);
    }
    assert_eq!(check("TD18", "US", false), (no.clone(), one("GA-TD")));
}

#[test]
fn sconto_a_tre_decimali_su_un_reso() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
    doc.party = sample_customer();
    for qty in [dec!(10), dec!(-2)] {
        doc.lines.push(DocLine { description: "Articolo".into(), qty, unit_price: dec!(10), discounts: "12.345".into(), vat: v22(), ..Default::default() });
    }
    let t = finalize(&mut doc);
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "1".into(), ..Default::default() }).unwrap();
    assert_clean("sconto_su_reso", &g);
    let l = &g.fattura.bodies[0].linee;
    assert_eq!((l[0].sconto_maggiorazione[0].tipo.as_str(), l[0].prezzo_totale), ("SC", dec!(87.66)));
    // reso: prezzo -10, sconto che lo porta a -8,7655
    assert_eq!((l[1].sconto_maggiorazione[0].tipo.as_str(), l[1].prezzo_unitario, l[1].prezzo_totale), ("MG", dec!(-10), dec!(-17.53)));
}

#[test]
fn credit_note_and_differed_invoice() {
    let company = sample_company();
    let mut nc = Document::new(DocKind::CreditNote);
    nc.date = NaiveDate::from_ymd_opt(2026, 5, 5).unwrap();
    nc.party = sample_customer();
    nc.related.push(RelatedDoc { kind: "FATTURA".into(), number: "7".into(), date: NaiveDate::from_ymd_opt(2026, 3, 10), ..Default::default() });
    nc.lines.push(DocLine { description: "Storno parziale".into(), qty: dec!(1), unit_price: dec!(10), vat: v22(), ..Default::default() });
    let t = finalize(&mut nc);
    let g = generate(&company, &nc, &t, &BuildOptions { progressivo: "00004".into(), ..Default::default() }).unwrap();
    assert_clean("nota_credito", &g);
    assert_eq!(g.fattura.bodies[0].dati_generali.documento.tipo_documento, "TD04");

    let mut fd = Document::new(DocKind::Invoice);
    fd.fe_type = "TD24".into();
    fd.date = NaiveDate::from_ymd_opt(2026, 5, 31).unwrap();
    fd.party = sample_customer();
    fd.lines.push(DocLine { description: "Merce DDT 1".into(), qty: dec!(2), unit_price: dec!(10), vat: v22(), ..Default::default() });
    fd.lines.push(DocLine { description: "Merce DDT 2".into(), qty: dec!(3), unit_price: dec!(10), vat: v22(), ..Default::default() });
    let t = finalize(&mut fd);
    let opts = BuildOptions {
        progressivo: "00005".into(),
        ddt_refs: vec![
            DdtRef { number: "1".into(), date: NaiveDate::from_ymd_opt(2026, 5, 3), line_indexes: vec![0] },
            DdtRef { number: "2".into(), date: NaiveDate::from_ymd_opt(2026, 5, 20), line_indexes: vec![1] },
        ],
        ..Default::default()
    };
    let g = generate(&company, &fd, &t, &opts).unwrap();
    assert_clean("fattura_differita", &g);
    assert_eq!(g.fattura.bodies[0].dati_generali.ddt.len(), 2);
    assert_eq!(g.fattura.bodies[0].dati_generali.ddt[1].riferimento_numero_linea, vec![2]);
}

#[test]
fn reverse_charge_integration_td17() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::SelfInvoice);
    doc.fe_type = "TD17".into();
    doc.date = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
    doc.party = Party {
        name: "Cloud Services GmbH".into(),
        vat_country: "DE".into(),
        vat_number: "DE123456789".into(),
        address: "Hauptstrasse 1".into(),
        zip: "10115".into(),
        city: "Berlin".into(),
        country: "DE".into(),
        role: PartyRole::Supplier,
        ..Default::default()
    };
    doc.related.push(RelatedDoc { kind: "FATTURA".into(), number: "INV-2026-55".into(), date: NaiveDate::from_ymd_opt(2026, 6, 1), ..Default::default() });
    doc.lines.push(DocLine { description: "Abbonamento software giugno".into(), qty: dec!(1), unit_price: dec!(100), vat: v22(), ..Default::default() });
    doc.stamp.mode = StampMode::No;
    let t = finalize(&mut doc);
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "00006".into(), ..Default::default() }).unwrap();
    assert_clean("integrazione_td17", &g);
    assert_eq!(g.fattura.header.cedente.id_fiscale_iva.paese, "DE");
    assert_eq!(g.fattura.header.cedente.id_fiscale_iva.codice, "123456789");
    assert_eq!(g.fattura.header.soggetto_emittente.as_deref(), Some("CC"));
}

#[test]
fn validator_detects_errors() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::Invoice);
    doc.party = sample_customer();
    doc.lines.push(DocLine { description: "x".into(), qty: dec!(1), unit_price: dec!(10), vat: v22(), ..Default::default() });
    let t = finalize(&mut doc);
    let mut f = build(&company, &doc, &t, &BuildOptions { progressivo: "1".into(), ..Default::default() }).unwrap();
    f.bodies[0].linee[0].prezzo_totale = dec!(11);
    f.bodies[0].riepilogo[0].imposta = dec!(3);
    f.header.cessionario.id_fiscale_iva = None;
    f.header.cessionario.codice_fiscale = None;
    let codes: Vec<String> = validate(&f).into_iter().filter(|i| i.severity == Severity::Error).map(|i| i.code).collect();
    assert!(codes.contains(&"00423".to_string()), "{:?}", codes);
    assert!(codes.contains(&"00421".to_string()), "{:?}", codes);
    assert!(codes.contains(&"00417".to_string()), "{:?}", codes);
}

fn spec(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../specs").join(path)
}

#[test]
fn official_examples_parse_and_validate() {
    for n in ["FPR01", "FPR02", "FPR03", "FPA01", "FPA02", "FPA03"] {
        let p = spec(&format!("esempi/IT01234567890_{}.xml", n));
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let f = parse_bytes(&bytes).unwrap_or_else(|e| panic!("{}: {}", n, e));
        assert!(!f.bodies.is_empty());
        let issues = validate(&f);
        // gli esempi ufficiali usano partite IVA fittizie: si ignorano i controlli di forma su di esse
        let serious: Vec<String> = issues
            .iter()
            .filter(|i| i.severity == Severity::Error && !["00300", "00301", "00305", "00306", "00302", "GA-PRG"].contains(&i.code.as_str()))
            .map(|i| i.to_string())
            .collect();
        if n == "FPR02" || n == "FPR03" {
            // Gli esempi ufficiali FPR02/FPR03 (2014) ha riepilogo 27,00 a fronte di righe per 25,00:
            // con i controlli in vigore lo SdI lo scarterebbe. Il validatore deve accorgersene.
            assert!(serious.iter().any(|s| s.contains("00422")), "{:#?}", serious);
        } else {
            assert!(serious.is_empty(), "{}: {:#?}", n, serious);
        }
        // rigenerare l'XML dal modello letto deve produrre un file rileggibile identico
        let again = parse(&to_xml(&f)).unwrap();
        assert_eq!(again, f, "{}", n);
    }
}

#[test]
fn official_notifications() {
    for t in ["RC", "NS", "MC", "NE", "DT", "AT", "MT", "EC", "SE"] {
        let p = spec(&format!("notifiche/IT01234567890_11111_{}_001.xml", t));
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let n = notify::parse_notification_bytes(&bytes).unwrap_or_else(|e| panic!("{}: {}", t, e));
        assert_eq!(n.kind.code(), t);
        assert_eq!(n.sdi_id, "111");
        if t == "NS" {
            assert_eq!(n.errors[0].code, "00100");
        }
    }
}

#[test]
fn p7m_wrapped_invoice() {
    let p = spec("esempi/IT01234567890_FPR01.xml");
    let Ok(bytes) = std::fs::read(&p) else { return };
    let signed = crate::p7m::tests::fake_p7m(&bytes, true);
    let (f, xml) = read_any(&signed).unwrap();
    assert_eq!(xml, bytes);
    assert_eq!(f.versione, "FPR12");
}

#[test]
fn lot_and_serial_in_description() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
    doc.party = sample_customer();
    doc.lines.push(DocLine {
        description: "Colla vinilica".into(),
        qty: dec!(2),
        unit_price: dec!(6.5),
        vat: v22(),
        lot: "CV2611A".into(),
        lot_expiry: NaiveDate::from_ymd_opt(2026, 11, 26),
        variant: "1 kg".into(),
        ..Default::default()
    });
    doc.lines.push(DocLine { description: "Trapano".into(), qty: dec!(1), unit_price: dec!(129), vat: v22(), serials: vec!["TR18-0002".into()], ..Default::default() });
    let t = finalize(&mut doc);
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "00007".into(), ..Default::default() }).unwrap();
    assert_clean("lotti_seriali", &g);
    assert_eq!(g.fattura.bodies[0].linee[0].descrizione, "Colla vinilica (Var. 1 kg - Lotto CV2611A scad. 26/11/2026)");
    assert_eq!(g.fattura.bodies[0].linee[1].descrizione, "Trapano (S/N TR18-0002)");
}

#[test]
fn intent_subtotal_currency_and_nso() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 4, 2).unwrap();
    doc.party = sample_customer();
    doc.party.intents.push(IntentDeclaration { protocol: "21012345678901234-000001".into(), date: NaiveDate::from_ymd_opt(2026, 1, 15), year: 2026, limit: dec!(50000), ..Default::default() });
    doc.intent_protocol = "21012345678901234-000001".into();
    doc.currency = "USD".into();
    doc.exchange_rate = dec!(1.0850);
    // ordine NSO: tripletta ID, data, #ufficio ordinante#
    doc.related.push(RelatedDoc { kind: "ORDINE".into(), number: "110".into(), date: NaiveDate::from_ymd_opt(2026, 3, 30), commessa: "#B9BGAQ#".into(), ..Default::default() });
    let n35 = VatRef { vat_id: None, rate: dec!(0), natura: Some("N3.5".into()), legal_ref: "Non imponibile art. 8 c.1 lett. c DPR 633/72".into(), split: false };
    doc.lines.push(DocLine { description: "Macchina utensile".into(), qty: dec!(1), unit_price: dec!(1000), vat: n35.clone(), eco_fee: dec!(2.5), eco_label: "Contributo RAEE".into(), ..Default::default() });
    doc.lines.push(DocLine { kind: LineKind::Subtotal, ..Default::default() });
    doc.lines.push(DocLine { description: "Imballo 2%".into(), calc_percent: Some(dec!(2)), vat: n35, ..Default::default() });
    doc.stamp.mode = StampMode::No;
    let t = finalize(&mut doc);
    assert_eq!(t.taxable, dec!(1022.55));
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "00009".into(), ..Default::default() }).unwrap();
    assert_clean("fattura_intento_valuta_nso", &g);
    let back = parse(&g.xml).unwrap();
    assert_eq!(back.bodies[0].dati_generali.documento.divisa, "USD");
    let l = &back.bodies[0].linee;
    assert_eq!(l.len(), 4, "riga, contributo RAEE, subtotale, imballo");
    assert!(l[0].altri_dati_gestionali.iter().any(|a| a.tipo_dato == "INTENTO" && a.riferimento_data == NaiveDate::from_ymd_opt(2026, 1, 15)));
    assert!(l[0].altri_dati_gestionali.iter().any(|a| a.tipo_dato == "IMPONEUR" && a.riferimento_numero == Some(dec!(942.44))));
    assert_eq!(l[1].descrizione, "Contributo RAEE");
    assert!(l[2].descrizione.starts_with("Subtotale USD 1.002,50"), "{}", l[2].descrizione);
    assert!(g.xml.contains("<CodiceCommessaConvenzione>#B9BGAQ#</CodiceCommessaConvenzione>"));
}

/// File ricevuti da sconosciuti (fatture, buste firmate, notifiche) alterati a caso: la
/// lettura deve dare un errore o un risultato, mai bloccare o chiudere il programma.
#[test]
fn file_ricevuti_alterati_non_bloccano_il_programma() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
    doc.party = sample_customer();
    doc.lines.push(DocLine { code: "A".into(), description: "Bulloni".into(), qty: dec!(3), unit_price: dec!(1.5), vat: v22(), ..Default::default() });
    doc.lines.push(DocLine { description: "Servizio esente".into(), qty: dec!(1), unit_price: dec!(40), vat: VatRef { vat_id: None, rate: dec!(0), natura: Some("N4".into()), legal_ref: "Art. 10".into(), split: false }, ..Default::default() });
    let t = finalize(&mut doc);
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "00009".into(), ..Default::default() }).unwrap();
    let xml = g.xml.into_bytes();
    let signed = crate::p7m::tests::fake_p7m(&xml, true);

    // generatore pseudo-casuale riproducibile
    let mut seed: u64 = 0x005e_ed0f_fa77;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mutate = |src: &[u8], next: &mut dyn FnMut() -> u64| -> Vec<u8> {
        let mut v = src.to_vec();
        match next() % 5 {
            0 => {
                // byte cambiati a caso
                for _ in 0..(1 + next() % 8) {
                    let i = (next() as usize) % v.len();
                    v[i] = next() as u8;
                }
            }
            1 => v.truncate((next() as usize) % v.len()),
            2 => {
                // un pezzo ripetuto
                let a = (next() as usize) % v.len();
                let b = (a + (next() as usize) % 200).min(v.len());
                let piece = v[a..b].to_vec();
                let at = (next() as usize) % v.len();
                v.splice(at..at, piece);
            }
            3 => {
                // un pezzo tolto
                let a = (next() as usize) % v.len();
                let b = (a + (next() as usize) % 200).min(v.len());
                v.drain(a..b);
            }
            _ => {
                // lunghezze e marcatori estremi
                let i = (next() as usize) % v.len();
                v[i] = [0x00, 0x80, 0xFF, b'<', b'&', 0x84][(next() % 6) as usize];
            }
        }
        if v.is_empty() {
            v.push(0x30);
        }
        v
    };
    let mut parsed = 0;
    for round in 0..4000 {
        let src: &[u8] = if round % 2 == 0 { &xml } else { &signed };
        let data = mutate(src, &mut next);
        let res = std::panic::catch_unwind(|| {
            let _ = crate::p7m::extract(&data);
            let _ = crate::notify::parse_notification_bytes(&data);
            if let Ok((f, _)) = read_any(&data) {
                for i in 0..f.bodies.len() {
                    let _ = crate::to_domain::purchase_document(&f, i);
                    let _ = crate::to_domain::declared_total(&f.bodies[i]);
                }
                let _ = crate::to_domain::supplier_from(&f.header.cedente);
                return true;
            }
            false
        });
        match res {
            Ok(ok) => parsed += ok as usize,
            Err(_) => panic!("lettura interrotta al giro {} ({} byte)", round, data.len()),
        }
    }
    // una parte delle varianti resta leggibile: la prova attraversa anche la conversione
    assert!(parsed > 50, "solo {} varianti lette", parsed);
}

#[test]
fn fattura_accompagnatoria_con_vettore() {
    let company = sample_company();
    let mut doc = Document::new(DocKind::AccompanyingInvoice);
    doc.date = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    doc.party = sample_customer();
    doc.transport = Some(Transport {
        reason: "Vendita".into(),
        by: "Vettore".into(),
        carrier: "Trasporti Veloci S.r.l.".into(),
        carrier_vat: "IT01234567890".into(),
        carrier_tax_code: "01234567890".into(),
        packages: Some(3),
        gross_weight: Some(dec!(12.5)),
        tracking: "LV123".into(),
        ..Default::default()
    });
    doc.lines.push(DocLine { description: "Pannelli".into(), qty: dec!(3), unit_price: dec!(40), vat: v22(), ..Default::default() });
    let t = finalize(&mut doc);
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "VET01".into(), ..Default::default() }).unwrap();
    assert_clean("accompagnatoria_vettore", &g);
    assert!(g.xml.contains("<DatiAnagraficiVettore>"), "{}", g.xml);
    let tr = g.fattura.bodies[0].dati_generali.trasporto.as_ref().unwrap();
    let v = tr.vettore.as_ref().expect("vettore");
    assert_eq!(v.id_fiscale_iva.as_ref().unwrap().codice, "01234567890");
    assert_eq!(v.anagrafica.denominazione.as_deref(), Some("Trasporti Veloci S.r.l."));
    // riletto dal file
    let back = crate::parse::parse(&g.xml).unwrap();
    assert_eq!(back.bodies[0].dati_generali.trasporto.as_ref().unwrap().vettore.as_ref().unwrap().anagrafica.denominazione.as_deref(), Some("Trasporti Veloci S.r.l."));

    // oltre 9999,99 lo schema non arriva: tonnellate, per entrambi i pesi; lo zero si omette
    let weights = |gross: Option<rust_decimal::Decimal>, net: Option<rust_decimal::Decimal>, name: &str| {
        let mut doc = doc.clone();
        let tr = doc.transport.as_mut().unwrap();
        (tr.gross_weight, tr.net_weight) = (gross, net);
        let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "VET03".into(), ..Default::default() }).unwrap();
        assert_clean(name, &g);
        let tr = g.fattura.bodies[0].dati_generali.trasporto.clone().unwrap();
        (tr.unita_misura_peso, tr.peso_lordo, tr.peso_netto)
    };
    assert_eq!(weights(Some(dec!(12340)), Some(dec!(9800)), "accompagnatoria_tonnellate"), (Some("t".into()), Some(dec!(12.34)), Some(dec!(9.80))));
    assert_eq!(weights(Some(dec!(9999.99)), Some(dec!(0)), "accompagnatoria_peso_massimo"), (Some("KG".into()), Some(dec!(9999.99)), None));
    assert_eq!(weights(Some(dec!(0)), None, "accompagnatoria_senza_peso"), (None, None, None));

    // senza partita IVA del vettore il blocco non si scrive (lo schema la vuole)
    doc.transport.as_mut().unwrap().carrier_vat.clear();
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "VET02".into(), ..Default::default() }).unwrap();
    assert_clean("accompagnatoria_vettore_senza_piva", &g);
    assert!(!g.xml.contains("DatiAnagraficiVettore"));
}

#[test]
fn pa_forma_di_cig_e_cup() {
    let company = sample_company();
    let mk = |cig: &str, cup: &str| {
        let mut doc = Document::new(DocKind::Invoice);
        doc.date = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
        let mut pa = sample_customer();
        pa.is_pa = true;
        pa.sdi_code = "UFY9MH".into();
        doc.party = pa;
        doc.vat_liability = "S".into();
        if !cig.is_empty() || !cup.is_empty() {
            doc.related.push(RelatedDoc { kind: "CONTRATTO".into(), number: "C-9".into(), cig: cig.into(), cup: cup.into(), ..Default::default() });
        }
        doc.lines.push(DocLine { description: "Manutenzione".into(), qty: dec!(1), unit_price: dec!(500), vat: v22(), ..Default::default() });
        let t = finalize(&mut doc);
        generate(&company, &doc, &t, &BuildOptions { progressivo: "PA001".into(), ..Default::default() }).unwrap()
    };
    let codes = |g: &Generated| g.issues.iter().filter(|i| i.severity == Severity::Warning).map(|i| i.code.clone()).collect::<Vec<_>>();
    // CIG e CUP nella forma giusta, anche nel contratto: nessun avviso
    let g = mk("Z0A1B2C3D4", "J51B21000120005");
    assert_clean("pa_cig_cup", &g);
    assert!(!codes(&g).iter().any(|c| c.starts_with("GA-CIG") || c == "GA-CUPF"), "{:?}", codes(&g));
    // CIG di 11 caratteri, CUP corto: avvisi, non errori (la fattura si può inviare)
    let g = mk("Z0A1B2C3D45", "J51B2100");
    assert!(g.is_sendable());
    let c = codes(&g);
    assert!(c.contains(&"GA-CIGF".to_string()) && c.contains(&"GA-CUPF".to_string()), "{:?}", c);
    // nessun riferimento: avviso del CIG mancante
    let g = mk("", "");
    assert!(codes(&g).contains(&"GA-CIG".to_string()));
}

#[test]
fn autofattura_agricoltore_esonerato() {
    // FAQ AdE n. 62 e 85 del 19/7/2019: TD01 emessa dall'acquirente per conto dell'agricoltore
    let company = sample_company();
    let mut doc = Document::new(DocKind::SelfInvoice);
    doc.fe_type = "TD01".into();
    doc.date = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
    doc.causale = AGRI_SELF_INVOICE_NOTE.into();
    doc.party = Party {
        name: "Az. agr. Bianchi Luigi".into(),
        vat_number: "06363391001".into(),
        address: "Loc. Prati".into(),
        zip: "38050".into(),
        city: "Pergine".into(),
        province: "TN".into(),
        role: PartyRole::Supplier,
        ..Default::default()
    };
    // percentuale di compensazione (es. 6,4%) come aliquota
    let comp = VatRef { vat_id: Some(9), rate: dec!(6.4), natura: None, legal_ref: String::new(), split: false };
    doc.lines.push(DocLine { description: "Mele golden".into(), qty: dec!(500), unit: "kg".into(), unit_price: dec!(0.80), vat: comp, ..Default::default() });
    doc.stamp.mode = StampMode::No;
    assert!(doc.is_agri_self_invoice());
    let t = finalize(&mut doc);
    assert_eq!(t.vat_rows[0].tax, dec!(25.60));
    let g = generate(&company, &doc, &t, &BuildOptions { progressivo: "AGR01".into(), ..Default::default() }).unwrap();
    assert_clean("autofattura_agricoltore", &g);
    let h = &g.fattura.header;
    assert_eq!(g.fattura.bodies[0].dati_generali.documento.tipo_documento, "TD01");
    assert_eq!(h.soggetto_emittente.as_deref(), Some("CC"));
    assert_eq!(h.cedente.id_fiscale_iva.codice, "06363391001", "cedente: l'agricoltore");
    assert_eq!(h.cedente.regime_fiscale, "RF04");
    assert_eq!(h.cessionario.id_fiscale_iva.as_ref().unwrap().codice, company.vat_number, "cessionario: chi emette");
    assert_eq!(h.dati_trasmissione.codice_destinatario, "0000000");
    assert!(g.xml.contains("<AliquotaIVA>6.40</AliquotaIVA>"), "{}", g.xml);
    // una fattura normale resta normale
    let mut normal = doc.clone();
    normal.kind = DocKind::Invoice;
    assert!(!normal.is_agri_self_invoice());
}

/// Fatture ricevute con cassa, ritenute e arrotondamenti del fornitore: registrate, danno gli
/// stessi importi (IVA, ritenuta, netto a pagare) scritti nella fattura.
#[test]
fn fattura_ricevuta_con_gli_importi_del_fornitore() {
    use openfatt_core::calc::compute;
    let company = sample_company();
    let round_trip = |doc: &mut Document, edit: &dyn Fn(String) -> String| {
        let t = finalize(doc);
        let g = generate(&company, doc, &t, &BuildOptions { progressivo: "RIC01".into(), ..Default::default() }).unwrap();
        let f = crate::parse(&edit(g.xml)).unwrap();
        let p = crate::to_domain::purchase_document(&f, 0).unwrap();
        (t, compute(&p).unwrap(), p)
    };
    // professionista: spese anticipate fuori dalla cassa e dalla ritenuta
    let mut doc = Document::new(DocKind::Fee);
    doc.number = Some(3);
    doc.party = sample_customer();
    doc.pension_fund = Some(PensionFund { kind: "TC03".into(), rate: dec!(4), vat: v22(), subject_to_withholding: false });
    doc.withholdings = vec![Withholding { kind: "RT01".into(), rate: dec!(20), base_percent: dec!(100), payment_reason: "A".into(), max_base: None }];
    let line = |d: &str, price: rust_decimal::Decimal, on: bool, vat: VatRef| DocLine { description: d.into(), qty: dec!(1), unit_price: price, vat, withholding: on, pension_fund: on, ..Default::default() };
    let n1 = VatRef { vat_id: None, rate: dec!(0), natura: Some("N1".into()), legal_ref: "Escluso art. 15".into(), split: false };
    doc.lines = vec![line("Consulenza", dec!(1000.55), true, v22()), line("Bolli anticipati", dec!(48.01), false, n1.clone())];
    doc.stamp.mode = StampMode::No;
    let (t, p, d) = round_trip(&mut doc, &|x| x);
    assert_eq!((p.taxable, p.tax, p.total, p.withholding_total, p.net_to_pay), (t.taxable, t.tax, t.total, t.withholding_total, t.net_to_pay));
    assert_eq!(d.lines.iter().map(|l| l.pension_fund).collect::<Vec<_>>(), [true, false]);
    // la ritenuta senza le righe segnate vale per tutte, tranne le spese anticipate
    let (t, p, _) = round_trip(&mut doc, &|x| x.replace("<Ritenuta>SI</Ritenuta>", ""));
    assert_eq!(p.net_to_pay, t.net_to_pay);
    // agente: ritenuta sul 50% e contributo Enasarco
    let mut doc = Document::new(DocKind::Invoice);
    doc.number = Some(4);
    doc.party = sample_customer();
    doc.withholdings = vec![
        Withholding { kind: "RT01".into(), rate: dec!(23), base_percent: dec!(50), payment_reason: "R".into(), max_base: None },
        Withholding { kind: "RT04".into(), rate: dec!(8.5), base_percent: dec!(100), payment_reason: "ZO".into(), max_base: None },
    ];
    doc.lines = vec![line("Provvigioni", dec!(3333.33), true, v22())];
    doc.lines[0].pension_fund = false;
    let (t, p, d) = round_trip(&mut doc, &|x| x);
    assert_eq!((p.withholding_total, p.net_to_pay), (t.withholding_total, t.net_to_pay));
    assert_eq!(d.withholdings.iter().map(|w| w.base_percent).collect::<Vec<_>>(), [dec!(50), dec!(100)]);
    // imposta arrotondata in un altro modo dal fornitore: vale la sua
    let mut doc = Document::new(DocKind::Invoice);
    doc.number = Some(5);
    doc.party = sample_customer();
    doc.lines = vec![line("Merce", dec!(10.25), false, v22())];
    let (t, p, mut d) = round_trip(&mut doc, &|x| x.replace("<Imposta>2.26</Imposta>", "<Imposta>2.25</Imposta>"));
    assert_eq!((t.tax, p.tax, p.total), (dec!(2.26), dec!(2.25), dec!(12.50)));
    // se poi le righe si cambiano, valgono le righe (e lo si dice)
    d.lines[0].unit_price = dec!(100);
    let c = compute(&d).unwrap();
    assert_eq!((c.taxable, c.tax, c.warnings.len()), (dec!(100), dec!(22), 1));
}

/// Fatture emesse con un altro programma: dal file si ritrova il documento, con gli stessi
/// importi, il numero com'era scritto e i dati del cliente.
#[test]
fn fattura_emessa_altrove_torna_un_documento() {
    use crate::to_domain::{sales_document, split_number};
    let company = sample_company();
    let day = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
    let back = |doc: &mut Document, edit: &dyn Fn(String) -> String| {
        doc.date = day;
        let t = finalize(doc);
        let g = generate(&company, doc, &t, &BuildOptions { progressivo: "EMS01".into(), ..Default::default() }).unwrap();
        let p = sales_document(&crate::parse(&edit(g.xml)).unwrap(), 0).unwrap();
        (t, compute(&p).unwrap(), p)
    };
    let line = |d: &str, qty: rust_decimal::Decimal, price: rust_decimal::Decimal, vat: VatRef| DocLine { description: d.into(), qty, unit_price: price, vat, ..Default::default() };
    let n4 = VatRef { vat_id: None, rate: dec!(0), natura: Some("N4".into()), legal_ref: "Art. 10 DPR 633/72".into(), split: false };

    // prezzi, sconti, righe di testo, riferimento normativo, bollo a carico del cliente, scadenze
    let mut doc = Document::new(DocKind::Invoice);
    doc.party = sample_customer();
    doc.payment = Some(PaymentMethod { mp_code: "MP12".into(), installments: vec![Installment { days: 30, percent: dec!(50), ..Default::default() }, Installment { days: 60, percent: dec!(50), ..Default::default() }], ..Default::default() });
    doc.lines = vec![
        DocLine { code: "ART-1".into(), unit: "pz".into(), discounts: "10+2,5".into(), ..line("Bulloni", dec!(100), dec!(0.1234), v22()) },
        DocLine { kind: LineKind::Text, description: "Consegna al magazzino nord".into(), ..Default::default() },
        line("Corso", dec!(1), dec!(200), n4),
    ];
    let (t, p, d) = back(&mut doc, &|x| x.replace("<Numero>7</Numero>", "<Numero>FPR 7/26</Numero>"));
    assert_eq!((p.taxable, p.tax, p.total, p.net_to_pay, p.stamp), (t.taxable, t.tax, t.total, t.net_to_pay, t.stamp));
    assert_eq!((d.number, d.series.as_str(), d.number_label().as_str(), d.date, d.status), (Some(7), "", "FPR 7/26", day, DocStatus::Issued));
    assert_eq!((d.lines[0].unit_price, d.lines[0].discounts.as_str(), d.lines[0].code.as_str(), d.lines[1].kind), (dec!(0.1234), "10+2,5", "ART-1", LineKind::Text));
    assert_eq!(d.lines[2].vat.legal_ref, "Art. 10 DPR 633/72");
    assert_eq!(d.lines.iter().filter(|l| l.description.to_lowercase().contains("bollo")).count(), 1, "il bollo addebitato è una riga e non si addebita due volte");
    assert_eq!(d.due_dates.iter().map(|x| (x.amount, x.mp_code.as_str())).collect::<Vec<_>>(), doc.due_dates.iter().map(|x| (x.amount, "MP12")).collect::<Vec<_>>());
    let c = &d.party;
    assert_eq!((c.name.as_str(), c.vat_number.as_str(), c.sdi_code.as_str(), c.civic.as_str(), c.is_pa, c.role), ("Città & Servizi S.p.A.", "06363391001", "ABC1234", "5/B", false, PartyRole::Customer));

    // sconto in euro sulla riga: resta il prezzo già scontato, il totale è quello
    let mut doc = Document::new(DocKind::Invoice);
    doc.party = sample_customer();
    doc.lines = vec![line("Merce", dec!(3), dec!(10), v22())];
    let edit = |x: String| x.replace("<PrezzoTotale>30.00</PrezzoTotale>", "<ScontoMaggiorazione><Tipo>SC</Tipo><Importo>1.00</Importo></ScontoMaggiorazione><PrezzoTotale>27.00</PrezzoTotale>").replace("<ImponibileImporto>30.00", "<ImponibileImporto>27.00").replace("<Imposta>6.60", "<Imposta>5.94");
    let (_, p, d) = back(&mut doc, &edit);
    assert_eq!((d.lines[0].unit_price, d.lines[0].discounts.as_str(), p.total), (dec!(9), "", dec!(32.94)));

    // parcella alla PA con cassa, ritenuta e scissione
    let mut doc = Document::new(DocKind::Fee);
    doc.party = Party { is_pa: true, sdi_code: "UFY9MH".into(), ..sample_customer() };
    doc.vat_liability = "S".into();
    doc.lines = vec![DocLine { withholding: true, pension_fund: true, discounts: "5".into(), ..line("Progettazione", dec!(1), dec!(1000), v22()) }];
    doc.pension_fund = Some(PensionFund { kind: "TC04".into(), rate: dec!(4), vat: v22(), subject_to_withholding: false });
    doc.withholdings.push(Withholding { payment_reason: "R".into(), ..Default::default() });
    doc.related.push(RelatedDoc { kind: "CONTRATTO".into(), number: "C-9".into(), cig: "Z123456789".into(), ..Default::default() });
    let (t, p, d) = back(&mut doc, &|x| x);
    assert_eq!((p.total, p.withholding_total, p.net_to_pay), (t.total, t.withholding_total, t.net_to_pay));
    assert_eq!((d.kind, d.fe_type.as_str(), d.vat_liability.as_str(), d.lines[0].vat.split, d.party.is_pa), (DocKind::Fee, "", "S", true, true));
    assert!(d.related.iter().any(|r| r.kind == "CONTRATTO" && r.cig == "Z123456789"));

    // nota di credito, e fattura differita che resta TD24
    let mut doc = Document::new(DocKind::CreditNote);
    doc.party = sample_customer();
    doc.lines = vec![line("Storno", dec!(1), dec!(50), v22())];
    doc.related.push(RelatedDoc { kind: "FATTURA".into(), number: "FPR 7/26".into(), date: Some(day), ..Default::default() });
    let (_, p, d) = back(&mut doc, &|x| x);
    assert_eq!((d.kind, p.total, d.related[0].number.as_str()), (DocKind::CreditNote, dec!(61), "FPR 7/26"));
    let mut doc = Document::new(DocKind::Invoice);
    doc.party = sample_customer();
    doc.lines = vec![line("Merce", dec!(1), dec!(10), v22())];
    let (_, _, d) = back(&mut doc, &|x| x.replace("<TipoDocumento>TD01", "<TipoDocumento>TD24"));
    assert_eq!((d.kind, d.fe_type.as_str()), (DocKind::Invoice, "TD24"));

    // numeri scritti come capita
    for (text, year, number, series) in [
        ("12", 2026, Some(12), ""),
        ("0012", 2026, Some(12), ""),
        ("12/A", 2026, Some(12), "A"),
        ("A/12", 2026, Some(12), "A"),
        ("FPR 12/26", 2026, Some(12), ""),
        ("FPA 3/26", 2026, Some(3), "FPA"),
        ("12/2026", 2026, Some(12), ""),
        ("2026/12", 2026, Some(12), ""),
        ("26-0012", 2026, Some(12), ""),
        ("20260012", 2026, Some(12), ""),
        ("202612", 2026, Some(12), ""),
        ("26/26", 2026, Some(26), ""),
        ("26", 2026, Some(26), ""),
        ("2026", 2026, Some(2026), ""),
        ("12/3", 2026, Some(12), "3"),
        ("Fatt. n. 7/2025/B", 2025, Some(7), "B"),
        ("NC-4", 2026, Some(4), "NC"),
        ("BOZZA", 2026, None, ""),
        ("99999999999999", 2026, None, ""),
        ("", 2026, None, ""),
    ] {
        assert_eq!(split_number(text, year), (number, series.to_string()), "{:?}", text);
    }
}

/// Metadati delle fatture scaricate dal portale: il tracciato non è pubblicato, si leggono i campi
/// in qualunque forma siano scritti. Una fattura non è un file di metadati.
#[test]
fn metadati_del_portale() {
    use crate::notify::{delivery_info, parse_when};
    let at = |d: u32, h: u32, m: u32| NaiveDate::from_ymd_opt(2026, 3, d).unwrap().and_hms_opt(h, m, 0).unwrap();
    for (t, want) in [
        ("2026-03-05T10:20:00.000+01:00", Some(at(5, 10, 20))),
        ("2026-03-05T10:20:00", Some(at(5, 10, 20))),
        ("2026-03-05 10:20:00", Some(at(5, 10, 20))),
        ("05/03/2026 10:20", Some(at(5, 10, 20))),
        ("2026-03-05", Some(at(5, 0, 0))),
        ("05/03/2026", Some(at(5, 0, 0))),
        ("ieri", None),
        ("", None),
    ] {
        assert_eq!(parse_when(t), want, "{:?}", t);
    }
    let read = |x: &str| delivery_info(x.as_bytes()).map(|d| (d.file_name, d.sdi_id, d.received));
    let full = ("IT01234567890_00001.xml".to_string(), "123".to_string(), Some(at(5, 10, 20)));
    assert_eq!(read("<a><IdentificativoSdI>123</IdentificativoSdI><NomeFile>IT01234567890_00001.xml</NomeFile><DataRicezione>2026-03-01</DataRicezione><DataOraConsegna>2026-03-05T10:20:00</DataOraConsegna></a>"), Some(full.clone()));
    assert_eq!(read("<a idSdi=\"123\" nomeFile=\"IT01234567890_00001.xml\" dataConsegna=\"2026-03-05T10:20:00\"/>"), Some(full.clone()));
    assert_eq!(read("<a><campo nome=\"Id SdI\">123</campo><campo nome=\"Nome file\">IT01234567890_00001.xml</campo><campo nome=\"Data presa visione\">05/03/2026 10:20</campo></a>"), Some(full));
    assert_eq!(read("<a><DataRicezione>2026-03-05</DataRicezione></a>"), Some((String::new(), String::new(), Some(at(5, 0, 0)))));
    assert_eq!(read("<a><b>1</b></a>"), None);
    assert_eq!(delivery_info(include_bytes!("../../../specs/esempi/IT01234567890_FPR01.xml")), None);
}
