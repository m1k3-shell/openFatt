//! Collegamento con i negozi online tramite le API pubbliche documentate:
//! - WooCommerce REST API v3 (`/wp-json/wc/v3/orders`, `/products`);
//! - Shopify Admin REST API (`/admin/api/<versione>/orders.json`, `/products.json`);
//! - PrestaShop Webservice (`/api/orders`, `/api/addresses`, `/api/customers`, in XML, che
//!   tutte le versioni sanno produrre);
//! - Magento 2 / Adobe Commerce REST (`/rest/V1/orders`).
//!
//! Qui ci sono solo la lettura degli ordini e la preparazione dei dati degli articoli:
//! le chiamate HTTP sono fatte dall'applicazione.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ShopKind {
    #[default]
    WooCommerce,
    Shopify,
    PrestaShop,
    Magento,
}

impl ShopKind {
    pub const ALL: [ShopKind; 4] = [ShopKind::WooCommerce, ShopKind::Shopify, ShopKind::PrestaShop, ShopKind::Magento];

    pub fn label(self) -> &'static str {
        match self {
            ShopKind::WooCommerce => "WooCommerce",
            ShopKind::Shopify => "Shopify",
            ShopKind::PrestaShop => "PrestaShop",
            ShopKind::Magento => "Magento / Adobe Commerce",
        }
    }

    /// Si possono pubblicare prezzi e articoli (per le altre piattaforme solo gli ordini).
    pub fn can_publish(self) -> bool {
        matches!(self, ShopKind::WooCommerce | ShopKind::Shopify)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShopCustomer {
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    pub address: String,
    pub city: String,
    pub zip: String,
    pub province: String,
    pub country: String,
    pub phone: String,
    pub vat_number: String,
    pub tax_code: String,
    pub pec: String,
    /// Codice destinatario per la fattura elettronica.
    pub sdi_code: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShopLine {
    pub sku: String,
    pub name: String,
    pub qty: Decimal,
    /// Prezzo unitario IVA inclusa, dopo gli sconti
    pub unit_gross: Decimal,
    pub vat_rate: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShopOrder {
    pub id: String,
    pub number: String,
    pub date: Option<chrono::NaiveDate>,
    pub status: String,
    pub currency: String,
    pub customer: ShopCustomer,
    pub shipping_address: String,
    pub lines: Vec<ShopLine>,
    /// Altre voci: commissioni, confezione regalo, buoni sconto (negativi).
    pub extras: Vec<ShopLine>,
    pub shipping_gross: Decimal,
    /// Aliquota della spedizione, se il negozio la dice.
    pub shipping_rate: Option<Decimal>,
    pub total: Decimal,
    pub paid: bool,
    pub payment_method: String,
    pub note: String,
    /// Annullato sul negozio.
    pub cancelled: bool,
    /// Importo già rimborsato al cliente.
    pub refunded: Decimal,
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn d(v: &Value, k: &str) -> Decimal {
    match v.get(k) {
        Some(Value::String(x)) => Decimal::from_str(x.trim()).unwrap_or_default(),
        Some(Value::Number(n)) => Decimal::from_str(&n.to_string()).unwrap_or_default(),
        _ => Decimal::ZERO,
    }
}

fn date_of(text: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[])
}

/// Aliquota da imponibile e imposta, che il negozio dà arrotondati al centesimo: si cerca
/// prima tra le aliquote italiane, perché sugli importi piccoli il solo rapporto può dare 20%
/// o 25%. Senza imponibile non si sa.
fn rate_of(net: Decimal, tax: Decimal) -> Option<Decimal> {
    if net.is_zero() {
        return None;
    }
    let ratio = tax / net * Decimal::ONE_HUNDRED;
    let cent = Decimal::new(1, 2);
    [22i64, 10, 5, 4, 0]
        .iter()
        .map(|r| Decimal::from(*r))
        .map(|r| (((net * r / Decimal::ONE_HUNDRED) - tax).abs(), r))
        .filter(|(d, _)| *d <= cent)
        .min_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
        .or_else(|| Some(openfatt_core::money::round_dp(ratio, 0)))
}

/// Uno sconto sull'ordine intero diventa una riga negativa per ogni aliquota, in proporzione.
fn split_discount(name: &str, gross: Decimal, lines: &[ShopLine]) -> Vec<ShopLine> {
    if gross.is_zero() {
        return Vec::new();
    }
    let mut by_rate: Vec<(Option<Decimal>, Decimal)> = Vec::new();
    for l in lines {
        let amount = l.qty * l.unit_gross;
        match by_rate.iter_mut().find(|(r, _)| *r == l.vat_rate) {
            Some((_, a)) => *a += amount,
            None => by_rate.push((l.vat_rate, amount)),
        }
    }
    by_rate.retain(|(_, a)| *a > Decimal::ZERO);
    let whole: Decimal = by_rate.iter().map(|(_, a)| *a).sum();
    let mut left = gross;
    let n = by_rate.len();
    let mut out = Vec::new();
    for (i, (rate, amount)) in by_rate.into_iter().enumerate() {
        let part = if i + 1 == n { left } else { openfatt_core::money::round2(gross * amount / whole) };
        left -= part;
        out.push(ShopLine { name: name.into(), qty: Decimal::ONE, unit_gross: -part, vat_rate: rate, ..Default::default() });
    }
    if out.is_empty() {
        out.push(ShopLine { name: name.into(), qty: Decimal::ONE, unit_gross: -gross, ..Default::default() });
    }
    out
}

/// Dati fiscali del cliente, che ogni negozio e ogni estensione scrive in campi con nomi
/// diversi. Si guarda solo ai nomi noti, e il valore dev'essere del tipo giusto: un campo
/// "is_vat_exempt" con "no" non è una partita IVA.
#[derive(Default)]
struct TaxData {
    vat: String,
    cf: String,
    pec: String,
    sdi: String,
}

impl TaxData {
    fn read(&mut self, key: &str, value: &str) {
        let k: String = key.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let k = k.trim_start_matches("billing").trim_start_matches("customer").trim_start_matches("wcpdf");
        let v = value.trim();
        let compact: String = v.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
        let digits = compact.chars().filter(|c| c.is_ascii_digit()).count();
        match k {
            "vat" | "vatnumber" | "vatid" | "vatcode" | "euvat" | "euvatnumber" | "partitaiva" | "partiva" | "piva" | "pivacf" | "taxid" | "taxnumber" | "partitaivacodicefiscale" => {
                if self.vat.is_empty() && digits >= 7 && compact.len() <= 16 {
                    self.vat = compact;
                }
            }
            "codicefiscale" | "codfiscale" | "codfisc" | "cf" | "cf2" | "fiscalcode" | "taxcode" | "codicefiscalepartitaiva" => {
                if self.cf.is_empty() && matches!(compact.len(), 11 | 13 | 16) && digits >= 5 {
                    self.cf = compact;
                }
            }
            "pec" | "pecemail" | "emailpec" | "indirizzopec" | "pecaddress" => {
                if self.pec.is_empty() && v.contains('@') {
                    self.pec = v.to_lowercase();
                }
            }
            "sdi" | "sdicode" | "codicesdi" | "codicedestinatario" | "coddestinatario" | "codiceunivoco" | "recipientcode" | "receivercode" => {
                if self.sdi.is_empty() && matches!(compact.len(), 6 | 7) {
                    self.sdi = compact;
                }
            }
            _ => {}
        }
    }

    /// Mette ogni codice al suo posto: un codice fiscale scritto nel campo della partita IVA (o
    /// il contrario), la sigla del paese davanti alla partita IVA.
    fn write(mut self, c: &mut ShopCustomer) {
        let country = if c.country.trim().is_empty() { "IT".to_string() } else { c.country.trim().to_ascii_uppercase() };
        let prefix = if country == "GR" { "EL".to_string() } else { country.clone() };
        let strip = |v: &str| if v.len() > 9 && v.starts_with(&prefix) { v[prefix.len()..].to_string() } else { v.to_string() };
        self.vat = strip(&self.vat);
        self.cf = if self.cf.len() == 13 { strip(&self.cf) } else { self.cf };
        if country == "IT" {
            if self.vat.len() == 16 && self.cf.is_empty() {
                self.cf = std::mem::take(&mut self.vat);
            }
            if self.vat.is_empty() && openfatt_core::fiscal::partita_iva_valida(&self.cf) {
                self.vat.clone_from(&self.cf);
            }
        }
        c.vat_number = self.vat;
        c.tax_code = self.cf;
        c.pec = self.pec;
        c.sdi_code = self.sdi;
    }
}

/// Indirizzo di consegna, con il nome di chi riceve se non è chi paga.
fn shipping_to(name: &str, customer: &ShopCustomer, parts: Vec<String>) -> String {
    let address = parts.into_iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let payer = format!("{} {}", customer.first_name, customer.last_name);
    let same = |a: &str, b: &str| a.split_whitespace().map(|w| w.to_lowercase()).eq(b.split_whitespace().map(|w| w.to_lowercase()));
    if address.is_empty() || name.is_empty() || same(&name, &payer) || same(&name, &customer.company) {
        address
    } else {
        format!("{}, {}", name, address)
    }
}

/// Ordini WooCommerce (risposta di GET /wp-json/wc/v3/orders).
pub fn parse_woocommerce(json: &str) -> Result<Vec<ShopOrder>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Risposta non valida: {}", e))?;
    let arr = match &v {
        Value::Array(a) => a.clone(),
        Value::Object(_) => vec![v.clone()],
        _ => return Err("Risposta inattesa".into()),
    };
    let mut out = Vec::new();
    for o in arr {
        let b = o.get("billing").cloned().unwrap_or(Value::Null);
        let sh = o.get("shipping").cloned().unwrap_or(Value::Null);
        // aliquote usate nell'ordine, per numero
        let rates: std::collections::HashMap<String, Decimal> = list(&o, "tax_lines").iter().filter(|t| t.get("rate_percent").is_some_and(|r| !r.is_null())).map(|t| (s(t, "rate_id"), d(t, "rate_percent"))).collect();
        let rate = |it: &Value| -> Option<Decimal> {
            let used: Vec<&Value> = list(it, "taxes").iter().filter(|t| !d(t, "total").is_zero()).collect();
            let known: Vec<Decimal> = used.iter().filter_map(|t| rates.get(&s(t, "id")).copied()).collect();
            if !used.is_empty() && known.len() == used.len() {
                Some(known.iter().sum())
            } else {
                rate_of(d(it, "total"), d(it, "total_tax"))
            }
        };
        let mut lines = Vec::new();
        for it in list(&o, "line_items") {
            let qty = d(it, "quantity");
            let gross = d(it, "total") + d(it, "total_tax");
            let unit = if qty.is_zero() { Decimal::ZERO } else { openfatt_core::money::round_dp(gross / qty, 4) };
            lines.push(ShopLine { sku: s(it, "sku"), name: s(it, "name"), qty, unit_gross: unit, vat_rate: rate(it) });
        }
        // commissioni del pagamento, supplementi, sconti messi come voce a parte
        let extras: Vec<ShopLine> = list(&o, "fee_lines")
            .iter()
            .map(|f| ShopLine { name: { let n = s(f, "name"); if n.is_empty() { "Commissioni".into() } else { n } }, qty: Decimal::ONE, unit_gross: d(f, "total") + d(f, "total_tax"), vat_rate: rate(f), ..Default::default() })
            .filter(|l| !l.unit_gross.is_zero())
            .collect();
        let shipping_rate = {
            let of_lines: Vec<Decimal> = list(&o, "shipping_lines").iter().filter_map(&rate).collect();
            of_lines.first().copied().filter(|r| of_lines.iter().all(|x| x == r)).or_else(|| rate_of(d(&o, "shipping_total"), d(&o, "shipping_tax")))
        };
        let status = s(&o, "status");
        let mut customer = ShopCustomer {
            email: s(&b, "email"),
            first_name: s(&b, "first_name"),
            last_name: s(&b, "last_name"),
            company: s(&b, "company"),
            address: [s(&b, "address_1"), s(&b, "address_2")].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" "),
            city: s(&b, "city"),
            zip: s(&b, "postcode"),
            province: s(&b, "state"),
            country: s(&b, "country"),
            phone: s(&b, "phone"),
            ..Default::default()
        };
        let mut tax = TaxData::default();
        for m in list(&o, "meta_data") {
            tax.read(&s(m, "key"), &s(m, "value"));
        }
        // alcune estensioni aggiungono i campi all'indirizzo di fatturazione
        if let Value::Object(fields) = &b {
            for k in fields.keys() {
                tax.read(k, &s(&b, k));
            }
        }
        tax.write(&mut customer);
        let receiver = [s(&sh, "first_name"), s(&sh, "last_name")].join(" ");
        let receiver = if s(&sh, "company").is_empty() { receiver } else { s(&sh, "company") };
        let shipping_address = shipping_to(&receiver, &customer, ["address_1", "address_2", "postcode", "city", "state"].iter().map(|k| s(&sh, k)).collect());
        out.push(ShopOrder {
            id: s(&o, "id"),
            number: { let n = s(&o, "number"); if n.is_empty() { s(&o, "id") } else { n } },
            date: date_of(&s(&o, "date_created")),
            cancelled: matches!(status.as_str(), "cancelled" | "failed" | "refunded" | "trash" | "checkout-draft" | "auto-draft"),
            status,
            currency: s(&o, "currency"),
            customer,
            shipping_address,
            lines,
            extras,
            shipping_gross: d(&o, "shipping_total") + d(&o, "shipping_tax"),
            shipping_rate,
            total: d(&o, "total"),
            paid: !s(&o, "date_paid").is_empty() || o.get("set_paid").and_then(|x| x.as_bool()).unwrap_or(false),
            payment_method: s(&o, "payment_method_title"),
            note: s(&o, "customer_note"),
            refunded: list(&o, "refunds").iter().map(|r| d(r, "total").abs()).sum(),
        });
    }
    Ok(out)
}

/// Ordini Shopify (risposta di GET /admin/api/<v>/orders.json).
pub fn parse_shopify(json: &str) -> Result<Vec<ShopOrder>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Risposta non valida: {}", e))?;
    let arr = match v.get("orders") {
        Some(Value::Array(a)) => a.clone(),
        _ => match v.get("order") {
            Some(o) => vec![o.clone()],
            None => return Err("Risposta inattesa: manca \"orders\"".into()),
        },
    };
    let mut out = Vec::new();
    for o in arr {
        let b = o.get("billing_address").cloned().unwrap_or(Value::Null);
        let sh = o.get("shipping_address").cloned().unwrap_or(Value::Null);
        // con taxes_included i prezzi sono IVA inclusa
        let included = o.get("taxes_included").and_then(|x| x.as_bool()).unwrap_or(true);
        // l'elenco delle imposte vuoto vuol dire senza imposta; se manca, non si sa
        let rate = |it: &Value| it.get("tax_lines").and_then(|t| t.as_array()).map(|t| openfatt_core::money::round_dp(t.iter().map(|x| d(x, "rate")).sum::<Decimal>() * Decimal::ONE_HUNDRED, 2));
        let gross = |amount: Decimal, r: Option<Decimal>| if included { amount } else { amount * (Decimal::ONE + r.unwrap_or_default() / Decimal::ONE_HUNDRED) };
        // gli sconti (codici, automatici, sull'intero ordine) sono ripartiti sulle righe in
        // discount_allocations; total_discount è solo per i sistemi che non lo usano
        let discount = |it: &Value| match it.get("discount_allocations").and_then(|x| x.as_array()) {
            Some(a) => a.iter().map(|x| d(x, "amount")).sum(),
            None => d(it, "total_discount"),
        };
        let mut lines = Vec::new();
        for it in list(&o, "line_items") {
            let ordered = d(it, "quantity");
            // pezzi rimasti dopo le modifiche e i rimborsi dell'ordine
            let qty = if it.get("current_quantity").is_some_and(|q| !q.is_null()) { d(it, "current_quantity") } else { ordered };
            if qty.is_zero() && !ordered.is_zero() {
                continue;
            }
            let r = rate(it);
            let unit = if ordered.is_zero() { Decimal::ZERO } else { d(it, "price") - discount(it) / ordered };
            lines.push(ShopLine { sku: s(it, "sku"), name: s(it, "name"), qty, unit_gross: openfatt_core::money::round_dp(gross(unit, r), 4), vat_rate: r });
        }
        let ship: Vec<(Decimal, Option<Decimal>)> = list(&o, "shipping_lines")
            .iter()
            .map(|l| {
                let r = rate(l);
                let price = if l.get("discounted_price").is_some_and(|x| !x.is_null()) { d(l, "discounted_price") } else { d(l, "price") - discount(l) };
                (openfatt_core::money::round2(gross(price, r)), r)
            })
            .collect();
        let shipping: Decimal = ship.iter().map(|(a, _)| *a).sum();
        let shipping_rate = ship.first().and_then(|(_, r)| *r).filter(|r| ship.iter().all(|(_, x)| *x == Some(*r)));
        let cust = o.get("customer").cloned().unwrap_or(Value::Null);
        let mut customer = ShopCustomer {
            email: { let e = s(&o, "email"); if e.is_empty() { s(&cust, "email") } else { e } },
            first_name: { let n = s(&b, "first_name"); if n.is_empty() { s(&cust, "first_name") } else { n } },
            last_name: { let n = s(&b, "last_name"); if n.is_empty() { s(&cust, "last_name") } else { n } },
            company: s(&b, "company"),
            address: [s(&b, "address1"), s(&b, "address2")].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" "),
            city: s(&b, "city"),
            zip: s(&b, "zip"),
            province: s(&b, "province_code"),
            country: s(&b, "country_code"),
            phone: { let p = s(&b, "phone"); if p.is_empty() { s(&o, "phone") } else { p } },
            ..Default::default()
        };
        // le richieste aggiuntive del carrello (partita IVA, codice fiscale, PEC)
        let mut tax = TaxData::default();
        for a in list(&o, "note_attributes") {
            tax.read(&s(a, "name"), &s(a, "value"));
        }
        tax.write(&mut customer);
        let receiver = if s(&sh, "company").is_empty() { [s(&sh, "first_name"), s(&sh, "last_name")].join(" ") } else { s(&sh, "company") };
        let shipping_address = shipping_to(&receiver, &customer, ["address1", "address2", "zip", "city", "province_code"].iter().map(|k| s(&sh, k)).collect());
        let total = if o.get("current_total_price").is_some_and(|x| !x.is_null()) { d(&o, "current_total_price") } else { d(&o, "total_price") };
        let financial = s(&o, "financial_status");
        out.push(ShopOrder {
            id: s(&o, "id"),
            number: { let n = s(&o, "name"); if n.is_empty() { s(&o, "order_number") } else { n.trim_start_matches('#').to_string() } },
            date: date_of(&s(&o, "created_at")),
            status: s(&o, "fulfillment_status"),
            currency: s(&o, "currency"),
            customer,
            shipping_address,
            cancelled: !s(&o, "cancelled_at").is_empty() || matches!(financial.as_str(), "voided" | "refunded") || (lines.is_empty() && !list(&o, "line_items").is_empty()),
            lines,
            extras: Vec::new(),
            shipping_gross: shipping,
            shipping_rate,
            total,
            paid: matches!(financial.as_str(), "paid" | "partially_refunded"),
            payment_method: o.get("payment_gateway_names").and_then(|x| x.as_array()).and_then(|a| a.first()).and_then(|x| x.as_str()).unwrap_or("").to_string(),
            note: s(&o, "note"),
            // con l'importo aggiornato le righe rese sono già fuori dal totale
            refunded: Decimal::ZERO,
        });
    }
    Ok(out)
}

/// Ordini Magento 2 / Adobe Commerce (risposta di GET /rest/V1/orders, con `items`).
/// Dei prodotti configurabili c'è una riga per il prodotto e una per la variante scelta
/// (con `parent_item_id`): si tiene solo la prima, che porta il prezzo.
pub fn parse_magento(json: &str) -> Result<Vec<ShopOrder>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Risposta non valida: {}", e))?;
    let arr = match v.get("items") {
        Some(Value::Array(a)) => a.clone(),
        _ if v.get("entity_id").is_some() => vec![v.clone()],
        _ => return Err("Risposta inattesa: manca \"items\"".into()),
    };
    let mut out = Vec::new();
    for o in arr {
        let b = o.get("billing_address").cloned().unwrap_or(Value::Null);
        let sh = o.pointer("/extension_attributes/shipping_assignments/0/shipping/address").cloned().unwrap_or(Value::Null);
        let street = |a: &Value| match a.get("street") {
            Some(Value::Array(x)) => x.iter().filter_map(|l| l.as_str()).map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" "),
            _ => s(a, "street"),
        };
        let mut lines = Vec::new();
        for it in list(&o, "items").iter().filter(|it| it.get("parent_item_id").is_none_or(|p| p.is_null())) {
            let ordered = d(it, "qty_ordered");
            let qty = ordered - d(it, "qty_canceled");
            if qty.is_zero() && !ordered.is_zero() {
                continue;
            }
            let gross = d(it, "price_incl_tax");
            let disc = d(it, "discount_amount");
            let unit = if ordered.is_zero() { gross } else { openfatt_core::money::round_dp(gross - disc / ordered, 4) };
            let rate = it.get("tax_percent").filter(|x| !x.is_null()).map(|_| d(it, "tax_percent"));
            lines.push(ShopLine { sku: s(it, "sku"), name: s(it, "name"), qty, unit_gross: unit, vat_rate: rate });
        }
        let total = d(&o, "grand_total");
        let mut customer = ShopCustomer {
            email: s(&o, "customer_email"),
            first_name: { let n = s(&b, "firstname"); if n.is_empty() { s(&o, "customer_firstname") } else { n } },
            last_name: { let n = s(&b, "lastname"); if n.is_empty() { s(&o, "customer_lastname") } else { n } },
            company: s(&b, "company"),
            address: street(&b),
            city: s(&b, "city"),
            zip: s(&b, "postcode"),
            province: s(&b, "region_code"),
            country: s(&b, "country_id"),
            phone: s(&b, "telephone"),
            ..Default::default()
        };
        // nel campo "taxvat" c'è a volte la partita IVA e a volte il codice fiscale
        let mut tax = TaxData::default();
        tax.read("vat", &s(&b, "vat_id"));
        tax.read("cf", &s(&o, "customer_taxvat"));
        tax.write(&mut customer);
        let receiver = if s(&sh, "company").is_empty() { [s(&sh, "firstname"), s(&sh, "lastname")].join(" ") } else { s(&sh, "company") };
        let shipping_address = shipping_to(&receiver, &customer, vec![street(&sh), s(&sh, "postcode"), s(&sh, "city"), s(&sh, "region_code")]);
        out.push(ShopOrder {
            id: s(&o, "entity_id"),
            number: { let n = s(&o, "increment_id"); if n.is_empty() { s(&o, "entity_id") } else { n } },
            date: date_of(&s(&o, "created_at")),
            status: s(&o, "status"),
            currency: s(&o, "order_currency_code"),
            customer,
            shipping_address,
            cancelled: matches!(s(&o, "state").as_str(), "canceled" | "closed") || s(&o, "status") == "canceled",
            lines,
            extras: Vec::new(),
            shipping_gross: d(&o, "shipping_incl_tax") - d(&o, "shipping_discount_amount"),
            shipping_rate: rate_of(d(&o, "shipping_amount"), d(&o, "shipping_tax_amount")),
            total,
            paid: !total.is_zero() && d(&o, "total_paid") >= total,
            payment_method: o.pointer("/payment/method").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            note: String::new(),
            refunded: d(&o, "total_refunded"),
        });
    }
    Ok(out)
}

/// Testo dei figli di un elemento XML del webservice PrestaShop (`<order><id>..</id>...`).
fn ps_fields(node: roxmltree::Node) -> std::collections::HashMap<String, String> {
    node.children().filter(|c| c.is_element()).map(|c| (c.tag_name().name().to_string(), c.text().unwrap_or("").trim().to_string())).collect()
}

/// Risposta XML del webservice PrestaShop.
fn ps_doc(xml: &str) -> Result<roxmltree::Document<'_>, String> {
    roxmltree::Document::parse(xml).map_err(|e| format!("Risposta del negozio non valida: {}", e))
}

/// Campi di una singola risorsa (`/api/addresses/5` -> `<prestashop><address>...`).
pub fn prestashop_resource(xml: &str, tag: &str) -> Result<std::collections::HashMap<String, String>, String> {
    let doc = ps_doc(xml)?;
    let node = doc.descendants().find(|n| n.has_tag_name(tag)).ok_or_else(|| format!("Risposta inattesa: manca <{}>", tag))?;
    Ok(ps_fields(node))
}

fn dec_of(text: &str) -> Decimal {
    Decimal::from_str(text.trim()).unwrap_or_default()
}

/// Ordini PrestaShop (risposta di GET /api/orders?display=full). Indirizzi, cliente, valuta,
/// paese e provincia sono risorse a parte: `fetch` le legge (es. "addresses/5") e ognuna si
/// legge una volta sola. Gli ordini per cui `skip` è vero (già importati) non si completano.
pub fn prestashop_orders(xml: &str, skip: &dyn Fn(&str) -> bool, fetch: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<Vec<ShopOrder>, String> {
    let doc = ps_doc(xml)?;
    let mut cache: std::collections::HashMap<String, std::collections::HashMap<String, String>> = std::collections::HashMap::new();
    let mut get = |path: String, tag: &str| -> Result<std::collections::HashMap<String, String>, String> {
        if path.ends_with("/0") || path.ends_with('/') {
            return Ok(Default::default());
        }
        if let Some(x) = cache.get(&path) {
            return Ok(x.clone());
        }
        // un indirizzo o un cliente cancellato dal negozio dà una risposta vuota: l'ordine si
        // importa lo stesso, con quello che c'è
        let text = fetch(&path)?;
        let x = if text.trim().is_empty() { Default::default() } else { prestashop_resource(&text, tag)? };
        cache.insert(path, x.clone());
        Ok(x)
    };
    let mut out = Vec::new();
    for o in doc.descendants().filter(|n| n.has_tag_name("order") && n.parent().is_some_and(|p| p.has_tag_name("orders"))) {
        let f = ps_fields(o);
        let v = |k: &str| f.get(k).cloned().unwrap_or_default();
        let id = v("id");
        if id.is_empty() || skip(&id) {
            continue;
        }
        let mut lines = Vec::new();
        for r in o.descendants().filter(|n| n.has_tag_name("order_row")) {
            let rf = ps_fields(r);
            let rv = |k: &str| rf.get(k).cloned().unwrap_or_default();
            let incl = dec_of(&rv("unit_price_tax_incl"));
            let excl = dec_of(&rv("unit_price_tax_excl"));
            // qui i prezzi hanno sei decimali: il rapporto basta
            let rate = if excl.is_zero() { None } else { Some(openfatt_core::money::round_dp((incl / excl - Decimal::ONE) * Decimal::ONE_HUNDRED, 0)) };
            lines.push(ShopLine { sku: rv("product_reference"), name: rv("product_name"), qty: dec_of(&rv("product_quantity")), unit_gross: incl, vat_rate: rate });
        }
        let inv = get(format!("addresses/{}", v("id_address_invoice")), "address")?;
        let del = if v("id_address_delivery") == v("id_address_invoice") { inv.clone() } else { get(format!("addresses/{}", v("id_address_delivery")), "address")? };
        let cust = get(format!("customers/{}", v("id_customer")), "customer")?;
        let iso = |m: &std::collections::HashMap<String, String>| m.get("iso_code").cloned().unwrap_or_default();
        let country = iso(&get(format!("countries/{}", inv.get("id_country").cloned().unwrap_or_default()), "country")?);
        let state = iso(&get(format!("states/{}", inv.get("id_state").cloned().unwrap_or_default()), "state")?);
        let currency = iso(&get(format!("currencies/{}", v("id_currency")), "currency")?);
        let a = |m: &std::collections::HashMap<String, String>, k: &str| m.get(k).cloned().unwrap_or_default();
        let street = |m: &std::collections::HashMap<String, String>| [a(m, "address1"), a(m, "address2")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
        // buoni sconto e confezione regalo valgono per l'ordine intero
        let mut extras = split_discount("Sconto", dec_of(&v("total_discounts_tax_incl")), &lines);
        let wrapping = dec_of(&v("total_wrapping_tax_incl"));
        if !wrapping.is_zero() {
            extras.push(ShopLine { name: "Confezione regalo".into(), qty: Decimal::ONE, unit_gross: wrapping, vat_rate: rate_of(dec_of(&v("total_wrapping_tax_excl")), wrapping - dec_of(&v("total_wrapping_tax_excl"))), ..Default::default() });
        }
        let phone = if a(&inv, "phone").is_empty() { a(&inv, "phone_mobile") } else { a(&inv, "phone") };
        let total = { let t = dec_of(&v("total_paid_tax_incl")); if t.is_zero() { dec_of(&v("total_paid")) } else { t } };
        let reference = v("reference");
        let mut customer = ShopCustomer {
            email: a(&cust, "email"),
            first_name: if a(&inv, "firstname").is_empty() { a(&cust, "firstname") } else { a(&inv, "firstname") },
            last_name: if a(&inv, "lastname").is_empty() { a(&cust, "lastname") } else { a(&inv, "lastname") },
            company: if a(&inv, "company").is_empty() { a(&cust, "company") } else { a(&inv, "company") },
            address: street(&inv),
            city: a(&inv, "city"),
            zip: a(&inv, "postcode"),
            province: state.rsplit('-').next().unwrap_or("").to_string(),
            country,
            phone,
            ..Default::default()
        };
        let mut tax = TaxData::default();
        tax.read("vat", &a(&inv, "vat_number"));
        tax.read("cf", &a(&inv, "dni"));
        tax.write(&mut customer);
        let receiver = if a(&del, "company").is_empty() { format!("{} {}", a(&del, "firstname"), a(&del, "lastname")) } else { a(&del, "company") };
        let shipping_address = shipping_to(&receiver, &customer, vec![street(&del), a(&del, "postcode"), a(&del, "city")]);
        let shipping_gross = dec_of(&v("total_shipping_tax_incl"));
        let carrier = dec_of(&v("carrier_tax_rate"));
        out.push(ShopOrder {
            id: id.clone(),
            number: id.clone(),
            date: date_of(&v("date_add")),
            status: v("current_state"),
            currency,
            customer,
            shipping_address,
            lines,
            extras,
            shipping_gross,
            shipping_rate: if carrier.is_zero() { rate_of(dec_of(&v("total_shipping_tax_excl")), shipping_gross - dec_of(&v("total_shipping_tax_excl"))) } else { Some(carrier.normalize()) },
            total,
            paid: v("valid") == "1",
            payment_method: v("payment"),
            cancelled: false,
            refunded: Decimal::ZERO,
            note: if reference.is_empty() { String::new() } else { format!("Riferimento dell'ordine: {}", reference) },
        });
    }
    Ok(out)
}

/// Prossima pagina indicata nell'intestazione `Link` (Shopify, WooCommerce): l'indirizzo con
/// `rel="next"`.
pub fn next_link(header: &str) -> Option<String> {
    header.split(',').find(|p| p.contains("rel=\"next\"")).and_then(|p| {
        let a = p.find('<')? + 1;
        let b = p[a..].find('>')? + a;
        Some(p[a..b].to_string())
    })
}

/// Token di accesso dalla risposta della richiesta `client_credentials` di Shopify.
pub fn shopify_token(json: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Risposta non valida: {}", e))?;
    match v.get("access_token").and_then(|t| t.as_str()) {
        Some(t) if !t.is_empty() => Ok(t.to_string()),
        _ => Err(format!("Shopify non ha dato il token di accesso: {}", s(&v, "error_description").chars().take(200).collect::<String>())),
    }
}

/// Articoli già presenti su Shopify: codice (SKU) -> id della variante, dalla risposta di
/// GET /products.json?fields=id,variants.
pub fn shopify_variants(json: &str) -> Result<Vec<(String, String)>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Risposta non valida: {}", e))?;
    let mut out = Vec::new();
    for p in v.get("products").and_then(|x| x.as_array()).ok_or("Risposta inattesa: manca \"products\"")? {
        for var in p.get("variants").and_then(|x| x.as_array()).into_iter().flatten() {
            let sku = s(var, "sku");
            if !sku.is_empty() {
                out.push((sku, s(var, "id")));
            }
        }
    }
    Ok(out)
}

/// Id del primo articolo nella risposta di GET /products?sku= di WooCommerce.
pub fn woocommerce_product_id(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.as_array()?.first().map(|p| s(p, "id")).filter(|x| !x.is_empty())
}

/// Corpo JSON per aggiornare il prezzo di una variante Shopify (PUT /variants/<id>.json).
pub fn shopify_variant_json(variant_id: &str, p: &ShopProduct) -> String {
    serde_json::json!({ "variant": { "id": variant_id.parse::<i64>().unwrap_or_default(), "price": openfatt_core::money::fmt_xml(p.gross_price, 2) } }).to_string()
}

/// Dati di un articolo da pubblicare o aggiornare sul negozio.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShopProduct {
    pub sku: String,
    pub name: String,
    pub gross_price: Decimal,
    pub stock: Option<Decimal>,
    pub description: String,
}

/// Corpo JSON per WooCommerce (POST /products o PUT /products/<id>).
pub fn woocommerce_product_json(p: &ShopProduct) -> String {
    let mut v = serde_json::json!({
        "sku": p.sku,
        "name": p.name,
        "regular_price": openfatt_core::money::fmt_xml(p.gross_price, 2),
        "description": p.description,
    });
    if let Some(q) = p.stock {
        v["manage_stock"] = Value::Bool(true);
        v["stock_quantity"] = Value::from(q.trunc().to_string().parse::<i64>().unwrap_or(0));
    }
    v.to_string()
}

/// Corpo JSON per aggiornare un articolo già presente su WooCommerce (PUT /products/<id>):
/// solo prezzo e giacenza, senza toccare nome e descrizione scritti sul negozio.
pub fn woocommerce_update_json(p: &ShopProduct) -> String {
    let mut v = serde_json::json!({ "regular_price": openfatt_core::money::fmt_xml(p.gross_price, 2) });
    if let Some(q) = p.stock {
        v["manage_stock"] = Value::Bool(true);
        v["stock_quantity"] = Value::from(q.trunc().to_string().parse::<i64>().unwrap_or(0));
    }
    v.to_string()
}

/// Corpo JSON per Shopify (POST /products.json): prezzo e SKU sulla variante. La giacenza
/// non si può impostare da qui (Shopify non accetta più `inventory_quantity`).
pub fn shopify_product_json(p: &ShopProduct) -> String {
    serde_json::json!({
        "product": {
            "title": p.name,
            "body_html": p.description,
            "variants": [{ "sku": p.sku, "price": openfatt_core::money::fmt_xml(p.gross_price, 2) }]
        }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WOO: &str = r#"[{"id":727,"number":"727","status":"processing","currency":"EUR","date_created":"2026-10-30T14:25:05","date_paid":"2026-10-30T14:26:00",
      "total":"57.50","shipping_total":"8.20","shipping_tax":"1.80","payment_method_title":"Carta di credito","customer_note":"Citofonare Rossi",
      "billing":{"first_name":"Luca","last_name":"Verdi","company":"","address_1":"Via Po 4","address_2":"","city":"Torino","state":"TO","postcode":"10121","country":"IT","email":"luca@example.com","phone":"333"},
      "shipping":{"address_1":"Via Po 4","city":"Torino","state":"TO","postcode":"10121"},
      "meta_data":[{"id":1,"key":"_billing_codice_fiscale","value":"VRDLCU80A01L219X"}],
      "line_items":[{"id":1,"name":"Lampada da tavolo","sku":"LAM01","quantity":1,"total":"39.00","total_tax":"8.58"}]}]"#;

    const SHOPIFY: &str = r##"{"orders":[{"id":450789469,"name":"#1001","created_at":"2026-11-02T10:00:00-05:00","currency":"EUR","email":"anna@example.com","financial_status":"paid","taxes_included":true,
      "total_price":"159.00","fulfillment_status":null,"payment_gateway_names":["shopify_payments"],
      "billing_address":{"first_name":"Anna","last_name":"Neri","address1":"Corso Italia 9","city":"Milano","zip":"20122","province_code":"MI","country_code":"IT"},
      "shipping_address":{"address1":"Corso Italia 9","city":"Milano","zip":"20122","province_code":"MI"},
      "shipping_lines":[{"price":"10.00"}],
      "line_items":[{"sku":"SED01","name":"Sedia ergonomica","quantity":1,"price":"149.00","total_discount":"0.00","tax_lines":[{"rate":0.22,"price":"26.87"}]}]}]}"##;

    #[test]
    fn woocommerce_orders() {
        let o = parse_woocommerce(WOO).unwrap();
        assert_eq!(o.len(), 1);
        let o = &o[0];
        assert_eq!(o.number, "727");
        assert!(o.paid);
        assert_eq!(o.customer.tax_code, "VRDLCU80A01L219X");
        assert_eq!(o.lines[0].unit_gross, Decimal::from_str("47.58").unwrap());
        assert_eq!(o.lines[0].vat_rate, Some(Decimal::from(22)));
        assert_eq!(o.shipping_gross, Decimal::from(10));
    }

    #[test]
    fn shopify_orders_and_product_payloads() {
        let o = parse_shopify(SHOPIFY).unwrap();
        assert_eq!(o[0].number, "1001");
        assert_eq!(o[0].lines[0].unit_gross, Decimal::from(149));
        assert_eq!(o[0].lines[0].vat_rate, Some(Decimal::from(22)));
        assert_eq!(o[0].customer.city, "Milano");
        let p = ShopProduct { sku: "SED01".into(), name: "Sedia".into(), gross_price: Decimal::from_str("149.9").unwrap(), stock: Some(Decimal::from(7)), description: String::new() };
        assert!(woocommerce_product_json(&p).contains("\"regular_price\":\"149.90\""));
        assert!(woocommerce_product_json(&p).contains("\"stock_quantity\":7"));
        assert!(shopify_product_json(&p).contains("\"sku\":\"SED01\""));
    }

    // Esempio costruito sui campi della documentazione Adobe Commerce (GET /V1/orders): un
    // prodotto semplice e uno configurabile (riga del prodotto e riga della variante).
    const MAGENTO: &str = r#"{"items":[{"entity_id":3003,"increment_id":"000000123","created_at":"2026-11-05 09:12:00","status":"processing",
      "order_currency_code":"EUR","customer_email":"marta@example.com","customer_firstname":"Marta","customer_lastname":"Gialli","customer_taxvat":"GLLMRT85C41F205Z",
      "grand_total":96.4,"total_paid":96.4,"shipping_incl_tax":7.32,"payment":{"method":"banktransfer"},
      "billing_address":{"firstname":"Marta","lastname":"Gialli","company":"","street":["Via Roma 1","Scala B"],"city":"Milano","postcode":"20121","region_code":"MI","country_id":"IT","telephone":"02 123","vat_id":""},
      "extension_attributes":{"shipping_assignments":[{"shipping":{"address":{"street":["Via Verdi 3"],"city":"Monza","postcode":"20900","region_code":"MB"}}}]},
      "items":[{"item_id":1,"sku":"LAM01","name":"Lampada","product_type":"simple","qty_ordered":2,"price_incl_tax":24.4,"tax_percent":22,"discount_amount":4.88},
               {"item_id":2,"sku":"MAG01-L","name":"Maglia","product_type":"configurable","qty_ordered":1,"price_incl_tax":44.0,"tax_percent":22,"discount_amount":0},
               {"item_id":3,"sku":"MAG01-L","name":"Maglia L","product_type":"simple","parent_item_id":2,"qty_ordered":1,"price_incl_tax":0,"tax_percent":0,"discount_amount":0}]}],
      "search_criteria":{},"total_count":1}"#;

    /// Sconti dell'ordine, commissioni, righe tolte e ordini annullati: il totale dell'ordine
    /// torna con quello del negozio.
    #[test]
    fn sconti_commissioni_e_annullati() {
        let dec = |t: &str| Decimal::from_str(t).unwrap();
        let sum = |o: &ShopOrder| o.lines.iter().chain(&o.extras).map(|l| l.qty * l.unit_gross).sum::<Decimal>() + o.shipping_gross;
        // Shopify: codice sconto ripartito sulle righe, una riga resa, spedizione scontata
        let o = parse_shopify(
            r#"{"orders":[{"id":1,"name":"2001","created_at":"2026-11-02T10:00:00Z","currency":"EUR","financial_status":"partially_refunded","taxes_included":true,"cancelled_at":null,
              "total_price":"178.00","current_total_price":"90.00","customer":{"email":"x@example.com","first_name":"Anna","last_name":"Neri"},
              "note_attributes":[{"name":"Codice Fiscale","value":"rssmra80a01h501u"},{"name":"PEC","value":"Anna@Pec.it"},{"name":"Codice destinatario","value":"abc1234"},{"name":"Regalo","value":"no"}],
              "shipping_address":{"first_name":"Ugo","last_name":"Bassi","address1":"Via Po 1","zip":"10121","city":"Torino","province_code":"TO"},
              "shipping_lines":[{"price":"10.00","discounted_price":"0.00","tax_lines":[{"rate":0.22,"price":"0.00"}]}],
              "line_items":[{"sku":"A","name":"Tazza","quantity":2,"current_quantity":1,"price":"100.00","total_discount":"0.00","discount_allocations":[{"amount":"20.00"}],"tax_lines":[{"rate":0.22,"price":"32.46"}]},
                            {"sku":"B","name":"Resa","quantity":1,"current_quantity":0,"price":"18.00","discount_allocations":[],"tax_lines":[]}]},
              {"id":2,"name":"2002","cancelled_at":"2026-11-03T10:00:00Z","line_items":[]}]}"#,
        )
        .unwrap();
        assert_eq!((o[0].lines.len(), o[0].lines[0].qty, o[0].lines[0].unit_gross), (1, dec("1"), dec("90")));
        assert_eq!((sum(&o[0]), o[0].total, o[0].cancelled, o[0].paid), (dec("90"), dec("90"), false, true));
        assert_eq!((o[0].customer.tax_code.as_str(), o[0].customer.pec.as_str(), o[0].customer.sdi_code.as_str()), ("RSSMRA80A01H501U", "anna@pec.it", "ABC1234"));
        assert_eq!(o[0].shipping_address, "Ugo Bassi, Via Po 1 10121 Torino TO");
        assert!(o[1].cancelled);
        // prezzi senza IVA: si aggiunge, e l'elenco vuoto delle imposte vuol dire esente
        let o = parse_shopify(r#"{"orders":[{"id":3,"name":"3","taxes_included":false,"total_price":"134.20","line_items":[{"sku":"A","name":"a","quantity":1,"price":"100.00","discount_allocations":[],"tax_lines":[{"rate":0.22,"price":"22.00"}]}],"shipping_lines":[{"price":"10.00","tax_lines":[{"rate":0.22,"price":"2.20"}]}]},
              {"id":4,"name":"4","taxes_included":true,"total_price":"5","line_items":[{"sku":"L","name":"l","quantity":1,"price":"5","tax_lines":[]}]}]}"#).unwrap();
        assert_eq!((sum(&o[0]), o[0].shipping_rate), (dec("134.20"), Some(dec("22"))));
        assert_eq!(o[1].lines[0].vat_rate, Some(Decimal::ZERO));

        // WooCommerce: commissione di contrassegno, sconto come voce, aliquota dalle imposte
        let woo = r#"[{"id":5,"number":"5","status":"processing","currency":"EUR","date_created":"2026-10-30T14:25:05","total":"17.18","shipping_total":"4.00","shipping_tax":"0.88",
          "billing":{"first_name":"Luca","last_name":"Verdi","partita_iva":"","country":"IT"},"tax_lines":[{"rate_id":3,"rate_percent":4,"tax_total":"0.02"},{"rate_id":1,"rate_percent":22}],
          "meta_data":[{"key":"is_vat_exempt","value":"no"},{"key":"_billing_partita_iva","value":"IT 12345678903"},{"key":"_billing_cfg_source","value":"web 123456789012"}],
          "line_items":[{"name":"Opuscolo","sku":"OP","quantity":1,"total":"0.40","total_tax":"0.02","taxes":[{"id":3,"total":"0.02"}]},{"name":"Vite","sku":"V","quantity":1,"total":"0.10","total_tax":"0.02"},{"name":"Libro","sku":"","quantity":1,"total":"10.00","total_tax":"0.40"}],
          "fee_lines":[{"name":"Contrassegno","total":"3.00","total_tax":"0.66"},{"name":"Sconto fedelta","total":"-2.00","total_tax":"-0.30"}],"refunds":[{"id":1,"total":"-1.50"}]},
          {"id":6,"status":"cancelled","line_items":[]}]"#;
        let o = parse_woocommerce(woo).unwrap();
        let rates: Vec<_> = o[0].lines.iter().map(|l| l.vat_rate).collect();
        assert_eq!(rates, [Some(dec("4")), Some(dec("22")), Some(dec("4"))]);
        assert_eq!(o[0].extras.len(), 2);
        assert_eq!(sum(&o[0]), dec("17.18"));
        assert_eq!((o[0].customer.vat_number.as_str(), o[0].customer.tax_code.as_str()), ("12345678903", ""));
        assert_eq!((o[0].refunded, o[0].shipping_rate, o[1].cancelled), (dec("1.50"), Some(dec("22")), true));

        // buono sconto di PrestaShop su aliquote diverse: ripartito
        let xml = PS_ORDERS.replace("<total_shipping_tax_incl>", "<total_discounts_tax_incl>10.00</total_discounts_tax_incl><carrier_tax_rate>22.000</carrier_tax_rate><total_shipping_tax_incl>").replace("66.100000", "56.100000");
        let o = prestashop_orders(&xml, &|id| id == "11", &mut |p| if p.starts_with("customers") { Ok(String::new()) } else { ps_fetch(p) }).unwrap();
        assert_eq!(o[0].extras.len(), 2);
        assert_eq!(o[0].extras.iter().map(|l| l.unit_gross).sum::<Decimal>(), dec("-10"));
        assert_eq!((sum(&o[0]), o[0].shipping_rate), (o[0].total, Some(dec("22"))));
        // cliente cancellato dal negozio: resta l'indirizzo dell'ordine
        assert_eq!((o[0].customer.last_name.as_str(), o[0].customer.email.as_str()), ("Bruni", ""));
    }

    #[test]
    fn magento_orders() {
        let o = parse_magento(MAGENTO).unwrap();
        assert_eq!(o.len(), 1);
        let o = &o[0];
        assert_eq!((o.id.as_str(), o.number.as_str()), ("3003", "000000123"));
        assert!(o.paid);
        assert_eq!(o.customer.address, "Via Roma 1 Scala B");
        assert_eq!((o.customer.province.as_str(), o.customer.tax_code.as_str()), ("MI", "GLLMRT85C41F205Z"));
        assert_eq!(o.shipping_address, "Via Verdi 3 20900 Monza MB");
        // la riga della variante del configurabile non si ripete
        assert_eq!(o.lines.len(), 2);
        assert_eq!(o.lines[0].unit_gross, Decimal::from_str("21.96").unwrap());
        assert_eq!(o.lines[0].vat_rate, Some(Decimal::from(22)));
        assert_eq!(o.lines[1].sku, "MAG01-L");
        assert_eq!(o.shipping_gross, Decimal::from_str("7.32").unwrap());
    }

    // Risposte XML come quelle del webservice PrestaShop (display=full).
    const PS_ORDERS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<prestashop xmlns:xlink="http://www.w3.org/1999/xlink"><orders>
<order><id><![CDATA[12]]></id><id_address_delivery><![CDATA[7]]></id_address_delivery><id_address_invoice><![CDATA[7]]></id_address_invoice>
<id_currency><![CDATA[1]]></id_currency><id_customer><![CDATA[4]]></id_customer><current_state><![CDATA[2]]></current_state>
<payment><![CDATA[Bonifico bancario]]></payment><valid><![CDATA[1]]></valid><reference><![CDATA[XKBKNABJK]]></reference>
<date_add><![CDATA[2026-11-03 18:20:11]]></date_add><total_paid><![CDATA[66.100000]]></total_paid><total_paid_tax_incl><![CDATA[66.100000]]></total_paid_tax_incl>
<total_shipping_tax_incl><![CDATA[7.000000]]></total_shipping_tax_incl>
<associations><order_rows nodeType="order_row" virtualNodes="0" api="order_details">
<order_row><id><![CDATA[30]]></id><product_id><![CDATA[5]]></product_id><product_quantity><![CDATA[2]]></product_quantity><product_name><![CDATA[Colla vinilica 1 kg]]></product_name>
<product_reference><![CDATA[COL01]]></product_reference><unit_price_tax_incl><![CDATA[9.760000]]></unit_price_tax_incl><unit_price_tax_excl><![CDATA[8.000000]]></unit_price_tax_excl></order_row>
<order_row><id><![CDATA[31]]></id><product_quantity><![CDATA[1]]></product_quantity><product_name><![CDATA[Manuale]]></product_name>
<product_reference><![CDATA[LIB01]]></product_reference><unit_price_tax_incl><![CDATA[39.580000]]></unit_price_tax_incl><unit_price_tax_excl><![CDATA[39.580000]]></unit_price_tax_excl></order_row>
</order_rows></associations></order>
<order><id><![CDATA[11]]></id><id_address_invoice><![CDATA[6]]></id_address_invoice><id_customer><![CDATA[3]]></id_customer></order>
</orders></prestashop>"#;

    fn ps_fetch(path: &str) -> Result<String, String> {
        let body = match path {
            "addresses/7" => "<address><id>7</id><firstname><![CDATA[Paolo]]></firstname><lastname><![CDATA[Bruni]]></lastname><company/><address1><![CDATA[Via Garibaldi 8]]></address1><address2/><postcode>40121</postcode><city>Bologna</city><id_state>58</id_state><id_country>10</id_country><phone/><phone_mobile>347 000</phone_mobile><vat_number/><dni>BRNPLA70A01A944K</dni></address>",
            "customers/4" => "<customer><id>4</id><email><![CDATA[paolo@example.com]]></email><firstname>Paolo</firstname><lastname>Bruni</lastname></customer>",
            "countries/10" => "<country><id>10</id><iso_code>IT</iso_code></country>",
            "states/58" => "<state><id>58</id><iso_code>BO</iso_code></state>",
            "currencies/1" => "<currency><id>1</id><iso_code>EUR</iso_code></currency>",
            other => return Err(format!("non previsto: {}", other)),
        };
        Ok(format!("<?xml version=\"1.0\"?><prestashop>{}</prestashop>", body))
    }

    #[test]
    fn prestashop_orders_with_addresses() {
        let mut asked = Vec::new();
        let mut fetch = |p: &str| {
            asked.push(p.to_string());
            ps_fetch(p)
        };
        // l'ordine 11 è già stato importato: non si leggono i suoi indirizzi
        let o = prestashop_orders(PS_ORDERS, &|id| id == "11", &mut fetch).unwrap();
        assert_eq!(o.len(), 1);
        let o = &o[0];
        assert_eq!((o.number.as_str(), o.currency.as_str()), ("12", "EUR"));
        assert!(o.paid);
        assert_eq!(o.customer.email, "paolo@example.com");
        assert_eq!((o.customer.city.as_str(), o.customer.province.as_str(), o.customer.country.as_str()), ("Bologna", "BO", "IT"));
        assert_eq!((o.customer.phone.as_str(), o.customer.tax_code.as_str()), ("347 000", "BRNPLA70A01A944K"));
        assert_eq!(o.lines.len(), 2);
        assert_eq!((o.lines[0].sku.as_str(), o.lines[0].qty, o.lines[0].unit_gross), ("COL01", Decimal::from(2), Decimal::from_str("9.76").unwrap()));
        assert_eq!(o.lines[0].vat_rate, Some(Decimal::from(22)));
        assert_eq!(o.lines[1].vat_rate, Some(Decimal::ZERO));
        assert_eq!(o.shipping_gross, Decimal::from(7));
        assert!(o.note.contains("XKBKNABJK"));
        // stesso indirizzo per fattura e consegna: letto una volta
        assert_eq!(asked.iter().filter(|p| p.starts_with("addresses/")).count(), 1);
        assert!(!asked.iter().any(|p| p.contains("/6") || p.contains("/3")));
    }

    #[test]
    fn pagine_token_e_articoli_gia_presenti() {
        let h = r#"<https://n.myshopify.com/admin/api/2026-10/orders.json?limit=250&page_info=abc>; rel="next", <https://n.myshopify.com/admin/api/2026-10/orders.json?page_info=zzz>; rel="previous""#;
        assert_eq!(next_link(h).as_deref(), Some("https://n.myshopify.com/admin/api/2026-10/orders.json?limit=250&page_info=abc"));
        assert_eq!(next_link(r#"<https://x/orders?page_info=zzz>; rel="previous""#), None);
        assert_eq!(shopify_token(r#"{"access_token":"f85632530bf277ec9ac6f649fc327f17","scope":"read_orders","expires_in":86399}"#).unwrap(), "f85632530bf277ec9ac6f649fc327f17");
        assert!(shopify_token(r#"{"error":"shop_not_permitted","error_description":"Client credentials cannot be performed on this shop."}"#).unwrap_err().contains("Client credentials"));
        let v = shopify_variants(r#"{"products":[{"id":1072481050,"variants":[{"id":1070325031,"sku":"SED01"},{"id":1070325032,"sku":""}]}]}"#).unwrap();
        assert_eq!(v, vec![("SED01".to_string(), "1070325031".to_string())]);
        assert_eq!(woocommerce_product_id(r#"[{"id":794,"sku":"SED01"}]"#).as_deref(), Some("794"));
        assert_eq!(woocommerce_product_id("[]"), None);
        let p = ShopProduct { sku: "SED01".into(), name: "Sedia".into(), gross_price: Decimal::from_str("149.9").unwrap(), stock: None, description: String::new() };
        assert_eq!(shopify_variant_json("1070325031", &p), r#"{"variant":{"id":1070325031,"price":"149.90"}}"#);
        // l'aggiornamento su WooCommerce non tocca nome e descrizione
        assert_eq!(woocommerce_update_json(&p), r#"{"regular_price":"149.90"}"#);
        let with_stock = ShopProduct { stock: Some(Decimal::from_str("7.5").unwrap()), ..p };
        assert_eq!(woocommerce_update_json(&with_stock), r#"{"manage_stock":true,"regular_price":"149.90","stock_quantity":7}"#);
    }
}
