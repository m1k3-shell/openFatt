//! Ricerca veloce (Ctrl K): clienti, articoli, documenti e comandi del programma nella stessa
//! casella, tutto anche dalla tastiera: frecce per scegliere, Invio per aprire, Esc per
//! chiudere.

use eframe::egui::{self, FontFamily, FontId, RichText, Sense, Stroke, Ui, Vec2};
use openfatt_core::model::{DocKind, PartyRole};
use openfatt_store::{Area, Store};

use super::business::Extra;
use super::ledger::PayView;
use super::theme::{self, icon, INK, INK_SOFT, MUTED, RAISED};
use super::{bank, vat, DocGroup, Nav, Screen};

#[derive(Default)]
pub struct Search {
    pub text: String,
    pub focus_request: bool,
    /// Riga scelta con le frecce.
    sel: usize,
    /// Testo a cui si riferisce `sel`.
    sel_for: String,
    /// La tendina è aperta e il puntatore ci sta sopra (il clic su una riga toglie il cursore
    /// dalla casella: la tendina deve restare finché il clic non è finito).
    hot: bool,
    open: bool,
    /// Ultimi comandi usati, proposti a casella vuota.
    used: Vec<&'static str>,
    /// Testo da mettere all'apertura (collaudi).
    #[cfg(any(test, feature = "strumenti-prova"))]
    preset: Option<&'static str>,
}

impl Search {
    /// Ricerca già aperta con un testo scritto (collaudi).
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn demo(text: &'static str) -> Self {
        Search { focus_request: true, preset: Some(text), ..Default::default() }
    }
}

/// Un comando: quello che si trova nei menu, raggiungibile scrivendone il nome.
struct Command {
    title: &'static str,
    /// Altri modi di chiamarlo.
    words: &'static str,
    icon: &'static str,
    /// Scorciatoia da tastiera, se c'è.
    key: &'static str,
    nav: fn() -> Nav,
}

const fn c(title: &'static str, words: &'static str, icon: &'static str, key: &'static str, nav: fn() -> Nav) -> Command {
    Command { title, words, icon, key, nav }
}

const COMMANDS: &[Command] = &[
    c("Nuova fattura", "crea emetti fattura immediata", icon::FILE_TEXT, "Ctrl N", || Nav::NewDocument(DocKind::Invoice)),
    c("Nuovo preventivo", "crea offerta", icon::NOTE_PENCIL, "", || Nav::NewDocument(DocKind::Quote)),
    c("Nuovo DDT", "crea documento di trasporto bolla consegna", icon::TRUCK_TRAILER, "", || Nav::NewDocument(DocKind::DeliveryNote)),
    c("Nuovo ordine cliente", "crea conferma d'ordine", icon::CLIPBOARD_TEXT, "", || Nav::NewDocument(DocKind::CustomerOrder)),
    c("Nuova parcella", "crea professionista compenso onorario", icon::FILE_TEXT, "", || Nav::NewDocument(DocKind::Fee)),
    c("Nuova nota di credito", "crea storno reso", icon::FILE_MINUS, "", || Nav::NewDocument(DocKind::CreditNote)),
    c("Nuova fattura accompagnatoria", "crea", icon::FILE_TEXT, "", || Nav::NewDocument(DocKind::AccompanyingInvoice)),
    c("Nuova fattura proforma", "crea avviso di parcella", icon::FILE_DASHED, "", || Nav::NewDocument(DocKind::Proforma)),
    c("Nuova fattura di acquisto", "crea registra fornitore spesa costo", icon::FILE_TEXT, "", || Nav::NewDocument(DocKind::PurchaseInvoice)),
    c("Nuovo ordine a fornitore", "crea acquisto", icon::CLIPBOARD_TEXT, "", || Nav::NewDocument(DocKind::SupplierOrder)),
    c("Nuovo arrivo merce", "crea carico bolla fornitore", icon::PACKAGE, "", || Nav::NewDocument(DocKind::GoodsReceipt)),
    c("Nuovo preventivo di fornitore", "crea richiesta offerta", icon::NOTE_PENCIL, "", || Nav::NewDocument(DocKind::SupplierQuote)),
    c("Home", "inizio cruscotto riepilogo", icon::HOUSE, "", || Nav::Go(Screen::Home)),
    c("Vendita al banco", "cassa scontrino negozio", icon::CASH_REGISTER, "F9", || Nav::Go(Screen::Counter)),
    c("Clienti", "anagrafica rubrica", icon::USERS, "", || Nav::Go(Screen::Parties(PartyRole::Customer))),
    c("Fornitori", "anagrafica rubrica", icon::TRUCK, "", || Nav::Go(Screen::Parties(PartyRole::Supplier))),
    c("Prodotti", "articoli servizi catalogo", icon::PACKAGE, "", || Nav::Go(Screen::Products)),
    c("Listini prezzi", "sconti", icon::TAG, "", || Nav::Go(Screen::PriceLists)),
    c("Fatture e note", "elenco vendite emesse", icon::FILES, "", || Nav::Go(Screen::Documents(DocGroup::Invoices))),
    c("Preventivi", "elenco offerte", icon::FILES, "", || Nav::Go(Screen::Documents(DocGroup::Quotes))),
    c("Ordini clienti", "elenco", icon::FILES, "", || Nav::Go(Screen::Documents(DocGroup::Orders))),
    c("DDT", "elenco bolle documenti di trasporto", icon::FILES, "", || Nav::Go(Screen::Documents(DocGroup::DeliveryNotes))),
    c("Proforma", "elenco", icon::FILES, "", || Nav::Go(Screen::Documents(DocGroup::Proforma))),
    c("Fatture di acquisto", "elenco spese costi fornitori", icon::SHOPPING_CART, "", || Nav::Go(Screen::Documents(DocGroup::PurchaseInvoices))),
    c("Ordini fornitori", "elenco acquisti", icon::SHOPPING_CART, "", || Nav::Go(Screen::Documents(DocGroup::SupplierOrders))),
    c("Arrivi merce", "elenco carichi", icon::SHOPPING_CART, "", || Nav::Go(Screen::Documents(DocGroup::GoodsReceipts))),
    c("Preventivi fornitori", "elenco", icon::SHOPPING_CART, "", || Nav::Go(Screen::Documents(DocGroup::SupplierQuotes))),
    c("Autofatture e integrazioni", "reverse charge td16 td17 td18 td19 estero", icon::ARROWS_COUNTER_CLOCKWISE, "", || Nav::Go(Screen::Documents(DocGroup::SelfInvoices))),
    c("Fatturazione differita dei DDT", "raggruppa fine mese", icon::CALENDAR_CHECK, "", || Nav::DeferredInvoicing),
    c("Documenti ricorrenti", "abbonamenti canoni periodici", icon::REPEAT, "", || Nav::Go(Screen::Extra(Extra::Recurring))),
    c("Fatture elettroniche inviate", "sdi xml trasmesse esiti", icon::PAPER_PLANE_TILT, "", || Nav::Go(Screen::EInvoicesOut)),
    c("Fatture elettroniche ricevute", "sdi xml da registrare importa", icon::TRAY_ARROW_DOWN, "", || Nav::Go(Screen::EInvoicesIn)),
    c("Importa fatture elettroniche", "zip portale fatture corrispettivi xml p7m altro programma massivo", icon::TRAY_ARROW_DOWN, "", || Nav::ImportInvoices(Vec::new())),
    c("Ricevi dalla PEC", "scarica posta sdi aggiorna", icon::ENVELOPE_SIMPLE, "F5", || Nav::PecFetch),
    c("Conservazione digitale", "pacchetto ordini nso", icon::ARCHIVE, "", || Nav::Go(Screen::Extra(Extra::Conservation))),
    c("Registra un incasso o acconto", "pagamento saldo riscuoti", icon::HAND_COINS, "", || Nav::Payments(PayView::Register)),
    c("Incassi registrati", "ricevute pagamenti", icon::RECEIPT, "", || Nav::Payments(PayView::Receipts)),
    c("Scadenzario", "pagamenti scadenze tutti", icon::ARROWS_DOWN_UP, "", || Nav::Payments(PayView::All)),
    c("Da incassare", "entrate crediti clienti scaduto scadenzario", icon::ARROW_UP, "", || Nav::Payments(PayView::In)),
    c("Da pagare", "uscite debiti fornitori scadenzario", icon::ARROW_DOWN, "", || Nav::Payments(PayView::Out)),
    c("Invio solleciti", "scaduti promemoria ritardo", icon::ENVELOPE_SIMPLE, "", || Nav::Reminders),
    c("Ri.Ba. da emettere", "riba ricevute bancarie distinta", icon::BANK, "", || Nav::BankTab(bank::Tab::Riba)),
    c("Addebiti SDD da emettere", "sepa rid distinta", icon::BANK, "", || Nav::BankTab(bank::Tab::Sdd)),
    c("Bonifici da pagare", "sepa fornitori distinta", icon::BANK, "", || Nav::BankTab(bank::Tab::Sct)),
    c("Distinte emesse", "banca riba sdd bonifici", icon::LIST_CHECKS, "", || Nav::BankTab(bank::Tab::Batches)),
    c("Giacenze e movimenti di magazzino", "scorte carico scarico lotti", icon::STACK, "", || Nav::Go(Screen::Stock)),
    c("Inventario", "conta magazzino", icon::LIST_CHECKS, "", || Nav::Go(Screen::Inventory)),
    c("Produzione", "distinta base assemblaggio", icon::FACTORY, "", || Nav::Go(Screen::Documents(DocGroup::Production))),
    c("Agenda e scadenze fiscali", "calendario appuntamenti impegni attivita tasse f24", icon::CALENDAR_BLANK, "", || Nav::Go(Screen::Extra(Extra::Agenda))),
    c("Statistiche", "analisi vendite margini grafici", icon::CHART_LINE_UP, "", || Nav::StatsTab(0)),
    c("Previsione di liquidità", "cassa saldo futuro cash flow", icon::CHART_LINE_UP, "", || Nav::StatsTab(3)),
    c("Agenti e provvigioni", "enasarco rappresentanti", icon::HANDSHAKE, "", || Nav::Go(Screen::Extra(Extra::Agents))),
    c("Liquidazione IVA", "versamento lipe trimestre mese", icon::PERCENT, "", || Nav::VatTab(vat::Tab::Liquidation)),
    c("Registro IVA vendite", "fatture emesse", icon::PERCENT, "", || Nav::VatTab(vat::Tab::Sales)),
    c("Registro IVA acquisti", "fatture ricevute", icon::PERCENT, "", || Nav::VatTab(vat::Tab::Purchases)),
    c("Dichiarazione IVA annuale", "quadri", icon::PERCENT, "", || Nav::VatTab(vat::Tab::Annual)),
    c("Ritenute d'acconto e Certificazione Unica", "cu 770 compensi", icon::PERCENT, "", || Nav::VatTab(vat::Tab::Withholdings)),
    c("Versamenti F24", "tasse codice tributo", icon::PERCENT, "", last_month_f24),
    c("Prima nota", "cassa banca movimenti estratto conto riconcilia", icon::WALLET, "", || Nav::Go(Screen::Cash)),
    c("Corrispettivi", "scontrini giornalieri", icon::CHART_BAR, "", || Nav::CounterTab("corrispettivi")),
    c("Carte fedeltà e buoni", "punti gift card regalo", icon::GIFT, "", || Nav::Go(Screen::Extra(Extra::Cards))),
    c("Negozi online", "ecommerce woocommerce shopify prestashop magento ordini", icon::STOREFRONT, "", || Nav::Go(Screen::Extra(Extra::Shop))),
    c("Operazioni di fine anno", "chiusura nuovo esercizio", icon::CALENDAR_X, "", || Nav::Go(Screen::Extra(Extra::YearEnd))),
    c("Opzioni: azienda", "impostazioni dati ragione sociale regime fiscale logo", icon::GEAR_SIX, "", || Nav::SettingsTab("Azienda")),
    c("Opzioni: PEC e SdI", "impostazioni posta certificata casella", icon::GEAR_SIX, "", || Nav::SettingsTab("PEC")),
    c("Opzioni: email e solleciti", "impostazioni smtp posta testi", icon::GEAR_SIX, "", || Nav::SettingsTab("Email")),
    c("Opzioni: banca e distinte", "impostazioni iban conto", icon::GEAR_SIX, "", || Nav::SettingsTab("Banca")),
    c("Opzioni: stampe", "impostazioni modello layout pdf logo colori", icon::GEAR_SIX, "", || Nav::SettingsTab("Stampe")),
    c("Opzioni: aliquote IVA", "impostazioni codici natura", icon::GEAR_SIX, "", || Nav::SettingsTab("Aliquote")),
    c("Opzioni: pagamenti", "impostazioni modalita condizioni", icon::GEAR_SIX, "", || Nav::SettingsTab("Pagamenti")),
    c("Opzioni: fattura elettronica", "impostazioni numerazione xml", icon::GEAR_SIX, "", || Nav::SettingsTab("Fattura elettronica")),
    c("Opzioni: firma digitale", "impostazioni certificato p7m", icon::GEAR_SIX, "", || Nav::SettingsTab("Firma")),
    c("Opzioni: registratore di cassa", "impostazioni telematico stampante fiscale", icon::GEAR_SIX, "", || Nav::SettingsTab("Registratore")),
    c("Opzioni: lettore e bilance", "impostazioni pistola codici a barre barcode", icon::GEAR_SIX, "", || Nav::SettingsTab("Lettore")),
    c("Opzioni: vettori", "impostazioni corrieri trasporto", icon::GEAR_SIX, "", || Nav::SettingsTab("Vettori")),
    c("Opzioni: utenti e postazioni", "impostazioni password permessi accessi", icon::GEAR_SIX, "", || Nav::SettingsTab("Utenti")),
    c("Aspetto dell'interfaccia", "colori tema finestre barra", icon::PALETTE, "", || Nav::Appearance),
    c("Tema scuro o chiaro", "notte dark nero bianco aspetto", icon::MOON, "", || Nav::Look(if super::dark::active() { super::dark::Look::Light } else { super::dark::Look::Dark })),
    c("Copie di sicurezza", "backup ripristina", icon::SHIELD_CHECK, "", || Nav::Go(Screen::Backup)),
    c("Importazioni ed esportazioni", "excel csv easyfatt carica dati", icon::DATABASE, "", || Nav::Go(Screen::Tools)),
    c("Controllo dell'archivio", "errori problemi dimenticanze verifica diagnosi numeri mancanti doppioni", icon::STETHOSCOPE, "", || Nav::Go(Screen::Extra(Extra::Checkup))),
    c("Cestino", "eliminati recupera ripristina", icon::TRASH, "", || Nav::Go(Screen::Extra(Extra::Trash))),
    c("Blocca il programma", "esci cambia utente password", icon::SIGN_OUT, "", || Nav::Lock),
    c("Scorciatoie da tastiera", "tasti aiuto comandi", icon::INFO, "F1", || Nav::Shortcuts),
];

/// Comandi proposti a casella vuota, prima di averne usato qualcuno.
const FIRST: [&str; 7] = ["Nuova fattura", "Nuovo preventivo", "Vendita al banco", "Da incassare", "Previsione di liquidità", "Agenda e scadenze fiscali", "Scorciatoie da tastiera"];

fn last_month_f24() -> Nav {
    use chrono::Datelike;
    let t = chrono::Local::now().date_naive();
    if t.month() == 1 { Nav::F24(t.year() - 1, 12) } else { Nav::F24(t.year(), t.month() - 1) }
}

/// Un gruppo di scorciatoie: dove valgono, e per ognuna i tasti e cosa fa.
type Shortcuts = (&'static str, &'static [(&'static str, &'static str)]);

/// Scorciatoie da tastiera, divise nelle due colonne della finestra.
const SHORTCUTS: [&[Shortcuts]; 2] = [
    &[
        (
            "In tutto il programma",
            &[
                ("Ctrl + K", "cerca clienti, articoli, documenti e comandi"),
                ("Ctrl + N", "nuovo documento, del tipo dell'elenco aperto (altrimenti una fattura)"),
                ("F1", "apre e chiude questa finestra"),
                ("F5", "riceve dalla PEC"),
                ("F9", "apre la vendita al banco"),
                ("Invio / Esc", "conferma e annulla nelle domande"),
            ],
        ),
        ("Negli elenchi", &[("Frecce", "scorrono le righe, come Pag su e Pag giù"), ("Invio", "apre la riga scelta")]),
    ],
    &[
        ("Nel documento", &[("Ctrl + S", "salva"), ("Ctrl + Invio", "aggiunge una riga"), ("Invio", "nel codice: compila la riga con l'articolo")]),
        ("Al banco", &[("F12", "chiude lo scontrino")]),
        ("Nelle date", &[("Su / Giù", "un giorno avanti o indietro"), ("3", "il 3 del mese; anche 3/7, 3-7-27 e «oggi»")]),
    ],
];

/// Finestra delle scorciatoie da tastiera: falso quando la si chiude.
pub fn shortcuts_window(ctx: &egui::Context) -> bool {
    let mut open = true;
    let screen = ctx.screen_rect().size();
    theme::window("Scorciatoie da tastiera").open(&mut open).resizable(false).show(ctx, |ui| {
        egui::ScrollArea::vertical().max_height((screen.y - 170.0).max(200.0)).show(ui, |ui| {
            let single = screen.x < 900.0;
            if single {
                for groups in SHORTCUTS {
                    shortcut_groups(ui, groups, 440.0);
                }
            } else {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 32.0;
                    for (groups, width) in SHORTCUTS.iter().zip([430.0, 360.0]) {
                        ui.vertical(|ui| shortcut_groups(ui, groups, width));
                    }
                });
            }
        });
    });
    open && !ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

fn shortcut_groups(ui: &mut Ui, groups: &[Shortcuts], width: f32) {
    ui.set_width(width);
    ui.spacing_mut().item_spacing = Vec2::new(12.0, 6.0);
    for (place, keys) in groups {
        ui.label(theme::medium(*place).size(14.5).color(theme::tint().dark));
        for (key, what) in *keys {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(92.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(92.0);
                    egui::Frame::new().fill(RAISED).stroke(Stroke::new(1.0_f32, theme::CONTROL)).corner_radius(4).inner_margin(egui::Margin::symmetric(7, 2)).show(ui, |ui| ui.label(theme::medium(*key).size(12.5)));
                });
                ui.add(egui::Label::new(RichText::new(*what).color(INK_SOFT)).wrap());
            });
        }
        ui.add_space(10.0);
    }
}

/// Area dei permessi che serve per un comando (`None`: sempre permesso).
fn area_of(n: &Nav) -> Option<Area> {
    match n {
        Nav::Go(Screen::Extra(Extra::Trash)) => None,
        Nav::Go(s) => Some(super::screen_area(*s)),
        Nav::NewDocument(k) => Some(super::kind_area(*k)),
        Nav::VatTab(_) | Nav::F24(..) | Nav::Payments(_) | Nav::Reminders | Nav::BankTab(_) => Some(Area::Accounting),
        Nav::PecFetch | Nav::ImportInvoices(_) => Some(Area::EInvoice),
        Nav::SettingsTab(_) => Some(Area::Settings),
        Nav::StatsTab(_) => Some(Area::Analysis),
        Nav::DeferredInvoicing => Some(Area::Sales),
        Nav::CounterTab(_) => Some(Area::Counter),
        _ => None,
    }
}

fn allowed(store: &Store, n: &Nav) -> bool {
    match store.logged_user() {
        None => !matches!(n, Nav::Lock),
        Some(u) => area_of(n).is_none_or(|a| if matches!(n, Nav::NewDocument(_) | Nav::PecFetch | Nav::ImportInvoices(_)) { u.can_write(a) } else { u.can_read(a) }),
    }
}

/// Minuscole senza accenti, parole divise da spazi.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'à' | 'á' | 'â' => 'a',
            'è' | 'é' | 'ê' => 'e',
            'ì' | 'í' | 'î' => 'i',
            'ò' | 'ó' | 'ô' => 'o',
            'ù' | 'ú' | 'û' => 'u',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect()
}

/// Comandi che contengono tutte le parole scritte (anche solo l'inizio), i più vicini prima.
fn commands(store: &Store, text: &str, limit: usize) -> Vec<&'static Command> {
    let q = fold(text);
    let q: Vec<&str> = q.split_whitespace().collect();
    if q.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(usize, usize, &Command)> = COMMANDS
        .iter()
        .enumerate()
        .filter_map(|(n, c)| {
            let title = fold(c.title);
            let title: Vec<&str> = title.split_whitespace().collect();
            let words = fold(c.words);
            let words: Vec<&str> = words.split_whitespace().collect();
            let mut score = 0;
            for w in &q {
                score += if title.first().is_some_and(|t| t.starts_with(w)) {
                    0
                } else if title.iter().any(|t| t.starts_with(w)) {
                    1
                } else if words.iter().any(|t| t.starts_with(w)) {
                    4
                } else {
                    return None;
                };
            }
            Some((score, n, c))
        })
        .collect();
    found.sort_by_key(|x| (x.0, x.1));
    found.into_iter().map(|x| x.2).filter(|c| allowed(store, &(c.nav)())).take(limit).collect()
}

/// Dove porta una riga.
#[derive(Clone)]
enum Hit {
    Command(&'static str),
    Party(PartyRole, i64, String),
    Product(i64, String),
    Document(i64),
}

#[derive(Clone)]
struct Row {
    /// Titolo del gruppo, sulla prima riga di ognuno.
    head: Option<&'static str>,
    icon: &'static str,
    title: String,
    desc: String,
    key: &'static str,
    hit: Hit,
}

fn command_row(c: &'static Command) -> Row {
    Row { head: None, icon: c.icon, title: c.title.into(), desc: String::new(), key: c.key, hit: Hit::Command(c.title) }
}

/// Tutto quello che corrisponde al testo, in ordine di gruppo.
fn find(store: &Store, text: &str) -> Vec<Row> {
    let q = text.trim();
    let mut groups: Vec<(&'static str, Vec<Row>)> = Vec::new();
    groups.push(("Comandi", commands(store, q, 5).into_iter().map(command_row).collect()));
    let parties = store.parties(&openfatt_store::PartyFilter { role: None, search: q.to_string(), include_inactive: false }).unwrap_or_default();
    groups.push((
        "Clienti e fornitori",
        parties
            .iter()
            .take(5)
            .map(|p| Row {
                head: None,
                icon: if p.role == PartyRole::Supplier { icon::TRUCK } else { icon::USERS },
                title: p.display_name(),
                desc: format!("{} {}", p.city, if p.vat_number.is_empty() { &p.tax_code } else { &p.vat_number }).trim().to_string(),
                key: "",
                hit: Hit::Party(p.role, p.id, p.display_name()),
            })
            .collect(),
    ));
    let products = super::widgets::closest_products(store, q, 5);
    groups.push((
        "Articoli",
        products
            .iter()
            .map(|p| Row { head: None, icon: icon::PACKAGE, title: p.description.clone(), desc: format!("{}  ·  € {}", p.code, super::widgets::eur(p.price)), key: "", hit: Hit::Product(p.id, p.code.clone()) })
            .collect(),
    ));
    let docs = store.documents(&openfatt_store::DocFilter { search: q.to_string(), limit: Some(6), ..Default::default() }).unwrap_or_default();
    groups.push((
        "Documenti",
        docs.iter()
            .map(|d| Row {
                head: None,
                icon: icon::FILE_TEXT,
                title: format!("{} {}", d.kind.label(), d.number_label),
                // le vendite al banco di solito non hanno un cliente
                desc: [d.date.format("%d/%m/%Y").to_string(), d.party_name.clone(), format!("€ {}", super::widgets::eur(d.total))].into_iter().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("  ·  "),
                key: "",
                hit: Hit::Document(d.id),
            })
            .collect(),
    ));
    groups
        .into_iter()
        .flat_map(|(head, mut rows)| {
            if let Some(r) = rows.first_mut() {
                r.head = Some(head);
            }
            rows
        })
        .collect()
}

/// Ultimi comandi usati e i più comuni: quello che si vede aprendo la ricerca.
fn suggestions(store: &Store, used: &[&'static str]) -> Vec<Row> {
    let mut titles: Vec<&str> = used.to_vec();
    titles.extend(FIRST.iter().filter(|t| !used.contains(t)));
    let mut rows: Vec<Row> = titles.iter().filter_map(|t| COMMANDS.iter().find(|c| c.title == *t)).filter(|c| allowed(store, &(c.nav)())).take(7).map(command_row).collect();
    if let Some(r) = rows.first_mut() {
        r.head = Some(if used.is_empty() { "Comandi" } else { "Usati di recente e comuni" });
    }
    rows
}

/// La casella della barra in alto con la tendina dei risultati.
pub fn show(ui: &mut Ui, store: &Store, st: &mut Search, width: f32, nav: &mut Vec<Nav>) {
    let id = egui::Id::new("global_search");
    if st.focus_request {
        st.text.clear();
        #[cfg(any(test, feature = "strumenti-prova"))]
        if let Some(t) = st.preset.take() {
            st.text = t.into();
        }
    }
    // frecce e Invio servono all'elenco: si tolgono prima che li veda la casella
    let focused = ui.memory(|m| m.has_focus(id));
    let (mut step, mut enter) = (0i64, false);
    if focused {
        ui.input_mut(|i| {
            use egui::{Key, Modifiers};
            step = i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as i64 - i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as i64;
            enter = i.consume_key(Modifiers::NONE, Key::Enter);
        });
    }
    let frame = egui::Frame::new().fill(theme::SURFACE).stroke(Stroke::new(1.0_f32, theme::CONTROL)).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 0));
    let resp = frame
        .show(ui, |ui| {
            ui.set_width(width - 20.0);
            ui.set_height(26.0);
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new(icon::MAGNIFYING_GLASS).size(16.0).color(MUTED));
                // stretta: niente "Ctrl K" e suggerimento corto (si coprirebbero)
                let roomy = width >= 200.0;
                let te = egui::TextEdit::singleline(&mut st.text).id(id).frame(false).hint_text(if roomy { "Cerca ovunque" } else { "Cerca" }).desired_width(if roomy { width - 86.0 } else { width - 46.0 });
                let r = ui.add(te).on_hover_text("Cerca clienti, articoli, documenti e comandi (Ctrl K)");
                if roomy {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("Ctrl K").size(12.0).color(MUTED));
                    });
                }
                r
            })
            .inner
        })
        .inner;
    if st.focus_request {
        resp.request_focus();
        st.focus_request = false;
    }
    if st.open && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.text.clear();
        st.open = false;
        resp.surrender_focus();
        return;
    }
    // la tendina segue il cursore: con un clic altrove si chiude e il testo resta
    st.open = resp.has_focus() || (st.open && st.hot);
    if !st.open {
        st.hot = false;
        return;
    }
    let live = st.text.trim().to_string();
    let gen = store.generation();
    // si cerca quando chi scrive si ferma, e solo i primi risultati di ogni gruppo
    let settled = super::settled(ui.ctx(), "global_search", &live);
    let rows: std::sync::Arc<Vec<Row>> = if live.chars().count() < 2 {
        std::sync::Arc::new(suggestions(store, &st.used))
    } else if enter && settled != live {
        // Invio arrivato prima dei risultati (o dal lettore di codici): si cerca subito
        std::sync::Arc::new(find(store, &live))
    } else {
        super::memo(ui.ctx(), "global_search", gen, settled.clone(), || if settled.chars().count() < 2 { Vec::new() } else { find(store, &settled) }).0
    };
    if st.sel_for != live {
        st.sel_for = live.clone();
        st.sel = 0;
    }
    if step != 0 && !rows.is_empty() {
        st.sel = (st.sel as i64 + step).rem_euclid(rows.len() as i64) as usize;
    }
    st.sel = st.sel.min(rows.len().saturating_sub(1));
    let mut chosen: Option<Hit> = if enter { rows.get(st.sel).map(|r| r.hit.clone()) } else { None };
    let screen = ui.ctx().screen_rect();
    let pos = resp.rect.left_bottom() + Vec2::new(-30.0, 10.0);
    // larga abbastanza per i nomi anche quando la casella è stretta, mai oltre lo schermo
    let w = (width + 40.0).max(420.0).min(screen.width() - 24.0);
    let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
    let shown = egui::Area::new(id.with("pop")).order(egui::Order::Foreground).fixed_pos(pos).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 0.0;
            let room = (screen.bottom() - pos.y - 60.0).max(120.0);
            egui::ScrollArea::vertical().id_salt("ricerca_righe").max_height(room).show(ui, |ui| {
                for (n, r) in rows.iter().enumerate() {
                    if let Some(h) = r.head {
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("  {}", h)).size(12.0).color(MUTED));
                        ui.add_space(2.0);
                    }
                    let resp = result_row(ui, r, n == st.sel, w - 8.0);
                    if n == st.sel && step != 0 {
                        resp.scroll_to_me(None);
                    }
                    if resp.hovered() && moved {
                        st.sel = n;
                    }
                    if resp.clicked() {
                        chosen = Some(r.hit.clone());
                    }
                }
                if rows.is_empty() {
                    ui.add_space(8.0);
                    let waiting = settled != live;
                    ui.label(RichText::new(if waiting { "  Cerco...".to_string() } else { format!("  Nessun risultato per \"{}\"", live) }).color(MUTED));
                    ui.add_space(8.0);
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new("  Frecce per scegliere, Invio per aprire, Esc per chiudere").size(11.0).color(MUTED));
        });
    });
    st.hot = shown.response.contains_pointer();
    if let Some(hit) = chosen {
        nav.push(match hit {
            Hit::Command(title) => {
                st.used.retain(|t| *t != title);
                st.used.insert(0, title);
                st.used.truncate(4);
                COMMANDS.iter().find(|c| c.title == title).map(|c| (c.nav)()).unwrap_or(Nav::Go(Screen::Home))
            }
            Hit::Party(role, id, name) => Nav::FindParty(role, id, name),
            Hit::Product(id, code) => Nav::FindProduct(id, code),
            Hit::Document(id) => Nav::OpenDocument(id),
        });
        st.text.clear();
        st.open = false;
        st.hot = false;
        resp.surrender_focus();
    }
}

fn result_row(ui: &mut Ui, r: &Row, current: bool, w: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, if r.desc.is_empty() { 32.0 } else { 44.0 }), Sense::click());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if current {
        p.rect_filled(rect, 6, RAISED);
        p.rect_filled(egui::Rect::from_min_size(rect.left_top() + Vec2::new(0.0, 6.0), Vec2::new(3.0, rect.height() - 12.0)), 2, theme::tint().main);
    }
    let x = rect.left() + 38.0;
    p.text(egui::pos2(rect.left() + 12.0, rect.center().y), egui::Align2::LEFT_CENTER, r.icon, FontId::new(18.0, FontFamily::Proportional), INK_SOFT);
    // nomi lunghi: accorciati con i puntini, mai sopra la scorciatoia o fuori dalla tendina
    let right = if r.key.is_empty() { rect.right() - 8.0 } else { p.text(egui::pos2(rect.right() - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, r.key, FontId::new(12.0, FontFamily::Proportional), MUTED).left() - 8.0 };
    let line = |text: &str, font: FontId, color| {
        let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat { font_id: font, color, ..Default::default() });
        job.wrap = egui::text::TextWrapping::truncate_at_width(right - x);
        ui.fonts(|f| f.layout_job(job))
    };
    let title = line(&r.title, FontId::new(14.0, theme::medium_family()), INK);
    if r.desc.is_empty() {
        p.galley(egui::pos2(x, rect.center().y - title.size().y / 2.0), title, INK);
    } else {
        p.galley(egui::pos2(x, rect.top() + 5.0), title, INK);
        p.galley(egui::pos2(x, rect.top() + 25.0), line(&r.desc, FontId::new(12.0, FontFamily::Proportional), MUTED), MUTED);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::headless::Headless;

    fn store() -> Store {
        let s = Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        s
    }

    #[test]
    fn comandi_per_parole() {
        let s = store();
        let first = |q: &str| commands(&s, q, 5).first().map(|c| c.title).unwrap_or("");
        for (q, title) in [
            ("nuova fatt", "Nuova fattura"),
            ("liq iva", "Liquidazione IVA"),
            ("liquidita", "Previsione di liquidità"),
            ("SOLLECITI", "Invio solleciti"),
            ("bolla", "Nuovo DDT"),
            ("backup", "Copie di sicurezza"),
            ("pistola", "Opzioni: lettore e bilance"),
            ("fedelta", "Carte fedeltà e buoni"),
            ("cestino", "Cestino"),
        ] {
            assert_eq!(first(q), title, "{}", q);
        }
        assert!(commands(&s, "xyz", 5).is_empty() && commands(&s, "", 5).is_empty());
        // titoli tutti diversi (si ritrova il comando dal titolo) e i proposti esistono
        let titles: std::collections::BTreeSet<&str> = COMMANDS.iter().map(|c| c.title).collect();
        assert_eq!(titles.len(), COMMANDS.len());
        assert!(FIRST.iter().all(|t| titles.contains(t)));
    }

    /// "fattura 3" porta alla fattura 3 e non a tutte quelle che contengono un 3; un importo o
    /// un articolo trovano il loro documento; una vendita senza cliente non lascia buchi.
    #[test]
    fn documenti_come_si_dicono() {
        let s = store();
        let docs = |q: &str| find(&s, q).into_iter().filter(|r| matches!(r.hit, Hit::Document(_))).map(|r| (r.title, r.desc)).collect::<Vec<_>>();
        let all = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Invoice], ..Default::default() }).unwrap();
        for d in &all {
            let Some(n) = d.number else { continue };
            let found = docs(&format!("fattura {}", n));
            assert!(!found.is_empty() && found.iter().all(|(t, _)| t.contains(&format!(" {}", n))), "{}: {:?}", n, found);
        }
        let d = all.iter().find(|d| all.iter().filter(|x| x.total == d.total).count() == 1).unwrap();
        assert!(docs(&super::super::widgets::eur(d.total)).iter().any(|(t, _)| *t == format!("{} {}", d.kind.label(), d.number_label)));
        for (title, desc) in docs("vendita") {
            assert!(!desc.contains("·    ·") && !desc.contains("·  ·"), "{}: {}", title, desc);
        }
        assert!(!docs("vendita").is_empty());
    }

    /// Chi non ha accesso a un'area non ne vede i comandi.
    #[test]
    fn comandi_secondo_i_permessi() {
        let s = store();
        assert!(commands(&s, "blocca", 5).is_empty(), "senza utenti non c'è niente da bloccare");
        let u = openfatt_store::User { username: "cassa".into(), permissions: vec![(Area::Counter, openfatt_store::Access::Write), (Area::Sales, openfatt_store::Access::Read)], ..Default::default() };
        s.save_user(&openfatt_store::User { username: "capo".into(), admin: true, ..Default::default() }, Some("una password lunga")).unwrap();
        s.login("capo", "una password lunga").unwrap();
        s.save_user(&u, Some("altra password lunga")).unwrap();
        s.login("cassa", "altra password lunga").unwrap();
        assert!(commands(&s, "liquidazione", 5).is_empty() && commands(&s, "impostazioni", 9).is_empty() && commands(&s, "nuovo preventivo", 5).is_empty());
        assert_eq!(commands(&s, "preventivi", 5).iter().map(|c| c.title).collect::<Vec<_>>(), ["Preventivi"]);
        assert!(!commands(&s, "vendita", 5).is_empty() && !commands(&s, "blocca", 5).is_empty());
    }

    /// Dalla tastiera: lettere e Invio nello stesso istante, frecce, Esc.
    #[test]
    fn tastiera() {
        let s = store();
        let mut st = Search { focus_request: true, ..Default::default() };
        let mut nav = Vec::new();
        let mut x = Headless::new();
        let key = |k: egui::Key| vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        macro_rules! draw {
            () => {
                &mut |ctx: &egui::Context| {
                    egui::CentralPanel::default().show(ctx, |ui| show(ui, &s, &mut st, 230.0, &mut nav));
                }
            };
        }
        x.settle(draw!());
        assert!(x.shows("Nuova fattura") && x.shows("Invio per aprire"), "a casella vuota propone i comandi");
        // il lettore di codici manda codice e Invio nello stesso fotogramma
        let mut events = vec![egui::Event::Text("Rossi Arr".into())];
        events.extend(key(egui::Key::Enter));
        x.frame(events, draw!());
        assert!(matches!(nav.pop(), Some(Nav::FindParty(_, _, n)) if n.starts_with("Rossi")));
        assert!(st.text.is_empty() && !st.open);
        // frecce: dal comando "Nuova fattura" al secondo della lista
        st.focus_request = true;
        x.settle(draw!());
        x.type_text("nuov", draw!());
        x.settle(draw!());
        x.frame(key(egui::Key::ArrowDown), draw!());
        assert_eq!(st.sel, 1);
        x.frame(key(egui::Key::ArrowUp), draw!());
        x.frame(key(egui::Key::ArrowUp), draw!());
        let last = st.sel;
        assert!(last > 1, "dalla prima riga la freccia in su va all'ultima");
        x.frame(key(egui::Key::ArrowDown), draw!());
        x.frame(key(egui::Key::ArrowDown), draw!());
        x.frame(key(egui::Key::Enter), draw!());
        assert!(matches!(nav.pop(), Some(Nav::NewDocument(DocKind::Quote))), "secondo comando");
        assert_eq!(st.used, ["Nuovo preventivo"]);
        // Esc chiude e svuota
        st.focus_request = true;
        x.settle(draw!());
        x.type_text("ross", draw!());
        x.settle(draw!());
        assert!(st.open && x.shows("Rossi"));
        x.frame(key(egui::Key::Escape), draw!());
        x.settle(draw!());
        assert!(!st.open && st.text.is_empty() && !x.shows("Invio per aprire") && nav.is_empty());
        // con il mouse: il clic su una riga funziona anche se toglie il cursore dalla casella
        st.focus_request = true;
        x.settle(draw!());
        x.type_text("ross", draw!());
        x.settle(draw!());
        x.click("Rossi Arredamenti", draw!());
        x.settle(draw!());
        assert!(matches!(nav.pop(), Some(Nav::FindParty(..))));
    }
}
