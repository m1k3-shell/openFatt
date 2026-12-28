//! Ricerca scritta a mano, uguale in tutto il programma: conta che ci siano le parole, in
//! qualunque ordine, non come sono scritte. "bianchi mario" trova "Mario Bianchi", "caffe"
//! trova "Caffè", "rossi srl" trova "Rossi S.r.l.", "1084,22" trova "1.084,22".

use rust_decimal::Decimal;

use crate::money::parse_dec;
use crate::translit::near_latin;

/// Testo reso confrontabile: minuscolo, senza accenti, punti e apostrofi.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    fold_into(s, &mut out);
    out
}

/// Come [`fold`], in coda a un testo che c'è già.
pub fn fold_into(s: &str, out: &mut String) {
    for c in s.chars() {
        let plain = match c {
            '.' | '\'' | '`' | '´' | '’' | '‘' => "",
            c if c.is_ascii() => {
                out.push(if c.is_ascii_control() { ' ' } else { c.to_ascii_lowercase() });
                ""
            }
            '\u{A0}' => " ",
            'À'..='Å' | 'à'..='å' => "a",
            'Æ' | 'æ' => "ae",
            'Ç' | 'ç' => "c",
            'È'..='Ë' | 'è'..='ë' => "e",
            'Ì'..='Ï' | 'ì'..='ï' => "i",
            'Ð' | 'ð' => "d",
            'Ñ' | 'ñ' => "n",
            'Ò'..='Ö' | 'Ø' | 'ò'..='ö' | 'ø' => "o",
            'Ù'..='Ü' | 'ù'..='ü' => "u",
            'Ý' | 'ý' | 'ÿ' => "y",
            'ß' => "ss",
            c => {
                match near_latin(c) {
                    Some(t) => fold_into(t, out),
                    None => out.extend(c.to_lowercase()),
                }
                ""
            }
        };
        out.push_str(plain);
    }
}

/// Una parola cercata, con quello che può voler dire oltre al testo.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Word {
    /// Da confrontare con testi passati da [`fold`].
    pub text: String,
    /// Il numero, se sono solo cifre.
    pub number: Option<i64>,
    /// "12/2026", "12/26": il numero 12 di quell'anno.
    pub of_year: Option<(i64, i32)>,
    /// Giorno, mese e, se scritto, anno: "27/12", "27/12/2026".
    pub day: Option<(u32, u32, Option<i32>)>,
    /// Gli importi possibili ("1.500" sono 1500 euro, ma anche uno e mezzo). Vuoto per i
    /// numeri di una o due cifre, che non sono mai importi cercati.
    pub amounts: Vec<Decimal>,
}

impl Word {
    fn new(raw: &str) -> Word {
        let text = known_prefix(fold(raw));
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let parts: Vec<&str> = raw.split(['/', '-', '.']).collect();
        let nums: Vec<i64> = if parts.iter().all(|p| digits(p)) { parts.iter().filter_map(|p| p.parse().ok()).collect() } else { Vec::new() };
        let year = |s: &str, n: i64| match s.len() {
            2 => Some(2000 + n as i32),
            4 if (1900..2200).contains(&n) => Some(n as i32),
            _ => None,
        };
        let valid = |d: i64, m: i64| (1..=31).contains(&d) && (1..=12).contains(&m);
        let day = match (parts.len(), &nums[..]) {
            (3, &[y, m, d]) if parts[0].len() == 4 && valid(d, m) => Some((d as u32, m as u32, Some(y as i32))),
            (3, &[d, m, y]) if valid(d, m) => year(parts[2], y).map(|y| (d as u32, m as u32, Some(y))),
            // "3.12" è un prezzo, "3/12" un giorno
            (2, &[d, m]) if !raw.contains('.') && valid(d, m) => Some((d as u32, m as u32, None)),
            _ => None,
        };
        let of_year = match (&nums[..], raw.contains('/')) {
            (&[n, y], true) => year(parts[1], y).map(|y| (n, y)),
            _ => None,
        };
        let mut amounts = Vec::new();
        if day.is_none_or(|d| d.2.is_none()) && raw.bytes().filter(|b| b.is_ascii_digit()).count() >= 3 {
            amounts.extend(parse_dec(raw).filter(|d| !d.is_zero()));
            // il punto con tre cifre dopo separa le migliaia
            if raw.rsplit_once('.').is_some_and(|(_, t)| t.len() == 3 && digits(t)) {
                amounts.extend(parse_dec(&raw.replace('.', "")).filter(|d| !d.is_zero()));
            }
        }
        Word { number: if digits(&text) { text.parse().ok() } else { None }, of_year, day, amounts, text }
    }

    /// Numero di poche cifre: da solo vuol dire "il numero 12", non un pezzo di partita IVA.
    pub fn is_short_number(&self) -> bool {
        self.number.is_some() && self.text.len() <= 3
    }

    /// La parola è in un testo passato da [`fold`]. I numeri di poche cifre solo con `loose`, e
    /// per intero: "12" sta in "via Roma 12", non in una partita IVA.
    pub fn is_in(&self, loose: bool, folded: &str) -> bool {
        if self.is_short_number() {
            return loose && self.is_number_in(folded);
        }
        folded.contains(self.text.as_str())
    }

    /// Il testo contiene questo numero per intero: "0012" e "12/A" contengono 12, "2012" no.
    pub fn is_number_in(&self, text: &str) -> bool {
        let Some(n) = self.number else { return false };
        text.split(|c: char| !c.is_ascii_digit()).any(|run| !run.is_empty() && run.parse() == Ok(n))
    }
}

/// Toglie i prefissi che di solito non sono scritti nell'archivio: "+39" davanti ai numeri di
/// telefono, "IT" davanti alle partite IVA.
fn known_prefix(w: String) -> String {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let phone = w.strip_prefix("+39").or_else(|| w.strip_prefix("0039")).filter(|r| r.len() >= 5 && digits(r));
    let vat = w.strip_prefix("it").filter(|r| r.len() == 11 && digits(r));
    match phone.or(vat) {
        Some(r) => r.to_string(),
        None => w,
    }
}

/// Quello che si è scritto nella casella di ricerca.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Query {
    pub words: Vec<Word>,
}

impl Query {
    pub fn new(text: &str) -> Query {
        let mut words: Vec<Word> = Vec::new();
        for raw in text.split_whitespace() {
            let w = Word::new(raw.trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '"' | '“' | '”' | '(' | ')' | '€')));
            if !w.text.is_empty() && !words.contains(&w) {
                words.push(w);
            }
        }
        // "Rossi & Figli", "SED01 - Sedia": i segni da soli non sono parole, a meno che non ci
        // sia altro; lo stesso per il prefisso internazionale staccato dal numero
        let matters = |w: &Word| w.text.chars().any(char::is_alphanumeric) && !matches!(w.text.as_str(), "+39" | "0039");
        if words.iter().any(matters) {
            words.retain(matters);
        }
        Query { words }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Ci sono numeri di poche cifre: se come numeri di documento non danno risultati, conviene
    /// cercarli anche negli altri testi ("scrivania 160").
    pub fn has_short_numbers(&self) -> bool {
        self.words.iter().any(Word::is_short_number)
    }

    /// Ogni parola è in almeno uno dei testi. Una ricerca vuota trova tutto.
    pub fn matches(&self, fields: &[&str]) -> bool {
        if self.words.is_empty() {
            return true;
        }
        let mut all = String::with_capacity(fields.iter().map(|f| f.len() + 1).sum());
        for f in fields {
            fold_into(f, &mut all);
            all.push('\n');
        }
        self.words.iter().all(|w| all.contains(w.text.as_str()))
    }

    /// Come [`Query::matches`] per gli elenchi in cui le righe hanno un numero (fatture,
    /// scadenze): un numero di poche cifre è cercato lì, per intero. Con `loose` va bene
    /// anche negli altri testi. `amounts`: gli importi della riga.
    pub fn matches_numbered(&self, loose: bool, number: &str, fields: &[&str], amounts: &[Decimal]) -> bool {
        if self.words.is_empty() {
            return true;
        }
        let mut all = fold(number);
        for f in fields {
            all.push('\n');
            fold_into(f, &mut all);
        }
        self.words.iter().all(|w| w.amounts.iter().any(|a| amounts.contains(a)) || w.is_number_in(number) || w.is_in(loose, &all))
    }
}

/// Righe che corrispondono alla ricerca: prima con i numeri presi per intero e, se così non se
/// ne trova nessuna, anche negli altri testi. `test(riga, largo)`.
pub fn strict_then_loose<'a, T>(q: &Query, rows: impl Iterator<Item = &'a T> + Clone, test: impl Fn(&T, bool) -> bool) -> Vec<&'a T> {
    let found: Vec<&T> = rows.clone().filter(|r| test(r, false)).collect();
    if found.is_empty() && q.has_short_numbers() {
        return rows.filter(|r| test(r, true)).collect();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn parole_in_qualunque_ordine() {
        let m = |q: &str, t: &[&str]| Query::new(q).matches(t);
        assert!(m("bianchi mario", &["Mario Bianchi"]));
        assert!(m("ROSSI SRL", &["Rossi S.r.l."]) && m("rossi s.r.l.", &["ROSSI SRL"]));
        assert!(m("caffe perche", &["Caffè Centrale", "perché no"]));
        assert!(m("dangelo", &["D'Angelo"]) && m("d'angelo", &["D’Angelo"]) && m("dell acqua", &["Dell'Acqua"]));
        assert!(m("wisniewski lukasz", &["Łukasz Wiśniewski"]));
        assert!(m("müller", &["Muller"]) && m("muller", &["MÜLLER"]));
        // parole in campi diversi, segni che non contano
        assert!(m("rossi roma", &["Rossi Arredamenti", "Roma"]));
        assert!(m("rossi & figli", &["Rossi e Figli"]) && m("SED01 - Sedia", &["SED01", "Sedia ergonomica"]));
        assert!(!m("rossi milano", &["Rossi Arredamenti", "Roma"]));
        assert!(m("", &["qualunque"]) && m("  ", &[]));
        // un segno cercato da solo invece conta
        assert!(m("&", &["Rossi & Figli"]) && !m("&", &["Rossi e Figli"]));
        // prefissi di telefoni e partite IVA
        assert!(m("+390461123456", &["0461123456"]) && m("+39 0461 123456", &["0461 123456"]));
        assert!(m("IT01234567897", &["01234567897"]));
        assert!(m("1.084,22", &["1084,22"]) && m("1084,22", &["1.084,22"]));
    }

    #[test]
    fn cosa_puo_voler_dire_una_parola() {
        let w = |s: &str| Query::new(s).words.remove(0);
        assert_eq!(w("12").number, Some(12));
        assert!(w("12").is_short_number() && w("12").amounts.is_empty());
        assert!(!w("1234").is_short_number());
        assert_eq!(w("278,16").amounts, [dec!(278.16)]);
        assert_eq!(w("€278.16").amounts, [dec!(278.16)]);
        assert_eq!(w("1.084,22").amounts, [dec!(1084.22)]);
        assert!(w("1.500").amounts.contains(&dec!(1500)));
        assert_eq!(w("1.234.567").amounts[0], dec!(1234567));
        assert_eq!(w("27/12/2026").day, Some((27, 12, Some(2026))));
        assert_eq!(w("27-12-26").day, Some((27, 12, Some(2026))));
        assert_eq!(w("2026-12-27").day, Some((27, 12, Some(2026))));
        assert_eq!(w("27/12").day, Some((27, 12, None)));
        assert_eq!(w("12/2026").of_year, Some((12, 2026)));
        assert_eq!((w("3.12").day, w("12/45").day, w("40/12").day), (None, None, None));
        assert_eq!(w("sed01").number, None);
        // numero preso per intero
        let n = w("12");
        assert!(n.is_number_in("Fattura 12") && n.is_number_in("2026/0012") && n.is_number_in("12/A"));
        assert!(!n.is_number_in("Fattura 120") && !n.is_number_in("2012") && !n.is_number_in(""));
    }

    #[test]
    fn numeri_e_importi_negli_elenchi() {
        let rows = [("Fattura 3", "Rossi Arredamenti, via Garibaldi 12", dec!(139.08)), ("Fattura 12", "Mario Bianchi", dec!(50)), ("Fattura 120", "Rossi Arredamenti", dec!(7.5))];
        let find = |t: &str| {
            let q = Query::new(t);
            strict_then_loose(&q, rows.iter(), |r, loose| q.matches_numbered(loose, r.0, &[r.1], &[r.2])).iter().map(|r| r.0).collect::<Vec<_>>()
        };
        assert_eq!(find("12"), ["Fattura 12"]);
        assert_eq!(find("fattura 3"), ["Fattura 3"]);
        assert_eq!(find("139,08"), ["Fattura 3"]);
        assert_eq!(find("arredamenti rossi"), ["Fattura 3", "Fattura 120"]);
        // nessun Rossi con il numero 12: allora vale anche il numero civico
        assert_eq!(find("rossi 12"), ["Fattura 3"]);
        assert!(find("rossi 20").is_empty());
        assert!(find("verdi").is_empty());
    }
}
