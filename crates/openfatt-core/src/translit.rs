//! Lettere e simboli fuori dal Latin-1 resi con i caratteri più vicini.
//!
//! Fattura elettronica, tracciati bancari e font delle stampe accettano solo un alfabeto
//! ridotto: un cliente "Łukasz Wiśniewski" deve uscire "Lukasz Wisniewski", non "?ukasz".

/// Resa di un carattere fuori dal Latin-1, o `None` se non ce n'è una (altri alfabeti).
/// I caratteri del Latin-1 non passano di qui.
pub fn near_latin(c: char) -> Option<&'static str> {
    Some(match c {
        'Ā' | 'Ă' | 'Ą' | 'Ǎ' => "A",
        'ā' | 'ă' | 'ą' | 'ǎ' => "a",
        'Ć' | 'Ĉ' | 'Ċ' | 'Č' => "C",
        'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'Ď' | 'Đ' => "D",
        'ď' | 'đ' => "d",
        'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' | 'Ə' => "E",
        'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ə' => "e",
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => "G",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'Ĥ' | 'Ħ' => "H",
        'ĥ' | 'ħ' => "h",
        'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => "I",
        'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'Ĳ' => "IJ",
        'ĳ' => "ij",
        'Ĵ' => "J",
        'ĵ' => "j",
        'Ķ' => "K",
        'ķ' | 'ĸ' => "k",
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' => "L",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'Ń' | 'Ņ' | 'Ň' | 'Ŋ' => "N",
        'ń' | 'ņ' | 'ň' | 'ŉ' | 'ŋ' => "n",
        'Ō' | 'Ŏ' | 'Ő' => "O",
        'ō' | 'ŏ' | 'ő' => "o",
        'Œ' => "OE",
        'œ' => "oe",
        'Ŕ' | 'Ŗ' | 'Ř' => "R",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'Ś' | 'Ŝ' | 'Ş' | 'Š' | 'Ș' => "S",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' | 'ſ' => "s",
        'ẞ' => "SS",
        'Ţ' | 'Ť' | 'Ŧ' | 'Ț' => "T",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => "U",
        'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'Ŵ' => "W",
        'ŵ' => "w",
        'Ŷ' | 'Ÿ' => "Y",
        'ŷ' => "y",
        'Ź' | 'Ż' | 'Ž' => "Z",
        'ź' | 'ż' | 'ž' => "z",
        'ƒ' => "f",
        '€' => "EUR",
        '‘' | '’' | '‚' | '‛' | '′' | 'ʼ' | 'ʹ' => "'",
        '“' | '”' | '„' | '‟' | '″' => "\"",
        '‹' => "<",
        '›' => ">",
        '‐' | '‑' | '‒' | '–' | '—' | '―' | '−' => "-",
        '…' => "...",
        '•' | '‣' | '●' | '▪' | '■' | '✓' | '✔' => "-",
        '™' => "TM",
        '℠' => "SM",
        '№' => "N.",
        '→' => "->",
        '←' => "<-",
        '⇒' => "=>",
        '≤' => "<=",
        '≥' => ">=",
        '≠' => "<>",
        '≈' => "~",
        '⌀' | '∅' => "Ø",
        '\u{03A9}' | '\u{2126}' => "Ohm",
        '⅓' => "1/3",
        '⅔' => "2/3",
        '⅛' => "1/8",
        '⅜' => "3/8",
        '⅝' => "5/8",
        '⅞' => "7/8",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        // spazi tipografici
        '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => " ",
        // segni invisibili e accenti separati dalla lettera ("e" + accento)
        '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' | '\u{FE00}'..='\u{FE0F}' | '\u{0300}'..='\u{036F}' | '\u{202A}'..='\u{202E}' => "",
        _ => return None,
    })
}

/// Ricompone le lettere con l'accento scritto a parte (testi copiati da un Mac: "e" + U+0300)
/// quando la lettera accentata esiste nel Latin-1.
pub fn compose(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let joined = match (out.chars().next_back(), c) {
            (Some(b), '\u{0300}') => pick(b, "aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
            (Some(b), '\u{0301}') => pick(b, "aeiouyAEIOUY", "áéíóúýÁÉÍÓÚÝ"),
            (Some(b), '\u{0302}') => pick(b, "aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
            (Some(b), '\u{0303}') => pick(b, "anoANO", "ãñõÃÑÕ"),
            (Some(b), '\u{0308}') => pick(b, "aeiouyAEIOU", "äëïöüÿÄËÏÖÜ"),
            (Some(b), '\u{030A}') => pick(b, "aA", "åÅ"),
            (Some(b), '\u{0327}') => pick(b, "cC", "çÇ"),
            _ => None,
        };
        match joined {
            Some(j) => {
                out.pop();
                out.push(j);
            }
            None => out.push(c),
        }
    }
    out
}

fn pick(base: char, from: &str, to: &str) -> Option<char> {
    from.chars().position(|x| x == base).and_then(|i| to.chars().nth(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lettere_vicine_solo_latin1() {
        let show = |s: &str| compose(s).chars().map(|c| if (c as u32) <= 0xFF { c.to_string() } else { near_latin(c).unwrap_or("?").to_string() }).collect::<String>();
        assert_eq!(show("Łukasz Wiśniewski, Kraków"), "Lukasz Wisniewski, Kraków");
        assert_eq!(show("Ștefan Țîrlea – Iași"), "Stefan Tîrlea - Iasi");
        assert_eq!(show("Šárka Dvořáková Čapková Žižka"), "Sárka Dvoráková Capková Zizka");
        assert_eq!(show("Đorđe İstanbul ğ ı"), "Dorde Istanbul g i");
        assert_eq!(show("Cavo 3×2,5 → 10 ≤ x"), "Cavo 3×2,5 -> 10 <= x");
        // accenti scritti a parte, come nei testi copiati da un Mac
        assert_eq!(compose("citta\u{0300} perche\u{0301}"), "città perché");
        assert_eq!(show("n\u{0303}and\u{0323}u"), "ñandu");
        assert_eq!(near_latin('Ж'), None);
        // la resa sta sempre nel Latin-1
        for c in ('\u{100}'..='\u{2FFF}').filter_map(near_latin) {
            assert!(c.chars().all(|x| (x as u32) <= 0xFF), "{}", c);
        }
    }
}
