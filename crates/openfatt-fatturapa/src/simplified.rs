//! Fatture semplificate (formato FSM10, art. 21-bis DPR 633/72): le emettono distributori,
//! ristoranti, parcheggi. Hanno un tracciato loro, con gli importi IVA inclusa; qui si leggono
//! nello stesso modello delle fatture ordinarie, con imponibile e imposta scorporati.

use openfatt_core::money::round2;
use roxmltree::Node;
use rust_decimal::Decimal;

use crate::model::*;
use crate::parse::{anagrafica, attachments, child, children, date, dec, dec_or, id_fiscale, indirizzo, text, text_or, transmission, ParseError};

pub(crate) const ROOT: &str = "FatturaElettronicaSemplificata";
/// Formato di trasmissione: attributo `versione` delle fatture semplificate.
pub const FORMAT: &str = "FSM10";

/// Aliquota più vicina a quella che risulta dagli importi: quando il documento riporta solo
/// l'imposta, dividendo due importi arrotondati al centesimo non si ritrova mai quella esatta.
fn nearest_rate(taxable: Decimal, tax: Decimal) -> Decimal {
    if taxable.is_zero() {
        return Decimal::ZERO;
    }
    let r = tax * Decimal::ONE_HUNDRED / taxable;
    [4, 5, 10, 22].into_iter().map(Decimal::from).min_by_key(|k| (*k - r).abs()).filter(|k| round2(taxable * k / Decimal::ONE_HUNDRED) == tax || (*k - r).abs() < Decimal::ONE).unwrap_or(round2(r))
}

fn header(h: Node) -> Header {
    let cedente = child(h, "CedentePrestatore")
        .map(|c| CedentePrestatore {
            id_fiscale_iva: id_fiscale(child(c, "IdFiscaleIVA")).unwrap_or_default(),
            codice_fiscale: text(c, "CodiceFiscale"),
            anagrafica: anagrafica(Some(c)),
            regime_fiscale: text_or(c, "RegimeFiscale"),
            sede: indirizzo(child(c, "Sede")),
            stabile_organizzazione: child(c, "StabileOrganizzazione").map(|s| indirizzo(Some(s))),
            ..Default::default()
        })
        .unwrap_or_default();
    let cessionario = child(h, "CessionarioCommittente")
        .map(|c| {
            let ids = child(c, "IdentificativiFiscali");
            let other = child(c, "AltriDatiIdentificativi");
            CessionarioCommittente {
                id_fiscale_iva: ids.and_then(|i| id_fiscale(child(i, "IdFiscaleIVA"))),
                codice_fiscale: ids.and_then(|i| text(i, "CodiceFiscale")),
                anagrafica: anagrafica(other),
                sede: indirizzo(other.and_then(|o| child(o, "Sede"))),
                ..Default::default()
            }
        })
        .unwrap_or_default();
    Header { dati_trasmissione: transmission(child(h, "DatiTrasmissione")), cedente, cessionario, soggetto_emittente: text(h, "SoggettoEmittente"), ..Default::default() }
}

fn body(b: Node) -> Body {
    let dg = child(b, "DatiGenerali");
    let d = dg.and_then(|g| child(g, "DatiGeneraliDocumento"));
    let mut linee = Vec::new();
    let mut riepilogo: Vec<DatiRiepilogo> = Vec::new();
    let mut total = Decimal::ZERO;
    for (i, s) in children(b, "DatiBeniServizi").enumerate() {
        let gross = dec_or(s, "Importo");
        let iva = child(s, "DatiIVA");
        let natura = text(s, "Natura");
        let declared = iva.and_then(|v| dec(v, "Imposta"));
        let (taxable, tax, rate) = match (iva.and_then(|v| dec(v, "Aliquota")), declared) {
            (Some(r), Some(t)) => (gross - t, t, r),
            (Some(r), None) => {
                let taxable = round2(gross * Decimal::ONE_HUNDRED / (Decimal::ONE_HUNDRED + r));
                (taxable, gross - taxable, r)
            }
            (None, Some(t)) if natura.is_none() => (gross - t, t, nearest_rate(gross - t, t)),
            _ => (gross, Decimal::ZERO, Decimal::ZERO),
        };
        total += gross;
        match riepilogo.iter_mut().find(|r| r.aliquota_iva == rate && r.natura == natura) {
            Some(r) => {
                r.imponibile_importo += taxable;
                r.imposta += tax;
            }
            None => riepilogo.push(DatiRiepilogo {
                aliquota_iva: rate,
                natura: natura.clone(),
                imponibile_importo: taxable,
                imposta: tax,
                esigibilita_iva: (!rate.is_zero()).then(|| "I".to_string()),
                riferimento_normativo: text(s, "RiferimentoNormativo"),
                ..Default::default()
            }),
        }
        linee.push(DettaglioLinee { numero_linea: i as u32 + 1, descrizione: text_or(s, "Descrizione"), prezzo_unitario: taxable, prezzo_totale: taxable, aliquota_iva: rate, natura, ..Default::default() });
    }
    let documento = d
        .map(|d| DatiGeneraliDocumento {
            tipo_documento: text_or(d, "TipoDocumento"),
            divisa: text_or(d, "Divisa"),
            data: date(d, "Data"),
            numero: text_or(d, "Numero"),
            dati_bollo: text(d, "BolloVirtuale").map(|b| DatiBollo { bollo_virtuale: b == "SI", importo_bollo: None }),
            importo_totale_documento: Some(total),
            ..Default::default()
        })
        .unwrap_or_default();
    let mut dati_generali = DatiGenerali { documento, ..Default::default() };
    if let Some(r) = dg.and_then(|g| child(g, "DatiFatturaRettificata")) {
        dati_generali.fatture_collegate.push(DatiDocumentiCorrelati { id_documento: text_or(r, "NumeroFR"), data: date(r, "DataFR"), ..Default::default() });
        dati_generali.documento.causale.extend(text(r, "ElementiRettificati"));
    }
    Body { dati_generali, linee, riepilogo, allegati: attachments(b), ..Default::default() }
}

pub(crate) fn read(root: Node) -> Result<FatturaElettronica, ParseError> {
    let h = child(root, "FatturaElettronicaHeader").ok_or_else(|| ParseError("FatturaElettronicaHeader mancante".into()))?;
    let bodies: Vec<Body> = children(root, "FatturaElettronicaBody").map(body).collect();
    if bodies.is_empty() {
        return Err(ParseError("FatturaElettronicaBody mancante".into()));
    }
    Ok(FatturaElettronica { versione: root.attribute("versione").unwrap_or(FORMAT).to_string(), header: header(h), bodies })
}

#[cfg(test)]
mod tests {
    use openfatt_core::dec;
    use openfatt_core::model::DocKind;

    /// Ricevuta di un distributore e nota di credito semplificata: importi scorporati, IVA
    /// ricavata dall'imposta o dall'aliquota, totale uguale a quanto pagato.
    #[test]
    fn fattura_semplificata() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:FatturaElettronicaSemplificata versione="FSM10" xmlns:p="http://ivaservizi.agenziaentrate.gov.it/docs/xsd/fatture/v1.0">
<FatturaElettronicaHeader>
<DatiTrasmissione><IdTrasmittente><IdPaese>IT</IdPaese><IdCodice>01234567890</IdCodice></IdTrasmittente><ProgressivoInvio>00001</ProgressivoInvio><FormatoTrasmissione>FSM10</FormatoTrasmissione><CodiceDestinatario>ABCDEFG</CodiceDestinatario></DatiTrasmissione>
<CedentePrestatore><IdFiscaleIVA><IdPaese>IT</IdPaese><IdCodice>01234567890</IdCodice></IdFiscaleIVA><Denominazione>Distributore Prova S.r.l.</Denominazione><Sede><Indirizzo>Via Prova 1</Indirizzo><CAP>38121</CAP><Comune>Trento</Comune><Provincia>TN</Provincia><Nazione>IT</Nazione></Sede><RegimeFiscale>RF01</RegimeFiscale></CedentePrestatore>
<CessionarioCommittente><IdentificativiFiscali><IdFiscaleIVA><IdPaese>IT</IdPaese><IdCodice>12345678903</IdCodice></IdFiscaleIVA></IdentificativiFiscali></CessionarioCommittente>
</FatturaElettronicaHeader>
<FatturaElettronicaBody>
<DatiGenerali><DatiGeneraliDocumento><TipoDocumento>TD08</TipoDocumento><Divisa>EUR</Divisa><Data>2026-12-01</Data><Numero>S/12</Numero></DatiGeneraliDocumento><DatiFatturaRettificata><NumeroFR>S/9</NumeroFR><DataFR>2026-11-02</DataFR><ElementiRettificati>importo</ElementiRettificati></DatiFatturaRettificata></DatiGenerali>
<DatiBeniServizi><Descrizione>Gasolio</Descrizione><Importo>50.00</Importo><DatiIVA><Aliquota>22.00</Aliquota></DatiIVA></DatiBeniServizi>
<DatiBeniServizi><Descrizione>Olio</Descrizione><Importo>12.35</Importo><DatiIVA><Imposta>2.23</Imposta></DatiIVA></DatiBeniServizi>
<DatiBeniServizi><Descrizione>Pedaggio</Descrizione><Importo>3.10</Importo><DatiIVA/><Natura>N1</Natura></DatiBeniServizi>
</FatturaElettronicaBody>
</p:FatturaElettronicaSemplificata>"#;
        let f = crate::parse(xml).unwrap();
        let b = &f.bodies[0];
        assert_eq!(f.header.cedente.anagrafica.display(), "Distributore Prova S.r.l.");
        assert_eq!(b.riepilogo.iter().map(|r| (r.aliquota_iva, r.imponibile_importo, r.imposta)).collect::<Vec<_>>(), [(dec!(22.00), dec!(51.10), dec!(11.25)), (dec!(0), dec!(3.10), dec!(0))]);
        assert_eq!(crate::to_domain::declared_total(b), dec!(65.45));
        let d = crate::to_domain::purchase_document(&f, 0).unwrap();
        assert_eq!((d.kind, d.external_number.as_str()), (DocKind::PurchaseCreditNote, "S/12"));
        let t = openfatt_core::calc::compute(&d).unwrap();
        assert_eq!((t.taxable, t.tax, t.total), (dec!(54.20), dec!(11.25), dec!(65.45)));
        assert_eq!(openfatt_core::codes::document_type("TD08"), "Nota di credito semplificata");
        // un file che finge di esserlo ma è vuoto non è una fattura
        assert!(crate::parse("<FatturaElettronicaSemplificata/>").is_err());
    }
}
