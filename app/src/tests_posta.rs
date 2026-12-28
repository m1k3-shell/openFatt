//! Prove della PEC e delle email nel programma intero: password rifiutate, invii interrotti,
//! serie di fatture, messaggi che tornano nella finestra. Nessuna prova spedisce davvero
//! (vedi `services::spawn_send` e `mailer::spawn`).

use super::tests_uscite::app;
use super::*;
use crate::ui::headless::Headless;
use openfatt_pec::PecError;
use openfatt_store::{Direction, EInvoiceStatus, MailStatus};

/// Archivio dimostrativo con la casella PEC impostata e le fatture elettroniche generate.
fn app_with_pec(address: &str) -> (OpenFattApp, Vec<i64>) {
    let mut a = app();
    let s = a.store.as_ref().unwrap();
    s.set_setting("pec", &openfatt_pec::PecConfig { address: address.into(), smtp_host: "smtp.pec.example".into(), imap_host: "imap.pec.example".into(), ..Default::default() }).unwrap();
    // tre fatture uguali alla prima, per avere una serie
    let first = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Invoice], ..Default::default() }).unwrap().into_iter().find(|d| d.number.is_some()).unwrap();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let copy = s.duplicate_document(first.id, None).unwrap();
        let d = s.issue_document(copy.id).unwrap();
        ids.push(services::create_einvoice(s, d.id).unwrap().0.id);
    }
    a.screen = Screen::EInvoicesOut;
    (a, ids)
}

fn status(a: &OpenFattApp, id: i64) -> (EInvoiceStatus, bool) {
    let e = a.store.as_ref().unwrap().einvoice(id).unwrap();
    (e.status, e.unsure)
}

fn told(a: &OpenFattApp, text: &str) -> bool {
    a.msgs.list.iter().any(|m| m.text.contains(text)) || a.msgs.dialog.as_ref().is_some_and(|(t, b)| t.contains(text) || b.contains(text))
}

/// L'esito che il gestore PEC darebbe all'invio in corso.
fn answer(a: &mut OpenFattApp, ui: &mut Headless, id: i64, result: Result<String, PecError>) {
    a.pec_tx.send(PecJobResult::Sent { einvoice_id: id, result }).unwrap();
    ui.settle(&mut |c| a.draw(c));
}

/// Tre fatture in fila: una alla volta, nell'ordine scelto, con un messaggio solo alla fine.
#[test]
fn serie_di_fatture() {
    let (mut a, ids) = app_with_pec("serie@pec.example");
    let mut ui = Headless::new();
    a.session_password = Some("giusta".into());
    a.nav.push(Nav::PecSendMany(ids.clone()));
    ui.settle(&mut |c| a.draw(c));
    assert!(ui.shows("ne restano altre 2"), "{:?}", a.pec_busy);
    // un'altra operazione nel frattempo si rifiuta dicendolo
    a.nav.push(Nav::PecSendMany(vec![ids[2]]));
    ui.settle(&mut |c| a.draw(c));
    assert!(told(&a, "già in corso"));
    assert_eq!(status(&a, ids[0]), (EInvoiceStatus::ToSend, true));
    assert_eq!(status(&a, ids[1]), (EInvoiceStatus::ToSend, false));
    for id in &ids {
        answer(&mut a, &mut ui, *id, Ok("Inviata".into()));
        assert_eq!(status(&a, *id), (EInvoiceStatus::Sent, false));
    }
    assert!(a.pec_busy.is_none() && told(&a, "3 fatture inviate allo SdI"));
}

/// Se una della serie non parte ci si ferma, e si dice quante sono partite e quante no.
#[test]
fn serie_interrotta() {
    let (mut a, ids) = app_with_pec("interrotta@pec.example");
    let mut ui = Headless::new();
    a.session_password = Some("giusta".into());
    a.nav.push(Nav::PecSendMany(ids.clone()));
    ui.settle(&mut |c| a.draw(c));
    answer(&mut a, &mut ui, ids[0], Ok("Inviata".into()));
    answer(&mut a, &mut ui, ids[1], Err(PecError::Smtp("casella piena".into())));
    assert!(told(&a, "Dopo 1 fattura inviata") && told(&a, "Un'altra fattura non è stata inviata"), "{:?}", a.msgs.list.iter().map(|m| &m.text).collect::<Vec<_>>());
    // rifiutata dal gestore: di certo non è partita, si può rimandare senza domande
    assert_eq!(status(&a, ids[1]), (EInvoiceStatus::ToSend, false));
    assert!(a.pec_busy.is_none() && a.pec_queue.is_empty());
}

/// Collegamento caduto a metà: resta il dubbio, e prima di rimandarla si chiede.
#[test]
fn invio_incerto() {
    let (mut a, ids) = app_with_pec("incerto@pec.example");
    let mut ui = Headless::new();
    a.session_password = Some("giusta".into());
    a.nav.push(Nav::PecSend(ids[0]));
    ui.settle(&mut |c| a.draw(c));
    answer(&mut a, &mut ui, ids[0], Err(PecError::Uncertain("tempo scaduto".into())));
    assert!(ui.shows("Non si sa se la fattura è partita"));
    assert_eq!(status(&a, ids[0]), (EInvoiceStatus::ToSend, true));
    a.msgs.dialog = None;
    a.nav.push(Nav::PecSend(ids[0]));
    ui.settle(&mut |c| a.draw(c));
    assert!(ui.shows("Inviarla comunque di nuovo?") && a.pec_busy.is_none());
    ui.click_on_top("\u{E4F6}Annulla", &mut |c| a.draw(c));
    assert!(a.pec_again.is_none() && a.pec_busy.is_none());
    a.nav.push(Nav::PecSend(ids[0]));
    ui.settle(&mut |c| a.draw(c));
    ui.click("Conferma", &mut |c| a.draw(c));
    assert!(a.pec_again.is_none() && a.pec_busy.is_some());
}

/// Una fattura della serie che intanto è stata inviata da un'altra postazione, o che risulta in
/// invio, si salta dicendo perché: le altre partono.
#[test]
fn serie_con_fatture_da_saltare() {
    let (mut a, ids) = app_with_pec("saltate@pec.example");
    let mut ui = Headless::new();
    a.session_password = Some("giusta".into());
    a.nav.push(Nav::PecSendMany(ids.clone()));
    ui.settle(&mut |c| a.draw(c));
    let s = a.store.as_ref().unwrap();
    s.begin_einvoice_sending(ids[1], false).unwrap();
    s.mark_einvoice_sent(ids[1], "Inviata da un'altra postazione").unwrap();
    answer(&mut a, &mut ui, ids[0], Ok("Inviata".into()));
    assert!(a.pec_busy.is_some() && status(&a, ids[2]) == (EInvoiceStatus::ToSend, true), "si passa alla terza");
    answer(&mut a, &mut ui, ids[2], Ok("Inviata".into()));
    let number = a.store.as_ref().unwrap().einvoice(ids[1]).unwrap().doc_number.clone();
    assert!(told(&a, "2 fatture inviate allo SdI") && told(&a, &format!("Fattura non inviata. {}", number)) && told(&a, "non è più fra quelle da inviare"), "{:?}", a.msgs.list.iter().map(|m| &m.text).collect::<Vec<_>>());
    // nessuna si può inviare: si dice di tutte, e non si aspetta niente
    a.nav.push(Nav::PecSendMany(ids.clone()));
    ui.settle(&mut |c| a.draw(c));
    assert!(a.pec_busy.is_none() && ui.shows("3 fatture non inviate"));
    assert!(ids.iter().all(|id| status(&a, *id) == (EInvoiceStatus::Sent, false)));
}

/// Partita, ma l'archivio non riesce ad annotarlo: si dice che cosa premere, e che il resto della
/// serie non è partito.
#[test]
fn partita_ma_non_annotata() {
    let (mut a, ids) = app_with_pec("annotata@pec.example");
    let mut ui = Headless::new();
    a.session_password = Some("giusta".into());
    a.nav.push(Nav::PecSendMany(ids.clone()));
    ui.settle(&mut |c| a.draw(c));
    // (qui: come se la fattura non ci fosse più)
    answer(&mut a, &mut ui, 999_999, Ok("Inviata".into()));
    assert!(told(&a, "NON inviarla di nuovo") && told(&a, "Le altre 2 fatture della serie non sono state inviate"), "{:?}", a.msgs.dialog);
    assert!(a.pec_busy.is_none() && a.pec_queue.is_empty());
    // resta il dubbio: il pulsante indicato c'è
    assert_eq!(status(&a, ids[0]), (EInvoiceStatus::ToSend, true));
}

/// Se il programma si blocca durante una serie, quella in corso si annota e le altre restano da
/// inviare: chi rientra trova scritto quante sono partite.
#[test]
fn serie_interrotta_dal_blocco() {
    let (mut a, ids) = app_with_pec("blocco@pec.example");
    let mut ui = Headless::new();
    a.session_password = Some("giusta".into());
    a.nav.push(Nav::PecSendMany(ids.clone()));
    ui.settle(&mut |c| a.draw(c));
    a.needs_login = true;
    answer(&mut a, &mut ui, ids[0], Ok("Inviata".into()));
    assert!(told(&a, "Una è partita") && told(&a, "2 fatture"), "{:?}", a.msgs.dialog);
    assert!(a.pec_busy.is_none() && a.pec_queue.is_empty());
    assert_eq!((status(&a, ids[0]), status(&a, ids[1])), ((EInvoiceStatus::Sent, false), (EInvoiceStatus::ToSend, false)));
}

/// Invio di esito incerto: la fattura non si tocca finché non si dice com'è andata, guardando
/// nella casella PEC. Un tentativo ripetuto e fallito non toglie il dubbio del primo.
#[test]
fn invio_incerto_da_chiarire() {
    let (mut a, ids) = app_with_pec("chiarire@pec.example");
    let mut ui = Headless::new();
    a.session_password = Some("giusta".into());
    for id in &ids[..2] {
        a.nav.push(Nav::PecSend(*id));
        ui.settle(&mut |c| a.draw(c));
        answer(&mut a, &mut ui, *id, Err(PecError::Uncertain("tempo scaduto".into())));
        a.msgs.dialog = None;
    }
    let pick = |a: &mut OpenFattApp, ui: &mut Headless, id: i64| {
        let n = a.store.as_ref().unwrap().einvoice(id).unwrap().doc_number.clone();
        ui.settle(&mut |c| a.draw(c));
        let at = ui.find(&format!("={}", n)).expect("la riga della fattura");
        ui.click_at(at, &mut |c| a.draw(c));
        ui.settle(&mut |c| a.draw(c));
    };
    pick(&mut a, &mut ui, ids[0]);
    assert!(ui.shows("È partita") && ui.shows("Non è partita") && !ui.shows("Segna come inviata") && !ui.shows("Carica file firmato") && !ui.shows("Elimina"));
    // si ripete lo stesso, ma il gestore rifiuta: del primo invio non si sa ancora niente
    a.nav.push(Nav::PecSend(ids[0]));
    ui.settle(&mut |c| a.draw(c));
    ui.click("Conferma", &mut |c| a.draw(c));
    answer(&mut a, &mut ui, ids[0], Err(PecError::Smtp("casella piena".into())));
    assert_eq!(status(&a, ids[0]), (EInvoiceStatus::ToSend, true));
    assert!(a.store.as_ref().unwrap().einvoice(ids[0]).unwrap().last_message.contains("L'ultimo tentativo non è riuscito"));
    // era partita
    ui.click("È partita", &mut |c| a.draw(c));
    ui.click("Conferma", &mut |c| a.draw(c));
    assert_eq!(status(&a, ids[0]), (EInvoiceStatus::Sent, false));
    // l'altra no: torna com'era
    pick(&mut a, &mut ui, ids[1]);
    ui.click("Non è partita", &mut |c| a.draw(c));
    ui.click("Conferma", &mut |c| a.draw(c));
    ui.settle(&mut |c| a.draw(c));
    assert_eq!(status(&a, ids[1]), (EInvoiceStatus::ToSend, false));
    assert!(ui.shows("Segna come inviata") && ui.shows("Elimina") && !ui.shows("Non è partita"));
    // la domanda "inviarla di nuovo?" si chiude da sola quando il dubbio non c'è più
    a.pec_again = Some(ids[0]);
    answer(&mut a, &mut ui, ids[2], Ok("Inviata".into()));
    assert!(a.pec_again.is_none());
}

/// La password sbagliata si richiede con la spiegazione, e quella nuova si memorizza solo
/// quando il server l'ha accettata: prima una password sbagliata salvata bloccava ogni invio.
#[test]
fn password_pec_rifiutata() {
    let (mut a, ids) = app_with_pec("rifiutata@pec.example");
    let mut ui = Headless::new();
    let cfg = services::pec_config(a.store.as_ref().unwrap());
    config::save_pec_password(&cfg, "vecchia").unwrap();
    a.nav.push(Nav::PecSend(ids[0]));
    ui.settle(&mut |c| a.draw(c));
    assert!(a.pec_busy.is_some() && a.password_prompt.is_none(), "con la password salvata parte subito");
    answer(&mut a, &mut ui, ids[0], Err(PecError::Auth("535 credenziali non valide".into())));
    assert!(ui.shows("La password usata finora non è stata accettata"));
    assert_eq!(status(&a, ids[0]), (EInvoiceStatus::ToSend, false), "non è partita");
    // un altro errore di battitura: si richiede ancora, senza memorizzare niente
    ui.type_text("quasi", &mut |c| a.draw(c));
    ui.click("Continua", &mut |c| a.draw(c));
    assert!(a.pec_busy.is_some());
    assert_eq!(config::pec_password(&cfg).as_deref(), Some("vecchia"));
    answer(&mut a, &mut ui, ids[0], Err(PecError::Auth("535 credenziali non valide".into())));
    ui.type_text("giusta", &mut |c| a.draw(c));
    ui.click("Continua", &mut |c| a.draw(c));
    answer(&mut a, &mut ui, ids[0], Ok("Inviata".into()));
    assert_eq!(config::pec_password(&cfg).as_deref(), Some("giusta"));
    assert_eq!(status(&a, ids[0]), (EInvoiceStatus::Sent, false));
    assert!(a.password_prompt.is_none() && a.password_refused.is_none());
}

/// Aspetta il lavoro di invio delle email (è in un thread) disegnando il programma.
fn until_sent(a: &mut OpenFattApp, ui: &mut Headless) {
    for _ in 0..400 {
        ui.settle(&mut |c| a.draw(c));
        if a.composer.in_flight == 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("invio mai finito");
}

/// Una email che non parte torna nella finestra con il motivo e il testo com'era; la password
/// si richiede solo se il server l'ha rifiutata, e si memorizza dopo il primo invio riuscito.
#[test]
fn email_che_tornano_indietro() {
    let mut a = app();
    let mut ui = Headless::new();
    a.composer = ui::mail::Composer::demo(a.store.as_ref().unwrap(), false);
    a.composer.queue[1].to = "rifiutato@example.com".into();
    a.composer.queue[1].body = "Testo scritto a mano".into();
    let (acc, _) = crate::mailer::account_for(a.store.as_ref().unwrap(), false).unwrap();
    // senza password non parte niente e non si perde niente
    ui.click("Invia tutti (2)", &mut |c| a.draw(c));
    assert!(told(&a, "Inserire la password") && a.composer.queue.len() == 2 && a.composer.in_flight == 0);
    let password = |ui: &mut Headless, a: &mut OpenFattApp, text: &str| {
        ui.settle(&mut |c| a.draw(c));
        let p = ui::headless::find_text(&ui.shapes, "Password della casella").expect("la password va chiesta");
        // il campo è subito a destra della scritta
        let at = egui::pos2(p.x + 150.0, p.y);
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        ui.frame(vec![egui::Event::PointerMoved(at)], &mut |c| a.draw(c));
        ui.frame(vec![press(true)], &mut |c| a.draw(c));
        ui.frame(vec![press(false)], &mut |c| a.draw(c));
        ui.type_text(text, &mut |c| a.draw(c));
    };
    password(&mut ui, &mut a, "sbagliata");
    ui.click("Invia tutti (2)", &mut |c| a.draw(c));
    until_sent(&mut a, &mut ui);
    assert_eq!(a.composer.queue.len(), 2);
    assert!(a.composer.queue.iter().all(|c| c.note.contains("non accetta la password")), "{:?}", a.composer.queue[0].note);
    assert!(ui.shows("La password usata finora non è stata accettata"));
    assert_eq!(crate::mailer::smtp_password(&acc), None, "una password sbagliata non si memorizza");
    // con quella giusta la prima parte, la seconda torna con il suo motivo
    password(&mut ui, &mut a, "giusta");
    ui.click("Invia tutti (2)", &mut |c| a.draw(c));
    until_sent(&mut a, &mut ui);
    assert_eq!(crate::mailer::smtp_password(&acc).as_deref(), Some("giusta"));
    assert_eq!(a.composer.queue.len(), 1);
    let left = &a.composer.queue[0];
    assert!(left.body == "Testo scritto a mano" && left.note.contains("casella inesistente"), "{}", left.note);
    assert!(told(&a, "Email inviata. Email per"));
    // corretto l'indirizzo parte anche lei, senza chiedere altro
    a.composer.queue[0].to = "corretto@example.com".into();
    ui.settle(&mut |c| a.draw(c));
    assert!(!ui.shows("Password della casella"));
    ui.click_on_top(&format!("{}  Invia", theme::icon::PAPER_PLANE_TILT), &mut |c| a.draw(c));
    until_sent(&mut a, &mut ui);
    assert!(a.composer.queue.is_empty());
    let log = a.store.as_ref().unwrap().mail_log(None, None, 100).unwrap();
    assert_eq!(log.iter().filter(|l| l.status == MailStatus::Sent).count(), 2);
    assert_eq!(log.iter().filter(|l| l.status == MailStatus::Failed).count(), 3);
}

/// Messaggi preparati uno dopo l'altro: il nuovo si mostra subito e quelli che aspettavano
/// restano; quello che torna indietro non prende il posto di quello che si sta scrivendo.
#[test]
fn email_in_attesa() {
    let mut a = app();
    a.composer = ui::mail::Composer::demo(a.store.as_ref().unwrap(), false);
    a.composer.queue[0].body = "Testo scritto a mano".into();
    let s = a.store.as_ref().unwrap();
    // una casella tutta sua: le password sono in comune fra le prove
    s.set_setting("mail", &openfatt_pec::mail::MailConfig { address: "attesa@azienda.example".into(), ..crate::mailer::mail_config(s) }).unwrap();
    let docs: Vec<i64> = a.composer.queue.iter().map(|c| c.document_id.unwrap()).collect();
    let party = s.parties(&Default::default()).unwrap().remove(0);
    let note = |subject: &str| crate::mailer::for_communication(s, &party, subject, "Testo");
    a.composer.open(vec![note("Chiusura estiva")]);
    a.composer.open(vec![note("Nuovo listino")]);
    // lo stesso documento preparato di nuovo prende il posto di prima
    a.composer.open(vec![crate::mailer::for_document(s, &s.document(docs[1]).unwrap()).unwrap()]);
    let subjects: Vec<(Option<i64>, String)> = a.composer.queue.iter().map(|c| (c.document_id, if c.document_id.is_none() { c.subject.clone() } else { String::new() })).collect();
    assert_eq!(subjects, [(Some(docs[1]), String::new()), (None, "Nuovo listino".into()), (None, "Chiusura estiva".into()), (Some(docs[0]), String::new())]);
    assert_eq!(a.composer.queue[3].body, "Testo scritto a mano");

    // uno parte e torna indietro mentre si scrive il successivo
    let (acc, _) = crate::mailer::account_for(s, false).unwrap();
    crate::mailer::save_smtp_password(&acc, "giusta").unwrap();
    let mut ui = Headless::new();
    a.composer.queue[0].to = "rifiutato@example.com".into();
    ui.settle(&mut |c| a.draw(c));
    ui.click_on_top(&format!("{}  Invia", theme::icon::PAPER_PLANE_TILT), &mut |c| a.draw(c));
    until_sent(&mut a, &mut ui);
    assert_eq!(a.composer.queue.iter().map(|c| c.note.contains("casella inesistente")).collect::<Vec<_>>(), [false, true, false, false]);
    assert_eq!(a.composer.queue[0].subject, "Nuovo listino");

    // accede un altro utente mentre un messaggio parte: non gli torna nella finestra
    let lost = Box::new(a.composer.queue[1].clone());
    a.composer.in_flight = 1;
    a.reset_states();
    a.mail_tx.send(MailJobResult::Done { compose: lost, round: 0, address: acc.address, password: "giusta".into(), result: Err(PecError::Smtp("550 casella inesistente".into())) }).unwrap();
    a.mail_tx.send(MailJobResult::Finished).unwrap();
    until_sent(&mut a, &mut ui);
    assert!(a.composer.queue.is_empty() && ui.shows("Email non inviate") && told(&a, "casella inesistente"));
    assert_eq!(a.store.as_ref().unwrap().mail_log(None, None, 100).unwrap().iter().filter(|l| l.status == MailStatus::Failed).count(), 2);
}

/// Solleciti a molti clienti: si preparano un po' alla volta con la finestra che resta viva, e
/// alla fine c'è un messaggio per ciascuno con la sua fattura allegata.
#[test]
fn solleciti_a_piu_clienti() {
    let mut a = app();
    let s = a.store.as_ref().unwrap();
    let day = chrono::Local::now().date_naive() - chrono::Duration::days(60);
    let model = s.documents(&openfatt_store::DocFilter { kinds: vec![DocKind::Invoice], ..Default::default() }).unwrap().into_iter().find(|d| d.number.is_some()).unwrap();
    let mut wanted = std::collections::BTreeSet::new();
    for i in 0..12 {
        let p = s.save_party(&openfatt_core::model::Party { name: format!("Ritardatario {i}"), email: format!("cliente{i}@example.com"), vat_number: "01234567897".into(), ..Default::default() }).unwrap();
        let mut d = s.duplicate_document(model.id, None).unwrap();
        d.party_id = Some(p.id);
        d.party = p.clone();
        d.date = day;
        d.series = "S".into();
        d.payment_id = None;
        s.issue_document(s.save_document(&d).unwrap().id).unwrap();
        wanted.insert(p.email);
    }
    let mut ui = Headless::new();
    a.nav.push(Nav::Reminders);
    ui.settle(&mut |c| a.draw(c));
    ui.click("Tutti", &mut |c| a.draw(c));
    ui.click("Prepara ", &mut |c| a.draw(c));
    let mut frames = 0;
    while a.composer.queue.is_empty() && frames < 200 {
        ui.frame(Vec::new(), &mut |c| a.draw(c));
        frames += 1;
    }
    let got: std::collections::BTreeSet<String> = a.composer.queue.iter().map(|c| c.to.clone()).filter(|t| t.starts_with("cliente")).collect();
    assert_eq!(got, wanted);
    for c in a.composer.queue.iter().filter(|c| c.to.starts_with("cliente")) {
        assert_eq!(c.attachments.len(), 1, "{}: {}", c.to, c.note);
    }
}

/// Fatture ricevute: registrazione di più fatture insieme con un messaggio solo, e il file con
/// due fatture sfogliabile.
#[test]
fn fatture_ricevute_insieme() {
    let mut a = app();
    let mut ui = Headless::new();
    a.einv = ui::einvoices::State::demo(a.store.as_ref().unwrap(), Direction::In, "file con due fatture");
    a.screen = Screen::EInvoicesIn;
    ui.settle(&mut |c| a.draw(c));
    assert!(ui.shows("Fattura 2 di 2 nel file"));
    let purchases = |a: &OpenFattApp| a.store.as_ref().unwrap().documents(&openfatt_store::DocFilter { kinds: vec![DocKind::PurchaseInvoice], ..Default::default() }).unwrap().len();
    let before = purchases(&a);
    a.einv = ui::einvoices::State::demo(a.store.as_ref().unwrap(), Direction::In, "più scelte");
    ui.settle(&mut |c| a.draw(c));
    assert!(ui.shows("3 fatture scelte"));
    ui.click("Registra 3 come acquisti", &mut |c| a.draw(c));
    // tre file, uno con due fatture
    assert_eq!(purchases(&a), before + 4);
    assert!(told(&a, "4 fatture registrate negli acquisti"));
    assert!(a.screen == Screen::EInvoicesIn, "con più fatture si resta nell'elenco");
    let left = a.store.as_ref().unwrap().einvoices(Direction::In, "", None).unwrap();
    assert!(left.iter().all(|e| e.status == EInvoiceStatus::Registered));
}

/// Le fatture già registrate a mano si tolgono dall'elenco solo dopo una conferma, e si
/// possono riportare indietro.
#[test]
fn segna_come_registrate() {
    let mut a = app();
    let mut ui = Headless::new();
    a.einv = ui::einvoices::State::demo(a.store.as_ref().unwrap(), Direction::In, "già registrate");
    a.screen = Screen::EInvoicesIn;
    ui.settle(&mut |c| a.draw(c));
    assert!(ui.shows("Togliere 3 fatture da quelle da registrare"));
    ui.click_on_top("\u{E4F6}Annulla", &mut |c| a.draw(c));
    let received = |a: &OpenFattApp| a.store.as_ref().unwrap().einvoices(Direction::In, "", None).unwrap().iter().filter(|e| e.status == EInvoiceStatus::Received).count();
    assert_eq!(received(&a), 3);
    a.einv = ui::einvoices::State::demo(a.store.as_ref().unwrap(), Direction::In, "già registrate");
    ui.settle(&mut |c| a.draw(c));
    ui.frame(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }], &mut |c| a.draw(c));
    ui.settle(&mut |c| a.draw(c));
    assert_eq!(received(&a), 0);
    ui.click("Riporta a da registrare", &mut |c| a.draw(c));
    assert_eq!(received(&a), 1);
    // dal controllo dell'archivio si arriva alla sola fattura indicata, già scelta
    let e = a.store.as_ref().unwrap().einvoices(Direction::In, "", None).unwrap().into_iter().find(|e| e.status == EInvoiceStatus::Registered).unwrap();
    a.screen = Screen::Home;
    a.nav.push(Nav::EInvoice(e.id));
    ui.settle(&mut |c| a.draw(c));
    assert!(a.screen == Screen::EInvoicesIn && ui.shows("Riporta a da registrare"));
    ui.click("Riporta a da registrare", &mut |c| a.draw(c));
    assert_eq!((received(&a), a.store.as_ref().unwrap().einvoice(e.id).unwrap().status), (2, EInvoiceStatus::Received));
}
