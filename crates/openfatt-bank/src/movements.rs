//! Lista movimenti scaricata dall'home banking: CSV, Excel (.xlsx, .xls, .ods) o una pagina con
//! una tabella salvata come .xls. Ogni banca ha le sue colonne: si riconoscono dai titoli, anche
//! se prima della tabella ci sono l'intestazione del conto e i saldi.

use std::path::Path;
use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::camt::{parse_camt, Statement, StatementLine};

/// Righe in cui si cercano i titoli delle colonne.
const HEAD_ROWS: usize = 60;

/// Legge un estratto conto camt (XML), un CSV o un foglio di calcolo, qualunque sia l'estensione:
/// si guarda il contenuto (diverse banche chiamano .xls una pagina web o un testo).
pub fn read_file(path: &Path) -> Result<Statement, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let workbook = bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]);
    if workbook {
        return from_rows(&openfatt_interop::table::read_sheet(&bytes, "")?);
    }
    parse_statement(&openfatt_interop::csv::decode(&bytes))
}

/// Estratto conto già letto come testo.
pub fn parse_statement(content: &str) -> Result<Statement, String> {
    let t = content.trim_start_matches('\u{feff}').trim_start();
    if !t.starts_with('<') {
        return from_rows(&openfatt_interop::csv::parse_csv_with(content, separator(content)));
    }
    let rows = html_rows(t);
    if rows.is_empty() {
        parse_camt(t)
    } else {
        from_rows(&rows)
    }
}

/// Il separatore è quello che ricorre di più nelle prime righe: la prima può essere un titolo.
fn separator(text: &str) -> char {
    let head: Vec<&str> = text.lines().take(HEAD_ROWS).collect();
    let n = |c: char| head.iter().map(|l| l.matches(c).count()).sum::<usize>();
    [',', '|', '\t', ';'].into_iter().max_by_key(|c| n(*c)).unwrap_or(';')
}

/// Righe delle tabelle di una pagina HTML (vuoto se non è una pagina).
fn html_rows(t: &str) -> Vec<Vec<String>> {
    // i nomi dei tag sono ASCII: in minuscolo le posizioni non cambiano
    let low = t.to_ascii_lowercase();
    let mut rows: Vec<Vec<String>> = Vec::new();
    if !low.contains("<table") {
        return rows;
    }
    let mut cell: Option<String> = None;
    let mut i = 0;
    while i < t.len() {
        let next = low[i..].find('<').map(|p| i + p).unwrap_or(t.len());
        if let Some(c) = &mut cell {
            c.push_str(&t[i..next]);
        }
        if next >= t.len() {
            break;
        }
        let end = low[next..].find('>').map(|p| next + p + 1).unwrap_or(t.len());
        let tag: String = low[next + 1..end].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '/').collect();
        let mut close = |cell: &mut Option<String>| {
            if let (Some(c), Some(r)) = (cell.take(), rows.last_mut()) {
                r.push(entities(&c).split_whitespace().collect::<Vec<_>>().join(" "));
            }
        };
        match tag.as_str() {
            "tr" => {
                close(&mut cell);
                rows.push(Vec::new());
            }
            "td" | "th" => {
                close(&mut cell);
                cell = Some(String::new());
            }
            "/td" | "/th" | "/tr" | "/table" => close(&mut cell),
            "br" | "br/" => {
                if let Some(c) = &mut cell {
                    c.push(' ');
                }
            }
            _ => {}
        }
        i = end;
    }
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    rows
}

fn entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let Some(e) = rest.find(';').filter(|e| *e <= 8) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..e];
        let c = match name {
            "nbsp" => Some(' '),
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "euro" => Some('€'),
            "agrave" => Some('à'),
            "egrave" => Some('è'),
            "eacute" => Some('é'),
            "igrave" => Some('ì'),
            "ograve" => Some('ò'),
            "ugrave" => Some('ù'),
            n => n.strip_prefix("#x").map(|h| u32::from_str_radix(h, 16)).or_else(|| n.strip_prefix('#').map(|d| d.parse::<u32>())).and_then(|r| r.ok()).and_then(char::from_u32),
        };
        match c {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=e]),
        }
        rest = &rest[e + 1..];
    }
    out.push_str(rest);
    out
}

/// Colonne riconosciute.
struct Columns {
    date: usize,
    value: Option<usize>,
    /// La prima è la causale; le altre aiutano a riconoscere cliente e documento.
    texts: Vec<usize>,
    amount: Option<usize>,
    inn: Option<usize>,
    out: Option<usize>,
    /// Colonna con D/A, +/-, "Dare"/"Avere", "Entrata"/"Uscita".
    sign: Option<usize>,
    currency: Option<usize>,
    status: Option<usize>,
}

fn columns(titles: &[String]) -> Option<Columns> {
    let h: Vec<String> = titles.iter().map(|t| t.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    // in ordine di preferenza delle parole, non delle colonne ("Data valuta" prima di "Data contabile")
    let find = |keys: &[&str], not: &[&str]| keys.iter().find_map(|k| h.iter().position(|c| c.contains(k) && !not.iter().any(|n| c.contains(n))));
    let date = find(&["data contab", "data oper", "data reg", "data mov", "contabile", "data"], &["valuta", "saldo"]).or_else(|| find(&["data"], &[]))?;
    let has = |c: &str, keys: &[&str]| keys.iter().any(|k| c.contains(k));
    let (income, expense) = (["avere", "entrat", "accredit"], ["dare", "uscit", "addebit"]);
    // "Dare/Avere": non un importo, ma il segno
    let sign = h.iter().position(|c| *c == "segno" || *c == "d/a" || *c == "+/-" || *c == "c/d" || *c == "d/c" || (has(c, &income) && has(c, &expense)));
    let side = |keys: &[&str]| h.iter().position(|c| has(c, keys)).filter(|i| Some(*i) != sign);
    let (inn, out) = (side(&income), side(&expense));
    let mut amount = find(&["importo", "amount", "ammontare"], &["saldo"]).filter(|i| Some(*i) != sign && Some(*i) != inn && Some(*i) != out);
    let mut sign = sign;
    if amount.is_none() && inn.is_none() && out.is_none() {
        // una sola colonna "Accrediti/Addebiti" con gli importi già con il segno
        amount = sign.take();
    }
    if amount.is_none() && inn.is_none() && out.is_none() {
        return None;
    }
    let used = |i: usize| i == date || Some(i) == amount || Some(i) == inn || Some(i) == out || Some(i) == sign;
    let texts: Vec<usize> = ["descriz", "causale", "dettagli", "operazione", "motivo", "beneficiario", "ordinante", "controparte", "note"]
        .iter()
        .flat_map(|k| h.iter().enumerate().filter(move |(_, c)| c.contains(k) && !c.starts_with("data")).map(|(i, _)| i))
        .filter(|i| !used(*i))
        .fold(Vec::new(), |mut v, i| {
            if !v.contains(&i) {
                v.push(i);
            }
            v
        });
    Some(Columns { date, value: find(&["valuta"], &[]).filter(|c| !used(*c)), texts, amount, inn, out, sign, currency: find(&["divisa", "valuta"], &["data"]), status: h.iter().position(|c| c == "stato") })
}

/// Verso di un movimento scritto a parole o con una sigla: `true` se è un'entrata.
fn incoming(s: &str) -> Option<bool> {
    let t = s.trim().to_lowercase();
    let is = |inside: &[&str], first: &[&str]| inside.iter().any(|k| t.contains(k)) || first.iter().any(|k| t.starts_with(k));
    // prima le uscite: "addebito" comincia come "avere"
    if is(&["uscit", "addebit", "debit"], &["d", "u", "add", "out", "-", "\u{2212}"]) {
        Some(false)
    } else if is(&["entrat", "accredit", "credit"], &["a", "c", "e", "in", "+"]) {
        Some(true)
    } else {
        None
    }
}

/// Una colonna senza un titolo riconosciuto ("Tipo", "Movimento") che per ogni riga dice solo se
/// il denaro entra o esce.
fn side_column(rows: &[Vec<String>], c: &Columns) -> Option<usize> {
    const WORDS: [&str; 14] = ["entrata", "entrate", "in entrata", "avere", "accredito", "accrediti", "credito", "uscita", "uscite", "in uscita", "dare", "addebito", "addebiti", "debito"];
    let used = [Some(c.date), c.value, c.amount, c.currency, c.status];
    let width = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    (0..width).filter(|i| !used.contains(&Some(*i))).find(|i| {
        let mut values = rows.iter().filter_map(|r| r.get(*i)).map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty()).peekable();
        values.peek().is_some() && values.all(|v| WORDS.contains(&v.as_str()))
    })
}

/// Righe che riportano un saldo e non un movimento.
fn balance_row(text: &str) -> bool {
    let t = text.to_lowercase();
    ["saldo iniziale", "saldo finale", "saldo contabile", "saldo liquido", "saldo disponibile", "saldo precedente", "saldo attuale", "saldo al ", "saldo al:", "totale "].iter().any(|k| t.trim_start().starts_with(k)) || matches!(t.trim(), "saldo" | "totale" | "totali")
}

/// Movimenti da una tabella già divisa in righe e celle.
pub fn from_rows(rows: &[Vec<String>]) -> Result<Statement, String> {
    let titled = |r: &Vec<String>| r.iter().filter(|c| !c.trim().is_empty()).count() >= 2;
    let (head, c) = rows
        .iter()
        .take(HEAD_ROWS)
        .enumerate()
        .filter(|(_, r)| titled(r))
        .find_map(|(i, r)| columns(r).map(|c| (i, c)))
        .ok_or("Non si riconoscono le colonne: servono la data e l'importo (oppure dare e avere, entrate e uscite)")?;
    let mut c = c;
    let signed = |i: usize| rows[head + 1..].iter().filter_map(|r| r.get(i)).filter_map(|v| parse_amount(v)).any(|a| a < Decimal::ZERO);
    if c.sign.is_none() && c.amount.is_some_and(|i| !signed(i)) {
        c.sign = side_column(&rows[head + 1..], &c);
    }
    let mut st = Statement { iban: rows[..head].iter().flatten().find_map(|t| iban_in(t)).unwrap_or_default(), ..Default::default() };
    for r in &rows[head + 1..] {
        let get = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
        let opt = |i: Option<usize>| i.map(get).unwrap_or("");
        let Some(date) = parse_date(get(c.date)) else { continue };
        let status = opt(c.status).to_lowercase();
        if status.contains("autorizz") || status.contains("non contab") || status.contains("in attesa") {
            continue;
        }
        let amount = match c.amount.and_then(|i| parse_amount(get(i))) {
            Some(a) => match incoming(opt(c.sign)) {
                Some(true) => a.abs(),
                Some(false) => -a.abs(),
                None => a,
            },
            None => parse_amount(opt(c.inn)).unwrap_or_default().abs() - parse_amount(opt(c.out)).unwrap_or_default().abs(),
        };
        let mut texts: Vec<&str> = c.texts.iter().map(|i| get(*i)).filter(|t| !t.is_empty()).collect();
        texts.dedup();
        let remittance = texts.first().copied().unwrap_or("").to_string();
        if amount.is_zero() || balance_row(&remittance) {
            continue;
        }
        let currency = opt(c.currency);
        st.lines.push(StatementLine {
            date,
            value_date: parse_date(opt(c.value)),
            amount,
            currency: if currency.len() == 3 && currency.chars().all(|x| x.is_ascii_alphabetic()) { currency.to_uppercase() } else { "EUR".into() },
            remittance,
            details: texts.iter().skip(1).copied().collect::<Vec<_>>().join(" "),
            ..Default::default()
        });
    }
    if st.lines.is_empty() {
        return Err("Nessun movimento riconosciuto nel file".into());
    }
    Ok(st)
}

/// IBAN scritto in una cella, anche con spazi e altro testo intorno.
fn iban_in(cell: &str) -> Option<String> {
    let t: String = cell.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    t.match_indices("IT").filter_map(|(i, _)| t.get(i..i + 27)).find(|s| crate::it_bank_codes(s).is_some()).map(|s| s.to_string())
}

/// 1.234,56 · 1234.56 · 1,234.56 · 1.234 · -12,50 · 12,50- · (12,50) · € 12,50
fn parse_amount(s: &str) -> Option<Decimal> {
    let negative = s.contains('-') || s.contains('\u{2212}') || (s.contains('(') && s.contains(')'));
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || *c == ',' || *c == '.').collect();
    // altre lettere vogliono dire che non è un importo (una data, un codice)
    if t.is_empty() || !t.contains(|c: char| c.is_ascii_digit()) || s.chars().any(|c| c.is_alphabetic() && !"EURO€euro".contains(c)) || s.contains('/') {
        return None;
    }
    let decimal = match (t.rfind(','), t.rfind('.')) {
        (Some(c), Some(d)) => Some(if c > d { ',' } else { '.' }),
        (Some(_), None) => (t.matches(',').count() == 1).then_some(','),
        // un punto seguito da tre cifre separa le migliaia: gli importi hanno due decimali
        (None, Some(d)) => (t.matches('.').count() == 1 && t.len() - d - 1 != 3).then_some('.'),
        _ => None,
    };
    let plain: String = t.chars().filter_map(|c| if c.is_ascii_digit() { Some(c) } else if Some(c) == decimal { Some('.') } else { None }).collect();
    let v = Decimal::from_str(&plain).ok()?;
    Some(if negative { -v } else { v })
}

/// 31/12/2026 · 31-12-26 · 31.12.2026 · 2026-12-31, anche seguite dall'ora.
fn parse_date(s: &str) -> Option<NaiveDate> {
    let day = s.trim().split([' ', 'T']).next().unwrap_or("");
    let n: Vec<&str> = day.split(['/', '-', '.']).collect();
    let [a, b, c] = n[..] else { return None };
    let v = |x: &str| x.parse::<u32>().ok().filter(|_| !x.is_empty() && x.len() <= 4);
    let (a_n, b_n, c_n) = (v(a)?, v(b)?, v(c)?);
    let (y, m, d) = if a.len() == 4 { (a_n, b_n, c_n) } else { (if c.len() <= 2 { 2000 + c_n } else { c_n }, b_n, a_n) };
    NaiveDate::from_ymd_opt(y as i32, m, d).filter(|d| (1990..2100).contains(&chrono::Datelike::year(d)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn d(y: i32, m: u32, g: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, g).unwrap()
    }

    #[test]
    fn csv_con_dare_avere_o_importo() {
        let a = "Data contabile;Data valuta;Descrizione;Dare;Avere\n10/11/2026;10/11/2026;\"Bonifico da Rossi; fattura 42\";;610,00\n30/11/2026;30/11/2026;Commissioni;2,50;\n";
        let s = parse_statement(a).unwrap();
        assert_eq!(s.lines.len(), 2);
        assert_eq!(s.lines[0].amount, dec!(610.00));
        assert_eq!(s.lines[0].remittance, "Bonifico da Rossi; fattura 42");
        assert_eq!(s.lines[1].amount, dec!(-2.50));
        let b = "data,descrizione,importo\n2026-11-10,Incasso,\"1.234,56\"\n";
        assert_eq!(parse_statement(b).unwrap().lines[0].amount, dec!(1234.56));
        let c = "Data;Operazione;Importo\n10/11/2026;Incasso POS;-1.234,56\n";
        let s = parse_statement(c).unwrap();
        assert_eq!((s.lines[0].amount, s.lines[0].remittance.as_str()), (dec!(-1234.56), "Incasso POS"));
        assert!(parse_statement("nulla").is_err());
        assert!(parse_statement("<x/>").is_err());
    }

    /// I titoli delle colonne cambiano da banca a banca, e spesso prima ci sono i dati del conto.
    #[test]
    fn colonne_di_banche_diverse() {
        // la data valuta viene prima; la descrizione non è la "data operazione"
        let s = parse_statement("Data valuta;Data operazione;Entrate;Uscite;Descrizione\n12/11/26;10/11/26;1.000,00;;Incasso fattura 12\n").unwrap();
        assert_eq!((s.lines[0].date, s.lines[0].value_date), (d(2026, 11, 10), Some(d(2026, 11, 12))));
        assert_eq!(s.lines[0].remittance, "Incasso fattura 12");
        // intestazione del conto, saldi, causale più descrizione
        let t = "Lista movimenti\nConto corrente;IT60 X054 2811 1010 0000 0123 456\nIntestatario;Ditta Prova\n\nDATA CONTABILE;DATA VALUTA;USCITE;ENTRATE;CAUSALE;DESCRIZIONE OPERAZIONE\n30/11/2026;30/11/2026;;5.000,00;;Saldo iniziale\n01/12/2026;01/12/2026;;610,00;Bonifico in entrata;ROSSI ARREDAMENTI SRL saldo ft. 42\n02/12/2026;02/12/2026;12,50;;Commissioni;\n31/12/2026;31/12/2026;;5.597,50;;Saldo finale\n";
        let s = parse_statement(t).unwrap();
        assert_eq!(s.iban, "IT60X0542811101000000123456");
        assert_eq!(s.lines.iter().map(|l| l.amount).collect::<Vec<_>>(), [dec!(610), dec!(-12.50)]);
        assert_eq!(s.lines[0].remittance, "ROSSI ARREDAMENTI SRL saldo ft. 42");
        assert_eq!(s.lines[0].details, "Bonifico in entrata");
        assert_eq!(s.lines[1].remittance, "Commissioni");
        // "Saldo fattura" è un pagamento, non un saldo
        assert_eq!(parse_statement("Data;Causale;Importo\n10/11/2026;Saldo fattura 42;50\n").unwrap().lines[0].amount, dec!(50));
        // segno in una colonna a parte, o importi con il segno in una colonna sola
        let s = parse_statement("Data;Importo;Dare/Avere;Divisa;Descrizione\n10/11/2026;50,00;D;EUR;Canone\n11/11/2026;70,00;A;USD;Incasso\n").unwrap();
        assert_eq!((s.lines[0].amount, s.lines[1].amount, s.lines[1].currency.as_str()), (dec!(-50), dec!(70), "USD"));
        let s = parse_statement("Data\tAccrediti/Addebiti\tDescrizione\n10/11/2026\t-50,00\tCanone\n").unwrap();
        assert_eq!(s.lines[0].amount, dec!(-50));
        // il segno a parole: "Addebito" comincia come "Avere", "Uscita" non è una sigla
        for (word, sign) in [("Uscita", dec!(-1)), ("Addebito", dec!(-1)), ("ADDEBITO DIRETTO", dec!(-1)), ("Debit", dec!(-1)), ("In uscita", dec!(-1)), ("Entrata", dec!(1)), ("Accredito", dec!(1)), ("In entrata", dec!(1)), ("Credit", dec!(1)), ("U", dec!(-1)), ("E", dec!(1))] {
            let s = parse_statement(&format!("Data;Importo;Segno;Descrizione\n10/11/2026;50,00;{};Canone\n", word)).unwrap();
            assert_eq!(s.lines[0].amount, dec!(50) * sign, "{}", word);
        }
        // una colonna qualsiasi che dice solo se il denaro entra o esce
        let s = parse_statement("Data;Tipo;Importo;Descrizione\n10/11/2026;Uscita;50,00;Canone\n11/11/2026;Entrata;70,00;Incasso\n").unwrap();
        assert_eq!(s.lines.iter().map(|l| l.amount).collect::<Vec<_>>(), [dec!(-50), dec!(70)]);
        // con gli importi già con il segno, o con altre parole, non si tocca niente
        let s = parse_statement("Data;Tipo;Importo;Descrizione\n10/11/2026;Bonifico;50,00;Rossi\n11/11/2026;Entrata;-70,00;Storno\n").unwrap();
        assert_eq!(s.lines.iter().map(|l| l.amount).collect::<Vec<_>>(), [dec!(50), dec!(-70)]);
        // movimenti non ancora contabilizzati
        let s = parse_statement("Data;Entrate;Uscite;Descrizione;Stato\n10/11/2026;;20,00;Carta;In autorizzazione\n10/11/2026;;30,00;Carta;Contabilizzato\n").unwrap();
        assert_eq!(s.lines.len(), 1);
    }

    #[test]
    fn importi_e_date() {
        for (t, v) in [("1.234,56", dec!(1234.56)), ("1234.56", dec!(1234.56)), ("1,234.56", dec!(1234.56)), ("1.234", dec!(1234)), ("1.234.567", dec!(1234567)), ("€ -12,50", dec!(-12.50)), ("12,50-", dec!(-12.50)), ("(12,50)", dec!(-12.50)), ("+7", dec!(7)), ("\u{2212}3,1 EUR", dec!(-3.1)), ("1234.5", dec!(1234.5))] {
            assert_eq!(parse_amount(t), Some(v), "{}", t);
        }
        for t in ["", "-", "Rossi 12", "10/11/2026", "€"] {
            assert_eq!(parse_amount(t), None, "{}", t);
        }
        for t in ["10/11/2026", "10-11-26", "10.11.2026", "2026-11-10", "2026-11-10T08:30:00", "10/11/2026 00:00"] {
            assert_eq!(parse_date(t), Some(d(2026, 11, 10)), "{}", t);
        }
        for t in ["", "31/02/2026", "12345", "a/b/c", "10/11/0026", "10/11"] {
            assert_eq!(parse_date(t), None, "{}", t);
        }
    }

    /// File veri come li scarica il cliente: Excel, pagina web chiamata .xls, testo di Windows.
    #[test]
    fn file_di_ogni_tipo() {
        use openfatt_interop::table::{export_table, XColumn, XValue};
        let dir = std::env::temp_dir().join(format!("openfatt-movimenti-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let col = |t: &str| XColumn { title: t.into(), width: 12.0, total: false };
        let x = dir.join("movimenti.xlsx");
        export_table(&x, "Lista", "Conto IT60X0542811101000000123456", &[col("Data contabile"), col("Descrizione"), col("Importo (EUR)")], &[vec![XValue::Date(d(2026, 11, 10)), XValue::Text("Società Rossi".into()), XValue::Money(-1234.5)]]).unwrap();
        let s = read_file(&x).unwrap();
        assert_eq!((s.iban.as_str(), s.lines[0].date, s.lines[0].amount), ("IT60X0542811101000000123456", d(2026, 11, 10), dec!(-1234.5)));
        let h = dir.join("movimenti.xls");
        std::fs::write(&h, "<html><body><TABLE><tr><th>Data<th>Descrizione</th><th>Avere</th></tr>\n<tr class=a><td>10/11/2026</td><td><b>Societ&agrave;</b><br>Rossi &amp; C.</td><td align=right>&nbsp;1.000,00&nbsp;&euro;</td></tr></table></body></html>").unwrap();
        let s = read_file(&h).unwrap();
        assert_eq!((s.lines[0].remittance.as_str(), s.lines[0].amount), ("Società Rossi & C.", dec!(1000)));
        let w = dir.join("movimenti.csv");
        std::fs::write(&w, b"Data;Descrizione;Importo\r\n10/11/2026;Societ\xe0 Rossi;-5,00\r\n").unwrap();
        assert_eq!(read_file(&w).unwrap().lines[0].remittance, "Società Rossi");
        std::fs::write(&w, "appunti senza tabella").unwrap();
        assert!(read_file(&w).unwrap_err().contains("colonne"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
