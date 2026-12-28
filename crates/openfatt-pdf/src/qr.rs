//! Codici QR (ISO/IEC 18004) per i dati letti con il telefono: per ora i bonifici SEPA
//! (EPC069-12). Modo byte, correzione d'errore M, versioni da 1 a 13: è il campo ammesso
//! dalla norma EPC, che si ferma a 331 byte.

use crate::writer::Pdf;

/// Quanti byte entrano al massimo (versione 13, correzione M).
pub const MAX_BYTES: usize = 331;

/// Zona di rispetto intorno al codice, in moduli.
pub const QUIET: usize = 4;

/// Per versione (1-13), correzione M: parole di correzione per blocco e numero di blocchi.
const BLOCKS: [(usize, usize); 13] = [(10, 1), (16, 1), (26, 1), (18, 2), (24, 2), (16, 4), (18, 4), (22, 4), (22, 5), (26, 5), (30, 5), (22, 8), (22, 9)];

/// Centri dei riquadri di allineamento per versione.
const ALIGN: [&[usize]; 13] = [&[], &[6, 18], &[6, 22], &[6, 26], &[6, 30], &[6, 34], &[6, 22, 38], &[6, 24, 42], &[6, 26, 46], &[6, 28, 50], &[6, 30, 54], &[6, 32, 58], &[6, 34, 62]];

/// Codice QR pronto da disegnare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Qr {
    size: usize,
    dark: Vec<bool>,
}

impl Qr {
    /// Moduli per lato, senza la zona di rispetto.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Modulo scuro alla colonna `x` e riga `y`.
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.size + x]
    }

    pub fn version(&self) -> usize {
        (self.size - 17) / 4
    }

    /// Disegna il codice in un quadrato di lato `side` (compresa la zona di rispetto), con
    /// l'angolo in alto a sinistra in `x`, `y`. I moduli vicini di una riga diventano un
    /// rettangolo solo: niente fessure bianche a video e in stampa.
    pub fn draw(&self, pdf: &mut Pdf, x: f32, y: f32, side: f32) {
        let m = side / (self.size + 2 * QUIET) as f32;
        for row in 0..self.size {
            let mut col = 0;
            while col < self.size {
                if !self.dark(col, row) {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < self.size && self.dark(col, row) {
                    col += 1;
                }
                pdf.rect(x + (QUIET + start) as f32 * m, y + (QUIET + row) as f32 * m, (col - start) as f32 * m, m, Some(0.0), false);
            }
        }
    }
}

/// Parole (byte) disponibili in tutto il simbolo, dati e correzione.
fn total_codewords(version: usize) -> usize {
    let mut bits = (16 * version + 128) * version + 64;
    if version >= 2 {
        let n = version / 7 + 2;
        bits -= (25 * n - 10) * n - 55;
        if version >= 7 {
            bits -= 36;
        }
    }
    bits / 8
}

fn data_codewords(version: usize) -> usize {
    let (ec, blocks) = BLOCKS[version - 1];
    total_codewords(version) - ec * blocks
}

/// Bit del contatore dei caratteri nel modo byte.
fn count_bits(version: usize) -> usize {
    if version < 10 {
        8
    } else {
        16
    }
}

/// Codifica i byte nel simbolo più piccolo che li contiene. `None` se sono vuoti o troppi.
pub fn encode(data: &[u8]) -> Option<Qr> {
    if data.is_empty() {
        return None;
    }
    let version = (1..=BLOCKS.len()).find(|v| 4 + count_bits(*v) + data.len() * 8 <= data_codewords(*v) * 8)?;
    let words = interleave(version, &data_words(version, data));
    let mut m = Matrix::new(version);
    m.place(&words);
    // la maschera con la penalità più bassa: il codice si legge meglio
    let best = (0..8).min_by_key(|mask| m.masked(*mask).penalty())?;
    Some(Qr { size: m.size, dark: m.masked(best).dark })
}

/// Modo, lunghezza, dati, terminatore e riempitivo.
fn data_words(version: usize, data: &[u8]) -> Vec<u8> {
    let mut bits: Vec<bool> = Vec::new();
    let mut push = |value: usize, n: usize| bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    push(0b0100, 4);
    push(data.len(), count_bits(version));
    for b in data {
        push(*b as usize, 8);
    }
    let capacity = data_codewords(version) * 8;
    let end = (bits.len() + 4).min(capacity).next_multiple_of(8);
    bits.resize(end, false);
    let mut words: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0, |a, b| a << 1 | *b as u8)).collect();
    let mut pad = [0xEC, 0x11].iter().cycle();
    while words.len() < capacity / 8 {
        words.push(*pad.next().unwrap());
    }
    words
}

/// Divide i dati in blocchi, aggiunge la correzione d'errore e li alterna.
fn interleave(version: usize, data: &[u8]) -> Vec<u8> {
    let (ec, n) = BLOCKS[version - 1];
    let gen = generator(ec);
    let short = data.len() / n;
    let long_from = n - data.len() % n;
    let mut blocks: Vec<&[u8]> = Vec::with_capacity(n);
    let mut rest = data;
    for i in 0..n {
        let (a, b) = rest.split_at(short + usize::from(i >= long_from));
        blocks.push(a);
        rest = b;
    }
    let checks: Vec<Vec<u8>> = blocks.iter().map(|b| remainder(b, &gen)).collect();
    let mut out = Vec::with_capacity(total_codewords(version));
    for i in 0..=short {
        out.extend(blocks.iter().filter_map(|b| b.get(i)));
    }
    for i in 0..ec {
        out.extend(checks.iter().map(|c| c[i]));
    }
    out
}

/// Prodotto nel campo GF(256) con il polinomio 0x11D.
fn mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0;
    while b != 0 {
        if b & 1 == 1 {
            p ^= a;
        }
        let high = a & 0x80 != 0;
        a <<= 1;
        if high {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    p
}

/// Polinomio generatore di grado `n` (senza il primo coefficiente, che vale 1).
fn generator(n: usize) -> Vec<u8> {
    let mut g = vec![0; n];
    g[n - 1] = 1;
    let mut root = 1;
    for _ in 0..n {
        for i in 0..n {
            g[i] = mul(g[i], root) ^ g.get(i + 1).copied().unwrap_or(0);
        }
        root = mul(root, 2);
    }
    g
}

/// Resto della divisione per il generatore: le parole di correzione del blocco.
fn remainder(data: &[u8], gen: &[u8]) -> Vec<u8> {
    let mut r = vec![0u8; gen.len()];
    for d in data {
        let k = d ^ r[0];
        r.rotate_left(1);
        *r.last_mut().unwrap() = 0;
        for (x, g) in r.iter_mut().zip(gen) {
            *x ^= mul(*g, k);
        }
    }
    r
}

/// Codice BCH: aggiunge al valore i bit di controllo del polinomio.
fn bch(value: u32, poly: u32) -> u32 {
    let deg = poly.ilog2();
    let mut r = value << deg;
    while r != 0 && r.ilog2() >= deg {
        r ^= poly << (r.ilog2() - deg);
    }
    value << deg | r
}

/// Simbolo in costruzione.
#[derive(Clone)]
struct Matrix {
    version: usize,
    size: usize,
    dark: Vec<bool>,
    /// Moduli fissi (cercatori, allineamenti, sincronismo, formato, versione): niente dati.
    fixed: Vec<bool>,
}

impl Matrix {
    fn new(version: usize) -> Matrix {
        let size = version * 4 + 17;
        let mut m = Matrix { version, size, dark: vec![false; size * size], fixed: vec![false; size * size] };
        for i in 0..size {
            m.fix(i, 6, i % 2 == 0);
            m.fix(6, i, i % 2 == 0);
        }
        // cercatori con il loro bordo bianco
        for (cx, cy) in [(3, 3), (size - 4, 3), (3, size - 4)] {
            for dy in -4i32..=4 {
                for dx in -4i32..=4 {
                    let (x, y) = (cx as i32 + dx, cy as i32 + dy);
                    if (0..size as i32).contains(&x) && (0..size as i32).contains(&y) {
                        let ring = dx.abs().max(dy.abs());
                        m.fix(x as usize, y as usize, ring != 2 && ring != 4);
                    }
                }
            }
        }
        let at = ALIGN[version - 1];
        for (i, cy) in at.iter().enumerate() {
            for (j, cx) in at.iter().enumerate() {
                let last = at.len() - 1;
                if (i, j) == (0, 0) || (i, j) == (0, last) || (i, j) == (last, 0) {
                    continue; // lì ci sono i cercatori
                }
                for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        m.fix((*cx as i32 + dx) as usize, (*cy as i32 + dy) as usize, dx.abs().max(dy.abs()) != 1);
                    }
                }
            }
        }
        // posto per il formato (si scrive con la maschera) e per la versione
        m.format(0);
        if version >= 7 {
            let bits = bch(version as u32, 0x1F25);
            for i in 0..18 {
                let on = bits >> i & 1 == 1;
                let (a, b) = (size - 11 + i % 3, i / 3);
                m.fix(a, b, on);
                m.fix(b, a, on);
            }
        }
        m
    }

    fn fix(&mut self, x: usize, y: usize, on: bool) {
        self.dark[y * self.size + x] = on;
        self.fixed[y * self.size + x] = true;
    }

    /// Informazioni di formato (correzione M = 00 e maschera), nelle due copie.
    fn format(&mut self, mask: u32) {
        let bits = bch(mask, 0x537) ^ 0x5412;
        let on = |i: usize| bits >> i & 1 == 1;
        let n = self.size;
        for i in 0..6 {
            self.fix(8, i, on(i));
        }
        self.fix(8, 7, on(6));
        self.fix(8, 8, on(7));
        self.fix(7, 8, on(8));
        for i in 9..15 {
            self.fix(14 - i, 8, on(i));
        }
        for i in 0..8 {
            self.fix(n - 1 - i, 8, on(i));
        }
        for i in 8..15 {
            self.fix(8, n - 15 + i, on(i));
        }
        self.fix(8, n - 8, true);
    }

    /// Dispone i dati a due colonne per volta, da destra, salendo e scendendo.
    fn place(&mut self, words: &[u8]) {
        let n = self.size;
        let mut bits = words.iter().flat_map(|w| (0..8).rev().map(move |i| w >> i & 1 == 1));
        let mut right = n - 1;
        let mut up = true;
        loop {
            for step in 0..n {
                let y = if up { n - 1 - step } else { step };
                for x in [right, right - 1] {
                    if !self.fixed[y * n + x] {
                        // i bit che avanzano restano chiari
                        self.dark[y * n + x] = bits.next().unwrap_or(false);
                    }
                }
            }
            up = !up;
            right = match right {
                // la colonna 6 è del sincronismo
                8 => 5,
                1 => break,
                r => r - 2,
            };
        }
        debug_assert!(bits.next().is_none(), "versione {}: dati non disposti tutti", self.version);
    }

    /// Copia con la maschera applicata ai dati e il formato corrispondente.
    fn masked(&self, mask: u32) -> Matrix {
        let mut m = self.clone();
        for y in 0..self.size {
            for x in 0..self.size {
                let flip = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                let i = y * self.size + x;
                m.dark[i] ^= flip && !self.fixed[i];
            }
        }
        m.format(mask);
        m
    }

    /// Penalità della norma: serie lunghe, quadrati, falsi cercatori, squilibrio.
    fn penalty(&self) -> usize {
        let n = self.size;
        let at = |x: usize, y: usize| self.dark[y * n + x];
        let mut score = 0;
        for swap in [false, true] {
            for a in 0..n {
                let line: Vec<bool> = (0..n).map(|b| if swap { at(a, b) } else { at(b, a) }).collect();
                for run in line.chunk_by(|p, q| p == q) {
                    if run.len() >= 5 {
                        score += run.len() - 2;
                    }
                }
                const FINDER: [bool; 11] = [true, false, true, true, true, false, true, false, false, false, false];
                for w in line.windows(11) {
                    if w.iter().eq(FINDER.iter()) || w.iter().rev().eq(FINDER.iter()) {
                        score += 40;
                    }
                }
            }
        }
        for y in 1..n {
            for x in 1..n {
                let c = at(x, y);
                if c == at(x - 1, y) && c == at(x, y - 1) && c == at(x - 1, y - 1) {
                    score += 3;
                }
            }
        }
        let dark = self.dark.iter().filter(|d| **d).count();
        // ogni 5% di distanza dalla metà vale 10
        score + (dark * 20).abs_diff(n * n * 10) / (n * n) * 10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabelle_coerenti_con_la_norma() {
        // parole totali per versione, dalla tabella 1 della norma
        let totals = [26, 44, 70, 100, 134, 172, 196, 242, 292, 346, 404, 466, 532];
        // parole di dati con correzione M, dalla tabella 7
        let data = [16, 28, 44, 64, 86, 108, 124, 154, 182, 216, 254, 290, 334];
        for v in 1..=13 {
            assert_eq!(total_codewords(v), totals[v - 1], "versione {}", v);
            assert_eq!(data_codewords(v), data[v - 1], "versione {}", v);
            // i moduli liberi bastano per tutte le parole (avanzano al massimo 7 bit)
            let m = Matrix::new(v);
            let free = m.fixed.iter().filter(|f| !**f).count();
            assert!((0..8).contains(&(free as i64 - totals[v - 1] as i64 * 8)), "versione {}: {} moduli liberi", v, free);
        }
    }

    #[test]
    fn correzione_formato_e_versione() {
        // esempio della norma (allegato I): "01234567" in 1-M, parole di dati e di correzione
        let words = [0x10, 0x20, 0x0C, 0x56, 0x61, 0x80, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11];
        assert_eq!(remainder(&words, &generator(10)), [0xA5, 0x24, 0xD4, 0xC1, 0xED, 0x36, 0xC7, 0x87, 0x2C, 0x55]);
        // formato M con maschera 5 (allegato C) e versione 7 (allegato D)
        assert_eq!(bch(0b00101, 0x537) ^ 0x5412, 0b100000011001110);
        assert_eq!(bch(7, 0x1F25), 0b000111110010010100);
    }

    #[test]
    fn dimensioni_e_limiti() {
        assert!(encode(b"").is_none());
        assert_eq!(encode(b"A").unwrap().size(), 21);
        // 1-M tiene 14 byte, 13-M ne tiene 331
        assert_eq!(encode(&[b'x'; 14]).unwrap().version(), 1);
        assert_eq!(encode(&[b'x'; 15]).unwrap().version(), 2);
        assert_eq!(encode(&[b'x'; MAX_BYTES]).unwrap().version(), 13);
        assert!(encode(&[b'x'; MAX_BYTES + 1]).is_none());
        // i tre cercatori ci sono sempre e il modulo scuro fisso anche
        for len in [1, 40, 120, 331] {
            let q = encode(&vec![b'z'; len]).unwrap();
            let n = q.size();
            for (x, y) in [(0, 0), (n - 7, 0), (0, n - 7)] {
                assert!((0..7).all(|i| q.dark(x + i, y) && q.dark(x, y + i) && q.dark(x + 6, y + i) && q.dark(x + i, y + 6)));
                assert!(q.dark(x + 3, y + 3) && !q.dark(x + 1, y + 1));
            }
            assert!(q.dark(8, n - 8));
        }
    }

    /// Matrici da rileggere con un decodificatore indipendente (vedi tools/verifica-qr.py):
    /// `cargo test -p openfatt-pdf esporta_matrici -- --ignored`.
    #[test]
    #[ignore = "scrive i file per la verifica con un decodificatore esterno"]
    fn esporta_matrici() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/qr-samples");
        std::fs::create_dir_all(&dir).unwrap();
        // un testo per ogni versione, con lettere, cifre, a capo e caratteri accentati
        let base = "BCD\n002\n1\nSCT\n\nBottega dell'Orafo S.r.l. - città è più\nIT60X0542811101000000123456\nEUR1234.56\n\n\nFattura 12/A del 05/01/2027 ";
        for v in 1..=13usize {
            let room = data_codewords(v) - if v < 10 { 2 } else { 3 };
            let mut text = String::new();
            for c in base.chars().cycle() {
                if text.len() + c.len_utf8() > room {
                    break;
                }
                text.push(c);
            }
            let q = encode(text.as_bytes()).unwrap();
            assert_eq!(q.version(), v);
            let rows: Vec<String> = (0..q.size()).map(|y| (0..q.size()).map(|x| if q.dark(x, y) { '1' } else { '0' }).collect()).collect();
            std::fs::write(dir.join(format!("v{:02}.txt", v)), format!("{}\n===\n{}", rows.join("\n"), text)).unwrap();
        }
    }
}
