//! Schermate e componenti dell'interfaccia.

pub mod agenda;
pub mod appearance;
pub mod agents;
pub mod backup;
pub mod bank;
pub mod barcode;
pub mod bulkimport;
pub mod business;
pub mod calendar;
pub mod cards;
pub mod checkup;
pub mod colors;
pub mod conservation;
pub mod counter;
pub mod dark;
pub mod deferred;
pub mod donation;
pub mod documents;
pub mod edited;
pub mod editor;
pub mod einvoices;
pub mod forecast;
pub mod grid;
pub mod home;
pub mod inventory;
pub mod layout_editor;
pub mod linetools;
pub mod ledger;
pub mod mail;
pub mod palette;
pub mod parties;
pub mod pinned;
pub mod positions;
#[cfg(test)]
pub mod headless;
#[cfg(test)]
pub mod picture;
pub mod history;
pub mod payments;
pub mod pricelists;
pub mod print;
pub mod products;
pub mod quick;
pub mod settings;
pub mod shop;
pub mod statement;
pub mod stats;
pub mod shell;
pub mod signature;
pub mod stock;
pub mod theme;
pub mod tools;
pub mod tracking;
pub mod vat;
pub mod vies;
pub mod users;
pub mod widgets;
pub mod accounting;
pub mod withholdings;
pub mod yearend;

use std::time::Instant;

use eframe::egui::{self, Color32};
use openfatt_core::model::{DocKind, PartyRole};
use openfatt_store::Store;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsgKind {
    Ok,
    Warn,
    Err,
}

pub struct Msg {
    pub kind: MsgKind,
    pub text: String,
    pub at: Instant,
}

#[derive(Default)]
pub struct Msgs {
    pub list: Vec<Msg>,
    /// messaggio lungo da mostrare in una finestra (es. elenco errori)
    pub dialog: Option<(String, String)>,
    /// messaggi lunghi arrivati mentre un altro era aperto: si leggono uno dopo l'altro
    waiting: std::collections::VecDeque<(String, String)>,
    /// Cose appena aperte di cui mostrare le note fissate.
    pub pins: Vec<pinned::PinRequest>,
}

impl Msgs {
    /// Chiede di mostrare le note fissate di un soggetto, articolo o documento appena aperto.
    pub fn pin(&mut self, entity: &'static str, id: i64, title: impl Into<String>) {
        if id > 0 {
            self.pins.push(pinned::PinRequest { entity, id, title: title.into() });
        }
    }
    pub fn ok(&mut self, t: impl Into<String>) {
        self.list.push(Msg { kind: MsgKind::Ok, text: t.into(), at: Instant::now() });
    }
    pub fn warn(&mut self, t: impl Into<String>) {
        self.list.push(Msg { kind: MsgKind::Warn, text: t.into(), at: Instant::now() });
    }
    pub fn err(&mut self, t: impl Into<String>) {
        let t = t.into();
        if t.lines().count() > 2 || t.len() > 160 {
            self.info_dialog("Attenzione", t.clone());
        }
        self.list.push(Msg { kind: MsgKind::Err, text: t.lines().next().unwrap_or("").to_string(), at: Instant::now() });
    }
    /// Messaggio lungo in una finestra. Se ce n'è già uno aperto aspetta il suo turno: prima lo
    /// sostituiva, e il primo non si poteva più leggere.
    pub fn info_dialog(&mut self, title: &str, t: impl Into<String>) {
        let new = (title.to_string(), t.into());
        if self.dialog.is_none() {
            self.dialog = Some(new);
        } else if self.dialog.as_ref() != Some(&new) && !self.waiting.contains(&new) {
            self.waiting.push_back(new);
            // un errore che si ripete da solo per ore non deve chiedere cento clic
            if self.waiting.len() > 10 {
                self.waiting.pop_front();
            }
        }
    }
    /// Registra l'esito di un'operazione che può fallire.
    pub fn check<T, E: std::fmt::Display>(&mut self, r: Result<T, E>, ok: &str) -> Option<T> {
        match r {
            Ok(v) => {
                if !ok.is_empty() {
                    self.ok(ok);
                }
                Some(v)
            }
            Err(e) => {
                self.err(e.to_string());
                None
            }
        }
    }

    fn expire(&mut self) {
        self.list.retain(|m| m.at.elapsed().as_secs() < if m.kind == MsgKind::Err { 9 } else { 5 });
    }

    /// Messaggio da mostrare nella barra di stato: l'ultimo ancora valido.
    /// Sta nella barra in fondo alla finestra e non copre i pulsanti delle schermate.
    pub fn current(&mut self) -> Option<&Msg> {
        self.expire();
        self.list.last()
    }

    /// Disegna il messaggio come etichetta colorata dentro la barra di stato.
    pub fn status_pill(ui: &mut egui::Ui, m: &Msg) {
        let (bg, fg) = match m.kind {
            MsgKind::Ok => (Color32::from_rgb(0xdc, 0xfa, 0xe5), Color32::from_rgb(0x04, 0x25, 0x0e)),
            MsgKind::Warn => (Color32::from_rgb(0xff, 0xf4, 0xd6), Color32::from_rgb(0x92, 0x40, 0x0e)),
            MsgKind::Err => (Color32::from_rgb(0xff, 0xed, 0xea), Color32::from_rgb(0x83, 0x1c, 0x1e)),
        };
        let ic = match m.kind {
            MsgKind::Ok => theme::icon::CHECK_CIRCLE,
            MsgKind::Warn => theme::icon::WARNING,
            MsgKind::Err => theme::icon::WARNING_CIRCLE,
        };
        // disegnata a mano: larga quanto il testo, accorciata con "..." se non c'è posto
        let (pad, gap) = (10.0, 6.0);
        let font = egui::FontId::proportional(12.5);
        let painter = ui.painter().clone();
        let icon = painter.layout_no_wrap(ic.to_string(), egui::FontId::proportional(14.0), fg);
        let room = ui.available_width().min(620.0) - 2.0 * pad - gap - icon.size().x;
        let mut text = m.text.clone();
        let mut galley = painter.layout_no_wrap(text.clone(), font.clone(), fg);
        let cut = galley.size().x > room;
        while galley.size().x > room && !text.is_empty() {
            text.pop();
            galley = painter.layout_no_wrap(format!("{}...", text.trim_end()), font.clone(), fg);
        }
        let size = egui::vec2(2.0 * pad + icon.size().x + gap + galley.size().x, 22.0);
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
        painter.rect_filled(rect, 11.0, bg);
        let x = rect.left() + pad;
        painter.galley(egui::pos2(x, rect.center().y - icon.size().y / 2.0), icon.clone(), fg);
        painter.galley(egui::pos2(x + icon.size().x + gap, rect.center().y - galley.size().y / 2.0), galley, fg);
        if cut {
            resp.on_hover_text(&m.text);
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        self.expire();
        if !self.list.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let mut close = false;
        if self.dialog.is_none() {
            self.dialog = self.waiting.pop_front();
        }
        if let Some((title, text)) = &self.dialog {
            crate::ui::theme::window(title.as_str()).resizable(true).default_width(560.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height((ctx.screen_rect().height() - 230.0).clamp(120.0, 420.0)).show(ui, |ui| {
                    ui.label(text.as_str());
                });
                ui.separator();
                let next = match self.waiting.len() {
                    0 => "Chiudi".to_string(),
                    n => format!("Avanti ({})", widgets::count(n, "altro messaggio", "altri messaggi")),
                };
                if theme::button(ui, if self.waiting.is_empty() { theme::icon::X } else { theme::icon::ARROW_RIGHT }, &next).clicked() {
                    close = true;
                }
            });
        }
        if close {
            self.dialog = None;
        }
    }
}

/// Gruppi di documenti mostrati nel menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocGroup {
    Quotes,
    Orders,
    DeliveryNotes,
    Invoices,
    Proforma,
    SelfInvoices,
    SupplierQuotes,
    SupplierOrders,
    GoodsReceipts,
    PurchaseInvoices,
    Production,
}

impl DocGroup {
    pub const SALES: [DocGroup; 6] = [DocGroup::Quotes, DocGroup::Orders, DocGroup::DeliveryNotes, DocGroup::Invoices, DocGroup::Proforma, DocGroup::SelfInvoices];
    pub const PURCHASES: [DocGroup; 4] = [DocGroup::SupplierQuotes, DocGroup::SupplierOrders, DocGroup::GoodsReceipts, DocGroup::PurchaseInvoices];

    pub fn kinds(self) -> Vec<DocKind> {
        match self {
            DocGroup::Quotes => vec![DocKind::Quote],
            DocGroup::Orders => vec![DocKind::CustomerOrder],
            DocGroup::DeliveryNotes => vec![DocKind::DeliveryNote],
            DocGroup::Invoices => vec![DocKind::Invoice, DocKind::AccompanyingInvoice, DocKind::CreditNote, DocKind::DebitNote, DocKind::DownPaymentInvoice, DocKind::Fee],
            DocGroup::Proforma => vec![DocKind::Proforma],
            DocGroup::SelfInvoices => vec![DocKind::SelfInvoice],
            DocGroup::SupplierQuotes => vec![DocKind::SupplierQuote],
            DocGroup::SupplierOrders => vec![DocKind::SupplierOrder],
            DocGroup::GoodsReceipts => vec![DocKind::GoodsReceipt],
            DocGroup::PurchaseInvoices => vec![DocKind::PurchaseInvoice, DocKind::PurchaseCreditNote],
            DocGroup::Production => vec![DocKind::Production],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DocGroup::Quotes => "Preventivi",
            DocGroup::Orders => "Ordini clienti",
            DocGroup::DeliveryNotes => "DDT",
            DocGroup::Invoices => "Fatture e note",
            DocGroup::Proforma => "Proforma",
            DocGroup::SelfInvoices => "Autofatture / integrazioni",
            DocGroup::SupplierQuotes => "Preventivi fornitori",
            DocGroup::SupplierOrders => "Ordini fornitori",
            DocGroup::GoodsReceipts => "Arrivi merce",
            DocGroup::PurchaseInvoices => "Fatture di acquisto",
            DocGroup::Production => "Produzione",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Home,
    Parties(PartyRole),
    Products,
    PriceLists,
    Documents(DocGroup),
    Counter,
    Editor,
    EInvoicesOut,
    EInvoicesIn,
    Dues,
    Cash,
    Bank,
    Vat,
    Stock,
    Inventory,
    Settings,
    Tools,
    Backup,
    /// Schermate delle funzioni avanzate (ricorrenti, agenti, statistiche, agenda...)
    Extra(business::Extra),
}

/// Richieste di navigazione o di lavoro prodotte dalle schermate.
#[derive(Clone)]
pub enum Nav {
    Go(Screen),
    /// Esce: il programma resta aperto e chiede di nuovo nome e password.
    Lock,
    OpenDocument(i64),
    NewDocument(DocKind),
    /// Documento nuovo per un cliente o fornitore, con tutto quello che dice la sua scheda.
    NewDocumentFor(DocKind, i64),
    EditDocument(openfatt_core::model::Document),
    CloseEditor,
    PecSend(i64),
    /// Invia più fatture allo SdI, una dopo l'altra.
    PecSendMany(Vec<i64>),
    PecFetch,
    PecTest(openfatt_pec::PecConfig, String),
    OpenArchive(std::path::PathBuf),
    /// Propone di ripristinare questa copia di sicurezza in un archivio nuovo (true = è stata
    /// scelta con «Apri»: si può ancora aprire così com'è).
    RestoreCopy(std::path::PathBuf, bool),
    NewArchive(std::path::PathBuf),
    CloseArchive,
    /// L'archivio è stato modificato da strumenti esterni: ricaricare le schermate.
    Refresh,
    /// Apre l'anagrafica indicata (dalla ricerca generale).
    FindParty(PartyRole, i64, String),
    /// Apre l'articolo indicato (dalla ricerca generale).
    FindProduct(i64, String),
    /// Vendita al banco su una scheda precisa ("cassa", "vendite", "corrispettivi").
    CounterTab(&'static str),
    /// Apre la finestra di composizione con uno o più messaggi da inviare.
    Mail(Vec<crate::mailer::Compose>),
    /// Verifica della casella email.
    MailTest(openfatt_pec::mail::SmtpAccount, String),
    /// Scadenzario, scheda dei solleciti.
    Reminders,
    /// Scadenzario su una vista precisa (tutti, entrate, uscite, da saldare).
    Payments(ledger::PayView),
    /// Impostazioni, scheda email e solleciti.
    MailSettings,
    /// Impostazioni, scheda banca e distinte.
    BankSettings,
    /// Distinte bancarie su una scheda precisa.
    BankTab(bank::Tab),
    /// Registri e liquidazione IVA su una scheda precisa.
    VatTab(vat::Tab),
    /// Prima nota con la finestra dei versamenti F24 aperta su anno e mese.
    F24(i32, u32),
    /// Impostazioni su una scheda precisa (nome in `settings::State::every_tab`).
    SettingsTab(&'static str),
    /// Agenda con questo impegno aperto (nuovo o da modificare).
    Appointment(openfatt_store::AgendaItem),
    /// Statistiche su una scheda precisa (3 = previsione di liquidità).
    StatsTab(u8),
    /// Finestra con le scorciatoie da tastiera.
    Shortcuts,
    /// Finestra delle etichette.
    Labels(Vec<crate::printing::LabelItem>),
    /// Impostazioni, scheda stampe.
    PrintSettings,
    /// Scadenzario con la finestra di incasso aperta su questa scadenza.
    PayDue(i64),
    /// Apre il documento sulla scheda Pagamento con la finestra di incasso (true = saldo,
    /// false = acconto).
    DocumentPayment(i64, bool),
    /// Finestra di incasso del documento aperto.
    EditorPayment(bool),
    /// Apre nel documento aperto la finestra "Includi documenti" (collaudi).
    EditorInclude,
    /// Apre nel preventivo aperto la finestra "Fattura d'acconto" (collaudi).
    EditorDownPayment,
    /// Animazioni dell'interfaccia accese o spente (preferenza della postazione).
    Motion(bool),
    /// Tema chiaro o scuro (preferenza della postazione).
    Look(dark::Look),
    /// Elenco dei DDT con la finestra della fatturazione differita aperta.
    DeferredInvoicing,
    /// Apre nell'elenco delle fatture elettroniche quella indicata.
    EInvoice(i64),
    /// Importa fatture elettroniche da questi file (senza file: la finestra che li fa scegliere).
    ImportInvoices(Vec<std::path::PathBuf>),
    /// Finestra "Aspetto dell'interfaccia" (colori, barra delle sezioni, finestre).
    Appearance,
}

pub struct Ctx<'a> {
    pub store: &'a Store,
    pub msgs: &'a mut Msgs,
    pub nav: &'a mut Vec<Nav>,
}

/// Elenco letto dall'archivio e tenuto in memoria finché l'archivio non cambia (anche da
/// un'altra postazione) o non cambiano i filtri: con decine di migliaia di righe evita di
/// rileggere tutto a ogni ridisegno della finestra.
pub struct Cache<K, V> {
    key: Option<(u64, K)>,
    value: Option<std::rc::Rc<V>>,
    /// Versione da passare alla griglia: cambia quando cambiano i dati.
    pub version: u64,
}

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Cache { key: None, value: None, version: 0 }
    }
}

impl<K: PartialEq + Clone, V> Cache<K, V> {
    pub fn get(&mut self, generation: u64, key: &K, load: impl FnOnce() -> V) -> std::rc::Rc<V> {
        let fresh = matches!(&self.key, Some((g, k)) if *g == generation && k == key);
        if !fresh || self.value.is_none() {
            self.value = Some(std::rc::Rc::new(load()));
            self.key = Some((generation, key.clone()));
            self.version = self.version.wrapping_add(1).max(1);
        }
        self.value.clone().unwrap()
    }
}

/// Interrogazione tenuta in memoria finché l'archivio (`generation`) e la `key` non
/// cambiano: le schermate la usano per tutto quello che leggono a ogni ridisegno, così
/// un movimento del mouse non rilegge l'archivio. Restituisce i dati e una versione da
/// passare alla griglia (`Grid.version`), che cambia solo quando cambiano i dati.
pub fn memo<K, V>(ctx: &egui::Context, id: impl std::hash::Hash, generation: u64, key: K, load: impl FnOnce() -> V) -> (std::sync::Arc<V>, u64)
where
    K: PartialEq + Clone + Send + Sync + 'static,
    V: Send + Sync + 'static,
{
    type Entry<K, V> = (u64, K, std::sync::Arc<V>, u64);
    let id = egui::Id::new(("memo", id));
    let old = ctx.data(|d| d.get_temp::<Entry<K, V>>(id));
    if let Some((g, k, v, ver)) = &old {
        if *g == generation && *k == key {
            return (v.clone(), *ver);
        }
    }
    let v = std::sync::Arc::new(load());
    let ver = old.map(|e| e.3).unwrap_or(0).wrapping_add(1).max(1);
    ctx.data_mut(|d| d.insert_temp(id, (generation, key, v.clone(), ver)));
    (v, ver)
}

/// Testo di ricerca "assestato": cambia solo quando chi scrive si ferma per un attimo, così
/// con archivi grandi non si rilegge l'elenco a ogni lettera digitata.
pub fn settled(ctx: &egui::Context, id: impl std::hash::Hash, text: &str) -> String {
    const PAUSE: f64 = 0.22;
    let id = egui::Id::new(("settled", id));
    let now = ctx.input(|i| i.time);
    // (testo attuale, momento dell'ultima modifica, testo assestato)
    let (live, at, done) = ctx.data(|d| d.get_temp::<(String, f64, String)>(id)).unwrap_or_else(|| (text.to_string(), f64::MIN, text.to_string()));
    let (at, done) = if live != text {
        (now, done)
    } else if done != text && now - at >= PAUSE {
        (at, text.to_string())
    } else {
        (at, done)
    };
    // svuotare la ricerca ha effetto subito
    let done = if text.trim().is_empty() { text.to_string() } else { done };
    if done != text {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((PAUSE - (now - at)).max(0.01)));
    }
    ctx.data_mut(|d| d.insert_temp(id, (text.to_string(), at, done.clone())));
    done
}

/// Area dei permessi a cui appartiene una schermata.
pub fn screen_area(s: Screen) -> openfatt_store::Area {
    use business::Extra;
    use openfatt_store::Area;
    match s {
        Screen::Home | Screen::Editor => Area::Sales,
        Screen::Parties(_) | Screen::Products | Screen::PriceLists => Area::Registry,
        Screen::Counter => Area::Counter,
        Screen::Documents(DocGroup::Production) => Area::Stock,
        Screen::Documents(g) if DocGroup::PURCHASES.contains(&g) => Area::Purchases,
        Screen::Documents(_) => Area::Sales,
        Screen::EInvoicesOut | Screen::EInvoicesIn => Area::EInvoice,
        Screen::Stock | Screen::Inventory => Area::Stock,
        Screen::Dues | Screen::Cash | Screen::Bank | Screen::Vat => Area::Accounting,
        Screen::Settings | Screen::Tools | Screen::Backup => Area::Settings,
        Screen::Extra(x) => match x {
            Extra::Recurring | Extra::Shop => Area::Sales,
            Extra::Cards => Area::Counter,
            Extra::Agents | Extra::Stats | Extra::Agenda => Area::Analysis,
            // chi ha accesso solo ad alcune aree vede solo le loro cose (regola dell'archivio)
            Extra::YearEnd | Extra::Trash | Extra::Checkup => Area::Settings,
            Extra::Conservation => Area::EInvoice,
        },
    }
}

/// Area dei permessi di un tipo di documento (la stessa regola dell'archivio).
pub fn kind_area(k: DocKind) -> openfatt_store::Area {
    openfatt_store::kind_area(k)
}

/// Titolo della schermata: la barra della sezione.
pub fn title(ui: &mut egui::Ui, t: &str) {
    theme::title_row(ui, &[], t, None, |_| {});
}

/// Elimina qualcosa dall'archivio dimostrativo, per avere un cestino da guardare.
#[cfg(any(test, feature = "strumenti-prova"))]
pub fn fill_trash(s: &openfatt_store::Store) {
    let quote = s.documents(&Default::default()).unwrap().into_iter().find(|d| d.kind == DocKind::Quote).unwrap();
    s.duplicate_document(quote.id, None).and_then(|d| s.delete_document(d.id)).unwrap();
    let p = s.save_party(&openfatt_core::model::Party { name: "Cliente eliminato con una ragione sociale piuttosto lunga S.r.l.".into(), ..Default::default() }).unwrap();
    s.delete_party(p.id).unwrap();
}

#[cfg(test)]
mod tests_schermate {
    use super::*;

    /// Ogni schermata principale, a sette larghezze di finestra: nella parte alta (titolo,
    /// schede, barre dei comandi) nessun testo copre un altro né esce dalla finestra.
    #[test]
    fn nessuna_schermata_con_testi_sovrapposti() {
        let store = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&store).unwrap();
        fill_trash(&store);
        type Draw = Box<dyn Fn(&mut egui::Ui, &mut Ctx)>;
        let screens: Vec<(&str, Draw)> = vec![
            ("Home", Box::new(|ui, cx| home::show(ui, cx, &mut Default::default()))),
            ("Clienti", Box::new(|ui, cx| parties::show(ui, cx, &mut Default::default(), openfatt_core::model::PartyRole::Customer))),
            ("Fornitori", Box::new(|ui, cx| parties::show(ui, cx, &mut Default::default(), openfatt_core::model::PartyRole::Supplier))),
            ("Prodotti", Box::new(|ui, cx| products::show(ui, cx, &mut Default::default()))),
            ("Listini", Box::new(|ui, cx| pricelists::show(ui, cx, &mut Default::default()))),
            ("Fatture", Box::new(|ui, cx| documents::show(ui, cx, &mut Default::default(), DocGroup::Invoices))),
            ("Preventivi", Box::new(|ui, cx| documents::show(ui, cx, &mut Default::default(), DocGroup::Quotes))),
            ("Fatture acquisto", Box::new(|ui, cx| documents::show(ui, cx, &mut Default::default(), DocGroup::PurchaseInvoices))),
            ("Produzione", Box::new(|ui, cx| documents::show(ui, cx, &mut Default::default(), DocGroup::Production))),
            ("Banco", Box::new(|ui, cx| counter::show(ui, cx, &mut Default::default()))),
            ("Fatture inviate", Box::new(|ui, cx| einvoices::show(ui, cx, &mut Default::default(), openfatt_store::Direction::Out))),
            ("Fatture ricevute", Box::new(|ui, cx| einvoices::show(ui, cx, &mut Default::default(), openfatt_store::Direction::In))),
            ("Scadenzario", Box::new(|ui, cx| ledger::show_dues(ui, cx, &mut Default::default()))),
            ("Prima nota", Box::new(|ui, cx| ledger::show_cash(ui, cx, &mut Default::default()))),
            ("Banca", Box::new(|ui, cx| bank::show(ui, cx, &mut Default::default()))),
            ("IVA", Box::new(|ui, cx| vat::show(ui, cx, &mut Default::default()))),
            ("Magazzino", Box::new(|ui, cx| stock::show(ui, cx, &mut Default::default()))),
            ("Inventario", Box::new(|ui, cx| inventory::show(ui, cx, &mut Default::default()))),
            ("Impostazioni", Box::new(|ui, cx| settings::show(ui, cx, &mut Default::default()))),
            ("Strumenti", Box::new(|ui, cx| tools::show(ui, cx, &mut Default::default()))),
            ("Ricorrenti", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::Recurring))),
            ("Agenti", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::Agents))),
            ("Statistiche", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::Stats))),
            ("Previsione", Box::new(|ui, cx| stats::show(ui, cx, &mut stats::State::on_tab(3)))),
            ("Agenda", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::Agenda))),
            ("Carte", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::Cards))),
            ("Negozio", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::Shop))),
            ("Fine anno", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::YearEnd))),
            ("Conservazione", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::Conservation))),
            ("Cestino", Box::new(|ui, cx| business::show(ui, cx, &mut Default::default(), business::Extra::Trash))),
            ("Controllo dell'archivio", Box::new(|ui, cx| checkup::show(ui, cx, &mut checkup::State::demo(cx.store, true)))),
        ];
        let mut problems = Vec::new();
        for (name, draw) in &screens {
            for width in [1024.0_f32, 1100.0, 1280.0, 1366.0, 1440.0, 1600.0, 1920.0] {
                let mut msgs = Msgs::default();
                let mut nav = Vec::new();
                let shown = headless::render(width, 800.0, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| draw(ui, &mut Ctx { store: &store, msgs: &mut msgs, nav: &mut nav }));
                });
                for (a, b) in headless::overlaps(&shown, 140.0, 1.0) {
                    problems.push(format!("{} a {}: «{}» copre «{}»", name, width, a, b));
                }
                for t in headless::beyond(&shown.iter().filter(|(_, r)| r.min.y < 140.0).cloned().collect::<Vec<_>>(), width) {
                    problems.push(format!("{} a {}: «{}» fuori dalla finestra", name, width, t));
                }
            }
        }
        problems.dedup();
        assert!(problems.is_empty(), "{} problemi:\n{}", problems.len(), problems.join("\n"));
    }
}

