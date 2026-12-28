//! Prove delle fatture elettroniche ricevute, delle ricevute PEC e delle scadenze dei fornitori.

use chrono::NaiveDate;
use openfatt_core::dec;
use openfatt_core::model::*;

use super::*;
use crate::{Direction, EInvoiceStatus, PecReceipt};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

const US: &str = "12345678903";
const SUPPLIER: &str = "06363391001";

/// Fattura di un fornitore, scritta come la scriverebbe un altro programma. `lines`: codice del
/// fornitore, EAN, descrizione, prezzo; `dues`: scadenza, importo, IBAN.
fn received(td: &str, number: &str, lines: &[(&str, &str, &str, &str)], summary: (&str, &str), dues: &[(&str, &str, &str)]) -> String {
    let code = |kind: &str, v: &str| if v.is_empty() { String::new() } else { format!("<CodiceArticolo><CodiceTipo>{}</CodiceTipo><CodiceValore>{}</CodiceValore></CodiceArticolo>", kind, v) };
    let rows: String = lines
        .iter()
        .enumerate()
        .map(|(i, (sku, ean, text, price))| {
            format!(
                "<DettaglioLinee><NumeroLinea>{}</NumeroLinea>{}{}<Descrizione>{}</Descrizione><Quantita>1.00</Quantita><PrezzoUnitario>{p}</PrezzoUnitario><PrezzoTotale>{p}</PrezzoTotale><AliquotaIVA>22.00</AliquotaIVA></DettaglioLinee>",
                i + 1,
                code("INTERNO", sku),
                code("EAN", ean),
                text,
                p = price
            )
        })
        .collect();
    let pay: String = dues
        .iter()
        .map(|(date, amount, iban)| {
            format!(
                "<DettaglioPagamento><ModalitaPagamento>MP05</ModalitaPagamento><DataScadenzaPagamento>{}</DataScadenzaPagamento><ImportoPagamento>{}</ImportoPagamento>{}</DettaglioPagamento>",
                date,
                amount,
                if iban.is_empty() { String::new() } else { format!("<IBAN>{}</IBAN>", iban) }
            )
        })
        .collect();
    let pay = if pay.is_empty() { pay } else { format!("<DatiPagamento><CondizioniPagamento>TP01</CondizioniPagamento>{}</DatiPagamento>", pay) };
    format!(
        "<FatturaElettronicaBody><DatiGenerali><DatiGeneraliDocumento><TipoDocumento>{}</TipoDocumento><Divisa>EUR</Divisa><Data>2026-09-30</Data><Numero>{}</Numero></DatiGeneraliDocumento></DatiGenerali>\
         <DatiBeniServizi>{}<DatiRiepilogo><AliquotaIVA>22.00</AliquotaIVA><ImponibileImporto>{}</ImponibileImporto><Imposta>{}</Imposta></DatiRiepilogo></DatiBeniServizi>{}</FatturaElettronicaBody>",
        td, number, rows, summary.0, summary.1, pay
    )
}

fn file(supplier: &str, bodies: &str) -> Vec<u8> {
    let party = |vat: &str, name: &str| {
        format!(
            "<DatiAnagrafici><IdFiscaleIVA><IdPaese>IT</IdPaese><IdCodice>{}</IdCodice></IdFiscaleIVA><Anagrafica><Denominazione>{}</Denominazione></Anagrafica>{}</DatiAnagrafici><Sede><Indirizzo>Via Prova 1</Indirizzo><CAP>38122</CAP><Comune>Trento</Comune><Provincia>TN</Provincia><Nazione>IT</Nazione></Sede>",
            vat,
            name,
            if name == "Noi Srl" { "" } else { "<RegimeFiscale>RF01</RegimeFiscale>" }
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><p:FatturaElettronica versione=\"FPR12\" xmlns:p=\"http://ivaservizi.agenziaentrate.gov.it/docs/xsd/fatture/v1.2\"><FatturaElettronicaHeader>\
         <DatiTrasmissione><IdTrasmittente><IdPaese>IT</IdPaese><IdCodice>01234567890</IdCodice></IdTrasmittente><ProgressivoInvio>1</ProgressivoInvio><FormatoTrasmissione>FPR12</FormatoTrasmissione><CodiceDestinatario>ABCDEFG</CodiceDestinatario></DatiTrasmissione>\
         <CedentePrestatore>{}</CedentePrestatore><CessionarioCommittente>{}</CessionarioCommittente></FatturaElettronicaHeader>{}</p:FatturaElettronica>",
        party(supplier, "Fornitore Spa"),
        party(US, "Noi Srl"),
        bodies
    )
    .into_bytes()
}

/// Importa un file e ne restituisce l'id.
fn import(s: &Store, name: &str, xml: &[u8]) -> i64 {
    let (f, x) = openfatt_fatturapa::read_any(xml).unwrap();
    s.import_incoming(name, &x, None, &f, "").unwrap().unwrap()
}

fn company(s: &Store) {
    s.set_company(&Company { name: "Noi Srl".into(), vat_country: "IT".into(), vat_number: US.into(), regime_fiscale: "RF01".into(), address: "Via N".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), country: "IT".into(), ..Default::default() }).unwrap();
}

const IBAN: &str = "IT60X0542811101000000123456";
const OTHER_IBAN: &str = "IT28W8000000292100645211151";

/// Le scadenze indicate dal fornitore restano quando si modifica il documento per altri motivi;
/// cambiando data, importo o condizione si rifanno.
#[test]
fn scadenze_del_fornitore_restano() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let xml = file(SUPPLIER, &received("TD01", "10", &[("", "", "Merce", "100.00")], ("100.00", "22.00"), &[("2026-10-20", "61.00", ""), ("2026-12-20", "61.00", "")]));
    let id = import(&s, "IT01234567890_a.xml", &xml);
    let doc = s.document(s.register_incoming(id).unwrap()[0]).unwrap();
    let dues = |doc: &Document| doc.due_dates.iter().map(|x| (x.date, x.amount)).collect::<Vec<_>>();
    let given = vec![(d(2026, 10, 20), dec!(61)), (d(2026, 12, 20), dec!(61))];
    assert_eq!(dues(&doc), given);
    // il numero di protocollo è il primo: registrare non ne salta nessuno
    assert_eq!(doc.number, Some(1));
    // una nota interna, un magazzino, una categoria: le scadenze restano quelle
    let doc = s.save_document(&Document { internal_notes: "verificata".into(), ..doc }).unwrap();
    assert_eq!(dues(&doc), given);
    // riportato in bozza e riemesso
    let doc = s.revert_to_draft(doc.id).unwrap();
    assert_eq!(dues(&doc), given);
    let doc = s.issue_document(doc.id).unwrap();
    assert_eq!(dues(&doc), given);
    // importo corretto: stesse date, ripartito in proporzione
    let mut d2 = doc.clone();
    d2.lines[0].unit_price = dec!(200);
    d2.declared_vat.clear();
    let doc = s.save_document(&d2).unwrap();
    assert_eq!(dues(&doc), vec![(d(2026, 10, 20), dec!(122)), (d(2026, 12, 20), dec!(122))]);
    // scelta una condizione di pagamento, valgono le sue scadenze
    let pay = PaymentMethod { name: "30 gg".into(), installments: vec![Installment { days: 30, ..Default::default() }], ..Default::default() };
    let doc = s.save_document(&Document { payment: Some(pay), ..doc }).unwrap();
    assert_eq!(dues(&doc), vec![(d(2026, 10, 30), dec!(244))]);
}

/// "30 giorni fine mese" di una fattura del 31 gennaio scade a fine febbraio, non a fine marzo;
/// una bozza fatta con la regola di prima si corregge quando si salva.
#[test]
fn fine_mese_a_mesi_interi() {
    use openfatt_core::calc::{due_dates, due_dates_by_days};
    let eom = |days: u32, extra: u32| PaymentMethod { name: "x".into(), installments: vec![Installment { days, end_of_month: true, extra_days: extra, ..Default::default() }], ..Default::default() };
    let on = |date: NaiveDate, p: &PaymentMethod| due_dates(date, dec!(100), p)[0].date;
    assert_eq!(on(d(2026, 1, 31), &eom(30, 0)), d(2026, 2, 28));
    assert_eq!(on(d(2026, 1, 30), &eom(30, 0)), d(2026, 2, 28));
    assert_eq!(on(d(2026, 12, 31), &eom(60, 0)), d(2027, 2, 28));
    assert_eq!(on(d(2026, 1, 31), &eom(30, 10)), d(2026, 3, 10));
    assert_eq!(on(d(2026, 5, 15), &eom(30, 0)), d(2026, 6, 30));
    // giorni che non sono mesi interi: si contano
    assert_eq!(on(d(2026, 1, 31), &eom(45, 0)), d(2026, 3, 31));
    let p = eom(30, 0);
    assert_eq!(due_dates_by_days(d(2026, 1, 31), dec!(100), &p)[0].date, d(2026, 3, 31));

    let s = Store::open_in_memory().unwrap();
    let c = s.save_party(&Party { name: "Cliente".into(), ..Default::default() }).unwrap();
    let mut q = Document { party_id: Some(c.id), date: d(2026, 1, 31), payment: Some(p), ..Document::new(DocKind::Invoice) };
    q.lines.push(DocLine { description: "x".into(), qty: dec!(1), unit_price: dec!(100), vat: VatRef { rate: dec!(22), ..Default::default() }, ..Default::default() });
    let q = s.save_document(&q).unwrap();
    assert_eq!(q.due_dates[0].date, d(2026, 2, 28));
    s.conn().execute("UPDATE due_dates SET date = '2026-03-31' WHERE document_id = ?1", [q.id]).unwrap();
    let q = s.save_document(&s.document(q.id).unwrap()).unwrap();
    assert_eq!(q.due_dates[0].date, d(2026, 2, 28), "la bozza vecchia si corregge");
}

/// I codici delle righe sono del fornitore: un nostro articolo con lo stesso codice non basta.
#[test]
fn articoli_riconosciuti_dal_fornitore() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let sup = s.save_party(&Party { name: "Fornitore Spa".into(), vat_number: SUPPLIER.into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
    let other = s.save_party(&Party { name: "Altro".into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
    let product = |code: &str, text: &str, sup_code: &str, sup_id: Option<i64>, ean: &str| {
        s.save_product(&Product { code: code.into(), description: text.into(), supplier_code: sup_code.into(), supplier_id: sup_id, barcode: ean.into(), manage_stock: true, ..Default::default() }).unwrap().id
    };
    let ours_001 = product("001", "Lampada da tavolo", "", None, "");
    let theirs_001 = product("VITE-A", "Vite di Mario", "001", Some(other.id), "");
    let mine = product("BUL", "Bullone zincato", "B-77", Some(sup.id), "");
    let by_ean = product("ROND", "Rondella", "", None, "8001234567897");
    let alike = product("002", "Staffa angolare zincata", "", None, "");
    let xml = file(
        SUPPLIER,
        &received(
            "TD01",
            "11",
            &[("001", "", "Tubo in rame", "10.00"), ("B-77", "", "Bull. zinc.", "10.00"), ("R9", "8001234567897", "Rondelle M8", "10.00"), ("002", "", "Staffa angolare 40x40", "10.00")],
            ("40.00", "8.80"),
            &[],
        ),
    );
    let doc = s.document(s.register_incoming(import(&s, "IT01234567890_b.xml", &xml)).unwrap()[0]).unwrap();
    let got: Vec<Option<i64>> = doc.lines.iter().map(|l| l.product_id).collect();
    assert_eq!(got, [None, Some(mine), Some(by_ean), Some(alike)]);
    assert_eq!(s.stock_of(ours_001).unwrap(), dec!(0), "la lampada non c'entra");
    assert_eq!(s.stock_of(theirs_001).unwrap(), dec!(0));
    assert_eq!(s.stock_of(mine).unwrap(), dec!(1));
}

/// Un IBAN diverso da quello in anagrafica si segnala e non lo sostituisce; per un fornitore
/// nuovo si prende dalla fattura.
#[test]
fn iban_della_fattura() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let one = |n: &str, iban: &str| file(SUPPLIER, &received("TD01", n, &[("", "", "Merce", "100.00")], ("100.00", "22.00"), &[("2026-10-20", "122.00", iban)]));
    let a = s.document(s.register_incoming(import(&s, "IT01234567890_c.xml", &one("1", IBAN))).unwrap()[0]).unwrap();
    let sup = s.party(a.party_id.unwrap()).unwrap().unwrap();
    assert_eq!(sup.iban, IBAN);
    assert!(a.internal_notes.is_empty(), "{}", a.internal_notes);
    let b = s.document(s.register_incoming(import(&s, "IT01234567890_d.xml", &one("2", OTHER_IBAN))).unwrap()[0]).unwrap();
    assert!(b.internal_notes.contains(OTHER_IBAN) && b.internal_notes.contains("diverso da quello in anagrafica"), "{}", b.internal_notes);
    assert_eq!(s.party(sup.id).unwrap().unwrap().iban, IBAN);
}

/// Scadenze e riepilogo IVA che non tornano: si registra, ma si dice.
#[test]
fn differenze_dichiarate() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let xml = file(SUPPLIER, &received("TD01", "12", &[("", "", "Merce", "100.00")], ("150.00", "33.00"), &[("2026-10-20", "183.00", "")]));
    let doc = s.document(s.register_incoming(import(&s, "IT01234567890_e.xml", &xml)).unwrap()[0]).unwrap();
    assert!(doc.internal_notes.contains("il fornitore ha dichiarato € 150,00") || doc.internal_notes.contains("il fornitore ha dichiarato 150,00"), "{}", doc.internal_notes);
    assert!(doc.internal_notes.contains("le scadenze indicate dal fornitore fanno"), "{}", doc.internal_notes);
}

/// Un file con più fatture: si vede quante sono, si registrano tutte, e se una c'era già si
/// registrano solo le altre.
#[test]
fn lotto_di_fatture() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let body = |n: &str| received("TD01", n, &[("", "", "Merce", "100.00")], ("100.00", "22.00"), &[]);
    let xml = file(SUPPLIER, &format!("{}{}{}", body("21"), body("22"), body("23")));
    let sup = s.save_party(&Party { name: "Fornitore Spa".into(), vat_number: SUPPLIER.into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
    // la 22 è già stata registrata a mano
    let mut m = Document { party_id: Some(sup.id), date: d(2026, 9, 30), external_number: "N. 0022".into(), ..Document::new(DocKind::PurchaseInvoice) };
    m.lines.push(DocLine { description: "a mano".into(), qty: dec!(1), unit_price: dec!(100), ..Default::default() });
    s.save_document(&m).unwrap();
    let id = import(&s, "IT01234567890_f.xml", &xml);
    let e = s.einvoice(id).unwrap();
    assert_eq!((e.doc_number.as_str(), e.total), ("21 (+2)", dec!(366)));
    let docs = s.register_incoming(id).unwrap();
    let numbers: Vec<String> = docs.iter().map(|i| s.document(*i).unwrap().external_number).collect();
    assert_eq!(numbers, ["21", "23"]);
}

/// Copia di una nostra integrazione restituita dallo SdI: si collega a quella e non diventa un
/// acquisto; una che non troviamo non si registra, e si può togliere dalle fatture da registrare.
#[test]
fn copie_delle_autofatture() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let body = received("TD16", "5/A", &[("", "", "Integrazione", "100.00")], ("100.00", "22.00"), &[]);
    // la nostra integrazione, inviata
    let doc = s.save_document(&Document { date: d(2026, 9, 30), ..Document::new(DocKind::SelfInvoice) }).unwrap();
    s.conn()
        .execute("INSERT INTO einvoices(direction, document_id, file_name, status, xml, hash, doc_type, doc_number, doc_date, total, created_at) VALUES ('OUT', ?1, 'IT12345678903_1.xml', 'CONSEGNATA', X'00', 'h', 'TD16', '5/A', '2026-09-30', '122', '2026-10-01 10:00:00')", [doc.id])
        .unwrap();
    let copy = s.einvoice(import(&s, "IT12345678903_1.xml", &file(SUPPLIER, &body))).unwrap();
    assert_eq!((copy.status, copy.document_id), (EInvoiceStatus::Registered, Some(doc.id)));
    assert!(copy.is_own_copy());
    // un'altra, fatta con un altro programma
    let xml = file(SUPPLIER, &received("TD17", "9", &[("", "", "Integrazione", "50.00")], ("50.00", "11.00"), &[]));
    let id = import(&s, "IT12345678903_2.xml", &xml);
    let err = s.register_incoming(id).unwrap_err().to_string();
    assert!(err.contains("non un acquisto"), "{}", err);
    assert!(s.documents(&DocFilter { kinds: vec![DocKind::PurchaseInvoice], ..Default::default() }).unwrap().is_empty());
    assert_eq!(s.mark_incoming_registered(id).unwrap(), None);
    assert!(s.einvoice(id).unwrap().is_marked_by_hand());
    s.mark_incoming_received(id).unwrap();
    assert_eq!(s.einvoice(id).unwrap().status, EInvoiceStatus::Received);
    // quella collegata alla nostra integrazione invece resta com'è
    assert!(s.mark_incoming_received(copy.id).is_err());
}

/// "Segna come già registrata" trova l'acquisto scritto a mano.
#[test]
fn gia_registrata_a_mano() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let sup = s.save_party(&Party { name: "Fornitore Spa".into(), vat_number: SUPPLIER.into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
    let mut m = Document { party_id: Some(sup.id), date: d(2026, 9, 30), external_number: "31".into(), ..Document::new(DocKind::PurchaseInvoice) };
    m.lines.push(DocLine { description: "a mano".into(), qty: dec!(1), unit_price: dec!(100), ..Default::default() });
    let m = s.save_document(&m).unwrap();
    let id = import(&s, "IT01234567890_g.xml", &file(SUPPLIER, &received("TD01", "31", &[("", "", "Merce", "100.00")], ("100.00", "22.00"), &[])));
    assert_eq!(s.mark_incoming_registered(id).unwrap(), Some(m.id));
    assert!(s.register_incoming(id).is_err(), "non si registra due volte");
}

/// Data di registrazione IVA: l'arrivo della fattura, o quella scelta a mano.
#[test]
fn registrazione_iva_degli_acquisti() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let xml = file(SUPPLIER, &received("TD01", "41", &[("", "", "Merce", "100.00")], ("100.00", "22.00"), &[]));
    let (f, x) = openfatt_fatturapa::read_any(&xml).unwrap();
    let arrived = d(2026, 10, 9).and_hms_opt(8, 30, 0);
    let id = s.import_incoming_at("IT01234567890_h.xml", &x, None, &f, "", arrived).unwrap().unwrap();
    let doc = s.document(s.register_incoming(id).unwrap()[0]).unwrap();
    let month = |m: u32| s.vat_register(openfatt_core::vat::Register::Purchases, d(2026, m, 1), d(2026, m, 28) + chrono::Duration::days(if m == 9 { 2 } else { 3 })).unwrap().len();
    assert_eq!(s.purchase_date(doc.id, doc.date), d(2026, 10, 9));
    assert_eq!((month(9), month(10)), (0, 1));
    // arrivata entro il 15: si può contare in settembre
    let doc = s.save_document(&Document { registered: Some(d(2026, 9, 30)), ..doc }).unwrap();
    assert_eq!((month(9), month(10)), (1, 0));
    s.save_document(&Document { registered: None, ..doc }).unwrap();
    assert_eq!((month(9), month(10)), (0, 1));
}

fn text<T: std::fmt::Debug>(r: Result<T>) -> String {
    r.unwrap_err().to_string()
}

fn ns(name: &str, code: &str, sdi: u32, day: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><types:NotificaScarto xmlns:types="http://www.fatturapa.gov.it/sdi/messaggi/v1.0" versione="1.0"><IdentificativoSdI>{}</IdentificativoSdI><NomeFile>{}</NomeFile><DataOraRicezione>{}T10:00:00Z</DataOraRicezione><ListaErrori><Errore><Codice>{}</Codice><Descrizione>x</Descrizione></Errore></ListaErrori><MessageId>2</MessageId></types:NotificaScarto>"#,
        sdi, name, day, code
    )
}

fn rc(name: &str, sdi: u32, day: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><types:RicevutaConsegna xmlns:types="http://www.fatturapa.gov.it/sdi/messaggi/v1.0" versione="1.0"><IdentificativoSdI>{}</IdentificativoSdI><NomeFile>{}</NomeFile><DataOraRicezione>{day}T10:00:00Z</DataOraRicezione><DataOraConsegna>{day}T10:01:00Z</DataOraConsegna><MessageId>1</MessageId></types:RicevutaConsegna>"#,
        sdi, name
    )
}

fn notify(s: &Store, file: &str, xml: &str) -> Result<Option<i64>> {
    s.apply_notification(file, &openfatt_fatturapa::notify::parse_notification(xml).unwrap(), xml.as_bytes())
}

/// Una fattura emessa con il suo file pronto, creato quel giorno.
fn ready(s: &Store, name: &str, created: &str) -> (Document, i64) {
    company(s);
    let c = s.save_party(&Party { name: "Acme Spa".into(), vat_number: SUPPLIER.into(), ..Default::default() }).unwrap();
    let vat = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let doc = Document { party_id: Some(c.id), date: d(2026, 9, 30), lines: vec![DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat, ..Default::default() }], ..Document::new(DocKind::Invoice) };
    let doc = s.issue_document(s.save_document(&doc).unwrap().id).unwrap();
    s.conn()
        .execute("INSERT INTO einvoices(direction, document_id, file_name, status, xml, hash, doc_type, doc_number, doc_date, total, created_at) VALUES ('OUT', ?1, ?2, 'DA_INVIARE', X'00', 'h', 'TD01', '1', '2026-09-30', '122', ?3)", rusqlite::params![doc.id, name, created])
        .unwrap();
    let id = s.conn().last_insert_rowid();
    (doc, id)
}

/// Il nome del file era già stato usato prima di ripristinare una copia: partita una volta sola,
/// la fattura è scartata davvero e si rigenera con un altro nome.
#[test]
fn nome_del_file_gia_usato_da_un_altro_invio() {
    let s = Store::open_in_memory().unwrap();
    let name = "IT12345678903_0000A.xml";
    let (_, id) = ready(&s, name, "2026-10-01 10:00:00");
    s.begin_einvoice_sending(id, false).unwrap();
    s.mark_einvoice_unsure(id, "Invio interrotto, esito sconosciuto").unwrap();
    // la ricevuta del gestore per un vecchio invio con lo stesso nome non toglie il dubbio
    let at = |m: u32, day: u32| d(2026, m, day).and_hms_opt(9, 0, 0);
    assert_eq!(s.apply_pec_receipt(name, PecReceipt::Accepted, "m0", "", at(9, 12)).unwrap(), None);
    assert!(s.einvoice(id).unwrap().unsure);
    s.apply_pec_receipt(name, PecReceipt::Accepted, "m1", "", at(10, 1)).unwrap();
    // la vecchia ricevuta di quel nome, riletta dalla PEC: è di prima che la fattura esistesse
    let e = notify(&s, "IT12345678903_0000A_RC_001.xml", &rc(name, 40, "2026-09-12")).unwrap_err().to_string();
    assert!(e.contains("prima che questa fattura venisse creata"), "{}", e);
    assert_eq!(s.einvoice(id).unwrap().status, EInvoiceStatus::Sent);
    notify(&s, "IT12345678903_0000A_NS_002.xml", &ns(name, "00002", 90, "2026-10-01")).unwrap().unwrap();
    let e = s.einvoice(id).unwrap();
    assert_eq!((e.status, e.sdi_id.as_str()), (EInvoiceStatus::Rejected, ""));
    assert!(e.last_message.contains("«Rigenera» la prepara con un altro nome"), "{}", e.last_message);
    // se invece era partita anche da un'altra parte, la ricevuta buona la rimette a posto
    notify(&s, "IT12345678903_0000A_RC_003.xml", &rc(name, 89, "2026-10-01")).unwrap().unwrap();
    let e = s.einvoice(id).unwrap();
    assert_eq!((e.status, e.sdi_id.as_str()), (EInvoiceStatus::Delivered, "89"));
}

/// Mentre la fattura parte, o finché non si sa se è partita, né lei né il suo documento si
/// toccano; se l'utente ha controllato che non è partita, tornano come prima.
#[test]
fn invio_in_corso_o_incerto_non_si_tocca() {
    let s = Store::open_in_memory().unwrap();
    let (doc, id) = ready(&s, "IT12345678903_0000B.xml", "2026-10-01 10:00:00");
    assert!(s.document_lock_reason(doc.id).unwrap().is_none());
    s.begin_einvoice_sending(id, false).unwrap();
    let refused = [
        s.save_document(&Document { notes: "x".into(), ..doc.clone() }).map(|_| ()),
        s.revert_to_draft(doc.id).map(|_| ()),
        s.cancel_document(doc.id).map(|_| ()),
        s.delete_document(doc.id),
        s.delete_einvoice(id),
        s.remove_signature(id),
        s.drop_unsent_einvoice(doc.id),
    ];
    for (i, r) in refused.into_iter().enumerate() {
        let e = r.expect_err(&format!("operazione {}", i)).to_string();
        assert!(e.contains("in corso di invio"), "{}: {}", i, e);
    }
    // cominciato adesso: potrebbe essere un altro computer che la sta mandando
    let e = s.einvoice_did_not_leave(id).unwrap_err().to_string();
    assert!(e.contains("attendere"), "{}", e);
    s.conn().execute("UPDATE einvoices SET updated_at = '2026-10-01 10:05:00' WHERE id = ?1", [id]).unwrap();
    s.einvoice_did_not_leave(id).unwrap();
    assert!(s.einvoice_did_not_leave(id).is_err() && s.einvoice_did_leave(id).is_err(), "non è più in dubbio");
    assert!(s.document_lock_reason(doc.id).unwrap().is_none() && s.einvoice(id).unwrap().can_send());
    s.save_document(&Document { notes: "x".into(), ..s.document(doc.id).unwrap() }).unwrap();
    // il file non corrispondeva più ed è stato tolto: un invio non può cominciare né risultare fatto
    assert!(s.begin_einvoice_sending(id, false).is_err() && s.mark_einvoice_sent(id, "PEC").is_err());
}

/// Quante volte è partita decide che cosa vuol dire "file già inviato": un tentativo ripetuto e
/// fallito non conta, e il dubbio del primo resta.
#[test]
fn invio_ripetuto_non_riuscito() {
    let s = Store::open_in_memory().unwrap();
    let name = "IT12345678903_0000C.xml";
    let (_, id) = ready(&s, name, "2026-10-01 10:00:00");
    s.begin_einvoice_sending(id, false).unwrap();
    // un'altra postazione, o una serie, non la manda di nuovo da sola
    assert!(text(s.begin_einvoice_sending(id, false)).contains("in corso di invio"));
    s.begin_einvoice_sending(id, true).unwrap();
    s.einvoice_retry_failed(id, "password rifiutata").unwrap();
    let e = s.einvoice(id).unwrap();
    assert!(e.unsure && e.last_message.contains("password rifiutata"), "{}", e.last_message);
    s.einvoice_did_leave(id).unwrap();
    assert_eq!(s.einvoice(id).unwrap().status, EInvoiceStatus::Sent);
    assert!(text(s.begin_einvoice_sending(id, true)).contains("non è più fra quelle da inviare"));
    // partita una volta sola: "già inviato" vuol dire che il nome era di un altro file
    notify(&s, "IT12345678903_0000C_NS_001.xml", &ns(name, "00002", 91, "2026-10-01")).unwrap().unwrap();
    assert_eq!(s.einvoice(id).unwrap().status, EInvoiceStatus::Rejected);
}

/// Nota di credito con lo stesso numero e la stessa data di una fattura (chi le numera a parte):
/// sono due documenti.
#[test]
fn nota_di_credito_numerata_a_parte() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let body = |td: &str| received(td, "5", &[("", "", "Merce", "100.00")], ("100.00", "22.00"), &[]);
    let invoice = s.register_incoming(import(&s, "IT01234567890_h.xml", &file(SUPPLIER, &body("TD01")))).unwrap();
    let note = import(&s, "IT01234567890_i.xml", &file(SUPPLIER, &body("TD04")));
    assert_eq!(s.mark_incoming_registered(note).unwrap(), None, "non è quella fattura");
    s.mark_incoming_received(note).unwrap();
    let note = s.register_incoming(note).unwrap();
    assert_eq!((s.document(invoice[0]).unwrap().kind, s.document(note[0]).unwrap().kind), (DocKind::PurchaseInvoice, DocKind::PurchaseCreditNote));
    // nello stesso file: tutt'e due
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let both = import(&s, "IT01234567890_l.xml", &file(SUPPLIER, &format!("{}{}", body("TD01"), body("TD04"))));
    assert_eq!(s.register_incoming(both).unwrap().len(), 2);
}

/// Un acquisto con le scadenze del fornitore, eliminato e ripristinato: le scadenze restano le
/// sue. Se intanto la sua fattura è stata registrata di nuovo, lo dice.
#[test]
fn acquisto_ripristinato_con_le_sue_scadenze() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    let xml = file(SUPPLIER, &received("TD01", "10", &[("", "", "Merce", "100.00")], ("100.00", "22.00"), &[("2026-10-20", "61.00", ""), ("2026-12-20", "61.00", "")]));
    let id = import(&s, "IT01234567890_m.xml", &xml);
    let doc = s.register_incoming(id).unwrap()[0];
    let trash = |s: &Store| s.trash_items().unwrap()[0].id;
    s.delete_document(doc).unwrap();
    let Restored::Document(back, check) = s.restore_from_trash(trash(&s)).unwrap() else { panic!() };
    assert_eq!(back.due_dates.iter().map(|x| (x.date, x.amount)).collect::<Vec<_>>(), [(d(2026, 10, 20), dec!(61)), (d(2026, 12, 20), dec!(61))]);
    assert_eq!((check.len(), s.einvoice(id).unwrap().document_id), (1, Some(doc)), "{:?}", check);
    s.delete_document(doc).unwrap();
    let again = s.register_incoming(id).unwrap()[0];
    let Restored::Document(_, check) = s.restore_from_trash(trash(&s)).unwrap() else { panic!() };
    assert!(check.iter().any(|c| c.contains("intanto è stata registrata di nuovo")), "{:?}", check);
    assert_eq!(s.einvoice(id).unwrap().document_id, Some(again));
}

/// Partita IVA dell'azienda scritta con il paese davanti: le nostre integrazioni si riconoscono.
#[test]
fn azienda_con_it_davanti_alla_partita_iva() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    s.set_company(&Company { vat_number: format!("it{}", US), ..s.company().unwrap() }).unwrap();
    s.conn().execute("UPDATE settings SET value = json_set(value, '$.vat_number', 'IT12345678903') WHERE key = 'company'", []).unwrap();
    let side = |td: &str| s.invoice_side(&openfatt_fatturapa::read_any(&file(SUPPLIER, &received(td, "9", &[("", "", "x", "50.00")], ("50.00", "11.00"), &[]))).unwrap().0).unwrap();
    assert_eq!((side("TD17"), side("TD01")), (InvoiceSide::OwnCopy, InvoiceSide::Received));
}

/// Invio dalla PEC: ricevute del gestore, invio interrotto a metà, mancata consegna, doppio invio.
#[test]
fn ricevute_pec_e_invii_interrotti() {
    let s = Store::open_in_memory().unwrap();
    company(&s);
    s.conn()
        .execute("INSERT INTO einvoices(direction, file_name, status, xml, hash, doc_type, doc_number, doc_date, total, created_at) VALUES ('OUT', 'IT12345678903_7.xml', 'DA_INVIARE', X'00', 'h', 'TD01', '7', '2026-09-30', '122', '2026-10-01 10:00:00')", [])
        .unwrap();
    let id = s.einvoices(Direction::Out, "", None).unwrap()[0].id;
    let name = "IT12345678903_7.xml";
    let now = || {
        let e = s.einvoice(id).unwrap();
        (e.status, e.unsure)
    };
    // mai inviata: una ricevuta non la sposta
    assert_eq!(s.apply_pec_receipt(name, PecReceipt::Delivered, "m0", "", None).unwrap(), None);
    assert_eq!(now(), (EInvoiceStatus::ToSend, false));
    // il collegamento cade durante l'invio, poi arriva la ricevuta: era partita
    s.begin_einvoice_sending(id, false).unwrap();
    assert_eq!(now(), (EInvoiceStatus::ToSend, true));
    assert_eq!(s.apply_pec_receipt(name, PecReceipt::Accepted, "m1", "", None).unwrap(), Some(id));
    assert_eq!(now(), (EInvoiceStatus::Sent, false));
    // la stessa ricevuta riletta non conta due volte
    assert_eq!(s.apply_pec_receipt(name, PecReceipt::Accepted, "m1", "", None).unwrap(), None);
    // mancata consegna: torna da inviare, con il motivo
    assert_eq!(s.apply_pec_receipt(name, PecReceipt::Late, "m2", "", None).unwrap(), Some(id));
    assert_eq!(now().0, EInvoiceStatus::Sent, "il preavviso non basta");
    s.apply_pec_receipt(name, PecReceipt::Failed, "m3", "casella piena", None).unwrap();
    assert_eq!(now(), (EInvoiceStatus::ToSend, false));
    assert!(s.einvoice(id).unwrap().last_message.contains("casella piena"));
    // invio non riuscito prima di partire: nessun dubbio
    s.begin_einvoice_sending(id, false).unwrap();
    s.mark_einvoice_not_sent(id, "server non trovato").unwrap();
    assert_eq!(now(), (EInvoiceStatus::ToSend, false));
    // inviata due volte: lo SdI scarta la seconda copia, la fattura resta inviata
    s.begin_einvoice_sending(id, false).unwrap();
    s.mark_einvoice_sent(id, "PEC").unwrap();
    s.mark_einvoice_on_portal(id).unwrap();
    notify(&s, "IT12345678903_7_NS_001.xml", &ns(name, "00002", 55, "2026-10-02")).unwrap().unwrap();
    assert_eq!(now().0, EInvoiceStatus::Sent);
    // la ricevuta del primo invio arriva con il suo identificativo
    notify(&s, "IT12345678903_7_RC_001.xml", &rc(name, 54, "2026-10-02")).unwrap().unwrap();
    assert_eq!(now().0, EInvoiceStatus::Delivered);
    // dopo la risposta dello SdI non si riporta più indietro
    assert!(s.mark_einvoice_unsent(id, "per sbaglio").is_err());
}
