//! Interessi di mora nelle transazioni commerciali (D.Lgs. 231/2002): tasso di riferimento
//! della BCE in vigore il primo giorno del semestre più otto punti, dal giorno dopo la
//! scadenza, su 365 giorni. Valgono fra imprese, professionisti e Pubblica Amministrazione,
//! non per i consumatori.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::money::round2;

/// Punti che la legge aggiunge al tasso di riferimento (art. 2, comma 1, lett. e).
pub const MARGIN: Decimal = Decimal::from_parts(8, 0, 0, false, 0);

/// Tassi di riferimento in centesimi di punto: (anno, semestre, tasso). Si parte dal 2013, da
/// quando i punti da aggiungere sono otto (prima erano sette).
const KNOWN: &[(i32, u32, i64)] = &[
    (2013, 1, 75),
    (2013, 2, 50),
    (2014, 1, 25),
    (2014, 2, 15),
    (2015, 1, 5),
    (2015, 2, 5),
    (2016, 1, 5),
    (2016, 2, 0),
    (2017, 1, 0),
    (2017, 2, 0),
    (2018, 1, 0),
    (2018, 2, 0),
    (2019, 1, 0),
    (2019, 2, 0),
    (2020, 1, 0),
    (2020, 2, 0),
    (2021, 1, 0),
    (2021, 2, 0),
    (2022, 1, 0),
    (2022, 2, 0),
    (2023, 1, 250),
    (2023, 2, 400),
    (2024, 1, 450),
    (2024, 2, 425),
    (2025, 1, 315),
    (2025, 2, 215),
    (2026, 1, 215),
    (2026, 2, 240),
    (2027, 1, 290),
];

/// Semestre con il tasso della BCE già in vigore (dal 23/12/2026) ma non ancora comunicato dal
/// Ministero, che pubblica il suo avviso a gennaio.
const NOT_YET_PUBLISHED: (i32, u32) = (2027, 1);

/// Tassi di riferimento indicati dall'utente, per i semestri usciti dopo questa versione.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LateRates {
    /// "2027-1" → tasso della BCE in percentuale.
    pub reference: BTreeMap<String, Decimal>,
}

/// Interessi maturati su un importo.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LateInterest {
    pub days: i64,
    pub amount: Decimal,
    /// Almeno un semestre usa il tasso conosciuto più vicino invece del suo.
    pub estimated: bool,
}

/// Anno e semestre di una data.
pub fn half_of(d: NaiveDate) -> (i32, u32) {
    (d.year(), if d.month() <= 6 { 1 } else { 2 })
}

/// Semestri toccati da un ritardo che va dal giorno dopo `due` fino a `to` compreso.
pub fn halves_between(due: NaiveDate, to: NaiveDate) -> Vec<(i32, u32)> {
    let (mut h, last) = (half_of(due + Duration::days(1)), half_of(to));
    let mut out = Vec::new();
    while h <= last {
        out.push(h);
        h = if h.1 == 1 { (h.0, 2) } else { (h.0 + 1, 1) };
    }
    out
}

fn half_end((y, h): (i32, u32)) -> NaiveDate {
    if h == 1 { NaiveDate::from_ymd_opt(y, 6, 30).unwrap() } else { NaiveDate::from_ymd_opt(y, 12, 31).unwrap() }
}

impl LateRates {
    pub fn key((y, h): (i32, u32)) -> String {
        format!("{}-{}", y, h)
    }

    /// Tasso della BCE per il semestre; `false` se è l'ultimo conosciuto prima di quello.
    pub fn reference_of(&self, half: (i32, u32)) -> (Decimal, bool) {
        let own = |h: (i32, u32)| self.reference.get(&Self::key(h)).copied().or_else(|| KNOWN.iter().find(|k| (k.0, k.1) == h).map(|k| Decimal::new(k.2, 2)));
        if let Some(r) = own(half) {
            return (r, true);
        }
        let mut h = half;
        for _ in 0..80 {
            h = if h.1 == 2 { (h.0, 1) } else { (h.0 - 1, 2) };
            if let Some(r) = own(h) {
                return (r, false);
            }
        }
        // prima della tabella: il più vecchio conosciuto
        (KNOWN.first().map(|k| Decimal::new(k.2, 2)).unwrap_or_default(), false)
    }

    /// Il tasso del semestre viene direttamente dalla BCE: l'avviso del Ministero non c'era ancora.
    pub fn awaiting_notice(&self, half: (i32, u32)) -> bool {
        half == NOT_YET_PUBLISHED && !self.reference.contains_key(&Self::key(half))
    }

    /// Tasso di mora del semestre, margine compreso.
    pub fn rate_of(&self, half: (i32, u32)) -> (Decimal, bool) {
        let (r, known) = self.reference_of(half);
        (r + MARGIN, known)
    }

    /// Interessi su `principal` con scadenza `due`, calcolati fino a `to` compreso.
    pub fn interest(&self, principal: Decimal, due: NaiveDate, to: NaiveDate) -> LateInterest {
        let mut out = LateInterest::default();
        if principal <= Decimal::ZERO || to <= due {
            return out;
        }
        let mut day = due + Duration::days(1);
        let mut sum = Decimal::ZERO;
        while day <= to {
            let half = half_of(day);
            let end = half_end(half).min(to);
            let days = (end - day).num_days() + 1;
            let (rate, known) = self.rate_of(half);
            sum += principal * rate * Decimal::from(days);
            out.days += days;
            out.estimated |= !known;
            day = end + Duration::days(1);
        }
        out.amount = round2(sum / Decimal::from(36_500));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dec;

    fn d(y: i32, m: u32, g: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, g).unwrap()
    }

    #[test]
    fn interessi_a_cavallo_di_due_semestri() {
        let r = LateRates::default();
        // dal 1° giugno al 30 giugno 2025 (30 giorni all'11,15%), poi 31 giorni al 10,15%
        let i = r.interest(dec!(1000), d(2025, 5, 31), d(2025, 7, 31));
        assert_eq!(i.days, 61);
        assert_eq!(i.amount, round2(dec!(1000) * (dec!(11.15) * dec!(30) + dec!(10.15) * dec!(31)) / dec!(36500)));
        assert_eq!(i.amount, dec!(17.78));
        assert!(!i.estimated);
        // il giorno della scadenza non conta; prima non c'è niente
        assert_eq!(r.interest(dec!(1000), d(2025, 7, 31), d(2025, 7, 31)), LateInterest::default());
        assert_eq!(r.interest(dec!(1000), d(2025, 7, 31), d(2025, 8, 1)).days, 1);
        assert_eq!(r.interest(dec!(-5), d(2025, 1, 1), d(2025, 8, 1)).amount, Decimal::ZERO);
    }

    /// Dal 2016 al 2022 la BCE era a zero: il tasso di mora era l'8%, non quello del 2023.
    #[test]
    fn crediti_di_molti_anni_fa() {
        let r = LateRates::default();
        let old = |due: NaiveDate| r.interest(dec!(10000), due, d(2026, 12, 31));
        assert_eq!((old(d(2021, 12, 31)).amount, old(d(2021, 12, 31)).estimated), (dec!(5258.63), false));
        assert_eq!(old(d(2022, 6, 30)).amount, dec!(4861.92));
        assert_eq!((r.rate_of((2022, 2)), r.rate_of((2013, 1))), ((dec!(8.00), true), (dec!(8.75), true)));
        // prima del 2013 la regola era un'altra: il conto è solo indicativo
        assert!(old(d(2012, 11, 30)).estimated);
        assert_eq!(halves_between(d(2024, 12, 31), d(2026, 3, 1)), [(2025, 1), (2025, 2), (2026, 1)]);
        assert!(halves_between(d(2026, 7, 1), d(2026, 6, 1)).is_empty());
    }

    #[test]
    fn semestri_non_ancora_noti() {
        let mut r = LateRates::default();
        let last = KNOWN.last().unwrap();
        let next = (last.0 + 5, 1);
        assert_eq!(r.reference_of(next), (Decimal::new(last.2, 2), false));
        assert!(r.interest(dec!(100), d(next.0, 1, 10), d(next.0, 2, 10)).estimated);
        // il tasso scritto dall'utente vale per quel semestre e, finché manca, per i successivi
        r.reference.insert(LateRates::key(next), dec!(3.05));
        assert_eq!(r.rate_of(next), (dec!(11.05), true));
        assert_eq!(r.reference_of((next.0, 2)), (dec!(3.05), false));
        assert_eq!(r.reference_of((1999, 1)), (dec!(0.75), false));
        // il tasso senza ancora l'avviso del Ministero si riconosce, finché l'utente non lo conferma
        assert!(r.awaiting_notice(NOT_YET_PUBLISHED) && r.reference_of(NOT_YET_PUBLISHED).1 && !r.awaiting_notice((2026, 2)));
        r.reference.insert(LateRates::key(NOT_YET_PUBLISHED), dec!(2.90));
        assert!(!r.awaiting_notice(NOT_YET_PUBLISHED));
    }
}
