//! Carte fedeltà (raccolta punti) e buoni regalo / gift card.

use eframe::egui::{self, RichText};
use openfatt_core::money::fmt_it_trim;
use openfatt_store::{Card, CardKind, LoyaltySettings};
use rust_decimal::Decimal;

use super::grid::{Col, Grid, Val};
use super::theme::{self, icon, Tone};
use super::widgets::{self, eur};
use super::Ctx;

#[derive(Default)]
pub struct State {
    search: String,
    editing: Option<(Card, Decimal)>,
    movement: Movement,
    settings: Option<LoyaltySettings>,
    grid: Grid,
}

/// Movimento da registrare sulla carta scelta: punti per una fedeltà, euro per un buono.
#[derive(Default)]
struct Movement {
    card: i64,
    qty: Decimal,
    note: String,
}

/// Una carta con i suoi punti, il suo credito e il nome di chi la usa.
type CardRow = (Card, Decimal, Decimal, String);

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let today = chrono::Local::now().date_naive();
    theme::title_row(ui, &["Vendite"], "Carte fedeltà e buoni regalo", None, |ui| {
        if theme::primary(ui, icon::GIFT, "Emetti buono regalo").clicked() {
            st.editing = Some((Card { kind: CardKind::Gift, active: true, issued: Some(today), expiry: Some(openfatt_store::add_months(today, 12)), ..Default::default() }, Decimal::from(50)));
        }
        if theme::button(ui, icon::IDENTIFICATION_CARD, "Nuova carta fedeltà").clicked() {
            st.editing = Some((Card { kind: CardKind::Loyalty, active: true, issued: Some(today), ..Default::default() }, Decimal::ZERO));
        }
    });
    edit_window(ui, cx, st);
    ui.label(theme::muted("I buoni regalo sono buoni multiuso (art. 6-ter DPR 633/72): la vendita del buono non è soggetta a IVA, che si applica quando il buono si spende. Al banco il buono si registra come pagamento con buoni."));
    ui.add_space(4.0);
    rules(ui, cx, st);
    ui.add_space(6.0);
    let search = super::settled(ui.ctx(), "cards_search", &st.search);
    let (rows, version) = super::memo(ui.ctx(), "card_rows", cx.store.generation(), search.clone(), || {
        let list = cx.store.cards(None, &search).unwrap_or_default();
        list.into_iter()
            .map(|c| {
                let (p, a) = cx.store.card_balance(c.id).unwrap_or_default();
                let holder = c.party_id.and_then(|id| cx.store.party(id).ok().flatten()).map(|p| p.display_name()).unwrap_or_else(|| c.holder.clone());
                (c, p, a, holder)
            })
            .collect::<Vec<CardRow>>()
    });
    if let Some(row) = st.grid.single().and_then(|id| rows.iter().find(|r| r.0.id == id)) {
        let side = egui::SidePanel::right("carta").resizable(false).exact_width(360.0).show_separator_line(false);
        theme::panel(ui, side, egui::Frame::new().inner_margin(egui::Margin { left: 8, ..egui::Margin::ZERO }), |ui| {
            theme::contained(ui, |ui| theme::card_frame().show(ui, |ui| card(ui, cx, st, row, today)));
        });
    }
    theme::panel(ui, egui::CentralPanel::default(), egui::Frame::new(), |ui| {
        theme::card_frame().show(ui, |ui| {
            let cols: Vec<Col<CardRow>> = vec![
                Col::text("code", "Codice", 130.0, |r: &CardRow| r.0.code.clone()),
                Col::text("kind", "Tipo", 80.0, |r: &CardRow| if r.0.kind == CardKind::Gift { "Buono".to_string() } else { "Fedeltà".to_string() }).group(),
                Col::text("holder", "Intestatario", 240.0, |r: &CardRow| r.3.clone()).opens(|r: &CardRow| r.0.party_id.map(super::quick::Ref::Party)),
                Col::new("balance", "Saldo", 110.0, |r: &CardRow| if r.0.kind == CardKind::Gift { Val::Money(r.2) } else { Val::Num(r.1, 0) }).right().render(|ui, r: &CardRow| {
                    super::grid::right_cell(ui, |ui| {
                        ui.label(balance(r));
                    });
                }),
                Col::new("expiry", "Scadenza", 90.0, |r: &CardRow| Val::Date(r.0.expiry)),
                Col::new("active", "Attiva", 60.0, |r: &CardRow| Val::Bool(r.0.active)).hidden().group(),
            ];
            theme::split_row(ui, "carte", |ui| {
                widgets::sized(ui, egui::TextEdit::singleline(&mut st.search).hint_text(format!("{}  codice o intestatario", icon::MAGNIFYING_GLASS)), 260.0);
            }, |ui| st.grid.toolbar(ui, cx.store, cx.msgs, &cols, &rows, "Carte e buoni"));
            ui.add_space(4.0);
            st.grid.name = "carte";
            st.grid.version = version;
            st.grid.empty = if search.trim().is_empty() { "Ancora nessuna carta e nessun buono" } else { "Nessuna carta trovata" };
            let h = ui.available_height() - 4.0;
            let ev = st.grid.show(ui, cx.store, &cols, &rows, |r| r.0.id, h, false, 22.0);
            if let Some(r) = ev.opened.and_then(|id| rows.iter().find(|r| r.0.id == id)) {
                st.editing = Some((r.0.clone(), Decimal::ZERO));
            }
        });
    });
}

/// "120 punti" o "€ 35,00".
fn balance(r: &CardRow) -> String {
    if r.0.kind == CardKind::Gift {
        format!("€ {}", eur(r.2))
    } else {
        format!("{} punti", fmt_it_trim(r.1, 0, 0))
    }
}

fn rules(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let s: &mut LoyaltySettings = st.settings.get_or_insert_with(|| cx.store.get_setting("loyalty").unwrap_or_default());
    egui::CollapsingHeader::new("Regole della raccolta punti").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Punti per ogni euro speso");
            widgets::dec_field(ui, "lp_ppe", &mut s.points_per_euro, 60.0, 2);
            ui.label("Valore di un punto (€)");
            widgets::dec_field(ui, "lp_epp", &mut s.euro_per_point, 60.0, 4);
            ui.label("Punti minimi per lo sconto");
            widgets::dec_field(ui, "lp_min", &mut s.min_redeem, 60.0, 0);
            if theme::primary(ui, icon::CHECK, "Salva").clicked() {
                cx.msgs.check(cx.store.set_setting("loyalty", s), "Regole salvate");
            }
        });
    });
}

/// La carta scelta: quanto c'è sopra, il movimento da registrare e quelli già fatti.
fn card(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State, row: &CardRow, today: chrono::NaiveDate) {
    let (c, points, _, holder) = row;
    ui.set_width(ui.available_width());
    if st.movement.card != c.id {
        st.movement = Movement { card: c.id, ..Default::default() };
    }
    let gift = c.kind == CardKind::Gift;
    theme::split_row(ui, "carta", |ui| {
        ui.label(theme::bold(&c.code).size(18.0));
        theme::pill(ui, c.kind.label(), Tone::Neutral);
        if !c.active {
            theme::pill(ui, "Non attiva", Tone::Negative);
        } else if c.expiry.is_some_and(|e| e < today) {
            theme::pill(ui, "Scaduta", Tone::Negative);
        }
    }, |ui| {
        if theme::row_button(ui, icon::PENCIL_SIMPLE, "Modifica").clicked() {
            st.editing = Some((c.clone(), Decimal::ZERO));
        }
    });
    if !holder.is_empty() {
        match c.party_id {
            Some(id) => {
                super::quick::link(ui, holder.clone(), super::quick::Ref::Party(id));
            }
            None => {
                ui.label(holder);
            }
        }
    }
    ui.add_space(4.0);
    ui.label(theme::bold(if gift { format!("Credito {}", balance(row)) } else { balance(row) }).size(22.0));
    if !gift {
        let s: LoyaltySettings = cx.store.get_setting("loyalty").unwrap_or_default();
        ui.label(theme::muted(format!("valgono € {} di sconto", eur(*points * s.euro_per_point))));
    }
    if let Some(e) = c.expiry {
        ui.label(theme::muted(format!("Scade il {}", e.format("%d/%m/%Y"))));
    }
    ui.add_space(6.0);
    let m = &mut st.movement;
    ui.horizontal(|ui| {
        ui.label(if gift { "Importo €" } else { "Punti" });
        if gift {
            widgets::money_field(ui, "mv_qty", &mut m.qty, 70.0, 2);
        } else {
            widgets::dec_field(ui, "mv_qty", &mut m.qty, 70.0, 0);
        }
        let room = (ui.available_width() - 8.0).max(60.0);
        widgets::sized(ui, egui::TextEdit::singleline(&mut m.note).hint_text("nota"), room);
    });
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        for (sign, glyph, name) in [(Decimal::ONE, icon::PLUS, "Accredita"), (Decimal::NEGATIVE_ONE, icon::MINUS, "Utilizza")] {
            if theme::button(ui, glyph, name).clicked() {
                let q = m.qty.abs() * sign;
                if q.is_zero() {
                    cx.msgs.warn(if gift { "Scrivere l'importo da accreditare o utilizzare" } else { "Scrivere quanti punti accreditare o utilizzare" });
                    continue;
                }
                let (p, a) = if gift { (Decimal::ZERO, q) } else { (q, Decimal::ZERO) };
                if cx.msgs.check(cx.store.add_card_move(c.id, today, p, a, None, m.note.trim()), "Movimento registrato").is_some() {
                    *m = Movement { card: c.id, ..Default::default() };
                }
            }
        }
    });
    ui.add_space(6.0);
    theme::rule(ui);
    ui.add_space(4.0);
    let moves = cx.store.card_moves(c.id).unwrap_or_default();
    if moves.is_empty() {
        ui.label(theme::muted("Ancora nessun movimento"));
        return;
    }
    egui::ScrollArea::vertical().id_salt("card_moves").auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("card_moves").num_columns(3).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            for x in moves.iter().rev().take(30) {
                ui.label(theme::muted(x.date.format("%d/%m/%Y").to_string()));
                super::grid::right_cell(ui, |ui| {
                    let (v, text) = if x.points.is_zero() { (x.amount, format!("€ {}", eur(x.amount))) } else { (x.points, format!("{} punti", fmt_it_trim(x.points, 0, 0))) };
                    ui.label(RichText::new(text).color(if v < Decimal::ZERO { widgets::RED } else { theme::INK }));
                });
                ui.add(egui::Label::new(theme::muted(&x.note)).truncate());
                ui.end_row();
            }
        });
    });
}

fn edit_window(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    let Some((c, initial)) = &mut st.editing else { return };
    let mut close = false;
    let today = chrono::Local::now().date_naive();
    crate::ui::theme::window(c.kind.label()).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ui.ctx(), |ui| {
        egui::Grid::new("card_form").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Codice");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.code).hint_text("automatico o letto col lettore"), 180.0);
            ui.end_row();
            ui.label("Cliente");
            let current = c.party_id.and_then(|id| cx.store.party(id).ok().flatten()).map(|p| p.display_name()).unwrap_or_default();
            if let Some(p) = widgets::party_picker(ui, cx.store, "card_party", &current, Some(openfatt_core::model::PartyRole::Customer), 240.0) {
                c.party_id = Some(p.id);
            }
            ui.end_row();
            ui.label("Intestatario");
            widgets::sized(ui, egui::TextEdit::singleline(&mut c.holder).hint_text("se non è un cliente in anagrafica"), 240.0);
            ui.end_row();
            ui.label("Scadenza");
            widgets::opt_date_field(ui, "card_exp", &mut c.expiry);
            ui.end_row();
            if c.id == 0 && c.kind == CardKind::Gift {
                ui.label("Importo del buono");
                widgets::money_field(ui, "card_amt", initial, 80.0, 2);
                ui.end_row();
            }
            ui.label("");
            ui.checkbox(&mut c.active, "Attiva");
            ui.end_row();
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, icon::CHECK, "Salva").clicked() {
                let is_new = c.id == 0;
                // il buono, il suo credito e l'incasso: o tutto o niente
                let done = cx.store.with_transaction(|| {
                    let saved = cx.store.save_card(c)?;
                    if is_new && saved.kind == CardKind::Gift && !initial.is_zero() {
                        cx.store.add_card_move(saved.id, today, Decimal::ZERO, *initial, None, "Emissione del buono")?;
                        // incasso del buono in prima nota: operazione fuori campo IVA (art. 6-ter)
                        let e = openfatt_core::model::CashEntry { date: today, description: format!("Vendita buono multiuso {} (fuori campo IVA art. 6-ter DPR 633/72)", saved.code), amount: *initial, category: "Buoni regalo".into(), party_id: saved.party_id, ..Default::default() };
                        cx.store.add_cash_entry(&e)?;
                    }
                    Ok(saved)
                });
                if let Some(saved) = cx.msgs.check(done, "Carta salvata") {
                    if is_new {
                        // la carta nuova si vede subito, qualunque cosa si stesse cercando
                        st.search.clear();
                        st.grid.select_only(saved.id);
                    }
                    close = true;
                }
            }
            if theme::button(ui, icon::X, "Annulla").clicked() {
                close = true;
            }
        });
    });
    if close {
        st.editing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::headless::Headless;
    use super::*;
    use openfatt_core::dec;

    /// I movimenti di una carta non finiscono su quella aperta dopo, un movimento già registrato
    /// non si ripete con un secondo clic, e senza una quantità non si registra niente.
    #[test]
    fn movimenti_di_una_carta_alla_volta() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        crate::demo::populate(&s).unwrap();
        let of = |kind| s.cards(Some(kind), "").unwrap().remove(0);
        let (points, gift) = (of(CardKind::Loyalty), of(CardKind::Gift));
        assert_eq!((s.card_balance(points.id).unwrap().0, s.card_balance(gift.id).unwrap().1), (dec!(120), dec!(50)));
        let (mut ui, mut msgs, mut nav, mut st) = (Headless::new(), super::super::Msgs::default(), Vec::new(), State::default());
        macro_rules! draw {
            () => {
                &mut |x: &egui::Context| {
                    theme::install(x);
                    egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &mut st));
                }
            };
        }
        macro_rules! write {
            ($label:expr, $n:expr) => {
                let at = ui.find($label).unwrap() + egui::vec2(60.0, 0.0);
                ui.click_at(at, draw!());
                ui.type_text($n, draw!());
                ui.key(egui::Key::Tab, draw!());
            };
        }
        ui.settle(draw!());
        ui.click(&points.code, draw!());
        write!("=Punti", "30");
        // punti scritti e non registrati: aprendo il buono il campo è vuoto
        ui.click(&gift.code, draw!());
        ui.click_on_top(&format!("{}Accredita", icon::PLUS), draw!());
        assert_eq!((s.card_balance(points.id).unwrap().0, s.card_balance(gift.id).unwrap()), (dec!(120), (dec!(0), dec!(50))));
        assert!(msgs.list.iter().any(|m| m.text.contains("Scrivere l'importo")));
        // un movimento registrato lascia il campo vuoto: il secondo clic non lo ripete
        write!("=Importo €", "12,50");
        for _ in 0..2 {
            ui.click_on_top(&format!("{}Utilizza", icon::MINUS), draw!());
        }
        assert_eq!(s.card_balance(gift.id).unwrap().1, dec!(37.5));
        assert_eq!(s.card_moves(gift.id).unwrap().len(), 2);
    }

    /// Buono emesso: credito e incasso in prima nota insieme. Se il credito non si può scrivere
    /// non resta nemmeno la carta.
    #[test]
    fn buono_emesso_tutto_o_niente() {
        let s = openfatt_store::Store::open_in_memory().unwrap();
        let (mut ui, mut msgs, mut nav, mut st) = (Headless::new(), super::super::Msgs::default(), Vec::new(), State::default());
        macro_rules! draw {
            () => {
                &mut |x: &egui::Context| {
                    theme::install(x);
                    egui::CentralPanel::default().show(x, |ui| show(ui, &mut Ctx { store: &s, msgs: &mut msgs, nav: &mut nav }, &mut st));
                }
            };
        }
        ui.settle(draw!());
        for (amount, cards, cash) in [(dec!(-10), 0, dec!(0)), (dec!(80), 1, dec!(80))] {
            ui.click("Emetti buono regalo", draw!());
            let Some(e) = &mut st.editing else { panic!("finestra non aperta") };
            e.1 = amount;
            ui.settle(draw!());
            ui.click_on_top(&format!("{}  Salva", icon::CHECK), draw!());
            assert_eq!(s.cards(None, "").unwrap().len(), cards);
            assert_eq!(s.cash_entries(None, None, None).unwrap().iter().map(|e| e.amount).sum::<Decimal>(), cash);
            st.editing = None;
        }
    }
}
