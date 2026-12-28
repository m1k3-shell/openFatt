//! Scelta di un colore: campioni pronti, codice (#RRGGBB) e tre barre per tinta, intensità e
//! luminosità.

use eframe::egui::ecolor::{Hsva, HsvaGamma};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use super::{dark, theme};

const WIDTH: f32 = 232.0;

/// Campioni pronti: otto tinte in quattro forze.
const READY: [[u32; 8]; 4] = [
    [0x7f1d1d, 0x7c2d12, 0x713f12, 0x14532d, 0x134e4a, 0x1e3a8a, 0x4c1d95, 0x1f2937],
    [0xb91c1c, 0xc2410c, 0xa16207, 0x15803d, 0x0f766e, 0x1d5fbf, 0x6d28d9, 0x4b5563],
    [0xe03131, 0xf08c00, 0xe0a800, 0x2f9e44, 0x0c9aa8, 0x3b82f6, 0x8b5cf6, 0x868e96],
    [0xf4a3a3, 0xffc078, 0xffe066, 0x8ce99a, 0x7be3e6, 0x91c3fd, 0xc4b5fd, 0xced4da],
];

fn rgb_of(v: u32) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

fn color(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// "#1d5fbf" (anche senza cancelletto).
fn read_code(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| rgb_of(u32::from_str_radix(s, 16).unwrap_or_default()))
}

/// Tinta, intensità e luminosità che si stanno scegliendo. Dal grigio e dal nero la tinta non
/// si ricava più: si tiene quella di prima.
#[derive(Clone, Copy)]
struct Picking {
    rgb: [u8; 3],
    hsv: [f32; 3],
}

/// Pulsante con un colore da scegliere; `changed()` quando è cambiato.
pub fn button(ui: &mut egui::Ui, rgb: &mut [u8; 3]) -> egui::Response {
    let popup = ui.auto_id_with("colore");
    let (rect, mut r) = ui.allocate_exact_size(Vec2::new(40.0, 20.0), Sense::click());
    let sample = rect.shrink(1.0);
    ui.painter().rect_filled(sample, 4, color(*rgb));
    ui.painter().rect_stroke(rect, 4, Stroke::new(1.0_f32, if r.hovered() { theme::INK_SOFT } else { theme::CONTROL }), egui::StrokeKind::Inside);
    dark::keep(ui, sample, 4.0);
    r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.clicked() {
        ui.data_mut(|d| d.remove::<Picking>(popup));
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    if !ui.memory(|m| m.is_popup_open(popup)) {
        return r;
    }
    let before = *rgb;
    egui::popup_below_widget(ui, popup, &r, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
        ready(ui, rgb);
        code(ui, popup, rgb);
        bars(ui, popup, rgb);
    });
    if *rgb != before {
        r.mark_changed();
    }
    r
}

/// Campioni attaccati uno all'altro, così nel tema scuro restano con i colori veri tutti
/// insieme.
fn ready(ui: &mut egui::Ui, rgb: &mut [u8; 3]) {
    let side = WIDTH / 8.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(WIDTH, 24.0 * READY.len() as f32), Sense::hover());
    dark::keep(ui, rect, 0.0);
    for (y, row) in READY.iter().enumerate() {
        for (x, v) in row.iter().enumerate() {
            let c = rgb_of(*v);
            let cell = Rect::from_min_size(rect.min + Vec2::new(x as f32 * side, y as f32 * 24.0), Vec2::new(side, 24.0));
            let r = ui.interact(cell, ui.id().with(("campione", *v)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().rect_filled(cell, 0, color(c));
            if c == *rgb || r.hovered() {
                ui.painter().rect_stroke(cell.shrink(1.0), 0, Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Inside);
            }
            if r.clicked() {
                *rgb = c;
            }
        }
    }
}

fn code(ui: &mut egui::Ui, popup: egui::Id, rgb: &mut [u8; 3]) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Codice").size(12.5));
        let id = popup.with("codice");
        let shown = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
        let editing = ui.memory(|m| m.has_focus(id));
        let mut text = ui.data(|d| d.get_temp::<String>(id)).filter(|_| editing).unwrap_or(shown);
        let wrong = editing && read_code(&text).is_none();
        let r = super::widgets::sized_as(ui, egui::TextEdit::singleline(&mut text).id(id).char_limit(7).text_color(if wrong { theme::NEGATIVE } else { theme::INK }), 74.0);
        if r.changed() {
            if let Some(c) = read_code(&text) {
                *rgb = c;
            }
        }
        let focused = r.has_focus();
        ui.data_mut(|d| if focused { d.insert_temp(id, text) } else { d.remove::<String>(id) });
        ui.label(RichText::new("rosso, verde e blu").size(11.5).color(theme::MUTED));
    });
}

fn bars(ui: &mut egui::Ui, popup: egui::Id, rgb: &mut [u8; 3]) {
    let mut p = ui.data(|d| d.get_temp::<Picking>(popup)).unwrap_or(Picking { rgb: [0; 3], hsv: [0.6, 1.0, 0.0] });
    if p.rgb != *rgb {
        let h = HsvaGamma::from(Hsva::from_srgb(*rgb));
        p = Picking { rgb: *rgb, hsv: [if h.s > 0.0 && h.v > 0.0 { h.h } else { p.hsv[0] }, if h.v > 0.0 { h.s } else { p.hsv[1] }, h.v] };
    }
    let made = |h: f32, s: f32, v: f32| Hsva::from(HsvaGamma { h, s, v, a: 1.0 }).to_srgb();
    let at = |h, s, v| color(made(h, s, v));
    let [h, s, v] = p.hsv;
    let mut moved = bar(ui, "Tinta", &mut p.hsv[0], |x| at(x, 1.0, 1.0));
    moved |= bar(ui, "Intensità", &mut p.hsv[1], |x| at(h, x, v.max(0.25)));
    moved |= bar(ui, "Luminosità", &mut p.hsv[2], |x| at(h, s, x));
    if moved {
        *rgb = made(p.hsv[0], p.hsv[1], p.hsv[2]);
        p.rgb = *rgb;
    }
    ui.data_mut(|d| d.insert_temp(popup, p));
}

/// Barra sfumata da 0 a 1 con il segno sul valore; true mentre la si sposta.
fn bar(ui: &mut egui::Ui, name: &str, value: &mut f32, at: impl Fn(f32) -> Color32) -> bool {
    const STEPS: u32 = 30;
    ui.label(RichText::new(name).size(12.5));
    let (rect, r) = ui.allocate_exact_size(Vec2::new(WIDTH, 16.0), Sense::click_and_drag());
    dark::keep(ui, rect, 0.0);
    if let Some(p) = r.interact_pointer_pos() {
        *value = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    }
    let mut mesh = egui::Mesh::default();
    for n in 0..=STEPS {
        let t = n as f32 / STEPS as f32;
        let x = rect.left() + rect.width() * t;
        mesh.colored_vertex(Pos2::new(x, rect.top()), at(t));
        mesh.colored_vertex(Pos2::new(x, rect.bottom()), at(t));
        if n > 0 {
            let i = 2 * n;
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i - 1, i, i + 1);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let x = rect.left() + rect.width() * value.clamp(0.0, 1.0);
    let mark = Rect::from_center_size(Pos2::new(x.clamp(rect.left() + 4.0, rect.right() - 4.0), rect.center().y), Vec2::new(6.0, rect.height()));
    ui.painter().rect(mark, 2, at(*value), Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Inside);
    ui.painter().rect_stroke(mark, 2, Stroke::new(1.0_f32, Color32::from_black_alpha(160)), egui::StrokeKind::Outside);
    r.interact_pointer_pos().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::headless::Headless;

    #[test]
    fn colore_scelto_dai_campioni_dal_codice_e_dalle_barre() {
        assert_eq!((read_code(" #1D5fbf"), read_code("1d5fbf"), read_code("#1d5"), read_code("zzzzzz")), (Some([0x1d, 0x5f, 0xbf]), Some([0x1d, 0x5f, 0xbf]), None, None));
        let mut x = Headless::new();
        let mut c = [0x1d, 0x5f, 0xbf];
        let mut at = Rect::NOTHING;
        macro_rules! draw {
            () => {
                &mut |ctx: &egui::Context| {
                    egui::CentralPanel::default().show(ctx, |ui| at = button(ui, &mut c).rect);
                }
            };
        }
        x.settle(draw!());
        let click = |p: Pos2| {
            let b = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            [vec![egui::Event::PointerMoved(p)], vec![b(true)], vec![b(false)]]
        };
        for e in click(at.center()) {
            x.frame(e, draw!());
        }
        x.settle(draw!());
        for t in ["Tinta", "Intensità", "Luminosità", "#1d5fbf"] {
            assert!(x.shows(t), "{}", t);
        }
        // il primo campione in alto a sinistra
        let corner = at.left_bottom() + Vec2::new(18.0, 20.0);
        for e in click(corner) {
            x.frame(e, draw!());
        }
        x.settle(draw!());
        assert_eq!(c, [0x7f, 0x1d, 0x1d]);
        // la luminosità a zero dà il nero, e riportata su ritrova la tinta di prima
        let label = crate::ui::headless::find_text(&x.shapes, "Luminosità").expect("barra della luminosità");
        let grab = Pos2::new(at.left() + 60.0, label.y + 20.0);
        for (dx, wanted) in [(-200.0, [0, 0, 0]), (600.0, [255, 65, 65])] {
            let to = grab + Vec2::new(dx, 0.0);
            let ([over, press, _], [moved, _, release]) = (click(grab), click(to));
            for e in [over, press, moved, release] {
                x.frame(e, draw!());
            }
            x.settle(draw!());
            assert!(c.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 3), "{:?} invece di {:?}", c, wanted);
        }
    }
}
