//! Prove dell'importazione in blocco: ZIP del portale e fatture emesse con un altro programma.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use openfatt_core::dec;
use openfatt_core::model::*;

use super::*;
use crate::{BulkImport, BulkOptions, BulkReport, Direction, DocFilter, EInvoiceStatus};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

/// Soggetto di una fattura: paese, partita IVA (vuota per i privati), codice fiscale, nome, città.
#[derive(Clone, Copy)]
struct Who(&'static str, &'static str, &'static str, &'static str, &'static str);

const US: Who = Who("IT", "12345678903", "", "Noi Srl", "Trento");
const ACME: Who = Who("IT", "06363391001", "", "Acme Spa", "Roma");
const LUCIA: Who = Who("", "", "RSSMRA85T10A562S", "Lucia Bianchi", "Bolzano");
const BERLIN: Who = Who("DE", "99999999999", "", "Berliner Kunde GmbH", "Berlin");
const PARIS: Who = Who("DE", "99999999999", "", "Pariser Kunde GmbH", "Berlin");

struct Inv {
    seller: Who,
    buyer: Who,
    td: &'static str,
    number: String,
    date: NaiveDate,
    net: &'static str,
    /// scadenza e importo
    dues: Vec<(NaiveDate, &'static str)>,
    extra: &'static str,
}

fn inv(seller: Who, buyer: Who, td: &'static str, number: &str, date: NaiveDate, net: &'static str) -> Inv {
    Inv { seller, buyer, td, number: number.into(), date, net, dues: Vec::new(), extra: "" }
}

/// La fattura come la scriverebbe un altro programma (IVA 22% su una riga sola).
fn xml(i: &Inv) -> Vec<u8> {
    let who = |w: Who, seller: bool| {
        let id = if w.1.is_empty() { String::new() } else { format!("<IdFiscaleIVA><IdPaese>{}</IdPaese><IdCodice>{}</IdCodice></IdFiscaleIVA>", w.0, w.1) };
        let cf = if w.2.is_empty() { String::new() } else { format!("<CodiceFiscale>{}</CodiceFiscale>", w.2) };
        let foreign = !matches!(w.0, "" | "IT");
        format!(
            "<DatiAnagrafici>{}{}<Anagrafica><Denominazione>{}</Denominazione></Anagrafica>{}</DatiAnagrafici><Sede><Indirizzo>Via Prova</Indirizzo><CAP>{}</CAP><Comune>{}</Comune><Nazione>{}</Nazione></Sede>",
            id,
            cf,
            w.3,
            if seller { "<RegimeFiscale>RF01</RegimeFiscale>" } else { "" },
            if foreign { "00000" } else { "38122" },
            w.4,
            if foreign { w.0 } else { "IT" }
        )
    };
    let net: Decimal = i.net.parse().unwrap();
    let tax = openfatt_core::money::round2(net * dec!(0.22));
    let dues: String = i.dues.iter().map(|(day, a)| format!("<DettaglioPagamento><ModalitaPagamento>MP12</ModalitaPagamento><DataScadenzaPagamento>{}</DataScadenzaPagamento><ImportoPagamento>{}</ImportoPagamento></DettaglioPagamento>", day, a)).collect();
    let dues = if dues.is_empty() { dues } else { format!("<DatiPagamento><CondizioniPagamento>TP01</CondizioniPagamento>{}</DatiPagamento>", dues) };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><p:FatturaElettronica versione=\"FPR12\" xmlns:p=\"http://ivaservizi.agenziaentrate.gov.it/docs/xsd/fatture/v1.2\"><FatturaElettronicaHeader>\
         <DatiTrasmissione><IdTrasmittente><IdPaese>IT</IdPaese><IdCodice>01234567890</IdCodice></IdTrasmittente><ProgressivoInvio>1</ProgressivoInvio><FormatoTrasmissione>FPR12</FormatoTrasmissione><CodiceDestinatario>{}</CodiceDestinatario></DatiTrasmissione>\
         <CedentePrestatore>{}</CedentePrestatore><CessionarioCommittente>{}</CessionarioCommittente></FatturaElettronicaHeader>\
         <FatturaElettronicaBody><DatiGenerali><DatiGeneraliDocumento><TipoDocumento>{}</TipoDocumento><Divisa>EUR</Divisa><Data>{}</Data><Numero>{}</Numero>{}</DatiGeneraliDocumento></DatiGenerali>\
         <DatiBeniServizi><DettaglioLinee><NumeroLinea>1</NumeroLinea><Descrizione>Merce</Descrizione><Quantita>1.00</Quantita><PrezzoUnitario>{net}</PrezzoUnitario><PrezzoTotale>{net}</PrezzoTotale><AliquotaIVA>22.00</AliquotaIVA></DettaglioLinee>\
         <DatiRiepilogo><AliquotaIVA>22.00</AliquotaIVA><ImponibileImporto>{net}</ImponibileImporto><Imposta>{tax}</Imposta><EsigibilitaIVA>I</EsigibilitaIVA></DatiRiepilogo></DatiBeniServizi>{}</FatturaElettronicaBody></p:FatturaElettronica>",
        if i.buyer.0 == "DE" { "XXXXXXX" } else { "ABCDEFG" },
        who(i.seller, true),
        who(i.buyer, false),
        i.td,
        i.date,
        i.number,
        i.extra,
        dues,
        net = i.net,
        tax = tax,
    )
    .into_bytes()
}

fn zip_of(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        z.start_file(*name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// File su disco, in una cartella tutta sua che si cancella alla fine.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let p = std::env::temp_dir().join(format!("openfatt-blocco-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn store() -> Store {
    let s = Store::open_in_memory().unwrap();
    s.set_company(&Company { name: US.3.into(), vat_number: US.1.into(), regime_fiscale: "RF01".into(), ..Default::default() }).unwrap();
    s
}

/// Porta a termine l'importazione, un pezzo alla volta come fa il programma.
fn run(s: &Store, paths: Vec<PathBuf>, options: BulkOptions) -> BulkReport {
    let mut job = BulkImport::new(paths, options);
    let mut slices = 0;
    while s.bulk_slice(&mut job, Duration::from_millis(5)).unwrap() {
        slices += 1;
        assert!(slices < 10_000);
    }
    assert!(job.finished());
    job.report
}

/// Lo ZIP del portale: fatture e file che le accompagnano, in ordine qualsiasi e uno ZIP
/// nell'altro. Entra quello che riguarda questa azienda, una volta sola, con il giorno di consegna.
#[test]
fn zip_del_portale() {
    let s = store();
    let dir = Dir::new("portale");
    let today = crate::now().date();
    let day = today - chrono::Duration::days(20);
    let arrived = day + chrono::Duration::days(3);
    let a = xml(&inv(ACME, US, "TD01", "A-1", day, "100.00"));
    let b = xml(&inv(ACME, US, "TD01", "A-2", day, "200.00"));
    let c = xml(&inv(ACME, US, "TD04", "A-3", day, "10.00"));
    // tracciati inventati: quello vero dei metadati non è pubblicato
    let meta = |file: &str, when: String| format!("<?xml version=\"1.0\"?><m:FileMetadati xmlns:m=\"urn:x\"><m:IdentificativoSdI>111</m:IdentificativoSdI><m:NomeFile>{}</m:NomeFile><m:DataOraConsegna>{}T09:15:00.000+01:00</m:DataOraConsegna></m:FileMetadati>", file, when).into_bytes();
    let list = format!(
        "\"Nome file\";\"Formato\";\"IdSdI\";\"Fattura Attiva/passiva\";\"Data Consegna/presa visione\"\r\n\"IT01234567890_00002.xml\";\"FPR\";\"222\";\"passiva\";\"{}\"\r\n",
        arrived.format("%d/%m/%Y")
    );
    let inner = zip_of(&[("sotto/IT01234567890_00001.xml.p7m.xml", a.clone()), ("IT01234567890_00003.xml", c)]);
    let outer = zip_of(&[
        ("fatture/", Vec::new()),
        ("fatture/IT01234567890_00001.xml", a),
        ("fatture/IT01234567890_00001_metaDato.xml", meta("IT01234567890_00001.xml", arrived.to_string())),
        ("elenco.csv", list.into_bytes()),
        ("fatture/IT01234567890_00002.xml", b),
        ("fatture/copia.pdf", b"%PDF-1.4".to_vec()),
        ("__MACOSX/fatture/._IT01234567890_00001.xml", b"x".to_vec()),
        ("altri.zip", inner),
        ("fatture/IT01234567890_00004.xml", xml(&inv(ACME, LUCIA, "TD01", "A-4", day, "5.00"))),
        ("fatture/IT12345678903_00005.xml", xml(&inv(BERLIN, US, "TD17", "I-1", day, "5.00"))),
        ("fatture/IT01234567890_00006.xml", b"<rotto".to_vec()),
    ]);
    let r = run(&s, vec![dir.file("scarico_12345678903.zip", &outer)], BulkOptions::default());
    assert_eq!((r.received, r.duplicates, r.strangers, r.own_copies, r.others, r.undated, r.registered), (3, 1, 1, 1, 3, 1, 0), "{:#?}", r);
    assert!(r.errors.len() == 1 && r.errors[0].contains("00006"), "{:?}", r.errors);
    let got = s.einvoices(Direction::In, "", None).unwrap();
    let of = |n: &str| got.iter().find(|e| e.doc_number == n).unwrap();
    assert_eq!((of("A-1").sdi_id.as_str(), of("A-2").sdi_id.as_str()), ("111", "222"));
    assert!(of("A-1").created_at.starts_with(&format!("{} 09:15", arrived)) && of("A-2").created_at.starts_with(&arrived.to_string()), "arrivate quando dicono i metadati e l'elenco");
    assert!(of("A-3").created_at.starts_with(&day.to_string()), "senza consegna vale la data della fattura");
    assert!(got.iter().all(|e| e.status == EInvoiceStatus::Received));
    // una seconda volta non aggiunge niente; se lo si chiede registra quelle rimaste indietro
    let again = run(&s, vec![dir.0.join("scarico_12345678903.zip")], BulkOptions::default());
    assert_eq!((again.received, again.duplicates, again.parties), (0, 4, 0));
    let again = run(&s, vec![dir.0.join("scarico_12345678903.zip")], BulkOptions { register: true, ..Default::default() });
    assert_eq!((again.received, again.duplicates, again.registered, again.errors.len()), (0, 4, 3, 1), "{:#?}", again);

    // la stessa cosa registrando subito gli acquisti, con quelli vecchi già pagati
    let s = store();
    let r = run(&s, vec![dir.0.join("scarico_12345678903.zip")], BulkOptions { register: true, settled_before: Some(today), date_from_invoice: false, ..Default::default() });
    assert_eq!((r.registered, r.parties), (3, 1));
    let docs = s.documents(&DocFilter { kinds: vec![DocKind::PurchaseInvoice, DocKind::PurchaseCreditNote], ..Default::default() }).unwrap();
    assert_eq!(docs.len(), 3);
    assert!(s.due_list(true, None).unwrap().is_empty(), "le scadenze passate risultano pagate");
    let undated = s.einvoices(Direction::In, "A-3", None).unwrap();
    assert!(undated[0].created_at.starts_with(&today.to_string()) && undated[0].status == EInvoiceStatus::Registered, "a richiesta, senza consegna vale oggi");
}

/// Fatture emesse con un altro programma: diventano documenti con il loro numero, i loro clienti
/// e le loro scadenze, e la numerazione continua da lì.
#[test]
fn fatture_emesse_con_un_altro_programma() {
    let s = store();
    let dir = Dir::new("emesse");
    let year = crate::now().date().year();
    let short = year % 100;
    let day = |m: u32, dd: u32| d(year, m, dd);
    let old_address = Who(ACME.0, ACME.1, ACME.2, ACME.3, "Milano");
    let mut first = inv(US, old_address, "TD01", &format!("FPR 1/{}", short), day(1, 10), "100.00");
    first.dues = vec![(day(2, 10), "61.00"), (day(12, 31), "61.00")];
    let files = [
        // dalla più recente: l'anagrafica tiene comunque i dati dell'ultima
        ("c.xml", xml(&inv(US, ACME, "TD24", &format!("FPR 3/{}", short), day(3, 5), "50.00"))),
        ("a.xml", xml(&first)),
        ("b.xml", xml(&inv(US, LUCIA, "TD01", &format!("FPR 2/{}", short), day(2, 5), "10.00"))),
        ("d.xml", xml(&inv(US, ACME, "TD04", &format!("NC 1/{}", short), day(3, 6), "20.00"))),
        ("e.xml", xml(&inv(US, BERLIN, "TD01", &format!("FPR 4/{}", short), day(3, 7), "30.00"))),
        ("f.xml", xml(&inv(US, PARIS, "TD01", &format!("FPR 5/{}", short), day(3, 8), "30.00"))),
        ("cartella/a.xml", xml(&inv(US, BERLIN, "TD01", "FUORI SERIE", day(3, 9), "40.00"))),
        // totale dichiarato che le righe non spiegano
        ("g.xml", String::from_utf8(xml(&inv(US, ACME, "TD01", &format!("FPR 6/{}", short), day(3, 10), "70.00"))).unwrap().replace("<Numero>", "<ImportoTotaleDocumento>99.00</ImportoTotaleDocumento><Numero>").into_bytes()),
    ];
    let zip = dir.file("emesse.zip", &zip_of(&files));
    let r = run(&s, vec![zip.clone()], BulkOptions { settled_before: Some(day(6, 1)), ..Default::default() });
    assert_eq!((r.issued, r.parties, r.duplicates, r.received, r.errors.len()), (8, 4, 0, 0, 0), "{:#?}", r);
    assert!(r.checks.len() == 1 && r.checks[0].contains(&format!("FPR 6/{}", short)), "{:?}", r.checks);
    assert_eq!(r.next_number, Some(7));

    let all = s.documents(&DocFilter::default()).unwrap();
    let of = |n: &str| all.iter().find(|x| x.number_label == n).unwrap_or_else(|| panic!("{} non c'è fra {:?}", n, all.iter().map(|x| &x.number_label).collect::<Vec<_>>()));
    let one = of(&format!("FPR 1/{}", short));
    let doc = s.document(one.id).unwrap();
    assert_eq!((doc.number, doc.series.as_str(), doc.party.city.as_str(), one.fe_status.as_deref()), (Some(1), "", "Milano", Some("CONSEGNATA")), "sul documento l'indirizzo di allora");
    assert_eq!(s.party(doc.party_id.unwrap()).unwrap().unwrap().city, "Roma", "in anagrafica quello dell'ultima fattura");
    assert_eq!((of("FUORI SERIE").number, of(&format!("NC 1/{}", short)).kind), (None, DocKind::CreditNote));
    assert_eq!(s.document(of(&format!("FPR 3/{}", short)).id).unwrap().fe_type, "TD24");
    // chi non ha una partita IVA vera non si confonde con un altro
    assert_ne!(of(&format!("FPR 4/{}", short)).party_id, of(&format!("FPR 5/{}", short)).party_id);
    assert_eq!(of(&format!("FPR 4/{}", short)).party_id, of("FUORI SERIE").party_id);
    // scadenze: quelle vecchie incassate, l'altra aperta, con il numero della fattura
    let open = s.due_list(true, None).unwrap();
    assert_eq!(open.iter().map(|x| (x.doc_label.clone(), x.residual())).collect::<Vec<_>>(), [(format!("Fattura FPR 1/{} del 10/01/{}", short, year), dec!(61))]);
    assert!(s.statement(doc.party_id.unwrap(), true, None, day(12, 31)).unwrap().rows.iter().any(|x| x.text.contains(&format!("FPR 1/{}", short))));
    // trasmesse da un altro programma: non sono da inviare e non si modificano
    assert!(s.document_lock_reason(doc.id).unwrap().is_some());
    assert_eq!(s.einvoices(Direction::Out, "", None).unwrap().iter().filter(|e| e.status == EInvoiceStatus::ToSend).count(), 0);
    // la numerazione continua
    let party = s.party(doc.party_id.unwrap()).unwrap().unwrap();
    let vat = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let next = Document { date: day(12, 1), party_id: Some(party.id), party, lines: vec![DocLine { description: "x".into(), qty: dec!(1), unit_price: dec!(1), vat, ..Default::default() }], ..Document::new(DocKind::Invoice) };
    let next = s.issue_document(s.save_document(&next).unwrap().id).unwrap();
    assert_eq!(next.number_label(), "7");
    // nota di credito su una fattura importata: cita il numero vero
    assert_eq!(crate::reference_number(&doc), format!("FPR 1/{}", short));
    // di nuovo: tutte già presenti; senza la scelta restano fuori
    let again = run(&s, vec![zip.clone()], BulkOptions::default());
    assert_eq!((again.issued, again.duplicates, again.parties), (0, 8, 0));
    assert_eq!(run(&store(), vec![zip], BulkOptions { issued: false, ..Default::default() }).issued_skipped, 8);
}

/// Archivio già importato da un altro programma, senza i file XML: le fatture del portale si
/// collegano ai documenti che ci sono, non ne creano altri.
#[test]
fn fatture_collegate_ai_documenti_che_ci_sono_gia() {
    let s = store();
    let dir = Dir::new("collegate");
    let day = d(2026, 4, 7);
    let party = s.save_party(&Party { name: "Acme".into(), vat_number: ACME.1.into(), ..Default::default() }).unwrap();
    let vat = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
    let old = Document { date: day, number: Some(12), series: "A".into(), status: DocStatus::Issued, legacy_fe: true, party_id: Some(party.id), party, lines: vec![DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat, ..Default::default() }], ..Document::new(DocKind::Invoice) };
    let old = s.import_document(&old).unwrap();
    let f = dir.file("IT12345678903_0000A.xml", &xml(&inv(US, ACME, "TD01", "12/A", day, "100.00")));
    let r = run(&s, vec![f.clone()], BulkOptions::default());
    assert_eq!((r.linked, r.issued, r.parties), (1, 0, 0), "{:#?}", r);
    let e = s.einvoices(Direction::Out, "", None).unwrap();
    assert_eq!((e.len(), e[0].document_id), (1, Some(old.id)));
    assert_eq!(s.documents(&DocFilter::default()).unwrap().len(), 1);
    // il nome di quel file è usato: il programma ne sceglie un altro per le fatture nuove
    let name = |n: u64| openfatt_fatturapa::naming::invoice_file_name("IT", US.1, &openfatt_fatturapa::naming::progressive(n));
    assert_eq!((s.free_file_number(9, name).unwrap(), s.free_file_number(10, name).unwrap()), (9, 11));
    assert_eq!(run(&s, vec![f], BulkOptions::default()).duplicates, 1);
}

/// Nota di credito numerata a parte, con numero e data di una fattura: entrano tutt'e due. Un
/// file con due fatture di cui una non si può registrare si completa importandolo di nuovo.
#[test]
fn note_numerate_a_parte_e_file_a_meta() {
    let s = store();
    let dir = Dir::new("a-parte");
    let day = d(2026, 6, 6);
    let paths = vec![dir.file("a.xml", &xml(&inv(US, ACME, "TD01", "1", day, "100.00"))), dir.file("b.xml", &xml(&inv(US, ACME, "TD04", "1", day, "100.00")))];
    let r = run(&s, paths.clone(), BulkOptions::default());
    assert_eq!((r.issued, r.linked, r.duplicates), (2, 0, 0), "{:#?}", r);
    assert_eq!(run(&s, paths, BulkOptions::default()).duplicates, 2);

    let s = store();
    let two = |second: &str| {
        let one = String::from_utf8(xml(&inv(US, ACME, "TD01", "7", day, "100.00"))).unwrap();
        let (start, end) = (one.find("<FatturaElettronicaBody>").unwrap(), one.find("</p:FatturaElettronica>").unwrap());
        let other = one[start..end].replace("<Numero>7<", "<Numero>8<").replace("<AliquotaIVA>22.00<", second);
        format!("{}{}{}", &one[..end], other, &one[end..]).into_bytes()
    };
    // senza aliquota né natura: non si può registrare
    let half = run(&s, vec![dir.file("due.xml", &two("<AliquotaIVA>0.00<"))], BulkOptions::default());
    assert_eq!((half.issued, half.errors.len()), (1, 1), "{:#?}", half);
    assert!(s.einvoices(Direction::Out, "", None).unwrap().is_empty(), "il file aspetta che ci siano tutte");
    let whole = run(&s, vec![dir.file("due.xml", &two("<AliquotaIVA>22.00<"))], BulkOptions::default());
    assert_eq!((whole.issued, whole.linked, whole.errors.len()), (1, 1, 0), "{:#?}", whole);
    assert_eq!((s.einvoices(Direction::Out, "", None).unwrap().len(), s.documents(&DocFilter::default()).unwrap().len()), (1, 2));
}

/// File rovinati, ZIP troppo annidati, permessi: si dice che cosa non va e il resto si importa.
#[test]
fn file_che_non_si_leggono() {
    let s = store();
    let dir = Dir::new("rovinati");
    let day = d(2026, 5, 5);
    let good = xml(&inv(ACME, US, "TD01", "B-1", day, "10.00"));
    let mut nested = zip_of(&[("IT01234567890_00009.xml", xml(&inv(ACME, US, "TD01", "B-9", day, "9.00")))]);
    for _ in 0..4 {
        nested = zip_of(&[("dentro.zip", nested)]);
    }
    let paths = vec![dir.file("rotto.zip", b"PK\x03\x04 non e' uno zip"), dir.file("annidato.zip", &nested), dir.0.join("manca.xml"), dir.file("IT01234567890_00001.xml", &good), dir.file("note.txt", b"ciao")];
    let r = run(&s, paths, BulkOptions::default());
    assert_eq!((r.received, r.others, r.errors.len()), (1, 1, 3), "{:#?}", r);
    // chi non può scrivere le fatture elettroniche non importa niente
    s.save_user(&User { username: "capo".into(), admin: true, ..Default::default() }, Some("una password lunga")).unwrap();
    let mut job = BulkImport::new(vec![dir.0.join("IT01234567890_00001.xml")], BulkOptions::default());
    assert!(s.bulk_slice(&mut job, Duration::from_millis(5)).is_err());
}
