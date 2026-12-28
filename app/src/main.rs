#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! openFatt - applicazione desktop.

mod app;
mod collaudo;
mod bankfiles;
mod config;
mod demo;
mod backups;
mod easyfatt;
mod postazione;
mod printing;
mod profile;
mod recovery;
mod reports;
mod mailer;
mod services;
mod statements;
mod ui;
mod updates;
mod vatfiles;
mod vies;
mod whatsapp;

fn main() -> eframe::Result<()> {
    recovery::install_hook();
    // prima di ogni altra cosa: PC già in uso o nuovo (vedi postazione.rs)
    postazione::init();
    // openfatt --crea-demo <file.gadb>: crea un archivio dimostrativo ed esce
    let args: Vec<String> = std::env::args().collect();
    // openfatt --inventario-esporta <archivio> <n. sessione> <file.xlsx|csv>
    // openfatt --inventario-importa <archivio> <n. sessione> <file>
    if args.len() == 5 && (args[1] == "--inventario-esporta" || args[1] == "--inventario-importa") {
        let code = match ui::inventory::cli(&args[1], &args[2], &args[3], &args[4]) {
            Ok(msg) => {
                println!("{}", msg);
                0
            }
            Err(e) => {
                eprintln!("{}", e);
                1
            }
        };
        std::process::exit(code);
    }
    // openfatt --importa-easyfatt <archivio Easyfatt .eft> <archivio openFatt .gadb> [cartella motore Firebird]
    if (args.len() == 4 || args.len() == 5) && args[1] == "--importa-easyfatt" {
        let engine = args.get(4).map(std::path::PathBuf::from).or_else(|| easyfatt::default_engine_dirs().into_iter().next());
        let r = (|| -> Result<String, String> {
            let engine = engine.ok_or("Motore Firebird di Easyfatt non trovato: indicarne la cartella")?;
            let dump = easyfatt::read_archive(std::path::Path::new(&args[2]), &engine)?;
            let store = openfatt_store::Store::open(&args[3]).map_err(|e| e.to_string())?;
            let rep = store.as_system(|| store.import_easyfatt(&dump)).map_err(|e| e.to_string())?;
            Ok(easyfatt::report_text(&rep))
        })();
        match r {
            Ok(t) => {
                println!("{}", t);
                std::process::exit(0)
            }
            Err(e) => {
                eprintln!("{}", e);
                std::process::exit(1)
            }
        }
    }
    if args.len() == 3 && args[1] == "--crea-demo" {
        let r = openfatt_store::Store::open(&args[2]).and_then(|s| demo::populate(&s));
        match r {
            Ok(_) => std::process::exit(0),
            Err(e) => {
                eprintln!("{}", e);
                std::process::exit(1)
            }
        }
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("openFatt")
            .with_inner_size([1360.0, 860.0])
            // la dimensione più piccola provata (vedi app::tests_dimensioni): 800 x 480 punti,
            // per esempio un portatile 1366 x 768 con lo zoom di Windows al 150%
            .with_min_inner_size([800.0, 480.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/openfatt.png")).unwrap_or_default()),
        ..Default::default()
    };
    // un errore da cui non ci si riprende: invece di sparire senza dire niente, si spiega cosa è
    // successo e si propone di riaprire (vedi recovery.rs)
    let run = || eframe::run_native("openFatt", options, Box::new(|cc| Ok(Box::new(app::OpenFattApp::new(cc)))));
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(r) => r,
        Err(_) => {
            recovery::after_crash();
            Ok(())
        }
    }
}
