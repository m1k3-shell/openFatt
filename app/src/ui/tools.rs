//! Archivio: backup, apertura, importazioni ed esportazioni, registro operazioni.

use std::sync::mpsc::Receiver;

use chrono::Datelike;
use eframe::egui::{self, RichText};
use openfatt_core::model::{DocStatus, PartyRole};
use openfatt_interop::ImportedDocument;
use openfatt_store::AuditEntry;

use super::grid::{Col, Grid};
use super::theme::{self, icon};
use super::widgets::{count, truncate, GRAY, ORANGE, RED};
use super::{Ctx, Nav};

#[derive(Default)]
pub struct State {
    preview_docs: Option<Vec<ImportedDocument>>,
    preview_parties: Option<(Vec<openfatt_core::model::Party>, Vec<String>)>,
    preview_products: Option<(Vec<openfatt_interop::csv::ProductRow>, Vec<String>)>,
    /// Confermata l'anteprima: si scrive nell'archivio.
    importing: bool,
    export_year: Option<i32>,
    show_audit: bool,
    audit: Grid,
    easyfatt_confirm: Option<std::path::PathBuf>,
    /// Archivio di Easyfatt in lettura, e poi da scrivere (al disegno dopo, così si vede cosa
    /// sta succedendo).
    easyfatt_reading: Option<Receiver<Result<openfatt_store::EasyfattDump, String>>>,
    easyfatt_read: Option<openfatt_store::EasyfattDump>,
}

/// Righe mostrate nelle anteprime.
const SHOWN: usize = 300;

impl State {
    fn forget_file(&mut self) {
        (self.preview_docs, self.preview_parties, self.preview_products) = (None, None, None);
    }
}

#[cfg(test)]
impl State {
    /// L'anteprima dei documenti di un file (collaudi).
    pub fn with_documents(docs: Vec<ImportedDocument>) -> State {
        State { preview_docs: Some(docs), ..Default::default() }
    }

    pub fn demo(what: &str) -> State {
        let products = "codice;descrizione;prezzo;iva\nA1;Vite;1,50;22\nA2;;xx;\nB1;;2,00;\n";
        let parties = "codice;ragione sociale;partita iva;nazione;citta;codice destinatario\nC1;Rossi;1;Atlantide;Trento;\nC2;Verdi srl;12345678903;;Verona;\nC3;Istituto comprensivo statale di Borgo Valsugana;;;Borgo Valsugana;UFABCD\nC4;Bianchi snc;;;Rovereto;123456\n";
        let mut st = State::default();
        match what {
            "articoli" => {
                let r = openfatt_interop::csv::products_from_csv(products);
                st.preview_products = Some((r.items, r.warnings));
            }
            "clienti" => {
                let r = openfatt_interop::csv::parties_from_csv(parties, PartyRole::Customer);
                st.preview_parties = Some((r.items, r.warnings));
            }
            "registro" => st.show_audit = true,
            _ => {
                let (tx, rx) = std::sync::mpsc::channel();
                std::mem::forget(tx);
                st.easyfatt_reading = Some(rx);
            }
        }
        st
    }
}

/// Un messaggio solo per tutta l'importazione: quanti, e cosa resta da guardare.
fn report(cx: &mut Ctx, one: &str, many: &str, r: &openfatt_store::FileImport) {
    let mut done = vec![count(r.created, one, many)];
    if r.updated > 0 {
        done.push(count(r.updated, "aggiornato", "aggiornati"));
    }
    if r.unchanged > 0 {
        done.push(count(r.unchanged, "già presente e lasciato com'era", "già presenti e lasciati com'erano"));
    }
    let done = done.join(", ");
    if r.errors.is_empty() && r.notes.is_empty() {
        cx.msgs.ok(done);
        return;
    }
    let part = |title: &str, list: &[String]| {
        if list.is_empty() {
            return String::new();
        }
        let more = if list.len() > 100 { format!("\n… e altri {}", list.len() - 100) } else { String::new() };
        format!("\n\n{}\n{}{}", title, list.iter().take(100).map(|l| format!("•  {}", l)).collect::<Vec<_>>().join("\n"), more)
    };
    cx.msgs.warn(format!("{}, con {} da controllare", done, r.errors.len() + r.notes.len()));
    cx.msgs.info_dialog("Importazione da controllare", format!("{}.{}{}", done, part("Non importati:", &r.errors), part("Da controllare:", &r.notes)));
}

/// Lettura dell'archivio di Easyfatt, che può durare minuti, e scrittura nel nostro.
fn easyfatt_import(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    const TITLE: &str = "Importazione da Easyfatt";
    if let Some(dump) = st.easyfatt_read.take() {
        // com'era prima resta fra le copie di sicurezza: un'importazione non si annulla
        let done = crate::config::copy_before(cx.store, "prima dell'importazione").map_err(|e| format!("La copia di sicurezza dell'archivio non è riuscita, non è stato importato niente: {}", e));
        match done.and_then(|_| cx.store.import_easyfatt(&dump).map_err(|e| e.to_string())) {
            Ok(r) => {
                cx.msgs.ok(format!("{} da Easyfatt", count(r.documents, "documento importato", "documenti importati")));
                cx.msgs.info_dialog("Importazione da Easyfatt completata", crate::easyfatt::report_text(&r));
                cx.nav.push(Nav::Refresh);
            }
            Err(e) => cx.msgs.err(format!("Importazione non riuscita (nessun dato modificato): {}", e)),
        }
        return;
    }
    let Some(rx) = &st.easyfatt_reading else { return };
    match rx.try_recv() {
        Err(std::sync::mpsc::TryRecvError::Empty) => super::widgets::working(ctx, TITLE, "Lettura dell'archivio di Easyfatt. Con archivi grandi può durare qualche minuto."),
        Ok(Ok(dump)) => {
            st.easyfatt_reading = None;
            st.easyfatt_read = Some(dump);
            super::widgets::working(ctx, TITLE, "Scrittura nell'archivio: ancora un momento.");
        }
        Ok(Err(e)) => {
            st.easyfatt_reading = None;
            cx.msgs.err(e);
        }
        Err(_) => {
            st.easyfatt_reading = None;
            cx.msgs.err("Lettura dell'archivio di Easyfatt interrotta: nessun dato modificato");
        }
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    super::title(ui, "Archivio e strumenti");
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        theme::side_by_side(ui, 480.0, |ui, part| {
            if part == 0 {
                theme::card(ui, "Archivio", |_| {}, |ui| archive(ui, cx));
                ui.add_space(8.0);
                theme::card(ui, "Esportazione", |_| {}, |ui| export(ui, cx, st));
            } else {
                theme::card(ui, "Passaggio da Easyfatt", |_| {}, |ui| from_easyfatt(ui, st));
                ui.add_space(8.0);
                theme::card(ui, "Passaggio da un altro programma", |_| {}, |ui| {
                    ui.label("Vale per qualunque programma: bastano i file XML delle fatture, emesse e ricevute, o gli ZIP scaricati dal portale Fatture e Corrispettivi. Si ricavano i documenti con il loro numero, le scadenze, i clienti e i fornitori.");
                    ui.add_space(4.0);
                    if theme::button(ui, icon::TRAY_ARROW_DOWN, "Importa fatture elettroniche...").clicked() {
                        cx.nav.push(Nav::ImportInvoices(Vec::new()));
                    }
                });
                ui.add_space(8.0);
                theme::card(ui, "Importazione da altri programmi", |_| {}, |ui| import(ui, cx, st));
            }
        });
        ui.add_space(8.0);
        let mut shown = st.show_audit;
        theme::card(ui, "Registro delle operazioni", |ui| {
            ui.checkbox(&mut shown, "Mostra");
        }, |ui| audit(ui, cx, st));
        st.show_audit = shown;
        ui.add_space(8.0);
    });
    easyfatt_question(ui, cx, st);
    preview_windows(ui.ctx(), cx, st);
    easyfatt_import(ui.ctx(), cx, st);
}

fn archive(ui: &mut egui::Ui, cx: &mut Ctx) {
    ui.horizontal_wrapped(|ui| {
        ui.label(cx.store.path().display().to_string());
        ui.label(RichText::new(format!("({})", super::widgets::file_size(cx.store.file_size()))).color(GRAY));
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if theme::button(ui, icon::DATABASE, "Backup...").clicked() {
            let name = format!("Backup {} {}.gadb", cx.store.path().file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), chrono::Local::now().format("%Y-%m-%d %H%M"));
            if let Some(p) = rfd::FileDialog::new().add_filter("Archivio", &["gadb"]).set_file_name(name).save_file() {
                cx.msgs.check(cx.store.backup_to(&p), "Backup completato: il file è un archivio completo e apribile");
            }
        }
        if theme::button(ui, icon::CHECK, "Verifica integrità").clicked() {
            match cx.store.integrity_check() {
                Ok(s) if s == "ok" => cx.msgs.ok("Archivio integro"),
                Ok(s) => cx.msgs.err(format!("Problemi rilevati: {}", s)),
                Err(e) => cx.msgs.err(e.to_string()),
            }
        }
        if theme::button(ui, icon::FOLDER_OPEN, "Apri un altro archivio...").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Archivio", &["gadb", "enc"]).pick_file() {
                cx.nav.push(super::backup::opening(p));
            }
        }
        if theme::button(ui, icon::SIGN_OUT, "Chiudi archivio").clicked() {
            cx.nav.push(Nav::CloseArchive);
        }
        if crate::recovery::log_file().exists() && theme::button(ui, icon::BUG, "Registro degli errori").on_hover_text("Gli errori imprevisti del programma, con il punto in cui sono successi: il file resta su questo computer").clicked() {
            crate::services::open_path(&crate::recovery::log_file());
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new("Per tornare a una copia di sicurezza basta sceglierla con «Apri un altro archivio»: si ripristina in un archivio nuovo.").color(GRAY));
}

fn from_easyfatt(ui: &mut egui::Ui, st: &mut State) {
    ui.label("Importa in un colpo l'archivio di Easyfatt (file .eft): clienti e fornitori, articoli, documenti con scadenze e pagamenti, movimenti di magazzino. L'archivio viene letto in sola lettura, da una copia, con il motore Firebird installato insieme a Easyfatt.");
    ui.add_space(4.0);
    if theme::button(ui, icon::DATABASE, "Importa archivio Easyfatt...").clicked() {
        if let Some(p) = rfd::FileDialog::new().add_filter("Archivio Easyfatt", &["eft", "ef_"]).pick_file() {
            st.easyfatt_confirm = Some(p);
        }
    }
    let engines = crate::easyfatt::default_engine_dirs();
    match (engines.first(), crate::easyfatt::helper_path()) {
        (Some(e), Some(_)) => {
            ui.label(RichText::new(format!("motore: {}", e.display())).color(GRAY));
        }
        (None, _) => {
            ui.label(RichText::new("Easyfatt non risulta installato su questo computer: verrà chiesta la cartella del motore Firebird (FirebirdEmbedded).").color(ORANGE));
        }
        (_, None) => {
            ui.label(RichText::new("Manca il lettore openfatt-easyfatt.exe accanto al programma.").color(RED));
        }
    }
}

fn easyfatt_question(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    if let Some(path) = st.easyfatt_confirm.clone() {
        let has_docs = cx.store.documents(&openfatt_store::DocFilter { limit: Some(1), ..Default::default() }).map(|d| !d.is_empty()).unwrap_or(false);
        let text = if has_docs {
            format!("Importare {}?

Questo archivio contiene già dei documenti: conviene importare in un archivio nuovo (Archivi > Chiudi archivio, poi «Nuovo archivio»). I documenti con numeri già usati verranno messi in una serie a parte. Prima si salva una copia dell'archivio com'è adesso.", path.display())
        } else {
            format!("Importare {}?

Prima si salva una copia dell'archivio com'è adesso.", path.display())
        };
        match super::widgets::confirm(ui.ctx(), "Importazione da Easyfatt", &text) {
            Some(true) => {
                st.easyfatt_confirm = None;
                let engine = crate::easyfatt::default_engine_dirs().into_iter().next().or_else(|| rfd::FileDialog::new().set_title("Cartella del motore Firebird di Easyfatt (FirebirdEmbedded)").pick_folder());
                if let Some(engine) = engine {
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::recovery::guarded(|| crate::easyfatt::read_archive(&path, &engine)));
                    });
                    st.easyfatt_reading = Some(rx);
                }
            }
            Some(false) => st.easyfatt_confirm = None,
            None => {}
        }
    }
}

fn import(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    ui.label("Formato Easyfatt-XML (documenti con clienti, righe e scadenze) e CSV per anagrafiche e articoli.");
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if theme::button(ui, icon::DOWNLOAD_SIMPLE, "Documenti da Easyfatt-XML...").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Easyfatt-XML", &["xml", "DefXml", "defxml"]).pick_file() {
                match std::fs::read(&p) {
                    Ok(b) => {
                        let xml = openfatt_fatturapa::parse::decode_xml_bytes(&b);
                        let vats = cx.store.vat_codes().unwrap_or_default();
                        match openfatt_interop::parse_documents(&xml, &vats) {
                            Ok(d) => {
                                st.forget_file();
                                st.preview_docs = Some(d);
                            }
                            Err(e) => cx.msgs.err(e),
                        }
                    }
                    Err(e) => cx.msgs.err(e.to_string()),
                }
            }
        }
        for (label, role) in [("Clienti da CSV...", PartyRole::Customer), ("Fornitori da CSV...", PartyRole::Supplier)] {
            if theme::button(ui, icon::DOWNLOAD_SIMPLE, label).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv", "txt"]).pick_file() {
                    match std::fs::read(&p) {
                        Ok(b) => {
                            let text = openfatt_fatturapa::parse::decode_xml_bytes(&b);
                            let r = openfatt_interop::csv::parties_from_csv(&text, role);
                            st.forget_file();
                            st.preview_parties = Some((r.items, r.warnings));
                        }
                        Err(e) => cx.msgs.err(e.to_string()),
                    }
                }
            }
        }
        if theme::button(ui, icon::DOWNLOAD_SIMPLE, "Articoli da CSV...").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv", "txt"]).pick_file() {
                match std::fs::read(&p) {
                    Ok(b) => {
                        let r = openfatt_interop::csv::products_from_csv(&openfatt_fatturapa::parse::decode_xml_bytes(&b));
                        st.forget_file();
                        st.preview_products = Some((r.items, r.warnings));
                    }
                    Err(e) => cx.msgs.err(e.to_string()),
                }
            }
        }
    });
}

fn export(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let year = st.export_year.get_or_insert(chrono::Local::now().year());
    ui.horizontal(|ui| {
        ui.label("Anno");
        super::widgets::year_field(ui, year);
    });
    ui.add_space(4.0);
    let y = *year;
    ui.horizontal_wrapped(|ui| {
        if theme::button(ui, icon::UPLOAD_SIMPLE, "Documenti emessi in Easyfatt-XML...").clicked() {
            let filter = openfatt_store::DocFilter { year: Some(y), status: Some(DocStatus::Issued), ..Default::default() };
            let mut docs = Vec::new();
            for s in cx.store.documents(&filter).unwrap_or_default() {
                if let Ok(d) = cx.store.document(s.id) {
                    if let Ok(t) = openfatt_core::calc::compute(&d) {
                        docs.push((d, t));
                    }
                }
            }
            let company = cx.store.company().unwrap_or_default();
            let xml = openfatt_interop::export_documents(&company, &docs);
            if let Some(p) = rfd::FileDialog::new().set_file_name(format!("Documenti {}.xml", y)).save_file() {
                cx.msgs.check(std::fs::write(&p, xml), &count(docs.len(), "documento esportato", "documenti esportati"));
            }
        }
        if theme::button(ui, icon::UPLOAD_SIMPLE, "Fatture elettroniche dell'anno in una cartella...").clicked() {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                let mut n = 0;
                let mut errors = Vec::new();
                for dirn in [openfatt_store::Direction::Out, openfatt_store::Direction::In] {
                    for e in cx.store.einvoices(dirn, "", Some(y)).unwrap_or_default() {
                        let sub = dir.join(if dirn == openfatt_store::Direction::Out { "Emesse" } else { "Ricevute" });
                        let _ = std::fs::create_dir_all(&sub);
                        // il nome del file lo sceglie chi lo manda: si tengono solo i
                        // caratteri che non possono portare fuori dalla cartella
                        let done = cx.store.einvoice(e.id).map_err(|x| x.to_string()).and_then(|e| {
                            let name = crate::services::safe_name(&e.file_name);
                            std::fs::write(sub.join(name), e.original.as_deref().unwrap_or(&e.xml)).map_err(|x| x.to_string())
                        });
                        match done {
                            Ok(()) => n += 1,
                            Err(x) => errors.push(format!("•  {}: {}", e.file_name, x)),
                        }
                    }
                }
                cx.msgs.ok(format!("{} in {}", count(n, "file esportato", "file esportati"), dir.display()));
                if !errors.is_empty() {
                    let more = if errors.len() > 20 { format!("\n… e altri {}", errors.len() - 20) } else { String::new() };
                    cx.msgs.info_dialog("Fatture non esportate", format!("{}{}", errors.iter().take(20).cloned().collect::<Vec<_>>().join("\n"), more));
                }
            }
        }
    });
}

/// Righe del registro mostrate (le più recenti).
const AUDIT_ROWS: usize = 2000;

/// Il registro delle operazioni: chi ha fatto cosa e quando, da cercare ed esportare.
fn audit(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    ui.label(theme::muted("Chi ha fatto cosa e quando: documenti, incassi, articoli, accessi, invii."));
    if !st.show_audit {
        return;
    }
    ui.add_space(4.0);
    let (rows, version) = super::memo(ui.ctx(), "audit", cx.store.generation(), (), || cx.store.audit_log(AUDIT_ROWS).unwrap_or_default());
    let cols: Vec<Col<AuditEntry>> = vec![
        Col::text("at", "Quando", 130.0, |e: &AuditEntry| super::widgets::moment(&e.at)),
        Col::text("user", "Utente", 110.0, |e: &AuditEntry| e.user.clone()).group(),
        Col::text("entity", "Cosa", 190.0, |e: &AuditEntry| entity_name(&e.entity).to_string()).group(),
        Col::text("action", "Operazione", 230.0, |e: &AuditEntry| action_name(&e.entity, &e.action).to_string()).group(),
        Col::text("details", "Dettagli", 460.0, |e: &AuditEntry| e.details.clone()),
        Col::text("id", "Numero interno", 110.0, |e: &AuditEntry| if e.entity_id > 0 { e.entity_id.to_string() } else { String::new() }).hidden(),
    ];
    theme::split_row(ui, "audit_bar", |ui| {
        ui.label(theme::muted(if rows.len() == AUDIT_ROWS { format!("Le ultime {} operazioni", rows.len()) } else { count(rows.len(), "operazione", "operazioni") }));
    }, |ui| st.audit.toolbar(ui, cx.store, cx.msgs, &cols, &rows, "Registro delle operazioni"));
    st.audit.version = version;
    st.audit.empty = "Ancora nessuna operazione";
    st.audit.show(ui, cx.store, &cols, &rows, |e| e.id, 360.0, false, 22.0);
}

/// Nome leggibile di una voce del registro.
fn entity_name(code: &str) -> &str {
    match code {
        "agenda" => "Agenda",
        "agent" => "Agente",
        "archive" | "schema" => "Archivio",
        "attachment" => "Allegato",
        "bank_batch" => "Distinta di banca",
        "card" => "Carta o buono",
        "commission" => "Provvigioni",
        "conservation" => "Conservazione",
        "document" => "Documento",
        "due_date" => "Scadenza",
        "einvoice" => "Fattura elettronica",
        "einvoices" => "Fatture elettroniche",
        "inventory" => "Inventario",
        "mail" => "Email",
        "parties" => "Clienti e fornitori",
        "party" => "Cliente o fornitore",
        "party_price" => "Prezzo riservato",
        "payment" => "Incasso o pagamento",
        "pinned_note" => "Nota fissata",
        "price_list" => "Listino",
        "product" => "Articolo",
        "products" => "Articoli",
        "recurring" => "Documento ricorrente",
        "retail" => "Vendita al banco",
        "settings" => "Opzioni",
        "stock" => "Magazzino",
        "trash" => "Cestino",
        "user" => "Utente",
        "warehouse" => "Magazzino",
        "year" => "Anno",
        other => other,
    }
}

/// Nome leggibile di un'operazione. Quelle che non si conoscono restano com'erano scritte.
fn action_name<'a>(entity: &str, code: &'a str) -> &'a str {
    match (entity, code) {
        ("year", "close") => "Chiuso",
        ("year", "reopen") => "Riaperto",
        ("bank_batch", "settle") => "Incassata o pagata",
        ("commission", "settle") => "Liquidate",
        ("retail", "sale") => "Vendita",
        ("payment", "cancel") => "Annullato",
        (_, "accountant_package") => "Pacchetto per lo studio",
        (_, "add") => "Aggiunta",
        (_, "backup") => "Copia di sicurezza",
        (_, "bulk_import") => "Importazione di più file",
        (_, "bulk_update") => "Modifica di più voci insieme",
        (_, "cancel") => "Annullamento",
        (_, "close") => "Chiusura",
        (_, "compensate") => "Compensazione",
        (_, "courtesy_copy") => "Copia di cortesia consegnata",
        (_, "create") => "Creazione",
        (_, "delete") => "Eliminazione",
        (_, "delivered") => "Consegna al conservatore",
        (_, "empty") => "Svuotato",
        (_, "fresh") => "Nuovo archivio pulito",
        (_, "import") => "Importazione",
        (_, "import_csv") => "Importazione da CSV",
        (_, "import_easyfatt") => "Importazione da Easyfatt",
        (_, "import_metel") => "Importazione da listino Metel",
        (_, "import_nso") => "Importazione di un ordine NSO",
        (_, "import_products") => "Articoli creati dal documento",
        (_, "insert") => "Creazione",
        (_, "issue") => "Emissione",
        (_, "login") => "Accesso",
        (_, "login_failed") => "Accesso rifiutato",
        (_, "manual") => "Movimento a mano",
        (_, "move") => "Movimento",
        (_, "not_sent") => "Invio non riuscito",
        (_, "notes") => "Note modificate",
        (_, "notification") => "Ricevuta dello SdI",
        (_, "package") => "Pacchetto preparato",
        (_, "purge") => "Elementi vecchi eliminati",
        (_, "reactivate") => "Riattivata",
        (_, "register") => "Registrazione",
        (_, "reopen") => "Riapertura",
        (_, "repair") => "Riparazione",
        (_, "reschedule") => "Data spostata",
        (_, "restore") => "Ripristino dal cestino",
        (_, "retry_failed") => "Invio ripetuto non riuscito",
        (_, "revert") => "Riportato in bozza",
        (_, "rt") => "Risposta del registratore",
        (_, "sale") => "Vendita",
        (_, "save") => "Salvataggio",
        (_, "seen") => "Visionata",
        (_, "sent") => "Invio",
        (_, "set_aside") => "Modifiche di un altro archivio messe da parte",
        (_, "signed") => "Firma",
        (_, "trash_delete") => "Eliminazione dal cestino",
        (_, "unpaid") => "Insoluto",
        (_, "unpay") => "Riaperta",
        (_, "unregister") => "Registrazione tolta",
        (_, "unsent") => "Riportata fra quelle da inviare",
        (_, "unsigned") => "Firma tolta",
        (_, "unsure") => "Invio dall'esito incerto",
        (_, "update") => "Modifica",
        ("mail", "DOCUMENTO") => "Documento inviato",
        ("mail", "SOLLECITO") => "Sollecito inviato",
        ("mail", "COMUNICAZIONE") => "Comunicazione inviata",
        _ => code,
    }
}

/// Anteprima di quello che c'è in un file; l'importazione parte dopo la conferma.
fn preview_windows(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    if st.importing {
        return import_file(ctx, cx, st);
    }
    let (mut go, mut close) = (false, false);
    let mut buttons = |ui: &mut egui::Ui, any: bool| {
        ui.add_space(8.0);
        ui.label(theme::muted("Prima di scrivere nell'archivio se ne salva una copia."));
        ui.add_space(4.0);
        theme::footer(ui, |ui| {
            go |= theme::primary_enabled(ui, any, icon::CHECK, "Importa").clicked();
            close |= theme::button(ui, icon::X, "Annulla").clicked();
        });
    };
    let more = |ui: &mut egui::Ui, n: usize| {
        if n > SHOWN {
            ui.label(theme::muted(format!("… e altri {}", n - SHOWN)));
        }
    };
    if let Some(docs) = &st.preview_docs {
        theme::window("Anteprima importazione Easyfatt-XML").default_width(700.0).show(ctx, |ui| {
            ui.label(format!("{} nel file. I soggetti si riconoscono da partita IVA o codice fiscale, poi dal nome; quelli nuovi si creano. I documenti già in archivio non si ripetono.", count(docs.len(), "documento", "documenti")));
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                egui::Grid::new("imp_docs").striped(true).num_columns(5).spacing([18.0, 5.0]).show(ui, |ui| {
                    super::widgets::heads(ui, &["Documento", "Data", "Soggetto", ">Totale"]);
                    for d in docs.iter().take(SHOWN) {
                        ui.horizontal(|ui| {
                            ui.label(truncate(&name_of(d), 40));
                            if !d.warnings.is_empty() {
                                ui.label(RichText::new(icon::WARNING).color(ORANGE)).on_hover_text(d.warnings.join("\n"));
                            }
                        });
                        ui.label(d.doc.date.format("%d/%m/%Y").to_string());
                        ui.label(truncate(&d.doc.party.display_name(), 40));
                        super::widgets::right(ui, d.recomputed_total.map(super::widgets::eur).unwrap_or_else(|| "-".into()));
                        ui.end_row();
                    }
                });
                more(ui, docs.len());
                let odd: Vec<_> = docs.iter().filter(|d| !d.warnings.is_empty()).collect();
                if !odd.is_empty() {
                    ui.add_space(8.0);
                    ui.label(theme::medium("Da controllare"));
                    for d in odd.iter().take(SHOWN) {
                        ui.label(RichText::new(format!("•  {}: {}", name_of(d), d.warnings.join("; "))).color(theme::WARNING));
                    }
                }
            });
            buttons(ui, !docs.is_empty());
        });
    }
    if let Some((items, warnings)) = &st.preview_parties {
        theme::window("Anteprima importazione anagrafiche").default_width(640.0).show(ctx, |ui| {
            ui.label(format!("{} nel file. Chi c'è già (stessa partita IVA o codice fiscale) resta com'è.", count(items.len(), "soggetto", "soggetti")));
            let offices = items.iter().filter(|p| p.is_pa).count();
            if offices > 0 {
                ui.label(format!("{} dal codice ufficio di 6 caratteri: PA nell'elenco.", count(offices, "ente pubblico riconosciuto", "enti pubblici riconosciuti")));
            }
            for w in warnings {
                ui.label(RichText::new(w).color(theme::WARNING));
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                egui::Grid::new("imp_parties").striped(true).num_columns(4).spacing([18.0, 5.0]).show(ui, |ui| {
                    super::widgets::heads(ui, &["Codice", "Denominazione", "Partita IVA", "Comune"]);
                    for p in items.iter().take(SHOWN) {
                        ui.label(truncate(&p.code, 16));
                        ui.label(if p.is_pa { format!("{} (PA)", truncate(&p.display_name(), 39)) } else { truncate(&p.display_name(), 44) });
                        ui.label(truncate(&p.vat_number, 18));
                        ui.label(truncate(&p.city, 26));
                        ui.end_row();
                    }
                });
                more(ui, items.len());
            });
            buttons(ui, !items.is_empty());
        });
    }
    if let Some((items, warnings)) = &st.preview_products {
        theme::window("Anteprima importazione articoli").default_width(640.0).show(ctx, |ui| {
            ui.label(format!("{} nel file. Quelli già in archivio (stesso codice) si aggiornano con i soli dati presenti nel file; gli altri si creano.", count(items.len(), "articolo", "articoli")));
            for w in warnings {
                ui.label(RichText::new(w).color(theme::WARNING));
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                egui::Grid::new("imp_products").striped(true).num_columns(4).spacing([18.0, 5.0]).show(ui, |ui| {
                    super::widgets::heads(ui, &["Codice", "Descrizione", ">Prezzo", "IVA"]);
                    for p in items.iter().take(SHOWN) {
                        ui.label(truncate(&p.code, 20));
                        ui.label(truncate(p.description.as_deref().unwrap_or_default(), 48));
                        super::widgets::right(ui, p.price.map(super::widgets::eur).unwrap_or_default());
                        ui.label(p.vat.as_ref().map(|v| v.to_string()).unwrap_or_default());
                        ui.end_row();
                    }
                });
                more(ui, items.len());
            });
            buttons(ui, !items.is_empty());
        });
    }
    st.importing = go;
    if close {
        st.forget_file();
    }
}

fn name_of(d: &ImportedDocument) -> String {
    let number = d.doc.number.map(|_| d.doc.number_label()).unwrap_or_else(|| d.doc.external_number.clone());
    format!("{} {}", d.doc.kind.label(), number).trim().to_string()
}

/// Scrive nell'archivio quello che si è visto in anteprima. Con molte righe la finestra resta
/// ferma qualche secondo, e prima lo si dice.
fn import_file(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let what = match (&st.preview_docs, &st.preview_parties, &st.preview_products) {
        (Some(d), ..) => count(d.len(), "documento", "documenti"),
        (_, Some((p, _)), _) => count(p.len(), "soggetto", "soggetti"),
        (.., Some((p, _))) => count(p.len(), "articolo", "articoli"),
        _ => {
            st.importing = false;
            return;
        }
    };
    if !super::widgets::ready_to_work(ctx, "Importazione da file", &format!("Copia di sicurezza e scrittura di {} nell'archivio.", what)) {
        return;
    }
    st.importing = false;
    if let Err(e) = crate::config::copy_before(cx.store, "prima dell'importazione") {
        cx.msgs.err(format!("La copia di sicurezza dell'archivio non è riuscita, non è stato importato niente: {}", e));
        return;
    }
    let done = if let Some(docs) = &st.preview_docs {
        let docs: Vec<_> = docs.iter().map(|d| d.doc.clone()).collect();
        cx.store.import_documents(&docs).map(|r| ("documento importato", "documenti importati", r))
    } else if let Some((items, _)) = &st.preview_parties {
        cx.store.import_parties(items).map(|r| ("soggetto importato", "soggetti importati", r))
    } else if let Some((items, _)) = &st.preview_products {
        cx.store.import_products(items).map(|r| ("articolo importato", "articoli importati", r))
    } else {
        return;
    };
    st.forget_file();
    match done {
        Ok((one, many, r)) => {
            report(cx, one, many, &r);
            cx.nav.push(Nav::Refresh);
        }
        Err(e) => cx.msgs.err(format!("Importazione non riuscita (nessun dato modificato): {}", e)),
    }
}

#[cfg(test)]
mod tests_registro {
    use super::super::headless::Headless;
    use super::*;

    /// Il registro delle operazioni si legge: voci e operazioni in italiano, nomi al posto dei
    /// numeri interni, date e importi come si scrivono da noi.
    #[test]
    fn registro_leggibile() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let p = s.parties(&Default::default()).unwrap().remove(0);
        s.save_party(&openfatt_core::model::Party { notes: "chiamare al mattino".into(), ..p.clone() }).unwrap();
        for e in s.audit_log(AUDIT_ROWS).unwrap() {
            // le sigle dell'archivio sono in inglese: qui devono avere tutte un nome
            assert_ne!(entity_name(&e.entity), e.entity, "manca il nome di «{}»", e.entity);
            assert_ne!(action_name(&e.entity, &e.action), e.action, "manca il nome di «{}» ({})", e.action, e.entity);
        }
        let (mut ui, mut msgs, mut nav, mut st) = (Headless::new(), super::super::Msgs::default(), Vec::new(), State { show_audit: true, ..Default::default() });
        ui.size = egui::vec2(1600.0, 1400.0);
        ui.settle(&mut |x: &egui::Context| {
            theme::install(x);
            egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &mut st));
        });
        assert!(ui.shows("Cliente o fornitore") && ui.shows(&p.display_name()));
        assert!(ui.shows(&chrono::Local::now().format("%d/%m/%Y").to_string()));
    }
}
