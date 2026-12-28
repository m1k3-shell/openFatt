//! Previsione di liquidità: il saldo dei conti giorno per giorno, il punto più basso, le
//! ipotesi ("e se questo cliente non paga?") e le entrate e uscite previste a mano.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, Shape, Stroke, Vec2};
use openfatt_core::money::fmt_it;
use openfatt_store::{merged, Forecast, ForecastCurve, ForecastItem, ForecastSettings, PlannedFlow, COMPENSATION_ACCOUNT, DOUBTFUL_DAYS};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;

use super::grid::{right_cell, Col, Grid, Val};
use super::theme::{self, icon};
use super::widgets::{self, eur};
use super::{Cache, Ctx, Nav};

const HORIZONS: [(u32, &str); 6] = [(30, "30 giorni"), (60, "60 giorni"), (90, "90 giorni"), (180, "6 mesi"), (365, "1 anno"), (730, "2 anni")];
const PERIODS: [(u32, &str); 7] = [(0, "una volta sola"), (1, "ogni mese"), (2, "ogni 2 mesi"), (3, "ogni 3 mesi"), (4, "ogni 4 mesi"), (6, "ogni 6 mesi"), (12, "ogni anno")];
/// Spese che quasi tutti hanno e che non nascono da una fattura.
const IDEAS: [&str; 6] = ["Affitto", "Stipendi e contributi", "Rata del mutuo", "Rata del leasing", "Contributi INPS", "Acconto delle imposte"];

type Loaded = Result<Forecast, String>;

/// Entrate e uscite previste in modifica.
struct Planned {
    /// Com'erano nell'archivio aprendo la finestra.
    was: Vec<PlannedFlow>,
    /// Come sono adesso: è un'entrata, dati (importo senza segno).
    list: Vec<(bool, PlannedFlow)>,
}

pub struct State {
    /// Scelte com'erano a una certa versione dell'archivio: può cambiarle un'altra postazione.
    settings: Option<(u64, ForecastSettings)>,
    data: Cache<ForecastSettings, Loaded>,
    /// Movimenti tolti dal conto per provare un'ipotesi (non si salvano).
    skipped: HashSet<i64>,
    grid: Grid,
    planned: Option<Planned>,
}

impl Default for State {
    fn default() -> Self {
        State { settings: None, data: Default::default(), skipped: HashSet::new(), grid: Grid::new("previsione").empty("Nessun incasso o pagamento previsto nel periodo"), planned: None }
    }
}

impl State {
    /// Con la finestra delle entrate e uscite previste aperta (collaudi e catture).
    #[cfg(any(test, feature = "strumenti-prova"))]
    pub fn with_planned() -> Self {
        let flow = |text: &str, amount: i64| (false, PlannedFlow { text: text.into(), amount: Decimal::from(amount), ..Default::default() });
        State { planned: Some(Planned { was: Vec::new(), list: vec![flow("Affitto del laboratorio", 950), flow("Stipendi e contributi", 4200)] }), ..Default::default() }
    }
}

/// Chiavi stabili dei movimenti: restano le stesse quando si ricalcola la previsione.
fn keys(items: &[ForecastItem]) -> Vec<i64> {
    use std::hash::{Hash, Hasher};
    let mut seen: HashMap<u64, u64> = HashMap::new();
    items
        .iter()
        .map(|i| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (i.document_id, i.due, &i.text, i.amount, &i.party_name).hash(&mut h);
            let base = h.finish();
            // due movimenti identici restano distinti
            let n = seen.entry(base).or_default();
            *n += 1;
            (base.wrapping_add(n.wrapping_mul(0x9e37_79b9_7f4a_7c15)) >> 1) as i64
        })
        .collect()
}

struct Row<'a> {
    key: i64,
    item: &'a ForecastItem,
    on: bool,
    /// Saldo dopo il movimento.
    balance: Decimal,
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let today = chrono::Local::now().date_naive();
    let version = cx.store.generation();
    let was = match st.settings.take() {
        Some((v, s)) if v == version => s,
        _ => cx.store.forecast_settings().unwrap_or_default(),
    };
    let mut set = was.clone();
    options(ui, cx, st, &mut set);
    if set != was {
        // chi non può scriverle le usa lo stesso, finché resta qui
        if let Some(saved) = cx.msgs.check(cx.store.update_forecast_settings(|s| s.take_options(&was, &set)), "") {
            set = saved;
        }
    }
    st.settings = Some((cx.store.generation(), set.clone()));
    planned_window(ui.ctx(), cx, st);

    // la chiave non comprende il minimo: cambiarlo non ricalcola la previsione
    let key = ForecastSettings { minimum: Decimal::ZERO, ..set.clone() };
    let data = st.data.get(cx.store.generation(), &key, || cx.store.forecast(today, &key).map_err(|e| e.to_string()));
    let f = match data.as_ref() {
        Ok(f) => f,
        Err(e) => {
            ui.label(RichText::new(e).color(theme::NEGATIVE));
            return;
        }
    };
    let ids = keys(&f.items);
    st.skipped.retain(|k| ids.contains(k));
    let curve = f.curve(set.minimum, |n, _| st.skipped.contains(&ids[n]));

    figures(ui, f, &curve, set.minimum);
    ui.add_space(6.0);
    verdict(ui, st, f, &ids, &curve, &set);
    ui.add_space(6.0);
    // sotto il grafico restano almeno otto righe dell'elenco (con comandi, intestazione e totali)
    let h = (ui.available_height() - 396.0).clamp(150.0, 300.0);
    theme::card(ui, "Saldo giorno per giorno", |_| {}, |ui| chart(ui, f, &ids, &st.skipped, &curve, set.minimum, h));
    ui.add_space(8.0);
    list(ui, cx, st, f, &ids);
}

/// Periodo, minimo, cosa contare, entrate e uscite previste.
fn options(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, set: &mut ForecastSettings) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Prossimi");
        let label = HORIZONS.iter().find(|h| h.0 == set.days).map(|h| h.1.to_string()).unwrap_or_else(|| format!("{} giorni", set.days));
        egui::ComboBox::from_id_salt("forecast_days").width(110.0).selected_text(label).show_ui(ui, |ui| {
            for (d, n) in HORIZONS {
                ui.selectable_value(&mut set.days, d, n);
            }
        });
        ui.add_space(6.0);
        ui.label("Avvisa sotto €");
        widgets::money_field(ui, "forecast_min", &mut set.minimum, 90.0, 2);
        ui.add_space(6.0);
        theme::menu_with(ui, theme::button_widget(icon::SLIDERS_HORIZONTAL, "Cosa contare"), |ui| {
            ui.set_min_width(330.0);
            ui.checkbox(&mut set.use_habits, "sposta gli incassi del ritardo abituale di ogni cliente");
            ui.checkbox(&mut set.include_overdue, "incassi già scaduti");
            ui.checkbox(&mut set.include_recurring, "prossimi documenti ricorrenti");
            ui.checkbox(&mut set.include_taxes, "versamenti F24 calcolati dai dati registrati");
            ui.separator();
            ui.label(theme::muted("Conti da cui si parte").size(12.5));
            for a in cx.store.account_balances().unwrap_or_default().iter().filter(|a| a.account != COMPENSATION_ACCOUNT) {
                let mut on = !set.excluded_accounts.contains(&a.account);
                if ui.checkbox(&mut on, format!("{}  € {}", a.account, eur(a.balance))).changed() {
                    set.excluded_accounts.retain(|x| *x != a.account);
                    if !on {
                        set.excluded_accounts.push(a.account.clone());
                    }
                }
            }
        });
        let label = if set.planned.is_empty() { "Entrate e uscite previste".to_string() } else { format!("Entrate e uscite previste ({})", set.planned.len()) };
        if theme::button(ui, icon::CALENDAR_PLUS, &label).on_hover_text("Affitto, stipendi, rate, imposte: quello che non nasce da una fattura").clicked() {
            let list = set.planned.iter().map(|p| (p.amount > Decimal::ZERO, PlannedFlow { amount: p.amount.abs(), ..p.clone() })).collect();
            st.planned = Some(Planned { was: set.planned.clone(), list });
        }
    });
    ui.add_space(6.0);
}

fn day(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}

fn figures(ui: &mut egui::Ui, f: &Forecast, c: &ForecastCurve, minimum: Decimal) {
    let end = c.days.last().map(|x| x.1).unwrap_or(f.start);
    let tone = |v: Decimal| if v < minimum { theme::NEGATIVE } else { theme::INK };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        widgets::figure(ui, "Saldo di oggi", format!("€ {}", eur(f.start)), theme::INK);
        widgets::figure(ui, "Entrate previste", format!("€ {}", eur(c.incoming)), theme::INK);
        widgets::figure(ui, "Uscite previste", format!("€ {}", eur(c.outgoing)), theme::INK);
        widgets::figure(ui, &format!("Saldo al {}", day(f.until)), format!("€ {}", eur(end)), tone(end));
        widgets::figure(ui, &format!("Punto più basso, il {}", day(c.lowest.0)), format!("€ {}", eur(c.lowest.1)), tone(c.lowest.1));
    });
}

/// Cosa dice la previsione, in una frase, e le ipotesi in corso.
fn verdict(ui: &mut egui::Ui, st: &mut State, f: &Forecast, ids: &[i64], c: &ForecastCurve, set: &ForecastSettings) {
    let limit = if set.minimum.is_zero() { "zero".to_string() } else { format!("€ {}", eur(set.minimum)) };
    let (sign, text, color) = match c.first_below {
        Some((d, _)) if d == f.today => (icon::WARNING, format!("Il saldo è già sotto {}: mancano € {} nel giorno peggiore ({}).", limit, eur(set.minimum - c.lowest.1), day(c.lowest.0)), theme::NEGATIVE),
        Some((d, v)) => {
            let left = (d - f.today).num_days();
            let when = if left == 1 { "domani".to_string() } else { format!("fra {} giorni", left) };
            // il giorno peggiore si nomina solo se non è lo stesso
            let worst = if c.lowest.0 == d { String::new() } else { format!(" Il giorno peggiore è il {}: mancano € {}.", day(c.lowest.0), eur(set.minimum - c.lowest.1)) };
            (icon::WARNING, format!("Il {} ({}) il saldo scende a € {}, sotto {}.{}", day(d), when, eur(v), limit, worst), theme::NEGATIVE)
        }
        None => (icon::CHECK_CIRCLE, format!("Fino al {} il saldo resta sopra {}.", day(f.until), limit), theme::POSITIVE),
    };
    ui.label(RichText::new(format!("{}  {}", sign, text)).color(color).family(theme::medium_family()));
    if f.doubtful > Decimal::ZERO {
        ui.label(theme::muted(format!("Non contati: € {} di crediti scaduti da oltre {} giorni.", eur(f.doubtful), DOUBTFUL_DAYS)));
    }
    if !st.skipped.is_empty() {
        let off: Decimal = f.items.iter().zip(ids).filter(|(_, k)| st.skipped.contains(k)).map(|(i, _)| i.amount).sum();
        ui.horizontal_wrapped(|ui| {
            let n = st.skipped.len();
            ui.label(theme::medium(format!("Ipotesi: {} {} dal conto (€ {}).", n, if n == 1 { "movimento tolto" } else { "movimenti tolti" }, eur(off))));
            if theme::ghost(ui, true, icon::ARROW_COUNTER_CLOCKWISE, "Riconta tutto").clicked() {
                st.skipped.clear();
            }
        });
    }
}

/// Tacche tonde fra il minimo e il massimo (zero compreso).
fn ticks(low: f64, high: f64) -> Vec<f64> {
    let span = (high - low).max(1.0);
    let raw = span / 4.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * mag).find(|s| *s >= raw).unwrap_or(10.0 * mag);
    let (mut t, last) = ((low / step).floor() as i64, (high / step).ceil() as i64);
    let mut out = Vec::new();
    while t <= last && out.len() < 12 {
        out.push(t as f64 * step);
        t += 1;
    }
    out
}

/// Date da scrivere sotto il grafico: ogni settimana, metà mese o mese secondo il periodo.
fn is_date_tick(d: NaiveDate, days: usize) -> bool {
    match days {
        0..=45 => d.weekday() == chrono::Weekday::Mon,
        46..=130 => matches!(d.day(), 1 | 15),
        131..=400 => d.day() == 1,
        _ => d.day() == 1 && d.month0().is_multiple_of(3),
    }
}

/// Saldo a gradini (cambia solo nei giorni con movimenti), con la soglia tratteggiata, il
/// punto più basso e il dettaglio del giorno sotto il puntatore.
fn chart(ui: &mut egui::Ui, f: &Forecast, ids: &[i64], skipped: &HashSet<i64>, c: &ForecastCurve, minimum: Decimal, height: f32) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let n = c.days.len();
    if n < 2 {
        return;
    }
    let num = |d: Decimal| d.to_f64().unwrap_or(0.0);
    let values: Vec<f64> = c.days.iter().map(|x| num(x.1)).collect();
    let limit = num(minimum);
    let low = values.iter().copied().fold(limit.min(0.0), f64::min);
    let high = values.iter().copied().fold(limit.max(0.0), f64::max);
    let marks = ticks(low, high);
    let (Some(&bottom), Some(&top)) = (marks.first(), marks.last()) else { return };
    let money = |v: f64| format!("€ {}", fmt_it(Decimal::from_f64_retain(v).unwrap_or_default(), 0));

    let p = ui.painter_at(rect.expand(2.0));
    let font = FontId::proportional(12.0);
    let axis_w = marks.iter().map(|t| ui.fonts(|x| x.layout_no_wrap(money(*t), font.clone(), theme::MUTED).size().x)).fold(38.0, f32::max) + 10.0;
    let plot = egui::Rect::from_min_max(egui::pos2(rect.left() + axis_w, rect.top() + 14.0), egui::pos2(rect.right() - 6.0, rect.bottom() - 20.0));
    if plot.width() < 60.0 || plot.height() < 40.0 {
        return;
    }
    let y = |v: f64| plot.bottom() - ((v - bottom) / (top - bottom)) as f32 * plot.height();
    let x = |i: usize| plot.left() + plot.width() * i as f32 / (n - 1) as f32;

    for t in &marks {
        let base = t.abs() < f64::EPSILON;
        p.hline(plot.x_range(), y(*t), Stroke::new(1.0_f32, if base { theme::CONTROL } else { theme::RULE }));
        p.text(egui::pos2(plot.left() - 8.0, y(*t)), Align2::RIGHT_CENTER, money(*t), font.clone(), theme::MUTED);
    }
    // date: mai una sopra l'altra
    let mut free = plot.left() - 40.0;
    for (i, (d, _)) in c.days.iter().enumerate().filter(|(_, (d, _))| is_date_tick(*d, n)) {
        let text = if n > 130 { d.format("%m/%y").to_string() } else { d.format("%d/%m").to_string() };
        let w = ui.fonts(|t| t.layout_no_wrap(text.clone(), font.clone(), theme::MUTED).size().x);
        if x(i) - w / 2.0 > free && x(i) + w / 2.0 <= rect.right() {
            p.vline(x(i), egui::Rangef::new(plot.bottom(), plot.bottom() + 3.0), Stroke::new(1.0_f32, theme::CONTROL));
            p.text(egui::pos2(x(i), rect.bottom() - 1.0), Align2::CENTER_BOTTOM, text, font.clone(), theme::MUTED);
            free = x(i) + w / 2.0 + 10.0;
        }
    }

    let main = theme::tint().main;
    let tone = |v: f64| if v < 0.0 { theme::NEGATIVE } else { main };
    // velo fino allo zero: un'unica maglia, senza giunte fra un giorno e l'altro
    let mut wash = egui::Mesh::default();
    for i in 0..n - 1 {
        let (a, b) = (y(values[i]), y(0.0));
        wash.add_colored_rect(egui::Rect::from_min_max(egui::pos2(x(i), a.min(b)), egui::pos2(x(i + 1), a.max(b))), tone(values[i]).gamma_multiply(0.10));
    }
    p.add(Shape::mesh(wash));
    // soglia: solo se non coincide con lo zero, che ha già la sua linea
    if minimum > Decimal::ZERO {
        p.extend(Shape::dashed_line(&[egui::pos2(plot.left(), y(limit)), egui::pos2(plot.right(), y(limit))], Stroke::new(1.5_f32, theme::MUTED), 6.0, 4.0));
        p.text(egui::pos2(plot.right(), y(limit) - 2.0), Align2::RIGHT_BOTTOM, format!("minimo {}", money(limit)), font.clone(), theme::MUTED);
    }
    // gradini, un tratto per ogni cambio di segno
    let mut from = 0;
    while from < n {
        let mut to = from;
        while to + 1 < n && (values[to + 1] < 0.0) == (values[from] < 0.0) {
            to += 1;
        }
        let mut points = Vec::new();
        if from > 0 {
            points.push(egui::pos2(x(from), y(values[from - 1])));
        }
        for (i, v) in values.iter().enumerate().take(to + 1).skip(from) {
            points.push(egui::pos2(x(i), y(*v)));
            points.push(egui::pos2(x((i + 1).min(n - 1)), y(*v)));
        }
        p.add(Shape::line(points, Stroke::new(2.0_f32, tone(values[from]))));
        from = to + 1;
    }

    let dot = |i: usize, color: Color32| {
        let at = egui::pos2(x(i), y(values[i]));
        p.circle_filled(at, 6.0, theme::SURFACE);
        p.circle_filled(at, 4.0, color);
        at
    };
    if let Some(i) = c.days.iter().position(|d| *d == c.lowest) {
        let at = dot(i, tone(values[i]));
        let text = format!("{} il {}", money(values[i]), c.lowest.0.format("%d/%m"));
        let galley = ui.fonts(|t| t.layout_no_wrap(text, FontId::new(12.5, theme::medium_family()), theme::INK));
        // sotto il punto se c'è posto, altrimenti sopra; sempre dentro il grafico
        let ty = if at.y + 8.0 + galley.size().y <= plot.bottom() { at.y + 8.0 } else { at.y - 8.0 - galley.size().y };
        let tx = (at.x - galley.size().x / 2.0).clamp(plot.left() + 4.0, plot.right() - galley.size().x);
        p.rect_filled(egui::Rect::from_min_size(egui::pos2(tx, ty), galley.size()).expand2(egui::vec2(3.0, 1.0)), 3, theme::SURFACE.gamma_multiply(0.85));
        p.galley(egui::pos2(tx, ty), galley, theme::INK);
    }

    if let Some(h) = resp.hover_pos().filter(|h| plot.expand(4.0).contains(*h)) {
        let i = (((h.x - plot.left()) / plot.width() * (n - 1) as f32).round() as usize).min(n - 1);
        p.vline(x(i), plot.y_range(), Stroke::new(1.0_f32, theme::CONTROL));
        dot(i, tone(values[i]));
        let (d, v) = c.days[i];
        egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), egui::Id::new("forecast_tip"), |ui| {
            ui.label(theme::bold(format!("€ {}", eur(v))));
            ui.label(theme::muted(day(d)));
            let of_day: Vec<_> = f.items.iter().zip(ids).filter(|(m, k)| m.date.max(f.today) == d && !skipped.contains(k)).map(|(m, _)| m).collect();
            for m in of_day.iter().take(6) {
                ui.label(format!("{} € {}  {}", if m.amount > Decimal::ZERO { "+" } else { "-" }, eur(m.amount.abs()), widgets::truncate(&describe(m), 60)));
            }
            if of_day.len() > 6 {
                ui.label(theme::muted(if of_day.len() == 7 { "e un altro movimento".to_string() } else { format!("e altri {} movimenti", of_day.len() - 6) }));
            }
        });
    }
}

fn describe(i: &ForecastItem) -> String {
    if i.party_name.trim().is_empty() { i.text.clone() } else { format!("{} - {}", i.party_name.trim(), i.text) }
}

/// Movimenti previsti: togliendo la spunta si prova cosa succede senza.
fn list(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, f: &Forecast, ids: &[i64]) {
    let mut balance = f.start;
    let rows: Vec<Row> = f
        .items
        .iter()
        .zip(ids)
        .map(|(item, key)| {
            let on = !st.skipped.contains(key);
            if on {
                balance += item.amount;
            }
            Row { key: *key, item, on, balance }
        })
        .collect();
    let toggled = std::cell::Cell::new(None);
    let toggled_ref = &toggled;
    let cell = |ui: &mut egui::Ui, v: Decimal, on: bool| {
        if !v.is_zero() {
            right_cell(ui, |ui| {
                ui.label(RichText::new(eur(v)).color(if on { theme::INK } else { theme::MUTED }));
            });
        }
    };
    let cols: Vec<Col<Row>> = vec![
        Col::new("on", "Conta", 60.0, |r: &Row| Val::Bool(r.on)).render(move |ui: &mut egui::Ui, r: &Row| {
            let mut on = r.on;
            if ui.checkbox(&mut on, "").on_hover_text("Togli la spunta per provare: e se non arrivasse?").changed() {
                toggled_ref.set(Some(r.key));
            }
        }),
        Col::new("date", "Previsto il", 90.0, |r: &Row| Val::Date(Some(r.item.date))),
        Col::text("text", "Movimento", 330.0, |r: &Row| r.item.text.clone()),
        Col::text("party", "Cliente o fornitore", 210.0, |r: &Row| r.item.party_name.clone()).group(),
        Col::text("source", "Origine", 100.0, |r: &Row| r.item.source.label().to_string()).group(),
        Col::new("due", "Scadenza", 90.0, |r: &Row| Val::Date(Some(r.item.due))),
        Col::money("in", "Entrata", 110.0, |r: &Row| r.item.amount.max(Decimal::ZERO)).total().render(move |ui: &mut egui::Ui, r: &Row| cell(ui, r.item.amount.max(Decimal::ZERO), r.on)),
        Col::money("out", "Uscita", 110.0, |r: &Row| (-r.item.amount).max(Decimal::ZERO)).total().render(move |ui: &mut egui::Ui, r: &Row| cell(ui, (-r.item.amount).max(Decimal::ZERO), r.on)),
        Col::money("balance", "Saldo", 110.0, |r: &Row| r.balance).render(|ui: &mut egui::Ui, r: &Row| {
            right_cell(ui, |ui| {
                ui.label(RichText::new(eur(r.balance)).color(if r.balance < Decimal::ZERO { theme::NEGATIVE } else { theme::INK }));
            });
        }),
    ];
    theme::split_row(ui, "forecast_list", |ui| {
        ui.label(theme::muted(match rows.len() {
            0 => "nessun movimento previsto".to_string(),
            1 => "1 movimento previsto".to_string(),
            n => format!("{} movimenti previsti · doppio clic per aprire il documento", n),
        }));
    }, |ui| {
        st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &rows, "Previsione di liquidità");
    });
    let h = ui.available_height().max(160.0);
    // il saldo progressivo cambia con le ipotesi
    use std::hash::{Hash, Hasher};
    let mut v = std::collections::hash_map::DefaultHasher::new();
    let mut off: Vec<&i64> = st.skipped.iter().collect();
    off.sort_unstable();
    (st.data.version, off).hash(&mut v);
    st.grid.version = v.finish();
    let ev = st.grid.show(ui, cx.store, &cols, &rows, |r| r.key, h, false, 24.0);
    if let Some(k) = toggled.get() {
        if !st.skipped.remove(&k) {
            st.skipped.insert(k);
        }
    }
    if let Some(d) = ev.opened.and_then(|k| rows.iter().find(|r| r.key == k)).and_then(|r| r.item.document_id) {
        cx.nav.push(Nav::OpenDocument(d));
    }
}

/// Affitti, stipendi, rate: quello che non nasce da un documento.
fn planned_window(ctx: &egui::Context, cx: &mut Ctx, st: &mut State) {
    let Some(Planned { was, list }) = &mut st.planned else { return };
    let (mut open, mut save, mut remove) = (true, false, None);
    theme::window("Entrate e uscite previste").open(&mut open).default_width(820.0).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(ui.available_width().min(820.0));
        ui.label("Affitto, stipendi, rate, contributi: quello che entra o esce senza una fattura registrata. Serve solo alla previsione, non va in prima nota.");
        ui.add_space(8.0);
        if list.is_empty() {
            ui.label(theme::muted("Nessuna voce: scegli un esempio qui sotto o aggiungine una."));
        }
        egui::ScrollArea::vertical().id_salt("planned_rows").max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
            for (n, (income, p)) in list.iter_mut().enumerate() {
                ui.push_id(n, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        widgets::sized(ui, egui::TextEdit::singleline(&mut p.text).hint_text("descrizione"), (ui.available_width() - 612.0).clamp(130.0, 190.0));
                        egui::ComboBox::from_id_salt("kind").width(80.0).selected_text(if *income { "Entrata" } else { "Uscita" }).show_ui(ui, |ui| {
                            ui.selectable_value(income, false, "Uscita");
                            ui.selectable_value(income, true, "Entrata");
                        });
                        ui.label("€");
                        widgets::money_field(ui, "amount", &mut p.amount, 80.0, 2);
                        ui.label("dal");
                        widgets::date_field(ui, "from", &mut p.from);
                        let label = PERIODS.iter().find(|x| x.0 == p.every_months).map(|x| x.1.to_string()).unwrap_or_else(|| format!("ogni {} mesi", p.every_months));
                        egui::ComboBox::from_id_salt("every").width(110.0).selected_text(label).show_ui(ui, |ui| {
                            for (m, t) in PERIODS {
                                ui.selectable_value(&mut p.every_months, m, t);
                            }
                        });
                        if p.every_months > 0 {
                            widgets::opt_date(ui, "until", "fino al", &mut p.until);
                        }
                        if theme::row_button(ui, icon::TRASH, "Togli").clicked() {
                            remove = Some(n);
                        }
                    });
                });
                ui.add_space(2.0);
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if theme::button(ui, icon::PLUS, "Aggiungi").clicked() {
                list.push((false, PlannedFlow::default()));
            }
            for t in IDEAS.iter().filter(|t| !list.iter().any(|(_, p)| p.text.trim() == **t)).collect::<Vec<_>>() {
                if ui.small_button(*t).clicked() {
                    list.push((false, PlannedFlow { text: t.to_string(), ..Default::default() }));
                }
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            save = theme::primary(ui, icon::FLOPPY_DISK, "Salva").clicked();
        });
    });
    if let Some(n) = remove {
        list.remove(n);
    }
    if save {
        let mine: Vec<PlannedFlow> = list.iter().map(|(income, p)| PlannedFlow { text: p.text.trim().to_string(), amount: if *income { p.amount.abs() } else { -p.amount.abs() }, ..p.clone() }).collect();
        // un'altra postazione può averle cambiate mentre la finestra era aperta
        let mut both = false;
        let saved = cx.store.update_forecast_settings(|s| {
            both = s.planned != *was;
            s.planned = merged(was, &mine, &s.planned);
        });
        if let Some(s) = cx.msgs.check(saved, "Entrate e uscite previste salvate") {
            if both {
                cx.msgs.warn("Intanto le entrate e uscite previste erano state cambiate da un'altra postazione: le modifiche sono state unite, controllare l'elenco");
            }
            st.settings = Some((cx.store.generation(), s));
            open = false;
        }
    }
    if !open {
        st.planned = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{headless::Headless, Msgs};
    use openfatt_core::dec;
    use openfatt_store::Store;

    struct Bench {
        store: Store,
        ui: Headless,
        msgs: Msgs,
        nav: Vec<Nav>,
        st: State,
    }

    impl Bench {
        fn new() -> Self {
            let store = Store::open_in_memory().unwrap();
            crate::demo::populate(&store).unwrap();
            Bench { store, ui: Headless::new(), msgs: Msgs::default(), nav: Vec::new(), st: State::default() }
        }
        fn run(&mut self, click: Option<&str>) {
            let Bench { store, ui, msgs, nav, st } = self;
            let mut draw = |x: &egui::Context| {
                egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store, msgs: &mut *msgs, nav: &mut *nav }, st));
            };
            match click {
                Some(t) => ui.click(t, &mut draw),
                None => ui.settle(&mut draw),
            }
        }
    }

    #[test]
    fn previsione_con_avviso_e_ipotesi() {
        let mut b = Bench::new();
        b.run(None);
        assert!(b.ui.shows("Saldo di oggi") && b.ui.shows("Punto più basso") && b.ui.shows("Saldo giorno per giorno"));
        assert!(b.ui.shows("movimenti previsti"));
        // senza una delle entrate il saldo finale scende esattamente di quella
        let today = chrono::Local::now().date_naive();
        let f = b.store.forecast(today, &b.store.forecast_settings().unwrap()).unwrap();
        let ids = keys(&f.items);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len(), "chiavi diverse");
        let (n, item) = f.items.iter().enumerate().find(|(_, i)| i.amount > Decimal::ZERO).unwrap();
        b.st.skipped.insert(ids[n]);
        b.run(None);
        assert!(b.ui.shows("Ipotesi: 1 movimento tolto"));
        assert!(b.ui.shows(&format!("(€ {})", eur(item.amount))));
        b.run(Some("Riconta tutto"));
        assert!(b.st.skipped.is_empty() && !b.ui.shows("Ipotesi:"));
        // un minimo irraggiungibile fa scattare l'avviso
        b.store.update_forecast_settings(|s| s.minimum = dec!(99999999)).unwrap();
        b.run(None);
        assert!(b.ui.shows("Il saldo è già sotto € 99.999.999,00"));
    }

    #[test]
    fn spese_previste_dalla_finestra() {
        let mut b = Bench::new();
        b.run(Some("Entrate e uscite previste"));
        assert!(b.ui.shows("Nessuna voce"));
        b.run(Some("Rata del mutuo"));
        assert_eq!(b.st.planned.as_ref().unwrap().list.len(), 1);
        // senza importo non si salva
        b.run(Some("Salva"));
        assert!(b.st.planned.is_some() && b.store.forecast_settings().unwrap().planned.is_empty());
        b.st.planned.as_mut().unwrap().list[0].1.amount = dec!(900);
        b.run(Some("Salva"));
        assert!(b.st.planned.is_none());
        let saved = b.store.forecast_settings().unwrap().planned;
        assert_eq!((saved[0].text.as_str(), saved[0].amount, saved[0].every_months), ("Rata del mutuo", dec!(-900), 1));
        assert!(b.ui.shows("Entrate e uscite previste (1)"));
    }

    /// Due postazioni insieme: salvare le voci, o cambiare un'opzione, non cancella quello che ha
    /// scritto intanto l'altra.
    #[test]
    fn voci_cambiate_da_due_postazioni() {
        let mut b = Bench::new();
        let flow = |text: &str, amount: i64| PlannedFlow { text: text.into(), amount: Decimal::from(amount), ..Default::default() };
        b.store.update_forecast_settings(|s| s.planned = vec![flow("Affitto", -500), flow("Leasing", -200)]).unwrap();
        b.run(Some("Entrate e uscite previste (2)"));
        // qui si cambia l'affitto; l'altra postazione toglie il leasing, aggiunge gli stipendi e
        // cambia il periodo
        b.st.planned.as_mut().unwrap().list[0].1.amount = dec!(550);
        b.store
            .update_forecast_settings(|s| {
                s.planned = vec![flow("Affitto", -500), flow("Stipendi", -3000)];
                s.days = 180;
            })
            .unwrap();
        b.run(Some("Salva"));
        let s = b.store.forecast_settings().unwrap();
        assert_eq!(s.planned.iter().map(|p| (p.text.as_str(), p.amount)).collect::<Vec<_>>(), [("Affitto", dec!(-550)), ("Stipendi", dec!(-3000))]);
        assert!(s.days == 180 && b.st.planned.is_none() && b.msgs.list.iter().any(|m| m.text.contains("un'altra postazione")));
        // un'opzione cambiata qui lascia stare le altre
        let mut now = s.clone();
        now.use_habits = false;
        now.excluded_accounts.push("Cassa".into());
        b.store.update_forecast_settings(|s| (s.minimum, s.excluded_accounts) = (dec!(1000), vec!["Carta".into()])).unwrap();
        let after = b.store.update_forecast_settings(|x| x.take_options(&s, &now)).unwrap();
        assert_eq!((after.minimum, after.use_habits, after.days), (dec!(1000), false, 180));
        assert!(after.excluded_accounts == ["Cassa", "Carta"] && after.planned.len() == 2);
        b.run(None);
        assert!(b.ui.shows("Entrate e uscite previste (2)"));
    }

    #[test]
    fn tacche_e_date() {
        assert_eq!(ticks(0.0, 900.0), vec![0.0, 250.0, 500.0, 750.0, 1000.0]);
        assert_eq!(ticks(-708.0, 1122.0), vec![-1000.0, -500.0, 0.0, 500.0, 1000.0, 1500.0]);
        let d = |m, g| NaiveDate::from_ymd_opt(2027, m, g).unwrap();
        assert!(is_date_tick(d(1, 4), 31) && !is_date_tick(d(1, 5), 31));
        assert!(is_date_tick(d(1, 15), 91) && is_date_tick(d(4, 1), 731) && !is_date_tick(d(5, 1), 731));
    }
}
