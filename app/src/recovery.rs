//! Errori imprevisti e lavoro non salvato.
//!
//! - Il **registro degli errori** (`%APPDATA%\openFatt\registro\errori.txt`) dice cosa è successo
//!   e in quale punto del programma: resta su questo computer.
//! - Un lavoro in sottofondo (invio, copia, scaricamento) che si interrompe risponde comunque,
//!   con un errore: chi aspetta l'esito non resta ad aspettare per sempre.
//! - Il documento e la vendita al banco non ancora salvati si scrivono ogni pochi secondi in
//!   `%APPDATA%\openFatt\lavoro in corso`, un file per ogni programma aperto, e si tolgono
//!   salvando o chiudendo. Un file rimasto senza il suo programma vuol dire che il programma si è
//!   chiuso all'improvviso (errore, corrente mancata, computer spento): alla prossima apertura
//!   dello stesso archivio il lavoro si può riprendere.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use openfatt_core::model::Document;
use openfatt_store::Store;
use serde::{Deserialize, Serialize};

use crate::ui::counter::Draft;

/// Ogni quanto si mette da parte il lavoro in corso.
pub const EVERY: Duration = Duration::from_secs(5);
/// Dopo quanti giorni un lavoro mai ripreso si butta (archivio cancellato o spostato).
const KEEP_DAYS: i64 = 90;
const LOG_LIMIT: u64 = 512 * 1024;

// ------------------------------------------------------------------
// Registro degli errori
// ------------------------------------------------------------------

pub fn log_file() -> PathBuf {
    crate::config::config_dir().join("registro").join("errori.txt")
}

/// Aggiunge una riga al registro; quando è troppo lungo si riparte tenendo il precedente.
pub fn log(text: &str) {
    let path = log_file();
    let Some(dir) = path.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let _ = std::fs::rename(&path, dir.join("errori-precedenti.txt"));
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let when = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "{}  openFatt {}  {}", when, env!("CARGO_PKG_VERSION"), text.replace('\n', "\n    "));
    }
}

/// Errori imprevisti annotati nel registro da un certo momento: quanti, e quando l'ultimo.
pub fn crashes(since: NaiveDateTime) -> (usize, Option<NaiveDateTime>) {
    // (il registro può contenere caratteri rovinati, se il computer si è spento scrivendo)
    let text = std::fs::read(log_file()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let when = text.lines().filter(|l| l.contains("  errore imprevisto in ")).filter_map(|l| NaiveDateTime::parse_from_str(l.get(..19)?, "%Y-%m-%d %H:%M:%S").ok()).filter(|t| *t >= since);
    when.fold((0, None), |(n, last), t| (n + 1, last.max(Some(t))))
}

/// Da chiamare all'avvio: ogni errore imprevisto, anche nei lavori in sottofondo, finisce nel
/// registro.
pub fn install_hook() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        let what = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "errore senza descrizione".into());
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current();
        log(&format!("errore imprevisto in {} ({})\n{}", at, thread.name().unwrap_or("lavoro in sottofondo"), what.chars().take(2000).collect::<String>()));
    }));
}

const UNEXPECTED: &str = "errore imprevisto del programma, annotato nel registro degli errori";

/// Esegue un lavoro in sottofondo: se si interrompe per un errore imprevisto, l'esito è un
/// errore come gli altri.
pub fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(UNEXPECTED.into()))
}

/// Il programma si è fermato e non può continuare: si dice cosa è successo e si propone di
/// riaprirlo.
pub fn after_crash() {
    let text = "openFatt si è fermato per un errore imprevisto.\n\n\
                Quello che era già salvato è al suo posto. Il documento o la vendita che si stava scrivendo è stato messo da parte: riaprendo il programma si può riprendere.\n\n\
                Riaprire openFatt adesso?";
    let again = rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("openFatt").set_description(text).set_buttons(rfd::MessageButtons::YesNo).show();
    if again == rfd::MessageDialogResult::Yes {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).spawn();
        }
    }
}

// ------------------------------------------------------------------
// Lavoro in corso
// ------------------------------------------------------------------

/// Quello che un programma aperto ha in corso su un archivio.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    pub archive: PathBuf,
    pub at: NaiveDateTime,
    /// Presenza della postazione nell'archivio: se il programma non c'è più si toglie, con i
    /// documenti che risultavano aperti.
    pub session: i64,
    pub document: Option<Document>,
    pub sale: Option<Draft>,
}

impl Work {
    pub fn is_empty(&self) -> bool {
        self.document.is_none() && self.sale.is_none()
    }

    /// Cosa c'è, a parole: "Fattura (nuova) · Rossi Arredamenti · 3 righe".
    pub fn things(&self) -> Vec<String> {
        let rows = |n: usize| crate::ui::widgets::count(n, "riga", "righe");
        let mut v = Vec::new();
        if let Some(d) = &self.document {
            let mut parts = vec![d.short_title()];
            if !d.party.name.trim().is_empty() {
                parts.push(d.party.name.trim().to_string());
            }
            parts.push(rows(d.lines.iter().filter(|l| !l.description.trim().is_empty() || !l.code.trim().is_empty()).count()));
            v.push(parts.join(" · "));
        }
        if let Some(s) = &self.sale {
            v.push(format!("vendita al banco · {}", rows(s.cart.len())));
        }
        v
    }
}

/// Lavoro rimasto senza il suo programma. Finché si decide cosa farne il file resta occupato:
/// un secondo openFatt aperto nello stesso momento non lo propone anche lui.
pub struct Orphan {
    pub work: Work,
    file: PathBuf,
    _lock: Option<File>,
}

impl Orphan {
    fn remove(self) {
        let _ = std::fs::remove_file(&self.file);
        let lock = self.file.with_extension("lock");
        drop(self);
        let _ = std::fs::remove_file(lock);
    }
}

/// Mette da parte il lavoro in corso e ritrova quello dei programmi chiusi all'improvviso.
#[derive(Default)]
pub struct Keeper {
    /// File di questo programma; `None` finché non serve.
    file: Option<PathBuf>,
    lock: Option<File>,
    /// Ultimo contenuto scritto (senza l'ora), per non riscrivere sempre lo stesso.
    last: String,
    written: Option<Instant>,
    /// Nel file c'è qualcosa da riprendere.
    holding: bool,
    /// Sessione dell'archivio per cui si è già guardato se c'è lavoro da riprendere.
    session: Option<(PathBuf, i64)>,
    offer: Option<Orphan>,
}

fn work_dir() -> PathBuf {
    crate::config::config_dir().join("lavoro in corso")
}

/// Riscrive un file: prima uno accanto, poi il cambio di nome. Se la corrente manca proprio
/// adesso resta buono quello di prima.
fn replace(file: &Path, text: &[u8]) -> bool {
    let fresh = file.with_extension("nuovo");
    std::fs::write(&fresh, text).and_then(|_| std::fs::rename(&fresh, file)).is_ok()
}

/// Due percorsi dello stesso archivio (maiuscole e barre a parte).
fn same_archive(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

impl Keeper {
    /// È ora di guardare se c'è qualcosa da mettere da parte?
    pub fn due(&self) -> bool {
        self.written.is_none_or(|t| t.elapsed() >= EVERY)
    }

    /// Quello messo da parte c'è ancora: quando è salvato o concluso va tolto subito, o dopo una
    /// chiusura improvvisa si proporrebbe di rifarlo.
    pub fn holding(&self) -> bool {
        self.holding
    }

    /// Lavoro da riprendere, trovato aprendo l'archivio.
    pub fn offer(&self) -> Option<&Work> {
        self.offer.as_ref().map(|o| &o.work)
    }

    /// Mette da parte quello che c'è di non salvato; se non c'è niente resta solo il segno che
    /// il programma è aperto su questo archivio.
    pub fn keep(&mut self, store: &Store, document: Option<&Document>, sale: Option<Draft>) {
        self.written = Some(Instant::now());
        let session = store.session_id();
        if session == 0 || !store.path().is_absolute() {
            return;
        }
        if self.session.as_ref().is_none_or(|(p, s)| *s != session || p != store.path()) {
            self.session = Some((store.path().to_path_buf(), session));
            self.last.clear();
            self.look_for_orphans(store);
        }
        let mut work = Work { archive: store.path().to_path_buf(), at: Default::default(), session, document: document.cloned(), sale };
        let Ok(same) = serde_json::to_string(&work) else { return };
        if same == self.last {
            return;
        }
        work.at = chrono::Local::now().naive_local();
        let Some(file) = self.own_file() else { return };
        let Ok(text) = serde_json::to_vec(&work) else { return };
        if replace(&file, &text) {
            self.last = same;
            self.holding = !work.is_empty();
        }
    }

    /// Il file di questo programma, creato al primo uso e tenuto occupato finché è vivo.
    fn own_file(&mut self) -> Option<PathBuf> {
        if let Some(f) = &self.file {
            return Some(f.clone());
        }
        let dir = work_dir();
        std::fs::create_dir_all(&dir).ok()?;
        static MADE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = dir.join(format!("{}-{}-{}", chrono::Local::now().format("%Y%m%d%H%M%S%3f"), std::process::id(), n));
        let lock = File::create(base.with_extension("lock")).ok()?;
        lock.try_lock().ok()?;
        self.lock = Some(lock);
        let file = base.with_extension("json");
        self.file = Some(file.clone());
        Some(file)
    }

    /// Lavori dei programmi che non ci sono più: la loro presenza nell'archivio si toglie
    /// (altrimenti il documento risulterebbe ancora aperto da questa postazione) e l'ultimo con
    /// qualcosa di non salvato si propone.
    fn look_for_orphans(&mut self, store: &Store) {
        self.offer = None;
        let Ok(list) = std::fs::read_dir(work_dir()) else { return };
        let limit = chrono::Local::now().naive_local() - chrono::Duration::days(KEEP_DAYS);
        let mut found: Vec<Orphan> = Vec::new();
        for file in list.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")) {
            if self.file.as_ref() == Some(&file) {
                continue;
            }
            let read = || std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Work>(&b).ok());
            // quelli degli altri archivi non si toccano nemmeno per un momento: potrebbe cercarli
            // adesso un altro openFatt
            if read().is_some_and(|w| w.at >= limit && !w.archive.as_os_str().is_empty() && !same_archive(&w.archive, store.path())) {
                continue;
            }
            let lock_path = file.with_extension("lock");
            let lock = OpenOptions::new().write(true).open(&lock_path).ok();
            if lock.as_ref().is_some_and(|l| l.try_lock().is_err()) {
                // il suo programma è ancora aperto
                continue;
            }
            let orphan = Orphan { work: read().unwrap_or_default(), file, _lock: lock };
            if orphan.work.archive.as_os_str().is_empty() || orphan.work.at < limit {
                orphan.remove();
            } else if same_archive(&orphan.work.archive, store.path()) {
                let _ = store.forget_session(orphan.work.session, &crate::config::host(), orphan.work.at);
                if orphan.work.is_empty() {
                    orphan.remove();
                } else {
                    found.push(orphan);
                }
            }
        }
        found.sort_by_key(|o| o.work.at);
        self.offer = found.pop();
    }

    /// Un lavoro da riprendere già pronto (prove e catture).
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn with_offer(store: &Store, work: Work) -> Self {
        let offer = Some(Orphan { work, file: work_dir().join("prova.json"), _lock: None });
        Keeper { offer, session: Some((store.path().to_path_buf(), store.session_id())), ..Default::default() }
    }

    /// Il lavoro proposto è tornato nel programma (ed è già stato messo da parte con quello di
    /// adesso), oppure non serve più.
    pub fn done(&mut self) {
        if let Some(o) = self.offer.take() {
            o.remove();
        }
    }

    /// Il documento ritrovato si può solo leggere, perché intanto è cambiato o è aperto altrove:
    /// resta da parte finché l'utente non lo butta via. La vendita invece è già ripresa.
    pub fn keep_document(&mut self) {
        let Some(o) = self.offer.take() else { return };
        if let Ok(text) = serde_json::to_vec(&Work { sale: None, session: 0, ..o.work.clone() }) {
            replace(&o.file, &text);
        }
    }

    /// "Più tardi": il file resta, si propone di nuovo alla prossima apertura.
    pub fn later(&mut self) {
        self.offer = None;
    }

    /// Una schermata non si riesce più a disegnare e il documento si chiude senza salvare: quello
    /// messo da parte fino a qui diventa un lavoro da riprendere.
    pub fn set_aside(&mut self) {
        let (Some(file), lock) = (self.file.take(), self.lock.take()) else { return };
        self.last.clear();
        self.holding = false;
        let work: Option<Work> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok());
        match work {
            Some(work) if !work.is_empty() => self.offer = Some(Orphan { work, file, _lock: lock }),
            _ => Orphan { work: Work::default(), file, _lock: lock }.remove(),
        }
    }

    /// Archivio o programma chiusi regolarmente: non c'è niente da riprendere.
    pub fn close(&mut self) {
        if let Some(file) = self.file.take() {
            Orphan { work: Work::default(), file, _lock: self.lock.take() }.remove();
        }
        self.last.clear();
        self.holding = false;
        self.session = None;
        self.offer = None;
        self.written = None;
    }
}

/// Finestra "Lavoro da riprendere".
#[derive(PartialEq, Clone, Copy)]
pub enum Answer {
    Resume,
    Discard,
    Later,
}

pub fn window(ctx: &eframe::egui::Context, work: &Work) -> Option<Answer> {
    use crate::ui::theme::{self, icon};
    use eframe::egui;
    let mut out = None;
    theme::window("Lavoro da riprendere").resizable(false).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(480.0);
        ui.label(format!("Il {} alle {} openFatt si è chiuso all'improvviso con questo lavoro non salvato:", work.at.format("%d/%m/%Y"), work.at.format("%H:%M")));
        ui.add_space(4.0);
        for t in work.things() {
            ui.label(theme::medium(format!("  {}  {}", icon::DOT_OUTLINE, t)));
        }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if theme::primary(ui, icon::ARROW_COUNTER_CLOCKWISE, "Riprendi").clicked() {
                out = Some(Answer::Resume);
            }
            if theme::button(ui, "", "Più tardi").on_hover_text("Lo si ritrova alla prossima apertura dell'archivio").clicked() {
                out = Some(Answer::Later);
            }
            if theme::button(ui, icon::TRASH, "Butta via").clicked() {
                out = Some(Answer::Discard);
            }
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        out = Some(Answer::Later);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_lavoro_in_sottofondo_interrotto_risponde() {
        assert_eq!(guarded(|| Ok::<_, String>(3)), Ok(3));
        assert_eq!(guarded(|| Err::<i32, _>("server spento".into())), Err("server spento".into()));
        let r = guarded(|| -> Result<i32, String> {
            let list: Vec<i32> = Vec::new();
            Ok(list[std::hint::black_box(2)])
        });
        assert_eq!(r, Err(UNEXPECTED.into()));
    }

    #[test]
    fn il_registro_non_cresce_senza_fine() {
        log("prima riga\nseconda riga");
        let t = std::fs::read_to_string(log_file()).unwrap();
        assert!(t.contains("prima riga\n    seconda riga") && t.contains(env!("CARGO_PKG_VERSION")), "{}", t);
        let old = log_file().with_file_name("errori-precedenti.txt");
        std::fs::write(log_file(), vec![b'x'; LOG_LIMIT as usize + 1]).unwrap();
        log("riga nuova");
        assert!(std::fs::metadata(log_file()).unwrap().len() < 1000 && old.exists());
        assert!(std::fs::read_to_string(log_file()).unwrap().contains("riga nuova"));
    }
}
