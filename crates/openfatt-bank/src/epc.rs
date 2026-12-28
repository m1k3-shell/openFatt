//! Bonifico SEPA da inquadrare con l'app della banca: testo del codice QR secondo le linee
//! guida dell'European Payments Council (EPC069-12, versione 002). Chi paga trova già
//! scritti beneficiario, IBAN, importo e causale, senza ricopiarli.

use rust_decimal::Decimal;

use crate::{normalize_iban, sepa_text};

/// Lunghezze massime della norma.
const NAME: usize = 70;
const REMITTANCE: usize = 140;

/// Dati del bonifico proposto a chi paga.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transfer {
    /// Beneficiario: l'intestatario del conto.
    pub name: String,
    pub iban: String,
    /// Facoltativo per i conti dell'area SEPA: si scrive solo se è valido.
    pub bic: String,
    pub amount: Decimal,
    /// Causale.
    pub text: String,
}

/// BIC di 8 o 11 caratteri: banca (4 lettere), paese (2 lettere), località, filiale.
fn bic_valid(s: &str) -> bool {
    matches!(s.len(), 8 | 11) && s.is_ascii() && s[..6].bytes().all(|b| b.is_ascii_uppercase()) && s[6..].bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// Testo da mettere nel QR, oppure il motivo per cui non si può fare.
pub fn payload(t: &Transfer) -> Result<String, String> {
    let name = sepa_text(&t.name, NAME);
    if name.is_empty() {
        return Err("Manca il nome dell'azienda".into());
    }
    let iban = normalize_iban(&t.iban);
    if iban.is_empty() {
        return Err("Manca l'IBAN dell'azienda".into());
    }
    if !openfatt_core::fiscal::iban_valido(&iban) {
        return Err("L'IBAN dell'azienda non è valido".into());
    }
    let amount = openfatt_core::money::round2(t.amount);
    if amount < Decimal::new(1, 2) || amount > Decimal::new(99_999_999_999, 2) {
        return Err("L'importo deve essere fra 0,01 e 999.999.999,99 euro".into());
    }
    let bic = normalize_iban(&t.bic);
    let bic = if bic_valid(&bic) { bic } else { String::new() };
    let text = sepa_text(&t.text, REMITTANCE);
    // versione 002, caratteri UTF-8, bonifico SEPA; scopo e causale strutturata vuoti
    let fields = ["BCD", "002", "1", "SCT", &bic, &name, &iban, &format!("EUR{:.2}", amount), "", "", &text];
    // gli ultimi campi vuoti non si scrivono
    Ok(fields.join("\n").trim_end_matches('\n').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn sample() -> Transfer {
        Transfer { name: "Bottega dell'Orafo S.r.l.".into(), iban: "it60 x054 2811 1010 0000 0123 456".into(), bic: "BPMOIT22XXX".into(), amount: dec!(1234.5), text: "Fattura 12/A del 05/01/2027".into() }
    }

    #[test]
    fn contenuto_secondo_la_norma() {
        assert_eq!(payload(&sample()).unwrap(), "BCD\n002\n1\nSCT\nBPMOIT22XXX\nBottega dell'Orafo S.r.l.\nIT60X0542811101000000123456\nEUR1234.50\n\n\nFattura 12/A del 05/01/2027");
        // senza causale non restano righe vuote in fondo; un BIC sbagliato non si scrive
        let t = Transfer { text: "  ".into(), bic: "BANCA".into(), ..sample() };
        assert_eq!(payload(&t).unwrap(), "BCD\n002\n1\nSCT\n\nBottega dell'Orafo S.r.l.\nIT60X0542811101000000123456\nEUR1234.50");
    }

    #[test]
    fn caratteri_e_lunghezze() {
        let t = Transfer { name: "Società «Caffè & Tè»\nS.n.c. ".repeat(5), text: "Causale lunga ".repeat(30), ..sample() };
        let p = payload(&t).unwrap();
        let rows: Vec<&str> = p.split('\n').collect();
        // un a capo nel nome non deve spostare i campi successivi
        assert_eq!(rows.len(), 11);
        assert!(rows[5].starts_with("Societa Caffe + Te S.n.c."), "{}", rows[5]);
        assert!(rows[5].len() <= 70 && rows[10].len() <= 140);
        assert!(p.len() <= 331);
    }

    #[test]
    fn dati_che_mancano() {
        for (t, word) in [
            (Transfer { iban: String::new(), ..sample() }, "Manca l'IBAN"),
            (Transfer { iban: "IT60X0542811101000000123457".into(), ..sample() }, "non è valido"),
            (Transfer { name: " ".into(), ..sample() }, "nome"),
            (Transfer { amount: dec!(0), ..sample() }, "importo"),
            (Transfer { amount: dec!(-5), ..sample() }, "importo"),
            (Transfer { amount: dec!(1000000000), ..sample() }, "importo"),
        ] {
            let e = payload(&t).unwrap_err();
            assert!(e.contains(word), "{}", e);
        }
    }
}
