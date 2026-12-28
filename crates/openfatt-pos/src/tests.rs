use openfatt_core::dec;

use super::*;

fn sample() -> Receipt {
    Receipt {
        lines: vec![
            ReceiptLine { description: "Assira smalto bianco".into(), qty: dec!(1), unit_price: dec!(182.40), discount: dec!(45.24), discount_label: "SCONTO 20+6%".into(), vat_rate: dec!(22), natura: None, department: 1, refund: false },
            ReceiptLine { description: "Caldaia Akassia 30".into(), qty: dec!(2), unit_price: dec!(632.40), discount: dec!(126.48), discount_label: "SCONTO 10%".into(), vat_rate: dec!(10), natura: None, department: 2, refund: false },
        ],
        payments: vec![ReceiptPayment { kind: PayKind::Cash, description: "Contanti".into(), amount: dec!(1275.48) }],
        total: dec!(1275.48),
        change: dec!(0),
        customer_tax_code: "rssmra85t10a562s".into(),
        lottery_code: String::new(),
        courtesy_message: "Grazie e\narrivederci!".into(),
        refund_of: None,
        operator: 1,
    }
}

#[test]
fn ini_format_as_public_specification() {
    let ini = ini::to_ini(&sample(), "COM1", "");
    assert!(ini.starts_with("[General]\r\nVersione=2\r\n"));
    assert!(ini.contains("MsgCortesia=Grazie e#0D#0Aarrivederci!\r\n"), "{}", ini);
    assert!(ini.contains("CodFiscalePartitaIva=RSSMRA85T10A562S\r\n"));
    assert!(ini.contains("TotScontrino=1275.48\r\n"));
    assert!(ini.contains("NumRighe=2\r\nNumPagam=1\r\n"));
    assert!(ini.contains("[Pagam1]\r\nDesc=Contanti\r\nImporto=1275.48\r\nTender=1\r\n"));
    assert!(ini.contains("[Riga1]\r\nDesc=Assira smalto bianco\r\nPercIva=22\r\nReparto=1\r\nReso=False\r\nQta=1\r\nPrezzoUnitario=182.40\r\nDescSconto=SCONTO 20+6%\r\nImportoSconto=45.24\r\n"));
    assert!(ini.contains("[Riga2]\r\nDesc=Caldaia Akassia 30\r\nPercIva=10\r\nReparto=2\r\n"));
}

#[test]
fn epson_xml_totals_match() {
    let xml = epson::receipt_xml(&sample());
    // riga 1: (182,40 - 45,24) / 1 = 137,16; riga 2: (1264,80 - 126,48) / 2 = 569,16
    assert!(xml.contains("unitPrice=\"137,16\" department=\"1\""), "{}", xml);
    assert!(xml.contains("quantity=\"2\" unitPrice=\"569,16\" department=\"2\""), "{}", xml);
    assert!(xml.contains("<printRecTotal operator=\"1\" description=\"Contanti\" payment=\"1275,48\" paymentType=\"0\" index=\"0\""));
    assert!(xml.contains("C.F./P.IVA RSSMRA85T10A562S"));
    assert!(xml.trim_end().ends_with("</s:Envelope>"));
    roxmltree::Document::parse(&xml).unwrap();
}

#[test]
fn epson_refund_has_reference() {
    let mut r = sample();
    r.lines[0].refund = true;
    r.refund_of = Some(("99MEX012345".into(), "0012".into(), "0034".into(), "05-11-2026".into()));
    let xml = epson::receipt_xml(&r);
    assert!(xml.contains("messageType=\"4\" message=\"RESO 0012-0034 del 05-11-2026 99MEX012345\""));
    assert!(xml.contains("<printRecRefund"));
}

#[test]
fn epson_response_parsing() {
    let ok = r#"<?xml version="1.0" encoding="utf-8"?><soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/"><soapenv:Body><response success="true" code="" status="2"><addInfo><elementList>lastCommand,printerStatus,fiscalReceiptNumber,fiscalReceiptAmount,fiscalReceiptDate,fiscalReceiptTime,zRepNumber</elementList><lastCommand>74</lastCommand><printerStatus>20110</printerStatus><fiscalReceiptNumber>34</fiscalReceiptNumber><fiscalReceiptAmount>1.275,48</fiscalReceiptAmount><zRepNumber>12</zRepNumber></addInfo></response></soapenv:Body></soapenv:Envelope>"#;
    let o = epson::parse_response(ok).unwrap();
    assert_eq!(o.receipt_number, "34");
    assert_eq!(o.z_number, "12");
    let ko = r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><response success="false" code="EPTR_REC_EMPTY" status="0"/></s:Body></s:Envelope>"#;
    let e = epson::parse_response(ko).unwrap_err();
    assert!(e.message().contains("carta esaurita") && !e.unconfirmed());
    // la stampante non ha risposto alla scheda di rete: può aver stampato lo stesso
    let dubbio = ko.replace("EPTR_REC_EMPTY", "LAN_TIME_OUT");
    assert!(epson::parse_response(&dubbio).unwrap_err().unconfirmed());
    assert!(epson::parse_response("").unwrap_err().unconfirmed());
}

#[test]
fn importi_esatti_anche_quando_quantita_per_prezzo_non_torna() {
    let line = |qty, unit_price, discount| ReceiptLine { description: "Pane".into(), qty, unit_price, discount, discount_label: "SC".into(), vat_rate: dec!(4), natura: None, department: 3, refund: false };
    // 3 pezzi a 10,00 in tutto: 3 x 3,33 farebbe 9,99
    let l = line(dec!(3), dec!(4), dec!(2));
    assert_eq!(l.exact(l.total()), (dec!(1), dec!(10.00), "3 x Pane".to_string()));
    // sconto che torna: quantità e prezzo scontato
    let l = line(dec!(2), dec!(4), dec!(2));
    assert_eq!(l.exact(l.total()), (dec!(2), dec!(3), "Pane".to_string()));
    // merce a peso: resta il prezzo al chilo vero (15,91 e non 15,90, che darebbe lo stesso importo)
    let l = line(dec!(0.346), dec!(15.91), dec!(0));
    assert_eq!(l.total(), dec!(5.50));
    assert_eq!(l.exact(l.total()), (dec!(0.346), dec!(15.91), "Pane".to_string()));
    // su ogni registratore la somma delle righe è il totale della vendita
    let r = Receipt { lines: vec![line(dec!(3), dec!(4), dec!(2)), line(dec!(7), dec!(1.99), dec!(0.61))], total: dec!(23.32), ..sample() };
    let xml = epson::receipt_xml(&r);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let num = |s: &str| openfatt_core::money::parse_dec(s).unwrap();
    let sum: Decimal = doc.descendants().filter(|n| n.has_tag_name("printRecItem")).map(|n| openfatt_core::money::round2(num(n.attribute("quantity").unwrap()) * num(n.attribute("unitPrice").unwrap()))).sum();
    assert_eq!(sum, r.total);
}

#[test]
fn senza_risposta_l_esito_resta_da_controllare() {
    use std::io::Read;
    // registratore che riceve la vendita e chiude il collegamento senza rispondere
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let t = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut c, _) = server.accept().unwrap();
            let mut b = [0u8; 65536];
            let _ = c.read(&mut b);
        }
    });
    let cfg = RtConfig { driver: Driver::EpsonXml { host: "127.0.0.1".into(), port, timeout_ms: 2000 }, ..Default::default() };
    assert!(emit(&cfg, &sample()).unwrap_err().unconfirmed());
    let cfg = RtConfig { driver: Driver::Template { transport: template::Transport::Http { host: "127.0.0.1".into(), port, path: "/".into(), content_type: String::new(), timeout_ms: 2000 }, templates: Default::default() }, ..Default::default() };
    assert!(emit(&cfg, &sample()).unwrap_err().unconfirmed());
    t.join().unwrap();
    // spento: la vendita non è mai partita
    let cfg = RtConfig { driver: Driver::EpsonXml { host: "127.0.0.1".into(), port: 9, timeout_ms: 2000 }, ..Default::default() };
    assert!(!emit(&cfg, &sample()).unwrap_err().unconfirmed());
}

#[test]
fn resi_e_lotteria_solo_dove_si_possono_trasmettere() {
    let mut r = sample();
    r.lines[0].refund = true;
    let dir = std::env::temp_dir().join(format!("ga-rt-resi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cmd.txt");
    let tpl = |line: &str| RtConfig { driver: Driver::Template { transport: template::Transport::File { path: path.display().to_string(), response: String::new(), timeout_ms: 500 }, templates: template::Templates { line: line.into(), ..Default::default() } }, ..Default::default() };
    // modello senza {refund}: il reso partirebbe come una vendita
    assert!(emit(&tpl("R{dept} {price}"), &r).is_err());
    assert!(!path.exists());
    assert!(emit(&tpl("R{dept} {price} RESO={refund}"), &r).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(tpl("R{dept}").cannot_send("ABCD1234", false).is_some());
    assert!(tpl("R{dept} {lottery}").cannot_send("ABCD1234", false).is_none());
    let ini = RtConfig { driver: Driver::IniAdapter { exe: String::new(), port: String::new(), ip: String::new() }, ..Default::default() };
    assert!(ini.cannot_send("ABCD1234", false).is_some() && ini.cannot_send("", true).is_none());
    r.refund_of = Some(("99MEX012345".into(), "0012".into(), "0034".into(), "05-11-2026".into()));
    assert!(ini::to_ini(&r, "", "").contains("MsgCortesia=RESO DOC. 0012-0034 DEL 05-11-2026 99MEX012345#0D#0AGrazie e"));
}

#[test]
fn epson_network_unreachable_is_error() {
    let cfg = RtConfig { driver: Driver::EpsonXml { host: "127.0.0.1".into(), port: 9, timeout_ms: 2000 }, ..Default::default() };
    assert!(emit(&cfg, &sample()).is_err());
}

#[test]
fn simulator_writes_files() {
    let dir = std::env::temp_dir().join(format!("ga-rt-sim-{}", std::process::id()));
    let cfg = RtConfig { driver: Driver::Simulator { folder: dir.display().to_string() }, ..Default::default() };
    let o = emit(&cfg, &sample()).unwrap();
    assert!(o.simulated);
    assert_eq!(o.receipt_number, "0001");
    let o2 = emit(&cfg, &sample()).unwrap();
    assert_eq!(o2.receipt_number, "0002");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn departments() {
    let mut cfg = RtConfig::default();
    cfg.departments.push(DepartmentMap { key: "N4".into(), department: 7 });
    assert_eq!(cfg.department_for(dec!(22), None), 1);
    assert_eq!(cfg.department_for(dec!(10.00), None), 2);
    assert_eq!(cfg.department_for(dec!(0), Some("N4")), 7);
    assert_eq!(cfg.department_for(dec!(0), Some("N2.2")), 1);
    // sul registratore le nature sono senza dettaglio
    cfg.departments.push(DepartmentMap { key: "n2".into(), department: 8 });
    assert_eq!(cfg.department_for(dec!(0), Some("N2.2")), 8);
}
