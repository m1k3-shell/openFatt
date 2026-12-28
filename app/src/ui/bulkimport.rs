//! Finestra per importare molte fatture elettroniche insieme: lo ZIP del portale Fatture e
//! Corrispettivi, e le fatture emesse con un altro programma.

use std::path::PathBuf;
use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, RichText};
use openfatt_store::{BulkImport, BulkOptions, BulkReport, Store};

use super::theme::{self, icon, MUTED};
use super::{widgets, Msgs};
use crate::services::{self, InboundSummary};

/// Oltre questo numero di file l'importazione passa dalla finestra, che mostra a che punto è.
const MANY: usize = 30;
/// Lavoro fra un disegno e l'altro: la finestra resta viva.
const SLICE: Duration = Duration::from_millis(40);
/// Estensioni dei file che si possono importare.
const KINDS: [&str; 4] = ["xml", "p7m", "zip", "csv"];

/// Scelte da fare prima di cominciare.
struct Ask {
    files: Vec<PathBuf>,
    options: BulkOptions,
    /// Le scadenze prima di questo giorno sono già saldate (se scelto).
    settled: bool,
    before: NaiveDate,
}

struct End {
    report: BulkReport,
    /// Perché si è fermata prima della fine.
    stopped: Option<String>,
    /// Copia dell'archivio com'era prima.
    copy: Option<PathBuf>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Closed,
    Ask(Ask),
    /// Al disegno dopo (così si vede che cosa succede) si copia l'archivio e si comincia.
    Start { files: Vec<PathBuf>, options: BulkOptions, shown: bool },
    Running { job: Box<BulkImport>, copy: Option<PathBuf> },
    Done(Box<End>),
}

#[derive(Default)]
pub struct Window {
    phase: Phase,
    /// Ferma alla fase mostrata, per provarla a ogni dimensione.
    #[cfg(test)]
    still: bool,
}

/// Fa scegliere i file all'utente.
pub fn pick() -> Option<Vec<PathBuf>> {
    rfd::FileDialog::new().add_filter("Fatture, notifiche e ZIP del portale", &KINDS).pick_files()
}

/// File che si possono trascinare sul programma: fatture e ZIP.
pub fn droppable(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| ["xml", "p7m", "zip"].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

impl Window {
    pub fn is_open(&self) -> bool {
        !matches!(self.phase, Phase::Closed)
    }

    /// Importazione in corso: non si chiude il programma né si cambia archivio.
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Start { .. } | Phase::Running { .. })
    }

    /// Importa i file scelti. Poche fatture ricevute e notifiche entrano subito; uno ZIP, un
    /// elenco, molti file o le fatture emesse da questa azienda aprono la finestra, che chiede
    /// come fare. Senza file la finestra spiega da dove prenderli.
    pub fn open(&mut self, store: &Store, msgs: &mut Msgs, files: Vec<PathBuf>) {
        if self.busy() {
            return;
        }
        let special = |p: &PathBuf| p.extension().is_some_and(|e| ["zip", "csv"].iter().any(|k| e.eq_ignore_ascii_case(k)));
        if files.is_empty() || files.len() > MANY || files.iter().any(special) {
            self.ask(files);
            return;
        }
        let mut sum = InboundSummary::default();
        let mut ours = Vec::new();
        for f in files {
            let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
            match std::fs::read(&f) {
                Ok(b) => {
                    services::import_file(store, &name, &b, &mut sum);
                    if !std::mem::take(&mut sum.issued).is_empty() {
                        ours.push(f);
                    }
                }
                Err(e) => sum.errors.push(format!("{}: {}", name, e)),
            }
        }
        if sum.errors.is_empty() && (ours.is_empty() || sum.invoices + sum.notifications + sum.duplicates + sum.unknown > 0) {
            msgs.ok(sum.text());
        } else if !sum.errors.is_empty() {
            msgs.err(sum.text());
        }
        if let Some(d) = sum.attention() {
            msgs.info_dialog(&d.0, d.1);
        }
        if !ours.is_empty() {
            self.ask(ours);
        }
    }

    fn ask(&mut self, files: Vec<PathBuf>) {
        let year = chrono::Local::now().year();
        self.phase = Phase::Ask(Ask { files, options: BulkOptions::default(), settled: false, before: NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or_default() });
    }

    /// Disegna la finestra e porta avanti il lavoro. Restituisce il riepilogo quando l'utente la
    /// chiude alla fine.
    pub fn show(&mut self, ctx: &egui::Context, store: &Store) -> Option<BulkReport> {
        #[cfg(test)]
        let still = self.still;
        #[cfg(not(test))]
        let still = false;
        let mut next = None;
        let mut closed = None;
        match &mut self.phase {
            Phase::Closed => {}
            Phase::Ask(a) => next = ask_window(ctx, a),
            Phase::Start { files, options, shown } => {
                widgets::working(ctx, "Importa fatture elettroniche", "Copia di sicurezza dell'archivio prima di cominciare.");
                if !still && std::mem::replace(shown, true) {
                    next = Some(start(store, std::mem::take(files), options.clone()));
                }
            }
            Phase::Running { job, copy } => {
                let step = if still { Ok(true) } else { store.bulk_slice(job, SLICE) };
                let stop = progress_window(ctx, job);
                let stopped = match step {
                    Ok(true) if stop => Some("Interrotta prima della fine.".to_string()),
                    Ok(_) => None,
                    Err(e) => Some(e.to_string()),
                };
                if stopped.is_some() || job.finished() {
                    next = Some(Phase::Done(Box::new(End { report: std::mem::take(&mut job.report), stopped, copy: copy.take() })));
                }
                ctx.request_repaint();
            }
            Phase::Done(end) => {
                if done_window(ctx, end) {
                    closed = Some(std::mem::take(&mut end.report));
                    next = Some(Phase::Closed);
                }
            }
        }
        if let Some(p) = next {
            self.phase = p;
            ctx.request_repaint();
        }
        closed
    }
}

/// Copia dell'archivio e avvio. Se una delle due non riesce non si comincia.
fn start(store: &Store, files: Vec<PathBuf>, options: BulkOptions) -> Phase {
    let mut job = Box::new(BulkImport::new(files, options));
    let failed = |e: String| Phase::Done(Box::new(End { report: BulkReport::default(), stopped: Some(e), copy: None }));
    // un giro a vuoto: chi non può scrivere lo sa prima della copia
    if let Err(e) = store.bulk_slice(&mut job, Duration::ZERO) {
        return failed(e.to_string());
    }
    match crate::config::copy_before(store, "prima dell'importazione") {
        Ok(copy) => Phase::Running { job, copy },
        Err(e) => failed(format!("La copia di sicurezza dell'archivio non è riuscita, l'importazione non è cominciata: {}", e)),
    }
}

/// Contenuto che scorre quando la finestra del programma è bassa: i pulsanti sotto restano
/// sempre visibili.
fn body(ui: &mut egui::Ui, id: &str, content: impl FnOnce(&mut egui::Ui)) {
    let max = (ui.ctx().screen_rect().height() - 170.0).max(120.0);
    egui::ScrollArea::vertical().id_salt(id).max_height(max).auto_shrink([false, true]).show(ui, |ui| {
        // posto per la barra di scorrimento
        ui.set_width(ui.available_width() - 14.0);
        content(ui);
    });
    ui.add_space(10.0);
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).small().color(MUTED)).wrap());
}

/// Finestra delle scelte: restituisce la fase successiva.
fn ask_window(ctx: &egui::Context, a: &mut Ask) -> Option<Phase> {
    let mut next = None;
    theme::modal(ctx, "Importa fatture elettroniche", 560.0, |ui| {
        let mut change = false;
        body(ui, "importa_scelte", |ui| {
            if a.files.is_empty() {
                ui.add(egui::Label::new("Sul portale Fatture e Corrispettivi si chiede il download massivo delle fatture, per periodi fino a tre mesi. Lo ZIP che si scarica si sceglie qui così com'è, senza aprirlo.").wrap());
                ui.add_space(4.0);
                note(ui, "Vanno bene anche i file XML e P7M esportati da un altro programma, tutti insieme.");
                ui.add_space(8.0);
                change = theme::button(ui, icon::FOLDER_OPEN, "Scegli i file...").clicked();
            } else {
                ui.horizontal_wrapped(|ui| {
                    let names: Vec<String> = a.files.iter().take(3).map(|f| widgets::truncate(&f.file_name().unwrap_or_default().to_string_lossy(), 44)).collect();
                    let more = a.files.len() - names.len();
                    ui.label(theme::medium(format!("{}{}", names.join(", "), if more > 0 { format!(" e altri {}", more) } else { String::new() })));
                    change = ui.link("cambia").clicked();
                });
            }
            ui.add_space(10.0);
            ui.label(theme::medium("Fatture ricevute"));
            theme::choice(ui, &mut a.options.register, false, "Mettile fra quelle da registrare");
            theme::choice(ui, &mut a.options.register, true, "Registrale subito fra gli acquisti");
            ui.add_space(10.0);
            ui.label(theme::medium("Fatture emesse da questa azienda"));
            ui.checkbox(&mut a.options.issued, "Aggiungile ai documenti, con i clienti che mancano");
            note(ui, "Per chi arriva da un altro programma: tengono il loro numero, risultano già trasmesse e non muovono il magazzino.");
            ui.add_space(10.0);
            ui.label(theme::medium("Scadenze"));
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut a.settled, "Considera già saldate quelle prima del");
                ui.add_enabled_ui(a.settled, |ui| widgets::date_field(ui, "importa_saldate", &mut a.before));
            });
            ui.add_space(10.0);
            ui.label(theme::medium("Giorno di arrivo delle ricevute, se i file non lo dicono"));
            ui.horizontal_wrapped(|ui| {
                theme::choice(ui, &mut a.options.date_from_invoice, true, "la data della fattura");
                theme::choice(ui, &mut a.options.date_from_invoice, false, "oggi");
            });
            note(ui, "Da quel giorno si può detrarre l'IVA.");
            ui.add_space(10.0);
            note(ui, "Prima di cominciare si salva una copia dell'archivio. Le fatture che ci sono già si saltano: la stessa importazione si può ripetere.");
        });
        ui.horizontal(|ui| {
            if theme::primary_enabled(ui, !a.files.is_empty(), icon::TRAY_ARROW_DOWN, "Importa").clicked() {
                let options = BulkOptions { settled_before: a.settled.then_some(a.before), ..a.options.clone() };
                next = Some(Phase::Start { files: std::mem::take(&mut a.files), options, shown: false });
            }
            if theme::button(ui, icon::X, "Annulla").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                next = Some(Phase::Closed);
            }
        });
        if change {
            if let Some(f) = pick() {
                a.files = f;
            }
        }
    });
    next
}

/// Avanzamento; true se l'utente interrompe.
fn progress_window(ctx: &egui::Context, job: &BulkImport) -> bool {
    theme::modal(ctx, "Importazione in corso", 440.0, |ui| {
        let (done, total, what) = job.progress();
        ui.label(format!("{}: {} di {}", what, done, total));
        ui.add_space(4.0);
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_height(10.0).fill(theme::tint().main));
        ui.add_space(6.0);
        let r = &job.report;
        ui.label(theme::muted(format!("Aggiunte {}, già in archivio {}, non lette {}", r.added(), r.duplicates, r.errors.len())));
        ui.add_space(10.0);
        theme::button(ui, "", "Interrompi").clicked()
    })
}

/// Elenco di righe da leggere, che non allunga la finestra oltre misura.
fn list(ui: &mut egui::Ui, title: &str, lines: &[String]) {
    const SHOWN: usize = 200;
    if lines.is_empty() {
        return;
    }
    ui.add_space(10.0);
    ui.label(theme::medium(format!("{} ({})", title, lines.len())));
    for l in lines.iter().take(SHOWN) {
        ui.add(egui::Label::new(RichText::new(l).small()).wrap());
    }
    if lines.len() > SHOWN {
        note(ui, &format!("e altre {}: il riepilogo copiato le ha tutte", lines.len() - SHOWN));
    }
}

fn next_number(r: &BulkReport) -> Option<String> {
    r.next_number.map(|n| format!("La numerazione continua da qui: la prossima fattura del {} sarà la n. {}.", chrono::Local::now().year(), n))
}

/// Il riepilogo come testo, da incollare in una email o in un documento.
fn text(e: &End) -> String {
    let mut t: Vec<String> = e.stopped.iter().cloned().collect();
    t.extend(e.report.rows().iter().map(|(k, n)| format!("{}: {}", k, n)));
    t.extend(next_number(&e.report));
    for (title, lines) in [("Da controllare", &e.report.checks), ("File non letti", &e.report.errors)] {
        if !lines.is_empty() {
            t.push(format!("\n{}:\n{}", title, lines.join("\n")));
        }
    }
    t.join("\n")
}

/// Riepilogo finale; true quando l'utente lo chiude.
fn done_window(ctx: &egui::Context, e: &End) -> bool {
    let title = if e.stopped.is_some() { "Importazione interrotta" } else { "Importazione completata" };
    theme::modal(ctx, title, 560.0, |ui| {
        body(ui, "importa_esito", |ui| {
            let r = &e.report;
            if let Some(why) = &e.stopped {
                ui.add(egui::Label::new(RichText::new(why).color(theme::NEGATIVE)).wrap());
                if r.added() > 0 {
                    ui.add(egui::Label::new("Quello che è entrato finora resta. Ripetendo la stessa importazione si riprende da lì.").wrap());
                }
                ui.add_space(8.0);
            } else if r.added() == 0 {
                ui.label(if r.duplicates > 0 { "Nessuna fattura nuova: ci sono già tutte." } else { "Nei file scelti non c'erano fatture da importare." });
                ui.add_space(8.0);
            }
            for (k, n) in r.rows() {
                ui.horizontal(|ui| {
                    ui.label(k);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(theme::medium(n.to_string())));
                });
            }
            if let Some(t) = next_number(r) {
                ui.add_space(8.0);
                ui.add(egui::Label::new(t).wrap());
            }
            list(ui, "Da controllare", &r.checks);
            list(ui, "File non letti", &r.errors);
            if let Some(c) = &e.copy {
                ui.add_space(10.0);
                note(ui, &format!("L'archivio di prima è in {}", c.display()));
            }
        });
        ui.horizontal(|ui| {
            let close = theme::primary(ui, icon::CHECK, "Chiudi").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            if theme::button(ui, icon::COPY, "Copia il riepilogo").clicked() {
                ui.ctx().copy_text(text(e));
            }
            close
        })
        .inner
    })
}

/// Situazioni da provare a ogni dimensione (vedi [`Window::demo`]).
#[cfg(test)]
pub const DEMOS: [&str; 5] = ["senza file", "scelte", "copia", "in corso", "esito"];

#[cfg(test)]
impl Window {
    pub fn demo(what: &str) -> Window {
        let day = chrono::Local::now().date_naive();
        let files: Vec<PathBuf> = ["fatture ricevute dal primo gennaio al trentuno marzo 12345678903.zip", "aprile.zip", "maggio.zip", "giugno.zip"].iter().map(PathBuf::from).collect();
        let options = BulkOptions::default();
        let phase = match what {
            "senza file" => Phase::Ask(Ask { files: Vec::new(), options, settled: false, before: day }),
            "scelte" => Phase::Ask(Ask { files, options, settled: true, before: day }),
            // già disegnata una volta, ma ferma: qui non si copia niente
            "copia" => Phase::Start { files, options, shown: false },
            "in corso" => Phase::Running { job: Box::new(BulkImport::new((0..2000).map(|i| PathBuf::from(format!("manca-{}.xml", i))).collect(), options)), copy: None },
            _ => {
                let lines = |what: &str, n: usize| (1..=n).map(|i| format!("Fattura n. {} del 12/03/2026 a Officine Meccaniche Riunite del Trentino Alto Adige S.r.l.: {}", i, what)).collect::<Vec<_>>();
                let report = BulkReport {
                    received: 1240,
                    registered: 1238,
                    issued: 415,
                    linked: 3,
                    parties: 96,
                    notifications: 12,
                    unknown: 2,
                    duplicates: 7,
                    issued_skipped: 1,
                    own_copies: 2,
                    strangers: 1,
                    others: 1655,
                    undated: 4,
                    next_number: Some(416),
                    checks: lines("dalle righe risulta un totale di 1.220,00, nella fattura è 1.220,01.", 14),
                    errors: lines("il file non si legge", 9),
                };
                Phase::Done(Box::new(End { report, stopped: Some("L'archivio è occupato da un'altra postazione".into()), copy: Some(PathBuf::from("C:\\Users\\utente\\Documents\\openFatt\\Copie di sicurezza\\Officine prima dell'importazione 2026-12-27 143300.gadb")) }))
            }
        };
        Window { phase, still: true }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::ui::headless::Headless;
    use openfatt_core::model::{Company, DocKind};
    use openfatt_store::{Direction, DocFilter};

    /// Fattura d'esempio dell'Agenzia, con altri venditore, cliente e numero.
    fn sample(seller: &str, buyer: &str, number: &str) -> Vec<u8> {
        let t = std::fs::read_to_string(format!("{}/../specs/esempi/IT01234567890_FPR01.xml", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let (head, tail) = t.split_once("</CedentePrestatore>").unwrap();
        let head = head.replacen("<IdCodice>01234567890</IdCodice>", "<IdCodice>TRASMITTENTE</IdCodice>", 1).replace("<IdCodice>01234567890</IdCodice>", &format!("<IdCodice>{}</IdCodice>", seller)).replace("TRASMITTENTE", "01234567890");
        let tail = tail.replacen("<CodiceFiscale>09876543210</CodiceFiscale>", &format!("<CodiceFiscale>{}</CodiceFiscale>", buyer), 1).replacen("<Numero>123</Numero>", &format!("<Numero>{}</Numero>", number), 1);
        format!("{}</CedentePrestatore>{}", head, tail).into_bytes()
    }

    const US: &str = "12345678903";

    struct Bench {
        ui: Headless,
        store: Store,
        msgs: Msgs,
        win: Window,
        dir: PathBuf,
        end: Option<BulkReport>,
    }

    macro_rules! draw {
        ($b:ident) => {
            &mut |ctx: &egui::Context| {
                if let Some(r) = $b.win.show(ctx, &$b.store) {
                    $b.end = Some(r);
                }
            }
        };
    }

    /// Archivio su disco (serve per la copia di sicurezza) in una cartella tutta sua.
    fn bench(name: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("openfatt-prove-{}", std::process::id())).join(format!("zip-{}", name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join(format!("Prova {}.gadb", name))).unwrap();
        store.set_company(&Company { name: "Noi Srl".into(), vat_number: US.into(), regime_fiscale: "RF01".into(), ..Default::default() }).unwrap();
        Bench { ui: Headless::new(), store, msgs: Msgs::default(), win: Window::default(), dir, end: None }
    }

    fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(bytes).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    /// Dallo ZIP ai documenti, con la copia dell'archivio di prima, passando dalla finestra.
    #[test]
    fn dallo_zip_ai_documenti() {
        let mut b = bench("dallo zip");
        let p = b.dir.join("portale.zip");
        std::fs::File::create(&p).unwrap().write_all(&zip(&[("IT01234567890_00001.xml", sample("01234567890", US, "77")), ("IT12345678903_00001.xml", sample(US, "09876543210", "FPR 5/14")), ("rotta.xml", b"<x".to_vec())])).unwrap();
        b.win.open(&b.store, &mut b.msgs, vec![p]);
        let mut ui = std::mem::replace(&mut b.ui, Headless::new());
        ui.settle(draw!(b));
        assert!(ui.shows("portale.zip") && ui.shows("Mettile fra quelle da registrare"));
        ui.click("Registrale subito", draw!(b));
        ui.click_on_top(&format!("{}  Importa", icon::TRAY_ARROW_DOWN), draw!(b));
        for _ in 0..40 {
            ui.frame(vec![], draw!(b));
            if ui.shows("Importazione completata") {
                break;
            }
        }
        ui.settle(draw!(b));
        for t in ["Importazione completata", "Fatture ricevute aggiunte", "Fatture emesse aggiunte ai documenti", "File non letti (1)", "prima dell'importazione"] {
            assert!(ui.shows(t), "manca {}", t);
        }
        // l'archivio di prima è in salvo, senza le fatture nuove
        let copy = std::fs::read_dir(crate::config::backup_dir()).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("Prova dallo zip prima dell'importazione ")).expect("copia di sicurezza");
        assert_eq!(Store::open(copy).unwrap().einvoices(Direction::In, "", None).unwrap().len(), 0);
        assert!(b.end.is_none() && b.win.is_open());
        ui.click("Chiudi", draw!(b));
        assert_eq!(b.end.as_ref().map(|r| (r.received, r.registered, r.issued)), Some((1, 1, 1)));
        assert!(!b.win.is_open());
        let docs = b.store.documents(&DocFilter::default()).unwrap();
        assert!(docs.iter().any(|d| d.number_label == "FPR 5/14" && d.kind == DocKind::Invoice) && docs.iter().any(|d| d.kind == DocKind::PurchaseInvoice));
        let _ = std::fs::remove_dir_all(&b.dir);
    }

    /// Poche fatture ricevute entrano subito, senza domande; una emessa da noi non finisce fra le
    /// ricevute ma apre la finestra; una intestata ad altri entra con un avviso.
    #[test]
    fn file_scelti_uno_a_uno() {
        let mut b = bench("a mano");
        let file = |n: &str, x: Vec<u8>| {
            let p = b.dir.join(n);
            std::fs::write(&p, x).unwrap();
            p
        };
        let (got, ours, other) = (file("ricevuta.xml", sample("01234567890", US, "1")), file("emessa.xml", sample(US, "09876543210", "2")), file("altri.xml", sample("01234567890", "09876543210", "3")));
        b.win.open(&b.store, &mut b.msgs, vec![got]);
        assert!(!b.win.is_open() && b.msgs.dialog.is_none());
        b.win.open(&b.store, &mut b.msgs, vec![other]);
        assert!(!b.win.is_open() && b.msgs.dialog.take().is_some_and(|(t, x)| t == "Fatture intestate ad altri" && x.contains("n. 3")));
        b.win.open(&b.store, &mut b.msgs, vec![ours]);
        assert!(b.win.is_open());
        assert_eq!(b.store.einvoices(Direction::In, "", None).unwrap().len(), 2, "quella emessa non è fra le ricevute");
        // annullando non succede niente
        let mut ui = std::mem::replace(&mut b.ui, Headless::new());
        ui.settle(draw!(b));
        ui.click("Annulla", draw!(b));
        assert!(!b.win.is_open() && b.store.documents(&DocFilter::default()).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&b.dir);
    }

    /// Chi non può scrivere le fatture elettroniche lo sa subito, prima della copia.
    #[test]
    fn senza_permesso_non_comincia() {
        let mut b = bench("permessi");
        let p = b.dir.join("x.zip");
        std::fs::write(&p, zip(&[("a.xml", sample("01234567890", US, "1"))])).unwrap();
        b.store.save_user(&openfatt_store::User { username: "capo".into(), admin: true, ..Default::default() }, Some("una password lunga")).unwrap();
        b.win.open(&b.store, &mut b.msgs, vec![p]);
        let mut ui = std::mem::replace(&mut b.ui, Headless::new());
        ui.settle(draw!(b));
        ui.click_on_top(&format!("{}  Importa", icon::TRAY_ARROW_DOWN), draw!(b));
        ui.settle(draw!(b));
        assert!(ui.shows("Importazione interrotta"));
        assert!(!std::fs::read_dir(crate::config::backup_dir()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("Prova permessi prima")));
        let _ = std::fs::remove_dir_all(&b.dir);
    }
}
