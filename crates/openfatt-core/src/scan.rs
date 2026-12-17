//! Lettura dei codici a barre con dati variabili.
//!
//! - **EAN-13 a uso interno** (prefissi GS1 20-29, riservati alla circolazione nel punto
//!   vendita): le bilance stampano etichette con il codice dell'articolo e il peso o il
//!   prezzo. La disposizione delle cifre cambia da bilancia a bilancia, quindi si configura
//!   per prefisso.
//! - **GS1-128** (ex UCC/EAN-128): codici con identificatori di applicazione (AI), per
//!   esempio GTIN (01), lotto (10), scadenza (17), seriale (21), quantità (30/37), peso
//!   netto in kg (310n) e importo da pagare (392n). I lettori mandano il carattere FNC1
//!   come GS (0x1D) e possono anteporre l'identificativo di simbologia `]C1`; si accetta
//!   anche la forma leggibile con le parentesi, es. `(01)08012345678906(10)L12`.
//!
//! Riferimento: GS1 General Specifications (tabella degli identificatori di applicazione e
//! prefissi 20-29 per la numerazione a circolazione ristretta).

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::model::ean13_check_digit;

/// Cosa c'è nella parte variabile dell'etichetta della bilancia.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ScaleValue {
    /// Peso: con 3 decimali le cifre sono grammi.
    #[default]
    Weight,
    /// Prezzo da pagare (IVA compresa): con 2 decimali le cifre sono centesimi.
    Price,
    /// Numero di pezzi.
    Count,
}

impl ScaleValue {
    pub const ALL: [ScaleValue; 3] = [ScaleValue::Weight, ScaleValue::Price, ScaleValue::Count];
    pub fn label(self) -> &'static str {
        match self {
            ScaleValue::Weight => "Peso (kg)",
            ScaleValue::Price => "Prezzo (€)",
            ScaleValue::Count => "Pezzi",
        }
    }
}

/// Disposizione delle cifre di un'etichetta EAN-13 a uso interno:
/// `prefisso (2) + codice articolo + [cifre da saltare] + valore + controllo (1)`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScaleRule {
    /// Prefisso di due cifre fra 20 e 29.
    pub prefix: String,
    /// Cifre del codice articolo (da 4 a 6).
    pub item_digits: u8,
    /// Cifre fra codice e valore da ignorare (es. il controllo del prezzo di alcune bilance).
    pub skip_digits: u8,
    pub value: ScaleValue,
    /// Decimali del valore: 3 per il peso in grammi, 2 per il prezzo in centesimi.
    pub decimals: u8,
}

impl Default for ScaleRule {
    fn default() -> Self {
        ScaleRule { prefix: "21".into(), item_digits: 5, skip_digits: 0, value: ScaleValue::Weight, decimals: 3 }
    }
}

impl ScaleRule {
    /// Cifre del valore: le 10 dopo il prefisso, tolto il codice e le cifre saltate.
    pub fn value_digits(&self) -> usize {
        10usize.saturating_sub(self.item_digits as usize + self.skip_digits as usize)
    }

    pub fn problem(&self) -> Option<&'static str> {
        let p = self.prefix.trim();
        if p.len() != 2 || !p.starts_with('2') || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Some("Il prefisso è di due cifre fra 20 e 29");
        }
        if !(4..=6).contains(&self.item_digits) {
            return Some("Il codice articolo è di 4, 5 o 6 cifre");
        }
        if self.skip_digits > 1 {
            return Some("Si può saltare al massimo una cifra");
        }
        if self.value_digits() < 4 {
            return Some("Restano meno di 4 cifre per il valore");
        }
        if self.decimals as usize > self.value_digits() {
            return Some("Troppi decimali per le cifre del valore");
        }
        None
    }
}

/// Codice letto e scomposto.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScannedCode {
    /// Codici con cui cercare l'articolo, in ordine di preferenza.
    pub lookup: Vec<String>,
    /// Quantità dall'etichetta (peso in kg o pezzi).
    pub qty: Option<Decimal>,
    /// Importo da pagare dall'etichetta (IVA compresa).
    pub amount: Option<Decimal>,
    pub lot: String,
    pub expiry: Option<NaiveDate>,
    pub serial: String,
    /// Come è stato letto, da mostrare: "etichetta bilancia", "GS1-128".
    pub source: &'static str,
}

const GS: char = '\u{1d}';

/// Nota di prezzo delle righe con il prezzo stampato sull'etichetta: non si ricalcolano con
/// il listino del cliente.
pub const LABEL_PRICE_NOTE: &str = "Prezzo dall'etichetta";

/// Scompone un codice letto. `None` se non è un'etichetta a uso interno configurata né un
/// GS1-128: in quel caso si cerca il codice così com'è.
pub fn parse(raw: &str, rules: &[ScaleRule]) -> Option<ScannedCode> {
    let code = raw.trim_matches(|c: char| c.is_whitespace() && c != GS);
    if let Some(s) = parse_scale(code, rules) {
        return Some(s);
    }
    parse_gs1(code)
}

/// Etichetta EAN-13 della bilancia.
pub fn parse_scale(code: &str, rules: &[ScaleRule]) -> Option<ScannedCode> {
    if code.len() != 13 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // il controllo deve tornare: un codice letto male non diventa un peso sbagliato
    if ean13_check_digit(&code[..12])? != (code.as_bytes()[12] - b'0') as u32 {
        return None;
    }
    let rule = rules.iter().find(|r| r.problem().is_none() && code.starts_with(r.prefix.trim()))?;
    let item_end = 2 + rule.item_digits as usize;
    let value_start = item_end + rule.skip_digits as usize;
    let item = &code[2..item_end];
    let digits = &code[value_start..12];
    let n: i64 = digits.parse().ok()?;
    let value = Decimal::new(n, rule.decimals as u32);
    // codice dell'articolo come lo registrano le bilance: parte variabile a zero e nuovo controllo
    let mut zeroed = code[..value_start].to_string();
    zeroed.push_str(&"0".repeat(12 - value_start));
    let check = ean13_check_digit(&zeroed)?;
    zeroed.push(char::from(b'0' + check as u8));
    let short = item.trim_start_matches('0');
    let mut lookup = vec![zeroed, format!("{}{}", rule.prefix.trim(), item), item.to_string()];
    if !short.is_empty() && short != item {
        lookup.push(short.to_string());
    }
    let mut out = ScannedCode { lookup, source: "etichetta della bilancia", ..Default::default() };
    match rule.value {
        ScaleValue::Weight | ScaleValue::Count => out.qty = Some(value),
        ScaleValue::Price => out.amount = Some(value),
    }
    Some(out)
}

/// Lunghezza fissa dei dati per gli AI che si usano qui (None = variabile, con il massimo).
fn ai_spec(ai: &str) -> Option<(usize, bool)> {
    // (lunghezza, fissa)
    let fixed = |n| Some((n, true));
    let var = |n| Some((n, false));
    match ai {
        "00" => fixed(18),
        "01" | "02" => fixed(14),
        "11" | "12" | "13" | "15" | "16" | "17" => fixed(6),
        "20" => fixed(2),
        "10" | "21" | "22" => var(20),
        "30" | "37" => var(8),
        "240" | "241" | "250" | "251" => var(30),
        "400" | "401" => var(30),
        "410" | "411" | "412" | "413" | "414" | "415" => fixed(13),
        "420" => var(20),
        _ if ai.len() == 4 && (ai.starts_with("31") || ai.starts_with("32") || ai.starts_with("33") || ai.starts_with("34") || ai.starts_with("35") || ai.starts_with("36")) => fixed(6),
        _ if ai.len() == 4 && (ai.starts_with("390") || ai.starts_with("391") || ai.starts_with("392") || ai.starts_with("393")) => var(18),
        _ => None,
    }
}

/// Identificatore di applicazione in testa a `s` (2, 3 o 4 cifre).
fn take_ai(s: &str) -> Option<&str> {
    for n in [2, 3, 4] {
        // i prefissi degli AI non si sovrappongono: "31" e "310" non esistono, "3103" sì
        if s.len() >= n && s.is_char_boundary(n) && s[..n].bytes().all(|b| b.is_ascii_digit()) && ai_spec(&s[..n]).is_some() {
            return Some(&s[..n]);
        }
    }
    None
}

fn gs1_date(s: &str) -> Option<NaiveDate> {
    if s.len() != 6 {
        return None;
    }
    let yy: i32 = s[..2].parse().ok()?;
    let mm: u32 = s[2..4].parse().ok()?;
    let dd: u32 = s[4..6].parse().ok()?;
    // GS1: anni da 51 a 99 nel secolo scorso (regola semplificata, adeguata alle scadenze)
    let year = if yy >= 51 { 1900 + yy } else { 2000 + yy };
    if dd == 0 {
        // giorno 00: ultimo giorno del mese
        let next = if mm == 12 { NaiveDate::from_ymd_opt(year + 1, 1, 1) } else { NaiveDate::from_ymd_opt(year, mm + 1, 1) }?;
        return next.pred_opt();
    }
    NaiveDate::from_ymd_opt(year, mm, dd)
}

/// Caratteri ammessi nei dati degli identificatori GS1 (insieme 82 delle GS1 General
/// Specifications).
pub fn is_cset82(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!\"%&'()*+,-./:;<=>?_".contains(c)
}

/// Cifra di controllo di un codice a barre letto: Some(true/false) per i codici GTIN (EAN-8,
/// UPC-A, EAN-13, GTIN-14: solo cifre, 8, 12, 13 o 14), None per gli altri (codici interni,
/// Code 128 o Code 39 con lettere), che non hanno una cifra di controllo da verificare.
pub fn gtin_check(code: &str) -> Option<bool> {
    let code = code.trim();
    if !matches!(code.len(), 8 | 12 | 13 | 14) || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(gs1_check_ok(code))
}

/// Nome del tipo di codice a barre, per i messaggi.
pub fn gtin_name(code: &str) -> &'static str {
    match code.trim().len() {
        8 => "EAN-8",
        12 => "UPC-A",
        13 => "EAN-13",
        14 => "GTIN-14",
        _ => "codice",
    }
}

/// Codici GS1 generali (GTIN-14, SSCC): cifra di controllo modulo 10.
pub fn gs1_check_ok(digits: &str) -> bool {
    if digits.len() < 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let body = &digits[..digits.len() - 1];
    let sum: u32 = body.bytes().rev().enumerate().map(|(i, b)| (b - b'0') as u32 * if i % 2 == 0 { 3 } else { 1 }).sum();
    (10 - sum % 10) % 10 == (digits.as_bytes()[digits.len() - 1] - b'0') as u32
}

/// Codice GS1-128 (con FNC1/GS, `]C1` in testa o in forma leggibile con le parentesi).
pub fn parse_gs1(raw: &str) -> Option<ScannedCode> {
    let mut s = raw.trim();
    let mut marked = false;
    for p in ["]C1", "]e0", "]d2", "]Q3"] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest;
            marked = true;
        }
    }
    let s = s.trim_start_matches(GS);
    // forma leggibile: (01)...(10)... -> si rimettono i separatori al posto delle parentesi
    let normalized: String;
    let s = if s.starts_with('(') {
        let mut out = String::new();
        let mut rest = s;
        while let Some(r) = rest.strip_prefix('(') {
            let close = r.find(')')?;
            if !out.is_empty() {
                out.push(GS);
            }
            out.push_str(&r[..close]);
            let after = &r[close + 1..];
            let next = after.find('(').unwrap_or(after.len());
            out.push_str(&after[..next]);
            rest = &after[next..];
        }
        if !rest.is_empty() {
            return None;
        }
        marked = true;
        normalized = out;
        normalized.as_str()
    } else {
        s
    };
    // senza marcatore deve esserci almeno un separatore o un GTIN seguito da altri dati,
    // altrimenti un semplice codice numerico verrebbe scambiato per un GS1-128
    if !marked && !s.contains(GS) && !(s.len() > 16 && s.starts_with("01")) {
        return None;
    }
    let mut out = ScannedCode { source: "GS1-128", ..Default::default() };
    let mut rest = s;
    let mut found = false;
    while !rest.is_empty() {
        rest = rest.trim_start_matches(GS);
        if rest.is_empty() {
            break;
        }
        // identificatore che non serve qui (es. 8005, 422): non se ne conosce la lunghezza,
        // quindi ci si ferma tenendo quanto già letto (il GTIN in testa basta a trovare l'articolo)
        // (solo se segue davvero un identificatore numerico: un carattere estraneo, come un
        // separatore sostitutivo non configurato, rende la lettura non valida)
        let Some(ai) = take_ai(rest) else {
            if found && rest.len() >= 4 && rest.as_bytes()[..4].iter().all(u8::is_ascii_digit) {
                break;
            }
            return None;
        };
        let (len, fixed) = ai_spec(ai)?;
        let body = &rest[ai.len()..];
        let data = if fixed {
            if body.len() < len || !body.is_char_boundary(len) {
                return None;
            }
            &body[..len]
        } else {
            let end = body.find(GS).unwrap_or(body.len()).min(len);
            &body[..end]
        };
        // solo i caratteri ammessi nei dati GS1 (insieme 82): un carattere estraneo, come il
        // separatore sostitutivo di un lettore non ancora configurato, rende la lettura non
        // valida invece di finire dentro il lotto e far perdere i dati che seguono
        if data.is_empty() || !data.chars().all(is_cset82) {
            return None;
        }
        rest = &body[data.len()..];
        found = true;
        let n = || -> Option<Decimal> { data.parse::<i64>().ok().map(Decimal::from) };
        match ai {
            "01" | "02" => {
                if !data.bytes().all(|b| b.is_ascii_digit()) || !gs1_check_ok(data) {
                    return None;
                }
                // GTIN-14 -> EAN-13 / EAN-8 come sono registrati negli articoli
                out.lookup.push(data.to_string());
                if let Some(e13) = data.strip_prefix('0') {
                    out.lookup.push(e13.to_string());
                }
                if let Some(e8) = data.strip_prefix("000000") {
                    out.lookup.push(e8.to_string());
                }
            }
            "10" => out.lot = data.to_string(),
            "21" => out.serial = data.to_string(),
            "17" | "15" => {
                // scadenza (17) o da consumarsi preferibilmente entro (15): vale la prima trovata
                if out.expiry.is_none() || ai == "17" {
                    out.expiry = gs1_date(data);
                }
            }
            "30" | "37" => out.qty = n(),
            _ if ai.starts_with("310") => {
                let dec: u32 = ai[3..].parse().ok()?;
                out.qty = data.parse::<i64>().ok().map(|v| Decimal::new(v, dec));
            }
            _ if ai.starts_with("392") => {
                let dec: u32 = ai[3..].parse().ok()?;
                out.amount = data.parse::<i64>().ok().map(|v| Decimal::new(v, dec));
            }
            _ => {}
        }
    }
    if !found || out.lookup.is_empty() {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dec;

    fn ean(first12: &str) -> String {
        format!("{}{}", first12, ean13_check_digit(first12).unwrap())
    }

    #[test]
    fn etichetta_della_bilancia_a_peso_e_a_prezzo() {
        let rules = vec![
            ScaleRule::default(),
            ScaleRule { prefix: "22".into(), value: ScaleValue::Price, decimals: 2, ..Default::default() },
            ScaleRule { prefix: "23".into(), item_digits: 4, skip_digits: 1, value: ScaleValue::Price, decimals: 2 },
        ];
        // 21 + articolo 00123 + 01250 g
        let s = parse(&ean("210012301250"), &rules).unwrap();
        assert_eq!(s.qty, Some(dec!(1.250)));
        assert_eq!(s.amount, None);
        assert_eq!(s.lookup[0], ean("210012300000"));
        assert!(s.lookup.contains(&"00123".to_string()) && s.lookup.contains(&"123".to_string()) && s.lookup.contains(&"2100123".to_string()));
        // 22 + articolo 04567 + € 12,34
        let s = parse(&ean("220456701234"), &rules).unwrap();
        assert_eq!(s.amount, Some(dec!(12.34)));
        assert_eq!(s.qty, None);
        // 23 + articolo 0456 + cifra di controllo del prezzo (saltata) + € 123,45
        let s = parse(&ean("230456912345"), &rules).unwrap();
        assert_eq!(s.amount, Some(dec!(123.45)));
        assert!(s.lookup.contains(&"0456".to_string()));
        // cifra di controllo sbagliata o prefisso non configurato: non si interpreta
        let mut bad = ean("210012301250");
        bad.replace_range(12..13, if bad.ends_with('0') { "1" } else { "0" });
        assert!(parse(&bad, &rules).is_none());
        assert!(parse(&ean("250012301250"), &rules).is_none());
        // un EAN normale resta un EAN normale
        assert!(parse("8001234567897", &rules).is_none());
        assert!(ScaleRule { prefix: "30".into(), ..Default::default() }.problem().is_some());
        assert!(ScaleRule { item_digits: 7, ..Default::default() }.problem().is_some());
    }

    #[test]
    fn gs1_128_con_separatori_e_forma_leggibile() {
        // GTIN 08012345678906? si calcola un GTIN-14 valido
        let gtin13 = ean("801234567890");
        let gtin14 = format!("0{}", gtin13);
        assert!(gs1_check_ok(&gtin14));
        // come lo manda il lettore: ]C1, AI a lunghezza fissa, poi variabili separati da GS
        let raw = format!("]C101{}17271231\u{1d}10LOTTO-7\u{1d}3103001500\u{1d}21SN99", gtin14);
        // nota: 3103 è a lunghezza fissa, il GS dopo è superfluo ma ammesso
        let s = parse(&raw, &[]).unwrap();
        assert_eq!(s.lookup[0], gtin14);
        assert!(s.lookup.contains(&gtin13));
        assert_eq!(s.expiry, NaiveDate::from_ymd_opt(2027, 12, 31));
        assert_eq!(s.lot, "LOTTO-7");
        assert_eq!(s.qty, Some(dec!(1.500)));
        assert_eq!(s.serial, "SN99");
        // forma leggibile con le parentesi, giorno 00 = fine mese, prezzo 3922
        let s = parse(&format!("(01){}(15)260200(10)A1(3922)1999", gtin14), &[]).unwrap();
        assert_eq!(s.expiry, NaiveDate::from_ymd_opt(2026, 2, 28));
        assert_eq!(s.lot, "A1");
        assert_eq!(s.amount, Some(dec!(19.99)));
        // quantità in pezzi (30) senza marcatore ma con GS
        let s = parse(&format!("01{}30\u{1d}10X", gtin14).replace("30\u{1d}", "3012\u{1d}"), &[]).unwrap();
        assert_eq!(s.qty, Some(dec!(12)));
        assert_eq!(s.lot, "X");
        // GTIN con controllo sbagliato, AI sconosciuto, dati troncati: niente
        let mut bad = gtin14.clone();
        bad.replace_range(13..14, if bad.ends_with('0') { "1" } else { "0" });
        assert!(parse(&format!("]C101{}", bad), &[]).is_none());
        assert!(parse("]C19912345", &[]).is_none());
        // AI non gestito dopo il GTIN: si tiene il GTIN e quanto letto prima
        let s = parse(&format!("]C101{}10L5{}8005000120", gtin14, GS), &[]).unwrap();
        assert_eq!((s.lookup[0].as_str(), s.lot.as_str()), (gtin14.as_str(), "L5"));
        assert!(parse("]C10180123", &[]).is_none());
        // un numero qualunque non è un GS1-128
        assert!(parse("0123456789", &[]).is_none());
        // separatore sostitutivo "|" non configurato: lettura rifiutata, non lotto "L1|3922..."
        assert!(parse(&format!("01{}10L1|392200750", gtin14), &[]).is_none());
        assert!(parse(&gtin13, &[]).is_none());
    }

    #[test]
    fn cifra_di_controllo_dei_codici_letti() {
        // EAN-13, EAN-8, UPC-A e GTIN-14 validi
        for ok in ["8001234567897", "96385074", "036000291452", "18001234567894"] {
            assert_eq!(gtin_check(ok), Some(true), "{}", ok);
        }
        // una cifra letta male
        assert_eq!(gtin_check("8001234567896"), Some(false));
        assert_eq!(gtin_name("8001234567897"), "EAN-13");
        // codici interni e Code 128 con lettere: niente da verificare
        assert_eq!(gtin_check("ART00012"), None);
        assert_eq!(gtin_check("12345"), None);
        assert_eq!(gtin_check(" 8001234567897 "), Some(true));
    }
}
