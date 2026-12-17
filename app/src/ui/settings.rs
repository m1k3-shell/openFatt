//! Impostazioni: azienda, PEC, aliquote, pagamenti, fattura elettronica.

use eframe::egui::{self, RichText};
use openfatt_core::codes;
use openfatt_core::fiscal;
use openfatt_core::model::{Company, Installment, PaymentMethod, VatCode};
use openfatt_pec::{PecConfig, TlsMode};
use rust_decimal::Decimal;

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

#[derive(Default)]
pub struct State {
    tab: Tab,
    users: super::users::State,
    company: Option<Company>,
    pec: Option<PecConfig>,
    pec_password: String,
    fe: Option<FeOptions>,
    fe_counter: Option<String>,
    vat_edit: Option<VatCode>,
    pay_edit: Option<PaymentMethod>,
    sign: Option<services::SignConfig>,
    certs: Option<Result<Vec<openfatt_sign::CertInfo>, String>>,
    pfx_pw: String,
    show_all_certs: bool,
    rt: Option<openfatt_pos::RtConfig>,
    mail: super::mail::SettingsState,
    bank: Option<openfatt_store::BankSettings>,
    print: super::print::SettingsState,
    carriers: Option<Vec<openfatt_core::model::Carrier>>,
    scales: Option<Vec<openfatt_core::scan::ScaleRule>>,
    gs1_sep: Option<String>,
    /// Prova del lettore: campo e ultimo codice arrivato con l'Invio.
    scan_test: String,
    scan_result: Option<String>,
    scan_focus: bool,
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    // comandi generali nella barra del titolo: sulla riga delle schede, a finestra stretta,
    // finivano sopra le ultime schede
    super::theme::title_row(ui, &[], "Impostazioni", None, |ui| {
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
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut st.tab, Tab::Company, "Azienda");
        ui.selectable_value(&mut st.tab, Tab::Pec, "PEC e Sistema di Interscambio");
        ui.selectable_value(&mut st.tab, Tab::Mail, "Email e solleciti");
        ui.selectable_value(&mut st.tab, Tab::Bank, "Banca e distinte");
        ui.selectable_value(&mut st.tab, Tab::Print, "Stampe");
        ui.selectable_value(&mut st.tab, Tab::Vat, "Aliquote IVA");
        ui.selectable_value(&mut st.tab, Tab::Payments, "Pagamenti");
        ui.selectable_value(&mut st.tab, Tab::Fe, "Fattura elettronica");
        ui.selectable_value(&mut st.tab, Tab::Sign, "Firma digitale");
        ui.selectable_value(&mut st.tab, Tab::Rt, "Registratore di cassa");
        if ui.selectable_value(&mut st.tab, Tab::Scanner, "Lettore e bilance").clicked() {
            st.scan_focus = true;
        }
        ui.selectable_value(&mut st.tab, Tab::Carriers, "Vettori");
        ui.selectable_value(&mut st.tab, Tab::Users, "Dati, utenti e postazioni");
    });
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match st.tab {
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
        Tab::Rt => {
            let cfg = st.rt.get_or_insert_with(|| super::counter::rt_config(cx.store));
            super::counter::settings_tab(ui, cx, cfg);
        }
        Tab::Scanner => {
            scanner_test(ui, cx, st);
            ui.add_space(14.0);
            scale_rules(ui, cx, st);
        }
    });
}

/// Lettore di codici a barre (pistola): come si collega e una prova che mostra esattamente
/// cosa arriva al programma.
fn scanner_test(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    use super::theme::icon;
    ui.label(RichText::new(format!("{}  Lettore di codici a barre (pistola)", icon::BARCODE)).strong());
    ui.add(egui::Label::new(RichText::new("Le pistole USB, senza fili o Bluetooth funzionano come una tastiera: si collegano al computer e non serve installare niente nel programma. Il lettore deve essere in modalità tastiera (USB HID, quella di fabbrica di quasi tutti i modelli) e mandare Invio dopo il codice. Si legge nei campi dei codici: scheda dell'articolo, ricerca dei prodotti, inventario, banco e righe dei documenti.").color(GRAY)).wrap());
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label("Prova il lettore");
        let r = ui.add(egui::TextEdit::singleline(&mut st.scan_test).desired_width(260.0).hint_text("clicca qui e spara un codice"));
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
        egui::Frame::new().fill(super::theme::SURFACE).corner_radius(6).inner_margin(8).show(ui, |ui| {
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
    let mut reload = false;
    let rules = st.scales.get_or_insert_with(|| cx.store.scale_rules().unwrap_or_default());
    ui.label(RichText::new("Etichette delle bilance e codici GS1-128").strong());
    ui.add(egui::Label::new(RichText::new("Le bilance stampano un EAN-13 che comincia con 20-29: codice dell'articolo e peso o prezzo. Per ogni prefisso usato si indica come sono disposte le cifre (vedi il manuale della bilancia). L'articolo si ritrova dal codice a barre registrato con la parte variabile a zero oppure dal codice articolo. I codici GS1-128 (GTIN con lotto, scadenza, seriale, quantità o peso) si leggono senza impostazioni.").small().color(GRAY)).wrap());
    let mut remove = None;
    egui::Grid::new("scale_rules").num_columns(6).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
        for h in ["Prefisso", "Cifre articolo", "Cifre da saltare", "Valore", "Decimali", ""] {
            ui.label(RichText::new(h).strong());
        }
        ui.end_row();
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
            if ui.small_button(super::theme::icon::TRASH).clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        rules.remove(i);
    }
    ui.horizontal(|ui| {
        if ui.button(format!("{}  Prefisso", super::theme::icon::PLUS)).clicked() {
            let used: Vec<String> = rules.iter().map(|r| r.prefix.trim().to_string()).collect();
            let prefix = (20..=29).map(|n| n.to_string()).find(|p| !used.contains(p)).unwrap_or_default();
            rules.push(ScaleRule { prefix, ..Default::default() });
        }
        if super::theme::primary(ui, super::theme::icon::CHECK, "Salva le etichette").clicked() && cx.msgs.check(cx.store.set_scale_rules(rules), "Etichette delle bilance salvate").is_some() {
            reload = true;
        }
    });
    if reload {
        st.scales = None;
    }
    ui.add_space(6.0);
    let sep = st.gs1_sep.get_or_insert_with(|| cx.store.gs1_separator().unwrap_or_default());
    let mut saved = false;
    ui.horizontal(|ui| {
        ui.label("Separatore GS1-128 del lettore");
        ui.add_sized([30.0, 20.0], egui::TextEdit::singleline(sep).char_limit(1))
            .on_hover_text("I lettori che funzionano come una tastiera non possono mandare il separatore GS: si impostano per mandare un carattere stampabile al suo posto (es. | ~ #) e lo si indica qui. Vuoto se il lettore non lo usa.");
        if ui.button("Salva").clicked() && cx.msgs.check(cx.store.set_gs1_separator(sep), "Separatore salvato").is_some() {
            saved = true;
        }
    });
    if saved {
        st.gs1_sep = None;
    }
}

/// Anagrafica dei vettori: dati per DDT e fattura accompagnatoria, pagina di tracciamento.
fn carriers(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let mut reload = false;
    let list = st.carriers.get_or_insert_with(|| cx.store.carriers().unwrap_or_default());
    ui.add(egui::Label::new(RichText::new("Vettori e corrieri da scegliere nei dati di trasporto. Con la partita IVA il vettore va anche nella fattura elettronica accompagnatoria (DatiAnagraficiVettore). Nell'indirizzo di tracciamento si scrive {n} al posto del numero di spedizione: lo si copia dalla pagina di tracciamento del corriere, provando con un numero vero.").color(super::widgets::GRAY)).wrap());
    ui.add_space(6.0);
    let mut remove = None;
    egui::Grid::new("carriers").num_columns(6).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
        for h in ["Nome", "Partita IVA", "Codice fiscale", "Albo / note", "Indirizzo di tracciamento", ""] {
            ui.label(RichText::new(h).strong());
        }
        ui.end_row();
        for (i, c) in list.iter_mut().enumerate() {
            ui.add_sized([170.0, 20.0], egui::TextEdit::singleline(&mut c.name));
            ui.add_sized([130.0, 20.0], egui::TextEdit::singleline(&mut c.vat_number));
            ui.add_sized([140.0, 20.0], egui::TextEdit::singleline(&mut c.tax_code));
            ui.add_sized([150.0, 20.0], egui::TextEdit::singleline(&mut c.notes));
            ui.horizontal(|ui| {
                ui.add_sized([360.0, 20.0], egui::TextEdit::singleline(&mut c.tracking_url).hint_text("https://.../traccia?numero={n}"));
                if let Some(p) = c.tracking_url_problem() {
                    ui.label(RichText::new(super::theme::icon::WARNING).color(super::widgets::ORANGE)).on_hover_text(p);
                }
            });
            if ui.small_button(super::theme::icon::TRASH).on_hover_text("Elimina").clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        list.remove(i);
    }
    ui.horizontal(|ui| {
        if ui.button(format!("{}  Vettore", super::theme::icon::PLUS)).clicked() {
            list.push(openfatt_core::model::Carrier::default());
        }
        if super::theme::primary(ui, super::theme::icon::CHECK, "Salva").clicked() && cx.msgs.check(cx.store.set_carriers(list), "Vettori salvati").is_some() {
            reload = true;
        }
    });
    if reload {
        st.carriers = None;
    }
}

fn company(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let c = st.company.get_or_insert_with(|| cx.store.company().unwrap_or_default());
    egui::Grid::new("company").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Ragione sociale");
        ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(320.0).hint_text("vuoto per ditta individuale"));
        ui.label("Titolo");
        ui.add(egui::TextEdit::singleline(&mut c.title).desired_width(80.0).hint_text("Dott., Ing."));
        ui.end_row();
        ui.label("Nome");
        ui.add(egui::TextEdit::singleline(&mut c.first_name).desired_width(200.0));
        ui.label("Cognome");
        ui.add(egui::TextEdit::singleline(&mut c.last_name).desired_width(200.0));
        ui.end_row();
        ui.label("Partita IVA");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.vat_country).desired_width(28.0));
            ui.add(egui::TextEdit::singleline(&mut c.vat_number).desired_width(140.0));
        });
        ui.label("Codice fiscale");
        ui.add(egui::TextEdit::singleline(&mut c.tax_code).desired_width(200.0));
        ui.end_row();
        ui.label("Regime fiscale");
        widgets::code_combo(ui, "rf", &mut c.regime_fiscale, codes::REGIME_FISCALE, 320.0, false);
        ui.label("");
        ui.label("");
        ui.end_row();
        ui.label("Indirizzo sede");
        ui.add(egui::TextEdit::singleline(&mut c.address).desired_width(320.0));
        ui.label("N. civico");
        ui.add(egui::TextEdit::singleline(&mut c.civic).desired_width(70.0));
        ui.end_row();
        ui.label("CAP / Comune");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.zip).desired_width(60.0));
            ui.add(egui::TextEdit::singleline(&mut c.city).desired_width(250.0));
        });
        ui.label("Provincia / Nazione");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.province).desired_width(36.0).char_limit(2));
            ui.add(egui::TextEdit::singleline(&mut c.country).desired_width(36.0).char_limit(2));
        });
        ui.end_row();
        ui.label("Telefono");
        ui.add(egui::TextEdit::singleline(&mut c.phone).desired_width(160.0));
        ui.label("Email");
        ui.add(egui::TextEdit::singleline(&mut c.email).desired_width(220.0));
        ui.end_row();
        ui.label("PEC aziendale");
        ui.add(egui::TextEdit::singleline(&mut c.pec).desired_width(220.0));
        ui.label("Sito web");
        ui.add(egui::TextEdit::singleline(&mut c.website).desired_width(220.0));
        ui.end_row();
        ui.label("REA ufficio / numero");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.rea_office).desired_width(36.0).char_limit(2));
            ui.add(egui::TextEdit::singleline(&mut c.rea_number).desired_width(120.0));
        });
        ui.label("Capitale sociale");
        let mut cap = c.share_capital.unwrap_or_default();
        if widgets::dec_field(ui, "cap", &mut cap, 120.0, 2) {
            c.share_capital = if cap.is_zero() { None } else { Some(cap) };
        }
        ui.end_row();
        ui.label("Soci");
        egui::ComboBox::from_id_salt("socio").selected_text(match c.sole_shareholder.as_str() {
            "SU" => "Socio unico",
            "SM" => "Più soci",
            _ => "-",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut c.sole_shareholder, String::new(), "-");
            ui.selectable_value(&mut c.sole_shareholder, "SU".to_string(), "Socio unico");
            ui.selectable_value(&mut c.sole_shareholder, "SM".to_string(), "Più soci");
        });
        ui.checkbox(&mut c.in_liquidation, "In liquidazione");
        ui.label("");
        ui.end_row();
        ui.label("Albo professionale");
        ui.add(egui::TextEdit::singleline(&mut c.albo).desired_width(220.0));
        ui.label("Prov. / n. iscrizione");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.albo_province).desired_width(36.0).char_limit(2));
            ui.add(egui::TextEdit::singleline(&mut c.albo_number).desired_width(120.0));
        });
        ui.end_row();
        ui.label("Banca");
        ui.add(egui::TextEdit::singleline(&mut c.bank_name).desired_width(220.0));
        ui.label("IBAN / BIC");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.iban).desired_width(250.0));
            ui.add(egui::TextEdit::singleline(&mut c.bic).desired_width(100.0));
        });
        ui.end_row();
        ui.label("Trasmittente (se diverso)");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.transmitter_country).desired_width(28.0));
            ui.add(egui::TextEdit::singleline(&mut c.transmitter_code).desired_width(170.0).hint_text("CF/P.IVA intermediario"));
        });
        ui.label("Piè di pagina in stampa");
        ui.add(egui::TextEdit::singleline(&mut c.invoice_footer).desired_width(260.0));
        ui.end_row();
    });
    let mut warn = Vec::new();
    if !c.vat_number.is_empty() && c.vat_country == "IT" && !fiscal::partita_iva_valida(&c.vat_number) {
        warn.push("Partita IVA non valida");
    }
    if !c.tax_code.is_empty() && !fiscal::codice_fiscale_valido(&c.tax_code) {
        warn.push("Codice fiscale non valido");
    }
    if !c.iban.is_empty() && !fiscal::iban_valido(&c.iban) {
        warn.push("IBAN non valido");
    }
    if c.display_name().is_empty() {
        warn.push("Indicare ragione sociale oppure nome e cognome");
    }
    for w in warn {
        ui.label(RichText::new(format!("\u{E4E0} {}", w)).color(RED));
    }
    ui.add_space(8.0);
    if ui.button("\u{E248} Salva dati azienda").clicked() {
        c.vat_number = c.vat_number.trim().replace(' ', "");
        c.tax_code = c.tax_code.trim().to_uppercase();
        c.province = c.province.trim().to_uppercase();
        c.rea_office = c.rea_office.trim().to_uppercase();
        c.iban = c.iban.replace(' ', "").to_uppercase();
        cx.msgs.check(cx.store.set_company(c), "Dati azienda salvati");
    }
}

fn pec(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let c = st.pec.get_or_insert_with(|| services::pec_config(cx.store));
    ui.label("Il canale PEC è gratuito e disponibile a chiunque: le fatture vengono inviate dalla casella PEC dell'azienda all'indirizzo del Sistema di Interscambio; ricevute di consegna, scarti e fatture dei fornitori arrivano nella stessa casella.");
    ui.label(RichText::new("Nota: per ricevere le fatture passive via PEC, registrare l'indirizzo PEC nel servizio 'Registrazione indirizzo telematico' del portale Fatture e Corrispettivi, oppure comunicarlo ai fornitori.").small().color(GRAY));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Gestore:");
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
    egui::Grid::new("pec").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Indirizzo PEC");
        ui.add(egui::TextEdit::singleline(&mut c.address).desired_width(260.0));
        ui.label("Utente (se diverso)");
        ui.add(egui::TextEdit::singleline(&mut c.username).desired_width(200.0));
        ui.end_row();
        ui.label("Server SMTP / porta");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.smtp_host).desired_width(200.0));
            let mut p = Decimal::from(c.smtp_port);
            if widgets::dec_field(ui, "smtp_port", &mut p, 50.0, 0) {
                c.smtp_port = rust_decimal::prelude::ToPrimitive::to_u16(&p).unwrap_or(465);
            }
        });
        ui.label("Sicurezza");
        ui.horizontal(|ui| {
            ui.radio_value(&mut c.smtp_tls, TlsMode::Implicit, "SSL/TLS");
            ui.radio_value(&mut c.smtp_tls, TlsMode::StartTls, "STARTTLS");
        });
        ui.end_row();
        ui.label("Server IMAP / porta");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.imap_host).desired_width(200.0));
            let mut p = Decimal::from(c.imap_port);
            if widgets::dec_field(ui, "imap_port", &mut p, 50.0, 0) {
                c.imap_port = rust_decimal::prelude::ToPrimitive::to_u16(&p).unwrap_or(993);
            }
        });
        ui.label("Cartella");
        ui.add(egui::TextEdit::singleline(&mut c.imap_folder).desired_width(120.0));
        ui.end_row();
        ui.label("Indirizzo SdI");
        ui.add(egui::TextEdit::singleline(&mut c.sdi_address).desired_width(260.0));
        ui.label("Giorni da rileggere");
        let mut d = Decimal::from(c.fetch_days);
        if widgets::dec_field(ui, "fetch_days", &mut d, 50.0, 0) {
            c.fetch_days = rust_decimal::prelude::ToPrimitive::to_u32(&d).unwrap_or(30).max(1);
        }
        ui.end_row();
        ui.label("Password");
        ui.add(egui::TextEdit::singleline(&mut st.pec_password).password(true).desired_width(200.0).hint_text(if config::load_password(&c.address).is_some() { "memorizzata" } else { "non memorizzata" }));
        ui.label("");
        ui.label("");
        ui.end_row();
    });
    ui.label(RichText::new("Il primo invio va a sdi01@pec.fatturapa.it; lo SdI risponde da un indirizzo dedicato che il programma memorizza automaticamente.").small().color(GRAY));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button("\u{E248} Salva").clicked() {
            if cx.msgs.check(cx.store.set_setting("pec", c), "Impostazioni PEC salvate").is_some() && !st.pec_password.is_empty() {
                match config::save_pec_password(c, &st.pec_password) {
                    Ok(_) => cx.msgs.ok("Password memorizzata nel Gestore credenziali di Windows"),
                    Err(e) => cx.msgs.err(format!("Password non memorizzata: {}", e)),
                }
                st.pec_password.clear();
            }
        }
        if ui.button("\u{EB56} Prova connessione").clicked() {
            // con la password salvata solo verso i server con cui è stata salvata
            let pw = if st.pec_password.is_empty() { config::pec_password(c).unwrap_or_default() } else { st.pec_password.clone() };
            if pw.is_empty() {
                cx.msgs.warn("Inserire la password");
            } else {
                cx.nav.push(Nav::PecTest(c.clone(), pw));
            }
        }
        if ui.button("Dimentica password").clicked() {
            config::delete_password(&c.address);
            cx.msgs.ok("Password rimossa");
        }
    });
}

fn vat(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let list = cx.store.vat_codes().unwrap_or_default();
    if let Some(v) = &mut st.vat_edit {
        let mut close = false;
        crate::ui::theme::window("Aliquota IVA").collapsible(false).show(ui.ctx(), |ui| {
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
                ui.add(egui::TextEdit::singleline(&mut v.legal_ref).desired_width(360.0));
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut v.active, "Attiva");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut v.split_payment, "Scissione dei pagamenti (fatture alla Pubblica Amministrazione)");
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if ui.button("Salva").clicked() && cx.msgs.check(cx.store.save_vat_code(v), "Aliquota salvata").is_some() {
                    close = true;
                }
                if ui.button("Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            st.vat_edit = None;
        }
    }
    if ui.button("\u{E3D4} Nuova aliquota").clicked() {
        st.vat_edit = Some(VatCode { active: true, ..Default::default() });
    }
    egui::Grid::new("vat_list").striped(true).num_columns(6).show(ui, |ui| {
        for h in ["Codice", "Descrizione", "Aliquota", "Natura", "Riferimento normativo", ""] {
            ui.strong(h);
        }
        ui.end_row();
        for v in list {
            ui.label(&v.code);
            ui.label(&v.description);
            ui.label(format!("{}%{}", openfatt_core::money::fmt_it_trim(v.rate, 0, 2), if v.split_payment { " sp" } else { "" }));
            ui.label(v.natura.clone().unwrap_or_default());
            ui.label(widgets::truncate(&v.legal_ref, 60));
            if ui.small_button("Modifica").clicked() {
                st.vat_edit = Some(v.clone());
            }
            ui.end_row();
        }
    });
}

fn payments(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let list = cx.store.payment_methods().unwrap_or_default();
    if let Some(p) = &mut st.pay_edit {
        let mut close = false;
        crate::ui::theme::window("Modalità di pagamento").collapsible(false).default_width(560.0).show(ui.ctx(), |ui| {
            egui::Grid::new("pay_e").num_columns(2).show(ui, |ui| {
                ui.label("Nome");
                ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(260.0));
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
                    if ui.small_button("\u{E4A6}").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                p.installments.remove(i);
            }
            ui.horizontal(|ui| {
                if ui.button("\u{E3D4} Rata").clicked() {
                    p.installments.push(Installment { days: 30 * (p.installments.len() as u32 + 1), end_of_month: false, extra_days: 0, percent: Decimal::ZERO });
                }
                if ui.button("Ripartisci in parti uguali").clicked() && !p.installments.is_empty() {
                    let n = Decimal::from(p.installments.len());
                    let each = openfatt_core::money::round2(Decimal::ONE_HUNDRED / n);
                    let len = p.installments.len();
                    for (i, it) in p.installments.iter_mut().enumerate() {
                        it.percent = if i + 1 == len { Decimal::ONE_HUNDRED - each * Decimal::from(len - 1) } else { each };
                    }
                }
            });
            ui.label(RichText::new(openfatt_core::calc::describe_installments(p)).color(GRAY));
            ui.horizontal(|ui| {
                if ui.button("Salva").clicked() && cx.msgs.check(cx.store.save_payment_method(p), "Pagamento salvato").is_some() {
                    close = true;
                }
                if ui.button("Annulla").clicked() {
                    close = true;
                }
            });
        });
        if close {
            st.pay_edit = None;
        }
    }
    if ui.button("\u{E3D4} Nuova modalità").clicked() {
        st.pay_edit = Some(PaymentMethod { mp_code: "MP05".into(), installments: vec![Installment::default()], show_iban: true, active: true, ..Default::default() });
    }
    egui::Grid::new("pay_list").striped(true).num_columns(5).show(ui, |ui| {
        for h in ["Nome", "Modalità", "Rate", "Attiva", ""] {
            ui.strong(h);
        }
        ui.end_row();
        for p in list {
            ui.label(&p.name);
            ui.label(format!("{} {}", p.mp_code, codes::describe(codes::MODALITA_PAGAMENTO, &p.mp_code)));
            ui.label(openfatt_core::calc::describe_installments(&p));
            ui.label(if p.active { "sì" } else { "no" });
            ui.horizontal(|ui| {
                if ui.small_button("Modifica").clicked() {
                    st.pay_edit = Some(p.clone());
                }
                if ui.small_button("\u{E4A6}").clicked() {
                    cx.msgs.check(cx.store.delete_payment_method(p.id), "Eliminato");
                }
            });
            ui.end_row();
        }
    });
}

fn fe(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let o = st.fe.get_or_insert_with(|| services::fe_options(cx.store));
    ui.checkbox(&mut o.attach_pdf, "Allega la copia PDF di cortesia alla fattura elettronica");
    ui.horizontal(|ui| {
        ui.label("Tipo codice articolo (CodiceTipo)");
        ui.add(egui::TextEdit::singleline(&mut o.article_code_type).desired_width(120.0).hint_text("INTERNO"));
    });
    if ui.button("\u{E248} Salva").clicked() {
        cx.msgs.check(cx.store.set_setting("fe_options", o), "Opzioni salvate");
    }
    ui.separator();
    let counter = st.fe_counter.get_or_insert_with(|| cx.store.peek_counter("fe_progressivo").unwrap_or(0).to_string());
    ui.label("Ultimo progressivo di invio usato (determina il nome dei file IT<id>_<progressivo>.xml). Modificarlo solo se si proviene da un altro programma, per non riusare nomi già trasmessi.");
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(counter).desired_width(100.0));
        ui.label(RichText::new(format!("prossimo file: ..._{}.xml", openfatt_fatturapa::naming::progressive(counter.parse::<u64>().unwrap_or(0) + 1))).color(GRAY));
        if ui.button("Imposta").clicked() {
            match counter.parse::<u64>() {
                Ok(v) => {
                    cx.msgs.check(cx.store.set_counter("fe_progressivo", v), "Progressivo aggiornato");
                }
                Err(_) => cx.msgs.err("Numero non valido"),
            }
        }
    });
}

fn sign(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let cfg = st.sign.get_or_insert_with(|| services::sign_config(cx.store));
    super::signature::settings_tab(ui, cx, super::signature::SignTab { cfg, certs: &mut st.certs, pfx_pw: &mut st.pfx_pw, show_all: &mut st.show_all_certs });
}

impl State {
    /// Stato con la scheda "Firma digitale" già aperta.
    /// Nei test: una impostazione per ogni scheda.
    #[cfg(test)]
    pub fn every_tab() -> Vec<(&'static str, Self)> {
        [
            ("Azienda", Tab::Company),
            ("PEC", Tab::Pec),
            ("Email", Tab::Mail),
            ("Banca", Tab::Bank),
            ("Stampe", Tab::Print),
            ("Aliquote", Tab::Vat),
            ("Pagamenti", Tab::Payments),
            ("Fattura elettronica", Tab::Fe),
            ("Firma", Tab::Sign),
            ("Registratore", Tab::Rt),
            ("Lettore", Tab::Scanner),
            ("Vettori", Tab::Carriers),
            ("Utenti", Tab::Users),
        ]
        .into_iter()
        .map(|(n, tab)| (n, State { tab, ..Default::default() }))
        .collect()
    }

    pub fn on_sign_tab() -> Self {
        State { tab: Tab::Sign, ..Default::default() }
    }
    pub fn print_state(&mut self) -> &mut super::print::SettingsState {
        &mut self.print
    }

    pub fn on_print_tab() -> Self {
        State { tab: Tab::Print, ..Default::default() }
    }
    pub fn on_bank_tab() -> Self {
        State { tab: Tab::Bank, ..Default::default() }
    }
    pub fn on_carriers_tab() -> Self {
        State { tab: Tab::Carriers, ..Default::default() }
    }
    pub fn on_rt_tab() -> Self {
        State { tab: Tab::Rt, ..Default::default() }
    }
    pub fn on_scanner_tab() -> Self {
        State { tab: Tab::Scanner, scan_focus: true, ..Default::default() }
    }
    pub fn on_mail_tab() -> Self {
        State { tab: Tab::Mail, ..Default::default() }
    }

    pub fn on_users_tab() -> Self {
        State { tab: Tab::Users, ..Default::default() }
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
        let mut st = State::on_scanner_tab();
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
