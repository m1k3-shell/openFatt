//! Registri IVA, liquidazione periodica e Comunicazione delle liquidazioni (LIPE).

use chrono::Datelike;
use eframe::egui::{self, RichText};
use openfatt_core::model::CashEntry;
use openfatt_core::vat::{self, Liquidation, Period, PeriodInputs, Periodicity, RateAmount, Register, RegisterRow};
use openfatt_store::{FlatVat, VatSettings};
use rust_decimal::Decimal;

use super::grid::{Col, Grid, Val};
use super::theme::{self, icon, Tone};
use super::widgets::{self, eur};
use super::{Ctx, Nav};
use crate::services;
use crate::vatfiles;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Tab {
    #[default]
    Liquidation,
    Sales,
    Purchases,
    Retail,
    Margin,
    Annual,
    Withholdings,
}

impl Tab {
    pub fn from_name(s: &str) -> Tab {
        match s {
            "vendite" => Tab::Sales,
            "acquisti" => Tab::Purchases,
            "corrispettivi" => Tab::Retail,
            "margine" => Tab::Margin,
            "annuale" => Tab::Annual,
            "ritenute" => Tab::Withholdings,
            _ => Tab::Liquidation,
        }
    }
}

pub struct State {
    register_grid: Grid,
    tab: Tab,
    year: i32,
    index: u32,
    periodicity: Option<Periodicity>,
    inputs: Option<(Period, PeriodInputs)>,
    settings: Option<VatSettings>,
    show_settings: bool,
    problems: Option<Vec<String>>,
    withholdings: super::withholdings::State,
}

impl Default for State {
    fn default() -> Self {
        State {
            register_grid: Grid::new("registro-iva"), tab: Tab::Liquidation, year: 0, index: 0, periodicity: None, inputs: None, settings: None, show_settings: false, problems: None, withholdings: Default::default() }
    }
}

impl State {
    pub fn on_tab(t: Tab) -> Self {
        State { tab: t, ..Default::default() }
    }
}

/// Archivio di un'azienda in regime forfettario, con un acquisto dalla Germania nell'ultimo
/// trimestre finito, e la schermata aperta su quell'anno.
#[cfg(test)]
pub fn flat_demo() -> (openfatt_store::Store, State, Period) {
    use openfatt_core::model::{Company, DocKind, DocLine, Document, Party, PartyRole, VatRef};
    let s = openfatt_store::Store::open_in_memory().unwrap();
    s.set_company(&Company { name: "Studio Grafico Neri".into(), regime_fiscale: "RF19".into(), vat_country: "IT".into(), vat_number: "12345678903".into(), ..s.company().unwrap() }).unwrap();
    let werk = Party { role: PartyRole::Supplier, name: "Werk GmbH".into(), vat_country: "DE".into(), vat_number: "123456789".into(), country: "DE".into(), address: "Strasse 1".into(), zip: "10115".into(), city: "Berlin".into(), ..Default::default() };
    let werk = s.save_party(&werk).unwrap();
    let this = Period::containing(chrono::Local::now().date_naive(), Periodicity::Quarterly);
    let quarter = Period::containing(this.first() - chrono::Duration::days(1), Periodicity::Quarterly);
    let day = quarter.first() + chrono::Duration::days(20);
    let vat = VatRef { vat_id: None, rate: Decimal::ZERO, natura: Some("N2.1".into()), legal_ref: String::new(), split: false };
    let lines = vec![DocLine { description: "Programma di grafica, abbonamento".into(), qty: Decimal::ONE, unit_price: Decimal::from(500), vat, ..Default::default() }];
    let buy = s.save_document(&Document { date: day, party_id: Some(werk.id), external_number: "R-77".into(), lines, ..Document::new(DocKind::PurchaseInvoice) }).unwrap();
    let buy = s.issue_document(buy.id).unwrap();
    let own = s.transform(&[buy.id], DocKind::SelfInvoice).unwrap();
    let own = s.save_document(&Document { date: day + chrono::Duration::days(10), ..own }).unwrap();
    s.issue_document(own.id).unwrap();
    (s, State { year: quarter.year, index: 1, ..Default::default() }, quarter)
}

fn money(d: Decimal) -> String {
    if d.is_zero() {
        String::new()
    } else {
        eur(d)
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let settings = cx.store.vat_settings().unwrap_or_default();
    if st.periodicity != Some(settings.periodicity) || st.year == 0 {
        // periodo proposto: l'ultimo chiuso
        let today = chrono::Local::now().date_naive();
        let cur = Period::containing(today, settings.periodicity);
        let (y, i) = if cur.index > 1 { (cur.year, cur.index - 1) } else { (cur.year - 1, cur.count()) };
        if st.year == 0 || st.periodicity.is_some() {
            st.year = y;
            st.index = i;
        }
        st.periodicity = Some(settings.periodicity);
    }
    let period = Period::new(st.year, st.index, settings.periodicity);
    // forfettari: niente liquidazioni, solo il versamento per gli acquisti in reverse charge
    let (flat, _) = super::memo(ui.ctx(), "flat_vat", cx.store.generation(), st.year, || cx.store.flat_vat(st.year).unwrap_or_default());
    let sub = if flat.is_empty() {
        theme::subline(&[
            (if settings.periodicity == Periodicity::Monthly { "Liquidazione mensile" } else { "Liquidazione trimestrale" }, false),
            (" · ", false),
            (&format!("versamento entro il {}, Comunicazione entro il {}", period.payment_due().format("%d/%m/%Y"), period.lipe_due().format("%d/%m/%Y")), false),
        ])
    } else {
        theme::subline(&[("Regime forfettario: niente liquidazioni e Comunicazioni IVA", false)])
    };
    theme::title_row(ui, &["Contabilità"], "Registri e liquidazione IVA", Some(sub), |ui| {
        if theme::ghost(ui, true, icon::GEAR, "Impostazioni IVA").clicked() {
            st.show_settings = !st.show_settings;
        }
        egui::ComboBox::from_id_salt("vat_choose_period").width(170.0).selected_text(period.label()).show_ui(ui, |ui| {
            for i in 1..=period.count() {
                let p = Period::new(st.year, i, settings.periodicity);
                ui.selectable_value(&mut st.index, i, p.label());
            }
        });
        egui::ComboBox::from_id_salt("vat_choose_year").width(80.0).selected_text(st.year.to_string()).show_ui(ui, |ui| {
            let now = chrono::Local::now().year();
            for y in (now - 5..=now).rev() {
                ui.selectable_value(&mut st.year, y, y.to_string());
            }
        });
    });
    if st.show_settings {
        settings_card(ui, cx, st);
        ui.add_space(10.0);
    }
    ui.horizontal_wrapped(|ui| {
        for (t, label) in [(Tab::Liquidation, "Liquidazione"), (Tab::Sales, "Registro vendite"), (Tab::Purchases, "Registro acquisti"), (Tab::Retail, "Registro corrispettivi"), (Tab::Margin, "Regime del margine"), (Tab::Annual, "Dichiarazione annuale"), (Tab::Withholdings, "Ritenute")] {
            ui.selectable_value(&mut st.tab, t, label);
        }
    });
    ui.add_space(8.0);
    if let Some(list) = st.problems.clone() {
        let mut close = false;
        crate::ui::theme::window(format!("{}  Dati da completare", icon::WARNING)).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
            ui.label("La Comunicazione non è stata creata. Correggere:");
            for p in &list {
                ui.label(format!("•  {}", p));
            }
            ui.add_space(6.0);
            if theme::primary(ui, icon::CHECK, "Ho capito").clicked() {
                close = true;
            }
        });
        if close {
            st.problems = None;
        }
    }
    match st.tab {
        Tab::Liquidation if !flat.is_empty() => {
            egui::ScrollArea::vertical().id_salt("vat_flat").auto_shrink([false, false]).show(ui, |ui| flat_view(ui, cx, &flat));
        }
        Tab::Liquidation => {
            egui::ScrollArea::vertical().id_salt("vat_liq").auto_shrink([false, false]).show(ui, |ui| liquidation(ui, cx, st, period));
        }
        Tab::Sales => register_view(ui, cx, st, Register::Sales, period),
        Tab::Purchases => register_view(ui, cx, st, Register::Purchases, period),
        Tab::Retail => retail_view(ui, cx, period),
        Tab::Margin => {
            egui::ScrollArea::vertical().id_salt("vat_margin").auto_shrink([false, false]).show(ui, |ui| margin_view(ui, cx, period));
        }
        Tab::Annual => {
            egui::ScrollArea::vertical().id_salt("vat_annual").auto_shrink([false, false]).show(ui, |ui| annual_view(ui, cx, st.year));
        }
        Tab::Withholdings => {
            let year = st.year;
            egui::ScrollArea::vertical().id_salt("vat_wh").auto_shrink([false, false]).show(ui, |ui| super::withholdings::view(ui, cx, &mut st.withholdings, year));
        }
    }
}

/// Prospetto della dichiarazione IVA annuale per il commercialista.
fn annual_view(ui: &mut egui::Ui, cx: &mut Ctx, year: i32) {
    let key = egui::Id::new(("annual_vat", year, cx.store.generation()));
    let cached: Option<openfatt_store::AnnualVat> = ui.data(|d| d.get_temp(key));
    let res = match cached {
        Some(a) => Ok(a),
        None => cx.store.annual_vat(year).inspect(|a| ui.data_mut(|d| d.insert_temp(key, a.clone()))),
    };
    let a = match res {
        Ok(a) => a,
        Err(e) => {
            ui.label(RichText::new(e.to_string()).color(theme::NEGATIVE));
            return;
        }
    };
    // la spiegazione va a capo (in una riga allargava la schermata oltre la finestra)
    ui.add(egui::Label::new(RichText::new(format!("Valori per la dichiarazione IVA {} (anno d'imposta {}), calcolati dai registri e dalle liquidazioni. La dichiarazione la presenta il commercialista: questo prospetto gli dà i righi già compilati.", year + 1, year)).color(theme::MUTED)).wrap());
    ui.horizontal(|ui| {
        if theme::primary(ui, icon::FILE_PDF, "Prospetto PDF per il commercialista").clicked() {
            match crate::reports::annual_vat_pdf(cx.store, &a).and_then(|pdf| crate::services::open_bytes(&format!("prospetto_IVA_{}.pdf", year), &pdf)) {
                Ok(_) => {}
                Err(e) => cx.msgs.err(e),
            }
        }
        if theme::button(ui, icon::FILE_XLS, "Excel").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Excel", &["xlsx"]).set_file_name(format!("prospetto_IVA_{}.xlsx", year)).save_file() {
                cx.msgs.check(crate::reports::annual_vat_xlsx(&p, &a), "Prospetto esportato");
            }
        }
    });
    ui.add_space(8.0);
    for q in &a.quadri {
        theme::card(ui, &format!("Quadro {} - {}", q.code, q.title), |_| {}, |ui| {
            // un rigo per riga, che va a capo se la finestra è stretta (in una griglia le
            // colonne prendevano le misure del fotogramma prima e i valori si sovrapponevano)
            for (i, r) in q.righi.iter().enumerate() {
                if i > 0 {
                    theme::rule(ui);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::medium(&r.code));
                    ui.label(&r.label);
                    // la distanza fra i valori sta nel testo: uno spazio vuoto a fine riga non
                    // andrebbe a capo e allargherebbe la schermata
                    for (t, v) in &r.values {
                        ui.label(RichText::new(format!("    {}:", t)).color(theme::MUTED));
                        ui.label(super::widgets::eur(*v));
                    }
                });
            }
        });
        ui.add_space(8.0);
    }
    if !a.warnings.is_empty() {
        theme::card(ui, "Da verificare con il commercialista", |_| {}, |ui| {
            for w in &a.warnings {
                ui.label(RichText::new(format!("•  {}", w)).color(theme::WARNING));
            }
        });
    }
}

fn settings_card(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let s = st.settings.get_or_insert_with(|| cx.store.vat_settings().unwrap_or_default());
    let mut save = false;
    theme::card(ui, "Impostazioni IVA", |_| {}, |ui| {
        egui::Grid::new("vat_cfg").num_columns(3).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Liquidazione");
            ui.horizontal(|ui| {
                theme::choice(ui, &mut s.periodicity, Periodicity::Monthly, "mensile");
                theme::choice(ui, &mut s.periodicity, Periodicity::Quarterly, "trimestrale (art. 7 d.P.R. 542/1999)");
            });
            ui.label(theme::muted("i trimestrali pagano l'1% di interessi; il 4° trimestre si chiude con la dichiarazione annuale"));
            ui.end_row();
            ui.label("Dichiarante");
            widgets::sized(ui, egui::TextEdit::singleline(&mut s.declarant_cf).char_limit(16).hint_text("codice fiscale"), 200.0);
            ui.label(theme::muted("per le società: chi firma la Comunicazione (di solito il legale rappresentante)"));
            ui.end_row();
            ui.label("Codice carica");
            egui::ComboBox::from_id_salt("vat_role").selected_text(s.declarant_role.to_string()).show_ui(ui, |ui| {
                for (c, d) in [(1u8, "1 - rappresentante legale"), (2, "2 - rappresentante di minore"), (5, "5 - liquidatore"), (6, "6 - rappresentante fiscale"), (9, "9 - società beneficiaria/incorporante")] {
                    ui.selectable_value(&mut s.declarant_role, c, d);
                }
            });
            ui.label("");
            ui.end_row();
            ui.label("Credito dell'anno precedente");
            widgets::money_field(ui, "vat_prev_credit", &mut s.prev_year_credit, 110.0, 2);
            ui.label(theme::muted("dalla dichiarazione annuale: promemoria; l'utilizzo si indica nel rigo VP9 di ogni liquidazione"));
            ui.end_row();
        });
        ui.add_space(6.0);
        if theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked() {
            save = true;
        }
    });
    if save {
        s.declarant_cf = s.declarant_cf.trim().to_ascii_uppercase();
        if cx.msgs.check(cx.store.set_vat_settings(s), "Impostazioni IVA salvate").is_some() {
            st.show_settings = false;
            st.settings = None;
        }
    }
}

fn outcome_tone(l: &Liquidation) -> Tone {
    if l.annual {
        Tone::Neutral
    } else if l.inputs.paid_on.is_some() {
        Tone::Positive
    } else if l.pay_now {
        Tone::Warning
    } else {
        Tone::Neutral
    }
}

/// Anno in regime forfettario: l'IVA degli acquisti in reverse charge, un trimestre per riga.
fn flat_view(ui: &mut egui::Ui, cx: &mut Ctx, quarters: &[FlatVat]) {
    let today = chrono::Local::now().date_naive();
    let year = quarters.first().map(|q| q.year).unwrap_or_default();
    theme::card(ui, &format!("IVA degli acquisti in reverse charge, anno {}", year), |_| {}, |ui| {
        ui.add(egui::Label::new(theme::muted("In regime forfettario non si addebita e non si detrae l'IVA. Si versa però quella degli acquisti in reverse charge (dall'estero, da San Marino o interni), registrati con le integrazioni TD16-TD19 e TD28: entro il 16 del secondo mese dopo il trimestre.")).wrap());
        ui.add_space(8.0);
        egui::ScrollArea::horizontal().id_salt("vat_flat_rows").show(ui, |ui| {
            egui::Grid::new("vat_flat").num_columns(6).spacing([18.0, 9.0]).show(ui, |ui| {
                widgets::heads(ui, &["Trimestre", ">Documenti", ">Imponibile", ">IVA da versare", "Entro il", ""]);
                for q in quarters {
                    ui.label(q.label());
                    widgets::right(ui, if q.count == 0 { String::new() } else { q.count.to_string() });
                    widgets::right(ui, money(q.taxable));
                    widgets::right(ui, theme::medium(money(q.tax)));
                    ui.label(q.due().format("%d/%m/%Y").to_string());
                    if let Some(d) = q.paid_on {
                        theme::pill(ui, &format!("Versata il {}", d.format("%d/%m/%Y")), Tone::Positive);
                    } else if q.last() >= today {
                        theme::pill(ui, if Period::containing(today, Periodicity::Quarterly).last() == q.last() { "in corso" } else { "da iniziare" }, Tone::Neutral);
                    } else if q.tax <= Decimal::ZERO {
                        ui.label(theme::muted("niente da versare"));
                    } else if theme::button(ui, icon::HAND_COINS, "Registra F24").clicked() {
                        cx.nav.push(Nav::F24(q.year, q.quarter * 3));
                    }
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
        ui.add(egui::Label::new(theme::muted("Il programma propone i codici tributo dell'IVA trimestrale (6031-6034): l'Agenzia delle Entrate non ne ha indicato uno per i forfettari, quindi va confermato con il commercialista.")).wrap());
    });
}

fn liquidation(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, period: Period) {
    let (year, _) = super::memo(ui.ctx(), "vat_liquidations", cx.store.generation(), (period.year, period.count()), || cx.store.vat_liquidations(period.year, period.count()).map_err(|e| e.to_string()));
    let year = match year.as_ref() {
        Ok(y) => y,
        Err(e) => {
            ui.label(RichText::new(e).color(theme::NEGATIVE));
            return;
        }
    };
    let Some((_, l)) = year.iter().find(|(p, _)| *p == period).cloned() else { return };
    if st.inputs.as_ref().map(|x| x.0) != Some(period) {
        st.inputs = Some((period, l.inputs.clone()));
    }
    let mut print = false;
    // affiancati se il prospetto ci sta per intero, altrimenti uno sotto l'altro
    const FORM: f32 = 640.0;
    let half = (ui.available_width() / 2.0).min(ui.available_width() - FORM).max(500.0);
    theme::main_and_side(ui, half, FORM - 12.0, |ui, part| {
        if part == 0 {
        theme::card(
            ui,
            &format!("Liquidazione di {}", period.label()),
            |ui| {
                if theme::ghost(ui, true, icon::FILE_PDF, "Stampa").clicked() {
                    print = true;
                }
            },
            |ui| {
                ui.label(theme::muted(format!(
                    "Operazioni attive (VP2) € {}  ·  operazioni passive (VP3) € {}",
                    eur(l.totals.sales_taxable),
                    eur(l.totals.purchases_taxable)
                )));
                ui.add_space(6.0);
                egui::Grid::new("vp").num_columns(5).spacing([14.0, 7.0]).striped(false).show(ui, |ui| {
                    widgets::heads(ui, &["Rigo", "", ">Debito", ">Credito"]);
                    let (_, inputs) = st.inputs.as_mut().unwrap();
                    let mut changed = false;
                    for (rigo, desc, a, b) in vatfiles::liquidation_lines(&l).into_iter().filter(|x| x.0 != "VP2" && x.0 != "VP3") {
                        let strong = rigo == "VP6" || rigo == "VP14";
                        ui.label(theme::medium(rigo).size(13.0));
                        ui.label(if strong { theme::medium(desc) } else { RichText::new(desc) });
                        let editable = matches!(rigo, "VP9" | "VP10" | "VP11") || (rigo == "VP13" && (period.index == period.count()));
                        widgets::right(ui, if strong { theme::bold(money(a)) } else { RichText::new(money(a)) });
                        if editable {
                            let v = match rigo {
                                "VP9" => &mut inputs.prev_year_credit,
                                "VP10" => &mut inputs.car_payments,
                                "VP11" => &mut inputs.tax_credits,
                                _ => &mut inputs.advance,
                            };
                            changed |= widgets::money_field(ui, ("vp", rigo), v, 100.0, 2);
                        } else {
                            widgets::right(ui, if strong { theme::bold(money(b)) } else { RichText::new(money(b)) });
                        }
                        ui.end_row();
                    }
                    if period.index == period.count() && !inputs.advance.is_zero() {
                        ui.label("");
                        ui.label(theme::muted("Metodo di calcolo dell'acconto"));
                        egui::ComboBox::from_id_salt("adv_m").selected_text(match inputs.advance_method {
                            2 => "previsionale",
                            3 => "analitico",
                            4 => "settori speciali",
                            _ => "storico",
                        }).show_ui(ui, |ui| {
                            for (m, t) in [(1u8, "storico"), (2, "previsionale"), (3, "analitico"), (4, "settori speciali")] {
                                changed |= ui.selectable_value(&mut inputs.advance_method, m, t).changed();
                            }
                        });
                        ui.label("");
                        ui.end_row();
                    }
                    if changed {
                        if inputs.advance_method == 0 {
                            inputs.advance_method = 1;
                        }
                        let _ = cx.store.set_vat_inputs(period, inputs);
                    }
                });
                ui.add_space(10.0);
                let tone = outcome_tone(&l);
                let (bg, fg) = match tone {
                    Tone::Warning => (egui::Color32::from_rgb(0xff, 0xf4, 0xd6), theme::WARNING),
                    Tone::Positive => (egui::Color32::from_rgb(0xdc, 0xfa, 0xe5), theme::POSITIVE),
                    _ => (theme::RAISED, theme::INK),
                };
                egui::Frame::new().fill(bg).corner_radius(8.0).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(theme::medium(l.outcome(period)).color(fg));
                    if let Some(d) = l.inputs.paid_on {
                        ui.label(RichText::new(format!("Versamento registrato il {}", d.format("%d/%m/%Y"))).color(fg));
                    }
                });
                let (late, _) = super::memo(ui.ctx(), "vat_late_deferred", cx.store.generation(), (period.year, period.index, period.quarterly), || cx.store.late_deferred(period).unwrap_or_default());
                if !late.is_empty() {
                    ui.add_space(6.0);
                    let names: Vec<String> = late.iter().take(3).map(|r| format!("{} del {}", r.number, r.date.format("%d/%m/%Y"))).collect();
                    let more = if late.len() > 3 { format!(" e altre {}", late.len() - 3) } else { String::new() };
                    let tax: Decimal = late.iter().map(|r| r.tax()).sum();
                    ui.add(egui::Label::new(RichText::new(format!("Fatture differite emesse dopo il termine per consegne di questo periodo: {}{}. La loro IVA (€ {}) è dovuta qui: se il versamento è già stato fatto, la differenza si versa con il ravvedimento.", names.join(", "), more, eur(tax))).color(theme::WARNING)).wrap());
                }
                if !l.totals.split_payment.is_zero() || !l.totals.deferred_pending.is_zero() {
                    ui.add_space(6.0);
                    if !l.totals.split_payment.is_zero() {
                        ui.label(theme::muted(format!("IVA in scissione dei pagamenti (la versa la PA): € {}", eur(l.totals.split_payment))));
                    }
                    if !l.totals.deferred_pending.is_zero() {
                        ui.label(theme::muted(format!("IVA ad esigibilità differita sorta nel periodo, esigibile all'incasso: € {}", eur(l.totals.deferred_pending))));
                    }
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if l.pay_now && l.inputs.paid_on.is_none() && theme::primary(ui, icon::HAND_COINS, "Registra il versamento").on_hover_text("Uscita in prima nota sul conto banca e liquidazione segnata come versata").clicked() {
                        let account = { let b = cx.store.bank_settings().unwrap_or_default(); if b.account.trim().is_empty() { "Banca".to_string() } else { b.account } };
                        let today = chrono::Local::now().date_naive();
                        let e = CashEntry { date: today, description: format!("Versamento IVA {} - F24 codice {}", period.label(), period.f24_code()), account, amount: -l.to_pay, category: "Imposte".into(), ..Default::default() };
                        if cx.msgs.check(cx.store.add_cash_entry(&e), "Versamento registrato in prima nota").is_some() {
                            let mut i = l.inputs.clone();
                            i.paid_on = Some(today);
                            let _ = cx.store.set_vat_inputs(period, &i);
                            st.inputs = None;
                        }
                    }
                    let q = period.quarter();
                    if theme::button(ui, icon::FILE_ARROW_DOWN, &format!("Comunicazione LIPE {}° trimestre", q)).on_hover_text("File XML da inviare dal portale Fatture e Corrispettivi o con Entratel").clicked() {
                        match vatfiles::lipe(cx.store, period.year, q) {
                            Ok((name, xml)) => {
                                if let Some(p) = rfd::FileDialog::new().set_title("Salva la Comunicazione liquidazioni periodiche IVA").add_filter("XML", &["xml"]).set_file_name(&name).save_file() {
                                    match std::fs::write(&p, xml.as_bytes()) {
                                        Ok(_) => cx.msgs.info_dialog(
                                            "Comunicazione creata",
                                            format!(
                                                "File salvato in {}.\n\nSi invia dal portale Fatture e Corrispettivi (Comunicazioni > Liquidazioni periodiche IVA > Invia file), che vi appone il sigillo dell'Agenzia, oppure firmato con Entratel/Fisconline. Scadenza: {}.\n\nPrima dell'invio confrontare gli importi con il prospetto di liquidazione.",
                                                p.display(),
                                                period.lipe_due().format("%d/%m/%Y")
                                            ),
                                        ),
                                        Err(e) => cx.msgs.err(e.to_string()),
                                    }
                                }
                            }
                            Err(list) => st.problems = Some(list),
                        }
                    }
                    if l.inputs.paid_on.is_some() && theme::ghost(ui, true, icon::ARROW_COUNTER_CLOCKWISE, "Segna come non versata").clicked() {
                        let mut i = l.inputs.clone();
                        i.paid_on = None;
                        let _ = cx.store.set_vat_inputs(period, &i);
                        st.inputs = None;
                        cx.msgs.warn("Liquidazione segnata come non versata: il movimento in prima nota va eliminato a mano");
                    }
                });
            },
        );
        return;
        }
        theme::card(ui, &format!("Anno {}", period.year), |_| {}, |ui| {
            egui::Grid::new("vat_year").num_columns(4).spacing([14.0, 8.0]).show(ui, |ui| {
                widgets::heads(ui, &["Periodo", ">IVA a debito", ">IVA a credito", "Risultato"]);
                for (p, l) in year.iter() {
                    let today = chrono::Local::now().date_naive();
                    let future = p.first() > today;
                    let running = !future && p.last() >= today;
                    let label = if *p == period { theme::bold(p.label()) } else { RichText::new(p.label()) };
                    if ui.add(egui::Label::new(label).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        st.index = p.index;
                    }
                    widgets::right(ui, money(l.totals.vat_due));
                    widgets::right(ui, money(l.totals.vat_deducted));
                    if future {
                        ui.label(theme::muted("-"));
                    } else if running {
                        theme::pill(ui, "in corso", Tone::Neutral);
                    } else if l.annual {
                        theme::pill(ui, &if l.to_pay > Decimal::ZERO { format!("Annuale € {}", eur(l.to_pay)) } else { format!("Credito € {}", eur(l.credit)) }, Tone::Neutral);
                    } else if l.inputs.paid_on.is_some() {
                        theme::pill(ui, &format!("Versata € {}", eur(l.to_pay)), Tone::Positive);
                    } else if l.pay_now {
                        theme::pill(ui, &format!("Da versare € {}", eur(l.to_pay)), Tone::Warning);
                    } else if l.to_pay > Decimal::ZERO {
                        theme::pill(ui, &format!("Riporto € {}", eur(l.to_pay)), Tone::Neutral);
                    } else if l.credit > Decimal::ZERO {
                        theme::pill(ui, &format!("Credito € {}", eur(l.credit)), Tone::Neutral);
                    } else {
                        ui.label(theme::muted("zero"));
                    }
                    ui.end_row();
                }
            });
        });
    });
    if print {
        if let Err(e) = services::open_bytes(&format!("Liquidazione IVA {}.pdf", period.label()), &vatfiles::liquidation_pdf(cx.store, period, &l)) {
            cx.msgs.err(e);
        }
    }
}

fn register_view(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, register: Register, period: Period) {
    let (from, to) = (period.first(), period.last());
    let (rows, rows_version) = super::memo(ui.ctx(), "vat_register", cx.store.generation(), (register, from, to), || cx.store.vat_register(register, from, to).unwrap_or_default());
    let counted: Vec<RegisterRow> = rows.iter().filter(|r| register == Register::Sales || !r.reverse_charge).cloned().collect();
    let name = if register == Register::Sales { "Registro IVA vendite" } else { "Registro IVA acquisti" };
    theme::split_row(ui, "vat:registro", |ui| {
        ui.label(theme::muted(format!("{} · imponibile € {} · imposta € {}", widgets::count(rows.len(), "documento", "documenti"), eur(counted.iter().map(|r| r.taxable()).sum()), eur(counted.iter().map(|r| r.tax()).sum()))));
        }, |ui| {
            if theme::button(ui, icon::FILE_CSV, "Esporta CSV").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(format!("{} {}.csv", name, period.label())).save_file() {
                    match std::fs::write(&p, vatfiles::register_csv(register, &rows)) {
                        Ok(_) => cx.msgs.ok(format!("Registro esportato in {}", p.display())),
                        Err(e) => cx.msgs.err(e.to_string()),
                    }
                }
            }
            if theme::button(ui, icon::FILE_PDF, "Stampa registro").clicked() {
                if let Err(e) = services::open_bytes(&format!("{} {}.pdf", name, period.label()), &vatfiles::register_pdf(cx.store, register, from, to, &rows)) {
                    cx.msgs.err(e);
                }
            }
        });
    ui.add_space(6.0);
    let avail = ui.available_height();
    theme::columns(ui, 1, |cols| {
        let ui = &mut cols[0];
        theme::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if rows.is_empty() {
                ui.label(theme::muted("Nessun documento nel periodo."));
                return;
            }
            type Row<'r> = (&'r RegisterRow, &'r RateAmount);
            let flat: Vec<Row> = rows.iter().flat_map(|r| r.rates.iter().map(move |a| (r, a))).collect();
            let sales = register == Register::Sales;
            let open_req = std::cell::Cell::new(None);
            let open_ref = &open_req;
            let cols: Vec<Col<Row>> = vec![
                Col::new("date", if sales { "Data" } else { "Registr." }, 95.0, |x: &Row| Val::Date(Some(x.0.date))),
                Col::text("num", if sales { "Numero" } else { "Prot." }, 70.0, |x: &Row| x.0.number.clone()).render(move |ui: &mut egui::Ui, x: &Row| {
                    if ui.link(&x.0.number).clicked() {
                        open_ref.set(Some(x.0.document_id));
                    }
                }),
                Col::text("doc", if sales { "Tipo" } else { "Doc. fornitore" }, 170.0, move |x: &Row| if sales { format!("{} {}", x.0.kind_label, x.0.fe_type) } else { format!("{} del {}", if x.0.external_number.is_empty() { "-" } else { &x.0.external_number }, x.0.doc_date.format("%d/%m/%Y")) }).group(),
                Col::text("party", if sales { "Cliente" } else { "Fornitore" }, 260.0, |x: &Row| x.0.party.clone()).group().render(move |ui: &mut egui::Ui, x: &Row| {
                    ui.add(egui::Label::new(&x.0.party).truncate());
                    if x.0.reverse_charge {
                        theme::pill(ui, if sales { "reverse charge" } else { "integrazione" }, Tone::Neutral);
                    }
                }),
                Col::text("vat", "P.IVA / C.F.", 140.0, |x: &Row| x.0.party_vat.clone()),
                Col::text("rate", "Aliquota", 110.0, |x: &Row| x.1.label()).group().render(|ui: &mut egui::Ui, x: &Row| {
                    ui.label(x.1.label());
                    match x.1.liability.as_str() {
                        "S" => {
                            theme::pill(ui, "scissione", Tone::Neutral);
                        }
                        "D" => {
                            theme::pill(ui, "differita", Tone::Neutral);
                        }
                        _ => {}
                    }
                }),
                Col::money("taxable", "Imponibile", 110.0, |x: &Row| x.1.taxable).total(),
                Col::money("tax", "Imposta", 100.0, |x: &Row| x.1.tax).total(),
            ];
            super::theme::split_row(ui, "vat:540", |_| {}, |ui| {
                    st.register_grid.toolbar(ui, cx.store, cx.msgs, &cols, &flat, "Registro IVA");
                });
            st.register_grid.version = rows_version;
            st.register_grid.show(ui, cx.store, &cols, &flat, |x| x.0.document_id.wrapping_mul(100).wrapping_add(x.0.rates.iter().position(|a| std::ptr::eq(a, x.1)).unwrap_or(0) as i64), (avail - 270.0).max(160.0), false, 26.0);
            if let Some(d) = open_req.get() {
                cx.nav.push(Nav::OpenDocument(d));
            }
        });
        ui.add_space(10.0);
        if rows.is_empty() {
            return;
        }
        theme::card(ui, "Riepilogo per aliquota", |_| {}, |ui| {
            egui::Grid::new("reg_sum").num_columns(4).spacing([28.0, 6.0]).show(ui, |ui| {
                widgets::heads(ui, &["Aliquota / natura", ">Imponibile", ">Imposta"]);
                for a in vat::summary(&counted) {
                    ui.label(format!("{}{}", a.label(), match a.liability.as_str() {
                        "S" => " · scissione dei pagamenti",
                        "D" => " · esigibilità differita",
                        _ => "",
                    }));
                    widgets::right(ui, eur(a.taxable));
                    widgets::right(ui, eur(a.tax));
                    ui.end_row();
                }
            });
        });
    });
}

/// Prospetto del regime del margine (beni usati, metodo analitico) del periodo.
fn margin_view(ui: &mut egui::Ui, cx: &mut Ctx, period: Period) {
    let (from, to) = (period.first(), period.last());
    let rate_id = ui.make_persistent_id("margin_rate");
    let mut rate: Decimal = ui.data_mut(|d| d.get_persisted(rate_id)).unwrap_or(Decimal::from(22));
    let (r, _) = super::memo(ui.ctx(), "margin_scheme", cx.store.generation(), (from, to, rate), || cx.store.margin_scheme(from, to, rate).unwrap_or_default());
    ui.label(theme::muted("Righe vendute con natura N5 (art. 36 DL 41/1995, metodo analitico): margine = prezzo di vendita meno prezzo di acquisto della riga, imposta per scorporo dal margine. Le vendite sotto costo non riducono gli altri margini, le note di credito sì. È un prospetto di lavoro: l'imposta non entra da sola nella liquidazione e va riportata con il commercialista."));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Aliquota del bene");
        egui::ComboBox::from_id_salt("margin_rate_c").width(70.0).selected_text(format!("{}%", openfatt_core::money::fmt_it_trim(rate, 0, 2))).show_ui(ui, |ui| {
            for v in [22, 10, 5, 4] {
                ui.selectable_value(&mut rate, Decimal::from(v), format!("{}%", v));
            }
        });
        ui.label(theme::muted(format!("margine € {} · imponibile € {} · imposta € {}", eur(r.margin), eur(r.taxable), eur(r.tax))));
    });
    ui.data_mut(|d| d.insert_persisted(rate_id, rate));
    for w in &r.warnings {
        ui.label(RichText::new(format!("{}  {}", icon::WARNING, w)).color(super::widgets::ORANGE));
    }
    ui.add_space(6.0);
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if r.rows.is_empty() {
            ui.label(theme::muted("Nessuna vendita in regime del margine nel periodo (righe con l'aliquota N5)."));
            return;
        }
        egui::Grid::new("margin_rows").num_columns(7).spacing([20.0, 6.0]).striped(true).show(ui, |ui| {
            widgets::heads(ui, &["Data", "Documento", "Bene", ">Vendita", ">Acquisto", ">Margine", "Nota"]);
            for x in r.rows.iter() {
                if ui.link(x.date.format("%d/%m/%Y").to_string()).clicked() {
                    cx.nav.push(Nav::OpenDocument(x.document_id));
                }
                ui.label(&x.document);
                ui.label(&x.description);
                widgets::right(ui, eur(x.sale));
                widgets::right(ui, eur(x.cost));
                widgets::right(ui, eur(x.margin));
                ui.label(theme::muted(&x.note));
                ui.end_row();
            }
        });
    });
}

fn retail_view(ui: &mut egui::Ui, cx: &mut Ctx, period: Period) {
    let (from, to) = (period.first(), period.last());
    let (rows, _) = super::memo(ui.ctx(), "retail_register", cx.store.generation(), (from, to), || cx.store.retail_register(from, to).unwrap_or_default());
    let gross: Decimal = rows.iter().map(|r| r.gross).sum();
    theme::split_row(ui, "vat:corrispettivi", |ui| {
        ui.label(theme::muted(format!("{} con vendite · corrispettivi € {}", widgets::count(rows.len(), "giorno", "giorni"), eur(gross))));
        }, |ui| {
            if theme::button(ui, icon::FILE_PDF, "Stampa registro").clicked() {
                if let Err(e) = services::open_bytes(&format!("Registro corrispettivi {}.pdf", period.label()), &vatfiles::retail_pdf(cx.store, from, to, &rows)) {
                    cx.msgs.err(e);
                }
            }
        });
    ui.add_space(6.0);
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if rows.is_empty() {
            ui.label(theme::muted("Nessuna vendita al banco nel periodo. I corrispettivi sono trasmessi all'Agenzia dal registratore telematico; qui servono per la liquidazione."));
            return;
        }
        egui::Grid::new("retail_reg").num_columns(7).spacing([28.0, 8.0]).striped(true).show(ui, |ui| {
            widgets::heads(ui, &["Data", ">Vendite", "Aliquota", ">Imponibile", ">Imposta", ">Corrispettivo"]);
            for d in rows.iter() {
                for (i, (l, taxable, tax)) in d.rates.iter().enumerate() {
                    ui.label(if i == 0 { d.date.format("%d/%m/%Y").to_string() } else { String::new() });
                    widgets::right(ui, if i == 0 { d.count.to_string() } else { String::new() });
                    ui.label(l);
                    widgets::right(ui, eur(*taxable));
                    widgets::right(ui, eur(*tax));
                    widgets::right(ui, eur(*taxable + *tax));
                    ui.end_row();
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{headless::Headless, Msgs};

    /// In regime forfettario non ci sono liquidazioni: si vede l'IVA degli acquisti in reverse
    /// charge, trimestre per trimestre, e da lì si registra il versamento.
    #[test]
    fn iva_di_un_forfettario() {
        let (store, mut st, quarter) = flat_demo();
        let (mut msgs, mut nav, mut ui) = (Msgs::default(), Vec::new(), Headless::new());
        let mut draw = |x: &egui::Context| {
            egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &store, msgs: &mut msgs, nav: &mut nav }, &mut st));
        };
        ui.settle(&mut draw);
        assert!(ui.shows("niente liquidazioni") && ui.shows("IVA degli acquisti in reverse charge") && ui.shows("500,00") && ui.shows("110,00"));
        assert!(!ui.shows("Comunicazione LIPE"));
        ui.click("Registra F24", &mut draw);
        assert!(matches!(nav.as_slice(), [Nav::F24(y, m)] if (*y, *m) == (quarter.year, quarter.index * 3)));
    }
}
