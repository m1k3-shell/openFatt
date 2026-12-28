//! Gli archivi scritti dalla versione pubblicata devono dare gli stessi conti con quella nuova.
//! Questo programma si compila con tutte e due (vedi `confronta-versioni.ps1`) e usa quindi solo
//! funzioni che esistono in entrambe.
//!
//! - `crea <archivio>`: scrive un archivio con circa 900 documenti casuali ma ripetibili
//!   (`SEME`), del regime `REGIME`, con l'IVA ogni trimestre se `TRIMESTRI=1`;
//! - `leggi <archivio>`: stampa documenti, fatture XML, registri, liquidazioni, scadenze,
//!   giacenze, statistiche e provvigioni, una riga per dato;
//! - `differenze <vecchia.txt> <nuova.txt>...`: righe diverse, contate per tipo, con un esempio.
use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, Duration, NaiveDate};
use openfatt_core::calc;
use openfatt_core::model::*;
use openfatt_core::vat::{Period, Periodicity, Register};
use openfatt_store::*;
use rust_decimal::Decimal;

/// Generatore ripetibile (non serve altro che ottenere gli stessi numeri nelle due versioni).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        let i = self.below(v.len() as u64) as usize;
        &v[i]
    }
    fn money(&mut self, max_cents: u64, scale: u32) -> Decimal {
        Decimal::new(self.below(max_cents) as i64 + 1, scale)
    }
}

fn var(name: &str, otherwise: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| otherwise.into())
}

fn seed() -> u64 {
    var("SEME", "1").parse::<u64>().unwrap().wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1
}

fn d(n: i64, s: u32) -> Decimal {
    Decimal::new(n, s)
}

fn day(rng: &mut Rng) -> NaiveDate {
    NaiveDate::from_ymd_opt(2025, 7, 1).unwrap() + Duration::days(rng.below(530) as i64)
}

fn setup(s: &Store) -> (Vec<Party>, Vec<Party>, Vec<Product>, Vec<VatCode>, Vec<PaymentMethod>, Vec<Agent>) {
    s.set_company(&Company {
        name: "Prova Confronto S.r.l.".into(),
        vat_number: "12345678903".into(),
        tax_code: "12345678903".into(),
        regime_fiscale: var("REGIME", "RF01"),
        address: "Via delle Prove".into(),
        civic: "1".into(),
        zip: "38122".into(),
        city: "Trento".into(),
        province: "TN".into(),
        iban: "IT60X0542811101000000123456".into(),
        ..Default::default()
    })
    .unwrap();
    s.set_vat_settings(&VatSettings { periodicity: if var("TRIMESTRI", "") == "1" { Periodicity::Quarterly } else { Periodicity::Monthly }, prev_year_credit: d(12345, 2), ..Default::default() }).unwrap();
    let vats: Vec<VatCode> = s.vat_codes().unwrap();
    let pays = s.payment_methods().unwrap();
    let mut agents = Vec::new();
    for (name, rate) in [("Marco Bassi", 8), ("Lucia Neri", 5)] {
        agents.push(s.save_agent(&Agent { name: name.into(), rate: d(rate, 0), active: true, ..Default::default() }).unwrap());
    }
    let vat_numbers = ["01234567897", "00743110157", "07643520567", "02313821007", "00488410010", "00159560366", "03740811207"];
    let mut customers = Vec::new();
    let mut suppliers = Vec::new();
    for (i, v) in vat_numbers.iter().enumerate() {
        let p = Party {
            name: format!("Cliente {} S.r.l.", i + 1),
            role: PartyRole::Customer,
            vat_country: "IT".into(),
            vat_number: v.to_string(),
            tax_code: v.to_string(),
            address: "Via Roma".into(),
            civic: format!("{}", i + 1),
            zip: "38122".into(),
            city: "Trento".into(),
            province: "TN".into(),
            country: "IT".into(),
            sdi_code: "ABCDEF1".into(),
            default_payment_id: pays.get(i % pays.len()).map(|p| p.id),
            agent_id: if i % 3 == 0 { Some(agents[i % 2].id) } else { None },
            default_discount: if i == 2 { "5+2".into() } else { String::new() },
            ..Default::default()
        };
        customers.push(s.save_party(&p).unwrap());
    }
    // un privato, un cliente UE, uno extra UE, un ente pubblico
    customers.push(
        s.save_party(&Party {
            name: "Mario Bianchi".into(),
            first_name: "Mario".into(),
            last_name: "Bianchi".into(),
            tax_code: "BNCMRA80A01L378B".into(),
            address: "Via Verdi 3".into(),
            zip: "38122".into(),
            city: "Trento".into(),
            province: "TN".into(),
            country: "IT".into(),
            ..Default::default()
        })
        .unwrap(),
    );
    customers.push(
        s.save_party(&Party { name: "Muster GmbH".into(), vat_country: "DE".into(), vat_number: "129273398".into(), address: "Hauptstrasse 1".into(), zip: "80331".into(), city: "Muenchen".into(), country: "DE".into(), ..Default::default() }).unwrap(),
    );
    customers.push(
        s.save_party(&Party { name: "Swiss Test AG".into(), vat_country: "CH".into(), vat_number: "123456788".into(), address: "Bahnhofstrasse 1".into(), zip: "8001".into(), city: "Zurigo".into(), country: "CH".into(), ..Default::default() }).unwrap(),
    );
    customers.push(
        s.save_party(&Party {
            name: "Comune di Prova".into(),
            vat_country: "IT".into(),
            vat_number: "00337460224".into(),
            tax_code: "00337460224".into(),
            address: "Piazza Uno 1".into(),
            zip: "38122".into(),
            city: "Trento".into(),
            province: "TN".into(),
            country: "IT".into(),
            is_pa: true,
            sdi_code: "UF1234".into(),
            ..Default::default()
        })
        .unwrap(),
    );
    for (i, v) in ["01114601006", "00905811006", "12086540155"].iter().enumerate() {
        suppliers.push(
            s.save_party(&Party {
                name: format!("Fornitore {} S.p.A.", i + 1),
                role: PartyRole::Supplier,
                vat_country: "IT".into(),
                vat_number: v.to_string(),
                tax_code: v.to_string(),
                address: "Via Milano".into(),
                civic: "9".into(),
                zip: "20121".into(),
                city: "Milano".into(),
                province: "MI".into(),
                country: "IT".into(),
                default_payment_id: pays.get(i % pays.len()).map(|p| p.id),
                ..Default::default()
            })
            .unwrap(),
        );
    }
    let mut rng = Rng(0x5eed_1234_5678_9abc ^ seed());
    let mut products = Vec::new();
    for i in 0..40 {
        let vat = &vats[i % vats.len()];
        let p = Product {
            code: format!("ART{:03}", i + 1),
            description: format!("Articolo di prova {}", i + 1),
            unit: if i % 5 == 0 { "kg".into() } else { "pz".into() },
            category: ["Mobili", "Ferramenta", "Servizi"][i % 3].into(),
            price: rng.money(500_000, 2),
            cost: rng.money(200_000, 2),
            vat_id: Some(vat.id),
            is_service: i % 11 == 0,
            manage_stock: i % 11 != 0,
            min_stock: if i % 4 == 0 { d(5, 0) } else { Decimal::ZERO },
            eco_fee: if i % 13 == 0 { d(35, 2) } else { Decimal::ZERO },
            eco_label: if i % 13 == 0 { "Contributo RAEE".into() } else { String::new() },
            active: true,
            ..Default::default()
        };
        products.push(s.save_product(&p).unwrap());
    }
    (customers, suppliers, products, vats, pays, agents)
}

fn line(rng: &mut Rng, products: &[Product], vats: &[VatCode], gross: bool, only_common: bool) -> DocLine {
    if rng.chance(4) {
        return DocLine { kind: LineKind::Text, description: "Nota: consegna al piano".into(), ..Default::default() };
    }
    let p = rng.pick(products).clone();
    let common: Vec<&VatCode> = vats.iter().filter(|v| v.natura.is_none()).collect();
    let vat: VatCode = if only_common || rng.chance(80) { (*rng.pick(&common)).clone() } else { rng.pick(vats).clone() };
    let price = match rng.below(4) {
        0 => p.price,
        1 => rng.money(90_000, 2),
        2 => rng.money(9_000_000, 4),
        _ => rng.money(3_000, 1),
    };
    let price = if gross { (price * (Decimal::ONE + vat.rate / Decimal::ONE_HUNDRED)).round_dp(2) } else { price };
    let qty = match rng.below(4) {
        0 => Decimal::from(rng.below(20) + 1),
        1 => rng.money(3_000, 2),
        2 => rng.money(9_999, 3),
        _ => Decimal::ONE,
    };
    DocLine {
        product_id: if rng.chance(85) { Some(p.id) } else { None },
        code: p.code.clone(),
        description: p.description.clone(),
        unit: p.unit.clone(),
        qty,
        unit_price: price,
        discounts: ["", "", "", "10", "5+3", "33.33", "50"][rng.below(7) as usize].into(),
        vat: VatRef::from_code(&vat),
        unit_cost: p.cost,
        withholding: true,
        pension_fund: true,
        eco_fee: p.eco_fee,
        eco_label: p.eco_label.clone(),
        ..Default::default()
    }
}

fn create(path: &str) {
    let s = Store::open(path).unwrap();
    let (customers, suppliers, products, vats, pays, agents) = setup(&s);
    let mut rng = Rng(0x1357_9bdf_2468_ace1 ^ seed());
    // giacenze iniziali
    for p in products.iter().filter(|p| p.manage_stock) {
        s.add_manual_stock_move(&StockMove { product_id: p.id, date: NaiveDate::from_ymd_opt(2025, 7, 1).unwrap(), qty: Decimal::from(rng.below(300) + 50), ..Default::default() }).unwrap();
    }
    let mut dates: Vec<NaiveDate> = (0..900).map(|_| day(&mut rng)).collect();
    dates.sort();
    let mut errors = 0;
    let mut quotes = Vec::new();
    let mut ddts = Vec::new();
    for (n, date) in dates.iter().enumerate() {
        let kind = match rng.below(100) {
            0..=44 => DocKind::Invoice,
            45..=49 => DocKind::AccompanyingInvoice,
            50..=56 => DocKind::CreditNote,
            57..=58 => DocKind::DebitNote,
            59..=62 => DocKind::Fee,
            63..=65 => DocKind::DownPaymentInvoice,
            66..=70 => DocKind::Quote,
            71..=78 => DocKind::DeliveryNote,
            79..=90 => DocKind::PurchaseInvoice,
            91..=92 => DocKind::PurchaseCreditNote,
            93..=94 => DocKind::Proforma,
            _ => DocKind::RetailSale,
        };
        let purchase = matches!(kind, DocKind::PurchaseInvoice | DocKind::PurchaseCreditNote);
        let party = if purchase { rng.pick(&suppliers).clone() } else { rng.pick(&customers).clone() };
        let mut doc = Document::new(kind);
        doc.date = *date;
        doc.year = date.year();
        doc.prices_include_vat = kind == DocKind::RetailSale || (!purchase && rng.chance(25));
        let lines = 1 + rng.below(6);
        for _ in 0..lines {
            let l = line(&mut rng, &products, &vats, doc.prices_include_vat, kind == DocKind::RetailSale);
            doc.lines.push(l);
        }
        if doc.lines.iter().all(|l| l.kind == LineKind::Text) {
            doc.lines.push(DocLine { description: "Lavorazione".into(), qty: Decimal::ONE, unit_price: d(10000, 2), vat: VatRef::from_code(&vats[0]), ..Default::default() });
        }
        if kind == DocKind::RetailSale {
            let total = calc::compute(&{
                let mut c = doc.clone();
                c.stamp.mode = StampMode::No;
                c
            })
            .unwrap()
            .total;
            let method = *rng.pick(&[RetailPayMethod::Cash, RetailPayMethod::Electronic]);
            doc.retail = Some(RetailInfo { payments: vec![RetailPayment { method, amount: total }], ..Default::default() });
            match s.record_retail_sale(&doc, "Cassa", "Banca") {
                Ok(saved) => {
                    if rng.chance(90) {
                        s.set_retail_outcome(saved.id, RtStatus::Printed, "99MEX000001", "0001", &format!("{:04}", n), "ok").unwrap();
                    }
                }
                Err(e) => {
                    errors += 1;
                    println!("vendita {} non registrata: {}", n, e);
                }
            }
            continue;
        }
        doc.party_id = Some(party.id);
        doc.party = party.clone();
        doc.payment_id = party.default_payment_id.or(pays.first().map(|p| p.id));
        doc.agent_id = party.agent_id;
        doc.commission_rate = party.agent_id.and_then(|a| agents.iter().find(|x| x.id == a)).map(|a| a.rate);
        if rng.chance(20) {
            doc.discount = ["5", "3+2", "12.5"][rng.below(3) as usize].into();
        }
        if kind == DocKind::Fee || rng.chance(6) {
            if rng.chance(50) {
                doc.pension_fund = Some(PensionFund::default());
            }
            doc.withholdings = vec![Withholding::default()];
        }
        if party.is_pa {
            doc.vat_liability = "S".into();
        } else if rng.chance(6) {
            doc.vat_liability = "D".into();
        }
        if rng.chance(20) {
            doc.stamp.charge_to_customer = true;
        }
        if rng.chance(6) && !purchase {
            doc.currency = "USD".into();
            doc.exchange_rate = d(10855, 4);
        }
        if rng.chance(10) {
            doc.project = "Cantiere Nord".into();
        }
        if purchase {
            doc.external_number = format!("{}/{}", n, date.year());
        }
        match s.save_document(&doc).and_then(|x| if rng.chance(94) { s.issue_document(x.id) } else { Ok(x) }) {
            Ok(saved) => {
                match kind {
                    DocKind::Quote => quotes.push(saved.id),
                    DocKind::DeliveryNote if saved.status == DocStatus::Issued => ddts.push((saved.id, saved.date)),
                    _ => {}
                }
                // incassi e pagamenti
                if rng.chance(45) {
                    for due in s.dues_of_document(saved.id).unwrap() {
                        if due.residual() > Decimal::ZERO && rng.chance(70) {
                            let part = if rng.chance(20) { (due.residual() / Decimal::from(2)).round_dp(2) } else { due.residual() };
                            let when = due.date + Duration::days(rng.below(20) as i64);
                            let r = s.register_payment(&NewPayment {
                                date: when,
                                mp_code: "MP05".into(),
                                account: "Banca".into(),
                                reference: String::new(),
                                notes: String::new(),
                                allocations: vec![Allocation { due_id: due.id, amount: part, writeoff: false }],
                            });
                            if let Err(e) = r {
                                println!("incasso {}: {}", saved.id, e);
                                errors += 1;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                errors += 1;
                println!("documento {} ({}) non salvato: {}", n, kind.label(), e);
            }
        }
    }
    // fatture dai preventivi e dai DDT
    for q in quotes.iter().take(20) {
        match s.transform(&[*q], DocKind::Invoice) {
            Ok(x) => {
                if let Err(e) = s.issue_document(x.id) {
                    println!("fattura dal preventivo {}: {}", q, e);
                }
            }
            Err(e) => println!("preventivo {}: {}", q, e),
        }
    }
    let ids: Vec<i64> = ddts.iter().map(|x| x.0).collect();
    match s.deferred_invoices(&ids, NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(), true) {
        Ok(r) => println!("differite: {:?}", r),
        Err(e) => println!("differite: {}", e),
    }
    // provvigioni liquidate su un periodo
    for a in &agents {
        let r = s.settle_commissions(a.id, NaiveDate::from_ymd_opt(2025, 7, 1).unwrap(), NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(), NaiveDate::from_ymd_opt(2026, 12, 20).unwrap());
        println!("provvigioni {}: {:?}", a.name, r.map(|x| format!("{:?}", x).replace(&x.created_at, "")).map_err(|e| e.to_string()));
    }
    println!("creato con {} errori", errors);
}

fn read(path: &str) {
    let s = Store::open(path).unwrap();
    let company = s.company().unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
    let list = s.documents(&DocFilter::default()).unwrap();
    println!("documenti {}", list.len());
    let mut ids: Vec<i64> = list.iter().map(|x| x.id).collect();
    ids.sort();
    let mut list = list;
    list.sort_by_key(|x| x.id);
    for x in &list {
        println!("elenco {} {} {} {:?} totale {} pagato", x.id, x.date, x.kind.code(), x.status, x.total);
    }
    for id in &ids {
        let doc = s.document(*id).unwrap();
        let t = match calc::compute(&doc) {
            Ok(t) => t,
            Err(e) => {
                println!("doc {} errore {}", id, e.0);
                continue;
            }
        };
        println!(
            "doc {} ivato {} {} {} n. {} totale {} imponibile {} imposta {} netto {} ritenute {} bollo {:?} cassa {:?} avvisi {:?}",
            id,
            doc.prices_include_vat,
            doc.kind.code(),
            doc.date,
            doc.number_label(),
            t.total,
            t.taxable,
            t.tax,
            t.net_to_pay,
            t.withholding_total,
            t.stamp,
            t.pension_fund.as_ref().map(|c| (c.base, c.amount)),
            t.warnings
        );
        for (i, l) in t.lines.iter().enumerate() {
            println!("  doc {} riga {} netto {} scontato {} totale {}", id, i, l.unit_net, l.unit_discounted, l.total);
        }
        for r in &t.vat_rows {
            println!("  doc {} iva {} {:?} imponibile {} imposta {} arrotondamento {} esig {} rif {}", id, r.rate, r.natura, r.taxable, r.tax, r.rounding, r.liability, r.legal_ref);
        }
        for r in &doc.due_dates {
            println!("  doc {} scadenza {} {} {} pagato {} abbuono {}", id, r.date, r.amount, r.mp_code, r.paid, r.writeoff);
        }
        if matches!(doc.kind, DocKind::Invoice | DocKind::AccompanyingInvoice | DocKind::CreditNote | DocKind::DebitNote | DocKind::Fee | DocKind::DownPaymentInvoice) && doc.status == DocStatus::Issued {
            let opts = openfatt_fatturapa::BuildOptions { progressivo: "00001".into(), ..Default::default() };
            match openfatt_fatturapa::generate(&company, &doc, &t, &opts) {
                Ok(g) => {
                    let xml = g.xml.clone();
                    for (i, l) in xml.replace("><", ">\n<").lines().enumerate() {
                        println!("  xml {} {:04} {}", id, i, l.trim());
                    }
                    for i in &g.issues {
                        println!("  xml {} controllo {} {}", id, i.code, i.path);
                    }
                }
                Err(e) => println!("  xml {} errore {}", id, e.0),
            }
        }
    }
    for y in [2025, 2026, 2027] {
        let every = s.vat_settings().unwrap().periodicity;
        for m in 1..=Period::new(y, 1, every).count() {
            let p = Period::new(y, m, every);
            for (name, reg) in [("vendite", Register::Sales), ("acquisti", Register::Purchases)] {
                for r in s.vat_register(reg, p.first(), p.last()).unwrap() {
                    println!("registro {} {} {} {} {} totale {} imponibile {} imposta {}", name, p.label(), r.document_id, r.date, r.number, r.total, r.taxable(), r.tax());
                }
            }
            for r in s.retail_register(p.first(), p.last()).unwrap() {
                println!("corrispettivi {} {:?}", p.label(), r);
            }
            println!("totali IVA {} {:?}", p.label(), s.vat_period_totals(p).unwrap());
        }
        for (p, l) in s.vat_liquidations(y, Period::new(y, 1, every).count()).unwrap().iter() {
            println!("liquidazione {} {:?}", p.label(), l);
        }
        let a = s.annual_vat(y).unwrap();
        println!("dichiarazione {} {:?}", y, a);
        for q in s.stamp_duty_quarters(y).unwrap().iter() {
            println!("bolli {} {:?}", y, q);
        }
        for purchases in [false, true] {
            for r in s.withholding_rows(y, purchases).unwrap() {
                println!("ritenute {} {} {:?}", y, purchases, r);
            }
        }
        for by in [StatBy::Month, StatBy::Customer, StatBy::Product, StatBy::Category, StatBy::Agent, StatBy::Supplier, StatBy::Project] {
            let mut rows: Vec<String> = s.statistics(by, NaiveDate::from_ymd_opt(y, 1, 1).unwrap(), NaiveDate::from_ymd_opt(y, 12, 31).unwrap()).unwrap().iter().map(|r| format!("{:?}", r)).collect();
            rows.sort();
            for r in rows {
                println!("statistiche {} {:?} {}", y, by, r);
            }
        }
        println!("vendite per mese {} {:?}", y, s.sales_by_month(y).unwrap());
        for m in 1..=12 {
            println!("F24 {}/{} {:?}", m, y, s.f24_proposals(y, m).unwrap());
        }
        let mut c: Vec<String> = s.category_totals(NaiveDate::from_ymd_opt(y, 1, 1).unwrap(), NaiveDate::from_ymd_opt(y, 12, 31).unwrap()).unwrap().iter().map(|r| format!("{:?}", r)).collect();
        c.sort();
        for r in c {
            println!("conti {} {}", y, r);
        }
    }
    let mut dues = s.due_list(false, None).unwrap();
    dues.sort_by_key(|x| x.id);
    for r in dues {
        println!("scadenzario {} doc {} {} importo {} residuo {}", r.id, r.document_id, r.date, r.signed_amount(), r.signed_residual());
    }
    for b in s.account_balances().unwrap() {
        println!("conto {} {}", b.account, b.balance);
    }
    let mut stock = s.stock_report("", None).unwrap();
    stock.sort_by_key(|r| r.product.id);
    for r in &stock {
        println!("giacenza {} {:?}", r.product.code, (r.stock, r.ordered_by_customers, r.incoming, r.value, r.under_min));
    }
    for r in s.reorder_proposals().unwrap() {
        println!("riordino {:?}", r);
    }
    for r in s.reminder_candidates(today, 0, 0).unwrap() {
        println!("sollecito {:?}", r);
    }
    for a in s.agents(true).unwrap() {
        for r in s.commissions(a.id, NaiveDate::from_ymd_opt(2025, 7, 1).unwrap(), today, today).unwrap() {
            println!("provvigione {} {:?}", a.name, r);
        }
    }
    println!("flussi {:?}", s.cash_flow(today, 12).unwrap());
    for p in s.parties(&PartyFilter::default()).unwrap() {
        println!("fido {} {:?}", p.name, s.credit_status(&p, today, None).unwrap());
    }
}

/// Righe che cambiano fra le due stampe: quante volte compaiono in una e quante nell'altra.
fn compare(files: &[String]) {
    let mut kinds: BTreeMap<String, (usize, usize, Vec<String>)> = BTreeMap::new();
    let mut lines = 0;
    for pair in files.chunks(2) {
        let load = |p: &str| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {}", p, e));
        let (old, new) = (load(&pair[0]), load(&pair[1]));
        let mut count: HashMap<&str, i64> = HashMap::new();
        for l in old.lines() {
            *count.entry(l).or_default() -= 1;
            lines += 1;
        }
        for l in new.lines() {
            *count.entry(l).or_default() += 1;
        }
        let mut changed: Vec<(&str, i64)> = count.into_iter().filter(|(_, n)| *n != 0).collect();
        changed.sort();
        for (l, n) in changed {
            let words: Vec<&str> = l.split_whitespace().collect();
            let kind = match words.first() {
                Some(&"xml") => format!("xml {}", words[2..words.len().min(4)].join(" ")),
                Some(&"doc") => format!("doc {}", words.get(2).unwrap_or(&"")),
                Some(w) => w.to_string(),
                None => continue,
            };
            let e = kinds.entry(kind).or_default();
            if n < 0 {
                e.0 += n.unsigned_abs() as usize;
            } else {
                e.1 += n as usize;
            }
            if e.2.len() < 2 {
                e.2.push(format!("{} {}", if n < 0 { "-" } else { "+" }, l.chars().take(300).collect::<String>()));
            }
        }
    }
    println!("{} righe confrontate, {} tipi di dato cambiati", lines, kinds.len());
    for (k, (old, new, examples)) in kinds {
        println!("{}: {} righe solo nella pubblicata, {} solo nella nuova", k, old, new);
        for x in examples {
            println!("    {}", x.trim());
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(|x| x.as_str()) {
        Some("crea") => create(&a[1]),
        Some("leggi") => read(&a[1]),
        Some("differenze") => compare(&a[1..]),
        _ => panic!("crea, leggi o differenze"),
    }
}
