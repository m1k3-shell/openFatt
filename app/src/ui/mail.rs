//! Finestra di composizione delle email e impostazioni della posta.

use std::sync::mpsc::Sender;

use eframe::egui::{self, RichText};
use openfatt_core::mailtext::{self, MailTemplate, MailTemplates};
use openfatt_pec::mail::{self, MailAttachment, MailConfig, MailMode};
use openfatt_pec::{PecError, TlsMode};
use openfatt_store::{MailKind, MailStatus, Store};
use rust_decimal::Decimal;

use super::edited::Edited;
use super::theme::{self, icon, Tone};
use super::widgets;
use super::{Ctx, Msgs, Nav};
use crate::mailer::{self, Compose, Job, MailJobResult};
use crate::services;

/// Coda dei messaggi da rivedere e inviare.
#[derive(Default)]
pub struct Composer {
    pub queue: Vec<Compose>,
    password: String,
    remember: bool,
    /// Messaggi affidati al thread di invio e non ancora conclusi.
    pub in_flight: usize,
    pub sent: usize,
    /// Messaggi non partiti, con il motivo: alla fine tornano in coda.
    returned: Vec<(Compose, String)>,
    /// Cambia con l'archivio o con l'utente: un messaggio affidato prima e non partito non torna
    /// nella finestra di chi usa adesso il programma, ma glielo si dice.
    round: u32,
    lost: Vec<String>,
    /// Password rifiutate dal server (casella, password): se quella salvata è la stessa, si
    /// chiede di nuovo.
    refused: Vec<(String, String)>,
    /// Password da memorizzare quando il server l'avrà accettata (casella, è la PEC).
    to_save: Option<(mail::SmtpAccount, bool)>,
}

#[cfg(test)]
impl Composer {
    /// Due messaggi pronti per l'invio da una casella ordinaria; con `refused` il server ha già
    /// rifiutato la password.
    pub fn demo(store: &Store, refused: bool) -> Composer {
        store.set_setting("mail", &MailConfig { address: "vendite@azienda.example".into(), smtp_host: "smtp.azienda.example".into(), ..Default::default() }).unwrap();
        let inv = store.documents(&openfatt_store::DocFilter { kinds: vec![openfatt_core::model::DocKind::Invoice], ..Default::default() }).unwrap();
        let mut c = Composer::default();
        c.open(inv.iter().take(2).map(|d| mailer::for_document(store, &store.document(d.id).unwrap()).unwrap()).collect());
        for (i, m) in c.queue.iter_mut().enumerate() {
            m.to = format!("cliente{}@example.com", i + 1);
        }
        if refused {
            c.queue[0].note = "Non inviata: il server non accetta la password della casella.".into();
            c.refused.push(("vendite@azienda.example".into(), "vecchia".into()));
        }
        c
    }
}

impl Composer {
    /// Messaggi da rivedere. Quelli che aspettavano già restano, dopo i nuovi; di uno preparato
    /// di nuovo resta solo il nuovo.
    pub fn open(&mut self, mut list: Vec<Compose>) {
        let again = |a: &Compose, b: &Compose| {
            (a.kind, a.party_id, a.document_id, a.level) == (b.kind, b.party_id, b.document_id, b.level) && (a.kind != MailKind::Communication || a.subject == b.subject)
        };
        self.queue.retain(|old| !list.iter().any(|new| again(old, new)));
        list.append(&mut self.queue);
        self.queue = list;
        self.password.clear();
        self.remember = true;
    }
    /// Toglie i messaggi non ancora inviati (cambio di archivio o di utente).
    pub fn clear(&mut self) {
        self.round += 1;
        self.sent = 0;
        self.queue.clear();
        self.returned.clear();
        self.password.clear();
        self.refused.clear();
        self.to_save = None;
    }

    /// Password salvata per una casella, se il server non l'ha già rifiutata.
    fn known_password(&self, acc: &mail::SmtpAccount, stored: Option<String>) -> Option<String> {
        stored.filter(|p| !p.is_empty() && !self.refused.iter().any(|(a, bad)| *a == acc.address && bad == p))
    }

    pub fn busy_text(&self) -> Option<String> {
        (self.in_flight > 0).then(|| format!("Invio email in corso ({} in coda)...", self.in_flight))
    }

    /// Esito di un messaggio dal thread di invio.
    pub fn on_result(&mut self, store: &Store, msgs: &mut Msgs, r: MailJobResult) {
        match r {
            MailJobResult::Done { compose, round, address, password, result } => {
                self.in_flight = self.in_flight.saturating_sub(1);
                let current = round == self.round;
                let mut log = compose.log_entry();
                match result {
                    Ok(note) => {
                        log.status = MailStatus::Sent;
                        log.detail = note;
                        self.refused.retain(|(a, _)| *a != address);
                        if current {
                            self.sent += 1;
                            self.save_password(store, msgs, &address, &password);
                        }
                    }
                    Err(e) => {
                        log.status = MailStatus::Failed;
                        log.detail = e.to_string();
                        let why = match &e {
                            PecError::Auth(_) => {
                                if !self.refused.contains(&(address.clone(), password.clone())) {
                                    self.refused.push((address, password));
                                }
                                if current {
                                    self.to_save = None;
                                    self.password.clear();
                                }
                                "Non inviata: il server non accetta la password della casella.".to_string()
                            }
                            PecError::Uncertain(x) => format!("Il collegamento è caduto durante l'invio ({}): controllare fra la posta inviata, o con il destinatario, prima di mandarla di nuovo.", x),
                            e => format!("Non inviata: {}", e),
                        };
                        if current {
                            self.returned.push((*compose, why));
                        } else {
                            self.lost.push(format!("{} ({}): {}", compose.party_name, compose.subject, why));
                        }
                    }
                }
                if let Err(e) = store.log_mail(&log) {
                    msgs.err(e.to_string());
                }
            }
            MailJobResult::Finished => {
                if self.in_flight == 0 {
                    let back = std::mem::take(&mut self.returned);
                    let sent = std::mem::take(&mut self.sent);
                    let done = if sent == 1 { "Email inviata".to_string() } else { format!("{} email inviate", sent) };
                    match back.as_slice() {
                        [] if sent == 0 => {}
                        [] => msgs.ok(done),
                        [(c, why)] => msgs.err(format!("{}Email per {} tornata nella finestra di invio. {}", if sent > 0 { format!("{}. ", done) } else { String::new() }, c.party_name, why)),
                        many => msgs.err(format!("{}{} email tornate nella finestra di invio, ognuna con il motivo.", if sent > 0 { format!("{}. ", done) } else { String::new() }, many.len())),
                    }
                    // dopo il messaggio che si sta scrivendo, che resta sotto il cursore
                    let at = usize::from(!self.queue.is_empty());
                    for (i, (mut c, why)) in back.into_iter().enumerate() {
                        c.note = why;
                        self.queue.insert(at + i, c);
                    }
                    let lost = std::mem::take(&mut self.lost);
                    if !lost.is_empty() {
                        msgs.info_dialog("Email non inviate", format!("Erano state affidate al programma prima dell'ultimo accesso, e vanno preparate di nuovo.\n\n{}", lost.join("\n\n")));
                    }
                }
            }
            MailJobResult::Tested(r) => match r {
                Ok(s) => msgs.ok(s),
                Err(e) => msgs.err(e),
            },
        }
    }

    /// Il server ha accettato la password scritta nella finestra: se richiesto, si memorizza.
    fn save_password(&mut self, store: &Store, msgs: &mut Msgs, address: &str, password: &str) {
        let Some((acc, pec)) = self.to_save.take_if(|(a, _)| a.address == address) else { return };
        let r = if pec { crate::config::save_pec_password(&services::pec_config(store), password) } else { mailer::save_smtp_password(&acc, password) };
        if let Err(e) = r {
            msgs.warn(format!("Password non memorizzata: {}", e));
        }
    }

    /// Invia (o apre nel programma di posta) i primi `n` messaggi in coda.
    /// I messaggi che non si possono inviare restano in coda con l'errore mostrato.
    fn send(&mut self, store: &Store, msgs: &mut Msgs, tx: &Sender<MailJobResult>, n: usize) {
        let cfg = mailer::mail_config(store);
        let n = n.min(self.queue.len());
        for (i, c) in self.queue.iter().take(n).enumerate() {
            if let Err(e) = c.outgoing() {
                msgs.err(if n > 1 { format!("Messaggio {} ({}): {}", i + 1, c.party_name, e) } else { e });
                return;
            }
        }
        let batch: Vec<Compose> = self.queue.drain(..n).collect();
        let mut jobs = Vec::new();
        let mut back = Vec::new();
        let mut opened = 0;
        let mut error: Option<String> = None;
        for c in batch {
            if error.is_some() {
                back.push(c);
                continue;
            }
            if cfg.mode == MailMode::MailClient && !c.via_pec {
                match mailer::open_in_client(store, &c) {
                    Ok(_) => {
                        let mut log = c.log_entry();
                        log.status = MailStatus::Prepared;
                        log.detail = "aperto nel programma di posta".into();
                        let _ = store.log_mail(&log);
                        opened += 1;
                    }
                    Err(e) => {
                        error = Some(e);
                        back.push(c);
                    }
                }
                continue;
            }
            let pec_account = c.via_pec || cfg.mode == MailMode::Pec;
            let (acc, stored) = match mailer::account_for(store, pec_account) {
                Ok(x) => x,
                Err(e) => {
                    error = Some(e);
                    back.push(c);
                    continue;
                }
            };
            let pw = match self.known_password(&acc, stored) {
                Some(p) => p,
                None if !self.password.is_empty() => {
                    if self.remember {
                        self.to_save = Some((acc.clone(), pec_account));
                    }
                    self.password.clone()
                }
                None => {
                    error = Some(format!("Inserire la password della casella {}", acc.address));
                    back.push(c);
                    continue;
                }
            };
            let mail = c.outgoing().expect("controllato sopra");
            jobs.push(Job { acc, password: pw, reply_to: cfg.reply_to.clone(), bcc_self: cfg.bcc_self, mail, compose: c, round: self.round });
        }
        if !jobs.is_empty() {
            self.in_flight += jobs.len();
            mailer::spawn(jobs, tx.clone());
        }
        if opened > 0 {
            msgs.ok(if opened == 1 { "Messaggio aperto nel programma di posta: controllarlo e premere Invia".to_string() } else { format!("{} messaggi aperti nel programma di posta", opened) });
        }
        if let Some(e) = error {
            msgs.err(e);
        }
        for c in back.into_iter().rev() {
            self.queue.insert(0, c);
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, store: &Store, msgs: &mut Msgs, tx: &Sender<MailJobResult>) {
        if self.queue.is_empty() {
            return;
        }
        let cfg = mailer::mail_config(store);
        let total = self.queue.len();
        let mut action: Option<usize> = None; // quanti messaggi inviare
        let mut skip = false;
        let mut close = false;
        let pec_ready = services::pec_config(store).validate().is_ok();
        let first = &self.queue[0];
        let pec_account = first.via_pec || cfg.mode == MailMode::Pec;
        let uses_server = cfg.mode != MailMode::MailClient || first.via_pec;
        let account = mailer::account_for(store, pec_account);
        let needs_pw = uses_server && account.as_ref().is_ok_and(|(acc, pw)| self.known_password(acc, pw.clone()).is_none());
        let bad_password = needs_pw && account.as_ref().is_ok_and(|(acc, _)| self.refused.iter().any(|(a, _)| *a == acc.address));
        let account_err = account.err();
        let c = &mut self.queue[0];
        crate::ui::theme::window(format!("{}  Nuova email", icon::ENVELOPE_SIMPLE))
            .id(egui::Id::new("composer"))
            .resizable(true)
            .default_width(720.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(theme::medium(&c.party_name).size(16.0));
                    if total > 1 {
                        theme::pill(ui, &format!("1 di {}", total), Tone::Neutral);
                    }
                    let tone = match (c.kind, c.level) {
                        (openfatt_store::MailKind::Reminder, 3) => Tone::Negative,
                        (openfatt_store::MailKind::Reminder, _) => Tone::Warning,
                        _ => Tone::Neutral,
                    };
                    theme::pill(ui, &c.title(), tone);
                });
                if !c.note.is_empty() {
                    ui.label(RichText::new(format!("{}  {}", icon::INFO, c.note)).color(theme::WARNING));
                }
                if let Some(e) = &account_err {
                    ui.label(RichText::new(format!("{}  {}", icon::WARNING_CIRCLE, e)).color(theme::NEGATIVE));
                }
                ui.add_space(4.0);
                let w = ui.available_width();
                egui::Grid::new("compose").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label(theme::muted("A"));
                    let bad = mail::parse_addresses(&c.to).is_err() || c.to.trim().is_empty();
                    widgets::sized(ui, egui::TextEdit::singleline(&mut c.to).text_color(if bad { theme::NEGATIVE } else { theme::INK }).hint_text("indirizzo@cliente.it; altro@cliente.it"), w - 90.0);
                    ui.end_row();
                    ui.label(theme::muted("Cc"));
                    widgets::sized(ui, egui::TextEdit::singleline(&mut c.cc), w - 90.0);
                    ui.end_row();
                    ui.label(theme::muted("Oggetto"));
                    widgets::sized(ui, egui::TextEdit::singleline(&mut c.subject), w - 90.0);
                    ui.end_row();
                    ui.label(theme::muted("Invia da"));
                    ui.horizontal(|ui| {
                        let from = match (c.via_pec, cfg.mode) {
                            (true, _) | (_, MailMode::Pec) => format!("PEC {}", services::pec_config(store).address),
                            (_, MailMode::MailClient) => format!("programma di posta ({})", cfg.address),
                            _ => cfg.address.clone(),
                        };
                        ui.label(from);
                        if pec_ready && cfg.mode != MailMode::Pec {
                            ui.checkbox(&mut c.via_pec, "usa la casella PEC").on_hover_text("La PEC dà prova legale di invio e consegna (utile per l'ultimo avviso di pagamento)");
                        }
                    });
                    ui.end_row();
                });
                ui.add_space(4.0);
                egui::ScrollArea::vertical().id_salt("compose_body").max_height(300.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut c.body).desired_width(f32::INFINITY).desired_rows(14).margin(egui::Margin::symmetric(10, 8)));
                });
                ui.add_space(6.0);
                // allegati
                let mut remove = None;
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_height(34.0);
                    ui.label(theme::muted("Allegati"));
                    for (i, a) in c.attachments.iter().enumerate() {
                        egui::Frame::new().fill(theme::RAISED).stroke(egui::Stroke::new(1.0_f32, theme::BORDER)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let ic = if a.mime == "application/pdf" { icon::FILE_PDF } else { icon::PAPERCLIP };
                                if ui.add(egui::Label::new(format!("{} {}", ic, a.name)).sense(egui::Sense::click())).on_hover_text("Apri").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    if let Err(e) = services::open_untrusted(&a.name, &a.data) {
                                        msgs.err(e);
                                    }
                                }
                                ui.label(theme::muted(widgets::file_size(a.data.len() as u64)).size(12.0));
                                if ui.small_button(icon::X).on_hover_text("Togli l'allegato").clicked() {
                                    remove = Some(i);
                                }
                            });
                        });
                    }
                    if theme::ghost(ui, true, icon::PAPERCLIP, "Aggiungi file").clicked() {
                        if let Some(paths) = rfd::FileDialog::new().pick_files() {
                            for p in paths {
                                match std::fs::read(&p) {
                                    Ok(data) => {
                                        let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "allegato".into());
                                        let mime = match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
                                            Some("pdf") => "application/pdf",
                                            Some("xml") => "application/xml",
                                            Some("jpg") | Some("jpeg") => "image/jpeg",
                                            Some("png") => "image/png",
                                            Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                                            Some("csv") | Some("txt") => "text/plain",
                                            _ => "application/octet-stream",
                                        };
                                        c.attachments.push(MailAttachment { name, mime: mime.into(), data });
                                    }
                                    Err(e) => msgs.err(format!("{}: {}", p.display(), e)),
                                }
                            }
                        }
                    }
                });
                if let Some(i) = remove {
                    c.attachments.remove(i);
                }
                let size: usize = c.attachments.iter().map(|a| a.data.len()).sum();
                if size > mail::MAX_MAIL_BYTES {
                    ui.label(RichText::new("Gli allegati superano i 20 MB: molti server rifiuterebbero il messaggio.").color(theme::NEGATIVE));
                }
                if needs_pw {
                    ui.add_space(6.0);
                    if bad_password {
                        ui.add(egui::Label::new(RichText::new(format!("{}  La password usata finora non è stata accettata dal server: inserirla di nuovo. Con la verifica in due passaggi (Gmail, Outlook) serve una \"password per le app\".", icon::WARNING_CIRCLE)).color(theme::NEGATIVE)).wrap());
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(theme::muted("Password della casella"));
                        widgets::sized(ui, egui::TextEdit::singleline(&mut self.password).password(true), 200.0);
                        ui.checkbox(&mut self.remember, "ricorda nel Gestore credenziali di Windows");
                    });
                }
                ui.add_space(8.0);
                theme::rule(ui);
                ui.add_space(8.0);
                theme::footer(ui, |ui| {
                    if theme::button(ui, icon::X, if total > 1 { "Annulla tutti" } else { "Annulla" }).clicked() {
                        close = true;
                    }
                    if total > 1 && theme::ghost(ui, true, icon::SKIP_FORWARD, "Salta questo").clicked() {
                        skip = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let client = cfg.mode == MailMode::MailClient && !c.via_pec;
                        let ok = account_err.is_none();
                        let (ic, label) = if client { (icon::ARROW_SQUARE_OUT, "Apri nel programma di posta") } else { (icon::PAPER_PLANE_TILT, "Invia") };
                        if theme::primary_enabled(ui, ok, ic, label).clicked() {
                            action = Some(1);
                        }
                        if total > 1 && theme::button_enabled(ui, ok, icon::PAPER_PLANE_TILT, &format!("Invia tutti ({})", total)).on_hover_text("Invia tutti i messaggi in coda così come sono stati preparati").clicked() {
                            action = Some(total);
                        }
                    });
                });
            });
        if close {
            self.queue.clear();
        } else if skip {
            self.queue.remove(0);
        } else if let Some(n) = action {
            self.send(store, msgs, tx, n);
        }
    }
}

// ----------------------------------------------------------------------
// Impostazioni
// ----------------------------------------------------------------------

#[derive(Default)]
pub struct SettingsState {
    cfg: Edited<MailConfig>,
    tpl: Edited<MailTemplates>,
    password: String,
    which: usize,
}

impl SettingsState {
    pub fn dirty(&self) -> bool {
        self.cfg.dirty() || self.tpl.dirty() || !self.password.is_empty()
    }

    pub fn save(&mut self, cx: &mut Ctx) -> bool {
        ((!self.cfg.dirty() && self.password.is_empty()) || self.save_config(cx)) && (!self.tpl.dirty() || self.save_texts(cx))
    }

    fn save_config(&mut self, cx: &mut Ctx) -> bool {
        let Some((_, c)) = self.cfg.both() else { return true };
        let mut c = c.clone();
        for s in [&mut c.from_name, &mut c.address, &mut c.reply_to, &mut c.username, &mut c.smtp_host] {
            *s = s.trim().to_string();
        }
        if cx.msgs.check(cx.store.set_setting("mail", &c), "Impostazioni email salvate").is_none() {
            return false;
        }
        if !self.password.is_empty() && c.mode == MailMode::Smtp {
            match c.account(&services::pec_config(cx.store)).map_err(|e| e.to_string()).and_then(|acc| mailer::save_smtp_password(&acc, &self.password)) {
                Ok(_) => cx.msgs.ok("Password memorizzata nel Gestore credenziali di Windows"),
                Err(e) => cx.msgs.err(format!("Password non memorizzata: {}", e)),
            }
        }
        self.password.clear();
        self.cfg.close();
        true
    }

    fn save_texts(&mut self, cx: &mut Ctx) -> bool {
        let Some((_, t)) = self.tpl.both() else { return true };
        let ok = cx.msgs.check(cx.store.set_setting("mail_templates", t), "Testi dei messaggi salvati").is_some();
        if ok {
            self.tpl.close();
        }
        ok
    }
}

const TEMPLATE_NAMES: [&str; 6] = ["Invio di un documento", "Promemoria di pagamento", "Secondo sollecito", "Ultimo avviso", "Comunicazione", "Estratto conto"];

fn template_mut(t: &mut MailTemplates, i: usize) -> &mut MailTemplate {
    match i {
        0 => &mut t.document,
        1..=3 => &mut t.reminders[i - 1],
        5 => &mut t.statement,
        _ => &mut t.communication,
    }
}

pub fn settings_tab(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut SettingsState) {
    theme::card(ui, "Casella di posta", |_| {}, |ui| mailbox(ui, cx, st));
    ui.add_space(8.0);
    theme::card(ui, "Testi dei messaggi", |_| {}, |ui| texts(ui, cx, st));
}

fn mailbox(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut SettingsState) {
    let c = st.cfg.edit(cx.store.generation(), || mailer::mail_config(cx.store));
    ui.label("Casella da cui partono fatture, preventivi, solleciti e comunicazioni ai clienti. Le fatture elettroniche continuano a passare dalla PEC verso il Sistema di Interscambio.");
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(theme::medium("Invia con"));
        for m in [MailMode::Smtp, MailMode::Pec, MailMode::MailClient] {
            theme::choice(ui, &mut c.mode, m, m.label());
        }
    });
    match c.mode {
        MailMode::Pec => {
            ui.label(theme::muted("Si usa il server della casella PEC impostata nella scheda «PEC e Sistema di Interscambio». Attenzione: alcuni gestori PEC rifiutano i messaggi verso indirizzi email ordinari."));
        }
        MailMode::MailClient => {
            ui.label(theme::muted("Il messaggio, con gli allegati, si apre come nuova email nel programma di posta del computer (Outlook, Posta di Windows): lo si controlla e lo si invia da lì. Serve solo l'indirizzo del mittente."));
        }
        MailMode::Smtp => {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::muted("Servizio:"));
                for (name, host, port, tls) in mail::smtp_presets() {
                    if ui.small_button(name).clicked() {
                        c.smtp_host = host.into();
                        c.smtp_port = port;
                        c.smtp_tls = tls;
                    }
                }
            });
            ui.label(theme::muted("Gmail e Outlook.com con la verifica in due passaggi richiedono una «password per le app» creata nelle impostazioni dell'account."));
        }
    }
    ui.add_space(6.0);
    let two = ui.available_width() >= 860.0;
    let name = |ui: &mut egui::Ui, text: &str| theme::field_name(ui, 150.0, text);
    let half = |ui: &mut egui::Ui| {
        if !two {
            ui.end_row();
        }
    };
    egui::Grid::new("mail_cfg").num_columns(if two { 4 } else { 2 }).spacing([10.0, 6.0]).show(ui, |ui| {
        name(ui, "Nome del mittente");
        widgets::sized(ui, egui::TextEdit::singleline(&mut c.from_name), 260.0);
        half(ui);
        name(ui, "Rispondi a (facoltativo)");
        widgets::sized(ui, egui::TextEdit::singleline(&mut c.reply_to).hint_text("amministrazione@..."), 220.0);
        ui.end_row();
        if c.mode != MailMode::Pec {
            name(ui, "Indirizzo email");
            let addr_color = if c.address.is_empty() || mail::is_valid_address(&c.address) { theme::INK } else { theme::NEGATIVE };
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.address).text_color(addr_color), 260.0);
            if c.mode == MailMode::Smtp {
                half(ui);
                name(ui, "Utente (se diverso)");
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.username), 220.0);
            }
            ui.end_row();
        }
        if c.mode == MailMode::Smtp {
            name(ui, "Server SMTP / porta");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.smtp_host), 196.0);
                let mut p = Decimal::from(c.smtp_port);
                if widgets::dec_field(ui, "mail_port", &mut p, 50.0, 0) {
                    c.smtp_port = rust_decimal::prelude::ToPrimitive::to_u16(&p).unwrap_or(465);
                }
            });
            half(ui);
            name(ui, "Sicurezza");
            ui.horizontal(|ui| {
                theme::choice(ui, &mut c.smtp_tls, TlsMode::Implicit, "SSL/TLS (465)");
                theme::choice(ui, &mut c.smtp_tls, TlsMode::StartTls, "STARTTLS (587)");
            });
            ui.end_row();
            name(ui, "Password");
            let stored = mailer::load_password(&c.address).is_some();
            widgets::sized(ui, egui::TextEdit::singleline(&mut st.password).password(true).hint_text(if stored { "memorizzata" } else { "non memorizzata" }), 260.0);
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui(egui::vec2(150.0, 20.0), |ui| {
            ui.set_min_width(150.0);
            ui.add_space(2.0);
            ui.label("Firma");
        });
        ui.add_space(4.0);
        let width = (ui.available_width() - 8.0).min(520.0);
        ui.add(egui::TextEdit::multiline(&mut c.signature).desired_width(width).desired_rows(3).hint_text("Se vuota: ragione sociale, telefono ed email dell'azienda"));
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(160.0);
        ui.checkbox(&mut c.bcc_self, "Mandami una copia nascosta di ogni messaggio");
    });
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        let c = st.cfg.now();
        let save = theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked();
        if c.mode != MailMode::MailClient && theme::button(ui, icon::PLUGS_CONNECTED, "Prova connessione").clicked() {
            match c.account(&services::pec_config(cx.store)) {
                Ok(acc) => {
                    let pw = if !st.password.is_empty() {
                        Some(st.password.clone())
                    } else if c.mode == MailMode::Pec {
                        crate::config::pec_password(&services::pec_config(cx.store))
                    } else {
                        if let Some(old) = mailer::smtp_server_changed(&acc) {
                            cx.msgs.warn(format!("Il server email è cambiato (prima {}): la password salvata non viene usata, inserirla di nuovo", old));
                        }
                        mailer::smtp_password(&acc)
                    };
                    match pw {
                        Some(pw) => cx.nav.push(Nav::MailTest(acc, pw)),
                        None => cx.msgs.warn("Inserire la password"),
                    }
                }
                Err(e) => cx.msgs.err(e.to_string()),
            }
        }
        if c.mode == MailMode::Smtp && theme::button(ui, icon::TRASH, "Dimentica password").clicked() {
            mailer::delete_password(&c.address);
            cx.msgs.ok("Password rimossa");
        }
        if save {
            st.save_config(cx);
        }
        if !st.password.is_empty() && !st.cfg.dirty() {
            ui.label(RichText::new(format!("{}  Password scritta e non salvata", icon::WARNING_CIRCLE)).color(widgets::ORANGE));
        }
        st.cfg.status(ui);
    });
}

fn texts(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut SettingsState) {
    let t = st.tpl.edit(cx.store.generation(), || mailer::templates(cx.store));
    ui.horizontal(|ui| {
        ui.label("Solleciti dopo");
        let mut g = Decimal::from(t.grace_days);
        if widgets::dec_field(ui, "grace", &mut g, 40.0, 0) {
            t.grace_days = rust_decimal::prelude::ToPrimitive::to_u32(&g).unwrap_or(5);
        }
        ui.label("giorni dalla scadenza, a distanza di almeno");
        let mut m = Decimal::from(t.min_days_between);
        if widgets::dec_field(ui, "min_between", &mut m, 40.0, 0) {
            t.min_days_between = rust_decimal::prelude::ToPrimitive::to_u32(&m).unwrap_or(7);
        }
        ui.label("giorni l'uno dall'altro.");
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for (i, n) in TEMPLATE_NAMES.iter().enumerate() {
            ui.selectable_value(&mut st.which, i, *n);
        }
    });
    ui.add_space(4.0);
    let which = st.which;
    let def = MailTemplates::default();
    let tm = template_mut(t, which);
    theme::columns(ui, 2, |cols| {
        let ui = &mut cols[0];
        ui.label(theme::muted("Oggetto"));
        ui.add(egui::TextEdit::singleline(&mut tm.subject).desired_width(f32::INFINITY));
        ui.label(theme::muted("Testo"));
        ui.add(egui::TextEdit::multiline(&mut tm.body).desired_width(f32::INFINITY).desired_rows(16).margin(egui::Margin::symmetric(10, 8)));
        let ui = &mut cols[1];
        ui.label(theme::medium("Segnaposto"));
        ui.label(theme::muted("Si sostituiscono con i dati di ogni messaggio.").size(12.0));
        let mut list: Vec<(&str, &str)> = mailtext::COMMON_PLACEHOLDERS.to_vec();
        match which {
            0 => list.extend_from_slice(mailtext::DOCUMENT_PLACEHOLDERS),
            1..=3 => list.extend_from_slice(mailtext::REMINDER_PLACEHOLDERS),
            5 => list.extend_from_slice(mailtext::STATEMENT_PLACEHOLDERS),
            _ => {}
        }
        for (k, d) in list {
            ui.horizontal(|ui| {
                ui.label(RichText::new(k).monospace().color(theme::ACCENT));
                ui.add(egui::Label::new(theme::muted(d).size(12.0)).truncate()).on_hover_text(d);
            });
        }
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let save = theme::primary(ui, icon::FLOPPY_DISK, "Salva i testi").clicked();
        if theme::button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Ripristina questo testo").clicked() {
            let d = match which {
                0 => def.document.clone(),
                1..=3 => def.reminders[which - 1].clone(),
                5 => def.statement.clone(),
                _ => def.communication.clone(),
            };
            *template_mut(st.tpl.now(), which) = d;
        }
        if save {
            st.save_texts(cx);
        }
        st.tpl.status(ui);
    });
}
