//! Test basati sulle fixture F-xx della specifica di lavoro (SPECIFICA_EQUIVALENTE.md §8).

use chrono::NaiveDate;
use openfatt_core::dec;
use openfatt_core::model::*;

use super::*;

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn setup() -> (Store, Party, Product, VatRef) {
    let s = Store::open_in_memory().unwrap();
    let c = s
        .save_party(&Party { name: "Cliente Uno S.r.l.".into(), vat_number: "12345678903".into(), address: "Via Roma 1".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), sdi_code: "ABCDEFG".into(), ..Default::default() })
        .unwrap();
    let v = s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap();
    let p = s.save_product(&Product { code: "A1".into(), description: "Articolo uno".into(), price: dec!(10), vat_id: Some(v.id), cost: dec!(6), ..Default::default() }).unwrap();
    (s, c, p, VatRef::from_code(&v))
}

fn line(p: &Product, qty: rust_decimal::Decimal, vat: &VatRef) -> DocLine {
    DocLine { product_id: Some(p.id), code: p.code.clone(), description: p.description.clone(), qty, unit_price: p.price, vat: vat.clone(), ..Default::default() }
}

fn new_doc(s: &Store, kind: DocKind, party: &Party, date: NaiveDate, lines: Vec<DocLine>) -> Document {
    let mut doc = Document::new(kind);
    doc.date = date;
    doc.party_id = Some(party.id);
    doc.lines = lines;
    s.save_document(&doc).unwrap()
}

#[test]
fn numbering_is_progressive_and_chronological() {
    let (s, c, p, v) = setup();
    let a = new_doc(&s, DocKind::Invoice, &c, d(2026, 1, 10), vec![line(&p, dec!(1), &v)]);
    let a = s.issue_document(a.id).unwrap();
    assert_eq!(a.number, Some(1));
    // la nota di credito condivide il registro vendite
    let nc = new_doc(&s, DocKind::CreditNote, &c, d(2026, 1, 11), vec![line(&p, dec!(1), &v)]);
    assert_eq!(s.issue_document(nc.id).unwrap().number, Some(2));
    // data anteriore all'ultima emessa: rifiutata
    let b = new_doc(&s, DocKind::Invoice, &c, d(2026, 1, 5), vec![line(&p, dec!(1), &v)]);
    assert!(matches!(s.issue_document(b.id), Err(StoreError::Invalid(_))));
    // un DDT ha un registro proprio
    let ddt = new_doc(&s, DocKind::DeliveryNote, &c, d(2026, 1, 1), vec![line(&p, dec!(1), &v)]);
    assert_eq!(s.issue_document(ddt.id).unwrap().number, Some(1));
    // nuovo anno: si riparte da 1
    let n = new_doc(&s, DocKind::Invoice, &c, d(2027, 1, 2), vec![line(&p, dec!(1), &v)]);
    assert_eq!(s.issue_document(n.id).unwrap().number, Some(1));
}

#[test]
fn f02_two_ddt_grouped_into_invoice_without_second_unload() {
    let (s, c, p, v) = setup();
    s.add_manual_stock_move(&StockMove { product_id: p.id, qty: dec!(10), reason: "Carico iniziale".into(), date: d(2026, 1, 1), ..Default::default() }).unwrap();
    let d1 = new_doc(&s, DocKind::DeliveryNote, &c, d(2026, 2, 1), vec![line(&p, dec!(2), &v)]);
    let d1 = s.issue_document(d1.id).unwrap();
    let d2 = new_doc(&s, DocKind::DeliveryNote, &c, d(2026, 2, 10), vec![line(&p, dec!(3), &v)]);
    let d2 = s.issue_document(d2.id).unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(5));

    let inv = s.transform(&[d1.id, d2.id], DocKind::Invoice).unwrap();
    assert_eq!(inv.fe_type, "TD24");
    let qty: rust_decimal::Decimal = inv.lines.iter().filter(|l| l.kind == LineKind::Item).map(|l| l.qty).sum();
    assert_eq!(qty, dec!(5));
    let mut inv = inv;
    inv.date = d(2026, 2, 28);
    let inv = s.save_document(&inv).unwrap();
    let inv = s.issue_document(inv.id).unwrap();
    // nessun secondo scarico
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(5));
    let ddts = s.ddt_sources(&inv).unwrap();
    assert_eq!(ddts.len(), 2);
    // i DDT risultano evasi: una seconda fatturazione non ha righe
    assert!(s.transform(&[d1.id], DocKind::Invoice).is_err());
}

#[test]
fn f03_partial_fulfillment() {
    let (s, c, p, v) = setup();
    let ord = new_doc(&s, DocKind::CustomerOrder, &c, d(2026, 3, 1), vec![line(&p, dec!(10), &v)]);
    let ord = s.issue_document(ord.id).unwrap();
    let mut ddt1 = s.transform(&[ord.id], DocKind::DeliveryNote).unwrap();
    ddt1.lines[0].qty = dec!(4);
    let ddt1 = s.save_document(&ddt1).unwrap();
    s.issue_document(ddt1.id).unwrap();
    assert_eq!(s.fulfilled_qty(ord.lines[0].id).unwrap(), dec!(4));
    assert_eq!(s.fulfillment_state(&ord).unwrap(), (false, true));
    let ddt2 = s.transform(&[ord.id], DocKind::DeliveryNote).unwrap();
    assert_eq!(ddt2.lines[0].qty, dec!(6));
    s.issue_document(ddt2.id).unwrap();
    assert_eq!(s.fulfillment_state(&ord).unwrap(), (true, false));
    // l'ordine evaso non è più in impegno
    let report = s.stock_report("", None).unwrap();
    assert_eq!(report[0].ordered_by_customers, dec!(0));
}

#[test]
fn f04_f05_payments_and_writeoff() {
    let (s, c, _p, v) = setup();
    let pay = s.payment_methods().unwrap().into_iter().find(|p| p.name.starts_with("RiBa")).unwrap();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = d(2026, 1, 15);
    doc.party_id = Some(c.id);
    doc.payment_id = Some(pay.id);
    doc.lines.push(DocLine { description: "Servizio".into(), qty: dec!(1), unit_price: dec!(81.97), vat: v.clone(), ..Default::default() });
    let doc = s.save_document(&doc).unwrap();
    let doc = s.issue_document(doc.id).unwrap();
    assert_eq!(doc.due_dates.len(), 2);
    let total: rust_decimal::Decimal = doc.due_dates.iter().map(|x| x.amount).sum();
    assert_eq!(total, dec!(100.00)); // 81,97 + 18,03
    // F-04: incasso 30 sulla prima rata, poi il saldo
    let first = &doc.due_dates[0];
    s.pay_due(first.id, d(2026, 2, 28), dec!(30), "Banca", false).unwrap();
    s.pay_due(first.id, d(2026, 3, 2), first.amount - dec!(30), "Banca", false).unwrap();
    // F-05: seconda rata incassata con 1 euro di abbuono
    let second = &doc.due_dates[1];
    s.pay_due(second.id, d(2026, 3, 31), second.amount - dec!(1), "Banca", true).unwrap();
    let open = s.due_list(true, None).unwrap();
    assert!(open.is_empty());
    let cash: rust_decimal::Decimal = s.cash_entries(None, None, Some("Banca")).unwrap().iter().map(|e| e.amount).sum();
    assert_eq!(cash, dec!(99.00));
    let row = s.due_list(false, None).unwrap().into_iter().find(|r| r.id == second.id).unwrap();
    assert_eq!(row.writeoff, dec!(1.00));
    // documento con pagamenti: non modificabile
    assert!(s.save_document(&s.document(doc.id).unwrap()).is_err());
    // eccedenza rifiutata
    assert!(s.pay_due(first.id, d(2026, 4, 1), dec!(1), "Banca", false).is_err());
}

#[test]
fn f11_duplicate_notification_is_ignored() {
    let (s, c, p, v) = setup();
    let mut company = Company { name: "Azienda".into(), vat_number: "06363391001".into(), address: "Via X".into(), zip: "00100".into(), city: "Roma".into(), province: "RM".into(), ..Default::default() };
    company.regime_fiscale = "RF01".into();
    s.set_company(&company).unwrap();
    let doc = new_doc(&s, DocKind::Invoice, &c, d(2026, 5, 1), vec![line(&p, dec!(1), &v)]);
    let doc = s.issue_document(doc.id).unwrap();
    let t = openfatt_core::calc::compute(&doc).unwrap();
    let g = openfatt_fatturapa::generate(&company, &doc, &t, &openfatt_fatturapa::BuildOptions { progressivo: "00001".into(), ..Default::default() }).unwrap();
    assert!(g.is_sendable(), "{:?}", g.issues);
    assert_eq!(s.documents_without_einvoice().unwrap(), [doc.id], "manca il file");
    let e = s.create_outgoing_einvoice(&doc, "IT06363391001_00001.xml", &g.xml, &g.fattura).unwrap();
    // con il file pronto la fattura è fra quelle da inviare, non fra quelle da generare
    assert_eq!((s.documents_without_einvoice().unwrap().len(), s.einvoice_count(Direction::Out, EInvoiceStatus::ToSend).unwrap()), (0, 1));
    s.mark_einvoice_sent(e.id, "PEC").unwrap();
    // il documento trasmesso non è più modificabile
    assert!(s.document_lock_reason(doc.id).unwrap().is_some());
    let rc = r#"<?xml version="1.0"?><types:RicevutaConsegna xmlns:types="http://www.fatturapa.gov.it/sdi/messaggi/v1.0" versione="1.0">
      <IdentificativoSdI>999</IdentificativoSdI><NomeFile>IT06363391001_00001.xml</NomeFile>
      <DataOraRicezione>2026-05-01T10:00:00Z</DataOraRicezione><DataOraConsegna>2026-05-01T10:05:00Z</DataOraConsegna>
      <MessageId>1</MessageId></types:RicevutaConsegna>"#
        .replace("2026-05-01", &now().format("%Y-%m-%d").to_string());
    let n = openfatt_fatturapa::notify::parse_notification(&rc).unwrap();
    assert_eq!(s.apply_notification("IT06363391001_00001_RC_001.xml", &n, rc.as_bytes()).unwrap(), Some(e.id));
    assert_eq!(s.apply_notification("IT06363391001_00001_RC_001.xml", &n, rc.as_bytes()).unwrap(), None);
    let e = s.einvoice(e.id).unwrap();
    assert_eq!(e.status, EInvoiceStatus::Delivered);
    assert_eq!(e.sdi_id, "999");
    assert_eq!(s.einvoice_events(e.id).unwrap().len(), 1);
    // scarto falso con un altro IdentificativoSdI: lo SdI ne dà uno solo per file
    let ns = r#"<?xml version="1.0"?><types:NotificaScarto xmlns:types="http://www.fatturapa.gov.it/sdi/messaggi/v1.0" versione="1.0">
      <IdentificativoSdI>123456</IdentificativoSdI><NomeFile>IT06363391001_00001.xml</NomeFile>
      <DataOraRicezione>2026-05-01T10:00:00Z</DataOraRicezione><ListaErrori><Errore><Codice>00200</Codice><Descrizione>x</Descrizione></Errore></ListaErrori>
      <MessageId>2</MessageId></types:NotificaScarto>"#;
    let n = openfatt_fatturapa::notify::parse_notification(ns).unwrap();
    assert!(s.apply_notification("IT06363391001_00001_NS_001.xml", &n, ns.as_bytes()).is_err());
    assert_eq!(s.einvoice(e.id).unwrap().status, EInvoiceStatus::Delivered);
}

#[test]
fn incoming_invoice_registration() {
    let s = Store::open_in_memory().unwrap();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../specs/esempi/IT01234567890_FPR01.xml");
    let Ok(bytes) = std::fs::read(&path) else { return };
    let (f, xml) = openfatt_fatturapa::read_any(&bytes).unwrap();
    let id = s.import_incoming("IT01234567890_FPR01.xml", &xml, None, &f, "123").unwrap().unwrap();
    // seconda importazione dello stesso file: ignorata
    assert!(s.import_incoming("IT01234567890_FPR01.xml", &xml, None, &f, "123").unwrap().is_none());
    let docs = s.register_incoming(id).unwrap();
    assert_eq!(docs.len(), 1);
    let doc = s.document(docs[0]).unwrap();
    assert_eq!(doc.kind, DocKind::PurchaseInvoice);
    assert_eq!(doc.status, DocStatus::Issued);
    let t = openfatt_core::calc::compute(&doc).unwrap();
    assert_eq!(t.total, openfatt_fatturapa::to_domain::declared_total(&f.bodies[0]));
    assert!(s.party(doc.party_id.unwrap()).unwrap().unwrap().role.is_supplier());
    assert_eq!(s.einvoice(id).unwrap().status, EInvoiceStatus::Registered);
}

#[test]
fn f13_backup_and_reopen() {
    let dir = std::env::temp_dir().join(format!("ga-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("azienda.gadb");
    let bak = dir.join("backup.gadb");
    let _ = std::fs::remove_file(&src);
    {
        let s = Store::open(&src).unwrap();
        s.save_party(&Party { name: "Prova".into(), ..Default::default() }).unwrap();
        s.backup_to(&bak).unwrap();
    }
    let r = Store::open(&bak).unwrap();
    assert_eq!(r.integrity_check().unwrap(), "ok");
    assert_eq!(r.parties(&PartyFilter::default()).unwrap().len(), 1);
    drop(r);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn f17_concurrent_save_conflict() {
    let (s, c, _p, _v) = setup();
    let a = s.party(c.id).unwrap().unwrap();
    let b = a.clone();
    let mut a2 = a.clone();
    a2.city = "Bolzano".into();
    s.save_party(&a2).unwrap();
    let mut b2 = b;
    b2.city = "Verona".into();
    assert!(matches!(s.save_party(&b2), Err(StoreError::Conflict(_))));
    assert_eq!(s.party(c.id).unwrap().unwrap().city, "Bolzano");
}

#[test]
fn f18_cancelled_source_cannot_be_transformed() {
    let (s, c, p, v) = setup();
    let q = new_doc(&s, DocKind::Quote, &c, d(2026, 1, 1), vec![line(&p, dec!(1), &v)]);
    s.cancel_document(q.id).unwrap();
    assert!(s.transform(&[q.id], DocKind::Invoice).is_err());
    // nessun documento creato
    assert_eq!(s.documents(&DocFilter { kinds: vec![DocKind::Invoice], ..Default::default() }).unwrap().len(), 0);
}

#[test]
fn delete_only_last_fiscal_number() {
    let (s, c, p, v) = setup();
    let a = new_doc(&s, DocKind::Invoice, &c, d(2026, 1, 1), vec![line(&p, dec!(1), &v)]);
    s.issue_document(a.id).unwrap();
    let b = new_doc(&s, DocKind::Invoice, &c, d(2026, 1, 2), vec![line(&p, dec!(1), &v)]);
    s.issue_document(b.id).unwrap();
    assert!(s.delete_document(a.id).is_err());
    s.delete_document(b.id).unwrap();
    s.delete_document(a.id).unwrap();
}

#[test]
fn credit_note_from_invoice_restocks() {
    let (s, c, p, v) = setup();
    let inv = new_doc(&s, DocKind::Invoice, &c, d(2026, 1, 1), vec![line(&p, dec!(3), &v)]);
    let inv = s.issue_document(inv.id).unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(-3));
    let nc = s.transform(&[inv.id], DocKind::CreditNote).unwrap();
    assert_eq!(nc.related.iter().filter(|r| r.kind == "FATTURA").count(), 1);
    s.issue_document(nc.id).unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(0));
}

#[test]
fn rollback_on_failure_leaves_no_partial_data() {
    let (s, c, p, v) = setup();
    let a = new_doc(&s, DocKind::Invoice, &c, d(2026, 1, 10), vec![line(&p, dec!(1), &v)]);
    s.issue_document(a.id).unwrap();
    let mut b = Document::new(DocKind::Invoice);
    b.date = d(2026, 1, 11);
    b.party_id = Some(c.id);
    b.number = Some(1); // numero già usato
    b.lines.push(line(&p, dec!(1), &v));
    let b = s.save_document(&b);
    assert!(b.is_err());
    // nessun movimento di magazzino orfano
    assert_eq!(s.stock_moves(Some(p.id), 100).unwrap().len(), 1);
}

#[test]
fn reminders_group_overdue_dues_and_raise_the_level() {
    let (s, c, _p, v) = setup();
    let mut c = c;
    c.email = "amministrazione@cliente-uno.example".into();
    let c = s.save_party(&c).unwrap();
    let pay = s.payment_methods().unwrap().into_iter().find(|p| p.name.starts_with("RiBa")).unwrap();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = d(2026, 1, 15);
    doc.party_id = Some(c.id);
    doc.payment_id = Some(pay.id);
    doc.lines.push(DocLine { description: "Servizio".into(), qty: dec!(1), unit_price: dec!(81.97), vat: v.clone(), ..Default::default() });
    let doc = s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
    let today = chrono::Local::now().date_naive();
    // entro la tolleranza nulla da sollecitare
    assert!(s.reminder_candidates(d(2026, 3, 2), 5, 7).unwrap().is_empty());
    let list = s.reminder_candidates(today, 5, 7).unwrap();
    assert_eq!(list.len(), 1);
    let r = &list[0];
    assert_eq!((r.dues.len(), r.overdue_total, r.next_level, r.email.as_str()), (2, dec!(100.00), 1, "amministrazione@cliente-uno.example"));
    assert!(r.last_reminder.is_none() && !r.recently_reminded);
    // un invio fallito non conta; uno riuscito alza il livello
    let mut e = MailLogEntry { kind: MailKind::Reminder, party_id: Some(c.id), level: 1, recipients: r.email.clone(), subject: "Promemoria".into(), status: MailStatus::Failed, due_ids: r.dues.iter().map(|d| d.id).collect(), ..Default::default() };
    s.log_mail(&e).unwrap();
    assert_eq!(s.reminder_candidates(today, 5, 7).unwrap()[0].next_level, 1);
    e.status = MailStatus::Sent;
    s.log_mail(&e).unwrap();
    let r = &s.reminder_candidates(today, 5, 7).unwrap()[0];
    assert_eq!(r.next_level, 2);
    assert!(r.recently_reminded);
    assert_eq!(r.last_reminder.map(|x| x.1), Some(1));
    let log = s.mail_log(Some(c.id), None, 10).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].due_ids.len(), 2);
    // incassata la prima rata resta solo la seconda
    s.pay_due(doc.due_dates[0].id, today, doc.due_dates[0].amount, "Banca", false).unwrap();
    let r = &s.reminder_candidates(today, 5, 7).unwrap()[0];
    assert_eq!(r.dues.len(), 1);
    // invio del documento registrato e ritrovato
    s.log_mail(&MailLogEntry { kind: MailKind::Document, party_id: Some(c.id), document_id: Some(doc.id), recipients: "x@y.it".into(), subject: "Fattura".into(), ..Default::default() }).unwrap();
    assert_eq!(s.document_last_mail(doc.id).unwrap().unwrap().recipients, "x@y.it");
}

#[test]
fn bank_batch_lifecycle() {
    let (s, c, _p, v) = setup();
    let pay = s.payment_methods().unwrap().into_iter().find(|p| p.name.starts_with("RiBa")).unwrap();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = d(2026, 1, 15);
    doc.party_id = Some(c.id);
    doc.payment_id = Some(pay.id);
    doc.lines.push(DocLine { description: "Servizio".into(), qty: dec!(1), unit_price: dec!(81.97), vat: v.clone(), ..Default::default() });
    let doc = s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
    // la SDD seminata esiste; nessun bonifico o SDD da presentare
    assert!(s.payment_methods().unwrap().iter().any(|p| p.mp_code == "MP19"));
    assert!(s.bank_pending(BankKind::Sdd).unwrap().is_empty());
    let pending = s.bank_pending(BankKind::Riba).unwrap();
    assert_eq!(pending.len(), 2);
    let items: Vec<_> = pending.iter().map(|d| (d.id, d.residual(), format!("R{}", d.id))).collect();
    let n = s.next_batch_number(BankKind::Riba, 2026).unwrap();
    assert_eq!(n, 1);
    // numero sbagliato rifiutato
    assert!(s.create_batch(BankKind::Riba, 2026, 5, d(2026, 2, 28), "x.txt", "...", &items).is_err());
    let b = s.create_batch(BankKind::Riba, 2026, n, d(2026, 2, 28), "riba.txt", "contenuto", &items).unwrap();
    assert_eq!((b.count, b.total, b.open_items), (2, dec!(100.00), 2));
    assert!(s.bank_pending(BankKind::Riba).unwrap().is_empty());
    assert!(s.due_list(true, None).unwrap().iter().all(|r| r.batch_id == Some(b.id)));
    // la stessa scadenza non entra in una seconda distinta
    assert!(s.create_batch(BankKind::Riba, 2026, 2, d(2026, 2, 28), "y.txt", "...", &items[..1]).is_err());
    // incasso della distinta
    assert_eq!(s.settle_batch(b.id, d(2026, 3, 31), "Banca").unwrap(), 2);
    assert!(s.due_list(true, None).unwrap().is_empty());
    assert_eq!(s.batches(None).unwrap()[0].open_items, 0);
    // annullo impossibile con incassi registrati
    assert!(s.cancel_batch(b.id).is_err());
    // la prima ricevuta torna insoluta: incasso annullato, di nuovo da presentare
    let (_, its) = s.batch(b.id).unwrap();
    s.mark_batch_item_unpaid(its[0].id, "insoluto").unwrap();
    let again = s.bank_pending(BankKind::Riba).unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].id, doc.due_dates[0].id);
    assert_eq!(s.batches(None).unwrap()[0].unpaid_items, 1);
    // nuova distinta con la sola ricevuta insoluta, poi annullata
    let b2 = s.create_batch(BankKind::Riba, 2026, 2, d(2026, 4, 30), "riba2.txt", "...", &[(again[0].id, again[0].residual(), "R".into())]).unwrap();
    assert!(s.bank_pending(BankKind::Riba).unwrap().is_empty());
    s.cancel_batch(b2.id).unwrap();
    assert_eq!(s.bank_pending(BankKind::Riba).unwrap().len(), 1);
    assert_eq!(s.batches(Some(BankKind::Riba)).unwrap().len(), 2);
    // impostazioni
    s.set_bank_settings(&BankSettings { sia: "A1B2C".into(), ..Default::default() }).unwrap();
    assert_eq!(s.bank_settings().unwrap().sia, "A1B2C");
}

#[test]
fn vat_registers_and_liquidation() {
    use openfatt_core::vat::{Period, Periodicity, Register};
    let (s, c, _p, v) = setup();
    let svc = |price| DocLine { description: "Consulenza".into(), qty: dec!(1), unit_price: price, vat: v.clone(), ..Default::default() };
    let issue = |mut doc: Document| s.issue_document(s.save_document(&doc.clone()).map(|d| { doc = d; doc.id }).unwrap()).unwrap();
    let mk = |kind: DocKind, date: NaiveDate, price, f: &dyn Fn(&mut Document)| {
        let mut d = Document::new(kind);
        d.date = date;
        d.party_id = Some(c.id);
        d.lines = vec![svc(price)];
        f(&mut d);
        issue(d)
    };
    // marzo 2026: fattura 1000 + 22%, nota di credito 100, scissione dei pagamenti, IVA differita
    mk(DocKind::Invoice, d(2026, 3, 2), dec!(1000), &|_| {});
    mk(DocKind::CreditNote, d(2026, 3, 5), dec!(100), &|_| {});
    mk(DocKind::Invoice, d(2026, 3, 6), dec!(500), &|d| d.vat_liability = "S".into());
    let def = mk(DocKind::Invoice, d(2026, 3, 9), dec!(200), &|d| d.vat_liability = "D".into());
    // integrazione reverse charge TD17 (servizi da fornitore estero) e un'autofattura fuori liquidazione
    mk(DocKind::SelfInvoice, d(2026, 3, 10), dec!(300), &|d| d.fe_type = "TD17".into());
    mk(DocKind::SelfInvoice, d(2026, 3, 11), dec!(50), &|d| d.fe_type = "TD21".into());
    // acquisto registrato a marzo
    let mut pi = Document::new(DocKind::PurchaseInvoice);
    pi.date = d(2026, 3, 12);
    pi.party_id = Some(c.id);
    pi.external_number = "F-77".into();
    pi.lines = vec![svc(dec!(400))];
    issue(pi);

    let (from, to) = (d(2026, 3, 1), d(2026, 3, 31));
    let sales = s.vat_register(Register::Sales, from, to).unwrap();
    assert_eq!(sales.len(), 5); // TD21 escluso
    assert!(sales.iter().any(|r| r.taxable() == dec!(-100) && r.tax() == dec!(-22)));
    let purchases = s.vat_register(Register::Purchases, from, to).unwrap();
    assert_eq!(purchases.len(), 2); // acquisto + copia dell'integrazione
    assert!(purchases.iter().any(|r| r.external_number == "F-77"));
    let m = Period::new(2026, 3, Periodicity::Monthly);
    let t = s.vat_period_totals(m).unwrap();
    assert_eq!(t.sales_taxable, dec!(1600)); // 1000 - 100 + 500 + 200
    assert_eq!(t.purchases_taxable, dec!(700)); // 400 + 300 integrazione
    assert_eq!(t.vat_due, dec!(264)); // 220 - 22 + 66 (scissione e differita escluse)
    assert_eq!(t.split_payment, dec!(110));
    assert_eq!(t.deferred_pending, dec!(44));
    assert_eq!(t.vat_deducted, dec!(154)); // 88 + 66
    // incasso di metà della fattura a IVA differita ad aprile: metà dell'IVA diventa esigibile
    let due = s.due_list(true, None).unwrap().into_iter().find(|r| r.document_id == def.id).unwrap();
    s.pay_due(due.id, d(2026, 4, 15), dec!(122), "Banca", false).unwrap();
    let dv = s.deferred_vat(d(2026, 4, 1), d(2026, 4, 30)).unwrap();
    assert_eq!(dv.len(), 1);
    assert_eq!(dv[0].tax, dec!(22));
    assert_eq!(s.vat_period_totals(Period::new(2026, 4, Periodicity::Monthly)).unwrap().vat_due, dec!(22));
    // dopo un anno il residuo diventa esigibile comunque
    let rest = s.deferred_vat(d(2027, 3, 1), d(2027, 3, 31)).unwrap();
    assert_eq!(rest[0].tax, dec!(22));
    // liquidazioni dell'anno con riporti e dati manuali
    let mut i = s.vat_inputs(m).unwrap();
    i.tax_credits = dec!(10);
    s.set_vat_inputs(m, &i).unwrap();
    let y = s.vat_liquidations(2026, 4).unwrap();
    assert_eq!(y.len(), 4);
    let mar = &y[2].1;
    assert_eq!(mar.vat_payable, dec!(110)); // 264 - 154
    assert_eq!((mar.to_pay, mar.pay_now), (dec!(100), false)); // 110 - 10: non oltre 100 euro
    assert_eq!(y[3].1.prev_debt, dec!(100));
    assert_eq!(y[3].1.to_pay, dec!(122));
    assert!(y[3].1.pay_now);
    let mut st = s.vat_settings().unwrap();
    assert_eq!(st.declarant_role, 1);
    st.periodicity = Periodicity::Quarterly;
    s.set_vat_settings(&st).unwrap();
    let q = s.vat_liquidations(2026, 1).unwrap();
    assert!(q[0].0.quarterly);
    assert_eq!(q[0].1.interest, dec!(1.10)); // 1% di 110
}

#[test]
fn bulk_updates_are_all_or_nothing() {
    let (s, c, p, _v) = setup();
    let c2 = s.save_party(&Party { name: "Cliente Due".into(), ..Default::default() }).unwrap();
    let pay = s.payment_methods().unwrap()[0].id;
    assert_eq!(s.update_parties(&[c.id, c2.id], |x| x.default_payment_id = Some(pay)).unwrap(), 2);
    assert!(s.parties(&PartyFilter::default()).unwrap().iter().all(|x| x.default_payment_id == Some(pay)));
    let p2 = s.save_product(&Product { code: "A2".into(), description: "Articolo due".into(), ..Default::default() }).unwrap();
    assert_eq!(s.update_products(&[p.id, p2.id], |x| x.category = "Ufficio".into()).unwrap(), 2);
    assert!(s.products("", false).unwrap().iter().all(|x| x.category == "Ufficio"));
    // un codice duplicato fa fallire tutto: nessun articolo cambiato
    assert!(s.update_products(&[p.id, p2.id], |x| {
        x.category = "Altro".into();
        x.code = "STESSO".into();
    })
    .is_err());
    assert!(s.products("", false).unwrap().iter().all(|x| x.category == "Ufficio"));
}

// ---- documento salvato in bozza, preventivi fornitori, stato ordini, aliquote "sp", autofatture

fn fornitore(s: &Store, country: &str) -> Party {
    s.save_party(&Party { role: PartyRole::Supplier, name: format!("Fornitore {}", country), vat_number: "01234567897".into(), country: country.into(), vat_country: country.into(), ..Default::default() }).unwrap()
}

#[test]
fn bozza_ha_numero_e_scadenze_per_le_riba() {
    let s = Store::open_in_memory().unwrap();
    let c = s.save_party(&Party { role: PartyRole::Customer, name: "Cliente".into(), vat_number: "01234567897".into(), iban: "IT60X0542811101000000123456".into(), ..Default::default() }).unwrap();
    let v = s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap();
    let mut pay = PaymentMethod { name: "Ri.Ba. 30gg".into(), mp_code: "MP12".into(), installments: vec![Installment { days: 30, percent: dec!(100), ..Default::default() }], active: true, ..Default::default() };
    pay.id = s.save_payment_method(&pay).unwrap();
    let mut d = Document::new(DocKind::Invoice);
    d.party_id = Some(c.id);
    d.party = c.clone();
    d.payment_id = Some(pay.id);
    d.payment = Some(pay.clone());
    d.lines.push(DocLine { description: "Servizio".into(), unit_price: dec!(100), vat: VatRef::from_code(&v), ..Default::default() });
    let d = s.save_document(&d).unwrap();
    assert_eq!(d.status, DocStatus::Draft);
    assert_eq!(d.number, Some(1), "la bozza prende il numero");
    assert_eq!(d.due_dates.len(), 1, "la bozza ha le scadenze");
    assert!(s.bank_pending(BankKind::Riba).unwrap().iter().any(|r| r.document_id == d.id && r.draft));
    // le scadenze delle bozze non entrano nei calcoli ufficiali
    assert!(s.due_list(true, None).unwrap().is_empty());
    // risalvare non cambia il numero e non duplica le scadenze
    let again = s.save_document(&d).unwrap();
    assert_eq!(again.number, Some(1));
    assert_eq!(again.due_dates.len(), 1);
    // in distinta il documento si blocca, ma si emette conservando la scadenza
    let due = again.due_dates[0].id;
    let b = s.create_batch(BankKind::Riba, 2026, 1, again.due_dates[0].date, "r.txt", "x", &[(due, dec!(122), "R1".into())]).unwrap();
    assert!(s.document_in_batch(again.id).unwrap());
    assert!(s.save_document(&again).is_err());
    let issued = s.issue_document(again.id).unwrap();
    assert_eq!(issued.status, DocStatus::Issued);
    assert_eq!(issued.number, Some(1));
    assert_eq!(issued.due_dates[0].id, due, "la scadenza in distinta non viene rigenerata");
    assert_eq!(s.batch(b.id).unwrap().1.len(), 1);
}

#[test]
fn numero_cambia_con_anno_o_serie_in_bozza() {
    let s = Store::open_in_memory().unwrap();
    let mk = |y: i32| {
        let mut d = Document::new(DocKind::Quote);
        d.date = NaiveDate::from_ymd_opt(y, 3, 1).unwrap();
        d
    };
    let a = s.save_document(&mk(2026)).unwrap();
    let b = s.save_document(&mk(2026)).unwrap();
    assert_eq!((a.number, b.number), (Some(1), Some(2)));
    let mut c = b.clone();
    c.date = NaiveDate::from_ymd_opt(2027, 1, 2).unwrap();
    let c = s.save_document(&c).unwrap();
    assert_eq!(c.number, Some(1));
}

#[test]
fn preventivo_fornitore_diventa_ordine_e_stato_ordine() {
    let s = Store::open_in_memory().unwrap();
    let f = fornitore(&s, "IT");
    let v = s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap();
    let mut q = Document::new(DocKind::SupplierQuote);
    q.party_id = Some(f.id);
    q.party = f.clone();
    q.lines.push(DocLine { description: "Sedia".into(), qty: dec!(10), unit_price: dec!(20), vat: VatRef::from_code(&v), ..Default::default() });
    let q = s.save_document(&q).unwrap();
    assert!(q.kind.is_purchase());
    let mut o = s.transform(&[q.id], DocKind::SupplierOrder).unwrap();
    assert_eq!(o.kind, DocKind::SupplierOrder);
    assert_eq!(o.order_status, OrderStatus::ToConfirm);
    o.order_status = OrderStatus::Confirmed;
    o.expected_date = NaiveDate::from_ymd_opt(2026, 12, 1);
    o.internal_notes = "Sollecitare".into();
    let o = s.save_document(&o).unwrap();
    let list = s.documents(&DocFilter { kinds: vec![DocKind::SupplierOrder], ..Default::default() }).unwrap();
    assert_eq!(list[0].order_status, OrderStatus::Confirmed);
    assert_eq!(list[0].expected_date, NaiveDate::from_ymd_opt(2026, 12, 1));
    assert_eq!(list[0].comment, "Sollecitare");
    // arrivo parziale: 4 su 10
    let mut a = s.transform(&[o.id], DocKind::GoodsReceipt).unwrap();
    a.lines.iter_mut().filter(|l| l.kind == LineKind::Item).for_each(|l| l.qty = dec!(4));
    let a = s.save_document(&a).unwrap();
    let p = s.order_progress(&[DocKind::SupplierOrder]).unwrap();
    let pr = &p[&o.id];
    assert!(pr.any && !pr.all);
    assert_eq!(pr.targets.len(), 1);
    assert_eq!(pr.targets[0].0, a.id);
    assert!(pr.targets[0].1.starts_with("Arrivo"));
    assert_eq!(list[0].order_status.effective(pr.any, pr.all), OrderStatus::Partial);
    // arrivo del resto: concluso, con due documenti collegati
    s.transform(&[o.id], DocKind::GoodsReceipt).unwrap();
    let p = s.order_progress(&[DocKind::SupplierOrder]).unwrap();
    assert!(p[&o.id].all);
    assert_eq!(p[&o.id].targets.len(), 2);
    assert_eq!(list[0].order_status.effective(p[&o.id].any, p[&o.id].all), OrderStatus::Concluded);
}

#[test]
fn aliquota_sp_mette_il_documento_in_scissione() {
    let s = Store::open_in_memory().unwrap();
    let v = s.vat_codes().unwrap().into_iter().find(|v| v.code == "22sp").expect("22sp presente");
    assert!(v.split_payment);
    let pa = s.save_party(&Party { role: PartyRole::Customer, name: "Comune".into(), vat_number: "01234567897".into(), is_pa: true, ..Default::default() }).unwrap();
    let mut d = Document::new(DocKind::Invoice);
    d.party_id = Some(pa.id);
    d.party = pa;
    d.lines.push(DocLine { description: "Fornitura".into(), unit_price: dec!(100), vat: VatRef::from_code(&v), ..Default::default() });
    let t = openfatt_core::calc::compute(&d).unwrap();
    assert_eq!(t.total, dec!(122));
    assert_eq!(t.net_to_pay, dec!(100), "l'IVA la versa la PA");
    let d = s.save_document(&d).unwrap();
    assert_eq!(d.vat_liability, "S");
    assert_eq!(d.due_dates.iter().map(|x| x.amount).sum::<Decimal>(), dec!(100));
}

#[test]
fn piu_fornitori_per_articolo() {
    let s = Store::open_in_memory().unwrap();
    let a = fornitore(&s, "IT");
    let b = s.save_party(&Party { role: PartyRole::Supplier, name: "Altro".into(), vat_number: "12345678903".into(), ..Default::default() }).unwrap();
    let p = s.save_product(&Product { description: "Sedia".into(), cost: dec!(50), supplier_id: Some(a.id), supplier_code: "A-1".into(), supplier_price: dec!(40), other_suppliers: vec![ProductSupplier { supplier_id: b.id, code: "B-9".into(), price: dec!(38), notes: "minimo 5".into() }, ProductSupplier::default()], ..Default::default() }).unwrap();
    assert_eq!(p.other_suppliers.len(), 1, "le righe vuote si scartano");
    let today = NaiveDate::from_ymd_opt(2026, 11, 8).unwrap();
    assert_eq!(s.quote(Some(&a), &p, dec!(1), today, true).unwrap().price, dec!(40));
    assert_eq!(s.quote(Some(&b), &p, dec!(1), today, true).unwrap().price, dec!(38));
    assert_eq!(p.supplier_terms(b.id).unwrap().0, "B-9");
    let c = s.save_party(&Party { role: PartyRole::Supplier, name: "Terzo".into(), vat_number: "02345678907".into(), ..Default::default() }).unwrap();
    assert_eq!(s.quote(Some(&c), &p, dec!(1), today, true).unwrap().price, dec!(50), "altri fornitori: costo");
}

#[test]
fn autofattura_da_fattura_di_acquisto() {
    let s = Store::open_in_memory().unwrap();
    let f = fornitore(&s, "DE");
    let n = s.vat_codes().unwrap().into_iter().find(|v| v.code == "N6.9").unwrap();
    let mut d = Document::new(DocKind::PurchaseInvoice);
    d.party_id = Some(f.id);
    d.party = f.clone();
    d.external_number = "INV-77".into();
    d.date = NaiveDate::from_ymd_opt(2026, 10, 10).unwrap();
    d.lines.push(DocLine { description: "Consulenza".into(), unit_price: dec!(1000), vat: VatRef::from_code(&n), ..Default::default() });
    let d = s.save_document(&d).unwrap();
    let a = s.transform(&[d.id], DocKind::SelfInvoice).unwrap();
    assert_eq!(a.fe_type, "TD17", "servizi da fornitore UE");
    assert_eq!(a.related[0].kind, "FATTURA");
    assert_eq!(a.related[0].number, "INV-77");
    assert_eq!(a.lines[0].vat.rate, dec!(22));
    assert!(a.payment_id.is_none());
    assert!(a.due_dates.is_empty());
    assert!(a.causale.contains("INV-77"));
    assert_eq!(openfatt_core::calc::compute(&a).unwrap().total, dec!(1220));
}

#[test]
fn prezzi_di_un_listino_per_molti_articoli() {
    use openfatt_core::pricing::{PriceList, PriceListKind};
    let s = Store::open_in_memory().unwrap();
    let a = s.save_product(&Product { description: "A".into(), price: dec!(100), ..Default::default() }).unwrap();
    let b = s.save_product(&Product { description: "B".into(), price: dec!(50), ..Default::default() }).unwrap();
    let l = s.save_price_list(&PriceList { name: "Vip".into(), kind: PriceListKind::Derived, percent: dec!(-10), ..Default::default() }).unwrap();
    s.set_price_list_item(l.id, b.id, dec!(0), Some(dec!(40))).unwrap();
    let m = s.list_prices_for(l.id, &[a.clone(), b.clone()]).unwrap();
    assert_eq!(m[&a.id], dec!(90));
    assert_eq!(m[&b.id], dec!(40));
    let o = s.product_list_overrides(b.id).unwrap();
    assert_eq!(o[&l.id], dec!(40));
    assert!(s.product_list_overrides(a.id).unwrap().is_empty());
    assert_eq!(s.base_list_name(), "Prezzo base");
}

#[test]
fn ordine_fornitore_pezzi_arrivati_a_mano_e_collegati() {
    let (s, _, p, v) = setup();
    let f = s.save_party(&Party { role: PartyRole::Supplier, name: "Fornitore".into(), vat_number: "12345678903".into(), ..Default::default() }).unwrap();
    let mut o = Document::new(DocKind::SupplierOrder);
    o.party_id = Some(f.id);
    o.lines.push(DocLine { arrived_qty: dec!(4), ..line(&p, dec!(10), &v) });
    let o = s.save_document(&o).unwrap();
    let o = s.issue_document(o.id).unwrap();
    let in_arrivo = |s: &Store| s.stock_report("", None).unwrap().into_iter().find(|r| r.product.id == p.id).unwrap().incoming;
    // articolo a magazzino: conta il residuo, non l'ordinato
    assert_eq!(in_arrivo(&s), dec!(6));
    let pr = s.order_progress(&[DocKind::SupplierOrder]).unwrap();
    assert!(pr[&o.id].any && !pr[&o.id].all);
    assert_eq!((pr[&o.id].ordered, pr[&o.id].arrived), (dec!(10), dec!(4)));
    // l'arrivo merce propone solo quanto manca e non eredita i pezzi segnati
    let mut a = s.transform(&[o.id], DocKind::GoodsReceipt).unwrap();
    let item = a.lines.iter_mut().find(|l| l.kind == LineKind::Item).unwrap();
    assert_eq!((item.qty, item.arrived_qty), (dec!(6), dec!(0)));
    item.qty = dec!(2);
    s.save_document(&a).unwrap();
    assert_eq!(in_arrivo(&s), dec!(4));
    let linked = s.linked_arrivals(o.id).unwrap();
    assert_eq!(linked[&o.lines[0].id], dec!(2));
    let pr = s.order_progress(&[DocKind::SupplierOrder]).unwrap();
    assert_eq!(pr[&o.id].arrived, dec!(6));
    // riga esclusa da "in arrivo"
    let mut o2 = s.document(o.id).unwrap();
    o2.lines[0].not_incoming = true;
    s.save_document(&o2).unwrap();
    assert_eq!(in_arrivo(&s), dec!(0));
    // il duplicato riparte da zero
    let c = s.duplicate_document(o.id, None).unwrap();
    assert_eq!(c.lines[0].arrived_qty, dec!(0));
}

#[test]
fn situazione_di_magazzino_dell_articolo() {
    let (s, c, p, v) = setup();
    let today = d(2026, 11, 8);
    let carico = |q, val, g: NaiveDate| s.add_manual_stock_move(&StockMove { product_id: p.id, qty: q, unit_value: val, date: g, reason: "Carico".into(), ..Default::default() }).unwrap();
    carico(dec!(60), dec!(1), d(2022, 4, 7));
    carico(dec!(40), dec!(2), d(2023, 4, 7));
    // vendita con sconto: netto 8 x 25 pezzi
    let f = new_doc(&s, DocKind::Invoice, &c, d(2026, 3, 1), vec![DocLine { discounts: "20".into(), ..line(&p, dec!(25), &v) }]);
    s.issue_document(f.id).unwrap();
    let mut o = Document::new(DocKind::CustomerOrder);
    o.party_id = Some(c.id);
    o.lines.push(line(&p, dec!(5), &v));
    let o = s.save_document(&o).unwrap();
    s.issue_document(o.id).unwrap();
    let pr = s.product(p.id).unwrap().unwrap();
    let i = s.stock_info(&pr, today).unwrap();
    assert_eq!((i.loaded, i.unloaded, i.stock), (dec!(100), dec!(25), dec!(75)));
    assert_eq!((i.committed, i.available), (dec!(5), dec!(70)));
    assert_eq!((i.first_load, i.last_load, i.last_unload), (Some(d(2022, 4, 7)), Some(d(2023, 4, 7)), Some(d(2026, 3, 1))));
    assert_eq!(i.avg_cost, Some(dec!(1.4)));
    assert_eq!(i.last_cost, Some(dec!(2)));
    assert_eq!(i.avg_sale, Some(dec!(8)));
    assert!(i.monthly_sales > dec!(0.45) && i.monthly_sales < dec!(0.46));
    assert!(i.run_out.unwrap() > today);
    assert_eq!(i.state, StockState::Regular);
    let sotto = Product { min_stock: dec!(80), ..pr.clone() };
    assert_eq!(s.stock_info(&sotto, today).unwrap().state, StockState::UnderMin);
    // rettifica con causale
    s.adjust_stock(p.id, dec!(70), today, "", "Conteggio").unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(70));
    assert!(s.manual_stock_reasons().unwrap().contains(&"Conteggio".to_string()));
    assert!(s.adjust_stock(p.id, dec!(70), today, "", "Conteggio").unwrap().is_none());
}

#[test]
fn riepilogo_documenti_sempre_allineato() {
    // le colonne di riepilogo (città, note, stato ordine...) seguono il documento salvato,
    // anche quando il documento viene modificato direttamente nell'archivio
    let (s, c, p, v) = setup();
    let mut doc = new_doc(&s, DocKind::CustomerOrder, &c, d(2026, 3, 1), vec![line(&p, dec!(1), &v)]);
    doc.internal_notes = "consegnare al mattino".into();
    doc.order_status = OrderStatus::Confirmed;
    doc.expected_date = Some(d(2026, 3, 9));
    let doc = s.save_document(&doc).unwrap();
    let find = |s: &Store| s.documents(&DocFilter::default()).unwrap().into_iter().find(|x| x.id == doc.id).unwrap();
    let r = find(&s);
    assert_eq!(r.comment, "consegnare al mattino");
    assert_eq!(r.party_city, "Trento");
    assert_eq!(r.party_province, "TN");
    assert_eq!(r.party_vat, "12345678903");
    assert_eq!(r.expected_date, Some(d(2026, 3, 9)));
    assert_eq!(r.order_status, doc.order_status);
    s.conn().execute("UPDATE documents SET data = json_set(data, '$.internal_notes', 'cambiata') WHERE id = ?1", [doc.id]).unwrap();
    assert_eq!(find(&s).comment, "cambiata");
    s.conn().execute("UPDATE documents SET data = json_set(data, '$.legacy_fe', json('true')) WHERE id = ?1", [doc.id]).unwrap();
    assert_eq!(s.conn().query_row("SELECT s_legacy_fe FROM documents WHERE id = ?1", [doc.id], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

/// Tre fatture da 122 €: un acconto di 300 € salda le prime due e lascia 66 € sulla terza.
fn three_invoices(s: &Store, c: &Party, v: &VatRef) -> Vec<Document> {
    (0..3)
        .map(|i| {
            let mut doc = Document::new(DocKind::Invoice);
            doc.date = d(2026, 1, 10 + i);
            doc.party_id = Some(c.id);
            doc.lines.push(DocLine { description: format!("Servizio {}", i + 1), qty: dec!(1), unit_price: dec!(100), vat: v.clone(), ..Default::default() });
            let doc = s.save_document(&doc).unwrap();
            s.issue_document(doc.id).unwrap()
        })
        .collect()
}

fn payment(date: NaiveDate, mp: &str, account: &str, reference: &str, allocations: Vec<Allocation>) -> NewPayment {
    NewPayment { date, mp_code: mp.into(), account: account.into(), reference: reference.into(), notes: String::new(), allocations }
}

fn alloc(due_id: i64, amount: Decimal, writeoff: bool) -> Allocation {
    Allocation { due_id, amount, writeoff }
}

#[test]
fn acconto_su_piu_fatture_con_residuo_sull_ultima() {
    let (s, c, _p, v) = setup();
    let docs = three_invoices(&s, &c, &v);
    let open = s.open_dues_of_party(Some(c.id), "", true).unwrap();
    assert_eq!(open.len(), 3);
    assert!(open.windows(2).all(|w| w[0].date <= w[1].date), "dalla più vecchia");
    // ripartizione automatica dalla più vecchia
    let split = ledger::distribute(dec!(300), &open.iter().map(|d| d.residual()).collect::<Vec<_>>());
    assert_eq!(split, vec![dec!(122), dec!(122), dec!(56)]);
    // il cliente vuole lasciare 80 euro sulla terza: la quota diventa 42
    let allocations = vec![alloc(open[0].id, dec!(122), false), alloc(open[1].id, dec!(122), false), alloc(open[2].id, open[2].residual() - dec!(80), false)];
    let pid = s.register_payment(&payment(d(2026, 2, 5), "MP02", "Banca", "n. 0012345 Banca Uno", allocations)).unwrap();
    let after = s.open_dues_of_party(Some(c.id), "", true).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].document_id, docs[2].id);
    assert_eq!(after[0].residual(), dec!(80));
    assert_eq!(after[0].paid_date, Some(d(2026, 2, 5)));
    // un movimento di prima nota per fattura, con modalità e riferimento
    let cash = s.cash_entries(None, None, Some("Banca")).unwrap();
    assert_eq!(cash.len(), 3);
    assert_eq!(cash.iter().map(|e| e.amount).sum::<Decimal>(), dec!(286));
    assert!(cash.iter().all(|e| e.payment_id == Some(pid) && e.method == "MP02" && e.reference.contains("0012345")));
    assert!(cash.iter().any(|e| e.description.contains("acconto")), "{:?}", cash);
    assert_eq!(cash.iter().filter_map(|e| e.document_id).collect::<std::collections::BTreeSet<_>>().len(), 3);
    // i movimenti non si cancellano dalla prima nota
    assert!(s.delete_cash_entry(cash[0].id).is_err());
    // la registrazione si vede da ogni fattura
    let p = s.payments_of_document(docs[0].id).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].total, dec!(286));
    assert_eq!(p[0].lines.len(), 3);
    assert_eq!(p[0].method_text(), "Assegno n. 0012345 Banca Uno");
    // saldo degli 80 euro in contanti, poi si annulla solo l'acconto
    let saldo = s.register_payment(&payment(d(2026, 3, 1), "MP01", "Cassa", "", vec![alloc(open[2].id, dec!(80), false)])).unwrap();
    assert!(s.open_dues_of_party(Some(c.id), "", true).unwrap().is_empty());
    s.cancel_payment(pid).unwrap();
    let back = s.open_dues_of_party(Some(c.id), "", true).unwrap();
    assert_eq!(back.iter().map(|d| d.residual()).collect::<Vec<_>>(), vec![dec!(122), dec!(122), dec!(42)]);
    assert_eq!(back[2].paid_date, Some(d(2026, 3, 1)), "resta la data del saldo");
    assert!(back[0].paid_date.is_none());
    assert_eq!(s.cash_entries(None, None, None).unwrap().len(), 1);
    assert_eq!(s.payments(None, None).unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), vec![saldo]);
}

#[test]
fn incassi_rifiutati_e_annullamento_di_una_scadenza() {
    let (s, c, _p, v) = setup();
    three_invoices(&s, &c, &v);
    let open = s.open_dues_of_party(Some(c.id), "", true).unwrap();
    let pay = |a: Vec<Allocation>| s.register_payment(&payment(d(2026, 2, 1), "MP05", "Banca", "", a));
    // oltre il residuo, due volte la stessa scadenza, nessun importo
    assert!(pay(vec![alloc(open[0].id, dec!(123), false)]).is_err());
    assert!(pay(vec![alloc(open[0].id, dec!(1), false), alloc(open[0].id, dec!(1), false)]).is_err());
    assert!(pay(vec![alloc(open[0].id, dec!(0), false)]).is_err());
    // scadenze di clienti diversi
    let other = s.save_party(&Party { name: "Altro cliente".into(), ..Default::default() }).unwrap();
    let mut doc = Document::new(DocKind::Invoice);
    doc.date = d(2026, 1, 20);
    doc.party_id = Some(other.id);
    doc.lines.push(DocLine { description: "X".into(), qty: dec!(1), unit_price: dec!(10), vat: v.clone(), ..Default::default() });
    let doc = s.save_document(&doc).unwrap();
    let doc = s.issue_document(doc.id).unwrap();
    assert!(pay(vec![alloc(open[0].id, dec!(1), false), alloc(doc.due_dates[0].id, dec!(1), false)]).is_err());
    // saldo della prima e acconto con abbuono sulla seconda: chiuse entrambe
    let pid = pay(vec![alloc(open[0].id, dec!(122), false), alloc(open[1].id, dec!(120), true)]).unwrap();
    let rows = s.dues_by_id(&[open[0].id, open[1].id]).unwrap();
    assert!(rows.iter().all(|r| r.residual().is_zero()));
    assert_eq!(rows[1].writeoff, dec!(2));
    // si annullano i pagamenti della sola prima scadenza: la registrazione resta per la seconda
    s.unpay_due(open[0].id).unwrap();
    let p = s.payments(None, None).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].id, pid);
    assert_eq!(p[0].total, dec!(120));
    assert_eq!(p[0].lines.len(), 1);
    // annullando la registrazione torna via anche l'abbuono
    s.cancel_payment(pid).unwrap();
    assert_eq!(s.dues_by_id(&[open[1].id]).unwrap()[0].residual(), dec!(122));
    assert!(s.cash_entries(None, None, None).unwrap().is_empty());
}

#[test]
fn residuo_spostato_a_una_nuova_scadenza() {
    let (s, c, _p, v) = setup();
    let docs = three_invoices(&s, &c, &v);
    let due = s.open_dues_of_party(Some(c.id), "", true).unwrap()[0].clone();
    s.pay_due(due.id, d(2026, 2, 1), dec!(22), "Cassa", false).unwrap();
    s.reschedule_residual(due.id, d(2026, 6, 30)).unwrap();
    let doc = s.document(docs[0].id).unwrap();
    assert_eq!(doc.due_dates.len(), 2);
    assert_eq!(doc.due_dates[0].amount, dec!(22));
    assert!(doc.due_dates[0].is_paid());
    assert_eq!(doc.due_dates[1].date, d(2026, 6, 30));
    assert_eq!(doc.due_dates[1].residual(), dec!(100));
    // pay_due sulla cassa è registrato come contanti
    assert_eq!(s.payments_of_document(doc.id).unwrap()[0].mp_code, "MP01");
    // scadenza senza pagamenti: cambia solo la data
    let second = s.open_dues_of_party(Some(c.id), "", true).unwrap().into_iter().find(|d| d.document_id == docs[1].id).unwrap();
    s.reschedule_residual(second.id, d(2026, 7, 31)).unwrap();
    let doc2 = s.document(docs[1].id).unwrap();
    assert_eq!(doc2.due_dates.len(), 1);
    assert_eq!(doc2.due_dates[0].date, d(2026, 7, 31));
}

#[test]
fn pagamenti_registrati_prima_dell_aggiornamento_diventano_registrazioni() {
    let path = std::env::temp_dir().join(format!("openfatt-pagamenti-{}.gadb", std::process::id()));
    let _ = std::fs::remove_file(&path);
    // versione prima della migrazione che introduce le registrazioni degli incassi
    let last = crate::migrations::MIGRATIONS.iter().position(|m| m.contains("CREATE TABLE payments(")).unwrap() + 1;
    {
        // archivio fermo alla versione precedente, con un incasso registrato allora
        let conn = rusqlite::Connection::open(&path).unwrap();
        for sql in &crate::migrations::MIGRATIONS[..last - 1] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", (last - 1) as i64).unwrap();
        conn.execute_batch(
            "INSERT INTO documents(id, kind, status, register, series, year, number, date, party_id, party_name, total, net_to_pay, version, data)
                 VALUES (1, 'FT', 'EMESSO', 'V', '', 2026, 1, '2026-01-10', NULL, 'Mario Rossi', '122', '122', 1, '{}');
             INSERT INTO due_dates(id, document_id, date, amount, mp_code, paid, paid_date) VALUES (1, 1, '2026-02-10', '122', 'MP05', '50', '2026-02-01');
             INSERT INTO cash_entries(id, date, description, account, amount, document_id, due_date_id, category) VALUES (7, '2026-02-01', 'Incasso', 'Banca', '50', 1, 1, 'Incassi clienti');",
        )
        .unwrap();
    }
    let s = Store::open(&path).unwrap();
    let p = s.payments(None, None).unwrap();
    assert_eq!(p.len(), 1);
    assert!(p[0].receivable);
    assert_eq!(p[0].total, dec!(50));
    assert_eq!(p[0].lines[0].due_id, 1);
    assert_eq!(s.cash_entries(None, None, None).unwrap()[0].payment_id, Some(7));
    s.cancel_payment(7).unwrap();
    assert_eq!(s.dues_by_id(&[1]).unwrap()[0].residual(), dec!(122));
    drop(s);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn nota_di_credito_negativa_e_compensata_con_la_fattura() {
    let (s, c, _p, v) = setup();
    let docs = three_invoices(&s, &c, &v);
    let mut nc = Document::new(DocKind::CreditNote);
    nc.date = d(2026, 1, 20);
    nc.party_id = Some(c.id);
    nc.lines.push(DocLine { description: "Reso".into(), qty: dec!(1), unit_price: dec!(50), vat: v.clone(), ..Default::default() });
    let nc = s.save_document(&nc).unwrap();
    let nc = s.issue_document(nc.id).unwrap();
    let credit = s.dues_of_document(nc.id).unwrap().remove(0);
    assert!(credit.is_credit() && credit.customer_side());
    assert_eq!(credit.signed_residual(), dec!(-61));
    // saldo del cliente: 3 x 122 meno la nota di credito
    let all = s.due_list(true, None).unwrap();
    assert_eq!(all.iter().filter(|d| d.customer_side()).map(|d| d.signed_residual()).sum::<Decimal>(), dec!(305));
    // la nota non si paga insieme alle fatture
    let inv_due = s.dues_of_document(docs[0].id).unwrap().remove(0);
    let mixed = NewPayment { date: d(2026, 2, 1), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: vec![alloc(inv_due.id, dec!(10), false), alloc(credit.id, dec!(10), false)] };
    assert!(s.register_payment(&mixed).is_err());
    // compensazione oltre il residuo della nota: rifiutata
    assert!(s.compensate(&[credit.id], d(2026, 2, 1), &[alloc(inv_due.id, dec!(62), false)], "").is_err());
    // un'altra nota di credito non si compensa con la nota
    assert!(s.compensate(&[credit.id], d(2026, 2, 1), &[alloc(credit.id, dec!(1), false)], "").is_err());
    let pid = s.compensate(&[credit.id], d(2026, 2, 1), &[alloc(inv_due.id, dec!(61), false)], "").unwrap();
    let after = s.dues_by_id(&[inv_due.id, credit.id]).unwrap();
    assert_eq!(after[0].residual(), dec!(61));
    assert!(after[1].residual().is_zero());
    assert!(after[1].compensated && after[0].compensated);
    // prima nota: due movimenti sul conto Compensazioni che si annullano
    let cash = s.cash_entries(None, None, Some(COMPENSATION_ACCOUNT)).unwrap();
    assert_eq!(cash.len(), 2);
    assert_eq!(cash.iter().map(|e| e.amount).sum::<Decimal>(), dec!(0));
    assert_eq!(cash.iter().find(|e| e.document_id == Some(docs[0].id)).unwrap().amount, dec!(61));
    let p = s.payments_of_document(nc.id).unwrap();
    assert_eq!(p[0].method_text(), "Compensazione Nota di credito 4 del 20/01/2026");
    // annullando la compensazione tutto torna aperto
    s.cancel_payment(pid).unwrap();
    let back = s.dues_by_id(&[inv_due.id, credit.id]).unwrap();
    assert_eq!(back[0].residual(), dec!(122));
    assert_eq!(back[1].residual(), dec!(61));
    assert!(!back[1].compensated);
    assert!(s.cash_entries(None, None, Some(COMPENSATION_ACCOUNT)).unwrap().is_empty());
}

fn issued_doc(s: &Store, kind: DocKind, party: &Party, date: NaiveDate, amount: Decimal, v: &VatRef, ext: &str) -> Document {
    let mut doc = Document::new(kind);
    doc.date = date;
    doc.party_id = Some(party.id);
    doc.external_number = ext.into();
    doc.lines.push(DocLine { description: "Voce".into(), qty: dec!(1), unit_price: amount, vat: v.clone(), ..Default::default() });
    let doc = s.save_document(&doc).unwrap();
    s.issue_document(doc.id).unwrap()
}

#[test]
fn lato_del_soggetto_come_prima_per_ogni_tipo() {
    let (s, c, _p, v) = setup();
    for kind in [DocKind::Invoice, DocKind::CreditNote, DocKind::PurchaseInvoice, DocKind::PurchaseCreditNote, DocKind::DownPaymentInvoice] {
        let doc = issued_doc(&s, kind, &c, d(2026, 2, 1), dec!(10), &v, if kind.is_purchase() { "X-1" } else { "" });
        for due in s.dues_of_document(doc.id).unwrap() {
            assert_eq!(due.customer_side(), !kind.is_purchase(), "{:?}", kind);
            assert_eq!(due.customer_side(), due.receivable != due.is_credit(), "{:?}", kind);
        }
    }
}

#[test]
fn compensazione_con_il_fornitore_e_annullamento_da_distinta() {
    let (s, c, _p, v) = setup();
    // fornitore: fattura di acquisto 122 e sua nota di credito 24,40
    let pi = issued_doc(&s, DocKind::PurchaseInvoice, &c, d(2026, 2, 1), dec!(100), &v, "F-10");
    let pnc = issued_doc(&s, DocKind::PurchaseCreditNote, &c, d(2026, 2, 5), dec!(20), &v, "NC-3");
    let inv_due = s.dues_of_document(pi.id).unwrap().remove(0);
    let credit = s.dues_of_document(pnc.id).unwrap().remove(0);
    assert!(!credit.customer_side() && credit.is_credit());
    assert_eq!(credit.signed_residual(), dec!(-24.4));
    let pid = s.compensate(&[credit.id], d(2026, 2, 10), &[alloc(inv_due.id, dec!(24.4), false)], "").unwrap();
    // il debito verso il fornitore scende; in prima nota uscita e entrata che si annullano
    assert_eq!(s.dues_by_id(&[inv_due.id]).unwrap()[0].residual(), dec!(97.6));
    let cash = s.cash_entries(None, None, Some(COMPENSATION_ACCOUNT)).unwrap();
    assert_eq!(cash.iter().find(|e| e.document_id == Some(pi.id)).unwrap().amount, dec!(-24.4));
    assert_eq!(cash.iter().map(|e| e.amount).sum::<Decimal>(), dec!(0));
    // il conto delle compensazioni non si propone per i pagamenti
    assert!(!s.accounts().unwrap().iter().any(|a| a == COMPENSATION_ACCOUNT));
    assert_eq!(s.payments(None, None).unwrap()[0].id, pid);
    // annullare i pagamenti della fattura (es. distinta insoluta) annulla tutta la compensazione
    s.unpay_due(inv_due.id).unwrap();
    let back = s.dues_by_id(&[inv_due.id, credit.id]).unwrap();
    assert_eq!(back[0].residual(), dec!(122));
    assert_eq!(back[1].residual(), dec!(24.4));
    assert!(s.payments(None, None).unwrap().is_empty());
    assert!(s.cash_entries(None, None, Some(COMPENSATION_ACCOUNT)).unwrap().is_empty());
}

#[test]
fn solleciti_al_netto_delle_note_di_credito() {
    let (s, c, _p, v) = setup();
    issued_doc(&s, DocKind::Invoice, &c, d(2026, 1, 10), dec!(100), &v, "");
    let today = d(2026, 6, 1);
    assert_eq!(s.reminder_candidates(today, 5, 7).unwrap()[0].overdue_total, dec!(122));
    // nota di credito di 50 + IVA: lo scaduto da sollecitare scende
    issued_doc(&s, DocKind::CreditNote, &c, d(2026, 1, 20), dec!(50), &v, "");
    assert_eq!(s.reminder_candidates(today, 5, 7).unwrap()[0].overdue_total, dec!(61));
    // credito pari al debito: nessun sollecito
    issued_doc(&s, DocKind::CreditNote, &c, d(2026, 1, 21), dec!(50), &v, "");
    assert!(s.reminder_candidates(today, 5, 7).unwrap().is_empty());
}

#[test]
fn nota_di_credito_a_rate_compensata_per_intero() {
    let (s, c, _p, v) = setup();
    let pay = s.payment_methods().unwrap().into_iter().find(|p| p.name.starts_with("RiBa")).unwrap();
    let inv = issued_doc(&s, DocKind::Invoice, &c, d(2026, 1, 10), dec!(1000), &v, "");
    let mut nc = Document::new(DocKind::CreditNote);
    nc.date = d(2026, 1, 15);
    nc.party_id = Some(c.id);
    nc.payment_id = Some(pay.id);
    nc.lines.push(DocLine { description: "Storno".into(), qty: dec!(1), unit_price: dec!(100), vat: v.clone(), ..Default::default() });
    let nc = s.save_document(&nc).unwrap();
    let nc = s.issue_document(nc.id).unwrap();
    let credits: Vec<i64> = s.dues_of_document(nc.id).unwrap().iter().map(|d| d.id).collect();
    assert_eq!(credits.len(), 2);
    let inv_due = s.dues_of_document(inv.id).unwrap()[0].id;
    s.compensate(&credits, d(2026, 2, 1), &[alloc(inv_due, dec!(122), false)], "").unwrap();
    assert!(s.dues_of_document(nc.id).unwrap().iter().all(|d| d.residual().is_zero() && d.compensated));
    assert_eq!(s.dues_by_id(&[inv_due]).unwrap()[0].residual(), dec!(1098));
    assert_eq!(s.cash_entries(None, None, Some(COMPENSATION_ACCOUNT)).unwrap().iter().map(|e| e.amount).sum::<Decimal>(), dec!(0));
}

#[test]
fn preferenze_personali_per_utente_e_fuori_dal_registro() {
    let (s, _c, _p, _v) = setup();
    #[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Debug)]
    struct Pref {
        cards: Vec<String>,
    }
    let before = s.audit_log(1000).unwrap().len();
    s.set_user_pref("scrivania", &Pref { cards: vec!["da_fare".into()] }).unwrap();
    assert_eq!(s.user_pref::<Pref>("scrivania").unwrap().cards, vec!["da_fare".to_string()]);
    assert_eq!(s.audit_log(1000).unwrap().len(), before, "le preferenze non vanno nel registro");
    // un altro utente non vede le preferenze del primo
    *s.user.borrow_mut() = "Mario".into();
    assert_eq!(s.user_pref::<Pref>("scrivania").unwrap(), Pref::default());
    s.set_user_pref("scrivania", &Pref { cards: vec!["post_it".into()] }).unwrap();
    *s.user.borrow_mut() = "mario".into();
    assert_eq!(s.user_pref::<Pref>("scrivania").unwrap().cards, vec!["post_it".to_string()]);
    *s.user.borrow_mut() = String::new();
    assert_eq!(s.user_pref::<Pref>("scrivania").unwrap().cards, vec!["da_fare".to_string()]);
}

#[test]
fn anagrafica_vettori() {
    use openfatt_core::model::Carrier;
    let s = Store::open_in_memory().unwrap();
    assert!(s.carriers().unwrap().is_empty());
    let brt = Carrier { name: " Zeta Corriere ".into(), vat_number: "IT01234567890".into(), tracking_url: "https://zeta.example/t/{n}".into(), ..Default::default() };
    let own = Carrier { name: "Mezzo proprio".into(), ..Default::default() };
    s.set_carriers(&[brt.clone(), own.clone(), Carrier::default()]).unwrap();
    let list = s.carriers().unwrap();
    assert_eq!(list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Mezzo proprio", "Zeta Corriere"]);
    let z = s.carrier_named("zeta corriere").unwrap().unwrap();
    assert_eq!(z.tracking_link("A/1").as_deref(), Some("https://zeta.example/t/A%2F1"));
    assert!(s.carrier_named("").unwrap().is_none());
    // nome doppio, indirizzo senza {n}, partita IVA sbagliata: rifiutati
    assert!(s.set_carriers(&[own.clone(), Carrier { name: "MEZZO PROPRIO".into(), ..Default::default() }]).is_err());
    assert!(s.set_carriers(&[Carrier { name: "X".into(), tracking_url: "https://x.it/".into(), ..Default::default() }]).is_err());
    assert!(s.set_carriers(&[Carrier { name: "X".into(), vat_number: "IT!".into(), ..Default::default() }]).is_err());
    assert!(s.set_carriers(&[Carrier { vat_number: "IT01234567890".into(), ..Default::default() }]).is_err());
    assert_eq!(s.carriers().unwrap().len(), 2, "un salvataggio rifiutato non cambia nulla");
}

#[test]
fn autofattura_agricoltore_nel_registro_acquisti() {
    use openfatt_core::vat::Register;
    let s = Store::open_in_memory().unwrap();
    let farmer = s.save_party(&Party { name: "Az. agr. Bianchi".into(), vat_number: "06363391001".into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
    let vid = s.save_vat_code(&VatCode { code: "C64".into(), description: "Compensazione 6,4%".into(), rate: dec!(6.4), active: true, ..Default::default() }).unwrap();
    let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.id == vid).unwrap());
    let mut doc = Document::new(DocKind::SelfInvoice);
    doc.fe_type = "TD01".into();
    doc.date = d(2026, 10, 5);
    doc.party_id = Some(farmer.id);
    doc.lines.push(DocLine { description: "Mele".into(), qty: dec!(500), unit_price: dec!(0.80), vat: v.clone(), ..Default::default() });
    let doc = s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
    // un'integrazione TD17 nello stesso periodo, per confronto: in entrambi i registri
    let mut rc = Document::new(DocKind::SelfInvoice);
    rc.fe_type = "TD17".into();
    rc.date = d(2026, 10, 6);
    rc.party_id = Some(farmer.id);
    let v22 = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    rc.lines.push(DocLine { description: "Servizio estero".into(), qty: dec!(1), unit_price: dec!(100), vat: v22, ..Default::default() });
    s.issue_document(s.save_document(&rc).unwrap().id).unwrap();

    let sales = s.vat_register(Register::Sales, d(2026, 10, 1), d(2026, 10, 31)).unwrap();
    assert!(!sales.iter().any(|r| r.document_id == doc.id), "l'acquisto dall'agricoltore non è una vendita");
    assert_eq!(sales.len(), 1, "resta solo l'integrazione TD17");
    let purchases = s.vat_register(Register::Purchases, d(2026, 10, 1), d(2026, 10, 31)).unwrap();
    let r = purchases.iter().find(|r| r.document_id == doc.id).expect("nel registro acquisti");
    assert_eq!(r.rates[0].tax, dec!(25.60));
    assert!(!r.reverse_charge, "IVA detraibile, nei totali");
    assert_eq!(r.fe_type, "TD01");
}

#[test]
fn regime_del_margine_metodo_analitico() {
    let s = Store::open_in_memory().unwrap();
    let c = s.save_party(&Party { name: "Mario Privato".into(), tax_code: "RSSMRA80A01H501U".into(), ..Default::default() }).unwrap();
    let n5 = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.natura.as_deref() == Some("N5")).unwrap());
    let v22 = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let sell = |kind: DocKind, day: u32, lines: Vec<DocLine>| {
        let mut doc = Document::new(kind);
        doc.date = d(2026, 9, day);
        doc.party_id = Some(c.id);
        doc.lines = lines;
        s.issue_document(s.save_document(&doc).unwrap().id).unwrap()
    };
    // auto usata comprata a 5.000 e venduta a 6.220: margine 1.220, IVA per scorporo 220
    sell(DocKind::Invoice, 2, vec![
        DocLine { description: "Auto usata".into(), qty: dec!(1), unit_price: dec!(6220), unit_cost: dec!(5000), vat: n5.clone(), ..Default::default() },
        DocLine { description: "Passaggio di proprietà".into(), qty: dec!(1), unit_price: dec!(100), vat: v22, ..Default::default() },
    ]);
    // moto venduta sotto costo: margine zero, non riduce gli altri
    sell(DocKind::Invoice, 10, vec![DocLine { description: "Moto usata".into(), qty: dec!(1), unit_price: dec!(1000), unit_cost: dec!(1500), vat: n5.clone(), ..Default::default() }]);
    // bene senza prezzo di acquisto: avviso
    sell(DocKind::Invoice, 12, vec![DocLine { description: "Bici usata".into(), qty: dec!(1), unit_price: dec!(122), vat: n5.clone(), ..Default::default() }]);
    let r = s.margin_scheme(d(2026, 9, 1), d(2026, 9, 30), dec!(22)).unwrap();
    assert_eq!(r.rows.len(), 3, "solo le righe N5");
    assert_eq!(r.margin, dec!(1342));
    assert_eq!((r.taxable, r.tax), (dec!(1100.00), dec!(242.00)));
    assert!(r.rows.iter().any(|x| x.description == "Moto usata" && x.margin.is_zero() && x.note.contains("sotto costo")));
    assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    // la nota di credito che annulla la bici riduce il margine
    sell(DocKind::CreditNote, 20, vec![DocLine { description: "Reso bici usata".into(), qty: dec!(1), unit_price: dec!(122), vat: n5, ..Default::default() }]);
    let r = s.margin_scheme(d(2026, 9, 1), d(2026, 9, 30), dec!(22)).unwrap();
    assert_eq!(r.margin, dec!(1220));
    assert_eq!(r.tax, dec!(220.00));
}

#[test]
fn includi_documenti_solo_i_sospesi_del_cliente() {
    let (s, c, p, v) = setup();
    let other = s.save_party(&Party { name: "Altro Cliente".into(), vat_number: "06363391001".into(), ..Default::default() }).unwrap();
    s.add_manual_stock_move(&StockMove { product_id: p.id, qty: dec!(20), reason: "Carico iniziale".into(), date: d(2026, 1, 1), ..Default::default() }).unwrap();
    // preventivo del cliente, ancora tutto da fatturare
    let q = new_doc(&s, DocKind::Quote, &c, d(2026, 3, 1), vec![line(&p, dec!(2), &v)]);
    // ordine evaso solo in parte con un DDT
    let ord = s.issue_document(new_doc(&s, DocKind::CustomerOrder, &c, d(2026, 3, 2), vec![line(&p, dec!(10), &v)]).id).unwrap();
    let mut ddt = s.transform(&[ord.id], DocKind::DeliveryNote).unwrap();
    ddt.lines[0].qty = dec!(4);
    let ddt = s.issue_document(s.save_document(&ddt).unwrap().id).unwrap();
    // preventivo concluso a mano, preventivo annullato, DDT non emesso, preventivo di un altro cliente
    let mut done = new_doc(&s, DocKind::CustomerOrder, &c, d(2026, 3, 3), vec![line(&p, dec!(1), &v)]);
    done.order_status = OrderStatus::Concluded;
    s.save_document(&done).unwrap();
    let canc = new_doc(&s, DocKind::Quote, &c, d(2026, 3, 4), vec![line(&p, dec!(1), &v)]);
    s.cancel_document(canc.id).unwrap();
    new_doc(&s, DocKind::DeliveryNote, &c, d(2026, 3, 5), vec![line(&p, dec!(1), &v)]);
    new_doc(&s, DocKind::Quote, &other, d(2026, 3, 6), vec![line(&p, dec!(1), &v)]);

    let mut inv = Document::new(DocKind::Invoice);
    inv.date = d(2026, 3, 31);
    inv.party_id = Some(c.id);
    let list = s.includable_documents(&inv).unwrap();
    let ids: Vec<i64> = list.iter().map(|x| x.id).collect();
    assert_eq!(ids, vec![q.id, ord.id, ddt.id], "{:?}", list);
    assert!(list.iter().find(|x| x.id == ord.id).unwrap().partial, "ordine evaso in parte");
    // senza cliente non si propone nulla
    assert!(s.includable_documents(&Document::new(DocKind::Invoice)).unwrap().is_empty());
    // un DDT non si include in un preventivo
    let mut q2 = Document::new(DocKind::Quote);
    q2.party_id = Some(c.id);
    assert!(s.includable_documents(&q2).unwrap().is_empty());

    // inclusione del DDT: righe collegate, fattura differita, nessun secondo scarico
    let stock_before = s.stock_of(p.id).unwrap();
    let rep = s.include_documents(&mut inv, &[ddt.id]).unwrap();
    assert_eq!(rep.lines, 1);
    assert_eq!(inv.fe_type, "TD24");
    assert!(inv.lines.iter().any(|l| l.kind == LineKind::Item && l.source_doc_id == Some(ddt.id) && l.source_line_id.is_some()));
    // il DDT ora è già nel documento: non si propone più
    assert!(!s.includable_documents(&inv).unwrap().iter().any(|x| x.id == ddt.id));
    let inv = s.issue_document(s.save_document(&inv).unwrap().id).unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), stock_before, "la merce del DDT è già scaricata");
    assert_eq!(s.ddt_sources(&inv).unwrap().len(), 1);
    // includere di nuovo lo stesso DDT altrove: niente da riprendere
    let mut inv2 = Document::new(DocKind::Invoice);
    inv2.party_id = Some(c.id);
    assert!(s.include_documents(&mut inv2, &[ddt.id]).is_err());
    // il documento di un altro cliente non si include
    let theirs = s.documents(&DocFilter { party_id: Some(other.id), ..Default::default() }).unwrap();
    assert!(s.include_documents(&mut inv2, &[theirs[0].id]).is_err());
}

#[test]
fn acconto_su_preventivo_e_fattura_di_saldo() {
    let (s, c, p, v22) = setup();
    let v10 = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "10").unwrap());
    // preventivo con due aliquote: 1.000 al 22% e 500 al 10%
    let q = new_doc(&s, DocKind::Quote, &c, d(2026, 11, 15), vec![
        DocLine { description: "Costruzione semiasse".into(), qty: dec!(1), unit_price: dec!(1000), vat: v22.clone(), ..Default::default() },
        DocLine { product_id: Some(p.id), description: "Montaggio".into(), qty: dec!(1), unit_price: dec!(500), vat: v10.clone(), ..Default::default() },
    ]);
    // acconto del 30%: 450, diviso 300 + 150, con il riferimento al preventivo
    let dp = s.down_payment_from(q.id, dec!(30), true).unwrap();
    assert_eq!(dp.kind, DocKind::DownPaymentInvoice);
    assert_eq!(dp.down_payment_of, Some(q.id));
    let items: Vec<&DocLine> = dp.lines.iter().filter(|l| l.kind == LineKind::Item).collect();
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|l| l.description.starts_with(&format!("Acconto su preventivo n. {} del 15/11/2026", q.number_label()))), "{:?}", items);
    assert!(items.iter().all(|l| l.source_doc_id.is_none()), "la riga d'acconto non è una detrazione");
    let t = openfatt_core::calc::compute(&dp).unwrap();
    assert_eq!(t.taxable, dec!(450));
    assert_eq!(t.tax, dec!(81)); // 300*22% + 150*10%
    assert!(s.down_payment_from(q.id, dec!(2000), false).is_err(), "acconto oltre l'imponibile");
    let dp = s.issue_document(dp.id).unwrap();
    // il preventivo resta in sospeso; per una fattura è proposto anche l'acconto
    let mut probe = Document::new(DocKind::Invoice);
    probe.party_id = Some(c.id);
    let sugg = s.includable_documents(&probe).unwrap();
    assert!(sugg.iter().any(|x| x.id == q.id) && sugg.iter().any(|x| x.id == dp.id && x.down_payment == Some(dec!(450))), "{:?}", sugg);

    // percorso 1: dal preventivo la fattura di saldo detrae da sola l'acconto
    let saldo = s.transform(&[q.id], DocKind::Invoice).unwrap();
    let t = openfatt_core::calc::compute(&saldo).unwrap();
    assert_eq!(t.taxable, dec!(1050), "1.500 di lavoro meno 450 di acconto");
    assert!(saldo.related.iter().any(|r| r.kind == "FATTURA" && r.number == dp.number_label()));
    s.delete_document(saldo.id).unwrap();

    // percorso 2: dall'acconto la fattura di saldo riprende il lavoro del preventivo
    let saldo = s.transform(&[dp.id], DocKind::Invoice).unwrap();
    let t = openfatt_core::calc::compute(&saldo).unwrap();
    assert_eq!(t.taxable, dec!(1050));
    assert!(saldo.lines.iter().any(|l| l.source_doc_id == Some(q.id) && l.source_line_id.is_some()));
    s.delete_document(saldo.id).unwrap();

    // percorso 3: in una fattura nuova "Includi documenti" con il preventivo detrae l'acconto
    let mut inv = Document::new(DocKind::Invoice);
    inv.party_id = Some(c.id);
    let rep = s.include_documents(&mut inv, &[q.id]).unwrap();
    assert_eq!(rep.lines, 2);
    assert_eq!(rep.deducted, vec![dp.number_label()]);
    assert_eq!(openfatt_core::calc::compute(&inv).unwrap().taxable, dec!(1050));
    let inv = s.issue_document(s.save_document(&inv).unwrap().id).unwrap();
    // tutto fatturato e detratto: non resta nulla in sospeso
    let mut probe = Document::new(DocKind::Invoice);
    probe.party_id = Some(c.id);
    assert!(s.includable_documents(&probe).unwrap().is_empty(), "{:?}", s.includable_documents(&probe).unwrap());
    let _ = inv;
}

/// Fattura elettronica di un fornitore verso di noi, con i DDT citati.
fn supplier_invoice(code: &str, qty: rust_decimal::Decimal, number: &str, ddt: Option<(&str, NaiveDate)>) -> (openfatt_fatturapa::FatturaElettronica, Vec<u8>) {
    let supplier = Company { name: "Fornitore Spa".into(), vat_country: "IT".into(), vat_number: "06363391001".into(), regime_fiscale: "RF01".into(), address: "Via F".into(), civic: "1".into(), zip: "20100".into(), city: "Milano".into(), province: "MI".into(), country: "IT".into(), ..Default::default() };
    let mut doc = Document::new(DocKind::Invoice);
    doc.number = Some(number.parse().unwrap());
    doc.status = DocStatus::Issued;
    doc.date = d(2026, 11, 30);
    doc.party = Party { name: "Noi Srl".into(), vat_number: "12345678903".into(), address: "Via N".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), sdi_code: "ABCDEFG".into(), ..Default::default() };
    let v = VatRef { vat_id: None, rate: dec!(22), natura: None, legal_ref: String::new(), split: false };
    doc.lines.push(DocLine { code: code.into(), description: "Viti".into(), qty, unit_price: dec!(2), vat: v, ..Default::default() });
    let t = openfatt_core::calc::compute(&doc).unwrap();
    let refs = ddt.map(|(n, dt)| vec![openfatt_fatturapa::DdtRef { number: n.into(), date: Some(dt), line_indexes: vec![0] }]).unwrap_or_default();
    let g = openfatt_fatturapa::generate(&supplier, &doc, &t, &openfatt_fatturapa::BuildOptions { progressivo: format!("F{}", number), ddt_refs: refs, ..Default::default() }).unwrap();
    assert!(g.is_sendable(), "{:?}", g.issues);
    (g.fattura, g.xml.into_bytes())
}

#[test]
fn fattura_del_fornitore_non_ricarica_la_merce_del_ddt() {
    let s = Store::open_in_memory().unwrap();
    let sup = s.save_party(&Party { name: "Fornitore Spa".into(), vat_number: "06363391001".into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
    let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let p = s.save_product(&Product { code: "VITI8".into(), description: "Viti M8".into(), manage_stock: true, ..Default::default() }).unwrap();
    // la merce arriva con il DDT 77 del 20/11: arrivo merce emesso, magazzino carico subito
    let mut arr = Document::new(DocKind::GoodsReceipt);
    arr.date = d(2026, 11, 21);
    arr.party_id = Some(sup.id);
    arr.external_number = "77".into();
    arr.lines.push(DocLine { product_id: Some(p.id), code: p.code.clone(), description: "Viti M8".into(), qty: dec!(100), unit_price: dec!(2), vat: v.clone(), ..Default::default() });
    let arr = s.issue_document(s.save_document(&arr).unwrap().id).unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(100));
    // a fine mese arriva la fattura elettronica che cita il DDT 77 del 20/11
    let (f, xml) = supplier_invoice("VITI8", dec!(100), "501", Some(("0077", d(2026, 11, 20))));
    let id = s.import_incoming("IT06363391001_F501.xml", &xml, None, &f, "9").unwrap().unwrap();
    let docs = s.register_incoming(id).unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(100), "la merce non si carica due volte");
    let inv = s.document(docs[0]).unwrap();
    assert_eq!(inv.lines[0].source_doc_id, Some(arr.id));
    assert!(inv.internal_notes.contains("già caricata con l'arrivo"), "{}", inv.internal_notes);
    // l'arrivo risulta fatturato: non si propone più
    let mut probe = Document::new(DocKind::PurchaseInvoice);
    probe.party_id = Some(sup.id);
    assert!(s.includable_documents(&probe).unwrap().is_empty());

    // altra merce arrivata (DDT 80) e fattura che NON cita il DDT: carica e avvisa
    let mut arr2 = Document::new(DocKind::GoodsReceipt);
    arr2.date = d(2026, 11, 25);
    arr2.party_id = Some(sup.id);
    arr2.external_number = "80".into();
    arr2.lines.push(DocLine { product_id: Some(p.id), code: p.code.clone(), description: "Viti M8".into(), qty: dec!(10), unit_price: dec!(2), vat: v, ..Default::default() });
    s.issue_document(s.save_document(&arr2).unwrap().id).unwrap();
    let (f, xml) = supplier_invoice("VITI8", dec!(10), "502", None);
    let id = s.import_incoming("IT06363391001_F502.xml", &xml, None, &f, "10").unwrap().unwrap();
    let inv = s.document(s.register_incoming(id).unwrap()[0]).unwrap();
    assert!(inv.internal_notes.contains("arrivi merce del fornitore non ancora fatturati"), "{}", inv.internal_notes);
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(120), "senza DDT citato non si indovina: carica e avvisa");
}

#[test]
fn fattura_del_fornitore_con_arrivo_parziale() {
    let s = Store::open_in_memory().unwrap();
    let sup = s.save_party(&Party { name: "Fornitore Spa".into(), vat_number: "06363391001".into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
    let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let p = s.save_product(&Product { code: "VITI8".into(), description: "Viti M8".into(), manage_stock: true, ..Default::default() }).unwrap();
    // con il DDT 77 ne sono arrivate 60 (numero scritto "DDT 77" nell'arrivo)
    let mut arr = Document::new(DocKind::GoodsReceipt);
    arr.date = d(2026, 11, 21);
    arr.party_id = Some(sup.id);
    arr.external_number = "DDT 77".into();
    arr.lines.push(DocLine { product_id: Some(p.id), code: p.code.clone(), description: "Viti M8".into(), qty: dec!(60), unit_price: dec!(2), vat: v, ..Default::default() });
    s.issue_document(s.save_document(&arr).unwrap().id).unwrap();
    // la fattura ne riporta 100 citando il DDT 0077
    let (f, xml) = supplier_invoice("VITI8", dec!(100), "601", Some(("0077", d(2026, 11, 20))));
    let id = s.import_incoming("IT06363391001_F601.xml", &xml, None, &f, "11").unwrap().unwrap();
    let inv = s.document(s.register_incoming(id).unwrap()[0]).unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(100), "60 dall'arrivo e 40 dalla fattura");
    // importi invariati rispetto alla fattura del fornitore
    let t = openfatt_core::calc::compute(&inv).unwrap();
    assert_eq!(t.taxable, dec!(200));
    assert_eq!(inv.lines.iter().filter(|l| l.kind == LineKind::Item).count(), 2);
    assert!(inv.internal_notes.contains("ne erano arrivati 60"), "{}", inv.internal_notes);
}

#[test]
fn preventivo_iva_compresa_in_fattura_a_prezzi_netti() {
    let (s, c, _p, v) = setup();
    let mut q = Document::new(DocKind::Quote);
    q.party_id = Some(c.id);
    q.prices_include_vat = true;
    q.lines.push(DocLine { description: "Lavoro".into(), qty: dec!(1), unit_price: dec!(122), vat: v.clone(), ..Default::default() });
    let q = s.save_document(&q).unwrap();
    let mut inv = Document::new(DocKind::Invoice);
    inv.party_id = Some(c.id);
    s.include_documents(&mut inv, &[q.id]).unwrap();
    let t = openfatt_core::calc::compute(&inv).unwrap();
    assert_eq!((t.taxable, t.total), (dec!(100), dec!(122)), "stesso imponibile del preventivo");
    // valuta diversa: rifiutato
    let mut usd = Document::new(DocKind::Invoice);
    usd.party_id = Some(c.id);
    usd.currency = "USD".into();
    usd.exchange_rate = dec!(1.1);
    assert!(s.include_documents(&mut usd, &[q.id]).is_err());
}

/// Tempo dei documenti in sospeso con molti DDT già fatturati (prova di carico, a mano:
/// cargo test --release -p openfatt-store -- --ignored carico_includi --nocapture).
#[test]
#[ignore]
fn carico_includi_documenti() {
    let (s, c, p, v) = setup();
    let mut ids = Vec::new();
    for i in 0..1500u32 {
        let ddt = new_doc(&s, DocKind::DeliveryNote, &c, d(2026, 1, 1) + chrono::Duration::days((i / 10) as i64), vec![line(&p, dec!(1), &v), line(&p, dec!(2), &v)]);
        ids.push(s.issue_document(ddt.id).unwrap().id);
    }
    for chunk in ids.chunks(50) {
        let inv = s.transform(chunk, DocKind::Invoice).unwrap();
        s.save_document(&inv).unwrap();
    }
    let mut inv = Document::new(DocKind::Invoice);
    inv.party_id = Some(c.id);
    let t = std::time::Instant::now();
    let n = s.includable_documents(&inv).unwrap().len();
    println!("documenti in sospeso: {} in {:?}", n, t.elapsed());
    assert_eq!(n, 0);
}

#[test]
fn acconto_sul_preventivo_detratto_fatturando_il_ddt() {
    let (s, c, p, v) = setup();
    s.add_manual_stock_move(&StockMove { product_id: p.id, qty: dec!(50), reason: "Carico iniziale".into(), date: d(2026, 1, 1), ..Default::default() }).unwrap();
    // preventivo da 1.000 (100 x 10), acconto del 20%, poi ordine e DDT
    let q = s.issue_document(new_doc(&s, DocKind::Quote, &c, d(2026, 10, 1), vec![line(&p, dec!(100), &v)]).id).unwrap();
    let dp = s.issue_document(s.down_payment_from(q.id, dec!(20), true).unwrap().id).unwrap();
    let ord = s.issue_document(s.transform(&[q.id], DocKind::CustomerOrder).unwrap().id).unwrap();
    let ddt = s.issue_document(s.transform(&[ord.id], DocKind::DeliveryNote).unwrap().id).unwrap();
    // fattura dal DDT: l'acconto del preventivo si detrae da solo
    let inv = s.transform(&[ddt.id], DocKind::Invoice).unwrap();
    assert_eq!(openfatt_core::calc::compute(&inv).unwrap().taxable, dec!(800), "1.000 di merce meno 200 di acconto");
    assert!(inv.related.iter().any(|r| r.kind == "FATTURA" && r.number == dp.number_label()));
    s.delete_document(inv.id).unwrap();
    // lo stesso includendo il DDT in una fattura nuova
    let mut inv = Document::new(DocKind::Invoice);
    inv.party_id = Some(c.id);
    let rep = s.include_documents(&mut inv, &[ddt.id]).unwrap();
    assert_eq!(rep.deducted, vec![dp.number_label()]);
    assert_eq!(openfatt_core::calc::compute(&inv).unwrap().taxable, dec!(800));
}

/// Il flusso descritto dal cliente: preventivo "maglia" da 20 €, fattura d'acconto da 5 €
/// fatta da "Includi documenti", fattura di saldo che riprende il preventivo e detrae l'acconto.
#[test]
fn flusso_cliente_preventivo_acconto_saldo() {
    let (s, c, _p, v) = setup();
    let q = s.issue_document(new_doc(&s, DocKind::Quote, &c, d(2026, 11, 15), vec![DocLine { description: "maglia".into(), qty: dec!(1), unit_price: dec!(20), vat: v.clone(), ..Default::default() }]).id).unwrap();
    // fattura d'acconto nuova: "Includi documenti" propone il preventivo
    let mut dp = Document::new(DocKind::DownPaymentInvoice);
    dp.date = d(2026, 11, 16);
    dp.party_id = Some(c.id);
    let offers = s.includable_documents(&dp).unwrap();
    assert_eq!(offers.iter().map(|x| x.id).collect::<Vec<_>>(), vec![q.id]);
    s.fill_down_payment(&mut dp, q.id, dec!(5), false).unwrap();
    assert_eq!(dp.down_payment_of, Some(q.id));
    assert_eq!(dp.lines[0].description, format!("Acconto su preventivo n. {} del 15/11/2026", q.number_label()));
    assert!(s.fill_down_payment(&mut dp, q.id, dec!(5), false).is_err(), "una sola volta");
    assert!(s.includable_documents(&dp).unwrap().is_empty(), "già collegata al preventivo");
    let dp = s.issue_document(s.save_document(&dp).unwrap().id).unwrap();

    // fattura di saldo: proposti sia il preventivo sia l'acconto, con il suo preventivo
    let mut inv = Document::new(DocKind::Invoice);
    inv.date = d(2026, 11, 30);
    inv.party_id = Some(c.id);
    let offers = s.includable_documents(&inv).unwrap();
    assert_eq!(offers.iter().map(|x| x.id).collect::<Vec<_>>(), vec![q.id, dp.id]);
    assert!(offers[1].note.starts_with("acconto su preventivo n."), "{}", offers[1].note);
    // solo l'acconto: errore, va scelto il preventivo
    let err = s.include_documents(&mut inv.clone(), &[dp.id]).unwrap_err().to_string();
    assert!(err.contains("selezionare il preventivo"), "{}", err);
    // il preventivo porta con sé l'acconto: Rif. preventivo, maglia 20, acconto -5 = 15 + IVA
    let rep = s.include_documents(&mut inv, &[q.id]).unwrap();
    assert_eq!(rep.deducted, vec![dp.number_label()]);
    let texts: Vec<String> = inv.lines.iter().map(|l| l.description.clone()).collect();
    assert_eq!(texts, vec![
        format!("Rif. Preventivo n. {} del 15/11/2026", q.number_label()),
        "maglia".to_string(),
        format!("Acconto rif. fattura n. {} del 16/11/2026", dp.number_label()),
    ]);
    let t = openfatt_core::calc::compute(&inv).unwrap();
    assert_eq!((t.taxable, t.tax), (dec!(15), dec!(3.30)));
    // scegliendo entrambi va bene lo stesso, senza detrarre due volte
    let mut inv2 = Document::new(DocKind::Invoice);
    inv2.party_id = Some(c.id);
    s.include_documents(&mut inv2, &[q.id, dp.id]).unwrap();
    assert_eq!(openfatt_core::calc::compute(&inv2).unwrap().taxable, dec!(15));
}

/// Prepara su un archivio dimostrativo esistente lo scenario del cliente per le catture
/// dello schermo: OPENFATT_SCENARIO=percorso.gadb cargo test -p openfatt-store -- --ignored scenario_catture
#[test]
#[ignore]
fn scenario_catture() {
    let Ok(path) = std::env::var("OPENFATT_SCENARIO") else { return };
    let s = Store::open(std::path::Path::new(&path)).unwrap();
    let c = s.parties(&PartyFilter::default()).unwrap().into_iter().find(|p| p.name.starts_with("Rossi")).unwrap();
    let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let today = chrono::Local::now().date_naive();
    let mut q = Document::new(DocKind::Quote);
    q.date = today;
    q.party_id = Some(c.id);
    q.lines.push(DocLine { description: "maglia".into(), qty: dec!(1), unit_price: dec!(20), vat: v.clone(), ..Default::default() });
    let q = s.issue_document(s.save_document(&q).unwrap().id).unwrap();
    let mut empty = Document::new(DocKind::DownPaymentInvoice);
    empty.party_id = Some(c.id);
    let empty = s.save_document(&empty).unwrap();
    let mut dp = Document::new(DocKind::DownPaymentInvoice);
    dp.party_id = Some(c.id);
    s.fill_down_payment(&mut dp, q.id, dec!(5), false).unwrap();
    let dp = s.issue_document(s.save_document(&dp).unwrap().id).unwrap();
    let mut inv = Document::new(DocKind::Invoice);
    inv.party_id = Some(c.id);
    let inv = s.save_document(&inv).unwrap();
    println!("SCENARIO preventivo={} acconto_vuoto={} acconto={} fattura={}", q.id, empty.id, dp.id, inv.id);
}
