//! Nomi di mesi e giorni, feste nazionali e slittamento delle scadenze fiscali.
//!
//! Versamenti e adempimenti che scadono di sabato o in un giorno festivo si fanno il primo
//! giorno lavorativo dopo (art. 7, comma 1, lettera h, D.L. 70/2011). I versamenti con F24 che
//! scadono dal 1° al 20 agosto si fanno entro il 20 (art. 37, comma 11-bis, D.L. 223/2006).

use chrono::{Datelike, NaiveDate, Weekday};

pub const MONTHS: [&str; 12] = ["gennaio", "febbraio", "marzo", "aprile", "maggio", "giugno", "luglio", "agosto", "settembre", "ottobre", "novembre", "dicembre"];
pub const MONTHS_SHORT: [&str; 12] = ["gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic"];
pub const WEEKDAYS: [&str; 7] = ["lunedì", "martedì", "mercoledì", "giovedì", "venerdì", "sabato", "domenica"];

/// "domenica".
pub fn weekday(d: NaiveDate) -> &'static str {
    WEEKDAYS[d.weekday().num_days_from_monday() as usize]
}

/// "dicembre 2026".
pub fn month_year(d: NaiveDate) -> String {
    format!("{} {}", MONTHS[d.month0() as usize], d.year())
}

/// "Domenica 27 dicembre".
pub fn day_and_month(d: NaiveDate) -> String {
    capital(&format!("{} {} {}", weekday(d), d.day(), MONTHS[d.month0() as usize]))
}

/// Con la prima lettera maiuscola.
pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Domenica di Pasqua (calendario gregoriano).
pub fn easter(year: i32) -> NaiveDate {
    let a = year % 19;
    let (b, c) = (year / 100, year % 100);
    let g = (8 * b + 13) / 25;
    let h = (19 * a + b - b / 4 - g + 15) % 30;
    let m = (a + 11 * h) / 319;
    let r = (2 * (b % 4) + 2 * (c / 4) - c % 4 - h + m + 32) % 7;
    let month = (h - m + r + 90) / 25;
    let day = (h - m + r + month + 19) % 32;
    NaiveDate::from_ymd_opt(year, month as u32, day as u32).unwrap_or_default()
}

/// Nome della festa nazionale (oltre alle domeniche): quelle a data fissa, il lunedì
/// dell'Angelo e, dal 2026, San Francesco il 4 ottobre (legge 151/2025). Senza i patroni delle
/// singole città.
pub fn holiday(d: NaiveDate) -> Option<&'static str> {
    Some(match (d.month(), d.day()) {
        (1, 1) => "Capodanno",
        (1, 6) => "Epifania",
        (4, 25) => "Festa della Liberazione",
        (5, 1) => "Festa del lavoro",
        (6, 2) => "Festa della Repubblica",
        (8, 15) => "Ferragosto",
        (10, 4) if d.year() >= 2026 => "San Francesco",
        (11, 1) => "Ognissanti",
        (12, 8) => "Immacolata Concezione",
        (12, 25) => "Natale",
        (12, 26) => "Santo Stefano",
        _ if easter(d.year()).succ_opt() == Some(d) => "Lunedì dell'Angelo",
        _ => return None,
    })
}

pub fn is_holiday(d: NaiveDate) -> bool {
    holiday(d).is_some()
}

/// Il giorno stesso o, se cade di sabato o in un festivo, il primo lavorativo dopo.
pub fn working_day(mut d: NaiveDate) -> NaiveDate {
    while matches!(d.weekday(), Weekday::Sat | Weekday::Sun) || is_holiday(d) {
        match d.succ_opt() {
            Some(next) => d = next,
            None => break,
        }
    }
    d
}

/// Scadenza di un versamento con F24: slittamento di Ferragosto e giorni non lavorativi.
pub fn payment_day(d: NaiveDate) -> NaiveDate {
    working_day(if d.month() == 8 && d.day() <= 20 { d.with_day(20).unwrap_or(d) } else { d })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, dd).unwrap()
    }

    #[test]
    fn pasqua_e_festivi() {
        for (y, m, dd) in [(2024, 3, 31), (2025, 4, 20), (2026, 4, 5), (2027, 3, 28), (2028, 4, 16), (2029, 4, 1), (2030, 4, 21), (2038, 4, 25)] {
            assert_eq!(easter(y), d(y, m, dd));
        }
        assert!(is_holiday(d(2027, 3, 29)) && is_holiday(d(2027, 12, 8)) && !is_holiday(d(2027, 12, 7)));
        assert!(is_holiday(d(2026, 10, 4)) && !is_holiday(d(2025, 10, 4)));
        assert_eq!((holiday(d(2027, 3, 29)), holiday(d(2027, 8, 15))), (Some("Lunedì dell'Angelo"), Some("Ferragosto")));
        // il lunedì dell'Angelo può cadere il 25 aprile: resta la festa di quel giorno
        assert_eq!(holiday(d(2011, 4, 25)), Some("Festa della Liberazione"));
        assert_eq!((day_and_month(d(2026, 12, 27)), month_year(d(2027, 1, 5))), ("Domenica 27 dicembre".to_string(), "gennaio 2027".to_string()));
    }

    #[test]
    fn scadenze_spostate() {
        assert_eq!(working_day(d(2027, 1, 16)), d(2027, 1, 18)); // sabato
        assert_eq!(working_day(d(2027, 2, 28)), d(2027, 3, 1)); // domenica
        assert_eq!(working_day(d(2028, 4, 16)), d(2028, 4, 18)); // Pasqua e lunedì dell'Angelo
        assert_eq!(working_day(d(2026, 12, 25)), d(2026, 12, 28)); // Natale di venerdì, Santo Stefano, domenica
        assert_eq!(payment_day(d(2027, 8, 16)), d(2027, 8, 20));
        assert_eq!(payment_day(d(2028, 8, 16)), d(2028, 8, 21)); // il 20 è domenica
        assert_eq!(payment_day(d(2027, 9, 16)), d(2027, 9, 16));
    }
}
