//! Note fissate: un avviso legato a un cliente, fornitore, articolo o documento che
//! compare ogni volta che lo si apre, finché qualcuno non lo segna come visionato.

use rusqlite::params;

use crate::{now_sql, Result, Store, StoreError};

/// Cose a cui si può fissare una nota (stessi nomi degli allegati).
pub const PIN_ENTITIES: [&str; 3] = ["party", "product", "document"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PinnedNote {
    pub id: i64,
    /// "party", "product" o "document"
    pub entity: String,
    pub entity_id: i64,
    pub text: String,
    /// Vera finché la nota deve comparire all'apertura
    pub active: bool,
    pub created_at: String,
    pub created_by: String,
    /// Quando e da chi è stata segnata come visionata (vuoti se ancora attiva)
    pub seen_at: String,
    pub seen_by: String,
}

const COLS: &str = "id, entity, entity_id, text, active, created_at, created_by, seen_at, seen_by";

fn row(r: &rusqlite::Row) -> rusqlite::Result<PinnedNote> {
    Ok(PinnedNote {
        id: r.get(0)?,
        entity: r.get(1)?,
        entity_id: r.get(2)?,
        text: r.get(3)?,
        active: r.get::<_, i64>(4)? != 0,
        created_at: r.get(5)?,
        created_by: r.get(6)?,
        seen_at: r.get(7)?,
        seen_by: r.get(8)?,
    })
}

impl Store {
    /// Tutte le note fissate di una cosa, prima le attive, poi le più recenti.
    pub fn pinned_notes(&self, entity: &str, entity_id: i64) -> Result<Vec<PinnedNote>> {
        let mut st = self.conn().prepare(&format!("SELECT {} FROM pinned_notes WHERE entity = ?1 AND entity_id = ?2 ORDER BY active DESC, id DESC", COLS))?;
        let rows = st.query_map(params![entity, entity_id], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Le note che devono ancora comparire all'apertura (dalla più vecchia).
    pub fn active_pinned_notes(&self, entity: &str, entity_id: i64) -> Result<Vec<PinnedNote>> {
        let mut st = self.conn().prepare(&format!("SELECT {} FROM pinned_notes WHERE entity = ?1 AND entity_id = ?2 AND active = 1 ORDER BY id", COLS))?;
        let rows = st.query_map(params![entity, entity_id], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Quante note attive ha una cosa (per il contatore sul pulsante).
    pub fn active_pinned_count(&self, entity: &str, entity_id: i64) -> Result<usize> {
        let n: i64 = self.conn().query_row("SELECT COUNT(*) FROM pinned_notes WHERE entity = ?1 AND entity_id = ?2 AND active = 1", params![entity, entity_id], |r| r.get(0))?;
        Ok(n as usize)
    }

    /// Fissa una nuova nota (attiva) o ne corregge il testo. Restituisce l'id.
    pub fn save_pinned_note(&self, id: i64, entity: &str, entity_id: i64, text: &str) -> Result<i64> {
        let text = text.trim();
        if text.is_empty() {
            return Err(StoreError::Invalid("Scrivere il testo della nota".into()));
        }
        if !PIN_ENTITIES.contains(&entity) || entity_id <= 0 {
            return Err(StoreError::Invalid("La nota va fissata a un soggetto, un articolo o un documento già salvato".into()));
        }
        let id = if id == 0 {
            self.conn().execute(
                "INSERT INTO pinned_notes(entity, entity_id, text, active, created_at, created_by) VALUES (?1, ?2, ?3, 1, ?4, ?5)",
                params![entity, entity_id, text, now_sql(), self.current_user()],
            )?;
            self.conn().last_insert_rowid()
        } else {
            let n = self.conn().execute("UPDATE pinned_notes SET text = ?1 WHERE id = ?2", params![text, id])?;
            if n == 0 {
                return Err(StoreError::Invalid("La nota non esiste più".into()));
            }
            id
        };
        self.audit("pinned_note", id, "save", &format!("{}: {}", self.owner_name(entity, entity_id), text.chars().take(120).collect::<String>()))?;
        Ok(id)
    }

    /// A chi è fissata una nota e come comincia, per il registro delle operazioni.
    fn pinned_text(&self, id: i64) -> String {
        let row = self.conn().query_row("SELECT entity, entity_id, text FROM pinned_notes WHERE id = ?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)));
        row.map(|(entity, owner, text)| format!("{}: {}", self.owner_name(&entity, owner), text.chars().take(120).collect::<String>())).unwrap_or_default()
    }

    /// «Ok, visionato»: la nota non compare più all'apertura, ma resta nell'elenco.
    pub fn acknowledge_pinned_note(&self, id: i64) -> Result<()> {
        self.conn().execute("UPDATE pinned_notes SET active = 0, seen_at = ?1, seen_by = ?2 WHERE id = ?3", params![now_sql(), self.current_user(), id])?;
        self.audit("pinned_note", id, "seen", &self.pinned_text(id))?;
        Ok(())
    }

    /// Torna a far comparire una nota già visionata.
    pub fn reactivate_pinned_note(&self, id: i64) -> Result<()> {
        self.conn().execute("UPDATE pinned_notes SET active = 1, seen_at = '', seen_by = '' WHERE id = ?1", [id])?;
        self.audit("pinned_note", id, "reactivate", &self.pinned_text(id))?;
        Ok(())
    }

    pub fn delete_pinned_note(&self, id: i64) -> Result<()> {
        let what = self.pinned_text(id);
        self.conn().execute("DELETE FROM pinned_notes WHERE id = ?1", [id])?;
        self.audit("pinned_note", id, "delete", &what)?;
        Ok(())
    }

    /// Toglie le note di una cosa eliminata.
    pub(crate) fn drop_pinned_notes(&self, entity: &str, entity_id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM pinned_notes WHERE entity = ?1 AND entity_id = ?2", params![entity, entity_id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::Store;
    use openfatt_core::model::{DocKind, Document, Party, Product};

    #[test]
    fn nota_fissata_compare_finche_non_visionata() {
        let s = Store::open_in_memory().unwrap();
        let c = s.save_party(&Party { name: "Rossi".into(), ..Default::default() }).unwrap();
        let p = s.save_product(&Product { code: "MAGLIA".into(), description: "Maglia".into(), ..Default::default() }).unwrap();
        assert!(s.save_pinned_note(0, "party", c.id, "   ").is_err());
        assert!(s.save_pinned_note(0, "party", 0, "x").is_err());
        assert!(s.save_pinned_note(0, "cosa", c.id, "x").is_err());

        let n1 = s.save_pinned_note(0, "party", c.id, "Pagamento solo anticipato").unwrap();
        s.save_pinned_note(0, "party", c.id, "Chiedere il nuovo indirizzo PEC").unwrap();
        // stesso id ma su un articolo: non si mescola con il cliente
        s.save_pinned_note(0, "product", p.id, "Fuori produzione da gennaio").unwrap();
        let act = s.active_pinned_notes("party", c.id).unwrap();
        assert_eq!(act.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), ["Pagamento solo anticipato", "Chiedere il nuovo indirizzo PEC"]);
        assert_eq!(s.active_pinned_count("party", c.id).unwrap(), 2);
        assert_eq!(s.active_pinned_count("product", p.id).unwrap(), 1);

        // «Continua segnalazione» non tocca l'archivio; «Ok, visionato» la spegne
        s.acknowledge_pinned_note(n1).unwrap();
        let act = s.active_pinned_notes("party", c.id).unwrap();
        assert_eq!(act.len(), 1);
        let all = s.pinned_notes("party", c.id).unwrap();
        assert_eq!(all.len(), 2);
        let seen = all.iter().find(|n| n.id == n1).unwrap();
        assert!(!seen.active && !seen.seen_at.is_empty());

        s.reactivate_pinned_note(n1).unwrap();
        assert_eq!(s.active_pinned_count("party", c.id).unwrap(), 2);
        s.save_pinned_note(n1, "party", c.id, "Pagamento anticipato o contrassegno").unwrap();
        assert!(s.pinned_notes("party", c.id).unwrap().iter().any(|n| n.text == "Pagamento anticipato o contrassegno"));
        s.delete_pinned_note(n1).unwrap();
        assert_eq!(s.pinned_notes("party", c.id).unwrap().len(), 1);

        // eliminando il soggetto e il documento le loro note restano con loro nel cestino, e
        // spariscono quando si svuota
        s.delete_party(c.id).unwrap();
        assert_eq!(s.pinned_notes("party", c.id).unwrap().len(), 1);
        let mut d = Document::new(DocKind::Quote);
        d.lines.push(Default::default());
        let d = s.save_document(&d).unwrap();
        s.save_pinned_note(0, "document", d.id, "Attendere conferma del colore").unwrap();
        s.delete_document(d.id).unwrap();
        assert_eq!(s.pinned_notes("document", d.id).unwrap().len(), 1);
        assert_eq!(s.empty_trash().unwrap(), 2);
        assert!(s.pinned_notes("document", d.id).unwrap().is_empty() && s.pinned_notes("party", c.id).unwrap().is_empty());
    }
}
