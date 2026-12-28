//! Importazione CSV di anagrafiche e articoli. Le intestazioni sono riconosciute in modo
//! tollerante (maiuscole/minuscole, accenti, sinonimi comuni).

use openfatt_core::codes::country_code;
use openfatt_core::model::{Party, PartyRole, Product};
use openfatt_core::money::parse_dec;
use rust_decimal::Decimal;

/// Righe a capo dentro un campo tra virgolette, al massimo: oltre, le virgolette aperte sono
/// testo (un pollice scritto a inizio campo) e non l'inizio di un campo su più righe.
const MAX_LINES_IN_FIELD: usize = 100;

/// Testo di un file qualunque sia la codifica (UTF-8, UTF-16, Windows-1252).
pub fn decode(bytes: &[u8]) -> String {
    openfatt_fatturapa::parse::decode_xml_bytes(bytes)
}

/// Campo di un CSV con separatore «;». Un testo che comincia con = + - @ verrebbe eseguito come
/// formula da Excel (i nomi dei fornitori arrivano dalle loro fatture): si fa precedere da un
/// apostrofo. Gli importi negativi e i telefoni con il prefisso restano come sono.
pub fn field(s: &str) -> String {
    let number = s.trim_start_matches(['-', '+']).chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | ' '));
    let s = if !number && s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{}", s) } else { s.to_string() };
    if s.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

/// Importo di un CSV: due decimali, con la virgola e senza punti delle migliaia.
pub fn amount(d: Decimal) -> String {
    format!("{:.2}", d.round_dp(2)).replace('.', ",")
}

/// Il testo di un CSV come va scritto nel file: con il segno iniziale (BOM) Excel riconosce la
/// codifica, senza il quale «Esigibilità» e «Società» si leggono con simboli al posto degli accenti.
pub fn for_excel(text: &str) -> String {
    format!("\u{feff}{}", text.trim_start_matches('\u{feff}'))
}

/// Legge un CSV (separatore ; , o tab rilevato dalla prima riga) gestendo le virgolette.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    numbered_rows(text, None).into_iter().map(|(_, r)| r).collect()
}

/// Come [`parse_csv`], con il separatore indicato: serve quando la prima riga è un titolo.
pub fn parse_csv_with(text: &str, sep: char) -> Vec<Vec<String>> {
    numbered_rows(text, Some(sep)).into_iter().map(|(_, r)| r).collect()
}

/// Come [`parse_csv`], con il numero di riga nel file di ogni riga di dati.
fn numbered_rows(text: &str, sep: Option<char>) -> Vec<(usize, Vec<String>)> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().next().unwrap_or("");
    // Excel può scrivere il separatore nella prima riga ("sep=;")
    let hint = first.trim().strip_prefix("sep=").filter(|s| s.chars().count() == 1).and_then(|s| s.chars().next());
    let sep = hint.or(sep).unwrap_or_else(|| [';', '\t', ','].into_iter().max_by_key(|c| first.matches(*c).count()).unwrap_or(';'));
    let chars: Vec<char> = text.chars().collect();
    let mut rows: Vec<(usize, Vec<String>)> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let (mut line, mut started) = (1usize, 1usize);
    // campo tra virgolette aperto: dove, con che riga e contenuto si era arrivati
    let mut open: Option<(usize, usize, String)> = None;
    let mut i = if hint.is_some() { first.chars().count() } else { 0 };
    let closes = |i: usize| {
        // le virgolette chiudono il campo solo prima del separatore o della fine della riga
        let mut j = i + 1;
        while j < chars.len() && chars[j] == ' ' && sep != ' ' {
            j += 1;
        }
        j >= chars.len() || chars[j] == sep || chars[j] == '\n' || chars[j] == '\r'
    };
    loop {
        let end = i >= chars.len();
        if let Some((from, at, before)) = &open {
            if end || line - *at > MAX_LINES_IN_FIELD {
                // mai chiuse: erano testo, si rilegge da lì
                let (from, at, before) = (*from, *at, before.clone());
                open = None;
                line = at;
                field = before;
                field.push('"');
                i = from + 1;
                continue;
            }
            let c = chars[i];
            if c == '"' && chars.get(i + 1) == Some(&'"') {
                field.push('"');
                i += 2;
            } else if c == '"' && closes(i) {
                open = None;
                i += 1;
                // gli spazi tra le virgolette e il separatore non sono testo
                while i < chars.len() && chars[i] == ' ' && sep != ' ' {
                    i += 1;
                }
            } else {
                if c == '\n' {
                    line += 1;
                }
                field.push(c);
                i += 1;
            }
            continue;
        }
        if end {
            break;
        }
        let c = chars[i];
        i += 1;
        if c == '"' && field.trim().is_empty() {
            open = Some((i - 1, line, std::mem::take(&mut field)));
        } else if c == sep {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.get(i) == Some(&'\n') {
                i += 1;
            }
            row.push(std::mem::take(&mut field));
            let r = std::mem::take(&mut row);
            if r.iter().any(|f| !f.trim().is_empty()) {
                rows.push((started, r));
            }
            line += 1;
            started = line;
        } else {
            field.push(c);
        }
    }
    row.push(field);
    if row.iter().any(|f| !f.trim().is_empty()) {
        rows.push((started, row));
    }
    rows
}

fn norm(h: &str) -> String {
    h.trim()
        .to_lowercase()
        .replace(['à', 'á'], "a")
        .replace(['è', 'é'], "e")
        .replace('ì', "i")
        .replace('ò', "o")
        .replace('ù', "u")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn find(headers: &[String], names: &[&str]) -> Option<usize> {
    headers.iter().position(|h| names.iter().any(|n| norm(h) == norm(n)))
}

pub struct CsvResult<T> {
    pub items: Vec<T>,
    pub warnings: Vec<String>,
}

pub fn parties_from_csv(text: &str, role: PartyRole) -> CsvResult<Party> {
    let rows = numbered_rows(text, None);
    let mut warnings = Vec::new();
    let mut items = Vec::new();
    let Some(((_, head), data)) = rows.split_first() else { return CsvResult { items, warnings } };
    let col = |names: &[&str]| find(head, names);
    let c_code = col(&["codice", "cod", "codice cliente", "codice fornitore", "code"]);
    let c_name = col(&["denominazione", "ragione sociale", "nome completo", "cliente", "fornitore", "name"]);
    let c_first = col(&["nome", "first name"]);
    let c_last = col(&["cognome", "last name"]);
    let c_vat = col(&["partita iva", "p iva", "piva", "p.iva", "vat", "vat number"]);
    let c_cf = col(&["codice fiscale", "cf", "cod fiscale", "fiscal code"]);
    let c_addr = col(&["indirizzo", "via", "address"]);
    let c_zip = col(&["cap", "postcode", "zip"]);
    let c_city = col(&["citta", "comune", "localita", "city"]);
    let c_prov = col(&["provincia", "prov", "province"]);
    let c_country = col(&["nazione", "paese", "country"]);
    let c_email = col(&["email", "e-mail", "mail"]);
    let c_pec = col(&["pec", "indirizzo pec"]);
    let c_tel = col(&["telefono", "tel", "phone"]);
    let c_mobile = col(&["cellulare", "cell", "mobile"]);
    let c_sdi = col(&["codice destinatario", "codice sdi", "sdi", "codice univoco"]).or_else(|| col(&["cod destinatario", "codice univoco ufficio", "codice ufficio"]));
    let c_iban = col(&["iban"]);
    let c_notes = col(&["note", "annotazioni", "notes"]);
    if c_name.is_none() && c_last.is_none() {
        warnings.push("Colonna 'Denominazione' (o 'Cognome') non trovata".into());
        return CsvResult { items, warnings };
    }
    let get = |r: &Vec<String>, c: Option<usize>| c.and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
    for (line, r) in data {
        let mut p = Party {
            role,
            code: get(r, c_code),
            name: get(r, c_name),
            first_name: get(r, c_first),
            last_name: get(r, c_last),
            vat_number: get(r, c_vat).replace(' ', "").to_uppercase(),
            tax_code: get(r, c_cf).replace(' ', "").to_uppercase(),
            address: get(r, c_addr),
            zip: get(r, c_zip),
            city: get(r, c_city),
            province: get(r, c_prov).to_uppercase(),
            email: get(r, c_email),
            pec: get(r, c_pec),
            phone: get(r, c_tel),
            mobile: get(r, c_mobile),
            sdi_code: get(r, c_sdi).to_uppercase(),
            iban: get(r, c_iban),
            notes: get(r, c_notes),
            ..Default::default()
        };
        let country = get(r, c_country);
        if !country.is_empty() {
            match country_code(&country) {
                Some(c) => p.country = c,
                None => warnings.push(format!("Riga {}: nazione '{}' non riconosciuta, scriverla con la sigla di due lettere", line, country)),
            }
        }
        // "DE123456789": la sigla davanti alla partita IVA dice anche il paese
        let prefix: String = p.vat_number.chars().take(2).collect();
        if prefix.len() == 2 && prefix.bytes().all(|b| b.is_ascii_uppercase()) && p.vat_number.chars().skip(2).any(|c| c.is_ascii_digit()) {
            let of_prefix = country_code(&prefix);
            if country.is_empty() || of_prefix.as_deref() == Some(p.country.as_str()) {
                if let Some(c) = of_prefix.filter(|_| country.is_empty()) {
                    p.country = c;
                }
                p.vat_number = p.vat_number.chars().skip(2).collect();
            }
        }
        if p.display_name().is_empty() {
            warnings.push(format!("Riga {}: senza nome, ignorata", line));
            continue;
        }
        if p.country == "IT" && !p.vat_number.is_empty() && !openfatt_core::fiscal::partita_iva_valida(&p.vat_number) {
            warnings.push(format!("Riga {}: partita IVA '{}' non valida", line, p.vat_number));
        }
        // codice ufficio di 6 caratteri: Pubblica Amministrazione (i privati ne hanno 7). Il codice
        // fiscale di un ente è di 11 cifre: con quello di una persona al codice manca qualcosa
        if p.country == "IT" && openfatt_core::fiscal::codice_destinatario_valido(&p.sdi_code, true) {
            p.is_pa = p.tax_code.len() != 16 && openfatt_core::fiscal::codice_ufficio_pa(&p.sdi_code);
            if !p.is_pa {
                warnings.push(format!("Riga {}: il codice destinatario '{}' ha 6 caratteri invece di 7. Se è un ente pubblico, spuntare Pubblica Amministrazione nella sua scheda", line, p.sdi_code));
            }
        }
        items.push(p);
    }
    CsvResult { items, warnings }
}

/// Articolo letto da una riga del CSV. Dove la colonna manca o la cella è vuota c'è `None`:
/// aggiornando un articolo già in archivio resta quello che c'è.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProductRow {
    /// Riga del file.
    pub line: usize,
    pub code: String,
    pub description: Option<String>,
    pub price: Option<Decimal>,
    /// Aliquota o codice IVA com'è scritto nel file.
    pub vat: Option<String>,
    pub unit: Option<String>,
    pub category: Option<String>,
    pub cost: Option<Decimal>,
    pub barcode: Option<String>,
    pub supplier_code: Option<String>,
    pub notes: Option<String>,
}

impl ProductRow {
    /// Scrive nell'articolo i soli dati presenti nel file (IVA e codice a barre a parte).
    pub fn apply(&self, p: &mut Product) {
        fn set(to: &mut String, from: &Option<String>) {
            if let Some(v) = from {
                to.clone_from(v);
            }
        }
        set(&mut p.description, &self.description);
        set(&mut p.unit, &self.unit);
        set(&mut p.category, &self.category);
        set(&mut p.supplier_code, &self.supplier_code);
        set(&mut p.notes, &self.notes);
        if let Some(v) = self.price {
            p.price = v;
        }
        if let Some(v) = self.cost {
            p.cost = v;
        }
    }
}

pub fn products_from_csv(text: &str) -> CsvResult<ProductRow> {
    let rows = numbered_rows(text, None);
    let mut warnings = Vec::new();
    let mut items = Vec::new();
    let Some(((_, head), data)) = rows.split_first() else { return CsvResult { items, warnings } };
    let col = |names: &[&str]| find(head, names);
    let c_code = col(&["codice", "codice articolo", "cod", "code", "sku"]);
    let c_desc = col(&["descrizione", "description", "nome", "articolo"]);
    let c_price = col(&["prezzo", "prezzo vendita", "listino", "price", "prezzo netto"]);
    let c_vat = col(&["iva", "aliquota", "aliquota iva", "cod iva", "codice iva", "vat"]);
    let c_unit = col(&["um", "u.m.", "unita di misura", "unita", "unit"]);
    let c_cat = col(&["categoria", "category"]);
    let c_cost = col(&["costo", "prezzo acquisto", "cost"]);
    let c_bar = col(&["barcode", "codice a barre", "ean"]);
    let c_sup = col(&["codice fornitore", "cod fornitore", "codice articolo fornitore", "supplier code"]);
    let c_notes = col(&["note", "annotazioni", "notes"]);
    // senza descrizione si possono solo aggiornare articoli già in archivio, dal codice
    if c_desc.is_none() && c_code.is_none() && c_bar.is_none() {
        warnings.push("Colonna 'Descrizione' non trovata (o 'Codice', per aggiornare articoli già in archivio)".into());
        return CsvResult { items, warnings };
    }
    let get = |r: &Vec<String>, c: Option<usize>| c.and_then(|i| r.get(i)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    for (line, r) in data {
        let price_s = get(r, c_price);
        let price = price_s.as_deref().map(parse_dec);
        if let Some(None) = price {
            warnings.push(format!("Riga {}: prezzo '{}' non valido, riga ignorata", line, price_s.unwrap_or_default()));
            continue;
        }
        let cost_s = get(r, c_cost);
        let cost = cost_s.as_deref().and_then(parse_dec);
        if cost.is_none() && cost_s.is_some() {
            warnings.push(format!("Riga {}: costo '{}' non valido, non importato", line, cost_s.unwrap_or_default()));
        }
        let row = ProductRow {
            line: *line,
            code: get(r, c_code).unwrap_or_default(),
            description: get(r, c_desc),
            price: price.flatten(),
            vat: get(r, c_vat),
            unit: get(r, c_unit),
            category: get(r, c_cat),
            cost,
            barcode: get(r, c_bar),
            supplier_code: get(r, c_sup),
            notes: get(r, c_notes),
        };
        if row.description.is_none() && row.code.is_empty() && row.barcode.is_none() {
            continue;
        }
        items.push(row);
    }
    CsvResult { items, warnings }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_parties() {
        let t = "Codice;Ragione sociale;Partita IVA;Città;Note\n\"C1\";\"Rossi; Bianchi srl\";IT12345678903;Trento;x\n;;;;\n";
        let r = parties_from_csv(t, PartyRole::Customer);
        assert_eq!(r.items.len(), 1);
        assert_eq!(r.items[0].name, "Rossi; Bianchi srl");
        assert_eq!(r.items[0].vat_number, "12345678903");
        assert_eq!(r.items[0].city, "Trento");
        assert_eq!(r.items[0].notes, "x");
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    }

    #[test]
    fn paesi_esteri() {
        let t = "Ragione sociale;Partita IVA;Nazione\nMüller GmbH;DE123456789;\nDupont;FR12345678901;Francia\nX;;Terra di mezzo\nAtene;EL123456789;Grecia\n";
        let r = parties_from_csv(t, PartyRole::Customer);
        let got: Vec<(&str, &str)> = r.items.iter().map(|p| (p.country.as_str(), p.vat_number.as_str())).collect();
        assert_eq!(got, [("DE", "123456789"), ("FR", "12345678901"), ("IT", ""), ("GR", "123456789")]);
        assert_eq!(r.warnings, ["Riga 4: nazione 'Terra di mezzo' non riconosciuta, scriverla con la sigla di due lettere"]);
    }

    /// Il codice ufficio di 6 caratteri indica la Pubblica Amministrazione; 7 caratteri o vuoto no.
    #[test]
    fn csv_parties_codice_destinatario_pa() {
        let t = "Denominazione;Codice destinatario\nComune di Prova; ufabcd \nAlfa srl;ABC1234\nBeta srl;\n";
        let r = parties_from_csv(t, PartyRole::Customer);
        let got: Vec<_> = r.items.iter().map(|p| (p.sdi_code.as_str(), p.is_pa)).collect();
        assert_eq!(got, [("UFABCD", true), ("ABC1234", false), ("", false)]);
        assert!(r.warnings.is_empty());
    }

    /// Il codice da solo non basta: conta il paese, e sei cifre possono essere un codice di 7 che
    /// ha perso lo zero iniziale.
    #[test]
    fn enti_pubblici_dal_codice_ufficio() {
        let t = "Denominazione;Partita IVA;Codice fiscale;Nazione;Codice univoco ufficio\nScuola;;80012345678;;38217a\nEnte senza ufficio;;;Italia;999999\nBar Sport;;;;123456\nMüller GmbH;DE123456789;;;UFABCD\nDupont;;;Francia;UFABCD\nMario Rossi;;rssmra80a01l378y;;KRRH6B\n";
        let r = parties_from_csv(t, PartyRole::Customer);
        let got: Vec<_> = r.items.iter().map(|p| (p.sdi_code.as_str(), p.country.as_str(), p.is_pa)).collect();
        assert_eq!(got, [("38217A", "IT", true), ("999999", "IT", true), ("123456", "IT", false), ("UFABCD", "DE", false), ("UFABCD", "FR", false), ("KRRH6B", "IT", false)]);
        assert_eq!(r.warnings.len(), 2, "{:?}", r.warnings);
        assert!(r.warnings[0].starts_with("Riga 4: il codice destinatario '123456' ha 6 caratteri") && r.warnings[1].starts_with("Riga 7: il codice destinatario 'KRRH6B' ha 6 caratteri"), "{:?}", r.warnings);
        // con tutte e due le colonne vale quella di sempre
        let r = parties_from_csv("Denominazione;Codice ufficio;Codice destinatario\nAlfa;;ABC1234\n", PartyRole::Customer);
        assert_eq!((r.items[0].sdi_code.as_str(), r.items[0].is_pa), ("ABC1234", false));
    }

    #[test]
    fn csv_products() {
        let t = "codice,descrizione,prezzo,iva\nA1,Vite,\"1,50\",22\n\nA2,Dado,xx,22\nA3,,7.5,\n";
        let r = products_from_csv(t);
        assert_eq!(r.items.len(), 2);
        assert_eq!(r.items[0].price, Some(Decimal::new(150, 2)));
        // celle vuote: niente da scrivere
        assert_eq!((r.items[1].description.clone(), r.items[1].vat.clone(), r.items[1].price), (None, None, Some(Decimal::new(75, 1))));
        // il numero di riga è quello del file, contando anche le righe vuote
        assert_eq!(r.warnings, ["Riga 4: prezzo 'xx' non valido, riga ignorata"]);
        assert_eq!(products_from_csv("colore;peso\nx;y\n").warnings.len(), 1);
    }

    /// Quello che si scrive nei file per Excel: niente formule al posto dei nomi, importi con la
    /// virgola e accenti leggibili.
    #[test]
    fn celle_per_excel() {
        for (text, cell) in [
            ("Rossi", "Rossi"),
            ("Rossi; Bianchi", "\"Rossi; Bianchi\""),
            ("Tubo 1/2\"", "\"Tubo 1/2\"\"\""),
            ("due\nrighe", "\"due\nrighe\""),
            // una formula scritta come nome del cliente resta testo
            ("=2+3", "'=2+3"),
            ("@SOMMA(A1)", "'@SOMMA(A1)"),
            ("-sconto", "'-sconto"),
            // gli importi negativi e i telefoni con il prefisso non sono formule
            ("-12,50", "-12,50"),
            ("+39 0461 123456", "+39 0461 123456"),
            ("+39-0461", "'+39-0461"),
        ] {
            assert_eq!(field(text), cell, "{}", text);
        }
        assert_eq!(amount(Decimal::new(-123456789, 2)), "-1234567,89");
        assert_eq!(amount(Decimal::new(5, 1)), "0,50");
        assert_eq!(for_excel("Città").as_bytes()[..3], [0xef, 0xbb, 0xbf]);
        // e si rilegge uguale
        assert_eq!(parse_csv(&for_excel("Città;Note\nForlì;x\n"))[1], ["Forlì", "x"]);
    }

    /// Pollici e virgolette nel testo non si portano via le righe che seguono.
    #[test]
    fn virgolette_nel_testo() {
        let rows = parse_csv("cod;descr;prezzo\n1;Tubo 1/2\" zincato;10\n2;Raccordo 3\";20\n");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1], ["1", "Tubo 1/2\" zincato", "10"]);
        // a inizio campo, e mai chiuse
        let rows = parse_csv("cod;descr;prezzo\n1;\"mezzo\" pollice;10\n2;\"3/4 tubo;20\n3;Vite;30\n");
        assert_eq!(rows.len(), 4, "{:?}", rows);
        assert_eq!(rows[1][1], "\"mezzo\" pollice");
        assert_eq!(rows[2][1], "\"3/4 tubo");
        // scritte bene: virgolette raddoppiate, campo su più righe, spazi attorno
        let rows = parse_csv("a;b;c\n\"Tubo 1/2\"\"\"; \"due\nrighe\" ;\"\"\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], ["Tubo 1/2\"", "due\nrighe", ""]);
        // separatore dichiarato da Excel
        assert_eq!(parse_csv("sep=,\na,b\n1,2\n"), [vec!["a", "b"], vec!["1", "2"]]);
        // molte righe che cominciano con le virgolette: si resta veloci
        let many: String = std::iter::once("cod;descr\n".to_string()).chain((0..20_000).map(|i| format!("{};\"{}/2 tubo\n", i, i))).collect();
        let t = std::time::Instant::now();
        assert_eq!(parse_csv(&many).len(), 20_001);
        // mezzo secondo, fino a 5 o 6 insieme a tutte le altre prove; senza il limite di righe 50
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    }
}
