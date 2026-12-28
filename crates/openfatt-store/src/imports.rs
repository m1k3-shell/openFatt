//! Importazioni da formati esterni nell'archivio: ordini NSO della Pubblica Amministrazione,
//! listini Metel dei fornitori, ordini dei negozi online.

use rust_decimal::Decimal;

use openfatt_core::fiscal;
use openfatt_core::model::{DocKind, DocLine, DocStatus, Document, LineKind, Party, PartyRole, Product, RelatedDoc, VatCode, VatRef};
use openfatt_core::money::{fmt_eur, fmt_it_trim};
use openfatt_interop::csv::ProductRow;
use openfatt_interop::metel::MetelList;
use openfatt_interop::nso::NsoOrder;
use openfatt_interop::shop::{ShopCustomer, ShopLine, ShopOrder};

use crate::{dec_to_sql, PartyFilter, Result, Store, StoreError};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetelImport {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShopImport {
    pub created: Vec<i64>,
    pub already: usize,
    pub new_customers: usize,
    pub unknown_skus: Vec<String>,
    /// Ordini annullati sul negozio: non si importano.
    pub cancelled: usize,
    /// Da controllare, ordine per ordine (aliquote non riconosciute, totale diverso, cambio).
    pub notes: Vec<String>,
    /// Ordini non importati, con il motivo: al prossimo scarico si riprovano.
    pub errors: Vec<String>,
}

/// Esito dell'importazione di anagrafiche o articoli da un file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileImport {
    pub created: usize,
    pub updated: usize,
    /// Già presenti e uguali.
    pub unchanged: usize,
    /// Da controllare: importati, ma non tutto è andato come scritto nel file.
    pub notes: Vec<String>,
    /// Righe non importate, con il motivo.
    pub errors: Vec<String>,
}

/// Codice IVA con questa aliquota. Una che l'archivio non ha resta com'è, senza codice: anche
/// lo 0%, che senza natura non dice di che operazione si tratta e va completato a mano.
fn vat_for_rate(vats: &[VatCode], rate: Decimal) -> VatRef {
    let same = |v: &&VatCode| v.rate == rate && v.natura.is_none() && !v.split_payment;
    match vats.iter().filter(|v| v.active).find(same).or_else(|| vats.iter().find(same)).filter(|_| !rate.is_zero()) {
        Some(v) => VatRef::from_code(v),
        None => VatRef { vat_id: None, rate, natura: None, legal_ref: String::new(), split: false },
    }
}

/// Aliquota ordinaria, per ciò di cui non si conosce l'aliquota.
fn standard_vat(vats: &[VatCode]) -> VatRef {
    vats.iter().find(|v| v.code == "22").map(VatRef::from_code).unwrap_or_else(|| vat_for_rate(vats, Decimal::from(22)))
}

/// Codice IVA scritto in un file: il codice dell'archivio, l'aliquota ("22", "10%") o la natura.
fn vat_by_text<'a>(vats: &'a [VatCode], text: &str) -> Option<&'a VatCode> {
    let v = text.trim().trim_end_matches('%').trim();
    let rate = openfatt_core::money::parse_dec(v);
    vats.iter()
        .find(|x| x.code.eq_ignore_ascii_case(v))
        .or_else(|| vats.iter().filter(|x| x.active && !x.split_payment).find(|x| x.natura.is_none() && rate == Some(x.rate)))
        .or_else(|| {
            let mut same = vats.iter().filter(|x| x.active && x.natura.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(v)));
            same.next().filter(|_| same.next().is_none())
        })
}

impl Store {
    /// Crea un ordine cliente in bozza da un ordine NSO, con la tripletta dell'ordine nei
    /// riferimenti (passa in fattura come DatiOrdineAcquisto). L'ente si cerca per partita
    /// IVA o codice fiscale; se manca si crea come Pubblica Amministrazione.
    pub fn import_nso_order(&self, o: &NsoOrder) -> Result<Document> {
        let _g = self.need(crate::Area::Sales)?;
        let (id, date, commessa) = o.triplet();
        let dup: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM documents WHERE kind = 'ORC' AND json_extract(data, '$.related') LIKE ?1",
            [format!("%\"number\":\"{}\"%{}%", id.replace('"', ""), commessa.replace('"', ""))],
            |r| r.get(0),
        )?;
        if dup > 0 {
            return Err(StoreError::Invalid(format!("L'ordine NSO {} è già stato importato", id)));
        }
        let tx = self.begin()?;
        // codice univoco dell'ufficio di fatturazione, se presente nell'ordine
        let office = if o.accounting.endpoint.len() == 6 { o.accounting.endpoint.to_uppercase() } else { String::new() };
        let party = match self.find_office(&o.buyer.vat_number, &o.buyer.tax_code, &office)? {
            Some(p) => p,
            None => self.save_party(&Party {
                role: PartyRole::Customer,
                name: o.buyer.name.clone(),
                vat_number: o.buyer.vat_number.clone(),
                tax_code: if o.buyer.tax_code.is_empty() { o.buyer.vat_number.clone() } else { o.buyer.tax_code.clone() },
                address: o.buyer.address.clone(),
                city: o.buyer.city.clone(),
                zip: o.buyer.zip.clone(),
                province: o.buyer.province.clone(),
                country: if o.buyer.country.is_empty() { "IT".into() } else { o.buyer.country.clone() },
                is_pa: true,
                sdi_code: office,
                ..Default::default()
            })?,
        };
        let mut d = Document::new(DocKind::CustomerOrder);
        d.date = date.unwrap_or_else(|| chrono::Local::now().date_naive());
        d.party_id = Some(party.id);
        d.party = party.clone();
        d.vat_liability = "S".into();
        d.notes = o.note.clone();
        if !o.delivery_address.is_empty() {
            d.destination = o.delivery_address.clone();
        }
        d.related.push(RelatedDoc { kind: "ORDINE".into(), number: id.clone(), date, cig: o.cig.clone(), commessa, ..Default::default() });
        let vats = self.vat_codes()?;
        for l in &o.lines {
            let product = if l.code.is_empty() { None } else { self.product_by_code(&l.code)? };
            d.lines.push(DocLine {
                product_id: product.as_ref().map(|p| p.id),
                code: l.code.clone(),
                description: if l.description.is_empty() { product.as_ref().map(|p| p.description.clone()).unwrap_or_default() } else { l.description.clone() },
                qty: l.qty,
                unit: product.as_ref().map(|p| p.unit.clone()).unwrap_or_else(|| if l.unit == "C62" || l.unit == "H87" { "pz".into() } else { l.unit.clone() }),
                unit_price: openfatt_core::money::round_dp(l.price, 6),
                vat: l.vat_rate.map(|r| vat_for_rate(&vats, r)).unwrap_or_else(|| standard_vat(&vats)),
                unit_cost: product.as_ref().map(|p| p.cost).unwrap_or_default(),
                ..Default::default()
            });
        }
        let saved = self.save_document(&d)?;
        self.audit("document", saved.id, "import_nso", &id)?;
        tx.commit()?;
        Ok(saved)
    }

    /// Carica o aggiorna gli articoli da un listino Metel. Codice = sigla marchio + codice
    /// prodotto; prezzo di vendita = prezzo al pubblico, costo = prezzo al rivenditore
    /// meno lo sconto indicato. Gli articoli annullati nel listino vengono disattivati.
    pub fn import_metel(&self, list: &MetelList, supplier_id: Option<i64>, dealer_discount: Decimal, update_prices: bool) -> Result<MetelImport> {
        let _g = self.need(crate::Area::Registry)?;
        let vat = standard_vat(&self.vat_codes()?);
        let mut r = MetelImport::default();
        let tx = self.begin()?;
        for it in &list.items {
            let code: String = it.full_code().chars().take(30).collect();
            let cost = openfatt_core::money::round_dp(it.dealer_price * (Decimal::ONE_HUNDRED - dealer_discount) / Decimal::ONE_HUNDRED, 4);
            let unit = match it.unit.as_str() {
                "PCE" | "NR" | "" => "pz".to_string(),
                "MTR" => "m".to_string(),
                "KGM" => "kg".to_string(),
                other => other.to_lowercase(),
            };
            match self.product_by_code(&code)? {
                Some(mut p) => {
                    if !update_prices && !it.is_cancelled() {
                        r.skipped += 1;
                        continue;
                    }
                    if update_prices {
                        p.price = it.public_price;
                        p.cost = cost;
                    }
                    if it.is_cancelled() {
                        p.active = false;
                    }
                    if p.barcode.is_empty() && !it.ean.is_empty() && self.barcode_owner(&it.ean, p.id)?.is_none() {
                        p.barcode = it.ean.clone();
                    }
                    p.supplier_id = p.supplier_id.or(supplier_id);
                    self.save_product(&p)?;
                    r.updated += 1;
                }
                None if it.is_cancelled() => r.skipped += 1,
                None => {
                    self.save_product(&Product {
                        code,
                        description: it.description.clone(),
                        unit,
                        category: if it.stat_family.is_empty() { it.brand.clone() } else { format!("{} > {}", it.brand, it.stat_family) },
                        price: it.public_price,
                        cost,
                        vat_id: vat.vat_id,
                        barcode: if self.barcode_owner(&it.ean, 0)?.is_none() { it.ean.clone() } else { String::new() },
                        supplier_id,
                        supplier_code: it.code.clone(),
                        pack_size: if it.box_qty > Decimal::ONE { it.box_qty } else { Decimal::ZERO },
                        pack_unit: if it.box_qty > Decimal::ONE { "CT".into() } else { String::new() },
                        ..Default::default()
                    })?;
                    r.created += 1;
                }
            }
        }
        self.audit("products", 0, "import_metel", &format!("{} {}: {} nuovi, {} aggiornati", list.header.brand, list.header.list_number, r.created, r.updated))?;
        tx.commit()?;
        Ok(r)
    }

    /// Ordini già importati da un negozio (`link`: chiave del negozio, vedi
    /// `import_shop_orders`), per non rileggerne i dettagli.
    pub fn shop_orders_known(&self, link: &str) -> Result<std::collections::HashSet<String>> {
        let mut st = self.conn().prepare("SELECT remote_id FROM shop_links WHERE shop = ?1 AND entity = 'order'")?;
        let ids = st.query_map([link], |r| r.get::<_, String>(0))?.collect::<std::result::Result<_, _>>()?;
        Ok(ids)
    }

    /// Ordini di un negozio online come ordini cliente in bozza, una volta sola ciascuno.
    /// `link` distingue i negozi (due negozi WooCommerce possono avere lo stesso numero
    /// d'ordine), `name` è il nome mostrato nei documenti e nei clienti nuovi.
    ///
    /// Un ordine che non si può importare non ferma gli altri, e uno che non torna con il totale
    /// del negozio si importa e si segnala.
    pub fn import_shop_orders(&self, link: &str, name: &str, orders: &[ShopOrder]) -> Result<ShopImport> {
        let _g = self.need(crate::Area::Sales)?;
        let vats = self.vat_codes()?;
        let known = self.shop_orders_known(link)?;
        let mut res = ShopImport::default();
        for o in orders {
            if known.contains(&o.id) {
                res.already += 1;
            } else if o.cancelled {
                res.cancelled += 1;
            } else {
                // clienti nuovi e codici sconosciuti si contano solo se l'ordine va a buon fine
                let mut one = res.clone();
                match self.import_shop_order(link, name, o, &vats, &mut one) {
                    Ok(id) => {
                        one.created.push(id);
                        res = one;
                    }
                    Err(e) => res.errors.push(format!("Ordine {}: {}", o.number, e)),
                }
            }
        }
        Ok(res)
    }

    fn import_shop_order(&self, link: &str, name: &str, o: &ShopOrder, vats: &[VatCode], res: &mut ShopImport) -> Result<i64> {
        let tx = self.begin()?;
        let mut checks: Vec<String> = Vec::new();
        let party = self.shop_customer(&o.customer, name, &o.number, res, &mut checks)?;
        // il codice lo scrive chi compra: può essere un ente come un errore
        if !party.is_pa && party.country == "IT" && fiscal::codice_ufficio_pa(&party.sdi_code) {
            checks.push(format!("il codice destinatario del cliente ({}) è di 6 caratteri, come quelli degli uffici pubblici: se è un ente, spuntare Pubblica Amministrazione nella sua scheda", party.sdi_code));
        }
        let mut d = Document::new(DocKind::CustomerOrder);
        d.date = o.date.unwrap_or_else(|| chrono::Local::now().date_naive());
        d.party_id = Some(party.id);
        d.party = party;
        d.prices_include_vat = true;
        d.shop_order = format!("{} {}", name, o.number);
        d.destination = o.shipping_address.clone();
        d.notes = [o.note.clone(), if o.payment_method.is_empty() { String::new() } else { format!("Pagamento: {}{}", o.payment_method, if o.paid { " (pagato)" } else { "" }) }].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join("\n");
        if !o.currency.is_empty() && o.currency != "EUR" {
            d.currency = o.currency.clone();
            checks.push(format!("è in {}: indicare il cambio nelle Opzioni del documento", o.currency));
        }
        d.related.push(RelatedDoc { kind: "ORDINE".into(), number: o.number.clone(), date: o.date, ..Default::default() });
        let mut unsure = false;
        // un forfettario vende senza IVA qualunque cosa dica il negozio: il prezzo pagato resta quello
        let flat = if self.regime() == crate::Regime::Flat { crate::flat_vat(vats) } else { None };
        let mut taxed = false;
        let mut line = |l: &ShopLine, product: Option<&Product>| {
            let own = product.and_then(|p| p.vat_id).and_then(|id| vats.iter().find(|v| v.id == id));
            let vat = match l.vat_rate {
                r if flat.is_some() => {
                    taxed |= r.is_some_and(|r| !r.is_zero());
                    flat.clone().unwrap_or_default()
                }
                // con lo 0% la natura è quella dell'articolo, se ne ha una
                Some(r) if r.is_zero() => own.filter(|v| v.rate.is_zero()).map(VatRef::from_code).unwrap_or_else(|| vat_for_rate(vats, r)),
                Some(r) => own.filter(|v| v.rate == r).map(VatRef::from_code).unwrap_or_else(|| vat_for_rate(vats, r)),
                None => {
                    unsure |= own.is_none() && !l.unit_gross.is_zero();
                    own.map(VatRef::from_code).unwrap_or_else(|| standard_vat(vats))
                }
            };
            DocLine {
                product_id: product.map(|p| p.id),
                code: l.sku.clone(),
                description: l.name.clone(),
                qty: l.qty,
                unit: product.map(|p| p.unit.clone()).unwrap_or_else(|| "pz".into()),
                unit_price: l.unit_gross,
                vat,
                unit_cost: product.map(|p| p.cost).unwrap_or_default(),
                ..Default::default()
            }
        };
        for l in &o.lines {
            let product = if l.sku.is_empty() { None } else { self.product_by_code(&l.sku)? };
            if product.is_none() && !l.sku.is_empty() && !res.unknown_skus.contains(&l.sku) {
                res.unknown_skus.push(l.sku.clone());
            }
            d.lines.push(line(l, product.as_ref()));
        }
        for l in &o.extras {
            d.lines.push(DocLine { unit: String::new(), ..line(l, None) });
        }
        if !o.shipping_gross.is_zero() {
            // l'aliquota della spedizione, se il negozio non la dice, è quella delle merci
            let goods: Vec<Option<Decimal>> = o.lines.iter().map(|l| l.vat_rate).collect();
            let rate = o.shipping_rate.or_else(|| goods.first().copied().flatten().filter(|r| goods.iter().all(|x| *x == Some(*r))));
            d.lines.push(DocLine { unit: String::new(), ..line(&ShopLine { name: "Spese di spedizione".into(), qty: Decimal::ONE, unit_gross: o.shipping_gross, vat_rate: rate, ..Default::default() }, None) });
        }
        if taxed {
            let note = format!("{} aggiunge l'IVA agli ordini, ma l'azienda è in regime forfettario: gli ordini sono stati importati senza IVA. Va corretta l'impostazione delle imposte sul negozio.", name);
            if !res.notes.contains(&note) {
                res.notes.push(note);
            }
        }
        if unsure {
            checks.push("il negozio non dice l'aliquota di qualche riga: è stata messa quella ordinaria".into());
        }
        d.status = DocStatus::Draft;
        let mut saved = self.save_document(&d)?;
        let item = |l: &&DocLine| l.kind == LineKind::Item && !(l.qty * l.unit_price).is_zero();
        if saved.lines.iter().filter(item).any(|l| l.vat.rate.is_zero() && l.vat.natura.is_none()) {
            checks.push("ha righe senza IVA: scegliere il codice IVA con la natura".into());
        }
        let mut missing: Vec<String> = saved.lines.iter().filter(item).filter(|l| l.vat.vat_id.is_none() && !l.vat.rate.is_zero()).map(|l| format!("{}%", fmt_it_trim(l.vat.rate, 0, 2))).collect();
        missing.sort();
        missing.dedup();
        if !missing.is_empty() {
            checks.push(format!("usa aliquote che non sono tra i codici IVA dell'archivio ({})", missing.join(", ")));
        }
        if !o.refunded.is_zero() {
            checks.push(format!("sul negozio risulta un rimborso di {}", fmt_eur(o.refunded)));
        }
        if !o.total.is_zero() {
            let total = openfatt_core::calc::compute(&saved).map(|t| t.total).unwrap_or_default();
            // qualche centesimo può venire dagli arrotondamenti riga per riga
            if (total - o.total).abs() > Decimal::new(5, 2) {
                checks.push(format!("il totale calcolato è {}, sul negozio {}", fmt_eur(total), fmt_eur(o.total)));
            }
        }
        if !checks.is_empty() {
            saved.internal_notes = format!("Da controllare: {}", checks.join("; "));
            saved = self.save_document(&saved)?;
            res.notes.push(format!("Ordine {}: {}", o.number, checks.join("; ")));
        }
        self.conn().execute("INSERT INTO shop_links(shop, entity, remote_id, local_id) VALUES (?1, 'order', ?2, ?3)", rusqlite::params![link, o.id, saved.id])?;
        tx.commit()?;
        Ok(saved.id)
    }

    /// Cliente di un ordine: si riconosce da partita IVA o codice fiscale, poi dall'email, poi
    /// (per chi compra senza lasciarla) da nome e indirizzo. A uno già in archivio si
    /// aggiungono solo i dati che mancano.
    fn shop_customer(&self, c: &ShopCustomer, shop: &str, order: &str, res: &mut ShopImport, checks: &mut Vec<String>) -> Result<Party> {
        let email = c.email.trim().to_lowercase();
        let plain = |t: &str| t.split_whitespace().map(|w| w.to_lowercase()).collect::<Vec<_>>().join(" ");
        let company = !c.company.trim().is_empty();
        let full = if company { c.company.clone() } else { format!("{} {}", c.first_name, c.last_name) };
        let country = if c.country.trim().is_empty() { "IT".to_string() } else { c.country.trim().to_uppercase() };
        if country == "IT" {
            if !c.vat_number.is_empty() && !openfatt_core::fiscal::partita_iva_valida(&c.vat_number) {
                checks.push(format!("la partita IVA del cliente ({}) non è valida", c.vat_number));
            }
            if !c.tax_code.is_empty() && !openfatt_core::fiscal::codice_fiscale_valido(&c.tax_code) {
                checks.push(format!("il codice fiscale del cliente ({}) non è valido", c.tax_code));
            }
        }
        let mut found = if c.vat_number.is_empty() && c.tax_code.is_empty() { None } else { self.find_party_by_tax_id(&c.vat_number, &c.tax_code)? };
        if found.is_none() && !email.is_empty() {
            found = self.parties(&PartyFilter { role: Some(PartyRole::Customer), search: email.clone(), include_inactive: true })?.into_iter().find(|p| p.email.trim().to_lowercase() == email);
        }
        if found.is_none() && email.is_empty() && !plain(&full).is_empty() && !c.address.trim().is_empty() {
            let words = if company { c.company.trim() } else { c.last_name.trim() };
            found = self.parties(&PartyFilter { role: Some(PartyRole::Customer), search: words.to_string(), include_inactive: true })?.into_iter().find(|p| {
                let name = if p.name.trim().is_empty() { format!("{} {}", p.first_name, p.last_name) } else { p.name.clone() };
                plain(&name) == plain(&full) && p.zip.trim() == c.zip.trim() && plain(&format!("{} {}", p.address, p.civic)) == plain(&c.address)
            });
        }
        if let Some(mut p) = found {
            let before = p.clone();
            for (to, from) in [(&mut p.vat_number, &c.vat_number), (&mut p.tax_code, &c.tax_code), (&mut p.phone, &c.phone), (&mut p.pec, &c.pec), (&mut p.sdi_code, &c.sdi_code), (&mut p.email, &c.email)] {
                if to.trim().is_empty() {
                    to.clone_from(from);
                }
            }
            if !p.role.is_customer() {
                p.role = PartyRole::Both;
            }
            return if p == before { Ok(p) } else { self.save_party(&p) };
        }
        res.new_customers += 1;
        let nameless = plain(&full).is_empty();
        if nameless {
            checks.push("il cliente non ha un nome: completare l'anagrafica".into());
        }
        self.save_party(&Party {
            role: PartyRole::Customer,
            name: if company {
                c.company.trim().to_string()
            } else if nameless {
                if email.is_empty() { format!("Cliente dell'ordine {}", order) } else { email }
            } else {
                String::new()
            },
            first_name: if company { String::new() } else { c.first_name.trim().to_string() },
            last_name: if company { String::new() } else { c.last_name.trim().to_string() },
            vat_number: c.vat_number.clone(),
            tax_code: c.tax_code.to_uppercase(),
            address: c.address.clone(),
            city: c.city.clone(),
            zip: c.zip.clone(),
            province: c.province.clone(),
            country,
            email: c.email.clone(),
            phone: c.phone.clone(),
            pec: c.pec.clone(),
            sdi_code: c.sdi_code.clone(),
            notes: format!("Cliente del negozio online ({})", shop),
            ..Default::default()
        })
    }

    /// Articoli da un file: quelli già in archivio (stesso codice, o stesso codice a barre) si
    /// aggiornano con i soli dati presenti nel file, gli altri si creano.
    pub fn import_products(&self, rows: &[ProductRow]) -> Result<FileImport> {
        let _g = self.need(crate::Area::Registry)?;
        let vats = self.vat_codes()?;
        let standard = standard_vat(&vats).vat_id;
        let mut res = FileImport::default();
        let tx = self.begin()?;
        for row in rows {
            let who = if row.code.is_empty() { row.description.clone().unwrap_or_default() } else { row.code.clone() };
            let code = if row.code.is_empty() { row.barcode.clone().unwrap_or_default() } else { row.code.clone() };
            let old = if code.is_empty() { None } else { self.product_by_code(&code)? };
            let vat = row.vat.as_deref().map(|t| (t, vat_by_text(&vats, t)));
            let mut p = match &old {
                Some(p) => p.clone(),
                None => {
                    if row.description.is_none() {
                        res.errors.push(format!("Riga {}: {} non è in archivio e nel file non c'è la descrizione", row.line, who));
                        continue;
                    }
                    Product { code: row.code.clone(), unit: "pz".into(), vat_id: standard, ..Default::default() }
                }
            };
            row.apply(&mut p);
            match vat {
                Some((_, Some(v))) => p.vat_id = Some(v.id),
                Some((t, None)) => res.notes.push(format!("Riga {}: aliquota IVA «{}» non riconosciuta per {}, {}", row.line, t, who, if old.is_some() { "lasciata quella dell'archivio" } else { "messa quella ordinaria" })),
                None => {}
            }
            if let Some(b) = row.barcode.as_deref().filter(|b| *b != p.barcode) {
                match self.barcode_owner(b, p.id)? {
                    Some(o) => res.notes.push(format!("Riga {}: il codice a barre {} è già di {} {}: {} importato senza", row.line, b, o.code, o.description, who)),
                    None => p.barcode = b.to_string(),
                }
            }
            if old.as_ref() == Some(&p) {
                res.unchanged += 1;
                continue;
            }
            match self.save_product(&p) {
                Ok(_) if old.is_some() => res.updated += 1,
                Ok(_) => res.created += 1,
                Err(e) => res.errors.push(format!("Riga {}: {}: {}", row.line, who, e)),
            }
        }
        self.audit("products", 0, "import_csv", &format!("{} nuovi, {} aggiornati", res.created, res.updated))?;
        tx.commit()?;
        Ok(res)
    }

    /// Clienti o fornitori da un file. Chi c'è già (stessa partita IVA o codice fiscale) non si
    /// tocca, salvo segnarlo anche come fornitore o cliente.
    pub fn import_parties(&self, items: &[Party]) -> Result<FileImport> {
        let _g = self.need(crate::Area::Registry)?;
        let mut res = FileImport::default();
        let tx = self.begin()?;
        for p in items {
            let office = if p.is_pa { p.sdi_code.as_str() } else { "" };
            let found = if p.vat_number.is_empty() && p.tax_code.is_empty() { None } else { self.find_office(&p.vat_number, &p.tax_code, office)? };
            if let Some(mut f) = found {
                res.notes.extend(office_note(p, &f, items));
                let missing = (p.role.is_customer() && !f.role.is_customer()) || (p.role.is_supplier() && !f.role.is_supplier());
                if missing {
                    f.role = PartyRole::Both;
                    self.save_party(&f)?;
                    res.updated += 1;
                } else {
                    res.unchanged += 1;
                }
                continue;
            }
            let mut p = p.clone();
            if !p.code.trim().is_empty() {
                let owner: Option<i64> = self.conn().query_row("SELECT id FROM parties WHERE code = ?1 COLLATE NOCASE LIMIT 1", [p.code.trim()], |r| r.get(0)).ok();
                if let Some(owner) = owner.map(|id| self.party(id)).transpose()?.flatten() {
                    let name = owner.display_name();
                    // stesso codice e stesso nome: è lui, senza partita IVA nel file
                    if name.trim().eq_ignore_ascii_case(p.display_name().trim()) {
                        res.notes.extend(office_note(&p, &owner, items));
                        res.unchanged += 1;
                        continue;
                    }
                    res.notes.push(format!("{}: il codice {} è già di {}, ne ha preso uno nuovo", p.display_name(), p.code, name));
                    p.code.clear();
                }
            }
            match self.save_party(&p) {
                Ok(_) => res.created += 1,
                Err(e) => res.errors.push(format!("{}: {}", p.display_name(), e)),
            }
        }
        self.audit("parties", 0, "import_csv", &format!("{} nuovi", res.created))?;
        tx.commit()?;
        Ok(res)
    }

    /// Documenti da un file di scambio. Quelli già in archivio non si ripetono; uno che non si può
    /// registrare non lascia niente di suo, nemmeno il cliente nuovo.
    pub fn import_documents(&self, items: &[Document]) -> Result<FileImport> {
        let mut res = FileImport::default();
        let tx = self.begin()?;
        // senza un numero si riconoscono da data, soggetto e importo: solo fra quelli che
        // c'erano già, e ognuno una volta (due uguali nel file sono due documenti)
        let last: i64 = self.conn().query_row("SELECT COALESCE(MAX(id), 0) FROM documents", [], |r| r.get(0))?;
        let mut found = std::collections::HashSet::new();
        for d in items {
            let mut notes = Vec::new();
            match self.import_file_document(d, &mut notes, last, &mut found) {
                Ok(true) => {
                    res.created += 1;
                    notes.retain(|n| !res.notes.contains(n));
                    res.notes.append(&mut notes);
                }
                Ok(false) => res.unchanged += 1,
                Err(e) => {
                    let number = if d.number.is_none() && !d.external_number.trim().is_empty() { d.external_number.trim().to_string() } else { d.number_label() };
                    res.errors.push(format!("{} {} del {}, {}: {}", d.kind.label(), number, d.date.format("%d/%m/%Y"), d.party.display_name(), e));
                }
            }
        }
        tx.commit()?;
        Ok(res)
    }

    /// `false` se il documento c'era già.
    fn import_file_document(&self, d: &Document, notes: &mut Vec<String>, last: i64, found: &mut std::collections::HashSet<i64>) -> Result<bool> {
        let tx = self.begin()?;
        let mut d = d.clone();
        if !(d.kind.is_internal() && d.party.display_name().is_empty()) {
            let party = self.party_from_file(&d.party, d.kind.is_purchase(), notes)?;
            d.party_id = Some(party.id);
            // sul documento restano il nome e l'indirizzo che aveva
            let old = std::mem::replace(&mut d.party, party);
            if !old.name.trim().is_empty() {
                d.party.name = old.name;
            }
            if !old.address.trim().is_empty() {
                (d.party.address, d.party.civic, d.party.zip, d.party.city, d.party.province, d.party.country) = (old.address, old.civic, old.zip, old.city, old.province, old.country);
            }
        }
        let date = d.date.format("%Y-%m-%d").to_string();
        let known: i64 = match d.number {
            Some(n) => self.conn().query_row(
                "SELECT COUNT(*) FROM documents WHERE kind = ?1 AND series = ?2 AND number = ?3 AND date = ?4 AND party_id IS ?5",
                rusqlite::params![d.kind.code(), d.series.trim(), n, date, d.party_id],
                |r| r.get(0),
            )?,
            None if d.external_number.trim().is_empty() => {
                let total = dec_to_sql(openfatt_core::calc::compute(&d).map(|t| t.total).unwrap_or_default());
                let mut st = self.conn().prepare_cached("SELECT id FROM documents WHERE kind = ?1 AND date = ?2 AND party_id IS ?3 AND total = ?4 AND id <= ?5 AND TRIM(COALESCE(external_number, '')) = '' ORDER BY id")?;
                let same = st.query_map(rusqlite::params![d.kind.code(), date, d.party_id, total, last], |r| r.get(0))?.collect::<std::result::Result<Vec<i64>, _>>()?;
                same.into_iter().find(|id| found.insert(*id)).map_or(0, |_| 1)
            }
            None => self.conn().query_row(
                "SELECT COUNT(*) FROM documents WHERE kind = ?1 AND external_number = ?2 AND date = ?3 AND party_id IS ?4",
                rusqlite::params![d.kind.code(), d.external_number, date, d.party_id],
                |r| r.get(0),
            )?,
        };
        if known > 0 {
            return Ok(false);
        }
        for l in d.lines.iter_mut().filter(|l| l.product_id.is_none() && !l.code.trim().is_empty()) {
            l.product_id = self.product_by_code(&l.code)?.map(|p| p.id);
        }
        self.import_document(&d)?;
        tx.commit()?;
        Ok(true)
    }

    /// Il soggetto di un documento che arriva da un altro programma: si riconosce dalla partita
    /// IVA o dal codice fiscale; chi non li ha dal nome, insieme al codice o all'indirizzo (lo
    /// stesso codice, là, può essere di un altro). Se non c'è si crea.
    fn party_from_file(&self, p: &Party, supplier: bool, notes: &mut Vec<String>) -> Result<Party> {
        let has_ids = |p: &Party| !p.vat_number.trim().is_empty() || !p.tax_code.trim().is_empty();
        let same = |a: &str, b: &str| !a.trim().is_empty() && a.trim().to_lowercase() == b.trim().to_lowercase();
        let mut p = p.clone();
        let mut found = if has_ids(&p) { self.find_party_by_tax_id(&openfatt_core::fiscal::tidy_vat(&p.vat_number), &p.tax_code.trim().to_uppercase())? } else { None };
        if found.is_none() {
            let mut st = self.conn().prepare("SELECT id FROM parties WHERE name = ?1 COLLATE NOCASE OR (?2 <> '' AND code = ?2 COLLATE NOCASE) ORDER BY id")?;
            let ids: Vec<i64> = st.query_map([p.display_name().trim(), p.code.trim()], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            let near = ids.into_iter().map(|id| self.party(id)).collect::<Result<Vec<_>>>()?.into_iter().flatten().collect::<Vec<_>>();
            let is_them = |o: &&Party| same(&o.display_name(), &p.display_name()) && !(has_ids(&p) && has_ids(o)) && (same(&o.code, &p.code) || same(&o.address, &p.address));
            found = near.iter().find(is_them).cloned();
            if let (None, Some(owner)) = (&found, near.iter().find(|o| same(&o.code, &p.code))) {
                notes.push(format!("{}: il codice {} è già di {}, ne ha preso uno nuovo", p.display_name(), p.code.trim(), owner.display_name()));
                p.code.clear();
            }
        }
        match found {
            Some(mut f) => {
                if if supplier { f.role.is_supplier() } else { f.role.is_customer() } {
                    return Ok(f);
                }
                f.role = PartyRole::Both;
                self.save_party(&f)
            }
            None => self.save_party(&Party { id: 0, version: 0, ..p }),
        }
    }
}

/// Che cosa resta da fare a mano per un ente pubblico del file che in archivio c'è già, e che
/// perciò non si tocca: un altro ufficio dello stesso ente, o una scheda da completare.
fn office_note(file: &Party, known: &Party, items: &[Party]) -> Option<String> {
    if !file.is_pa || known.is_pa && known.sdi_code == file.sdi_code {
        return None;
    }
    let (who, name, office) = (file.display_name(), known.display_name(), &file.sdi_code);
    let has_office = fiscal::codice_ufficio_pa(&known.sdi_code);
    // a una scheda senza codice va l'ufficio della riga con il suo nome, o della prima di quell'ente
    let own = if has_office {
        &known.sdi_code
    } else {
        let same = |a: &str, b: &str| !a.is_empty() && a == b;
        let rows = || items.iter().filter(|x| x.is_pa && (same(&x.vat_number, &known.vat_number) || same(&x.tax_code, &known.tax_code)));
        let named = rows().find(|x| x.display_name().trim().eq_ignore_ascii_case(name.trim()));
        named.or_else(|| rows().next()).map_or(office, |x| &x.sdi_code)
    };
    Some(if own != office {
        let has = if has_office { "con" } else { "a cui va" };
        format!("{}: non importato. Lo stesso ente è già in archivio come {}, {} l'ufficio {}: per fatturare all'ufficio {} creare a mano la sua scheda", who, name, has, own, office)
    } else {
        format!("{}: c'era già e i suoi dati non cambiano, ma è un ente pubblico. Nella sua scheda vanno la spunta Pubblica Amministrazione e il codice ufficio {}", who, office)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfatt_core::dec;

    /// Il codice cliente di un altro programma può essere, qui, quello di un altro.
    #[test]
    fn documenti_da_un_file_al_cliente_giusto() {
        let s = Store::open_in_memory().unwrap();
        let ours = s.save_party(&Party { code: "0001".into(), name: "Verdi Impianti".into(), vat_number: "12345678903".into(), ..Default::default() }).unwrap();
        let known = s.save_party(&Party { code: "0002".into(), name: "Bianchi Maria".into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
        let vat = VatRef::from_code(&s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap());
        let doc = |n: i64, code: &str, name: &str, vat_number: &str| {
            let mut d = Document::new(DocKind::Invoice);
            d.number = Some(n);
            d.party = Party { code: code.into(), name: name.into(), vat_number: vat_number.into(), address: "via del File 1".into(), city: "Trento".into(), ..Default::default() };
            d.lines.push(DocLine { description: "Merce".into(), qty: dec!(1), unit_price: dec!(100), vat: vat.clone(), ..Default::default() });
            d
        };
        let file = [
            doc(1, "0001", "Rossi Mario", ""),            // codice di un altro, qui
            doc(2, "0009", "VERDI IMPIANTI SRL", "IT12345678903"), // stessa partita IVA
            doc(3, "0002", "bianchi maria", ""),          // stesso codice e stesso nome
            doc(4, "0010", "", ""),                       // senza nome: non si può
        ];
        let r = s.import_documents(&file).unwrap();
        assert_eq!((r.created, r.unchanged, r.notes.len(), r.errors.len()), (3, 0, 1, 1), "{:?}", r);
        assert!(r.notes[0].starts_with("Rossi Mario: il codice 0001 è già di Verdi Impianti"), "{:?}", r.notes);
        let all = s.documents(&crate::DocFilter::default()).unwrap();
        let of = |n: i64| s.document(all.iter().find(|d| d.number == Some(n)).unwrap().id).unwrap();
        assert!(of(1).party_id != Some(ours.id) && of(1).party.name == "Rossi Mario");
        // al cliente già in archivio, con il nome e l'indirizzo scritti sul documento
        assert_eq!((of(2).party_id, of(2).party.name.as_str(), of(2).party.address.as_str()), (Some(ours.id), "VERDI IMPIANTI SRL", "via del File 1"));
        assert_eq!(s.party(ours.id).unwrap().unwrap().name, "Verdi Impianti", "la scheda resta com'era");
        assert_eq!(of(3).party_id, Some(known.id));
        assert_eq!(s.party(known.id).unwrap().unwrap().role, PartyRole::Both, "un fornitore a cui si vende è anche cliente");
        assert_eq!(s.parties(&PartyFilter::default()).unwrap().len(), 3, "chi non si importa non lascia clienti");
        // lo stesso file una seconda volta: niente doppioni
        let again = s.import_documents(&file).unwrap();
        assert_eq!((again.created, again.unchanged, again.errors.len()), (0, 3, 1), "{:?}", again);
        // stesso numero, ma un altro documento
        let r = s.import_documents(&[doc(1, "", "Neri", "")]).unwrap();
        assert!(r.errors.len() == 1 && r.errors[0].contains("Numero già utilizzato"), "{:?}", r.errors);
        // senza numero: due uguali nel file sono due documenti, ma la seconda volta ci sono già
        let quote = |price: Decimal| {
            let mut d = Document { number: None, kind: DocKind::Quote, ..doc(0, "0001", "Verdi", "12345678903") };
            d.lines[0].unit_price = price;
            d
        };
        let file = [quote(dec!(10)), quote(dec!(10)), quote(dec!(20))];
        assert_eq!(s.import_documents(&file).unwrap().created, 3);
        let r = s.import_documents(&[&file[..], &[quote(dec!(10))]].concat()).unwrap();
        assert_eq!((r.created, r.unchanged), (1, 3));
    }

    #[test]
    fn nso_order_becomes_customer_order_with_triplet() {
        let s = Store::open_in_memory().unwrap();
        let o = openfatt_interop::nso::parse_order(openfatt_interop::nso::SAMPLE_ORDER).unwrap();
        let d = s.import_nso_order(&o).unwrap();
        assert_eq!(d.kind, DocKind::CustomerOrder);
        assert!(d.party.is_pa);
        assert_eq!(d.party.sdi_code, "UFE1A2");
        assert_eq!(d.related[0].commessa, "#B9BGAQ#");
        assert_eq!(d.lines.len(), 2);
        assert!(s.import_nso_order(&o).is_err(), "doppione");
        // l'ordine evaso in fattura porta la tripletta
        let d = s.issue_document(d.id).unwrap();
        let inv = s.transform(&[d.id], DocKind::Invoice).unwrap();
        assert!(inv.related.iter().any(|r| r.number == "110" && r.commessa == "#B9BGAQ#"), "{:?}", inv.related);
    }

    /// Un ente con una scheda per ogni ufficio: l'ordine va a quella dell'ufficio da fatturare.
    #[test]
    fn ordine_nso_all_ufficio_giusto() {
        let s = Store::open_in_memory().unwrap();
        let o = openfatt_interop::nso::parse_order(openfatt_interop::nso::SAMPLE_ORDER).unwrap();
        let card = |office: &str| s.save_party(&Party { name: format!("Asl {}", office), vat_number: o.buyer.vat_number.clone(), tax_code: o.buyer.tax_code.clone(), is_pa: true, sdi_code: office.into(), ..Default::default() }).unwrap();
        let (_, right) = (card("UFXXXX"), card("UFE1A2"));
        assert_eq!(s.import_nso_order(&o).unwrap().party_id, Some(right.id));
    }

    #[test]
    fn metel_import_creates_and_updates() {
        let s = Store::open_in_memory().unwrap();
        let header = format!("{:<20}{:<3}{:<11}{:<6}{}{}{:<30}{:<39}{}", "LISTINO METEL", "ABC", "01234567890", "000001", "20260101", "20251215", "Listino", "", "020");
        let it = openfatt_interop::metel::MetelItem { brand: "ABC".into(), code: "INT10A".into(), ean: "8012345678901".into(), description: "Interruttore".into(), box_qty: dec!(10), min_qty: dec!(1), dealer_price: dec!(2.40), public_price: dec!(4.10), currency: "EUR".into(), unit: "PCE".into(), status: "1".into(), ..Default::default() };
        let text = format!("{}\n{}\n", header, openfatt_interop::metel::format_item(&it, 1));
        let list = openfatt_interop::metel::parse(&text).unwrap();
        let r = s.import_metel(&list, None, dec!(40), true).unwrap();
        assert_eq!(r.created, 1);
        let p = s.product_by_code("ABCINT10A").unwrap().unwrap();
        assert_eq!((p.price, p.cost, p.pack_size), (dec!(4.10), dec!(1.44), dec!(10)));
        let it2 = openfatt_interop::metel::MetelItem { status: "9".into(), ..it };
        let list = openfatt_interop::metel::parse(&format!("{}\n{}\n", header, openfatt_interop::metel::format_item(&it2, 1))).unwrap();
        assert_eq!(s.import_metel(&list, None, dec!(40), true).unwrap().updated, 1);
        assert!(!s.product_by_code("ABCINT10A").unwrap().unwrap().active, "articolo annullato nel listino");
    }

    #[test]
    fn shop_orders_import_once() {
        let s = Store::open_in_memory().unwrap();
        s.save_product(&Product { code: "LAM01".into(), description: "Lampada".into(), price: dec!(39), ..Default::default() }).unwrap();
        let json = r#"[{"id":727,"number":"727","currency":"EUR","date_created":"2026-10-30T14:25:05","total":"57.50","shipping_total":"8.20","shipping_tax":"1.80",
          "billing":{"first_name":"Luca","last_name":"Verdi","address_1":"Via Po 4","city":"Torino","postcode":"10121","country":"IT","email":"Luca@Example.com"},
          "line_items":[{"name":"Lampada da tavolo","sku":"LAM01","quantity":1,"total":"39.00","total_tax":"8.58"},{"name":"Altro","sku":"ZZZ","quantity":2,"total":"10.00","total_tax":"2.20"}]}]"#;
        let orders = openfatt_interop::shop::parse_woocommerce(json).unwrap();
        let r = s.import_shop_orders("WooCommerce", "Negozio", &orders).unwrap();
        assert_eq!((r.created.len(), r.new_customers, r.unknown_skus.clone()), (1, 1, vec!["ZZZ".to_string()]));
        let d = s.document(r.created[0]).unwrap();
        assert!(d.prices_include_vat);
        assert_eq!(d.lines.len(), 3);
        let t = openfatt_core::calc::compute(&d).unwrap();
        assert_eq!(t.total, dec!(69.78));
        // il totale del negozio è un altro: si segnala, nell'elenco e sull'ordine
        assert_eq!(r.notes.len(), 1);
        assert!(r.notes[0].contains("69,78") && r.notes[0].contains("57,50"), "{:?}", r.notes);
        assert!(d.internal_notes.contains("57,50"), "{}", d.internal_notes);
        let again = s.import_shop_orders("WooCommerce", "Negozio", &orders).unwrap();
        assert_eq!((again.created.len(), again.already), (0, 1));
        assert_eq!(d.shop_order, "Negozio 727");
        // lo stesso numero d'ordine da un secondo negozio è un altro ordine
        assert!(s.shop_orders_known("WooCommerce").unwrap().contains("727"));
        assert!(s.shop_orders_known("negozio-2").unwrap().is_empty());
        let other = s.import_shop_orders("negozio-2", "Secondo negozio", &orders).unwrap();
        assert_eq!((other.created.len(), other.already, other.new_customers), (1, 0, 0));
    }

    /// Un ordine sbagliato non ferma gli altri; annullati, aliquote a zero o estere, clienti
    /// senza nome o senza email.
    #[test]
    fn ordini_da_controllare() {
        let s = Store::open_in_memory().unwrap();
        let n4 = s.vat_codes().unwrap().into_iter().find(|v| v.natura.as_deref() == Some("N4")).unwrap();
        s.save_product(&Product { code: "CORSO".into(), description: "Corso".into(), vat_id: Some(n4.id), ..Default::default() }).unwrap();
        let line = |sku: &str, gross: Decimal, rate: Option<Decimal>| ShopLine { sku: sku.into(), name: "x".into(), qty: Decimal::ONE, unit_gross: gross, vat_rate: rate };
        let order = |n: u32, lines: Vec<ShopLine>| ShopOrder { id: n.to_string(), number: n.to_string(), currency: "EUR".into(), total: lines.iter().map(|l| l.unit_gross).sum(), lines, customer: ShopCustomer { first_name: "Ada".into(), last_name: "Neri".into(), address: "Via Po 1".into(), zip: "10121".into(), ..Default::default() }, ..Default::default() };
        let mut nameless = order(2, vec![line("", dec!(10), Some(dec!(22)))]);
        nameless.customer = ShopCustomer { email: "solo@example.com".into(), ..Default::default() };
        let mut dollars = order(5, vec![line("", dec!(10), Some(dec!(19)))]);
        dollars.currency = "USD".into();
        let orders = [
            order(1, vec![line("CORSO", dec!(100), Some(dec!(0))), line("", dec!(5), None)]),
            nameless,
            ShopOrder { cancelled: true, ..order(3, vec![]) },
            order(4, vec![line("", dec!(10), Some(dec!(0)))]),
            dollars,
            // la spedizione prende l'aliquota delle merci
            ShopOrder { shipping_gross: dec!(5), total: dec!(15), ..order(6, vec![line("", dec!(10), Some(dec!(4)))]) },
        ];
        // un archivio in cui l'ordine 4 non si può salvare
        s.conn().execute_batch("CREATE TRIGGER no4 BEFORE INSERT ON shop_links WHEN NEW.remote_id = '4' BEGIN SELECT RAISE(ABORT, 'prova'); END").unwrap();
        let r = s.import_shop_orders("n", "Negozio", &orders).unwrap();
        assert_eq!((r.created.len(), r.cancelled, r.errors.len(), r.new_customers), (4, 1, 1, 2), "{:?}", r);
        assert!(r.errors[0].starts_with("Ordine 4:"), "{:?}", r.errors);
        let doc = |i: usize| s.document(r.created[i]).unwrap();
        // 0% con la natura dell'articolo; senza aliquota quella ordinaria, segnalata
        assert_eq!(doc(0).lines[0].vat.natura.as_deref(), Some("N4"));
        assert_eq!(doc(0).lines[1].vat.rate, dec!(22));
        assert!(r.notes[0].contains("non dice l'aliquota"), "{:?}", r.notes);
        assert_eq!(doc(1).party.display_name(), "solo@example.com");
        assert_eq!((doc(2).lines[0].vat.rate, doc(2).lines[0].vat.vat_id), (dec!(19), None));
        assert!(r.notes[2].contains("cambio") && r.notes[2].contains("19%"), "{:?}", r.notes);
        assert_eq!(doc(3).lines[1].vat.rate, dec!(4));
        assert_eq!(doc(0).party_id, doc(3).party_id, "stesso nome e indirizzo, senza email: stesso cliente");
        // tolto l'ostacolo, al prossimo scarico arriva solo quello mancante, con lo 0% da completare
        s.conn().execute_batch("DROP TRIGGER no4").unwrap();
        let r = s.import_shop_orders("n", "Negozio", &orders).unwrap();
        assert_eq!((r.created.len(), r.already, r.new_customers), (1, 4, 0));
        let d = s.document(r.created[0]).unwrap();
        assert_eq!((d.lines[0].vat.rate, d.lines[0].vat.natura.clone()), (dec!(0), None));
        assert!(d.internal_notes.contains("senza IVA"), "{}", d.internal_notes);
    }

    /// Aggiornare i prezzi da un file non cancella il resto dell'articolo.
    #[test]
    fn articoli_da_csv() {
        let s = Store::open_in_memory().unwrap();
        let vat10 = s.vat_codes().unwrap().into_iter().find(|v| v.code == "10").unwrap();
        let old = s
            .save_product(&Product { code: "A1".into(), description: "Vite".into(), category: "Ferramenta".into(), notes: "scaffale 3".into(), price: dec!(1), cost: dec!(0.4), vat_id: Some(vat10.id), manage_stock: true, min_stock: dec!(5), barcode: "8001234567897".into(), extra_prices: vec![dec!(2)], ..Default::default() })
            .unwrap();
        let read = |t: &str| openfatt_interop::csv::products_from_csv(t).items;
        let r = s.import_products(&read("codice;prezzo\nA1;1,50\nZZ;3\n")).unwrap();
        assert_eq!((r.created, r.updated, r.errors.len()), (0, 1, 1), "{:?}", r);
        assert!(r.errors[0].contains("Riga 3") && r.errors[0].contains("ZZ"), "{:?}", r.errors);
        let p = s.product(old.id).unwrap().unwrap();
        assert_eq!(p, Product { price: dec!(1.5), version: p.version, ..old.clone() });
        // stesso file: niente da fare
        assert_eq!(s.import_products(&read("codice;prezzo\nA1;1,50\n")).unwrap().unchanged, 1);
        // trovato dal codice a barre: il suo codice resta
        let r = s.import_products(&read("ean;descrizione;iva\n8001234567897;Vite zincata;Iva strana\n;Dado;4\n;Rondella;8%\n")).unwrap();
        assert_eq!((r.created, r.updated, r.notes.len()), (2, 1, 2), "{:?}", r);
        let p = s.product(old.id).unwrap().unwrap();
        assert_eq!((p.code.as_str(), p.description.as_str(), p.vat_id), ("A1", "Vite zincata", Some(vat10.id)));
        let all = s.products("", false).unwrap();
        let rate = |name: &str| all.iter().find(|p| p.description == name).and_then(|p| p.vat_id).and_then(|id| s.vat_code(id).unwrap()).unwrap().code;
        assert_eq!((rate("Dado"), rate("Rondella")), ("4".to_string(), "22".to_string()));
        // codice a barre di un altro articolo: si importa senza, e si dice
        let r = s.import_products(&read("codice;descrizione;barcode\nB1;Bullone;8001234567897\n")).unwrap();
        assert_eq!((r.created, r.notes.len()), (1, 1));
    }

    #[test]
    fn soggetti_da_csv() {
        let s = Store::open_in_memory().unwrap();
        let a = s.save_party(&Party { code: "C1".into(), name: "Rossi srl".into(), vat_number: "12345678903".into(), city: "Trento".into(), ..Default::default() }).unwrap();
        let items = openfatt_interop::csv::parties_from_csv("codice;ragione sociale;partita iva;citta\nF9;Rossi;12345678903;Bolzano\nC1;Bianchi;;Verona\n;Verdi;;Rovereto\n", PartyRole::Supplier).items;
        let r = s.import_parties(&items).unwrap();
        assert_eq!((r.created, r.updated, r.notes.len(), r.errors.len()), (2, 1, 1, 0), "{:?}", r);
        let a = s.party(a.id).unwrap().unwrap();
        assert_eq!((a.role, a.city.as_str()), (PartyRole::Both, "Trento"), "già cliente: ora anche fornitore, il resto non si tocca");
        // lo stesso file un'altra volta: chi ha partita IVA o lo stesso codice non si raddoppia
        let r = s.import_parties(&items[..1]).unwrap();
        assert_eq!((r.created, r.unchanged), (0, 1));
    }

    /// Le schede che ci sono non si toccano, ma quello che manca per fatturare a un ente si dice.
    #[test]
    fn enti_da_csv() {
        let s = Store::open_in_memory().unwrap();
        let read = |rows: &str| openfatt_interop::csv::parties_from_csv(&format!("denominazione;codice fiscale;codice destinatario\n{}", rows), PartyRole::Customer).items;
        // un ente nuovo entra già segnato; un secondo ufficio ha lo stesso codice fiscale
        let r = s.import_parties(&read("Comune, tecnico;00514490010;UFABCD\nComune, scuole;00514490010;UFEFGH\nAlfa;12345678903;ABC1234\n")).unwrap();
        assert_eq!((r.created, r.unchanged, r.notes.len()), (2, 1, 1), "{:?}", r);
        assert!(r.notes[0].starts_with("Comune, scuole: non importato.") && r.notes[0].contains("Comune, tecnico") && r.notes[0].contains("ufficio UFEFGH creare"), "{:?}", r.notes);
        let ente = s.find_party_by_tax_id("", "00514490010").unwrap().unwrap();
        assert_eq!((ente.sdi_code.as_str(), ente.is_pa), ("UFABCD", true));
        // importato con una versione che non lo riconosceva, o scritto a mano senza codice
        for sdi_code in ["UFABCD", ""] {
            let was = s.party(ente.id).unwrap().unwrap();
            let old = s.save_party(&Party { is_pa: false, sdi_code: sdi_code.into(), ..was }).unwrap();
            let r = s.import_parties(&read("Comune, tecnico;00514490010;UFABCD\n")).unwrap();
            assert_eq!((r.created, r.updated, r.unchanged, r.notes.len()), (0, 0, 1, 1), "{:?}", r);
            assert!(r.notes[0].contains("i suoi dati non cambiano") && r.notes[0].contains("spunta Pubblica Amministrazione"), "{:?}", r.notes);
            assert_eq!(s.party(ente.id).unwrap().unwrap(), old);
        }
        // la scheda è rimasta senza codice (la colonna aveva un altro nome) e nel file ci sono due
        // uffici: il suo è quello con lo stesso nome, o il primo; per l'altro ci vuole una scheda
        let two = ["Comune, tecnico;00514490010;UFABCD", "Comune, scuole;00514490010;UFEFGH"];
        for (card, rows) in [("Comune, tecnico", two), ("Comune, tecnico", [two[1], two[0]]), ("Municipio", two)] {
            s.save_party(&Party { name: card.into(), ..s.party(ente.id).unwrap().unwrap() }).unwrap();
            let file = format!("Denominazione;Codice fiscale;Codice univoco ufficio\n{}\n", rows.join("\n"));
            let r = s.import_parties(&openfatt_interop::csv::parties_from_csv(&file, PartyRole::Customer).items).unwrap();
            assert_eq!((r.created, r.unchanged, r.notes.len()), (0, 2, 2), "{:?}", r);
            let note = |who: &str| r.notes.iter().find(|n| n.starts_with(who)).cloned().unwrap_or_default();
            assert!(note("Comune, tecnico: c'era già").ends_with("e il codice ufficio UFABCD"), "{:?}", r.notes);
            let other = format!("in archivio come {}, a cui va l'ufficio UFABCD: per fatturare all'ufficio UFEFGH creare a mano", card);
            assert!(note("Comune, scuole: non importato.").contains(&other), "{:?}", r.notes);
        }
        // tutto a posto: niente da dire, nemmeno per un'azienda che c'è già
        let was = s.party(ente.id).unwrap().unwrap();
        s.save_party(&Party { is_pa: true, sdi_code: "UFABCD".into(), ..was }).unwrap();
        let r = s.import_parties(&read("Comune, tecnico;00514490010;UFABCD\nAlfa;12345678903;ABC1234\n")).unwrap();
        assert_eq!((r.unchanged, r.notes.len()), (2, 0), "{:?}", r);
        // creata a mano la scheda dell'altro ufficio, il programma la riconosce
        let schools = s.save_party(&Party { name: "Comune, scuole".into(), tax_code: "00514490010".into(), is_pa: true, sdi_code: "UFEFGH".into(), ..Default::default() }).unwrap();
        let r = s.import_parties(&read("Comune, tecnico;00514490010;UFABCD\nComune, scuole;00514490010;UFEFGH\n")).unwrap();
        assert_eq!((r.created, r.unchanged, r.notes.len()), (0, 2, 0), "{:?}", r);
        for (office, id) in [("UFEFGH", schools.id), ("UFABCD", ente.id), ("UFXXXX", ente.id), ("", ente.id)] {
            assert_eq!(s.find_office("", "00514490010", office).unwrap().map(|p| p.id), Some(id), "{}", office);
        }
        assert!(s.find_office("", "", "UFEFGH").unwrap().is_none());
        // senza codice fiscale nel file si riconosce dal codice cliente
        let file = openfatt_interop::csv::parties_from_csv("codice;denominazione;codice destinatario\nE7;Asl di Prova;UFLMNO\n", PartyRole::Customer).items;
        let asl = s.save_party(&Party { is_pa: false, ..file[0].clone() }).unwrap();
        let r = s.import_parties(&file).unwrap();
        assert!((r.created, r.unchanged) == (0, 1) && r.notes.len() == 1 && r.notes[0].contains("codice ufficio UFLMNO"), "{:?}", r);
        s.save_party(&Party { is_pa: true, ..asl }).unwrap();
        assert_eq!(s.import_parties(&file).unwrap().notes.len(), 0);
    }

    /// Il codice lo ha scritto chi ha comprato: si segnala, e a decidere è chi vende.
    #[test]
    fn ordine_online_con_un_codice_da_ufficio_pubblico() {
        let s = Store::open_in_memory().unwrap();
        let order = |id: &str, sdi: &str| ShopOrder {
            id: id.into(),
            number: id.into(),
            currency: "EUR".into(),
            total: dec!(10),
            lines: vec![ShopLine { name: "x".into(), qty: Decimal::ONE, unit_gross: dec!(10), vat_rate: Some(dec!(22)), ..Default::default() }],
            customer: ShopCustomer { company: format!("Scuola {}", id), email: format!("{}@prova.example", id), sdi_code: sdi.into(), ..Default::default() },
            ..Default::default()
        };
        let r = s.import_shop_orders("n", "Negozio", &[order("1", "UFABCD"), order("2", "ABC1234"), order("3", "")]).unwrap();
        assert_eq!((r.created.len(), r.notes.len()), (3, 1), "{:?}", r);
        assert!(r.notes[0].starts_with("Ordine 1: il codice destinatario del cliente (UFABCD) è di 6 caratteri, come quelli degli uffici pubblici"), "{:?}", r.notes);
        let d = s.document(r.created[0]).unwrap();
        assert!(!d.party.is_pa && d.internal_notes.contains("spuntare Pubblica Amministrazione"), "{}", d.internal_notes);
        // spuntata la casella, l'ordine successivo non lo ripete
        s.save_party(&Party { is_pa: true, ..s.party(d.party_id.unwrap()).unwrap().unwrap() }).unwrap();
        let again = ShopOrder { id: "4".into(), number: "4".into(), ..order("1", "UFABCD") };
        assert_eq!(s.import_shop_orders("n", "Negozio", &[again]).unwrap().notes.len(), 0);
    }
}
