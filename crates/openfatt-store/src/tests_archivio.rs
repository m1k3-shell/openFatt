//! Prove delle correzioni all'archivio: più postazioni, cronologia, cestino, numerazione,
//! distinte, documenti ricorrenti.

use chrono::NaiveDate;
use openfatt_core::dec;
use openfatt_core::model::*;
use rust_decimal::Decimal;

use super::*;

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

/// File temporaneo cancellato alla fine della prova.
struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str) -> TempFile {
        let p = std::env::temp_dir().join(format!("openfatt-{}-{}.gadb", name, std::process::id()));
        let t = TempFile(p);
        t.remove();
        t
    }
    fn remove(&self) {
        for ext in ["", "-wal", "-shm", "-journal"] {
            let mut p = self.0.clone().into_os_string();
            p.push(ext);
            let _ = std::fs::remove_file(PathBuf::from(p));
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        self.remove();
    }
}

fn fill(s: &Store) -> (Party, Product, VatRef) {
    let c = s.save_party(&Party { name: "Cliente Uno S.r.l.".into(), vat_number: "12345678903".into(), address: "Via Roma 1".into(), zip: "38122".into(), city: "Trento".into(), province: "TN".into(), sdi_code: "ABCDEFG".into(), ..Default::default() }).unwrap();
    let v = s.vat_codes().unwrap().into_iter().find(|v| v.code == "22").unwrap();
    let p = s.save_product(&Product { code: "A1".into(), description: "Articolo uno".into(), price: dec!(10), vat_id: Some(v.id), cost: dec!(6), manage_stock: true, ..Default::default() }).unwrap();
    (c, p, VatRef::from_code(&v))
}

fn setup() -> (Store, Party, Product, VatRef) {
    let s = Store::open_in_memory().unwrap();
    let (c, p, v) = fill(&s);
    (s, c, p, v)
}

fn line(p: &Product, qty: Decimal, v: &VatRef) -> DocLine {
    DocLine { product_id: Some(p.id), code: p.code.clone(), description: p.description.clone(), qty, unit_price: p.price, vat: v.clone(), ..Default::default() }
}

fn draft(s: &Store, kind: DocKind, c: &Party, date: NaiveDate, lines: Vec<DocLine>) -> Document {
    s.save_document(&Document { date, party_id: Some(c.id), lines, ..Document::new(kind) }).unwrap()
}

fn issued(s: &Store, kind: DocKind, c: &Party, date: NaiveDate, lines: Vec<DocLine>) -> Document {
    let x = draft(s, kind, c, date, lines);
    s.issue_document(x.id).unwrap()
}

fn text<T: std::fmt::Debug>(r: Result<T>) -> String {
    r.unwrap_err().to_string()
}

// ---------------------------------------------------------------- più postazioni

#[test]
fn due_postazioni_non_scrivono_insieme() {
    let f = TempFile::new("postazioni");
    let a = Store::open(&f.0).unwrap();
    let (c, _, v) = fill(&a);
    let b = Store::open(&f.0).unwrap();
    b.conn().busy_timeout(std::time::Duration::from_millis(60)).unwrap();
    let doc = issued(&a, DocKind::Invoice, &c, d(2026, 3, 1), vec![DocLine { description: "Servizio".into(), qty: dec!(1), unit_price: dec!(100), vat: v, ..Default::default() }]);
    let due = a.dues_of_document(doc.id).unwrap().remove(0);
    {
        // mentre la prima postazione registra l'incasso, la seconda non può cominciare il suo
        // leggendo un residuo già vecchio
        let tx = a.begin().unwrap();
        a.pay_due(due.id, d(2026, 4, 1), dec!(100), "Banca", false).unwrap();
        assert!(b.pay_due(due.id, d(2026, 4, 1), dec!(100), "Banca", false).is_err());
        tx.commit().unwrap();
    }
    // poi vede il residuo vero: 22 e non 122
    assert!(text(b.pay_due(due.id, d(2026, 4, 1), dec!(100), "Banca", false)).contains("supera il residuo"));
    b.pay_due(due.id, d(2026, 4, 1), dec!(22), "Banca", false).unwrap();
    assert!(a.due_list(true, None).unwrap().is_empty());
    // una transazione non confermata non lascia niente, né blocca le altre
    {
        let _tx = a.begin().unwrap();
        a.save_party(&Party { name: "Non confermato".into(), ..Default::default() }).unwrap();
    }
    assert_eq!(b.parties(&PartyFilter::default()).unwrap().len(), 1);
    assert!(a.conn().is_autocommit());
}

#[test]
fn archivio_di_una_versione_piu_recente_non_si_apre() {
    let f = TempFile::new("recente");
    drop(Store::open(&f.0).unwrap());
    let c = Connection::open(&f.0).unwrap();
    c.pragma_update(None, "user_version", migrations::MIGRATIONS.len() as i64 + 1).unwrap();
    drop(c);
    let e = match Store::open(&f.0) {
        Ok(_) => panic!("aperto"),
        Err(e) => e.to_string(),
    };
    assert!(e.contains("versione più recente"), "{}", e);
}

#[test]
fn impostazione_illeggibile_resta_da_parte() {
    let (s, ..) = setup();
    s.conn().execute("INSERT INTO settings(key, value) VALUES ('bank', '{\"sia\": 12, rovinato')", []).unwrap();
    assert_eq!(s.bank_settings().unwrap(), BankSettings::default());
    s.set_bank_settings(&BankSettings { sia: "A1B2C".into(), ..Default::default() }).unwrap();
    assert_eq!(s.bank_settings().unwrap().sia, "A1B2C");
    assert_eq!(s.unreadable_settings().unwrap(), ["bank"]);
    let kept: String = s.conn().query_row("SELECT value FROM settings WHERE key = 'illeggibile:bank'", [], |r| r.get(0)).unwrap();
    assert!(kept.contains("rovinato"));
}

// ---------------------------------------------------------------- cronologia

#[test]
fn cronologia_di_un_documento() {
    let (s, c, p, v) = setup();
    let a = draft(&s, DocKind::Quote, &c, d(2026, 5, 4), vec![line(&p, dec!(2), &v)]);
    assert!(s.document_versions(a.id).unwrap().is_empty());
    // risalvato senza cambiare niente: nessuna versione
    let a = s.save_document(&a).unwrap();
    assert!(s.document_versions(a.id).unwrap().is_empty());
    let mut b = a.clone();
    b.lines[0].qty = dec!(5);
    b.lines[0].unit_price = dec!(9.5);
    b.lines.push(DocLine { description: "Trasporto".into(), qty: dec!(1), unit_price: dec!(15), vat: v.clone(), ..Default::default() });
    b.notes = "Consegna al piano".into();
    let b = s.save_document(&b).unwrap();
    let vs = s.document_versions(a.id).unwrap();
    assert_eq!(vs.len(), 1);
    assert_eq!(vs[0].total, dec!(24.40));
    let old = s.document_version(vs[0].id).unwrap();
    assert_eq!((old.lines.len(), old.lines[0].qty, old.id), (1, dec!(2), a.id));
    let changes = document_changes(&old, &b);
    assert_eq!(
        changes,
        [
            "Totale: da € 24,40 a € 76,25",
            "Note cambiate",
            "Riga «Articolo uno»: quantità da 2 a 5, prezzo da € 10,00 a € 9,50",
            "Aggiunta la riga «Trasporto» (1 x € 15,00)",
        ]
    );
    // emettere non è una modifica del contenuto
    let b = s.issue_document(b.id).unwrap();
    assert_eq!(s.document_versions(a.id).unwrap().len(), 1);
    assert!(document_changes(&b, &b).is_empty());
    // si tengono le ultime trenta
    let mut x = b;
    for n in 0..35 {
        x.internal_notes = format!("nota {}", n);
        x = s.save_document(&x).unwrap();
    }
    let vs = s.document_versions(a.id).unwrap();
    assert_eq!(vs.len(), 30);
    assert_eq!(s.document_version(vs[0].id).unwrap().internal_notes, "nota 33");
    // una versione vecchia torna nel documento aperto, con numero, stato e scadenze di adesso
    let first = s.document_versions(a.id).unwrap().last().unwrap().id;
    let now = s.document(a.id).unwrap();
    let (back, check) = s.version_for(first, &now).unwrap();
    assert_eq!((back.id, back.version, back.status, back.number), (now.id, now.version, now.status, now.number));
    assert!(back.internal_notes != now.internal_notes && check.is_empty(), "{:?}", check);
    let saved = s.save_document(&back).unwrap();
    assert_eq!(saved.internal_notes, back.internal_notes);
    s.save_document(&Document { internal_notes: "nota 34".into(), ..saved }).unwrap();
    let other = draft(&s, DocKind::Quote, &c, d(2026, 5, 4), vec![line(&p, dec!(2), &v)]);
    assert!(s.version_for(first, &other).is_err());
    // anche le note interne cambiate dall'elenco
    s.set_internal_notes(a.id, "dall'elenco").unwrap();
    let vs = s.document_versions(a.id).unwrap();
    assert_eq!(s.document_version(vs[0].id).unwrap().internal_notes, "nota 34");
}

/// Tornando a una versione vecchia le righe riprese da un altro documento non contano due
/// volte, e quelle di articoli eliminati nel frattempo restano senza collegamento.
#[test]
fn versione_vecchia_con_collegamenti() {
    let (s, c, p, v) = setup();
    let ddt = issued(&s, DocKind::DeliveryNote, &c, d(2026, 2, 1), vec![line(&p, dec!(4), &v)]);
    let inv = s.transform(&[ddt.id], DocKind::Invoice).unwrap();
    let x = s.save_product(&Product { code: "X".into(), description: "Provvisorio".into(), ..Default::default() }).unwrap();
    let mut b = inv.clone();
    b.lines.push(line(&x, dec!(1), &v));
    let b = s.save_document(&b).unwrap();
    let mut done = b.clone();
    done.lines.pop();
    let done = s.save_document(&done).unwrap();
    s.delete_product(x.id).unwrap();
    let with_x = s.document_versions(inv.id).unwrap()[0].id;
    let (back, check) = s.version_for(with_x, &done).unwrap();
    assert_eq!(check, ["articoli che non ci sono più: X (le righe restano, ma non muovono il magazzino)"]);
    assert_eq!(back.lines.last().unwrap().product_id, None);
    assert!(back.lines.iter().any(|l| l.source_doc_id == Some(ddt.id)));
    s.save_document(&back).unwrap();
}

// ---------------------------------------------------------------- cestino

#[test]
fn documento_eliminato_e_ripristinato() {
    let (s, c, p, v) = setup();
    s.add_manual_stock_move(&StockMove { product_id: p.id, qty: dec!(10), reason: "Carico iniziale".into(), date: d(2026, 1, 1), ..Default::default() }).unwrap();
    let ddt = issued(&s, DocKind::DeliveryNote, &c, d(2026, 2, 1), vec![line(&p, dec!(4), &v)]);
    let inv = s.transform(&[ddt.id], DocKind::Invoice).unwrap();
    let inv = s.issue_document(s.save_document(&Document { date: d(2026, 2, 28), ..inv }).unwrap().id).unwrap();
    s.add_attachment("document", inv.id, "contratto.pdf", b"%PDF-1.4").unwrap();
    s.save_pinned_note(0, "document", inv.id, "Aspettare il bonifico").unwrap();
    s.delete_document(inv.id).unwrap();
    assert!(s.document(inv.id).is_err());
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(6));
    let t = s.trash_items().unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!((t[0].what(), t[0].title.as_str()), ("Fattura", "Fattura n. 1 del 28/02/2026 · Cliente Uno S.r.l. · € 48,80"));
    assert_eq!(t[0].days_left(now()), TRASH_DAYS);
    // un documento nuovo non prende il numero interno di quello eliminato, e quindi nemmeno i
    // suoi allegati e le sue note
    let other = draft(&s, DocKind::Quote, &c, d(2026, 3, 1), vec![line(&p, dec!(1), &v)]);
    assert!(other.id > inv.id);
    assert!(s.attachments("document", other.id).unwrap().is_empty());
    assert_eq!(s.active_pinned_count("document", other.id).unwrap(), 0);
    // torna in bozza con il suo numero, collegato al DDT: emettendolo la merce non esce due volte
    let Restored::Document(back, check) = s.restore_from_trash(t[0].id).unwrap() else { panic!() };
    assert_eq!((back.id, back.status, back.number), (inv.id, DocStatus::Draft, Some(1)));
    assert!(back.version > inv.version, "{} {}", back.version, inv.version);
    assert_eq!(check, ["è tornato in bozza: controllarlo ed emetterlo di nuovo"]);
    assert_eq!(s.attachments("document", inv.id).unwrap().len(), 1);
    assert_eq!(s.active_pinned_count("document", inv.id).unwrap(), 1);
    assert!(s.trash_items().unwrap().is_empty());
    s.issue_document(back.id).unwrap();
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(6));
    assert_eq!(s.delivery_billing().unwrap()[&ddt.id].state, DdtBilling::Invoiced);
}

#[test]
fn ripristino_con_numero_usato_e_righe_riprese_altrove() {
    let (s, c, p, v) = setup();
    let ddt = issued(&s, DocKind::DeliveryNote, &c, d(2026, 2, 1), vec![line(&p, dec!(4), &v)]);
    let inv = s.transform(&[ddt.id], DocKind::Invoice).unwrap();
    s.delete_document(inv.id).unwrap();
    // intanto lo stesso DDT è stato fatturato con un altro documento, che ha preso il numero
    let again = s.transform(&[ddt.id], DocKind::Invoice).unwrap();
    assert_eq!(again.number, inv.number);
    let id = s.trash_items().unwrap()[0].id;
    let Restored::Document(back, check) = s.restore_from_trash(id).unwrap() else { panic!() };
    assert_eq!(back.number, Some(2));
    assert_eq!(check.len(), 2, "{:?}", check);
    assert!(check[0].contains("il numero 1 intanto è stato usato") && check[1].contains("riprese anche in un altro documento"), "{:?}", check);
}

#[test]
fn clienti_e_articoli_nel_cestino() {
    let (s, c, p, _) = setup();
    let l = s.save_price_list(&openfatt_core::pricing::PriceList { name: "Rivenditori".into(), ..Default::default() }).unwrap();
    s.set_price_list_item(l.id, p.id, dec!(0), Some(dec!(8))).unwrap();
    s.save_party_price(&openfatt_core::pricing::PartyPrice { party_id: c.id, product_id: Some(p.id), price: Some(dec!(7)), ..Default::default() }).unwrap();
    s.set_product_photo(p.id, "foto.jpg", Some(b"jpeg")).unwrap();
    s.save_pinned_note(0, "party", c.id, "Solo contanti").unwrap();
    s.delete_product(p.id).unwrap();
    s.delete_party(c.id).unwrap();
    let c2 = s.save_party(&Party { name: "Nuovo".into(), ..Default::default() }).unwrap();
    let p2 = s.save_product(&Product { code: "B".into(), description: "Nuovo".into(), ..Default::default() }).unwrap();
    assert!(c2.id > c.id && p2.id > p.id);
    assert!(s.product_photo(p2.id).unwrap().is_none());
    assert_eq!(s.active_pinned_count("party", c2.id).unwrap(), 0);
    let t = s.trash_items().unwrap();
    assert_eq!(t.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["C00001 Cliente Uno S.r.l.", "A1 Articolo uno"]);
    let Restored::Product(bp, _) = s.restore_from_trash(t[1].id).unwrap() else { panic!() };
    let Restored::Party(bc, _) = s.restore_from_trash(t[0].id).unwrap() else { panic!() };
    assert_eq!((bp.id, bc.id, bc.code.as_str()), (p.id, c.id, "C00001"));
    assert_eq!(s.price_list_items(l.id).unwrap().len(), 1);
    assert_eq!(s.product_photo(p.id).unwrap().unwrap(), b"jpeg");
    assert_eq!(s.active_pinned_count("party", c.id).unwrap(), 1);
    // la condizione particolare era già persa con l'articolo: torna con lui solo se il cliente
    // c'è, e qui l'articolo è tornato quando il cliente era ancora nel cestino
    assert!(s.party_prices(c.id).unwrap().is_empty());
    // nell'ordine giusto torna anche quella
    s.save_party_price(&openfatt_core::pricing::PartyPrice { party_id: c.id, product_id: Some(p.id), price: Some(dec!(7)), ..Default::default() }).unwrap();
    s.delete_party(c.id).unwrap();
    let id = s.trash_items().unwrap()[0].id;
    s.restore_from_trash(id).unwrap();
    let back = s.party_prices(c.id).unwrap();
    assert_eq!((back.len(), back[0].price, back[0].product_id), (1, Some(dec!(7)), Some(p.id)));
}

/// Il modello di un documento ricorrente torna con la sua ricorrenza; quello che intanto è stato
/// eliminato (pagamento, agente, listino, fornitore, componenti) si toglie e si dice.
#[test]
fn ripristino_di_ricorrenti_e_riferimenti_spariti() {
    let (s, mut c, p, v) = setup();
    let pay = s.save_payment_method(&PaymentMethod { name: "Trenta".into(), installments: vec![Installment { days: 30, percent: dec!(100), ..Default::default() }], active: true, ..Default::default() }).unwrap();
    let agent = s.save_agent(&Agent { name: "Verdi".into(), active: true, ..Default::default() }).unwrap();
    let list = s.save_price_list(&openfatt_core::pricing::PriceList { name: "Rivenditori".into(), ..Default::default() }).unwrap();
    let supplier = s.save_party(&Party { name: "Fornitore".into(), role: PartyRole::Supplier, ..Default::default() }).unwrap();
    let part = s.save_product(&Product { code: "P".into(), description: "Pezzo".into(), ..Default::default() }).unwrap();
    let kit = s.save_product(&Product { code: "K".into(), description: "Gruppo".into(), kind: ProductKind::Kit, supplier_id: Some(supplier.id), components: vec![Component { product_id: part.id, qty: dec!(1), ..Default::default() }, Component { product_id: p.id, qty: dec!(2), ..Default::default() }], ..Default::default() }).unwrap();
    (c.default_payment_id, c.agent_id, c.price_list_id) = (Some(pay), Some(agent.id), Some(list.id));
    let c = s.save_party(&c).unwrap();
    let t = s.save_document(&Document { date: d(2026, 1, 31), party_id: Some(c.id), payment_id: Some(pay), payment: s.payment_method(pay).unwrap(), agent_id: Some(agent.id), lines: vec![DocLine { product_id: None, ..line(&p, dec!(1), &v) }], ..Document::new(DocKind::Invoice) }).unwrap();
    s.save_recurrence(&Recurrence { template_id: t.id, every_months: 3, next_date: d(2026, 4, 30), active: true, description: "Canone".into(), ..Default::default() }).unwrap();
    s.delete_document(t.id).unwrap();
    assert!(s.recurrences().unwrap().is_empty());
    s.delete_party(c.id).unwrap();
    s.delete_product(kit.id).unwrap();
    s.delete_party(supplier.id).unwrap();
    s.delete_product(part.id).unwrap();
    s.delete_payment_method(pay).unwrap();
    s.delete_agent(agent.id).unwrap();
    s.delete_price_list(list.id).unwrap();

    // quelli nuovi non prendono il numero interno di quelli eliminati: ciò che torna dal cestino
    // non si ritrova con il pagamento, l'agente o il listino di un altro
    let other = s.save_payment_method(&PaymentMethod { name: "Altro".into(), ..Default::default() }).unwrap();
    let agent2 = s.save_agent(&Agent { name: "Neri".into(), active: true, ..Default::default() }).unwrap();
    let list2 = s.save_price_list(&openfatt_core::pricing::PriceList { name: "Altro".into(), ..Default::default() }).unwrap();
    assert!(other > pay && agent2.id > agent.id && list2.id > list.id);

    let trash = s.trash_items().unwrap();
    let id = |entity: &str, of: i64| trash.iter().find(|t| t.entity == entity && t.entity_id == of).unwrap().id;
    let Restored::Party(back, check) = s.restore_from_trash(id("party", c.id)).unwrap() else { panic!() };
    assert_eq!((back.default_payment_id, back.agent_id, back.price_list_id, check.len()), (None, None, None, 3), "{:?}", check);
    let Restored::Product(back, check) = s.restore_from_trash(id("product", kit.id)).unwrap() else { panic!() };
    assert_eq!((back.supplier_id, back.components.len(), check.len()), (None, 1, 2), "{:?}", check);
    assert!(check[1].starts_with("1 componente del gruppo"), "{:?}", check);
    let Restored::Document(back, check) = s.restore_from_trash(id("document", t.id)).unwrap() else { panic!() };
    assert_eq!((back.number, back.due_dates.len(), back.payment_id, back.agent_id), (None, 0, None, None));
    assert!(back.payment.unwrap().name == "Trenta" && check.len() == 3 && check[0].contains("«Trenta» non c'è più"), "{:?}", check);
    assert!(check[2].contains("documento ricorrente") && check[2].contains("dal 30/04/2026"), "{:?}", check);
    let r = s.recurrences().unwrap().remove(0);
    assert_eq!((r.template_id, r.every_months, r.next_date, r.active, r.description.as_str()), (t.id, 3, d(2026, 4, 30), true, "Canone"));
    assert_eq!(s.generate_recurring(d(2026, 5, 1)).unwrap().len(), 1);
}

#[test]
fn articolo_nel_cestino_con_codice_ripreso() {
    let (s, _, p, _) = setup();
    s.delete_product(p.id).unwrap();
    s.save_product(&Product { code: "A1".into(), description: "Un altro".into(), ..Default::default() }).unwrap();
    let id = s.trash_items().unwrap()[0].id;
    assert!(text(s.restore_from_trash(id)).contains("Esiste già un articolo con codice 'A1'"));
    // resta nel cestino, e il prossimo articolo nuovo non prende il suo numero interno
    assert_eq!(s.trash_items().unwrap().len(), 1);
    assert!(s.save_product(&Product { code: "C".into(), description: "Altro".into(), ..Default::default() }).unwrap().id > p.id + 1);
}

#[test]
fn cestino_svuotato_e_scaduto() {
    let (s, c, p, v) = setup();
    let a = draft(&s, DocKind::Quote, &c, d(2026, 3, 1), vec![line(&p, dec!(1), &v)]);
    let a = s.save_document(&Document { notes: "x".into(), ..a }).unwrap();
    let b = draft(&s, DocKind::Quote, &c, d(2026, 3, 1), vec![line(&p, dec!(1), &v)]);
    for x in [&a, &b] {
        s.add_attachment("document", x.id, "a.pdf", b"x").unwrap();
        s.delete_document(x.id).unwrap();
    }
    let count = |sql: &str| s.conn().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!((count("SELECT COUNT(*) FROM attachments"), count("SELECT COUNT(*) FROM doc_history")), (2, 1));
    // il primo è lì da più di novanta giorni: all'apertura dell'archivio sparisce
    s.conn().execute("UPDATE trash SET ts = '2026-01-01 10:00:00' WHERE entity_id = ?1", [a.id]).unwrap();
    s.purge_trash().unwrap();
    let left = s.trash_items().unwrap();
    assert_eq!(left.iter().map(|t| t.entity_id).collect::<Vec<_>>(), [b.id]);
    assert_eq!((count("SELECT COUNT(*) FROM attachments"), count("SELECT COUNT(*) FROM doc_history")), (1, 0));
    assert_eq!(s.empty_trash().unwrap(), 1);
    assert_eq!(count("SELECT COUNT(*) FROM attachments"), 0);
    assert!(s.trash_items().unwrap().is_empty());
}

#[test]
fn cestino_secondo_i_permessi() {
    let (s, c, p, v) = setup();
    let q = draft(&s, DocKind::Quote, &c, d(2026, 3, 1), vec![line(&p, dec!(1), &v)]);
    s.delete_document(q.id).unwrap();
    let o = draft(&s, DocKind::SupplierOrder, &c, d(2026, 3, 1), vec![line(&p, dec!(1), &v)]);
    s.delete_document(o.id).unwrap();
    let u = User { username: "magazzino".into(), permissions: vec![(Area::Purchases, Access::Write)], ..Default::default() };
    *s.logged.borrow_mut() = Some(u);
    let t = s.trash_items().unwrap();
    assert_eq!(t.iter().map(|t| t.kind).collect::<Vec<_>>(), [Some(DocKind::SupplierOrder)]);
    assert_eq!(s.empty_trash().unwrap(), 1);
    *s.logged.borrow_mut() = None;
    // il preventivo, che non poteva vedere, è ancora lì
    assert_eq!(s.trash_items().unwrap().len(), 1);
}

#[test]
fn vendita_al_banco_eliminata() {
    let (s, _, p, v) = setup();
    s.add_manual_stock_move(&StockMove { product_id: p.id, qty: dec!(10), reason: "Carico".into(), date: d(2026, 1, 1), ..Default::default() }).unwrap();
    let mut doc = Document::new(DocKind::RetailSale);
    doc.prices_include_vat = true;
    doc.lines.push(line(&p, dec!(2), &v));
    doc.retail = Some(RetailInfo { payments: vec![RetailPayment { method: RetailPayMethod::Cash, amount: dec!(20) }], ..Default::default() });
    let sale = s.record_retail_sale(&doc, "Cassa", "Banca").unwrap();
    s.delete_document(sale.id).unwrap();
    // con la vendita se ne vanno l'incasso e lo scarico
    assert!(s.cash_entries(None, None, None).unwrap().is_empty());
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(10));
    let id = s.trash_items().unwrap()[0].id;
    let Restored::Document(back, check) = s.restore_from_trash(id).unwrap() else { panic!() };
    assert_eq!(back.status, DocStatus::Cancelled);
    assert!(check[0].contains("torna come annullata"));
    assert_eq!(s.stock_of(p.id).unwrap(), dec!(10));
}

// ---------------------------------------------------------------- fattura elettronica da inviare

#[test]
fn xml_non_inviato_segue_il_documento() {
    let (s, c, p, v) = setup();
    let company = Company { name: "Azienda".into(), vat_number: "06363391001".into(), address: "Via X".into(), zip: "00100".into(), city: "Roma".into(), province: "RM".into(), regime_fiscale: "RF01".into(), ..Default::default() };
    s.set_company(&company).unwrap();
    let mut doc = issued(&s, DocKind::Invoice, &c, d(2026, 5, 1), vec![line(&p, dec!(1), &v)]);
    let make = |doc: &Document, n: u32| {
        let t = openfatt_core::calc::compute(doc).unwrap();
        let prog = format!("{:05}", n);
        let g = openfatt_fatturapa::generate(&company, doc, &t, &openfatt_fatturapa::BuildOptions { progressivo: prog.clone(), ..Default::default() }).unwrap();
        s.create_outgoing_einvoice(doc, &format!("IT06363391001_{}.xml", prog), &g.xml, &g.fattura).unwrap()
    };
    let has = |id: i64| s.einvoice_for_document(id).unwrap().is_some();
    make(&doc, 1);
    // risalvato uguale: il file resta valido
    doc = s.save_document(&doc).unwrap();
    assert!(has(doc.id));
    // cambiato: il file vecchio non si può più inviare
    doc.lines[0].qty = dec!(3);
    doc = s.save_document(&doc).unwrap();
    assert!(!has(doc.id));
    make(&doc, 2);
    s.revert_to_draft(doc.id).unwrap();
    assert!(!has(doc.id));
    let doc = s.issue_document(doc.id).unwrap();
    make(&doc, 3);
    s.cancel_document(doc.id).unwrap();
    assert!(!has(doc.id));
    assert!(s.sdi_tasks(d(2026, 5, 20)).unwrap().iter().all(|t| t.document_id != Some(doc.id)));
}

// ---------------------------------------------------------------- annullare, numerare

#[test]
fn documento_gia_ripreso_non_si_annulla() {
    let (s, c, p, v) = setup();
    let ddt = issued(&s, DocKind::DeliveryNote, &c, d(2026, 2, 1), vec![line(&p, dec!(4), &v)]);
    let inv = s.transform(&[ddt.id], DocKind::Invoice).unwrap();
    let e = text(s.cancel_document(ddt.id));
    assert!(e.contains("è ripreso in Fattura n. 1"), "{}", e);
    s.cancel_document(inv.id).unwrap();
    s.cancel_document(ddt.id).unwrap();
    // un preventivo già trasformato si può annullare: non ha effetti propri
    let q = draft(&s, DocKind::Quote, &c, d(2026, 2, 1), vec![line(&p, dec!(4), &v)]);
    s.transform(&[q.id], DocKind::CustomerOrder).unwrap();
    s.cancel_document(q.id).unwrap();
}

#[test]
fn fattura_emessa_resta_nel_suo_registro() {
    let (s, c, p, v) = setup();
    let one = |s: &Store, date| issued(s, DocKind::Invoice, &c, date, vec![line(&p, dec!(1), &v)]);
    let a = one(&s, d(2026, 11, 10));
    let b = one(&s, d(2026, 12, 20));
    // altro anno o altra serie: no
    assert!(text(s.save_document(&Document { date: d(2027, 1, 2), ..b.clone() })).contains("non può passare a un altro anno"));
    assert!(text(s.save_document(&Document { series: "B".into(), ..b.clone() })).contains("non può passare a un altro anno, serie o registro"));
    // data prima della fattura precedente: no; una data in ordine sì
    assert!(text(s.save_document(&Document { date: d(2026, 11, 1), ..b.clone() })).contains("Numerazione non cronologica: il documento n. 1"));
    let b = s.save_document(&Document { date: d(2026, 12, 1), ..b }).unwrap();
    // cambiando altro non si ricontrolla: resta modificabile anche un archivio importato con
    // date fuori ordine
    s.conn().execute("UPDATE documents SET date = '2026-12-24' WHERE id = ?1", [a.id]).unwrap();
    s.save_document(&Document { notes: "corretta".into(), ..b.clone() }).unwrap();
    // il DDT non è fiscale: la data si può spostare
    let t = issued(&s, DocKind::DeliveryNote, &c, d(2026, 12, 31), vec![line(&p, dec!(1), &v)]);
    s.save_document(&Document { date: d(2027, 1, 4), ..t }).unwrap();
}

#[test]
fn bozza_che_cambia_tipo_prende_il_numero_giusto() {
    let (s, c, p, v) = setup();
    for _ in 0..3 {
        draft(&s, DocKind::Quote, &c, d(2026, 2, 1), vec![line(&p, dec!(1), &v)]);
    }
    let i = draft(&s, DocKind::Invoice, &c, d(2026, 2, 1), vec![line(&p, dec!(1), &v)]);
    assert_eq!(i.number, Some(1));
    // stesso registro (vendite): il numero resta
    let i = s.save_document(&Document { kind: DocKind::Fee, ..i }).unwrap();
    assert_eq!(i.number, Some(1));
    // registro dei preventivi: il numero 1 è di un altro
    let i = s.save_document(&Document { kind: DocKind::Quote, ..i }).unwrap();
    assert_eq!(i.number, Some(4));
}

#[test]
fn anno_chiuso_senza_documenti_nuovi() {
    let f = TempFile::new("anno-copia");
    let (s, c, p, v) = setup();
    let old = draft(&s, DocKind::Quote, &c, d(2025, 6, 1), vec![line(&p, dec!(1), &v)]);
    let ddt = draft(&s, DocKind::DeliveryNote, &c, d(2025, 12, 31), vec![line(&p, dec!(1), &v)]);
    s.close_year(2025, &f.0).unwrap();
    let new = Document { date: d(2025, 12, 31), party_id: Some(c.id), lines: vec![line(&p, dec!(1), &v)], ..Document::new(DocKind::Invoice) };
    assert!(text(s.save_document(&new)).contains("L'anno 2025 è chiuso"));
    assert!(text(s.issue_document(ddt.id)).contains("L'anno 2025 è chiuso"));
    let ok = s.save_document(&Document { date: d(2026, 1, 2), ..new }).unwrap();
    assert!(text(s.save_document(&Document { date: d(2025, 12, 31), ..ok })).contains("L'anno 2025 è chiuso"));
    assert!(s.save_document(&old).is_err());
    s.reopen_year(2025).unwrap();
    s.issue_document(ddt.id).unwrap();
}

#[test]
fn copia_senza_quello_che_era_solo_dell_originale() {
    let (s, c, p, v) = setup();
    let mut doc = Document { date: d(2026, 1, 10), party_id: Some(c.id), lines: vec![line(&p, dec!(2), &v)], ..Document::new(DocKind::CustomerOrder) };
    doc.legacy_fe = true;
    doc.shop_order = "WC-100".into();
    doc.order_status = OrderStatus::Concluded;
    doc.expected_date = Some(d(2026, 1, 20));
    doc.lines[0].serials = vec!["SN1".into(), "SN2".into()];
    doc.lines[0].arrived_qty = dec!(2);
    doc.notes = "Saluti".into();
    let doc = s.save_document(&doc).unwrap();
    let copy = s.duplicate_document(doc.id, None).unwrap();
    assert!(!copy.legacy_fe && copy.shop_order.is_empty() && copy.expected_date.is_none());
    assert_eq!(copy.order_status, OrderStatus::Confirmed);
    assert!(copy.lines[0].serials.is_empty() && copy.lines[0].arrived_qty.is_zero());
    assert_eq!((copy.notes.as_str(), copy.lines[0].qty), ("Saluti", dec!(2)));
    // il DDT copiato non ha il numero di spedizione né l'ora di partenza dell'altro
    let mut t = Document { date: d(2026, 1, 10), party_id: Some(c.id), lines: vec![line(&p, dec!(1), &v)], ..Document::new(DocKind::DeliveryNote) };
    t.transport = Some(Transport { reason: "Vendita".into(), tracking: "1Z999".into(), start: d(2026, 1, 10).and_hms_opt(9, 0, 0), ..Default::default() });
    let t = s.save_document(&t).unwrap();
    let x = s.duplicate_document(t.id, None).unwrap().transport.unwrap();
    assert_eq!((x.reason.as_str(), x.tracking.as_str(), x.start), ("Vendita", "", None));
}

// ---------------------------------------------------------------- distinte

fn riba(s: &Store, c: &Party, v: &VatRef, amount: Decimal) -> Document {
    let pay = s.payment_methods().unwrap().into_iter().find(|p| p.name.starts_with("RiBa")).unwrap();
    let doc = Document { date: d(2026, 1, 15), party_id: Some(c.id), payment_id: Some(pay.id), lines: vec![DocLine { description: "Servizio".into(), qty: dec!(1), unit_price: amount, vat: v.clone(), ..Default::default() }], ..Document::new(DocKind::Invoice) };
    s.issue_document(s.save_document(&doc).unwrap().id).unwrap()
}

fn batch(s: &Store) -> BankBatch {
    let items: Vec<_> = s.bank_pending(BankKind::Riba).unwrap().iter().map(|d| (d.id, d.residual(), format!("R{}", d.id))).collect();
    let n = s.next_batch_number(BankKind::Riba, 2026).unwrap();
    s.create_batch(BankKind::Riba, 2026, n, d(2026, 2, 28), "riba.txt", "contenuto", &items).unwrap()
}

#[test]
fn insoluto_annulla_solo_l_incasso_della_distinta() {
    let (s, c, _, v) = setup();
    let doc = riba(&s, &c, &v, dec!(100));
    let first = doc.due_dates[0].clone();
    assert_eq!(first.amount, dec!(61));
    // un acconto in contanti prima di presentare la ricevuta
    s.pay_due(first.id, d(2026, 2, 1), dec!(20), "Cassa", false).unwrap();
    let b = batch(&s);
    s.settle_batch(b.id, d(2026, 3, 31), "Banca").unwrap();
    assert!(s.due_list(true, None).unwrap().is_empty());
    let (_, items) = s.batch(b.id).unwrap();
    let it = items.iter().find(|i| i.due.id == first.id).unwrap();
    assert_eq!(it.amount, dec!(41));
    s.mark_batch_item_unpaid(it.id, "").unwrap();
    // l'acconto resta, in cassa e sulla scadenza
    let due = s.dues_by_id(&[first.id]).unwrap().remove(0);
    assert_eq!((due.paid, due.residual()), (dec!(20), dec!(41)));
    let cash: Decimal = s.cash_entries(None, None, Some("Cassa")).unwrap().iter().map(|e| e.amount).sum();
    assert_eq!(cash, dec!(20));
    let bank: Decimal = s.cash_entries(None, None, Some("Banca")).unwrap().iter().map(|e| e.amount).sum();
    assert_eq!(bank, dec!(61));
    // stessa cosa per una distinta incassata con una versione precedente (senza il collegamento)
    let other = items.iter().find(|i| i.due.id != first.id).unwrap();
    s.conn().execute("UPDATE bank_batch_items SET payment_id = NULL", []).unwrap();
    s.mark_batch_item_unpaid(other.id, "").unwrap();
    assert_eq!(s.dues_by_id(&[other.due.id]).unwrap()[0].paid, dec!(0));
    assert_eq!(s.bank_pending(BankKind::Riba).unwrap().len(), 2);
}

/// Incasso di una ricevuta annullato dallo scadenzario: il suo numero interno passa a un'altra
/// registrazione, che l'insoluto non deve toccare.
#[test]
fn insoluto_dopo_un_incasso_gia_annullato() {
    let (s, c, _, v) = setup();
    let doc = riba(&s, &c, &v, dec!(100));
    let due = doc.due_dates[0].id;
    let b = batch(&s);
    s.settle_batch(b.id, d(2026, 3, 31), "Banca").unwrap();
    let items = s.batch(b.id).unwrap().1;
    // l'ultima registrazione è l'ultima ad avere preso un numero: si annulla quella
    let last = s.payments(None, None).unwrap().into_iter().map(|p| p.id).max().unwrap();
    let it = items.iter().find(|i| s.payments_of_document(i.due.document_id).unwrap().iter().any(|p| p.id == last && p.lines.iter().any(|l| l.due_id == i.due.id))).unwrap();
    s.cancel_payment(last).unwrap();
    // un altro cliente paga in contanti, e poi anche lui stesso paga quella scadenza
    let other = s.save_party(&Party { name: "Altro".into(), ..Default::default() }).unwrap();
    let inv = issued(&s, DocKind::Invoice, &other, d(2026, 4, 1), vec![DocLine { description: "x".into(), qty: dec!(1), unit_price: dec!(10), vat: v, ..Default::default() }]);
    assert_eq!(s.pay_due(inv.due_dates[0].id, d(2026, 4, 2), dec!(12.20), "Cassa", false).unwrap(), last, "il numero si riusa");
    s.mark_batch_item_unpaid(it.id, "").unwrap();
    assert_eq!(s.dues_by_id(&[inv.due_dates[0].id]).unwrap()[0].paid, dec!(12.20));
    assert_eq!(s.dues_by_id(&[it.due.id]).unwrap()[0].paid, dec!(0));
    // l'altra ricevuta della stessa fattura resta incassata
    assert_eq!(s.dues_by_id(&[due, doc.due_dates[1].id]).unwrap().iter().map(|x| x.paid).sum::<Decimal>(), dec!(61));
}

#[test]
fn distinta_annullata_libera_le_fatture() {
    let (s, c, _, v) = setup();
    let doc = riba(&s, &c, &v, dec!(100));
    let b = batch(&s);
    assert!(text(s.revert_to_draft(doc.id)).contains("distinta bancaria"));
    s.cancel_batch(b.id).unwrap();
    let (b, items) = s.batch(b.id).unwrap();
    assert!(items.is_empty());
    assert_eq!(b.old_items.len(), 2);
    assert_eq!(b.old_items[0], OldBatchItem { party_name: "Cliente Uno S.r.l.".into(), doc_label: "Fattura 1 del 15/01/2026".into(), date: d(2026, 2, 28), amount: dec!(61), reference: format!("R{}", doc.due_dates[0].id) });
    // la fattura si corregge e si annulla (prima: errore di chiave esterna)
    let x = s.revert_to_draft(doc.id).unwrap();
    let x = s.save_document(&Document { notes: "corretta".into(), ..x }).unwrap();
    s.cancel_document(x.id).unwrap();
}

#[test]
fn distinte_gia_annullate_prima_dell_aggiornamento() {
    let f = TempFile::new("distinte");
    let before = crate::migrations::MIGRATIONS.iter().position(|m| m.contains("CREATE TABLE doc_history(")).unwrap();
    {
        let conn = Connection::open(&f.0).unwrap();
        for sql in &crate::migrations::MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as i64).unwrap();
        conn.execute_batch(
            r#"INSERT INTO documents(id, kind, status, register, series, year, number, date, party_id, party_name, total, net_to_pay, version, data)
                 VALUES (1, 'FT', 'EMESSO', 'VEN', 'A', 2026, 7, '2026-01-10', NULL, 'Mario Rossi', '122', '122', 1, '{"kind":"Invoice","status":"Issued","number":7,"series":"A","date":"2026-01-10","party":{"name":"Mario Rossi"}}');
               INSERT INTO due_dates(id, document_id, date, amount, mp_code, paid) VALUES (1, 1, '2026-02-10', '122', 'MP12', '0');
               INSERT INTO bank_batches(id, kind, year, number, created_at, date, file_name, content, total, count, status, note) VALUES
                 (1, 'RIBA', 2026, 1, '2026-01-20 10:00:00', '2026-02-10', 'a.txt', 'x', '122', 1, 'ANNULLATA', ''),
                 (2, 'RIBA', 2026, 2, '2026-01-21 10:00:00', '2026-02-10', 'b.txt', 'x', '122', 1, 'EMESSA', '');
               INSERT INTO bank_batch_items(batch_id, due_id, amount, ref) VALUES (1, 1, '122', 'R1'), (2, 1, '122', 'R1');"#,
        )
        .unwrap();
    }
    let s = Store::open(&f.0).unwrap();
    let (b, items) = s.batch(1).unwrap();
    assert!(items.is_empty());
    assert_eq!(b.old_items, [OldBatchItem { party_name: "Mario Rossi".into(), doc_label: "Fattura 7/A del 10/01/2026".into(), date: d(2026, 2, 10), amount: dec!(122), reference: "R1".into() }]);
    assert_eq!(s.batch(2).unwrap().1.len(), 1);
    s.cancel_batch(2).unwrap();
    assert!(s.document_lock_reason(1).unwrap().is_none());
}

#[test]
fn partite_iva_scritte_con_it_davanti() {
    let f = TempFile::new("partite-iva");
    let before = crate::migrations::MIGRATIONS.iter().position(|m| m.contains("CREATE TABLE doc_history(")).unwrap();
    {
        let conn = Connection::open(&f.0).unwrap();
        for sql in &crate::migrations::MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as i64).unwrap();
        for (id, vat) in [(1, "IT01234567897"), (2, "12345678903"), (3, "DE123456789"), (4, "IT123")] {
            let p = Party { id, role: PartyRole::Supplier, name: format!("Fornitore {id}"), vat_number: vat.into(), ..Default::default() };
            conn.execute("INSERT INTO parties(id, role, name, vat_number, data) VALUES (?1, 'F', ?2, ?3, ?4)", rusqlite::params![id, p.name, vat, serde_json::to_string(&p).unwrap()]).unwrap();
        }
    }
    let s = Store::open(&f.0).unwrap();
    let vat = |id: i64| s.party(id).unwrap().unwrap().vat_number;
    assert_eq!([vat(1), vat(2), vat(3), vat(4)], ["01234567897", "12345678903", "DE123456789", "IT123"]);
    // ora la fattura ricevuta trova il suo fornitore
    assert_eq!(s.find_party_by_tax_id("01234567897", "").unwrap().map(|p| p.id), Some(1));
    // e chi lo riscrive con "IT" davanti non torna al punto di prima
    let p = s.party(1).unwrap().unwrap();
    assert_eq!(s.save_party(&Party { vat_number: "it 01234567897".into(), ..p }).unwrap().vat_number, "01234567897");
}

#[test]
fn archivio_pulito_anche_con_distinte() {
    let src = TempFile::new("pulito-origine");
    let dest = TempFile::new("pulito-nuovo");
    let s = Store::open(&src.0).unwrap();
    let (c, p, v) = fill(&s);
    riba(&s, &c, &v, dec!(100));
    batch(&s);
    let q = draft(&s, DocKind::Quote, &c, d(2026, 3, 1), vec![line(&p, dec!(1), &v)]);
    s.delete_document(q.id).unwrap();
    let gone = s.save_party(&Party { name: "Eliminato".into(), ..Default::default() }).unwrap();
    s.add_attachment("party", gone.id, "visura.pdf", b"x").unwrap();
    s.delete_party(gone.id).unwrap();
    let r = s.create_fresh_archive(&dest.0, &FreshOptions { start: d(2027, 1, 1), opening_stock: true, opening_balances: true, keep_users: true }).unwrap();
    assert_eq!((r.parties, r.products), (1, 1));
    let n = Store::open(&dest.0).unwrap();
    assert!(n.batches(None).unwrap().is_empty() && n.trash_items().unwrap().is_empty());
    assert!(n.attachments("party", gone.id).unwrap().is_empty());
    // se qualcosa va storto non resta una copia a metà
    let bad = TempFile::new("pulito-guasto");
    s.conn().execute_batch("ALTER TABLE agenda RENAME TO agenda_x").unwrap();
    assert!(s.create_fresh_archive(&bad.0, &FreshOptions { start: d(2027, 1, 1), opening_stock: false, opening_balances: false, keep_users: true }).is_err());
    assert!(!bad.0.exists());
}

// ---------------------------------------------------------------- ricorrenti, codici, dati usati

#[test]
fn ricorrente_di_fine_mese() {
    let (s, c, _, v) = setup();
    let t = draft(&s, DocKind::Invoice, &c, d(2026, 1, 31), vec![DocLine { description: "Canone {periodo}".into(), qty: dec!(1), unit_price: dec!(50), vat: v, ..Default::default() }]);
    s.save_document(&Document { legacy_fe: false, ..t.clone() }).unwrap();
    s.save_recurrence(&Recurrence { template_id: t.id, every_months: 1, next_date: d(2026, 1, 31), ..Default::default() }).unwrap();
    let ids = s.generate_recurring(d(2026, 5, 31)).unwrap();
    let dates: Vec<NaiveDate> = ids.iter().map(|i| s.document(*i).unwrap().date).collect();
    assert_eq!(dates, [d(2026, 1, 31), d(2026, 2, 28), d(2026, 3, 31), d(2026, 4, 30), d(2026, 5, 31)]);
    let r = s.recurrences().unwrap().remove(0);
    assert_eq!((r.next_date, r.anchor_day), (d(2026, 6, 30), 31));
    // spostata a mano al 15: da lì in poi vale il 15
    let r = Recurrence { next_date: d(2026, 7, 15), ..r };
    assert_eq!(r.following(), d(2026, 8, 15));
    // bisestile, trimestrale, 30 del mese
    let r = |day: u32, anchor, date| Recurrence { every_months: 1, next_date: date, anchor_day: anchor, ..Default::default() }.following() == date.with_month(date.month0() + 2).and_then(|x| x.with_day(day)).unwrap();
    use chrono::Datelike;
    assert!(r(30, 30, d(2028, 2, 29)) && r(29, 0, d(2027, 1, 28).with_day(29).unwrap().with_month(3).unwrap()));
    let _ = d(2028, 1, 31).day();
}

#[test]
fn codici_automatici_gia_usati() {
    let (s, ..) = setup();
    // scritto a mano il codice che il programma avrebbe proposto
    s.save_party(&Party { code: "C00002".into(), name: "A mano".into(), ..Default::default() }).unwrap();
    assert_eq!(s.save_party(&Party { name: "Automatico".into(), ..Default::default() }).unwrap().code, "C00003");
    assert!(text(s.save_party(&Party { code: "C00002".into(), name: "Doppio".into(), ..Default::default() })).contains("Esiste già un cliente o fornitore con codice 'C00002'"));
    s.save_product(&Product { code: "art00001".into(), description: "A mano".into(), ..Default::default() }).unwrap();
    let p = s.save_product(&Product { description: "Automatico".into(), category: " Vini >  Rossi > ".into(), ..Default::default() }).unwrap();
    assert_eq!((p.code.as_str(), p.category.as_str()), ("ART00002", "Vini > Rossi"));
}

#[test]
fn dati_usati_altrove_non_si_eliminano() {
    let (s, c, p, v) = setup();
    let kit = s.save_product(&Product { code: "KIT".into(), description: "Gruppo".into(), kind: ProductKind::Kit, components: vec![Component { product_id: p.id, qty: dec!(2), note: String::new() }], ..Default::default() }).unwrap();
    assert!(text(s.delete_product(p.id)).contains("componente di KIT"));
    s.delete_product(kit.id).unwrap();
    let q = s.save_product(&Product { code: "Q".into(), description: "Contato".into(), manage_stock: true, ..Default::default() }).unwrap();
    s.create_inventory(d(2026, 6, 30), "", "Metà anno", None).unwrap();
    assert!(text(s.delete_product(q.id)).contains("è in un inventario"));
    // aliquota di un articolo, pagamento di un documento
    assert!(text(s.delete_vat_code(v.vat_id.unwrap())).contains("usata da 1 articolo "));
    let pay = s.payment_methods().unwrap().into_iter().find(|p| p.name == "Contanti").unwrap();
    s.save_document(&Document { payment_id: Some(pay.id), party_id: Some(c.id), lines: vec![line(&p, dec!(1), &v)], ..Document::new(DocKind::Quote) }).unwrap();
    assert!(text(s.delete_payment_method(pay.id)).contains("usato in 1 documento "));
    let free = s.payment_methods().unwrap().into_iter().find(|p| p.name.starts_with("SDD")).unwrap();
    s.delete_payment_method(free.id).unwrap();
}

#[test]
fn fattura_ricevuta_torna_da_registrare() {
    let (s, c, p, v) = setup();
    let doc = draft(&s, DocKind::PurchaseInvoice, &c, d(2026, 2, 1), vec![line(&p, dec!(1), &v)]);
    s.conn().execute("INSERT INTO einvoices(direction, document_id, file_name, status, created_at, xml, hash) VALUES ('IN', ?1, 'IT01_1.xml', 'REGISTRATA', '2026-02-01', x'00', 'abc')", [doc.id]).unwrap();
    let status = || s.conn().query_row("SELECT status, document_id FROM einvoices", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))).unwrap();
    s.delete_document(doc.id).unwrap();
    assert_eq!(status(), ("RICEVUTA".to_string(), None));
    s.restore_from_trash(s.trash_items().unwrap()[0].id).unwrap();
    assert_eq!(status(), ("REGISTRATA".to_string(), Some(doc.id)));
}

// ---------------------------------------------------------------- chiusure improvvise

/// Archivio con `n` clienti. Finché è aperto, accanto al file ci sono le modifiche non ancora
/// riportate (`-wal`): i due file insieme sono quello che resta se il computer si spegne.
fn with_parties(path: &Path, name: &str, n: usize) -> Store {
    let s = Store::open(path).unwrap();
    for i in 0..n {
        s.save_party(&Party { name: format!("{} {:04}", name, i), notes: "x".repeat(300), ..Default::default() }).unwrap();
    }
    s
}

fn beside(path: &Path, ext: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", path.display(), ext))
}

fn parties(s: &Store) -> usize {
    s.conn().query_row("SELECT COUNT(*) FROM parties", [], |r| r.get::<_, i64>(0)).unwrap() as usize
}

/// Dopo uno spegnimento l'archivio viene sostituito a mano con una copia: le modifiche in sospeso
/// di quello di prima non devono finirci dentro.
#[test]
fn copia_messa_al_posto_di_un_archivio_chiuso_male() {
    // (il nome ha i caratteri che negli indirizzi dei file hanno un significato)
    let (old, copy, f) = (TempFile::new("chiuso-male"), TempFile::new("copia-buona"), TempFile::new("è al 100% #1 sostituito"));
    drop(with_parties(&copy.0, "Cliente", 400));
    let good = std::fs::read(&copy.0).unwrap();
    let a = with_parties(&old.0, "Fornitore", 120);
    let pending = std::fs::read(beside(&old.0, "-wal")).unwrap();
    drop(a);
    std::fs::write(beside(&f.0, "-wal"), &pending).unwrap();
    std::fs::write(&f.0, &good).unwrap();
    let s = Store::open(&f.0).expect("la copia è buona");
    assert_eq!(parties(&s), 400);
    // niente si cancella: chi ha ancora l'archivio di prima può rimetterle al loro posto
    let kept = s.set_aside().expect("messe da parte").to_path_buf();
    assert_eq!(std::fs::read(&kept).unwrap(), pending);
    assert!(s.audit_log(3).unwrap().iter().any(|e| e.action == "set_aside"));
    drop(s);
    assert!(check_archive(&f.0).is_ok());
    assert_eq!(parties(&Store::open(&f.0).unwrap()), 400);
    let _ = std::fs::remove_file(&kept);
    // l'archivio non c'è più, e se ne crea uno nuovo con lo stesso nome
    f.remove();
    std::fs::write(beside(&f.0, "-wal"), &pending).unwrap();
    let s = Store::open(&f.0).unwrap();
    let kept = s.set_aside().expect("messe da parte").to_path_buf();
    assert!(parties(&s) == 0 && std::fs::read(&kept).unwrap() == pending);
    let _ = std::fs::remove_file(&kept);
}

/// Due archivi appena nati: in sospeso c'è tutto quello di prima, che si aprirebbe senza nessun
/// errore al posto della copia. Lo dice solo il registro delle operazioni.
#[test]
fn copia_messa_al_posto_di_un_archivio_nuovo() {
    let (old, copy, f) = (TempFile::new("nuovo-chiuso-male"), TempFile::new("nuovo-copia"), TempFile::new("nuovo-sostituito"));
    drop(with_parties(&copy.0, "Cliente", 6));
    let a = with_parties(&old.0, "Fornitore", 9);
    std::fs::copy(beside(&old.0, "-wal"), beside(&f.0, "-wal")).unwrap();
    std::fs::copy(&copy.0, &f.0).unwrap();
    // così com'è, SQLite farebbe vedere l'altro
    let plain = Connection::open_with_flags(&f.0, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    plain.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true).unwrap();
    let ask = |q: &str| plain.query_row(q, [], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!((ask("PRAGMA integrity_check"), ask("SELECT name FROM parties WHERE id = 1")), ("ok".into(), "Fornitore 0000".into()));
    drop(plain);
    let s = Store::open(&f.0).unwrap();
    let kept = s.set_aside().expect("messe da parte").to_path_buf();
    assert!(parties(&s) == 6 && s.party(1).unwrap().unwrap().name == "Cliente 0000");
    let _ = std::fs::remove_file(&kept);
    drop(a);
}

/// Archivio aperto anche da un'altra finestra: le modifiche in sospeso sono vive, e non si
/// toccano. Se il file è rovinato davvero resta com'è, da portare a chi lo può recuperare.
#[test]
fn modifiche_vive_e_archivi_rovinati_non_si_toccano() {
    let f = TempFile::new("vive");
    let a = with_parties(&f.0, "Cliente", 60);
    let b = Store::open(&f.0).unwrap();
    assert!(b.set_aside().is_none() && parties(&b) == 60);
    a.save_party(&Party { name: "Uno in più".into(), ..Default::default() }).unwrap();
    assert_eq!(parties(&b), 61);
    drop((a, b));
    let bad = TempFile::new("rovinato");
    let a = with_parties(&f.0, "Cliente", 5);
    let (mut main, wal) = (std::fs::read(&f.0).unwrap(), std::fs::read(beside(&f.0, "-wal")).unwrap());
    drop(a);
    let len = main.len();
    main[4096 * 3..len - 4096].fill(0x5a);
    std::fs::write(&bad.0, &main).unwrap();
    std::fs::write(beside(&bad.0, "-wal"), &wal).unwrap();
    let e = text(Store::open(&bad.0).map(|_| ()));
    assert!(e.contains("è danneggiato") && e.contains("copia di sicurezza"), "{}", e);
    assert!(std::fs::read(&bad.0).unwrap() == main && std::fs::read(beside(&bad.0, "-wal")).unwrap() == wal);
}

/// Numeri a caso, sempre gli stessi.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

/// Un po' di lavoro qualunque: schede nuove, cambiate ed eliminate, impostazioni di ogni misura.
fn some_work(s: &Store, dice: &mut Dice, n: u64) {
    for _ in 0..n {
        let list: Vec<i64> = s.conn().prepare("SELECT id FROM parties").unwrap().query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        let any = |d: &mut Dice| list[d.roll(list.len() as u64) as usize];
        match dice.roll(10) {
            0..=4 => drop(s.save_party(&Party { name: format!("Cliente {}", dice.roll(1 << 30)), notes: "y".repeat(dice.roll(900) as usize), ..Default::default() }).unwrap()),
            5..=6 if !list.is_empty() => {
                let mut p = s.party(any(dice)).unwrap().unwrap();
                p.notes = "z".repeat(dice.roll(3000) as usize);
                s.save_party(&p).unwrap();
            }
            7 if list.len() > 5 => s.delete_party(any(dice)).unwrap(),
            _ => s.set_setting("prova", &"w".repeat(dice.roll(9000) as usize)).unwrap(),
        }
    }
}

/// Quello che c'è nell'archivio, per confrontarlo.
fn contents(s: &Store) -> Vec<String> {
    let mut v = Vec::new();
    for q in ["SELECT id || name || data FROM parties ORDER BY id", "SELECT id || ts || entity || action || coalesce(details, '') FROM audit WHERE action <> 'set_aside' ORDER BY id", "SELECT value FROM settings WHERE key = 'prova'"] {
        v.extend(s.conn().prepare(q).unwrap().query_map([], |r| r.get::<_, String>(0)).unwrap().map(|x| x.unwrap()));
    }
    v
}

/// Una chiusura improvvisa, in qualunque momento, non deve mai far mettere da parte l'ultimo
/// lavoro: nemmeno a metà di un riporto nel file, o con due finestre aperte.
#[test]
fn dopo_uno_spegnimento_non_si_perde_niente() {
    let (tried, halfway) = power_cuts(20_261_228, 3);
    assert!(tried > 90 && halfway > 30, "{} {}", tried, halfway);
}

/// Lo stesso molto più a lungo, con numeri diversi: da rifare se si cambia `leftover` o la
/// versione di SQLite.
#[test]
#[ignore]
fn spegnimenti_a_lungo() {
    let all: Vec<_> = (1..=12).map(|seed| std::thread::spawn(move || power_cuts(seed * 7919, 30))).collect();
    let (mut tried, mut halfway) = (0, 0);
    for (a, b) in all.into_iter().map(|t| t.join().unwrap()) {
        tried += a;
        halfway += b;
    }
    println!("{} spegnimenti, {} a metà di un riporto", tried, halfway);
}

/// Quanti spegnimenti si sono provati, e quanti a metà di un riporto.
fn power_cuts(seed: u64, rounds: u64) -> (usize, usize) {
    let (f, off) = (TempFile::new(&format!("spento-{}", seed)), TempFile::new(&format!("riacceso-{}", seed)));
    let mut dice = Dice(seed);
    let wal = beside(&f.0, "-wal");
    let (mut tried, mut halfway) = (0, 0);
    for round in 0..rounds {
        let a = Store::open(&f.0).unwrap();
        assert!(a.set_aside().is_none());
        // riporti molto più frequenti del solito
        a.conn().pragma_update(None, "wal_autocheckpoint", 20 + dice.roll(60) as i64).unwrap();
        let b = (round % 3 == 2).then(|| Store::open(&f.0).unwrap());
        for _ in 0..9 {
            let k = 1 + dice.roll(6);
            some_work(b.as_ref().filter(|_| dice.0 % 2 == 0).unwrap_or(&a), &mut dice, k);
            let want = contents(&a);
            let (before, pending) = (std::fs::read(&f.0).unwrap(), std::fs::read(&wal).unwrap());
            // com'è adesso, e com'è se si spegne mentre riporta le modifiche nel file
            let mut states = vec![before.clone()];
            a.conn().query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(())).unwrap();
            let after = std::fs::read(&f.0).unwrap();
            assert!(std::fs::read(&wal).unwrap() == pending, "il riporto non cambia le modifiche in sospeso");
            for _ in 0..3 {
                let cut = 4096 * (1 + dice.roll(after.len() as u64 / 4096) as usize);
                let mut m = before.clone();
                m.resize(before.len().max(cut), 0);
                m[..cut].copy_from_slice(&after[..cut]);
                halfway += usize::from(m != before && m != after);
                states.push(m);
            }
            let whole = dice.roll(states.len() as u64) as usize;
            for (i, main) in states.iter().enumerate() {
                off.remove();
                std::fs::write(&off.0, main).unwrap();
                std::fs::write(beside(&off.0, "-wal"), &pending).unwrap();
                assert!(leftover::set_aside_foreign(&off.0).unwrap().is_none(), "seme {} giro {}", seed, round);
                tried += 1;
                // guardare non cambia niente; per uno si va fino in fondo
                assert!(std::fs::read(&off.0).unwrap() == *main && std::fs::read(beside(&off.0, "-wal")).unwrap() == pending);
                if i == whole {
                    assert!(contents(&Store::open(&off.0).unwrap()) == want, "seme {} giro {}", seed, round);
                }
            }
        }
    }
    (tried, halfway)
}

/// Al posto dell'archivio chiuso male si mette una sua copia più vecchia: si apre sempre intero,
/// con quello che c'era nella copia oppure con l'ultimo lavoro. Mai un miscuglio dei due.
#[test]
fn copia_piu_vecchia_dello_stesso_archivio() {
    let (f, copy, off) = (TempFile::new("piu-vecchia"), TempFile::new("piu-vecchia-copia"), TempFile::new("piu-vecchia-aperta"));
    let mut dice = Dice(7);
    let mut old: Vec<(Vec<u8>, Vec<String>)> = Vec::new();
    let (mut aside, mut kept) = (0, 0);
    for _ in 0..6 {
        let s = Store::open(&f.0).unwrap();
        let k = 2 + dice.roll(25);
        some_work(&s, &mut dice, k);
        let (pending, want) = (std::fs::read(beside(&f.0, "-wal")).unwrap(), contents(&s));
        for (main, then) in &old {
            off.remove();
            std::fs::write(&off.0, main).unwrap();
            std::fs::write(beside(&off.0, "-wal"), &pending).unwrap();
            let s = Store::open(&off.0).unwrap();
            let got = contents(&s);
            match s.set_aside() {
                Some(p) => {
                    let _ = std::fs::remove_file(p);
                    assert!(got == *then);
                    aside += 1;
                }
                None => {
                    assert!(got == want);
                    kept += 1;
                }
            }
            drop(s);
            assert!(check_archive(&off.0).is_ok());
        }
        // copie fatte dal programma, e del file così com'è dopo averlo chiuso
        s.backup_to(&copy.0).unwrap();
        old.push((std::fs::read(&copy.0).unwrap(), contents(&Store::open(&copy.0).unwrap())));
        let now = contents(&s);
        drop(s);
        old.push((std::fs::read(&f.0).unwrap(), now));
    }
    assert!(aside > 15 && kept > 3, "messe da parte {}, riportate {}", aside, kept);
}
