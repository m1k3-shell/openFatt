//! Calendario a comparsa dei campi data: un clic sul giorno lo sceglie. Da tastiera frecce per
//! spostarsi, Pag su e Pag giù per il mese, Invio per scegliere, Esc per chiudere.

use chrono::{Datelike, Days, Months, NaiveDate};
use eframe::egui::{self, Align2, FontId, Key, Modifiers, Rect, RichText, Sense, Vec2};
use openfatt_core::calendar::{holiday, month_year, WEEKDAYS};

use super::theme::{self, icon};

const CELL: Vec2 = Vec2::new(34.0, 27.0);
/// Altezza del riquadro aperto, per decidere se sta sotto il campo o va sopra.
const HEIGHT: f32 = 280.0;

#[cfg(test)]
thread_local! {
    static OPEN_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Il prossimo calendario disegnato si apre da solo (collaudi).
#[cfg(test)]
pub fn open_next() {
    OPEN_NEXT.with(|o| o.set(true));
}

/// Il giorno spostato di `months` mesi (l'ultimo del mese, se in quello nuovo non c'è).
fn shifted(d: NaiveDate, months: i32) -> NaiveDate {
    let n = Months::new(months.unsigned_abs());
    if months < 0 { d.checked_sub_months(n) } else { d.checked_add_months(n) }.unwrap_or(d)
}

/// Il giorno spostato di `days` giorni.
fn moved(d: NaiveDate, days: i64) -> NaiveDate {
    d.checked_add_signed(chrono::Duration::days(days)).unwrap_or(d)
}

/// Pulsante che apre il calendario. Restituisce true se si è scelto un giorno.
pub fn button(ui: &mut egui::Ui, id: egui::Id, d: &mut NaiveDate) -> bool {
    let popup = id.with("calendario");
    let r = ui.add(egui::Button::new(RichText::new(icon::CALENDAR_BLANK).color(theme::INK_SOFT))).on_hover_text("Calendario");
    #[allow(unused_mut)]
    let mut toggle = r.clicked();
    #[cfg(test)]
    if OPEN_NEXT.with(|o| o.replace(false)) {
        toggle = true;
    }
    if toggle {
        // si riparte dalla data del campo
        ui.data_mut(|x| x.remove::<NaiveDate>(popup));
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    if !ui.memory(|m| m.is_popup_open(popup)) {
        return false;
    }
    let before = ui.data(|x| x.get_temp::<NaiveDate>(popup));
    let mut at = before.unwrap_or(*d);
    let mut chosen = None;
    let (days, months, enter, esc) = ui.input_mut(|i| {
        let mut n = |k: Key| i.count_and_consume_key(Modifiers::NONE, k) as i64;
        let days = n(Key::ArrowRight) - n(Key::ArrowLeft) + 7 * (n(Key::ArrowDown) - n(Key::ArrowUp));
        (days, n(Key::PageDown) - n(Key::PageUp), n(Key::Enter) > 0, n(Key::Escape) > 0)
    });
    at = shifted(moved(at, days), months as i32);
    if enter {
        chosen = Some(at);
    }
    let screen = ui.ctx().screen_rect();
    let side = if r.rect.bottom() + HEIGHT > screen.bottom() && r.rect.top() > HEIGHT { egui::AboveOrBelow::Above } else { egui::AboveOrBelow::Below };
    let today = chrono::Local::now().date_naive();
    egui::popup::popup_above_or_below_widget(ui, popup, &r, side, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_width(CELL.x * 7.0);
        ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
        ui.horizontal(|ui| {
            let arrow = Vec2::new(26.0, 26.0);
            let mut step = |ui: &mut egui::Ui, ic: &str, tip: &str, months: i32| {
                if ui.add(egui::Button::new(RichText::new(ic).size(15.0).color(theme::INK_SOFT)).frame(false).min_size(arrow)).on_hover_text(tip).clicked() {
                    at = shifted(at, months);
                }
            };
            step(ui, icon::CARET_DOUBLE_LEFT, "Anno prima", -12);
            step(ui, icon::CARET_LEFT, "Mese prima (Pag su)", -1);
            let (title, _) = ui.allocate_exact_size(Vec2::new(CELL.x * 7.0 - 4.0 * arrow.x, arrow.y), Sense::hover());
            step(ui, icon::CARET_RIGHT, "Mese dopo (Pag giù)", 1);
            step(ui, icon::CARET_DOUBLE_RIGHT, "Anno dopo", 12);
            ui.painter().text(title.center(), Align2::CENTER_CENTER, month_year(at), FontId::new(14.0, theme::medium_family()), theme::INK);
        });
        let (head, _) = ui.allocate_exact_size(Vec2::new(CELL.x * 7.0, 18.0), Sense::hover());
        for (n, name) in WEEKDAYS.iter().enumerate() {
            let x = head.left() + (n as f32 + 0.5) * CELL.x;
            ui.painter().text(egui::pos2(x, head.center().y), Align2::CENTER_CENTER, name.chars().take(3).collect::<String>(), FontId::proportional(11.0), theme::MUTED);
        }
        let first = at.with_day(1).unwrap_or(at);
        let start = first.checked_sub_days(Days::new(first.weekday().num_days_from_monday() as u64)).unwrap_or(first);
        let (area, _) = ui.allocate_exact_size(Vec2::new(CELL.x * 7.0, CELL.y * 6.0), Sense::hover());
        for n in 0..42 {
            let day = moved(start, n);
            let cell = Rect::from_min_size(area.min + Vec2::new((n % 7) as f32 * CELL.x, (n / 7) as f32 * CELL.y), CELL).shrink(1.0);
            let resp = ui.interact(cell, popup.with(("giorno", n)), Sense::click());
            let (sel, festive) = (day == *d, holiday(day));
            let p = ui.painter();
            if sel {
                p.rect_filled(cell, 5, theme::tint().main);
            } else if day == at || resp.hovered() {
                p.rect_filled(cell, 5, theme::RAISED);
            }
            if day == today {
                p.rect_stroke(cell, 5, egui::Stroke::new(1.0_f32, theme::tint().main), egui::StrokeKind::Inside);
            }
            let color = match (sel, day.month() == at.month()) {
                (true, _) => egui::Color32::WHITE,
                (_, false) => theme::CHART_MUTED,
                _ if festive.is_some() || n % 7 == 6 => theme::NEGATIVE,
                _ => theme::INK,
            };
            p.text(cell.center(), Align2::CENTER_CENTER, day.day().to_string(), FontId::proportional(13.0), color);
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let resp = if let Some(name) = festive { resp.on_hover_text(name) } else { resp };
            if resp.clicked() {
                chosen = Some(day);
            }
        }
        if ui.add(egui::Button::new(RichText::new("Oggi").size(12.5).color(theme::tint().dark)).frame(false).min_size(Vec2::new(0.0, 22.0))).clicked() {
            chosen = Some(today);
        }
    });
    if chosen.is_some() || esc {
        ui.memory_mut(|m| m.close_popup());
        ui.data_mut(|x| x.remove::<NaiveDate>(popup));
    } else if Some(at) != before {
        ui.data_mut(|x| x.insert_temp(popup, at));
    }
    match chosen {
        Some(day) if day != *d => {
            *d = day;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::headless::Headless;

    #[test]
    fn calendario_in_italiano_con_un_clic() {
        let mut x = Headless::new();
        let mut d = NaiveDate::from_ymd_opt(2027, 4, 14).unwrap();
        macro_rules! draw {
            () => {
                &mut |ctx: &egui::Context| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        super::super::widgets::date_field(ui, "data", &mut d);
                    });
                }
            };
        }
        x.settle(draw!());
        assert!(!x.shows("aprile 2027"));
        x.click(icon::CALENDAR_BLANK, draw!());
        x.settle(draw!());
        for t in ["aprile 2027", "lun", "dom", "Oggi"] {
            assert!(x.shows(t), "{}", t);
        }
        for t in ["April", "Week", "Save", "Cancel"] {
            assert!(!x.shows(t), "{}", t);
        }
        // un clic solo: sceglie e chiude
        x.click_on_top("20", draw!());
        x.settle(draw!());
        assert!(!x.shows("aprile 2027"));
        assert_eq!(d, NaiveDate::from_ymd_opt(2027, 4, 20).unwrap());

        // da tastiera: mese dopo, giorno prima, Invio; con Esc non cambia niente
        let key = |k| vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        x.click(icon::CALENDAR_BLANK, draw!());
        x.settle(draw!());
        x.frame(key(Key::PageDown), draw!());
        x.frame(vec![], draw!());
        assert!(x.shows("maggio 2027"));
        x.frame(key(Key::ArrowLeft), draw!());
        x.frame(key(Key::Enter), draw!());
        x.settle(draw!());
        assert!(!x.shows("maggio 2027"));
        assert_eq!(d, NaiveDate::from_ymd_opt(2027, 5, 19).unwrap());
        x.click(icon::CALENDAR_BLANK, draw!());
        x.settle(draw!());
        x.frame(key(Key::ArrowDown), draw!());
        x.frame(key(Key::Escape), draw!());
        x.settle(draw!());
        assert!(!x.shows("maggio 2027"));
        assert_eq!(d, NaiveDate::from_ymd_opt(2027, 5, 19).unwrap());
    }

    /// La data si legge tutta: il campo è largo quanto serve al carattere.
    #[test]
    fn data_intera_nel_campo() {
        for zoom in [0.8, 1.0, 1.25, 1.5, 2.0] {
            let mut x = Headless::new();
            x.ctx.set_pixels_per_point(zoom);
            let mut d = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
            let mut inner = 0.0;
            let mut wide = 0.0;
            x.settle(&mut |ctx: &egui::Context| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    super::super::widgets::date_field(ui, "data", &mut d);
                    let te = ui.make_persistent_id(("data", "data scritta"));
                    inner = ctx.read_response(te).map(|r| r.rect.width() - 8.0).unwrap_or_default();
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    wide = ui.fonts(|f| f.layout_no_wrap("28/12/2026".into(), font, theme::INK)).size().x;
                });
            });
            assert!(inner > wide, "a {}: {} contro {}", zoom, inner, wide);
        }
    }
}
