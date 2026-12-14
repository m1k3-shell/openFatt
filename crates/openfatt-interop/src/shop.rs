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
    pub shipping_gross: Decimal,
    pub total: Decimal,
    pub paid: bool,
    pub payment_method: String,
    pub note: String,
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

fn meta(order: &Value, keys: &[&str]) -> String {
    let Some(Value::Array(m)) = order.get("meta_data") else { return String::new() };
    for item in m {
        let k = s(item, "key").to_lowercase();
        if keys.iter().any(|x| k.contains(x)) {
            return s(item, "value");
        }
    }
    String::new()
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
        let mut lines = Vec::new();
        if let Some(Value::Array(items)) = o.get("line_items") {
            for it in items {
                let qty = d(it, "quantity");
                let net = d(it, "total");
                let tax = d(it, "total_tax");
                let unit = if qty.is_zero() { Decimal::ZERO } else { openfatt_core::money::round_dp((net + tax) / qty, 4) };
                let rate = if net.is_zero() { None } else { Some(openfatt_core::money::round_dp(tax / net * Decimal::ONE_HUNDRED, 0)) };
                lines.push(ShopLine { sku: s(it, "sku"), name: s(it, "name"), qty, unit_gross: unit, vat_rate: rate });
            }
        }
        let ship_addr: Vec<String> = ["address_1", "postcode", "city", "state"].iter().map(|k| s(&sh, k)).filter(|x| !x.is_empty()).collect();
        out.push(ShopOrder {
            id: s(&o, "id"),
            number: { let n = s(&o, "number"); if n.is_empty() { s(&o, "id") } else { n } },
            date: date_of(&s(&o, "date_created")),
            status: s(&o, "status"),
            currency: s(&o, "currency"),
            customer: ShopCustomer {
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
                vat_number: meta(&o, &["vat", "partita_iva", "piva"]),
                tax_code: meta(&o, &["codice_fiscale", "fiscal", "cf"]),
            },
            shipping_address: ship_addr.join(" "),
            lines,
            shipping_gross: d(&o, "shipping_total") + d(&o, "shipping_tax"),
            total: d(&o, "total"),
            paid: !s(&o, "date_paid").is_empty() || o.get("set_paid").and_then(|x| x.as_bool()).unwrap_or(false),
            payment_method: s(&o, "payment_method_title"),
            note: s(&o, "customer_note"),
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
        let mut lines = Vec::new();
        if let Some(Value::Array(items)) = o.get("line_items") {
            for it in items {
                let qty = d(it, "quantity");
                let price = d(it, "price");
                let disc = d(it, "total_discount");
                let rate = it.get("tax_lines").and_then(|t| t.as_array()).and_then(|t| t.first()).map(|t| openfatt_core::money::round_dp(d(t, "rate") * Decimal::ONE_HUNDRED, 2));
                // con taxes_included i prezzi sono IVA inclusa
                let included = o.get("taxes_included").and_then(|x| x.as_bool()).unwrap_or(true);
                let mut unit = if qty.is_zero() { Decimal::ZERO } else { price - disc / qty };
                if !included {
                    if let Some(r) = rate {
                        unit = unit * (Decimal::ONE + r / Decimal::ONE_HUNDRED);
                    }
                }
                lines.push(ShopLine { sku: s(it, "sku"), name: s(it, "name"), qty, unit_gross: openfatt_core::money::round_dp(unit, 4), vat_rate: rate });
            }
        }
        let shipping: Decimal = o.get("shipping_lines").and_then(|x| x.as_array()).map(|a| a.iter().map(|l| d(l, "price")).sum()).unwrap_or_default();
        let ship_addr: Vec<String> = ["address1", "zip", "city", "province_code"].iter().map(|k| s(&sh, k)).filter(|x| !x.is_empty()).collect();
        let cust = o.get("customer").cloned().unwrap_or(Value::Null);
        out.push(ShopOrder {
            id: s(&o, "id"),
            number: { let n = s(&o, "name"); if n.is_empty() { s(&o, "order_number") } else { n.trim_start_matches('#').to_string() } },
            date: date_of(&s(&o, "created_at")),
            status: s(&o, "fulfillment_status"),
            currency: s(&o, "currency"),
            customer: ShopCustomer {
                email: { let e = s(&o, "email"); if e.is_empty() { s(&cust, "email") } else { e } },
                first_name: s(&b, "first_name"),
                last_name: s(&b, "last_name"),
                company: s(&b, "company"),
                address: [s(&b, "address1"), s(&b, "address2")].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" "),
                city: s(&b, "city"),
                zip: s(&b, "zip"),
                province: s(&b, "province_code"),
                country: s(&b, "country_code"),
                phone: s(&b, "phone"),
                vat_number: String::new(),
                tax_code: String::new(),
            },
            shipping_address: ship_addr.join(" "),
            lines,
            shipping_gross: shipping,
            total: d(&o, "total_price"),
            paid: s(&o, "financial_status") == "paid",
            payment_method: o.get("payment_gateway_names").and_then(|x| x.as_array()).and_then(|a| a.first()).and_then(|x| x.as_str()).unwrap_or("").to_string(),
            note: s(&o, "note"),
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
        if let Some(Value::Array(items)) = o.get("items") {
            for it in items.iter().filter(|it| it.get("parent_item_id").is_none_or(|p| p.is_null())) {
                let qty = d(it, "qty_ordered");
                let gross = d(it, "price_incl_tax");
                let disc = d(it, "discount_amount");
                let unit = if qty.is_zero() { gross } else { openfatt_core::money::round_dp(gross - disc / qty, 4) };
                let rate = it.get("tax_percent").filter(|x| !x.is_null()).map(|_| d(it, "tax_percent"));
                lines.push(ShopLine { sku: s(it, "sku"), name: s(it, "name"), qty, unit_gross: unit, vat_rate: rate });
            }
        }
        let ship_addr: Vec<String> = [street(&sh), s(&sh, "postcode"), s(&sh, "city"), s(&sh, "region_code")].into_iter().filter(|x| !x.is_empty()).collect();
        let total = d(&o, "grand_total");
        out.push(ShopOrder {
            id: s(&o, "entity_id"),
            number: { let n = s(&o, "increment_id"); if n.is_empty() { s(&o, "entity_id") } else { n } },
            date: date_of(&s(&o, "created_at")),
            status: s(&o, "status"),
            currency: s(&o, "order_currency_code"),
            customer: ShopCustomer {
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
                vat_number: s(&b, "vat_id"),
                tax_code: s(&o, "customer_taxvat"),
            },
            shipping_address: ship_addr.join(" "),
            lines,
            shipping_gross: d(&o, "shipping_incl_tax"),
            total,
            paid: !total.is_zero() && d(&o, "total_paid") >= total,
            payment_method: o.pointer("/payment/method").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            note: String::new(),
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
        let x = prestashop_resource(&fetch(&path)?, tag)?;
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
        let ship: Vec<String> = [street(&del), a(&del, "postcode"), a(&del, "city")].into_iter().filter(|x| !x.is_empty()).collect();
        let phone = if a(&inv, "phone").is_empty() { a(&inv, "phone_mobile") } else { a(&inv, "phone") };
        let total = { let t = dec_of(&v("total_paid_tax_incl")); if t.is_zero() { dec_of(&v("total_paid")) } else { t } };
        let reference = v("reference");
        out.push(ShopOrder {
            id: id.clone(),
            number: id.clone(),
            date: date_of(&v("date_add")),
            status: v("current_state"),
            currency,
            customer: ShopCustomer {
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
                vat_number: a(&inv, "vat_number"),
                tax_code: a(&inv, "dni"),
            },
            shipping_address: ship.join(" "),
            lines,
            shipping_gross: dec_of(&v("total_shipping_tax_incl")),
            total,
            paid: v("valid") == "1",
            payment_method: v("payment"),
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
