//! Cronologia dei documenti e cestino: quello che si cambia o si elimina per sbaglio si può
//! riavere.
//!
//! - Ogni volta che un documento già salvato cambia, com'era prima resta nella cronologia.
//! - Documenti, clienti, fornitori e articoli eliminati restano nel cestino per [`TRASH_DAYS`]
//!   giorni. I loro numeri interni non si riusano mai (`Store::new_row_id`): allegati, note
//!   fissate, promemoria e tessere di un record eliminato non possono finire su uno nuovo, e
//!   tornano al loro posto se lo si ripristina.

use chrono::NaiveDateTime;
use rusqlite::{params, OptionalExtension};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use openfatt_core::calc;
use openfatt_core::model::{DocKind, DocLine, DocStatus, Document, LineKind, Party, Product};
use openfatt_core::money::{fmt_eur, fmt_it_trim};

use crate::{date_from_sql, dec_from_sql, now_sql, Area, Result, Store, StoreError};

/// Giorni di permanenza nel cestino.
pub const TRASH_DAYS: i64 = 90;
/// Versioni conservate per ogni documento (le più recenti).
const MAX_VERSIONS: i64 = 30;

/// Com'era un documento prima di una modifica.
#[derive(Debug, Clone, PartialEq)]
pub struct DocVersion {
    pub id: i64,
    pub document_id: i64,
    pub version: i64,
    /// Quando e da chi è stata sostituita.
    pub replaced_at: NaiveDateTime,
    pub replaced_by: String,
    pub total: Decimal,
}

/// Una cosa eliminata, ancora nel cestino.
#[derive(Debug, Clone, PartialEq)]
pub struct TrashItem {
    pub id: i64,
    pub deleted_at: NaiveDateTime,
    pub deleted_by: String,
    /// "document", "party" o "product"
    pub entity: String,
    pub entity_id: i64,
    pub kind: Option<DocKind>,
    pub title: String,
}

impl TrashItem {
    pub fn area(&self) -> Area {
        self.kind.map(crate::kind_area).unwrap_or(Area::Registry)
    }
    /// "Fattura", "Cliente o fornitore", "Articolo".
    pub fn what(&self) -> &'static str {
        match (&self.kind, self.entity.as_str()) {
            (Some(k), _) => k.label(),
            (_, "party") => "Cliente o fornitore",
            _ => "Articolo",
        }
    }
    /// Giorni che restano prima dell'eliminazione definitiva.
    pub fn days_left(&self, now: NaiveDateTime) -> i64 {
        (TRASH_DAYS - (now - self.deleted_at).num_days()).max(0)
    }
}

/// Quello che è tornato dal cestino.
#[derive(Debug, Clone, PartialEq)]
pub enum Restored {
    /// Il documento, in bozza, e quello che c'è da controllare.
    Document(Box<Document>, Vec<String>),
    Party(Box<Party>, Vec<String>),
    Product(Box<Product>, Vec<String>),
}

/// Quello che si perde o si stacca eliminando un record, per rimetterlo con lui.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Extras {
    /// Condizioni particolari: (cliente, articolo, categoria, dati)
    prices: Vec<(i64, Option<i64>, Option<String>, String)>,
    /// Prezzi di listino: (listino, quantità minima, prezzo)
    list_items: Vec<(i64, String, String)>,
    /// Fatture elettroniche del documento (ricevute, o scartate dallo SdI): numero interno,
    /// stato e impronta del file.
    einvoices: Vec<(i64, String, String)>,
    /// Ricorrenze di cui il documento è il modello: prossima data, attiva, dati.
    recurring: Vec<(String, bool, String)>,
}

#[derive(Serialize, Deserialize)]
struct Kept<T> {
    record: T,
    #[serde(default)]
    extras: Extras,
}

fn ts(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap_or_default()
}

/// Il documento senza i dati che, da soli, non sono una modifica: cambiano a ogni salvataggio o
/// con l'emissione.
fn content(d: &Document) -> Document {
    let mut d = d.clone();
    d.id = 0;
    d.version = 0;
    d.status = DocStatus::Draft;
    d.year = 0;
    d.created_at = None;
    d.updated_at = None;
    d.due_dates.clear();
    d.party.version = 0;
    d
}

/// Che cosa cambia passando dal documento `old` a `new`, in poche righe leggibili.
pub fn document_changes(old: &Document, new: &Document) -> Vec<String> {
    let mut out = Vec::new();
    let mut field = |name: &str, a: String, b: String| {
        if a != b {
            let show = |s: String| if s.trim().is_empty() { "vuoto".to_string() } else { s };
            out.push(format!("{}: da {} a {}", name, show(a), show(b)));
        }
    };
    let total = |d: &Document| calc::compute(d).map(|t| format!("€ {}", fmt_eur(t.total))).unwrap_or_default();
    field("Totale", total(old), total(new));
    field("Data", old.date.format("%d/%m/%Y").to_string(), new.date.format("%d/%m/%Y").to_string());
    field("Numero", old.number_label(), new.number_label());
    field(if new.kind.is_purchase() { "Fornitore" } else { "Cliente" }, old.party.display_name(), new.party.display_name());
    let pay = |d: &Document| d.payment.as_ref().map(|p| p.name.clone()).unwrap_or_default();
    field("Pagamento", pay(old), pay(new));
    field("Sconto sul documento", old.discount.trim().to_string(), new.discount.trim().to_string());
    if old.notes.trim() != new.notes.trim() {
        out.push("Note cambiate".into());
    }
    let name = |l: &DocLine| {
        let t = l.description.lines().next().unwrap_or("").trim();
        let t: String = if t.is_empty() { l.code.clone() } else { t.chars().take(50).collect() };
        format!("«{}»", t)
    };
    let items = |d: &Document| d.lines.iter().filter(|l| l.kind == LineKind::Item).cloned().collect::<Vec<_>>();
    let (a, b) = (items(old), items(new));
    for l in &b {
        match a.iter().find(|x| x.id == l.id && l.id != 0) {
            None => out.push(format!("Aggiunta la riga {} ({} x € {})", name(l), fmt_it_trim(l.qty, 0, 4), fmt_it_trim(l.unit_price, 2, 6))),
            Some(x) => {
                let mut what = Vec::new();
                if x.qty != l.qty {
                    what.push(format!("quantità da {} a {}", fmt_it_trim(x.qty, 0, 4), fmt_it_trim(l.qty, 0, 4)));
                }
                if x.unit_price != l.unit_price {
                    what.push(format!("prezzo da € {} a € {}", fmt_it_trim(x.unit_price, 2, 6), fmt_it_trim(l.unit_price, 2, 6)));
                }
                if x.discounts.trim() != l.discounts.trim() {
                    let show = |s: &str| if s.trim().is_empty() { "nessuno".to_string() } else { format!("{}%", s.trim()) };
                    what.push(format!("sconto da {} a {}", show(&x.discounts), show(&l.discounts)));
                }
                if x.vat != l.vat {
                    what.push(format!("IVA da {} a {}", x.vat.label(), l.vat.label()));
                }
                if x.description != l.description {
                    what.push("descrizione".into());
                }
                if !what.is_empty() {
                    out.push(format!("Riga {}: {}", name(l), what.join(", ")));
                }
            }
        }
    }
    for l in a.iter().filter(|x| !b.iter().any(|l| l.id == x.id)) {
        out.push(format!("Tolta la riga {} ({} x € {})", name(l), fmt_it_trim(l.qty, 0, 4), fmt_it_trim(l.unit_price, 2, 6)));
    }
    if out.is_empty() && content(old) != content(new) {
        out.push("Altri dati del documento".into());
    }
    out
}

impl Store {
    // ------------------------------------------------------------------
    // Numeri interni
    // ------------------------------------------------------------------

    /// Numero interno per una riga nuova di `table`: mai quello di una riga eliminata, perché
    /// allegati, note, promemoria e messaggi inviati si riferiscono alle righe con il loro
    /// numero. Va chiamato dentro una transazione.
    pub(crate) fn new_row_id(&self, table: &'static str) -> Result<i64> {
        let max: i64 = self.conn().query_row(&format!("SELECT COALESCE(MAX(id), 0) FROM {}", table), [], |r| r.get(0))?;
        if let Some((t, id)) = self.restoring.get() {
            if t == table {
                self.restoring.set(None);
                let used: i64 = self.conn().query_row(&format!("SELECT COUNT(*) FROM {} WHERE id = ?1", table), [id], |r| r.get(0))?;
                if used == 0 {
                    return Ok(id);
                }
            }
        }
        Ok(max.max(self.peek_counter(&format!("id_{}", table))? as i64) + 1)
    }

    pub(crate) fn retire_row_id(&self, table: &str, id: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO counters(name, value) VALUES (?1, ?2) ON CONFLICT(name) DO UPDATE SET value = MAX(value, excluded.value)",
            params![format!("id_{}", table), id],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Cronologia
    // ------------------------------------------------------------------

    /// Il documento da salvare è diverso da quello in archivio?
    pub(crate) fn content_changes(&self, doc: &Document) -> Result<bool> {
        let old: Option<String> = self.conn().query_row("SELECT data FROM documents WHERE id = ?1", [doc.id], |r| r.get(0)).optional()?;
        let old: Option<Document> = old.and_then(|o| serde_json::from_str(&o).ok());
        Ok(old.is_none_or(|o| content(&o) != content(doc)))
    }

    /// Mette nella cronologia com'è adesso il documento `id`, se `new_data` è diverso.
    pub(crate) fn keep_version(&self, id: i64, new_data: &str) -> Result<()> {
        let old: Option<(i64, Option<String>, String)> =
            self.conn().query_row("SELECT version, total, data FROM documents WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let Some((version, total, data)) = old else { return Ok(()) };
        if let (Ok(a), Ok(b)) = (serde_json::from_str::<Document>(&data), serde_json::from_str::<Document>(new_data)) {
            if content(&a) == content(&b) {
                return Ok(());
            }
        }
        self.conn().execute(
            "INSERT INTO doc_history(document_id, ts, user, version, total, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, now_sql(), self.current_user(), version, total.unwrap_or_else(|| "0".into()), data],
        )?;
        self.conn().execute(
            "DELETE FROM doc_history WHERE document_id = ?1 AND id NOT IN (SELECT id FROM doc_history WHERE document_id = ?1 ORDER BY id DESC LIMIT ?2)",
            params![id, MAX_VERSIONS],
        )?;
        Ok(())
    }

    /// Versioni precedenti del documento, dalla più recente.
    pub fn document_versions(&self, id: i64) -> Result<Vec<DocVersion>> {
        let mut st = self.conn().prepare("SELECT id, version, ts, user, total FROM doc_history WHERE document_id = ?1 ORDER BY id DESC")?;
        let rows = st.query_map([id], |r| {
            Ok(DocVersion {
                id: r.get(0)?,
                document_id: id,
                version: r.get(1)?,
                replaced_at: ts(&r.get::<_, String>(2)?),
                replaced_by: r.get(3)?,
                total: dec_from_sql(r.get(4)?),
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Il documento com'era in una versione della cronologia.
    pub fn document_version(&self, version_id: i64) -> Result<Document> {
        let row: Option<(i64, i64, String)> =
            self.conn().query_row("SELECT document_id, version, data FROM doc_history WHERE id = ?1", [version_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let (id, version, data) = row.ok_or_else(|| StoreError::NotFound("versione del documento".into()))?;
        let mut d: Document = serde_json::from_str(&data)?;
        d.id = id;
        d.version = version;
        Ok(d)
    }

    /// Una versione della cronologia pronta per tornare nel documento `current`: numero, stato
    /// e scadenze restano quelli di adesso. Restituisce anche quello che c'è da controllare.
    /// Non salva niente.
    pub fn version_for(&self, version_id: i64, current: &Document) -> Result<(Document, Vec<String>)> {
        let mut d = self.document_version(version_id)?;
        if d.id != current.id {
            return Err(StoreError::NotFound("versione di questo documento".into()));
        }
        d.version = current.version;
        d.status = current.status;
        d.number = current.number;
        d.series = current.series.clone();
        d.year = current.year;
        d.created_at = current.created_at;
        d.due_dates = current.due_dates.clone();
        if current.status != DocStatus::Draft {
            d.kind = current.kind;
        }
        let mut check = Vec::new();
        self.check_links(&mut d, &mut check)?;
        Ok((d, check))
    }

    // ------------------------------------------------------------------
    // Cestino
    // ------------------------------------------------------------------

    fn to_trash<T: Serialize>(&self, entity: &str, table: &str, id: i64, kind: Option<DocKind>, title: &str, record: &T, extras: Extras) -> Result<()> {
        let data = serde_json::to_string(&Kept { record, extras })?;
        self.conn().execute(
            "INSERT INTO trash(ts, user, entity, entity_id, kind, title, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![now_sql(), self.current_user(), entity, id, kind.map(|k| k.code()).unwrap_or(""), title, data],
        )?;
        self.retire_row_id(table, id)
    }

    /// Nel cestino prima di eliminare il documento (dentro la transazione che lo elimina).
    pub(crate) fn trash_document(&self, d: &Document) -> Result<()> {
        let total = calc::compute(d).map(|t| format!(" · € {}", fmt_eur(t.total))).unwrap_or_default();
        let name = d.party.display_name();
        let title = format!("{}{}{}", d.title(), if name.is_empty() { String::new() } else { format!(" · {}", name) }, total);
        let mut st = self.conn().prepare("SELECT id, status, hash FROM einvoices WHERE document_id = ?1 ORDER BY id")?;
        let einvoices = st.query_map([d.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
        let mut st = self.conn().prepare("SELECT next_date, active, data FROM recurring WHERE template_id = ?1 ORDER BY id")?;
        let recurring = st.query_map([d.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
        self.to_trash("document", "documents", d.id, Some(d.kind), &title, d, Extras { einvoices, recurring, ..Default::default() })
    }

    pub(crate) fn trash_party(&self, p: &Party) -> Result<()> {
        let extras = Extras { prices: self.price_rows("party_id", p.id)?, ..Default::default() };
        self.to_trash("party", "parties", p.id, None, format!("{} {}", p.code, p.display_name()).trim(), p, extras)
    }

    pub(crate) fn trash_product(&self, p: &Product) -> Result<()> {
        let mut st = self.conn().prepare("SELECT list_id, min_qty, price FROM price_list_items WHERE product_id = ?1")?;
        let list_items = st.query_map([p.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
        let extras = Extras { prices: self.price_rows("product_id", p.id)?, list_items, ..Default::default() };
        self.to_trash("product", "products", p.id, None, format!("{} {}", p.code, p.description.lines().next().unwrap_or("")).trim(), p, extras)
    }

    fn price_rows(&self, column: &str, id: i64) -> Result<Vec<(i64, Option<i64>, Option<String>, String)>> {
        let mut st = self.conn().prepare(&format!("SELECT party_id, product_id, category, data FROM party_prices WHERE {} = ?1 ORDER BY id", column))?;
        let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Cose nel cestino che l'utente può vedere, dall'ultima eliminata.
    pub fn trash_items(&self) -> Result<Vec<TrashItem>> {
        let mut st = self.conn().prepare("SELECT id, ts, user, entity, entity_id, kind, title FROM trash ORDER BY id DESC")?;
        let rows = st.query_map([], |r| {
            Ok(TrashItem {
                id: r.get(0)?,
                deleted_at: ts(&r.get::<_, String>(1)?),
                deleted_by: r.get(2)?,
                entity: r.get(3)?,
                entity_id: r.get(4)?,
                kind: DocKind::from_code(&r.get::<_, String>(5)?),
                title: r.get(6)?,
            })
        })?;
        let all: Vec<TrashItem> = rows.collect::<std::result::Result<_, _>>()?;
        let user = self.logged.borrow();
        Ok(all.into_iter().filter(|t| user.as_ref().map(|u| u.can_read(t.area())).unwrap_or(true)).collect())
    }

    fn trash_item(&self, id: i64) -> Result<TrashItem> {
        self.trash_items()?.into_iter().find(|t| t.id == id).ok_or_else(|| StoreError::NotFound("elemento del cestino".into()))
    }

    /// Rimette al suo posto una cosa eliminata, con lo stesso numero interno: allegati, note e
    /// promemoria tornano da soli. Un documento torna in bozza, con il suo numero se è ancora
    /// libero.
    pub fn restore_from_trash(&self, id: i64) -> Result<Restored> {
        let item = self.trash_item(id)?;
        let _g = self.need(item.area())?;
        let tx = self.begin()?;
        let data: String = self.conn().query_row("SELECT data FROM trash WHERE id = ?1", [id], |r| r.get(0))?;
        let table = match item.entity.as_str() {
            "document" => "documents",
            "party" => "parties",
            _ => "products",
        };
        self.restoring.set(Some((table, item.entity_id)));
        let done = {
            // anche se il ripristino si interrompe, il numero non resta prenotato
            struct Clear<'a>(&'a Store);
            impl Drop for Clear<'_> {
                fn drop(&mut self) {
                    self.0.restoring.set(None);
                }
            }
            let _clear = Clear(self);
            self.put_back(&item, &data)?
        };
        self.conn().execute("DELETE FROM trash WHERE id = ?1", [id])?;
        self.audit(&item.entity, item.entity_id, "restore", &item.title)?;
        tx.commit()?;
        Ok(done)
    }

    fn put_back(&self, item: &TrashItem, data: &str) -> Result<Restored> {
        match item.entity.as_str() {
            "document" => {
                let k: Kept<Document> = serde_json::from_str(data)?;
                let mut d = k.record;
                let mut check = Vec::new();
                let version = d.version;
                let was = d.clone();
                d.id = 0;
                d.version = 0;
                d.due_dates.clear();
                if d.kind == DocKind::RetailSale {
                    // l'incasso non è più in cassa: resta da consultare
                    d.status = DocStatus::Cancelled;
                    check.push("la vendita al banco torna come annullata: se è avvenuta, registrarla di nuovo dal Banco".to_string());
                } else if d.status == DocStatus::Issued {
                    d.status = DocStatus::Draft;
                    check.push("è tornato in bozza: controllarlo ed emetterlo di nuovo".to_string());
                }
                if let Some(n) = d.number {
                    let taken: i64 = self.conn().query_row(
                        "SELECT COUNT(*) FROM documents WHERE register = ?1 AND series = ?2 AND year = ?3 AND number = ?4",
                        params![d.kind.numbering_register(), d.series.trim(), chrono::Datelike::year(&d.date), n],
                        |r| r.get(0),
                    )?;
                    if taken > 0 {
                        d.number = None;
                        check.push(format!("il numero {} intanto è stato usato: ne ha preso uno nuovo", n));
                    }
                }
                self.check_links(&mut d, &mut check)?;
                let saved = self.save_document(&d)?;
                if saved.status == DocStatus::Draft {
                    // le scadenze che aveva, indicate dal fornitore o spostate a mano
                    self.write_dues(&saved, calc::compute(&saved).ok().as_ref(), Some(&was))?;
                }
                for (next, active, data) in &k.extras.recurring {
                    self.conn().execute("INSERT INTO recurring(template_id, next_date, active, data) VALUES (?1, ?2, ?3, ?4)", params![saved.id, next, active, data])?;
                    if *active {
                        check.push(format!("è il modello di un documento ricorrente: i documenti si generano di nuovo, dal {}", date_from_sql(next).format("%d/%m/%Y")));
                    }
                }
                if !k.extras.recurring.is_empty() {
                    self.keep_out_of_registers(saved.id)?;
                }
                // il numero di versione riprende da dov'era: registri IVA e statistiche già
                // calcolati (anche su altre postazioni) non scambiano il documento per com'era prima
                self.conn().execute("UPDATE documents SET version = ?1 WHERE id = ?2", params![version + 1, saved.id])?;
                for (e, status, hash) in &k.extras.einvoices {
                    let n = self.conn().execute("UPDATE einvoices SET document_id = ?1, status = ?2 WHERE id = ?3 AND hash = ?4 AND document_id IS NULL", params![saved.id, status, e, hash])?;
                    let other: Option<Option<i64>> = self.conn().query_row("SELECT document_id FROM einvoices WHERE id = ?1 AND hash = ?2", params![e, hash], |r| r.get(0)).optional()?;
                    if let (0, Some(Some(other))) = (n, other) {
                        check.push(format!("la sua fattura elettronica intanto è stata registrata di nuovo ({}): controllare di non avere due volte lo stesso documento", self.document(other)?.title()));
                    }
                }
                Ok(Restored::Document(Box::new(self.document(saved.id)?), check))
            }
            "party" => {
                let k: Kept<Party> = serde_json::from_str(data)?;
                let (mut p, mut check) = (Party { id: 0, version: 0, ..k.record }, Vec::new());
                if self.gone(&mut p.default_payment_id, |s, id| Ok(s.payment_method(id)?.is_some()))? {
                    check.push("la modalità di pagamento abituale non c'è più: sceglierne un'altra".to_string());
                }
                if self.gone(&mut p.price_list_id, |s, id| Ok(s.price_list(id)?.is_some()))? {
                    check.push("il listino assegnato non c'è più".to_string());
                }
                if self.gone(&mut p.agent_id, |s, id| Ok(s.agent(id)?.is_some()))? {
                    check.push("l'agente assegnato non c'è più".to_string());
                }
                let p = self.save_party(&p)?;
                self.put_back_prices(&k.extras, Some(p.id), None)?;
                Ok(Restored::Party(Box::new(p), check))
            }
            _ => {
                let k: Kept<Product> = serde_json::from_str(data)?;
                let (mut p, mut check) = (Product { id: 0, version: 0, ..k.record }, Vec::new());
                if self.gone(&mut p.supplier_id, |s, id| Ok(s.party(id)?.is_some()))? {
                    check.push("il fornitore non c'è più".to_string());
                }
                let parts = p.components.len();
                let missing = p.components.iter().map(|c| Ok(self.product(c.product_id)?.is_none())).collect::<Result<Vec<bool>>>()?;
                let mut missing = missing.into_iter();
                p.components.retain(|_| !missing.next().unwrap_or(false));
                if p.components.len() < parts {
                    check.push(format!("{} del gruppo non c'è più: controllare la composizione", openfatt_core::count(parts - p.components.len(), "componente", "componenti")));
                }
                let p = self.save_product(&p)?;
                self.put_back_prices(&k.extras, None, Some(p.id))?;
                for (list, min_qty, price) in &k.extras.list_items {
                    self.conn().execute(
                        "INSERT OR IGNORE INTO price_list_items(list_id, product_id, min_qty, price) SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM price_lists WHERE id = ?1)",
                        params![list, p.id, min_qty, price],
                    )?;
                }
                Ok(Restored::Product(Box::new(p), check))
            }
        }
    }

    /// Toglie un riferimento a una cosa che intanto è stata eliminata. Vero se l'ha tolto.
    fn gone(&self, link: &mut Option<i64>, exists: impl Fn(&Store, i64) -> Result<bool>) -> Result<bool> {
        match *link {
            Some(id) if !exists(self, id)? => {
                *link = None;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn put_back_prices(&self, x: &Extras, party: Option<i64>, product: Option<i64>) -> Result<()> {
        for (pa, pr, category, data) in &x.prices {
            let (pa, pr) = (party.unwrap_or(*pa), if product.is_some() { product } else { *pr });
            self.conn().execute(
                "INSERT INTO party_prices(party_id, product_id, category, data) SELECT ?1, ?2, ?3, json_set(?4, '$.party_id', ?1, '$.product_id', ?2)
                 WHERE EXISTS (SELECT 1 FROM parties WHERE id = ?1) AND (?2 IS NULL OR EXISTS (SELECT 1 FROM products WHERE id = ?2))",
                params![pa, pr, category, data],
            )?;
        }
        Ok(())
    }

    /// Collegamenti di un documento che torna dal cestino o dalla cronologia: restano quelli
    /// con cose che ci sono ancora (la merce di un DDT non si scarica due volte), avvisando se
    /// intanto le stesse righe sono state riprese altrove.
    fn check_links(&self, d: &mut Document, check: &mut Vec<String>) -> Result<()> {
        // quello che il documento riprende già adesso (vuoto per uno che torna dal cestino)
        let own = |line: i64| -> Result<Decimal> {
            if d.id == 0 {
                return Ok(Decimal::ZERO);
            }
            let mut st = self.conn().prepare("SELECT qty FROM doc_lines WHERE document_id = ?1 AND source_line_id = ?2")?;
            let rows = st.query_map(params![d.id, line], |r| Ok(dec_from_sql(r.get(0)?)))?;
            Ok(rows.collect::<std::result::Result<Vec<Decimal>, _>>()?.into_iter().sum())
        };
        let mut taken: std::collections::HashMap<i64, Decimal> = Default::default();
        for line in d.lines.iter().filter_map(|l| l.source_line_id) {
            taken.insert(line, self.fulfilled_qty(line)? - own(line)?);
        }
        if let Some(p) = d.party_id {
            if self.party(p)?.is_none() {
                d.party_id = None;
                check.push("il cliente o fornitore non c'è più: sceglierlo di nuovo".into());
            }
        }
        // nome e rate restano scritti sul documento, e con loro le scadenze
        if self.gone(&mut d.payment_id, |s, id| Ok(s.payment_method(id)?.is_some()))? {
            let name = d.payment.as_ref().map(|p| format!(" «{}»", p.name)).unwrap_or_default();
            check.push(format!("la modalità di pagamento{} non c'è più: sceglierne un'altra", name));
        }
        if self.gone(&mut d.agent_id, |s, id| Ok(s.agent(id)?.is_some()))? {
            check.push("l'agente non c'è più: sceglierlo di nuovo".into());
        }
        self.gone(&mut d.price_list_id, |s, id| Ok(s.price_list(id)?.is_some()))?;
        let mut gone: Vec<String> = Vec::new();
        for l in d.lines.iter_mut() {
            if let Some(p) = l.product_id {
                if self.product(p)?.is_none() {
                    l.product_id = None;
                    gone.push(if l.code.trim().is_empty() { l.description.lines().next().unwrap_or("").to_string() } else { l.code.clone() });
                }
            }
        }
        if !gone.is_empty() {
            check.push(format!("articoli che non ci sono più: {} (le righe restano, ma non muovono il magazzino)", gone.join(", ")));
        }
        let alive = |id: i64| -> Result<Option<Document>> { Ok(self.kind_of(id)?.map(|_| self.document(id)).transpose()?.filter(|s| s.status != DocStatus::Cancelled)) };
        let mut sources: std::collections::HashMap<i64, Option<Document>> = Default::default();
        let mut twice: Vec<String> = Vec::new();
        for l in d.lines.iter_mut() {
            let Some(src) = l.source_doc_id else { continue };
            if let std::collections::hash_map::Entry::Vacant(e) = sources.entry(src) {
                e.insert(alive(src)?);
            }
            match &sources[&src] {
                None => {
                    l.source_doc_id = None;
                    l.source_line_id = None;
                }
                Some(s) => {
                    let whole = l.source_line_id.and_then(|id| s.lines.iter().find(|x| x.id == id)).map(|x| x.qty);
                    if let (Some(line), Some(whole)) = (l.source_line_id, whole) {
                        let title = s.title();
                        if (taken.get(&line).copied().unwrap_or_default() + l.qty).abs() > whole.abs() && !twice.contains(&title) {
                            twice.push(title);
                        }
                    }
                }
            }
        }
        if sources.values().any(|s| s.is_none()) {
            check.push("il documento da cui derivava non c'è più: le righe non sono più collegate".into());
        }
        if !twice.is_empty() {
            check.push(format!("le righe di {} intanto sono state riprese anche in un altro documento", twice.join(", ")));
        }
        for link in [&mut d.from_receipt_id, &mut d.down_payment_of] {
            if let Some(id) = *link {
                if alive(id)?.is_none() {
                    *link = None;
                }
            }
        }
        Ok(())
    }

    /// Elimina per sempre una cosa del cestino, con i suoi allegati e le sue note.
    pub fn delete_from_trash(&self, id: i64) -> Result<()> {
        let item = self.trash_item(id)?;
        let _g = self.need(item.area())?;
        let tx = self.begin()?;
        self.forget(&item)?;
        self.audit(&item.entity, item.entity_id, "trash_delete", &item.title)?;
        tx.commit()
    }

    /// Svuota il cestino (le cose che l'utente può modificare). Restituisce quante.
    pub fn empty_trash(&self) -> Result<usize> {
        let items: Vec<TrashItem> = {
            let user = self.logged.borrow();
            self.trash_items()?.into_iter().filter(|t| user.as_ref().map(|u| u.can_write(t.area())).unwrap_or(true)).collect()
        };
        let areas: Vec<Area> = items.iter().map(|t| t.area()).collect();
        let _g = self.need_all(&areas)?;
        let tx = self.begin()?;
        for t in &items {
            self.forget(t)?;
        }
        self.audit("trash", 0, "empty", &format!("{} elementi", items.len()))?;
        tx.commit()?;
        Ok(items.len())
    }

    fn forget(&self, t: &TrashItem) -> Result<()> {
        // se intanto il record è tornato (o il numero è stato riusato da una versione
        // precedente del programma) gli allegati sono suoi
        let table = match t.entity.as_str() {
            "document" => "documents",
            "party" => "parties",
            _ => "products",
        };
        let alive: i64 = self.conn().query_row(&format!("SELECT COUNT(*) FROM {} WHERE id = ?1", table), [t.entity_id], |r| r.get(0))?;
        if alive == 0 {
            if t.entity == "document" {
                self.conn().execute("DELETE FROM doc_history WHERE document_id = ?1", [t.entity_id])?;
            }
            self.conn().execute("DELETE FROM attachments WHERE entity_id = ?1 AND (entity = ?2 OR (?2 = 'product' AND entity = 'product_photo'))", params![t.entity_id, t.entity])?;
            self.drop_pinned_notes(&t.entity, t.entity_id)?;
        }
        self.conn().execute("DELETE FROM trash WHERE id = ?1", [t.id])?;
        Ok(())
    }

    /// Toglie dal cestino quello che ci è rimasto più di [`TRASH_DAYS`] giorni (all'apertura
    /// dell'archivio).
    pub(crate) fn purge_trash(&self) -> Result<()> {
        let limit = (chrono::Local::now().naive_local() - chrono::Duration::days(TRASH_DAYS)).format("%Y-%m-%d %H:%M:%S").to_string();
        let old: Vec<(i64, String, i64)> = {
            let mut st = self.conn().prepare("SELECT id, entity, entity_id FROM trash WHERE ts < ?1")?;
            let rows = st.query_map([&limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        if old.is_empty() {
            return Ok(());
        }
        let tx = self.begin()?;
        for (id, entity, entity_id) in &old {
            self.forget(&TrashItem { id: *id, deleted_at: Default::default(), deleted_by: String::new(), entity: entity.clone(), entity_id: *entity_id, kind: None, title: String::new() })?;
        }
        self.audit("trash", 0, "purge", &format!("{} elementi eliminati da più di {} giorni", old.len(), TRASH_DAYS))?;
        tx.commit()
    }
}
