//! Impostazioni: azienda, PEC, aliquote, pagamenti, fattura elettronica.

use eframe::egui::{self, RichText};
use openfatt_core::codes;
use openfatt_core::fiscal;
use openfatt_core::model::{Company, Installment, PaymentMethod, VatCode};
use openfatt_pec::{PecConfig, TlsMode};
use rust_decimal::Decimal;

use super::edited::{dot, Edited};
use super::grid::{Col, Grid, Val};
use super::theme::{self, icon};
use super::widgets::{self, GRAY, RED};
use super::{Ctx, Nav};
use crate::config;
use crate::services::{self, FeOptions};

#[derive(PartialEq, Clone, Copy, Default)]
enum Tab {
    #[default]
    Company,
    Pec,
    Mail,
    Bank,
    Print,
    Vat,
    Payments,
    Fe,
    Sign,
    Rt,
    Scanner,
    Carriers,
    Users,
}

/// Le schede: nome breve (`Nav::SettingsTab`, ricerca veloce) e nome che si legge sullo schermo.
const TABS: [(Tab, &str, &str); 13] = [
    (Tab::Company, "Azienda", "Azienda"),
    (Tab::Pec, "PEC", "PEC e Sistema di Interscambio"),
    (Tab::Mail, "Email", "Email e solleciti"),
    (Tab::Bank, "Banca", "Banca e distinte"),
    (Tab::Print, "Stampe", "Stampe"),
    (Tab::Vat, "Aliquote", "Aliquote IVA"),
    (Tab::Payments, "Pagamenti", "Pagamenti"),
    (Tab::Fe, "Fattura elettronica", "Fattura elettronica"),
    (Tab::Sign, "Firma", "Firma digitale"),
    (Tab::Rt, "Registratore", "Registratore di cassa"),
    (Tab::Scanner, "Lettore", "Lettore e bilance"),
    (Tab::Carriers, "Vettori", "Vettori"),
    (Tab::Users, "Utenti", "Dati, utenti e postazioni"),
];

/// L'elenco delle schede quando la finestra è larga: raccolte per argomento, con un simbolo.
const GROUPS: [(&str, &[(Tab, &str)]); 4] = [
    (
        "Azienda e documenti",
        &[(Tab::Company, icon::BUILDINGS), (Tab::Print, icon::PRINTER), (Tab::Vat, icon::PERCENT), (Tab::Payments, icon::HAND_COINS), (Tab::Bank, icon::BANK), (Tab::Carriers, icon::TRUCK)],
    ),
    ("Fatture elettroniche ed email", &[(Tab::Pec, icon::SEAL_CHECK), (Tab::Fe, icon::FILE_CODE), (Tab::Sign, icon::SIGNATURE), (Tab::Mail, icon::ENVELOPE_SIMPLE)]),
    ("Negozio", &[(Tab::Rt, icon::CASH_REGISTER), (Tab::Scanner, icon::BARCODE)]),
    ("Programma", &[(Tab::Users, icon::DATABASE)]),
];

/// Larghezza dei nomi dei campi nei moduli.
const NAMES: f32 = 154.0;

#[derive(Default)]
pub struct State {
    tab: Tab,
    lists: Lists,
    users: super::users::State,
    company: Edited<Company>,
    pec: Edited<PecConfig>,
    pec_password: String,
    fe: Edited<FeOptions>,
    fe_counter: Edited<String>,
    /// Progressivo più basso di quello usato, da confermare.
    fe_lower: Option<u64>,
    vat_edit: Option<VatCode>,
    pay_edit: Option<PaymentMethod>,
    sign: Edited<services::SignConfig>,
    certs: Option<Result<Vec<openfatt_sign::CertInfo>, String>>,
    pfx_pw: String,
    show_all_certs: bool,
    rt: Edited<openfatt_pos::RtConfig>,
    mail: super::mail::SettingsState,
    bank: Edited<openfatt_store::BankSettings>,
    print: super::print::SettingsState,
    carriers: Edited<Vec<openfatt_core::model::Carrier>>,
    scales: Edited<Vec<openfatt_core::scan::ScaleRule>>,
    gs1_sep: Edited<String>,
    /// Prova del lettore: campo e ultimo codice arrivato con l'Invio.
    scan_test: String,
    scan_result: Option<String>,
    scan_focus: bool,
}

/// Elenchi delle aliquote e dei pagamenti (ordinamento e riga scelta).
struct Lists {
    vat: Grid,
    payments: Grid,
}

impl Default for Lists {
    fn default() -> Self {
        Lists { vat: Grid::new("aliquote").soft().empty("Nessuna aliquota"), payments: Grid::new("pagamenti").soft().empty("Nessuna modalità di pagamento") }
    }
}

/// Un clic nell'elenco delle aliquote o dei pagamenti.
enum RowAction<T> {
    Edit(T),
    Delete(T),
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    // comandi generali nella barra del titolo: sulla riga delle schede, a finestra stretta,
    // finivano sopra le ultime schede
    super::theme::title_row(ui, &[], "Opzioni", None, |ui| {
        if super::theme::button(ui, super::theme::icon::HEART, "Sostieni openFatt").on_hover_text(format!("openFatt è gratuito: se ti è utile puoi sostenerne lo sviluppo con una donazione su Ko-fi ({})", services::KOFI_URL)).clicked() {
            services::open_kofi();
        }
        if super::theme::button(ui, super::theme::icon::PALETTE, "Aspetto...").on_hover_text("Colori delle sezioni, barra delle sezioni e finestre").clicked() {
            cx.nav.push(Nav::Appearance);
        }
        let mut on = super::theme::motion();
        if ui.checkbox(&mut on, "Animazioni").on_hover_text("Transizioni tra le schermate e menu che scendono (preferenza di questo computer)").changed() {
            cx.nav.push(Nav::Motion(on));
        }
    });
    if ui.available_width() >= 1000.0 {
        let side = egui::SidePanel::left("opzioni_schede").resizable(false).exact_width(266.0).show_separator_line(false);
        theme::panel(ui, side, egui::Frame::new().inner_margin(egui::Margin { right: 10, ..Default::default() }), |ui| tab_list(ui, st));
        theme::panel(ui, egui::CentralPanel::default(), egui::Frame::new(), |ui| content(ui, cx, st));
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for (tab, _, name) in TABS {
            let dirty = st.dirty(tab);
            let r = ui.selectable_value(&mut st.tab, tab, name);
            if dirty {
                dot(ui, &r);
                r.on_hover_text("Modifiche non salvate");
            } else if tab == Tab::Scanner && r.clicked() {
                st.scan_focus = true;
            }
        }
    });
    ui.add_space(4.0);
    content(ui, cx, st);
}

/// Le schede in un elenco a sinistra, per argomento.
fn tab_list(ui: &mut egui::Ui, st: &mut State) {
    egui::ScrollArea::vertical().id_salt("opzioni_elenco").show(ui, |ui| {
        theme::card_frame().inner_margin(egui::Margin::same(8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 1.0;
            for (n, (title, tabs)) in GROUPS.into_iter().enumerate() {
                ui.add_space(if n == 0 { 2.0 } else { 10.0 });
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(theme::muted(title).size(12.0));
                });
                for &(tab, symbol) in tabs {
                    let name = TABS.iter().find(|t| t.0 == tab).map_or("", |t| t.2);
                    let dirty = st.dirty(tab);
                    let r = tab_entry(ui, symbol, name, st.tab == tab);
                    if r.clicked() {
                        st.tab = tab;
                        st.scan_focus = tab == Tab::Scanner;
                    }
                    if dirty {
                        dot(ui, &r);
                        r.on_hover_text("Modifiche non salvate");
                    }
                }
            }
        });
    });
}

fn tab_entry(ui: &mut egui::Ui, symbol: &str, name: &str, selected: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name));
    let t = theme::tint();
    let fill = if selected { t.soft } else if r.hovered() || r.has_focus() { theme::ACTIVE } else { egui::Color32::TRANSPARENT };
    ui.painter().rect_filled(rect, 4.0, fill);
    if r.has_focus() {
        ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, t.main), egui::StrokeKind::Inside);
    }
    ui.painter().text(egui::pos2(rect.left() + 18.0, rect.center().y), egui::Align2::CENTER_CENTER, symbol, egui::FontId::proportional(15.0), if selected { t.dark } else { theme::INK_SOFT });
    ui.painter().text(egui::pos2(rect.left() + 34.0, rect.center().y), egui::Align2::LEFT_CENTER, name, egui::FontId::new(13.5, theme::medium_family()), theme::INK);
    r
}

fn content(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    egui::ScrollArea::vertical().id_salt(("opzioni", st.tab as u8)).auto_shrink([false, false]).show(ui, |ui| {
        // con lo schermo molto largo i moduli non si allungano senza fine
        ui.set_max_width(ui.available_width().min(1240.0));
        match st.tab {
            Tab::Company => company(ui, cx, st),
            Tab::Pec => pec(ui, cx, st),
            Tab::Mail => super::mail::settings_tab(ui, cx, &mut st.mail),
            Tab::Bank => super::bank::settings_tab(ui, cx, &mut st.bank),
            Tab::Print => super::print::settings_tab(ui, cx, &mut st.print),
            Tab::Vat => vat(ui, cx, st),
            Tab::Payments => payments(ui, cx, st),
            Tab::Fe => fe(ui, cx, st),
            Tab::Sign => sign(ui, cx, st),
            Tab::Users => super::users::settings_tab(ui, cx, &mut st.users),
            Tab::Carriers => carriers(ui, cx, st),
            Tab::Rt => super::counter::settings_tab(ui, cx, &mut st.rt),
            Tab::Scanner => {
                theme::card(ui, "Lettore di codici a barre (pistola)", |_| {}, |ui| scanner_test(ui, cx, st));
                ui.add_space(8.0);
                theme::card(ui, "Etichette delle bilance e codici GS1-128", |_| {}, |ui| scale_rules(ui, cx, st));
            }
        }
        ui.add_space(8.0);
    });
}

/// Lettore di codici a barre (pistola): come si collega e una prova che mostra esattamente
/// cosa arriva al programma.
fn scanner_test(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    ui.add(egui::Label::new(RichText::new("Le pistole USB, senza fili o Bluetooth funzionano come una tastiera: si collegano al computer e non serve installare niente nel programma. Il lettore deve essere in modalità tastiera (USB HID, quella di fabbrica di quasi tutti i modelli) e mandare Invio dopo il codice. Si legge nei campi dei codici: scheda dell'articolo, ricerca dei prodotti, inventario, banco e righe dei documenti.").color(GRAY)).wrap());
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label("Prova il lettore");
        let r = widgets::sized(ui, egui::TextEdit::singleline(&mut st.scan_test).hint_text("clicca qui e spara un codice"), 260.0);
        if st.scan_focus {
            r.request_focus();
            st.scan_focus = false;
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            st.scan_result = Some(std::mem::take(&mut st.scan_test));
            st.scan_focus = true;
        }
        if r.has_focus() && st.scan_test.is_empty() {
            ui.label(RichText::new("Pronto: spara un codice").color(super::widgets::GREEN));
        }
    });
    if !st.scan_test.is_empty() {
        ui.label(RichText::new("Il codice è arrivato ma senza Invio finale: se resta così, il lettore va impostato per mandare Invio (suffisso «CR» o «Enter» nel manuale del lettore).").color(super::widgets::ORANGE));
    }
    if let Some(code) = st.scan_result.clone() {
        let ok = |t: String| RichText::new(format!("{}  {}", icon::CHECK, t)).color(super::widgets::GREEN);
        let bad = |t: String| RichText::new(format!("{}  {}", icon::WARNING, t)).color(super::theme::NEGATIVE);
        egui::Frame::new().fill(super::theme::RAISED).corner_radius(4).inner_margin(8).show(ui, |ui| {
            ui.label(RichText::new(format!("«{}»", code)).monospace().size(15.0));
            ui.label(ok(format!("Arrivati {} caratteri e l'Invio finale: il lettore funziona", code.chars().count())));
            match openfatt_core::scan::gtin_check(&code) {
                Some(true) => {
                    ui.label(ok(format!("{} con la cifra di controllo giusta", openfatt_core::scan::gtin_name(&code))));
                }
                Some(false) => {
                    ui.label(bad("La cifra di controllo non torna: rileggi il codice, o controlla le cifre stampate sotto le barre".into()));
                }
                None => {}
            }
            match cx.store.find_scanned(&code) {
                Ok(Some(hit)) => {
                    ui.label(ok(format!("È l'articolo {} {}", hit.product.code, hit.product.description)));
                }
                _ => {
                    ui.label(RichText::new("Nessun articolo ha questo codice: lo si può dare a un articolo nella sua scheda o leggendolo in inventario.").color(GRAY));
                }
            }
        });
    }
    ui.add(egui::Label::new(RichText::new("Se arrivano lettere o simboli diversi da quelli stampati sotto il codice, il lettore usa un'altra tastiera: va impostato sulla tastiera italiana (codici di configurazione nel manuale del lettore).").small().color(GRAY)).wrap());
}

/// Etichette delle bilance (EAN-13 a uso interno con peso o prezzo) per il banco, i
/// documenti e l'inventario.
fn scale_rules(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    use openfatt_core::scan::{ScaleRule, ScaleValue};
    let gen = cx.store.generation();
    let rules = st.scales.edit(gen, || cx.store.scale_rules().unwrap_or_default());
    ui.add(egui::Label::new(RichText::new("Le bilance stampano un EAN-13 che comincia con 20-29: codice dell'articolo e peso o prezzo. Per ogni prefisso usato si indica come sono disposte le cifre (vedi il manuale della bilancia). L'articolo si ritrova dal codice a barre registrato con la parte variabile a zero oppure dal codice articolo. I codici GS1-128 (GTIN con lotto, scadenza, seriale, quantità o peso) si leggono senza impostazioni.").color(GRAY)).wrap());
    ui.add_space(6.0);
    let mut remove = None;
    if rules.is_empty() {
        ui.label(RichText::new("Nessun prefisso impostato: si aggiunge con «Prefisso».").color(GRAY));
        ui.add_space(2.0);
    }
    if !rules.is_empty() {
        egui::Grid::new("scale_rules").num_columns(6).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
            widgets::heads(ui, &["Prefisso", "Cifre articolo", "Cifre da saltare", "Valore", "Decimali", ""]);
            for (i, r) in rules.iter_mut().enumerate() {
                ui.add_sized([40.0, 20.0], egui::TextEdit::singleline(&mut r.prefix));
                ui.add(egui::DragValue::new(&mut r.item_digits).range(4..=6));
                ui.add(egui::DragValue::new(&mut r.skip_digits).range(0..=1));
                egui::ComboBox::from_id_salt(("scale_v", i)).selected_text(r.value.label()).show_ui(ui, |ui| {
                    for v in ScaleValue::ALL {
                        if ui.selectable_value(&mut r.value, v, v.label()).changed() {
                            r.decimals = match v {
                                ScaleValue::Weight => 3,
                                ScaleValue::Price => 2,
                                ScaleValue::Count => 0,
                            };
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut r.decimals).range(0..=4));
                    match r.problem() {
                        Some(p) => {
                            ui.label(RichText::new(super::theme::icon::WARNING).color(RED)).on_hover_text(p);
                        }
                        None => {
                            let example = format!("{}{}{}{}", r.prefix.trim(), "1".repeat(r.item_digits as usize), "0".repeat(r.skip_digits as usize), "9".repeat(r.value_digits()));
                            ui.label(RichText::new(format!("es. {}+controllo", example)).small().color(GRAY));
                        }
                    }
                });
                if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    }
    if let Some(i) = remove {
        rules.remove(i);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.set_min_height(super::theme::BUTTON);
        if super::theme::button(ui, super::theme::icon::PLUS, "Prefisso").clicked() {
            let used: Vec<String> = st.scales.now().iter().map(|r| r.prefix.trim().to_string()).collect();
            let prefix = (20..=29).map(|n| n.to_string()).find(|p| !used.contains(p)).unwrap_or_default();
            st.scales.now().push(ScaleRule { prefix, ..Default::default() });
        }
        if super::theme::primary(ui, super::theme::icon::FLOPPY_DISK, "Salva le etichette").clicked() {
            save_scales(cx, &mut st.scales);
        }
        st.scales.status(ui);
    });
    ui.add_space(6.0);
    theme::rule(ui);
    ui.add_space(6.0);
    st.gs1_sep.edit(gen, || cx.store.gs1_separator().unwrap_or_default());
    ui.horizontal(|ui| {
        ui.label("Separatore GS1-128 del lettore");
        ui.add_sized([30.0, 20.0], egui::TextEdit::singleline(st.gs1_sep.now()).char_limit(1))
            .on_hover_text("I lettori che funzionano come una tastiera non possono mandare il separatore GS: si impostano per mandare un carattere stampabile al suo posto (es. | ~ #) e lo si indica qui. Vuoto se il lettore non lo usa.");
        if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() {
            save_separator(cx, &mut st.gs1_sep);
        }
        st.gs1_sep.status(ui);
    });
}

fn save_scales(cx: &mut Ctx, d: &mut Edited<Vec<openfatt_core::scan::ScaleRule>>) -> bool {
    let Some((_, rules)) = d.both() else { return true };
    let ok = cx.msgs.check(cx.store.set_scale_rules(rules), "Etichette delle bilance salvate").is_some();
    if ok {
        d.close();
    }
    ok
}

fn save_separator(cx: &mut Ctx, d: &mut Edited<String>) -> bool {
    let Some((_, sep)) = d.both() else { return true };
    let ok = cx.msgs.check(cx.store.set_gs1_separator(sep), "Separatore salvato").is_some();
    if ok {
        d.close();
    }
    ok
}

/// Anagrafica dei vettori: dati per DDT e fattura accompagnatoria, pagina di tracciamento.
fn carriers(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let mut remove = None;
    let mut add = false;
    theme::card(ui, "Vettori e corrieri", |_| {}, |ui| {
        let list = st.carriers.edit(cx.store.generation(), || cx.store.carriers().unwrap_or_default());
        ui.add(egui::Label::new(RichText::new("Si scelgono nei dati di trasporto. Con la partita IVA il vettore va anche nella fattura elettronica accompagnatoria (DatiAnagraficiVettore). Nell'indirizzo di tracciamento si scrive {n} al posto del numero di spedizione: lo si copia dalla pagina di tracciamento del corriere, provando con un numero vero.").color(GRAY)).wrap());
        ui.add_space(8.0);
        if list.is_empty() {
            ui.label(RichText::new("Nessun vettore: si aggiunge con «Vettore».").color(GRAY));
        } else {
            // l'indirizzo della pagina di tracciamento prende lo spazio che resta
            let url = (ui.available_width() - 700.0).clamp(220.0, 460.0);
            egui::Grid::new("carriers").num_columns(6).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
                widgets::heads(ui, &["Nome", "Partita IVA", "Codice fiscale", "Albo / note", "Indirizzo di tracciamento", ""]);
                for (i, c) in list.iter_mut().enumerate() {
                    widgets::sized(ui, egui::TextEdit::singleline(&mut c.name), 180.0);
                    widgets::sized(ui, egui::TextEdit::singleline(&mut c.vat_number), 120.0);
                    widgets::sized(ui, egui::TextEdit::singleline(&mut c.tax_code), 140.0);
                    widgets::sized(ui, egui::TextEdit::singleline(&mut c.notes), 130.0);
                    ui.horizontal(|ui| {
                        widgets::sized(ui, egui::TextEdit::singleline(&mut c.tracking_url).hint_text("https://.../traccia?numero={n}"), url);
                        if let Some(p) = c.tracking_url_problem() {
                            ui.label(RichText::new(icon::WARNING).color(widgets::ORANGE)).on_hover_text(p);
                        }
                    });
                    if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            add = theme::button(ui, icon::PLUS, "Vettore").clicked();
            if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() {
                save_carriers(cx, &mut st.carriers);
            }
            st.carriers.status(ui);
        });
    });
    if add {
        st.carriers.now().push(openfatt_core::model::Carrier::default());
    } else if let Some(i) = remove {
        st.carriers.now().remove(i);
    }
}

fn save_carriers(cx: &mut Ctx, d: &mut Edited<Vec<openfatt_core::model::Carrier>>) -> bool {
    let Some((_, list)) = d.both() else { return true };
    let ok = cx.msgs.check(cx.store.set_carriers(list), "Vettori salvati").is_some();
    if ok {
        d.close();
    }
    ok
}

fn company(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let c = st.company.edit(cx.store.generation(), || cx.store.company().unwrap_or_default());
    // due coppie nome-campo per riga, una se la finestra è stretta; i campi di sinistra lasciano
    // a quelli di destra (il più largo è IBAN e BIC) il posto che serve
    let inside = ui.available_width() - 24.0;
    let two = inside >= 960.0;
    let wide = if two { (inside - 2.0 * NAMES - 30.0 - 384.0).clamp(230.0, 330.0) } else { (inside - NAMES - 20.0).clamp(230.0, 330.0) };
    let grid = |id: &str| egui::Grid::new(id).num_columns(if two { 4 } else { 2 }).spacing([10.0, 6.0]);
    let name = |ui: &mut egui::Ui, text: &str| theme::field_name(ui, NAMES, text);
    let half = |ui: &mut egui::Ui| {
        if !two {
            ui.end_row();
        }
    };
    theme::card(ui, "Dati fiscali", |_| {}, |ui| {
        grid("company").show(ui, |ui| {
            name(ui, "Ragione sociale");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.name).hint_text("vuoto per ditta individuale"), wide);
            half(ui);
            name(ui, "Titolo");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.title).hint_text("Dott., Ing."), 90.0);
            ui.end_row();
            name(ui, "Nome");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.first_name), 220.0);
            half(ui);
            name(ui, "Cognome");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.last_name), 220.0);
            ui.end_row();
            name(ui, "Partita IVA");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.vat_country), 32.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.vat_number), 150.0);
            });
            half(ui);
            name(ui, "Codice fiscale");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.tax_code), 220.0);
            ui.end_row();
            name(ui, "Regime fiscale");
            widgets::code_combo(ui, "rf", &mut c.regime_fiscale, codes::REGIME_FISCALE, wide + 8.0, false);
            half(ui);
            name(ui, "Capitale sociale");
            let mut cap = c.share_capital.unwrap_or_default();
            if widgets::money_field(ui, "cap", &mut cap, 120.0, 2) {
                c.share_capital = if cap.is_zero() { None } else { Some(cap) };
            }
            ui.end_row();
            name(ui, "REA ufficio / numero");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.rea_office).char_limit(2), 38.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.rea_number), 120.0);
            });
            half(ui);
            name(ui, "Soci");
            ui.horizontal(|ui| {
                let shown = match c.sole_shareholder.as_str() {
                    "SU" => "Socio unico",
                    "SM" => "Più soci",
                    _ => "-",
                };
                egui::ComboBox::from_id_salt("socio").width(112.0).selected_text(shown).show_ui(ui, |ui| {
                    ui.selectable_value(&mut c.sole_shareholder, String::new(), "-");
                    ui.selectable_value(&mut c.sole_shareholder, "SU".to_string(), "Socio unico");
                    ui.selectable_value(&mut c.sole_shareholder, "SM".to_string(), "Più soci");
                });
                ui.add_space(8.0);
                ui.checkbox(&mut c.in_liquidation, "In liquidazione");
            });
            ui.end_row();
        });
    });
    ui.add_space(8.0);
    theme::card(ui, "Sede e recapiti", |_| {}, |ui| {
        grid("company_site").show(ui, |ui| {
            name(ui, "Indirizzo sede");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.address), wide);
            half(ui);
            name(ui, "N. civico");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.civic), 90.0);
            ui.end_row();
            name(ui, "CAP / Comune");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.zip), 64.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.city), wide - 8.0 - 64.0 - ui.spacing().item_spacing.x);
            });
            half(ui);
            name(ui, "Provincia / Nazione");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.province).char_limit(2), 38.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.country).char_limit(2), 38.0);
            });
            ui.end_row();
            name(ui, "Telefono");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.phone), 180.0);
            half(ui);
            name(ui, "Email");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.email), 270.0);
            ui.end_row();
            name(ui, "PEC aziendale");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.pec), wide);
            half(ui);
            name(ui, "Sito web");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.website), 270.0);
            ui.end_row();
        });
    });
    ui.add_space(8.0);
    theme::card(ui, "Banca, albo professionale e stampe", |_| {}, |ui| {
        grid("company_more").show(ui, |ui| {
            name(ui, "Banca");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.bank_name), wide);
            half(ui);
            name(ui, "IBAN / BIC");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.iban), 250.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.bic), 104.0);
            });
            ui.end_row();
            name(ui, "Albo professionale");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.albo), wide);
            half(ui);
            name(ui, "Prov. / n. iscrizione");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.albo_province).char_limit(2), 38.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.albo_number), 120.0);
            });
            ui.end_row();
            name(ui, "Trasmittente (se diverso)");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.transmitter_country), 32.0);
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.transmitter_code).hint_text("CF/P.IVA intermediario"), 180.0);
            });
            half(ui);
            name(ui, "Piè di pagina in stampa");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.invoice_footer), if two { 366.0 } else { wide });
            ui.end_row();
        });
    });
    let mut warn = openfatt_store::company_problems(c);
    if c.display_name().is_empty() {
        warn.insert(0, "Indicare la ragione sociale, oppure nome e cognome".into());
    }
    ui.add_space(4.0);
    for w in warn {
        ui.label(RichText::new(format!("{}  {}", icon::WARNING, w)).color(RED));
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if theme::primary(ui, icon::FLOPPY_DISK, "Salva dati azienda").clicked() {
            save_company(cx, &mut st.company);
        }
        st.company.status(ui);
    });
}

fn save_company(cx: &mut Ctx, d: &mut Edited<Company>) -> bool {
    let Some((_, c)) = d.both() else { return true };
    let ok = cx.msgs.check(cx.store.set_company(&tidy_company(c)), "Dati azienda salvati").is_some();
    if ok {
        d.close();
    }
    ok
}

/// Senza spazi dimenticati e con le sigle in maiuscolo, come le vuole la fattura elettronica.
fn tidy_company(c: &Company) -> Company {
    let mut c = c.clone();
    for s in [
        &mut c.name,
        &mut c.title,
        &mut c.first_name,
        &mut c.last_name,
        &mut c.address,
        &mut c.civic,
        &mut c.zip,
        &mut c.city,
        &mut c.phone,
        &mut c.email,
        &mut c.pec,
        &mut c.website,
        &mut c.rea_number,
        &mut c.albo,
        &mut c.albo_number,
        &mut c.bank_name,
        &mut c.transmitter_code,
        &mut c.invoice_footer,
    ] {
        *s = s.trim().to_string();
    }
    for s in [&mut c.vat_country, &mut c.tax_code, &mut c.province, &mut c.country, &mut c.rea_office, &mut c.albo_province, &mut c.transmitter_country, &mut c.iban, &mut c.bic] {
        *s = s.split_whitespace().collect::<String>().to_uppercase();
    }
    c.vat_number = fiscal::tidy_vat(&c.vat_number);
    for s in [&mut c.vat_country, &mut c.country] {
        if s.is_empty() {
            *s = "IT".into();
        }
    }
    c
}

fn pec(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    theme::card(ui, "Casella PEC e Sistema di Interscambio", |_| {}, |ui| {
        let c = st.pec.edit(cx.store.generation(), || services::pec_config(cx.store));
        ui.label("Il canale PEC è gratuito e disponibile a chiunque: le fatture vengono inviate dalla casella PEC dell'azienda all'indirizzo del Sistema di Interscambio; ricevute di consegna, scarti e fatture dei fornitori arrivano nella stessa casella.");
        ui.label(RichText::new("Per ricevere le fatture passive via PEC, registrare l'indirizzo PEC nel servizio «Registrazione indirizzo telematico» del portale Fatture e Corrispettivi, oppure comunicarlo ai fornitori.").color(GRAY));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::muted("Gestore:"));
            for (name, smtp, sp, imap, ip) in openfatt_pec::provider_presets() {
                if ui.small_button(name).clicked() {
                    c.smtp_host = smtp.into();
                    c.smtp_port = sp;
                    c.imap_host = imap.into();
                    c.imap_port = ip;
                    c.smtp_tls = TlsMode::Implicit;
                }
            }
        });
        ui.add_space(4.0);
        let two = ui.available_width() >= 810.0;
        let name = |ui: &mut egui::Ui, text: &str| theme::field_name(ui, NAMES, text);
        let half = |ui: &mut egui::Ui| {
            if !two {
                ui.end_row();
            }
        };
        let port = |ui: &mut egui::Ui, id: &str, value: &mut u16, usual: u16| {
            let mut p = Decimal::from(*value);
            if ui.allocate_ui(egui::vec2(58.0, 21.0), |ui| widgets::dec_field(ui, id, &mut p, 58.0, 0)).inner {
                *value = rust_decimal::prelude::ToPrimitive::to_u16(&p).unwrap_or(usual);
            }
        };
        egui::Grid::new("pec").num_columns(if two { 4 } else { 2 }).spacing([10.0, 6.0]).show(ui, |ui| {
            name(ui, "Indirizzo PEC");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.address), 270.0);
            half(ui);
            name(ui, "Utente (se diverso)");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.username), 220.0);
            ui.end_row();
            name(ui, "Password");
            widgets::sized(ui, egui::TextEdit::singleline(&mut st.pec_password).password(true).hint_text(if config::load_password(&c.address).is_some() { "memorizzata" } else { "non memorizzata" }), 270.0);
            half(ui);
            name(ui, "Sicurezza");
            ui.horizontal(|ui| {
                theme::choice(ui, &mut c.smtp_tls, TlsMode::Implicit, "SSL/TLS");
                theme::choice(ui, &mut c.smtp_tls, TlsMode::StartTls, "STARTTLS");
            });
            ui.end_row();
            name(ui, "Server SMTP / porta");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.smtp_host), 206.0);
                port(ui, "smtp_port", &mut c.smtp_port, 465);
            });
            half(ui);
            name(ui, "Cartella");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.imap_folder), 140.0);
            ui.end_row();
            name(ui, "Server IMAP / porta");
            ui.horizontal(|ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut c.imap_host), 206.0);
                port(ui, "imap_port", &mut c.imap_port, 993);
            });
            half(ui);
            name(ui, "Giorni da rileggere");
            let mut d = Decimal::from(c.fetch_days);
            if widgets::dec_field(ui, "fetch_days", &mut d, 58.0, 0) {
                c.fetch_days = rust_decimal::prelude::ToPrimitive::to_u32(&d).unwrap_or(30).max(1);
            }
            ui.end_row();
            name(ui, "Indirizzo SdI");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.sdi_address), 270.0);
            ui.end_row();
        });
        ui.label(RichText::new("Il primo invio va a sdi01@pec.fatturapa.it; lo SdI risponde da un indirizzo dedicato che il programma memorizza da solo.").color(GRAY));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let c = st.pec.now();
            let save = theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked();
            if theme::button(ui, icon::PLUGS_CONNECTED, "Prova connessione").clicked() {
                // con la password salvata solo verso i server con cui è stata salvata
                let pw = if st.pec_password.is_empty() { config::pec_password(c).unwrap_or_default() } else { st.pec_password.clone() };
                if pw.is_empty() {
                    cx.msgs.warn("Inserire la password");
                } else {
                    cx.nav.push(Nav::PecTest(c.clone(), pw));
                }
            }
            if theme::button(ui, icon::TRASH, "Dimentica password").clicked() {
                config::delete_password(&c.address);
                cx.msgs.ok("Password rimossa");
            }
            if save {
                save_pec(cx, st);
            }
            if st.dirty(Tab::Pec) && !st.pec.dirty() {
                ui.label(RichText::new(format!("{}  Password scritta e non salvata", icon::WARNING_CIRCLE)).color(widgets::ORANGE));
            }
            st.pec.status(ui);
        });
    });
}

fn save_pec(cx: &mut Ctx, st: &mut State) -> bool {
    let Some((before, now)) = st.pec.both() else { return true };
    let mut c = now.clone();
    for s in [&mut c.address, &mut c.username, &mut c.smtp_host, &mut c.imap_host, &mut c.imap_folder, &mut c.sdi_address] {
        *s = s.trim().to_string();
    }
    if now.sdi_address == before.sdi_address {
        // l'indirizzo assegnato dallo SdI lo aggiorna il programma leggendo la posta: se qui non
        // è stato toccato vale quello in archivio, che può essere arrivato nel frattempo
        c.sdi_address = services::pec_config(cx.store).sdi_address;
    }
    if cx.msgs.check(cx.store.set_setting("pec", &c), "Impostazioni PEC salvate").is_none() {
        return false;
    }
    if !st.pec_password.is_empty() {
        match config::save_pec_password(&c, &st.pec_password) {
            Ok(_) => cx.msgs.ok("Password memorizzata nel Gestore credenziali di Windows"),
            Err(e) => cx.msgs.err(format!("Password non memorizzata: {}", e)),
        }
        st.pec_password.clear();
    }
    st.pec.close();
    true
}

/// Stato di un'aliquota o di una modalità di pagamento nell'elenco.
fn active_pill(ui: &mut egui::Ui, active: bool, yes: &str, no: &str) {
    if active {
        theme::pill(ui, yes, theme::Tone::Positive);
    } else {
        theme::pill(ui, no, theme::Tone::Neutral);
    }
}

fn vat(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let list = cx.store.vat_codes().unwrap_or_default();
    if let Some(v) = &mut st.vat_edit {
        let mut close = false;
        crate::ui::theme::window("Aliquota IVA").show(ui.ctx(), |ui| {
            egui::Grid::new("vat_e").num_columns(2).show(ui, |ui| {
                ui.label("Codice");
                ui.text_edit_singleline(&mut v.code);
                ui.end_row();
                ui.label("Descrizione");
                ui.text_edit_singleline(&mut v.description);
                ui.end_row();
                ui.label("Aliquota %");
                widgets::dec_field(ui, "vat_rate", &mut v.rate, 70.0, 2);
                ui.end_row();
                ui.label("Natura (se 0%)");
                let mut n = v.natura.clone().unwrap_or_default();
                if widgets::code_combo(ui, "vat_nat", &mut n, codes::NATURA, 360.0, true) {
                    v.natura = if n.is_empty() { None } else { Some(n) };
                }
                ui.end_row();
                ui.label("Riferimento normativo");
                widgets::sized(ui, egui::TextEdit::singleline(&mut v.legal_ref), 360.0);
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut v.active, "Attiva");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut v.split_payment, "Scissione dei pagamenti (fatture alla Pubblica Amministrazione)");
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() && cx.msgs.check(cx.store.save_vat_code(v), "Aliquota salvata").is_some() {
                    close = true;
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            st.vat_edit = None;
        }
    }
    // Modifica ed Elimina stanno nelle righe: l'elenco li raccoglie e si eseguono dopo
    let action = std::cell::RefCell::new(None);
    let gray = |ui: &egui::Ui, on: bool| if on { ui.visuals().text_color() } else { GRAY };
    let mut cols = vec![
        Col::text("code", "Codice", 70.0, |v: &VatCode| v.code.clone()),
        Col::text("descr", "Descrizione", 270.0, |v: &VatCode| v.description.clone()),
        Col::new("rate", "Aliquota", 80.0, |v: &VatCode| Val::Text(format!("{}%{}", openfatt_core::money::fmt_it_trim(v.rate, 0, 2), if v.split_payment { " sp" } else { "" }))).right(),
        Col::text("natura", "Natura", 70.0, |v: &VatCode| v.natura.clone().unwrap_or_default()),
        Col::text("ref", "Riferimento normativo", 360.0, |v: &VatCode| v.legal_ref.clone()),
    ];
    // quelle disattivate restano per i documenti vecchi: si leggono in grigio
    for c in &mut cols {
        let (value, right) = (std::mem::replace(&mut c.value, Box::new(|_| Val::Text(String::new()))), c.right);
        let value = std::rc::Rc::new(value);
        let shown = value.clone();
        let tip = if c.id == "rate" { "Scissione dei pagamenti" } else { "" };
        c.value = Box::new(move |v| value(v));
        c.render = Some(Box::new(move |ui, v| {
            let text = RichText::new(shown(v).text()).color(gray(ui, v.active));
            if right {
                super::grid::right_cell(ui, |ui| {
                    let r = ui.label(text);
                    if v.split_payment {
                        r.on_hover_text(tip);
                    }
                });
            } else {
                ui.add(egui::Label::new(text).truncate());
            }
        }));
    }
    cols.push(Col::text("active", "Stato", 90.0, |v: &VatCode| if v.active { "Attiva".into() } else { "Non attiva".into() }).render(|ui, v| active_pill(ui, v.active, "Attiva", "Non attiva")));
    cols.push(Col::text("actions", "", 74.0, |_: &VatCode| String::new()).render(|ui, v| {
        if theme::row_button(ui, icon::PENCIL_SIMPLE, "Modifica").clicked() {
            *action.borrow_mut() = Some(RowAction::Edit(v.clone()));
        }
        if theme::row_button(ui, icon::TRASH, "Elimina l'aliquota (se nessun articolo o cliente la usa)").clicked() {
            *action.borrow_mut() = Some(RowAction::Delete(v.clone()));
        }
    }));
    let mut new = false;
    let opened = theme::card(ui, "Aliquote IVA", |ui| new = theme::primary(ui, icon::PLUS, "Nuova aliquota").clicked(), |ui| {
        let h = ui.available_height() - 24.0;
        st.lists.vat.show(ui, cx.store, &cols, &list, |v| v.id, h, false, 26.0).opened
    });
    drop(cols);
    if new {
        st.vat_edit = Some(VatCode { active: true, ..Default::default() });
    }
    if let Some(v) = opened.and_then(|id| list.iter().find(|v| v.id == id)) {
        st.vat_edit = Some(v.clone());
    }
    let mut ask = None;
    match action.into_inner() {
        Some(RowAction::Edit(v)) => st.vat_edit = Some(v),
        Some(RowAction::Delete(v)) => ask = Some((v.id, format!("Eliminare l'aliquota «{} {}»? I documenti già fatti non cambiano.", v.code, v.description))),
        None => {}
    }
    if let Some(id) = widgets::ask_first(ui.ctx(), "Elimina aliquota", ask) {
        cx.msgs.check(cx.store.delete_vat_code(id), "Aliquota eliminata");
    }
}

fn payments(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let list = cx.store.payment_methods().unwrap_or_default();
    if let Some(p) = &mut st.pay_edit {
        let mut close = false;
        crate::ui::theme::window("Modalità di pagamento").default_width(560.0).show(ui.ctx(), |ui| {
            egui::Grid::new("pay_e").num_columns(2).show(ui, |ui| {
                ui.label("Nome");
                widgets::sized(ui, egui::TextEdit::singleline(&mut p.name), 260.0);
                ui.end_row();
                ui.label("Modalità FatturaPA");
                widgets::code_combo(ui, "pay_mp", &mut p.mp_code, codes::MODALITA_PAGAMENTO, 260.0, false);
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut p.show_iban, "Indica l'IBAN aziendale in fattura");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut p.active, "Attiva");
                ui.end_row();
            });
            ui.label(RichText::new("Rate").strong());
            let mut remove = None;
            for (i, it) in p.installments.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("{}.", i + 1));
                    let mut days = Decimal::from(it.days);
                    if widgets::dec_field(ui, ("days", i), &mut days, 50.0, 0) {
                        it.days = rust_decimal::prelude::ToPrimitive::to_u32(&days).unwrap_or(0);
                    }
                    ui.label("giorni");
                    ui.checkbox(&mut it.end_of_month, "fine mese");
                    ui.label("+");
                    let mut extra = Decimal::from(it.extra_days);
                    if widgets::dec_field(ui, ("extra", i), &mut extra, 40.0, 0) {
                        it.extra_days = rust_decimal::prelude::ToPrimitive::to_u32(&extra).unwrap_or(0);
                    }
                    ui.label("gg  quota %");
                    widgets::dec_field(ui, ("pct", i), &mut it.percent, 60.0, 2);
                    if theme::row_button(ui, icon::TRASH, "Elimina").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                p.installments.remove(i);
            }
            ui.horizontal(|ui| {
                if super::theme::button(ui, super::theme::icon::PLUS, "Rata").clicked() {
                    p.installments.push(Installment { days: 30 * (p.installments.len() as u32 + 1), end_of_month: false, extra_days: 0, percent: Decimal::ZERO });
                }
                if super::theme::button(ui, "", "Ripartisci in parti uguali").clicked() && !p.installments.is_empty() {
                    let n = Decimal::from(p.installments.len());
                    let each = openfatt_core::money::round2(Decimal::ONE_HUNDRED / n);
                    let len = p.installments.len();
                    for (i, it) in p.installments.iter_mut().enumerate() {
                        it.percent = if i + 1 == len { Decimal::ONE_HUNDRED - each * Decimal::from(len - 1) } else { each };
                    }
                }
            });
            let total: Decimal = p.installments.iter().map(|i| i.percent).sum();
            if p.installments.is_empty() || total == Decimal::ONE_HUNDRED {
                ui.label(RichText::new(openfatt_core::calc::describe_installments(p)).color(GRAY));
            } else {
                ui.label(RichText::new(format!("{}  Le quote sommano a {}%: devono fare 100%", icon::WARNING, openfatt_core::money::fmt_it_trim(total, 0, 2))).color(RED));
            }
            ui.horizontal(|ui| {
                if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() && cx.msgs.check(cx.store.save_payment_method(p), "Pagamento salvato").is_some() {
                    close = true;
                }
                if theme::button(ui, icon::X, "Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            st.pay_edit = None;
        }
    }
    let action = std::cell::RefCell::new(None);
    let cols = vec![
        Col::text("name", "Nome", 260.0, |p: &PaymentMethod| p.name.clone()),
        Col::text("mode", "Modalità FatturaPA", 260.0, |p: &PaymentMethod| format!("{} {}", p.mp_code, codes::describe(codes::MODALITA_PAGAMENTO, &p.mp_code))),
        Col::text("rates", "Rate", 220.0, openfatt_core::calc::describe_installments),
        Col::text("active", "Stato", 90.0, |p: &PaymentMethod| if p.active { "Attiva".into() } else { "Non attiva".into() }).render(|ui, p| active_pill(ui, p.active, "Attiva", "Non attiva")),
        Col::text("actions", "", 74.0, |_: &PaymentMethod| String::new()).render(|ui, p| {
            if theme::row_button(ui, icon::PENCIL_SIMPLE, "Modifica").clicked() {
                *action.borrow_mut() = Some(RowAction::Edit(p.clone()));
            }
            if theme::row_button(ui, icon::TRASH, "Elimina la modalità di pagamento").clicked() {
                *action.borrow_mut() = Some(RowAction::Delete(p.clone()));
            }
        }),
    ];
    let mut new = false;
    let opened = theme::card(ui, "Modalità di pagamento", |ui| new = theme::primary(ui, icon::PLUS, "Nuova modalità").clicked(), |ui| {
        let h = ui.available_height() - 24.0;
        st.lists.payments.show(ui, cx.store, &cols, &list, |p| p.id, h, false, 26.0).opened
    });
    drop(cols);
    if new {
        st.pay_edit = Some(PaymentMethod { mp_code: "MP05".into(), installments: vec![Installment::default()], show_iban: true, active: true, ..Default::default() });
    }
    if let Some(p) = opened.and_then(|id| list.iter().find(|p| p.id == id)) {
        st.pay_edit = Some(p.clone());
    }
    let mut ask = None;
    match action.into_inner() {
        Some(RowAction::Edit(p)) => st.pay_edit = Some(p),
        Some(RowAction::Delete(p)) => ask = Some((p.id, format!("Eliminare la modalità di pagamento «{}»?", p.name))),
        None => {}
    }
    if let Some(id) = widgets::ask_first(ui.ctx(), "Elimina modalità di pagamento", ask) {
        cx.msgs.check(cx.store.delete_payment_method(id), "Modalità di pagamento eliminata");
    }
}

fn fe(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let gen = cx.store.generation();
    theme::card(ui, "Contenuto del file", |_| {}, |ui| {
        let o = st.fe.edit(gen, || services::fe_options(cx.store));
        ui.checkbox(&mut o.attach_pdf, "Allega la copia PDF di cortesia alla fattura elettronica");
        ui.horizontal(|ui| {
            ui.label("Tipo codice articolo (CodiceTipo)");
            widgets::sized(ui, egui::TextEdit::singleline(&mut o.article_code_type).hint_text("INTERNO"), 120.0);
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() {
                save_fe(cx, &mut st.fe);
            }
            st.fe.status(ui);
        });
    });
    ui.add_space(8.0);
    let used = cx.store.peek_counter("fe_progressivo").unwrap_or(0);
    st.fe_counter.edit(gen, || used.to_string());
    theme::card(ui, "Progressivo di invio", |_| {}, |ui| {
        ui.label("L'ultimo progressivo usato determina il nome dei file, IT<id>_<progressivo>.xml. Si modifica solo se si proviene da un altro programma, per non riusare nomi già trasmessi.");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let counter = st.fe_counter.now();
            ui.label("Ultimo usato");
            widgets::sized(ui, egui::TextEdit::singleline(counter), 100.0);
            ui.label(RichText::new(format!("prossimo file: ..._{}.xml", openfatt_fatturapa::naming::progressive(counter.parse::<u64>().unwrap_or(0) + 1))).color(GRAY));
            if super::theme::button(ui, "", "Imposta").clicked() {
                match counter.trim().parse::<u64>() {
                    Ok(v) if v < used => st.fe_lower = Some(v),
                    Ok(v) => {
                        if cx.msgs.check(cx.store.set_counter("fe_progressivo", v), "Progressivo aggiornato").is_some() {
                            st.fe_counter.close();
                        }
                    }
                    Err(_) => cx.msgs.err("Numero non valido"),
                }
            }
        });
    });
    if let Some(v) = st.fe_lower {
        match widgets::confirm(ui.ctx(), "Progressivo più basso", &format!("L'ultimo progressivo usato è {}: tornando a {} i nuovi file possono avere il nome di fatture già trasmesse, e lo SdI li scarta come doppioni. Tornare indietro lo stesso?", used, v)) {
            Some(true) => {
                if cx.msgs.check(cx.store.set_counter("fe_progressivo", v), "Progressivo aggiornato").is_some() {
                    st.fe_counter.close();
                }
                st.fe_lower = None;
            }
            Some(false) => {
                st.fe_counter.close();
                st.fe_lower = None;
            }
            None => {}
        }
    }
}

fn save_fe(cx: &mut Ctx, d: &mut Edited<FeOptions>) -> bool {
    let Some((_, o)) = d.both() else { return true };
    let ok = cx.msgs.check(cx.store.set_setting("fe_options", o), "Opzioni salvate").is_some();
    if ok {
        d.close();
    }
    ok
}

fn sign(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    super::signature::settings_tab(ui, cx, super::signature::SignTab { cfg: &mut st.sign, certs: &mut st.certs, pfx_pw: &mut st.pfx_pw, show_all: &mut st.show_all_certs });
}

impl State {
    fn dirty(&self, tab: Tab) -> bool {
        match tab {
            Tab::Company => self.company.dirty(),
            Tab::Pec => self.pec.dirty() || !self.pec_password.is_empty(),
            Tab::Mail => self.mail.dirty(),
            Tab::Bank => self.bank.dirty(),
            Tab::Print => self.print.s.dirty(),
            Tab::Fe => self.fe.dirty(),
            Tab::Sign => self.sign.dirty(),
            Tab::Rt => self.rt.dirty(),
            Tab::Scanner => self.scales.dirty() || self.gs1_sep.dirty(),
            Tab::Carriers => self.carriers.dirty(),
            // aliquote e pagamenti si cambiano in una finestra loro; gli utenti si salvano subito
            Tab::Vat | Tab::Payments | Tab::Users => false,
        }
    }

    /// Le schede con modifiche non salvate, come si chiamano sullo schermo.
    pub fn unsaved(&self) -> Vec<&'static str> {
        TABS.into_iter().filter(|(t, ..)| self.dirty(*t)).map(|(.., n)| n).collect()
    }

    /// Salva tutte le schede modificate. Se una non si può salvare la mostra e si ferma.
    pub fn save_open(&mut self, cx: &mut Ctx) -> bool {
        for (tab, ..) in TABS {
            if !self.dirty(tab) {
                continue;
            }
            let ok = match tab {
                Tab::Company => save_company(cx, &mut self.company),
                Tab::Pec => save_pec(cx, self),
                Tab::Mail => self.mail.save(cx),
                Tab::Bank => super::bank::save_settings(cx, &mut self.bank),
                Tab::Print => super::print::save_settings(cx, &mut self.print.s),
                Tab::Fe => save_fe(cx, &mut self.fe),
                Tab::Sign => super::signature::save_settings(cx, &mut self.sign),
                Tab::Rt => super::counter::save_settings(cx, &mut self.rt),
                Tab::Scanner => save_scales(cx, &mut self.scales) && save_separator(cx, &mut self.gs1_sep),
                Tab::Carriers => save_carriers(cx, &mut self.carriers),
                Tab::Vat | Tab::Payments | Tab::Users => true,
            };
            if !ok {
                self.tab = tab;
                return false;
            }
        }
        true
    }

    /// Lascia perdere le modifiche non salvate.
    pub fn discard(&mut self) {
        *self = State { tab: self.tab, ..Default::default() };
    }

    /// Mostra la scheda con il nome breve indicato, senza toccare le modifiche in corso.
    pub fn open_tab(&mut self, name: &str) {
        if let Some((tab, ..)) = TABS.into_iter().find(|(_, short, _)| *short == name) {
            self.tab = tab;
            self.scan_focus = tab == Tab::Scanner;
        }
    }

    /// Le impostazioni aperte su una scheda (nome breve).
    #[cfg_attr(not(any(test, feature = "strumenti-prova")), allow(dead_code))]
    pub fn on_tab(name: &str) -> Self {
        let mut st = State::default();
        st.open_tab(name);
        st
    }

    /// I nomi brevi delle schede.
    #[cfg(test)]
    pub fn every_tab() -> impl Iterator<Item = &'static str> {
        TABS.into_iter().map(|(_, short, _)| short)
    }

    /// Telefono dell'azienda cambiato e non salvato (collaudi).
    #[cfg(test)]
    pub fn demo_edit(&mut self, store: &openfatt_store::Store, phone: &str) {
        self.company.edit(store.generation(), || store.company().unwrap_or_default()).phone = phone.into();
    }

    pub fn print_state(&mut self) -> &mut super::print::SettingsState {
        &mut self.print
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::headless;

    /// Prova del lettore: mostra cosa è arrivato, se c'era l'Invio, la cifra di controllo e
    /// l'articolo che ha quel codice.
    #[test]
    fn prova_del_lettore() {
        let store = openfatt_store::Store::open_in_memory().unwrap();
        store.save_product(&openfatt_core::model::Product { code: "COL01".into(), description: "Colla".into(), barcode: "8001234567897".into(), ..Default::default() }).unwrap();
        let mut st = State::on_tab("Lettore");
        let mut msgs = crate::ui::Msgs::default();
        let mut nav = Vec::new();
        let mut ui = headless::Headless::new();
        let mut draw = |x: &egui::Context| {
            egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &store, msgs: &mut msgs, nav: &mut nav }, &mut st));
        };
        ui.settle(&mut draw);
        assert!(ui.shows("Pronto: spara un codice"));
        ui.scan("8001234567897", &mut draw);
        assert!(ui.shows("Arrivati 13 caratteri e l'Invio finale"));
        assert!(ui.shows("EAN-13 con la cifra di controllo giusta"));
        assert!(ui.shows("È l'articolo COL01 Colla"));
        // un lettore che non manda l'Invio
        ui.type_text("ABC-123", &mut draw);
        assert!(ui.shows("senza Invio finale"));
    }

    /// Le impostazioni di un archivio dimostrativo, da disegnare e cliccare.
    struct Bench {
        store: openfatt_store::Store,
        st: State,
        msgs: crate::ui::Msgs,
        nav: Vec<Nav>,
        ui: headless::Headless,
    }

    impl Bench {
        fn new(tab: &str) -> Self {
            let store = openfatt_store::Store::open_in_memory().unwrap();
            crate::demo::populate(&store).unwrap();
            let mut b = Bench { store, st: State::on_tab(tab), msgs: Default::default(), nav: Vec::new(), ui: headless::Headless::new() };
            b.settle();
            b
        }

        fn draw(&mut self, act: impl FnOnce(&mut headless::Headless, &mut dyn FnMut(&egui::Context))) {
            let (store, st, msgs, nav) = (&self.store, &mut self.st, &mut self.msgs, &mut self.nav);
            act(&mut self.ui, &mut |x: &egui::Context| {
                egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store, msgs, nav }, st));
            });
        }

        fn settle(&mut self) {
            self.draw(|ui, d| ui.settle(d));
        }

        fn click(&mut self, text: &str) {
            self.draw(|ui, d| ui.click(text, d));
            self.settle();
        }

        /// Il pulsante con esattamente questa scritta.
        fn press(&mut self, text: &str) {
            self.draw(|ui, d| ui.click_on_top(text, d));
            self.settle();
        }

        fn save_all(&mut self) -> bool {
            self.st.save_open(&mut Ctx { store: &self.store, msgs: &mut self.msgs, nav: &mut self.nav })
        }
    }

    /// Le schede modificate si riconoscono, si annullano e si salvano tutte insieme; quelle non
    /// toccate seguono l'archivio.
    #[test]
    fn modifiche_segnalate_annullate_e_salvate() {
        let mut b = Bench::new("Azienda");
        assert!(b.st.unsaved().is_empty() && !b.ui.shows("Modifiche non salvate"));
        let city = b.store.company().unwrap().city;
        b.st.company.now().city = " Rovigo ".into();
        b.settle();
        assert_eq!(b.st.unsaved(), ["Azienda"]);
        assert!(b.ui.shows("Modifiche non salvate"));
        b.click("Annulla modifiche");
        assert!(b.st.unsaved().is_empty() && b.st.company.now().city == city);

        // un'altra postazione cambia il telefono: la scheda aperta e non toccata lo mostra
        let mut c = b.store.company().unwrap();
        c.phone = "0425 123456".into();
        b.store.set_company(&c).unwrap();
        b.settle();
        assert_eq!(b.st.company.now().phone, "0425 123456");

        b.st.company.now().city = " Rovigo ".into();
        b.st.company.now().country = " ".into();
        b.st.company.now().bic = " bcit it mm ".into();
        b.st.open_tab("Vettori");
        b.settle();
        b.st.carriers.now().push(openfatt_core::model::Carrier { name: "Corriere Prova".into(), ..Default::default() });
        b.st.open_tab("Fattura elettronica");
        b.settle();
        assert_eq!(b.st.unsaved(), ["Azienda", "Vettori"]);
        assert!(b.save_all());
        assert!(b.st.unsaved().is_empty());
        let c = b.store.company().unwrap();
        assert_eq!((c.city.as_str(), c.country.as_str(), c.bic.as_str(), c.phone.as_str()), ("Rovigo", "IT", "BCITITMM", "0425 123456"));
        assert!(b.store.carriers().unwrap().iter().any(|v| v.name == "Corriere Prova"));
    }

    /// Una scheda che non si può salvare si mostra, con le modifiche ancora lì.
    #[test]
    fn scheda_che_non_si_salva_resta_aperta() {
        let mut b = Bench::new("Azienda");
        b.st.company.now().city = "Rovigo".into();
        b.st.open_tab("Vettori");
        b.settle();
        b.store.save_user(&openfatt_store::User { username: "capo".into(), admin: true, ..Default::default() }, Some("una password lunga")).unwrap();
        assert!(!b.save_all());
        assert!(b.st.tab == Tab::Company && b.st.unsaved() == ["Azienda"] && b.st.company.now().city == "Rovigo");
        b.st.discard();
        assert!(b.st.unsaved().is_empty());
    }

    /// L'indirizzo che lo SdI assegna alla PEC lo scrive il programma leggendo la posta: chi
    /// salva una scheda aperta prima non lo cancella.
    #[test]
    fn indirizzo_dello_sdi_imparato_nel_frattempo() {
        let mut b = Bench::new("PEC");
        b.st.pec.now().address = " fatture@pec.example ".into();
        b.settle();
        let learned = PecConfig { sdi_address: "sdi07@pec.fatturapa.it".into(), ..services::pec_config(&b.store) };
        b.store.set_setting("pec", &learned).unwrap();
        b.settle();
        b.click("Salva");
        let c = services::pec_config(&b.store);
        assert_eq!((c.address.as_str(), c.sdi_address.as_str()), ("fatture@pec.example", "sdi07@pec.fatturapa.it"));
        // scritto a mano vale quello scritto
        b.settle();
        b.st.pec.now().sdi_address = "sdi01@pec.fatturapa.it".into();
        b.click("Salva");
        assert_eq!(services::pec_config(&b.store).sdi_address, "sdi01@pec.fatturapa.it");
        // una password scritta e non salvata conta come una modifica
        b.st.pec_password = "segreta".into();
        b.settle();
        assert!(b.st.unsaved() == ["PEC e Sistema di Interscambio"] && b.ui.shows("Password scritta e non salvata"));
    }

    /// Guardare un tipo di documento nelle stampe non è una modifica.
    #[test]
    fn guardare_le_stampe_non_e_una_modifica() {
        let mut b = Bench::new("Stampe");
        for k in [openfatt_core::model::DocKind::Quote, openfatt_core::model::DocKind::DeliveryNote] {
            b.st.print.kind = Some(k);
            b.settle();
        }
        assert!(b.st.unsaved().is_empty());
    }

    /// Abbassare il progressivo dei file farebbe riusare nomi già trasmessi: si chiede.
    #[test]
    fn progressivo_piu_basso_da_confermare() {
        let mut b = Bench::new("Fattura elettronica");
        b.store.set_counter("fe_progressivo", 40).unwrap();
        b.settle();
        assert_eq!(*b.st.fe_counter.now(), "40", "il numero segue l'archivio");
        *b.st.fe_counter.now() = "3".into();
        b.press("Imposta");
        assert!(b.ui.shows("Progressivo più basso"));
        assert_eq!(b.store.peek_counter("fe_progressivo").unwrap(), 40);
        b.click("Annulla");
        assert_eq!((b.store.peek_counter("fe_progressivo").unwrap(), b.st.fe_counter.now().as_str()), (40, "40"));
        *b.st.fe_counter.now() = "3".into();
        b.press("Imposta");
        b.click("  Conferma");
        assert_eq!(b.store.peek_counter("fe_progressivo").unwrap(), 3);
        // più alto: subito
        *b.st.fe_counter.now() = "50".into();
        b.press("Imposta");
        assert_eq!(b.store.peek_counter("fe_progressivo").unwrap(), 50);
    }

    /// Un'aliquota si elimina dopo la domanda, e non se la usa un articolo.
    #[test]
    fn aliquota_eliminata_solo_se_non_serve() {
        let mut b = Bench::new("Aliquote");
        let n = b.store.vat_codes().unwrap().len();
        // la prima dell'elenco è quella ordinaria, usata dagli articoli dimostrativi
        b.click(icon::TRASH);
        assert!(b.ui.shows("Elimina aliquota"));
        b.click("  Conferma");
        assert_eq!(b.store.vat_codes().unwrap().len(), n);
        assert!(b.msgs.list.iter().any(|m| m.kind == crate::ui::MsgKind::Err), "deve dire perché non si può");
        // una sola, disattivata e non usata
        for v in b.store.vat_codes().unwrap() {
            let _ = b.store.delete_vat_code(v.id);
        }
        let used = b.store.vat_codes().unwrap().len();
        assert!(used > 0 && used < n);
        b.store.save_vat_code(&VatCode { code: "0A".into(), description: "Da togliere".into(), rate: Decimal::TWO, ..Default::default() }).unwrap();
        b.settle();
        assert!(b.ui.shows("Da togliere"));
        b.press(icon::TRASH);
        b.click("  Conferma");
        assert_eq!(b.store.vat_codes().unwrap().len(), used);
    }

    /// Il collegamento del registratore cambiato da un'altra postazione non viene autorizzato qui
    /// solo perché si salva un'altra voce della scheda.
    #[test]
    fn registratore_cambiato_altrove_da_autorizzare() {
        use openfatt_pos::{template, Driver, RtConfig};
        let by_file = |dir: &str| RtConfig {
            driver: Driver::Template { templates: Default::default(), transport: template::Transport::File { path: dir.into(), response: String::new(), timeout_ms: 5000 } },
            ..Default::default()
        };
        let mut b = Bench::new("Registratore");
        let other = by_file("C:/cassa-altrove/comando.txt");
        b.store.set_setting("rt", &other).unwrap();
        b.settle();
        b.st.rt.now().courtesy_message = "Grazie".into();
        b.settle();
        assert_eq!(b.st.unsaved(), ["Registratore di cassa"]);
        assert!(b.save_all());
        assert!(crate::postazione::driver_needs_approval(&other.driver));
        assert!(crate::postazione::driver_approved(&other.driver).is_err(), "autorizzato senza averlo scelto qui");
        // scelto qui invece sì
        let here = by_file("C:/cassa-qui/comando.txt");
        b.settle();
        b.st.rt.now().driver = here.driver.clone();
        assert!(b.save_all());
        assert!(crate::postazione::driver_approved(&here.driver).is_ok());
    }

    /// Schede e pulsanti delle Impostazioni non si sovrappongono a nessuna larghezza
    /// (un cliente li vedeva uno sopra l'altro con la finestra più stretta).
    #[test]
    fn schede_leggibili_a_ogni_larghezza() {
        let store = openfatt_store::Store::open_in_memory().unwrap();
        for width in [1024.0_f32, 1100.0, 1280.0, 1366.0, 1440.0, 1600.0, 1920.0] {
            let mut st = State::default();
            let mut msgs = crate::ui::Msgs::default();
            let mut nav = Vec::new();
            let shown = headless::render(width, 800.0, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| show(ui, &mut Ctx { store: &store, msgs: &mut msgs, nav: &mut nav }, &mut st));
            });
            let o = headless::overlaps(&shown, 140.0, 1.0);
            assert!(o.is_empty(), "larghezza {}: testi sovrapposti {:?}", width, o);
            let b = headless::beyond(&shown, width);
            assert!(b.is_empty(), "larghezza {}: testi fuori dalla finestra {:?}", width, b);
        }
    }
}
