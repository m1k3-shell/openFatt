//! Utenti, permessi e postazioni collegate; finestra di accesso; dove sono i dati.

use eframe::egui::{self, RichText};
use openfatt_store::{Access, Area, User};

use super::theme::{self, icon, Tone};
use super::widgets::{self, GRAY, ORANGE};
use super::Ctx;

#[derive(Default)]
pub struct State {
    editing: Option<(User, String, String)>,
}

pub fn settings_tab(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    theme::card(ui, "Dove sono i dati", |_| {}, |ui| places(ui, cx));
    ui.add_space(8.0);
    let version = format!("Versione del programma: {}", env!("CARGO_PKG_VERSION"));
    theme::card(ui, &version, |_| {}, |ui| {
        let mut check = crate::updates::enabled();
        if ui.checkbox(&mut check, "Avvisami quando esce una nuova versione").changed() {
            crate::updates::set_enabled(check);
        }
        ui.label(RichText::new("All'avvio il programma chiede a GitHub qual è l'ultima versione: GitHub riceve l'indirizzo di rete del computer, nessun dato dell'archivio. Vale per questo computer. Non viene installato nulla senza il tuo consenso e ogni aggiornamento è controllato con una firma digitale.").color(GRAY));
    });
    ui.add_space(8.0);
    theme::card(ui, "Postazioni collegate a questo archivio", |_| {}, |ui| stations(ui, cx));
    ui.add_space(8.0);
    let mut new = false;
    theme::card(ui, "Utenti e permessi", |ui| new = theme::button(ui, icon::USER_PLUS, "Nuovo utente").clicked(), |ui| users(ui, cx, st));
    if new {
        let first = cx.store.users().map(|u| u.is_empty()).unwrap_or(true);
        st.editing = Some((User { admin: first, ..Default::default() }, String::new(), String::new()));
    }
    edit_window(ui, cx, st);
}

/// Percorso di un file, accorciato se non entra (per intero passandoci sopra). `after` è lo
/// spazio da lasciare per quello che segue sulla riga.
fn path_label(ui: &mut egui::Ui, path: &std::path::Path, after: f32) {
    let full = path.display().to_string();
    let room = (ui.available_width() - after).max(120.0);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let natural = ui.fonts(|f| f.layout_no_wrap(full.clone(), font, theme::INK).size().x);
    ui.allocate_ui_with_layout(egui::vec2(natural.min(room), 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(&full).truncate())).inner.on_hover_text(full);
}

fn places(ui: &mut egui::Ui, cx: &Ctx) {
    egui::Grid::new("data_paths").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
        ui.label("Archivio aperto");
        ui.horizontal(|ui| {
            path_label(ui, cx.store.path(), 240.0);
            ui.label(RichText::new(format!("({}{})", widgets::file_size(cx.store.file_size()), if cx.store.is_network() { ", in rete" } else { "" })).color(GRAY));
            if ui.small_button("Apri la cartella").clicked() {
                if let Some(d) = cx.store.path().parent() {
                    crate::services::open_path(d);
                }
            }
        });
        ui.end_row();
        ui.label("Archivi nuovi");
        path_label(ui, &crate::config::documents_dir(), 0.0);
        ui.end_row();
        ui.label("Copie di sicurezza automatiche");
        ui.horizontal(|ui| {
            path_label(ui, &crate::config::backup_dir(), 50.0);
            if ui.small_button("Apri").clicked() {
                crate::services::open_path(&crate::config::backup_dir());
            }
        });
        ui.end_row();
        ui.label("Preferenze del programma");
        path_label(ui, &crate::config::config_dir().join("config.json"), 0.0);
        ui.end_row();
        ui.label("Password");
        ui.label("Gestore credenziali di Windows (non sono nell'archivio)");
        ui.end_row();
    });
    ui.add_space(4.0);
    ui.label(RichText::new("L'archivio è un unico file SQLite: per spostarlo basta copiarlo (a programma chiuso) e riaprirlo. Ogni giorno alla chiusura se ne fa una copia; si tengono le ultime 15.").color(GRAY));
}

fn stations(ui: &mut egui::Ui, cx: &Ctx) {
    let sessions = cx.store.active_sessions().unwrap_or_default();
    // una riga per postazione e utente (un programma chiuso male resta per qualche minuto)
    let mut seen: Vec<(String, String, usize, String)> = Vec::new();
    for s in &sessions {
        let user = if s.username.is_empty() { "senza utente".to_string() } else { s.username.clone() };
        match seen.iter_mut().find(|x| x.0 == s.host && x.1 == user) {
            Some(x) => x.2 += 1,
            None => seen.push((s.host.clone(), user, 1, widgets::moment(&s.started_at))),
        }
    }
    for (host, user, n, since) in &seen {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(icon::DESKTOP).color(GRAY));
            ui.label(theme::medium(host));
            ui.label(RichText::new(format!("{} · dal {}{}", user, since, if *n > 1 { format!(" ({} finestre)", n) } else { String::new() })).color(GRAY));
        });
    }
    ui.label(RichText::new("Per lavorare in più postazioni si mette l'archivio in una cartella condivisa (\\\\server\\dati o un'unità di rete) e lo si apre da ogni computer. In rete il programma usa il registro classico di SQLite, compatibile con la condivisione di file; chi apre un documento già aperto altrove lo vede in sola lettura. Per molte postazioni contemporanee (oltre 5-6) conviene un disco del server veloce e una rete cablata.").color(GRAY));
    if !cx.store.is_network() && sessions.len() > 1 {
        ui.label(RichText::new("Attenzione: più postazioni su un archivio che il programma non riconosce come cartella di rete. Avviare con la variabile OPENFATT_NETWORK=1 se il file è su un disco condiviso.").color(ORANGE));
    }
}

fn users(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let users = cx.store.users().unwrap_or_default();
    if users.is_empty() {
        ui.label(RichText::new("Nessun utente: l'archivio si apre senza accesso. Creando il primo utente (amministratore) all'apertura verranno chiesti nome e password, e ogni operazione nel registro sarà firmata con l'utente.").color(GRAY));
        return;
    }
    egui::Grid::new("users").num_columns(4).spacing([18.0, 6.0]).show(ui, |ui| {
        for u in &users {
            ui.label(theme::medium(&u.username));
            ui.label(RichText::new(&u.full_name).color(GRAY));
            ui.horizontal(|ui| {
                if u.admin {
                    theme::pill(ui, "Amministratore", Tone::Positive);
                }
                if !u.active {
                    theme::pill(ui, "Non attivo", Tone::Negative);
                }
            });
            if ui.small_button("Modifica").clicked() {
                st.editing = Some((u.clone(), String::new(), String::new()));
            }
            ui.end_row();
        }
    });
    ui.add_space(6.0);
    theme::rule(ui);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Blocca il programma su questo computer dopo");
        let mut m = crate::postazione::lock_minutes();
        let before = m;
        egui::ComboBox::from_id_salt("lock_minutes").selected_text(if m == 0 { "mai".to_string() } else { format!("{} minuti", m) }).show_ui(ui, |ui| {
            for v in [5, 10, 15, 30, 60, 0] {
                ui.selectable_value(&mut m, v, if v == 0 { "mai".to_string() } else { format!("{} minuti", v) });
            }
        });
        ui.label(RichText::new("di inattività").color(GRAY));
        if m != before {
            crate::postazione::set_lock_minutes(m);
        }
    });
    ui.label(RichText::new("Per uscire subito: «Esci» in basso a destra. Il lavoro aperto resta; se accede un altro utente si riparte dalla schermata iniziale.").color(GRAY));
}

fn edit_window(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let Some((u, pw, pw2)) = &mut st.editing else { return };
    let mut close = false;
    let mut ask = None;
    crate::ui::theme::window(if u.id == 0 { "Nuovo utente" } else { "Utente" }).default_width(520.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
        egui::Grid::new("user_form").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Nome utente");
            widgets::sized(ui, egui::TextEdit::singleline(&mut u.username), 180.0);
            ui.end_row();
            ui.label("Nome e cognome");
            widgets::sized(ui, egui::TextEdit::singleline(&mut u.full_name), 260.0);
            ui.end_row();
            ui.label(if u.id == 0 { "Password" } else { "Nuova password" });
            widgets::sized(ui, egui::TextEdit::singleline(pw).password(true).hint_text(if u.id == 0 { "almeno 8 caratteri" } else { "vuoto = invariata" }), 180.0);
            ui.end_row();
            ui.label("Ripeti la password");
            widgets::sized(ui, egui::TextEdit::singleline(pw2).password(true), 180.0);
            ui.end_row();
            ui.label("");
            ui.horizontal(|ui| {
                ui.checkbox(&mut u.admin, "Amministratore (tutti i permessi)");
                ui.checkbox(&mut u.active, "Attivo");
            });
            ui.end_row();
        });
        if !u.admin {
            ui.add_space(4.0);
            egui::Grid::new("perms").striped(true).num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                ui.label(RichText::new("Area").strong());
                ui.label(RichText::new("Nessuno").strong());
                ui.label(RichText::new("Lettura").strong());
                ui.label(RichText::new("Modifica").strong());
                ui.end_row();
                for a in Area::ALL {
                    let pos = match u.permissions.iter().position(|(x, _)| *x == a) {
                        Some(i) => i,
                        None => {
                            u.permissions.push((a, Access::None));
                            u.permissions.len() - 1
                        }
                    };
                    let p = &mut u.permissions[pos].1;
                    ui.label(a.label());
                    ui.radio_value(p, Access::None, "");
                    ui.radio_value(p, Access::Read, "");
                    ui.radio_value(p, Access::Write, "");
                    ui.end_row();
                }
            });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() {
                if pw != pw2 {
                    cx.msgs.err("Le due password non coincidono");
                } else {
                    let np = if pw.is_empty() { None } else { Some(pw.as_str()) };
                    if cx.msgs.check(cx.store.save_user(u, np), "Utente salvato").is_some() {
                        if cx.store.current_user().is_empty() {
                            let _ = cx.store.login(&u.username, pw);
                        }
                        close = true;
                    }
                }
            }
            if u.id != 0 && theme::button(ui, icon::TRASH, "Elimina").clicked() {
                ask = Some((u.id, format!("Eliminare l'utente «{}»? Non potrà più entrare nell'archivio.", u.username)));
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if let Some(id) = widgets::ask_first(ui.ctx(), "Elimina utente", ask) {
        close |= cx.msgs.check(cx.store.delete_user(id), "Utente eliminato").is_some();
    }
    if close {
        st.editing = None;
    }
}

/// Finestra di accesso. Restituisce l'utente collegato quando nome e password sono corretti.
pub fn login_window(ctx: &egui::Context, store: &openfatt_store::Store, name: &mut String, pw: &mut String, error: &mut String) -> Option<User> {
    let mut out = None;
    egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::GROUND)).show(ctx, |_| {});
    crate::ui::theme::window("Accesso").resizable(false).title_bar(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.horizontal(|ui| {
            theme::mark(ui, 32.0);
            ui.vertical(|ui| {
                ui.label(theme::bold("openFatt").size(20.0));
                ui.label(RichText::new(store.company().map(|c| c.display_name()).unwrap_or_default()).color(GRAY));
            });
        });
        ui.add_space(10.0);
        ui.label("Utente");
        let r1 = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
        if name.is_empty() {
            r1.request_focus();
        }
        ui.label("Password");
        let r = ui.add(egui::TextEdit::singleline(pw).password(true).desired_width(f32::INFINITY));
        if !error.is_empty() {
            ui.label(RichText::new(error.as_str()).color(theme::NEGATIVE));
        }
        ui.add_space(6.0);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if theme::primary(ui, icon::SIGN_IN, "Accedi").clicked() || enter {
            match store.login(name, pw) {
                Ok(u) => {
                    pw.clear();
                    error.clear();
                    out = Some(u);
                }
                Err(e) => {
                    *error = e.to_string();
                    pw.clear();
                }
            }
        }
    });
    out
}
