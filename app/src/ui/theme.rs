//! Aspetto dell'applicazione: caratteri, colori, pulsanti e componenti comuni.
//!
//! Ogni sezione del programma ha un suo colore (`Section`): lo prendono le icone della barra,
//! la barra del titolo, il pulsante principale, le schede scelte e la riga selezionata, così
//! si riconosce a colpo d'occhio dove ci si trova. Rosso, verde e arancio restano per gli stati.
//! Carattere Geist (SIL OFL 1.1) con le cifre tabulari rese predefinite, così gli
//! importi restano incolonnati; icone Phosphor (MIT) tramite `egui-phosphor`.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Response, RichText, Sense, Stroke, TextStyle, Ui, Vec2,
};
pub use egui_phosphor::regular as icon;
use openfatt_store::EInvoiceStatus;

pub const GROUND: Color32 = Color32::from_rgb(0xf2, 0xf4, 0xf7);
pub const SURFACE: Color32 = Color32::WHITE;
pub const RAISED: Color32 = Color32::from_rgb(0xf6, 0xf7, 0xf9);
pub const ACTIVE: Color32 = Color32::from_rgb(0xe4, 0xe7, 0xec);
pub const BORDER: Color32 = Color32::from_rgb(0xe3, 0xe6, 0xea);
pub const RULE: Color32 = Color32::from_rgb(0xee, 0xf0, 0xf3);
pub const CONTROL: Color32 = Color32::from_rgb(0xcf, 0xd4, 0xdb);
pub const INK: Color32 = Color32::from_rgb(0x0a, 0x0a, 0x0a);
pub const INK_SOFT: Color32 = Color32::from_rgb(0x33, 0x37, 0x3d);
pub const MUTED: Color32 = Color32::from_rgb(0x5e, 0x63, 0x6b);
pub const PRIMARY: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
pub const ACCENT: Color32 = Color32::from_rgb(0x1d, 0x5f, 0xbf);
pub const POSITIVE: Color32 = Color32::from_rgb(0x2e, 0x7d, 0x32);
pub const NEGATIVE: Color32 = Color32::from_rgb(0xc4, 0x24, 0x2a);
pub const WARNING: Color32 = Color32::from_rgb(0x92, 0x40, 0x0e);
pub const TRACK: Color32 = Color32::from_rgb(0xdf, 0xe3, 0xe8);
pub const CHART_MUTED: Color32 = Color32::from_rgb(0xc3, 0xc8, 0xcf);
/// Sfondo dell'avviso di nuova versione.
pub const CURRENT: Color32 = Color32::from_rgb(0xd6, 0xe6, 0xfa);

/// Sezioni del programma, ognuna con il suo colore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Start,
    Customers,
    Suppliers,
    Products,
    Sales,
    Purchases,
    EInvoice,
    Payments,
    Stock,
    Counter,
    Agenda,
    Analysis,
    Tools,
    Options,
    Archives,
}

/// Le tinte di una sezione, ricavate dal colore principale.
#[derive(Debug, Clone, Copy)]
pub struct Tint {
    /// pieno: pulsante principale, icone, riga selezionata (testo bianco sopra)
    pub main: Color32,
    /// scuro: titoli e collegamenti
    pub dark: Color32,
    /// chiaro: scheda scelta, pulsante corrente della barra
    pub soft: Color32,
    /// chiarissimo: barra del titolo, intestazioni delle tabelle
    pub tint: Color32,
    /// appena accennato: passaggio del mouse
    pub hover: Color32,
}

/// Colori scelti dall'utente per le sezioni (finestra "Aspetto"); `None` = predefinito.
static OVERRIDES: std::sync::RwLock<[Option<Color32>; 15]> = std::sync::RwLock::new([None; 15]);

// Dimensione della finestra del programma (aggiornata a ogni fotogramma): le finestre di
// dialogo la usano per non superarla. È del thread che disegna (nel programma ce n'è uno
// solo; nelle prove ognuna ha la sua finestra e non si disturbano a vicenda).
thread_local! {
    static SCREEN: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((1920.0, 1080.0)) };
}

pub fn set_screen(size: Vec2) {
    SCREEN.with(|s| s.set((size.x, size.y)));
}

/// Finestra di dialogo del programma. Sugli schermi grandi è una finestra normale; se lo
/// schermo è basso o stretto non lo supera e il contenuto scorre al suo interno (altrimenti
/// la parte in basso, con i pulsanti, finirebbe fuori dallo schermo).
pub fn window<'a>(title: impl Into<egui::WidgetText>) -> egui::Window<'a> {
    let (w, h) = SCREEN.with(|s| s.get());
    let small_h = h < 760.0;
    let small_w = w < 1100.0;
    // mai più grande dello schermo (al contenuto si aggiungono barra del titolo e margini)
    let win = egui::Window::new(title).constrain(true).max_width((w - 40.0).max(260.0)).max_height((h - 120.0).max(160.0));
    if small_h || small_w {
        win.scroll([small_w, small_h])
    } else {
        win
    }
}

impl Section {
    pub const ALL: [Section; 15] = [
        Section::Start,
        Section::Counter,
        Section::Customers,
        Section::Suppliers,
        Section::Products,
        Section::Sales,
        Section::Purchases,
        Section::EInvoice,
        Section::Payments,
        Section::Stock,
        Section::Agenda,
        Section::Analysis,
        Section::Tools,
        Section::Options,
        Section::Archives,
    ];

    /// Codice stabile (per salvare i colori scelti).
    pub fn code(self) -> &'static str {
        match self {
            Section::Start => "start",
            Section::Customers => "clienti",
            Section::Suppliers => "fornitori",
            Section::Products => "prodotti",
            Section::Sales => "vendite",
            Section::Purchases => "acquisti",
            Section::EInvoice => "fatture_elettroniche",
            Section::Payments => "pagamenti",
            Section::Stock => "magazzino",
            Section::Counter => "banco",
            Section::Agenda => "agenda",
            Section::Analysis => "analisi",
            Section::Tools => "strumenti",
            Section::Options => "opzioni",
            Section::Archives => "archivi",
        }
    }

    pub fn from_code(c: &str) -> Option<Section> {
        Section::ALL.into_iter().find(|s| s.code() == c)
    }

    pub fn label(self) -> &'static str {
        match self {
            Section::Start => "HOME",
            Section::Customers => "Clienti",
            Section::Suppliers => "Fornitori",
            Section::Products => "Prodotti",
            Section::Sales => "Documenti di vendita",
            Section::Purchases => "Documenti di acquisto",
            Section::EInvoice => "Fatture elettroniche",
            Section::Payments => "Pagamenti",
            Section::Stock => "Magazzino",
            Section::Counter => "Banco",
            Section::Agenda => "Agenda",
            Section::Analysis => "Analisi",
            Section::Tools => "Strumenti",
            Section::Options => "Opzioni",
            Section::Archives => "Archivi",
        }
    }

    /// Colore della sezione: quello scelto dall'utente o il predefinito.
    pub fn main(self) -> Color32 {
        if let Some(c) = OVERRIDES.read().ok().and_then(|o| o[self as usize]) {
            return c;
        }
        self.default_main()
    }

    /// Colore predefinito della sezione.
    pub fn default_main(self) -> Color32 {
        let (r, g, b) = match self {
            Section::Start => (0x36, 0x4f, 0xc7),
            Section::Customers => (0x0c, 0x85, 0x99),
            Section::Suppliers | Section::Purchases => (0xc2, 0x41, 0x0c),
            Section::Products => (0x86, 0x2e, 0x9c),
            Section::Sales => (0x19, 0x71, 0xc2),
            Section::EInvoice => (0x5f, 0x3d, 0xc4),
            Section::Payments => (0x2f, 0x7d, 0x32),
            Section::Stock => (0xa8, 0x5d, 0x00),
            Section::Counter => (0xc2, 0x25, 0x5c),
            Section::Agenda => (0x08, 0x7f, 0x5b),
            Section::Analysis => (0xa6, 0x1e, 0x4d),
            Section::Tools => (0x49, 0x5a, 0x6e),
            Section::Options => (0x5c, 0x63, 0x70),
            Section::Archives => (0x7a, 0x52, 0x30),
        };
        Color32::from_rgb(r, g, b)
    }
    pub fn tint(self) -> Tint {
        let m = self.main();
        Tint { main: m, dark: mix(m, Color32::BLACK, 0.28), soft: mix(Color32::WHITE, m, 0.17), tint: mix(Color32::WHITE, m, 0.09), hover: mix(Color32::WHITE, m, 0.06) }
    }
    /// Icona della sezione (barra del titolo).
    pub fn icon(self) -> &'static str {
        match self {
            Section::Start => icon::HOUSE,
            Section::Customers => icon::USERS,
            Section::Suppliers => icon::TRUCK,
            Section::Products => icon::PACKAGE,
            Section::Sales => icon::FILES,
            Section::Purchases => icon::SHOPPING_CART,
            Section::EInvoice => icon::PAPER_PLANE_TILT,
            Section::Payments => icon::CURRENCY_CIRCLE_DOLLAR,
            Section::Stock => icon::WAREHOUSE,
            Section::Counter => icon::CASH_REGISTER,
            Section::Agenda => icon::CALENDAR_BLANK,
            Section::Analysis => icon::CHART_LINE_UP,
            Section::Tools => icon::WRENCH,
            Section::Options => icon::GEAR_SIX,
            Section::Archives => icon::FOLDER_OPEN,
        }
    }
}

/// Imposta i colori scelti dall'utente (le sezioni non elencate tornano al predefinito)
/// e fa ridisegnare lo stile della sezione corrente.
pub fn set_colors(ctx: &egui::Context, colors: &[(Section, Color32)]) {
    let mut next = [None; 15];
    for (s, c) in colors {
        next[*s as usize] = Some(readable(*c));
    }
    let changed = OVERRIDES.read().map(|o| *o != next).unwrap_or(true);
    if let Ok(mut o) = OVERRIDES.write() {
        *o = next;
    }
    if changed {
        ctx.data_mut(|d| d.remove::<Section>(egui::Id::new("theme_section")));
        ctx.request_repaint();
    }
}

/// Luminanza relativa (WCAG) di un colore.
fn luminance(c: Color32) -> f32 {
    let f = |x: u8| {
        let v = x as f32 / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// Scurisce un colore troppo chiaro finché il testo bianco sopra resta leggibile
/// (contrasto almeno 4:1, come serve a pulsanti e righe selezionate).
pub fn readable(c: Color32) -> Color32 {
    let mut c = Color32::from_rgb(c.r(), c.g(), c.b());
    for _ in 0..40 {
        if luminance(c) <= 0.21 {
            break;
        }
        c = mix(c, Color32::BLACK, 0.06);
    }
    c
}

/// Miscela di due colori (`t` = quota del secondo).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

thread_local! {
    static SECTION: std::cell::Cell<Section> = const { std::cell::Cell::new(Section::Start) };
}

/// Sezione della schermata che si sta disegnando.
pub fn section() -> Section {
    SECTION.with(|s| s.get())
}
/// Tinte della sezione corrente.
pub fn tint() -> Tint {
    section().tint()
}
/// Disegna `f` con i colori di un'altra sezione (schede rapide, menu della barra).
pub fn with_section<R>(s: Section, f: impl FnOnce() -> R) -> R {
    let old = SECTION.with(|c| c.replace(s));
    let r = f();
    SECTION.with(|c| c.set(old));
    r
}

/// Imposta la sezione corrente e adegua i colori di egui (schede scelte, selezioni,
/// collegamenti). Lo stile si cambia solo quando cambia la sezione.
pub fn set_section(ctx: &egui::Context, s: Section) {
    SECTION.with(|c| c.set(s));
    let id = egui::Id::new("theme_section");
    if ctx.data(|d| d.get_temp::<Section>(id)) == Some(s) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    let t = s.tint();
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.selection.bg_fill = t.soft;
        v.selection.stroke = Stroke::new(1.0_f32, t.dark);
        v.hyperlink_color = t.dark;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, mix(t.main, Color32::WHITE, 0.45));
    });
}

// ---------------------------------------------------------------------------- movimento

static MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Accende o spegne le animazioni (preferenza della postazione; sempre spente nelle build di
/// prova e durante le misure dei tempi, così schermate e tempi restano ripetibili).
pub fn set_motion(on: bool) {
    MOTION.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn motion() -> bool {
    MOTION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Durata di un'animazione in secondi (0 con le animazioni spente).
pub fn anim(secs: f32) -> f32 {
    if motion() {
        secs
    } else {
        0.0
    }
}

/// Andamento che rallenta alla fine (parte veloce, si posa dolcemente).
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Rettangolo che scivola verso `target` quando questo cambia (indicatore della sezione
/// corrente nella barra). Chiede di ridisegnare solo mentre si muove.
pub fn glide(ctx: &egui::Context, id: egui::Id, target: egui::Rect, secs: f32) -> egui::Rect {
    #[derive(Clone, Copy)]
    struct Glide {
        from: egui::Rect,
        to: egui::Rect,
        t0: f64,
    }
    let now = ctx.input(|i| i.time);
    let dur = anim(secs) as f64;
    let mut g = ctx.data(|d| d.get_temp::<Glide>(id)).unwrap_or(Glide { from: target, to: target, t0: now - 10.0 });
    let at = |g: &Glide| {
        if dur <= 0.0 {
            return g.to;
        }
        let e = ease_out(((now - g.t0) / dur) as f32);
        let l = |a: f32, b: f32| a + (b - a) * e;
        egui::Rect::from_min_max(egui::pos2(l(g.from.left(), g.to.left()), l(g.from.top(), g.to.top())), egui::pos2(l(g.from.right(), g.to.right()), l(g.from.bottom(), g.to.bottom())))
    };
    if g.to != target {
        g = Glide { from: at(&g), to: target, t0: now };
    }
    ctx.data_mut(|d| d.insert_temp(id, g));
    if dur > 0.0 && now - g.t0 < dur {
        ctx.request_repaint();
    }
    at(&g)
}

/// Fondo della finestra, appena tinto del colore della sezione.
pub fn ground() -> Color32 {
    mix(GROUND, tint().main, 0.035)
}

const GEIST_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Geist-Regular.ttf");
const GEIST_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Geist-Medium.ttf");
const GEIST_BOLD: &[u8] = include_bytes!("../../assets/fonts/Geist-Bold.ttf");

pub fn medium_family() -> FontFamily {
    FontFamily::Name("medium".into())
}
pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}
/// Testo a peso medio (titoli di schede, voci di menu, pulsanti).
pub fn medium(t: impl Into<String>) -> RichText {
    RichText::new(t).family(medium_family()).color(INK)
}
/// Testo in grassetto (titoli di schermata, importi principali).
pub fn bold(t: impl Into<String>) -> RichText {
    RichText::new(t).family(bold_family()).color(INK)
}
pub fn muted(t: impl Into<String>) -> RichText {
    RichText::new(t).color(MUTED)
}

/// Caratteri, colori e misure dell'intera applicazione.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("geist".into(), FontData::from_static(GEIST_REGULAR).into());
    fonts.font_data.insert("geist-medium".into(), FontData::from_static(GEIST_MEDIUM).into());
    fonts.font_data.insert("geist-bold".into(), FontData::from_static(GEIST_BOLD).into());
    fonts.font_data.insert("phosphor".into(), egui_phosphor::Variant::Regular.font_data().into());
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let fam = |first: &str| -> Vec<String> {
        let mut v = vec![first.to_string(), "phosphor".to_string()];
        v.extend(defaults.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Proportional, fam("geist"));
    fonts.families.insert(medium_family(), fam("geist-medium"));
    fonts.families.insert(bold_family(), fam("geist-bold"));
    if let Some(m) = fonts.families.get_mut(&FontFamily::Monospace) {
        m.push("phosphor".into());
    }
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.0, medium_family())),
        (TextStyle::Heading, FontId::new(20.0, bold_family())),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    let sp = &mut style.spacing;
    sp.item_spacing = Vec2::new(6.0, 5.0);
    sp.button_padding = Vec2::new(9.0, 3.0);
    sp.interact_size = Vec2::new(40.0, 24.0);
    sp.window_margin = Margin::same(12);
    sp.menu_margin = Margin::same(6);
    sp.combo_height = 320.0;
    sp.icon_width = 16.0;
    sp.icon_width_inner = 10.0;
    sp.icon_spacing = 6.0;
    sp.scroll.bar_width = 8.0;

    let mut v = egui::Visuals::light();
    v.panel_fill = GROUND;
    v.window_fill = SURFACE;
    v.extreme_bg_color = SURFACE;
    v.faint_bg_color = RAISED;
    v.code_bg_color = RAISED;
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = WARNING;
    v.error_fg_color = NEGATIVE;
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(28) };
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(24) };
    v.selection.bg_fill = Color32::from_rgb(0xe1, 0xe7, 0xf0);
    v.selection.stroke = Stroke::new(1.0_f32, INK);
    v.text_cursor.stroke = Stroke::new(2.0_f32, INK);
    v.striped = false;
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    let r = CornerRadius::same(3);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = SURFACE;
    w.noninteractive.weak_bg_fill = SURFACE;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, INK);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = SURFACE;
    w.inactive.weak_bg_fill = SURFACE;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, CONTROL);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, INK);
    w.inactive.corner_radius = r;
    w.inactive.expansion = 0.0;
    w.hovered.bg_fill = RAISED;
    w.hovered.weak_bg_fill = RAISED;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0xb4, 0xbb, 0xc5));
    w.hovered.fg_stroke = Stroke::new(1.5_f32, INK);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = ACTIVE;
    w.active.weak_bg_fill = ACTIVE;
    w.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0xa9, 0xb1, 0xbc));
    w.active.fg_stroke = Stroke::new(1.5_f32, INK);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open.bg_fill = ACTIVE;
    w.open.weak_bg_fill = ACTIVE;
    w.open.bg_stroke = Stroke::new(1.0_f32, CONTROL);
    w.open.fg_stroke = Stroke::new(1.0_f32, INK);
    w.open.corner_radius = r;
    style.visuals = v;
    // le etichette non intercettano il clic: nelle tabelle si clicca tutta la riga
    // (il testo resta copiabile dai campi di modifica)
    style.interaction.selectable_labels = false;
    // tema chiaro sempre: all'avvio egui non conosce ancora il tema di sistema e
    // applicherebbe lo stile a quello scuro di riserva
    ctx.set_theme(egui::ThemePreference::Light);
    let style = std::sync::Arc::new(style);
    ctx.set_style_of(egui::Theme::Light, style.clone());
    ctx.set_style_of(egui::Theme::Dark, style);
}

fn label(icon: &str, text: &str) -> String {
    if icon.is_empty() {
        text.to_string()
    } else if text.is_empty() {
        icon.to_string()
    } else {
        format!("{}  {}", icon, text)
    }
}

/// Imposta i colori dei pulsanti dentro `ui` (riposo, passaggio, pressione), senza bordo.
pub fn flat_visuals(ui: &mut Ui, rest: Color32, hover: Color32, press: Color32) {
    let w = &mut ui.visuals_mut().widgets;
    for (st, fill) in [(&mut w.inactive, rest), (&mut w.hovered, hover), (&mut w.active, press), (&mut w.open, press)] {
        st.weak_bg_fill = fill;
        st.bg_fill = fill;
        st.bg_stroke = Stroke::NONE;
        st.expansion = 0.0;
    }
}

/// Pulsante dell'azione principale della schermata (nero). Uno per schermata.
pub fn primary(ui: &mut Ui, icon: &str, text: &str) -> Response {
    primary_enabled(ui, true, icon, text)
}
pub fn primary_enabled(ui: &mut Ui, enabled: bool, icon: &str, text: &str) -> Response {
    if !enabled {
        return ui.add_enabled(false, button_widget(icon, text));
    }
    room_for_text(ui, &label(icon, text));
    ui.scope(|ui| {
        let t = tint();
        flat_visuals(ui, t.main, mix(t.main, Color32::BLACK, 0.15), t.dark);
        ui.add(egui::Button::new(RichText::new(label(icon, text)).family(medium_family()).color(Color32::WHITE)).min_size(Vec2::new(0.0, 27.0)))
    })
    .inner
}

/// Nelle barre che vanno a capo: comincia una riga nuova se in questa non c'è più posto per un
/// elemento largo `width`. Serve per i menu a tendina e per i pulsanti con colori propri, che
/// stanno in un riquadro e da soli non cambiano riga (uscivano dal bordo).
pub fn room_for(ui: &mut Ui, width: f32) {
    let left = ui.available_size_before_wrap().x;
    if ui.layout().main_wrap() && left < width && left < ui.max_rect().width() - 1.0 {
        ui.end_row();
    }
}

fn room_for_text(ui: &mut Ui, text: &str) {
    if ui.layout().main_wrap() {
        let w = ui.fonts(|f| f.layout_no_wrap(text.to_string(), FontId::new(14.0, medium_family()), INK).size().x);
        room_for(ui, w + 2.0 * ui.spacing().button_padding.x);
    }
}

/// Pulsante normale (bianco con bordo), alto 36.
pub fn button_widget(icon: &str, text: &str) -> egui::Button<'static> {
    egui::Button::new(colored_label(icon, text, INK)).min_size(Vec2::new(0.0, 27.0))
}

/// Icona nel colore della sezione e testo nel colore indicato.
fn colored_label(icon: &str, text: &str, color: Color32) -> egui::text::LayoutJob {
    let mut j = egui::text::LayoutJob::default();
    let font = FontId::new(13.0, medium_family());
    if !icon.is_empty() {
        j.append(icon, 0.0, egui::TextFormat { font_id: font.clone(), color: tint().main, ..Default::default() });
    }
    if !text.is_empty() {
        j.append(text, if icon.is_empty() { 0.0 } else { 6.0 }, egui::TextFormat { font_id: font, color, ..Default::default() });
    }
    j
}
pub fn button(ui: &mut Ui, icon: &str, text: &str) -> Response {
    ui.add(button_widget(icon, text))
}
pub fn button_enabled(ui: &mut Ui, enabled: bool, icon: &str, text: &str) -> Response {
    ui.add_enabled(enabled, button_widget(icon, text))
}

/// Colori dei pulsanti d'azione secondari: fondo bianco e bordo nel colore della sezione,
/// così si riconoscono come pulsanti su qualunque sfondo (anche le barre colorate chiare,
/// come quella della selezione negli elenchi) senza passarci sopra con il mouse.
pub fn tool_visuals(ui: &mut Ui) {
    let tn = tint();
    let border = Stroke::new(1.0_f32, mix(tn.tint, tn.main, 0.55));
    let w = &mut ui.visuals_mut().widgets;
    for (st, fill, stroke) in [
        (&mut w.inactive, Color32::WHITE, border),
        (&mut w.hovered, tn.soft, Stroke::new(1.0_f32, mix(tn.soft, tn.main, 0.55))),
        (&mut w.active, mix(tn.soft, tn.main, 0.15), Stroke::new(1.0_f32, tn.main)),
        (&mut w.open, mix(tn.soft, tn.main, 0.15), Stroke::new(1.0_f32, tn.main)),
    ] {
        st.weak_bg_fill = fill;
        st.bg_fill = fill;
        st.bg_stroke = stroke;
        st.expansion = 0.0;
    }
}

/// Pulsante d'azione secondario (barre di selezione, azioni del documento e degli elenchi).
pub fn ghost(ui: &mut Ui, enabled: bool, icon: &str, text: &str) -> Response {
    ghost_colored(ui, enabled, icon, text, INK)
}
pub fn ghost_colored(ui: &mut Ui, enabled: bool, icon: &str, text: &str, color: Color32) -> Response {
    room_for_text(ui, &label(icon, text));
    ui.scope(|ui| {
        tool_visuals(ui);
        if enabled && color == INK {
            return ui.add(egui::Button::new(colored_label(icon, text, INK)).min_size(Vec2::new(0.0, 30.0)));
        }
        let t = RichText::new(label(icon, text)).family(medium_family());
        let t = if enabled { t.color(color) } else { t };
        ui.add_enabled(enabled, egui::Button::new(t).min_size(Vec2::new(0.0, 30.0)))
    })
    .inner
}

/// Menu a tendina con l'aspetto dei pulsanti d'azione secondari (Etichette, Altro, Utilità...).
pub fn tool_menu(ui: &mut Ui, icon: &str, text: &str, add_contents: impl FnOnce(&mut Ui)) {
    room_for_text(ui, &format!("{}   v", label(icon, text)));
    ui.scope(|ui| {
        tool_visuals(ui);
        let mut j = colored_label(icon, text, INK);
        j.append(&format!("  {}", egui_phosphor::regular::CARET_DOWN), 0.0, egui::TextFormat { font_id: FontId::new(11.0, medium_family()), color: MUTED, ..Default::default() });
        egui::menu::menu_custom_button(ui, egui::Button::new(j).min_size(Vec2::new(0.0, 30.0)), add_contents);
    });
}

/// Pulsante con la sola icona e il suggerimento al passaggio del mouse.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    ui.scope(|ui| {
        let t = tint();
        flat_visuals(ui, Color32::TRANSPARENT, t.hover, t.soft);
        ui.add(egui::Button::new(RichText::new(icon).size(18.0).color(t.dark)).min_size(Vec2::splat(36.0)))
    })
    .inner
    .on_hover_text(tip)
}

/// Riga con contenuto a sinistra e comandi a destra. Se le due parti non stanno insieme
/// (misure del fotogramma precedente), i comandi vanno sulla riga sotto, sempre a destra:
/// allineati a destra sulla stessa riga finirebbero sopra il contenuto di sinistra quando la
/// finestra è stretta o lo schermo ha meno punti.
pub fn split_row<R>(ui: &mut Ui, id_salt: impl std::hash::Hash, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.id().with(("split_row", id_salt));
    let (lw, rw): (f32, f32) = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let gap = 16.0;
    let two_rows = lw > 0.0 && rw > 0.0 && lw + rw + gap > ui.available_width();
    // comandi a destra; sulla riga sotto vanno a capo a loro volta se da soli non entrano
    let wrap_right = two_rows && rw + 4.0 > ui.available_width();
    // Una parte andata a capo occupa meno della sua larghezza naturale: se si ricordasse quella
    // misura, al fotogramma dopo sembrerebbe entrare su una riga, e le due disposizioni si
    // alternerebbero senza fine. Finché è a capo vale quindi la misura di prima.
    let natural = |ui: &Ui, top: f32, width: f32, before: f32| if ui.cursor().top() > top + 1.0 { width.max(before) } else { width };
    let right_part = move |ui: &mut Ui| {
        // (andando a capo l'allineamento è in alto: al centro la riga occuperebbe tutta l'altezza)
        let layout = if wrap_right { egui::Layout::right_to_left(egui::Align::Min).with_main_wrap(true) } else { egui::Layout::right_to_left(egui::Align::Center) };
        ui.with_layout(layout, |ui| {
            let top = ui.cursor().top();
            let out = right(ui);
            let w = ui.min_rect().width();
            (out, if wrap_right { natural(ui, top, w, rw) } else { w })
        })
        .inner
    };
    let (out, left_w, right_w) = if two_rows {
        let left_w = ui
            .horizontal_wrapped(|ui| {
                let x0 = ui.min_rect().left();
                let top = ui.cursor().top();
                left(ui);
                natural(ui, top, ui.min_rect().right() - x0, lw)
            })
            .inner;
        let (out, right_w) = if wrap_right { right_part(ui) } else { ui.horizontal(right_part).inner };
        (out, left_w, right_w)
    } else {
        ui.horizontal(|ui| {
            let x0 = ui.min_rect().left();
            left(ui);
            let left_w = ui.min_rect().right() - x0;
            let (out, right_w) = right_part(ui);
            (out, left_w, right_w)
        })
        .inner
    };
    if (left_w, right_w) != (lw, rw) {
        ui.data_mut(|d| d.insert_temp(id, (left_w, right_w)));
        ui.ctx().request_repaint();
    }
    out
}

/// Disegna `f` dentro lo spazio disponibile senza poterlo allargare: un elemento un poco
/// più largo (anche invisibile) non spinge il pannello oltre la sua larghezza e la
/// schermata oltre la finestra.
pub fn contained<R>(ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let out = f(&mut child);
    let used = child.min_rect().intersect(rect);
    ui.advance_cursor_after_rect(used);
    out
}

/// Barra del titolo della sezione: nome e dati a sinistra, azioni a destra (sotto, se non
/// c'è spazio per entrambi).
pub fn title_row(ui: &mut Ui, _crumbs: &[&str], title: &str, sub: Option<egui::text::LayoutJob>, actions: impl FnOnce(&mut Ui)) {
    let sec = section();
    let t = sec.tint();
    let r = egui::Frame::new().fill(t.tint).inner_margin(Margin { left: 14, right: 6, top: 3, bottom: 3 }).outer_margin(Margin { left: -8, right: -8, top: -8, bottom: 6 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        split_row(
            ui,
            ("title_row", title),
            |ui| {
                ui.set_min_height(27.0);
                ui.label(RichText::new(sec.icon()).size(17.0).color(t.main));
                ui.label(bold(title).size(15.0).color(t.dark));
                if let Some(j) = sub {
                    ui.add_space(8.0);
                    ui.label(j);
                }
            },
            actions,
        );
    });
    // filo colorato a sinistra e sotto la barra
    let rect = r.response.rect;
    ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, Vec2::new(4.0, rect.height())), CornerRadius::ZERO, t.main);
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0_f32, mix(t.tint, t.main, 0.35)));
}

/// Sottotitolo composto: parti normali in grigio e parti evidenziate in nero.
pub fn subline(parts: &[(&str, bool)]) -> egui::text::LayoutJob {
    let mut j = egui::text::LayoutJob::default();
    for (t, strong) in parts {
        let fmt = if *strong {
            egui::TextFormat { font_id: FontId::new(13.0, medium_family()), color: INK, ..Default::default() }
        } else {
            egui::TextFormat { font_id: FontId::new(13.0, FontFamily::Proportional), color: MUTED, ..Default::default() }
        };
        j.append(t, 0.0, fmt);
    }
    j
}

/// Scheda bianca con bordo sottile.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new().fill(SURFACE).stroke(Stroke::new(1.0_f32, BORDER)).corner_radius(3).inner_margin(Margin { left: 12, right: 12, top: 10, bottom: 10 })
}

/// Scheda con intestazione (titolo a sinistra, elemento opzionale a destra).
pub fn card<R>(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui), body: impl FnOnce(&mut Ui) -> R) -> R {
    card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if !title.is_empty() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(4.0, 16.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(2), tint().main);
                }
                ui.label(medium(title).size(16.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| right(ui));
            });
            ui.add_space(6.0);
            body(ui)
        })
        .inner
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Positive,
    Negative,
    Warning,
    Neutral,
}

/// Etichetta di stato tonda (sfondo tenue, testo scuro della stessa tinta).
pub fn pill(ui: &mut Ui, text: &str, tone: Tone) -> Response {
    let (bg, fg) = match tone {
        Tone::Positive => (Color32::from_rgb(0xdc, 0xfa, 0xe5), Color32::from_rgb(0x04, 0x25, 0x0e)),
        Tone::Negative => (Color32::from_rgb(0xff, 0xed, 0xea), Color32::from_rgb(0x83, 0x1c, 0x1e)),
        Tone::Warning => (Color32::from_rgb(0xff, 0xf4, 0xd6), Color32::from_rgb(0x92, 0x40, 0x0e)),
        Tone::Neutral => (Color32::from_rgb(0xec, 0xee, 0xf1), Color32::from_rgb(0x3d, 0x3d, 0x3d)),
    };
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::new(12.0, medium_family()), fg);
    let size = Vec2::new(galley.size().x + 16.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(11), bg);
    ui.painter().galley(egui::pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0), galley, fg);
    resp
}

/// Fasi della fattura elettronica: (tacche completate, tacca corrente, esito negativo, descrizione).
pub fn sdi_progress(code: Option<&str>) -> (usize, bool, bool, &'static str) {
    if code == Some("PRECEDENTE") {
        return (3, false, false, "Trasmessa dal programma precedente");
    }
    match code.map(EInvoiceStatus::from_code) {
        None => (0, true, false, "Da generare e inviare"),
        Some(EInvoiceStatus::ToSend) => (1, true, false, "XML pronto, da inviare"),
        Some(EInvoiceStatus::Sent) => (2, true, false, "Inviata, in attesa di esito"),
        Some(EInvoiceStatus::Rejected) => (2, false, true, "Scartata dallo SdI"),
        Some(EInvoiceStatus::Refused) => (2, false, true, "Rifiutata dalla PA"),
        Some(EInvoiceStatus::NotDelivered) => (3, false, false, "Messa a disposizione"),
        Some(EInvoiceStatus::Undeliverable) => (3, false, false, "Non recapitabile"),
        Some(EInvoiceStatus::Accepted) => (3, false, false, "Accettata dalla PA"),
        Some(EInvoiceStatus::Expired) => (3, false, false, "Decorrenza termini"),
        Some(EInvoiceStatus::Delivered) => (3, false, false, "Consegnata"),
        Some(EInvoiceStatus::Received) => (3, false, false, "Ricevuta"),
        Some(EInvoiceStatus::Registered) => (3, false, false, "Registrata"),
    }
}

/// Piccolo indicatore a tre tacche con la descrizione dello stato SdI.
pub fn sdi_steps(ui: &mut Ui, code: Option<&str>) {
    let (done, current, ko, text) = sdi_progress(code);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(3.0 * 16.0 + 2.0 * 3.0, 14.0), Sense::hover());
    for i in 0..3 {
        let x = rect.left() + i as f32 * 19.0;
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 3.0), Vec2::new(16.0, 6.0));
        // completate in nero, quella in corso in blu, lo scarto in rosso
        let c = if i < done {
            if done == 3 { POSITIVE } else { tint().main }
        } else if i == done && current {
            ACCENT
        } else if i == done && ko {
            NEGATIVE
        } else {
            TRACK
        };
        ui.painter().rect_filled(r, CornerRadius::same(2), c);
    }
    ui.label(if ko { RichText::new(text).color(NEGATIVE).family(medium_family()) } else { RichText::new(text).color(INK) });
}

/// Separatore orizzontale tenue (tra righe di elenchi).
pub fn rule(ui: &mut Ui) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, RULE));
}

/// Marchio dell'applicazione (disegnato, nessuna immagine esterna).
pub fn mark(ui: &mut Ui, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same((size * 0.22) as u8), PRIMARY);
    let s = size / 28.0;
    let line = |y: f32, x2: f32| {
        p.line_segment([rect.min + Vec2::new(7.0 * s, y * s), rect.min + Vec2::new(x2 * s, y * s)], Stroke::new(2.0 * s, Color32::WHITE));
    };
    line(9.0, 21.0);
    line(14.0, 21.0);
    line(19.0, 15.0);
    p.rect_filled(egui::Rect::from_min_size(rect.min + Vec2::new(17.0 * s, 17.0 * s), Vec2::splat(4.0 * s)), CornerRadius::same(1), ACCENT);
    resp
}

/// Grafico a colonne semplice: griglia tenue, un solo colore, l'ultima colonna (periodo in corso) in blu.
pub fn bar_chart(ui: &mut Ui, labels: &[String], values: &[f64], height: f32, fmt: impl Fn(f64) -> String) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter_at(rect.expand(2.0));
    let max = values.iter().cloned().fold(0.0_f64, f64::max);
    // tacche tonde sopra il massimo
    let raw = if max <= 0.0 { 1.0 } else { max / 3.0 };
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * mag).find(|s| *s >= raw).unwrap_or(10.0 * mag);
    let mut top = (max / step).ceil() * step;
    if top <= max {
        top += step;
    }
    let font = FontId::new(12.0, FontFamily::Proportional);
    // spazio per l'importo più lungo della scala, altrimenti l'inizio restava tagliato
    let axis_w = ui.fonts(|f| f.layout_no_wrap(fmt(top), font.clone(), MUTED).size().x).max(38.0) + 10.0;
    let label_h = 20.0;
    let plot = egui::Rect::from_min_max(egui::pos2(rect.left() + axis_w, rect.top() + 6.0), egui::pos2(rect.right(), rect.bottom() - label_h));
    let mut t = 0.0;
    while t <= top + step / 2.0 {
        let y = plot.bottom() - (t / top) as f32 * plot.height();
        p.hline(plot.x_range(), y, Stroke::new(1.0_f32, if t == 0.0 { CONTROL } else { RULE }));
        p.text(egui::pos2(plot.left() - 8.0, y), egui::Align2::RIGHT_CENTER, fmt(t), font.clone(), MUTED);
        t += step;
    }
    let n = values.len().max(1);
    let slot = plot.width() / n as f32;
    let bw = (slot * 0.56).min(44.0);
    let hover = resp.hover_pos();
    for (i, v) in values.iter().enumerate() {
        let cx = plot.left() + slot * (i as f32 + 0.5);
        let h = (*v / top) as f32 * plot.height();
        let r = egui::Rect::from_min_max(egui::pos2(cx - bw / 2.0, plot.bottom() - h), egui::pos2(cx + bw / 2.0, plot.bottom()));
        let c = if i + 1 == values.len() { tint().main } else { mix(CHART_MUTED, tint().main, 0.18) };
        p.rect_filled(r, CornerRadius::ZERO, c);
        p.text(egui::pos2(cx, rect.bottom() - 2.0), egui::Align2::CENTER_BOTTOM, &labels[i], font.clone(), MUTED);
        if let Some(h) = hover {
            if (h.x - cx).abs() < slot / 2.0 && plot.y_range().contains(h.y) {
                egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), egui::Id::new("bar_tip"), |ui| {
                    ui.label(format!("{}: {}", labels[i], fmt(*v)));
                });
            }
        }
    }
}
