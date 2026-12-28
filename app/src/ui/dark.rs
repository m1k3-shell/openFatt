//! Tema scuro.
//!
//! Il programma disegna sempre con i colori chiari. Con il tema scuro, alla fine di ogni
//! fotogramma la scheda grafica rovescia la luminosità di quello che è stato disegnato e lascia
//! la tinta: il bianco diventa quasi nero, il testo nero quasi bianco, il rosso scuro di un avviso
//! un rosso chiaro. Così vale per ogni schermata, anche per quelle future, senza due serie di
//! colori da tenere uguali. Foto e campioni di colore si segnano con [`keep`] e restano com'erano.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, LayerId, Rect};
use eframe::egui_glow::{CallbackFn, ShaderVersion};
use eframe::glow::{self, HasContext};
use serde::{Deserialize, Serialize};

/// Preferenza di questo computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Look {
    #[default]
    Light,
    Dark,
    /// Come le finestre di Windows.
    System,
}

impl Look {
    pub const ALL: [(Look, &'static str); 3] = [(Look::Light, "Chiaro"), (Look::Dark, "Scuro"), (Look::System, "Come Windows")];
}

static ON: AtomicBool = AtomicBool::new(false);
/// La scheda grafica non sa farlo: il programma resta chiaro.
static FAILED: AtomicBool = AtomicBool::new(false);
static PASS: Mutex<Option<Pass>> = Mutex::new(None);

/// Quello che diventa bianco e quello che diventa nero (rosso, verde, blu da 0 a 1).
const NIGHT: [f32; 3] = [0.086, 0.094, 0.110];
const DAY: [f32; 3] = [0.930, 0.940, 0.955];
/// Riquadri che si possono lasciare com'erano in un fotogramma.
const MOST: usize = 16;

pub fn active() -> bool {
    ON.load(Ordering::Relaxed)
}

/// La scheda grafica di questo computer non ce la fa.
pub fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

fn chosen_id() -> egui::Id {
    egui::Id::new("tema_scelto")
}

/// La preferenza di questo computer.
pub fn chosen(ctx: &egui::Context) -> Look {
    ctx.data(|d| d.get_temp(chosen_id())).unwrap_or_default()
}

/// Applica la preferenza, anche alla barra del titolo della finestra. Da chiamare a ogni
/// fotogramma, prima di disegnare.
pub fn sync(ctx: &egui::Context, look: Look) {
    ctx.data_mut(|d| d.insert_temp(chosen_id(), look));
    let on = !failed() && (look == Look::Dark || (look == Look::System && ctx.system_theme() == Some(egui::Theme::Dark)));
    // barra del titolo: con lo scuro lo è anche lei, altrimenti come vuole Windows. Quando
    // cambia un'impostazione Windows la rimette com'era: si ripete quando si torna al programma
    let title = (on && look == Look::Dark, ctx.input(|i| i.viewport().focused.unwrap_or(true)));
    let id = egui::Id::new("tema_barra_del_titolo");
    let before = ctx.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<(bool, bool)>(id), title));
    if before.0 != title.0 || (title.0 && before.1 != title.1) {
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if title.0 { egui::SystemTheme::Dark } else { egui::SystemTheme::SystemDefault }));
    }
    if ON.swap(on, Ordering::Relaxed) != on {
        super::theme::set_shadows(ctx);
        ctx.request_repaint();
    }
}

/// Velo o ombra: con il tema scuro si disegna bianco, perché alla fine diventi scuro anche lui.
pub fn shade(alpha: u8) -> Color32 {
    if active() {
        Color32::from_white_alpha(alpha)
    } else {
        Color32::from_black_alpha(alpha)
    }
}

fn kept() -> egui::Id {
    egui::Id::new("tema_scuro_riquadri")
}

/// Riquadro con i colori veri: livello, posizione e raggio degli angoli.
type Kept = (LayerId, Rect, f32);

/// Questo riquadro resta con i colori veri (una foto, un campione di colore).
pub fn keep(ui: &egui::Ui, r: Rect, corners: f32) {
    let r = r.intersect(ui.clip_rect());
    if active() && r.is_positive() {
        let layer = ui.layer_id();
        ui.data_mut(|d| d.get_temp_mut_or_default::<Vec<Kept>>(kept()).push((layer, r, corners)));
    }
}

/// Riquadri da lasciare com'erano: non quelli con sopra una finestra o un menu, che
/// resterebbero in parte chiari, né quelli sotto il velo di una domanda.
fn uncovered(ctx: &egui::Context) -> Vec<(Rect, f32)> {
    let list = ctx.data_mut(|d| d.remove_temp::<Vec<Kept>>(kept())).unwrap_or_default();
    if list.is_empty() {
        return Vec::new();
    }
    ctx.memory(|m| {
        let order: Vec<LayerId> = m.layer_ids().filter(|l| m.areas().is_visible(l)).collect();
        let above = |layer: &LayerId, r: &Rect| {
            let from = order.iter().position(|l| l == layer).map(|i| i + 1).unwrap_or(0);
            order[from..].iter().filter(|l| l.order >= layer.order).any(|l| m.area_rect(l.id).is_some_and(|a| a.intersects(*r)))
        };
        list.iter().filter(|(layer, r, _)| m.allows_interaction(*layer) && !above(layer, r)).map(|(_, r, c)| (*r, *c)).take(MOST).collect()
    })
}

/// Rovescia il fotogramma appena disegnato. Da chiamare per ultima.
pub fn paint(ctx: &egui::Context) {
    let keep = uncovered(ctx);
    if !active() {
        return;
    }
    let again = ctx.clone();
    let run = move |info: egui::PaintCallbackInfo, painter: &eframe::egui_glow::Painter| {
        if failed() {
            return;
        }
        let gl = painter.gl();
        let mut slot = PASS.lock().unwrap_or_else(|e| e.into_inner());
        let made = match slot.as_mut() {
            Some(p) => p.run(gl, info.screen_size_px, info.pixels_per_point, &keep),
            None => Pass::new(gl).and_then(|p| slot.insert(p).run(gl, info.screen_size_px, info.pixels_per_point, &keep)),
        };
        if let Err(e) = made {
            crate::recovery::log(&format!("tema scuro non disponibile su questa scheda grafica: {}", e));
            FAILED.store(true, Ordering::Relaxed);
            again.request_repaint();
        }
    };
    let shape = egui::PaintCallback { rect: ctx.screen_rect(), callback: Arc::new(CallbackFn::new(run)) };
    ctx.layer_painter(LayerId::new(egui::Order::Debug, egui::Id::new("tema_scuro"))).add(shape);
}

/// Alla chiusura del programma.
pub fn close(gl: &glow::Context) {
    if let Some(p) = PASS.lock().unwrap_or_else(|e| e.into_inner()).take() {
        unsafe {
            gl.delete_program(p.program);
            gl.delete_vertex_array(p.vao);
            gl.delete_texture(p.texture);
        }
    }
}

/// Il colore con il tema scuro (lo stesso conto del programma per la scheda grafica).
#[cfg(test)]
pub fn night(c: Color32) -> Color32 {
    let c = [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0);
    let y = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    let (t, d) = (1.0 - y, c.map(|v| v - y));
    let (hi, lo) = (d[0].max(d[1]).max(d[2]), d[0].min(d[1]).min(d[2]));
    let k = f32::min(1.0, f32::min((1.0 - t) / hi.max(1e-4), t / (-lo).max(1e-4)));
    let out: Vec<u8> = (0..3).map(|i| ((NIGHT[i] + (DAY[i] - NIGHT[i]) * (t + d[i] * k)) * 255.0).round().clamp(0.0, 255.0) as u8).collect();
    Color32::from_rgb(out[0], out[1], out[2])
}

/// Passaggio finale sulla scheda grafica: copia del fotogramma e suo ridisegno rovesciato.
struct Pass {
    program: glow::Program,
    vao: glow::VertexArray,
    texture: glow::Texture,
    size: [u32; 2],
}

const VERTEX: &str = "
void main() {
    // un triangolo solo che copre tutta la finestra
    vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
    gl_Position = vec4(p, 0.0, 1.0);
}";

const FRAGMENT: &str = "
uniform sampler2D u_frame;
uniform vec3 u_night;
uniform vec3 u_day;
uniform vec4 u_keep[16];
uniform float u_corners[16];
uniform int u_count;
out vec4 o_color;
void main() {
    vec3 c = texelFetch(u_frame, ivec2(gl_FragCoord.xy), 0).rgb;
    o_color = vec4(c, 1.0);
    for (int i = 0; i < u_count; i++) {
        // dentro il riquadro, tolti gli angoli arrotondati
        vec2 middle = (u_keep[i].xy + u_keep[i].zw) * 0.5;
        vec2 q = abs(gl_FragCoord.xy - middle) - (u_keep[i].zw - middle) + u_corners[i];
        if (length(max(q, 0.0)) <= u_corners[i]) {
            return;
        }
    }
    // luminosità rovesciata, stessa tinta; dove il colore non esisterebbe si sbiadisce
    float y = dot(c, vec3(0.299, 0.587, 0.114));
    float t = 1.0 - y;
    vec3 d = c - y;
    float hi = max(max(d.r, d.g), d.b);
    float lo = min(min(d.r, d.g), d.b);
    float k = min(1.0, min((1.0 - t) / max(hi, 0.0001), t / max(-lo, 0.0001)));
    o_color.rgb = u_night + (u_day - u_night) * (t + d * k);
}";

impl Pass {
    fn new(gl: &glow::Context) -> Result<Self, String> {
        let version = ShaderVersion::get(gl);
        if !version.is_new_shader_interface() {
            return Err(format!("versione {:?}", version));
        }
        let head = format!("{}{}", version.version_declaration(), if version == ShaderVersion::Es300 { "precision highp float;\n" } else { "" });
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (kind, source) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, &format!("{}{}", head, source));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(gl.get_shader_info_log(s));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            let (vao, texture) = (gl.create_vertex_array()?, gl.create_texture()?);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (what, value) in [(glow::TEXTURE_MIN_FILTER, glow::NEAREST), (glow::TEXTURE_MAG_FILTER, glow::NEAREST), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, what, value as i32);
            }
            Ok(Pass { program, vao, texture, size: [0, 0] })
        }
    }

    /// (dopo, lo stato della scheda lo rimette a posto egui)
    fn run(&mut self, gl: &glow::Context, size: [u32; 2], scale: f32, keep: &[(Rect, f32)]) -> Result<(), String> {
        let (w, h) = (size[0] as i32, size[1] as i32);
        // l'origine della scheda grafica è in basso a sinistra
        let rects: Vec<f32> = keep.iter().flat_map(|(r, _)| [r.min.x * scale, h as f32 - r.max.y * scale, r.max.x * scale, h as f32 - r.min.y * scale]).collect();
        let corners: Vec<f32> = keep.iter().map(|(_, c)| c * scale).collect();
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            if self.size == size {
                gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, w, h);
            } else {
                // (la prima volta e quando cambia la dimensione della finestra si controlla che
                // la copia sia riuscita: gli errori di prima non c'entrano)
                for _ in 0..8 {
                    if gl.get_error() == glow::NO_ERROR {
                        break;
                    }
                }
                gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGB, 0, 0, w, h, 0);
                let e = gl.get_error();
                if e != glow::NO_ERROR {
                    return Err(format!("copia del fotogramma, errore {:#x}", e));
                }
                self.size = size;
            }
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.viewport(0, 0, w, h);
            gl.use_program(Some(self.program));
            let at = |name: &str| gl.get_uniform_location(self.program, name);
            gl.uniform_1_i32(at("u_frame").as_ref(), 0);
            gl.uniform_3_f32_slice(at("u_night").as_ref(), &NIGHT);
            gl.uniform_3_f32_slice(at("u_day").as_ref(), &DAY);
            gl.uniform_1_i32(at("u_count").as_ref(), keep.len() as i32);
            if !rects.is_empty() {
                gl.uniform_4_f32_slice(at("u_keep").as_ref(), &rects);
                gl.uniform_1_f32_slice(at("u_corners").as_ref(), &corners);
            }
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{self, Section};

    /// Contrasto fra due colori secondo le regole per l'accessibilità (WCAG): da 1 a 21.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let v = [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0).map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
            0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn colori_del_tema_scuro() {
        let dark = |c: Color32| (c.r() as u32 + c.g() as u32 + c.b() as u32) / 3;
        assert!(dark(night(Color32::WHITE)) < 30 && dark(night(theme::GROUND)) < 50 && dark(night(Color32::BLACK)) > 230);
        // la tinta resta: il rosso resta rosso, il verde verde, il blu blu
        let (r, g, b) = (night(theme::NEGATIVE), night(theme::POSITIVE), night(theme::ACCENT));
        assert!(r.r() > r.g() + 60 && r.r() > r.b() + 60, "{:?}", r);
        assert!(g.g() > g.r() + 30 && g.g() > g.b() + 30, "{:?}", g);
        assert!(b.b() > b.r() + 30, "{:?}", b);
        // i testi si leggono sui loro fondi almeno come chiede la regola per i testi piccoli
        let mut pairs = vec![
            ("testo", theme::INK, theme::SURFACE, 12.0),
            ("testo sul fondo", theme::INK, theme::GROUND, 10.0),
            ("testo secondario", theme::MUTED, theme::SURFACE, 4.5),
            ("testo secondario sul fondo", theme::MUTED, theme::GROUND, 4.5),
            ("negativo", theme::NEGATIVE, theme::SURFACE, 4.5),
            ("positivo", theme::POSITIVE, theme::SURFACE, 4.5),
            ("avviso", theme::WARNING, theme::SURFACE, 4.5),
        ];
        for s in Section::ALL {
            pairs.push((s.label(), Color32::WHITE, s.default_main(), 4.5));
            pairs.push((s.label(), s.default_main(), theme::SURFACE, 4.5));
        }
        for (name, text, back, at_least) in pairs {
            let c = contrast(night(text), night(back));
            assert!(c >= at_least, "{}: contrasto {:.1}, serve {}", name, c, at_least);
        }
        // e i colori vicini restano distinguibili: riquadri, bordi, riga sotto il mouse
        for (a, b) in [(theme::SURFACE, theme::GROUND), (theme::SURFACE, theme::BORDER), (theme::RAISED, theme::ACTIVE)] {
            assert!(night(a) != night(b) && contrast(night(a), night(b)) > 1.05, "{:?} {:?}", night(a), night(b));
        }
    }

    #[test]
    fn riquadri_con_i_colori_veri() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ON.store(true, Ordering::Relaxed);
        let photo = Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(100.0, 80.0));
        let frame = |menu: Option<egui::Pos2>, question: bool| {
            let mut left = Vec::new();
            let _ = ctx.run(egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| keep(ui, photo, 6.0));
                if let Some(at) = menu {
                    egui::Area::new(egui::Id::new("menu")).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(60.0, 60.0), egui::Sense::hover());
                        keep(ui, r, 0.0);
                    });
                }
                if question {
                    theme::modal(ctx, "Domanda", 200.0, |ui| ui.label("Eliminare?"));
                }
                left = uncovered(ctx);
            });
            left
        };
        assert_eq!(frame(None, false), [(photo, 6.0)]);
        // un menu sopra la foto: si rovescia anche lei, il campione nel menu resta
        frame(Some(egui::pos2(50.0, 50.0)), false);
        assert_eq!(frame(Some(egui::pos2(50.0, 50.0)), false).len(), 1);
        frame(Some(egui::pos2(300.0, 300.0)), false);
        assert_eq!(frame(Some(egui::pos2(300.0, 300.0)), false).len(), 2);
        // sotto una domanda, che copre tutto con un velo, niente resta com'era
        frame(None, true);
        assert_eq!(frame(None, true), []);
        frame(None, false);
        assert_eq!(frame(None, false), [(photo, 6.0)]);

        // la preferenza: come Windows segue Windows, e la barra del titolo si cambia una volta
        let look = |l: Look, windows: egui::Theme, focused: bool| {
            let mut input = egui::RawInput { system_theme: Some(windows), ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(focused);
            let out = ctx.run(input, |ctx| sync(ctx, l));
            let title: Vec<egui::ViewportCommand> = out.viewport_output[&egui::ViewportId::ROOT].commands.iter().filter(|c| matches!(c, egui::ViewportCommand::SetTheme(_))).cloned().collect();
            (active(), title)
        };
        use egui::{SystemTheme, Theme, ViewportCommand::SetTheme};
        assert_eq!(look(Look::Light, Theme::Dark, true), (false, vec![]));
        assert_eq!(look(Look::System, Theme::Dark, true), (true, vec![]));
        assert_eq!(look(Look::System, Theme::Light, true), (false, vec![]));
        assert_eq!(look(Look::Dark, Theme::Light, true), (true, vec![SetTheme(SystemTheme::Dark)]));
        assert_eq!(look(Look::Dark, Theme::Light, true), (true, vec![]));
        assert_eq!(look(Look::Dark, Theme::Light, false).1, [SetTheme(SystemTheme::Dark)]);
        assert_eq!(chosen(&ctx), Look::Dark);
        assert_eq!(look(Look::Light, Theme::Light, false), (false, vec![SetTheme(SystemTheme::SystemDefault)]));
    }
}
