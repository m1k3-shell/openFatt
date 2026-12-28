//! Controllo delle partite IVA europee nel VIES della Commissione europea.
//!
//! Serve per le vendite esenti ad aziende di altri paesi dell'Unione, che valgono solo se il
//! cliente è iscritto. Parte solo quando l'utente lo chiede, per un soggetto alla volta, e non
//! cambia dati già scritti. "Non presente" vuol dire non iscritta al VIES, non sbagliata; quando
//! il servizio di quel paese non risponde l'esito è "non controllata".

use std::io::Read;
use std::time::Duration;

use openfatt_core::codes::PAESI_UE;
use openfatt_core::fiscal;
use openfatt_core::model::{Company, Party, ViesCheck};
use serde_json::Value;

const URL: &str = "https://ec.europa.eu/taxation_customs/vies/rest-api/check-vat-number";

/// Partita IVA da controllare.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    /// Sigla usata dal VIES (EL per la Grecia, XI per l'Irlanda del Nord)
    pub country: String,
    /// Senza la sigla del paese
    pub number: String,
    /// Partita IVA italiana di chi chiede: con questa il VIES dà il numero della consultazione
    requester: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Risposta del VIES: iscritta o no.
    Known(ViesCheck),
    /// Non si è potuto controllare, e perché.
    Unchecked(String),
}

/// Sigla del VIES per un paese, se il VIES lo conosce.
fn code(country: &str) -> Option<String> {
    let c = country.trim().to_uppercase();
    let c = if c == "GR" { "EL".to_string() } else { c };
    (PAESI_UE.contains(&c.as_str()) || c == "XI").then_some(c)
}

impl Query {
    /// Che cosa chiedere per questo soggetto. L'errore dice perché il controllo non serve.
    pub fn new(p: &Party) -> Result<Query, String> {
        let number: String = p.vat_number.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if number.is_empty() {
            return Err("Manca la partita IVA".into());
        }
        let foreign = |c: &str| code(c).filter(|c| c != "IT");
        let written = number.get(..2).and_then(foreign);
        let home = |c: &str| matches!(c.trim().to_uppercase().as_str(), "" | "IT");
        // il paese è quello della partita IVA; se è rimasto quello italiano (è il valore
        // iniziale) vale la sigla scritta davanti al numero, o il paese dell'indirizzo
        let country = if !home(&p.vat_country) {
            foreign(&p.vat_country).ok_or("Il VIES controlla solo le partite IVA dei paesi dell'Unione europea")?
        } else {
            match (written.clone(), foreign(&p.country)) {
                (Some(w), Some(a)) if w == a => w,
                (Some(w), None) if home(&p.country) => w,
                (_, Some(a)) => a,
                _ => return Err("Il VIES serve per le partite IVA degli altri paesi dell'Unione europea".into()),
            }
        };
        let number = if written.as_deref() == Some(&country) { number[2..].to_string() } else { number };
        Ok(Query { country, number, requester: None })
    }

    /// Con la partita IVA di chi chiede il VIES dà anche il numero della consultazione.
    pub fn asked_by(self, company: &Company) -> Query {
        let us = company.vat_number.trim().to_uppercase();
        let us = us.strip_prefix("IT").unwrap_or(&us).to_string();
        Query { requester: fiscal::partita_iva_valida(&us).then_some(us), ..self }
    }

    pub fn full(&self) -> String {
        format!("{}{}", self.country, self.number)
    }
}

/// Ultimo controllo, se la partita IVA è ancora quella.
pub fn last<'a>(p: &'a Party, q: &Query) -> Option<&'a ViesCheck> {
    p.vies.as_ref().filter(|c| c.number == q.full())
}

/// Avviso per una vendita senza IVA a un'azienda di un altro paese europeo: vale solo se il
/// cliente è iscritto al VIES. Con il controllo già fatto e riuscito non c'è niente da dire.
pub fn warning(doc: &openfatt_core::model::Document, on_file: Option<&Party>) -> Option<String> {
    if !doc.lines.iter().any(|l| l.vat.natura.as_deref() == Some("N3.2")) {
        return None;
    }
    let q = Query::new(&doc.party).ok()?;
    let said = match on_file.and_then(|p| last(p, &q)) {
        Some(c) if c.valid => return None,
        Some(c) => format!("{} non risultava iscritta{}", q.full(), c.at.map(|a| a.format(" al controllo del %d/%m/%Y").to_string()).unwrap_or_default()),
        None => format!("{} non è ancora stata controllata", q.full()),
    };
    Some(format!("la vendita senza IVA vale solo se il cliente è iscritto al VIES, e la partita IVA {} (pulsante VIES nella scheda del cliente)", said))
}

/// Che cosa vuol dire un errore del servizio.
fn reason(code: &str) -> String {
    match code {
        "MS_UNAVAILABLE" | "TIMEOUT" => "il servizio di quel paese in questo momento non risponde: riprovare più tardi".into(),
        "SERVICE_UNAVAILABLE" => "il VIES in questo momento non è disponibile: riprovare più tardi".into(),
        c if c.contains("MAX_CONCURRENT") => "il VIES ha troppe richieste in questo momento: riprovare fra qualche minuto".into(),
        "INVALID_INPUT" => "il VIES non riconosce come partita IVA quello che è scritto nella scheda: controllare paese e numero".into(),
        "VAT_BLOCKED" | "IP_BLOCKED" => "il VIES ha bloccato le richieste da questo collegamento".into(),
        "" => "il VIES ha dato una risposta che non si riesce a leggere".into(),
        c => format!("il VIES ha risposto {}", c),
    }
}

fn parse(body: &str, q: &Query, now: chrono::NaiveDateTime) -> Result<ViesCheck, String> {
    let v: Value = serde_json::from_str(body).map_err(|_| String::new())?;
    let Some(valid) = v["valid"].as_bool().or(v["isValid"].as_bool()).filter(|_| v["actionSucceed"] != Value::Bool(false)) else {
        return Err(v["errorWrappers"][0]["error"].as_str().unwrap_or_default().to_string());
    };
    // "---" è un dato che quel paese non comunica
    let text = |k: &str| v[k].as_str().map(str::trim).filter(|t| t.chars().any(char::is_alphanumeric)).unwrap_or_default().to_string();
    Ok(ViesCheck { number: q.full(), at: Some(now), valid, name: text("name"), address: text("address"), receipt: text("requestIdentifier") })
}

/// Una richiesta; l'errore è il codice del servizio, o una frase già pronta.
fn ask(url: &str, q: &Query, requester: Option<&str>) -> Result<ViesCheck, String> {
    let mut body = serde_json::json!({ "countryCode": q.country, "vatNumber": q.number });
    if let Some(us) = requester {
        body["requesterMemberStateCode"] = "IT".into();
        body["requesterNumber"] = us.into();
    }
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).redirects(0).build();
    let r = match agent.post(url).set("Content-Type", "application/json").set("Accept", "application/json").send_string(&body.to_string()) {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(_)) => return Err("il VIES non è raggiungibile: controllare il collegamento a Internet".into()),
    };
    let status = r.status();
    let mut text = String::new();
    let read = r.into_reader().take(256 * 1024).read_to_string(&mut text);
    parse(if read.is_ok() { &text } else { "" }, q, chrono::Local::now().naive_local()).map_err(|e| if e.is_empty() && status != 200 { format!("il VIES ha risposto con l'errore {}", status) } else { e })
}

fn check_at(url: &str, q: &Query) -> Outcome {
    let mut r = ask(url, q, q.requester.as_deref());
    // chi non è iscritto al VIES non può farsi riconoscere: il controllo si fa lo stesso, senza
    // il numero della consultazione
    if matches!(&r, Err(e) if e == "INVALID_REQUESTER_INFO") {
        r = ask(url, q, None);
    }
    match r {
        Ok(c) => Outcome::Known(c),
        // i codici del servizio sono in maiuscolo, le frasi sono già pronte
        Err(e) if e.contains(' ') => Outcome::Unchecked(e),
        Err(e) => Outcome::Unchecked(reason(&e)),
    }
}

/// Interroga il VIES (può durare fino a un minuto: da chiamare in un thread).
pub fn check(q: &Query) -> Outcome {
    // le prove non escono mai su Internet
    if cfg!(test) {
        return Outcome::Unchecked("nelle prove la rete non si usa".into());
    }
    check_at(URL, q)
}

/// Via, CAP e città da un indirizzo scritto su più righe ("HAUPTSTR. 1\n10115 BERLIN").
fn split_address(text: &str) -> (String, String, String) {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let Some((last, first)) = lines.split_last().filter(|(_, f)| !f.is_empty()) else { return (lines.join(" "), String::new(), String::new()) };
    let words: Vec<&str> = last.split_whitespace().collect();
    let digits = |w: &str| w.chars().any(|c| c.is_ascii_digit());
    let mut n = usize::from(words.first().is_some_and(|w| digits(w)));
    // CAP olandesi e simili: "1012 AB AMSTERDAM"
    if n == 1 && words.len() > 2 && (digits(words[1]) || (words[1].len() == 2 && words[1].chars().all(|c| c.is_ascii_uppercase()) && words[0].len() == 4)) {
        n = 2;
    }
    let zip = words[..n].join(" ");
    // "F-75001", "D-10115": la sigla davanti non è del CAP
    let zip = zip.split_once('-').filter(|(a, b)| !digits(a) && a.len() <= 2 && digits(b)).map(|x| x.1.to_string()).unwrap_or(zip);
    (first.join(" "), zip, words[n..].join(" "))
}

/// Porta nella scheda i dati del VIES, solo nei campi ancora vuoti. Restituisce quali.
pub fn fill(p: &mut Party, q: &Query, c: &ViesCheck) -> Vec<&'static str> {
    let mut done = Vec::new();
    let home = |c: &str| matches!(c.trim().to_uppercase().as_str(), "" | "IT");
    if p.display_name().trim().is_empty() && !c.name.is_empty() {
        p.name = c.name.clone();
        done.push("nome");
    }
    if [&p.address, &p.zip, &p.city].iter().all(|x| x.trim().is_empty()) && !c.address.is_empty() {
        (p.address, p.zip, p.city) = split_address(&c.address);
        done.push("indirizzo");
        if home(&p.country) {
            p.country = match q.country.as_str() {
                "EL" => "GR".into(),
                "XI" => "GB".into(),
                x => x.into(),
            };
        }
    }
    done
}

/// Mette in ordine paese e numero come il VIES li ha riconosciuti ("DE123" con paese IT diventa
/// DE e 123): nella fattura elettronica vanno separati.
pub fn tidy(p: &mut Party, q: &Query) -> bool {
    let same = code(&p.vat_country).as_deref() == Some(&q.country);
    if same && p.vat_number == q.number {
        return false;
    }
    if !same {
        p.vat_country = q.country.clone();
    }
    p.vat_number = q.number.clone();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn party(vat_country: &str, number: &str, country: &str) -> Party {
        Party { vat_country: vat_country.into(), vat_number: number.into(), country: country.into(), ..Default::default() }
    }

    fn us() -> Company {
        Company { vat_number: "12345678903".into(), ..Default::default() }
    }

    #[test]
    fn che_cosa_si_chiede() {
        let q = |a: &str, b: &str, c: &str| Query::new(&party(a, b, c)).map(|q| q.full());
        for (a, b, c, want) in [
            ("DE", "123456789", "DE", Some("DE123456789")),
            ("DE", "DE 123.456.789", "DE", Some("DE123456789")),
            ("IT", "DE123456789", "IT", Some("DE123456789")),
            ("IT", "123456789", "DE", Some("DE123456789")),
            ("GR", "EL123456789", "GR", Some("EL123456789")),
            ("GR", "123456789", "GR", Some("EL123456789")),
            ("AT", "U12345678", "AT", Some("ATU12345678")),
            // una chiave francese che sembra la sigla di un altro paese
            ("FR", "LU123456789", "FR", Some("FRLU123456789")),
            ("IT", "LU123456789", "FR", Some("FRLU123456789")),
            ("XI", "123456789", "GB", Some("XI123456789")),
            ("IT", "12345678903", "IT", None),
            ("GB", "123456789", "GB", None),
            ("CH", "CHE123456789", "CH", None),
            ("DE", "", "DE", None),
        ] {
            assert_eq!(q(a, b, c).ok().as_deref(), want, "{} {} {}", a, b, c);
        }
        let p = party("IT", "DE123456789", "IT");
        let with = |vat: &str| Query::new(&p).unwrap().asked_by(&Company { vat_number: vat.into(), ..Default::default() }).requester;
        assert_eq!((with("IT12345678903").as_deref(), with("1")), (Some("12345678903"), None));
    }

    /// Risponde alle richieste nell'ordine e restituisce quello che ha ricevuto.
    fn server(replies: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/check", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let mut got = Vec::new();
            for (status, body) in replies {
                let (mut c, _) = l.accept().unwrap();
                let mut t = Vec::new();
                let mut b = [0u8; 4096];
                loop {
                    let n = c.read(&mut b).unwrap();
                    t.extend_from_slice(&b[..n]);
                    let s = String::from_utf8_lossy(&t).to_string();
                    let done = s.split_once("\r\n\r\n").is_some_and(|(h, body)| h.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ").and_then(|v| v.parse::<usize>().ok())).is_some_and(|len| body.len() >= len));
                    if n == 0 || done {
                        break;
                    }
                }
                got.push(String::from_utf8_lossy(&t).to_string());
                let _ = write!(c, "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", status, body.len(), body);
            }
            got
        });
        (url, h)
    }

    #[test]
    fn risposte_del_servizio() {
        let q = Query::new(&party("DE", "123456789", "DE")).unwrap().asked_by(&us());
        let run = |replies: Vec<(u16, &'static str)>| {
            let (url, h) = server(replies);
            (check_at(&url, &q), h.join().unwrap())
        };
        // iscritta, con il numero della consultazione
        let (o, sent) = run(vec![(200, r#"{"countryCode":"DE","vatNumber":"123456789","requestDate":"2026-12-27T10:00:00Z","valid":true,"requestIdentifier":"WAPIAAAA1","name":"MUSTER GMBH","address":"HAUPTSTR. 1\n10115 BERLIN"}"#)]);
        let Outcome::Known(c) = o else { panic!() };
        assert_eq!((c.valid, c.number.as_str(), c.name.as_str(), c.receipt.as_str()), (true, "DE123456789", "MUSTER GMBH", "WAPIAAAA1"));
        assert!(sent[0].contains(r#""countryCode":"DE""#) && sent[0].contains(r#""vatNumber":"123456789""#) && sent[0].contains(r#""requesterNumber":"12345678903""#), "{}", sent[0]);
        // la Germania non comunica nome e indirizzo
        let (o, _) = run(vec![(200, r#"{"valid":true,"name":"---","address":"---"}"#)]);
        assert!(matches!(o, Outcome::Known(c) if c.valid && c.name.is_empty() && c.address.is_empty()));
        let (o, _) = run(vec![(200, r#"{"valid":false}"#)]);
        assert!(matches!(o, Outcome::Known(c) if !c.valid));
        // chi chiede non è iscritto: si ripete senza farsi riconoscere
        let (o, sent) = run(vec![(200, r#"{"actionSucceed":false,"errorWrappers":[{"error":"INVALID_REQUESTER_INFO"}]}"#), (200, r#"{"valid":true}"#)]);
        assert!(matches!(o, Outcome::Known(c) if c.valid) && sent.len() == 2 && !sent[1].contains("requester"));
        // un errore del servizio non è mai "non iscritta"
        for (status, body, part) in [
            (200, r#"{"actionSucceed":false,"errorWrappers":[{"error":"MS_UNAVAILABLE"}]}"#, "quel paese"),
            (200, r#"{"actionSucceed":false,"valid":false,"errorWrappers":[{"error":"GLOBAL_MAX_CONCURRENT_REQ"}]}"#, "troppe richieste"),
            (500, r#"{"actionSucceed":false,"errorWrappers":[{"error":"SERVICE_UNAVAILABLE"}]}"#, "non è disponibile"),
            (200, "<html>manutenzione</html>", "non si riesce a leggere"),
            (503, "", "errore 503"),
        ] {
            let (o, _) = run(vec![(status, body)]);
            assert!(matches!(&o, Outcome::Unchecked(t) if t.contains(part)), "{}: {:?}", body, o);
        }
        // nessuno risponde
        assert!(matches!(check_at("http://127.0.0.1:9/x", &q), Outcome::Unchecked(t) if t.contains("raggiungibile")));
        // e dalle prove non si esce mai
        assert!(matches!(check(&q), Outcome::Unchecked(_)));
    }

    /// Il servizio di prova della Commissione europea risponde a numeri convenuti, senza dati veri.
    #[test]
    #[ignore = "usa Internet"]
    fn servizio_di_prova_della_commissione() {
        let ask = |n: &str| check_at("https://ec.europa.eu/taxation_customs/vies/rest-api/check-vat-test-service", &Query { country: "DE".into(), number: n.into(), requester: None });
        assert!(matches!(ask("100"), Outcome::Known(c) if c.valid && c.name == "John Doe" && c.address.contains("Main St")));
        assert!(matches!(ask("200"), Outcome::Known(c) if !c.valid && c.name.is_empty()));
        assert!(matches!(ask("301"), Outcome::Unchecked(t) if t.contains("quel paese")));
        assert!(matches!(ask("500"), Outcome::Unchecked(t) if t.contains("troppe richieste")));
    }

    #[test]
    fn si_completano_solo_i_campi_vuoti() {
        assert_eq!(split_address("HAUPTSTR. 1\n10115 BERLIN"), ("HAUPTSTR. 1".into(), "10115".into(), "BERLIN".into()));
        assert_eq!(split_address("5 RUE DE LA PAIX\nBATIMENT B\nF-75002 PARIS"), ("5 RUE DE LA PAIX BATIMENT B".into(), "75002".into(), "PARIS".into()));
        assert_eq!(split_address("DAMRAK 00001\n1012 LG AMSTERDAM"), ("DAMRAK 00001".into(), "1012 LG".into(), "AMSTERDAM".into()));
        assert_eq!(split_address("ERMOU 5\n105 63 ATHINA"), ("ERMOU 5".into(), "105 63".into(), "ATHINA".into()));
        assert_eq!(split_address("MAIN STREET\nDUBLIN"), ("MAIN STREET".into(), String::new(), "DUBLIN".into()));
        assert_eq!(split_address("TUTTO SU UNA RIGA"), ("TUTTO SU UNA RIGA".into(), String::new(), String::new()));
        let c = ViesCheck { number: "DE123456789".into(), valid: true, name: "MUSTER GMBH".into(), address: "HAUPTSTR. 1\n10115 BERLIN".into(), ..Default::default() };
        let mut p = party("IT", "DE123456789", "IT");
        let q = Query::new(&p).unwrap();
        assert!(tidy(&mut p, &q) && !tidy(&mut p, &q));
        assert_eq!(fill(&mut p, &q, &c), ["nome", "indirizzo"]);
        assert_eq!((p.vat_country.as_str(), p.vat_number.as_str(), p.name.as_str(), p.zip.as_str(), p.city.as_str(), p.country.as_str()), ("DE", "123456789", "MUSTER GMBH", "10115", "BERLIN", "DE"));
        // quello che c'è già non si tocca
        let mut p = Party { name: "Muster".into(), city: "Berlino".into(), ..party("DE", "123456789", "DE") };
        assert!(fill(&mut p, &q, &c).is_empty() && p.name == "Muster" && p.address.is_empty());
        p.vies = Some(c);
        assert!(last(&p, &q).is_some());
        p.vat_number = "999".into();
        assert!(last(&p, &Query::new(&p).unwrap()).is_none(), "cambiata la partita IVA il controllo non vale più");
    }
}
