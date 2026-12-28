//! Impostazioni aperte per essere cambiate: si sa se c'è qualcosa da salvare, si può tornare
//! indietro, e finché non si tocca niente seguono l'archivio (le altre postazioni e il programma
//! stesso possono averle cambiate nel frattempo).

use eframe::egui::{self, RichText, Ui};

use super::theme::{self, icon};
use super::widgets::ORANGE;

pub struct Edited<T> {
    open: Option<Open<T>>,
}

struct Open<T> {
    generation: u64,
    saved: T,
    now: T,
}

impl<T> Default for Edited<T> {
    fn default() -> Self {
        Edited { open: None }
    }
}

impl<T: Clone + PartialEq> Edited<T> {
    /// Quello che si sta cambiando, letto dall'archivio la prima volta e ogni volta che
    /// l'archivio cambia, ma solo se qui non c'è niente da salvare.
    pub fn edit(&mut self, generation: u64, load: impl FnOnce() -> T) -> &mut T {
        if self.open.as_ref().is_none_or(|o| o.generation != generation && o.saved == o.now) {
            let v = load();
            self.open = Some(Open { generation, saved: v.clone(), now: v });
        }
        &mut self.open.as_mut().unwrap().now
    }

    /// Quello che si sta cambiando, già aperto con [`Self::edit`].
    pub fn now(&mut self) -> &mut T {
        &mut self.open.as_mut().expect("scheda non aperta").now
    }

    pub fn dirty(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.saved != o.now)
    }

    /// Com'era quando è stato letto e com'è adesso.
    pub fn both(&self) -> Option<(&T, &T)> {
        self.open.as_ref().map(|o| (&o.saved, &o.now))
    }

    /// Dopo il salvataggio, o per rinunciare alle modifiche: si riparte dall'archivio.
    pub fn close(&mut self) {
        self.open = None;
    }

    /// Accanto al pulsante Salva: dice che c'è qualcosa da salvare e permette di rinunciare.
    pub fn status(&mut self, ui: &mut Ui) {
        if self.dirty() {
            ui.label(RichText::new(format!("{}  Modifiche non salvate", icon::WARNING_CIRCLE)).color(ORANGE));
            if theme::ghost(ui, true, icon::ARROW_COUNTER_CLOCKWISE, "Annulla modifiche").clicked() {
                self.close();
            }
        }
    }
}

/// Puntino sull'angolo di una scheda che ha modifiche da salvare: non ne cambia la larghezza,
/// così mentre si scrive niente si sposta.
pub fn dot(ui: &Ui, tab: &egui::Response) {
    ui.painter().circle_filled(tab.rect.right_top() + egui::vec2(-4.0, 4.0), 3.0, ORANGE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segue_l_archivio_finche_non_si_tocca() {
        let mut d: Edited<String> = Edited::default();
        assert!(!d.dirty());
        assert_eq!(d.edit(1, || "uno".into()), "uno");
        // l'archivio cambia e qui non si è toccato niente: si rilegge
        assert_eq!(d.edit(2, || "due".into()), "due");
        d.edit(2, || unreachable!()).push('!');
        assert!(d.dirty());
        // con qualcosa da salvare non si rilegge
        assert_eq!(d.edit(3, || unreachable!()), "due!");
        assert_eq!(d.both().map(|(a, b)| (a.as_str(), b.as_str())), Some(("due", "due!")));
        d.close();
        assert_eq!(d.edit(3, || "tre".into()), "tre");
        assert!(!d.dirty());
    }
}
