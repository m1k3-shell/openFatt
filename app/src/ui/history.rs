//! Cronologia delle modifiche di un documento e cestino.

use eframe::egui;
use openfatt_core::model::Document;
use openfatt_store::{document_changes, DocVersion, Restored, TrashItem, TRASH_DAYS};
use rust_decimal::Decimal;

use super::grid::{Col, Grid, Val};
use super::theme::{self, icon, Tone};
use super::{widgets, Ctx, Nav};
use crate::services;

// ----------------------------------------------------------------------
// Cronologia
// ----------------------------------------------------------------------

/// Modifiche mostrate per ogni salvataggio, prima di "e altre N".
const SHOWN: usize = 6;

/// Una modifica: quando, di chi, che cosa è cambiato, e com'era il documento prima.
struct Change {
    version: DocVersion,
    before: Document,
    what: Vec<String>,
}

/// Finestra con le modifiche di un documento, dalla più recente.
pub struct Dialog {
    doc: i64,
    /// Versione da rimettere, in attesa di conferma (ci sono modifiche non salvate).
    ask: Option<i64>,
}

/// Che cosa ha chiesto la finestra.
pub enum Asked {
    Nothing,
    Close,
    /// Rimettere nel documento questa versione della cronologia.
    Restore(i64),
}

impl Dialog {
    pub fn new(doc: i64) -> Self {
        Dialog { doc, ask: None }
    }

    /// `editable`: il documento aperto si può modificare; `dirty`: ha modifiche non salvate.
    pub fn show(&mut self, ctx: &egui::Context, cx: &mut Ctx, title: &str, editable: bool, dirty: bool) -> Asked {
        let store = cx.store;
        let doc = self.doc;
        let (list, _) = super::memo(ctx, "cronologia", store.generation(), doc, || {
            let mut out: Vec<Change> = Vec::new();
            let mut after = store.document(doc).ok();
            for v in store.document_versions(doc).unwrap_or_default() {
                let Ok(before) = store.document_version(v.id) else { continue };
                let what = after.as_ref().map(|a| document_changes(&before, a)).unwrap_or_default();
                after = Some(before.clone());
                out.push(Change { version: v, before, what });
            }
            out
        });
        let mut asked = Asked::Nothing;
        let mut open = true;
        theme::window(format!("Cronologia di {}", title)).id(egui::Id::new("cronologia_doc")).open(&mut open).default_width(640.0).show(ctx, |ui| {
            if list.is_empty() {
                ui.label(theme::muted("Nessuna modifica: il documento è ancora com'è stato salvato la prima volta."));
                ui.add_space(8.0);
                if theme::button(ui, icon::X, "Chiudi").clicked() {
                    asked = Asked::Close;
                }
                return;
            }
            ui.label(theme::muted("Ogni volta che il documento cambia, com'era prima resta qui (le ultime 30 modifiche)."));
            ui.add_space(6.0);
            let h = (ui.ctx().screen_rect().height() - 260.0).clamp(160.0, 460.0);
            egui::ScrollArea::vertical().id_salt("cronologia").max_height(h).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (i, c) in list.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(8.0);
                        theme::rule(ui);
                        ui.add_space(8.0);
                    }
                    let who = if c.version.replaced_by.trim().is_empty() { String::new() } else { format!(" · {}", c.version.replaced_by) };
                    theme::split_row(
                        ui,
                        ("cronologia", c.version.id),
                        |ui| {
                            ui.label(theme::medium(format!("Modifica del {}{}", c.version.replaced_at.format("%d/%m/%Y alle %H:%M"), who)));
                        },
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if editable && theme::ghost(ui, true, icon::CLOCK_COUNTER_CLOCKWISE, "Torna a prima").on_hover_text("Rimette nel documento com'era prima di questa modifica: si controlla e poi si salva").clicked() {
                                if dirty {
                                    self.ask = Some(c.version.id);
                                } else {
                                    asked = Asked::Restore(c.version.id);
                                }
                            }
                            if theme::ghost(ui, true, icon::PRINTER, "Com'era").on_hover_text("Apre in PDF il documento com'era prima di questa modifica").clicked() {
                                let name = format!("{} {} com'era il {}.pdf", c.before.kind.label(), c.before.number_label().replace(['/', '(', ')'], "-"), c.version.replaced_at.format("%Y-%m-%d %H%M"));
                                if let Err(e) = services::document_pdf(store, &c.before).and_then(|pdf| services::open_bytes(&name, &pdf)) {
                                    cx.msgs.err(e);
                                }
                            }
                        },
                    );
                    if c.what.is_empty() {
                        ui.label(theme::muted("Cambiati dati che non si vedono nel documento."));
                    }
                    for w in c.what.iter().take(SHOWN) {
                        ui.add(egui::Label::new(format!("•  {}", w)).wrap());
                    }
                    if c.what.len() > SHOWN {
                        ui.label(theme::muted(format!("e altre {} modifiche", c.what.len() - SHOWN))).on_hover_text(c.what[SHOWN..].join("\n"));
                    }
                }
            });
            ui.add_space(10.0);
            if theme::button(ui, icon::X, "Chiudi").clicked() {
                asked = Asked::Close;
            }
        });
        if let Some(v) = self.ask {
            match widgets::confirm(ctx, "Torna a prima", "Il documento aperto ha modifiche non salvate: tornando a una versione precedente si perdono. Continuare?") {
                Some(true) => {
                    self.ask = None;
                    asked = Asked::Restore(v);
                }
                Some(false) => self.ask = None,
                None => {}
            }
        }
        if open {
            asked
        } else {
            Asked::Close
        }
    }
}

// ----------------------------------------------------------------------
// Cestino
// ----------------------------------------------------------------------

/// Da aggiungere alla domanda prima di eliminare.
pub fn trash_note() -> String {
    format!("Resta nel cestino (Archivi > Cestino) per {} giorni: fino ad allora si può ripristinare.", TRASH_DAYS)
}

pub struct TrashState {
    grid: Grid,
    /// Cosa eliminare per sempre: una voce, oppure tutto (None).
    ask: Option<Option<TrashItem>>,
}

impl Default for TrashState {
    fn default() -> Self {
        TrashState { grid: Grid::new("cestino"), ask: None }
    }
}

pub fn trash(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut TrashState) {
    let (list, version) = super::memo(ui.ctx(), "cestino", cx.store.generation(), (), || cx.store.trash_items().unwrap_or_default());
    let sub = if list.is_empty() { "vuoto".to_string() } else { super::widgets::count(list.len(), "voce", "voci") };
    theme::title_row(ui, &["Archivi"], "Cestino", Some(theme::subline(&[(sub.as_str(), false)])), |ui| {
        if theme::button_enabled(ui, !list.is_empty(), icon::TRASH, "Svuota il cestino...").clicked() {
            st.ask = Some(None);
        }
    });
    if let Some(what) = st.ask.clone() {
        let text = match &what {
            Some(t) => format!("Eliminare per sempre «{}», con i suoi allegati e le sue note? Non si potrà più ripristinare.", t.title),
            None => format!("Eliminare per sempre tutto quello che c'è nel cestino ({}), con gli allegati e le note? Non si potrà più ripristinare.", sub),
        };
        match widgets::confirm(ui.ctx(), "Elimina per sempre", &text) {
            Some(true) => {
                st.ask = None;
                match what {
                    Some(t) => {
                        cx.msgs.check(cx.store.delete_from_trash(t.id), "Eliminato per sempre");
                    }
                    None => {
                        if let Some(n) = cx.msgs.check(cx.store.empty_trash(), "") {
                            cx.msgs.ok(if n == 1 { "Cestino svuotato: 1 voce eliminata".to_string() } else { format!("Cestino svuotato: {} voci eliminate", n) });
                        }
                    }
                }
            }
            Some(false) => st.ask = None,
            None => {}
        }
    }
    ui.add(egui::Label::new(theme::muted(format!("Documenti, clienti, fornitori e articoli eliminati restano qui {} giorni, con i loro allegati e le loro note. Un documento emesso, ripristinandolo, torna in bozza.", TRASH_DAYS))).wrap());
    ui.add_space(8.0);
    if list.is_empty() {
        theme::card(ui, "Il cestino è vuoto", |_| {}, |ui| {
            ui.label(theme::muted("Quello che si elimina dagli elenchi compare qui e si può ripristinare."));
        });
        return;
    }
    let now = chrono::Local::now().naive_local();
    let restore = std::cell::Cell::new(None);
    let remove = std::cell::Cell::new(None);
    let (restore_ref, remove_ref) = (&restore, &remove);
    let cols: Vec<Col<TrashItem>> = vec![
        Col::text("what", "Tipo", 150.0, |t: &TrashItem| t.what().to_string()).group(),
        Col::text("title", "Che cosa", 420.0, |t: &TrashItem| t.title.clone()),
        Col::new("when", "Eliminato il", 100.0, |t: &TrashItem| Val::Date(Some(t.deleted_at.date()))).group(),
        Col::text("who", "Da", 110.0, |t: &TrashItem| t.deleted_by.clone()).group(),
        Col::new("left", "Giorni rimasti", 110.0, move |t: &TrashItem| Val::Num(Decimal::from(t.days_left(now)), 0)).right().render(move |ui: &mut egui::Ui, t: &TrashItem| {
            let n = t.days_left(now);
            super::grid::right_cell(ui, |ui| {
                theme::pill(ui, &n.to_string(), if n <= 7 { Tone::Warning } else { Tone::Neutral });
            });
        }),
        Col::text("act", "", 250.0, |_: &TrashItem| String::new()).render(move |ui: &mut egui::Ui, t: &TrashItem| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if theme::ghost(ui, true, icon::ARROW_COUNTER_CLOCKWISE, "Ripristina").clicked() {
                restore_ref.set(Some(t.id));
            }
            if theme::ghost_colored(ui, true, icon::TRASH, "Elimina", theme::NEGATIVE).on_hover_text("Elimina per sempre, senza aspettare la scadenza").clicked() {
                remove_ref.set(Some(t.id));
            }
        }),
    ];
    theme::split_row(ui, "cestino:barra", |_| {}, |ui| {
        st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &list, "Cestino");
    });
    let h = ui.available_height() - 4.0;
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        st.grid.version = version;
        st.grid.show(ui, cx.store, &cols, &list, |t| t.id, h - 24.0, false, 32.0);
    });
    if let Some(id) = remove.get() {
        st.ask = Some(list.iter().find(|t| t.id == id).cloned());
    }
    if let Some(id) = restore.get() {
        if let Some(r) = cx.msgs.check(cx.store.restore_from_trash(id), "") {
            restored(cx, r);
        }
    }
}

/// Apre quello che è tornato dal cestino e dice che cosa c'è da controllare.
fn restored(cx: &mut Ctx, r: Restored) {
    let to_check = |cx: &mut Ctx, title: &str, name: &str, check: Vec<String>| {
        if !check.is_empty() {
            cx.msgs.info_dialog(title, format!("{}:\n\n{}", name, check.iter().map(|c| format!("•  {}", c)).collect::<Vec<_>>().join("\n")));
        }
    };
    match r {
        Restored::Document(d, check) => {
            cx.msgs.ok(format!("Ripristinato: {}", d.title()));
            to_check(cx, "Documento ripristinato", &d.title(), check);
            cx.nav.push(Nav::OpenDocument(d.id));
        }
        Restored::Party(p, check) => {
            cx.msgs.ok(format!("Ripristinato: {}", p.display_name()));
            to_check(cx, "Scheda ripristinata", &p.display_name(), check);
            let role = if p.role.is_customer() { openfatt_core::model::PartyRole::Customer } else { openfatt_core::model::PartyRole::Supplier };
            cx.nav.push(Nav::FindParty(role, p.id, p.display_name()));
        }
        Restored::Product(p, check) => {
            cx.msgs.ok(format!("Ripristinato: {} {}", p.code, p.description));
            to_check(cx, "Articolo ripristinato", &p.description, check);
            cx.nav.push(Nav::FindProduct(p.id, p.code.clone()));
        }
    }
}
