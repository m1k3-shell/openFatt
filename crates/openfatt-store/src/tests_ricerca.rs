//! Prove della ricerca: si trova quello che si è scritto nei documenti e nelle anagrafiche,
//! comunque lo si scriva, e non i nomi dei campi con cui i dati sono salvati.

use chrono::NaiveDate;
use openfatt_core::dec;
use openfatt_core::model::*;

use super::*;

fn d(m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, dd).unwrap()
}

#[test]
fn clienti_comunque_si_scrivano() {
    let s = Store::open_in_memory().unwrap();
    let add = |p: Party| s.save_party(&p).unwrap();
    add(Party { name: "Rossi Arredamenti S.r.l.".into(), vat_number: "06363391001".into(), city: "Roma".into(), phone: "06 123.45.67".into(), contacts: vec![Contact { name: "Laura Verdi".into(), phone: "347/1112223".into(), ..Default::default() }], ..Default::default() });
    add(Party { first_name: "Mario".into(), last_name: "Bianchi".into(), tax_code: "BNCMRA80A01H501U".into(), city: "Forlì".into(), mobile: "+39 333 4445556".into(), ..Default::default() });
    add(Party { name: "Caffè dell'Orologio".into(), address: "Piazza Grande 1".into(), pec: "caffe@pec.example".into(), role: PartyRole::Supplier, ..Default::default() });
    let find = |t: &str| s.parties(&PartyFilter { search: t.into(), ..Default::default() }).unwrap().iter().map(|p| p.display_name()).collect::<Vec<_>>();
    let rossi = ["Rossi Arredamenti S.r.l."];
    assert_eq!(find("arredamenti rossi"), rossi);
    assert_eq!(find("ROSSI SRL"), rossi);
    assert_eq!(find("rossi roma"), rossi);
    assert_eq!(find("IT06363391001"), rossi);
    assert_eq!(find("bianchi mario").len(), 1);
    assert_eq!(find("bianchi forli").len(), 1);
    assert_eq!(find("caffe dellorologio"), ["Caffè dell'Orologio"]);
    // telefono, in tutti i modi in cui si può scrivere, referente, indirizzo e PEC
    for t in ["061234567", "06 1234567", "06/1234567", "+39061234567", "347 1112223", "3471112223", "laura verdi"] {
        assert_eq!(find(t), rossi, "{}", t);
    }
    assert_eq!(find("3334445556").len(), 1);
    assert_eq!(find("piazza grande"), ["Caffè dell'Orologio"]);
    assert_eq!(find("caffe@pec"), ["Caffè dell'Orologio"]);
    // niente nomi di campi
    for t in ["sdi_code", "role", "null", "true", "customer", "rossi milano"] {
        assert!(find(t).is_empty(), "{}", t);
    }
    assert_eq!(find("").len(), 3);
    assert_eq!(s.parties(&PartyFilter { role: Some(PartyRole::Supplier), search: "rossi".into(), ..Default::default() }).unwrap().len(), 0);
}

#[test]
fn articoli_comunque_si_scrivano() {
    let s = Store::open_in_memory().unwrap();
    let add = |p: Product| s.save_product(&p).unwrap();
    let forn = s.save_party(&Party { role: PartyRole::Supplier, name: "Fornitore".into(), ..Default::default() }).unwrap();
    add(Product { code: "SED01".into(), description: "Sedia ergonomica da ufficio".into(), category: "Arredo > Sedie".into(), barcode: "8001234567897".into(), supplier_id: Some(forn.id), supplier_code: "FX-7788".into(), producer: "Officina".into(), ..Default::default() });
    add(Product { code: "CAF.10".into(), description: "Caffè in grani 1 kg".into(), ..Default::default() });
    add(Product { code: "OLD".into(), description: "Sedia vecchia".into(), active: false, ..Default::default() });
    let find = |t: &str| s.products(t, false).unwrap().iter().map(|p| p.code.clone()).collect::<Vec<_>>();
    assert_eq!(find("ufficio sedia"), ["SED01"]);
    assert_eq!(find("caffe grani"), ["CAF.10"]);
    assert_eq!(find("caf10"), ["CAF.10"]);
    assert_eq!(find("8001234567897"), ["SED01"]);
    // codice del fornitore, produttore e le ultime cifre del codice a barre
    assert_eq!(find("fx-7788"), ["SED01"]);
    assert_eq!(find("officina"), ["SED01"]);
    assert_eq!(find("67897"), ["SED01"]);
    assert!(find("supplier").is_empty() && find("false").is_empty());
    assert_eq!(s.products("sedia", true).unwrap().len(), 2);
    // il codice che comincia così viene prima
    add(Product { code: "A1".into(), description: "Ricambio sed01".into(), ..Default::default() });
    assert_eq!(find("sed01"), ["SED01", "A1"]);
}

#[test]
fn documenti_per_numero_data_importo_e_contenuto() {
    let s = Store::open_in_memory().unwrap();
    let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let rossi = s.save_party(&Party { name: "Rossi Arredamenti Srl".into(), vat_number: "06363391001".into(), address: "Via Garibaldi".into(), civic: "12".into(), city: "Roma".into(), ..Default::default() }).unwrap();
    let banco = s.save_party(&Party { name: "Banco Alimentare".into(), city: "Milano".into(), notes: "paga sempre tardi".into(), ..Default::default() }).unwrap();
    let add = |kind: DocKind, p: &Party, date: NaiveDate, price, text: &str, extra: &dyn Fn(&mut Document)| {
        let mut doc = Document { date, party_id: Some(p.id), party: p.clone(), lines: vec![DocLine { code: "ART1".into(), description: text.into(), qty: dec!(1), unit_price: price, vat: v.clone(), ..Default::default() }], ..Document::new(kind) };
        extra(&mut doc);
        let id = s.save_document(&doc).unwrap().id;
        s.issue_document(id).unwrap()
    };
    let none = |_: &mut Document| {};
    add(DocKind::Invoice, &rossi, d(1, 10), dec!(100), "Scrivania 160x80 rovere", &none);
    add(DocKind::Invoice, &rossi, d(2, 12), dec!(228), "Sedia \"Comfort\" 3 pezzi", &|x| {
        x.related = vec![RelatedDoc { kind: "ORDINE".into(), number: "0077".into(), cig: "Z1A2B3C4D5".into(), ..Default::default() }];
        x.lines[0].lot = "L-2026".into();
    });
    add(DocKind::Invoice, &banco, d(2, 12), dec!(50.5), "Caffè", &|x| x.internal_notes = "Consegnare al piano".into());
    add(DocKind::DeliveryNote, &rossi, d(3, 3), dec!(10), "Merce", &none);
    add(DocKind::PurchaseInvoice, &banco, d(3, 4), dec!(10), "Merce", &|x| x.external_number = "2026/0045".into());
    add(DocKind::Quote, &rossi, d(12, 27), dec!(1500), "Cucina", &none);
    let find = |t: &str| s.documents(&DocFilter { search: t.into(), ..Default::default() }).unwrap().iter().map(|x| format!("{} {}", x.kind.code(), x.number.unwrap_or(0))).collect::<Vec<_>>();
    // i nomi dei campi non sono testo dei documenti
    for t in ["gross", "ross_", "exact", "party", "null", "true", "customer", "part", "draft", "description", "paga sempre"] {
        assert!(find(t).is_empty(), "{}: {:?}", t, find(t));
    }
    // tipo e numero
    assert_eq!(find("fattura 3"), ["FAT 3"]);
    assert_eq!(find("Fattura n. 1 del 10/01/2026"), ["FAT 1"]);
    assert_eq!(find("2").len(), 1);
    assert_eq!(find("fatture rossi"), ["FAT 2", "FAT 1"]);
    assert_eq!(find("ddt"), ["DDT 1"]);
    assert_eq!(find("bolla rossi"), ["DDT 1"]);
    assert_eq!(find("preventivi"), ["PRV 1"]);
    assert_eq!(find("fatture 2026").len(), 4);
    assert_eq!(find("3/2026"), ["FAT 3"]);
    assert!(find("fattura 9").is_empty());
    // "banco" è un cliente, non tutte le vendite al banco
    assert_eq!(find("banco alimentare"), ["FAQ 1", "FAT 3"]);
    // date e importi: totale, prezzo della riga, rata
    assert_eq!(find("12/02/2026"), ["FAT 3", "FAT 2"]);
    assert_eq!(find("12/2 rossi"), ["FAT 2"]);
    assert_eq!(find("278,16"), ["FAT 2"]);
    assert_eq!(find("€ 278.16"), ["FAT 2"]);
    assert_eq!(find("1.830,00"), ["PRV 1"]);
    assert_eq!(find("1500"), ["PRV 1"]);
    // numeri di altri: fattura del fornitore, ordine del cliente, CIG, lotto
    assert_eq!(find("45"), ["FAQ 1"]);
    assert_eq!(find("2026/0045"), ["FAQ 1"]);
    assert_eq!(find("77"), ["FAT 2"]);
    assert_eq!(find("z1a2b3"), ["FAT 2"]);
    assert_eq!(find("l-2026"), ["FAT 2"]);
    // testi: in qualunque ordine, con le virgolette e gli accenti
    assert_eq!(find("rovere scrivania"), ["FAT 1"]);
    assert_eq!(find("sedia comfort"), ["FAT 2"]);
    assert_eq!(find("caffe piano"), ["FAT 3"]);
    assert_eq!(find("art1 milano"), ["FAQ 1", "FAT 3"]);
    // nessun documento 160: allora il numero vale anche dentro la descrizione
    assert_eq!(find("scrivania 160"), ["FAT 1"]);
    // con gli altri filtri e il limite
    let f = DocFilter { search: "rossi".into(), kinds: vec![DocKind::Invoice], limit: Some(1), ..Default::default() };
    assert_eq!(s.documents(&f).unwrap().len(), 1);
}

#[test]
fn fatture_elettroniche_e_carte() {
    let s = Store::open_in_memory().unwrap();
    let anna = s.save_party(&Party { name: "Anna Neri".into(), ..Default::default() }).unwrap();
    s.save_card(&Card { code: "FID-1".into(), party_id: Some(anna.id), active: true, ..Default::default() }).unwrap();
    s.save_card(&Card { code: "GIFT-2".into(), holder: "Laura".into(), note: "Natale".into(), active: true, ..Default::default() }).unwrap();
    let cards = |t: &str| s.cards(None, t).unwrap().iter().map(|c| c.code.clone()).collect::<Vec<_>>();
    assert_eq!(cards("neri anna"), ["FID-1"]);
    assert_eq!(cards("natale laura"), ["GIFT-2"]);
    assert_eq!(cards("fid-1"), ["FID-1"]);
    assert!(cards("party").is_empty() && cards("active").is_empty());
    assert_eq!(cards("").len(), 2);
    for (n, (number, who)) in [("12", "Alfa Srl"), ("120", "Beta Srl"), ("FT 3/2026", "Gamma S.p.A.")].iter().enumerate() {
        s.conn()
            .execute(
                "INSERT INTO einvoices (direction, file_name, status, hash, party_name, party_vat, doc_number, doc_date, xml, created_at, updated_at) VALUES ('IN', ?1, 'RICEVUTA', ?1, ?2, '01234567897', ?3, '2026-12-01', '', '', '')",
                rusqlite::params![format!("IT01234567897_0012{}.xml", n), who, number],
            )
            .unwrap();
    }
    let inv = |t: &str| s.einvoices(Direction::In, t, None).unwrap().iter().map(|e| e.party_name.clone()).collect::<Vec<_>>();
    assert_eq!(inv("12"), ["Alfa Srl"]);
    assert_eq!(inv("beta"), ["Beta Srl"]);
    assert_eq!(inv("gamma spa 3"), ["Gamma S.p.A."]);
    assert_eq!(inv("01234567897").len(), 3);
    assert_eq!(inv("").len(), 3);
}
