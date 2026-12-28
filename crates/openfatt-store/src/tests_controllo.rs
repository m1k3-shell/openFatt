//! Prove del controllo generale dell'archivio: un archivio in ordine non ha segnalazioni, e
//! ogni tipo di problema si trova una volta sola.

use std::time::Duration;

use chrono::NaiveDate;
use openfatt_core::dec;
use openfatt_core::model::*;
use rust_decimal::Decimal;

use super::*;

fn d(m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, dd).unwrap()
}

/// Il giorno del controllo.
fn today() -> NaiveDate {
    d(12, 27)
}

struct Bench {
    s: Store,
    customer: Party,
    supplier: Party,
    v: VatRef,
}

fn bench() -> Bench {
    let s = Store::open_in_memory().unwrap();
    s.set_company(&Company { name: "Azienda Srl".into(), vat_country: "IT".into(), vat_number: "06363391001".into(), regime_fiscale: "RF01".into(), address: "Via X 1".into(), zip: "00100".into(), city: "Roma".into(), province: "RM".into(), country: "IT".into(), ..Default::default() }).unwrap();
    let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let customer = s.save_party(&Party { name: "Cliente Spa".into(), vat_number: "12345678903".into(), address: "Via Y 2".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), sdi_code: "ABCDEFG".into(), ..Default::default() }).unwrap();
    let supplier = s.save_party(&Party { role: PartyRole::Supplier, name: "Fornitore Srl".into(), vat_number: "01234567897".into(), ..Default::default() }).unwrap();
    Bench { s, customer, supplier, v }
}

impl Bench {
    fn line(&self, price: Decimal) -> DocLine {
        DocLine { description: "Merce".into(), qty: dec!(1), unit: "pz".into(), unit_price: price, vat: self.v.clone(), ..Default::default() }
    }

    fn draft(&self, kind: DocKind, p: &Party, date: NaiveDate, external: &str) -> Document {
        self.s.save_document(&Document { date, party_id: Some(p.id), party: p.clone(), external_number: external.into(), lines: vec![self.line(dec!(100))], ..Document::new(kind) }).unwrap()
    }

    fn issued(&self, kind: DocKind, p: &Party, date: NaiveDate, external: &str) -> Document {
        let doc = self.draft(kind, p, date, external);
        self.s.issue_document(doc.id).unwrap()
    }

    /// Fattura emessa e consegnata dallo SdI.
    fn sent(&self, date: NaiveDate) -> Document {
        let doc = self.issued(DocKind::Invoice, &self.customer, date, "");
        self.send(&doc);
        doc
    }

    fn send(&self, doc: &Document) {
        let totals = openfatt_core::calc::compute(doc).unwrap();
        let g = openfatt_fatturapa::generate(&self.s.company().unwrap(), doc, &totals, &openfatt_fatturapa::BuildOptions { progressivo: doc.id.to_string(), ..Default::default() }).unwrap();
        let e = self.s.create_outgoing_einvoice(doc, &format!("IT06363391001_{:05}.xml", doc.id), &g.xml, &g.fattura).unwrap();
        self.sql(&format!("UPDATE einvoices SET status = 'CONSEGNATA' WHERE id = {}", e.id));
    }

    fn sql(&self, q: &str) {
        assert!(self.s.conn().execute(q, []).unwrap() > 0, "{}", q);
    }

    /// Le segnalazioni, un passo alla volta e senza un limite di tempo: devono essere le stesse.
    fn check(&self) -> Vec<(Check, Vec<Finding>)> {
        let run = |budget: Duration| {
            let mut job = Checkup::new(today());
            let mut steps = 0;
            while !job.finished() {
                self.s.checkup_slice(&mut job, budget);
                steps += 1;
                assert!(steps < 1000);
            }
            assert_eq!(job.outcomes().iter().map(|o| o.check).collect::<Vec<_>>(), Check::ALL);
            job.outcomes().to_vec()
        };
        let slow = run(Duration::ZERO);
        assert_eq!(slow, run(Duration::from_secs(60)));
        for o in &slow {
            assert_eq!(o.error, "", "{:?}", o.check);
        }
        slow.into_iter().filter(|o| !o.found.is_empty()).map(|o| (o.check, o.found)).collect()
    }

    /// L'unica cosa trovata: di quel controllo, con quel testo.
    #[track_caller]
    fn only(&self, check: Check, part: &str, target: Target) {
        let all = self.check();
        assert!(all.len() == 1 && all[0].0 == check && all[0].1.len() == 1, "{:?}", all);
        assert!(all[0].1[0].text.contains(part) && all[0].1[0].target == target, "{:?}", all);
    }
}

#[test]
fn archivio_in_ordine() {
    let b = bench();
    let before = b.s.generation();
    assert_eq!(b.check(), []);
    // archivio appena creato, senza dati dell'azienda
    assert_eq!(Bench { s: Store::open_in_memory().unwrap(), ..bench() }.check(), []);

    // vendite, DDT fatturati, incassi, acquisti, banco e magazzino: niente da segnalare
    b.sent(d(1, 10));
    let ddt = b.issued(DocKind::DeliveryNote, &b.customer, d(2, 5), "");
    let inv = b.s.transform_on(&[ddt.id], DocKind::Invoice, d(2, 28)).unwrap();
    let inv = b.s.issue_document(inv.id).unwrap();
    b.send(&inv);
    let due = b.s.dues_of_document(inv.id).unwrap().remove(0);
    b.s.register_payment(&NewPayment { date: d(3, 1), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: vec![Allocation { due_id: due.id, amount: dec!(50), writeoff: false }] }).unwrap();
    b.issued(DocKind::PurchaseInvoice, &b.supplier, d(3, 3), "77/A");
    b.issued(DocKind::PurchaseInvoice, &b.supplier, d(3, 9), "78/A");
    b.issued(DocKind::PurchaseCreditNote, &b.supplier, d(3, 9), "77/A");
    let p = b.s.save_product(&Product { code: "A1".into(), description: "Vite".into(), price: dec!(2), cost: dec!(1), manage_stock: true, barcode: "8001234567897".into(), ..Default::default() }).unwrap();
    let mut load = b.draft(DocKind::GoodsReceipt, &b.supplier, d(3, 9), "5");
    load.lines[0].product_id = Some(p.id);
    let load = b.s.save_document(&load).unwrap();
    b.s.issue_document(load.id).unwrap();
    // la stessa azienda, cliente e fornitore con due schede; un preventivo saltato non conta
    b.s.save_party(&Party { role: PartyRole::Supplier, ..Party { id: 0, code: String::new(), version: 0, ..b.customer.clone() } }).unwrap();
    // consegna di questo mese e fattura di pochi giorni fa: c'è ancora tempo
    b.issued(DocKind::DeliveryNote, &b.customer, d(12, 3), "");
    b.issued(DocKind::Invoice, &b.customer, d(12, 20), "");
    b.draft(DocKind::Invoice, &b.customer, d(12, 20), "");
    assert_eq!(b.check(), []);
    // il controllo non scrive niente
    let after = b.s.generation();
    b.check();
    assert!(after > before && b.s.generation() == after);
}

#[test]
fn numerazione_e_termini() {
    let b = bench();
    let list: Vec<Document> = [d(1, 10), d(2, 10), d(3, 10), d(4, 10), d(5, 10)].into_iter().map(|x| b.sent(x)).collect();
    b.sql(&format!("DELETE FROM documents WHERE id = {}", list[1].id));
    b.only(Check::Numbering, "2026: manca il numero 2", Target::Nothing);
    b.sql(&format!("DELETE FROM documents WHERE id = {}", list[2].id));
    b.only(Check::Numbering, "2026: mancano i numeri 2-3", Target::Nothing);
    // il numero 5 con una data prima del 4
    let b = bench();
    let list: Vec<Document> = [d(1, 10), d(2, 10)].into_iter().map(|x| b.sent(x)).collect();
    b.sql(&format!("UPDATE documents SET date = '2026-01-02' WHERE id = {}", list[1].id));
    b.only(Check::Numbering, "Fattura 2 del 02/01/2026: ha una data precedente al numero 1, che è del 10/01/2026", Target::Document(list[1].id));

    // fattura senza file, e fattura con il file mai inviato
    let b = bench();
    let old = b.issued(DocKind::Invoice, &b.customer, d(11, 10), "");
    b.only(Check::NotSent, "mai stata creata, andava inviata entro il 22/11/2026", Target::Document(old.id));
    b.send(&old);
    b.sql("UPDATE einvoices SET status = 'DA_INVIARE'");
    b.only(Check::NotSent, "da inviare entro il 22/11/2026", Target::Document(old.id));
    // scartata da poco: ci sono cinque giorni, e la pagina iniziale lo dice già
    b.sql("UPDATE einvoices SET status = 'SCARTATA', sent_at = '2026-12-24 10:00:00'");
    assert_eq!(b.check(), []);
    b.sql("UPDATE einvoices SET sent_at = '2026-12-10 10:00:00'");
    b.only(Check::NotSent, "scartata, da correggere", Target::Document(old.id));

    // DDT di ottobre: andava fatturato entro il 15 novembre; il conto visione no
    let b = bench();
    let ddt = b.issued(DocKind::DeliveryNote, &b.customer, d(10, 5), "");
    let mut other = b.draft(DocKind::DeliveryNote, &b.customer, d(10, 6), "");
    other.transport.as_mut().unwrap().reason = "Conto visione".into();
    let other = b.s.save_document(&other).unwrap();
    b.s.issue_document(other.id).unwrap();
    b.only(Check::Deliveries, "DDT 1 del 05/10/2026 a Cliente Spa: 100,00 € + IVA", Target::Document(ddt.id));

    // bozza ferma da mesi
    let b = bench();
    let draft = b.draft(DocKind::Invoice, &b.customer, d(8, 1), "");
    b.sql("UPDATE documents SET updated_at = '2026-08-01 10:00:00', created_at = '2026-08-01 10:00:00'");
    b.only(Check::Drafts, "Fattura del 01/08/2026 di Cliente Spa, 122,00 €", Target::Document(draft.id));
}

#[test]
fn totali_scadenze_e_acquisti() {
    // il totale della fattura elettronica non è quello del documento
    let b = bench();
    let inv = b.sent(d(6, 1));
    b.sql("UPDATE einvoices SET total = '100'");
    b.only(Check::Totals, "totale 122,00 €, ma nella fattura elettronica IT06363391001", Target::Document(inv.id));
    b.sql("UPDATE einvoices SET total = '122'");
    assert_eq!(b.check(), []);
    b.sql("UPDATE documents SET total = '121.90'");
    b.sql("UPDATE einvoices SET total = '121.90'");
    b.only(Check::Totals, "totale salvato 121,90 €, ricalcolato oggi 122,00 €", Target::Document(inv.id));

    // fattura alla PA con l'IVA da incassare
    let b = bench();
    let pa = b.s.save_party(&Party { name: "Comune".into(), tax_code: "00337870406".into(), is_pa: true, sdi_code: "UFY9MH".into(), address: "Piazza 1".into(), zip: "47521".into(), city: "Cesena".into(), province: "FC".into(), ..Default::default() }).unwrap();
    let inv = b.issued(DocKind::Invoice, &pa, d(12, 20), "");
    let split = inv.vat_liability == "S";
    if split {
        assert_eq!(b.check(), []);
    } else {
        b.only(Check::Split, "di Comune: IVA 22,00 €", Target::Document(inv.id));
    }

    // scadenze
    let b = bench();
    let inv = b.sent(d(6, 1));
    let on = Target::Document(inv.id);
    b.sql("UPDATE due_dates SET amount = '100'");
    b.only(Check::Dues, "le scadenze fanno 100,00 €, il documento 122,00 €", on);
    b.sql("UPDATE due_dates SET amount = '122', paid = '130'");
    b.only(Check::Dues, "risultano pagati 8,00 € più del dovuto", on);
    b.sql("UPDATE due_dates SET paid = '0'");
    let due = b.s.dues_of_document(inv.id).unwrap().remove(0);
    b.s.register_payment(&NewPayment { date: d(7, 1), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: vec![Allocation { due_id: due.id, amount: dec!(122), writeoff: false }] }).unwrap();
    assert_eq!(b.check(), []);
    b.sql("UPDATE due_dates SET paid = '22'");
    b.only(Check::Dues, "100,00 € di pagamenti registrati che la scadenza non conta", on);
    b.s.conn().execute("DELETE FROM payment_allocations", []).unwrap();
    b.sql("DELETE FROM due_dates");
    b.only(Check::Dues, "122,00 € senza scadenze", on);

    // lo stesso acquisto due volte, con il numero scritto in un altro modo
    let b = bench();
    b.issued(DocKind::PurchaseInvoice, &b.supplier, d(3, 3), "77/A");
    let second = b.issued(DocKind::PurchaseInvoice, &b.supplier, d(3, 3), "n. 77A");
    b.only(Check::Purchases, "Fornitore Srl n. n. 77A: protocollo 1 del 03/03/2026 (122,00 €) e protocollo 2", Target::Document(second.id));
    b.s.cancel_document(second.id).unwrap();
    assert_eq!(b.check(), []);
}

#[test]
fn ricevute_banco_e_anagrafiche() {
    // acquisto sparito da un archivio di una versione precedente: la fattura è rimasta registrata
    let b = bench();
    let xml = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../specs/esempi/IT01234567890_FPR01.xml")).unwrap();
    let f = openfatt_fatturapa::parse_bytes(&xml).unwrap();
    let id = b.s.import_incoming_at("IT01234567890_FPR01.xml", &xml, None, &f, "1", None).unwrap().unwrap();
    b.sql("UPDATE einvoices SET status = 'REGISTRATA', doc_date = '2026-03-03'");
    b.only(Check::Incoming, "del 03/03/2026", Target::EInvoice(id));
    // si riporta fra quelle da registrare, si registra, e allora non si può più riportare
    b.s.mark_incoming_received(id).unwrap();
    assert_eq!(b.s.einvoice(id).unwrap().status, EInvoiceStatus::Received);
    b.s.mark_incoming_registered(id).unwrap();
    assert_eq!(b.check(), []);
    b.s.mark_incoming_received(id).unwrap();
    b.s.register_incoming(id).unwrap();
    assert!(b.s.mark_incoming_received(id).is_err());

    // vendita al banco senza scontrino
    let b = bench();
    let sale = b.s.save_document(&Document { date: d(12, 1), lines: vec![b.line(dec!(10))], retail: Some(RetailInfo { rt_uncertain: true, ..Default::default() }), ..Document::new(DocKind::RetailSale) }).unwrap();
    b.sql("UPDATE documents SET status = 'EMESSO', number = 7");
    b.only(Check::Till, "7 del 01/12/2026: 12,20 €, esito incerto", Target::Document(sale.id));
    b.sql("UPDATE documents SET data = json_set(data, '$.retail.rt_status', 'Printed')");
    assert_eq!(b.check(), []);

    // dati sbagliati, schede doppie
    let b = bench();
    let bad = b.s.save_party(&Party { name: "Bianchi".into(), tax_code: "BNCMRA80A01H501X".into(), iban: "IT00X".into(), ..Default::default() }).unwrap();
    b.only(Check::Parties, "Bianchi: Codice fiscale non valido, IBAN non valido", Target::Party(bad.id));
    b.s.save_party(&Party { active: false, ..bad }).unwrap();
    assert_eq!(b.check(), []);
    // "IT" davanti alla partita IVA non conta, e non resta nella scheda
    let twin = b.s.save_party(&Party { id: 0, code: String::new(), version: 0, name: "Cliente S.p.A.".into(), vat_number: "it 12345678903".into(), ..b.customer.clone() }).unwrap();
    assert_eq!(twin.vat_number, "12345678903");
    b.only(Check::Twins, "IT 12345678903: Cliente S.p.A. (C00003), Cliente Spa (C00001)", Target::Party(twin.id));

    // ente importato come azienda, e poi una scheda per ogni suo ufficio
    let b = bench();
    let office = |code: &str, is_pa: bool| b.s.save_party(&Party { name: format!("Comune, ufficio {}", code), tax_code: "00337870406".into(), sdi_code: code.into(), is_pa, ..Default::default() }).unwrap();
    let first = office("UFABCD", false);
    b.only(Check::Parties, "Comune, ufficio UFABCD: Codice destinatario di 6 caratteri: se è un ente pubblico spuntare Pubblica Amministrazione, altrimenti ne serve uno di 7", Target::Party(first.id));
    b.s.save_party(&Party { is_pa: true, ..first }).unwrap();
    office("UFEFGH", true);
    assert_eq!(b.check(), []);
    // lo stesso ufficio due volte invece è un doppione
    let twin = office("UFEFGH", true);
    b.only(Check::Twins, "00337870406: Comune, ufficio UFABCD (C00002), Comune, ufficio UFEFGH (C00003), Comune, ufficio UFEFGH (C00004)", Target::Party(twin.id));
    // un codice estero o di sei cifre non fa pensare a un ente
    for (country, code) in [("DE", "UFABCD"), ("IT", "123456")] {
        assert_eq!(wrong_data(&Party { country: country.into(), sdi_code: code.into(), ..Default::default() }), ["Codice destinatario di 7 caratteri"]);
    }

    // dati dell'azienda
    let b = bench();
    b.s.set_company(&Company { iban: "IT60X0542811101000000123457".into(), city: String::new(), ..b.s.company().unwrap() }).unwrap();
    let all = b.check();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].1.iter().map(|f| f.text.as_str()).collect::<Vec<_>>(), ["IBAN non valido: IT60X0542811101000000123457", "Manca il comune della sede"]);
}

#[test]
fn articoli_date_e_dati_illeggibili() {
    let b = bench();
    let product = |code: &str, price: Decimal, cost: Decimal, barcode: &str| b.s.save_product(&Product { code: code.into(), description: "Vite".into(), unit: "pz".into(), price, cost, barcode: barcode.into(), manage_stock: true, ..Default::default() }).unwrap();
    let a = product("A1", dec!(1), dec!(1.50), "8001234567897");
    b.only(Check::Prices, "A1 Vite: prezzo 1,00 €, costo 1,50 €", Target::Product(a.id));
    b.s.save_product(&Product { cost: dec!(0.5), ..a.clone() }).unwrap();
    let c = product("A2", dec!(1), dec!(0), "");
    b.sql(&format!("UPDATE products SET barcode = '8001234567897' WHERE id = {}", c.id));
    b.only(Check::Barcodes, "8001234567897: A1, A2", Target::Product(c.id));
    b.sql(&format!("UPDATE products SET barcode = '' WHERE id = {}", c.id));
    // uscita più merce di quella entrata
    let mut out = b.draft(DocKind::DeliveryNote, &b.customer, d(12, 10), "");
    (out.lines[0].product_id, out.lines[0].qty) = (Some(c.id), dec!(2.5));
    let out = b.s.save_document(&out).unwrap();
    b.s.issue_document(out.id).unwrap();
    b.only(Check::Stock, "A2 Vite: -2,5 pz", Target::Product(c.id));
    b.s.cancel_document(out.id).unwrap();

    // anno scritto male
    let q = b.draft(DocKind::Quote, &b.customer, NaiveDate::from_ymd_opt(2062, 1, 5).unwrap(), "");
    b.only(Check::Dates, "Preventivo 1 di Cliente Spa: ha la data 05/01/2062", Target::Document(q.id));
    b.s.delete_document(q.id).unwrap();

    // impostazioni che non si leggevano
    b.s.conn().execute("INSERT INTO settings(key, value) VALUES ('vat', '{rotto') ON CONFLICT(key) DO UPDATE SET value = excluded.value", []).unwrap();
    let _ = b.s.vat_settings();
    b.only(Check::Settings, "IVA", Target::Settings);

    // una scheda rovinata: gli altri controlli che la leggono lo dicono, senza fermare tutto
    b.sql(&format!("UPDATE parties SET data = '{{rotto' WHERE id = {}", b.supplier.id));
    let mut job = Checkup::new(today());
    while !job.finished() {
        b.s.checkup_slice(&mut job, Duration::from_secs(1));
    }
    let by = |c: Check| job.outcomes().iter().find(|o| o.check == c).unwrap();
    assert!(by(Check::Records).found.len() == 1 && by(Check::Records).found[0].text.contains("Cliente o fornitore «Fornitore Srl»"));
    assert!(!by(Check::Parties).error.is_empty() && by(Check::Numbering).error.is_empty());
    let text = job.text();
    assert!(text.starts_with("Controllo dell'archivio del 27/12/2026") && text.contains("Dati che non si riescono a leggere (1)") && text.contains("controllo non riuscito"), "{}", text);
}
