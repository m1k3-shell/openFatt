//! Fatture elettroniche: invio, notifiche, ricezione e registrazione.

use chrono::Datelike;
use eframe::egui::{self, RichText};
use super::grid::{Col, Grid, Val};
use super::quick::Ref;
use openfatt_store::{Direction, EInvoice, EInvoiceInfo, EInvoiceStatus, SdiAction};

use super::theme::{self, icon};
use super::widgets::{self, status_color, GRAY, ORANGE};
use super::{Ctx, Nav};
use crate::services;

pub struct State {
    search: String,
    year: Option<i32>,
    selected: Option<i64>,
    viewing: Option<i64>,
    /// Fattura mostrata, nei file che ne contengono più di una.
    body: usize,
    ask: Option<Ask>,
    pfx_prompt: Option<(i64, String)>,
    grid: Grid,
    by_vat: super::Cache<(), std::collections::HashMap<String, i64>>,
}

impl Default for State {
    fn default() -> Self {
        State { search: String::new(), year: Some(chrono::Local::now().year()), selected: None, viewing: None, body: 0, ask: None, pfx_prompt: None, grid: Grid::new("fatture-elettroniche"), by_vat: Default::default() }
    }
}

/// Situazioni da provare a ogni dimensione (vedi [`State::demo`]).
#[cfg(test)]
pub const DEMOS: [(Direction, &str); 12] = [
    (Direction::Out, "una scelta"),
    (Direction::Out, "da verificare"),
    (Direction::Out, "più scelte"),
    (Direction::Out, "segna inviata"),
    (Direction::Out, "riporta"),
    (Direction::Out, "elimina"),
    (Direction::Out, "partita"),
    (Direction::Out, "non partita"),
    (Direction::In, "una scelta"),
    (Direction::In, "più scelte"),
    (Direction::In, "già registrate"),
    (Direction::In, "file con due fatture"),
];

impl State {
    /// Elenco con la sola fattura indicata, già scelta.
    pub fn only(e: &EInvoice) -> Self {
        let mut st = State { search: e.file_name.clone(), year: None, selected: Some(e.id), ..Default::default() };
        st.grid.select_only(e.id);
        st
    }

    /// Toglie il filtro sull'anno: dopo un'importazione le fatture degli anni passati si vedono.
    pub fn every_year(&mut self) {
        self.year = None;
    }
}

#[cfg(test)]
impl State {
    /// Le fatture del cliente dimostrativo generate davvero, e quelle ricevute dagli esempi
    /// dell'Agenzia; `what` è una delle situazioni di [`DEMOS`].
    pub fn demo(store: &openfatt_store::Store, dir: Direction, what: &str) -> State {
        for d in store.documents(&openfatt_store::DocFilter { kinds: vec![openfatt_core::model::DocKind::Invoice], ..Default::default() }).unwrap() {
            let _ = services::create_einvoice(store, d.id);
        }
        for f in ["FPR01", "FPR02", "FPR03"] {
            let name = format!("IT01234567890_{}.xml", f);
            let xml = std::fs::read(format!("{}/../specs/esempi/{}", env!("CARGO_MANIFEST_DIR"), name)).unwrap();
            services::import_file(store, &name, &xml, &mut services::InboundSummary::default());
        }
        let list = store.einvoices(dir, "", None).unwrap();
        let mut st = State { year: None, ..Default::default() };
        let two = list.iter().find(|e| dir == Direction::In && store.einvoice(e.id).is_ok_and(|e| openfatt_fatturapa::parse_bytes(&e.xml).is_ok_and(|f| f.bodies.len() > 1)));
        let first = two.unwrap_or(&list[0]).id;
        st.selected = Some(first);
        st.ask = match what {
            "segna inviata" => Some(Ask::Sent(first)),
            "riporta" => Some(Ask::Unsent(first)),
            "elimina" => Some(Ask::Delete(first)),
            "partita" => Some(Ask::Left(first)),
            "non partita" => Some(Ask::NotLeft(first)),
            "già registrate" => Some(Ask::Registered(list.iter().map(|e| e.id).collect())),
            _ => None,
        };
        match what {
            "più scelte" => st.grid.selected = list.iter().map(|e| e.id).collect(),
            "da verificare" => store.mark_einvoice_unsure(first, "Invio interrotto, esito sconosciuto: tempo scaduto durante la risposta del server").unwrap(),
            "file con due fatture" => (st.viewing, st.body) = (Some(first), 1),
            _ => {}
        }
        st
    }
}

/// Operazioni che aspettano una conferma.
#[derive(Clone)]
enum Ask {
    Delete(i64),
    /// Segna come inviata (caricata a mano sul portale)
    Sent(i64),
    /// Riporta a "da inviare"
    Unsent(i64),
    /// L'invio di esito incerto era partito (controllato nella casella PEC)
    Left(i64),
    /// ... oppure no: torna da inviare come prima
    NotLeft(i64),
    /// Segna come già registrata negli acquisti
    Registered(Vec<i64>),
}

/// La fattura mostrata nella finestra: file, contenuto, controlli e notifiche.
struct View {
    e: EInvoice,
    f: Result<openfatt_fatturapa::FatturaElettronica, String>,
    issues: Vec<openfatt_fatturapa::Issue>,
    events: Vec<openfatt_store::EInvoiceEvent>,
}

/// Avvisi scritti nelle note interne di un acquisto appena registrato.
fn warnings_of(cx: &Ctx, ids: &[i64]) -> Vec<String> {
    let mut out = Vec::new();
    for id in ids {
        let Ok(d) = cx.store.document(*id) else { continue };
        for l in d.internal_notes.lines().filter(|l| l.to_lowercase().starts_with("attenzione")) {
            out.push(format!("{} di {}\n{}", d.title(), d.party.display_name(), l));
        }
    }
    out
}

/// Registra come acquisti le fatture ricevute; una sola si apre anche. Alla fine un solo
/// messaggio, con quello che non è andato.
fn register(cx: &mut Ctx, list: &[EInvoiceInfo]) {
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for e in list {
        match cx.store.register_incoming(e.id) {
            Ok(ids) => done.extend(ids),
            Err(x) => errors.push(if list.len() > 1 { format!("{} di {}: {}", e.doc_number, e.party_name, x) } else { x.to_string() }),
        }
    }
    let what = if done.len() == 1 { "Fattura registrata negli acquisti".to_string() } else { format!("{} fatture registrate negli acquisti", done.len()) };
    if errors.is_empty() {
        cx.msgs.ok(what);
    } else if done.is_empty() {
        cx.msgs.err(errors.join("\n"));
    } else {
        cx.msgs.err(format!("{}, {} no:\n{}", what, errors.len(), errors.join("\n")));
    }
    let warn = warnings_of(cx, &done);
    if !warn.is_empty() {
        cx.msgs.info_dialog("Da controllare negli acquisti registrati", format!("{}\n\nQueste note restano anche fra le note interne del documento.", warn.join("\n\n")));
    }
    if let ([_], [first]) = (list, done.as_slice()) {
        cx.nav.push(Nav::OpenDocument(*first));
    }
}

fn save_xml(cx: &mut Ctx, id: i64) {
    if let Ok(e) = cx.store.einvoice(id) {
        let (name, data) = match &e.original {
            Some(o) => (e.file_name.clone(), o.clone()),
            None => (e.file_name.clone(), e.xml.clone()),
        };
        if let Some(p) = rfd::FileDialog::new().set_file_name(&name).save_file() {
            cx.msgs.check(std::fs::write(&p, data), "File salvato");
        }
    }
}

fn view_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let Some(id) = st.viewing else { return };
    // il file si rilegge solo quando cambia qualcosa: con gli allegati può essere grande
    let (view, _) = super::memo(ctx, "einvoice_view", cx.store.generation(), id, || {
        let e = cx.store.einvoice(id).ok()?;
        let f = openfatt_fatturapa::parse_bytes(&e.xml).map_err(|x| x.0);
        // le semplificate hanno regole loro: i controlli delle ordinarie non valgono
        let simple = openfatt_core::codes::is_valid(openfatt_core::codes::TIPO_DOCUMENTO_SEMPLIFICATA, &e.doc_type);
        let issues = f.as_ref().ok().filter(|_| !simple).map(openfatt_fatturapa::validate).unwrap_or_default();
        Some(View { issues, events: cx.store.einvoice_events(id).unwrap_or_default(), e, f })
    });
    let Some(View { e, f, issues, events }) = view.as_ref() else {
        st.viewing = None;
        return;
    };
    let mut open = true;
    crate::ui::theme::window(format!("Fattura elettronica {}", e.file_name)).open(&mut open).default_size([820.0, 600.0]).show(ctx, |ui| {
        ui.horizontal_wrapped(|ui| {
            theme::pill(ui, e.status.label(), status_tone(e.status));
            if e.unsure {
                theme::pill(ui, "invio da verificare", theme::Tone::Warning);
            }
            if !e.sdi_id.is_empty() {
                ui.label(theme::muted(format!("Identificativo SdI {}", e.sdi_id)));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if theme::button(ui, icon::FILE_PDF, "Visualizza PDF").clicked() {
                match services::einvoice_pdf(&e.xml).and_then(|pdf| services::open_bytes(&format!("{}.pdf", e.file_name), &pdf)) {
                    Ok(_) => {}
                    Err(x) => cx.msgs.err(x),
                }
            }
            if theme::button(ui, icon::FLOPPY_DISK, "Salva file").clicked() {
                save_xml(cx, e.id);
            }
            if theme::button(ui, icon::FILE_CODE, "Apri XML").on_hover_text(format!("Impronta SHA-256 del file: {}", e.hash)).clicked() {
                let stem = e.file_name.trim_end_matches(".p7m").trim_end_matches(".P7M").trim_end_matches(".xml").trim_end_matches(".XML");
                cx.msgs.check(services::open_untrusted(&format!("{}.xml", stem), &e.xml), "");
            }
            if let Some(doc) = e.document_id {
                if theme::button(ui, icon::ARROW_RIGHT, "Apri documento").clicked() {
                    cx.nav.push(Nav::OpenDocument(doc));
                }
            }
            if let Ok(f) = f {
                st.body = st.body.min(f.bodies.len().saturating_sub(1));
                if f.bodies.len() > 1 {
                    ui.add_space(8.0);
                    if theme::ghost(ui, st.body > 0, icon::CARET_LEFT, "").on_hover_text("Fattura precedente").clicked() {
                        st.body -= 1;
                    }
                    ui.label(theme::medium(format!("Fattura {} di {} nel file", st.body + 1, f.bodies.len())));
                    if theme::ghost(ui, st.body + 1 < f.bodies.len(), icon::CARET_RIGHT, "").on_hover_text("Fattura successiva").clicked() {
                        st.body += 1;
                    }
                }
            }
        });
        ui.add_space(4.0);
        let room = (ui.available_height() - 90.0).max(260.0);
        egui::ScrollArea::vertical().max_height(room).show(ui, |ui| match f {
            Ok(f) => invoice(ui, cx, f, st.body, issues),
            Err(x) => {
                ui.label(RichText::new(x).color(widgets::RED));
            }
        });
        theme::rule(ui);
        ui.label(theme::medium("Notifiche dello SdI"));
        if events.is_empty() {
            ui.label(theme::muted("Nessuna notifica"));
        }
        for ev in events {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::muted(widgets::moment(&ev.received_at)));
                ui.label(ev.description.as_str()).on_hover_text(&ev.kind);
            });
        }
        if !e.last_message.is_empty() && events.iter().all(|ev| !ev.description.contains(&e.last_message)) {
            ui.label(RichText::new(&e.last_message).small().color(GRAY));
        }
    });
    if !open {
        st.viewing = None;
    }
}

/// Il contenuto di una fattura come si legge su carta: chi la emette e a chi, le righe in
/// colonna, le scadenze e i totali.
fn invoice(ui: &mut egui::Ui, cx: &mut Ctx, f: &openfatt_fatturapa::FatturaElettronica, body: usize, issues: &[openfatt_fatturapa::Issue]) {
    let pd = openfatt_pdf::from_einvoice(f, body);
    ui.set_width(ui.available_width());
    ui.label(theme::bold(format!("{} n. {} del {}", pd.title, pd.number, pd.date)).size(16.0));
    ui.add_space(2.0);
    let side = |ui: &mut egui::Ui, title: &str, lines: &[String]| -> (egui::layers::ShapeIdx, egui::Rect) {
        let ground = ui.painter().add(egui::Shape::Noop);
        let r = ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::Frame::new().inner_margin(10).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(theme::muted(title).size(12.0));
                for (i, l) in lines.iter().filter(|l| !l.trim().is_empty()).enumerate() {
                    ui.label(if i == 0 { theme::medium(l) } else { RichText::new(l) });
                }
            });
        });
        (ground, r.response.rect)
    };
    // i due riquadri sono alti uguali, quanto il più lungo
    let paint = |ui: &egui::Ui, (ground, r): (egui::layers::ShapeIdx, egui::Rect), bottom: f32| {
        ui.painter().set(ground, egui::Shape::rect_filled(r.with_max_y(bottom), 4, theme::RAISED));
    };
    if ui.available_width() > 520.0 {
        theme::columns(ui, 2, |c| {
            let a = side(&mut c[0], "Cedente / prestatore", &pd.issuer);
            let b = side(&mut c[1], "Cessionario / committente", &pd.recipient);
            let bottom = a.1.bottom().max(b.1.bottom());
            paint(&c[0], a, bottom);
            paint(&c[1], b, bottom);
        });
    } else {
        for (title, lines) in [("Cedente / prestatore", &pd.issuer), ("Cessionario / committente", &pd.recipient)] {
            let a = side(ui, title, lines);
            paint(ui, a, a.1.bottom());
        }
    }
    ui.add_space(6.0);

    // righe: la descrizione prende quello che resta, i numeri sono incolonnati a destra
    const NUMBERS: [(&str, f32); 4] = [("Q.tà", 76.0), ("Prezzo", 96.0), ("Importo", 104.0), ("IVA", 60.0)];
    let width = ui.available_width();
    let words = (width - NUMBERS.iter().map(|(_, w)| w).sum::<f32>() - 16.0).max(120.0);
    let font = egui::FontId::proportional(13.5);
    let row = |ui: &mut egui::Ui, fill: egui::Color32, text: &str, numbers: [&str; 4], font: egui::FontId, color: egui::Color32| {
        let g = ui.fonts(|f| f.layout(text.to_string(), font.clone(), color, words));
        let (r, _) = ui.allocate_exact_size(egui::vec2(width, g.size().y + 8.0), egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 0, fill);
        let top = r.top() + 4.0;
        p.galley(egui::pos2(r.left() + 8.0, top), g, color);
        let mut x = r.left() + 16.0 + words;
        for ((_, w), n) in NUMBERS.iter().zip(numbers) {
            x += w;
            p.text(egui::pos2(x - 8.0, top), egui::Align2::RIGHT_TOP, n, font.clone(), color);
        }
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    row(ui, theme::tint().tint, "Descrizione", [NUMBERS[0].0, NUMBERS[1].0, NUMBERS[2].0, NUMBERS[3].0], egui::FontId::new(13.0, theme::medium_family()), theme::tint().dark);
    for (i, l) in pd.lines.iter().enumerate() {
        let qty = if l.unit.is_empty() { l.qty.clone() } else { format!("{} {}", l.qty, l.unit) };
        let what = if l.discount.is_empty() { l.description.clone() } else { format!("{}\nSconto {}", l.description, l.discount) };
        row(ui, if i % 2 == 1 { theme::RAISED } else { theme::SURFACE }, &what, [&qty, &l.price, &l.total, &l.vat], font.clone(), theme::INK);
    }
    theme::rule(ui);
    ui.spacing_mut().item_spacing.y = 5.0;
    ui.add_space(4.0);

    // totali a destra, sotto gli importi; scadenze a sinistra
    let sum = |ui: &mut egui::Ui| {
        for (k, v, strong) in &pd.totals {
            ui.horizontal(|ui| {
                let (k, v) = if *strong { (theme::bold(k).size(15.0), theme::bold(v).size(15.0)) } else { (theme::muted(k), theme::medium(v)) };
                ui.add_space(8.0);
                ui.label(k);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    ui.label(v);
                });
            });
        }
    };
    let due = |ui: &mut egui::Ui| {
        if !pd.payments.is_empty() {
            ui.label(theme::medium("Pagamento"));
        }
        for (d, m, a) in &pd.payments {
            ui.label(if d == "-" { format!("{} · € {}", m, a) } else { format!("Entro il {} · {} · € {}", d, m, a) });
        }
    };
    if width > 520.0 {
        theme::columns(ui, 2, |c| {
            c[0].with_layout(egui::Layout::top_down(egui::Align::Min), due);
            c[1].with_layout(egui::Layout::top_down(egui::Align::Min), sum);
        });
    } else {
        sum(ui);
        due(ui);
    }
    if !pd.notes.is_empty() {
        ui.add_space(4.0);
        for n in &pd.notes {
            ui.label(theme::muted(n));
        }
    }
    if !issues.is_empty() {
        ui.add_space(6.0);
        ui.label(theme::medium("Controlli formali"));
        for i in issues {
            ui.label(RichText::new(i.to_string()).small().color(if i.severity == openfatt_fatturapa::Severity::Error { widgets::RED } else { ORANGE }));
        }
    }
    let atts = &f.bodies[body].allegati;
    if !atts.is_empty() {
        ui.add_space(6.0);
        ui.label(theme::medium("Allegati"));
        for a in atts {
            if ui.link(format!("{}  {}", icon::PAPERCLIP, a.nome)).clicked() {
                cx.msgs.check(services::open_untrusted(&a.nome, &a.dati), "");
            }
        }
    }
}

/// Colore dello stato: verde quando la fattura è arrivata, rosso se va corretta.
fn status_tone(s: EInvoiceStatus) -> theme::Tone {
    match status_color(s.code()) {
        c if c == widgets::GREEN => theme::Tone::Positive,
        c if c == widgets::RED => theme::Tone::Negative,
        c if c == ORANGE => theme::Tone::Warning,
        _ => theme::Tone::Neutral,
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, dir: Direction) {
    let out = dir == Direction::Out;
    let gen = cx.store.generation();
    let ctx = ui.ctx().clone();
    let search = super::settled(&ctx, ("fe_search", out), &st.search);
    let (list, list_version) = super::memo(&ctx, ("einvoices", out), gen, (search.clone(), st.year), || cx.store.einvoices(dir, &search, st.year).unwrap_or_default());
    let title = if out { "Fatture elettroniche inviate" } else { "Fatture elettroniche ricevute" };
    theme::title_row(ui, &[], title, Some(theme::subline(&[(&widgets::count(list.len(), "voce", "voci"), false)])), |ui| {
        if theme::primary(ui, icon::ENVELOPE_SIMPLE, "Ricevi dalla PEC").on_hover_text("Legge la casella PEC: notifiche dello SdI e fatture dei fornitori").clicked() {
            cx.nav.push(Nav::PecFetch);
        }
        if theme::button(ui, icon::FOLDER_OPEN, "Importa file...").on_hover_text("Lo ZIP o i file .xml/.p7m scaricati dal portale Fatture e Corrispettivi, le fatture di un altro programma, le notifiche SdI").clicked() {
            if let Some(files) = super::bulkimport::pick() {
                cx.nav.push(Nav::ImportInvoices(files));
            }
        }
    });
    view_window(ui.ctx(), cx, st);

    let mut done = false;
    if let Some((id, pw)) = &mut st.pfx_prompt {
        crate::ui::theme::window("Password del certificato").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
            ui.label("Password del file .pfx (non viene memorizzata):");
            let r = widgets::sized(ui, egui::TextEdit::singleline(pw).password(true), 240.0);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::SIGNATURE, "Firma").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                    super::signature::sign_now(cx, *id, pw);
                    done = true;
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    done = true;
                }
            });
        });
    }
    if done {
        st.pfx_prompt = None;
    }

    if let Some(ask) = st.ask.clone() {
        let name = |id: i64| cx.store.einvoice(id).map(|e| format!("{} del {} ({})", e.doc_number, short_date(&e.doc_date), e.party_name)).unwrap_or_default();
        let (title, text) = match &ask {
            Ask::Delete(id) => ("Elimina", format!("Eliminare dall'archivio la fattura elettronica {}?", name(*id))),
            Ask::Sent(id) => ("Segna come inviata", format!("La fattura {} è stata davvero caricata sul portale Fatture e Corrispettivi (o inviata in un altro modo)?\n\nSegnandola come inviata, il programma non la propone più per l'invio.", name(*id))),
            Ask::Unsent(id) => ("Riporta a da inviare", format!("La fattura {} non è mai arrivata allo SdI? Tornerà fra quelle da inviare.", name(*id))),
            Ask::Left(id) => ("È partita", format!("Fra la posta inviata della casella PEC c'è il messaggio con il file della fattura {}?\n\nSarà segnata come inviata, in attesa della risposta dello SdI.", name(*id))),
            Ask::NotLeft(id) => (
                "Non è partita",
                format!("La fattura {} non c'è fra la posta inviata della casella PEC, e nella casella non è arrivata nessuna ricevuta?\n\nTornerà fra quelle da inviare, e si potrà di nuovo modificare. Se invece era partita, lo SdI scarterebbe la seconda copia.", name(*id)),
            ),
            Ask::Registered(ids) => (
                "Segna come già registrata",
                match ids.as_slice() {
                    [id] => format!("Togliere la fattura {} da quelle da registrare, senza creare l'acquisto?\n\nServe per le fatture già registrate a mano. Se nell'archivio c'è l'acquisto con lo stesso numero e la stessa data viene collegato.", name(*id)),
                    many => format!("Togliere {} fatture da quelle da registrare, senza creare gli acquisti?\n\nServe per le fatture già registrate a mano, o in un altro programma.", many.len()),
                },
            ),
        };
        if let Some(yes) = widgets::confirm(ui.ctx(), title, &text) {
            st.ask = None;
            if yes {
                match ask {
                    Ask::Delete(id) => {
                        cx.msgs.check(cx.store.delete_einvoice(id), "Eliminata");
                        st.selected = None;
                        st.grid.selected.clear();
                    }
                    Ask::Sent(id) => {
                        cx.msgs.check(cx.store.mark_einvoice_on_portal(id), "Segnata come inviata");
                    }
                    Ask::Left(id) => {
                        cx.msgs.check(cx.store.einvoice_did_leave(id), "Segnata come inviata");
                    }
                    Ask::NotLeft(id) => {
                        cx.msgs.check(cx.store.einvoice_did_not_leave(id), "Tornata fra le fatture da inviare");
                    }
                    Ask::Unsent(id) => {
                        cx.msgs.check(cx.store.mark_einvoice_unsent(id, "Riportata a mano fra quelle da inviare"), "Tornata fra le fatture da inviare");
                    }
                    Ask::Registered(ids) => {
                        let (mut linked, mut n, mut errors) = (0, 0, Vec::new());
                        for id in ids {
                            match cx.store.mark_incoming_registered(id) {
                                Ok(d) => {
                                    n += 1;
                                    linked += usize::from(d.is_some());
                                }
                                Err(e) => errors.push(e.to_string()),
                            }
                        }
                        let text = match (n, linked) {
                            (1, 1) => "Segnata come registrata e collegata al suo acquisto".to_string(),
                            (1, _) => "Segnata come registrata".to_string(),
                            (n, l) => format!("{} fatture segnate come registrate, {} collegate al loro acquisto", n, l),
                        };
                        if errors.is_empty() {
                            cx.msgs.ok(text);
                        } else {
                            cx.msgs.err(format!("{}. {}", text, errors.join("\n")));
                        }
                    }
                }
            }
        }
    }

    if out {
        todo_panel(ui, cx);
        let (pending, _) = super::memo(&ctx, "documents_without_einvoice", gen, (), || cx.store.documents_without_einvoice().unwrap_or_default());
        if !pending.is_empty() {
            egui::Frame::new().fill(egui::Color32::from_rgb(0xfe, 0xf6, 0xe0)).stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0xf3, 0xdd, 0xa3))).corner_radius(4).inner_margin(egui::Margin::symmetric(10, 5)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let what = if pending.len() == 1 { "Un documento emesso non ha ancora la fattura elettronica".to_string() } else { format!("{} documenti emessi non hanno ancora la fattura elettronica", pending.len()) };
                theme::split_row(ui, "fe_da_generare", |ui| {
                    ui.label(RichText::new(format!("{}  {}", icon::WARNING, what)).color(theme::WARNING));
                }, |ui| {
                    if theme::button(ui, icon::FILE_ARROW_UP, if pending.len() == 1 { "Genera la fattura" } else { "Genera le fatture" }).on_hover_text("Scrive il file di ogni documento e lo mette fra quelli da inviare").clicked() {
                        super::documents::generate_einvoices(cx, &pending);
                    }
                });
            });
            ui.add_space(4.0);
        }
    }
    let sel = st.selected.and_then(|id| list.iter().find(|e| e.id == id)).cloned();
    let picked: Vec<EInvoiceInfo> = if st.grid.selected.len() > 1 { list.iter().filter(|e| st.grid.selected.contains(&e.id)).cloned().collect() } else { Vec::new() };

    // chi non ha partita IVA (un privato) è nella fattura con il codice fiscale
    let by_vat_rc = st.by_vat.get(gen, &(), || {
        let all = cx.store.parties(&openfatt_store::PartyFilter { include_inactive: true, ..Default::default() }).unwrap_or_default();
        let code = |c: &str, id: i64| (!c.trim().is_empty()).then(|| (c.trim().to_uppercase(), id));
        let mut map: std::collections::HashMap<String, i64> = all.iter().filter_map(|p| code(&p.tax_code, p.id)).collect();
        map.extend(all.iter().filter_map(|p| code(&p.vat_number, p.id)));
        map
    });
    let by_vat: &std::collections::HashMap<String, i64> = &by_vat_rc;
    let doc_date = |e: &EInvoiceInfo| chrono::NaiveDate::parse_from_str(&e.doc_date, "%Y-%m-%d").ok();
    let cols: Vec<Col<EInvoiceInfo>> = vec![
        Col::new("date", "Data", 90.0, move |e: &EInvoiceInfo| Val::Date(doc_date(e))),
        Col::text("type", "Tipo", 70.0, |e: &EInvoiceInfo| e.doc_type.clone()).group(),
        Col::text("num", "Numero", 90.0, |e: &EInvoiceInfo| e.doc_number.clone()),
        Col::text("party", if out { "Cliente" } else { "Fornitore" }, 260.0, |e: &EInvoiceInfo| e.party_name.clone()).group().opens(move |e: &EInvoiceInfo| by_vat.get(e.party_vat.trim_start_matches("IT")).or_else(|| by_vat.get(&e.party_vat)).copied().map(Ref::Party)),
        Col::text("vat", "P.IVA", 120.0, |e: &EInvoiceInfo| e.party_vat.clone()).hidden(),
        Col::money("total", "Totale", 100.0, |e: &EInvoiceInfo| e.total).total(),
        Col::text("status", "Stato", 200.0, |e: &EInvoiceInfo| e.status.label().to_string()).group().render(|ui: &mut egui::Ui, e: &EInvoiceInfo| {
            theme::pill(ui, e.status.label(), status_tone(e.status));
            if e.direction == Direction::Out && e.status == EInvoiceStatus::ToSend {
                if e.unsure {
                    ui.label(RichText::new("invio da verificare").small().color(ORANGE)).on_hover_text(&e.last_message);
                } else if e.is_signed() {
                    ui.label(RichText::new("\u{EBAC} firmata").small().color(widgets::GREEN));
                } else if e.is_pa() {
                    ui.label(RichText::new("da firmare").small().color(widgets::RED));
                }
            }
            if e.is_own_copy() {
                ui.label(RichText::new("copia propria").small().color(GRAY)).on_hover_text("Copia di un'integrazione o autofattura di questa azienda, restituita dallo SdI: non è un acquisto");
            }
        }),
        Col::text("file", "File", 260.0, |e: &EInvoiceInfo| e.file_name.clone()),
    ];

    theme::card_frame().inner_margin(0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 4)).show(ui, |ui| {
            theme::split_row(ui, ("einvoices_filters", out), |ui| {
                ui.set_min_height(27.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text(format!("{}  {}, numero, nome file, P.IVA", icon::MAGNIFYING_GLASS, if out { "Cliente" } else { "Fornitore" })), 280.0);
                egui::ComboBox::from_id_salt("fe_year").selected_text(format!("{}  {}", icon::CALENDAR_BLANK, st.year.map(|y| y.to_string()).unwrap_or_else(|| "Tutti gli anni".into()))).show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.year, None, "Tutti gli anni");
                    let cur = chrono::Local::now().year();
                    for y in (cur - 6..=cur).rev() {
                        ui.selectable_value(&mut st.year, Some(y), y.to_string());
                    }
                });
            }, |ui| {
                st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &list, "Fatture elettroniche");
            });
        });
        theme::rule(ui);
        // ---- barra delle azioni sulle fatture scelte ----
        let none = sel.is_none() && picked.is_empty();
        if !list.is_empty() {
            egui::Frame::new().fill(if none { theme::SURFACE } else { egui::Color32::from_rgb(0xf5, 0xf8, 0xfc) }).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.set_min_height(theme::BUTTON);
                ui.spacing_mut().item_spacing.x = 4.0;
                if !picked.is_empty() {
                    batch_buttons(ui, cx, st, &picked, dir);
                } else if let Some(e) = &sel {
                    one_buttons(ui, cx, st, e);
                } else {
                    ui.label(theme::muted("Scegli una o più fatture per vedere cosa si può fare · doppio clic per aprirne una"));
                }
            });
        });
        theme::rule(ui);
        }
        if let (Some(id), true) = (st.selected, st.grid.selected.is_empty()) {
            st.grid.select_only(id);
        }
        let avail = ui.available_height() - 4.0;
        st.grid.version = list_version;
        st.grid.empty = match (search.trim().is_empty(), out) {
            (false, _) => "Nessuna fattura trovata",
            (true, true) => "Nessuna fattura elettronica: si generano da «Fatture e note»",
            (true, false) => "Nessuna fattura ricevuta: arrivano dalla PEC, o si importano i file scaricati dal portale Fatture e Corrispettivi",
        };
        let ev = st.grid.show(ui, cx.store, &cols, &list, |e| e.id, avail, true, 24.0);
        st.selected = st.grid.single();
        if ev.opened.is_some() {
            st.viewing = ev.opened;
            st.body = 0;
        }
    });
}

/// Quello che si può fare con la fattura scelta.
fn one_buttons(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, e: &EInvoiceInfo) {
    if theme::ghost(ui, true, icon::EYE, "Visualizza").clicked() {
        st.viewing = Some(e.id);
        st.body = 0;
    }
    if theme::ghost(ui, true, icon::FLOPPY_DISK, "Salva file").clicked() {
        save_xml(cx, e.id);
    }
    if e.signed && theme::ghost(ui, true, icon::SEAL_CHECK, "Verifica firma").clicked() {
        if let Some(o) = cx.msgs.check(cx.store.einvoice(e.id), "").and_then(|e| e.original) {
            super::signature::verify_dialog(cx, &o);
        }
    }
    if e.direction == Direction::Out {
        // finché non si sa se è partita, il file resta com'è
        let doubt = e.unsure && e.status == EInvoiceStatus::ToSend;
        if e.status == EInvoiceStatus::ToSend {
            if doubt {
                if theme::ghost(ui, true, icon::CHECK, "È partita").on_hover_text("Se il messaggio con la fattura è fra la posta inviata della casella PEC").clicked() {
                    st.ask = Some(Ask::Left(e.id));
                }
                if theme::ghost(ui, true, icon::X, "Non è partita").on_hover_text("Se nella casella PEC non c'è: torna fra quelle da inviare").clicked() {
                    st.ask = Some(Ask::NotLeft(e.id));
                }
            } else if !e.is_signed() {
                if theme::ghost(ui, true, icon::SIGNATURE, "Firma").on_hover_text("Firma digitale CAdES con il certificato scelto in Opzioni > Firma digitale").clicked() {
                    match services::sign_config(cx.store).source {
                        openfatt_sign::SignSource::None => {
                            cx.msgs.warn("Scegliere il certificato in Opzioni > Firma digitale, oppure firmare con un programma esterno e usare 'Carica file firmato'")
                        }
                        openfatt_sign::SignSource::Pfx { .. } => st.pfx_prompt = Some((e.id, String::new())),
                        openfatt_sign::SignSource::Store { .. } => super::signature::sign_now(cx, e.id, ""),
                    }
                }
                if theme::ghost(ui, true, icon::UPLOAD_SIMPLE, "Carica file firmato").on_hover_text("File .p7m firmato con un programma esterno partendo dall'XML salvato da qui").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("File firmato", &["p7m", "P7M"]).pick_file() {
                        match std::fs::read(&p).map_err(|x| x.to_string()).and_then(|b| services::attach_external_signature(cx.store, e.id, &b)) {
                            Ok(note) => cx.msgs.ok(note),
                            Err(x) => cx.msgs.err(x),
                        }
                    }
                }
            } else if theme::ghost(ui, true, icon::X, "Rimuovi firma").clicked() {
                cx.msgs.check(cx.store.remove_signature(e.id), "Firma rimossa");
            }
            if theme::ghost(ui, true, icon::PAPER_PLANE_TILT, "Invia allo SdI via PEC").clicked() {
                cx.nav.push(Nav::PecSend(e.id));
            }
            if !doubt && theme::ghost(ui, true, icon::CHECK, "Segna come inviata").on_hover_text("Se il file è stato caricato manualmente sul portale Fatture e Corrispettivi").clicked() {
                st.ask = Some(Ask::Sent(e.id));
            }
        }
        if e.status == EInvoiceStatus::Sent && e.sdi_id.is_empty() && theme::ghost(ui, true, icon::ARROW_COUNTER_CLOCKWISE, "Riporta a da inviare").on_hover_text("Se era stata segnata come inviata per sbaglio, o lo SdI non l'ha mai ricevuta").clicked() {
            st.ask = Some(Ask::Unsent(e.id));
        }
        if let (EInvoiceStatus::Rejected, Some(doc)) = (e.status, e.document_id) {
            if theme::ghost(ui, true, icon::PENCIL_SIMPLE, "Correggi documento").on_hover_text("Correggere e rigenerare: la fattura scartata va reinviata entro 5 giorni con stesso numero e data").clicked() {
                cx.nav.push(Nav::OpenDocument(doc));
            }
            if theme::ghost(ui, true, icon::FILE_ARROW_UP, "Rigenera").clicked() {
                super::documents::generate_einvoices(cx, &[doc]);
            }
        }
        if !doubt && matches!(e.status, EInvoiceStatus::ToSend | EInvoiceStatus::Rejected) && theme::ghost_colored(ui, true, icon::TRASH, "Elimina", theme::NEGATIVE).clicked() {
            st.ask = Some(Ask::Delete(e.id));
        }
    } else {
        if e.status == EInvoiceStatus::Received && theme::ghost(ui, true, icon::CHECK, "Registra come acquisto").clicked() {
            register(cx, std::slice::from_ref(e));
        }
        if e.status == EInvoiceStatus::Received && theme::ghost(ui, true, icon::CHECKS, "Segna come già registrata").on_hover_text("Per le fatture già registrate a mano: le toglie da quelle da registrare senza creare un altro acquisto").clicked() {
            st.ask = Some(Ask::Registered(vec![e.id]));
        }
        if e.can_go_back() && theme::ghost(ui, true, icon::ARROW_COUNTER_CLOCKWISE, "Riporta a da registrare").clicked() {
            cx.msgs.check(cx.store.mark_incoming_received(e.id), "Tornata fra le fatture da registrare");
        }
        if let Some(doc) = e.document_id {
            if theme::ghost(ui, true, icon::ARROW_RIGHT, "Apri registrazione").clicked() {
                cx.nav.push(Nav::OpenDocument(doc));
            }
        }
        if theme::ghost_colored(ui, true, icon::TRASH, "Elimina", theme::NEGATIVE).clicked() {
            st.ask = Some(Ask::Delete(e.id));
        }
    }
}

/// "2026-03-31" -> "31/03/2026"
fn short_date(s: &str) -> String {
    s.get(..10).map(|d| d.split('-').rev().collect::<Vec<_>>().join("/")).unwrap_or_default()
}

/// Comandi per più fatture insieme.
fn batch_buttons(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, picked: &[EInvoiceInfo], dir: Direction) {
    ui.label(format!("{} · € {}", widgets::count(picked.len(), "fattura scelta", "fatture scelte"), widgets::eur(picked.iter().map(|e| e.total).sum())));
    ui.add_space(8.0);
    if dir == Direction::Out {
        let ready: Vec<i64> = picked.iter().filter(|e| e.can_send()).map(|e| e.id).collect();
        let waiting = picked.iter().filter(|e| e.status == EInvoiceStatus::ToSend).count() - ready.len();
        if theme::ghost(ui, !ready.is_empty(), icon::PAPER_PLANE_TILT, &format!("Invia {} allo SdI via PEC", ready.len())).clicked() {
            if waiting > 0 {
                cx.msgs.warn(match waiting {
                    1 => "1 fattura non parte: va prima firmata, o il suo invio precedente va verificato".to_string(),
                    n => format!("{} fatture non partono: vanno prima firmate, o il loro invio precedente va verificato", n),
                });
            }
            cx.nav.push(Nav::PecSendMany(ready));
        }
    } else {
        let todo: Vec<EInvoiceInfo> = picked.iter().filter(|e| e.status == EInvoiceStatus::Received).cloned().collect();
        if theme::ghost(ui, !todo.is_empty(), icon::CHECK, &format!("Registra {} come acquisti", todo.len())).clicked() {
            register(cx, &todo);
        }
        if theme::ghost(ui, !todo.is_empty(), icon::CHECKS, &format!("Segna {} come già registrate", todo.len())).on_hover_text("Per le fatture già registrate a mano, o in un altro programma").clicked() {
            st.ask = Some(Ask::Registered(todo.iter().map(|e| e.id).collect()));
        }
    }
}

/// Fatture da gestire secondo l'esito dello SdI: cosa fare ed entro quando.
fn todo_panel(ui: &mut egui::Ui, cx: &mut Ctx) {
    let today = chrono::Local::now().date_naive();
    let (tasks, _) = super::memo(ui.ctx(), "sdi_tasks", cx.store.generation(), today, || cx.store.sdi_tasks(today).unwrap_or_default());
    if tasks.is_empty() {
        return;
    }
    let urgent = tasks.iter().filter(|t| t.needs_action()).count();
    let title = if urgent == 0 { format!("In attesa di esito ({})", tasks.len()) } else { format!("Da gestire ({}){}", urgent, if tasks.len() > urgent { format!(" · in attesa {}", tasks.len() - urgent) } else { String::new() }) };
    theme::card_frame().inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::CollapsingHeader::new(theme::medium(title)).id_salt("sdi_todo").default_open(urgent > 0).show_unindented(ui, |ui| {
            // cinque righe alla volta: con molte fatture in attesa l'elenco sotto resta visibile
            egui::ScrollArea::vertical().max_height(140.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, t) in tasks.iter().enumerate() {
                    egui::Frame::new().fill(if i % 2 == 0 { theme::RAISED } else { theme::SURFACE }).inner_margin(egui::Margin::symmetric(6, 1)).show(ui, |ui| task_row(ui, cx, t, today));
                }
            });
        });
    });
    ui.add_space(4.0);
}

/// Una fattura da gestire: cosa fare, quale, entro quando e i pulsanti per farlo.
fn task_row(ui: &mut egui::Ui, cx: &mut Ctx, t: &openfatt_store::SdiTask, today: chrono::NaiveDate) {
    let late = t.overdue(today);
    let width = ui.available_width();
    let cell = |ui: &mut egui::Ui, w: f32, text: RichText| {
        ui.allocate_ui_with_layout(egui::vec2(w, theme::BUTTON), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(w);
            ui.add(egui::Label::new(text).truncate());
        });
    };
    ui.horizontal(|ui| {
        let color = if late { widgets::RED } else if t.needs_action() { ORANGE } else { GRAY };
        cell(ui, (width * 0.19).clamp(120.0, 190.0), theme::medium(t.action.label()).color(color));
        cell(ui, (width * 0.27).clamp(170.0, 330.0), RichText::new(format!("{} del {} · {}", t.doc_number, short_date(&t.doc_date), t.party_name)));
        cell(ui, 156.0, match t.deadline {
            Some(d) if late => RichText::new(format!("scaduto il {}", d.format("%d/%m/%Y"))).color(widgets::RED),
            Some(d) => RichText::new(format!("entro il {}", d.format("%d/%m/%Y"))),
            None => RichText::new(format!("dal {}", t.since.format("%d/%m/%Y"))).color(GRAY),
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(doc_id) = t.document_id {
                if theme::ghost(ui, true, icon::ARROW_RIGHT, "Apri").clicked() {
                    cx.nav.push(Nav::OpenDocument(doc_id));
                }
                match t.action {
                    SdiAction::CourtesyCopy => {
                        if theme::ghost(ui, true, icon::CHECK, "Già fatto").on_hover_text("La copia è già stata mandata al cliente").clicked() {
                            cx.msgs.check(cx.store.mark_courtesy_copy(t.einvoice_id), "Segnata come inviata");
                        }
                        if theme::ghost(ui, true, icon::ENVELOPE_SIMPLE, "Prepara email").clicked() {
                            courtesy_mail(cx, doc_id, t.einvoice_id);
                        }
                    }
                    SdiAction::CreditNote => {
                        if theme::ghost(ui, true, icon::FILE_MINUS, "Nota di credito").on_hover_text("Crea la nota di credito che storna la fattura rifiutata").clicked() {
                            match cx.store.transform(&[doc_id], openfatt_core::model::DocKind::CreditNote) {
                                Ok(nc) => cx.nav.push(Nav::EditDocument(nc)),
                                Err(e) => cx.msgs.err(e.to_string()),
                            }
                        }
                    }
                    SdiAction::CheckMailbox => {
                        if theme::ghost(ui, true, icon::ENVELOPE_SIMPLE, "Ricevi dalla PEC").clicked() {
                            cx.nav.push(Nav::PecFetch);
                        }
                    }
                    _ => {}
                }
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(&t.detail).small().color(GRAY)).truncate()).on_hover_text(&t.detail);
            });
        });
    });
}

/// Prepara l'email con la copia di cortesia di una fattura che lo SdI non è riuscito a recapitare.
fn courtesy_mail(cx: &mut Ctx, document: i64, einvoice: i64) {
    match cx.store.document(document).map_err(|e| e.to_string()).and_then(|d| crate::mailer::for_document(cx.store, &d)) {
        Ok(mut c) => {
            c.subject = format!("Copia di cortesia - {}", c.subject);
            c.body = format!("La fattura elettronica non è stata recapitata dal Sistema di Interscambio al suo indirizzo telematico: l'originale è comunque emesso e disponibile nella sua area riservata del sito dell'Agenzia delle Entrate (Fatture e Corrispettivi). In allegato una copia di cortesia.\n\n{}", c.body);
            cx.nav.push(Nav::Mail(vec![c]));
            cx.msgs.check(cx.store.mark_courtesy_copy(einvoice), "");
        }
        Err(e) => cx.msgs.err(e),
    }
}
