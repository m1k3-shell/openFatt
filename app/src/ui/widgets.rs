//! Componenti riutilizzabili: campi decimali, date, scelta da tabelle di codici,
//! selettori di soggetti, aliquote e pagamenti.

use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, Color32, RichText};
use openfatt_core::codes::CodeTable;
use openfatt_core::model::{Party, PartyRole, PaymentMethod, VatCode, VatRef};
use openfatt_core::money::{fmt_edit, fmt_eur, fmt_it, fmt_it_trim, parse_dec_or_zero, round_dp};
use rust_decimal::Decimal;

pub const RED: Color32 = super::theme::NEGATIVE;
pub const GREEN: Color32 = super::theme::POSITIVE;
pub const ORANGE: Color32 = Color32::from_rgb(0xb4, 0x53, 0x09);
pub const GRAY: Color32 = super::theme::MUTED;

pub fn eur(d: Decimal) -> String {
    fmt_eur(d)
}

/// Campo decimale collegato direttamente a un valore. Il valore cambia solo se si scrive
/// davvero nel campo e solo se il numero è un altro.
///
/// Mentre non si scrive si vede il numero con il separatore delle migliaia ("1.500"); entrando
/// nel campo il separatore sparisce, perché riletto varrebbe come virgola (1,5).
pub fn dec_field(ui: &mut egui::Ui, id: impl std::hash::Hash, value: &mut Decimal, width: f32, max_dp: u32) -> bool {
    number_field(ui, id, value, width, 0, max_dp)
}

/// Come [`dec_field`], per prezzi e importi: sempre con i centesimi ("6,50", "149,00") e, dove
/// servono, con altri decimali.
pub fn money_field(ui: &mut egui::Ui, id: impl std::hash::Hash, value: &mut Decimal, width: f32, max_dp: u32) -> bool {
    number_field(ui, id, value, width, 2, max_dp)
}

fn number_field(ui: &mut egui::Ui, id: impl std::hash::Hash, value: &mut Decimal, width: f32, min_dp: u32, max_dp: u32) -> bool {
    let id = ui.make_persistent_id(id);
    let te = id.with("te");
    let editing = ui.memory(|m| m.has_focus(te));
    let typed: Option<String> = ui.data(|d| d.get_temp(id));
    let mut buf = if editing { typed.unwrap_or_else(|| fmt_edit(*value, max_dp)) } else { fmt_it_trim(*value, min_dp, max_dp) };
    let color = if parse_dec_or_zero(&buf).is_some() { ui.visuals().text_color() } else { RED };
    let r = sized_as(ui, egui::TextEdit::singleline(&mut buf).id(te).horizontal_align(egui::Align::RIGHT).text_color(color), width);
    choose_on_click(ui, &r);
    if !editing {
        // entrato (e magari già scritto) in questo fotogramma: i punti sono quelli delle migliaia
        buf = buf.replace('.', "");
    }
    let mut changed = false;
    if r.changed() {
        if let Some(v) = parse_dec_or_zero(&buf).map(|v| round_dp(v, max_dp)) {
            changed = v != *value;
            *value = v;
        }
    }
    let focused = r.has_focus();
    ui.data_mut(|d| if focused { d.insert_temp(id, buf) } else { d.remove::<String>(id) });
    changed
}

/// Porta il cursore nel campo di [`dec_field`] con lo stesso `id`, con il numero già scelto:
/// si scrive subito quello nuovo.
pub fn focus_dec_field(ui: &mut egui::Ui, id: impl std::hash::Hash) {
    let te = ui.make_persistent_id(id).with("te");
    ui.memory_mut(|m| m.request_focus(te));
    choose_all(ui.ctx(), te);
}

/// Entrando con un clic in un campo numerico il numero è già scelto e si scrive subito quello
/// nuovo; un altro clic mette il cursore fra le cifre.
pub fn choose_on_click(ui: &egui::Ui, field: &egui::Response) {
    let entered = field.id.with("entrato");
    if field.gained_focus() {
        ui.data_mut(|d| d.insert_temp(entered, true));
    }
    if ui.data(|d| d.get_temp::<bool>(entered)).is_some() && !ui.input(|i| i.pointer.any_down()) {
        if field.clicked() {
            choose_all(ui.ctx(), field.id);
        }
        ui.data_mut(|d| d.remove::<bool>(entered));
    }
}

/// Sceglie tutto il testo di un campo.
fn choose_all(ctx: &egui::Context, field: egui::Id) {
    let mut st = egui::text_edit::TextEditState::load(ctx, field).unwrap_or_default();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(100_000))));
    st.store(ctx, field);
}

/// Arrivando in un campo con Tab il suo testo è già scelto, come in ogni programma di Windows:
/// si scrive e si sostituisce. egui lascia invece il cursore in fondo, e un 5 scritto su un
/// prezzo di 149 lo farebbe diventare 1495. Va chiamata all'inizio di ogni fotogramma; un testo
/// di più righe resta com'è, perché una lettera non cancelli una nota intera.
pub fn choose_on_tab(ctx: &egui::Context) {
    #[derive(Clone, Copy, Default)]
    struct Last {
        field: Option<egui::Id>,
        /// Fotogrammi in cui il campo raggiunto con Tab può ancora comparire.
        wait: u8,
    }
    let key = egui::Id::new("campo_raggiunto");
    let last: Last = ctx.data(|d| d.get_temp(key)).unwrap_or_default();
    let field = ctx.memory(|m| m.focused());
    let tab = ctx.input(|i| i.key_pressed(egui::Key::Tab));
    if let Some(id) = field.filter(|_| last.wait > 0 && field != last.field) {
        let one_line = ctx.read_response(id).is_some_and(|r| r.rect.height() < 34.0);
        if one_line && egui::text_edit::TextEditState::load(ctx, id).is_some() {
            choose_all(ctx, id);
        }
    }
    if tab {
        // la scelta si vede nel fotogramma dopo
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(key, Last { field, wait: if tab { 2 } else { last.wait.saturating_sub(1) } }));
}

/// Campo di testo largo `width` (il testo, senza i margini) anche in una griglia. Lì egui dà a un
/// campo al massimo la larghezza che la colonna aveva prima: se nella colonna non c'è niente di
/// più largo resta minuscolo (un indirizzo sotto la parola «Indirizzo» si scriveva in 55 punti).
/// Dove invece non c'è proprio posto (il banco in una finestra stretta) il campo si stringe.
pub fn sized(ui: &mut egui::Ui, field: egui::TextEdit, width: f32) -> egui::Response {
    // il nome è quello che avrebbe comunque: detto prima resta lo stesso nei due casi qui sotto.
    // Una griglia si assesta al secondo disegno, e cambiando nome il campo perderebbe il cursore
    let id = ui.next_auto_id();
    sized_as(ui, field.id(id), width)
}

/// Come [`sized`], per un campo che ha già un nome suo.
pub fn sized_as(ui: &mut egui::Ui, field: egui::TextEdit, width: f32) -> egui::Response {
    let to_edge = ui.max_rect().right() - ui.cursor().left();
    let full = (width + 8.0).min(to_edge);
    if ui.available_width() + 0.5 >= full {
        return ui.add(field.desired_width(width));
    }
    let height = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
    ui.add_sized([full, height], field)
}

/// Intestazioni di una piccola tabella (`egui::Grid`), compresa la fine della riga: ">" davanti al
/// nome mette l'intestazione a destra, sopra i suoi importi ([`right`]).
///
/// L'ultima colonna di una griglia si prende tutta la larghezza rimasta: se contiene importi la
/// griglia va dichiarata con una colonna in più, altrimenti finiscono lontani dal resto.
pub fn heads(ui: &mut egui::Ui, names: &[&str]) {
    for h in names {
        let text = |t: &str| super::theme::medium(t).size(12.5).color(super::theme::MUTED);
        match h.strip_prefix('>') {
            Some(h) => {
                right(ui, text(h));
            }
            None => {
                ui.label(text(h));
            }
        }
    }
    ui.end_row();
}

/// Testo a destra in una cella di una piccola tabella: importi e quantità restano incolonnati.
pub fn right(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    let mut r = None;
    super::grid::right_cell(ui, |ui| r = Some(ui.label(text)));
    r.expect("la cella disegna sempre il testo")
}

/// Conto di cassa o di banca: si scrive (anche uno nuovo) o si sceglie fra quelli già usati.
pub fn account_field(ui: &mut egui::Ui, value: &mut String, accounts: &[String], width: f32) {
    ui.horizontal(|ui| {
        sized(ui, egui::TextEdit::singleline(value).hint_text("Cassa, Banca..."), width);
        super::theme::menu(ui, super::theme::icon::CARET_DOWN, |ui| {
            for a in accounts {
                if ui.button(a).clicked() {
                    *value = a.clone();
                    ui.close_menu();
                }
            }
        });
    });
}

/// "2026-03-31 18:30:00" (come nell'archivio) -> "31/03/2026 18:30".
pub fn moment(s: &str) -> String {
    match chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
        Ok(t) => t.format("%d/%m/%Y %H:%M").to_string(),
        Err(_) => match NaiveDate::parse_from_str(s.get(..10).unwrap_or(s), "%Y-%m-%d") {
            Ok(d) => format!("{} {}", d.format("%d/%m/%Y"), s.get(11..16).unwrap_or_default()).trim().to_string(),
            Err(_) => s.to_string(),
        },
    }
}

/// Dimensione di un file: "820 KB", "4,1 MB".
pub fn file_size(bytes: u64) -> String {
    const MB: u64 = 1 << 20;
    if bytes >= MB {
        format!("{} MB", fmt_it(Decimal::from(bytes) / Decimal::from(MB), 1))
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

/// Riquadro con un importo.
pub fn figure(ui: &mut egui::Ui, label: &str, value: String, color: Color32) {
    let font = egui::FontId::new(17.0, super::theme::bold_family());
    let wide = ui.fonts(|f| f.layout_no_wrap(value.clone(), font.clone(), color).size().x);
    let small = ui.fonts(|f| f.layout_no_wrap(label.to_string(), egui::FontId::proportional(12.5), color).size().x);
    ui.allocate_ui_with_layout(egui::vec2(wide.max(small).max(84.0) + 14.0, 40.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(super::theme::muted(label).size(12.5));
        ui.label(RichText::new(value).font(font).color(color));
    });
}

/// Data scritta a mano: "31/12/2026", "31.12.26", "311226", "31/12" (dell'anno di `base`),
/// "31" (del mese di `base`), "oggi".
pub fn parse_date(text: &str, base: NaiveDate, today: NaiveDate) -> Option<NaiveDate> {
    let t = text.trim().to_lowercase();
    if t == "oggi" {
        return Some(today);
    }
    if !t.chars().all(|c| c.is_ascii_digit() || "/-. ".contains(c)) {
        return None;
    }
    let mut parts: Vec<&str> = t.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).collect();
    if let [p] = parts[..] {
        parts = match p.len() {
            1 | 2 => vec![p],
            4 => vec![&p[..2], &p[2..]],
            6 | 8 => vec![&p[..2], &p[2..4], &p[4..]],
            _ => return None,
        };
    }
    let year = |y: &str| -> Option<i32> {
        let n: i32 = y.parse().ok()?;
        match y.len() {
            4 => (1900..=2199).contains(&n).then_some(n),
            // "85" è il 1985: due cifre non vanno più di vent'anni avanti
            2 => Some(if 2000 + n > today.year() + 20 { 1900 + n } else { 2000 + n }),
            _ => None,
        }
    };
    let num = |s: &str| s.parse::<u32>().ok();
    match parts[..] {
        [d] => base.with_day(num(d)?),
        [d, m] => NaiveDate::from_ymd_opt(base.year(), num(m)?, num(d)?),
        [y, m, d] if y.len() == 4 => NaiveDate::from_ymd_opt(year(y)?, num(m)?, num(d)?),
        [d, m, y] => NaiveDate::from_ymd_opt(year(y)?, num(m)?, num(d)?),
        _ => None,
    }
}

/// La data è scritta per intero, con l'anno di quattro cifre: vale subito, senza aspettare
/// l'uscita dal campo.
fn whole_date(text: &str) -> bool {
    let digits = text.chars().filter(|c| c.is_ascii_digit()).count();
    digits == 8 || (digits >= 6 && text.trim().rsplit(|c: char| !c.is_ascii_digit()).next().is_some_and(|y| y.len() == 4) && text.trim().len() > digits)
}

/// Data: si scrive ("31/12", "3112", "31", "oggi") oppure si sceglie dal calendario; con le
/// frecce su e giù si va avanti e indietro di un giorno.
pub fn date_field(ui: &mut egui::Ui, id: &str, d: &mut NaiveDate) -> bool {
    const SHOWN: &str = "%d/%m/%Y";
    let before = *d;
    let te = ui.make_persistent_id((id, "data scritta"));
    let today = chrono::Local::now().date_naive();
    let editing = ui.memory(|m| m.has_focus(te));
    let typed: Option<String> = ui.data(|x| x.get_temp(te));
    let mut buf = typed.filter(|_| editing).unwrap_or_else(|| d.format(SHOWN).to_string());
    if editing {
        let step = ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i64 - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i64);
        if step != 0 {
            let from = parse_date(&buf, *d, today).unwrap_or(*d);
            *d = from.checked_add_signed(chrono::Duration::days(step)).unwrap_or(from);
            buf = d.format(SHOWN).to_string();
        }
    }
    let width = date_width(ui);
    let field = |ui: &mut egui::Ui, d: &mut NaiveDate, buf: &mut String| {
        let color = if editing && parse_date(buf, *d, today).is_none() { RED } else { ui.visuals().text_color() };
        let out = egui::TextEdit::singleline(buf).id(te).desired_width(width).text_color(color).show(ui);
        let r = out.response.on_hover_text("Si può scrivere: 31/12/2026, 31/12, 3112, solo il giorno, oppure \"oggi\". Frecce su e giù: un giorno avanti o indietro.");
        if r.gained_focus() {
            // entrando si sceglie tutto: si scrive subito la data nuova
            let mut st = out.state;
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(buf.chars().count()))));
            st.store(ui.ctx(), te);
        }
        // il valore cambia uscendo dal campo, con la data completa o prima di una scorciatoia
        // (Ctrl+S salva quello che si vede)
        let now = r.lost_focus() || r.changed() && whole_date(buf) || editing && ui.input(|i| i.modifiers.command);
        if now {
            if let Some(v) = parse_date(buf, *d, today) {
                *d = v;
            }
        }
        let focused = r.has_focus();
        ui.data_mut(|x| if focused { x.insert_temp(te, buf.clone()) } else { x.remove::<String>(te) });
    };
    let picker = |ui: &mut egui::Ui, d: &mut NaiveDate| {
        super::calendar::button(ui, te, d);
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        // nelle righe allineate a destra gli elementi si mettono da destra a sinistra
        if ui.layout().prefer_right_to_left() {
            picker(ui, d);
            field(ui, d, &mut buf);
        } else {
            field(ui, d, &mut buf);
            picker(ui, d);
        }
    });
    before != *d
}

/// Elenco di voci scritte in un campo solo, separate da uno dei caratteri `seps` (varianti,
/// numeri di serie). Mentre si scrive il testo resta com'è: le voci si leggono da lì, quindi
/// virgole e spazi non spariscono sotto le dita. Invio (anche quello del lettore) passa alla
/// voce successiva.
pub fn list_field(ui: &mut egui::Ui, id: impl std::hash::Hash, items: &mut Vec<String>, seps: &[char], width: f32, hint: &str, color: Color32) -> bool {
    let te = ui.make_persistent_id(("elenco scritto", id));
    let editing = ui.memory(|m| m.has_focus(te));
    let typed: Option<String> = ui.data(|d| d.get_temp(te));
    let mut buf = typed.filter(|_| editing).unwrap_or_else(|| items.join(", "));
    let out = egui::TextEdit::singleline(&mut buf).id(te).desired_width(width).hint_text(hint).text_color(color).show(ui);
    let r = out.response;
    let mut changed = false;
    let mut read = |buf: &str| {
        let list: Vec<String> = buf.split(|c| seps.contains(&c)).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        if list != *items {
            *items = list;
            changed = true;
        }
    };
    if r.changed() {
        read(&buf);
    }
    let mut focused = r.has_focus();
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !buf.trim().is_empty() {
        let rest = buf.trim_end().trim_end_matches(seps).trim_end().to_string();
        buf = format!("{}{} ", rest, seps.first().copied().unwrap_or(','));
        let end = egui::text::CCursor::new(buf.chars().count());
        let mut st = out.state;
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        st.store(ui.ctx(), te);
        r.request_focus();
        focused = true;
    }
    ui.data_mut(|d| if focused { d.insert_temp(te, buf) } else { d.remove::<String>(te) });
    changed
}

/// Larghezza del testo di una data: dieci cifre del carattere in uso, più il cursore.
fn date_width(ui: &egui::Ui) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.fonts(|f| ('0'..='9').map(|c| f.glyph_width(&font, c)).fold(0.0, f32::max) * 8.0 + f.glyph_width(&font, '/') * 2.0).ceil() + 3.0
}

/// Data facoltativa: una casella e, quando è spuntata, la data. Vero quando cambia.
pub fn opt_date_field(ui: &mut egui::Ui, id: &str, d: &mut Option<NaiveDate>) -> bool {
    opt_date(ui, id, "", d)
}

/// Data facoltativa con il suo nome accanto alla casella: "☐ Fino al 31/12/2026". È un elemento
/// solo: in una tabella di campi resta nella sua colonna, nelle barre va a capo tutto insieme.
pub fn opt_date(ui: &mut egui::Ui, id: &str, name: &str, d: &mut Option<NaiveDate>) -> bool {
    let before = *d;
    let gap = 6.0;
    let (body, button) = (egui::TextStyle::Body.resolve(ui.style()), egui::TextStyle::Button.resolve(ui.style()));
    let s = ui.spacing();
    let (row, icon, icon_gap, padding) = (s.interact_size.y, s.icon_width, s.icon_spacing, s.button_padding.x);
    let text = |t: &str, f: &egui::FontId| ui.fonts(|x| x.layout_no_wrap(t.to_string(), f.clone(), Color32::BLACK).size().x);
    let check = if name.is_empty() { icon.max(row) } else { (icon + icon_gap + text(name, &button)).max(40.0) };
    let date = date_width(ui) + 8.0 + 2.0 + text(super::theme::icon::CALENDAR_BLANK, &body).max(row) + 2.0 * padding;
    let width = check + if d.is_some() { gap + date } else { 0.0 };
    super::theme::room_for(ui, width);
    ui.allocate_ui_with_layout(egui::vec2(width, row), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let mut on = d.is_some();
        if ui.checkbox(&mut on, name).changed() {
            *d = if on { Some(chrono::Local::now().date_naive()) } else { None };
        }
        if let Some(v) = d {
            date_field(ui, id, v);
        }
    });
    before != *d
}

/// Numero da trascinare o da scrivere, con la virgola per i decimali.
pub fn drag<N: egui::emath::Numeric>(v: &mut N) -> egui::DragValue<'_> {
    egui::DragValue::new(v)
        .custom_formatter(|n, decimals| egui::emath::format_with_decimals_in_range(n, decimals).replace('.', ","))
        .custom_parser(|s| s.trim().replace(',', ".").parse().ok())
}

/// Griglia di quattro colonne (nome, campo, nome, campo): due campi per riga, uno solo quando la
/// finestra è stretta.
pub struct Rows {
    single: bool,
    n: usize,
}

impl Rows {
    pub fn new(ui: &egui::Ui) -> Self {
        Rows { single: ui.ctx().screen_rect().width() < 960.0, n: 0 }
    }

    /// Dopo ogni campo: a capo quando la riga è piena.
    pub fn next(&mut self, ui: &mut egui::Ui) {
        self.n += 1;
        if self.single || self.n % 2 == 0 {
            ui.end_row();
        }
    }
}

/// Anno, con le frecce per passare al precedente e al successivo. Vero quando cambia.
pub fn year_field(ui: &mut egui::Ui, year: &mut i32) -> bool {
    let before = *year;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if super::theme::row_button(ui, super::theme::icon::CARET_LEFT, "Anno precedente").clicked() {
            *year -= 1;
        }
        ui.add(egui::DragValue::new(year).speed(0.05));
        if super::theme::row_button(ui, super::theme::icon::CARET_RIGHT, "Anno successivo").clicked() {
            *year += 1;
        }
    });
    *year = (*year).clamp(2000, 2100);
    *year != before
}

/// Selezione da una tabella di codici ufficiali.
pub fn code_combo(ui: &mut egui::Ui, id: &str, value: &mut String, table: CodeTable, width: f32, allow_empty: bool) -> bool {
    let before = value.clone();
    let text = if value.is_empty() { "-".to_string() } else { format!("{} {}", value, openfatt_core::codes::describe(table, value)) };
    egui::ComboBox::from_id_salt(id).width(width).selected_text(truncate(&text, 48)).show_ui(ui, |ui| {
        if allow_empty {
            ui.selectable_value(value, String::new(), "-");
        }
        for (c, d) in table {
            ui.selectable_value(value, c.to_string(), format!("{} {}", c, d));
        }
    });
    before != *value
}

pub fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

pub use openfatt_core::count;

/// Scelta dell'aliquota IVA fra quelle in archivio.
pub fn vat_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, vat: &mut VatRef, vats: &[VatCode], width: f32) -> bool {
    let before = vat.clone();
    egui::ComboBox::from_id_salt(id).width(width).selected_text(vat.label()).show_ui(ui, |ui| {
        for v in vats.iter().filter(|v| v.active) {
            let sel = vat.vat_id == Some(v.id) || (vat.vat_id.is_none() && vat.rate == v.rate && vat.natura == v.natura);
            if ui.selectable_label(sel, format!("{}  {}", v.code, v.description)).clicked() {
                *vat = VatRef::from_code(v);
            }
        }
    });
    before != *vat
}

pub fn payment_combo(ui: &mut egui::Ui, id: &str, value: &mut Option<i64>, payments: &[PaymentMethod], width: f32) -> bool {
    let before = *value;
    let text = value.and_then(|id| payments.iter().find(|p| p.id == id)).map(|p| p.name.clone()).unwrap_or_else(|| "-".into());
    egui::ComboBox::from_id_salt(id).width(width).selected_text(text).show_ui(ui, |ui| {
        ui.selectable_value(value, None, "-");
        for p in payments.iter().filter(|p| p.active) {
            ui.selectable_value(value, Some(p.id), &p.name);
        }
    });
    before != *value
}

/// Categorie degli articoli, rilette solo quando l'archivio cambia.
pub fn product_categories(ctx: &egui::Context, store: &openfatt_store::Store) -> std::sync::Arc<Vec<String>> {
    super::memo(ctx, "categorie_articoli", store.generation(), (), || store.product_categories().unwrap_or_default()).0
}

/// Articoli per una tendina di scelta. L'elenco si rilegge quando cambiano la ricerca o
/// l'archivio, non a ogni disegno: con migliaia di articoli il programma andrebbe a scatti.
pub fn found_products(ctx: &egui::Context, store: &openfatt_store::Store, id: &str, text: &str, limit: usize) -> std::sync::Arc<Vec<openfatt_core::model::Product>> {
    let settled = super::settled(ctx, (id, "articoli cercati"), text);
    super::memo(ctx, (id, "articoli trovati"), store.generation(), (settled.clone(), limit), || store.products_page(&settled, false, limit).unwrap_or_default()).0
}

/// Articoli che corrispondono al testo, i più vicini prima: chi ha il codice o la descrizione
/// che comincia così viene prima di chi contiene la parola in mezzo.
pub fn closest_products(store: &openfatt_store::Store, text: &str, limit: usize) -> Vec<openfatt_core::model::Product> {
    use openfatt_core::find::fold;
    let mut list = store.products_page(text, false, limit * 8).unwrap_or_default();
    let q = fold(text.trim());
    list.sort_by_key(|p| {
        let (code, desc) = (fold(&p.code), fold(&p.description));
        if code == q || p.barcode == text.trim() {
            0
        } else if code.starts_with(&q) {
            1
        } else if desc.starts_with(&q) {
            2
        } else {
            3
        }
    });
    list.truncate(limit);
    list
}

/// Stato della tendina di [`product_field`].
#[derive(Clone, Default)]
struct Proposed {
    /// Si è scritto qualcosa da quando il cursore è nel campo.
    typed: bool,
    open: bool,
    /// Il puntatore è sulla tendina: resta aperta anche se il clic toglie il cursore.
    hot: bool,
    sel: Option<usize>,
}

/// Il campo `id` si comporta come se ci si fosse appena scritto (collaudi).
#[cfg(any(test, feature = "strumenti-prova"))]
pub fn product_field_typed(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.insert_temp(id.with("articoli proposti"), Proposed { typed: true, ..Default::default() }));
}

/// Campo di una riga di documento che propone gli articoli mentre si scrive (codice, codice a
/// barre o parole della descrizione): frecce e Invio, o un clic, per scegliere. Chi non
/// sceglie niente tiene il testo che ha scritto. `cost`: mostra il prezzo di acquisto.
pub fn product_field(ui: &mut egui::Ui, store: &openfatt_store::Store, id: egui::Id, text: &mut String, width: f32, propose: bool, cost: bool) -> (egui::Response, Option<openfatt_core::model::Product>) {
    type State = Proposed;
    const ROWS: usize = 8;
    let key = id.with("articoli proposti");
    let mut st: State = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let (mut step, mut enter) = (0i64, false);
    if st.open && ui.memory(|m| m.has_focus(id)) {
        ui.input_mut(|i| {
            use egui::{Key, Modifiers};
            step = i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as i64 - i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as i64;
            enter = (st.sel.is_some() || step != 0) && i.consume_key(Modifiers::NONE, Key::Enter);
        });
    }
    let r = ui.add_sized([width, 20.0], egui::TextEdit::singleline(text).id(id));
    if r.changed() {
        st.typed = true;
        st.sel = None;
    }
    let live = text.trim().to_string();
    let here = r.has_focus() || (st.open && st.hot);
    let list = if propose && st.typed && here && live.chars().count() >= 2 && ui.is_rect_visible(r.rect) {
        let settled = super::settled(ui.ctx(), key, &live);
        super::memo(ui.ctx(), key, store.generation(), settled.clone(), || if settled.chars().count() < 2 { Vec::new() } else { closest_products(store, &settled, ROWS) }).0
    } else {
        Default::default()
    };
    if list.is_empty() {
        let keep = st.typed && here;
        ui.data_mut(|d| if keep { d.insert_temp(key, State { typed: true, ..Default::default() }) } else { d.remove::<State>(key) });
        return (r, None);
    }
    st.open = true;
    if step != 0 {
        let n = list.len() as i64;
        st.sel = Some(match st.sel {
            Some(s) => (s as i64 + step).rem_euclid(n) as usize,
            None if step > 0 => ((step - 1) % n) as usize,
            None => (n + step.max(-n)) as usize,
        });
    }
    let mut chosen = if enter { st.sel.and_then(|s| list.get(s)).cloned() } else { None };
    let screen = ui.ctx().screen_rect();
    let row_h = 26.0;
    let w = 460.0_f32.min(screen.width() - 32.0);
    let h = list.len() as f32 * row_h + 34.0;
    // sotto il campo, o sopra se in fondo non c'è posto
    let below = r.rect.bottom() + 4.0;
    let above = r.rect.top() - h - 4.0;
    let pos = egui::pos2(r.rect.left().min(screen.right() - w - 20.0).max(8.0), if below + h > screen.bottom() && above > screen.top() { above } else { below });
    let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
    let shown = egui::Area::new(id.with("tendina")).order(egui::Order::Foreground).fixed_pos(pos).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            use super::theme::{self, INK, MUTED};
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (n, p) in list.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, row_h), egui::Sense::click());
                if st.sel == Some(n) {
                    ui.painter().rect_filled(rect, 4, theme::RAISED);
                }
                let line = |text: String, font: egui::FontId, color: Color32, width: f32| {
                    let mut job = egui::text::LayoutJob::single_section(text, egui::TextFormat { font_id: font, color, ..Default::default() });
                    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
                    ui.fonts(|f| f.layout_job(job))
                };
                let font = egui::FontId::proportional(13.5);
                let price = line(format!("€ {}", eur(if cost { p.cost } else { p.price })), font.clone(), INK, 110.0);
                let code = line(p.code.clone(), egui::FontId::new(13.5, theme::medium_family()), INK, 110.0);
                let desc = line(p.description.clone(), font, MUTED, (w - 134.0 - price.size().x - 14.0).max(20.0));
                let y = |g: &egui::Galley| rect.center().y - g.size().y / 2.0;
                let p = ui.painter();
                p.galley(egui::pos2(rect.left() + 8.0, y(&code)), code.clone(), INK);
                p.galley(egui::pos2(rect.left() + 126.0, y(&desc)), desc.clone(), MUTED);
                p.galley(egui::pos2(rect.right() - 8.0 - price.size().x, y(&price)), price.clone(), INK);
                if resp.hovered() && moved {
                    st.sel = Some(n);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    chosen = Some(list[n].clone());
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("  Frecce e Invio, o un clic, per scegliere l'articolo").size(11.0).color(MUTED));
        });
    });
    st.hot = shown.response.contains_pointer();
    if chosen.is_some() {
        r.surrender_focus();
        ui.data_mut(|d| d.remove::<State>(key));
    } else {
        ui.data_mut(|d| d.insert_temp(key, st));
    }
    (r, chosen)
}

/// Selettore di cliente/fornitore con ricerca. Restituisce il soggetto scelto.
///
/// L'elenco a tendina contiene tutti i soggetti (scorre anche con migliaia di nomi: si
/// disegnano solo le righe visibili) e si restringe scrivendo nome, P.IVA o città;
/// Invio sceglie il primo, le frecce scorrono l'elenco.
pub fn party_picker(ui: &mut egui::Ui, store: &openfatt_store::Store, id: &str, current: &str, role: Option<PartyRole>, width: f32) -> Option<Party> {
    party_picker_or_new(ui, store, id, current, role, width, false)
}

/// Come [`party_picker`]; con `can_add`, se nessuno corrisponde al nome cercato, lo si può
/// aggiungere all'anagrafica senza lasciare il documento.
pub fn party_picker_or_new(ui: &mut egui::Ui, store: &openfatt_store::Store, id: &str, current: &str, role: Option<PartyRole>, width: f32, can_add: bool) -> Option<Party> {
    let popup_id = ui.make_persistent_id((id, "popup"));
    let search_id = ui.make_persistent_id((id, "search"));
    let cursor_id = ui.make_persistent_id((id, "cursor"));
    let open = ui.memory(|m| m.is_popup_open(popup_id));
    // pulsante come una casella a tendina
    let text = if current.is_empty() { RichText::new("scegli...").color(GRAY) } else { RichText::new(truncate(current, 50)) };
    let resp = ui.add(egui::Button::new(text).min_size(egui::vec2(width, 0.0)).shortcut_text(if open { super::theme::icon::CARET_UP } else { super::theme::icon::CARET_DOWN }));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
        ui.data_mut(|d| {
            d.insert_temp(search_id, String::new());
            d.insert_temp(cursor_id, 0usize);
        });
    }
    let mut chosen = None;
    egui::popup_below_widget(ui, popup_id, &resp, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        let w = width.max(420.0);
        ui.set_width(w);
        let mut search: String = ui.data_mut(|d| d.get_temp(search_id)).unwrap_or_default();
        let mut cursor: usize = ui.data_mut(|d| d.get_temp(cursor_id)).unwrap_or(0);
        let te = ui.add(egui::TextEdit::singleline(&mut search).hint_text("cerca nome, P.IVA, città...").desired_width(w - 8.0));
        if !te.has_focus() {
            te.request_focus();
        }
        if te.changed() {
            cursor = 0;
        }
        // l'elenco si rilegge solo quando cambiano la ricerca o l'archivio
        let settled = super::settled(ui.ctx(), (id, "party_search"), &search);
        let role_key = role.map(|r| format!("{:?}", r)).unwrap_or_default();
        let (list, _) = super::memo(ui.ctx(), (id, "party_list"), store.generation(), (settled.clone(), role_key), || {
            store.parties(&openfatt_store::PartyFilter { role, search: settled.clone(), include_inactive: false }).unwrap_or_default()
        });
        let n = list.len();
        let (down, up, enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if down && cursor + 1 < n {
            cursor += 1;
        }
        if up && cursor > 0 {
            cursor -= 1;
        }
        if enter {
            if settled == search {
                chosen = list.get(cursor.min(n.saturating_sub(1))).cloned();
            } else {
                // Invio arrivato prima che l'elenco seguisse le ultime lettere
                chosen = store.parties(&openfatt_store::PartyFilter { role, search: search.clone(), include_inactive: false }).unwrap_or_default().into_iter().next();
            }
        }
        if esc {
            ui.memory_mut(|m| m.close_popup());
        }
        ui.label(RichText::new(match n {
            0 => "Nessun risultato".to_string(),
            1 => "1 soggetto".to_string(),
            n if settled.trim().is_empty() => format!("{} soggetti: scrivi per restringere l'elenco", n),
            n => format!("{} soggetti trovati", n),
        }).size(12.0).color(GRAY));
        if can_add && settled == search && !search.trim().is_empty() && !list.iter().any(|p| p.display_name().eq_ignore_ascii_case(search.trim())) {
            let what = if role == Some(PartyRole::Supplier) { "fornitore" } else { "cliente" };
            let failed: Option<String> = ui.data(|d| d.get_temp(search_id.with("errore")));
            if super::theme::button(ui, super::theme::icon::USER_PLUS, &format!("Nuovo {}: {}", what, truncate(search.trim(), 32))).on_hover_text("Lo aggiunge all'anagrafica con questo nome (o partita IVA); gli altri dati si completano dalla sua scheda").clicked() {
                let text = search.trim();
                let vat = text.trim_start_matches("IT").trim();
                let mut p = Party { role: role.unwrap_or(PartyRole::Customer), ..Default::default() };
                if openfatt_core::fiscal::partita_iva_valida(vat) {
                    p.vat_number = vat.to_string();
                    p.name = format!("Partita IVA {}", vat);
                } else {
                    p.name = text.to_string();
                }
                match store.save_party(&p) {
                    Ok(p) => chosen = Some(p),
                    Err(e) => ui.data_mut(|d| d.insert_temp(search_id.with("errore"), e.to_string())),
                }
            }
            if let Some(e) = failed {
                ui.label(RichText::new(e).size(12.0).color(RED));
            }
        }
        let row_h = 22.0;
        let mut area = egui::ScrollArea::vertical().id_salt((id, "party_scroll")).max_height(420.0).auto_shrink([false, true]);
        if down || up {
            // tiene la riga scelta con le frecce dentro l'area visibile
            area = area.vertical_scroll_offset((cursor as f32 * (row_h + ui.spacing().item_spacing.y) - 160.0).max(0.0));
        }
        area.show_rows(ui, row_h, n, |ui, range| {
            for i in range {
                let p = &list[i];
                let fiscal = if p.vat_number.is_empty() { &p.tax_code } else { &p.vat_number };
                let (rect, r) = ui.allocate_exact_size(egui::vec2(w - 16.0, row_h), egui::Sense::click());
                if i == cursor {
                    ui.painter().rect_filled(rect, 4, ui.visuals().selection.bg_fill);
                }
                let painter = ui.painter_at(rect);
                let font = egui::FontId::proportional(14.0);
                let g = painter.layout_no_wrap(p.display_name(), font.clone(), super::theme::INK);
                let name_w = g.size().x;
                painter.galley(egui::pos2(rect.left() + 8.0, rect.center().y - g.size().y / 2.0), g, super::theme::INK);
                let rest = format!("{}  {}", p.city, fiscal);
                painter.text(egui::pos2(rect.left() + 8.0 + name_w + 14.0, rect.center().y), egui::Align2::LEFT_CENTER, rest.trim(), egui::FontId::proportional(12.5), GRAY);
                if r.clicked() {
                    chosen = Some(p.clone());
                }
                if r.hovered() {
                    cursor = i;
                }
            }
        });
        ui.data_mut(|d| {
            d.insert_temp(search_id, search);
            d.insert_temp(cursor_id, cursor);
        });
    });
    if chosen.is_some() {
        ui.memory_mut(|m| m.close_popup());
        ui.data_mut(|d| d.remove::<String>(search_id.with("errore")));
    }
    chosen
}

pub fn status_color(code: &str) -> Color32 {
    match code {
        "CONSEGNATA" | "ACCETTATA" | "REGISTRATA" | "DECORRENZA_TERMINI" | "MANCATA_CONSEGNA" | "NON_RECAPITABILE" => GREEN,
        "SCARTATA" | "RIFIUTATA" => RED,
        "INVIATA" | "DA_INVIARE" | "RICEVUTA" => ORANGE,
        _ => GRAY,
    }
}

/// Scelta di un magazzino ("" = predefinito se `allow_default`).
pub fn warehouse_combo(ui: &mut egui::Ui, id: &str, value: &mut String, warehouses: &[openfatt_core::model::Warehouse], allow_default: bool, width: f32) -> bool {
    let before = value.clone();
    let default_name = warehouses.iter().find(|w| w.is_default).map(|w| w.name.clone()).unwrap_or_default();
    let text = if value.is_empty() { format!("{} (predefinito)", default_name) } else { value.clone() };
    egui::ComboBox::from_id_salt(id).width(width).selected_text(text).show_ui(ui, |ui| {
        if allow_default {
            ui.selectable_value(value, String::new(), format!("{} (predefinito)", default_name));
        }
        for w in warehouses.iter().filter(|w| w.active) {
            ui.selectable_value(value, w.name.clone(), &w.name);
        }
    });
    before != *value
}

/// Lavoro lungo in corso: copre il programma, che resta vivo (la finestra si sposta, l'orologio
/// gira) ma non si può usare finché non finisce.
pub fn working(ctx: &egui::Context, title: &str, text: &str) {
    super::theme::modal(ctx, title, 380.0, |ui| {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.add_space(4.0);
            ui.add(egui::Label::new(text).wrap());
        });
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}

/// Lavoro che ferma la finestra per qualche secondo e si fa tutto insieme: prima si mostra
/// l'avviso, poi si lavora. `true` quando l'avviso è già sullo schermo ed è il momento di farlo.
pub fn ready_to_work(ctx: &egui::Context, title: &str, text: &str) -> bool {
    let id = egui::Id::new(("lavoro_lungo", title));
    let now = ctx.cumulative_pass_nr();
    // il fotogramma in cui è comparso; uno vecchio è di un lavoro già finito
    let kept: Option<(u64, u64)> = ctx.data(|d| d.get_temp(id)).filter(|k: &(u64, u64)| k.1 + 1 >= now);
    let since = kept.map(|k| k.0).unwrap_or(now);
    ctx.data_mut(|d| d.insert_temp(id, (since, now)));
    working(ctx, title, text);
    now >= since + 2
}

/// Finestra di conferma: restituisce Some(true) se confermato, Some(false) se annullato.
/// Esc annulla; Invio conferma, ma non quello di un lettore di codici a barre (arriva insieme
/// a un testo) né quello che ha appena aperto la finestra.
pub fn confirm(ctx: &egui::Context, title: &str, text: &str) -> Option<bool> {
    const QUIET: f64 = 0.4;
    let mut out = None;
    let id = egui::Id::new(("conferma", title, text));
    // da quando la finestra è ferma ad aspettare una risposta (ultimo testo arrivato, o apertura)
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    let kept: Option<(f64, u64)> = ctx.data(|d| d.get_temp(id)).filter(|k: &(f64, u64)| k.1 + 1 >= frame);
    if let (None, Some(f)) = (kept, ctx.memory(|m| m.focused())) {
        // appena aperta: quello che si batte non deve finire nel campo rimasto sotto
        ctx.memory_mut(|m| m.surrender_focus(f));
    }
    let typed = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_))));
    let since = kept.map(|k| k.0).filter(|_| !typed).unwrap_or(now);
    ctx.data_mut(|d| d.insert_temp(id, (since, frame)));
    let (enter, esc) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    if esc {
        out = Some(false);
    } else if enter && now - since > QUIET && ctx.memory(|m| m.focused()).is_none() {
        out = Some(true);
    }
    super::theme::modal(ctx, title, 440.0, |ui| {
        egui::ScrollArea::vertical().max_height((ctx.screen_rect().height() - 200.0).max(80.0)).show(ui, |ui| ui.label(text));
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if super::theme::primary(ui, super::theme::icon::CHECK, "Conferma").clicked() {
                out = Some(true);
            }
            if super::theme::button(ui, super::theme::icon::X, "Annulla").clicked() {
                out = Some(false);
            }
        });
    });
    if out.is_some() {
        // la prossima volta si ricomincia da capo
        ctx.data_mut(|d| d.remove::<(f64, u64)>(id));
    }
    out
}

/// Chiede conferma prima di un'operazione che non si può annullare. `ask` è (id, domanda) nel
/// momento in cui la si chiede; restituisce l'id quando l'utente dice di sì.
/// Va chiamata a ogni fotogramma, fuori dall'elenco.
pub fn ask_first(ctx: &egui::Context, title: &str, ask: Option<(i64, String)>) -> Option<i64> {
    let key = egui::Id::new(("da confermare", title));
    let frame = ctx.cumulative_pass_nr();
    let kept: Option<(i64, String, u64)> = ctx.data(|d| d.get_temp(key));
    // rimasta in sospeso cambiando schermata: non ricompare da sola più tardi
    let (id, text) = ask.or_else(|| kept.filter(|k| k.2 + 1 >= frame).map(|k| (k.0, k.1)))?;
    ctx.data_mut(|d| d.insert_temp(key, (id, text.clone(), frame)));
    let yes = confirm(ctx, title, &text)?;
    ctx.data_mut(|d| d.remove::<(i64, String, u64)>(key));
    yes.then_some(id)
}

#[cfg(test)]
mod tests_campi {
    use super::*;
    use crate::ui::headless::Headless;
    use rust_decimal_macros::dec;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn key(k: egui::Key) -> Vec<egui::Event> {
        let e = |pressed| egui::Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        vec![e(true), e(false)]
    }

    #[test]
    fn date_scritte_a_mano() {
        let (base, today) = (day(2026, 12, 15), day(2026, 12, 27));
        let p = |t: &str| parse_date(t, base, today);
        for (t, want) in [
            ("31/12/2026", day(2026, 12, 31)),
            ("1.2.27", day(2027, 2, 1)),
            ("2027-02-01", day(2027, 2, 1)),
            ("310127", day(2027, 1, 31)),
            ("31012027", day(2027, 1, 31)),
            ("5/1", day(2026, 1, 5)),
            ("0501", day(2026, 1, 5)),
            ("7", day(2026, 12, 7)),
            (" Oggi ", today),
            ("3/5/85", day(1985, 5, 3)),
        ] {
            assert_eq!(p(t), Some(want), "{}", t);
        }
        for t in ["", "31/02/2026", "32", "aa/bb", "1/2/3/4", "13/13", "123", "12/12/126"] {
            assert_eq!(p(t), None, "{}", t);
        }
        // con l'anno a metà ("12/12/20") non vale ancora: si aspetta l'uscita dal campo
        assert!(whole_date("31/12/2026") && whole_date("31122026") && !whole_date("12/12/20") && !whole_date("12/12/202") && !whole_date("122026"));
    }

    #[test]
    fn la_data_si_scrive_nel_campo() {
        let mut d = day(2026, 12, 15);
        let mut ui = Headless::new();
        let draw = |c: &egui::Context, d: &mut NaiveDate| {
            egui::CentralPanel::default().show(c, |ui| date_field(ui, "prova", d));
        };
        ui.click("15/12/2026", &mut |c| draw(c, &mut d));
        ui.type_text("31/01/2027", &mut |c| draw(c, &mut d));
        assert_eq!(d, day(2027, 1, 31), "entrando si sostituisce tutto");
        // frecce: un giorno alla volta, anche a cavallo del mese
        ui.frame(key(egui::Key::ArrowUp), &mut |c| draw(c, &mut d));
        assert_eq!(d, day(2027, 2, 1));
        ui.frame(key(egui::Key::ArrowDown), &mut |c| draw(c, &mut d));
        ui.frame(key(egui::Key::ArrowDown), &mut |c| draw(c, &mut d));
        assert_eq!(d, day(2027, 1, 30));
        ui.frame(key(egui::Key::Enter), &mut |c| draw(c, &mut d));
        // una data che non esiste: si torna a quella di prima
        ui.click("30/01/2027", &mut |c| draw(c, &mut d));
        ui.type_text("31/02", &mut |c| draw(c, &mut d));
        ui.frame(key(egui::Key::Enter), &mut |c| draw(c, &mut d));
        ui.settle(&mut |c| draw(c, &mut d));
        assert!(d == day(2027, 1, 30) && ui.shows("30/01/2027"));
        ui.click("30/01/2027", &mut |c| draw(c, &mut d));
        ui.type_text("5", &mut |c| draw(c, &mut d));
        ui.frame(key(egui::Key::Enter), &mut |c| draw(c, &mut d));
        ui.settle(&mut |c| draw(c, &mut d));
        assert!(d == day(2027, 1, 5) && ui.shows("05/01/2027"));
    }

    /// Passare in un campo da 1.500 senza scrivere niente non lo cambia (il punto delle
    /// migliaia riletto come virgola lo farebbe diventare 1,5).
    #[test]
    fn numero_attraversato() {
        let mut v = dec!(1500);
        let mut ui = Headless::new();
        let draw = |c: &egui::Context, v: &mut Decimal| {
            egui::CentralPanel::default().show(c, |ui| dec_field(ui, "n", v, 90.0, 2));
        };
        ui.click("1.500", &mut |c| draw(c, &mut v));
        ui.frame(key(egui::Key::Enter), &mut |c| draw(c, &mut v));
        ui.settle(&mut |c| draw(c, &mut v));
        assert_eq!(v, dec!(1500));
        // con un clic il numero è già scelto: si scrive e si sostituisce
        ui.click("1.500", &mut |c| draw(c, &mut v));
        ui.type_text("27", &mut |c| draw(c, &mut v));
        assert_eq!(v, dec!(27));
        // un altro clic mette il cursore fra le cifre, per correggerne una
        ui.click("27", &mut |c| draw(c, &mut v));
        ui.type_text("0", &mut |c| draw(c, &mut v));
        assert!([dec!(270), dec!(207), dec!(27)].contains(&v), "{}", v);
    }

    /// Passando da un campo all'altro con Tab si scrive il numero nuovo senza cancellare prima
    /// quello vecchio, avanti e indietro; una nota di più righe non si sostituisce con una
    /// lettera, e un clic mette il cursore dove si è cliccato.
    #[test]
    fn con_tab_si_sostituisce() {
        let (mut price, mut cost, mut name, mut note) = (dec!(149), dec!(1500.5), String::from("Sedia"), String::from("Prima riga\nseconda riga"));
        let mut ui = Headless::new();
        macro_rules! draw {
            () => {
                &mut |c: &egui::Context| {
                    choose_on_tab(c);
                    egui::CentralPanel::default().show(c, |ui| {
                        sized(ui, egui::TextEdit::singleline(&mut name), 200.0);
                        money_field(ui, "prezzo", &mut price, 90.0, 4);
                        money_field(ui, "costo", &mut cost, 90.0, 4);
                        ui.add(egui::TextEdit::multiline(&mut note).desired_rows(3));
                    });
                }
            };
        }
        let tab = |shift: bool| {
            let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
            vec![egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers }]
        };
        ui.settle(draw!());
        assert!(ui.shows("149,00") && ui.shows("1.500,50"), "gli importi hanno i centesimi");
        ui.click("Sedia", draw!());
        ui.frame(tab(false), draw!());
        ui.type_text("5", draw!());
        assert_eq!(price, dec!(5));
        ui.frame(tab(false), draw!());
        ui.type_text("7,25", draw!());
        assert_eq!(cost, dec!(7.25));
        ui.frame(tab(true), draw!());
        ui.type_text("8", draw!());
        assert_eq!(price, dec!(8));
        ui.frame(tab(true), draw!());
        ui.type_text("Tavolo", draw!());
        assert_eq!(name, "Tavolo");
        for _ in 0..3 {
            ui.frame(tab(false), draw!());
            ui.settle(draw!());
        }
        ui.type_text("X", draw!());
        assert!(note.len() == 24 && note.contains("riga"), "la nota resta: {}", note);
        ui.settle(draw!());
        ui.click("Tavolo", draw!());
        ui.type_text("X", draw!());
        assert!(name.len() == 7 && name.contains('X'), "con un clic si scrive in mezzo: {}", name);
        assert_eq!((price, cost), (dec!(8), dec!(7.25)));
    }

    /// Le eliminazioni che non si annullano: prima la domanda, poi l'operazione. Una domanda
    /// lasciata a metà cambiando schermata non ricompare più tardi.
    #[test]
    fn prima_si_chiede() {
        let (mut ui, mut done, mut ask) = (Headless::new(), Vec::new(), None);
        let mut note = String::from("nota");
        let mut draw = |c: &egui::Context, ask: &mut Option<(i64, String)>, done: &mut Vec<i64>| {
            egui::CentralPanel::default().show(c, |ui| {
                ui.text_edit_singleline(&mut note);
                done.extend(ask_first(ui.ctx(), "Elimina movimento", ask.take()));
            });
        };
        // il cursore è in un campo: la finestra lo toglie da lì
        ui.click("nota", &mut |c| draw(c, &mut ask, &mut done));
        assert!(ui.ctx.memory(|m| m.focused()).is_some());
        ask = Some((7, "Eliminare il movimento «Cancelleria»?".into()));
        ui.settle(&mut |c| draw(c, &mut ask, &mut done));
        assert!(ui.shows("Elimina movimento") && ui.shows("«Cancelleria»") && done.is_empty());
        assert!(ui.ctx.memory(|m| m.focused()).is_none());
        ui.click("Annulla", &mut |c| draw(c, &mut ask, &mut done));
        assert!(!ui.shows("Elimina movimento") && done.is_empty());
        // Invio risponde di sì
        ask = Some((8, "Eliminare?".into()));
        ui.settle(&mut |c| draw(c, &mut ask, &mut done));
        ui.frame(key(egui::Key::Enter), &mut |c| draw(c, &mut ask, &mut done));
        assert_eq!(done, [8]);
        // domanda aperta, poi un'altra schermata per un momento
        ask = Some((9, "Eliminare?".into()));
        ui.settle(&mut |c| draw(c, &mut ask, &mut done));
        ui.settle(&mut |c| {
            egui::CentralPanel::default().show(c, |ui| ui.label("altra schermata"));
        });
        ui.settle(&mut |c| draw(c, &mut ask, &mut done));
        assert!(!ui.shows("Elimina movimento"));
        assert_eq!(done, [8]);
        assert_eq!(note, "nota");
    }

    /// Varianti e numeri di serie: si scrive lettera per lettera come verrebbe naturale.
    #[test]
    fn elenco_scritto_a_mano() {
        let mut v: Vec<String> = vec!["S".into()];
        let mut ui = Headless::new();
        let draw = |c: &egui::Context, v: &mut Vec<String>| {
            egui::CentralPanel::default().show(c, |ui| list_field(ui, "l", v, &[',', ';'], 300.0, "scrivere qui", ui.visuals().text_color()));
        };
        ui.click("S", &mut |c| draw(c, &mut v));
        ui.frame(key(egui::Key::End), &mut |c| draw(c, &mut v));
        for ch in ", Blu notte; Verde".chars() {
            ui.frame(vec![egui::Event::Text(ch.to_string())], &mut |c| draw(c, &mut v));
        }
        assert_eq!(v, ["S", "Blu notte", "Verde"]);
        assert!(ui.shows("S, Blu notte; Verde"), "il testo resta com'è stato scritto");
        // con il lettore: un codice dopo l'altro
        ui.scan("SN001", &mut |c| draw(c, &mut v));
        ui.scan("SN002", &mut |c| draw(c, &mut v));
        assert_eq!(v, ["S", "Blu notte", "VerdeSN001", "SN002"]);
        v.clear();
        let mut ui = Headless::new();
        ui.click("scrivere qui", &mut |c| draw(c, &mut v));
        for code in ["SN001", "SN002", "SN003"] {
            ui.scan(code, &mut |c| draw(c, &mut v));
        }
        assert_eq!(v, ["SN001", "SN002", "SN003"]);
    }

    /// Scelta del cliente: Invio subito dopo aver scritto sceglie quello scritto (prima il primo
    /// dell'elenco non ancora aggiornato), e un nome nuovo si aggiunge da lì.
    #[test]
    fn cliente_scelto_e_nuovo() {
        let store = openfatt_store::Store::open_in_memory().unwrap();
        for n in ["Alfa", "Beta", "Zeta"] {
            store.save_party(&Party { name: n.into(), ..Default::default() }).unwrap();
        }
        let mut got: Option<Party> = None;
        let mut ui = Headless::new();
        let draw = |c: &egui::Context, got: &mut Option<Party>| {
            egui::CentralPanel::default().show(c, |ui| {
                if let Some(p) = party_picker_or_new(ui, &store, "p", "", Some(PartyRole::Customer), 300.0, true) {
                    *got = Some(p);
                }
            });
        };
        ui.click("scegli...", &mut |c| draw(c, &mut got));
        ui.scan("Zeta", &mut |c| draw(c, &mut got));
        assert_eq!(got.take().unwrap().name, "Zeta");
        ui.click("scegli...", &mut |c| draw(c, &mut got));
        ui.type_text("Gamma Srl", &mut |c| draw(c, &mut got));
        assert!(ui.shows("Nessun risultato"));
        ui.click("Nuovo cliente: Gamma Srl", &mut |c| draw(c, &mut got));
        let p = got.take().unwrap();
        assert!(p.id != 0 && p.name == "Gamma Srl" && p.role == PartyRole::Customer);
        assert_eq!(store.parties(&Default::default()).unwrap().len(), 4);
        ui.click("scegli...", &mut |c| draw(c, &mut got));
        ui.type_text("01234567897", &mut |c| draw(c, &mut got));
        ui.click("Nuovo cliente: 01234567897", &mut |c| draw(c, &mut got));
        assert_eq!(got.unwrap().vat_number, "01234567897");
    }

    /// In una griglia un campo resta largo quanto chiesto anche sotto un'intestazione corta, e il
    /// cursore dato al primo disegno resta lì mentre la griglia si assesta.
    #[test]
    fn campo_largo_in_una_griglia() {
        let (mut city, mut first) = (String::new(), true);
        let mut wide = Vec::new();
        let mut ui = Headless::new();
        macro_rules! draw {
            () => {
                &mut |c: &egui::Context| {
                    egui::CentralPanel::default().show(c, |ui| {
                        egui::Grid::new("sedi").num_columns(3).show(ui, |ui| {
                            for h in ["N.", "Città", ""] {
                                ui.label(h);
                            }
                            ui.end_row();
                            ui.label("1");
                            let r = sized(ui, egui::TextEdit::singleline(&mut city), 170.0);
                            if std::mem::take(&mut first) {
                                r.request_focus();
                            }
                            wide.push(r.rect.width());
                            ui.label("fine");
                            ui.end_row();
                        });
                    });
                }
            };
        }
        ui.settle(draw!());
        ui.type_text("Trento", draw!());
        assert!(wide.iter().all(|w| (*w - 170.0).abs() < 1.0), "{:?}", wide);
        assert_eq!(city, "Trento");
    }

    /// Conferma da tastiera: Invio sì, Esc no; il lettore di codici a barre non conferma mai.
    #[test]
    fn conferma_da_tastiera() {
        let mut ui = Headless::new();
        let got = std::cell::Cell::new(None);
        let open = std::cell::Cell::new(false);
        let mut draw = |c: &egui::Context| {
            if open.get() {
                if let Some(r) = confirm(c, "Eliminare?", "Eliminare la riga?") {
                    got.set(Some(r));
                    open.set(false);
                }
            }
        };
        // l'Invio che apre la finestra non la conferma
        open.set(true);
        ui.frame(key(egui::Key::Enter), &mut draw);
        assert_eq!(got.get(), None);
        ui.scan("8001234567890", &mut draw);
        assert_eq!(got.get(), None, "lettura con la pistola");
        ui.frame(key(egui::Key::Enter), &mut draw);
        assert_eq!(got.take(), Some(true));
        open.set(true);
        ui.settle(&mut draw);
        ui.frame(key(egui::Key::Escape), &mut draw);
        assert_eq!(got.take(), Some(false));
        // riaperta più tardi: ricomincia da capo
        open.set(true);
        ui.frame(key(egui::Key::Enter), &mut draw);
        assert_eq!(got.get(), None);
    }
}
