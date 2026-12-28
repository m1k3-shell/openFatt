//! Agenda: calendario del mese con appuntamenti, attività, scadenze di pagamento e scadenze
//! fiscali dell'azienda.

use chrono::{Datelike, Duration, NaiveDate};
use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use openfatt_core::calendar::{capital, day_and_month, holiday, month_year};
use openfatt_store::{AgendaItem, AgendaKind, TaxDeadline, TaxDuty};

use super::theme::{self, icon, Tone};
use super::widgets::{self, eur, GRAY};
use super::{Ctx, Nav, Screen};

pub struct State {
    month: NaiveDate,
    day: NaiveDate,
    editing: Option<AgendaItem>,
    /// Scelta delle scadenze fiscali da seguire, se la finestra è aperta.
    follow: Option<Vec<(TaxDuty, bool)>>,
    /// Elenco delle scadenze fiscali fino a un anno, invece delle prossime.
    whole_year: bool,
}

impl State {
    /// Il giorno dell'impegno con la sua finestra aperta.
    pub fn open(&mut self, item: AgendaItem) {
        self.day = item.date;
        self.month = item.date.with_day(1).unwrap_or(item.date);
        self.editing = Some(item);
    }

    /// Finestra delle scadenze da seguire già aperta ed elenco di tutto l'anno (collaudi).
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn demo(store: &openfatt_store::Store, choosing: bool) -> Self {
        let today = chrono::Local::now().date_naive();
        State { follow: choosing.then(|| store.followed_duties(today).unwrap_or_default()), whole_year: true, ..Default::default() }
    }
}

impl Default for State {
    fn default() -> Self {
        let t = chrono::Local::now().date_naive();
        State { month: NaiveDate::from_ymd_opt(t.year(), t.month(), 1).unwrap(), day: t, editing: None, follow: None, whole_year: false }
    }
}

/// Dove si lavora su una scadenza fiscale: testo del pulsante e schermata da aprire.
pub fn deadline_action(d: &TaxDeadline) -> Option<(&'static str, Nav)> {
    if let (Some((y, m)), Some(_), false) = (d.f24, d.amount, d.recorded) {
        return Some(("Registra F24", Nav::F24(y, m)));
    }
    Some(match d.duty {
        TaxDuty::Vat | TaxDuty::Lipe => ("Liquidazione IVA", Nav::VatTab(super::vat::Tab::Liquidation)),
        TaxDuty::VatReturn => ("Dati della dichiarazione", Nav::VatTab(super::vat::Tab::Annual)),
        TaxDuty::Withholding => ("Compensi e ritenute", Nav::VatTab(super::vat::Tab::Withholdings)),
        TaxDuty::Conservation => ("Conservazione", Nav::Go(Screen::Extra(super::business::Extra::Conservation))),
        TaxDuty::Stamp | TaxDuty::IncomeTax | TaxDuty::Contributions => return None,
    })
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let today = chrono::Local::now().date_naive();
    theme::title_row(ui, &["Analisi"], "Agenda", None, |ui| {
        if theme::primary(ui, icon::PLUS, "Nuovo impegno").clicked() {
            st.editing = Some(AgendaItem { date: st.day, ..Default::default() });
        }
    });
    edit_window(ui, cx, st);
    follow_window(ui.ctx(), cx, st, today);
    let first = st.month;
    let next = openfatt_store::add_months(first, 1);
    let last = next.pred_opt().unwrap();
    let gen = cx.store.generation();
    let ctx = ui.ctx().clone();
    let (items, _) = super::memo(&ctx, "agenda_month", gen, (first, last), || cx.store.agenda(first, last).unwrap_or_default());
    let (dues, _) = super::memo(&ctx, "agenda_dues", gen, last, || cx.store.due_list(true, Some(last)).unwrap_or_default());
    // scadenze per giorno, contate una volta sola (prima per ogni casella del calendario)
    let (due_count, _) = super::memo(&ctx, "agenda_due_count", gen, last, || {
        let mut m: std::collections::HashMap<chrono::NaiveDate, usize> = std::collections::HashMap::new();
        for x in dues.iter() {
            *m.entry(x.date).or_default() += 1;
        }
        m
    });
    let start = first - Duration::days(first.weekday().num_days_from_monday() as i64);
    let (taxes, _) = super::memo(&ctx, "agenda_taxes", gen, (start, today), || cx.store.tax_deadlines(start, start + Duration::days(41), today).unwrap_or_default());
    // calendario e giorno affiancati; uno sotto l'altro quando la finestra è stretta
    let wide = ui.available_width() >= 880.0;
    let layout = if wide { egui::Layout::left_to_right(egui::Align::Min) } else { egui::Layout::top_down(egui::Align::Min) };
    ui.with_layout(layout, |ui| {
        // calendario
        theme::card_frame().show(ui, |ui| ui.vertical(|ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                if theme::icon_button(ui, icon::CARET_LEFT, "Mese precedente").clicked() {
                    st.month = NaiveDate::from_ymd_opt(if first.month() == 1 { first.year() - 1 } else { first.year() }, if first.month() == 1 { 12 } else { first.month() - 1 }, 1).unwrap();
                }
                ui.label(theme::bold(capital(&month_year(first))).size(18.0));
                if theme::icon_button(ui, icon::CARET_RIGHT, "Mese successivo").clicked() {
                    st.month = next;
                }
                if theme::button(ui, "", "Oggi").clicked() {
                    st.month = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap();
                    st.day = today;
                }
            });
            ui.add_space(4.0);
            let cell = Vec2::new(78.0, 64.0);
            egui::Grid::new("cal").spacing([2.0, 2.0]).show(ui, |ui| {
                for d in ["Lun", "Mar", "Mer", "Gio", "Ven", "Sab", "Dom"] {
                    ui.label(RichText::new(d).size(12.0).color(GRAY));
                }
                ui.end_row();
                for w in 0..6 {
                    for i in 0..7 {
                        let d = start + Duration::days(w * 7 + i);
                        let (rect, resp) = ui.allocate_exact_size(cell, Sense::click());
                        let in_month = d.month() == first.month();
                        let fill = if d == st.day { theme::ACTIVE } else if d == today { Color32::from_rgb(0xe8, 0xf0, 0xfb) } else { theme::SURFACE };
                        ui.painter().rect_filled(rect, 4, fill);
                        let festive = holiday(d);
                        let color = if !in_month { theme::CHART_MUTED } else if festive.is_some() || i == 6 { theme::NEGATIVE } else { theme::INK };
                        ui.painter().text(rect.left_top() + Vec2::new(5.0, 3.0), egui::Align2::LEFT_TOP, d.day().to_string(), egui::FontId::proportional(13.0), color);
                        let n = items.iter().filter(|a| a.date == d).count();
                        let nd = due_count.get(&d).copied().unwrap_or(0);
                        let mut y = rect.top() + 22.0;
                        for a in items.iter().filter(|a| a.date == d).take(2) {
                            let c = if a.done { theme::CHART_MUTED } else { theme::ACCENT };
                            ui.painter().text(egui::pos2(rect.left() + 5.0, y), egui::Align2::LEFT_TOP, widgets::truncate(&a.title, 10), egui::FontId::proportional(11.0), c);
                            y += 13.0;
                        }
                        if n > 2 {
                            ui.painter().text(egui::pos2(rect.left() + 5.0, y), egui::Align2::LEFT_TOP, format!("+{}", n - 2), egui::FontId::proportional(11.0), GRAY);
                        }
                        if nd > 0 {
                            ui.painter().circle_filled(rect.left_top() + Vec2::new(30.0, 11.0), 4.0, theme::WARNING);
                        }
                        let of_day: Vec<&TaxDeadline> = taxes.iter().filter(|t| t.date == d && t.open()).collect();
                        if !of_day.is_empty() {
                            diamond(ui.painter(), rect.left_top() + Vec2::new(44.0, 11.0));
                        }
                        let about: Vec<&str> = festive.into_iter().chain(of_day.iter().map(|t| t.title.as_str())).collect();
                        let resp = if about.is_empty() { resp } else { resp.on_hover_text(about.join("\n")) };
                        if resp.clicked() {
                            st.day = d;
                        }
                        if resp.double_clicked() {
                            st.editing = Some(AgendaItem { date: d, ..Default::default() });
                        }
                    }
                    ui.end_row();
                }
            });
            ui.label(RichText::new("Punto arancione: scadenze di pagamento. Rombo: scadenze fiscali. Doppio clic su un giorno per un nuovo impegno.").small().color(GRAY));
        }));
        ui.add_space(12.0);
        // giorno
        ui.vertical(|ui| {
            ui.label(theme::bold(day_and_month(st.day)).size(18.0));
            let day = st.day;
            let (day_items, _) = super::memo(&ctx, "agenda_day", gen, day, || {
                cx.store.agenda(day, day).unwrap_or_default().into_iter().map(|a| {
                    let who = a.party_id.and_then(|pid| cx.store.party(pid).ok().flatten()).map(|p| p.display_name());
                    (a, who)
                }).collect::<Vec<_>>()
            });
            if day_items.is_empty() {
                ui.label(RichText::new("Nessun impegno.").color(GRAY));
            }
            for (a, who) in day_items.iter() {
                ui.horizontal_wrapped(|ui| {
                    let mut done = a.done;
                    if ui.checkbox(&mut done, "").on_hover_text("Fatto").changed() {
                        let mut x = a.clone();
                        x.done = done;
                        cx.msgs.check(cx.store.save_agenda_item(&x), "");
                    }
                    ui.label(RichText::new(if a.time.is_empty() { "tutto il giorno".to_string() } else { a.time.clone() }).color(GRAY));
                    theme::pill(ui, a.kind.label(), Tone::Neutral);
                    let t = RichText::new(&a.title);
                    if ui.add(egui::Label::new(if a.done { t.strikethrough().color(GRAY) } else { t }).sense(Sense::click())).on_hover_text("Modifica").clicked() {
                        st.editing = Some(a.clone());
                    }
                    if let Some(name) = who {
                        {
                            ui.label(RichText::new(format!("· {}", name)).color(GRAY));
                        }
                    }
                });
                if !a.notes.is_empty() {
                    ui.label(RichText::new(&a.notes).small().color(GRAY));
                }
            }
            let day_dues: Vec<_> = dues.iter().filter(|d| d.date == st.day).collect();
            if !day_dues.is_empty() {
                ui.add_space(8.0);
                ui.label(theme::medium("Scadenze di pagamento"));
                for d in day_dues {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(if d.receivable { "da incassare" } else { "da pagare" });
                        ui.label(format!("€ {}", eur(d.residual_eur())));
                        ui.label(RichText::new(format!("{} · {}", d.doc_label, d.party_name)).color(GRAY));
                        if ui.small_button("Apri").clicked() {
                            cx.nav.push(Nav::OpenDocument(d.document_id));
                        }
                    });
                }
            }
            let day_taxes: Vec<_> = taxes.iter().filter(|t| t.date == st.day).collect();
            if !day_taxes.is_empty() {
                ui.add_space(8.0);
                ui.label(theme::medium("Scadenze fiscali del giorno"));
                for t in day_taxes {
                    tax_row(ui, cx, t, today, false);
                }
            }
            let (late, _) = super::memo(&ctx, "agenda_late", gen, today, || cx.store.agenda_overdue(today).unwrap_or_default());
            if !late.is_empty() {
                ui.add_space(8.0);
                ui.label(theme::medium(format!("Attività arretrate ({})", late.len())));
                for a in late.iter().take(10) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(a.date.format("%d/%m").to_string()).color(theme::NEGATIVE));
                        if ui.link(&a.title).clicked() {
                            st.editing = Some(a.clone());
                        }
                    });
                }
            }
            ui.add_space(12.0);
            tax_card(ui, cx, st, today, wide);
        });
    });
}

/// Segno delle scadenze fiscali nel calendario (forma diversa dal punto dei pagamenti).
fn diamond(p: &egui::Painter, c: egui::Pos2) {
    let r = 4.5;
    p.add(egui::Shape::convex_polygon(vec![c + Vec2::new(0.0, -r), c + Vec2::new(r, 0.0), c + Vec2::new(0.0, r), c + Vec2::new(-r, 0.0)], theme::tint().main, egui::Stroke::NONE));
}

/// Prossime scadenze fiscali, con quelle passate da poco e non ancora segnate.
fn tax_card(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, today: NaiveDate, wide: bool) {
    let gen = cx.store.generation();
    let days = if st.whole_year { 365 } else { 45 };
    let (list, _) = super::memo(ui.ctx(), "agenda_taxes_next", gen, (today, days), || {
        let mut v = cx.store.tax_deadlines(today - Duration::days(31), today + Duration::days(days), today).unwrap_or_default();
        // di quelle passate restano solo le aperte con un importo: delle altre il programma non
        // può sapere se sono state fatte prima che iniziasse a usarlo
        v.retain(|d| d.date >= today || (d.open() && d.amount.is_some()));
        v
    });
    let mut choose = false;
    let mut whole = st.whole_year;
    theme::card(
        ui,
        "Scadenze fiscali",
        |ui| {
            choose = theme::icon_button(ui, icon::SLIDERS_HORIZONTAL, "Scegli quali scadenze seguire").clicked();
        },
        |ui| {
            if list.is_empty() {
                ui.label(theme::muted(if whole { "Nessuna scadenza da seguire." } else { "Nessuna scadenza nelle prossime settimane." }));
            }
            // accanto al calendario l'elenco scorre da solo; sotto, scorre tutta la pagina
            let h = if wide { (ui.available_height() - 90.0).max(200.0) } else { f32::INFINITY };
            egui::ScrollArea::vertical().id_salt("scadenze_fiscali").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
                for t in list.iter() {
                    tax_row(ui, cx, t, today, true);
                }
            });
            ui.add_space(4.0);
            ui.checkbox(&mut whole, "Mostra i prossimi dodici mesi");
            ui.label(RichText::new("Date ordinarie calcolate dal regime dell'azienda, con festivi e pausa d'agosto: le proroghe e i casi particolari vanno chiesti al commercialista.").small().color(GRAY));
        },
    );
    st.whole_year = whole;
    if choose {
        st.follow = cx.msgs.check(cx.store.followed_duties(today), "");
    }
}

fn tax_row(ui: &mut egui::Ui, cx: &mut Ctx, d: &TaxDeadline, today: NaiveDate, with_date: bool) {
    ui.horizontal_top(|ui| {
        let mut done = d.done || d.nothing;
        let tip = if d.recorded { "Registrata nel programma" } else if d.nothing { "Niente da versare" } else { "Fatto" };
        if ui.add_enabled(!d.recorded && !d.nothing, egui::Checkbox::without_text(&mut done)).on_hover_text(tip).on_disabled_hover_text(tip).changed() {
            cx.msgs.check(cx.store.mark_deadline(&d.key, done), "");
        }
        ui.vertical(|ui| {
            ui.horizontal_wrapped(|ui| {
                if with_date {
                    let late = d.open() && d.date < today;
                    let soon = d.open() && d.date <= today + Duration::days(7);
                    let color = if late { theme::NEGATIVE } else if soon { theme::WARNING } else { GRAY };
                    ui.label(theme::medium(d.date.format("%d/%m/%Y").to_string()).color(color));
                }
                let title = RichText::new(&d.title);
                ui.label(if d.open() { title } else { title.strikethrough().color(GRAY) });
                if let Some(a) = d.amount {
                    ui.label(theme::medium(format!("€ {}", eur(a))));
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&d.detail).small().color(GRAY));
                if let Some((text, nav)) = deadline_action(d).filter(|_| d.open()) {
                    if ui.link(RichText::new(text).small()).clicked() {
                        cx.nav.push(nav);
                    }
                }
            });
        });
    });
}

fn follow_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State, today: NaiveDate) {
    let Some(list) = &mut st.follow else { return };
    let mut close = false;
    theme::modal(ctx, "Scadenze fiscali da seguire", 460.0, |ui| {
        ui.label(theme::muted("Il programma propone quelle che servono di solito al regime dell'azienda."));
        ui.add_space(6.0);
        for (d, on) in list.iter_mut() {
            ui.checkbox(on, d.label());
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::CHECK, "Salva").clicked() {
                // si ricordano solo le scelte diverse dalla proposta: se cambia il regime la
                // proposta cambia con lui
                let mut s = cx.store.deadline_settings().unwrap_or_default();
                s.follow.clear();
                let saved = cx.store.set_deadline_settings(&s).and_then(|_| cx.store.followed_duties(today)).and_then(|auto| {
                    s.follow = list.iter().zip(auto).filter(|((_, on), (_, proposed))| on != proposed).map(|((d, on), _)| (d.code().to_string(), *on)).collect();
                    cx.store.set_deadline_settings(&s)
                });
                close = cx.msgs.check(saved, "Scadenze da seguire salvate").is_some();
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if close {
        st.follow = None;
    }
}

fn edit_window(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let Some(a) = &mut st.editing else { return };
    let mut close = false;
    let mut ask = None;
    crate::ui::theme::window(if a.id == 0 { "Nuovo impegno" } else { "Impegno" }).default_width(460.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
        egui::Grid::new("ag_item").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Tipo");
            ui.horizontal(|ui| {
                for k in AgendaKind::ALL {
                    theme::choice(ui, &mut a.kind, k, k.label());
                }
            });
            ui.end_row();
            ui.label("Oggetto");
            widgets::sized(ui, egui::TextEdit::singleline(&mut a.title), 300.0);
            ui.end_row();
            ui.label("Data e ora");
            ui.horizontal(|ui| {
                widgets::date_field(ui, "ag_date", &mut a.date);
                widgets::sized(ui, egui::TextEdit::singleline(&mut a.time).hint_text("09:30"), 60.0);
            });
            ui.end_row();
            ui.label("Cliente / fornitore");
            let current = a.party_id.and_then(|id| cx.store.party(id).ok().flatten()).map(|p| p.display_name()).unwrap_or_default();
            ui.horizontal(|ui| {
                if let Some(p) = widgets::party_picker(ui, cx.store, "ag_party", &current, None, 240.0) {
                    a.party_id = Some(p.id);
                }
                if a.party_id.is_some() && ui.small_button(icon::X).clicked() {
                    a.party_id = None;
                }
            });
            ui.end_row();
            ui.label("Assegnato a");
            widgets::sized(ui, egui::TextEdit::singleline(&mut a.assigned_to).hint_text("utente (vuoto = tutti)"), 160.0);
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut a.done, "Fatto");
            ui.end_row();
        });
        ui.label("Note");
        ui.add(egui::TextEdit::multiline(&mut a.notes).desired_rows(3).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::CHECK, "Salva").clicked() && cx.msgs.check(cx.store.save_agenda_item(a), "Impegno salvato").is_some() {
                st.day = a.date;
                close = true;
            }
            if a.id != 0 && theme::button(ui, icon::TRASH, "Elimina").clicked() {
                ask = Some((a.id, format!("Eliminare «{}» del {}?", widgets::truncate(&a.title, 80), a.date.format("%d/%m/%Y"))));
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if let Some(id) = widgets::ask_first(ui.ctx(), "Elimina impegno", ask) {
        close |= cx.msgs.check(cx.store.delete_agenda_item(id), "Impegno eliminato").is_some();
    }
    if close {
        st.editing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::headless::Headless;
    use openfatt_store::Store;

    /// Le scadenze fiscali si vedono, si segnano come fatte e si scelgono i gruppi da seguire.
    #[test]
    fn scadenze_fiscali_nell_agenda() {
        let store = Store::open_in_memory().unwrap();
        crate::demo::populate(&store).unwrap();
        let (mut msgs, mut nav, mut st) = (crate::ui::Msgs::default(), Vec::new(), State { whole_year: true, ..Default::default() });
        let mut x = Headless::new();
        let today = chrono::Local::now().date_naive();
        let next = |s: &Store| s.tax_deadlines(today, today + Duration::days(365), today).unwrap();
        {
            let mut draw = |ctx: &egui::Context| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::both().show(ui, |ui| show(ui, &mut Ctx { store: &store, msgs: &mut msgs, nav: &mut nav }, &mut st));
                });
            };
            x.settle(&mut draw);
            assert!(x.shows("Dichiarazione IVA") && x.shows("Conservazione delle fatture elettroniche") == next(&store).iter().any(|d| d.duty == TaxDuty::Conservation));
            assert!(!x.shows("Contributi INPS"));
            // gruppi da seguire: si aggiungono i contributi fissi e si toglie la dichiarazione IVA
            x.click(icon::SLIDERS_HORIZONTAL, &mut draw);
            x.settle(&mut draw);
            x.click("Contributi INPS fissi", &mut draw);
            x.click("Dichiarazione IVA annuale", &mut draw);
            x.click("  Salva", &mut draw);
            x.settle(&mut draw);
            assert!(x.shows("Contributi INPS") && !x.shows("Dichiarazione IVA"));
        }
        let set = store.deadline_settings().unwrap();
        assert_eq!(set.follow.iter().map(|(k, v)| (k.as_str(), *v)).collect::<Vec<_>>(), [("contributi", true), ("dichiarazione-iva", false)], "solo le scelte diverse dalla proposta");
        assert!(msgs.list.iter().all(|m| m.text == "Scadenze da seguire salvate"), "{:?}", msgs.list.iter().map(|m| m.text.clone()).collect::<Vec<_>>());
        // ogni scadenza apre la schermata giusta
        let key = next(&store)[0].key.clone();
        store.mark_deadline(&key, true).unwrap();
        assert!(next(&store)[0].done);
        let mut d = next(&store).into_iter().find(|d| d.duty == TaxDuty::Vat && d.f24.is_some()).unwrap();
        d.amount = None;
        assert!(matches!(deadline_action(&d), Some((_, Nav::VatTab(super::super::vat::Tab::Liquidation)))));
        d.amount = Some(openfatt_core::dec!(220));
        let (y, m) = d.f24.unwrap();
        assert!(matches!(deadline_action(&d), Some((_, Nav::F24(a, b))) if (a, b) == (y, m)));
    }
}
