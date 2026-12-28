use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};
use rust_decimal::Decimal;

use openfatt_core::calc;
use openfatt_core::model::{DocKind, Product, StockMove, Tracking};

use crate::{date_from_sql, date_to_sql, dec_from_sql, dec_to_sql, now_sql, Result, Store, StoreError};

/// Articolo trovato da una lettura, con i dati variabili del codice se c'erano.
#[derive(Debug, Clone)]
pub struct ScanHit {
    pub product: Product,
    pub variant: String,
    pub scan: Option<openfatt_core::scan::ScannedCode>,
}

impl ScanHit {
    /// Quantità della riga: dal codice (peso, pezzi) moltiplicata per quella digitata.
    pub fn qty(&self, typed: Decimal) -> Decimal {
        self.scan.as_ref().and_then(|s| s.qty).map(|q| q * typed).unwrap_or(typed)
    }
    /// Prezzo unitario dall'etichetta (IVA compresa). Con peso e importo insieme (bilance,
    /// GS1-128 310n + 392n) l'importo è per tutta l'etichetta: prezzo = importo / peso, così
    /// il totale della riga torna all'importo stampato.
    pub fn label_unit_price(&self) -> Option<Decimal> {
        let s = self.scan.as_ref()?;
        let amount = s.amount?;
        match s.qty {
            Some(q) if !q.is_zero() => Some((amount / q).round_dp(6)),
            _ => Some(amount),
        }
    }
    /// La riga va tenuta a parte: peso, prezzo, lotto o seriale diversi a ogni lettura.
    pub fn distinct_line(&self) -> bool {
        self.scan.as_ref().is_some_and(|s| s.qty.is_some() || s.amount.is_some() || !s.lot.is_empty() || !s.serial.is_empty())
    }
    /// Applica lotto, scadenza e seriale del codice alla riga.
    pub fn apply_tracking(&self, l: &mut openfatt_core::model::DocLine) {
        let Some(s) = &self.scan else { return };
        if !s.lot.is_empty() && self.product.tracking == Tracking::Lot {
            l.lot = s.lot.clone();
            l.lot_expiry = s.expiry;
        }
        if !s.serial.is_empty() && self.product.tracking == Tracking::Serial && !l.serials.contains(&s.serial) {
            l.serials.push(s.serial.clone());
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StockRow {
    pub product: Product,
    pub stock: Decimal,
    /// Quantità impegnata da ordini clienti emessi e non ancora evasi.
    pub ordered_by_customers: Decimal,
    /// Quantità in arrivo da ordini fornitori emessi e non ancora ricevuti.
    pub incoming: Decimal,
    pub value: Decimal,
    pub under_min: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StockState {
    #[default]
    Regular,
    UnderMin,
    OutOfStock,
}

impl StockState {
    pub fn label(self) -> &'static str {
        match self {
            StockState::Regular => "Regolare",
            StockState::UnderMin => "Sotto scorta",
            StockState::OutOfStock => "Esaurito",
        }
    }
}

/// Situazione di magazzino di un articolo.
#[derive(Debug, Clone, Default)]
pub struct StockInfo {
    pub state: StockState,
    pub stock: Decimal,
    pub loaded: Decimal,
    pub unloaded: Decimal,
    /// Impegnata da ordini clienti emessi e non evasi
    pub committed: Decimal,
    /// Disponibile: giacenza meno impegnata
    pub available: Decimal,
    /// In arrivo da ordini fornitori
    pub incoming: Decimal,
    pub monthly_sales: Decimal,
    pub run_out: Option<chrono::NaiveDate>,
    pub next_order: Option<chrono::NaiveDate>,
    pub first_load: Option<chrono::NaiveDate>,
    pub last_load: Option<chrono::NaiveDate>,
    pub last_unload: Option<chrono::NaiveDate>,
    pub avg_cost: Option<Decimal>,
    pub last_cost: Option<Decimal>,
    pub avg_sale: Option<Decimal>,
}

impl Store {
    pub fn products(&self, search: &str, include_inactive: bool) -> Result<Vec<Product>> {
        self.products_page(search, include_inactive, usize::MAX)
    }

    /// Come `products`, ma al massimo `limit` articoli: per le ricerche mentre si scrive.
    /// Con molti articoli i codici che iniziano con il testo cercato vengono prima.
    /// La ricerca guarda codice, descrizione, categoria e codice a barre; se lì non c'è niente,
    /// anche codici dei fornitori, produttore, ubicazione e note.
    pub fn products_page(&self, search: &str, include_inactive: bool, limit: usize) -> Result<Vec<Product>> {
        let found = self.products_where(search, include_inactive, limit, "trova(?1, code, description, category) OR barcode = ?1")?;
        if found.is_empty() && !search.trim().is_empty() {
            return self.products_where(search, include_inactive, limit, "trova_dati(?1, 'A', data)");
        }
        Ok(found)
    }

    fn products_where(&self, search: &str, include_inactive: bool, limit: usize, test: &str) -> Result<Vec<Product>> {
        let prefix = format!("{}%", search.trim());
        let limit = limit.min(i64::MAX as usize) as i64;
        let mut st = self.conn().prepare_cached(&format!(
            "SELECT id, version, data FROM products
             WHERE (?1 = '' OR {})
               AND (?2 = 1 OR active = 1)
             ORDER BY CASE WHEN ?1 <> '' AND code LIKE ?4 THEN 0 ELSE 1 END, code COLLATE NOCASE
             LIMIT ?3",
            test
        ))?;
        let rows = st.query_map(params![search.trim(), include_inactive as i64, limit, prefix], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, version, data) = row?;
            let mut p: Product = serde_json::from_str(&data)?;
            p.id = id;
            p.version = version;
            out.push(p);
        }
        Ok(out)
    }

    pub fn product(&self, id: i64) -> Result<Option<Product>> {
        let row: Option<(i64, String)> = self
            .conn()
            .query_row("SELECT version, data FROM products WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        Ok(match row {
            None => None,
            Some((v, d)) => {
                let mut p: Product = serde_json::from_str(&d)?;
                p.id = id;
                p.version = v;
                Some(p)
            }
        })
    }

    /// Ricerca per codice, codice a barre o codice a barre di variante.
    /// Restituisce l'articolo e la variante riconosciuta (vuota se generico).
    pub fn find_by_code(&self, code: &str) -> Result<Option<(Product, String)>> {
        if let Some(p) = self.product_by_code(code)? {
            return Ok(Some((p, String::new())));
        }
        let row: Option<(i64, String)> = self
            .conn()
            .query_row("SELECT product_id, variant FROM product_barcodes WHERE barcode = ?1", [code.trim()], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((id, variant)) = row {
            return Ok(self.product(id)?.map(|p| (p, variant)));
        }
        // codice scritto a mano: maiuscole e minuscole non contano, se l'articolo è uno solo
        let ids: Vec<i64> = {
            let conn = self.conn();
            let mut st = conn.prepare_cached("SELECT id FROM products WHERE code = ?1 COLLATE NOCASE LIMIT 2")?;
            let ids = st.query_map([code.trim()], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            ids
        };
        match ids[..] {
            [id] => Ok(self.product(id)?.map(|p| (p, String::new()))),
            _ => Ok(None),
        }
    }

    /// Regole delle etichette a peso o prezzo variabile delle bilance.
    pub fn scale_rules(&self) -> Result<Vec<openfatt_core::scan::ScaleRule>> {
        self.get_setting("scale_barcodes")
    }

    pub fn set_scale_rules(&self, rules: &[openfatt_core::scan::ScaleRule]) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for r in rules {
            if let Some(p) = r.problem() {
                return Err(StoreError::Invalid(format!("Prefisso {}: {}", r.prefix, p)));
            }
            if !seen.insert(r.prefix.trim().to_string()) {
                return Err(StoreError::Invalid(format!("Prefisso {} presente due volte", r.prefix)));
            }
        }
        self.set_setting("scale_barcodes", &rules.to_vec())
    }

    /// Carattere che il lettore manda al posto del separatore GS dei codici GS1-128.
    /// I lettori "a tastiera" non possono scrivere il GS: è un carattere di controllo e le
    /// caselle di testo lo scartano. Si configurano per mandare un carattere stampabile che
    /// nei dati GS1 non compare, come `|`, `~` o `#`.
    pub fn gs1_separator(&self) -> Result<String> {
        self.get_setting("gs1_separator")
    }

    pub fn set_gs1_separator(&self, sep: &str) -> Result<()> {
        let sep = sep.trim();
        let mut chars = sep.chars();
        if let Some(c) = chars.next() {
            // caratteri ammessi nei dati GS1 (insieme 82): non possono fare da separatore
            let cset82 = openfatt_core::scan::is_cset82(c);
            if chars.next().is_some() || cset82 || !c.is_ascii_graphic() {
                return Err(StoreError::Invalid(format!("'{}' non va bene come separatore GS1: un solo carattere fra | ~ # ^ [ ] {{ }}", sep)));
            }
        }
        self.set_setting("gs1_separator", &sep.to_string())
    }

    /// Codice letto dal lettore: prima così com'è (codice, codice a barre, variante), poi
    /// come etichetta della bilancia (EAN-13 20-29 con peso o prezzo) o GS1-128 (GTIN con
    /// lotto, scadenza, seriale, quantità o peso).
    pub fn find_scanned(&self, code: &str) -> Result<Option<ScanHit>> {
        if let Some((product, variant)) = self.find_by_code(code)? {
            return Ok(Some(ScanHit { product, variant, scan: None }));
        }
        let rules = self.scale_rules()?;
        let code = match self.gs1_separator()?.chars().next() {
            Some(c) => code.replace(c, &char::from(0x1d).to_string()),
            None => code.to_string(),
        };
        let Some(scan) = openfatt_core::scan::parse(&code, &rules) else { return Ok(None) };
        for key in &scan.lookup {
            if let Some((product, variant)) = self.find_by_code(key)? {
                return Ok(Some(ScanHit { product, variant, scan: Some(scan) }));
            }
        }
        Ok(None)
    }

    /// Ricerca esatta per codice o codice a barre (lettore barcode).
    pub fn product_by_code(&self, code: &str) -> Result<Option<Product>> {
        let id: Option<i64> = self
            .conn()
            .query_row(
                "SELECT id FROM products WHERE code = ?1 OR (barcode <> '' AND barcode = ?1) LIMIT 1",
                [code.trim()],
                |r| r.get(0),
            )
            .optional()?;
        match id {
            Some(id) => self.product(id),
            None => Ok(None),
        }
    }

    /// Modifica più articoli insieme: tutte le modifiche o nessuna.
    pub fn update_products(&self, ids: &[i64], f: impl Fn(&mut Product)) -> Result<usize> {
        let _g = self.need(crate::Area::Registry)?;
        let tx = self.begin()?;
        let mut n = 0;
        for id in ids {
            if let Some(mut p) = self.product(*id)? {
                f(&mut p);
                // con molti articoli si dice quale ha fermato la modifica
                self.save_product(&p).map_err(|e| match e {
                    StoreError::Invalid(t) => StoreError::Invalid(format!("{} {}: {}. Nessun articolo è stato modificato", p.code, p.description, t)),
                    e => e,
                })?;
                n += 1;
            }
        }
        self.audit("product", 0, "bulk_update", &openfatt_core::count(n, "articolo", "articoli"))?;
        tx.commit()?;
        Ok(n)
    }

    /// Articolo (diverso da `except`) che usa già il codice a barre, come codice principale o
    /// di una variante: due articoli con lo stesso codice renderebbero incerto il lettore.
    pub fn barcode_owner(&self, code: &str, except: i64) -> Result<Option<Product>> {
        let code = code.trim();
        if code.is_empty() {
            return Ok(None);
        }
        let id: Option<i64> = self
            .conn()
            .query_row(
                "SELECT id FROM products WHERE barcode = ?1 AND id <> ?2
                 UNION SELECT product_id FROM product_barcodes WHERE barcode = ?1 AND product_id <> ?2 LIMIT 1",
                params![code, except],
                |r| r.get(0),
            )
            .optional()?;
        match id {
            Some(id) => self.product(id),
            None => Ok(None),
        }
    }

    /// Dà all'articolo il codice a barre letto (al posto di quello che aveva).
    pub fn set_product_barcode(&self, id: i64, code: &str) -> Result<Product> {
        let mut p = self.product(id)?.ok_or_else(|| StoreError::NotFound("articolo".into()))?;
        p.barcode = code.trim().to_string();
        self.save_product(&p)
    }

    pub fn save_product(&self, p: &Product) -> Result<Product> {
        let _g = self.need(crate::Area::Registry)?;
        let mut p = p.clone();
        p.code = p.code.trim().to_string();
        p.barcode = p.barcode.trim().to_string();
        // si controlla solo un codice nuovo o cambiato: negli archivi di prima due articoli
        // possono avere lo stesso codice, e devono restare modificabili
        let stored: Option<Option<String>> = if p.id == 0 { None } else { self.conn().query_row("SELECT barcode FROM products WHERE id = ?1", params![p.id], |r| r.get(0)).optional()? };
        let changed = stored.flatten().map(|b| b.trim() != p.barcode).unwrap_or(true);
        if changed {
            if let Some(o) = self.barcode_owner(&p.barcode, p.id)? {
                return Err(StoreError::Invalid(format!("Il codice a barre {} è già usato da {} {}", p.barcode, o.code, o.description)));
            }
        }
        if p.description.trim().is_empty() {
            return Err(StoreError::Invalid("La descrizione dell'articolo è obbligatoria".into()));
        }
        // "Vini >  Rossi > " diventa "Vini > Rossi"
        p.category = p.category.split('>').map(|c| c.trim()).filter(|c| !c.is_empty()).collect::<Vec<_>>().join(" > ");
        let tx = self.begin()?;
        while p.code.is_empty() {
            // un codice già scritto a mano (o importato) si salta
            let code = format!("ART{:05}", self.next_counter("product_code")?);
            let used: i64 = self.conn().query_row("SELECT COUNT(*) FROM products WHERE code = ?1 COLLATE NOCASE", [&code], |r| r.get(0))?;
            if used == 0 {
                p.code = code;
            }
        }
        p.other_suppliers.retain(|s| s.supplier_id != 0 && Some(s.supplier_id) != p.supplier_id);
        if p.is_service {
            p.manage_stock = false;
            p.tracking = Tracking::None;
        }
        // codici a barre delle varianti: univoci e riferiti a varianti esistenti
        let combos = p.variants.combinations();
        p.variants.barcodes.retain(|b| !b.barcode.trim().is_empty() && combos.contains(&b.variant));
        for b in &p.variants.barcodes {
            let other: Option<i64> = self
                .conn()
                .query_row(
                    "SELECT product_id FROM product_barcodes WHERE barcode = ?1 AND product_id <> ?2
                     UNION SELECT id FROM products WHERE barcode = ?1 AND id <> ?2 LIMIT 1",
                    params![b.barcode.trim(), p.id],
                    |r| r.get(0),
                )
                .optional()?;
            if other.is_some() {
                return Err(StoreError::Invalid(format!("Il codice a barre {} è già usato da un altro articolo", b.barcode)));
            }
        }
        let data = serde_json::to_string(&p)?;
        let taken = |e: rusqlite::Error, code: &str| match e {
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => StoreError::Invalid(format!("Esiste già un articolo con codice '{}'", code)),
            other => StoreError::Db(other),
        };
        if p.id == 0 {
            let id = self.new_row_id("products")?;
            self.conn()
                .execute(
                    "INSERT INTO products(code, description, barcode, category, active, version, data, updated_at, id)
                     VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8)",
                    params![p.code, p.description, p.barcode, p.category, p.active as i64, data, now_sql(), id],
                )
                .map_err(|e| taken(e, &p.code))?;
            p.id = id;
            p.version = 1;
            self.write_variant_barcodes(&p)?;
            self.audit("product", p.id, "insert", &p.code)?;
        } else {
            let n = self.conn().execute(
                "UPDATE products SET code=?1, description=?2, barcode=?3, category=?4, active=?5, version=version+1, data=?6, updated_at=?7
                 WHERE id=?8 AND version=?9",
                params![p.code, p.description, p.barcode, p.category, p.active as i64, data, now_sql(), p.id, p.version],
            )
            .map_err(|e| taken(e, &p.code))?;
            if n == 0 {
                return Err(StoreError::Conflict(format!("L'articolo '{}' è stato modificato altrove: ricaricare", p.code)));
            }
            p.version += 1;
            self.write_variant_barcodes(&p)?;
            self.audit("product", p.id, "update", &p.code)?;
        }
        tx.commit()?;
        Ok(p)
    }

    /// Elimina un articolo mai usato (resta nel cestino).
    pub fn delete_product(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::Registry)?;
        let p = self.product(id)?.ok_or_else(|| StoreError::NotFound("articolo".into()))?;
        let tx = self.begin()?;
        let used: i64 = self.conn().query_row(
            "SELECT (SELECT COUNT(*) FROM doc_lines WHERE product_id = ?1) + (SELECT COUNT(*) FROM stock_moves WHERE product_id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if used > 0 {
            return Err(StoreError::Invalid("L'articolo ha movimenti o righe di documento: si può solo disattivare".into()));
        }
        let kit: Option<String> = self
            .conn()
            .query_row(
                "SELECT p.code FROM products p, json_each(p.data, '$.components') j WHERE json_extract(j.value, '$.product_id') = ?1 AND p.id <> ?1 ORDER BY p.code LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(code) = kit {
            return Err(StoreError::Invalid(format!("L'articolo è un componente di {}: toglierlo prima da lì, oppure disattivarlo", code)));
        }
        let counted: i64 = self.conn().query_row("SELECT COUNT(*) FROM inventory_lines WHERE product_id = ?1", [id], |r| r.get(0))?;
        if counted > 0 {
            return Err(StoreError::Invalid("L'articolo è in un inventario: si può solo disattivare".into()));
        }
        self.trash_product(&p)?;
        self.conn().execute("DELETE FROM products WHERE id = ?1", [id])?;
        self.audit("product", id, "delete", &p.code)?;
        tx.commit()
    }

    // ------------------------------------------------------------------
    // Magazzino
    // ------------------------------------------------------------------

    pub fn stock_of(&self, product_id: i64) -> Result<Decimal> {
        let mut st = self.conn().prepare("SELECT qty FROM stock_moves WHERE product_id = ?1")?;
        let rows = st.query_map([product_id], |r| r.get::<_, String>(0))?;
        let mut total = Decimal::ZERO;
        for r in rows {
            total += dec_from_sql(Some(r?));
        }
        Ok(total)
    }

    /// Giacenza di tutti gli articoli (somma dei movimenti), in una sola lettura.
    pub fn stock_levels(&self) -> Result<HashMap<i64, Decimal>> {
        self.stock_map()
    }

    pub(crate) fn stock_map(&self) -> Result<HashMap<i64, Decimal>> {
        let mut st = self.conn().prepare("SELECT product_id, qty FROM stock_moves")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut m: HashMap<i64, Decimal> = HashMap::new();
        for r in rows {
            let (id, q) = r?;
            *m.entry(id).or_default() += dec_from_sql(Some(q));
        }
        Ok(m)
    }

    /// Quantità residue da evadere degli ordini emessi, per articolo.
    /// Le righe con la spunta "in arrivo" o "impegnata" tolta non contano.
    fn open_orders(&self, kind: &str, product: Option<i64>) -> Result<HashMap<i64, Decimal>> {
        let mut st = self.conn().prepare(
            "SELECT json_extract(j.value, '$.id'), json_extract(j.value, '$.product_id'), json_extract(j.value, '$.qty'),
                    json_extract(j.value, '$.arrived_qty'), COALESCE(json_extract(j.value, '$.not_incoming'), 0)
             FROM documents d, json_each(d.data, '$.lines') j
             WHERE d.kind = ?1 AND d.status = 'EMESSO' AND json_extract(j.value, '$.product_id') IS NOT NULL
               AND (?2 IS NULL OR json_extract(j.value, '$.product_id') = ?2)",
        )?;
        let rows = st.query_map(params![kind, product], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, i64>(4)?)))?;
        let mut m: HashMap<i64, Decimal> = HashMap::new();
        for r in rows {
            let (line_id, pid, q, arrived, excluded) = r?;
            if excluded != 0 {
                continue;
            }
            let residual = dec_from_sql(Some(q)) - dec_from_sql(arrived) - self.fulfilled_qty(line_id)?;
            if residual > Decimal::ZERO {
                *m.entry(pid).or_default() += residual;
            }
        }
        Ok(m)
    }

    /// Stato completo del magazzino di un articolo: quantità, andamento, date e valori.
    pub fn stock_info(&self, product: &Product, today: chrono::NaiveDate) -> Result<StockInfo> {
        let mut info = StockInfo::default();
        let mut st = self.conn().prepare("SELECT date, qty, unit_value FROM stock_moves WHERE product_id = ?1 ORDER BY date, id")?;
        let rows = st.query_map([product.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))?;
        let (mut value, mut valued) = (Decimal::ZERO, Decimal::ZERO);
        for row in rows {
            let (date, qty, unit) = row?;
            let (date, qty, unit) = (date_from_sql(&date), dec_from_sql(Some(qty)), dec_from_sql(unit));
            info.stock += qty;
            if qty > Decimal::ZERO {
                info.loaded += qty;
                info.first_load = info.first_load.or(Some(date));
                info.last_load = Some(date);
                if unit > Decimal::ZERO {
                    value += qty * unit;
                    valued += qty;
                    info.last_cost = Some(unit);
                }
            } else if qty < Decimal::ZERO {
                info.unloaded -= qty;
                info.last_unload = Some(date);
            }
        }
        if !valued.is_zero() {
            info.avg_cost = Some((value / valued).round_dp(4));
        }
        info.committed = self.open_orders("ORC", Some(product.id))?.get(&product.id).copied().unwrap_or_default();
        info.incoming = self.open_orders("ORF", Some(product.id))?.get(&product.id).copied().unwrap_or_default();
        info.available = info.stock - info.committed;
        const DAYS_PER_MONTH: f64 = 30.4375;
        let days_in_stock = info.first_load.map(|d| (today - d).num_days()).unwrap_or(0).max(31);
        if info.first_load.is_some() {
            let months = Decimal::from(days_in_stock) / Decimal::try_from(DAYS_PER_MONTH).unwrap_or(Decimal::from(30));
            info.monthly_sales = (info.unloaded / months).round_dp(4);
        }
        if info.monthly_sales > Decimal::ZERO && info.available > Decimal::ZERO {
            let per_day = info.monthly_sales / Decimal::try_from(DAYS_PER_MONTH).unwrap_or(Decimal::from(30));
            let days = |q: Decimal| rust_decimal::prelude::ToPrimitive::to_i64(&(q / per_day)).unwrap_or(0);
            info.run_out = Some(today + chrono::Duration::days(days(info.available)));
            let above_min = (info.available - product.min_stock).max(Decimal::ZERO);
            info.next_order = Some(today + chrono::Duration::days((days(above_min) - product.order_days as i64).max(0)));
        }
        info.avg_sale = self.average_sale_price(product.id)?;
        info.state = if info.stock <= Decimal::ZERO {
            StockState::OutOfStock
        } else if !product.min_stock.is_zero() && info.available < product.min_stock {
            StockState::UnderMin
        } else {
            StockState::Regular
        };
        Ok(info)
    }

    /// Prezzo medio netto di vendita, ponderato sulle quantità dei documenti emessi.
    fn average_sale_price(&self, product_id: i64) -> Result<Option<Decimal>> {
        let mut st = self.conn().prepare(
            "SELECT json_extract(j.value, '$.qty'), json_extract(j.value, '$.unit_price'), COALESCE(json_extract(j.value, '$.discounts'), ''),
                    COALESCE(json_extract(j.value, '$.vat.rate'), '0'), COALESCE(json_extract(d.data, '$.prices_include_vat'), 0), d.kind
             FROM doc_lines l JOIN documents d ON d.id = l.document_id, json_each(d.data, '$.lines') j
             WHERE l.product_id = ?1 AND d.status = 'EMESSO' AND json_extract(j.value, '$.id') = l.id
               AND EXISTS (SELECT 1 FROM stock_moves m WHERE m.document_id = d.id AND m.product_id = l.product_id)",
        )?;
        let rows = st.query_map([product_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?, r.get::<_, String>(5)?)))?;
        let (mut amount, mut qty) = (Decimal::ZERO, Decimal::ZERO);
        for row in rows {
            let (q, price, discounts, rate, gross, kind) = row?;
            let kind = DocKind::from_code(&kind).unwrap_or_default();
            if kind.stock_effect() >= 0 || !kind.is_sale() {
                continue;
            }
            let q = dec_from_sql(Some(q));
            let mut net = calc::apply_cascade(dec_from_sql(Some(price)), &calc::parse_discounts(&discounts).unwrap_or_default());
            if gross != 0 {
                net /= Decimal::ONE + dec_from_sql(Some(rate)) / Decimal::ONE_HUNDRED;
            }
            amount += q * net;
            qty += q;
        }
        Ok((!qty.is_zero()).then(|| (amount / qty).round_dp(4)))
    }

    /// Causali già usate nei movimenti manuali.
    pub fn manual_stock_reasons(&self) -> Result<Vec<String>> {
        let mut st = self.conn().prepare("SELECT DISTINCT reason FROM stock_moves WHERE document_id IS NULL AND reason IS NOT NULL AND reason <> '' ORDER BY reason LIMIT 40")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn stock_report(&self, search: &str, warehouse: Option<&str>) -> Result<Vec<StockRow>> {
        self.stock_rows(self.products(search, false)?, warehouse)
    }

    /// Come `stock_report`, ma solo gli articoli che hanno una scorta minima: la scrivania e le
    /// proposte di riordino non rileggono tutte le schede.
    pub fn stock_with_minimum(&self) -> Result<Vec<StockRow>> {
        let list = {
            // il confronto sul testo lascia passare qualche articolo in più, mai uno in meno
            let mut st = self.conn().prepare_cached("SELECT id, version, data FROM products WHERE active = 1 AND instr(data, '\"min_stock\":\"0\"') = 0 ORDER BY code COLLATE NOCASE")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
            let mut list = Vec::new();
            for row in rows {
                let (id, version, data) = row?;
                let mut p: Product = serde_json::from_str(&data)?;
                if p.min_stock.is_zero() {
                    continue;
                }
                p.id = id;
                p.version = version;
                list.push(p);
            }
            list
        };
        self.stock_rows(list, None)
    }

    fn stock_rows(&self, products: Vec<Product>, warehouse: Option<&str>) -> Result<Vec<StockRow>> {
        let stock = match warehouse {
            None => self.stock_map()?,
            Some(w) => {
                let mut m = HashMap::new();
                let mut st = self.conn().prepare("SELECT product_id, qty FROM stock_moves WHERE warehouse = ?1")?;
                let rows = st.query_map([w], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
                for r in rows {
                    let (id, q) = r?;
                    *m.entry(id).or_insert(Decimal::ZERO) += dec_from_sql(Some(q));
                }
                m
            }
        };
        let ordered = self.open_orders("ORC", None)?;
        let incoming = self.open_orders("ORF", None)?;
        let mut out = Vec::new();
        for p in products {
            if !p.manage_stock {
                continue;
            }
            let s = stock.get(&p.id).copied().unwrap_or_default();
            out.push(StockRow {
                value: s * p.cost,
                under_min: !p.min_stock.is_zero() && s < p.min_stock,
                ordered_by_customers: ordered.get(&p.id).copied().unwrap_or_default(),
                incoming: incoming.get(&p.id).copied().unwrap_or_default(),
                stock: s,
                product: p,
            });
        }
        Ok(out)
    }

    /// Codice e descrizione degli articoli indicati (senza leggere l'intera scheda).
    pub fn product_labels(&self, ids: &[i64]) -> Result<std::collections::HashMap<i64, (String, String)>> {
        let mut out = std::collections::HashMap::new();
        let mut st = self.conn().prepare_cached("SELECT code, description FROM products WHERE id = ?1")?;
        for id in ids {
            if out.contains_key(id) {
                continue;
            }
            if let Some(v) = st.query_row([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).optional()? {
                out.insert(*id, v);
            }
        }
        Ok(out)
    }

    pub fn stock_moves(&self, product_id: Option<i64>, limit: usize) -> Result<Vec<StockMove>> {
        // due interrogazioni distinte, così ognuna usa il proprio indice
        let sql = if product_id.is_some() {
            "SELECT id, date, product_id, qty, warehouse, unit_value, reason, document_id, line_id, lot, variant, expiry, serial FROM stock_moves
             WHERE product_id = ?1 ORDER BY date DESC, id DESC LIMIT ?2"
        } else {
            "SELECT id, date, product_id, qty, warehouse, unit_value, reason, document_id, line_id, lot, variant, expiry, serial FROM stock_moves
             WHERE ?1 IS NULL ORDER BY date DESC, id DESC LIMIT ?2"
        };
        let mut st = self.conn().prepare_cached(sql)?;
        let rows = st.query_map(params![product_id, limit as i64], |r| {
            Ok(StockMove {
                id: r.get(0)?,
                date: date_from_sql(&r.get::<_, String>(1)?),
                product_id: r.get(2)?,
                qty: dec_from_sql(r.get(3)?),
                warehouse: r.get(4)?,
                unit_value: dec_from_sql(r.get(5)?),
                reason: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                document_id: r.get(7)?,
                line_id: r.get(8)?,
                lot: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                variant: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
                expiry: r.get::<_, Option<String>>(11)?.map(|s| date_from_sql(&s)),
                serial: r.get::<_, Option<String>>(12)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub(crate) fn insert_stock_move(&self, m: &StockMove) -> Result<i64> {
        self.conn().execute(
            "INSERT INTO stock_moves(date, product_id, qty, warehouse, unit_value, reason, document_id, line_id, lot, variant, expiry, serial)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                date_to_sql(m.date),
                m.product_id,
                dec_to_sql(m.qty),
                if m.warehouse.is_empty() { "Principale" } else { m.warehouse.as_str() },
                dec_to_sql(m.unit_value),
                m.reason,
                m.document_id,
                m.line_id,
                m.lot.trim(),
                m.variant.trim(),
                m.expiry.map(date_to_sql),
                m.serial.trim()
            ],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    fn write_variant_barcodes(&self, p: &Product) -> Result<()> {
        self.conn().execute("DELETE FROM product_barcodes WHERE product_id = ?1", [p.id])?;
        for b in &p.variants.barcodes {
            self.conn().execute(
                "INSERT INTO product_barcodes(barcode, product_id, variant) VALUES (?1, ?2, ?3)",
                params![b.barcode.trim(), p.id, b.variant],
            )?;
        }
        Ok(())
    }

    /// Movimento manuale (rettifica inventario, carico iniziale, ...).
    pub fn add_manual_stock_move(&self, m: &StockMove) -> Result<i64> {
        let _g = self.need(crate::Area::Stock)?;
        if m.qty.is_zero() {
            return Err(StoreError::Invalid("Quantità nulla".into()));
        }
        if self.product(m.product_id)?.is_none() {
            return Err(StoreError::NotFound("articolo".into()));
        }
        let mut m = m.clone();
        m.document_id = None;
        m.line_id = None;
        let product = self.product(m.product_id)?.ok_or_else(|| StoreError::NotFound("articolo".into()))?;
        let serials: Vec<String> = if m.serial.trim().is_empty() { vec![] } else { m.serial.split([',', ';', '\n']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() };
        m.serial.clear();
        let tx = self.begin()?;
        let moves = self.post_tracked_move(&product, m.clone(), &serials, 0)?;
        let first = moves.first().map(|x| x.id).unwrap_or(0);
        self.audit("stock", first, "manual", &format!("{}: quantità {}, magazzino {}", product.code, openfatt_core::money::fmt_it_trim(m.qty, 0, 4), m.warehouse))?;
        tx.commit()?;
        Ok(first)
    }

    /// Imposta la giacenza a un valore contato (inventario), generando la rettifica.
    pub fn set_inventory(&self, product_id: i64, counted: Decimal, date: chrono::NaiveDate, warehouse: &str) -> Result<Option<i64>> {
        self.adjust_stock(product_id, counted, date, warehouse, "Rettifica inventario")
    }

    /// Porta la giacenza del magazzino al valore indicato, con la causale scelta.
    pub fn adjust_stock(&self, product_id: i64, counted: Decimal, date: chrono::NaiveDate, warehouse: &str, reason: &str) -> Result<Option<i64>> {
        let _g = self.need(crate::Area::Stock)?;
        let warehouse = self.resolve_warehouse(warehouse)?;
        let current = self.stock_in(product_id, &warehouse)?;
        let diff = counted - current;
        if diff.is_zero() {
            return Ok(None);
        }
        let product = self.product(product_id)?.ok_or_else(|| StoreError::NotFound("articolo".into()))?;
        if product.tracking != Tracking::None || !product.variants.is_empty() {
            return Err(StoreError::Invalid("Per articoli con varianti, lotti o seriali registrare carichi e scarichi indicando variante/lotto/seriale".into()));
        }
        let m = StockMove { date, product_id, qty: diff, reason: reason.to_string(), warehouse, ..Default::default() };
        Ok(Some(self.add_manual_stock_move(&m)?))
    }

    pub fn delete_manual_stock_move(&self, id: i64) -> Result<()> {
        let _g = self.need(crate::Area::Stock)?;
        let n = self.conn().execute("DELETE FROM stock_moves WHERE id = ?1 AND document_id IS NULL", [id])?;
        if n == 0 {
            return Err(StoreError::Invalid("Solo i movimenti manuali si eliminano qui; gli altri seguono il documento".into()));
        }
        Ok(())
    }
}
