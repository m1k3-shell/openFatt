//! Scadenze fiscali dell'azienda.
//!
//! Le date si calcolano dal regime fiscale, dalla periodicità dell'IVA e da quello che c'è in
//! archivio (bolli, ritenute pagate); in archivio restano solo le scelte dell'utente e i segni
//! "fatto". Sono le date ordinarie, con sabati, festivi e la pausa d'agosto già contati: le
//! proroghe e i casi particolari li conosce il commercialista.
//!
//! Fonti: art. 1 e 6 d.P.R. 542/1999 e d.P.R. 100/1998 (IVA), art. 21-bis D.L. 78/2010
//! (LIPE), art. 4 e 8 d.P.R. 322/1998 (dichiarazioni, CU, 770), art. 4 D.Lgs. 81/2025 (CU dei
//! professionisti al 30 aprile), art. 6 D.M. 17/6/2014 (bollo), art. 17 d.P.R. 435/2001
//! (imposte sui redditi), art. 7 c. 4-ter D.L. 357/1994 (conservazione).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use openfatt_core::calendar::{payment_day, working_day};
use openfatt_core::money::round2;
use openfatt_core::vat::{Period, Periodicity};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::{sixteenth_after, stamp_schedule, stamp_tax_code, Area, F24Payment, Regime, Result, Store, WithholdingRow, WITHHOLDING_TAX_CODE};

/// Gruppi di adempimenti che si possono seguire o no.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TaxDuty {
    Vat,
    Lipe,
    VatReturn,
    Withholding,
    Stamp,
    IncomeTax,
    Contributions,
    Conservation,
}

impl TaxDuty {
    pub const ALL: [TaxDuty; 8] = [TaxDuty::Vat, TaxDuty::Lipe, TaxDuty::VatReturn, TaxDuty::Withholding, TaxDuty::Stamp, TaxDuty::IncomeTax, TaxDuty::Contributions, TaxDuty::Conservation];

    pub fn code(self) -> &'static str {
        match self {
            TaxDuty::Vat => "iva",
            TaxDuty::Lipe => "lipe",
            TaxDuty::VatReturn => "dichiarazione-iva",
            TaxDuty::Withholding => "ritenute",
            TaxDuty::Stamp => "bollo",
            TaxDuty::IncomeTax => "redditi",
            TaxDuty::Contributions => "contributi",
            TaxDuty::Conservation => "conservazione",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TaxDuty::Vat => "Versamenti IVA e acconto di dicembre",
            TaxDuty::Lipe => "Comunicazioni delle liquidazioni IVA (LIPE)",
            TaxDuty::VatReturn => "Dichiarazione IVA annuale",
            TaxDuty::Withholding => "Ritenute sui compensi pagati, Certificazione Unica e 770",
            TaxDuty::Stamp => "Bollo delle fatture elettroniche",
            TaxDuty::IncomeTax => "Imposte sui redditi: saldo, acconti e dichiarazione",
            TaxDuty::Contributions => "Contributi INPS fissi di artigiani e commercianti",
            TaxDuty::Conservation => "Conservazione delle fatture elettroniche",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaxDeadline {
    /// Nome stabile, per ricordare il segno "fatto" (es. "iva-2026-m11").
    pub key: String,
    pub duty: TaxDuty,
    pub date: NaiveDate,
    pub title: String,
    pub detail: String,
    /// Importo calcolato dall'archivio, quando il periodo è chiuso.
    pub amount: Option<Decimal>,
    /// Il periodo è chiuso e non c'è niente da versare.
    pub nothing: bool,
    /// Segnata a mano o già registrata nel programma.
    pub done: bool,
    /// Il programma sa da sé che è fatta (F24, liquidazione, pacchetto consegnato).
    pub recorded: bool,
    /// Anno e mese da aprire nella finestra dei versamenti F24.
    pub f24: Option<(i32, u32)>,
}

impl TaxDeadline {
    pub fn open(&self) -> bool {
        !self.done && !self.nothing
    }
}

/// Scelte dell'utente.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DeadlineSettings {
    /// Gruppi accesi o spenti a mano; quelli che mancano seguono il regime.
    pub follow: BTreeMap<String, bool>,
    /// Scadenze segnate come fatte.
    pub done: BTreeSet<String>,
}

/// Da dove si leggono l'importo e il segno "fatto".
#[derive(Debug, Clone, PartialEq)]
enum Source {
    None,
    Period(Period),
    Advance(i32),
    /// Mese dei pagamenti.
    Withheld(i32, u32),
    Conservation(i32),
}

struct Rule {
    deadline: TaxDeadline,
    source: Source,
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap_or_default()
}

/// Scadenze a calendario che cadono nell'anno `y` (il bollo dipende dalle fatture emesse e si
/// aggiunge a parte). Le regole valgono dalle scadenze del 2026.
fn calendar_of(y: i32, regime: Regime, periodicity: Periodicity) -> Vec<Rule> {
    let mut out: Vec<Rule> = Vec::new();
    let mut add = |duty: TaxDuty, key: String, date: NaiveDate, title: String, detail: &str, source: Source| {
        out.push(Rule { deadline: TaxDeadline { key, duty, date, title, detail: detail.to_string(), amount: None, nothing: false, done: false, recorded: false, f24: None }, source });
    };
    if y < 2026 {
        return out;
    }
    if regime != Regime::Flat {
        let count = Period::new(y, 1, periodicity).count();
        for p in (1..=count).map(|i| Period::new(y - 1, i, periodicity)).chain((1..=count).map(|i| Period::new(y, i, periodicity))) {
            if p.payment_due().year() != y {
                continue;
            }
            let (key, title) = if !p.quarterly {
                (format!("iva-{}-m{:02}", p.year, p.index), format!("IVA di {}", p.label()))
            } else if p.index == 4 {
                (format!("iva-{}-t4", p.year), format!("Saldo IVA annuale {}", p.year))
            } else {
                (format!("iva-{}-t{}", p.year, p.index), format!("IVA del {}", p.label()))
            };
            add(TaxDuty::Vat, key, p.payment_due(), title, &format!("F24, codice tributo {}", p.f24_code()), Source::Period(p));
        }
        let code = if count == 4 { "6035" } else { "6013" };
        add(TaxDuty::Vat, format!("acconto-iva-{}", y), working_day(day(y, 12, 27)), format!("Acconto IVA {}", y), &format!("F24, codice tributo {}. Non si versa sotto 103,29 euro", code), Source::Advance(y));
        for (year, q) in [(y - 1, 4u32), (y, 1), (y, 2), (y, 3)] {
            let due = Period::new(year, q, Periodicity::Quarterly).lipe_due();
            let detail = if q == 4 { "File XML da Strumenti > Registri e liquidazione IVA. Si può fare anche con il quadro VP della dichiarazione IVA, inviandola entro lo stesso giorno" } else { "File XML da Strumenti > Registri e liquidazione IVA, da inviare dal portale Fatture e Corrispettivi" };
            add(TaxDuty::Lipe, format!("lipe-{}-t{}", year, q), due, format!("Comunicazione liquidazioni IVA, {}° trimestre {}", q, year), detail, Source::None);
        }
        add(TaxDuty::VatReturn, format!("dichiarazione-iva-{}", y - 1), working_day(day(y, 4, 30)), format!("Dichiarazione IVA {}", y - 1), "I dati dei quadri sono in Strumenti > Registri e liquidazione IVA, scheda Dichiarazione annuale", Source::None);
    }
    for m in 0..12u32 {
        // pagamenti di dicembre dell'anno prima e di gennaio-novembre
        let first = if m == 0 { day(y - 1, 12, 1) } else { day(y, m, 1) };
        add(TaxDuty::Withholding, format!("ritenute-{}-{:02}", first.year(), first.month()), sixteenth_after(first), format!("Ritenute sui compensi pagati a {}", openfatt_core::calendar::month_year(first)), &format!("F24, codice tributo {}", WITHHOLDING_TAX_CODE), Source::Withheld(first.year(), first.month()));
    }
    add(TaxDuty::Withholding, format!("cu-consegna-{}", y - 1), working_day(day(y, 3, 16)), format!("Certificazione Unica {}: consegna a chi ha ricevuto i compensi", y - 1), "Entro lo stesso giorno si inviano quelle del lavoro autonomo occasionale", Source::None);
    add(TaxDuty::Withholding, format!("cu-invio-{}", y - 1), working_day(day(y, 4, 30)), format!("Certificazione Unica {}: invio per professionisti e agenti", y - 1), "Compensi di lavoro autonomo abituale e provvigioni", Source::None);
    add(TaxDuty::Withholding, format!("770-{}", y - 1), working_day(day(y, 10, 31)), format!("Modello 770, ritenute del {}", y - 1), "Dichiarazione dei sostituti d'imposta", Source::None);
    let tax = if regime == Regime::Flat { "Imposta sostitutiva del regime forfettario" } else { "Imposte sui redditi" };
    add(TaxDuty::IncomeTax, format!("redditi-saldo-{}", y - 1), working_day(day(y, 6, 30)), format!("{}: saldo {} e primo acconto {}", tax, y - 1, y), "Trenta giorni in più con lo 0,40%. Chi è iscritto alla Camera di commercio versa anche il diritto annuale", Source::None);
    add(TaxDuty::IncomeTax, format!("redditi-acconto-{}", y), working_day(day(y, 11, 30)), format!("{}: secondo acconto {}", tax, y), "F24", Source::None);
    add(TaxDuty::IncomeTax, format!("dichiarazione-redditi-{}", y - 1), working_day(day(y, 10, 31)), format!("Dichiarazione dei redditi {}", y - 1), "Invio telematico", Source::None);
    for (n, year, due) in [(4, y - 1, day(y, 2, 16)), (1, y, day(y, 5, 16)), (2, y, day(y, 8, 20)), (3, y, day(y, 11, 16))] {
        add(TaxDuty::Contributions, format!("inps-{}-{}", year, n), payment_day(due), format!("Contributi INPS {}, {}ª rata", year, n), "Quota fissa sul minimale di artigiani e commercianti: F24 dal cassetto previdenziale", Source::None);
    }
    add(TaxDuty::Conservation, format!("conservazione-{}", y - 2), working_day(day(y, 1, 31)), format!("Conservazione delle fatture elettroniche {}", y - 2), "Tre mesi dal termine della dichiarazione dei redditi. Chi ha aderito al servizio gratuito dell'Agenzia delle Entrate non deve fare altro", Source::Conservation(y - 2));
    out
}

/// "1° trimestre", "1° e 2° trimestre", "1°, 2° e 3° trimestre".
fn quarters_text(q: &[u32]) -> String {
    let names: Vec<String> = q.iter().map(|n| format!("{}°", n)).collect();
    match names.split_last() {
        Some((last, [])) => format!("{} trimestre", last),
        Some((last, first)) => format!("{} e {} trimestre", first.join(", "), last),
        None => String::new(),
    }
}

impl Store {
    pub fn deadline_settings(&self) -> Result<DeadlineSettings> {
        self.get_setting("tax_deadlines")
    }

    pub fn set_deadline_settings(&self, s: &DeadlineSettings) -> Result<()> {
        self.set_setting("tax_deadlines", s)
    }

    /// Segna una scadenza come fatta, o la riapre.
    pub fn mark_deadline(&self, key: &str, done: bool) -> Result<()> {
        let mut s = self.deadline_settings()?;
        if done {
            s.done.insert(key.to_string());
        } else {
            s.done.remove(key);
        }
        self.set_deadline_settings(&s)
    }

    /// Gruppi seguiti: quelli scelti a mano, per gli altri quello che di solito serve al
    /// regime dell'azienda.
    pub fn followed_duties(&self, today: NaiveDate) -> Result<Vec<(TaxDuty, bool)>> {
        let s = self.deadline_settings()?;
        let regime = self.regime();
        TaxDuty::ALL
            .into_iter()
            .map(|d| {
                let automatic = match d {
                    // un forfettario ha solo l'IVA degli acquisti in reverse charge, quando c'è
                    TaxDuty::Vat => true,
                    TaxDuty::Lipe | TaxDuty::VatReturn => regime != Regime::Flat,
                    TaxDuty::Withholding => match s.follow.get(d.code()) {
                        Some(on) => *on,
                        None => self.pays_withheld_fees(today.year())?,
                    },
                    TaxDuty::Stamp | TaxDuty::IncomeTax | TaxDuty::Conservation => true,
                    TaxDuty::Contributions => false,
                };
                Ok((d, s.follow.get(d.code()).copied().unwrap_or(automatic)))
            })
            .collect()
    }

    /// L'azienda ha acquisti con ritenuta, quest'anno o l'anno prima.
    fn pays_withheld_fees(&self, year: i32) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM documents WHERE kind IN ('FAQ', 'NCF') AND date >= ?1 AND json_array_length(data, '$.withholdings') > 0)",
            [format!("{}-01-01", year - 1)],
            |r| r.get(0),
        )?)
    }

    /// Scadenze fiscali con la data fra `from` e `to`, in ordine.
    pub fn tax_deadlines(&self, from: NaiveDate, to: NaiveDate, today: NaiveDate) -> Result<Vec<TaxDeadline>> {
        let on: BTreeSet<TaxDuty> = self.followed_duties(today)?.into_iter().filter(|(_, on)| *on).map(|(d, _)| d).collect();
        let settings = self.deadline_settings()?;
        let periodicity = self.vat_settings()?.periodicity;
        let regime = self.regime();
        let inside = |d: NaiveDate| d >= from && d <= to;
        let mut paid: Vec<F24Payment> = Vec::new();
        for y in from.year() - 1..=to.year() + 1 {
            paid.extend(self.f24_payments(y)?);
        }
        let has_paid = |code: &str, year: i32, period: &str| paid.iter().flat_map(|p| &p.items).any(|i| i.code == code && i.year == year && (period.is_empty() || i.period == period));
        let mut fees: BTreeMap<i32, Vec<WithholdingRow>> = BTreeMap::new();
        let mut out = Vec::new();
        for y in from.year()..=to.year() {
            for r in calendar_of(y, regime, periodicity) {
                let mut d = r.deadline;
                if !inside(d.date) || !on.contains(&d.duty) {
                    continue;
                }
                match r.source {
                    Source::None => {}
                    Source::Period(p) => {
                        d.f24 = Some((p.year, p.last().month()));
                        d.recorded = self.vat_inputs(p)?.paid_on.is_some() || has_paid(p.f24_code(), p.year, "");
                        if p.last() < today && !d.recorded {
                            if let Some((_, l)) = self.vat_liquidations(p.year, p.index)?.pop() {
                                let due = if l.annual { l.annual_balance() } else if l.pay_now { l.to_pay } else { Decimal::ZERO };
                                d.nothing = due <= Decimal::ZERO;
                                d.amount = (!d.nothing).then_some(due);
                                if d.nothing {
                                    d.detail = match (l.to_pay > Decimal::ZERO, l.annual) {
                                        (true, true) => "Il saldo annuale non supera 10,33 euro: non si versa".into(),
                                        (true, false) => "Il debito non supera la soglia e passa al periodo dopo".into(),
                                        (false, _) => "Liquidazione a credito o a zero: niente da versare".into(),
                                    };
                                }
                            }
                        }
                    }
                    Source::Advance(year) => {
                        let last = Period::new(year, Period::new(year, 1, periodicity).count(), periodicity);
                        d.recorded = has_paid("6013", year, "") || has_paid("6035", year, "");
                        d.amount = Some(self.vat_inputs(last)?.advance).filter(|a| *a > Decimal::ZERO);
                    }
                    Source::Withheld(year, month) => {
                        if let std::collections::btree_map::Entry::Vacant(e) = fees.entry(year) {
                            e.insert(self.withholding_rows(year, true)?);
                        }
                        let amount: Decimal = fees[&year]
                            .iter()
                            .filter(|w| w.paid_on.is_some_and(|p| (p.year(), p.month()) == (year, month)) && matches!(w.kind.as_str(), "RT01" | "RT02"))
                            .map(|w| w.amount)
                            .sum();
                        // un mese senza compensi pagati non ha niente da versare: non compare
                        if amount <= Decimal::ZERO {
                            continue;
                        }
                        d.amount = Some(round2(amount));
                        d.f24 = Some((year, month));
                        d.recorded = has_paid(WITHHOLDING_TAX_CODE, year, &format!("{:04}", month));
                    }
                    Source::Conservation(year) => {
                        let any: bool = self.conn().query_row("SELECT EXISTS(SELECT 1 FROM einvoices WHERE substr(doc_date, 1, 4) = ?1)", [year.to_string()], |r| r.get(0))?;
                        if !any {
                            continue;
                        }
                        d.recorded = self.conservation_records()?.iter().any(|c| c.year == year && c.status == "CONSEGNATO");
                    }
                }
                out.push(d);
            }
            if on.contains(&TaxDuty::Vat) {
                for q in self.flat_vat(y - 1)?.into_iter().chain(self.flat_vat(y)?) {
                    if q.due().year() != y || !inside(q.due()) || q.tax <= Decimal::ZERO {
                        continue;
                    }
                    out.push(TaxDeadline {
                        key: format!("iva-acquisti-{}-t{}", q.year, q.quarter),
                        duty: TaxDuty::Vat,
                        date: q.due(),
                        title: format!("IVA degli acquisti in reverse charge, {}", q.label()),
                        detail: format!("F24, codice tributo {} (da confermare con il commercialista)", q.f24_code()),
                        amount: (q.last() < today).then_some(q.tax),
                        nothing: false,
                        done: false,
                        recorded: q.paid_on.is_some(),
                        f24: Some((q.year, q.last().month())),
                    });
                }
            }
            if on.contains(&TaxDuty::Stamp) {
                for year in [y - 1, y] {
                    // il bollo dell'anno si versa fra fine maggio e la fine di febbraio dopo
                    let (first, last) = (day(year, 5, 1), day(year + 1, 3, 10));
                    if to < first || from > last {
                        continue;
                    }
                    let q = self.stamp_duty_quarters(year)?;
                    for (month, due, quarters) in stamp_schedule(year, &q) {
                        if due.year() != y || !inside(due) {
                            continue;
                        }
                        let codes: Vec<&str> = quarters.iter().map(|n| stamp_tax_code(*n)).collect();
                        let closed = openfatt_core::vat::Period::new(year, month / 3, Periodicity::Quarterly).last() < today;
                        out.push(TaxDeadline {
                            key: format!("bollo-{}-{:02}", year, month),
                            duty: TaxDuty::Stamp,
                            date: due,
                            title: format!("Bollo fatture elettroniche, {} {}", quarters_text(&quarters), year),
                            detail: format!("F24, codic{} tributo {}, o addebito in conto dal portale Fatture e Corrispettivi", if codes.len() == 1 { "e" } else { "i" }, codes.join(", ")),
                            amount: closed.then(|| quarters.iter().map(|n| q[*n as usize - 1].amount).sum()),
                            nothing: false,
                            done: false,
                            recorded: codes.iter().all(|c| has_paid(c, year, "")),
                            f24: Some((year, month)),
                        });
                    }
                }
            }
        }
        // chi non vede la contabilità vede le date, non gli importi
        let amounts = self.logged_user().is_none_or(|u| u.can_read(Area::Accounting));
        for d in &mut out {
            d.done = d.recorded || settings.done.contains(&d.key);
            if !amounts {
                d.amount = None;
            }
        }
        out.sort_by(|a, b| a.date.cmp(&b.date).then(a.duty.cmp(&b.duty)).then_with(|| a.key.cmp(&b.key)));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EInvoiceStatus, F24Item};
    use openfatt_core::dec;
    use openfatt_core::model::*;

    fn rules(y: i32, regime: Regime, p: Periodicity) -> Vec<(NaiveDate, String)> {
        let mut v: Vec<_> = calendar_of(y, regime, p).into_iter().map(|r| (r.deadline.date, r.deadline.key)).collect();
        v.sort();
        v
    }

    /// Le date del 2027 con sabati, domeniche, festivi e la pausa d'agosto.
    #[test]
    fn calendario_2027() {
        let r = rules(2027, Regime::Ordinary, Periodicity::Monthly);
        let of = |key: &str| r.iter().find(|x| x.1 == key).unwrap_or_else(|| panic!("{} non c'è", key)).0;
        let vat: Vec<NaiveDate> = r.iter().filter(|x| x.1.starts_with("iva-")).map(|x| x.0).collect();
        assert_eq!(vat, [(1, 18), (2, 16), (3, 16), (4, 16), (5, 17), (6, 16), (7, 16), (8, 20), (9, 16), (10, 18), (11, 16), (12, 16)].map(|(m, d)| day(2027, m, d)));
        assert_eq!((of("iva-2026-m12"), of("acconto-iva-2027")), (day(2027, 1, 18), day(2027, 12, 27)));
        assert_eq!([of("lipe-2026-t4"), of("lipe-2027-t1"), of("lipe-2027-t2"), of("lipe-2027-t3")], [day(2027, 3, 1), day(2027, 5, 31), day(2027, 9, 30), day(2027, 11, 30)]);
        assert_eq!([of("dichiarazione-iva-2026"), of("cu-consegna-2026"), of("cu-invio-2026")], [day(2027, 4, 30), day(2027, 3, 16), day(2027, 4, 30)]);
        // 31 ottobre domenica e 1° novembre festivo
        assert_eq!([of("dichiarazione-redditi-2026"), of("770-2026")], [day(2027, 11, 2); 2]);
        assert_eq!([of("redditi-saldo-2026"), of("redditi-acconto-2027")], [day(2027, 6, 30), day(2027, 11, 30)]);
        assert_eq!([of("inps-2026-4"), of("inps-2027-1"), of("inps-2027-2"), of("inps-2027-3")], [day(2027, 2, 16), day(2027, 5, 17), day(2027, 8, 20), day(2027, 11, 16)]);
        assert_eq!(of("conservazione-2025"), day(2027, 2, 1));
        // chi liquida ogni trimestre: tre versamenti più il saldo di marzo
        let q = rules(2027, Regime::Ordinary, Periodicity::Quarterly);
        let vat: Vec<(NaiveDate, &str)> = q.iter().filter(|x| x.1.starts_with("iva-")).map(|x| (x.0, x.1.as_str())).collect();
        assert_eq!(vat, [(day(2027, 3, 16), "iva-2026-t4"), (day(2027, 5, 17), "iva-2027-t1"), (day(2027, 8, 20), "iva-2027-t2"), (day(2027, 11, 16), "iva-2027-t3")]);
        // un forfettario non ha IVA, comunicazioni e dichiarazione IVA
        let f = rules(2027, Regime::Flat, Periodicity::Monthly);
        assert!(!f.iter().any(|x| x.1.contains("iva") || x.1.contains("lipe")) && f.iter().any(|x| x.1 == "redditi-saldo-2026"));
        // le chiavi sono tutte diverse, anche a cavallo di due anni
        let all: Vec<String> = [2026, 2027, 2028].iter().flat_map(|y| rules(*y, Regime::Ordinary, Periodicity::Monthly)).map(|x| x.1).collect();
        assert_eq!(all.len(), all.iter().collect::<BTreeSet<_>>().len());
    }

    #[test]
    fn importi_e_segni_dall_archivio() {
        let s = Store::open_in_memory().unwrap();
        s.set_company(&Company { name: "Prova".into(), vat_number: "01234567890".into(), regime_fiscale: "RF01".into(), address: "Via A 1".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), ..Default::default() }).unwrap();
        let v = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let c = s.save_party(&Party { name: "Cliente".into(), role: PartyRole::Both, vat_number: "12345678903".into(), address: "Via B 2".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), ..Default::default() }).unwrap();
        let d = Document { date: day(2026, 11, 10), party_id: Some(c.id), party: c.clone(), lines: vec![DocLine { description: "Merce".into(), qty: Decimal::ONE, unit_price: dec!(1000), vat: v.clone(), ..Default::default() }], ..Document::new(DocKind::Invoice) };
        s.issue_document(s.save_document(&d).unwrap().id).unwrap();
        let today = day(2026, 12, 5);
        let list = |s: &Store| s.tax_deadlines(day(2026, 12, 1), day(2027, 3, 31), today).unwrap();
        let find = |l: &[TaxDeadline], key: &str| l.iter().find(|x| x.key == key).cloned().unwrap_or_else(|| panic!("{} non c'è: {:?}", key, l.iter().map(|x| x.key.clone()).collect::<Vec<_>>()));
        let l = list(&s);
        // novembre è chiuso: importo noto; dicembre non ancora
        let nov = find(&l, "iva-2026-m11");
        assert_eq!((nov.date, nov.amount, nov.open(), nov.f24), (day(2026, 12, 16), Some(dec!(220.00)), true, Some((2026, 11))));
        assert_eq!((find(&l, "iva-2026-m12").amount, find(&l, "acconto-iva-2026").date), (None, day(2026, 12, 28)));
        // niente ritenute, bolli e fatture elettroniche in archivio: non compaiono
        assert!(!l.iter().any(|x| matches!(x.duty, TaxDuty::Withholding | TaxDuty::Stamp | TaxDuty::Conservation | TaxDuty::Contributions)), "{:?}", l);
        // l'F24 registrato chiude la scadenza da solo, il segno a mano chiude le altre
        s.record_f24(day(2026, 12, 16), "Banca", &[F24Item { code: "6011".into(), label: "IVA novembre".into(), period: String::new(), year: 2026, amount: dec!(220) }]).unwrap();
        s.mark_deadline("lipe-2026-t4", true).unwrap();
        let l = list(&s);
        assert!(find(&l, "iva-2026-m11").recorded && find(&l, "lipe-2026-t4").done && !find(&l, "lipe-2026-t4").recorded);
        s.mark_deadline("lipe-2026-t4", false).unwrap();
        assert!(find(&list(&s), "lipe-2026-t4").open());
        // compenso di un professionista pagato a dicembre: ritenuta il 18 gennaio e Certificazione Unica
        let fee = Document { date: day(2026, 12, 1), party_id: Some(c.id), party: c.clone(), external_number: "7".into(), lines: vec![DocLine { description: "Consulenza".into(), qty: Decimal::ONE, unit_price: dec!(500), vat: v.clone(), withholding: true, ..Default::default() }], withholdings: vec![Withholding::default()], ..Document::new(DocKind::PurchaseInvoice) };
        let fee = s.issue_document(s.save_document(&fee).unwrap().id).unwrap();
        let due = s.dues_of_document(fee.id).unwrap()[0].clone();
        s.register_payment(&crate::NewPayment { date: day(2026, 12, 3), mp_code: "MP05".into(), account: "Banca".into(), reference: String::new(), notes: String::new(), allocations: vec![crate::Allocation { due_id: due.id, amount: due.residual(), writeoff: false }] }).unwrap();
        let l = list(&s);
        assert_eq!((find(&l, "ritenute-2026-12").amount, find(&l, "ritenute-2026-12").date), (Some(dec!(100.00)), day(2027, 1, 18)));
        assert_eq!(find(&l, "cu-consegna-2026").date, day(2027, 3, 16));
        assert!(!l.iter().any(|x| x.key == "ritenute-2027-01"), "un mese senza compensi pagati non compare");
        // scelte a mano
        let mut set = s.deadline_settings().unwrap();
        set.follow.insert("contributi".into(), true);
        set.follow.insert("iva".into(), false);
        s.set_deadline_settings(&set).unwrap();
        let l = list(&s);
        assert!(l.iter().any(|x| x.key == "inps-2026-4") && !l.iter().any(|x| x.duty == TaxDuty::Vat));
    }

    /// Bollo del quarto trimestre e conservazione dell'anno prima, da fatture elettroniche in archivio.
    #[test]
    fn bollo_e_conservazione() {
        let s = Store::open_in_memory().unwrap();
        let add = |date: &str, status: EInvoiceStatus, n: i64| {
            let xml = "<x><DatiBollo><BolloVirtuale>SI</BolloVirtuale><ImportoBollo>2.00</ImportoBollo></DatiBollo></x>";
            s.conn().execute("INSERT INTO einvoices(direction, file_name, doc_type, doc_number, doc_date, party_name, total, status, xml, hash, created_at) VALUES ('OUT', ?1, 'TD01', ?2, ?3, 'X', '100', ?4, ?5, ?1, ?3)", rusqlite::params![format!("f{}.xml", n), n.to_string(), date, status.code(), xml.as_bytes()]).unwrap();
        };
        for (i, date) in ["2026-10-05", "2026-11-05", "2026-12-05", "2025-06-01"].iter().enumerate() {
            add(date, EInvoiceStatus::Delivered, i as i64);
        }
        add("2026-12-06", EInvoiceStatus::Rejected, 9);
        let l = s.tax_deadlines(day(2027, 1, 1), day(2027, 3, 31), day(2027, 1, 10)).unwrap();
        let b = l.iter().find(|x| x.duty == TaxDuty::Stamp).unwrap();
        assert_eq!((b.key.as_str(), b.date, b.amount, b.title.as_str()), ("bollo-2026-12", day(2027, 3, 1), Some(dec!(6.00)), "Bollo fatture elettroniche, 4° trimestre 2026"));
        assert!(l.iter().any(|x| x.key == "conservazione-2025" && x.open()));
        // a trimestre non ancora chiuso l'importo non si dice
        let l = s.tax_deadlines(day(2027, 1, 1), day(2027, 3, 31), day(2026, 12, 20)).unwrap();
        assert_eq!(l.iter().find(|x| x.duty == TaxDuty::Stamp).unwrap().amount, None);
        assert_eq!(quarters_text(&[1, 2, 3]), "1°, 2° e 3° trimestre");
        assert_eq!(quarters_text(&[1, 2]), "1° e 2° trimestre");
    }
}
