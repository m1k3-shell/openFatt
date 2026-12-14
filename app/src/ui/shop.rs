//! Negozi online: uno o più negozi (WooCommerce, Shopify, PrestaShop, Magento), con lo
//! scarico degli ordini e, per WooCommerce e Shopify, la pubblicazione di prezzi e giacenze.

use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui::{self, RichText};
use openfatt_interop::shop::{self as api, ShopKind, ShopOrder, ShopProduct};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::theme::{self, icon};
use super::widgets::GRAY;
use super::{Ctx, Nav};

/// Un negozio collegato. Le chiavi segrete stanno nel Gestore credenziali di Windows.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct ShopSettings {
    /// Numero del negozio nell'elenco (non cambia).
    pub id: u32,
    /// Nome mostrato negli ordini importati e nei clienti nuovi.
    pub name: String,
    pub kind: ShopKind,
    /// Indirizzo del sito (https://negozio.example); Shopify: nome-negozio.myshopify.com
    pub url: String,
    /// WooCommerce: consumer key; Shopify: Client ID dell'app (vuoto con il token delle app
    /// create nel pannello prima del 2026); PrestaShop e Magento: non usato
    pub key: String,
    /// Stato degli ordini da scaricare (vuoto: quello proposto per la piattaforma)
    pub status: String,
    pub publish_stock: bool,
    /// Chiave che distingue gli ordini di questo negozio già importati.
    pub link: String,
}

enum Job {
    Orders { link: String, name: String, result: Result<Vec<ShopOrder>, String> },
    Published { name: String, created: usize, updated: usize, errors: Vec<String> },
    Done,
}

#[derive(Default)]
pub struct State {
    shops: Option<Vec<ShopSettings>>,
    sel: usize,
    secret: String,
    busy: Option<Receiver<Job>>,
    log: Vec<String>,
    confirm_delete: bool,
    /// Indirizzo e presenza della sua chiave nel Gestore credenziali (letta una volta).
    saved: Option<(String, bool)>,
}

const KEYRING: &str = "gestionale-aperto-shop";
/// Versione delle API di Shopify (stabile fino a ottobre 2027; dopo Shopify risponde con la
/// più vecchia ancora attiva).
const SHOPIFY_API: &str = "2026-10";
/// Ordini letti per pagina, e pagine al massimo per ogni scarico.
const PAGE: usize = 50;
const MAX_PAGES: usize = 10;

/// Negozi dell'archivio. Gli archivi della versione con un solo negozio (impostazione
/// "shop") lo ritrovano come primo dell'elenco, con gli ordini già importati.
pub fn load_shops(store: &openfatt_store::Store) -> Vec<ShopSettings> {
    let list: Vec<ShopSettings> = store.get_setting("shops").unwrap_or_default();
    if !list.is_empty() {
        return list;
    }
    let old: ShopSettings = store.get_setting("shop").unwrap_or_default();
    if old.url.trim().is_empty() {
        return Vec::new();
    }
    // prima gli ordini si riconoscevano dal nome della piattaforma
    vec![ShopSettings { id: 1, name: old.kind.label().into(), link: old.kind.label().into(), ..old }]
}

fn save_shops(store: &openfatt_store::Store, shops: &[ShopSettings]) -> openfatt_store::Result<()> {
    store.set_setting("shops", &shops)?;
    // il vecchio negozio unico è ormai nell'elenco: non deve ricomparire se lo si toglie
    store.set_setting("shop", &ShopSettings::default())
}

/// Negozio nuovo. La sua chiave non deve essere mai stata usata: gli ordini importati da un
/// negozio tolto dall'elenco restano nell'archivio, e un negozio nuovo con la stessa chiave li
/// crederebbe suoi (saltando come «già presenti» i suoi ordini con gli stessi numeri).
fn new_shop(store: &openfatt_store::Store, shops: &[ShopSettings]) -> ShopSettings {
    let id = shops.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    let mut n = id;
    let used = |link: &str| shops.iter().any(|s| s.link == link) || store.shop_orders_known(link).map(|k| !k.is_empty()).unwrap_or(true);
    while used(&format!("negozio-{}", n)) {
        n += 1;
    }
    ShopSettings { id, name: format!("Negozio {}", id), link: format!("negozio-{}", n), ..Default::default() }
}

fn secret_for(cfg: &ShopSettings) -> Option<String> {
    keyring::Entry::new(KEYRING, cfg.url.trim()).ok()?.get_password().ok()
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(30)).build()
}

/// Indirizzo del negozio: sempre https, perché con le richieste viaggiano le chiavi di
/// accesso (un indirizzo http:// le manderebbe in chiaro).
fn base(cfg: &ShopSettings) -> String {
    let u = cfg.url.trim().trim_end_matches('/');
    let u = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or(u);
    // Shopify: basta il nome del negozio
    let u = if cfg.kind == ShopKind::Shopify && !u.is_empty() && !u.contains('.') { format!("{}.myshopify.com", u) } else { u.to_string() };
    format!("https://{}", u)
}

/// Testo sicuro dentro un indirizzo (codici articolo, stati degli ordini).
fn enc(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

fn base64_basic(user: &str, pass: &str) -> String {
    use std::fmt::Write;
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let input = format!("{}:{}", user, pass);
    let b = input.as_bytes();
    let mut out = String::from("Basic ");
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                let _ = out.write_char(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Esegue la richiesta; gli errori diventano frasi da mostrare.
fn send(r: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response, String> {
    match r {
        Ok(r) => Ok(r),
        Err(ureq::Error::Status(code, r)) => {
            let body: String = r.into_string().unwrap_or_default().chars().take(200).collect();
            let hint = match code {
                401 | 403 => " (chiave di accesso o permessi non validi)",
                404 => " (indirizzo del negozio o piattaforma sbagliati, o servizio non attivo)",
                _ => "",
            };
            Err(format!("Il negozio ha risposto {}{}: {}", code, hint, body.trim()))
        }
        Err(e) => Err(format!("Collegamento al negozio non riuscito: {}", e)),
    }
}

fn text(r: ureq::Response) -> Result<String, String> {
    r.into_string().map_err(|e| e.to_string())
}

/// Intestazione di accesso per le chiamate al negozio.
fn auth(a: &ureq::Agent, cfg: &ShopSettings, secret: &str) -> Result<(&'static str, String), String> {
    Ok(match cfg.kind {
        ShopKind::WooCommerce => ("Authorization", base64_basic(&cfg.key, secret)),
        ShopKind::Shopify => ("X-Shopify-Access-Token", shopify_token(a, cfg, secret)?),
        // la chiave del webservice è il nome utente, senza password
        ShopKind::PrestaShop => ("Authorization", base64_basic(secret, "")),
        ShopKind::Magento => ("Authorization", format!("Bearer {}", secret)),
    })
}

/// Shopify: con le app del Dev Dashboard (Client ID e Client secret) il token si chiede ogni
/// volta e dura 24 ore; con le vecchie app create nel pannello il segreto è già il token.
fn shopify_token(a: &ureq::Agent, cfg: &ShopSettings, secret: &str) -> Result<String, String> {
    if cfg.key.trim().is_empty() {
        return Ok(secret.to_string());
    }
    let r = send(a.post(&format!("{}/admin/oauth/access_token", base(cfg))).send_form(&[("client_id", cfg.key.trim()), ("client_secret", secret), ("grant_type", "client_credentials")]))?;
    api::shopify_token(&text(r)?)
}

fn default_status(kind: ShopKind) -> &'static str {
    match kind {
        ShopKind::WooCommerce | ShopKind::Magento => "processing",
        ShopKind::Shopify => "any",
        ShopKind::PrestaShop => "",
    }
}

/// Ordini nuovi del negozio (quelli in `known` sono già nell'archivio), dai più recenti.
/// Si ferma alla prima pagina che non porta niente di nuovo.
fn download(cfg: &ShopSettings, secret: &str, known: &HashSet<String>) -> Result<Vec<ShopOrder>, String> {
    let a = agent();
    let (h, v) = auth(&a, cfg, secret)?;
    let get = |url: &str| send(a.get(url).set(h, &v).call());
    let status = if cfg.status.trim().is_empty() { default_status(cfg.kind).to_string() } else { cfg.status.trim().to_string() };
    let mut out = Vec::new();
    // aggiunge gli ordini nuovi; false se la pagina non ne aveva (e quindi ci si ferma)
    let take = |page: Vec<ShopOrder>, out: &mut Vec<ShopOrder>| {
        let before = out.len();
        out.extend(page.into_iter().filter(|o| !known.contains(&o.id)));
        out.len() > before
    };
    match cfg.kind {
        ShopKind::WooCommerce => {
            for p in 1..=MAX_PAGES {
                let r = get(&format!("{}/wp-json/wc/v3/orders?per_page={}&page={}&status={}", base(cfg), PAGE, p, enc(&status)))?;
                let pages: usize = r.header("X-WP-TotalPages").and_then(|x| x.trim().parse().ok()).unwrap_or(1);
                let page = api::parse_woocommerce(&text(r)?)?;
                let n = page.len();
                if !take(page, &mut out) || n < PAGE || p >= pages {
                    break;
                }
            }
        }
        ShopKind::Shopify => {
            let mut url = format!("{}/admin/api/{}/orders.json?status={}&limit=250", base(cfg), SHOPIFY_API, enc(&status));
            for _ in 0..MAX_PAGES {
                let r = get(&url)?;
                let next = r.header("Link").and_then(api::next_link);
                // l'ordine delle pagine di Shopify non è fissato qui: si leggono tutte
                take(api::parse_shopify(&text(r)?)?, &mut out);
                match next {
                    Some(n) => url = n,
                    None => break,
                }
            }
        }
        ShopKind::PrestaShop => {
            // senza stato: solo gli ordini validi (pagamento accettato)
            let filter = if status.is_empty() { "filter%5Bvalid%5D=%5B1%5D".to_string() } else { format!("filter%5Bcurrent_state%5D=%5B{}%5D", enc(&status)) };
            for p in 0..MAX_PAGES {
                let xml = text(get(&format!("{}/api/orders?display=full&sort=%5Bid_DESC%5D&limit={},{}&{}", base(cfg), p * PAGE, PAGE, filter))?)?;
                let n = xml.matches("<order>").count() + xml.matches("<order ").count();
                let mut fetch = |path: &str| text(get(&format!("{}/api/{}", base(cfg), path))?);
                let page = api::prestashop_orders(&xml, &|id| known.contains(id), &mut fetch)?;
                if page.is_empty() || n < PAGE {
                    out.extend(page);
                    break;
                }
                out.extend(page);
            }
        }
        ShopKind::Magento => {
            let filter = if status == "*" { String::new() } else { format!("&searchCriteria%5Bfilter_groups%5D%5B0%5D%5Bfilters%5D%5B0%5D%5Bfield%5D=status&searchCriteria%5Bfilter_groups%5D%5B0%5D%5Bfilters%5D%5B0%5D%5Bvalue%5D={}", enc(&status)) };
            for p in 1..=MAX_PAGES {
                let url = format!("{}/rest/V1/orders?searchCriteria%5BpageSize%5D={}&searchCriteria%5BcurrentPage%5D={}&searchCriteria%5BsortOrders%5D%5B0%5D%5Bfield%5D=created_at&searchCriteria%5BsortOrders%5D%5B0%5D%5Bdirection%5D=DESC{}", base(cfg), PAGE, p, filter);
                let body = text(get(&url)?)?;
                // ci si ferma all'ultima pagina, secondo il totale dichiarato
                let total = serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| v.get("total_count")?.as_u64()).unwrap_or(0) as usize;
                if !take(api::parse_magento(&body)?, &mut out) || p * PAGE >= total {
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// Pubblica gli articoli: quelli che il negozio ha già (stesso codice) si aggiornano, gli
/// altri si creano. Restituisce creati, aggiornati ed errori.
fn publish(cfg: &ShopSettings, secret: &str, items: &[ShopProduct]) -> Result<(usize, usize, Vec<String>), String> {
    let a = agent();
    let (h, v) = auth(&a, cfg, secret)?;
    let (mut created, mut updated, mut errors) = (0, 0, Vec::new());
    match cfg.kind {
        ShopKind::WooCommerce => {
            let url = format!("{}/wp-json/wc/v3/products", base(cfg));
            for p in items {
                let found = send(a.get(&format!("{}?sku={}", url, enc(&p.sku))).set(h, &v).call()).and_then(text).map(|j| api::woocommerce_product_id(&j));
                let r = match &found {
                    Ok(Some(id)) => send(a.put(&format!("{}/{}", url, id)).set(h, &v).set("Content-Type", "application/json").send_string(&api::woocommerce_update_json(p))),
                    Ok(None) => send(a.post(&url).set(h, &v).set("Content-Type", "application/json").send_string(&api::woocommerce_product_json(p))),
                    Err(e) => Err(e.clone()),
                };
                match (r, found) {
                    (Ok(_), Ok(Some(_))) => updated += 1,
                    (Ok(_), _) => created += 1,
                    (Err(e), _) => errors.push(format!("{}: {}", p.sku, e)),
                }
            }
        }
        ShopKind::Shopify => {
            // varianti già presenti, per codice
            let mut variants = std::collections::HashMap::new();
            let mut url = format!("{}/admin/api/{}/products.json?fields=id,variants&limit=250", base(cfg), SHOPIFY_API);
            for _ in 0..100 {
                let r = send(a.get(&url).set(h, &v).call())?;
                let next = r.header("Link").and_then(api::next_link);
                variants.extend(api::shopify_variants(&text(r)?)?);
                match next {
                    Some(n) => url = n,
                    None => break,
                }
            }
            for p in items {
                let r = match variants.get(&p.sku) {
                    Some(id) => send(a.put(&format!("{}/admin/api/{}/variants/{}.json", base(cfg), SHOPIFY_API, id)).set(h, &v).set("Content-Type", "application/json").send_string(&api::shopify_variant_json(id, p))).map(|_| false),
                    None => send(a.post(&format!("{}/admin/api/{}/products.json", base(cfg), SHOPIFY_API)).set(h, &v).set("Content-Type", "application/json").send_string(&api::shopify_product_json(p))).map(|_| true),
                };
                match r {
                    Ok(true) => created += 1,
                    Ok(false) => updated += 1,
                    Err(e) => errors.push(format!("{}: {}", p.sku, e)),
                }
            }
        }
        _ => return Err(format!("Con {} si scaricano solo gli ordini", cfg.kind.label())),
    }
    Ok((created, updated, errors))
}

/// Dove creare la chiave, per piattaforma.
fn help(kind: ShopKind) -> &'static str {
    match kind {
        ShopKind::WooCommerce => "In WordPress: WooCommerce > Impostazioni > Avanzate > REST API > Aggiungi chiave, con permessi Lettura/Scrittura (basta Lettura per scaricare solo gli ordini). Si copiano Consumer key e Consumer secret.",
        ShopKind::Shopify => "Nel Dev Dashboard di Shopify: crea un'app con i permessi read_orders (e write_products per pubblicare gli articoli), chiedi l'accesso ai dati protetti dei clienti (nome, email, indirizzo e telefono: per le app personalizzate Shopify lo concede subito), installala sul negozio e copia Client ID e Client secret. Con le app create nel pannello di Shopify prima del 2026 basta il token di accesso, lasciando vuoto il Client ID. Senza il permesso read_all_orders Shopify dà solo gli ordini degli ultimi 60 giorni.",
        ShopKind::PrestaShop => "Nel pannello di PrestaShop: Parametri avanzati > Webservice. Attiva il webservice, poi «Aggiungi una nuova chiave» con il permesso di lettura (GET) per orders, addresses, customers, countries, states e currencies. Senza stato si scaricano gli ordini validi (pagamento accettato); per uno stato preciso scriverne il numero.",
        ShopKind::Magento => "Nel pannello: Sistema > Estensioni > Integrazioni > Aggiungi integrazione, con accesso a Vendite > Operazioni > Ordini; attivala e copia il token di accesso. Dalla versione 2.4.4 va anche permesso: Negozi > Configurazione > Servizi > OAuth > «Allow OAuth Access Tokens to be used as standalone Bearer tokens» = Sì. Stato «*» per tutti gli ordini.",
    }
}

fn secret_label(kind: ShopKind) -> &'static str {
    match kind {
        ShopKind::WooCommerce => "Consumer secret",
        ShopKind::Shopify => "Client secret o token",
        ShopKind::PrestaShop => "Chiave del webservice",
        ShopKind::Magento => "Token di accesso",
    }
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    if st.shops.is_none() {
        st.shops = Some(load_shops(cx.store));
    }
    poll(ui, cx, st);
    let busy = st.busy.is_some();
    theme::title_row(ui, &["Vendite"], "Negozi online", None, |ui| {
        if theme::button_enabled(ui, !busy, icon::PLUS, "Aggiungi negozio").clicked() {
            let shops = st.shops.as_mut().unwrap();
            shops.push(new_shop(cx.store, shops));
            st.sel = shops.len() - 1;
            st.secret.clear();
        }
    });
    ui.label(RichText::new("Gli ordini dei negozi diventano ordini cliente in bozza, con i clienti nuovi in anagrafica. Si usano le API ufficiali di ogni piattaforma; le chiavi restano nel Gestore credenziali di Windows.").color(GRAY));
    ui.add_space(6.0);
    let shops = st.shops.as_mut().unwrap();
    if shops.is_empty() {
        ui.label(theme::muted("Nessun negozio collegato: «Aggiungi negozio» per WooCommerce, Shopify, PrestaShop o Magento."));
        return;
    }
    st.sel = st.sel.min(shops.len() - 1);
    ui.horizontal_wrapped(|ui| {
        for (i, s) in shops.iter().enumerate() {
            let label = format!("{}  {}  ·  {}", icon::STOREFRONT, if s.name.trim().is_empty() { "(senza nome)" } else { s.name.trim() }, s.kind.label());
            if ui.selectable_label(st.sel == i, label).clicked() && st.sel != i {
                st.sel = i;
                st.secret.clear();
            }
        }
    });
    ui.add_space(6.0);

    let mut save = false;
    let c = &mut shops[st.sel];
    let saved = match &st.saved {
        Some((url, has)) if *url == c.url => *has,
        _ => {
            let has = secret_for(c).is_some();
            st.saved = Some((c.url.clone(), has));
            has
        }
    };
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("shop_cfg").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Nome");
            ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(240.0));
            ui.end_row();
            ui.label("Piattaforma");
            ui.horizontal_wrapped(|ui| {
                for k in ShopKind::ALL {
                    ui.radio_value(&mut c.kind, k, k.label());
                }
            });
            ui.end_row();
            ui.label(if c.kind == ShopKind::Shopify { "Negozio" } else { "Indirizzo del sito" });
            ui.add(egui::TextEdit::singleline(&mut c.url).desired_width(320.0).hint_text(if c.kind == ShopKind::Shopify { "nome.myshopify.com" } else { "https://negozio.example" }));
            ui.end_row();
            match c.kind {
                ShopKind::WooCommerce => {
                    ui.label("Consumer key");
                    ui.add(egui::TextEdit::singleline(&mut c.key).desired_width(320.0));
                    ui.end_row();
                }
                ShopKind::Shopify => {
                    ui.label("Client ID");
                    ui.add(egui::TextEdit::singleline(&mut c.key).desired_width(320.0).hint_text("vuoto con il token delle app create prima del 2026"));
                    ui.end_row();
                }
                _ => {}
            }
            ui.label(secret_label(c.kind));
            ui.add(egui::TextEdit::singleline(&mut st.secret).password(true).desired_width(240.0).hint_text(if saved { "salvato" } else { "" }));
            ui.end_row();
            ui.label("Stato degli ordini");
            ui.add(egui::TextEdit::singleline(&mut c.status).desired_width(120.0).hint_text(match c.kind {
                ShopKind::PrestaShop => "validi",
                k => default_status(k),
            }));
            ui.end_row();
            if c.kind == ShopKind::WooCommerce {
                ui.label("");
                ui.checkbox(&mut c.publish_stock, "Pubblica anche le giacenze");
                ui.end_row();
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new(help(c.kind)).small().color(GRAY));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if theme::primary_enabled(ui, !busy, icon::FLOPPY_DISK, "Salva").clicked() {
                if !st.secret.is_empty() {
                    match keyring::Entry::new(KEYRING, c.url.trim()).and_then(|e| e.set_password(&st.secret)) {
                        Ok(_) => {
                            st.secret.clear();
                            st.saved = None;
                        }
                        Err(e) => cx.msgs.err(e.to_string()),
                    }
                }
                save = true;
            }
            if theme::button_enabled(ui, !busy, icon::TRASH, "Togli dall'elenco").clicked() {
                st.confirm_delete = true;
            }
        });
    });
    if save {
        for s in shops.iter_mut() {
            s.url = s.url.trim().to_string();
        }
        cx.msgs.check(save_shops(cx.store, shops), "Negozi salvati");
    }
    if st.confirm_delete {
        let name = shops[st.sel].name.clone();
        match super::widgets::confirm(ui.ctx(), "Togliere il negozio", &format!("Togliere «{}» dall'elenco? Gli ordini già importati restano nell'archivio.", name)) {
            Some(true) => {
                let gone = shops.remove(st.sel);
                // la chiave si cancella se nessun altro negozio usa lo stesso indirizzo
                if !shops.iter().any(|s| s.url == gone.url) {
                    if let Ok(e) = keyring::Entry::new(KEYRING, gone.url.trim()) {
                        let _ = e.delete_credential();
                    }
                }
                cx.msgs.check(save_shops(cx.store, shops), "Negozio tolto dall'elenco");
                st.saved = None;
                st.sel = 0;
                st.confirm_delete = false;
                return;
            }
            Some(false) => st.confirm_delete = false,
            None => {}
        }
    }

    ui.add_space(8.0);
    let c = shops[st.sel].clone();
    let ready = |s: &ShopSettings| !s.url.trim().is_empty();
    ui.horizontal_wrapped(|ui| {
        if theme::primary_enabled(ui, !busy && ready(&c), icon::DOWNLOAD_SIMPLE, if busy { "Collegamento in corso..." } else { "Scarica gli ordini" }).clicked() {
            start_download(cx, st, vec![c.clone()]);
        }
        let all: Vec<ShopSettings> = st.shops.iter().flatten().filter(|s| ready(s)).cloned().collect();
        if all.len() > 1 && theme::button_enabled(ui, !busy, icon::ARROWS_CLOCKWISE, "Scarica da tutti i negozi").clicked() {
            start_download(cx, st, all);
        }
        if c.kind.can_publish() && theme::button_enabled(ui, !busy && ready(&c), icon::UPLOAD_SIMPLE, "Pubblica gli articoli").on_hover_text("Articoli con «Negozio online» spuntato nella scheda: quelli già sul negozio (stesso codice) si aggiornano, gli altri si creano").clicked() {
            start_publish(cx, st, &c);
        }
        if c.kind != ShopKind::PrestaShop && theme::button(ui, icon::FILE_ARROW_UP, "Importa ordini da file JSON...").on_hover_text("Risposta dell'API salvata su file").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                let parsed = std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|json| match c.kind {
                    ShopKind::WooCommerce => api::parse_woocommerce(&json),
                    ShopKind::Shopify => api::parse_shopify(&json),
                    _ => api::parse_magento(&json),
                });
                match parsed {
                    Ok(orders) => import(cx, st, &c.link, &c.name, &orders),
                    Err(e) => cx.msgs.err(e),
                }
            }
        }
    });
    ui.add_space(8.0);
    for l in st.log.iter().rev().take(20) {
        ui.label(RichText::new(l).color(GRAY));
    }
}

/// I negozi si salvano prima di collegarsi: gli ordini importati restano legati a un negozio
/// dell'elenco anche se si esce senza «Salva».
fn keep_shops(cx: &mut Ctx, st: &mut State) {
    if let Some(list) = st.shops.as_mut() {
        for s in list.iter_mut() {
            s.url = s.url.trim().to_string();
        }
        cx.msgs.check(save_shops(cx.store, list), "");
    }
}

fn start_download(cx: &mut Ctx, st: &mut State, shops: Vec<ShopSettings>) {
    keep_shops(cx, st);
    let mut work = Vec::new();
    for s in shops {
        match secret_for(&s) {
            Some(secret) => {
                let known = cx.store.shop_orders_known(&s.link).unwrap_or_default();
                work.push((s, secret, known));
            }
            None => cx.msgs.err(format!("{}: salvare prima la chiave di accesso", s.name)),
        }
    }
    if work.is_empty() {
        return;
    }
    let (tx, rx): (Sender<Job>, Receiver<Job>) = channel();
    std::thread::spawn(move || {
        for (s, secret, known) in work {
            let result = download(&s, &secret, &known);
            let _ = tx.send(Job::Orders { link: s.link.clone(), name: s.name.clone(), result });
        }
        let _ = tx.send(Job::Done);
    });
    st.busy = Some(rx);
}

fn start_publish(cx: &mut Ctx, st: &mut State, c: &ShopSettings) {
    keep_shops(cx, st);
    let items = online_products(cx, c.publish_stock && c.kind == ShopKind::WooCommerce);
    match (secret_for(c), items.is_empty()) {
        (_, true) => cx.msgs.warn("Nessun articolo da pubblicare: spuntare \"Negozio online\" nelle schede degli articoli"),
        (None, _) => cx.msgs.err("Salvare prima la chiave di accesso al negozio"),
        (Some(secret), false) => {
            let (tx, rx) = channel();
            let cc = c.clone();
            std::thread::spawn(move || {
                let job = match publish(&cc, &secret, &items) {
                    Ok((created, updated, errors)) => Job::Published { name: cc.name.clone(), created, updated, errors },
                    Err(e) => Job::Published { name: cc.name.clone(), created: 0, updated: 0, errors: vec![e] },
                };
                let _ = tx.send(job);
                let _ = tx.send(Job::Done);
            });
            st.busy = Some(rx);
        }
    }
}

/// Esito dei lavori in corso.
fn poll(ui: &mut egui::Ui, cx: &mut Ctx, st: &mut State) {
    loop {
        let Some(rx) = &st.busy else { return };
        match rx.try_recv() {
            Ok(Job::Orders { link, name, result }) => match result {
                Ok(orders) if orders.is_empty() => st.log.push(format!("{}: nessun ordine nuovo", name)),
                Ok(orders) => import(cx, st, &link, &name, &orders),
                Err(e) => {
                    st.log.push(format!("{}: {}", name, e));
                    cx.msgs.err(format!("{}: {}", name, e));
                }
            },
            Ok(Job::Published { name, created, updated, errors }) => {
                st.log.push(format!("{}: {} articoli creati, {} aggiornati{}", name, created, updated, if errors.is_empty() { String::new() } else { format!(", {} errori", errors.len()) }));
                st.log.extend(errors);
            }
            Ok(Job::Done) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                st.busy = None;
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                return;
            }
        }
    }
}

fn online_products(cx: &mut Ctx, publish_stock: bool) -> Vec<ShopProduct> {
    let vats = cx.store.vat_codes().unwrap_or_default();
    cx.store
        .products("", false)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.online)
        .map(|p| {
            let rate = p.vat_id.and_then(|id| vats.iter().find(|v| v.id == id)).map(|v| v.rate).unwrap_or(Decimal::from(22));
            ShopProduct {
                sku: p.code.clone(),
                name: p.description.clone(),
                gross_price: openfatt_core::money::round2(p.price * (Decimal::ONE + rate / Decimal::ONE_HUNDRED)),
                stock: if publish_stock && p.manage_stock { cx.store.stock_of(p.id).ok() } else { None },
                description: p.notes.clone(),
            }
        })
        .collect()
}

fn import(cx: &mut Ctx, st: &mut State, link: &str, name: &str, orders: &[ShopOrder]) {
    if let Some(r) = cx.msgs.check(cx.store.import_shop_orders(link, name, orders), "") {
        let msg = format!("{}: {} ordini importati come ordini cliente in bozza, {} già presenti, {} clienti nuovi", name, r.created.len(), r.already, r.new_customers);
        cx.msgs.ok(msg.clone());
        st.log.push(msg);
        if !r.unknown_skus.is_empty() {
            st.log.push(format!("Codici non presenti in anagrafica: {}", r.unknown_skus.join(", ")));
        }
        if r.created.len() == 1 {
            cx.nav.push(Nav::OpenDocument(r.created[0]));
        }
    }
}

#[cfg(test)]
pub(crate) fn demo_shops(store: &openfatt_store::Store) {
    let mut a = new_shop(store, &[]);
    a.name = "Sito principale".into();
    a.url = "https://negozio.example".into();
    let mut b = new_shop(store, std::slice::from_ref(&a));
    b.name = "Outlet".into();
    b.kind = ShopKind::PrestaShop;
    b.url = "https://outlet.example".into();
    save_shops(store, &[a, b]).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_auth_header() {
        assert_eq!(super::base64_basic("ck_1", "cs_2"), "Basic Y2tfMTpjc18y");
        assert_eq!(super::base64_basic("a", "b"), "Basic YTpi");
        // PrestaShop: chiave come nome utente, password vuota (esempio della documentazione)
        assert_eq!(super::base64_basic("UCCLLQ9N2ARSHWCXLT74KUKSSK34BFKX", ""), "Basic VUNDTExROU4yQVJTSFdDWExUNzRLVUtTU0szNEJGS1g6");
    }

    #[test]
    fn il_negozio_unico_di_prima_diventa_il_primo_dell_elenco() {
        let store = openfatt_store::Store::open_in_memory().unwrap();
        assert!(load_shops(&store).is_empty());
        let old = ShopSettings { kind: ShopKind::Shopify, url: "bottega.myshopify.com".into(), status: "any".into(), ..Default::default() };
        store.set_setting("shop", &old).unwrap();
        let list = load_shops(&store);
        assert_eq!(list.len(), 1);
        // gli ordini già importati si riconoscono ancora (prima la chiave era la piattaforma)
        assert_eq!((list[0].id, list[0].link.as_str(), list[0].url.as_str()), (1, "Shopify", "bottega.myshopify.com"));
        let mut list = list;
        list.push(new_shop(&store, &list));
        assert_eq!((list[1].id, list[1].link.as_str()), (2, "negozio-2"));
        save_shops(&store, &list).unwrap();
        // tolti tutti, il vecchio non ricompare
        save_shops(&store, &[]).unwrap();
        assert!(load_shops(&store).is_empty());
    }

    /// Un negozio aggiunto dopo averne tolto un altro non eredita i suoi ordini importati.
    #[test]
    fn un_negozio_nuovo_non_eredita_gli_ordini_di_uno_tolto() {
        let store = openfatt_store::Store::open_in_memory().unwrap();
        let first = new_shop(&store, &[]);
        assert_eq!(first.link, "negozio-1");
        let orders = api::parse_woocommerce(r#"[{"id":12,"number":"12","currency":"EUR","date_created":"2026-12-01T10:00:00","billing":{"first_name":"Ada","last_name":"Rossi","email":"ada@example.com"},"line_items":[{"name":"Tavolo","sku":"TAV01","quantity":1,"total":"100.00","total_tax":"22.00"}]}]"#).unwrap();
        assert_eq!(store.import_shop_orders(&first.link, &first.name, &orders).unwrap().created.len(), 1);
        // tolto il negozio, il nuovo ha un'altra chiave e l'ordine 12 del suo sito si importa
        let second = new_shop(&store, &[]);
        assert_eq!((second.id, second.link.as_str()), (1, "negozio-2"));
        let r = store.import_shop_orders(&second.link, &second.name, &orders).unwrap();
        assert_eq!((r.created.len(), r.already), (1, 0));
        // e non si ripete nemmeno con un negozio ancora in elenco
        let third = new_shop(&store, std::slice::from_ref(&second));
        assert_eq!(third.link, "negozio-3");
    }

    #[test]
    fn indirizzi_sempre_https_e_testi_codificati() {
        let s = |kind, url: &str| base(&ShopSettings { kind, url: url.into(), ..Default::default() });
        assert_eq!(s(ShopKind::WooCommerce, "http://negozio.example/"), "https://negozio.example");
        assert_eq!(s(ShopKind::Shopify, "bottega"), "https://bottega.myshopify.com");
        assert_eq!(s(ShopKind::Shopify, "https://bottega.myshopify.com"), "https://bottega.myshopify.com");
        assert_eq!(enc("SED 01/à"), "SED%2001%2F%C3%A0");
    }
}
