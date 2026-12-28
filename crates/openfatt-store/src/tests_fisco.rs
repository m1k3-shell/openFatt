//! Prove delle regole fiscali: periodo dell'IVA, reverse charge, F24, saldo annuale, termini
//! d'invio, arrotondamento dei prezzi ivati.

use chrono::NaiveDate;
use openfatt_core::calc;
use openfatt_core::dec;
use openfatt_core::model::*;
use openfatt_core::vat::{Period, PeriodInputs, Periodicity, Register};
use rust_decimal::Decimal;

use super::*;

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

struct Bench {
    s: Store,
    customer: Party,
    v: VatRef,
}

/// Archivio con azienda e cliente; liquidazione mensile o trimestrale.
fn bench(quarterly: bool) -> Bench {
    let s = Store::open_in_memory().unwrap();
    s.set_company(&Company { name: "Azienda Srl".into(), vat_country: "IT".into(), vat_number: "06363391001".into(), regime_fiscale: "RF01".into(), address: "Via X 1".into(), zip: "00100".into(), city: "Roma".into(), province: "RM".into(), country: "IT".into(), ..Default::default() }).unwrap();
    if quarterly {
        s.set_vat_settings(&VatSettings { periodicity: Periodicity::Quarterly, ..s.vat_settings().unwrap() }).unwrap();
    }
    let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let customer = s.save_party(&Party { name: "Cliente Spa".into(), vat_number: "12345678903".into(), address: "Via Y 2".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), sdi_code: "ABCDEFG".into(), ..Default::default() }).unwrap();
    Bench { s, customer, v }
}

fn line(price: Decimal, v: &VatRef) -> DocLine {
    DocLine { description: "Merce".into(), qty: dec!(1), unit: "pz".into(), unit_price: price, vat: v.clone(), ..Default::default() }
}

fn issued(s: &Store, kind: DocKind, p: &Party, date: NaiveDate, lines: Vec<DocLine>) -> Document {
    let external = if kind.is_purchase() { format!("F-{}", date.format("%d%m")) } else { String::new() };
    let doc = s.save_document(&Document { date, party_id: Some(p.id), external_number: external, lines, ..Document::new(kind) }).unwrap();
    s.issue_document(doc.id).unwrap()
}

fn month(year: i32, m: u32) -> Period {
    Period::new(year, m, Periodicity::Monthly)
}

/// Righi (VP2, VP3, IVA a debito, IVA detratta) di un mese.
fn vp(s: &Store, year: i32, m: u32) -> (Decimal, Decimal, Decimal, Decimal) {
    let t = s.vat_period_totals(month(year, m)).unwrap();
    (t.sales_taxable, t.purchases_taxable, t.vat_due, t.vat_deducted)
}

/// Le liquidazioni ricordate in memoria valgono solo finché l'archivio non cambia: da questa
/// postazione, da un'altra, o in un'operazione poi annullata.
#[test]
fn liquidazioni_ricalcolate_quando_l_archivio_cambia() {
    let dir = std::env::temp_dir().join(format!("openfatt-liquidazioni-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prova.gadb");
    let _ = std::fs::remove_file(&path);
    let s = Store::open(&path).unwrap();
    let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let customer = s.save_party(&Party { name: "Cliente Spa".into(), ..Default::default() }).unwrap();
    let due = |s: &Store, upto: u32| s.vat_liquidations(2026, upto).unwrap().last().unwrap().1.totals.vat_due;
    issued(&s, DocKind::Invoice, &customer, d(2026, 3, 10), vec![line(dec!(100), &v)]);
    assert_eq!(due(&s, 4), dec!(0));
    assert_eq!(due(&s, 3), dec!(22), "meno periodi di quelli ricordati");
    // un documento nuovo, poi uno scritto da un'altra postazione
    issued(&s, DocKind::Invoice, &customer, d(2026, 3, 11), vec![line(dec!(200), &v)]);
    assert_eq!(due(&s, 3), dec!(66));
    let other = Store::open(&path).unwrap();
    issued(&other, DocKind::Invoice, &customer, d(2026, 3, 12), vec![line(dec!(50), &v)]);
    assert_eq!(due(&s, 3), dec!(77));
    // dentro un'operazione si vede il dato nuovo; annullata quella, torna il vecchio
    let undone = s.with_transaction(|| -> Result<()> {
        issued(&s, DocKind::Invoice, &customer, d(2026, 3, 13), vec![line(dec!(1000), &v)]);
        assert_eq!(due(&s, 3), dec!(297));
        Err(StoreError::Invalid("annullata".into()))
    });
    assert!(undone.is_err());
    assert_eq!(due(&s, 3), dec!(77));
    // un altro anno non prende i numeri di questo
    assert_eq!(s.vat_liquidations(2025, 3).unwrap()[2].1.totals.vat_due, dec!(0));
    drop((s, other));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn differita_di_gennaio_per_consegne_di_dicembre() {
    let b = bench(false);
    let bill = |day: NaiveDate, on: NaiveDate| {
        let ddt = issued(&b.s, DocKind::DeliveryNote, &b.customer, day, vec![line(dec!(1000), &b.v)]);
        let inv = b.s.transform_on(&[ddt.id], DocKind::Invoice, on).unwrap();
        assert_eq!(inv.fe_type, "TD24");
        b.s.issue_document(inv.id).unwrap()
    };
    // fino al 2026 i periodi già liquidati non cambiano: conta la data della fattura
    bill(d(2025, 12, 22), d(2026, 1, 10));
    assert_eq!((vp(&b.s, 2025, 12).2, vp(&b.s, 2026, 1).2), (dec!(0), dec!(220)));
    // dal 2027 l'IVA va nel mese delle consegne
    bill(d(2026, 12, 22), d(2027, 1, 10));
    assert_eq!((vp(&b.s, 2026, 12).2, vp(&b.s, 2027, 1).2), (dec!(220), dec!(0)));
    let rows = b.s.vat_register(Register::Sales, d(2026, 12, 1), d(2026, 12, 31)).unwrap();
    assert!(rows.len() == 1 && rows[0].kind_label.contains("consegne di dicembre 2026") && rows[0].date == d(2027, 1, 10), "{:?}", rows);
    // consegne e fattura nello stesso mese: niente di particolare
    bill(d(2027, 1, 12), d(2027, 1, 31));
    assert_eq!(vp(&b.s, 2027, 1), (dec!(1000), dec!(0), dec!(220), dec!(0)));
}

/// Chi emette la fattura differita in ritardo deve comunque l'IVA nel periodo della consegna:
/// anche due mesi dopo, a cavallo di un trimestre o di un anno.
#[test]
fn differita_in_ritardo_nel_periodo_della_consegna() {
    let bill = |b: &Bench, day: NaiveDate, on: NaiveDate| {
        let ddt = issued(&b.s, DocKind::DeliveryNote, &b.customer, day, vec![line(dec!(1000), &b.v)]);
        let inv = b.s.transform_on(&[ddt.id], DocKind::Invoice, on).unwrap();
        (ddt, b.s.issue_document(inv.id).unwrap())
    };
    let b = bench(false);
    let due = |year: i32, m: u32| vp(&b.s, year, m).2;
    let (ddt, inv) = bill(&b, d(2027, 1, 20), d(2027, 3, 31));
    assert_eq!((due(2027, 1), due(2027, 2), due(2027, 3)), (dec!(220), dec!(0), dec!(0)));
    // il versamento di gennaio era già scaduto: la liquidazione lo segnala
    let late = b.s.late_deferred(month(2027, 1)).unwrap();
    assert!(late.len() == 1 && late[0].document_id == inv.id && b.s.late_deferred(month(2027, 3)).unwrap().is_empty());
    // una consegna con la data corretta dopo la fattura porta l'IVA nel suo mese
    let mut moved = b.s.document(ddt.id).unwrap();
    moved.date = d(2027, 2, 3);
    b.s.save_document(&moved).unwrap();
    assert_eq!((due(2027, 1), due(2027, 2), due(2027, 3)), (dec!(0), dec!(220), dec!(0)));
    // a cavallo dell'anno: consegne di novembre e dicembre 2026 fatturate nel 2027
    bill(&b, d(2026, 11, 28), d(2027, 4, 10));
    bill(&b, d(2026, 12, 20), d(2027, 4, 12));
    assert_eq!((due(2026, 11), due(2026, 12), due(2027, 4)), (dec!(220), dec!(220), dec!(0)));
    let year = |y: i32| b.s.annual_vat(y).unwrap().value("VL1", 0);
    assert_eq!((year(2026), year(2027)), (dec!(440), dec!(220)));
    // fino al 2026 conta la data della fattura
    bill(&b, d(2026, 2, 5), d(2026, 5, 20));
    assert_eq!((due(2026, 2), due(2026, 5)), (dec!(0), dec!(220)));

    // chi liquida ogni trimestre
    let b = bench(true);
    bill(&b, d(2027, 3, 28), d(2027, 5, 10));
    let quarter = |i: u32| b.s.vat_period_totals(Period::new(2027, i, Periodicity::Quarterly)).unwrap().vat_due;
    assert_eq!((quarter(1), quarter(2)), (dec!(220), dec!(0)));
    // il termine del primo trimestre è il 17 maggio: non è in ritardo
    assert!(b.s.late_deferred(Period::new(2027, 1, Periodicity::Quarterly)).unwrap().is_empty());
}

/// Un acquisto registrato molto dopo la sua data sta nel periodo della registrazione.
#[test]
fn acquisto_registrato_due_anni_dopo() {
    let b = bench(false);
    let supplier = b.s.save_party(&Party { role: PartyRole::Supplier, name: "Fornitore Srl".into(), vat_number: "00743110157".into(), ..Default::default() }).unwrap();
    let buy = Document { date: d(2025, 1, 10), party_id: Some(supplier.id), external_number: "7".into(), registered: Some(d(2027, 2, 9)), lines: vec![line(dec!(100), &b.v)], ..Document::new(DocKind::PurchaseInvoice) };
    let buy = b.s.issue_document(b.s.save_document(&buy).unwrap().id).unwrap();
    let deducted = |year: i32, m: u32| vp(&b.s, year, m).3;
    assert_eq!((deducted(2027, 2), deducted(2027, 1), deducted(2025, 1)), (dec!(22), dec!(0), dec!(0)));
    // senza una data scelta conta l'arrivo della fattura elettronica
    b.s.save_document(&Document { registered: None, ..b.s.document(buy.id).unwrap() }).unwrap();
    assert_eq!((deducted(2025, 1), deducted(2027, 2)), (dec!(22), dec!(0)));
    b.s.conn().execute("INSERT INTO einvoices(direction, document_id, file_name, status, xml, hash, party_name, doc_number, doc_date, total, created_at) VALUES ('IN', ?1, 'a.xml', 'RICEVUTA', x'00', 'h', 'F', '7', '2025-01-10', '122', '2027-03-31 23:10:00')", [buy.id]).unwrap();
    assert_eq!((deducted(2025, 1), deducted(2027, 2), deducted(2027, 3), deducted(2027, 4)), (dec!(0), dec!(0), dec!(22), dec!(0)));
}

/// Un forfettario versa l'IVA degli acquisti in reverse charge e non detrae niente.
#[test]
fn forfettario_con_acquisti_in_reverse_charge() {
    let b = bench(false);
    // l'anno prima era in regime ordinario: le sue liquidazioni restano
    issued(&b.s, DocKind::Invoice, &b.customer, d(2026, 5, 4), vec![line(dec!(1000), &b.v)]);
    b.s.set_company(&Company { regime_fiscale: "RF19".into(), ..b.s.company().unwrap() }).unwrap();
    assert!(!b.s.flat_year(2026).unwrap() && b.s.flat_vat(2026).unwrap().is_empty() && b.s.flat_year(2027).unwrap());
    assert_eq!(vp(&b.s, 2026, 5).2, dec!(220));

    let german = b.s.save_party(&Party { role: PartyRole::Supplier, name: "Werk GmbH".into(), vat_country: "DE".into(), vat_number: "123456789".into(), country: "DE".into(), address: "Strasse 1".into(), zip: "10115".into(), city: "Berlin".into(), ..Default::default() }).unwrap();
    let zero = VatRef { vat_id: None, rate: Decimal::ZERO, natura: Some("N2.1".into()), legal_ref: String::new(), split: false };
    let buy = issued(&b.s, DocKind::PurchaseInvoice, &german, d(2027, 5, 4), vec![line(dec!(500), &zero)]);
    let own = b.s.transform_on(&[buy.id], DocKind::SelfInvoice, d(2027, 5, 20)).unwrap();
    b.s.issue_document(own.id).unwrap();
    // un acquisto con l'IVA italiana non dà credito
    let supplier = b.s.save_party(&Party { role: PartyRole::Supplier, name: "Fornitore Srl".into(), vat_number: "00743110157".into(), ..Default::default() }).unwrap();
    issued(&b.s, DocKind::PurchaseInvoice, &supplier, d(2027, 5, 6), vec![line(dec!(100), &b.v)]);
    assert_eq!(vp(&b.s, 2027, 5), (dec!(0), dec!(600), dec!(110), dec!(0)));
    let q = b.s.flat_vat(2027).unwrap();
    assert_eq!(q.iter().map(|q| (q.count, q.taxable, q.tax, q.due())).collect::<Vec<_>>(), [
        (0, dec!(0), dec!(0), d(2027, 5, 17)),
        (1, dec!(500), dec!(110), d(2027, 8, 20)),
        (0, dec!(0), dec!(0), d(2027, 11, 16)),
        (0, dec!(0), dec!(0), d(2028, 2, 16)),
    ]);
    // F24, agenda e previsione dicono la stessa cosa, e niente per gli altri mesi
    let f24 = |m: u32| b.s.f24_proposals(2027, m).unwrap();
    let june = f24(6);
    assert!(june.len() == 1 && june[0].due == d(2027, 8, 20) && f24(5).is_empty() && f24(9).is_empty(), "{:?}", june);
    assert_eq!((june[0].items[0].code.as_str(), june[0].items[0].amount), ("6032", dec!(110)));
    let vat = |today: NaiveDate| b.s.tax_deadlines(d(2027, 1, 1), d(2028, 3, 31), today).unwrap().into_iter().filter(|x| matches!(x.duty, TaxDuty::Vat | TaxDuty::Lipe | TaxDuty::VatReturn)).collect::<Vec<_>>();
    let list = vat(d(2027, 7, 5));
    assert!(list.len() == 1 && list[0].date == d(2027, 8, 20) && list[0].amount == Some(dec!(110)) && list[0].open(), "{:?}", list);
    assert_eq!(vat(d(2027, 6, 5))[0].amount, None, "il trimestre non è finito");
    assert_eq!(b.s.f24_open(d(2027, 7, 5)).unwrap().into_iter().map(|(day, i)| (day, i.code, i.amount)).collect::<Vec<_>>(), [(d(2027, 8, 20), "6032".to_string(), dec!(110))]);
    // versato: non si propone più, da nessuna parte
    b.s.record_f24(d(2027, 8, 20), "Banca", &june[0].items).unwrap();
    assert_eq!(b.s.flat_vat(2027).unwrap()[1].paid_on, Some(d(2027, 8, 20)));
    assert!(f24(6).is_empty() && b.s.f24_open(d(2027, 7, 5)).unwrap().is_empty() && vat(d(2027, 8, 21))[0].recorded);
    let a = b.s.annual_vat(2027).unwrap();
    assert!(a.value("VL2", 0).is_zero() && a.warnings[0].contains("forfettario"), "{:?}", a.warnings);
}

/// IVA per cassa: una vecchia fattura importata già pagata, senza movimenti di prima nota, è
/// esigibile il giorno del pagamento e non una seconda volta dopo un anno.
#[test]
fn iva_per_cassa_di_fatture_importate_gia_pagate() {
    let b = bench(false);
    let old = Document { date: d(2026, 2, 10), party_id: Some(b.customer.id), vat_liability: "D".into(), lines: vec![line(dec!(1000), &b.v)], ..Document::new(DocKind::Invoice) };
    let old = b.s.issue_document(b.s.save_document(&old).unwrap().id).unwrap();
    let deferred = |y: i32, m: u32| b.s.deferred_vat(month(y, m).first(), month(y, m).last()).unwrap().iter().map(|r| r.tax).sum::<Decimal>();
    assert_eq!((deferred(2026, 3), deferred(2027, 2)), (dec!(0), dec!(220)));
    // segnata come pagata il 5 marzo, senza prima nota
    b.s.conn().execute("UPDATE due_dates SET paid = amount, paid_date = '2026-03-05' WHERE document_id = ?1", [old.id]).unwrap();
    assert_eq!((deferred(2026, 3), deferred(2027, 2)), (dec!(220), dec!(0)));
    // con un movimento per metà dell'importo, conta una volta sola anche l'altra metà
    b.s.conn().execute("INSERT INTO cash_entries(date, description, account, amount, document_id) VALUES ('2026-04-02', 'Incasso', 'Banca', '610', ?1)", [old.id]).unwrap();
    assert_eq!((deferred(2026, 3), deferred(2026, 4), deferred(2027, 2)), (dec!(110), dec!(110), dec!(0)));
}

#[test]
fn termine_di_invio_dalle_consegne() {
    let b = bench(false);
    let today = chrono::Local::now().date_naive();
    let task = |doc: &Document| {
        let company = b.s.company().unwrap();
        let t = calc::compute(doc).unwrap();
        let g = openfatt_fatturapa::generate(&company, doc, &t, &openfatt_fatturapa::BuildOptions { progressivo: format!("{:05}", doc.id), ..Default::default() }).unwrap();
        b.s.create_outgoing_einvoice(doc, &format!("IT06363391001_{:05}.xml", doc.id), &g.xml, &g.fattura).unwrap();
        b.s.sdi_tasks(today).unwrap().into_iter().find(|t| t.document_id == Some(doc.id)).unwrap()
    };
    let ddt = issued(&b.s, DocKind::DeliveryNote, &b.customer, d(2026, 10, 20), vec![line(dec!(100), &b.v)]);
    let inv = b.s.transform_on(&[ddt.id], DocKind::Invoice, d(2026, 11, 10)).unwrap();
    let inv = b.s.issue_document(inv.id).unwrap();
    let t = task(&inv);
    assert!(t.deadline == Some(d(2026, 11, 15)) && t.detail.contains("20/10/2026"), "{:?}", t);
    // senza DDT collegati resta la data della fattura
    let mut free = Document { date: d(2026, 11, 12), party_id: Some(b.customer.id), fe_type: "TD24".into(), lines: vec![line(dec!(50), &b.v)], ..Document::new(DocKind::Invoice) };
    let doc = b.s.issue_document(b.s.save_document(&free).unwrap().id).unwrap();
    assert_eq!(task(&doc).deadline, Some(d(2026, 12, 15)));
    // triangolazioni (TD25): fine del mese dopo la consegna
    free.fe_type = "TD25".into();
    let doc = b.s.issue_document(b.s.save_document(&free).unwrap().id).unwrap();
    assert_eq!(task(&doc).deadline, Some(d(2026, 12, 31)));
}

#[test]
fn reverse_charge_contato_una_volta_sola() {
    let b = bench(false);
    let german = b.s.save_party(&Party { role: PartyRole::Supplier, name: "Werk GmbH".into(), vat_country: "DE".into(), vat_number: "123456789".into(), country: "DE".into(), address: "Strasse 1".into(), zip: "10115".into(), city: "Berlin".into(), ..Default::default() }).unwrap();
    let zero = VatRef { vat_id: None, rate: Decimal::ZERO, natura: Some("N2.1".into()), legal_ref: String::new(), split: false };
    let buy = issued(&b.s, DocKind::PurchaseInvoice, &german, d(2027, 3, 4), vec![line(dec!(500), &zero)]);
    assert_eq!(vp(&b.s, 2027, 3), (dec!(0), dec!(500), dec!(0), dec!(0)));
    let own = b.s.transform_on(&[buy.id], DocKind::SelfInvoice, d(2027, 3, 20)).unwrap();
    assert_eq!(own.fe_type, "TD17");
    let own = b.s.issue_document(own.id).unwrap();
    // l'imponibile è lo stesso acquisto; l'imposta va a debito e a credito
    assert_eq!(vp(&b.s, 2027, 3), (dec!(0), dec!(500), dec!(110), dec!(110)));
    let a = b.s.annual_vat(2027).unwrap();
    assert_eq!((a.value("VJ3", 0), a.value("VJ3", 1)), (dec!(500), dec!(110)));
    assert_eq!((a.value("VF13", 0), a.value("VF18", 0)), (dec!(500), dec!(0)));
    // senza l'autofattura l'acquisto torna da solo
    b.s.cancel_document(own.id).unwrap();
    assert_eq!(vp(&b.s, 2027, 3), (dec!(0), dec!(500), dec!(0), dec!(0)));
}

#[test]
fn acquisti_da_san_marino() {
    let b = bench(false);
    let sm = b.s.save_party(&Party { role: PartyRole::Supplier, name: "Titano Srl".into(), vat_country: "SM".into(), vat_number: "03473".into(), country: "SM".into(), address: "Via del Titano 1".into(), zip: "47890".into(), city: "San Marino".into(), ..Default::default() }).unwrap();
    let screws = b.s.save_product(&Product { code: "VITI".into(), description: "Viti".into(), ..Default::default() }).unwrap();
    let goods = |v: &VatRef| DocLine { product_id: Some(screws.id), ..line(dec!(200), v) };
    // fattura di carta con l'IVA addebitata: TD28, si comunica ma l'imposta è già nell'acquisto
    let buy = issued(&b.s, DocKind::PurchaseInvoice, &sm, d(2027, 5, 3), vec![goods(&b.v)]);
    let own = b.s.transform_on(&[buy.id], DocKind::SelfInvoice, d(2027, 5, 14)).unwrap();
    assert!(own.fe_type == "TD28" && own.causale.starts_with("Fattura con IVA n. F-0305"), "{} {}", own.fe_type, own.causale);
    b.s.issue_document(own.id).unwrap();
    assert_eq!(vp(&b.s, 2027, 5), (dec!(0), dec!(200), dec!(0), dec!(44)));
    // senza IVA si integra: beni TD19 (rigo VJ1), servizi TD17
    let zero = VatRef { vat_id: None, rate: Decimal::ZERO, natura: Some("N3.6".into()), legal_ref: String::new(), split: false };
    let buy = issued(&b.s, DocKind::PurchaseInvoice, &sm, d(2027, 6, 3), vec![goods(&zero)]);
    let own = b.s.transform_on(&[buy.id], DocKind::SelfInvoice, d(2027, 6, 14)).unwrap();
    assert_eq!(own.fe_type, "TD19");
    b.s.issue_document(own.id).unwrap();
    let services = issued(&b.s, DocKind::PurchaseInvoice, &sm, d(2027, 7, 3), vec![line(dec!(70), &zero)]);
    assert_eq!(b.s.transform_on(&[services.id], DocKind::SelfInvoice, d(2027, 7, 14)).unwrap().fe_type, "TD17");
    let a = b.s.annual_vat(2027).unwrap();
    assert_eq!((a.value("VJ1", 0), a.value("VJ1", 1), a.value("VJ3", 0)), (dec!(200), dec!(44), dec!(0)));
}

#[test]
fn iva_per_cassa_con_ritenuta_e_dodici_mesi() {
    let b = bench(false);
    let mut doc = Document { date: d(2027, 1, 31), party_id: Some(b.customer.id), vat_liability: "D".into(), lines: vec![DocLine { withholding: true, ..line(dec!(1000), &b.v) }], ..Document::new(DocKind::Fee) };
    doc.withholdings.push(Withholding::default());
    let issue = |doc: &Document| b.s.issue_document(b.s.save_document(doc).unwrap().id).unwrap();
    let inv = issue(&doc);
    let deferred = |y: i32, m: u32| b.s.deferred_vat(month(y, m).first(), month(y, m).last()).unwrap().iter().map(|r| r.tax).sum::<Decimal>();
    assert_eq!(deferred(2027, 1), dec!(0));
    // il cliente paga il netto (1220 - 200 di ritenuta): il compenso è incassato per intero
    let due = b.s.dues_of_document(inv.id).unwrap().remove(0);
    assert_eq!(due.amount, dec!(1020));
    b.s.register_payment(&NewPayment { date: d(2027, 4, 9), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: vec![Allocation { due_id: due.id, amount: dec!(1020), writeoff: false }] }).unwrap();
    assert_eq!((deferred(2027, 4), deferred(2028, 1)), (dec!(220), dec!(0)));
    // mai pagata: l'imposta scatta un anno dopo l'operazione, anche negli anni bisestili
    doc.date = d(2027, 3, 1);
    issue(&doc);
    assert_eq!((deferred(2028, 2), deferred(2028, 3)), (dec!(0), dec!(220)));
}

#[test]
fn f24_iva_sotto_soglia_saldo_annuale_e_versamento_segnato() {
    let b = bench(true);
    let codes = |m: u32| b.s.f24_proposals(2027, m).unwrap().into_iter().flat_map(|p| p.items.into_iter().map(move |i| (i.code, i.amount, p.due))).collect::<Vec<_>>();
    // primo trimestre: 66 € di IVA, sotto i 100: si riporta
    issued(&b.s, DocKind::Invoice, &b.customer, d(2027, 2, 10), vec![line(dec!(300), &b.v)]);
    assert!(codes(3).is_empty(), "{:?}", codes(3));
    // secondo: 66,66 riportati (con i loro interessi) + 220, e l'1% sul totale
    issued(&b.s, DocKind::Invoice, &b.customer, d(2027, 5, 10), vec![line(dec!(1000), &b.v)]);
    let second = codes(6);
    assert_eq!(second.len(), 1);
    assert_eq!((second[0].0.as_str(), second[0].1, second[0].2), ("6032", dec!(289.53), d(2027, 8, 20)));
    // versato con il modello F24: la liquidazione lo sa, e non lo propone più
    let items = b.s.f24_proposals(2027, 6).unwrap().remove(0).items;
    let id = b.s.record_f24(d(2027, 8, 20), "Banca", &items).unwrap();
    let q2 = Period::new(2027, 2, Periodicity::Quarterly);
    assert_eq!(b.s.vat_inputs(q2).unwrap().paid_on, Some(d(2027, 8, 20)));
    assert!(codes(6).is_empty());
    // annullato il modello, torna da versare
    b.s.delete_f24(id).unwrap();
    assert_eq!((b.s.vat_inputs(q2).unwrap().paid_on, codes(6).len()), (None, 1));
    // un versamento segnato a mano in un altro giorno resta anche se si annulla un modello
    let id = b.s.record_f24(d(2027, 8, 20), "Banca", &items).unwrap();
    b.s.set_vat_inputs(q2, &PeriodInputs { paid_on: Some(d(2027, 8, 19)), ..b.s.vat_inputs(q2).unwrap() }).unwrap();
    b.s.delete_f24(id).unwrap();
    assert_eq!(b.s.vat_inputs(q2).unwrap().paid_on, Some(d(2027, 8, 19)));
    // quarto trimestre: saldo annuale con il 6099 e l'1%, a marzo
    issued(&b.s, DocKind::Invoice, &b.customer, d(2027, 11, 10), vec![line(dec!(1000), &b.v)]);
    let fourth = codes(12);
    assert_eq!((fourth[0].0.as_str(), fourth[0].1, fourth[0].2), ("6099", dec!(222.20), d(2028, 3, 16)));
}

/// Un compenso pagato a fine dicembre con la fattura dei primi di gennaio: la ritenuta è di
/// dicembre, e si versa a gennaio.
#[test]
fn ritenuta_pagata_prima_della_fattura_a_cavallo_d_anno() {
    let b = bench(false);
    let pro = b.s.save_party(&Party { role: PartyRole::Supplier, name: "Studio Verdi".into(), tax_code: "VRDLGU70A01L378X".into(), ..Default::default() }).unwrap();
    let mut doc = Document { date: d(2027, 1, 4), party_id: Some(pro.id), external_number: "1".into(), lines: vec![DocLine { withholding: true, ..line(dec!(1000), &b.v) }], ..Document::new(DocKind::PurchaseInvoice) };
    doc.withholdings.push(Withholding::default());
    let inv = b.s.issue_document(b.s.save_document(&doc).unwrap().id).unwrap();
    let due = b.s.dues_of_document(inv.id).unwrap().remove(0);
    let sum = |y: i32| b.s.withholding_rows(y, true).unwrap().iter().map(|w| w.amount).sum::<Decimal>();
    assert_eq!((sum(2026), sum(2027)), (dec!(0), dec!(200)));
    b.s.register_payment(&NewPayment { date: d(2026, 12, 28), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: vec![Allocation { due_id: due.id, amount: due.amount, writeoff: false }] }).unwrap();
    assert_eq!((sum(2026), sum(2027)), (dec!(200), dec!(0)));
    let f24 = b.s.f24_proposals(2026, 12).unwrap();
    let fee = f24.iter().find(|p| p.items.iter().any(|i| i.code == "1040")).expect("ritenuta di dicembre");
    assert_eq!((fee.due, fee.items[0].amount), (d(2027, 1, 18), dec!(200)));
}

#[test]
fn dichiarazione_annuale_di_un_trimestrale() {
    let b = bench(true);
    for (m, price) in [(2, dec!(300)), (5, dec!(1000)), (8, dec!(1000)), (11, dec!(1000))] {
        issued(&b.s, DocKind::Invoice, &b.customer, d(2027, m, 10), vec![line(price, &b.v)]);
    }
    // 2° trimestre con il modello F24, 3° dalla liquidazione (movimento di prima nota)
    let f24 = b.s.f24_proposals(2027, 6).unwrap().remove(0).items;
    b.s.record_f24(d(2027, 8, 20), "Banca", &f24).unwrap();
    b.s.add_cash_entry(&CashEntry { date: d(2027, 11, 16), description: "Versamento IVA 3° trimestre 2027 - F24 codice 6033".into(), account: "Banca".into(), amount: dec!(-222.20), ..Default::default() }).unwrap();
    // un 6099 dell'anno prima non è un versamento periodico
    b.s.record_f24(d(2027, 3, 16), "Banca", &[F24Item { code: "6099".into(), label: "Saldo".into(), period: String::new(), year: 2027, amount: dec!(500) }]).unwrap();
    let a = b.s.annual_vat(2027).unwrap();
    // dovuta: 289,53 (1° e 2° con gli interessi) + 222,20; il quarto trimestre è il saldo
    assert_eq!((a.value("VL30", 0), a.value("VL30", 1)), (dec!(511.73), dec!(511.73)));
    assert_eq!(a.value("VL23", 0), dec!(5.73));
    // 726 di IVA + 5,73 di interessi - 511,73 versati = 220, più l'1%
    assert_eq!((a.value("VL36", 0), a.value("VL38", 0)), (dec!(2.20), dec!(222.20)));
    assert!(!a.warnings.iter().any(|w| w.contains("non coincidono")), "{:?}", a.warnings);
    // chi liquida ogni mese non ha interessi
    b.s.set_vat_settings(&VatSettings { periodicity: Periodicity::Monthly, ..b.s.vat_settings().unwrap() }).unwrap();
    let a = b.s.annual_vat(2027).unwrap();
    assert!(a.get("VL23").is_none() && a.get("VL36").is_none());
}

#[test]
fn prezzi_ivati_stesso_arrotondamento_lungo_la_strada() {
    let b = bench(false);
    let three = |exact: bool| {
        let mut doc = Document { date: d(2026, 9, 1), party_id: Some(b.customer.id), prices_include_vat: true, exact_gross: exact, ..Document::new(DocKind::Invoice) };
        doc.lines.push(DocLine { qty: dec!(3), ..line(dec!(9.99), &b.v) });
        b.s.issue_document(b.s.save_document(&doc).unwrap().id).unwrap()
    };
    let total = |doc: &Document| calc::compute(doc).unwrap().total;
    // una fattura fatta prima dell'aggiornamento resta com'è, e così la sua nota di credito
    let (old, new) = (three(false), three(true));
    assert_eq!((total(&old), total(&new)), (dec!(29.98), dec!(29.97)));
    for inv in [&old, &new] {
        let mut nc = Document { party_id: Some(b.customer.id), ..Document::new(DocKind::CreditNote) };
        b.s.credit_invoice(&mut nc, inv.id, None).unwrap();
        assert_eq!(total(&nc), total(inv));
        let nc = b.s.transform_on(&[inv.id], DocKind::CreditNote, d(2026, 9, 2)).unwrap();
        assert_eq!(total(&nc), total(inv));
    }
    // il duplicato è un documento nuovo
    let copy = b.s.duplicate_document(old.id, None).unwrap();
    assert!(copy.exact_gross && total(&copy) == dec!(29.97));
}

#[test]
fn fattura_alla_pa_con_scissione_da_qualunque_strada() {
    let b = bench(false);
    let pa = b.s.save_party(&Party { name: "Comune di Prova".into(), tax_code: "00514490010".into(), is_pa: true, sdi_code: "UFABCD".into(), address: "Piazza Z 1".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), ..Default::default() }).unwrap();
    let split = |doc: &Document| {
        let t = calc::compute(doc).unwrap();
        assert!(doc.lines.iter().filter(|l| l.kind == LineKind::Item).all(|l| l.vat.split), "{:?}", doc.lines);
        (doc.vat_liability.clone(), t.net_to_pay)
    };
    let yes = |net: Decimal| ("S".to_string(), net);
    // DDT (anche fatturati in blocco), ordine, preventivo duplicato come fattura, acconto
    let ddt = |day: u32| issued(&b.s, DocKind::DeliveryNote, &pa, d(2026, 10, day), vec![line(dec!(100), &b.v)]);
    assert_eq!(split(&b.s.transform_on(&[ddt(1).id], DocKind::Invoice, d(2026, 10, 31)).unwrap()), yes(dec!(100)));
    let run = b.s.deferred_invoices(&[ddt(2).id, ddt(3).id], d(2026, 10, 31), true).unwrap();
    assert_eq!((run.created.len(), split(&run.created[0])), (1, yes(dec!(200))));
    let quote = issued(&b.s, DocKind::Quote, &pa, d(2026, 10, 5), vec![line(dec!(1000), &b.v)]);
    assert_eq!(split(&b.s.duplicate_document(quote.id, Some(DocKind::Invoice)).unwrap()), yes(dec!(1000)));
    assert_eq!(split(&b.s.down_payment_from(quote.id, dec!(30), true).unwrap()), yes(dec!(300)));
    // un'azienda paga l'IVA come sempre
    let private = issued(&b.s, DocKind::DeliveryNote, &b.customer, d(2026, 10, 6), vec![line(dec!(100), &b.v)]);
    let inv = b.s.transform_on(&[private.id], DocKind::Invoice, d(2026, 10, 31)).unwrap();
    assert_eq!((inv.vat_liability.as_str(), calc::compute(&inv).unwrap().net_to_pay), ("I", dec!(122)));
    // un compenso con ritenuta d'acconto: l'ente paga anche l'IVA
    let mut fee = Document { party_id: Some(pa.id), lines: vec![DocLine { withholding: true, ..line(dec!(1000), &b.v) }], ..Document::new(DocKind::Quote) };
    fee.withholdings.push(Withholding::default());
    let fee = b.s.save_document(&fee).unwrap();
    let inv = b.s.transform_on(&[fee.id], DocKind::Fee, d(2026, 10, 31)).unwrap();
    assert_eq!((inv.vat_liability.as_str(), calc::compute(&inv).unwrap().net_to_pay), ("I", dec!(1020)));
    // un forfettario non ha IVA da scindere
    b.s.set_company(&Company { regime_fiscale: "RF19".into(), ..b.s.company().unwrap() }).unwrap();
    let inv = b.s.transform_on(&[ddt(7).id], DocKind::Invoice, d(2026, 11, 30)).unwrap();
    assert_eq!((inv.vat_liability.as_str(), inv.lines.iter().filter(|l| l.kind == LineKind::Item).all(|l| l.vat.natura.as_deref() == Some("N2.2"))), ("I", true));
}

/// Un ente importato come se fosse un'azienda si corregge nella sua scheda: quello che era già in
/// bozza, o che ci torna dopo uno scarto, esce come le altre fatture alla PA.
#[test]
fn ente_segnato_come_pa_dopo_la_bozza() {
    let b = bench(false);
    let ente = b.s.save_party(&Party { name: "Comune di Prova".into(), tax_code: "00514490010".into(), sdi_code: "UFABCD".into(), address: "Piazza Z 1".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), ..Default::default() }).unwrap();
    let riba = b.s.payment_methods().unwrap().into_iter().find(|p| p.name.starts_with("RiBa")).unwrap().id;
    // le bozze prendono il numero quando si salvano: le date vanno avanti insieme
    let draft = |day: u32, kind: DocKind, lines: Vec<DocLine>| b.s.save_document(&Document { date: d(2026, 10, day), party_id: Some(ente.id), payment_id: Some(riba), lines, ..Document::new(kind) }).unwrap();
    let goods = || vec![line(dec!(500), &b.v)];
    let state = |doc: &Document| (doc.vat_liability.clone(), calc::compute(doc).unwrap().net_to_pay, doc.due_dates.iter().map(|x| x.amount).sum::<Decimal>());
    let was = |liability: &str, net: Decimal| (liability.to_string(), net, net);
    let issue = |id: i64| b.s.issue_document(id).unwrap();

    // prima della correzione: come a un'azienda
    let sent = issue(draft(5, DocKind::Invoice, goods()).id);
    assert_eq!(state(&sent), was("I", dec!(610)));
    let kept = issue(draft(6, DocKind::Invoice, goods()).id);
    let waiting = draft(7, DocKind::Invoice, goods());
    let model = draft(8, DocKind::Invoice, goods());
    b.s.save_recurrence(&Recurrence { template_id: model.id, description: "Canone".into(), every_months: 1, next_date: d(2026, 11, 1), issue: true, ..Default::default() }).unwrap();
    let mut fee = draft(9, DocKind::Fee, vec![DocLine { withholding: true, ..line(dec!(1000), &b.v) }]);
    fee.withholdings.push(Withholding::default());
    let fee = b.s.save_document(&fee).unwrap();
    let reopened = draft(10, DocKind::Invoice, goods());
    let credit = b.s.transform_on(&[kept.id], DocKind::CreditNote, d(2026, 10, 20)).unwrap();
    let order = draft(12, DocKind::CustomerOrder, goods());
    let ddt = [12, 13].map(|day| issue(draft(day, DocKind::DeliveryNote, goods()).id).id);

    b.s.save_party(&Party { is_pa: true, ..b.s.party(ente.id).unwrap().unwrap() }).unwrap();

    // la bozza già pronta e la fattura riportata in bozza: scissione, e scadenze senza l'IVA
    let done = issue(waiting.id);
    assert_eq!(state(&done), was("S", dec!(500)));
    assert!(done.lines[0].vat.split && done.party.is_pa);
    b.s.revert_to_draft(sent.id).unwrap();
    let again = issue(sent.id);
    assert_eq!((state(&again), again.number), (was("S", dec!(500)), sent.number));
    // riaperta e salvata dopo la spunta, senza toccare il cliente
    b.s.save_document(&Document { internal_notes: "Sentito l'ufficio".into(), ..b.s.document(reopened.id).unwrap() }).unwrap();
    assert_eq!(state(&issue(reopened.id)), was("S", dec!(500)));
    // un compenso con ritenuta è escluso, e tolta a mano a un ente già segnato resta tolta
    assert_eq!(state(&issue(fee.id)).0, "I");
    // la nota di credito ripete la fattura che storna
    let credit = issue(credit.id);
    assert_eq!((credit.vat_liability.as_str(), calc::compute(&credit).unwrap().total.abs()), ("I", dec!(610)));
    let by_hand = draft(25, DocKind::Invoice, goods());
    assert_eq!((by_hand.party.is_pa, by_hand.vat_liability.as_str()), (true, "I"));
    assert_eq!(state(&issue(by_hand.id)), was("I", dec!(610)));
    // anche rifacendola: la scissione si rimette a mano, nelle proprietà della fattura
    b.s.revert_to_draft(by_hand.id).unwrap();
    assert_eq!(state(&issue(by_hand.id)), was("I", dec!(610)));
    let by_hand = b.s.revert_to_draft(by_hand.id).unwrap();
    b.s.save_document(&Document { vat_liability: "S".into(), ..by_hand.clone() }).unwrap();
    assert_eq!(state(&issue(by_hand.id)), was("S", dec!(500)));
    // i DDT consegnati prima e fatturati in blocco (subito o dopo), l'acconto su un ordine di
    // prima, e i documenti ricorrenti emessi da soli
    let run = b.s.deferred_invoices(&ddt[..1], d(2026, 10, 31), true).unwrap();
    assert_eq!((run.created.len(), state(&b.s.document(run.created[0].id).unwrap())), (1, was("S", dec!(500))));
    let run = b.s.deferred_invoices(&ddt[1..], d(2026, 10, 31), false).unwrap();
    assert_eq!((run.created.len(), state(&issue(run.created[0].id))), (1, was("S", dec!(500))));
    let made = b.s.generate_recurring(d(2026, 11, 2)).unwrap();
    assert_eq!((made.len(), state(&b.s.document(made[0]).unwrap())), (1, was("S", dec!(500))));
    assert_eq!(state(&issue(b.s.down_payment_from(order.id, dec!(100), false).unwrap().id)), was("S", dec!(100)));
    // il duplicato della fattura di prima
    assert_eq!(state(&issue(b.s.duplicate_document(kept.id, None).unwrap().id)), was("S", dec!(500)));
}

/// Chi applica l'IVA per cassa: con la scissione dei pagamenti la sua dicitura non c'entra.
#[test]
fn iva_per_cassa_e_scissione_dei_pagamenti() {
    let b = bench(false);
    b.s.set_company(&Company { regime_fiscale: "RF17".into(), ..b.s.company().unwrap() }).unwrap();
    let ente = b.s.save_party(&Party { name: "Comune di Prova".into(), vat_number: "00514490010".into(), sdi_code: "UFABCD".into(), address: "Piazza Z 1".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), ..Default::default() }).unwrap();
    let draft = b.s.save_document(&Document { date: d(2026, 10, 5), party_id: Some(ente.id), lines: vec![line(dec!(500), &b.v)], ..Document::new(DocKind::Invoice) }).unwrap();
    assert_eq!((draft.vat_liability.as_str(), draft.causale.contains("32-bis")), ("D", true));
    b.s.save_party(&Party { is_pa: true, ..ente }).unwrap();
    let done = b.s.issue_document(draft.id).unwrap();
    assert_eq!((done.vat_liability.as_str(), done.causale.as_str()), ("S", ""));
}

#[test]
fn ordini_del_negozio_di_un_forfettario() {
    use openfatt_interop::shop::{ShopCustomer, ShopLine, ShopOrder};
    let b = bench(false);
    b.s.set_company(&Company { regime_fiscale: "RF19".into(), ..b.s.company().unwrap() }).unwrap();
    let order = |id: &str, rate: Option<Decimal>| ShopOrder {
        id: id.into(),
        number: format!("#{}", id),
        date: Some(d(2026, 12, 1)),
        customer: ShopCustomer { first_name: "Anna".into(), last_name: "Neri".into(), email: format!("anna{}@prova.example", id), ..Default::default() },
        lines: vec![ShopLine { name: "Tazza".into(), qty: dec!(2), unit_gross: dec!(12.20), vat_rate: rate, ..Default::default() }],
        shipping_gross: dec!(6),
        shipping_rate: rate,
        total: dec!(30.40),
        ..Default::default()
    };
    // il negozio addebita l'IVA: il prezzo pagato resta, l'IVA no, e lo si dice una volta sola
    let r = b.s.import_shop_orders("negozio", "Negozio", &[order("1", Some(dec!(22))), order("2", Some(dec!(22))), order("3", None)]).unwrap();
    assert_eq!((r.created.len(), r.errors.len(), r.notes.len()), (3, 0, 1), "{:?}", r);
    for id in &r.created {
        let doc = b.s.document(*id).unwrap();
        assert!(doc.lines.iter().all(|l| l.vat.natura.as_deref() == Some("N2.2") && l.vat.rate.is_zero()), "{:?}", doc.lines);
        let t = calc::compute(&doc).unwrap();
        assert_eq!((t.total, t.tax), (dec!(30.40), dec!(0)));
    }
}
