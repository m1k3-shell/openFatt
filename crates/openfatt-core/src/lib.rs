//! openFatt - nucleo di dominio.
//!
//! Modello dati, tabelle di codici FatturaPA, controlli fiscali e motore di calcolo.
//! Nessuna dipendenza da interfaccia o database: le stesse funzioni servono a UI,
//! importazioni, stampe ed esportazioni XML.

pub mod calc;
pub mod calendar;
pub mod codes;
pub mod find;
pub mod fiscal;
pub mod late;
pub mod mailtext;
pub mod model;
pub mod money;
pub mod pricing;
pub mod scan;
pub mod translit;
pub mod vat;

pub use rust_decimal::Decimal;
pub use rust_decimal_macros::dec;

/// Quanti sono, con il nome al singolare o al plurale: "1 scadenza", "3 scadenze".
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}
