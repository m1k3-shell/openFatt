//! Finestra principale: archivio aperto, barra dei menu, schermate e lavori PEC.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui;
use openfatt_core::model::{DocKind, PartyRole};
use openfatt_store::Store;

use crate::config::{self, AppConfig};
use crate::mailer::{self, MailJobResult};
use crate::recovery;
use crate::services::{self, PecJobResult};
use crate::ui::theme::{self, icon};
use crate::ui::{self, Ctx, DocGroup, Msgs, Nav, Screen};

#[derive(Clone, Copy)]
enum PendingPec {
    /// Una fattura; vero se l'utente ha deciso di ripetere un invio di cui non si sa l'esito.
    Send(i64, bool),
    Fetch,
}

/// Uscita in attesa di una risposta, perché ci sono modifiche non salvate.
enum Leave {
    /// Aprire un altro documento, cambiare schermata o archivio.
    Nav(Vec<Nav>),
    /// Chiudere il programma.
    Quit,
    /// Installare l'aggiornamento.
    Update,
}

/// Chiusura del programma chiesta mentre un invio è in corso.
enum QuitWait {
    /// Si aspetta la fine (da questo momento), poi il programma si chiude da solo.
    Waiting(std::time::Instant),
    /// L'utente ha scelto di non aspettare.
    Now,
}

/// Clic simulati per il collaudo automatico dell'interfaccia.
#[derive(Default)]
struct ScriptedClicks {
    points: Vec<egui::Pos2>,
    step: usize,
    at: Option<std::time::Instant>,
}

impl ScriptedClicks {
    fn from_env() -> Self {
        let points = (if cfg!(feature = "strumenti-prova") { std::env::var("OPENFATT_CLICKS").unwrap_or_default() } else { String::new() }).split(';').filter_map(|p| p.split_once(',')).filter_map(|(x, y)| Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))).collect();
        ScriptedClicks { points, step: 0, at: Some(std::time::Instant::now() + std::time::Duration::from_millis(2500)) }
    }
    fn pending(&self) -> bool {
        self.step / 3 < self.points.len()
    }
    fn ready(&self) -> bool {
        self.pending() && self.at.map(|t| std::time::Instant::now() >= t).unwrap_or(false)
    }
    fn next_events(&mut self) -> Option<Vec<egui::Event>> {
        let pos = *self.points.get(self.step / 3)?;
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let ev = match self.step % 3 {
            0 => egui::Event::PointerMoved(pos),
            1 => button(true),
            _ => button(false),
        };
        let same = self.points.get(self.step / 3 + 1) == Some(&pos);
        self.at = Some(std::time::Instant::now() + std::time::Duration::from_millis(if self.step % 3 == 2 && !same { 900 } else if self.step % 3 == 2 { 30 } else { 40 }));
        self.step += 1;
        Some(vec![ev])
    }
}

pub struct OpenFattApp {
    /// Installatore da avviare alla chiusura del programma
    update_after_exit: Option<PathBuf>,
    cards: ui::quick::Cards,
    updates: crate::updates::Checker,
    backups: crate::backups::Manager,
    backup_ui: ui::backup::State,
    closing: bool,
    force_quit: bool,
    /// Uscita fermata dalle modifiche non salvate: si sta chiedendo cosa farne.
    leave: Option<Leave>,
    /// Chiusura chiesta durante un invio, il cui esito va ancora scritto nell'archivio.
    quit_wait: Option<QuitWait>,
    scripted: ScriptedClicks,
    cfg: AppConfig,
    store: Option<Store>,
    screen: Screen,
    /// Schermata mostrata (e documento aperto) con l'istante in cui è comparsa: per la transizione.
    shown: ((Screen, Option<i64>), f64),
    msgs: Msgs,
    nav: Vec<Nav>,
    home: ui::home::State,
    appearance: ui::appearance::State,
    parties: ui::parties::State,
    products: ui::products::State,
    pricelists: ui::pricelists::State,
    docs: ui::documents::State,
    counter: ui::counter::State,
    editor: Option<ui::editor::Editor>,
    einv: ui::einvoices::State,
    ledger: ui::ledger::State,
    bank: ui::bank::State,
    vat: ui::vat::State,
    stock: ui::stock::State,
    inventory: ui::inventory::State,
    settings: ui::settings::State,
    tools: ui::tools::State,
    biz: ui::business::State,
    /// Utente collegato (None se l'archivio non ha utenti)
    user: Option<openfatt_store::User>,
    login: (String, String, String),
    needs_login: bool,
    /// Ultimo movimento di mouse o tastiera (per il blocco dopo inattività).
    last_input: std::time::Instant,
    /// Quanto la schermata corrente supera lo spazio visibile (e quindi scorre).
    screen_overflow: egui::Vec2,
    /// Dove sta la schermata, tra la barra in alto e quella in basso (per le prove).
    #[cfg(test)]
    screen_area: Option<(egui::Id, egui::Rect)>,
    /// Utente che ha bloccato il programma (o è stato bloccato): se accede un altro, si riparte.
    locked_from: Option<String>,
    heartbeat: std::time::Instant,
    pec_tx: Sender<PecJobResult>,
    pec_rx: Receiver<PecJobResult>,
    pec_busy: Option<String>,
    session_password: Option<String>,
    password_prompt: Option<(PendingPec, String, bool)>,
    /// Risposta del server e password che ha rifiutato: se quella salvata è la stessa, si chiede
    /// di nuovo.
    password_refused: Option<(String, String)>,
    /// Password da memorizzare quando il server l'avrà accettata.
    password_to_save: Option<openfatt_pec::PecConfig>,
    /// Lavoro PEC in corso: fattura in invio, con l'eventuale dubbio che aveva già prima.
    pec_doing: Option<(PendingPec, bool)>,
    /// Fattura dall'invio incerto: prima di ripeterlo si chiede.
    pec_again: Option<i64>,
    /// Fatture da inviare dopo quella in corso, e quante ne sono già partite.
    pec_queue: Vec<i64>,
    pec_sent: usize,
    /// Fatture della serie che non si sono potute inviare, con il motivo.
    pec_skipped: Vec<String>,
    new_archive_name: String,
    badges: ui::shell::Badges,
    search: ui::palette::Search,
    composer: ui::mail::Composer,
    /// Importazione di molte fatture elettroniche insieme.
    bulk: ui::bulkimport::Window,
    /// Avvisi delle note fissate.
    pins: ui::pinned::Alerts,
    labels: ui::print::LabelDialog,
    mail_tx: Sender<MailJobResult>,
    mail_rx: Receiver<MailJobResult>,
    /// Invito a sostenere il progetto, a ogni avvio finché non lo si chiude.
    donation: bool,
    /// Finestra delle scorciatoie da tastiera.
    shortcuts: bool,
    /// Lavoro non salvato messo da parte, e quello da riprendere dopo una chiusura improvvisa.
    keeper: recovery::Keeper,
    /// Errori imprevisti appena successi (vedi `frame`).
    faults: Vec<std::time::Instant>,
}

impl OpenFattApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        theme::forget_old_places(&cc.egui_ctx);
        let mut app = Self::with_parts(AppConfig::load(), crate::updates::Checker::start(&cc.egui_ctx), crate::backups::Manager::load());
        crate::services::clean_temp_files();
        app.start_from_env();
        // nei collaudi automatici che aprono una schermata precisa solo se chiesto
        let screen = std::env::var("OPENFATT_SCREEN").ok();
        app.donation = screen.as_deref() == Some("donazione") || !(cfg!(feature = "strumenti-prova") && screen.is_some());
        app
    }

    /// Programma con preferenze, controllo degli aggiornamenti e copie di sicurezza già pronti
    /// (nei test senza rete né preferenze del PC).
    fn with_parts(cfg: AppConfig, updates: crate::updates::Checker, backups: crate::backups::Manager) -> Self {
        let (pec_tx, pec_rx) = channel();
        let (mail_tx, mail_rx) = channel();
        OpenFattApp {
            update_after_exit: None,
            cards: Default::default(),
            updates,
            cfg,
            store: None,
            screen: Screen::Home,
            shown: ((Screen::Home, None), 0.0),
            msgs: Msgs::default(),
            nav: Vec::new(),
            home: Default::default(),
            appearance: Default::default(),
            parties: Default::default(),
            products: Default::default(),
            pricelists: Default::default(),
            docs: Default::default(),
            counter: Default::default(),
            editor: None,
            einv: Default::default(),
            ledger: Default::default(),
            bank: Default::default(),
            vat: Default::default(),
            stock: Default::default(),
            inventory: Default::default(),
            settings: Default::default(),
            tools: Default::default(),
            biz: Default::default(),
            user: None,
            login: Default::default(),
            needs_login: false,
            last_input: std::time::Instant::now(),
            screen_overflow: egui::Vec2::ZERO,
            #[cfg(test)]
            screen_area: None,
            locked_from: None,
            heartbeat: std::time::Instant::now(),
            scripted: ScriptedClicks::from_env(),
            backups,
            backup_ui: Default::default(),
            closing: false,
            force_quit: false,
            leave: None,
            quit_wait: None,
            pec_tx,
            pec_rx,
            pec_busy: None,
            session_password: None,
            password_prompt: None,
            password_refused: None,
            password_to_save: None,
            pec_doing: None,
            pec_again: None,
            pec_queue: Vec::new(),
            pec_sent: 0,
            pec_skipped: Vec::new(),
            new_archive_name: "La mia azienda".into(),
            badges: Default::default(),
            search: Default::default(),
            composer: Default::default(),
            bulk: Default::default(),
            pins: Default::default(),
            labels: Default::default(),
            mail_tx,
            mail_rx,
            donation: false,
            shortcuts: false,
            keeper: Default::default(),
            faults: Vec::new(),
        }
    }

    /// Archivio e schermata indicati da OPENFATT_ARCHIVE / OPENFATT_SCREEN, altrimenti l'ultimo archivio.
    fn start_from_env(&mut self) {
        let app = self;
        // OPENFATT_ARCHIVE / OPENFATT_SCREEN: apertura diretta (utile per collaudi e collegamenti sul desktop)
        if let Some(p) = std::env::var_os("OPENFATT_ARCHIVE").map(PathBuf::from) {
            app.open_archive(p);
        } else if let Some(last) = app.cfg.last.clone() {
            if last.exists() {
                app.open_archive(last);
            }
        }
        if let Ok(q) = std::env::var("OPENFATT_SEARCH") {
            app.search.text = q;
        }
        if app.store.is_some() {
            if let Ok(s) = std::env::var("OPENFATT_SCREEN") {
                let screen = match s.as_str() {
                    "clienti" => Some(Screen::Parties(PartyRole::Customer)),
                    "fornitori" => Some(Screen::Parties(PartyRole::Supplier)),
                    "articoli" => Some(Screen::Products),
                    "listini" => Some(Screen::PriceLists),
                    x if x.starts_with("listini:") => {
                        app.pricelists = ui::pricelists::State::preset(app.store.as_ref().unwrap(), x.trim_start_matches("listini:"));
                        Some(Screen::PriceLists)
                    }
                    "fatture" => Some(Screen::Documents(DocGroup::Invoices)),
                    "ordini-fornitori" => Some(Screen::Documents(DocGroup::SupplierOrders)),
                    "preventivi-fornitori" => Some(Screen::Documents(DocGroup::SupplierQuotes)),
                    "autofatture" => Some(Screen::Documents(DocGroup::SelfInvoices)),
                    "preventivi" => Some(Screen::Documents(DocGroup::Quotes)),
                    "ddt" => Some(Screen::Documents(DocGroup::DeliveryNotes)),
                    "fe-inviate" => Some(Screen::EInvoicesOut),
                    "fe-ricevute" => Some(Screen::EInvoicesIn),
                    "scadenzario" => Some(Screen::Dues),
                    "primanota" => Some(Screen::Cash),
                    x if x.starts_with("primanota-estratto:") => {
                        app.ledger.acc = ui::accounting::State::with_statement(app.store.as_ref().unwrap(), std::path::Path::new(x.trim_start_matches("primanota-estratto:")), "Banca");
                        Some(Screen::Cash)
                    }
                    "primanota-piano" => {
                        app.ledger.acc = ui::accounting::State::with_chart(app.store.as_ref().unwrap());
                        Some(Screen::Cash)
                    }
                    "primanota-f24" => {
                        let t = chrono::Local::now().date_naive();
                        app.ledger.acc = ui::accounting::State::with_f24(app.store.as_ref().unwrap(), chrono::Datelike::year(&t), chrono::Datelike::month(&t));
                        Some(Screen::Cash)
                    }
                    "magazzino-riordino" => {
                        app.stock = ui::stock::State::with_reorder(app.store.as_ref().unwrap());
                        Some(Screen::Stock)
                    }
                    "magazzino" => Some(Screen::Stock),
                    "inventario" => {
                        app.inventory = ui::inventory::State::latest(app.store.as_ref().unwrap());
                        Some(Screen::Inventory)
                    }
                    "impostazioni" => Some(Screen::Settings),
                    "impostazioni-vettori" => {
                        app.settings = ui::settings::State::on_tab("Vettori");
                        Some(Screen::Settings)
                    }
                    "impostazioni-registratore" => {
                        app.settings = ui::settings::State::on_tab("Registratore");
                        Some(Screen::Settings)
                    }
                    "primanota-studio" => {
                        app.ledger.acc = ui::accounting::State::with_export();
                        Some(Screen::Cash)
                    }
                    "impostazioni-email" => {
                        app.settings = ui::settings::State::on_tab("Email");
                        Some(Screen::Settings)
                    }
                    x if x.starts_with("distinte") => {
                        app.bank = ui::bank::State::on_tab(ui::bank::Tab::from_name(x.trim_start_matches("distinte").trim_start_matches('-')));
                        Some(Screen::Bank)
                    }
                    x if x == "iva" || x.starts_with("iva-") => {
                        app.vat = ui::vat::State::on_tab(ui::vat::Tab::from_name(x.trim_start_matches("iva").trim_start_matches('-')));
                        Some(Screen::Vat)
                    }
                    "impostazioni-stampe" => {
                        app.settings = ui::settings::State::on_tab("Stampe");
                        Some(Screen::Settings)
                    }
                    "impostazioni-banca" => {
                        app.settings = ui::settings::State::on_tab("Banca");
                        Some(Screen::Settings)
                    }
                    "solleciti" => {
                        app.ledger.show_reminders();
                        Some(Screen::Dues)
                    }
                    "fatturazione-differita" => {
                        app.nav.push(Nav::DeferredInvoicing);
                        None
                    }
                    // un documento preciso (collaudi): "documento:<id>", "incasso:<id>", "acconto:<id>"
                    x if x.starts_with("documento:") || x.starts_with("incasso:") || x.starts_with("acconto:") || x.starts_with("includi:") || x.starts_with("fattura-acconto:") => {
                        let (what, id) = x.split_once(':').unwrap_or_default();
                        if let Ok(id) = id.parse::<i64>() {
                            app.nav.push(match what {
                                "incasso" => Nav::DocumentPayment(id, true),
                                "acconto" => Nav::DocumentPayment(id, false),
                                _ => Nav::OpenDocument(id),
                            });
                            if what == "includi" {
                                app.nav.push(Nav::EditorInclude);
                            }
                            if what == "fattura-acconto" {
                                app.nav.push(Nav::EditorDownPayment);
                            }
                        }
                        None
                    }
                    "banco" => Some(Screen::Counter),
                    "banco-demo" => {
                        if let Some(st) = app.store.as_ref() {
                            app.counter = ui::counter::State::demo(st);
                        }
                        Some(Screen::Counter)
                    }
                    "editor-stampe" => {
                        app.settings = ui::settings::State::on_tab("Stampe");
                        app.settings.print_state().layouts.start_new(false);
                        Some(Screen::Settings)
                    }
                    "ricorrenti" => Some(Screen::Extra(ui::business::Extra::Recurring)),
                    "agenti" => Some(Screen::Extra(ui::business::Extra::Agents)),
                    "statistiche" => Some(Screen::Extra(ui::business::Extra::Stats)),
                    "previsione" => {
                        app.biz.stats = ui::stats::State::on_tab(3);
                        Some(Screen::Extra(ui::business::Extra::Stats))
                    }
                    #[cfg(feature = "strumenti-prova")]
                    "previsione-spese" => {
                        app.biz.stats = ui::stats::State::on_tab(3);
                        app.biz.stats.forecast = ui::forecast::State::with_planned();
                        Some(Screen::Extra(ui::business::Extra::Stats))
                    }
                    #[cfg(feature = "strumenti-prova")]
                    x if x.starts_with("estratto-conto:") => {
                        if let Ok(id) = x.trim_start_matches("estratto-conto:").parse::<i64>() {
                            app.parties = ui::parties::State::with_related(app.store.as_ref().unwrap(), id, 2);
                        }
                        Some(Screen::Parties(PartyRole::Customer))
                    }
                    #[cfg(feature = "strumenti-prova")]
                    x if x.starts_with("vies:") => {
                        app.parties = ui::parties::State::with_vies(x.trim_start_matches("vies:"));
                        Some(Screen::Parties(PartyRole::Customer))
                    }
                    #[cfg(feature = "strumenti-prova")]
                    x if x.starts_with("importa-zip:") => {
                        app.nav.push(Nav::ImportInvoices(vec![x.trim_start_matches("importa-zip:").into()]));
                        Some(Screen::EInvoicesIn)
                    }
                    "agenda" => Some(Screen::Extra(ui::business::Extra::Agenda)),
                    #[cfg(feature = "strumenti-prova")]
                    "agenda-anno" => {
                        app.biz.agenda = ui::agenda::State::demo(app.store.as_ref().unwrap(), false);
                        Some(Screen::Extra(ui::business::Extra::Agenda))
                    }
                    "cestino" => Some(Screen::Extra(ui::business::Extra::Trash)),
                    #[cfg(feature = "strumenti-prova")]
                    "cestino-demo" => {
                        ui::fill_trash(app.store.as_ref().unwrap());
                        Some(Screen::Extra(ui::business::Extra::Trash))
                    }
                    "controllo" => Some(Screen::Extra(ui::business::Extra::Checkup)),
                    #[cfg(feature = "strumenti-prova")]
                    "controllo-problemi" => {
                        ui::checkup::spoil(app.store.as_ref().unwrap());
                        Some(Screen::Extra(ui::business::Extra::Checkup))
                    }
                    #[cfg(feature = "strumenti-prova")]
                    "ricerca" => {
                        app.search = ui::palette::Search::demo("ross");
                        Some(Screen::Home)
                    }
                    #[cfg(feature = "strumenti-prova")]
                    "ricerca-comandi" => {
                        app.search = ui::palette::Search::demo("");
                        Some(Screen::Home)
                    }
                    #[cfg(feature = "strumenti-prova")]
                    "riga-proposte" => {
                        app.editor = Some(ui::editor::Editor::demo_typing(app.store.as_ref().unwrap()));
                        Some(Screen::Editor)
                    }
                    #[cfg(feature = "strumenti-prova")]
                    "cronologia" => {
                        // un preventivo con qualche modifica (in un archivio da buttare)
                        let s = app.store.as_ref().unwrap();
                        let id = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Quote], ..Default::default() }).unwrap()[0].id;
                        let mut d = s.document(id).unwrap();
                        for n in 1..4 {
                            d.lines[0].qty += openfatt_core::dec!(1);
                            d.notes = format!("Consegna concordata con il cliente, modifica numero {}", n);
                            d = s.save_document(&d).unwrap();
                        }
                        app.nav.push(Nav::OpenDocument(id));
                        app.handle_nav();
                        if let Some(e) = &mut app.editor {
                            e.show_history();
                        }
                        None
                    }
                    #[cfg(feature = "strumenti-prova")]
                    "da-riprendere" => {
                        let s = app.store.as_ref().unwrap();
                        let id = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Invoice], ..Default::default() }).unwrap()[0].id;
                        let sale = ui::counter::State::demo(s).draft();
                        app.keeper = recovery::Keeper::with_offer(s, recovery::Work { document: s.document(id).ok(), sale, at: chrono::Local::now().naive_local(), ..Default::default() });
                        Some(Screen::Home)
                    }
                    "carte" => Some(Screen::Extra(ui::business::Extra::Cards)),
                    "negozio" => Some(Screen::Extra(ui::business::Extra::Shop)),
                    "fineanno" => Some(Screen::Extra(ui::business::Extra::YearEnd)),
                    "copie" => Some(Screen::Backup),
                    "conservazione" => Some(Screen::Extra(ui::business::Extra::Conservation)),
                    "produzione" => Some(Screen::Documents(DocGroup::Production)),
                    "utenti" => {
                        app.settings = ui::settings::State::on_tab("Utenti");
                        Some(Screen::Settings)
                    }
                    // un soggetto o un articolo preciso (collaudi delle note fissate)
                    x if x.starts_with("note-cliente:") => {
                        if let Ok(id) = x.trim_start_matches("note-cliente:").parse::<i64>() {
                            let name = app.store.as_ref().and_then(|s| s.party(id).ok().flatten()).map(|p| p.display_name()).unwrap_or_default();
                            app.parties.open_pin_notes(id, &name);
                        }
                        Some(Screen::Parties(PartyRole::Customer))
                    }
                    x if x.starts_with("cliente:") || x.starts_with("articolo:") => {
                        let (what, id) = x.split_once(':').unwrap_or_default();
                        if let Ok(id) = id.parse::<i64>() {
                            app.nav.push(if what == "cliente" { Nav::FindParty(PartyRole::Customer, id, String::new()) } else { Nav::FindProduct(id, String::new()) });
                        }
                        None
                    }
                    x if x.starts_with("doc:") => {
                        if let Ok(id) = x.trim_start_matches("doc:").parse::<i64>() {
                            app.nav.push(Nav::OpenDocument(id));
                            app.handle_nav();
                        }
                        None
                    }
                    x if x.starts_with("magazzino:") => {
                        let arg = x.trim_start_matches("magazzino:");
                        let (prod, trace) = match arg.split_once('|') {
                            Some((a, b)) => (Some(a), Some(b)),
                            None => (Some(arg), None),
                        };
                        app.stock = ui::stock::State::preset(app.store.as_ref().unwrap(), prod, trace);
                        Some(Screen::Stock)
                    }
                    "banco-vendite" | "banco-corrispettivi" => {
                        app.counter = ui::counter::State::on_tab(s.trim_start_matches("banco-"));
                        Some(Screen::Counter)
                    }
                    "firma" => {
                        app.settings = ui::settings::State::on_tab("Firma");
                        Some(Screen::Settings)
                    }
                    "strumenti" => Some(Screen::Tools),
                    "lettore" => {
                        app.settings = ui::settings::State::on_tab("Lettore");
                        Some(Screen::Settings)
                    }
                    #[cfg(feature = "strumenti-prova")]
                    "articolo-letto" => {
                        app.products = ui::products::with_new_article(app.store.as_ref().unwrap(), "8001234567897");
                        Some(Screen::Products)
                    }
                    #[cfg(feature = "strumenti-prova")]
                    x if x.starts_with("inventario-codice") => {
                        app.inventory = ui::inventory::State::with_unknown(app.store.as_ref().unwrap(), "8001234567897", x.ends_with("assegna"));
                        Some(Screen::Inventory)
                    }
                    "aspetto" => {
                        app.appearance.open = true;
                        Some(Screen::Home)
                    }
                    "home-demo" | "home-personalizza" => {
                        app.home = ui::home::State::demo(s == "home-personalizza");
                        Some(Screen::Home)
                    }
                    _ => None,
                };
                if let Some(sc) = screen {
                    app.screen = sc;
                } else if let Some(id) = s.strip_prefix("documento:").and_then(|x| x.parse().ok()) {
                    app.nav.push(Nav::OpenDocument(id));
                    app.handle_nav();
                }
            }
        }
    }

    /// Copia di sicurezza dell'archivio, poi chiusura e aggiornamento.
    fn install_update(&mut self, ctx: &egui::Context) {
        if !self.unsaved(true).is_empty() {
            self.leave = Some(Leave::Update);
            return;
        }
        let (installer, version) = match self.updates.checked_installer() {
            Ok(x) => x,
            Err(e) => {
                self.msgs.err(e);
                return;
            }
        };
        if let Some(store) = &self.store {
            let name = config::copy_name(store.path()).unwrap_or_default();
            let dest = config::backup_dir().join(format!("{} prima di {}.gadb", name, version));
            if let Err(e) = openfatt_store::snapshot_archive(store.path(), &dest).and_then(|_| openfatt_store::check_archive(&dest)) {
                self.msgs.err(format!("Copia di sicurezza non riuscita, aggiornamento annullato: {}", e));
                return;
            }
        }
        self.update_after_exit = Some(installer);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Quello che andrebbe perso: il documento aperto e, se si lascia l'archivio (`all`), anche
    /// le schede modificate e lo scontrino in corso.
    fn unsaved(&self, all: bool) -> Vec<String> {
        let Some(store) = &self.store else { return Vec::new() };
        let mut v = Vec::new();
        if let Some(e) = self.editor.as_ref().filter(|e| e.dirty) {
            v.push(e.doc.short_title());
        }
        if all {
            v.extend(self.parties.unsaved(store));
            v.extend(self.products.unsaved(store));
            let tabs = self.settings.unsaved();
            if !tabs.is_empty() {
                v.push(format!("opzioni: {}", tabs.join(", ")));
            }
            match self.counter.cart_len() {
                0 => {}
                n => v.push(format!("vendita al banco in corso ({})", ui::widgets::count(n, "riga", "righe"))),
            }
        }
        v
    }

    /// Salva quello che si può salvare (non la vendita al banco, che va conclusa in cassa).
    fn save_all(&mut self) -> bool {
        let archive = self.leaves_archive();
        let Some(store) = &self.store else { return true };
        let mut cx = Ctx { store, msgs: &mut self.msgs, nav: &mut self.nav };
        if let Some(e) = self.editor.as_mut().filter(|e| e.dirty) {
            if !e.save(&mut cx) {
                self.screen = Screen::Editor;
                return false;
            }
        }
        if !archive {
            return true;
        }
        if !self.settings.save_open(&mut cx) {
            self.screen = Screen::Settings;
            return false;
        }
        self.parties.save_open(&mut cx) && self.products.save_open(&mut cx)
    }

    /// L'uscita in attesa chiude anche l'archivio.
    fn leaves_archive(&self) -> bool {
        match &self.leave {
            Some(Leave::Nav(v)) => v.first().is_some_and(changes_archive),
            Some(_) => true,
            None => false,
        }
    }

    /// Chiude il documento aperto e lo libera per le altre postazioni.
    fn drop_editor(&mut self) {
        if let (Some(store), Some(e)) = (&self.store, &self.editor) {
            let _ = store.release_lock("document", e.doc.id);
        }
        self.editor = None;
    }

    /// Fatture e ZIP trascinati sul programma da una cartella: si importano.
    fn dropped_files(&mut self, ctx: &egui::Context) {
        if self.store.is_none() || self.needs_login || self.bulk.is_open() {
            return;
        }
        let ours = |p: &Option<PathBuf>| p.as_deref().is_some_and(ui::bulkimport::droppable);
        let (over, files): (bool, Vec<PathBuf>) = ctx.input(|i| (i.raw.hovered_files.iter().any(|f| ours(&f.path)), i.raw.dropped_files.iter().filter(|f| ours(&f.path)).filter_map(|f| f.path.clone()).collect()));
        if !files.is_empty() {
            self.nav.push(Nav::ImportInvoices(files));
        } else if over {
            let screen = ctx.screen_rect();
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("trascina")));
            p.rect_filled(screen, 0.0, ui::dark::shade(110));
            let ink = if ui::dark::active() { egui::Color32::BLACK } else { egui::Color32::WHITE };
            p.text(screen.center(), egui::Align2::CENTER_CENTER, format!("{}  Rilasciare qui per importare le fatture", theme::icon::TRAY_ARROW_DOWN), egui::FontId::new(20.0, theme::medium_family()), ink);
        }
    }

    /// Lavoro con l'esterno ancora in corso, il cui esito va scritto nell'archivio aperto.
    fn busy_job(&self) -> Option<String> {
        self.pec_busy
            .clone()
            .or_else(|| self.composer.busy_text())
            .or_else(|| self.counter.sending().map(str::to_string))
            .or_else(|| self.bulk.busy().then(|| "Importazione delle fatture elettroniche...".to_string()))
    }

    /// Chiede cosa fare delle modifiche non salvate, poi riprende l'uscita rimasta in attesa.
    fn leave_window(&mut self, ctx: &egui::Context) {
        if self.leave.is_none() {
            return;
        }
        let things = self.unsaved(self.leaves_archive());
        let mut go = things.is_empty();
        if !go {
            let only_cart = things.len() == 1 && things[0].starts_with("vendita al banco");
            let (mut save, mut lose, mut stay) = (false, false, false);
            theme::window("Modifiche non salvate").resizable(false).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.set_max_width(460.0);
                if self.needs_login {
                    // chi è davanti allo schermo può non essere chi ha scritto: niente nomi
                    ui.label("Il programma è bloccato e ci sono modifiche non salvate. Per salvarle bisogna prima accedere.");
                } else {
                    ui.label(if only_cart { "Uscendo adesso si perde:" } else { "Ci sono modifiche non salvate:" });
                    for t in &things {
                        ui.label(theme::medium(format!("  {}  {}", theme::icon::DOT_OUTLINE, t)));
                    }
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if !only_cart && !self.needs_login {
                        save = theme::primary(ui, theme::icon::FLOPPY_DISK, "Salva e continua").clicked();
                    }
                    lose = theme::button(ui, theme::icon::TRASH, if only_cart { "Continua senza" } else { "Non salvare" }).clicked();
                    stay = theme::button(ui, theme::icon::X, "Annulla").clicked();
                });
            });
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                stay = true;
            }
            // la vendita al banco resta fuori: se c'è, si chiede di nuovo solo per lei
            if stay || (save && !self.save_all()) {
                self.leave = None;
                self.quit_wait = None;
                self.update_after_exit = None;
                return;
            }
            if save {
                go = self.unsaved(self.leaves_archive()).is_empty();
            }
            if lose {
                if self.editor.as_ref().is_some_and(|e| e.dirty) {
                    let back = self.editor.as_ref().map(|e| e.back_screen()).unwrap_or(Screen::Home);
                    self.drop_editor();
                    if self.screen == Screen::Editor {
                        self.screen = back;
                    }
                }
                if self.leaves_archive() {
                    self.parties.discard();
                    self.products.discard();
                    self.settings.discard();
                    self.counter.clear_cart();
                }
                go = true;
            }
        }
        if go {
            match self.leave.take() {
                Some(Leave::Nav(v)) => self.nav.extend(v),
                Some(Leave::Quit) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Some(Leave::Update) => self.install_update(ctx),
                None => {}
            }
        }
    }

    /// Chiusura chiesta durante un invio: l'esito va aspettato, altrimenti una fattura partita
    /// risulterebbe ancora da inviare (o uno scontrino da emettere).
    fn quit_wait_window(&mut self, ctx: &egui::Context) {
        let Some(QuitWait::Waiting(since)) = self.quit_wait else { return };
        let Some(job) = self.busy_job() else {
            self.quit_wait = None;
            // un invio non riuscito va letto: il programma resta aperto con il messaggio
            if self.msgs.list.iter().any(|m| m.at >= since && m.kind != ui::MsgKind::Ok) || self.msgs.dialog.is_some() {
                self.update_after_exit = None;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        let (mut quit, mut stay) = (false, false);
        theme::window("Ancora un momento").resizable(false).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(&job);
            });
            ui.label(theme::muted("Il programma si chiude da solo appena finisce. Chiudendo adesso l'esito non verrebbe registrato: bisognerebbe controllare a mano se l'invio è partito."));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                stay = theme::button(ui, "", "Torna al programma").clicked();
                quit = theme::button(ui, "", "Chiudi comunque").clicked();
            });
        });
        if stay {
            self.quit_wait = None;
            self.update_after_exit = None;
        }
        if quit {
            self.quit_wait = Some(QuitWait::Now);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Alla chiusura della finestra: prima gli invii in corso e le modifiche non salvate, poi si
    /// fa la copia e, se qualcosa è fermo da troppo, si avvisa.
    fn closing_flow(&mut self, ctx: &egui::Context) {
        self.leave_window(ctx);
        self.quit_wait_window(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.force_quit && self.store.is_some() {
            if !matches!(self.quit_wait, Some(QuitWait::Now)) && self.busy_job().is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.quit_wait.get_or_insert(QuitWait::Waiting(std::time::Instant::now()));
                return;
            }
            if !self.unsaved(true).is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.leave = Some(Leave::Quit);
                return;
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.force_quit && self.store.is_some() && !self.needs_login && self.backups.cfg.enabled && !self.backups.active().is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.closing {
                self.closing = true;
                // sempre, anche subito dopo un'altra copia: gli ultimi minuti di lavoro contano
                if !self.backups.running() {
                    self.backups.start();
                }
            }
        }
        if !self.closing {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        self.backups.poll(&mut self.msgs);
        let running = self.backups.running();
        let problems = if running { Vec::new() } else { self.backups.overdue() };
        let fatal = self.backups.fatal.clone();
        if !running && problems.is_empty() && fatal.is_none() {
            self.close_now(ctx);
            return;
        }
        let mut quit = false;
        let mut retry = false;
        let mut stay = false;
        crate::ui::theme::window("Copia di sicurezza").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(460.0);
            if running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(self.backups.progress_text());
                });
                ui.label(theme::muted("Il programma si chiude da solo appena la copia è verificata."));
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    stay = theme::button(ui, "", "Torna al programma").on_hover_text("La copia continua").clicked();
                    quit = theme::button(ui, theme::icon::X, "Chiudi senza attendere").clicked();
                });
            } else {
                ui.label(egui::RichText::new("Alcune copie non sono aggiornate:").color(theme::NEGATIVE));
                if let Some(f) = &fatal {
                    ui.label(f);
                }
                for (n, why) in &problems {
                    ui.label(format!("{}: {}", n, why));
                }
                ui.label(theme::muted("Collega il disco o controlla la connessione e riprova."));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if theme::primary(ui, theme::icon::ARROWS_CLOCKWISE, "Riprova").clicked() {
                        retry = true;
                    }
                    if theme::button(ui, "", "Torna al programma").clicked() {
                        stay = true;
                    }
                    if theme::button(ui, "", "Chiudi comunque").clicked() {
                        quit = true;
                    }
                });
            }
        });
        if quit {
            self.close_now(ctx);
        }
        if stay {
            self.closing = false;
            self.quit_wait = None;
            self.update_after_exit = None;
        }
        if retry {
            self.backups.fatal = None;
            self.backups.start();
        }
    }

    /// La copia è finita, o non la si aspetta: il programma si chiude. Se intanto è cominciato
    /// altro (un documento, un invio) si riparte dalle domande.
    fn close_now(&mut self, ctx: &egui::Context) {
        let wait = self.busy_job().is_some() && !matches!(self.quit_wait, Some(QuitWait::Now));
        if wait || !self.unsaved(true).is_empty() {
            self.closing = false;
        } else {
            self.force_quit = true;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Chiude l'archivio aperto: copia di sicurezza del giorno e fine della sessione.
    fn close_store(&mut self) {
        self.pins.clear();
        // scrivania e aspetto modificati negli ultimi istanti
        if let Some(s) = self.store.as_ref().filter(|_| !self.needs_login) {
            self.home.flush(s);
            self.appearance.flush(Some(s));
        }
        if let Some(s) = self.store.take() {
            let _ = s.end_session();
            if let Some(p) = config::auto_backup(&s, 15) {
                eprintln!("copia di sicurezza: {}", p.display());
            }
        }
        self.keeper.close();
        self.user = None;
        self.needs_login = false;
    }

    /// Mette da parte, ogni pochi secondi, quello che non è ancora salvato.
    fn keep_work(&mut self, now: bool) {
        let Some(store) = self.store.as_ref().filter(|_| !self.needs_login && (now || self.keeper.due())) else { return };
        let document = self.editor.as_ref().filter(|e| e.dirty).map(|e| &e.doc);
        self.keeper.keep(store, document, self.counter.draft());
    }

    /// Lavoro ritrovato dopo una chiusura improvvisa: si propone solo a chi può modificarlo.
    fn recovered_window(&mut self, ctx: &egui::Context) {
        if self.store.is_none() || self.needs_login || self.leave.is_some() {
            return;
        }
        let Some(work) = self.keeper.offer() else { return };
        let can = |a| self.user.as_ref().is_none_or(|u| u.can_write(a));
        if work.document.as_ref().is_some_and(|d| !can(ui::kind_area(d.kind))) || work.sale.is_some() && !can(ui::screen_area(Screen::Counter)) {
            return;
        }
        match recovery::window(ctx, work) {
            Some(recovery::Answer::Resume) => self.resume_work(),
            Some(recovery::Answer::Later) => self.keeper.later(),
            Some(recovery::Answer::Discard) => self.keeper.done(),
            None => {}
        }
    }

    fn resume_work(&mut self) {
        if !self.unsaved(false).is_empty() || self.counter.cart_len() > 0 {
            self.msgs.warn("Prima salvare o chiudere quello che è già aperto, poi riprendere il lavoro ritrovato");
            return;
        }
        let Some(work) = self.keeper.offer().cloned() else { return };
        if let Some(sale) = work.sale {
            self.counter.resume(sale);
            self.screen = Screen::Counter;
            self.msgs.ok("Vendita al banco ripresa: controllarla prima di concluderla");
        }
        let resumed = work.document.is_none_or(|d| self.resume_document(d));
        // da adesso è nel file di questo programma: quello vecchio non serve più
        self.keep_work(true);
        if resumed {
            self.keeper.done();
        } else {
            self.keeper.keep_document();
            self.msgs.warn("Il documento ritrovato si può solo leggere. Resta da parte: alla prossima apertura dell'archivio si può riprendere o buttare via");
        }
    }

    /// Vero se il documento si può di nuovo modificare; falso se si può solo leggere.
    fn resume_document(&mut self, mut doc: openfatt_core::model::Document) -> bool {
        self.drop_editor();
        let Some(store) = &self.store else { return false };
        let mut readonly = None;
        if doc.id != 0 {
            match store.document(doc.id) {
                Ok(now) if now.version == doc.version => {
                    if let Ok(Some(who)) = store.acquire_lock("document", doc.id) {
                        readonly = Some(format!("aperto in modifica da {}", who));
                    }
                }
                Ok(_) => readonly = Some("ritrovato dopo una chiusura improvvisa, ma nel frattempo il documento è stato modificato: ricopiare quello che manca".into()),
                Err(openfatt_store::StoreError::NotFound(_)) => {
                    // nel frattempo è stato eliminato: torna come documento nuovo
                    doc.id = 0;
                    doc.version = 0;
                    doc.number = None;
                    doc.lines.iter_mut().for_each(|l| l.id = 0);
                }
                Err(e) => readonly = Some(format!("ritrovato dopo una chiusura improvvisa, ma quello nell'archivio adesso non si legge ({})", e)),
            }
        }
        let editable = readonly.is_none();
        let mut ed = ui::editor::Editor::new(store, doc);
        ed.can_pay = self.user.as_ref().is_none_or(|u| u.can_write(openfatt_store::Area::Accounting));
        match readonly {
            Some(why) => ed.set_readonly(&why),
            None => {
                ed.dirty = true;
                self.msgs.ok("Documento ripreso: controllarlo e salvarlo");
            }
        }
        self.editor = Some(ed);
        self.screen = Screen::Editor;
        editable
    }

    /// Un fotogramma, protetto: un errore imprevisto in una schermata non chiude il programma.
    ///
    /// La prima volta si avvisa e si resta dov'era; se succede di nuovo subito (la schermata non
    /// si riesce più a disegnare) si torna alla pagina iniziale con le schermate azzerate; se non
    /// basta ancora il programma si chiude, con il lavoro messo da parte.
    fn frame(&mut self, ctx: &egui::Context) {
        let Err(cause) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.draw(ctx))) else {
            if self.keeper.holding() && self.editor.as_ref().is_none_or(|e| !e.dirty) && self.counter.cart_len() == 0 {
                // salvato, chiuso o concluso adesso
                self.keep_work(true);
            }
            return;
        };
        self.keep_work(true);
        self.faults.retain(|t| t.elapsed().as_secs() < 10);
        self.faults.push(std::time::Instant::now());
        match self.faults.len() {
            1 => self.msgs.info_dialog(
                "Errore imprevisto",
                "L'ultima operazione si è interrotta per un errore del programma. I dati già salvati sono al loro posto: prima di ripeterla, controllare se è stata completata.\n\nL'errore è annotato nel registro degli errori (Strumenti): segnalandolo si aiuta a correggerlo.",
            ),
            2 => {
                self.keeper.set_aside();
                self.drop_editor();
                let sending = self.counter.carry_over();
                self.reset_states();
                self.counter = sending;
                self.nav.clear();
                self.leave = None;
                self.screen = Screen::Home;
                self.msgs.info_dialog("Errore imprevisto", "La schermata non si riusciva più a mostrare: si è tornati alla pagina iniziale. I dati già salvati sono al loro posto; quello che si stava scrivendo è stato messo da parte e si può riprendere.\n\nL'errore è annotato nel registro degli errori (Strumenti): segnalandolo si aiuta a correggerlo.");
            }
            _ => std::panic::resume_unwind(cause),
        }
        ctx.request_repaint();
    }

    fn open_archive(&mut self, path: PathBuf) {
        self.drop_editor();
        self.close_store();
        match Store::open(&path) {
            Ok(s) => {
                let host = config::host();
                // l'accesso si salta solo nelle build di prova (mai con una variabile d'ambiente
                // in una versione distribuita: chiunque potrebbe impostarla)
                self.needs_login = s.has_users().unwrap_or(false) && !(cfg!(feature = "strumenti-prova") && std::env::var_os("OPENFATT_SCREEN").is_some());
                if !self.needs_login {
                    let _ = s.start_session(&host);
                }
                if !s.schema_repairs().is_empty() {
                    self.msgs.warn(format!(
                        "L'archivio conteneva istruzioni SQL che non sono del programma ({}): sono state tolte. Se l'archivio arriva da fuori, controllare i dati.",
                        s.schema_repairs().join(", ")
                    ));
                }
                let foreign = s.set_aside().map(|p| p.display().to_string());
                self.backups.on_archive_open(&s);
                // report programmati arrivati a scadenza
                let (files, errs) = crate::reports::run_scheduled(&s, chrono::Local::now().date_naive());
                if !files.is_empty() {
                    self.msgs.ok(format!("Report programmati preparati: {}", files.len()));
                }
                for e in errs {
                    self.msgs.warn(format!("Report programmato non preparato - {}", e));
                }
                self.store = Some(s);
                self.cfg.touch(&path);
                self.screen = Screen::Home;
                self.session_password = None;
                self.reset_states();
                self.msgs.ok(format!("Archivio aperto: {}", path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()));
                if let Some(kept) = foreign {
                    self.msgs.info_dialog(
                        "Modifiche di un altro archivio messe da parte",
                        format!(
                            "Accanto a questo archivio c'erano le modifiche in sospeso di un altro. Succede se il computer si spegne con il programma aperto, e poi il file viene sostituito con una copia. Unite a questo archivio lo avrebbero rovinato.\n\nL'archivio è aperto così com'è nel file: controllare che ci siano gli ultimi documenti.\n\nNiente è stato eliminato. Le modifiche sono in {}, e servono solo insieme all'archivio da cui vengono: se lo si ha ancora, conservarle.",
                            kept
                        ),
                    );
                }
            }
            Err(e) => self.msgs.err(format!("Impossibile aprire {}: {}", path.display(), e)),
        }
    }

    fn reset_states(&mut self) {
        self.pins.clear();
        self.home = Default::default();
        self.parties = Default::default();
        self.products = Default::default();
        self.pricelists = Default::default();
        self.docs = Default::default();
        self.counter = Default::default();
        self.einv = Default::default();
        self.ledger = Default::default();
        self.bank = Default::default();
        self.vat = Default::default();
        self.stock = Default::default();
        self.inventory = Default::default();
        self.settings = Default::default();
        self.tools = Default::default();
        self.biz = Default::default();
        // messaggi, etichette, schede e ricerche dell'archivio (o dell'utente) di prima
        self.composer.clear();
        self.bulk = Default::default();
        self.labels = Default::default();
        self.cards = Default::default();
        self.search = Default::default();
        self.password_prompt = None;
        self.password_refused = None;
        self.password_to_save = None;
        self.pec_again = None;
        self.pec_queue.clear();
        self.pec_skipped.clear();
        self.badges.invalidate();
    }

    fn password(&self, store: &Store) -> Option<String> {
        if let Some(p) = &self.session_password {
            return Some(p.clone());
        }
        let cfg = services::pec_config(store);
        config::pec_password(&cfg).filter(|p| self.password_refused.as_ref().is_none_or(|(_, bad)| bad != p))
    }

    fn start_pec(&mut self, action: PendingPec) {
        if self.pec_busy.is_some() {
            self.msgs.warn("Un'operazione PEC è già in corso: riprovare quando è finita");
            return;
        }
        self.pec_queue.clear();
        self.pec_skipped.clear();
        self.pec_sent = 0;
        if let (PendingPec::Send(id, false), Some(store)) = (action, &self.store) {
            // di un invio interrotto non si sa se è partito: prima di ripeterlo si chiede
            if store.einvoice(id).is_ok_and(|e| e.unsure) {
                self.pec_again = Some(id);
                return;
            }
        }
        self.run_pec(action);
    }

    /// Fa partire l'invio di una fattura; se non si può, dice quale e perché.
    fn send_invoice(&mut self, cfg: &openfatt_pec::PecConfig, password: &str, id: i64, again: bool) -> Result<(), String> {
        let Some(store) = &self.store else { return Err("nessun archivio aperto".into()) };
        let e = store.einvoice(id).map_err(|e| e.to_string())?;
        let which = format!("{} a {}", e.doc_number, e.party_name);
        if e.is_pa() && !e.is_signed() {
            return Err(format!("{}: le fatture verso la PA vanno firmate digitalmente prima dell'invio (pulsante 'Firma')", which));
        }
        // scritto prima: se il computer si spegne a metà dell'invio resta il dubbio. Intanto può
        // averla inviata un'altra postazione: lo si vede qui
        store.begin_einvoice_sending(id, again).map_err(|x| format!("{}: {}", which, x))?;
        let (name, data) = e.payload();
        let left = match self.pec_queue.len() {
            0 => String::new(),
            1 => " (ne resta un'altra)".to_string(),
            n => format!(" (ne restano altre {})", n),
        };
        self.pec_busy = Some(format!("Invio di {} allo SdI{}...", name, left));
        self.pec_doing = Some((PendingPec::Send(id, again), e.unsure));
        services::spawn_send(cfg.clone(), password.to_string(), id, name.to_string(), data.to_vec(), self.pec_tx.clone());
        Ok(())
    }

    /// Fine degli invii: quante fatture sono partite, e quali no.
    fn pec_finished(&mut self, note: &str) {
        let sent = std::mem::take(&mut self.pec_sent);
        if sent > 0 {
            let what = if sent > 1 { format!("{} fatture inviate allo SdI", sent) } else { note.to_string() };
            self.msgs.ok(format!("{}. Le notifiche SdI arriveranno nella casella PEC.", what));
        }
        self.tell_skipped();
    }

    /// Le fatture di una serie che non si sono potute inviare, con il motivo.
    fn tell_skipped(&mut self) {
        match std::mem::take(&mut self.pec_skipped).as_slice() {
            [] => {}
            [one] => self.msgs.err(format!("Fattura non inviata. {}", one)),
            many => self.msgs.info_dialog(&format!("{} fatture non inviate", many.len()), many.join("\n\n")),
        }
    }

    fn run_pec(&mut self, action: PendingPec) {
        let Some(store) = &self.store else { return };
        if self.pec_busy.is_some() {
            self.msgs.warn("Un'operazione PEC è già in corso");
            return;
        }
        let cfg = services::pec_config(store);
        if let Err(e) = cfg.validate() {
            self.msgs.err(format!("{} (Opzioni > PEC)", e));
            return;
        }
        let Some(pw) = self.password(store) else {
            if let Some(old) = config::server_changed(&cfg.address, &config::pec_server(&cfg)) {
                self.msgs.warn(format!(
                    "I server PEC indicati nell'archivio ({}) non sono quelli con cui è stata salvata la password ({}): la password salvata non viene usata. Inserirla solo se il cambio è voluto.",
                    config::pec_server(&cfg),
                    old
                ));
            }
            self.password_prompt = Some((action, String::new(), true));
            return;
        };
        match action {
            PendingPec::Send(id, again) => {
                let mut next = Some((id, again));
                while let Some((id, again)) = next {
                    match self.send_invoice(&cfg, &pw, id, again) {
                        Ok(()) => return,
                        // le altre della serie partono lo stesso
                        Err(why) => self.pec_skipped.push(why),
                    }
                    next = (!self.pec_queue.is_empty()).then(|| (self.pec_queue.remove(0), false));
                }
                self.pec_finished("Fattura inviata");
            }
            PendingPec::Fetch => {
                let seen = store.mails_seen().unwrap_or_default();
                self.pec_busy = Some("Lettura della casella PEC...".into());
                self.pec_doing = Some((action, false));
                services::spawn_fetch(cfg, pw, services::fetch_window(store, chrono::Local::now().date_naive()), seen, self.pec_tx.clone());
            }
        }
    }

    /// Il server ha accettato la password: se richiesto, ora si memorizza.
    fn password_accepted(&mut self) {
        self.password_refused = None;
        if let (Some(cfg), Some(pw)) = (self.password_to_save.take(), &self.session_password) {
            if let Err(e) = config::save_pec_password(&cfg, pw) {
                self.msgs.warn(format!("Password non memorizzata: {}", e));
            }
        }
    }

    /// Lavoro PEC non riuscito. Se la password è sbagliata la si chiede di nuovo.
    fn pec_failed(&mut self, e: openfatt_pec::PecError, doing: Option<(PendingPec, bool)>) {
        match (e, doing) {
            (openfatt_pec::PecError::Auth(why), Some((action, _))) if !self.needs_login => {
                let used = self.store.as_ref().and_then(|s| self.password(s)).unwrap_or_default();
                self.session_password = None;
                self.password_to_save = None;
                self.password_refused = Some((why, used));
                self.password_prompt = Some((action, String::new(), true));
            }
            (e, _) => {
                let left = std::mem::take(&mut self.pec_queue).len();
                let before = if self.pec_sent > 0 { format!("Dopo {}: ", ui::widgets::count(self.pec_sent, "fattura inviata", "fatture inviate")) } else { String::new() };
                let after = match left {
                    0 => String::new(),
                    1 => ". Un'altra fattura non è stata inviata.".to_string(),
                    n => format!(". Altre {} fatture non sono state inviate.", n),
                };
                self.msgs.err(format!("{}{}{}", before, e, after));
                self.tell_skipped();
            }
        }
    }

    fn poll_pec(&mut self, ctx: &egui::Context) {
        use openfatt_pec::PecError;
        // le fatture della serie che non partono più
        let rest = |queue: &mut Vec<i64>| match std::mem::take(queue).len() {
            0 => String::new(),
            1 => "\n\nL'altra fattura della serie non è stata inviata.".to_string(),
            n => format!("\n\nLe altre {} fatture della serie non sono state inviate.", n),
        };
        while let Ok(r) = self.pec_rx.try_recv() {
            self.pec_busy = None;
            let doing = self.pec_doing.take();
            if matches!(r, PecJobResult::Sent { result: Ok(_) | Err(PecError::Uncertain(_)), .. } | PecJobResult::Fetched(Ok(_))) {
                self.password_accepted();
            }
            let Some(store) = &self.store else { continue };
            match r {
                PecJobResult::Sent { einvoice_id, result } => match result {
                    Ok(note) => {
                        // invio autorizzato quando è partito: si annota anche se nel frattempo
                        // il programma è stato bloccato
                        match store.as_system(|| store.mark_einvoice_sent(einvoice_id, &note)) {
                            Ok(()) => {
                                self.pec_sent += 1;
                                if self.pec_queue.is_empty() {
                                    self.pec_finished(&note);
                                } else if self.needs_login {
                                    let left = std::mem::take(&mut self.pec_queue).len();
                                    self.msgs.info_dialog(
                                        "Invio interrotto",
                                        format!(
                                            "Il programma è stato bloccato mentre inviava una serie di fatture. {}.\n\nLe altre sono ancora fra quelle da inviare: {}.",
                                            match self.pec_sent {
                                                1 => "Una è partita".to_string(),
                                                n => format!("{} sono partite", n),
                                            },
                                            ui::widgets::count(left, "fattura", "fatture")
                                        ),
                                    );
                                    self.pec_finished(&note);
                                } else {
                                    let next = self.pec_queue.remove(0);
                                    self.run_pec(PendingPec::Send(next, false));
                                }
                            }
                            // partita ma non annotata: senza avviso la si invierebbe due volte
                            Err(e) => {
                                self.msgs.info_dialog(
                                    "Fattura partita, ma non annotata",
                                    format!(
                                        "{}, ma non è stato possibile annotarlo nell'archivio ({}).\n\nNON inviarla di nuovo: sceglierla in Fatture elettr. > Fatture inviate e premere \"È partita\".{}",
                                        note,
                                        e,
                                        rest(&mut self.pec_queue)
                                    ),
                                );
                                self.pec_finished(&note);
                            }
                        }
                    }
                    Err(PecError::Uncertain(why)) => {
                        if let Err(e) = store.as_system(|| store.mark_einvoice_unsure(einvoice_id, &format!("Invio interrotto, esito sconosciuto: {}", why))) {
                            self.msgs.err(e.to_string());
                        }
                        let left = rest(&mut self.pec_queue);
                        self.msgs.info_dialog(
                            "Non si sa se la fattura è partita",
                            format!(
                                "Il collegamento con la PEC è caduto mentre la fattura partiva ({}).\n\nPremere \"Ricevi dalla PEC\" fra qualche minuto: se è partita, le ricevute del gestore lo confermano e la fattura risulta inviata. Se non arriva niente, inviarla di nuovo: se lo SdI l'aveva già ricevuta scarta la seconda copia, senza conseguenze.{}",
                                why,
                                left
                            ),
                        );
                        self.tell_skipped();
                    }
                    Err(e) => {
                        // non è partito niente: resta solo il dubbio che c'era già prima
                        let _ = store.as_system(|| match doing {
                            Some((_, true)) => store.einvoice_retry_failed(einvoice_id, &e.to_string()),
                            _ => store.mark_einvoice_not_sent(einvoice_id, &e.to_string()),
                        });
                        self.pec_failed(e, doing);
                    }
                },
                PecJobResult::Fetched(result) => match result {
                    Ok(msgs) => {
                        // lettura autorizzata quando è partita: le notifiche si acquisiscono
                        // anche se nel frattempo il programma è stato bloccato
                        let sum = store.as_system(|| services::process_inbound(store, msgs));
                        match sum.attention() {
                            Some(d) => {
                                self.msgs.warn(sum.text());
                                self.msgs.info_dialog(&d.0, d.1);
                            }
                            None if sum.clean() => self.msgs.ok(sum.text()),
                            None => self.msgs.err(sum.text()),
                        }
                    }
                    Err(e) => self.pec_failed(e, doing),
                },
                PecJobResult::Tested(result) => match result {
                    Ok(s) => self.msgs.ok(s),
                    Err(e) => self.msgs.err(e),
                },
            }
            // le ricevute appena lette possono avere tolto il dubbio
            if let (Some(id), Some(store)) = (self.pec_again, &self.store) {
                if !store.einvoice(id).is_ok_and(|e| e.unsure && e.status == openfatt_store::EInvoiceStatus::ToSend) {
                    self.pec_again = None;
                }
            }
            ctx.request_repaint();
        }
        if self.pec_busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    fn handle_nav(&mut self) {
        if self.nav.is_empty() {
            return;
        }
        for _ in 0..3 {
            if self.nav.is_empty() {
                break;
            }
            self.handle_nav_once();
        }
        self.badges.invalidate();
    }

    /// L'utente collegato può fare questa operazione? Se no, lo dice e restituisce false.
    /// (L'archivio ricontrolla comunque ogni modifica: qui si evita di aprire finestre inutili.)
    fn allowed(&mut self, area: openfatt_store::Area, write: bool) -> bool {
        let Some(u) = &self.user else { return true };
        let ok = if write { u.can_write(area) } else { u.can_read(area) };
        if !ok {
            self.msgs.err(format!("L'utente {} non ha il permesso{}: {}", u.username, if write { " di modifica" } else { "" }, area.label()));
        }
        ok
    }

    /// Blocca il programma: lavoro aperto intatto, ma serve di nuovo l'accesso.
    fn lock(&mut self, reason: &str) {
        let Some(store) = &self.store else { return };
        if self.needs_login || !store.has_users().unwrap_or(false) {
            return;
        }
        let things = self.unsaved(true);
        self.locked_from = self.user.take().map(|u| u.username);
        if let Some(store) = &self.store {
            store.logout();
        }
        self.session_password = None;
        // se accede un altro utente si riparte da zero: prima si dice cosa andrebbe perso
        let reason = match &self.locked_from {
            Some(u) if !things.is_empty() => format!("{}.\n{} ha lasciato modifiche non salvate: accedendo con un altro utente andranno perse.", reason, u),
            _ => reason.to_string(),
        };
        self.login = (self.locked_from.clone().unwrap_or_default(), String::new(), reason);
        self.needs_login = true;
    }

    fn handle_nav_once(&mut self) {
        use openfatt_store::Area;
        let mut navs = std::mem::take(&mut self.nav).into_iter();
        while let Some(n) = navs.next() {
            // permessi delle vie d'ingresso che non passano da una schermata
            let need = match &n {
                Nav::NewDocument(k) | Nav::NewDocumentFor(k, _) => Some((ui::kind_area(*k), true)),
                Nav::EditDocument(d) => Some((ui::kind_area(d.kind), true)),
                Nav::PecSend(_) | Nav::PecSendMany(_) | Nav::PecFetch => Some((Area::EInvoice, true)),
                Nav::PecTest(..) | Nav::MailTest(..) => Some((Area::Settings, true)),
                Nav::PayDue(_) | Nav::DocumentPayment(..) | Nav::EditorPayment(_) => Some((Area::Accounting, true)),
                _ => None,
            };
            if let Some((area, write)) = need {
                if !self.allowed(area, write) {
                    continue;
                }
            }
            if changes_archive(&n) {
                // l'esito di un invio va scritto nell'archivio da cui è partito
                if let Some(job) = self.busy_job() {
                    self.msgs.warn(format!("Prima di cambiare archivio attendere la fine del lavoro in corso: {}", job.trim_end_matches('.')));
                    continue;
                }
            }
            let dirty = self.editor.as_ref().filter(|e| e.dirty).map(|e| e.doc.id);
            // il documento chiesto è già aperto, con modifiche: si torna lì senza rileggerlo
            match (&n, dirty) {
                (Nav::OpenDocument(id), Some(d)) if *id != 0 && *id == d => {
                    self.screen = Screen::Editor;
                    continue;
                }
                (Nav::DocumentPayment(id, full), Some(d)) if *id != 0 && *id == d => {
                    self.screen = Screen::Editor;
                    self.nav.push(Nav::EditorPayment(*full));
                    continue;
                }
                _ => {}
            }
            let drops_editor = match &n {
                Nav::OpenDocument(_) | Nav::NewDocument(_) | Nav::NewDocumentFor(..) | Nav::EditDocument(_) | Nav::DocumentPayment(..) | Nav::CloseEditor => true,
                Nav::Go(s) => *s != Screen::Editor && self.screen == Screen::Editor,
                _ => false,
            };
            if drops_editor && dirty.is_some() || changes_archive(&n) && !self.unsaved(true).is_empty() {
                self.leave = Some(Leave::Nav(std::iter::once(n).chain(navs).collect()));
                return;
            }
            match n {
                Nav::Lock => self.lock("Programma bloccato: accedere di nuovo"),
                Nav::Go(s) => {
                    // il cestino mostra a ognuno solo le cose delle sue aree
                    if let Some(u) = self.user.as_ref().filter(|_| s != Screen::Extra(ui::business::Extra::Trash)) {
                        let area = ui::screen_area(s);
                        if !u.can_read(area) {
                            self.msgs.err(format!("L'utente {} non ha accesso a: {}", u.username, area.label()));
                            continue;
                        }
                    }
                    if s != self.screen {
                        match s {
                            Screen::Parties(_) => self.parties.rearm_pins(),
                            Screen::Products => self.products.rearm_pins(),
                            _ => {}
                        }
                        // le modifiche restano nella scheda, ma non valgono finché non si salvano
                        let tabs = self.settings.unsaved();
                        if self.screen == Screen::Settings && !tabs.is_empty() {
                            self.msgs.warn(format!("Modifiche non ancora salvate nelle opzioni ({}): valgono solo dopo averle salvate", tabs.join(", ")));
                        }
                    }
                    self.screen = s;
                }
                Nav::OpenDocument(id) => {
                    if let Some(store) = &self.store {
                        match store.document(id) {
                            Ok(d) => {
                                let area = ui::kind_area(d.kind);
                                if let Some(u) = &self.user {
                                    if !u.can_read(area) {
                                        self.msgs.err(format!("L'utente {} non ha accesso a: {}", u.username, area.label()));
                                        continue;
                                    }
                                }
                                if let Some(e) = &self.editor {
                                    let _ = store.release_lock("document", e.doc.id);
                                }
                                let mut ed = ui::editor::Editor::new(store, d);
                                if let Some(u) = &self.user {
                                    if !u.can_write(area) {
                                        ed.set_readonly("permessi di sola lettura");
                                    }
                                    ed.can_pay = u.can_write(openfatt_store::Area::Accounting);
                                }
                                match store.acquire_lock("document", id) {
                                    Ok(Some(who)) => ed.set_readonly(&format!("aperto in modifica da {}", who)),
                                    Ok(None) => {}
                                    Err(e) => self.msgs.err(e.to_string()),
                                }
                                self.msgs.pin("document", id, ed.doc.title());
                                self.editor = Some(ed);
                                self.screen = Screen::Editor;
                            }
                            Err(e) => self.msgs.err(e.to_string()),
                        }
                    }
                }
                Nav::NewDocument(kind) => {
                    self.drop_editor();
                    if let Some(store) = &self.store {
                        self.editor = Some(ui::editor::Editor::new(store, openfatt_core::model::Document::new(kind)));
                        self.screen = Screen::Editor;
                    }
                }
                Nav::NewDocumentFor(kind, party) => {
                    self.drop_editor();
                    if let Some(store) = &self.store {
                        let mut ed = ui::editor::Editor::new(store, openfatt_core::model::Document::new(kind));
                        match store.party(party) {
                            Ok(Some(p)) => ed.start_for(store, &mut self.msgs, p),
                            Ok(None) => self.msgs.err("Scheda non trovata: scegliere il cliente o il fornitore nel documento"),
                            Err(e) => self.msgs.err(e.to_string()),
                        }
                        self.editor = Some(ed);
                        self.screen = Screen::Editor;
                    }
                }
                Nav::EditDocument(d) => {
                    self.drop_editor();
                    if let Some(store) = &self.store {
                        self.editor = Some(ui::editor::Editor::new(store, d));
                        self.screen = Screen::Editor;
                    }
                }
                Nav::CloseEditor => {
                    let back = self.editor.as_ref().map(|e| e.back_screen()).unwrap_or(Screen::Home);
                    self.drop_editor();
                    self.screen = back;
                    self.docs.dirty = true;
                }
                Nav::PecSend(id) => self.start_pec(PendingPec::Send(id, false)),
                Nav::PecSendMany(mut ids) => {
                    if self.pec_busy.is_some() {
                        self.msgs.warn("Un'operazione PEC è già in corso: riprovare quando è finita");
                    } else if !ids.is_empty() {
                        let first = ids.remove(0);
                        self.pec_queue = ids;
                        self.pec_skipped.clear();
                        self.pec_sent = 0;
                        self.run_pec(PendingPec::Send(first, false));
                    }
                }
                Nav::PecFetch => self.start_pec(PendingPec::Fetch),
                Nav::PecTest(cfg, pw) => {
                    if self.pec_busy.is_some() {
                        self.msgs.warn("Un'operazione PEC è già in corso: riprovare quando è finita");
                    } else {
                        self.pec_busy = Some("Verifica della connessione PEC...".into());
                        services::spawn_test(cfg, pw, self.pec_tx.clone());
                    }
                }
                Nav::OpenArchive(p) => self.open_archive(p),
                Nav::RestoreCopy(p, opened) => self.backup_ui.restore_copy(p, opened),
                Nav::NewArchive(p) => {
                    if p.exists() {
                        self.msgs.err(format!("Il file {} esiste già", p.display()));
                    } else {
                        self.open_archive(p);
                        if let Some(s) = &self.store {
                            crate::printing::set_up_new_archive(s);
                        }
                    }
                }
                Nav::CloseArchive => {
                    self.drop_editor();
                    self.close_store();
                    self.cfg.last = None;
                    self.cfg.save();
                }
                Nav::Refresh => {
                    // la vendita in corso (e lo scontrino in invio) non dipende dai dati riletti
                    let counter = std::mem::take(&mut self.counter);
                    self.reset_states();
                    self.counter = counter;
                }
                Nav::FindParty(role, id, name) => {
                    if let Some(store) = &self.store {
                        self.parties.focus(&mut Ctx { store, msgs: &mut self.msgs, nav: &mut self.nav }, id, &name);
                    }
                    self.nav.push(Nav::Go(Screen::Parties(role)));
                }
                Nav::EInvoice(id) => {
                    if let Some(e) = self.store.as_ref().and_then(|s| s.einvoice(id).ok()) {
                        self.einv = ui::einvoices::State::only(&e);
                        self.nav.push(Nav::Go(if e.direction == openfatt_store::Direction::Out { Screen::EInvoicesOut } else { Screen::EInvoicesIn }));
                    }
                }
                Nav::FindProduct(id, code) => {
                    if let Some(store) = &self.store {
                        self.products.focus(&mut Ctx { store, msgs: &mut self.msgs, nav: &mut self.nav }, id, &code);
                    }
                    self.nav.push(Nav::Go(Screen::Products));
                }
                Nav::CounterTab(tab) => {
                    self.counter.show_tab(tab);
                    self.nav.push(Nav::Go(Screen::Counter));
                }
                Nav::Mail(list) => {
                    if list.is_empty() {
                        self.msgs.warn("Nessun messaggio da preparare");
                    } else {
                        self.composer.open(list);
                    }
                }
                Nav::MailTest(acc, pw) => {
                    self.msgs.ok(format!("Verifica di {} in corso...", acc.host));
                    mailer::spawn_test(acc, pw, self.mail_tx.clone());
                }
                Nav::ImportInvoices(files) => {
                    if let Some(store) = &self.store {
                        self.bulk.open(store, &mut self.msgs, files);
                    }
                }
                Nav::DeferredInvoicing => {
                    self.docs.deferred = Some(ui::deferred::Window::new(None));
                    self.nav.push(Nav::Go(Screen::Documents(ui::DocGroup::DeliveryNotes)));
                }
                Nav::Appearance => self.appearance.open = true,
                Nav::Motion(on) => {
                    self.cfg.still = !on;
                    self.cfg.save();
                }
                Nav::Look(look) => {
                    self.cfg.look = look;
                    self.cfg.save();
                }
                Nav::BankSettings => {
                    self.settings.open_tab("Banca");
                    self.nav.push(Nav::Go(Screen::Settings));
                }
                Nav::Labels(list) => {
                    if list.is_empty() {
                        self.msgs.warn("Nessuna etichetta da stampare");
                    } else if let Some(store) = &self.store {
                        self.labels.open(store, list);
                    }
                }
                Nav::PrintSettings => {
                    self.settings.open_tab("Stampe");
                    self.nav.push(Nav::Go(Screen::Settings));
                }
                Nav::VatTab(t) => {
                    self.vat = ui::vat::State::on_tab(t);
                    self.nav.push(Nav::Go(Screen::Vat));
                }
                Nav::SettingsTab(name) => {
                    self.settings.open_tab(name);
                    self.nav.push(Nav::Go(Screen::Settings));
                }
                Nav::Appointment(item) => {
                    self.biz.agenda.open(item);
                    self.nav.push(Nav::Go(Screen::Extra(ui::business::Extra::Agenda)));
                }
                Nav::StatsTab(t) => {
                    self.biz.stats = ui::stats::State::on_tab(t);
                    self.nav.push(Nav::Go(Screen::Extra(ui::business::Extra::Stats)));
                }
                Nav::Shortcuts => self.shortcuts = !self.shortcuts,
                Nav::F24(year, month) => {
                    if let Some(store) = &self.store {
                        self.ledger.acc = ui::accounting::State::with_f24(store, year, month);
                    }
                    self.nav.push(Nav::Go(Screen::Cash));
                }
                Nav::BankTab(t) => {
                    self.bank = ui::bank::State::on_tab(t);
                    self.nav.push(Nav::Go(Screen::Bank));
                }
                Nav::MailSettings => {
                    self.settings.open_tab("Email");
                    self.nav.push(Nav::Go(Screen::Settings));
                }
                Nav::Reminders => {
                    self.ledger.show_reminders();
                    self.nav.push(Nav::Go(Screen::Dues));
                }
                Nav::Payments(v) => {
                    self.ledger.show_view(v);
                    self.nav.push(Nav::Go(Screen::Dues));
                }
                Nav::DocumentPayment(id, full) => {
                    self.nav.push(Nav::OpenDocument(id));
                    self.nav.push(Nav::EditorPayment(full));
                }
                Nav::EditorInclude => {
                    if let Some(e) = &mut self.editor {
                        e.tools.include = Some(Default::default());
                    }
                }
                Nav::EditorDownPayment => {
                    if let Some(e) = &mut self.editor {
                        e.tools.down_payment = Some(("30".into(), true));
                    }
                }
                Nav::EditorPayment(full) => {
                    if let (Some(store), Some(e)) = (&self.store, &mut self.editor) {
                        e.start_payment(store, &mut self.msgs, full);
                    }
                }
                Nav::PayDue(id) => {
                    if let Some(store) = &self.store {
                        self.ledger.pay_due(store, id);
                    }
                    self.nav.push(Nav::Go(Screen::Dues));
                }
            }
        }
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        // a finestra bassa, o con molti archivi recenti, si scorre
        let top = (ui.available_height() * 0.07).clamp(4.0, 48.0);
        egui::ScrollArea::vertical().id_salt("welcome").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(top);
            self.welcome_cards(ui);
        });
    }

    fn welcome_cards(&mut self, ui: &mut egui::Ui) {
        let w = ui.available_width().min(920.0);
        let pad = ((ui.available_width() - w) / 2.0).max(0.0);
        ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    theme::mark(ui, 40.0);
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(theme::bold("openFatt").size(28.0));
                        ui.label(theme::muted("Fatturazione, fatture elettroniche, magazzino e vendita al banco. Software libero.").size(15.0));
                        if ui.add(egui::Label::new(egui::RichText::new(format!("{}  Sostieni lo sviluppo su Ko-fi", theme::icon::HEART)).size(13.0).color(egui::Color32::from_rgb(0xd9, 0x3f, 0x5c))).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(services::KOFI_URL).clicked() {
                            services::open_kofi();
                        }
                    });
                });
                ui.add_space(28.0);
                theme::columns(ui, 2, |cols| {
                    let ui = &mut cols[0];
                    theme::card(ui, "Nuovo archivio", |_| {}, |ui| {
                        ui.set_min_height(240.0);
                        ui.label(theme::muted("Ogni azienda ha il proprio file di archivio."));
                        ui.add_space(8.0);
                        ui.label(theme::medium("Nome dell'azienda").size(13.0));
                        ui.add(egui::TextEdit::singleline(&mut self.new_archive_name).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 8)));
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            if theme::primary(ui, icon::PLUS, "Crea in Documenti").clicked() {
                                let safe: String = self.new_archive_name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
                                let p = config::documents_dir().join(format!("{}.gadb", safe.trim()));
                                self.nav.push(Nav::NewArchive(p));
                            }
                            if theme::button(ui, icon::FOLDER_SIMPLE_PLUS, "Scegli cartella...").clicked() {
                                if let Some(p) = rfd::FileDialog::new().add_filter("Archivio openFatt", &["gadb"]).set_file_name(format!("{}.gadb", self.new_archive_name)).save_file() {
                                    self.nav.push(Nav::NewArchive(p));
                                }
                            }
                        });
                        ui.add_space(14.0);
                        theme::rule(ui);
                        ui.add_space(10.0);
                        if theme::ghost(ui, true, icon::FLASK, "Prova con dati dimostrativi").on_hover_text("Crea un archivio di prova con clienti, articoli e documenti di esempio").clicked() {
                            let p = config::documents_dir().join(format!("Demo {}.gadb", chrono::Local::now().format("%Y%m%d-%H%M%S")));
                            match Store::open(&p).and_then(|s| crate::demo::populate(&s).map(|_| s)) {
                                Ok(_) => self.nav.push(Nav::OpenArchive(p)),
                                Err(e) => self.msgs.err(e.to_string()),
                            }
                        }
                    });
                    let ui = &mut cols[1];
                    theme::card(ui, "Apri archivio", |_| {}, |ui| {
                        ui.set_min_height(240.0);
                        ui.horizontal_wrapped(|ui| {
                            if theme::button(ui, icon::FOLDER_OPEN, "Apri un file...").clicked() {
                                if let Some(p) = rfd::FileDialog::new().add_filter("Archivio openFatt", &["gadb", "enc"]).pick_file() {
                                    self.nav.push(ui::backup::opening(p));
                                }
                            }
                            if theme::button(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Ripristina una copia...").on_hover_text("Da una copia di sicurezza, anche cifrata. Crea un archivio nuovo, e la copia resta com'è").clicked() {
                                if let Some(p) = ui::backup::pick_copy() {
                                    self.nav.push(Nav::RestoreCopy(p, false));
                                }
                            }
                        });
                        ui.add_space(12.0);
                        ui.label(theme::muted("Recenti").size(13.0));
                        if self.cfg.recent.is_empty() {
                            ui.label(theme::muted("Nessun archivio aperto di recente."));
                        }
                        for r in self.cfg.recent.clone() {
                            let exists = r.exists();
                            let name = r.file_stem().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                            let folder = r.parent().map(|p| p.display().to_string()).unwrap_or_default();
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                if ui.add_enabled(exists, egui::Button::new(theme::medium(format!("{}  {}", icon::DATABASE, name))).frame(false).truncate()).clicked() {
                                    self.nav.push(Nav::OpenArchive(r.clone()));
                                }
                                ui.add(egui::Label::new(theme::muted(&folder).size(12.0)).truncate()).on_hover_text(&folder);
                            });
                        }
                    });
                });
            });
        });
    }
}

impl eframe::App for OpenFattApp {
    /// Collaudo dell'interfaccia: clic simulati letti da OPENFATT_CLICKS ("x,y;x,y", in punti).
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if !self.scripted.ready() {
            return;
        }
        if let Some(ev) = self.scripted.next_events() {
            raw.events.extend(ev);
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            ui::dark::close(gl);
        }
        if let (Some(store), Some(e)) = (&self.store, &self.editor) {
            let _ = store.release_lock("document", e.doc.id);
        }
        self.close_store();
        if let Some(installer) = self.update_after_exit.take() {
            if let Err(e) = crate::updates::launch_installer(&installer) {
                eprintln!("{}", e);
            }
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ui::dark::sync(ctx, self.cfg.look);
        self.frame(ctx);
        ui::dark::paint(ctx);
    }
}

impl OpenFattApp {
    /// Un fotogramma dell'intero programma (separato da `update` per poterlo provare senza finestra).
    fn draw(&mut self, ctx: &egui::Context) {
        let _profile = crate::profile::Frame::start(format!("{:?}", self.screen));
        // le finestre di dialogo si adattano alla dimensione della finestra del programma
        theme::set_screen(ctx.screen_rect().size());
        ui::widgets::choose_on_tab(ctx);
        theme::set_motion(!self.cfg.still && !cfg!(feature = "strumenti-prova") && !crate::profile::active());
        if crate::profile::active() {
            ctx.request_repaint();
        }
        if self.scripted.pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        restore_window(ctx);
        self.closing_flow(ctx);
        let asking = self.leave.is_some();
        self.updates.poll();
        if self.store.is_some() && !self.needs_login {
            self.backups.tick(&mut self.msgs);
            ctx.request_repaint_after(std::time::Duration::from_secs(if self.backups.running() { 1 } else { 30 }));
        }
        self.keep_work(false);
        if (self.editor.as_ref().is_some_and(|e| e.dirty) || self.counter.cart_len() > 0) && self.last_input.elapsed() < recovery::EVERY * 2 {
            // le ultime lettere scritte si mettono da parte anche se poi non succede più niente
            ctx.request_repaint_after(recovery::EVERY);
        }
        self.poll_pec(ctx);
        // l'esito del registratore si raccoglie da qualunque schermata
        if let Some(store) = &self.store {
            ui::counter::poll_emission(ctx, &mut Ctx { store, msgs: &mut self.msgs, nav: &mut self.nav }, &mut self.counter);
        }
        while let Ok(r) = self.mail_rx.try_recv() {
            if let Some(store) = &self.store {
                self.composer.on_result(store, &mut self.msgs, r);
                self.badges.invalidate();
            }
            ctx.request_repaint();
        }
        if self.composer.in_flight > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }

        let bar = |fill| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(20, 0));
        let pec_ok = self.store.as_ref().map(|s| services::pec_config(s).validate().is_ok()).unwrap_or(false);
        egui::TopBottomPanel::bottom("status").exact_height(30.0).frame(bar(theme::SURFACE)).show(ctx, |ui| {
            let busy = self.pec_busy.clone().or_else(|| self.composer.busy_text());
            let summary = self.store.as_ref().map(|_| self.backups.summary());
            let msg = self.msgs.current();
            ui::shell::status_bar(ui, self.store.as_ref(), busy.as_deref(), pec_ok, summary, msg, &mut self.nav);
        });

        // segnale di presenza della postazione
        if self.heartbeat.elapsed().as_secs() >= 60 {
            self.heartbeat = std::time::Instant::now();
            if let Some(s) = &self.store {
                let _ = s.heartbeat();
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(60));
        // blocco dopo inattività (minuti scelti su questo computer, 0 = mai)
        // (prima si guarda quanto è durata l'inattività, poi si contano gli eventi di adesso:
        // riaprendo la finestra dopo ore arrivano subito eventi che azzererebbero il conto)
        let minutes = crate::postazione::lock_minutes();
        if minutes > 0 && self.user.is_some() && !self.needs_login && self.last_input.elapsed().as_secs() >= minutes as u64 * 60 {
            self.lock(&format!("Programma bloccato dopo {} di inattività", ui::widgets::count(minutes as usize, "minuto", "minuti")));
        }
        // (un'importazione o una serie di invii non si ferma a metà perché nessuno tocca il mouse)
        if ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving()) || self.bulk.busy() || self.pec_busy.is_some() {
            self.last_input = std::time::Instant::now();
        }
        if self.needs_login {
            if let Some(store) = &self.store {
                let (n, p, e) = &mut self.login;
                if let Some(u) = ui::users::login_window(ctx, store, n, p, e) {
                    let host = config::host();
                    let same = self.locked_from.take().is_some_and(|prev| prev.eq_ignore_ascii_case(&u.username));
                    if !same {
                        // un altro utente: niente documenti o scontrini lasciati a metà dal
                        // precedente (la finestra di accesso lo ha avvisato)
                        if let Some(e) = &self.editor {
                            let _ = store.release_lock("document", e.doc.id);
                        }
                        self.editor = None;
                        self.screen = Screen::Home;
                        let _ = store.start_session(&host);
                    }
                    self.msgs.ok(format!("Benvenuto, {}", if u.full_name.is_empty() { u.username.clone() } else { u.full_name.clone() }));
                    self.user = Some(u);
                    self.needs_login = false;
                    self.last_input = std::time::Instant::now();
                    if !same {
                        // lo scontrino in invio al registratore resta seguito: altrimenti la
                        // vendita resterebbe "da emettere" e si potrebbe emettere due volte
                        let carry = self.counter.carry_over();
                        self.reset_states();
                        self.counter = carry;
                    }
                }
                return;
            }
        }
        // colori e barra scelti dall'utente collegato
        self.appearance.sync(ctx, self.store.as_ref().filter(|_| !self.needs_login));
        if self.store.is_none() {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::GROUND).inner_margin(24)).show(ctx, |ui| self.welcome(ui));
        } else {
            let store = self.store.as_ref().unwrap();
            self.badges.refresh(store);
            let editor = self.editor.as_ref().map(|e| (format!("{} {}", e.doc.kind.label(), e.doc.number_label()), e.dirty, e.doc.kind));
            // colori della sezione corrente (barra del titolo, pulsanti, selezioni)
            theme::set_section(ctx, ui::shell::section_of(self.screen, self.editor.as_ref().map(|e| e.doc.kind)));
            let dock = self.appearance.prefs.visible_dock();
            egui::TopBottomPanel::top("toolbar").exact_height(62.0).frame(egui::Frame::new().fill(theme::SURFACE).inner_margin(egui::Margin::symmetric(6, 0))).show(ctx, |ui| {
                ui::shell::tool_bar(ui, store, &self.cfg.recent, &mut self.search, self.pec_busy.is_some(), self.screen, editor, &self.badges, &dock, &mut self.nav);
            });
            let can_update = self.user.as_ref().is_none_or(|u| u.can_write(openfatt_store::Area::Settings));
            match self.updates.banner(ctx, can_update) {
                Some(crate::updates::Action::Download) => self.updates.download(ctx),
                Some(crate::updates::Action::Install) => self.install_update(ctx),
                Some(crate::updates::Action::OpenPage) => self.updates.open_page(),
                Some(crate::updates::Action::Hide) => self.updates.hide(),
                None => {}
            }
            if let Some(msg) = self.backups.banner() {
                let mut hide = false;
                egui::TopBottomPanel::top("backup_banner").frame(egui::Frame::new().fill(egui::Color32::from_rgb(0xff, 0xf1, 0xd6)).inner_margin(egui::Margin::symmetric(12, 5))).show(ctx, |ui| {
                    // a finestra stretta il testo va a capo e i pulsanti scendono sotto
                    let mut go = false;
                    theme::split_row(
                        ui,
                        "backup_banner",
                        |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(format!("{}  {}", theme::icon::WARNING, msg)).color(theme::WARNING)).wrap());
                        },
                        |ui| {
                            if theme::ghost(ui, true, theme::icon::ARROW_RIGHT, "Copie di sicurezza").clicked() {
                                go = true;
                            }
                            if theme::ghost(ui, true, "", "Più tardi").clicked() {
                                hide = true;
                            }
                        },
                    );
                    if go {
                        self.nav.push(Nav::Go(Screen::Backup));
                    }
                });
                if hide {
                    self.backups.banner_hidden = true;
                }
            }
            let shown = (self.screen, self.editor.as_ref().map(|e| e.doc.id));
            let now = ctx.input(|i| i.time);
            if self.shown.0 != shown {
                self.shown = (shown, now);
            }
            egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::ground())).show(ctx, |ui| {
                let dur = theme::anim(0.26) as f64;
                let t = if dur > 0.0 { ((now - self.shown.1) / dur).min(1.0) as f32 } else { 1.0 };
                let e = theme::ease_out(t);
                let mut rect = ui.max_rect();
                if t < 1.0 {
                    ui.ctx().request_repaint();
                    ui.multiply_opacity(0.15 + 0.85 * e);
                    rect = rect.translate(egui::vec2(0.0, (1.0 - e) * 16.0));
                }
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()), |ui| {
                let store = self.store.as_ref().unwrap();
                let mut cx = Ctx { store, msgs: &mut self.msgs, nav: &mut self.nav };
                // la schermata scorre (anche in orizzontale) se non entra nella finestra: con lo
                // schermo piccolo o la finestra stretta nulla resta tagliato fuori. Dentro l'area
                // lo spazio disponibile resta quello visibile, quindi gli elenchi lo riempiono
                // come prima; i margini stanno dentro l'area perché la barra del titolo li usa
                let scrolled = egui::ScrollArea::both().id_salt(("schermata", format!("{:?}", self.screen))).auto_shrink([false, false]).drag_to_scroll(false).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 8, top: 8, bottom: 6 }).show(ui, |ui| {
                #[cfg(test)]
                tests_ripresa::fail_on(self.screen);
                match self.screen {
                    Screen::Home => ui::home::show(ui, &mut cx, &mut self.home),
                    Screen::Parties(role) => ui::parties::show(ui, &mut cx, &mut self.parties, role),
                    Screen::Products => ui::products::show(ui, &mut cx, &mut self.products),
                    Screen::PriceLists => ui::pricelists::show(ui, &mut cx, &mut self.pricelists),
                    Screen::Documents(g) => {
                        self.docs.can_write = self.user.as_ref().is_none_or(|u| u.can_write(ui::screen_area(Screen::Documents(g))));
                        ui::documents::show(ui, &mut cx, &mut self.docs, g)
                    }
                    Screen::Counter => ui::counter::show(ui, &mut cx, &mut self.counter),
                    Screen::Editor => match &mut self.editor {
                        Some(e) => e.show(ui, &mut cx),
                        None => {
                            cx.nav.push(Nav::Go(Screen::Home));
                        }
                    },
                    Screen::EInvoicesOut => ui::einvoices::show(ui, &mut cx, &mut self.einv, openfatt_store::Direction::Out),
                    Screen::EInvoicesIn => ui::einvoices::show(ui, &mut cx, &mut self.einv, openfatt_store::Direction::In),
                    Screen::Dues => ui::ledger::show_dues(ui, &mut cx, &mut self.ledger),
                    Screen::Cash => ui::ledger::show_cash(ui, &mut cx, &mut self.ledger),
                    Screen::Bank => ui::bank::show(ui, &mut cx, &mut self.bank),
                    Screen::Vat => ui::vat::show(ui, &mut cx, &mut self.vat),
                    Screen::Stock => ui::stock::show(ui, &mut cx, &mut self.stock),
                    Screen::Inventory => ui::inventory::show(ui, &mut cx, &mut self.inventory),
                    Screen::Settings => ui::settings::show(ui, &mut cx, &mut self.settings),
                    Screen::Tools => ui::tools::show(ui, &mut cx, &mut self.tools),
                    Screen::Backup => ui::backup::show(ui, &mut cx, &mut self.backup_ui, &mut self.backups),
                    Screen::Extra(x) => {
                        if x == ui::business::Extra::Checkup {
                            self.biz.checkup.backup = Some(self.backups.summary());
                        }
                        ui::business::show(ui, &mut cx, &mut self.biz, x)
                    }
                }
                });
                });
                self.screen_overflow = (scrolled.content_size - scrolled.inner_rect.size()).max(egui::Vec2::ZERO);
                #[cfg(test)]
                {
                    self.screen_area = Some((scrolled.id, scrolled.inner_rect));
                }
                let can_view = self.user.as_ref().is_none_or(|u| u.can_read(openfatt_store::Area::Registry));
                let can_edit_stock = self.user.as_ref().is_none_or(|u| u.can_write(openfatt_store::Area::Stock));
                self.cards.show(ui.ctx(), &mut cx, can_view, can_edit_stock);
                ui::appearance::window(ui.ctx(), &mut cx, &mut self.appearance);
                });
            });
        }

        // richiesta password PEC
        let mut submit = None;
        let mut cancel = false;
        if let Some((_, pw, remember)) = &mut self.password_prompt {
            crate::ui::theme::window("Password PEC").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                if let Some(store) = &self.store {
                    let c = services::pec_config(store);
                    ui.label(format!("Inserire la password della casella PEC {}.", c.address));
                    ui.label(egui::RichText::new(format!("Verrà mandata solo ai server {} (lettura) e {} (invio). Se non sono quelli del proprio gestore PEC, annullare e controllare Opzioni > PEC.", c.imap_host.trim(), c.smtp_host.trim())).small().color(theme::MUTED));
                } else {
                    ui.label("Inserire la password della casella PEC:");
                }
                if let Some((why, _)) = &self.password_refused {
                    ui.add(egui::Label::new(egui::RichText::new(format!("{}  La password usata finora non è stata accettata dal server ({}).", theme::icon::WARNING_CIRCLE, ui::widgets::truncate(why, 120))).color(theme::NEGATIVE)).wrap());
                }
                ui.add_space(4.0);
                let r = ui.add(egui::TextEdit::singleline(pw).password(true).desired_width(260.0));
                if pw.is_empty() && ui.ctx().memory(|m| m.focused()).is_none() {
                    r.request_focus();
                }
                ui.checkbox(remember, "Ricorda nel Gestore credenziali di Windows");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if theme::primary_enabled(ui, !pw.is_empty(), theme::icon::CHECK, "Continua").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        submit = Some((pw.clone(), *remember));
                    }
                    if theme::button(ui, theme::icon::X, "Annulla").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        cancel = true;
                    }
                });
            });
        }
        if cancel {
            self.password_prompt = None;
            // le fatture della serie partite, o scartate, prima della domanda
            self.pec_queue.clear();
            self.pec_finished("Fattura inviata");
        }
        if let Some((pw, remember)) = submit {
            if let Some((action, _, _)) = self.password_prompt.take() {
                if !pw.is_empty() {
                    // si memorizza solo quando il server l'ha accettata
                    self.password_to_save = self.store.as_ref().filter(|_| remember).map(services::pec_config);
                    self.session_password = Some(pw);
                    self.run_pec(action);
                }
            }
        }
        if let Some(id) = self.pec_again {
            let text = "L'ultimo invio di questa fattura si è interrotto e non si sa se è partita. Prima conviene premere \"Ricevi dalla PEC\": le ricevute del gestore lo dicono.\n\nInviarla comunque di nuovo? Se lo SdI l'aveva già ricevuta scarta la seconda copia, senza conseguenze.";
            if let Some(yes) = ui::widgets::confirm(ctx, "Invio da verificare", text) {
                self.pec_again = None;
                if yes {
                    self.start_pec(PendingPec::Send(id, true));
                }
            }
        }

        if let Some(store) = &self.store {
            self.composer.show(ctx, store, &mut self.msgs, &self.mail_tx);
            self.labels.show(ctx, &mut self.msgs);
            if self.bulk.show(ctx, store).is_some_and(|r| r.added() > 0) {
                // possono essere di anni passati: altrimenti il filtro le nasconde
                self.einv.every_year();
                self.badges.invalidate();
            }
        }
        self.dropped_files(ctx);
        ui::backup::restore_windows(ctx, &mut self.nav, &mut self.backup_ui);
        self.handle_nav();
        self.msgs.show(ctx);
        let pins = std::mem::take(&mut self.msgs.pins);
        if let Some(store) = self.store.as_ref().filter(|_| !self.needs_login) {
            self.pins.push(pins);
            self.pins.show(ctx, store, &mut self.msgs);
        }
        self.recovered_window(ctx);
        // l'invito alla donazione aspetta l'accesso, le note fissate e il lavoro da riprendere
        if self.donation && !self.needs_login && self.keeper.offer().is_none() && !ui::pinned::showing(ctx, &self.msgs) && ui::donation::show(ctx) {
            self.donation = false;
        }
        if self.shortcuts {
            self.shortcuts = ui::palette::shortcuts_window(ctx);
        }

        // scorciatoie
        if self.store.is_some() {
            let (k, f1, f5, f9) = ctx.input(|i| (i.modifiers.ctrl && i.key_pressed(egui::Key::K), i.key_pressed(egui::Key::F1), i.key_pressed(egui::Key::F5), i.key_pressed(egui::Key::F9)));
            if k {
                self.search.focus_request = true;
            }
            if f1 {
                self.nav.push(Nav::Shortcuts);
            }
            if f5 {
                self.nav.push(Nav::PecFetch);
            }
            if f9 {
                self.nav.push(Nav::Go(Screen::Counter));
            }
            self.handle_nav();
        }
        if self.store.is_some() && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::N)) && self.screen != Screen::Editor {
            let kind = match self.screen {
                Screen::Documents(g) => g.kinds()[0],
                _ => DocKind::Invoice,
            };
            self.nav.push(Nav::NewDocument(kind));
        }
        // la domanda sulle modifiche non salvate si disegna all'inizio del prossimo fotogramma
        if self.leave.is_some() && !asking {
            ctx.request_repaint();
        }
    }
}

/// Navigazioni che lasciano l'archivio aperto.
fn changes_archive(n: &Nav) -> bool {
    matches!(n, Nav::OpenArchive(_) | Nav::NewArchive(_) | Nav::CloseArchive)
}

/// Alla prima occasione controlla la finestra: se il programma era stato chiuso mentre era
/// ridotta a icona, la posizione salvata è fuori schermo (-32000) e la misura quasi nulla, e
/// la finestra si riaprirebbe minuscola. In quel caso torna alla misura normale.
fn restore_window(ctx: &egui::Context) {
    let id = egui::Id::new("finestra_controllata");
    if ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false) {
        return;
    }
    let vp = ctx.input(|i| i.viewport().clone());
    let Some(inner) = vp.inner_rect else { return };
    ctx.data_mut(|d| d.insert_temp(id, true));
    let off = vp.outer_rect.map(|r| r.min.x < -10000.0 || r.min.y < -10000.0).unwrap_or(false);
    // finestra più grande dello schermo (portatile piccolo o zoom di Windows al 125-150%):
    // la parte in basso, con i pulsanti, finirebbe sotto la barra delle applicazioni
    let monitor = vp.monitor_size;
    let too_big = monitor.is_some_and(|m| inner.width() > m.x || inner.height() > m.y - 60.0);
    if inner.width() < 600.0 || inner.height() < 400.0 || off || too_big {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        match monitor {
            // schermo piccolo: a tutto schermo
            Some(m) if m.x < 1200.0 || m.y < 760.0 => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true)),
            // altrimenti grande quanto serve ma dentro lo schermo, al centro
            Some(m) => {
                let size = egui::vec2(1360.0_f32.min(m.x - 80.0), 860.0_f32.min(m.y - 110.0));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(((m.x - size.x) / 2.0).max(0.0), ((m.y - size.y - 50.0) / 2.0).max(0.0))));
            }
            None => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1360.0, 860.0)));
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(60.0, 40.0)));
            }
        }
    }
}


#[cfg(test)]
mod tests_dimensioni {
    use super::*;
    use openfatt_core::model::DocKind;

    type Setup = Box<dyn Fn(&mut OpenFattApp)>;

    /// Una situazione da provare a tutte le dimensioni.
    struct Case {
        name: String,
        /// Versione nuova da annunciare, se c'è.
        updates: Option<&'static str>,
        setup: Setup,
        /// Pulsanti premuti davvero, uno dopo l'altro, in una finestra di 1280x800 (scritte come
        /// in [`ui::headless::Headless::find`]); con «+» davanti si preme tenendo Ctrl.
        clicks: Vec<&'static str>,
    }

    impl Case {
        /// Il programma con la situazione pronta, e la finestra finta in cui è stata preparata.
        fn open(&self) -> Result<(ui::headless::Headless, OpenFattApp), String> {
            let mut ui = ui::headless::Headless::new();
            let mut app = app_with(self.updates);
            (self.setup)(&mut app);
            for c in &self.clicks {
                ui.settle(&mut |x| app.draw(x));
                let text = c.strip_prefix('+').unwrap_or(c);
                ui.held = if text == *c { Default::default() } else { egui::Modifiers::CTRL | egui::Modifiers::COMMAND };
                let Some(p) = ui.find(text) else {
                    let mut seen = Vec::new();
                    ui::headless::texts(&ui.shapes, egui::Rect::EVERYTHING, &mut seen);
                    println!("{}: manca «{}» fra {:?}", self.name, c, seen.iter().map(|(t, _)| t.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>());
                    return Err(format!("{}: manca «{}»", self.name, c));
                };
                ui.click_at(p, &mut |x| app.draw(x));
                ui.held = Default::default();
            }
            Ok((ui, app))
        }
    }

    /// Dimensioni della finestra provate (punti): dal portatile piccolo con lo zoom di Windows
    /// al 150% fino allo schermo grande. Le prime tre sono quelle che restano davvero alla
    /// finestra su uno schermo 1366x768 con lo zoom al 150%, al 125% e senza.
    pub const SIZES: [(f32, f32); 14] = [
        (910.0, 432.0),
        (1093.0, 534.0),
        (1366.0, 688.0),
        (800.0, 480.0),
        (800.0, 640.0),
        (1024.0, 480.0),
        (1024.0, 640.0),
        (1280.0, 480.0),
        (1280.0, 720.0),
        (1366.0, 600.0),
        (1366.0, 768.0),
        (1600.0, 900.0),
        (1920.0, 1000.0),
        (2560.0, 1300.0),
    ];

    fn app_with(updates: Option<&str>) -> OpenFattApp {
        let mut app = OpenFattApp::with_parts(AppConfig::default(), crate::updates::Checker::for_tests(updates), crate::backups::Manager::for_tests());
        let store = Store::open_in_memory().unwrap();
        crate::demo::populate(&store).unwrap();
        app.store = Some(store);
        app
    }

    fn go(screen: Screen) -> Setup {
        Box::new(move |a: &mut OpenFattApp| a.screen = screen)
    }

    /// Tutte le situazioni da provare: ogni schermata con ogni scheda, il documento in
    /// modifica con ogni scheda e le finestre che si aprono sopra.
    fn cases() -> Vec<Case> {
        use ui::business::Extra;
        use ui::DocGroup as G;
        let mut v: Vec<Case> = Vec::new();
        let mut add = |name: &str, setup: Setup| v.push(Case { name: name.to_string(), updates: None, setup, clicks: Vec::new() });
        add("Home", go(Screen::Home));
        // senza archivio: computer nuovo, oppure archivio che non si apre
        for (name, recent) in [("Schermata iniziale", 0), ("Schermata iniziale: archivi recenti", 8)] {
            add(name, Box::new(move |a| {
                a.store = None;
                a.cfg.recent = (1..=recent).map(|n| PathBuf::from(format!(r"C:\Users\utente\Documents\openFatt\Clienti dello studio\Bottega Demo S.r.l. {}.gadb", n))).collect();
            }));
        }
        add("Schermata iniziale: archivio rovinato", Box::new(|a| {
            a.store = None;
            a.msgs.err(r"Impossibile aprire C:\Users\utente\Documents\openFatt\Bottega Demo S.r.l..gadb: Errore archivio: il file è danneggiato. Non eliminarlo, e ripristinare l'ultima copia di sicurezza (database disk image is malformed)");
        }));
        add("Schermata iniziale: copia da ripristinare", Box::new(|a| {
            a.store = None;
            a.backup_ui = ui::backup::State::demo("ripristino da un file");
        }));
        add("Home personalizza", Box::new(|a| a.home = ui::home::State::demo(true)));
        add("Clienti", go(Screen::Parties(PartyRole::Customer)));
        add("Fornitori", go(Screen::Parties(PartyRole::Supplier)));
        add("Prodotti", go(Screen::Products));
        add("Listini", go(Screen::PriceLists));
        for g in [G::Quotes, G::Orders, G::DeliveryNotes, G::Invoices, G::Proforma, G::SelfInvoices, G::SupplierQuotes, G::SupplierOrders, G::GoodsReceipts, G::PurchaseInvoices, G::Production] {
            add(&format!("Documenti {}", g.label()), go(Screen::Documents(g)));
        }
        add("Banco cassa", go(Screen::Counter));
        add("Banco con scontrino e tastierino", Box::new(|a| {
            a.counter = ui::counter::State::demo(a.store.as_ref().unwrap());
            a.screen = Screen::Counter;
        }));
        for t in ["vendite", "corrispettivi"] {
            add(&format!("Banco {}", t), Box::new(move |a| {
                a.counter = ui::counter::State::on_tab(t);
                a.screen = Screen::Counter;
            }));
        }
        add("Fatture inviate", go(Screen::EInvoicesOut));
        add("Fatture ricevute", go(Screen::EInvoicesIn));
        for (dir, what) in ui::einvoices::DEMOS {
            add(&format!("Fatture {}: {}", if dir == openfatt_store::Direction::Out { "inviate" } else { "ricevute" }, what), Box::new(move |a| {
                a.einv = ui::einvoices::State::demo(a.store.as_ref().unwrap(), dir, what);
                a.screen = if dir == openfatt_store::Direction::Out { Screen::EInvoicesOut } else { Screen::EInvoicesIn };
            }));
        }
        for what in ui::bulkimport::DEMOS {
            add(&format!("Importa fatture: {}", what), Box::new(move |a| {
                a.bulk = ui::bulkimport::Window::demo(what);
                a.screen = Screen::EInvoicesIn;
            }));
        }
        for (n, view) in [("tutte", ui::ledger::PayView::All), ("entrate", ui::ledger::PayView::In), ("uscite", ui::ledger::PayView::Out), ("fino a", ui::ledger::PayView::Until), ("incassi", ui::ledger::PayView::Receipts), ("nuovo incasso", ui::ledger::PayView::Register)] {
            add(&format!("Scadenzario {}", n), Box::new(move |a| {
                a.ledger.show_view(view);
                a.screen = Screen::Dues;
            }));
        }
        add("Prima nota", go(Screen::Cash));
        for t in [ui::bank::Tab::Riba, ui::bank::Tab::Sdd, ui::bank::Tab::Sct, ui::bank::Tab::Batches] {
            add(&format!("Banca {:?}", t), Box::new(move |a| {
                a.bank = ui::bank::State::on_tab(t);
                a.screen = Screen::Bank;
            }));
        }
        for t in [ui::vat::Tab::Liquidation, ui::vat::Tab::Sales, ui::vat::Tab::Purchases, ui::vat::Tab::Retail, ui::vat::Tab::Margin, ui::vat::Tab::Annual, ui::vat::Tab::Withholdings] {
            add(&format!("IVA {:?}", t), Box::new(move |a| {
                a.vat = ui::vat::State::on_tab(t);
                a.screen = Screen::Vat;
            }));
        }
        add("IVA regime forfettario", Box::new(|a| {
            let (store, view, _) = ui::vat::flat_demo();
            (a.store, a.vat) = (Some(store), view);
            a.screen = Screen::Vat;
        }));
        add("Magazzino", go(Screen::Stock));
        add("Inventario", go(Screen::Inventory));
        add("Inventario aperto", Box::new(|a| {
            a.inventory = ui::inventory::State::latest(a.store.as_ref().unwrap());
            a.screen = Screen::Inventory;
        }));
        add("Inventario: codice sconosciuto", Box::new(|a| {
            a.inventory = ui::inventory::State::with_unknown(a.store.as_ref().unwrap(), "8001234567897", false);
            a.screen = Screen::Inventory;
        }));
        add("Inventario: assegna il codice", Box::new(|a| {
            a.inventory = ui::inventory::State::with_unknown(a.store.as_ref().unwrap(), "8001234567897", true);
            a.screen = Screen::Inventory;
        }));
        add("Prodotti: nuovo articolo letto", Box::new(|a| {
            a.products = ui::products::with_new_article(a.store.as_ref().unwrap(), "8001234567896");
            a.screen = Screen::Products;
        }));
        for n in ui::settings::State::every_tab() {
            add(&format!("Impostazioni {}", n), Box::new(move |a| {
                a.settings = ui::settings::State::on_tab(n);
                a.screen = Screen::Settings;
            }));
        }
        add("Strumenti", go(Screen::Tools));
        for what in ["articoli", "clienti", "easyfatt"] {
            add(&format!("Strumenti: importazione {}", what), Box::new(move |a| {
                a.tools = ui::tools::State::demo(what);
                a.screen = Screen::Tools;
            }));
        }
        add("Strumenti: registro delle operazioni", Box::new(|a| {
            a.tools = ui::tools::State::demo("registro");
            a.screen = Screen::Tools;
        }));
        add("Strumenti: importazione dei documenti", Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            let docs: Vec<_> = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Invoice, DocKind::Quote], ..Default::default() }).unwrap().iter().map(|d| s.document(d.id).unwrap()).map(|d| (d.clone(), openfatt_core::calc::compute(&d).unwrap())).collect();
            let xml = openfatt_interop::export_documents(&s.company().unwrap(), &docs);
            let mut back = openfatt_interop::parse_documents(&xml, &s.vat_codes().unwrap()).unwrap();
            back[0].warnings.push("Totale dichiarato € 122,00, ricalcolato € 121,99".into());
            a.tools = ui::tools::State::with_documents(back);
            a.screen = Screen::Tools;
        }));
        add("Copie di sicurezza", go(Screen::Backup));
        for x in [Extra::Recurring, Extra::Agents, Extra::Agenda, Extra::Cards, Extra::Shop, Extra::YearEnd, Extra::Conservation, Extra::Trash] {
            add(&format!("{:?}", x), go(Screen::Extra(x)));
        }
        for choosing in [false, true] {
            add(if choosing { "Agenda: scadenze da seguire" } else { "Agenda: scadenze dell'anno" }, Box::new(move |a| {
                a.biz.agenda = ui::agenda::State::demo(a.store.as_ref().unwrap(), choosing);
                a.screen = Screen::Extra(Extra::Agenda);
            }));
        }
        for t in 0..4u8 {
            add(&format!("Statistiche {}", t), Box::new(move |a| {
                a.biz.stats = ui::stats::State::on_tab(t);
                a.screen = Screen::Extra(Extra::Stats);
            }));
        }
        add("Previsione: entrate e uscite previste", Box::new(|a| {
            a.biz.stats = ui::stats::State::on_tab(3);
            a.biz.stats.forecast = ui::forecast::State::with_planned();
            a.screen = Screen::Extra(Extra::Stats);
        }));
        for (t, n) in ["documenti", "pagamenti", "estratto conto"].into_iter().enumerate() {
            add(&format!("Cliente: {}", n), Box::new(move |a| {
                let s = a.store.as_ref().unwrap();
                let id = s.parties(&openfatt_store::PartyFilter { search: "Rossi".into(), ..Default::default() }).unwrap()[0].id;
                a.parties = ui::parties::State::with_related(s, id, t as u8);
                a.screen = Screen::Parties(PartyRole::Customer);
            }));
        }
        for what in ["in corso", "iscritta", "non iscritta", "non controllata"] {
            add(&format!("Cliente: VIES {}", what), Box::new(move |a| {
                a.parties = ui::parties::State::with_vies(what);
                a.screen = Screen::Parties(PartyRole::Customer);
            }));
        }
        // documento in modifica: un documento per tipo presente nell'archivio dimostrativo, ogni scheda
        for kind in [DocKind::Quote, DocKind::CustomerOrder, DocKind::DeliveryNote, DocKind::Invoice, DocKind::CreditNote, DocKind::PurchaseInvoice, DocKind::RetailSale] {
            for tab in 0..7 {
                add(&format!("Documento {:?} scheda {}", kind, tab), Box::new(move |a| open_doc(a, kind, tab)));
            }
        }
        add("Documento: includi documenti", Box::new(|a| {
            open_doc(a, DocKind::Invoice, 0);
            a.nav.push(Nav::EditorInclude);
            a.handle_nav();
        }));
        add("Documento: incasso", Box::new(|a| {
            open_doc(a, DocKind::Invoice, 0);
            a.nav.push(Nav::EditorPayment(true));
            a.handle_nav();
        }));
        for what in ["annulla", "incerto", "reso", "chiusura"] {
            add(&format!("Banco: domanda {}", what), Box::new(move |a| {
                a.counter = ui::counter::State::asking(a.store.as_ref().unwrap(), what);
                a.screen = Screen::Counter;
            }));
        }
        add("Documento: calendario aperto", Box::new(|a| {
            open_doc(a, DocKind::Invoice, 0);
            ui::calendar::open_next();
        }));
        add("Agenda: impegno aperto", Box::new(|a| {
            let item = openfatt_store::AgendaItem { title: "Consegna e montaggio postazioni".into(), date: chrono::Local::now().date_naive(), ..Default::default() };
            a.nav.push(Nav::Appointment(item));
            a.handle_nav();
        }));
        add("Documento: articoli proposti", Box::new(|a| {
            a.editor = Some(ui::editor::Editor::demo_typing(a.store.as_ref().unwrap()));
            a.screen = Screen::Editor;
        }));
        for (name, text) in [("Ricerca veloce: comandi proposti", ""), ("Ricerca veloce: risultati", "fa"), ("Ricerca veloce: niente", "zzzz")] {
            add(name, Box::new(move |a| a.search = ui::palette::Search::demo(text)));
        }
        add("Scorciatoie da tastiera", Box::new(|a| {
            a.nav.push(Nav::Shortcuts);
            a.handle_nav();
        }));
        add("Lavoro da riprendere", Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            let id = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Invoice], ..Default::default() }).unwrap()[0].id;
            let sale = ui::counter::State::demo(s).draft();
            a.keeper = recovery::Keeper::with_offer(s, recovery::Work { document: s.document(id).ok(), sale, at: chrono::Local::now().naive_local(), ..Default::default() });
        }));
        let spoil: [(&str, Option<fn(&Store)>, bool); 4] = [
            ("in corso", None, false),
            ("archivio com'è", None, true),
            ("con problemi", Some(ui::checkup::spoil), true),
            ("ente senza scissione", Some(ui::checkup::invoice_without_split), true),
        ];
        for (name, spoil, finished) in spoil {
            add(&format!("Controllo dell'archivio: {}", name), Box::new(move |a| {
                let s = a.store.as_ref().unwrap();
                if let Some(spoil) = spoil {
                    spoil(s);
                }
                a.biz.checkup = ui::checkup::State::demo(s, finished);
                a.screen = Screen::Extra(Extra::Checkup);
            }));
        }
        add("Cestino con qualcosa", Box::new(|a| {
            ui::fill_trash(a.store.as_ref().unwrap());
            a.screen = Screen::Extra(Extra::Trash);
        }));
        for changed in [false, true] {
            add(if changed { "Documento: cronologia" } else { "Documento: cronologia vuota" }, Box::new(move |a| {
                open_doc(a, DocKind::Quote, 0);
                let s = a.store.as_ref().unwrap();
                let e = a.editor.as_mut().unwrap();
                if changed {
                    for n in 1..4 {
                        e.doc.lines[0].qty += openfatt_core::dec!(1);
                        e.doc.notes = format!("Consegna concordata con il cliente, modifica numero {}", n);
                        e.doc = s.save_document(&e.doc).unwrap();
                    }
                }
                e.show_history();
            }));
        }
        add("Fatturazione differita", Box::new(|a| {
            a.nav.push(Nav::DeferredInvoicing);
            a.handle_nav();
        }));
        // finestre sopra le schermate
        add("Aspetto", Box::new(|a| a.appearance.open = true));
        add("Accesso", Box::new(|a| a.needs_login = true));
        add("Password PEC", Box::new(|a| a.password_prompt = Some((PendingPec::Fetch, String::new(), true))));
        add("Password PEC rifiutata", Box::new(|a| {
            a.password_refused = Some(("535 5.7.8 Authentication credentials invalid. Please check the user name and the password of the mailbox".into(), "vecchia".into()));
            a.password_prompt = Some((PendingPec::Fetch, String::new(), true));
        }));
        add("Invio da verificare", Box::new(|a| a.pec_again = Some(1)));
        for refused in [false, true] {
            add(if refused { "Email: password rifiutata" } else { "Email" }, Box::new(move |a| a.composer = ui::mail::Composer::demo(a.store.as_ref().unwrap(), refused)));
        }
        add("Messaggio lungo", Box::new(|a| a.msgs.dialog = Some(("Messaggi PEC da controllare".into(), "Riga di spiegazione abbastanza lunga da andare a capo più volte. ".repeat(40)))));
        add("Note fissate", Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            let c = s.parties(&Default::default()).unwrap()[0].clone();
            s.save_pinned_note(0, "party", c.id, "Pagamento solo anticipato: non consegnare la merce prima del bonifico").unwrap();
            s.save_pinned_note(0, "party", c.id, "Nuova sede da gennaio").unwrap();
            a.pins.push(vec![ui::pinned::PinRequest { entity: "party", id: c.id, title: c.display_name() }]);
        }));
        add("Finestra delle note", Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            let c = s.parties(&Default::default()).unwrap()[0].clone();
            a.parties.open_pin_notes(c.id, &c.display_name());
            a.screen = Screen::Parties(PartyRole::Customer);
        }));
        add("Ricerca generale", Box::new(|a| a.search.text = "Rossi".into()));
        add("Invito alla donazione", Box::new(|a| a.donation = true));
        add("Modifiche non salvate", Box::new(|a| {
            open_doc(a, DocKind::Invoice, 0);
            a.editor.as_mut().unwrap().dirty = true;
            a.counter = ui::counter::State::demo(a.store.as_ref().unwrap());
            a.leave = Some(Leave::Quit);
        }));
        add("Chiusura durante un invio", Box::new(|a| {
            a.pec_busy = Some("Invio di IT01234567890_00001.xml allo SdI...".into());
            a.quit_wait = Some(QuitWait::Waiting(std::time::Instant::now()));
        }));
        add("Negozi online con due negozi", Box::new(|a| {
            ui::shop::demo_shops(a.store.as_ref().unwrap());
            a.screen = Screen::Extra(Extra::Shop);
        }));
        v.push(Case { name: "Nuova versione disponibile".into(), updates: Some("9.9.9"), setup: go(Screen::Home), clicks: Vec::new() });
        v.extend(windows());
        v
    }

    /// Le finestre che si aprono con un pulsante: ci si arriva premendolo, come farebbe chi usa
    /// il programma.
    fn windows() -> Vec<Case> {
        use ui::business::Extra;
        use ui::DocGroup as G;
        use ui::theme::icon;
        let mut v: Vec<Case> = Vec::new();
        let mut add = |name: &str, clicks: &[&'static str], setup: Setup| v.push(Case { name: name.to_string(), updates: None, setup, clicks: clicks.to_vec() });
        let today = chrono::Local::now().date_naive();

        // prima nota
        for (name, click) in [("giroconto", "Giroconto"), ("saldo iniziale", "Saldo iniziale"), ("versamenti F24", "=F24"), ("piano dei conti", "Piano dei conti"), ("per lo studio", "Per lo studio"), ("nuovo movimento", "\u{E3D4}  Movimento")] {
            add(&format!("Prima nota: {}", name), &[click], go(Screen::Cash));
        }
        add("Prima nota: estratto conto", &[], Box::new(move |a| {
            let mut csv = String::from("Data;Descrizione;Importo\n");
            for (days, text, amount) in [(3, "Bonifico da ROSSI ARREDAMENTI S.P.A. saldo fattura 1 e nota di accredito per merce resa, causale lunga", "556,32"), (2, "Commissioni su bonifici", "-1,50"), (1, "Bonifico a FORNITURE INDUSTRIALI SRL", "-219,60")] {
                csv.push_str(&format!("{};{};{}\n", (today - chrono::Duration::days(days)).format("%d/%m/%Y"), text, amount));
            }
            let dir = crate::config::config_dir();
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("estratto-di-prova.csv");
            std::fs::write(&file, csv).unwrap();
            a.ledger.acc = ui::accounting::State::with_statement(a.store.as_ref().unwrap(), &file, "Banca");
            a.screen = Screen::Cash;
        }));

        // scadenzario
        add("Scadenzario: scheda del cliente", &["=Rossi Arredamenti S.p.A."], go(Screen::Dues));
        add("Scadenzario: pagamenti di una scadenza", &[icon::CLOCK_COUNTER_CLOCKWISE], go(Screen::Dues));
        add("Scadenzario: compensazione", &["Compensa"], Box::new(move |a| {
            credit_note(a.store.as_ref().unwrap());
            a.screen = Screen::Dues;
        }));
        add("Scadenzario: filtri", &["Filtri"], go(Screen::Dues));

        // distinte della banca
        add("Banca: conferma della distinta", &["Esporta file per home banking"], Box::new(|a| {
            a.bank = ui::bank::State::on_tab(ui::bank::Tab::Sct);
            a.screen = Screen::Bank;
        }));
        add("Banca: dati da completare", &["Esporta file per home banking", "=Voci visibili (1)"], Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            s.set_bank_settings(&Default::default()).unwrap();
            s.set_company(&openfatt_core::model::Company { iban: String::new(), ..s.company().unwrap() }).unwrap();
            a.bank = ui::bank::State::on_tab(ui::bank::Tab::Sct);
            a.screen = Screen::Bank;
        }));
        add("Banca: pagamenti della distinta", &["Registra pagamenti"], Box::new(move |a| {
            let s = a.store.as_ref().unwrap();
            let dues = s.bank_pending(openfatt_store::BankKind::Sct).unwrap();
            let made = crate::bankfiles::prepare(s, openfatt_store::BankKind::Sct, &dues, openfatt_core::calendar::payment_day(today + chrono::Duration::days(1))).unwrap_or_else(|e| panic!("{:?}", e));
            crate::bankfiles::issue(s, &made).unwrap();
            a.bank = ui::bank::State::on_tab(ui::bank::Tab::Batches);
            a.screen = Screen::Bank;
        }));

        // IVA: nella comunicazione manca chi la firma
        add("IVA: dati da completare", &["Comunicazione LIPE"], Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            let mut vs = s.vat_settings().unwrap();
            vs.declarant_cf.clear();
            s.set_vat_settings(&vs).unwrap();
            s.set_company(&openfatt_core::model::Company { vat_number: String::new(), tax_code: String::new(), ..s.company().unwrap() }).unwrap();
            a.screen = Screen::Vat;
        }));

        // agenti, carte, utenti
        add("Agenti: nuovo", &["Nuovo agente"], go(Screen::Extra(Extra::Agents)));
        add("Agenti: modifica", &["Marco Bassi", "Modifica"], go(Screen::Extra(Extra::Agents)));
        add("Carte: buono regalo", &["Emetti buono regalo"], go(Screen::Extra(Extra::Cards)));
        add("Carte: carta fedeltà", &["Nuova carta fedeltà"], go(Screen::Extra(Extra::Cards)));
        add("Utenti: nuovo", &["Nuovo utente"], Box::new(|a| {
            a.settings = ui::settings::State::on_tab("Utenti");
            a.screen = Screen::Settings;
        }));

        // copie di sicurezza
        add("Copie: nuova destinazione", &["Cloud WebDAV"], go(Screen::Backup));
        for what in ui::backup::DEMOS {
            add(&format!("Copie: {}", what), &[], Box::new(move |a| {
                a.backup_ui = ui::backup::State::demo(what);
                a.screen = Screen::Backup;
            }));
        }
        add("Copia di sicurezza in corso alla chiusura", &[], Box::new(|a| {
            let (job, end) = crate::backups::Running::for_tests("Copia su «Disco esterno del magazzino»: verifica in corso...");
            std::mem::forget(end);
            (a.closing, a.backups.job) = (true, Some(job));
        }));
        add("Copia di sicurezza alla chiusura", &[], Box::new(|a| {
            a.closing = true;
            a.backups.fatal = Some("Impossibile preparare la copia dell'archivio: spazio esaurito sul disco C:".into());
        }));

        // banco
        for (name, click, status) in [("estremi a mano", "Estremi a mano", openfatt_core::model::RtStatus::Failed), ("fattura per una vendita", "=Fattura", openfatt_core::model::RtStatus::Printed)] {
            add(&format!("Banco: {}", name), &[click], Box::new(move |a| {
                let s = a.store.as_ref().unwrap();
                for d in s.retail_sales(today, today).unwrap() {
                    s.set_retail_outcome(d.id, status, "99MEY012345", "0001", "0007", "Registratore non raggiungibile").unwrap();
                }
                a.counter = ui::counter::State::on_tab("vendite");
                a.screen = Screen::Counter;
            }));
        }

        // documenti
        add("Documenti: note ad uso interno", &["Richiamare a gennaio"], Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            let id = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Quote], ..Default::default() }).unwrap()[0].id;
            let mut d = s.document(id).unwrap();
            d.internal_notes = "Richiamare a gennaio".into();
            s.save_document(&d).unwrap();
            a.screen = Screen::Documents(G::Quotes);
        }));
        add("Documenti: domanda prima di eliminare", &["=Bozza", "Elimina"], go(Screen::Documents(G::Quotes)));
        let on = |kind: DocKind, tab: usize| -> Setup { Box::new(move |a: &mut OpenFattApp| open_doc(a, kind, tab)) };
        let draft = |kind: DocKind| -> Setup {
            Box::new(move |a: &mut OpenFattApp| {
                let s = a.store.as_ref().unwrap();
                let from = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Quote], party_id: Some(rossi(s)), ..Default::default() }).unwrap()[0].id;
                let d = s.duplicate_document(from, Some(kind)).unwrap();
                a.nav.push(Nav::OpenDocument(d.id));
                a.handle_nav();
            })
        };
        for (name, item) in [("calcola il prezzo dal totale", "Calcola il prezzo dal totale"), ("ultimi prezzi praticati", "Ultimi prezzi praticati"), ("quantità a confezioni", "Quantità a confezioni")] {
            add(&format!("Riga: {}", name), &["Ho visto", "=\u{E1FE}", item], draft(DocKind::Quote));
        }
        for (name, item) in [("porta il totale a", "Porta il totale a"), ("copia righe da un documento", "Copia righe da")] {
            add(&format!("Righe: {}", name), &["Ho visto", "Utilità", item], draft(DocKind::Quote));
        }
        add("Righe: riga calcolata", &["Ho visto", "Calcolata"], draft(DocKind::Quote));
        add("Documento: fattura d'acconto", &["Fattura d'acconto"], on(DocKind::CustomerOrder, 0));
        add("Documento: fattura da stornare", &["Storna fattura"], on(DocKind::CreditNote, 0));
        add("Documento: acconti da detrarre", &["Ho visto", "Detrai acconti"], draft(DocKind::Invoice));
        add("Documento: ricorrente", &["Ho visto", "\u{E1FE}Altro", "Rendi ricorrente"], draft(DocKind::Invoice));
        add("Documento: allegati", &["Ho visto", "Allegati"], draft(DocKind::Quote));
        add("Documento: ordine da concludere", &["Ho visto"], draft(DocKind::CustomerOrder));
        add("Documento: destinazioni del cliente", &["Ho visto"], Box::new(move |a| {
            let s = a.store.as_ref().unwrap();
            let from = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Quote], party_id: Some(rossi(s)), ..Default::default() }).unwrap()[0].id;
            let mut d = s.duplicate_document(from, Some(DocKind::DeliveryNote)).unwrap();
            let site = |n: usize| openfatt_core::model::PartySite { name: format!("Magazzino numero {}", n), address: "Via delle Industrie".into(), civic: n.to_string(), zip: "38121".into(), city: "Trento".into(), province: "TN".into(), country: "IT".into(), ..Default::default() };
            d.party.sites = (1..=30).map(site).collect();
            let id = s.save_document(&d).unwrap().id;
            a.nav.push(Nav::OpenDocument(id));
            a.handle_nav();
            a.editor.as_mut().unwrap().set_tab_index(4);
        }));
        add("Documenti: ordine con più documenti", &[], Box::new(move |a| {
            let s = a.store.as_ref().unwrap();
            let from = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Quote], party_id: Some(rossi(s)), ..Default::default() }).unwrap()[0].id;
            let order = s.duplicate_document(from, Some(DocKind::CustomerOrder)).unwrap();
            for _ in 0..2 {
                // metà delle quantità alla volta
                let mut part = s.transform(&[order.id], DocKind::DeliveryNote).unwrap();
                for l in &mut part.lines {
                    l.qty /= rust_decimal::Decimal::TWO;
                }
                s.save_document(&part).unwrap();
            }
            a.screen = Screen::Documents(G::Orders);
        }));
        add("Prodotti: filtro su una colonna", &["Filtri", "Aggiungi condizione"], go(Screen::Products));
        add("Documento: posizioni aperte", &[], draft(DocKind::DeliveryNote));
        add("Documento: scheda del cliente", &["Ho visto", icon::INFO], draft(DocKind::Quote));

        // fatture elettroniche
        add("Fattura elettronica: visualizza", &["Visualizza"], Box::new(|a| {
            a.einv = ui::einvoices::State::demo(a.store.as_ref().unwrap(), openfatt_store::Direction::Out, "una scelta");
            a.screen = Screen::EInvoicesOut;
        }));
        add("Fattura elettronica: password del certificato", &["=\u{EBAC}Firma"], Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            let source = openfatt_sign::SignSource::Pfx { path: "C:/certificati/firma.pfx".into() };
            s.set_setting("signature", &services::SignConfig { source, ..Default::default() }).unwrap();
            a.einv = ui::einvoices::State::demo(s, openfatt_store::Direction::Out, "una scelta");
            a.screen = Screen::EInvoicesOut;
        }));

        // magazzino e inventario
        add("Magazzino: elenco dei magazzini", &["Magazzini..."], go(Screen::Stock));
        add("Magazzino: niente da riordinare", &[], Box::new(|a| {
            a.stock = ui::stock::State::with_reorder(a.store.as_ref().unwrap());
            a.screen = Screen::Stock;
        }));
        add("Magazzino: riordino", &[], Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            for code in ["COL01", "LAM01", "PIA01", "LED10"] {
                let p = s.product_by_code(code).unwrap().unwrap();
                s.save_product(&openfatt_core::model::Product { min_stock: 40.into(), ..p }).unwrap();
            }
            a.stock = ui::stock::State::with_reorder(s);
            a.screen = Screen::Stock;
        }));
        add("Magazzino: scheda dell'articolo", &["=LAM01"], go(Screen::Stock));
        add("Magazzino: ricerca di un lotto", &[], Box::new(|a| {
            a.stock = ui::stock::State::preset(a.store.as_ref().unwrap(), Some("COL01"), Some("CV2702B"));
            a.screen = Screen::Stock;
        }));
        add("Magazzino: carico", &["=65,10", "=Carica"], go(Screen::Stock));
        add("Scheda rapida di un articolo", &["Colla vinilica"], go(Screen::Stock));
        for (name, click) in [("nuovo", "Nuovo inventario"), ("riga in più", "\u{E3D4}Riga"), ("chiusura", "Chiudi inventario")] {
            add(&format!("Inventario: {}", name), &[click], Box::new(|a| {
                a.inventory = ui::inventory::State::latest(a.store.as_ref().unwrap());
                a.screen = Screen::Inventory;
            }));
        }

        // anagrafiche, listini, stampe, impostazioni
        add("Home: scheda nascosta", &["=\u{E224}"], Box::new(|a| a.home = ui::home::State::demo(true)));
        add("Cliente: referenti", &["Rossi Arredamenti", "Scheda completa"], Box::new(|a| {
            let s = a.store.as_ref().unwrap();
            let contact = openfatt_core::model::Contact { name: "Lucia Ferri".into(), role: "Amministrazione".into(), ..Default::default() };
            s.update_parties(&[rossi(s)], |p| p.contacts = vec![contact.clone()]).unwrap();
            a.screen = Screen::Parties(PartyRole::Customer);
        }));
        add("Cliente: scheda completa", &["Rossi Arredamenti", "Scheda completa"], go(Screen::Parties(PartyRole::Customer)));
        for (name, clicks) in [("Cliente: ente senza la spunta", &["Rossi Arredamenti"][..]), ("Cliente: scheda completa di un ente senza la spunta", &["Rossi Arredamenti", "Scheda completa"][..])] {
            add(name, clicks, Box::new(|a| {
                let s = a.store.as_ref().unwrap();
                s.update_parties(&[rossi(s)], |p| p.sdi_code = "UFABCD".into()).unwrap();
                a.screen = Screen::Parties(PartyRole::Customer);
            }));
        }
        add("Cliente nuovo", &["Nuovo"], go(Screen::Parties(PartyRole::Customer)));
        add("Clienti: modifica di più schede", &["Rossi Arredamenti", "+Mario Bianchi", "=\u{E1FE}Altro", "Modifica i "], go(Screen::Parties(PartyRole::Customer)));
        add("Articolo: scheda completa", &["Colla vinilica", "Scheda..."], go(Screen::Products));
        add("Articoli: variazione dei prezzi", &["=\u{E1FE}Altro", "Variazione prezzi"], go(Screen::Products));
        add("Articoli: modifica di più schede", &["Colla vinilica", "+Lampada LED", "=\u{E1FE}Altro", "Modifica i "], go(Screen::Products));
        add("Listini: scaglioni di quantità", &["=aggiungi"], go(Screen::PriceLists));
        add("Etichette degli articoli", &["Ho visto", "\u{E478}Etichette", "Etichette degli articoli"], draft(DocKind::Quote));
        add("Editor dei modelli di stampa", &[], Box::new(|a| {
            a.settings = ui::settings::State::on_tab("Stampe");
            a.settings.print_state().layouts.start_new(false);
            a.screen = Screen::Settings;
        }));
        for (name, tab, click) in [("aliquota", "Aliquote", "Nuova aliquota"), ("modalità di pagamento", "Pagamenti", "Nuova modalità")] {
            add(&format!("Impostazioni: nuova {}", name), &[click], Box::new(move |a| {
                a.settings = ui::settings::State::on_tab(tab);
                a.screen = Screen::Settings;
            }));
        }
        v
    }

    fn rossi(s: &Store) -> i64 {
        s.parties(&openfatt_store::PartyFilter { search: "Rossi Arredamenti".into(), ..Default::default() }).unwrap()[0].id
    }

    /// Nota di credito emessa per una fattura ancora aperta: si può compensare.
    fn credit_note(s: &Store) {
        let today = chrono::Local::now().date_naive();
        let issued = openfatt_store::DocFilter { kinds: vec![DocKind::Invoice], party_id: Some(rossi(s)), status: Some(openfatt_core::model::DocStatus::Issued), ..Default::default() };
        let inv = s.documents(&issued).unwrap()[0].id;
        let mut n = openfatt_core::model::Document::new(DocKind::CreditNote);
        n.date = today;
        s.credit_invoice(&mut n, inv, None).unwrap();
        let n = s.save_document(&n).unwrap();
        s.issue_document(n.id).unwrap();
    }

    fn open_doc(a: &mut OpenFattApp, kind: DocKind, tab: usize) {
        let id = a.store.as_ref().unwrap().documents(&Default::default()).unwrap().into_iter().find(|d| d.kind == kind).map(|d| d.id);
        match id {
            Some(id) => a.nav.push(Nav::OpenDocument(id)),
            None => a.nav.push(Nav::NewDocument(kind)),
        }
        a.handle_nav();
        if let Some(e) = &mut a.editor {
            e.set_tab_index(tab);
        }
    }

    /// L'invito a sostenere il progetto compare all'avvio (non sopra la richiesta di accesso)
    /// e si chiude con il suo pulsante.
    #[test]
    fn invito_alla_donazione() {
        let mut app = app_with(None);
        app.donation = true;
        app.needs_login = true;
        let mut ui = ui::headless::Headless::new();
        ui.settle(&mut |ctx| app.draw(ctx));
        assert!(!ui.shows("Grazie di usare openFatt!"));
        app.needs_login = false;
        ui.settle(&mut |ctx| app.draw(ctx));
        assert!(ui.shows("Grazie di usare openFatt!") && ui.shows("Fai una piccola donazione su Ko-fi"));
        ui.click("Chiudi", &mut |ctx| app.draw(ctx));
        assert!(!ui.shows("Grazie di usare openFatt!"));
        assert!(!app.donation);
        // nelle prove (e quindi senza avvio vero) non compare
        let mut other = app_with(None);
        ui.settle(&mut |ctx| other.draw(ctx));
        assert!(!ui.shows("Grazie di usare openFatt!"));
        // al primo avvio, senza archivio, compare sopra la schermata di benvenuto
        let mut first = app_with(None);
        first.store = None;
        first.donation = true;
        let mut ui = ui::headless::Headless::new();
        ui.settle(&mut |ctx| first.draw(ctx));
        assert!(ui.shows("Grazie di usare openFatt!"));
        ui.click("Chiudi", &mut |ctx| first.draw(ctx));
        assert!(!ui.shows("Grazie di usare openFatt!") && !first.donation);
    }

    /// Problemi di un fotogramma: contenuto oltre la finestra (tagliato) e scritte sovrapposte.
    pub fn problems(ctx: &egui::Context, out: &egui::FullOutput, w: f32, h: f32) -> Vec<String> {
        let mut p = Vec::new();
        let used = ctx.used_rect();
        if used.min.x < -1.0 || used.min.y < -1.0 {
            p.push(format!("contenuto oltre la finestra in alto o a sinistra: da {:.0},{:.0}", used.min.x, used.min.y));
        }
        // menu e riquadri a comparsa: egui non li conta nello spazio usato
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h)).expand(1.0);
        let over = ctx.memory(|m| m.areas().visible_layer_ids().into_iter().filter(|l| l.order == egui::Order::Foreground).filter_map(|l| m.area_rect(l.id)).filter(|r| !screen.contains_rect(*r)).collect::<Vec<_>>());
        p.extend(over.iter().map(|r| format!("menu oltre la finestra: da {:.0},{:.0} a {:.0},{:.0}", r.min.x, r.min.y, r.max.x, r.max.y)));
        if used.max.x > w + 1.0 || used.max.y > h + 1.0 {
            let mut cut: Vec<String> = Vec::new();
            for c in &out.shapes {
                let mut t = Vec::new();
                ui::headless::texts(std::slice::from_ref(&c.shape), egui::Rect::EVERYTHING, &mut t);
                for (s, r) in t {
                    if (r.max.x > w + 1.0 || r.max.y > h + 1.0) && !s.trim().is_empty() && !cut.contains(&s) {
                        cut.push(s);
                    }
                }
            }
            p.push(format!("contenuto oltre la finestra fino a {:.0}x{:.0} ({})", used.max.x, used.max.y, cut.iter().take(4).cloned().collect::<Vec<_>>().join(" | ")));
        }
        let left = ui::headless::cut_on_the_left(&out.shapes);
        if !left.is_empty() {
            p.push(format!("tagliato a sinistra: {}", left.iter().take(4).cloned().collect::<Vec<_>>().join(" | ")));
        }
        let half = ui::headless::cut_in_their_field(&out.shapes, ctx.style().visuals.weak_text_color());
        if !half.is_empty() {
            p.push(format!("non sta nel campo: {}", half.join(" | ")));
        }
        let strips = ui::headless::squeezed(&out.shapes);
        if !strips.is_empty() {
            p.push(format!("testo strizzato: {}", strips.join(" | ")));
        }
        for (a, b) in ui::headless::overlaps_in_paint_order(&out.shapes, 1.5).into_iter().take(3) {
            p.push(format!("«{}» copre «{}»", a, b));
        }
        p
    }

    /// Il programma si adatta a ogni dimensione della finestra: in nessuna schermata, scheda o
    /// finestra il contenuto viene tagliato fuori o le scritte si coprono.
    #[test]
    fn si_adatta_a_ogni_dimensione() {
        let (mut report, opened) = check(&SIZES);
        // una finestra nuova va aggiunta alle situazioni: altrimenti nessuno la proverebbe
        report.extend(written(&["theme::window(", "theme::modal("]).into_iter().filter(|w| !opened.contains(w)).map(|(f, l)| format!("finestra mai aperta dalla prova: app/src/{}:{}", f, l)));
        assert!(report.is_empty(), "{} problemi:\n{}", report.len(), report.join("\n"));
    }

    /// Dove il programma usa uno di questi comandi (file e riga), escluse le prove.
    fn written(calls: &[&str]) -> Vec<(String, u32)> {
        fn walk(dir: &std::path::Path, root: &std::path::Path, calls: &[&str], out: &mut Vec<(String, u32)>) {
            for f in std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()) {
                if f.is_dir() {
                    walk(&f, root, calls, out);
                } else if f.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&f).unwrap();
                    let name = f.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                    let mut test_only = false;
                    for (n, l) in (1..).zip(text.lines()) {
                        if test_only && l.starts_with("mod ") {
                            break;
                        }
                        test_only = l.starts_with("#[cfg(test)]");
                        if calls.iter().any(|c| l.contains(c)) && !l.contains("fn ") {
                            out.push((name.clone(), n));
                        }
                    }
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut out = Vec::new();
        walk(&root, &root, calls, &mut out);
        out
    }

    /// La stessa prova a una larghezza ogni 20 punti: certi difetti compaiono solo a misure
    /// precise. Dura circa un minuto: `cargo test -p openfatt ogni_larghezza -- --ignored`.
    #[test]
    #[ignore = "lunga"]
    fn si_adatta_a_ogni_larghezza() {
        // (o alle misure di OPENFATT_MISURE, "910x432,1366x688")
        let sizes: Vec<(f32, f32)> = match std::env::var("OPENFATT_MISURE") {
            Ok(m) => m.split(',').filter_map(|m| m.split_once('x')).map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).collect(),
            Err(_) => (0..=56).map(|i| (800.0 + 20.0 * i as f32, 700.0)).collect(),
        };
        let (report, _) = check(&sizes);
        assert!(report.is_empty(), "{} problemi:\n{}", report.len(), report.join("\n"));
    }

    /// I pulsanti che aprono un menu: hanno la freccia in giù, i tre puntini o uno di questi nomi.
    /// Quelli coperti da una finestra, o fermi dietro a una domanda, non contano.
    fn menu_buttons(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Pos2)> {
        const NAMED: [&str; 9] = ["Colonne", "Nuovo Doc", "Altro", "Nuova autofattura", "Cosa contare", "Aggiungi campo", "OneDrive, Google Drive, Dropbox", "Sedi del cliente", "Nuovo"];
        let modal = ctx.memory(|m| m.top_modal_layer().and_then(|l| m.area_rect(l.id)));
        // il pulsante in quel punto è spento (non si apre, giustamente)
        let off = |at: egui::Pos2| {
            ctx.viewport(|v| {
                let w = &v.prev_pass.widgets;
                let here = w.layer_ids().flat_map(|l| w.get_layer(l)).filter(|w| w.interact_rect.contains(at) && w.sense.senses_click());
                here.min_by(|a, b| a.rect.area().total_cmp(&b.rect.area())).is_none_or(|w| !w.enabled)
            })
        };
        let menu = |s: &str| s.contains(ui::theme::icon::CARET_DOWN) || s == ui::theme::icon::DOTS_THREE || s.contains("Aggiungi scheda (") || NAMED.contains(&s.trim_matches(|c: char| !c.is_alphanumeric()));
        let all = ui::headless::uncovered(shapes).into_iter().map(|(s, r)| (s, r.center()));
        all.filter(|(s, at)| menu(s) && modal.is_none_or(|m| m.contains(*at)) && !off(*at)).collect()
    }

    /// Ogni menu di ogni schermata si apre e sta tutto nella finestra, anche se è piccola.
    #[test]
    fn i_menu_stanno_nella_finestra() {
        // la barra in alto è la stessa in ogni schermata: i suoi menu si provano una volta sola
        static BAR: std::sync::Mutex<std::collections::BTreeSet<(String, i32)>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
        type Opened = Vec<(String, u32)>;
        fn some(k: usize, n: usize, size: (f32, f32)) -> (usize, Opened, Vec<String>) {
            let (mut report, mut opened) = (Vec::new(), 0);
            for case in cases().into_iter().skip(k).step_by(n) {
                // i referenti sono in fondo a una scheda che scorre: serve una finestra alta
                let size = if case.name == "Cliente: referenti" { (size.0, 1500.0) } else { size };
                let mut state = None;
                let mut i = 0;
                loop {
                    let (mut ui, mut app) = match state.take() {
                        Some(x) => x,
                        None => match case.open() {
                            Ok(x) => x,
                            Err(_) => break, // lo dice già la prova delle dimensioni
                        },
                    };
                    ui.size = size.into();
                    ui.settle(&mut |ctx| app.draw(ctx));
                    let draw = |ui: &mut ui::headless::Headless, app: &mut OpenFattApp| {
                        ui.clock += 1.0;
                        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), ui.size)), time: Some(ui.clock), ..Default::default() };
                        ui.ctx.run(raw, |ctx| app.draw(ctx))
                    };
                    let before = draw(&mut ui, &mut app);
                    let buttons = menu_buttons(&ui.ctx, &before.shapes);
                    let Some((name, at)) = buttons.get(i).cloned() else { break };
                    i += 1;
                    if at.y < 62.0 && !BAR.lock().unwrap().insert((name.clone(), at.x as i32 + 10_000 * size.0 as i32)) {
                        state = Some((ui, app));
                        continue;
                    }
                    ui.click_at(at, &mut |ctx| app.draw(ctx));
                    let mut after = draw(&mut ui, &mut app);
                    for _ in 0..3 {
                        after = draw(&mut ui, &mut app);
                    }
                    let (was, now) = (ui::headless::places(&before.shapes), ui::headless::places(&after.shapes));
                    let new: Vec<_> = now.iter().filter(|p| !was.contains(p)).map(|p| p.0.clone()).collect();
                    let popup = ui.ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.order == egui::Order::Foreground && m.area_rect(l.id).is_some_and(|r| r.height() > 24.0)));
                    let label = format!("{} a {}x{}: menu «{}» a {:.0},{:.0}", case.name, size.0, size.1, name.escape_debug(), at.x, at.y);
                    if new.is_empty() && !popup {
                        report.push(format!("{}: non si apre", label));
                    } else {
                        opened += 1;
                        // per vedere che cosa contiene ogni menu
                        if std::env::var("OPENFATT_MENU").is_ok() {
                            println!("MENU {} | {}", label, new.join(" | "));
                        }
                        report.extend(problems(&ui.ctx, &after, size.0, size.1).into_iter().map(|p| format!("{}: {}", label, p)));
                    }
                    // chiuso il menu si prosegue con il prossimo; se è cambiato altro si riapre tutto
                    ui.frame(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }], &mut |ctx| app.draw(ctx));
                    ui.settle(&mut |ctx| app.draw(ctx));
                    let closed = draw(&mut ui, &mut app);
                    if ui::headless::places(&closed.shapes) == was {
                        state = Some((ui, app));
                    }
                }
            }
            (opened, opened_places(), report)
        }
        let n = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(2) / 2).clamp(1, 5);
        let (opened, places, mut report) = std::thread::scope(|s| {
            // una finestra minuscola e quella di un portatile comune, dove si vede tutto il resto
            let jobs: Vec<_> = (0..n).flat_map(|k| [(k, (800.0, 480.0)), (k, (1366.0, 768.0))]).map(|(k, size)| s.spawn(move || some(k, n, size))).collect();
            jobs.into_iter().map(|j| j.join().expect("un menu ha interrotto la prova")).fold((0, Opened::new(), Vec::new()), |(a, mut p, mut r), (b, places, more)| {
                p.extend(places);
                r.extend(more);
                (a + b, p, r)
            })
        });
        report.sort();
        println!("{} menu aperti", opened);
        report.extend(written(&["theme::menu(", "theme::menu_with(", "tool_menu("]).into_iter().filter(|w| !places.contains(w)).map(|(f, l)| format!("menu mai aperto dalla prova: app/src/{}:{}", f, l)));
        assert!(report.is_empty(), "{} problemi:\n{}", report.len(), report.join("\n"));
    }

    /// Lasciato fermo, il programma non si ridisegna di continuo: terrebbe occupato un processore
    /// e scaricherebbe la batteria dei portatili.
    #[test]
    fn da_fermo_non_si_ridisegna() {
        let n = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(2)).clamp(1, 8);
        let still = |k: usize| {
            let mut report = Vec::new();
            for case in cases().into_iter().skip(k).step_by(n) {
                let Ok((ui, mut app)) = case.open() else { continue };
                let (ctx, mut clock) = (ui.ctx, ui.clock);
                for size in [egui::vec2(1366.0, 768.0), egui::vec2(910.0, 432.0), egui::vec2(1920.0, 1080.0)] {
                    let mut wait = std::time::Duration::ZERO;
                    for _ in 0..12 {
                        clock += 1.0;
                        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), time: Some(clock), ..Default::default() };
                        wait = ctx.run(raw, |ctx| app.draw(ctx)).viewport_output[&egui::ViewportId::ROOT].repaint_delay;
                    }
                    let mut why: Vec<String> = ctx.repaint_causes().iter().map(|c| c.to_string()).collect();
                    why.sort();
                    why.dedup();
                    // (finché un lavoro va avanti si muovono la rotella o la barra che lo mostrano)
                    let working = why.iter().any(|c| c.contains("spinner.rs")) || case.name == "Importa fatture: in corso";
                    if wait < std::time::Duration::from_millis(150) && !working {
                        report.push(format!("{} a {}x{}: si ridisegna dopo {} ms ({})", case.name, size.x, size.y, wait.as_millis(), why.join(", ")));
                    }
                }
            }
            report
        };
        let report: Vec<String> = std::thread::scope(|s| (0..n).map(|k| s.spawn(move || still(k))).collect::<Vec<_>>().into_iter().flat_map(|j| j.join().unwrap()).collect());
        assert!(report.is_empty(), "{} situazioni:\n{}", report.len(), report.join("\n"));
    }

    /// I problemi trovati e le finestre aperte (file e riga).
    fn check(sizes: &[(f32, f32)]) -> (Vec<String>, std::collections::HashSet<(String, u32)>) {
        // una prova alla volta (sono lunghe e disegnano centinaia di fotogrammi)
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let all = cases().len();
        println!("{} situazioni a {} dimensioni", all, sizes.len());
        // le situazioni sono indipendenti: se le dividono i processori, lasciandone due liberi
        let n = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(2)).clamp(1, 8);
        std::thread::scope(|s| {
            let jobs: Vec<_> = (0..n).map(|k| s.spawn(move || check_some(sizes, k, n))).collect();
            let (mut report, mut opened) = (Vec::new(), std::collections::HashSet::new());
            for j in jobs {
                let (problems, windows) = j.join().expect("una situazione si è interrotta");
                report.extend(problems);
                opened.extend(windows);
            }
            report.sort();
            (report.into_iter().map(|(_, p)| p).collect(), opened)
        })
    }

    /// Una situazione ogni `n`, a partire dalla `k`: i problemi con il numero della situazione.
    fn check_some(sizes: &[(f32, f32)], k: usize, n: usize) -> (Vec<(usize, String)>, Vec<(String, u32)>) {
        let mut report = Vec::new();
        for (order, case) in cases().into_iter().enumerate().skip(k).step_by(n) {
            let (ui, mut app) = match case.open() {
                Ok(x) => x,
                Err(e) => {
                    report.push((order, e));
                    continue;
                }
            };
            let (ctx, mut clock, name) = (ui.ctx, ui.clock, case.name);
            for &(w, h) in sizes {
                let mut last: Vec<String> = Vec::new();
                let mut place = Vec::new();
                let mut boxes = Vec::new();
                let mut total = false;
                // qualche fotogramma in più: dopo un cambio di misura gli elenchi si assestano
                for _ in 0..10 {
                    // il tempo avanza come in una finestra vera: animazioni e dissolvenze finiscono
                    clock += 1.0;
                    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, h))), time: Some(clock), ..Default::default() };
                    ui::grid::SIDEWAYS.take();
                    theme::TALL.take();
                    let out = ctx.run(raw, |ctx| app.draw(ctx));
                    last = problems(&ctx, &out, w, h);
                    // ferma: due fotogrammi di seguito mettono le stesse scritte nello stesso posto
                    // (altrimenti sullo schermo sfarfalla)
                    let now = ui::headless::places(&out.shapes);
                    if let Some(s) = ui::headless::moved(&place, &now) {
                        last.push(format!("non sta ferma: {}", s));
                    }
                    place = now;
                    boxes = ui::headless::boxes_cut_on_the_right(&out.shapes);
                    let mut shown = Vec::new();
                    for c in &out.shapes {
                        ui::headless::texts(std::slice::from_ref(&c.shape), c.clip_rect, &mut shown);
                    }
                    total = shown.iter().any(|(s, r)| (s == "Totale documento" || s.starts_with("Totale € ")) && r.height() > 7.0);
                }
                // una finestra più alta dello schermo tiene in vista i suoi pulsanti (theme::footer)
                last.extend(theme::TALL.take().into_iter().filter(|(_, _, fine)| !fine).map(|(title, more, _)| format!("i pulsanti di «{}» restano sotto di {:.0} punti", title, more)));
                if name.starts_with("Documento ") && name.contains(" scheda ") && !total {
                    last.push("il totale del documento non si vede senza scorrere".into());
                }
                // pulsanti e campi si vedono interi a ogni larghezza (negli elenchi e nelle righe dei
                // documenti che scorrono di lato ci si arriva scorrendo)
                let sideways = ui::grid::SIDEWAYS.take();
                boxes.retain(|b| !sideways.iter().any(|s| s.y_range().expand(12.0).contains(b.center().y) && b.min.x < s.max.x + 12.0 && b.max.x > s.max.x - 20.0));
                last.extend(boxes.iter().map(|r| format!("bordo destro tagliato: {:.0},{:.0} largo {:.0} alto {:.0}", r.min.x, r.min.y, r.width(), r.height())));
                if app.screen_overflow.x > 1.0 {
                    last.push(format!("scorre in orizzontale di {:.0} punti", app.screen_overflow.x));
                }
                if h >= 1000.0 && app.screen_overflow.y > 1.0 {
                    last.push(format!("scorre in verticale di {:.0} punti", app.screen_overflow.y));
                }
                // la schermata più grande della finestra scorre: anche in fondo resta tra la barra in
                // alto e quella in basso, senza finirci sopra (gli elenchi a comparsa seguono il loro
                // campo e possono coprirle: non contano)
                let popup = ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.order == egui::Order::Foreground));
                if app.screen_overflow.max_elem() > 1.0 && !popup {
                    let (id, area) = app.screen_area.unwrap();
                    let around = |shapes: &[egui::epaint::ClippedShape]| -> Vec<String> { ui::headless::uncovered(shapes).into_iter().filter(|(_, r)| !area.intersects(*r)).map(|(s, _)| s).collect() };
                    let scroll_to = |to: egui::Vec2| {
                        let mut state = egui::scroll_area::State::load(&ctx, id).unwrap_or_default();
                        state.offset = to;
                        state.store(&ctx, id);
                    };
                    let mut bars = Vec::new();
                    for (n, to) in [(2, egui::Vec2::ZERO), (4, app.screen_overflow)] {
                        scroll_to(to);
                        for _ in 0..n {
                            clock += 1.0;
                            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, h))), time: Some(clock), ..Default::default() };
                            let out = ctx.run(raw, |ctx| app.draw(ctx));
                            let seen = around(&out.shapes);
                            if to == egui::Vec2::ZERO {
                                bars = seen;
                                continue;
                            }
                            last.retain(|p| !p.starts_with("scorrendo in fondo"));
                            last.extend(ui::headless::overlaps_in_paint_order(&out.shapes, 1.5).into_iter().take(3).map(|(a, b)| format!("scorrendo in fondo «{}» copre «{}»", a, b)));
                            let gone: Vec<&str> = bars.iter().filter(|b| !seen.contains(b)).map(|b| b.as_str()).collect();
                            if !gone.is_empty() {
                                last.push(format!("scorrendo in fondo si coprono le barre: {}", gone.join(" | ")));
                            }
                        }
                    }
                    scroll_to(egui::Vec2::ZERO);
                }
                for p in last {
                    report.push((order, format!("{} a {}x{}: {}", name, w, h, p)));
                }
            }
        }
        (report, opened_places())
    }

    /// Finestre e menu aperti finora da questa prova (file e riga).
    fn opened_places() -> Vec<(String, u32)> {
        theme::OPENED.with_borrow(|o| o.iter().map(|l| (l.file().replace('\\', "/").rsplit_once("src/").map(|(_, f)| f.to_string()).unwrap_or_default(), l.line())).collect())
    }

    /// Fotografa le situazioni in `target/prove/foto`, per guardarle con gli occhi.
    /// OPENFATT_CASO: parti dei nomi separate da «|» (nessuna = tutte), OPENFATT_MISURE:
    /// "1366x768,800x480", OPENFATT_SCALA: pixel per punto.
    #[test]
    #[ignore = "solo diagnostica"]
    fn fotografie() {
        let var = |n: &str| std::env::var(n).unwrap_or_default();
        let (wanted, sizes) = (var("OPENFATT_CASO"), var("OPENFATT_MISURE"));
        let scale: f32 = var("OPENFATT_SCALA").parse().unwrap_or(1.0);
        let sizes: Vec<(f32, f32)> = if sizes.is_empty() { "1366x768" } else { &sizes }.split(',').filter_map(|m| m.split_once('x')).map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).collect();
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/prove/foto");
        std::fs::create_dir_all(&folder).unwrap();
        let n = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(4)).clamp(1, 12);
        std::thread::scope(|s| {
            for k in 0..n {
                let (wanted, sizes, folder) = (&wanted, &sizes, &folder);
                s.spawn(move || {
                    for (i, case) in cases().into_iter().enumerate().skip(k).step_by(n) {
                        if !wanted.is_empty() && !wanted.split('|').any(|w| case.name.contains(w)) {
                            continue;
                        }
                        let Ok((mut ui, mut app)) = case.open() else { continue };
                        ui.scale = scale;
                        for &(w, h) in sizes {
                            ui.size = egui::vec2(w, h);
                            let picture = ui.photo(&mut |x| app.draw(x));
                            picture.save(&folder.join(format!("{:03} {} {}x{}.png", i, crate::services::safe_name(&case.name), w, h)));
                        }
                    }
                });
            }
        });
    }

    /// Diagnostica: i campi di testo più stretti di 64 punti a 1600x900, con le scritte vicine
    /// (le caselle da spuntare sono quelle quadrate).
    #[test]
    #[ignore = "solo diagnostica"]
    fn campi_stretti() {
        fn walk(s: &egui::epaint::Shape, clip: egui::Rect, bg: egui::Color32, out: &mut Vec<egui::Rect>) {
            match s {
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|x| walk(x, clip, bg, out)),
                egui::epaint::Shape::Rect(r) if r.fill == bg && r.corner_radius.ne > 0 && r.rect.width() < 64.0 && r.rect.height() > 14.0 && r.rect.height() < 40.0 && clip.intersects(r.rect) => out.push(r.rect),
                _ => {}
            }
        }
        for case in cases() {
            let Ok((ui, mut app)) = case.open() else { continue };
            let mut last = None;
            for i in 0..4 {
                let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 900.0))), time: Some(ui.clock + i as f64 + 1.0), ..Default::default() };
                last = Some(ui.ctx.run(raw, |ctx| app.draw(ctx)));
            }
            let out = last.unwrap();
            let bg = ui.ctx.style().visuals.extreme_bg_color;
            let mut found = Vec::new();
            out.shapes.iter().for_each(|c| walk(&c.shape, c.clip_rect, bg, &mut found));
            let texts = ui::headless::places(&out.shapes);
            for r in found {
                let near: Vec<_> = texts.iter().filter(|t| (t.2 as f32) > r.min.y - 4.0 && (t.2 as f32) < r.max.y && (t.1 as f32) < r.max.x && (t.1 as f32) > r.min.x - 180.0).map(|t| t.0.as_str()).collect();
                eprintln!("STRETTO {:40} {:4.0},{:4.0} largo {:3.0} alto {:3.0} {:?}", case.name, r.min.x, r.min.y, r.width(), r.height(), near);
            }
        }
    }

    /// Diagnostica: le scritte che non sono alla stessa altezza del campo o del pulsante accanto.
    #[test]
    #[ignore = "solo diagnostica"]
    fn righe_storte() {
        let mut seen = std::collections::BTreeMap::new();
        for case in cases() {
            let Ok((ui, mut app)) = case.open() else { continue };
            for (n, (w, h)) in [(1366.0, 768.0), (1920.0, 1000.0)].into_iter().enumerate() {
                let mut last = None;
                for i in 0..4 {
                    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, h))), time: Some(ui.clock + (n * 4 + i) as f64 + 1.0), ..Default::default() };
                    last = Some(ui.ctx.run(raw, |ctx| app.draw(ctx)));
                }
                for (text, off, b) in ui::headless::crooked(&last.unwrap().shapes) {
                    seen.entry((text, (off * 10.0) as i32)).or_insert_with(Vec::new).push(format!("{} {}x{} {:.0},{:.0} {:.0}x{:.0}", case.name, w, h, b.min.x, b.min.y, b.width(), b.height()));
                }
            }
        }
        for ((text, off), cases) in seen {
            eprintln!("STORTA {:+5.1} {:46} ({}) {}", off as f32 / 10.0, text.chars().take(44).collect::<String>().replace('\n', " "), cases.len(), cases[0]);
        }
    }

    /// Diagnostica: le schermate che a una certa larghezza (OPENFATT_W) scorrono di lato, e la
    /// scritta che arriva più a destra.
    #[test]
    #[ignore = "solo diagnostica"]
    fn schermate_larghe() {
        for w in std::env::var("OPENFATT_W").unwrap_or("800,853,910,960,1024,1100".into()).split(',').filter_map(|x| x.parse::<f32>().ok()) {
            for case in cases() {
                let Ok((ui, mut app)) = case.open() else { continue };
                let mut out = None;
                for i in 0..6 {
                    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, 640.0))), time: Some(ui.clock + i as f64 + 1.0), ..Default::default() };
                    out = Some(ui.ctx.run(raw, |ctx| app.draw(ctx)));
                }
                if app.screen_overflow.x > 1.0 {
                    let mut last: Vec<_> = ui::headless::places(&out.unwrap().shapes).into_iter().filter(|p| p.1 > (w * 0.5) as i32).collect();
                    last.sort_by_key(|p| -p.1);
                    eprintln!("LARGA {} {:4.0} {} | {:?}", w, app.screen_overflow.x, case.name, last.iter().take(3).map(|p| format!("{} {}", p.1, p.0)).collect::<Vec<_>>());
                }
            }
        }
    }

    /// Diagnostica: le finestre che alle misure di OPENFATT_MISURE sono più alte del posto che
    /// hanno (e quindi scorrono), e di quanto.
    #[test]
    #[ignore = "solo diagnostica"]
    fn finestre_alte() {
        for m in std::env::var("OPENFATT_MISURE").unwrap_or("1280x640,1366x688".into()).split(',') {
            let (w, h) = m.split_once('x').map(|(w, h)| (w.parse::<f32>().unwrap(), h.parse::<f32>().unwrap())).unwrap();
            for case in cases() {
                let Ok((ui, mut app)) = case.open() else { continue };
                for i in 0..6 {
                    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, h))), time: Some(ui.clock + i as f64 + 1.0), ..Default::default() };
                    theme::TALL.take();
                    let _ = ui.ctx.run(raw, |ctx| app.draw(ctx));
                }
                for (title, more, fine) in theme::TALL.take() {
                    eprintln!("ALTA {} {:4.0} {} {} | {}", m, more, if fine { "      " } else { "SOTTO " }, title, case.name);
                }
            }
        }
    }

    /// Diagnostica: gli elenchi che a una certa larghezza (OPENFATT_W) scorrono di lato.
    #[test]
    #[ignore = "solo diagnostica"]
    fn elenchi_larghi() {
        for w in std::env::var("OPENFATT_W").unwrap_or("1280,1366".into()).split(',').filter_map(|x| x.parse::<f32>().ok()) {
            let mut seen = std::collections::BTreeMap::new();
            for case in cases() {
                let Ok((ui, mut app)) = case.open() else { continue };
                ui::grid::WIDE.take();
                for i in 0..4 {
                    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, 768.0))), time: Some(ui.clock + i as f64 + 1.0), ..Default::default() };
                    let _ = ui.ctx.run(raw, |ctx| app.draw(ctx));
                }
                for (grid, natural, room, wide) in ui::grid::WIDE.take().into_iter().rev().take(4) {
                    seen.entry((grid, natural as i32, room as i32, wide)).or_insert_with(Vec::new).push(case.name.clone());
                }
            }
            for ((grid, natural, room, wide), cases) in seen {
                eprintln!("LARGO {} {:28} {:5} {:5} {} {} ({})", w, grid, natural, room, if wide { "SCORRE" } else { "" }, cases[0], cases.len());
            }
        }
    }

    /// Diagnostica: dove finisce una scritta (OPENFATT_TESTO) nei fotogrammi di una situazione
    /// (OPENFATT_CASO), dieci per ogni misura di OPENFATT_MISURE ("800x480,800x640"), per
    /// capire cosa non sta ferma: certe cose succedono solo passando da una misura all'altra.
    #[test]
    #[ignore = "solo diagnostica"]
    fn dove_si_sposta() {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let sizes: Vec<(f32, f32)> = var("OPENFATT_MISURE").split(',').filter_map(|m| m.split_once('x')).filter_map(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).collect();
        for case in cases().into_iter().filter(|c| c.name == var("OPENFATT_CASO")) {
            let (ui, mut app) = case.open().unwrap();
            let (ctx, start, name) = (ui.ctx, ui.clock, case.name);
            let mut before = Vec::new();
            for i in 0..sizes.len() * 10 {
                let (w, h) = sizes[i / 10];
                let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, h))), time: Some(start + i as f64 + 1.0), ..Default::default() };
                let out = ctx.run(raw, |ctx| app.draw(ctx));
                let all = ui::headless::places(&out.shapes);
                // senza un testo preciso: le scritte comparse o spostate rispetto a prima
                let what: Vec<_> = if var("OPENFATT_TESTO").is_empty() { all.iter().filter(|p| !before.contains(*p)).collect() } else { all.iter().filter(|p| p.0.contains(&var("OPENFATT_TESTO"))).collect() };
                eprintln!("{} fotogramma {}: {:?}", name, i, what);
                before = all;
            }
        }
    }

    /// Diagnostica: le scritte che escono a destra della finestra o tagliate a sinistra (variabili OPENFATT_CASO, OPENFATT_W).
    #[test]
    #[ignore = "solo diagnostica"]
    fn chi_esce_a_destra() {
        let want = std::env::var("OPENFATT_CASO").unwrap_or_default();
        let w: f32 = std::env::var("OPENFATT_W").ok().and_then(|x| x.parse().ok()).unwrap_or(1280.0);
        for case in cases().into_iter().filter(|c| want.is_empty() || want.split(',').any(|x| c.name == x)) {
            let (ui, mut app) = case.open().unwrap();
            let (ctx, start, name) = (ui.ctx, ui.clock, case.name);
            let mut out = None;
            for i in 0..4 {
                let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, 720.0))), time: Some(start + i as f64 + 1.0), ..Default::default() };
                out = Some(ctx.run(raw, |ctx| app.draw(ctx)));
            }
            let mut t = Vec::new();
            let out = out.unwrap();
            fn rects(s: &egui::epaint::Shape, out: &mut Vec<egui::Rect>) {
                match s {
                    egui::epaint::Shape::Vec(v) => v.iter().for_each(|x| rects(x, out)),
                    other => out.push(other.visual_bounding_rect()),
                }
            }
            for c in &out.shapes {
                let mut rs = Vec::new();
                rects(&c.shape, &mut rs);
                for r in rs.iter().filter(|r| r.max.x > w - 8.5 && r.max.x < 10000.0) {
                    eprintln!("RETT {} | {:>6.0} {:>6.0} {:>6.0} {:>6.0} | clip {:>6.0}", name, r.min.x, r.min.y, r.max.x, r.max.y, c.clip_rect.max.x);
                }
            }
            for r in ui::headless::boxes_cut_on_the_right(&out.shapes) {
                eprintln!("DESTRA {} | {:>6.1} {:>6.1} {:>6.1} {:>6.1}", name, r.min.x, r.min.y, r.max.x, r.max.y);
            }
            for c in &out.shapes {
                let from = t.len();
                ui::headless::texts(std::slice::from_ref(&c.shape), egui::Rect::EVERYTHING, &mut t);
                for (s, r) in t[from..].iter().filter(|(_, r)| r.min.x < c.clip_rect.min.x - 1.0) {
                    eprintln!("SINISTRA {} | {:>6.0} {:>6.0} {:>6.0} | ritaglio da {:>6.0} | {}", name, r.min.x, r.min.y, r.max.x, c.clip_rect.min.x, s.chars().take(60).collect::<String>());
                }
            }
            for (s, r) in t.iter().filter(|(_, r)| r.max.x > w - 20.0) {
                eprintln!("ESCE {} | {:>6.0} {:>6.0} {:>6.0} | {}", name, r.min.x, r.min.y, r.max.x, s.chars().take(60).collect::<String>());
            }
        }
    }
}

/// Uscite con modifiche non salvate, cambio di archivio e chiusura durante un invio.
#[cfg(test)]
#[path = "tests_posta.rs"]
mod tests_posta;
#[cfg(test)]
#[path = "tests_copie.rs"]
mod tests_copie;

#[cfg(test)]
mod tests_uscite {
    use super::*;
    use crate::ui::headless::Headless;
    use egui::{ViewportCommand, ViewportEvent, ViewportId};
    use openfatt_core::model::Party;

    /// La domanda della finestra (il titolo c'è anche nella barra del documento).
    const ASK: &str = "Ci sono modifiche non salvate:";

    pub fn app() -> OpenFattApp {
        let mut app = OpenFattApp::with_parts(AppConfig::default(), crate::updates::Checker::for_tests(None), crate::backups::Manager::for_tests());
        let store = Store::open_in_memory().unwrap();
        crate::demo::populate(&store).unwrap();
        app.store = Some(store);
        app
    }

    fn invoice_id(a: &OpenFattApp) -> i64 {
        a.store.as_ref().unwrap().documents(&Default::default()).unwrap().into_iter().find(|d| d.kind == DocKind::Invoice).unwrap().id
    }

    /// Fattura nuova con il cliente scelto e non ancora salvata.
    fn unsaved_invoice(a: &mut OpenFattApp) {
        a.nav.push(Nav::NewDocument(DocKind::Invoice));
        a.handle_nav();
        let e = a.editor.as_mut().unwrap();
        e.doc.party = Party { name: "Cliente appena scritto".into(), ..Default::default() };
        e.dirty = true;
    }

    fn count(a: &OpenFattApp) -> usize {
        a.store.as_ref().unwrap().documents(&Default::default()).unwrap().len()
    }

    /// «Nuovo Doc.» dalla scheda di un cliente vale come sceglierlo nel documento: la fattura a
    /// un ente ha la scissione dei pagamenti, l'agente e il pagamento del cliente ci sono già.
    #[test]
    fn documento_nuovo_dalla_scheda_del_cliente() {
        let mut a = app();
        let store = a.store.as_ref().unwrap();
        let agent = store.agents(false).unwrap()[0].id;
        let mut pa = store.parties(&Default::default()).unwrap().into_iter().find(|p| p.is_pa).unwrap();
        pa.agent_id = Some(agent);
        let pa = store.save_party(&pa).unwrap();
        a.nav.push(Nav::NewDocumentFor(DocKind::Invoice, pa.id));
        a.handle_nav();
        let e = a.editor.as_ref().unwrap();
        assert!(a.screen == Screen::Editor && !e.dirty, "appena creato non c'è niente da salvare");
        assert_eq!((e.doc.party_id, e.doc.agent_id, e.doc.payment_id, e.doc.vat_liability.as_str()), (Some(pa.id), Some(agent), pa.default_payment_id, "S"));
        // si chiude senza domande e non lascia niente nell'archivio
        let n = count(&a);
        a.nav.push(Nav::CloseEditor);
        a.handle_nav();
        assert!(a.editor.is_none() && a.leave.is_none() && count(&a) == n);
        // un cliente eliminato intanto da un'altra postazione: il documento si apre lo stesso
        a.nav.push(Nav::NewDocumentFor(DocKind::Quote, 987654));
        a.handle_nav();
        assert!(a.editor.is_some() && a.msgs.list.iter().any(|m| m.text.contains("Scheda non trovata")));
    }

    /// Fatture e ZIP trascinati da una cartella aprono l'importazione; un altro file no. Mentre
    /// importa il programma non si chiude.
    #[test]
    fn file_trascinati_sul_programma() {
        let mut a = app();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let frame = |a: &mut OpenFattApp, over: &[&str], dropped: &[&str]| {
            let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0))), ..Default::default() };
            raw.hovered_files = over.iter().map(|p| egui::HoveredFile { path: Some(p.into()), ..Default::default() }).collect();
            raw.dropped_files = dropped.iter().map(|p| egui::DroppedFile { path: Some(p.into()), ..Default::default() }).collect();
            let out = ctx.run(raw, |ctx| a.draw(ctx));
            let shapes: Vec<egui::Shape> = out.shapes.into_iter().map(|c| c.shape).collect();
            crate::ui::headless::find_text(&shapes, "Rilasciare qui").is_some()
        };
        assert!(!frame(&mut a, &["C:/foto.jpg"], &[]));
        assert!(frame(&mut a, &["C:/portale.ZIP"], &[]), "mentre ci si passa sopra lo si dice");
        frame(&mut a, &[], &["C:/foto.jpg"]);
        assert!(!a.bulk.is_open());
        frame(&mut a, &[], &["C:/portale.ZIP"]);
        frame(&mut a, &[], &[]);
        assert!(a.bulk.is_open() && a.busy_job().is_none());
        a.bulk = crate::ui::bulkimport::Window::demo("in corso");
        assert!(a.busy_job().is_some());
    }

    /// La schermata usata per le catture degli articoli proposti li mostra davvero.
    #[test]
    fn articoli_proposti_nella_riga_appena_aperta() {
        let mut a = app();
        a.editor = Some(crate::ui::editor::Editor::demo_typing(a.store.as_ref().unwrap()));
        a.screen = Screen::Editor;
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut seen = Vec::new();
        for n in 0..12 {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0))), time: Some(n as f64 * 0.1), ..Default::default() };
            let out = ctx.run(raw, |ctx| a.draw(ctx));
            let shapes: Vec<egui::Shape> = out.shapes.into_iter().map(|c| c.shape).collect();
            seen.push(crate::ui::headless::find_text(&shapes, "per scegliere l'articolo").is_some());
        }
        assert!(seen[3..].iter().all(|x| *x), "{:?}", seen);
    }

    /// Un fotogramma con la richiesta di chiudere la finestra: i comandi mandati alla finestra.
    fn close_window(a: &mut OpenFattApp, ctx: &egui::Context) -> Vec<ViewportCommand> {
        let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0))), ..Default::default() };
        raw.viewports.entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close);
        let out = ctx.run(raw, |ctx| a.draw(ctx));
        out.viewport_output.get(&ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default()
    }

    /// Aprire un altro documento (o crearne uno) con modifiche non salvate chiede cosa farne:
    /// prima il documento a metà spariva senza dirlo.
    #[test]
    fn documento_a_meta_non_si_perde() {
        let mut a = app();
        let mut ui = Headless::new();
        let before = count(&a);
        for (other, back) in [(Nav::NewDocument(DocKind::Quote), "nuovo"), (Nav::OpenDocument(invoice_id(&a)), "esistente"), (Nav::CloseEditor, "chiuso"), (Nav::Go(Screen::Home), "schermata")] {
            unsaved_invoice(&mut a);
            a.nav.push(other);
            ui.settle(&mut |c| a.draw(c));
            assert!(ui.shows(ASK) && ui.shows("Fattura (nuova)"), "{}", back);
            assert_eq!(a.editor.as_ref().unwrap().doc.party.name, "Cliente appena scritto");
            // "Annulla" lascia tutto com'era
            ui.click_on_top("\u{E4F6}Annulla", &mut |c| a.draw(c));
            assert!(!ui.shows(ASK) && a.editor.as_ref().is_some_and(|e| e.dirty), "{}", back);
            // "Non salvare" prosegue
            a.nav.push(match back {
                "nuovo" => Nav::NewDocument(DocKind::Quote),
                "esistente" => Nav::OpenDocument(invoice_id(&a)),
                "chiuso" => Nav::CloseEditor,
                _ => Nav::Go(Screen::Home),
            });
            ui.click("Non salvare", &mut |c| a.draw(c));
            let kind = a.editor.as_ref().map(|e| e.doc.kind);
            match back {
                "nuovo" => assert_eq!(kind, Some(DocKind::Quote)),
                "esistente" => assert_eq!(a.editor.as_ref().map(|e| e.doc.id), Some(invoice_id(&a))),
                _ => assert!(kind.is_none() && a.screen != Screen::Editor),
            }
            assert_eq!(count(&a), before);
        }
        // "Salva e continua" registra il documento e apre l'altro
        unsaved_invoice(&mut a);
        a.nav.push(Nav::NewDocument(DocKind::Quote));
        ui.click("Salva e continua", &mut |c| a.draw(c));
        assert_eq!(a.editor.as_ref().map(|e| e.doc.kind), Some(DocKind::Quote));
        assert_eq!(count(&a), before + 1);
    }

    /// Impostazioni modificate e non salvate: si avvisa cambiando schermata, le modifiche restano
    /// e all'uscita si possono salvare.
    #[test]
    fn impostazioni_a_meta_non_si_perdono() {
        let mut a = app();
        let mut ui = Headless::new();
        a.nav.push(Nav::SettingsTab("Azienda"));
        ui.settle(&mut |c| a.draw(c));
        a.settings.demo_edit(a.store.as_ref().unwrap(), "0425 000000");
        a.nav.push(Nav::Go(Screen::Home));
        ui.settle(&mut |c| a.draw(c));
        assert!(a.screen == Screen::Home && a.msgs.list.iter().any(|m| m.text.contains("nelle opzioni (Azienda)")));
        // tornando con un collegamento a un'altra scheda la modifica c'è ancora
        a.nav.push(Nav::MailSettings);
        ui.settle(&mut |c| a.draw(c));
        assert_eq!(a.settings.unsaved(), ["Azienda"]);
        assert!(close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows(ASK) && ui.shows("opzioni: Azienda"));
        ui.click("Salva e continua", &mut |c| a.draw(c));
        assert_eq!(a.store.as_ref().unwrap().company().unwrap().phone, "0425 000000");
        assert!(a.settings.unsaved().is_empty());
        // "Non salvare" le lascia perdere
        a.settings.demo_edit(a.store.as_ref().unwrap(), "0425 111111");
        assert!(close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        ui.settle(&mut |c| a.draw(c));
        ui.click("Non salvare", &mut |c| a.draw(c));
        assert!(a.settings.unsaved().is_empty());
        assert_eq!(a.store.as_ref().unwrap().company().unwrap().phone, "0425 000000");
    }

    /// Lo stesso documento richiesto da un elenco o dalla ricerca non si rilegge sopra le
    /// modifiche; "Annulla le modifiche" invece sì.
    #[test]
    fn stesso_documento_resta_come_lo_si_sta_scrivendo() {
        let mut a = app();
        let id = invoice_id(&a);
        a.nav.push(Nav::OpenDocument(id));
        a.handle_nav();
        let e = a.editor.as_mut().unwrap();
        e.doc.notes = "Nota ancora da salvare".into();
        e.dirty = true;
        a.screen = Screen::Dues;
        a.nav.push(Nav::OpenDocument(id));
        a.handle_nav();
        assert!(a.leave.is_none() && a.screen == Screen::Editor);
        assert_eq!(a.editor.as_ref().unwrap().doc.notes, "Nota ancora da salvare");
        a.nav.push(Nav::DocumentPayment(id, true));
        a.handle_nav();
        assert_eq!(a.editor.as_ref().unwrap().doc.notes, "Nota ancora da salvare");
        a.editor.as_mut().unwrap().dirty = false;
        a.nav.push(Nav::OpenDocument(id));
        a.handle_nav();
        assert_ne!(a.editor.as_ref().unwrap().doc.notes, "Nota ancora da salvare");
    }

    /// La finestra non si chiude sopra le modifiche: chiede, e si chiude solo dopo la risposta.
    #[test]
    fn chiusura_della_finestra() {
        let mut a = app();
        let mut ui = Headless::new();
        // senza modifiche: nessun ostacolo (le copie di sicurezza qui sono spente)
        assert!(!close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        unsaved_invoice(&mut a);
        assert!(close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows(ASK));
        ui.click("Salva e continua", &mut |c| a.draw(c));
        assert!(a.leave.is_none() && !a.editor.as_ref().unwrap().dirty);
        assert!(!close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        // una scheda cliente modificata e una vendita al banco a metà contano allo stesso modo
        let s = a.store.as_ref().unwrap();
        a.counter = ui::counter::State::demo(s);
        assert!(close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("vendita al banco in corso (3 righe)") && !ui.shows("Salva e continua"));
        ui.click("Continua senza", &mut |c| a.draw(c));
        assert_eq!(a.counter.cart_len(), 0);
        // programma bloccato: si avvisa senza dire di chi sono le modifiche
        unsaved_invoice(&mut a);
        a.needs_login = true;
        assert!(close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Il programma è bloccato") && !ui.shows("Fattura (nuova)") && !ui.shows("Salva e continua"));
    }

    /// Chiudendo si fa la copia di sicurezza, e intanto il programma si può usare: se si comincia
    /// un documento o parte un invio, finita la copia si torna a chiedere invece di chiudere.
    #[test]
    fn lavoro_cominciato_durante_la_copia() {
        let mut a = app();
        let mut ui = Headless::new();
        let (job, end) = crate::backups::Running::for_tests("Verifica della copia...");
        (a.closing, a.backups.job) = (true, Some(job));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Verifica della copia...") && ui.shows("Chiudi senza attendere") && ui.shows("Torna al programma"));
        unsaved_invoice(&mut a);
        end.send(Default::default()).unwrap();
        ui.settle(&mut |c| a.draw(c));
        assert!(!a.closing && !a.force_quit, "non si chiude sopra il documento");
        assert!(close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows(ASK));
        ui.click("Non salvare", &mut |c| a.draw(c));
        // la stessa cosa con un invio, se non si è già deciso di non aspettarlo
        a.pec_busy = Some("Lettura della casella PEC...".into());
        a.closing = true;
        ui.settle(&mut |c| a.draw(c));
        assert!(!a.closing && !a.force_quit);
        (a.closing, a.quit_wait) = (true, Some(QuitWait::Now));
        ui.settle(&mut |c| a.draw(c));
        assert!(a.force_quit);
        // tornando al programma la copia continua e la scelta di prima non vale più
        (a.force_quit, a.pec_busy) = (false, None);
        let (job, _end) = crate::backups::Running::for_tests("Verifica della copia...");
        (a.closing, a.backups.job, a.update_after_exit) = (true, Some(job), Some("C:/installatore.exe".into()));
        ui.click("Torna al programma", &mut |c| a.draw(c));
        assert!(!a.closing && a.backups.running() && a.quit_wait.is_none() && a.update_after_exit.is_none());
    }

    /// Durante un invio PEC non si cambia archivio (l'esito finirebbe in quello sbagliato) e la
    /// chiusura aspetta; se l'invio non riesce il programma resta aperto con il messaggio.
    #[test]
    fn invio_in_corso() {
        let mut a = app();
        let mut ui = Headless::new();
        a.pec_busy = Some("Invio di IT01234567890_00001.xml allo SdI...".into());
        a.nav.push(Nav::CloseArchive);
        a.handle_nav();
        assert!(a.store.is_some());
        assert!(a.msgs.list.iter().any(|m| m.text.contains("attendere la fine del lavoro in corso")));
        assert!(close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Ancora un momento"));
        // l'esito arriva ed è negativo: non ci si chiude sopra
        a.pec_tx.send(PecJobResult::Sent { einvoice_id: 1, result: Err(openfatt_pec::PecError::Smtp("casella piena".into())) }).unwrap();
        ui.settle(&mut |c| a.draw(c));
        assert!(a.pec_busy.is_none() && a.quit_wait.is_none() && !ui.shows("Ancora un momento"));
        assert!(a.msgs.list.iter().any(|m| m.text.contains("casella piena")));
        // con "Chiudi comunque" non si aspetta
        a.pec_busy = Some("Lettura della casella PEC...".into());
        close_window(&mut a, &ui.ctx);
        ui.click("Chiudi comunque", &mut |c| a.draw(c));
        assert!(!close_window(&mut a, &ui.ctx).contains(&ViewportCommand::CancelClose));
    }

    /// Cambiando archivio non resta nulla di quello di prima, e il documento aperto torna
    /// libero per le altre postazioni.
    #[test]
    fn cambio_di_archivio() {
        let dir = crate::config::documents_dir().join("cambio");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (one, two) = (dir.join("uno.gadb"), dir.join("due.gadb"));
        let mut a = app();
        a.nav.push(Nav::NewArchive(one.clone()));
        a.handle_nav();
        // i nuovi archivi stampano il QR per il bonifico
        assert!(crate::printing::settings(a.store.as_ref().unwrap()).pay_qr);
        let s = a.store.as_ref().unwrap();
        s.save_party(&Party { name: "Solo nel primo archivio".into(), role: PartyRole::Customer, ..Default::default() }).unwrap();
        let mut d = openfatt_core::model::Document::new(DocKind::Quote);
        d.party = Party { name: "Rossi".into(), ..Default::default() };
        let d = s.save_document(&d).unwrap();
        a.screen = Screen::Parties(PartyRole::Customer);
        let mut ui = Headless::new();
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Solo nel primo archivio"));
        a.vat = ui::vat::State::on_tab(ui::vat::Tab::Margin);
        a.nav.push(Nav::OpenDocument(d.id));
        a.handle_nav();
        let other = Store::open(&one).unwrap();
        other.start_session("altra postazione").unwrap();
        assert!(other.acquire_lock("document", d.id).unwrap().is_some(), "aperto da questa postazione");
        // un documento nuovo libera quello aperto prima
        a.nav.push(Nav::NewDocument(DocKind::Quote));
        a.handle_nav();
        assert!(other.acquire_lock("document", d.id).unwrap().is_none(), "restava bloccato");
        drop(other);
        a.nav.push(Nav::NewArchive(two.clone()));
        a.handle_nav();
        a.screen = Screen::Parties(PartyRole::Customer);
        ui.settle(&mut |c| a.draw(c));
        assert!(!ui.shows("Solo nel primo archivio"), "elenco dell'archivio di prima");
        a.close_store();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// La vendita in corso resta, anche passando dai corrispettivi o rileggendo l'archivio.
    #[test]
    fn vendita_in_corso_resta() {
        let mut a = app();
        a.counter = ui::counter::State::demo(a.store.as_ref().unwrap());
        a.nav.push(Nav::CounterTab("corrispettivi"));
        a.handle_nav();
        assert_eq!((a.counter.cart_len(), a.screen), (3, Screen::Counter));
        a.nav.push(Nav::Refresh);
        a.handle_nav();
        assert_eq!(a.counter.cart_len(), 3);
    }
}

/// Cestino e cronologia usati come li usa una persona.
#[cfg(test)]
mod tests_ripristino {
    use super::tests_uscite::app;
    use super::*;
    use crate::ui::headless::Headless;
    use openfatt_core::dec;
    use openfatt_store::DocFilter;

    fn quote(a: &OpenFattApp) -> openfatt_core::model::Document {
        let s = a.store.as_ref().unwrap();
        let id = s.documents(&DocFilter { kinds: vec![DocKind::Quote], ..Default::default() }).unwrap()[0].id;
        s.duplicate_document(id, None).unwrap()
    }

    #[test]
    fn documento_dal_cestino() {
        let mut a = app();
        let d = quote(&a);
        let mut ui = Headless::new();
        a.nav.push(Nav::Go(Screen::Extra(ui::business::Extra::Trash)));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Il cestino è vuoto"));
        a.store.as_ref().unwrap().delete_document(d.id).unwrap();
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Preventivo n. ") && ui.shows("1 voce"));
        ui.click_on_top(&format!("{}Ripristina", theme::icon::ARROW_COUNTER_CLOCKWISE), &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        assert_eq!(a.screen, Screen::Editor);
        assert_eq!(a.editor.as_ref().unwrap().doc.id, d.id);
        // eliminato per sempre: prima si conferma
        a.nav.push(Nav::CloseEditor);
        a.handle_nav();
        a.store.as_ref().unwrap().delete_document(d.id).unwrap();
        a.nav.push(Nav::Go(Screen::Extra(ui::business::Extra::Trash)));
        ui.settle(&mut |c| a.draw(c));
        ui.click_on_top(&format!("{}  Elimina", theme::icon::TRASH), &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Eliminare per sempre «Preventivo n. "));
        assert_eq!(a.store.as_ref().unwrap().trash_items().unwrap().len(), 1);
        ui.click_on_top(&format!("{}  Conferma", theme::icon::CHECK), &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        assert!(a.store.as_ref().unwrap().trash_items().unwrap().is_empty() && ui.shows("Il cestino è vuoto"));
    }

    #[test]
    fn versione_precedente_di_un_documento() {
        let mut a = app();
        let d = quote(&a);
        let qty = d.lines[0].qty;
        let mut ui = Headless::new();
        a.nav.push(Nav::OpenDocument(d.id));
        ui.settle(&mut |c| a.draw(c));
        let changed = openfatt_core::model::Document { notes: "Nota nuova".into(), ..d.clone() };
        let changed = {
            let mut c = changed;
            c.lines[0].qty = qty + dec!(7);
            a.store.as_ref().unwrap().save_document(&c).unwrap()
        };
        a.editor.as_mut().unwrap().doc = changed;
        a.editor.as_mut().unwrap().show_history();
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Cronologia di Preventivo") && ui.shows("Note cambiate") && ui.shows("quantità da"));
        // con modifiche non salvate chiede prima di perderle
        a.editor.as_mut().unwrap().dirty = true;
        let back = format!("{}Torna a prima", theme::icon::CLOCK_COUNTER_CLOCKWISE);
        ui.click_on_top(&back, &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("si perdono. Continuare?"));
        ui.click_on_top("\u{E4F6}Annulla", &mut |c| a.draw(c));
        assert_eq!(a.editor.as_ref().unwrap().doc.notes, "Nota nuova");
        a.editor.as_mut().unwrap().dirty = false;
        ui.settle(&mut |c| a.draw(c));
        ui.click_on_top(&back, &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        let e = a.editor.as_ref().unwrap();
        assert!(e.dirty && e.doc.lines[0].qty == qty && e.doc.notes == d.notes);
        assert!(!ui.shows("Cronologia di Preventivo"));
        // l'archivio cambia solo salvando
        assert_eq!(a.store.as_ref().unwrap().document(d.id).unwrap().notes, "Nota nuova");
    }

    /// Un documento emesso con modifiche non salvate: riportandolo in bozza le modifiche
    /// restano (prima si perdevano senza dirlo).
    #[test]
    fn in_bozza_con_le_modifiche() {
        let mut a = app();
        let d = quote(&a);
        let d = a.store.as_ref().unwrap().issue_document(d.id).unwrap();
        a.nav.push(Nav::OpenDocument(d.id));
        a.handle_nav();
        let mut ui = Headless::new();
        ui.settle(&mut |c| a.draw(c));
        let e = a.editor.as_mut().unwrap();
        e.doc.notes = "Scritta e non salvata".into();
        e.dirty = true;
        ui.click(theme::icon::DOTS_THREE, &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        ui.click("Riporta in bozza", &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        let e = a.editor.as_mut().unwrap();
        assert_eq!((e.doc.status, e.doc.notes.as_str(), e.dirty), (openfatt_core::model::DocStatus::Draft, "Scritta e non salvata", true));
        let store = a.store.as_ref().unwrap();
        let e = a.editor.as_mut().unwrap();
        assert!(e.save(&mut Ctx { store, msgs: &mut a.msgs, nav: &mut a.nav }));
        assert_eq!(store.document(d.id).unwrap().notes, "Scritta e non salvata");
        // un numero scritto male non si scarta in silenzio
        e.manual_number = "12/B".into();
        assert!(!e.save(&mut Ctx { store, msgs: &mut a.msgs, nav: &mut a.nav }));
        assert!(a.msgs.list.iter().any(|m| m.text.contains("Il numero \"12/B\" non va bene")));
    }

    /// Più documenti alla volta: un messaggio solo, con il motivo per quelli non riusciti.
    #[test]
    fn piu_documenti_un_messaggio() {
        let mut a = app();
        let s = a.store.as_ref().unwrap();
        let before = s.documents(&DocFilter { kinds: vec![DocKind::Quote], ..Default::default() }).unwrap().len();
        a.nav.push(Nav::Go(Screen::Documents(ui::DocGroup::Quotes)));
        a.docs = Default::default();
        let mut ui = Headless::new();
        ui.settle(&mut |c| a.draw(c));
        let ids: Vec<i64> = a.store.as_ref().unwrap().documents(&DocFilter { kinds: vec![DocKind::Quote], ..Default::default() }).unwrap().iter().map(|d| d.id).collect();
        a.docs.select(&ids);
        ui.settle(&mut |c| a.draw(c));
        ui.click_on_top(&format!("{}  Elimina", theme::icon::TRASH), &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        assert!(ui.shows("Resta nel cestino (Archivi > Cestino)"));
        ui.click_on_top(&format!("{}  Conferma", theme::icon::CHECK), &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
        let left = a.store.as_ref().unwrap().documents(&DocFilter { kinds: vec![DocKind::Quote], ..Default::default() }).unwrap().len();
        let gone = before - left;
        assert!(gone > 0);
        let ok = a.msgs.list.iter().filter(|m| matches!(m.kind, ui::MsgKind::Ok) && m.text.contains("nel cestino")).count();
        assert_eq!(ok, 1, "{:?}", a.msgs.list.iter().map(|m| m.text.clone()).collect::<Vec<_>>());
        assert_eq!(a.store.as_ref().unwrap().trash_items().unwrap().len(), gone);
        assert_eq!(left > 0, a.msgs.list.iter().any(|m| matches!(m.kind, ui::MsgKind::Err)));
    }
}

/// Errori imprevisti e lavoro ritrovato dopo una chiusura improvvisa.
#[cfg(test)]
mod tests_ripresa {
    use super::*;
    use crate::ui::headless::Headless;
    use openfatt_core::model::{DocLine, Document, Party};
    use rust_decimal::Decimal;

    thread_local! {
        /// Schermata che in questa prova va in errore ogni volta che si disegna, e quante volte.
        static BROKEN: std::cell::Cell<Option<(Screen, u32)>> = const { std::cell::Cell::new(None) };
    }

    pub fn fail_on(screen: Screen) {
        if let Some((s, n)) = BROKEN.get().filter(|(s, n)| *s == screen && *n > 0) {
            BROKEN.set(Some((s, n - 1)));
            panic!("errore di prova nella schermata {:?}", s);
        }
    }

    /// Archivio dimostrativo su disco, in una cartella sua.
    pub fn archive(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openfatt-prove-{}", std::process::id())).join("ripresa").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Azienda.gadb");
        crate::demo::populate(&Store::open(&path).unwrap()).unwrap();
        path
    }

    pub fn open(path: &std::path::Path) -> OpenFattApp {
        let mut a = OpenFattApp::with_parts(AppConfig::default(), crate::updates::Checker::for_tests(None), crate::backups::Manager::for_tests());
        a.open_archive(path.to_path_buf());
        a.keep_work(true);
        a
    }

    fn write_invoice(a: &mut OpenFattApp) {
        let mut d = Document::new(DocKind::Invoice);
        d.party = Party { name: "Cliente a metà".into(), ..Default::default() };
        d.lines = vec![DocLine { description: "Riga scritta e non salvata".into(), qty: Decimal::ONE, unit_price: Decimal::from(120), ..Default::default() }];
        a.nav.push(Nav::EditDocument(d));
        a.handle_nav();
        a.editor.as_mut().unwrap().dirty = true;
    }

    const RESUME: &str = "Lavoro da riprendere";

    #[test]
    fn chiusura_improvvisa() {
        let path = archive("nuovo");
        let mut a = open(&path);
        write_invoice(&mut a);
        a.counter.resume(crate::ui::counter::Draft { cart: vec![DocLine { description: "Sedia".into(), qty: Decimal::TWO, unit_price: Decimal::from(30), ..Default::default() }], ..Default::default() });
        a.keep_work(true);
        // un secondo programma aperto intanto non propone il lavoro di quello vivo
        let mut other = open(&path);
        assert!(other.keeper.offer().is_none());
        other.close_store();
        // il programma sparisce senza chiudere niente
        drop(a);
        let mut b = open(&path);
        let mut ui = Headless::new();
        ui.settle(&mut |c| b.frame(c));
        assert!(ui.shows(RESUME) && ui.shows("Fattura (nuova) · Cliente a metà · 1 riga") && ui.shows("vendita al banco · 1 riga"));
        // "Più tardi": alla prossima apertura si ritrova
        ui.click_on_top("Più tardi", &mut |c| b.frame(c));
        assert!(!ui.shows(RESUME));
        b.close_store();
        drop(b);
        let mut b = open(&path);
        ui.settle(&mut |c| b.frame(c));
        ui.click_on_top(&format!("{}  Riprendi", theme::icon::ARROW_COUNTER_CLOCKWISE), &mut |c| b.frame(c));
        let e = b.editor.as_ref().unwrap();
        assert!(e.dirty && e.doc.id == 0 && e.doc.lines[0].description == "Riga scritta e non salvata");
        assert_eq!((b.screen, b.counter.cart_len()), (Screen::Editor, 1));
        // adesso è del programma nuovo: se si chiude male anche questo si ritrova ancora
        drop(b);
        let mut b = open(&path);
        assert_eq!(b.keeper.offer().unwrap().things().len(), 2);
        ui.settle(&mut |c| b.frame(c));
        ui.click_on_top(&format!("{}Butta via", theme::icon::TRASH), &mut |c| b.frame(c));
        assert!(b.keeper.offer().is_none() && b.editor.is_none());
        b.close_store();
        // chiuso regolarmente: niente da riprendere
        assert!(open(&path).keeper.offer().is_none());
    }

    /// Documento già in archivio: si riprende con le sue modifiche, anche se risultava aperto
    /// dal programma sparito; se intanto è cambiato si può solo leggere.
    #[test]
    fn documento_esistente() {
        let path = archive("esistente");
        let mut a = open(&path);
        let id = a.store.as_ref().unwrap().documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Quote], ..Default::default() }).unwrap()[0].id;
        a.nav.push(Nav::OpenDocument(id));
        a.handle_nav();
        let e = a.editor.as_mut().unwrap();
        e.doc.notes = "Nota non salvata".into();
        e.dirty = true;
        a.keep_work(true);
        drop(a);
        let mut b = open(&path);
        b.resume_work();
        let e = b.editor.as_mut().unwrap();
        assert_eq!((e.doc.id, e.doc.notes.as_str(), e.dirty), (id, "Nota non salvata", true));
        let store = b.store.as_ref().unwrap();
        assert!(e.save(&mut Ctx { store, msgs: &mut b.msgs, nav: &mut b.nav }), "{:?}", b.msgs.list.last().map(|m| m.text.clone()));
        assert_eq!(store.document(id).unwrap().notes, "Nota non salvata");
        // adesso il documento cambia dopo la chiusura improvvisa
        e.doc.notes = "Altra nota non salvata".into();
        e.dirty = true;
        b.keep_work(true);
        drop(b);
        {
            let s = Store::open(&path).unwrap();
            let mut d = s.document(id).unwrap();
            d.notes = "Cambiata da un collega".into();
            s.save_document(&d).unwrap();
        }
        let mut c = open(&path);
        c.resume_work();
        let mut ui = Headless::new();
        ui.settle(&mut |x| c.frame(x));
        let e = c.editor.as_ref().unwrap();
        assert!(!e.dirty && e.doc.notes == "Altra nota non salvata" && ui.shows("nel frattempo il documento è stato modificato"));
        assert_eq!(c.store.as_ref().unwrap().document(id).unwrap().notes, "Cambiata da un collega");
        // si può solo leggere: resta da parte finché non lo si butta via
        drop(c);
        let mut b = open(&path);
        assert_eq!(b.keeper.offer().unwrap().things().len(), 1);
        b.keeper.done();
        drop(b);
        assert!(open(&path).keeper.offer().is_none());
    }

    /// Documento eliminato da un collega dopo la chiusura improvvisa: torna come nuovo, e si salva
    /// anche se le sue righe di prima sono ancora nell'archivio (ripristinato dal cestino).
    #[test]
    fn documento_eliminato_intanto() {
        let path = archive("eliminato");
        let mut a = open(&path);
        let id = a.store.as_ref().unwrap().documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Quote], ..Default::default() }).unwrap()[0].id;
        a.nav.push(Nav::OpenDocument(id));
        a.handle_nav();
        let e = a.editor.as_mut().unwrap();
        (e.doc.notes, e.dirty) = ("Nota non salvata".into(), true);
        a.keep_work(true);
        drop(a);
        let s = Store::open(&path).unwrap();
        let lines = s.document(id).unwrap().lines.len();
        s.revert_to_draft(id).unwrap();
        s.delete_document(id).unwrap();
        let mut b = open(&path);
        b.resume_work();
        s.restore_from_trash(s.trash_items().unwrap()[0].id).unwrap();
        let e = b.editor.as_mut().unwrap();
        assert!(e.dirty && e.doc.id == 0 && e.doc.number.is_none() && e.doc.lines.len() == lines);
        let store = b.store.as_ref().unwrap();
        assert!(e.save(&mut Ctx { store, msgs: &mut b.msgs, nav: &mut b.nav }), "{:?}", b.msgs.list.last().map(|m| m.text.clone()));
        assert!(e.doc.id != id && store.document(e.doc.id).unwrap().notes == "Nota non salvata" && store.document(id).is_ok());
    }

    /// Salvato (o chiuso) il documento, quello messo da parte sparisce subito: dopo una chiusura
    /// improvvisa si sarebbe proposto di riprendere un lavoro già finito.
    #[test]
    fn lavoro_gia_salvato() {
        let path = archive("salvato");
        let mut a = open(&path);
        let mut ui = Headless::new();
        write_invoice(&mut a);
        ui.settle(&mut |c| a.frame(c));
        a.keep_work(true);
        assert!(a.keeper.holding());
        assert!(a.save_all());
        ui.settle(&mut |c| a.frame(c));
        assert!(!a.keeper.holding());
        drop(a);
        assert!(open(&path).keeper.offer().is_none());
    }

    /// Un errore in una schermata non chiude il programma: la prima volta si resta lì, se si
    /// ripete si torna alla pagina iniziale con il documento messo da parte.
    #[test]
    fn una_schermata_in_errore() {
        let path = archive("errore");
        let mut a = open(&path);
        let mut ui = Headless::new();
        a.screen = Screen::Products;
        BROKEN.set(Some((Screen::Products, 1)));
        ui.settle(&mut |c| a.frame(c));
        assert!(a.screen == Screen::Products && ui.shows("Errore imprevisto") && ui.shows("prima di ripeterla, controllare"));
        a.msgs.dialog = None;
        a.faults.clear();
        write_invoice(&mut a);
        BROKEN.set(Some((Screen::Editor, 100)));
        ui.settle(&mut |c| a.frame(c));
        assert!(a.screen == Screen::Home && a.editor.is_none());
        BROKEN.set(None);
        a.msgs.dialog = None;
        ui.settle(&mut |c| a.frame(c));
        assert!(ui.shows(RESUME) && ui.shows("Fattura (nuova) · Cliente a metà · 1 riga"));
        ui.click_on_top(&format!("{}  Riprendi", theme::icon::ARROW_COUNTER_CLOCKWISE), &mut |c| a.frame(c));
        assert_eq!(a.editor.as_ref().unwrap().doc.party.name, "Cliente a metà");
        // anche la pagina iniziale in errore: non resta che chiudere (e la causa non si perde)
        a.screen = Screen::Home;
        a.faults.clear();
        BROKEN.set(Some((Screen::Home, 100)));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ui.settle(&mut |c| a.frame(c))));
        assert!(r.is_err());
        BROKEN.set(None);
    }
}
