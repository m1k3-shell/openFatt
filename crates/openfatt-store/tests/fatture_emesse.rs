//! Fatture emesse con un altro programma: che cosa resta della fattura dopo l'importazione.
//! Tutti i dati sono inventati e gli XML si costruiscono qui, con gli importi calcolati a mano
//! nei commenti.

use chrono::NaiveDate;
use openfatt_core::calc;
use openfatt_core::dec;
use openfatt_core::model::*;
use openfatt_fatturapa::{parse_bytes, to_domain};
use openfatt_store::{BulkImport, BulkOptions, BulkReport, Store};

const AZIENDA: &str = "01234567890";

/// Parti di una fattura che cambiano da un test all'altro.
struct Xml {
    formato: &'static str,
    destinatario: &'static str,
    cedente: &'static str,
    tipo: &'static str,
    numero: &'static str,
    /// Dopo il numero, in DatiGeneraliDocumento: bollo, cassa, totale.
    generali: &'static str,
    /// Dopo DatiGeneraliDocumento: ordini, contratti.
    riferimenti: &'static str,
    righe: &'static str,
    pagamento: &'static str,
}

impl Default for Xml {
    /// Forfettario: 1.000 + rivalsa INPS 4% (40) = 1.040, tutto N2.2; bollo di 2 euro
    /// dichiarato ma non addebitato, quindi fuori dal totale.
    fn default() -> Self {
        Xml {
            formato: "FPR12",
            destinatario: "ABC1234",
            cedente: AZIENDA,
            tipo: "TD01",
            numero: "12",
            generali: "<DatiBollo><BolloVirtuale>SI</BolloVirtuale><ImportoBollo>2.00</ImportoBollo></DatiBollo>\
                <DatiCassaPrevidenziale><TipoCassa>TC22</TipoCassa><AlCassa>4.00</AlCassa><ImportoContributoCassa>40.00</ImportoContributoCassa><ImponibileCassa>1000.00</ImponibileCassa><AliquotaIVA>0.00</AliquotaIVA><Natura>N2.2</Natura></DatiCassaPrevidenziale>\
                <ImportoTotaleDocumento>1040.00</ImportoTotaleDocumento>",
            riferimenti: "",
            righe: "<DettaglioLinee><NumeroLinea>1</NumeroLinea><Descrizione>Consulenza</Descrizione><Quantita>10.00</Quantita><PrezzoUnitario>100.00</PrezzoUnitario><PrezzoTotale>1000.00</PrezzoTotale><AliquotaIVA>0.00</AliquotaIVA><Natura>N2.2</Natura></DettaglioLinee>\
                <DatiRiepilogo><AliquotaIVA>0.00</AliquotaIVA><Natura>N2.2</Natura><ImponibileImporto>1040.00</ImponibileImporto><Imposta>0.00</Imposta><RiferimentoNormativo>Regime forfettario</RiferimentoNormativo></DatiRiepilogo>",
            pagamento: "<DatiPagamento><CondizioniPagamento>TP02</CondizioniPagamento><DettaglioPagamento><ModalitaPagamento>MP05</ModalitaPagamento><DataScadenzaPagamento>2026-04-09</DataScadenzaPagamento><ImportoPagamento>1040.00</ImportoPagamento></DettaglioPagamento></DatiPagamento>",
        }
    }
}

impl Xml {
    fn bytes(&self) -> Vec<u8> {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<p:FatturaElettronica versione="{f}" xmlns:p="http://ivaservizi.agenziaentrate.gov.it/docs/xsd/fatture/v1.2"><FatturaElettronicaHeader>
<DatiTrasmissione><IdTrasmittente><IdPaese>IT</IdPaese><IdCodice>{ced}</IdCodice></IdTrasmittente><ProgressivoInvio>1</ProgressivoInvio><FormatoTrasmissione>{f}</FormatoTrasmissione><CodiceDestinatario>{dest}</CodiceDestinatario></DatiTrasmissione>
<CedentePrestatore><DatiAnagrafici><IdFiscaleIVA><IdPaese>IT</IdPaese><IdCodice>{ced}</IdCodice></IdFiscaleIVA><Anagrafica><Denominazione>Studio di Prova</Denominazione></Anagrafica><RegimeFiscale>RF19</RegimeFiscale></DatiAnagrafici><Sede><Indirizzo>Via Inventata 1</Indirizzo><CAP>00100</CAP><Comune>Roma</Comune><Provincia>RM</Provincia><Nazione>IT</Nazione></Sede></CedentePrestatore>
<CessionarioCommittente><DatiAnagrafici><IdFiscaleIVA><IdPaese>IT</IdPaese><IdCodice>12345678903</IdCodice></IdFiscaleIVA><Anagrafica><Denominazione>Cliente Inventato S.r.l.</Denominazione></Anagrafica></DatiAnagrafici><Sede><Indirizzo>Via Finta 2</Indirizzo><CAP>20100</CAP><Comune>Milano</Comune><Provincia>MI</Provincia><Nazione>IT</Nazione></Sede></CessionarioCommittente>
</FatturaElettronicaHeader><FatturaElettronicaBody><DatiGenerali><DatiGeneraliDocumento><TipoDocumento>{tipo}</TipoDocumento><Divisa>EUR</Divisa><Data>2026-03-10</Data><Numero>{num}</Numero>{gen}</DatiGeneraliDocumento>{rif}</DatiGenerali>
<DatiBeniServizi>{righe}</DatiBeniServizi>{pag}</FatturaElettronicaBody></p:FatturaElettronica>"#,
            f = self.formato, ced = self.cedente, dest = self.destinatario, tipo = self.tipo, num = self.numero,
            gen = self.generali, rif = self.riferimenti, righe = self.righe, pag = self.pagamento
        )
        .into_bytes()
    }
}

/// Busta PKCS#7 minima attorno all'XML, senza una firma vera (il programma non la verifica).
fn p7m(content: &[u8]) -> Vec<u8> {
    fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut v = vec![tag, 0x84];
        v.extend((content.len() as u32).to_be_bytes());
        v.extend_from_slice(content);
        v
    }
    let data = tlv(0x06, &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01]);
    let encap = tlv(0x30, &[data, tlv(0xA0, &tlv(0x04, content))].concat());
    let signed = tlv(0x30, &[tlv(0x02, &[1]), tlv(0x31, &[]), encap, tlv(0x31, &[])].concat());
    let oid = tlv(0x06, &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02]);
    tlv(0x30, &[oid, tlv(0xA0, &signed)].concat())
}

fn store() -> Store {
    let s = Store::open_in_memory().unwrap();
    s.set_company(&Company { name: "Studio di Prova".into(), vat_number: AZIENDA.into(), regime_fiscale: "RF19".into(), ..Default::default() }).unwrap();
    s
}

/// Importa i file come fa il programma, passando da una cartella che poi si cancella.
fn import(s: &Store, test: &str, files: &[(&str, Vec<u8>)]) -> BulkReport {
    let dir = std::env::temp_dir().join(format!("openfatt-emesse-{}-{}", std::process::id(), test));
    std::fs::create_dir_all(&dir).unwrap();
    let paths = files
        .iter()
        .map(|(name, bytes)| {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        })
        .collect();
    let mut job = BulkImport::new(paths, BulkOptions::default());
    while s.bulk_slice(&mut job, std::time::Duration::from_secs(1)).unwrap() {}
    std::fs::remove_dir_all(&dir).unwrap();
    job.report
}

/// Il documento nato dall'unica fattura importata, senza niente da segnalare.
fn imported(s: &Store, test: &str, x: &Xml) -> Document {
    let r = import(s, test, &[("prova.xml", x.bytes())]);
    assert!(r.errors.is_empty() && r.checks.is_empty(), "{:?} {:?}", r.errors, r.checks);
    assert_eq!(r.issued, 1);
    s.document(s.documents(&Default::default()).unwrap()[0].id).unwrap()
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

#[test]
fn forfettario_con_rivalsa_e_bollo_non_addebitato() {
    let doc = imported(&store(), "forfettario", &Xml::default());
    let t = calc::compute(&doc).unwrap();
    assert_eq!((t.total, t.net_to_pay), (dec!(1040), dec!(1040)));
    assert_eq!(t.pension_fund.as_ref().map(|p| (p.kind.as_str(), p.amount)), Some(("TC22", dec!(40))));
    assert_eq!((t.stamp, t.stamp_charged), (Some(dec!(2)), false));
    assert_eq!((doc.lines[0].vat.natura.as_deref(), doc.lines[0].vat.legal_ref.as_str()), (Some("N2.2"), "Regime forfettario"));
    assert_eq!((doc.due_dates[0].date, doc.due_dates[0].amount, doc.due_dates[0].paid), (d(2026, 4, 9), dec!(1040), dec!(0)));
}

#[test]
fn bollo_addebitato_non_si_somma_due_volte() {
    // 1.000 + 40 di rivalsa + 2 di bollo (N1, fuori dalla base della rivalsa) = 1.042
    let x = Xml {
        generali: "<DatiBollo><BolloVirtuale>SI</BolloVirtuale><ImportoBollo>2.00</ImportoBollo></DatiBollo>\
            <DatiCassaPrevidenziale><TipoCassa>TC22</TipoCassa><AlCassa>4.00</AlCassa><ImportoContributoCassa>40.00</ImportoContributoCassa><ImponibileCassa>1000.00</ImponibileCassa><AliquotaIVA>0.00</AliquotaIVA><Natura>N2.2</Natura></DatiCassaPrevidenziale>\
            <ImportoTotaleDocumento>1042.00</ImportoTotaleDocumento>",
        righe: "<DettaglioLinee><NumeroLinea>1</NumeroLinea><Descrizione>Consulenza</Descrizione><Quantita>1.00</Quantita><PrezzoUnitario>1000.00</PrezzoUnitario><PrezzoTotale>1000.00</PrezzoTotale><AliquotaIVA>0.00</AliquotaIVA><Natura>N2.2</Natura></DettaglioLinee>\
            <DettaglioLinee><NumeroLinea>2</NumeroLinea><Descrizione>Rimborso bollo</Descrizione><PrezzoUnitario>2.00</PrezzoUnitario><PrezzoTotale>2.00</PrezzoTotale><AliquotaIVA>0.00</AliquotaIVA><Natura>N1</Natura></DettaglioLinee>\
            <DatiRiepilogo><AliquotaIVA>0.00</AliquotaIVA><Natura>N2.2</Natura><ImponibileImporto>1040.00</ImponibileImporto><Imposta>0.00</Imposta></DatiRiepilogo>\
            <DatiRiepilogo><AliquotaIVA>0.00</AliquotaIVA><Natura>N1</Natura><ImponibileImporto>2.00</ImponibileImporto><Imposta>0.00</Imposta></DatiRiepilogo>",
        pagamento: "",
        ..Default::default()
    };
    let t = calc::compute(&imported(&store(), "bollo", &x)).unwrap();
    assert_eq!((t.total, t.stamp), (dec!(1042), Some(dec!(2))));
}

#[test]
fn pubblica_amministrazione_con_riferimenti_e_termini_in_giorni() {
    // 2 x 500 con sconto 10% = 900; IVA 22% = 198; totale 1.098, da pagare 900 (scissione)
    let x = Xml {
        formato: "FPA12",
        destinatario: "UFABCD",
        numero: "7/PA",
        generali: "<ImportoTotaleDocumento>1098.00</ImportoTotaleDocumento>",
        riferimenti: "<DatiContratto><IdDocumento>CTR-5</IdDocumento><Data>2026-01-15</Data><CodiceCommessaConvenzione>COMM1</CodiceCommessaConvenzione><CodiceCUP>CUPINVENTATO001</CodiceCUP><CodiceCIG>CIGFINTO01</CodiceCIG></DatiContratto>\
            <DatiRicezione><IdDocumento>RIC-1</IdDocumento><CodiceCIG>CIGFINTO02</CodiceCIG></DatiRicezione>",
        righe: "<DettaglioLinee><NumeroLinea>1</NumeroLinea><Descrizione>Servizio</Descrizione><Quantita>2.00</Quantita><PrezzoUnitario>500.00</PrezzoUnitario><ScontoMaggiorazione><Tipo>SC</Tipo><Percentuale>10.00</Percentuale></ScontoMaggiorazione><PrezzoTotale>900.00</PrezzoTotale><AliquotaIVA>22.00</AliquotaIVA></DettaglioLinee>\
            <DatiRiepilogo><AliquotaIVA>22.00</AliquotaIVA><ImponibileImporto>900.00</ImponibileImporto><Imposta>198.00</Imposta><EsigibilitaIVA>S</EsigibilitaIVA></DatiRiepilogo>",
        pagamento: "<DatiPagamento><CondizioniPagamento>TP01</CondizioniPagamento>\
            <DettaglioPagamento><ModalitaPagamento>MP05</ModalitaPagamento><DataRiferimentoTerminiPagamento>2026-03-10</DataRiferimentoTerminiPagamento><GiorniTerminiPagamento>30</GiorniTerminiPagamento><ImportoPagamento>400.00</ImportoPagamento></DettaglioPagamento>\
            <DettaglioPagamento><ModalitaPagamento>MP05</ModalitaPagamento><DataScadenzaPagamento>2026-05-09</DataScadenzaPagamento><ImportoPagamento>500.00</ImportoPagamento></DettaglioPagamento></DatiPagamento>",
        ..Default::default()
    };
    let doc = imported(&store(), "pa", &x);
    let t = calc::compute(&doc).unwrap();
    assert_eq!((t.total, t.net_to_pay), (dec!(1098), dec!(900)));
    assert_eq!((doc.party.sdi_code.as_str(), doc.party.is_pa), ("UFABCD", true));
    let refs: Vec<_> = doc.related.iter().map(|r| (r.kind.as_str(), r.number.as_str(), r.cig.as_str(), r.cup.as_str(), r.commessa.as_str())).collect();
    assert_eq!(refs, vec![("CONTRATTO", "CTR-5", "CIGFINTO01", "CUPINVENTATO001", "COMM1"), ("RICEZIONE", "RIC-1", "CIGFINTO02", "", "")]);
    // la prima dà solo i termini, 30 giorni dal 10/03; la seconda la data
    let dues: Vec<_> = doc.due_dates.iter().map(|x| (x.date, x.amount)).collect();
    assert_eq!(dues, vec![(d(2026, 4, 9), dec!(400)), (d(2026, 5, 9), dec!(500))]);
}

/// Nelle fatture ricevute i termini in giorni valgono allo stesso modo.
#[test]
fn termini_in_giorni_negli_acquisti() {
    let due = |terms: &str| {
        let text = String::from_utf8(Xml::default().bytes()).unwrap();
        let xml = text.replace("<DataScadenzaPagamento>2026-04-09</DataScadenzaPagamento>", terms);
        to_domain::purchase_document(&parse_bytes(xml.as_bytes()).unwrap(), 0).unwrap().due_dates[0].date
    };
    assert_eq!(due("<DataRiferimentoTerminiPagamento>2026-03-31</DataRiferimentoTerminiPagamento><GiorniTerminiPagamento>60</GiorniTerminiPagamento>"), d(2026, 5, 30));
    // senza data di riferimento si conta dalla data del documento
    assert_eq!(due("<GiorniTerminiPagamento>30</GiorniTerminiPagamento>"), d(2026, 4, 9));
    // la data scritta vale più dei giorni
    assert_eq!(due("<GiorniTerminiPagamento>30</GiorniTerminiPagamento><DataScadenzaPagamento>2026-06-30</DataScadenzaPagamento>"), d(2026, 6, 30));
    assert_eq!(due(""), d(2026, 3, 10));
}

#[test]
fn ritenuta_sulla_meta_del_compenso() {
    // provvigione 1.000 + IVA 220 = 1.220; ritenuta 23% sul 50% = 115; netto 1.105
    let x = Xml {
        generali: "<DatiRitenuta><TipoRitenuta>RT01</TipoRitenuta><ImportoRitenuta>115.00</ImportoRitenuta><AliquotaRitenuta>23.00</AliquotaRitenuta><CausalePagamento>Q</CausalePagamento></DatiRitenuta><ImportoTotaleDocumento>1220.00</ImportoTotaleDocumento>",
        righe: "<DettaglioLinee><NumeroLinea>1</NumeroLinea><Descrizione>Provvigioni</Descrizione><PrezzoUnitario>1000.00</PrezzoUnitario><PrezzoTotale>1000.00</PrezzoTotale><AliquotaIVA>22.00</AliquotaIVA><Ritenuta>SI</Ritenuta></DettaglioLinee>\
            <DatiRiepilogo><AliquotaIVA>22.00</AliquotaIVA><ImponibileImporto>1000.00</ImponibileImporto><Imposta>220.00</Imposta></DatiRiepilogo>",
        pagamento: "<DatiPagamento><CondizioniPagamento>TP02</CondizioniPagamento><DettaglioPagamento><ModalitaPagamento>MP05</ModalitaPagamento><DataScadenzaPagamento>2026-04-09</DataScadenzaPagamento><ImportoPagamento>1105.00</ImportoPagamento></DettaglioPagamento></DatiPagamento>",
        ..Default::default()
    };
    let doc = imported(&store(), "ritenuta", &x);
    assert_eq!(doc.withholdings[0].base_percent, dec!(50));
    assert_eq!(calc::compute(&doc).unwrap().net_to_pay, dec!(1105));
}

#[test]
fn stessa_fattura_firmata_e_non() {
    let s = store();
    let xml = Xml::default().bytes();
    let r = import(&s, "firmata", &[("a.xml", xml.clone()), ("b.xml.p7m", p7m(&xml))]);
    assert_eq!((r.issued, r.duplicates), (1, 1));
    let r = import(&s, "firmata", &[("c.xml.p7m", p7m(&xml))]);
    assert_eq!((r.issued, r.duplicates), (0, 1));
}
