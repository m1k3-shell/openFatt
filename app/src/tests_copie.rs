//! Il momento peggiore: computer nuovo, archivio rovinato o rimesso a posto da una copia.

use super::tests_ripresa::{archive, open};
use super::*;
use crate::ui::headless::Headless;
use theme::icon;

fn empty() -> OpenFattApp {
    OpenFattApp::with_parts(AppConfig::default(), crate::updates::Checker::for_tests(None), crate::backups::Manager::for_tests())
}

fn documents(s: &Store) -> usize {
    s.documents(&Default::default()).unwrap().len()
}

fn told(a: &OpenFattApp, what: &str) -> bool {
    a.msgs.dialog.as_ref().is_some_and(|(t, b)| t.contains(what) || b.contains(what))
}

/// Dalla schermata iniziale, senza nessun archivio aperto, una copia si ripristina in un archivio
/// nuovo e si apre: la copia resta com'è.
#[test]
fn ripristino_senza_un_archivio_aperto() {
    let path = archive("copie");
    let copy = config::backup_dir().join("Azienda da ripristinare 2026-12-24.gadb");
    let s = Store::open(&path).unwrap();
    s.backup_to(&copy).unwrap();
    let n = documents(&s);
    drop(s);
    let before = std::fs::read(&copy).unwrap();
    let mut a = empty();
    let mut ui = Headless::new();
    ui.settle(&mut |c| a.frame(c));
    assert!(ui.shows("Ripristina una copia...") && !ui.shows("Ripristina da un file"));
    // anche se la si sceglie con «Apri un file...» si propone di ripristinarla
    a.nav.push(crate::ui::backup::opening(copy.clone()));
    ui.settle(&mut |c| a.frame(c));
    assert!(a.store.is_none() && ui.shows("Ripristina da un file") && ui.shows("È una copia di sicurezza"));
    ui.click_on_top(&format!("{}  Ripristina", icon::CHECK), &mut |c| a.frame(c));
    let start = std::time::Instant::now();
    while !ui.shows("Ripristino completato") {
        assert!(start.elapsed().as_secs() < 20, "{:?}", ui.shows("Controllo..."));
        std::thread::sleep(std::time::Duration::from_millis(20));
        ui.settle(&mut |c| a.frame(c));
    }
    ui.click_on_top(&format!("{}  Apri l'archivio ripristinato", icon::FOLDER_OPEN), &mut |c| a.frame(c));
    let new = a.store.as_ref().expect("archivio aperto").path().to_path_buf();
    assert!(new.file_name().unwrap().to_string_lossy().contains(" ripristinato ") && new.parent() != copy.parent());
    assert_eq!(documents(a.store.as_ref().unwrap()), n);
    assert!(std::fs::read(&copy).unwrap() == before);
    a.close_store();
    // chi vuole solo guardarla può ancora aprirla così com'è
    a.nav.push(crate::ui::backup::opening(copy.clone()));
    ui.settle(&mut |c| a.frame(c));
    ui.click_on_top(&format!("{}Apri la copia", icon::FOLDER_OPEN), &mut |c| a.frame(c));
    assert_eq!(a.store.as_ref().unwrap().path(), copy);
    drop(a);
    for f in [copy, new] {
        let _ = std::fs::remove_file(f);
    }
}

/// Chi per il ripristino sceglie l'archivio stesso, chiuso all'improvviso, non perde l'ultimo
/// lavoro: il programma lo apre invece di farne una copia senza.
#[test]
fn archivio_chiuso_male_al_posto_di_una_copia() {
    let path = archive("in-uso");
    let a = open(&path);
    a.store.as_ref().unwrap().save_party(&openfatt_core::model::Party { name: "Ultimo cliente".into(), ..Default::default() }).unwrap();
    // com'è sul disco se il computer si spegne adesso
    let half = path.with_file_name("Rimasto a metà.gadb");
    for ext in ["", "-wal"] {
        std::fs::copy(format!("{}{}", path.display(), ext), format!("{}{}", half.display(), ext)).unwrap();
    }
    let mut b = empty();
    let mut ui = Headless::new();
    b.nav.push(Nav::RestoreCopy(half.clone(), false));
    ui.settle(&mut |c| b.frame(c));
    assert!(ui.shows("Va aperto così com'è") && !ui.shows(&format!("{}  Ripristina", icon::CHECK)));
    ui.click_on_top(&format!("{}  Apri l'archivio", icon::FOLDER_OPEN), &mut |c| b.frame(c));
    let s = b.store.as_ref().unwrap();
    assert!(s.path() == half && s.set_aside().is_none());
    assert_eq!(s.parties(&openfatt_store::PartyFilter { search: "Ultimo cliente".into(), ..Default::default() }).unwrap().len(), 1);
}

/// Che cosa si fa di un file scelto con «Apri».
#[test]
fn archivi_e_copie_si_distinguono() {
    use crate::ui::backup::opening;
    let path = archive("distinguere");
    assert!(matches!(opening(path.clone()), Nav::OpenArchive(p) if p == path));
    assert!(matches!(opening(path.with_extension("gadb.enc")), Nav::RestoreCopy(_, false)));
    // accanto a una copia su disco esterno c'è la sua scheda; un altro .json non conta
    let card = PathBuf::from(format!("{}.json", path.display()));
    std::fs::write(&card, "{\"altro\": 1}").unwrap();
    assert!(matches!(opening(path.clone()), Nav::OpenArchive(_)));
    std::fs::write(&card, format!("{{\"file\": \"Azienda.gadb\", \"sha256\": \"{}\"}}", "0".repeat(64))).unwrap();
    assert!(matches!(opening(path.clone()), Nav::RestoreCopy(_, true)));
}

/// Archivio rimesso a posto da una copia dopo uno spegnimento, e archivio rovinato: chi usa il
/// programma legge in italiano che cos'è successo e che cosa fare.
#[test]
fn archivio_sostituito_e_archivio_rovinato() {
    let (old, good) = (archive("spento"), archive("buono"));
    let a = open(&old);
    let pending = std::fs::read(format!("{}-wal", old.display())).unwrap();
    drop(a);
    // un cliente in più, per riconoscerlo
    Store::open(&good).unwrap().save_party(&openfatt_core::model::Party { name: "Solo nella copia".into(), ..Default::default() }).unwrap();
    std::fs::copy(&good, &old).unwrap();
    std::fs::write(format!("{}-wal", old.display()), &pending).unwrap();
    let mut b = open(&old);
    let found = b.store.as_ref().unwrap().parties(&openfatt_store::PartyFilter { search: "Solo nella copia".into(), ..Default::default() }).unwrap();
    assert!(found.len() == 1 && told(&b, "Modifiche di un altro archivio messe da parte") && told(&b, "-in-sospeso-"), "{:?}", b.msgs.dialog);
    b.close_store();
    let mut bytes = std::fs::read(&good).unwrap();
    let len = bytes.len();
    bytes[4096..len / 2].fill(0x20);
    std::fs::write(&good, &bytes).unwrap();
    let c = open(&good);
    assert!(c.store.is_none() && told(&c, "è danneggiato") && told(&c, "ripristinare l'ultima copia di sicurezza"), "{:?}", c.msgs.dialog);
}
