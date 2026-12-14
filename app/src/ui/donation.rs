//! Invito a sostenere openFatt con una donazione, mostrato a ogni avvio del programma.

use eframe::egui::{self, Color32, RichText};

use super::theme::{self, icon};

const HEART: Color32 = Color32::from_rgb(0xd9, 0x3f, 0x5c);

/// Disegna l'invito; restituisce true quando va chiuso (con «Chiudi», o dopo aver aperto la
/// pagina delle donazioni).
pub fn show(ctx: &egui::Context) -> bool {
    let mut close = false;
    theme::window("Sostieni openFatt").id(egui::Id::new("invito_donazione")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(470.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::HEART).size(24.0).color(HEART));
            ui.label(RichText::new("Grazie di usare openFatt!").size(19.0).strong());
        });
        ui.add_space(8.0);
        ui.label("openFatt è software libero e gratuito: niente abbonamenti, niente pubblicità, nessun costo nascosto.");
        ui.add_space(6.0);
        ui.label("Dietro ogni versione ci sono tante ore di lavoro: nuove funzioni, gli adeguamenti alle regole della fatturazione elettronica, le correzioni e le risposte a chi chiede aiuto.");
        ui.add_space(6.0);
        ui.label("Se openFatt ti fa risparmiare tempo (e il costo di un gestionale a pagamento), considera una piccola donazione: anche solo il prezzo di un caffè aiuta a continuarne lo sviluppo e a migliorarlo per tutti.");
        ui.add_space(8.0);
        ui.label(RichText::new("Ogni contributo, anche piccolo, fa davvero la differenza. Grazie di cuore!").strong());
        ui.add_space(14.0);
        ui.horizontal_wrapped(|ui| {
            if theme::primary(ui, icon::HEART, "Fai una piccola donazione su Ko-fi").on_hover_text(crate::services::KOFI_URL).clicked() {
                crate::services::open_kofi();
                close = true;
            }
            if theme::button(ui, icon::X, "Chiudi").clicked() {
                close = true;
            }
        });
        ui.add_space(6.0);
        ui.label(theme::muted(format!("Puoi donare quando vuoi anche da «{} Sostieni openFatt», in basso nella barra di stato.", icon::HEART)).small());
    });
    close
}
