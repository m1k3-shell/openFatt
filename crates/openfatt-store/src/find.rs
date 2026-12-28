//! Ricerche dentro l'archivio, con le regole di [`openfatt_core::find`]. Sono funzioni SQL:
//! - `trova(testo, campo, ...)`: ogni parola è in almeno uno dei campi;
//! - `trova_dati(testo, cosa, dati, campo, ...)`: anche nei dati senza una colonna propria
//!   (telefoni, referenti, codici dei fornitori);
//! - `trova_num(testo, largo, numero, campo, ...)`: righe che hanno un numero di documento;
//! - `trova_doc(testo, largo, ...)`: documenti, per tipo, numero, data, importo e contenuto.
//!
//! I documenti sono salvati come testo JSON: confrontarlo tutto com'è, come si faceva prima,
//! trovava anche i nomi dei campi ("ross" era dentro "gross_weight", cioè in ogni documento).

use std::borrow::Cow;
use std::sync::Arc;

use openfatt_core::find::{fold, fold_into, Query, Word};
use openfatt_core::model::DocKind;
use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::Connection;
use rust_decimal::Decimal;

pub(crate) fn register(c: &Connection) -> rusqlite::Result<()> {
    // solo nelle interrogazioni del programma, non da viste e trigger di un archivio altrui
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_DIRECTONLY;
    c.create_scalar_function("trova", -1, flags, |x| {
        let q = query(x)?;
        Ok(q.is_empty() || q.matches(&fields(x, 1)))
    })?;
    c.create_scalar_function("trova_dati", -1, flags, |x| {
        let q = query(x)?;
        Ok(q.is_empty() || in_data(&q, text(x, 1), text(x, 2), &fields(x, 3)))
    })?;
    c.create_scalar_function("trova_num", -1, flags, |x| {
        let q = query(x)?;
        Ok(q.is_empty() || q.matches_numbered(x.get(1)?, text(x, 2), &fields(x, 3), &[]))
    })?;
    c.create_scalar_function("trova_doc", 11, flags, |x| {
        let q = query(x)?;
        if q.is_empty() {
            return Ok(true);
        }
        let d = Doc {
            data: text(x, 2),
            kind: DocKind::from_code(text(x, 3)),
            number: x.get(4)?,
            series: text(x, 5),
            external: text(x, 6),
            date: text(x, 7),
            total: text(x, 8).parse().ok(),
            net: text(x, 9).parse().ok(),
            party: text(x, 10),
        };
        Ok(d.matches(&q, x.get(1)?))
    })
}

/// La ricerca si prepara una volta sola, non per ogni riga.
fn query(x: &Context) -> rusqlite::Result<Arc<Query>> {
    x.get_or_create_aux(0, |v| v.as_str().map(Query::new))
}

/// Testo di un argomento; vuoto se manca.
fn text<'a>(x: &'a Context, n: usize) -> &'a str {
    x.get_raw(n).as_str().unwrap_or("")
}

fn fields<'a>(x: &'a Context, from: usize) -> Vec<&'a str> {
    (from..x.len()).map(|n| text(x, n)).collect()
}

/// Percorre i testi di un oggetto JSON: nome dell'oggetto che lo contiene (vuoto per quello
/// principale, per gli elenchi il nome dell'elenco), nome del campo e testo com'è scritto.
fn texts<'a>(json: &'a str, mut each: impl FnMut(&'a str, &'a str, &'a str)) {
    let b = json.as_bytes();
    let mut outer: Vec<(&str, &str)> = Vec::with_capacity(8);
    let (mut parent, mut key) = ("", "");
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                let start = i + 1;
                let mut end = start;
                while end < b.len() && b[end] != b'"' {
                    end += if b[end] == b'\\' { 2 } else { 1 };
                }
                let Some(s) = json.get(start..end) else { return };
                i = end + 1;
                let mut next = i;
                while next < b.len() && b[next].is_ascii_whitespace() {
                    next += 1;
                }
                if b.get(next) == Some(&b':') {
                    key = s;
                    i = next + 1;
                } else if !s.is_empty() {
                    each(parent, key, s);
                }
                continue;
            }
            b'{' => {
                outer.push((parent, key));
                parent = key;
                key = "";
            }
            b'}' => (parent, key) = outer.pop().unwrap_or_default(),
            _ => {}
        }
        i += 1;
    }
}

/// Testo di un campo JSON senza le sequenze di escape.
fn plain(s: &str) -> Cow<'_, str> {
    if !s.contains('\\') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some(c @ ('"' | '\\' | '/')) => out.push(c),
            Some('u') => {
                let code = it.by_ref().take(4).fold(0, |n, c| n * 16 + c.to_digit(16).unwrap_or(0));
                out.push(char::from_u32(code).filter(|c| !c.is_control()).unwrap_or(' '));
            }
            _ => out.push(' '),
        }
    }
    Cow::Owned(out)
}

/// Campi in cui cercare, per clienti e fornitori ('C'), articoli ('A') e carte ('K').
fn wanted(what: &str, parent: &str, key: &str) -> bool {
    match what {
        "C" => match parent {
            "" => matches!(key, "name" | "first_name" | "last_name" | "code" | "vat_number" | "tax_code" | "address" | "city" | "phone" | "mobile" | "email" | "pec" | "notes" | "loyalty_card" | "iban" | "sdi_code"),
            "contacts" | "sites" => matches!(key, "name" | "address" | "city" | "phone" | "email"),
            _ => false,
        },
        "A" => match parent {
            "" => matches!(key, "code" | "description" | "category" | "barcode" | "producer" | "supplier_code" | "supplier_notes" | "location" | "notes"),
            "other_suppliers" => matches!(key, "code" | "notes"),
            _ => false,
        },
        _ => parent.is_empty() && matches!(key, "code" | "holder" | "note"),
    }
}

fn in_data(q: &Query, what: &str, data: &str, fields: &[&str]) -> bool {
    let mut all = String::new();
    // i telefoni si scrivono in tanti modi: contano solo le cifre
    let mut phones = String::new();
    for f in fields {
        fold_into(f, &mut all);
        all.push('\n');
    }
    texts(data, |parent, key, s| {
        if wanted(what, parent, key) {
            fold_into(&plain(s), &mut all);
            all.push('\n');
            if matches!(key, "phone" | "mobile") {
                phones.extend(s.chars().filter(char::is_ascii_digit));
                phones.push('\n');
            }
        }
    });
    q.words.iter().all(|w| all.contains(w.text.as_str()) || dialled(&w.text).is_some_and(|d| phones.contains(&d)))
}

/// Le cifre, se il testo sembra un numero di telefono ("0461/123456").
fn dialled(w: &str) -> Option<String> {
    let phone = w.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'/' | b'-' | b'(' | b')' | b'+'));
    let d: String = w.chars().filter(char::is_ascii_digit).collect();
    (phone && d.len() >= 5).then_some(d)
}

struct Doc<'a> {
    data: &'a str,
    kind: Option<DocKind>,
    number: Option<i64>,
    series: &'a str,
    external: &'a str,
    /// aaaa-mm-gg
    date: &'a str,
    total: Option<Decimal>,
    net: Option<Decimal>,
    party: &'a str,
}

impl Doc<'_> {
    fn matches(&self, q: &Query, loose: bool) -> bool {
        // prima quello che si sa senza guardare dentro il documento
        let (nouns, title) = self.kind.map(kind_names).unwrap_or_default();
        let named = q.words.iter().any(|w| is_noun(nouns, &w.text));
        let label = fold(&crate::ledger::number_text(self.number, self.series, ""));
        let mut names = fold(self.party);
        names.push('\n');
        fold_into(self.external, &mut names);
        let part = |r| self.date.get(r).and_then(|t: &str| t.parse::<u32>().ok()).unwrap_or(0);
        let (year, month, day) = (part(0..4) as i32, part(5..7), part(8..10));
        let known = |w: &Word| {
            w.number.is_some_and(|n| self.number == Some(n) || (w.text.len() == 4 && n == i64::from(year)))
                || w.of_year.is_some_and(|(n, y)| self.number == Some(n) && y == year)
                || w.day.is_some_and(|(d, m, y)| (d, m) == (day, month) && y.is_none_or(|y| y == year))
                || w.amounts.iter().any(|a| [self.total, self.net].contains(&Some(*a)))
                || w.text == label
                || w.is_number_in(self.external)
                || is_noun(nouns, &w.text)
                || (named && title.contains(w.text.as_str()))
                || is_filler(&w.text)
                || (!w.is_short_number() && names.contains(w.text.as_str()))
        };
        let mut left: Vec<&Word> = q.words.iter().filter(|w| !known(w)).collect();
        if left.is_empty() {
            return true;
        }
        let priced = left.iter().any(|w| !w.amounts.is_empty());
        let mut all = names;
        texts(self.data, |parent, key, s| match (parent, key) {
            ("due_dates", "amount") | ("lines", "unit_price") => {
                if let (true, Ok(d)) = (priced, s.parse::<Decimal>()) {
                    left.retain(|w| !w.amounts.contains(&d));
                }
            }
            _ if in_document(parent, key) => {
                all.push('\n');
                let from = all.len();
                fold_into(&plain(s), &mut all);
                match (parent, key) {
                    ("related", "number") | ("retail", "receipt_number") => left.retain(|w| !w.is_number_in(s)),
                    ("lines", "code") => left.retain(|w| all[from..] != w.text),
                    _ => {}
                }
            }
            _ => {}
        });
        left.iter().all(|w| w.is_in(loose, &all))
    }
}

/// Campi del documento in cui si cerca: quello che c'è scritto, non i dati di servizio.
fn in_document(parent: &str, key: &str) -> bool {
    match parent {
        "" => matches!(key, "destination" | "causale" | "notes" | "internal_notes" | "intent_protocol" | "shop_order" | "project" | "warehouse" | "to_warehouse"),
        "party" => matches!(key, "name" | "first_name" | "last_name" | "code" | "vat_number" | "tax_code" | "address" | "city" | "email" | "pec"),
        "lines" => matches!(key, "code" | "description" | "lot" | "variant" | "serials" | "supplier_code"),
        "related" => matches!(key, "number" | "cig" | "cup" | "commessa"),
        "transport" => matches!(key, "carrier" | "tracking" | "destination"),
        "retail" => matches!(key, "receipt_number" | "customer_tax_code"),
        "payment" => key == "name",
        _ => false,
    }
}

/// Come si chiama il documento, anche a voce, e il suo titolo per intero. Le altre parole del
/// titolo ("banco", "cliente") contano solo insieme al nome: da sole possono essere un cliente.
fn kind_names(k: DocKind) -> (&'static [&'static str], String) {
    let nouns: &[&str] = match k {
        DocKind::Quote | DocKind::SupplierQuote => &["preventivo", "prev", "offerta"],
        DocKind::CustomerOrder | DocKind::SupplierOrder => &["ordine", "ord"],
        DocKind::DeliveryNote => &["ddt", "bolla"],
        DocKind::Invoice | DocKind::AccompanyingInvoice | DocKind::DownPaymentInvoice | DocKind::PurchaseInvoice => &["fattura", "fatt"],
        DocKind::Proforma => &["proforma", "fattura"],
        DocKind::CreditNote | DocKind::DebitNote | DocKind::PurchaseCreditNote => &["nota"],
        DocKind::Fee => &["parcella"],
        DocKind::SelfInvoice => &["autofattura", "integrazione"],
        DocKind::GoodsReceipt => &["arrivo"],
        DocKind::RetailSale => &["vendita", "scontrino"],
        DocKind::StockTransfer => &["trasferimento"],
        DocKind::Production => &["produzione"],
    };
    (nouns, fold(k.label()))
}

/// "fattura" e "fatture", "ordine" e "ordini".
fn is_noun(nouns: &[&str], w: &str) -> bool {
    nouns.iter().any(|n| *n == w || (n.len() >= 4 && n.len() == w.len() && w.is_ascii() && n[..n.len() - 1] == w[..w.len() - 1]))
}

/// Parole che si scrivono tra un dato e l'altro: "fattura n. 3 del 22/12".
fn is_filler(w: &str) -> bool {
    matches!(w, "n" | "n°" | "nr" | "num" | "numero" | "del" | "di" | "al" | "da")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn testi_dentro_il_json() {
        let json = r#"{"id":1,"kind":"Invoice","party":{"name":"Rossi \"Il Vecchio\"","contacts":[{"name":"Laura"}],"city":"Roma"},"lines":[{"code":"A1","serials":["S1","S2"],"vat":{"rate":"22"}},{"code":"B2","description":"due\nrighe"}],"notes":"fine","gross_weight":null}"#;
        let mut out = Vec::new();
        texts(json, |p, k, s| out.push(format!("{}.{}={}", p, k, plain(s))));
        assert_eq!(
            out,
            [".kind=Invoice", "party.name=Rossi \"Il Vecchio\"", "contacts.name=Laura", "party.city=Roma", "lines.code=A1", "lines.serials=S1", "lines.serials=S2", "vat.rate=22", "lines.code=B2", "lines.description=due righe", ".notes=fine"]
        );
        // dati rovinati: si ferma senza errori
        for bad in ["", "{", "{\"a", "{\"a\":\"\\", "}}}", "[[\"x\"", "{\"a\":\"è\\"] {
            texts(bad, |_, _, _| {});
        }
        assert_eq!(plain(r"a\u00e8\u0007b\/c"), "aè b/c");
    }

    #[test]
    fn nomi_dei_documenti() {
        let is = |k: DocKind, w: &str| is_noun(kind_names(k).0, w);
        assert!(is(DocKind::Invoice, "fattura") && is(DocKind::Invoice, "fatture") && is(DocKind::Invoice, "fatt"));
        assert!(!is(DocKind::Invoice, "ddt") && !is(DocKind::Invoice, "fat") && !is(DocKind::Invoice, "fattore"));
        assert!(is(DocKind::DeliveryNote, "ddt") && is(DocKind::DeliveryNote, "bolle") && is(DocKind::CreditNote, "note"));
        assert!(is(DocKind::CustomerOrder, "ordini") && is(DocKind::RetailSale, "scontrini"));
        // da sole non indicano un documento: possono essere il nome di un cliente
        assert!(!is(DocKind::RetailSale, "banco") && !is(DocKind::CustomerOrder, "cliente"));
        // il nome a voce è quello del titolo
        for k in DocKind::ALL {
            let (nouns, title) = kind_names(k);
            assert!(nouns.iter().any(|n| title.contains(n)), "{:?}", k);
        }
    }
}
