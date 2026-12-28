//! Schermata delle copie di sicurezza: destinazioni, stato, copie presenti e ripristino.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use eframe::egui::{self, RichText};
use openfatt_backup::{Dest, DestKind, Manifest};

use super::theme::{self, icon, Tone};
use super::{Ctx, Nav};
use crate::backups::{self, Manager};
use crate::recovery::guarded;

#[derive(Default)]
pub struct State {
    add: Option<AddForm>,
    copies: Option<Copies>,
    confirm_remove: Option<(String, String)>,
    restored: Option<PathBuf>,
    from_file: Option<FromFile>,
    testing: Option<(String, Receiver<Result<String, String>>)>,
}

struct AddForm {
    dest: Dest,
    secret: String,
    pass1: String,
    pass2: String,
    error: String,
    rx: Option<Receiver<Result<String, String>>>,
}

struct Copies {
    dest: Dest,
    list: Vec<Manifest>,
    error: String,
    password: String,
    rx: Option<Receiver<Result<Vec<Manifest>, String>>>,
    restoring: Option<Receiver<Result<PathBuf, String>>>,
}

struct FromFile {
    file: PathBuf,
    password: String,
    error: String,
    rx: Option<Receiver<Result<PathBuf, String>>>,
    /// Scelta con «Apri»: si può ancora aprire così com'è.
    opened: bool,
    /// È un archivio con l'ultimo lavoro ancora a parte, non una copia: si può solo aprire.
    pending: bool,
}

/// Archivio scelto con «Apri». Se è una copia di sicurezza si propone di ripristinarla: a
/// lavorarci sopra cambierebbe, e quelle vecchie si eliminano da sole.
pub fn opening(file: PathBuf) -> Nav {
    let same = |a: &std::path::Path, b: &std::path::Path| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    let daily = file.parent().is_some_and(|d| same(d, &crate::config::backup_dir()));
    if daily || openfatt_backup::is_copy(&file) {
        let plain = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("gadb"));
        Nav::RestoreCopy(file, plain)
    } else {
        Nav::OpenArchive(file)
    }
}

/// Fa scegliere una copia, partendo dalla cartella di quelle giornaliere se ce ne sono.
pub fn pick_copy() -> Option<PathBuf> {
    let dir = crate::config::backup_dir();
    let some = std::fs::read_dir(&dir).is_ok_and(|mut l| l.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "gadb"))));
    let d = rfd::FileDialog::new().set_title("Copia da ripristinare").add_filter("Copie openFatt", &["gadb", "enc"]);
    if some { d.set_directory(dir) } else { d }.pick_file()
}

impl State {
    pub fn restore_copy(&mut self, file: PathBuf, opened: bool) {
        let pending = openfatt_backup::has_pending_work(&file);
        self.from_file = Some(FromFile { file, password: String::new(), error: String::new(), rx: None, opened, pending });
    }
}

/// Finestre che nel programma si aprono solo con un file o una destinazione vera, da provare a
/// ogni dimensione.
#[cfg(test)]
pub const DEMOS: [&str; 7] = ["lettura delle copie", "copie trovate", "copie non leggibili", "ripristino da un file", "copia scelta con Apri", "archivio al posto di una copia", "ripristino completato"];

#[cfg(test)]
impl State {
    pub fn demo(what: &str) -> State {
        let copies = |list: Vec<Manifest>, error: &str| Copies { dest: new_dest(DestKind::Folder, "Disco USB dell'ufficio", r"E:\Copie openFatt".into()).dest, list, error: error.into(), password: String::new(), rx: None, restoring: None };
        let mut st = State::default();
        match what {
            "lettura delle copie" => st.copies = Some(Copies { rx: Some(channel().1), ..copies(Vec::new(), "") }),
            "copie trovate" => {
                let one = |n: i64| Manifest {
                    file: format!("Bottega Demo S.r.l. 2026-12-{:02} 18.30.gadb.gz", n),
                    created: format!("2026-12-{:02} 18:30:00", n),
                    size: 4_300_000 + n as u64 * 1_234,
                    sha256: "0".repeat(64),
                    plain_sha256: "1".repeat(64),
                    encrypted: n % 2 == 0,
                    counts: [("documents".to_string(), 1200 + n), ("parties".to_string(), 340)].into(),
                    app_version: "0.1.26".into(),
                };
                st.copies = Some(copies((1..28).rev().map(one).collect(), ""));
            }
            "copie non leggibili" => st.copies = Some(copies(Vec::new(), "Impossibile leggere la cartella E:\\Copie openFatt: il dispositivo non è pronto. Collegare il disco e riprovare.")),
            "ripristino da un file" => st.from_file = Some(FromFile { file: r"E:\Copie openFatt\Bottega Demo S.r.l. 2026-12-24 18.30.gadb.enc".into(), password: String::new(), error: "Password errata o file rovinato".into(), rx: None, opened: false, pending: false }),
            "copia scelta con Apri" => st.restore_copy(r"C:\Users\utente\Documents\openFatt\Copie di sicurezza\Bottega Demo S.r.l. 2026-12-24.gadb".into(), true),
            "archivio al posto di una copia" => st.from_file = Some(FromFile { file: r"C:\Users\utente\Documents\openFatt\Bottega Demo S.r.l..gadb".into(), password: String::new(), error: String::new(), rx: None, opened: false, pending: true }),
            "ripristino completato" => st.restored = Some(r"C:\Users\utente\Documents\openFatt\Bottega Demo S.r.l. (ripristinato il 27-12-2026).gadb".into()),
            _ => unreachable!("{}", what),
        }
        st
    }
}

fn new_dest(kind: DestKind, name: &str, path: String) -> AddForm {
    AddForm { dest: Dest { id: openfatt_backup::new_id(), name: name.to_string(), kind, path, enabled: true, ..Default::default() }, secret: String::new(), pass1: String::new(), pass2: String::new(), error: String::new(), rx: None }
}

fn output_path(stem: &str) -> PathBuf {
    crate::config::documents_dir().join(format!("{} ripristinato {}.gadb", stem, chrono::Local::now().format("%Y-%m-%d %H-%M-%S")))
}

fn same_disk(a: &str, b: &std::path::Path) -> bool {
    let bs = b.to_string_lossy();
    a.len() >= 2 && bs.len() >= 2 && a[..2].eq_ignore_ascii_case(&bs[..2])
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, m: &mut Manager) {
    let sub = m.summary().1;
    let running = m.running();
    theme::title_row(ui, &[], "Copie di sicurezza", Some(theme::subline(&[(sub.as_str(), false)])), |ui| {
        if theme::primary_enabled(ui, !running && !m.active().is_empty(), icon::ARROWS_CLOCKWISE, "Esegui ora").clicked() {
            m.start();
        }
    });
    if running {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(m.progress_text());
        });
    }

    // ---- pianificazione
    theme::card(ui, "Automatismi", |_| {}, |ui| {
        let before = m.cfg.clone();
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut m.cfg.enabled, "Copie automatiche");
            ui.label("mentre si lavora, ogni");
            ui.add(egui::DragValue::new(&mut m.cfg.interval_hours).range(1..=24).suffix(" ore"));
            ui.label("e a ogni chiusura del programma.");
            ui.add_space(12.0);
            theme::room_for(ui, 330.0);
            ui.label("Avvisa se una destinazione è ferma da");
            ui.add(egui::DragValue::new(&mut m.cfg.alert_days).range(1..=30).suffix(" giorni"));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Conserva:");
            let r = &mut m.cfg.retention;
            ui.add(egui::DragValue::new(&mut r.recent).range(3..=100).suffix(" ultime"));
            ui.add(egui::DragValue::new(&mut r.daily).range(1..=365).suffix(" giornaliere"));
            ui.add(egui::DragValue::new(&mut r.weekly).range(1..=104).suffix(" settimanali"));
            ui.add(egui::DragValue::new(&mut r.monthly).range(1..=120).suffix(" mensili"));
            ui.add(egui::DragValue::new(&mut r.yearly).range(1..=50).suffix(" annuali"));
            ui.label(theme::muted("Si tiene sempre anche la copia più vecchia."));
        });
        if before != m.cfg {
            m.save_cfg();
        }
    });
    ui.add_space(6.0);

    // ---- destinazioni
    let mut open_copies: Option<Dest> = None;
    let mut test_dest: Option<Dest> = None;
    theme::card(
        ui,
        "Dove vengono salvate",
        |ui| {
            if theme::button(ui, icon::GLOBE, "Cloud WebDAV...").on_hover_text("Nextcloud e altri servizi con accesso WebDAV").clicked() {
                st.add = Some(new_dest(DestKind::WebDav, "Cloud", String::new()));
            }
            theme::menu_with(ui, theme::button_widget(icon::CLOUD, "OneDrive, Google Drive, Dropbox..."), |ui| {
                // la ricerca guarda anche le unità di rete, che possono essere lente: non a ogni fotogramma
                let (key, now) = (egui::Id::new("cartelle cloud"), ui.input(|i| i.time));
                let kept: Option<(f64, std::sync::Arc<Vec<(String, PathBuf)>>)> = ui.data(|d| d.get_temp(key));
                let found = kept.filter(|k| now - k.0 < 30.0).map(|k| k.1).unwrap_or_else(|| {
                    let v = std::sync::Arc::new(backups::cloud_folders());
                    ui.data_mut(|d| d.insert_temp(key, (now, v.clone())));
                    v
                });
                for (name, path) in found.iter() {
                    if ui.button(format!("{}  ({})", name, path.display())).clicked() {
                        ui.close_menu();
                        st.add = Some(new_dest(DestKind::CloudFolder, name, path.join("Copie openFatt").to_string_lossy().to_string()));
                    }
                }
                if found.is_empty() {
                    ui.label(theme::muted("Nessun servizio cloud trovato su questo computer"));
                }
                ui.separator();
                if ui.button("Scegli la cartella sincronizzata...").clicked() {
                    ui.close_menu();
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        st.add = Some(new_dest(DestKind::CloudFolder, "Cloud", p.join("Copie openFatt").to_string_lossy().to_string()));
                    }
                }
            });
            if theme::button(ui, icon::HARD_DRIVE, "Hard disk esterno o cartella...").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_title("Scegli il disco o la cartella per le copie").pick_folder() {
                    st.add = Some(new_dest(DestKind::Folder, "Hard disk esterno", p.join("Copie openFatt").to_string_lossy().to_string()));
                }
            }
        },
        |ui| {
            let now = chrono::Local::now().naive_local();
            let muted = |t: String| theme::muted(t).size(12.5);
            for d in &m.cfg.dests.clone() {
                let s = m.state(&d.id);
                theme::split_row(ui, ("dest", &d.id), |ui| {
                    let kind_icon = match d.kind {
                        DestKind::Folder => icon::HARD_DRIVE,
                        DestKind::CloudFolder => icon::CLOUD,
                        DestKind::WebDav => icon::GLOBE,
                    };
                    ui.label(RichText::new(kind_icon).size(16.0).color(theme::tint().main));
                    ui.label(theme::medium(&d.name));
                    if !s.last_error.is_empty() {
                        theme::pill(ui, "Non riuscita", Tone::Negative).on_hover_text(&s.last_error);
                    } else if !s.warning.is_empty() {
                        theme::pill(ui, "Attenzione", Tone::Warning).on_hover_text(&s.warning);
                    } else if s.last_ok.is_some() {
                        theme::pill(ui, "Verificata", Tone::Positive);
                    } else {
                        theme::pill(ui, "In attesa", Tone::Neutral);
                    }
                }, |ui| {
                    if theme::row_button(ui, icon::TRASH, "Rimuovi la destinazione (le copie già fatte restano dove sono)").clicked() {
                        st.confirm_remove = Some((d.id.clone(), d.name.clone()));
                    }
                    let mut on = d.enabled;
                    if ui.checkbox(&mut on, "attiva").changed() {
                        if let Some(x) = m.cfg.dests.iter_mut().find(|x| x.id == d.id) {
                            x.enabled = on;
                        }
                        m.save_cfg();
                    }
                    if theme::button_enabled(ui, st.testing.is_none(), "", "Prova").on_hover_text("Scrive, rilegge e cancella un file di prova").clicked() {
                        test_dest = Some(d.clone());
                    }
                    if theme::button(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Copie e ripristino...").clicked() {
                        open_copies = Some(d.clone());
                    }
                });
                let place = if d.kind == DestKind::WebDav { &d.url } else { &d.path };
                ui.add(egui::Label::new(muted(format!("{}{} · {}", d.kind.label(), if d.encrypt { " · cifrata" } else { "" }, place))).truncate()).on_hover_text(place);
                let last = match s.last_ok_at() {
                    Some(t) => format!("Ultima copia verificata il {} · {}", t.format("%d/%m/%Y alle %H:%M"), super::widgets::count(s.copies, "copia conservata", "copie conservate")),
                    None => "Nessuna copia verificata".to_string(),
                };
                let late = s.last_ok_at().is_some_and(|t| (now - t).num_days() >= m.cfg.alert_days as i64);
                ui.label(if late { RichText::new(last).size(12.5).color(theme::NEGATIVE) } else { muted(last) });
                if !s.last_error.is_empty() {
                    ui.label(RichText::new(&s.last_error).size(12.5).color(theme::NEGATIVE));
                }
                ui.add_space(4.0);
                theme::rule(ui);
                ui.add_space(4.0);
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::DESKTOP).size(16.0).color(theme::tint().main));
                ui.label(theme::medium("Questo computer"));
                ui.label(theme::muted("non protegge da guasti del computer"));
            });
            let place = crate::config::backup_dir().display().to_string();
            ui.add(egui::Label::new(muted(format!("Copia giornaliera alla chiusura, ultime 15 · {}", place))).truncate()).on_hover_text(&place);
            if m.cfg.dests.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new("Per non perdere i dati aggiungi almeno un hard disk esterno e un cloud: se uno si guasta resta l'altro.").color(theme::WARNING));
            }
        },
    );
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if theme::button(ui, icon::UPLOAD_SIMPLE, "Ripristina da un file...").on_hover_text("Su un computer nuovo: scegli una copia .gadb o .gadb.enc").clicked() {
            if let Some(p) = pick_copy() {
                st.restore_copy(p, false);
            }
        }
        ui.label(theme::muted("Il ripristino crea sempre un archivio nuovo: quello attuale non viene toccato."));
    });
    ui.horizontal(|ui| {
        if theme::button(ui, icon::ARROW_SQUARE_OUT, "Trasferisci su un altro computer...").on_hover_text("Copia verificata dell'archivio, impostazioni delle copie e istruzioni in una cartella (chiavetta, disco esterno)").clicked() {
            if let Some(dir) = rfd::FileDialog::new().set_title("Cartella dove preparare il trasferimento").pick_folder() {
                let (stem, _) = m.identity();
                match crate::backups::export_transfer(cx.store, &dir, &stem) {
                    Ok(p) => {
                        cx.msgs.ok(format!("Trasferimento pronto in {}: seguire il file LEGGIMI sul computer nuovo", dir.display()));
                        let _ = p;
                        crate::services::open_path(&dir);
                    }
                    Err(e) => cx.msgs.err(e),
                }
            }
        }
        if theme::button(ui, icon::DOWNLOAD_SIMPLE, "Importa impostazioni...").on_hover_text("Destinazioni delle copie portate da un altro computer (le password vanno reinserite)").clicked() {
            if let Some(f) = rfd::FileDialog::new().add_filter("Impostazioni", &["json"]).pick_file() {
                match m.import_settings(&f) {
                    Ok(n) => cx.msgs.ok(format!("{}: reinserire le password", super::widgets::count(n, "destinazione importata", "destinazioni importate"))),
                    Err(e) => cx.msgs.err(e),
                }
            }
        }
    });

    if let Some(d) = open_copies {
        let (tx, rx) = channel();
        let (stem, uid) = m.identity();
        let secret = backups::get_secret(&d.id, "accesso");
        let dd = d.clone();
        std::thread::spawn(move || {
            let _ = tx.send(guarded(|| openfatt_backup::list_backups(&dd, secret.as_deref(), &stem, &uid)));
        });
        let password = backups::get_secret(&d.id, "cifra").unwrap_or_default();
        st.copies = Some(Copies { dest: d, list: Vec::new(), error: String::new(), password, rx: Some(rx), restoring: None });
    }
    if let Some(d) = test_dest {
        let (tx, rx) = channel();
        let secret = backups::get_secret(&d.id, "accesso");
        let name = d.name.clone();
        std::thread::spawn(move || {
            let r = guarded(|| if d.kind == DestKind::WebDav || openfatt_backup::reachable(&d) { openfatt_backup::prepare_and_test(&d, secret.as_deref(), &backups::spool_dir(), &[]) } else { Err("disco o cartella non disponibile".to_string()) });
            let _ = tx.send(r);
        });
        st.testing = Some((name, rx));
    }
    if let Some((name, rx)) = &st.testing {
        if let Ok(r) = rx.try_recv() {
            match r {
                Ok(_) => cx.msgs.ok(format!("{}: prova riuscita", name)),
                Err(e) => cx.msgs.err(format!("{}: {}", name, e)),
            }
            st.testing = None;
        }
    }

    add_window(ui.ctx(), cx, st, m);
    copies_window(ui.ctx(), cx, st, m);

    if let Some((id, name)) = st.confirm_remove.clone() {
        match super::widgets::confirm(ui.ctx(), "Rimuovi destinazione", &format!("Non fare più copie su \"{}\"? Le copie già presenti restano dove sono.", name)) {
            Some(true) => {
                m.remove(&id);
                st.confirm_remove = None;
            }
            Some(false) => st.confirm_remove = None,
            None => {}
        }
    }
    if st.testing.is_some() || st.add.as_ref().is_some_and(|a| a.rx.is_some()) || st.copies.as_ref().is_some_and(|c| c.rx.is_some() || c.restoring.is_some()) || running {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

fn add_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State, m: &mut Manager) {
    let Some(a) = &mut st.add else { return };
    let mut close = false;
    let source = cx.store.path().to_path_buf();
    crate::ui::theme::window(match a.dest.kind {
        DestKind::Folder => "Nuova destinazione: hard disk o cartella",
        DestKind::CloudFolder => "Nuova destinazione: cloud",
        DestKind::WebDav => "Nuova destinazione: cloud WebDAV",
    })
    .resizable(false)
    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
    .show(ctx, |ui| {
        ui.set_width(560.0);
        egui::Grid::new("backup_add").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Nome");
            super::widgets::sized(ui, egui::TextEdit::singleline(&mut a.dest.name), 320.0);
            ui.end_row();
            if a.dest.kind == DestKind::WebDav {
                ui.label("Indirizzo WebDAV");
                super::widgets::sized(ui, egui::TextEdit::singleline(&mut a.dest.url).hint_text("https://cloud.esempio.it/remote.php/dav/files/nome/Copie"), 420.0);
                ui.end_row();
                ui.label("Utente");
                super::widgets::sized(ui, egui::TextEdit::singleline(&mut a.dest.user), 240.0);
                ui.end_row();
                ui.label("Password");
                super::widgets::sized(ui, egui::TextEdit::singleline(&mut a.secret).password(true), 240.0);
                ui.end_row();
            } else {
                ui.label("Cartella");
                ui.label(&a.dest.path);
                ui.end_row();
            }
            ui.label("");
            ui.checkbox(&mut a.dest.encrypt, "Cifra le copie con una password");
            ui.end_row();
            if a.dest.encrypt {
                ui.label("Password di cifratura");
                super::widgets::sized(ui, egui::TextEdit::singleline(&mut a.pass1).password(true), 240.0);
                ui.end_row();
                ui.label("Ripeti la password");
                super::widgets::sized(ui, egui::TextEdit::singleline(&mut a.pass2).password(true), 240.0);
                ui.end_row();
            }
        });
        if a.dest.encrypt {
            ui.label(RichText::new("Senza questa password le copie non si possono recuperare, nemmeno da noi. Scrivila su carta e conservala in un posto sicuro.").color(theme::NEGATIVE));
        }
        if a.dest.kind != DestKind::WebDav && same_disk(&a.dest.path, &source) {
            ui.label(RichText::new("Questa cartella è sullo stesso disco dell'archivio: se il disco si guasta si perdono entrambi.").color(theme::WARNING));
        }
        if a.dest.kind == DestKind::CloudFolder {
            ui.label(theme::muted("Il file viene verificato sul computer; il caricamento online lo fa il programma del servizio cloud, che deve restare attivo."));
        }
        if !a.error.is_empty() {
            ui.label(RichText::new(&a.error).color(theme::NEGATIVE));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let busy = a.rx.is_some();
            if theme::primary_enabled(ui, !busy, icon::CHECK, if busy { "Prova in corso..." } else { "Prova e salva" }).clicked() {
                a.error.clear();
                if a.dest.encrypt && a.pass1.chars().count() < 8 {
                    a.error = "La password di cifratura deve avere almeno 8 caratteri".into();
                } else if a.dest.encrypt && a.pass1 != a.pass2 {
                    a.error = "Le due password non coincidono".into();
                } else if a.dest.kind == DestKind::WebDav && a.dest.url.trim().is_empty() {
                    a.error = "Indicare l'indirizzo WebDAV".into();
                } else {
                    let (tx, rx) = channel();
                    let d = a.dest.clone();
                    let secret = a.secret.clone();
                    let mine = m.cfg.dests.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(guarded(|| openfatt_backup::prepare_and_test(&d, Some(&secret), &backups::spool_dir(), &mine)));
                    });
                    a.rx = Some(rx);
                }
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if let Some(r) = a.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        a.rx = None;
        let saved = r.and_then(|id| {
            a.dest.id = id;
            if a.dest.kind == DestKind::WebDav {
                backups::set_secret(&a.dest.id, "accesso", &a.secret)?;
            }
            if a.dest.encrypt {
                backups::set_secret(&a.dest.id, "cifra", &a.pass1)?;
            }
            Ok(())
        });
        match saved {
            Ok(_) => {
                cx.msgs.ok(format!("{}: destinazione provata e salvata. Prima copia in corso", a.dest.name));
                m.cfg.dests.push(a.dest.clone());
                m.save_cfg();
                m.start();
                close = true;
            }
            Err(e) => a.error = e,
        }
    }
    if close {
        st.add = None;
    }
}

fn copies_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State, m: &mut Manager) {
    let Some(c) = &mut st.copies else { return };
    if let Some(r) = c.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        c.rx = None;
        match r {
            Ok(l) => c.list = l,
            Err(e) => c.error = e,
        }
    }
    let mut restored = None;
    if let Some(r) = c.restoring.as_ref().and_then(|rx| rx.try_recv().ok()) {
        c.restoring = None;
        match r {
            Ok(p) => restored = Some(p),
            Err(e) => c.error = e,
        }
    }
    let mut open = true;
    let mut chosen: Option<Manifest> = None;
    crate::ui::theme::window(format!("Copie su {}", c.dest.name)).open(&mut open).default_size([760.0, 460.0]).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        if c.rx.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Lettura delle copie...");
            });
        }
        if !c.error.is_empty() {
            ui.label(RichText::new(&c.error).color(theme::NEGATIVE));
        }
        if c.list.iter().any(|x| x.encrypted) {
            ui.horizontal(|ui| {
                ui.label("Password di cifratura");
                super::widgets::sized(ui, egui::TextEdit::singleline(&mut c.password).password(true), 220.0);
            });
        }
        if c.restoring.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Ripristino e controllo della copia...");
            });
        }
        if c.rx.is_none() && c.error.is_empty() && c.list.is_empty() {
            ui.label(theme::muted("Nessuna copia di questo archivio in questa destinazione."));
        }
        if !c.list.is_empty() {
            ui.label(theme::muted("Il ripristino crea un archivio nuovo, accanto a quello attuale: non si perde niente."));
            ui.add_space(4.0);
            copies_table(ui, &c.list, c.restoring.is_none(), &mut chosen);
        }
    });
    if let Some(x) = chosen {
        let (tx, rx) = channel();
        let (stem, uid) = m.identity();
        let d = c.dest.clone();
        let secret = backups::get_secret(&d.id, "accesso");
        let pw = c.password.clone();
        let out = output_path(&stem);
        std::thread::spawn(move || {
            let r = guarded(|| openfatt_backup::restore(&d, secret.as_deref(), Some(&pw), &stem, &uid, &x, &out, &backups::spool_dir()).map(|_| out));
            let _ = tx.send(r);
        });
        c.error.clear();
        c.restoring = Some(rx);
    }
    let _ = cx;
    if let Some(p) = restored {
        st.restored = Some(p);
        st.copies = None;
    } else if !open {
        st.copies = None;
    }
}

/// Le copie trovate, dalla più recente.
fn copies_table(ui: &mut egui::Ui, list: &[Manifest], free: bool, chosen: &mut Option<Manifest>) {
    use egui_extras::{Column, TableBuilder};
    let head = |t: &str| theme::medium(t).size(12.5).color(theme::MUTED);
    TableBuilder::new(ui)
        .id_salt("backup_copies")
        .striped(true)
        .max_scroll_height(360.0)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(200.0))
        .columns(Column::exact(100.0), 2)
        .column(Column::exact(140.0))
        .column(Column::remainder().at_least(130.0))
        .header(22.0, |mut h| {
            h.col(|ui| {
                ui.label(head("Data"));
            });
            for t in ["Dimensione", "Documenti", "Clienti e fornitori"] {
                h.col(|ui| super::grid::right_cell(ui, |ui| {
                    ui.label(head(t));
                }));
            }
            h.col(|_| {});
        })
        .body(|body| {
            body.rows(30.0, list.len(), |mut row| {
                let x = &list[row.index()];
                row.col(|ui| {
                    ui.label(super::widgets::moment(&x.created));
                    if x.encrypted {
                        ui.label(theme::muted("cifrata"));
                    }
                });
                let count = |k: &str| x.counts.get(k).map(|n| openfatt_core::money::fmt_it((*n).into(), 0)).unwrap_or_default();
                for t in [super::widgets::file_size(x.size), count("documents"), count("parties")] {
                    row.col(|ui| super::grid::right_cell(ui, |ui| {
                        ui.label(t);
                    }));
                }
                row.col(|ui| super::grid::right_cell(ui, |ui| {
                    if theme::button_enabled(ui, free, icon::ARROW_COUNTER_CLOCKWISE, "Ripristina").clicked() {
                        *chosen = Some(x.clone());
                    }
                }));
            });
        });
}

/// Ripristino di una copia, da qualunque schermata e anche senza un archivio aperto: su un
/// computer nuovo, o con l'archivio rovinato, è la prima cosa che serve.
pub fn restore_windows(ctx: &egui::Context, nav: &mut Vec<Nav>, st: &mut State) {
    from_file_window(ctx, nav, st);
    if st.from_file.as_ref().is_some_and(|f| f.rx.is_some()) {
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    let Some(p) = st.restored.clone() else { return };
    let mut close = false;
    crate::ui::theme::window("Ripristino completato").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.label("La copia è stata controllata e salvata in un archivio nuovo:");
        ui.label(theme::medium(p.display().to_string()));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::FOLDER_OPEN, "Apri l'archivio ripristinato").clicked() {
                nav.push(Nav::OpenArchive(p.clone()));
                close = true;
            }
            if theme::button(ui, "", "Non ora").clicked() {
                close = true;
            }
        });
    });
    if close {
        st.restored = None;
    }
}

fn from_file_window(ctx: &egui::Context, nav: &mut Vec<Nav>, st: &mut State) {
    let Some(f) = &mut st.from_file else { return };
    let encrypted = openfatt_backup::is_encrypted(&f.file);
    let mut close = false;
    if let Some(r) = f.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        f.rx = None;
        match r {
            Ok(p) => {
                st.restored = Some(p);
                st.from_file = None;
                return;
            }
            Err(e) => f.error = e,
        }
    }
    crate::ui::theme::window("Ripristina da un file").resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.label(f.file.display().to_string());
        if f.pending {
            ui.label("Non è una copia: è un archivio in uso, oppure chiuso all'improvviso. L'ultimo lavoro è ancora nel file accanto (-wal), e nel ripristino mancherebbe. Va aperto così com'è.");
        } else if f.opened {
            ui.label(theme::muted("È una copia di sicurezza: a lavorarci sopra cambierebbe, e quelle vecchie si eliminano da sole. Conviene ripristinarla in un archivio nuovo: la copia resta com'è."));
        }
        if encrypted {
            ui.horizontal(|ui| {
                ui.label("Password di cifratura");
                super::widgets::sized(ui, egui::TextEdit::singleline(&mut f.password).password(true), 220.0);
            });
        }
        if !f.error.is_empty() {
            ui.label(RichText::new(&f.error).color(theme::NEGATIVE));
        }
        ui.horizontal(|ui| {
            let busy = f.rx.is_some();
            if f.pending {
                if theme::primary(ui, icon::FOLDER_OPEN, "Apri l'archivio").clicked() {
                    nav.push(Nav::OpenArchive(f.file.clone()));
                    close = true;
                }
            } else if theme::primary_enabled(ui, !busy, icon::CHECK, if busy { "Controllo..." } else { "Ripristina" }).clicked() {
                let (tx, rx) = channel();
                let file = f.file.clone();
                let pw = f.password.clone();
                let name = file.file_stem().map(|s| s.to_string_lossy().trim_end_matches(".gadb").to_string()).unwrap_or_else(|| "archivio".into());
                let out = output_path(&name);
                std::thread::spawn(move || {
                    let r = guarded(|| openfatt_backup::restore_file(&file, Some(&pw), &out).map(|_| out));
                    let _ = tx.send(r);
                });
                f.rx = Some(rx);
                f.error.clear();
            }
            if f.opened && !f.pending && theme::button_enabled(ui, !busy, icon::FOLDER_OPEN, "Apri la copia").clicked() {
                nav.push(Nav::OpenArchive(f.file.clone()));
                close = true;
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if close {
        st.from_file = None;
    }
}
