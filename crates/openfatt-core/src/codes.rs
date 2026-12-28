//! Tabelle di codici ufficiali FatturaPA (schema 1.2.3, specifiche tecniche v1.4).
//! Fonte: Agenzia delle Entrate, www.fatturapa.gov.it. Le descrizioni sono abbreviate.

pub type CodeTable = &'static [(&'static str, &'static str)];

pub fn describe(table: CodeTable, code: &str) -> &'static str {
    table.iter().find(|(c, _)| *c == code).map(|(_, d)| *d).unwrap_or("")
}

pub fn is_valid(table: CodeTable, code: &str) -> bool {
    table.iter().any(|(c, _)| *c == code)
}

pub const TIPO_DOCUMENTO: CodeTable = &[
    ("TD01", "Fattura"),
    ("TD02", "Acconto/anticipo su fattura"),
    ("TD03", "Acconto/anticipo su parcella"),
    ("TD04", "Nota di credito"),
    ("TD05", "Nota di debito"),
    ("TD06", "Parcella"),
    ("TD16", "Integrazione fattura reverse charge interno"),
    ("TD17", "Integrazione/autofattura acquisto servizi dall'estero"),
    ("TD18", "Integrazione acquisto beni intracomunitari"),
    ("TD19", "Integrazione/autofattura acquisto beni ex art.17 c.2"),
    ("TD20", "Autofattura per regolarizzazione e integrazione"),
    ("TD21", "Autofattura per splafonamento"),
    ("TD22", "Estrazione beni da Deposito IVA"),
    ("TD23", "Estrazione beni da Deposito IVA con versamento IVA"),
    ("TD24", "Fattura differita art.21 c.4 lett. a"),
    ("TD25", "Fattura differita art.21 c.4 terzo periodo lett. b"),
    ("TD26", "Cessione beni ammortizzabili e passaggi interni"),
    ("TD27", "Fattura per autoconsumo o cessioni gratuite senza rivalsa"),
    ("TD28", "Acquisti da San Marino con IVA (fattura cartacea)"),
    ("TD29", "Comunicazione per omessa o irregolare fatturazione"),
];

/// Tipi delle fatture semplificate (formato FSM10): si ricevono, non si emettono.
pub const TIPO_DOCUMENTO_SEMPLIFICATA: CodeTable = &[("TD07", "Fattura semplificata"), ("TD08", "Nota di credito semplificata"), ("TD09", "Nota di debito semplificata")];

/// Descrizione di un tipo documento, anche delle fatture semplificate.
pub fn document_type(code: &str) -> &'static str {
    match describe(TIPO_DOCUMENTO, code) {
        "" => describe(TIPO_DOCUMENTO_SEMPLIFICATA, code),
        d => d,
    }
}

/// Codici natura ammessi. I generici N2, N3, N6 sono scartati dal 2021 (errore 00445).
pub const NATURA: CodeTable = &[
    ("N1", "Escluse ex art. 15"),
    ("N2.1", "Non soggette artt. da 7 a 7-septies"),
    ("N2.2", "Non soggette - altri casi"),
    ("N3.1", "Non imponibili - esportazioni"),
    ("N3.2", "Non imponibili - cessioni intracomunitarie"),
    ("N3.3", "Non imponibili - cessioni verso San Marino"),
    ("N3.4", "Non imponibili - operazioni assimilate alle esportazioni"),
    ("N3.5", "Non imponibili - a seguito di dichiarazioni d'intento"),
    ("N3.6", "Non imponibili - altre operazioni"),
    ("N4", "Esenti"),
    ("N5", "Regime del margine / IVA non esposta"),
    ("N6.1", "Inversione contabile - rottami e materiali di recupero"),
    ("N6.2", "Inversione contabile - oro e argento"),
    ("N6.3", "Inversione contabile - subappalto edile"),
    ("N6.4", "Inversione contabile - cessione di fabbricati"),
    ("N6.5", "Inversione contabile - telefoni cellulari"),
    ("N6.6", "Inversione contabile - prodotti elettronici"),
    ("N6.7", "Inversione contabile - comparto edile e connessi"),
    ("N6.8", "Inversione contabile - settore energetico"),
    ("N6.9", "Inversione contabile - altri casi"),
    ("N7", "IVA assolta in altro stato UE"),
];

/// Codici natura generici presenti nello schema ma non più accettati dallo SdI.
pub const NATURA_DEPRECATA: &[&str] = &["N2", "N3", "N6"];

pub const REGIME_FISCALE: CodeTable = &[
    ("RF01", "Ordinario"),
    ("RF02", "Contribuenti minimi"),
    ("RF04", "Agricoltura e pesca"),
    ("RF05", "Vendita sali e tabacchi"),
    ("RF06", "Commercio fiammiferi"),
    ("RF07", "Editoria"),
    ("RF08", "Servizi di telefonia pubblica"),
    ("RF09", "Rivendita documenti di trasporto e sosta"),
    ("RF10", "Intrattenimenti e giochi"),
    ("RF11", "Agenzie di viaggi e turismo"),
    ("RF12", "Agriturismo"),
    ("RF13", "Vendite a domicilio"),
    ("RF14", "Beni usati, arte, antiquariato"),
    ("RF15", "Aste di arte e antiquariato"),
    ("RF16", "IVA per cassa P.A."),
    ("RF17", "IVA per cassa"),
    ("RF18", "Altro"),
    ("RF19", "Forfettario"),
    ("RF20", "Franchigia IVA transfrontaliera (Dir. UE 2020/285)"),
];

pub const MODALITA_PAGAMENTO: CodeTable = &[
    ("MP01", "Contanti"),
    ("MP02", "Assegno"),
    ("MP03", "Assegno circolare"),
    ("MP04", "Contanti presso Tesoreria"),
    ("MP05", "Bonifico"),
    ("MP06", "Vaglia cambiario"),
    ("MP07", "Bollettino bancario"),
    ("MP08", "Carta di pagamento"),
    ("MP09", "RID"),
    ("MP10", "RID utenze"),
    ("MP11", "RID veloce"),
    ("MP12", "RIBA"),
    ("MP13", "MAV"),
    ("MP14", "Quietanza erario"),
    ("MP15", "Giroconto su conti di contabilità speciale"),
    ("MP16", "Domiciliazione bancaria"),
    ("MP17", "Domiciliazione postale"),
    ("MP18", "Bollettino di c/c postale"),
    ("MP19", "SEPA Direct Debit"),
    ("MP20", "SEPA Direct Debit CORE"),
    ("MP21", "SEPA Direct Debit B2B"),
    ("MP22", "Trattenuta su somme già riscosse"),
    ("MP23", "PagoPA"),
];

pub const CONDIZIONI_PAGAMENTO: CodeTable = &[
    ("TP01", "Pagamento a rate"),
    ("TP02", "Pagamento completo"),
    ("TP03", "Anticipo"),
];

pub const TIPO_CASSA: CodeTable = &[
    ("TC01", "Cassa avvocati e procuratori legali"),
    ("TC02", "Cassa dottori commercialisti"),
    ("TC03", "Cassa geometri"),
    ("TC04", "Cassa ingegneri e architetti (Inarcassa)"),
    ("TC05", "Cassa del notariato"),
    ("TC06", "Cassa ragionieri e periti commerciali"),
    ("TC07", "ENASARCO"),
    ("TC08", "ENPACL"),
    ("TC09", "ENPAM"),
    ("TC10", "ENPAF"),
    ("TC11", "ENPAV"),
    ("TC12", "ENPAIA"),
    ("TC13", "Fondo imprese di spedizione e agenzie marittime"),
    ("TC14", "INPGI"),
    ("TC15", "ONAOSI"),
    ("TC16", "CASAGIT"),
    ("TC17", "EPPI"),
    ("TC18", "EPAP"),
    ("TC19", "ENPAB"),
    ("TC20", "ENPAPI"),
    ("TC21", "ENPAP"),
    ("TC22", "INPS"),
];

/// Il contributo della cassa come si scrive in stampe e riepiloghi: "Contributo Inarcassa",
/// "Rivalsa INPS".
pub fn pension_name(kind: &str) -> String {
    let fund = match kind {
        "TC01" => "Cassa forense",
        "TC02" => "Cassa commercialisti",
        "TC03" => "Cassa geometri",
        "TC04" => "Inarcassa",
        "TC05" => "Cassa notariato",
        "TC06" => "Cassa ragionieri",
        "TC13" => "Fondo spedizionieri",
        "TC22" => return "Rivalsa INPS".into(),
        _ => describe(TIPO_CASSA, kind),
    };
    format!("Contributo {}", if fund.is_empty() { kind } else { fund })
}

/// La ritenuta, o il contributo trattenuto, come si scrive in stampe e riepiloghi.
pub fn withholding_name(kind: &str) -> &'static str {
    match kind {
        "RT03" => "Contributo INPS",
        "RT04" => "Contributo Enasarco",
        "RT05" => "Contributo ENPAM",
        "RT06" => "Contributo previdenziale",
        _ => "Ritenuta d'acconto",
    }
}

/// La cassa previdenziale dal nome con cui è scritta in un altro programma ("Contributo
/// integrativo Inarcassa", "Cassa Geometri 5%").
pub fn pension_from_name(name: &str) -> Option<&'static str> {
    /// Sigle (parola intera) e inizi di parola.
    const FUNDS: &[(&str, &[&str], &[&str])] = &[
        ("TC01", &[], &["forens", "avvocat"]),
        ("TC02", &["cnpadc", "cdc"], &["commercialist"]),
        ("TC03", &["cipag"], &["geometr"]),
        ("TC04", &[], &["inarcassa", "ingegner", "architett"]),
        ("TC05", &[], &["notariat", "notai"]),
        ("TC06", &["cnpr"], &["ragionier"]),
        ("TC07", &[], &["enasarco"]),
        ("TC08", &["enpacl"], &["consulent"]),
        ("TC09", &["enpam"], &["medic", "odontoiatr"]),
        ("TC10", &["enpaf"], &["farmacist"]),
        ("TC11", &["enpav"], &["veterinar"]),
        ("TC12", &["enpaia"], &["agrotecnic", "agrari"]),
        ("TC13", &["fasc"], &["spedizion"]),
        ("TC14", &["inpgi"], &["giornalist"]),
        ("TC15", &["onaosi"], &[]),
        ("TC16", &["casagit"], &[]),
        ("TC17", &["eppi"], &["industrial"]),
        ("TC18", &["epap"], &["agronom", "geolog", "chimic", "attuar"]),
        ("TC19", &["enpab"], &["biolog"]),
        ("TC20", &["enpapi"], &["infermier"]),
        ("TC21", &["enpap"], &["psicolog"]),
        ("TC22", &["inps"], &["rivals", "separat"]),
    ];
    let name = name.to_lowercase();
    // "E.N.P.A.M." vale come "ENPAM"
    let plain = name.replace('.', "");
    let words: Vec<&str> = plain.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    FUNDS.iter().find(|(_, short, start)| words.iter().any(|w| short.contains(w) || start.iter().any(|s| w.starts_with(s)))).map(|f| f.0)
}

pub const TIPO_RITENUTA: CodeTable = &[
    ("RT01", "Ritenuta persone fisiche"),
    ("RT02", "Ritenuta persone giuridiche"),
    ("RT03", "Contributo INPS"),
    ("RT04", "Contributo ENASARCO"),
    ("RT05", "Contributo ENPAM"),
    ("RT06", "Altro contributo previdenziale"),
];

/// Causali di pagamento del modello CU (usate in DatiRitenuta).
pub const CAUSALE_PAGAMENTO: CodeTable = &[
    ("A", "Prestazioni di lavoro autonomo abituale"),
    ("B", "Utilizzazione opere dell'ingegno da parte dell'autore"),
    ("C", "Utili da contratti di associazione in partecipazione"),
    ("D", "Utili spettanti ai soci promotori"),
    ("E", "Levata di protesti cambiari"),
    ("G", "Indennità per cessazione attività sportiva"),
    ("H", "Indennità per cessazione rapporti di agenzia"),
    ("I", "Indennità per cessazione funzioni notarili"),
    ("L", "Utilizzazione opere dell'ingegno (non autore)"),
    ("L1", "Redditi da utilizzazione opere acquisite a titolo gratuito"),
    ("M", "Lavoro autonomo occasionale"),
    ("M1", "Redditi per obblighi di fare/non fare"),
    ("M2", "Prestazioni non abituali con iscrizione gestione separata"),
    ("N", "Indennità di trasferta e rimborsi sportivi dilettantistici"),
    ("O", "Prestazioni non abituali senza iscrizione gestione separata"),
    ("O1", "Obblighi di fare/non fare senza iscrizione gestione separata"),
    ("P", "Compensi per uso di attrezzature e diritti (non residenti)"),
    ("Q", "Provvigioni agente monomandatario"),
    ("R", "Provvigioni agente plurimandatario"),
    ("S", "Provvigioni commissionario"),
    ("T", "Provvigioni mediatore"),
    ("U", "Provvigioni procacciatore d'affari"),
    ("V", "Provvigioni vendita a domicilio"),
    ("V1", "Redditi da attività commerciali non abituali"),
    ("W", "Corrispettivi appalti (art. 25-ter)"),
    ("X", "Canoni a società o stabili organizzazioni"),
    ("Y", "Canoni corrisposti a società (dal 2004)"),
    ("ZO", "Titolo diverso dai precedenti"),
];

pub const ESIGIBILITA_IVA: CodeTable = &[
    ("I", "Immediata"),
    ("D", "Differita"),
    ("S", "Scissione dei pagamenti"),
];

pub const TIPO_CESSIONE_PRESTAZIONE: CodeTable = &[
    ("SC", "Sconto"),
    ("PR", "Premio"),
    ("AB", "Abbuono"),
    ("AC", "Spesa accessoria"),
];

/// Codici destinatario speciali.
pub const CODICE_DESTINATARIO_PEC_O_CASSETTO: &str = "0000000";
pub const CODICE_DESTINATARIO_ESTERO: &str = "XXXXXXX";
/// Operatori della Repubblica di San Marino: il file passa dal loro ufficio tributario
/// (provvedimento AdE 248717 del 29/9/2021).
pub const CODICE_DESTINATARIO_SAN_MARINO: &str = "2R4GTO8";

/// Ritenuta d'acconto sui compensi di lavoro autonomo (art. 25 d.P.R. 600/1973), quella dei
/// professionisti. Le causali da Q a W sono provvigioni e appalti, con altre regole.
pub fn is_fee_withholding(kind: &str, reason: &str) -> bool {
    matches!(kind.trim(), "RT01" | "RT02") && !matches!(reason.trim(), "Q" | "R" | "S" | "T" | "U" | "V" | "W")
}

pub const PROVINCE: &[&str] = &[
    "AG", "AL", "AN", "AO", "AP", "AQ", "AR", "AT", "AV", "BA", "BG", "BI", "BL", "BN", "BO", "BR",
    "BS", "BT", "BZ", "CA", "CB", "CE", "CH", "CL", "CN", "CO", "CR", "CS", "CT", "CZ", "EN", "FC",
    "FE", "FG", "FI", "FM", "FR", "GE", "GO", "GR", "IM", "IS", "KR", "LC", "LE", "LI", "LO", "LT",
    "LU", "MB", "MC", "ME", "MI", "MN", "MO", "MS", "MT", "NA", "NO", "NU", "OR", "PA", "PC", "PD",
    "PE", "PG", "PI", "PN", "PO", "PR", "PT", "PU", "PV", "PZ", "RA", "RC", "RE", "RG", "RI", "RM",
    "RN", "RO", "SA", "SI", "SO", "SP", "SR", "SS", "SU", "SV", "TA", "TE", "TN", "TO", "TP", "TR",
    "TS", "TV", "UD", "VA", "VB", "VC", "VE", "VI", "VR", "VT", "VV", "EE",
];

/// Paesi UE (codici ISO usati per la partita IVA comunitaria, Grecia = EL).
pub const PAESI_UE: &[&str] = &[
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "EL", "ES", "FI", "FR", "HR", "HU", "IE", "IT",
    "LT", "LU", "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI", "SK",
];

/// Paesi con cui si lavora più spesso: sigla ISO e nomi con cui si trovano scritti.
const PAESI: &[(&str, &str)] = &[
    ("IT", "italia|italy|ita"),
    ("AT", "austria|österreich|aut"),
    ("BE", "belgio|belgium|belgique|bel"),
    ("BG", "bulgaria|bgr"),
    ("CY", "cipro|cyprus|cyp"),
    ("CZ", "repubblica ceca|cechia|czechia|czech republic|cze"),
    ("DE", "germania|germany|deutschland|deu"),
    ("DK", "danimarca|denmark|danmark|dnk"),
    ("EE", "estonia|est"),
    ("GR", "grecia|greece|el|grc"),
    ("ES", "spagna|spain|españa|esp"),
    ("FI", "finlandia|finland|fin"),
    ("FR", "francia|france|fra"),
    ("HR", "croazia|croatia|hrv"),
    ("HU", "ungheria|hungary|hun"),
    ("IE", "irlanda|ireland|irl"),
    ("LT", "lituania|lithuania|ltu"),
    ("LU", "lussemburgo|luxembourg|lux"),
    ("LV", "lettonia|latvia|lva"),
    ("MT", "malta|mlt"),
    ("NL", "paesi bassi|olanda|netherlands|holland|nld"),
    ("PL", "polonia|poland|polska|pol"),
    ("PT", "portogallo|portugal|prt"),
    ("RO", "romania|rou"),
    ("SE", "svezia|sweden|swe"),
    ("SI", "slovenia|svn"),
    ("SK", "slovacchia|slovakia|svk"),
    ("SM", "san marino|repubblica di san marino|smr"),
    ("VA", "città del vaticano|vaticano|vat"),
    ("CH", "svizzera|switzerland|schweiz|suisse|che"),
    ("GB", "regno unito|gran bretagna|inghilterra|united kingdom|great britain|uk|gbr"),
    ("MC", "monaco|principato di monaco|mco"),
    ("AD", "andorra|and"),
    ("LI", "liechtenstein|lie"),
    ("NO", "norvegia|norway|nor"),
    ("AL", "albania|alb"),
    ("RS", "serbia|srb"),
    ("BA", "bosnia ed erzegovina|bosnia|bih"),
    ("ME", "montenegro|mne"),
    ("MK", "macedonia del nord|macedonia|mkd"),
    ("UA", "ucraina|ukraine|ukr"),
    ("TR", "turchia|turkey|türkiye|tur"),
    ("US", "stati uniti|stati uniti d'america|united states|usa"),
    ("CA", "canada|can"),
    ("CN", "cina|china|chn"),
    ("JP", "giappone|japan|jpn"),
    ("IN", "india|ind"),
    ("BR", "brasile|brazil|bra"),
    ("AU", "australia|aus"),
    ("IL", "israele|israel|isr"),
    ("TN", "tunisia|tun"),
    ("MA", "marocco|morocco|mar"),
    ("EG", "egitto|egypt|egy"),
    ("AE", "emirati arabi uniti|emirati arabi|united arab emirates|are"),
];

/// Sigla ISO di un paese scritto per esteso o già come sigla ("Germania", "de" -> "DE").
pub fn country_code(name: &str) -> Option<String> {
    let n = name.trim().to_lowercase();
    if n.is_empty() {
        return None;
    }
    if let Some((c, _)) = PAESI.iter().find(|(c, names)| c.eq_ignore_ascii_case(&n) || names.split('|').any(|x| x == n)) {
        return Some((*c).to_string());
    }
    (n.len() == 2 && n.bytes().all(|b| b.is_ascii_alphabetic())).then(|| n.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paesi_per_nome() {
        assert_eq!(country_code(" Germania ").as_deref(), Some("DE"));
        assert_eq!(country_code("el").as_deref(), Some("GR"));
        assert_eq!(country_code("fr").as_deref(), Some("FR"));
        assert_eq!(country_code("ZA").as_deref(), Some("ZA"));
        assert_eq!(country_code("Terra di mezzo"), None);
        assert_eq!(country_code(""), None);
    }

    #[test]
    fn casse_previdenziali() {
        for (name, code) in [
            ("Contributo integrativo Inarcassa 4%", "TC04"),
            ("CASSA GEOMETRI 5%", "TC03"),
            ("Cassa Naz. Forense", "TC01"),
            ("C.N.P.A.D.C.", "TC02"),
            ("E.N.P.A.M.", "TC09"),
            ("Enpapi", "TC20"),
            ("enpap", "TC21"),
            ("Rivalsa INPS L. 335/95", "TC22"),
            ("Gestione separata", "TC22"),
            ("Ass. Gestione separata periti agrari", "TC12"),
        ] {
            assert_eq!(pension_from_name(name), Some(code), "{name}");
        }
        assert_eq!(pension_from_name("Contributo integrativo 2%"), None);
        assert_eq!(pension_from_name(""), None);
        // ogni cassa ha un nome da stampare, mai la sigla del tracciato
        for (code, _) in TIPO_CASSA {
            assert!(!pension_name(code).contains("TC"), "{code}");
        }
        assert_eq!((pension_name("TC04"), pension_name("TC22"), pension_name("TC09")), ("Contributo Inarcassa".into(), "Rivalsa INPS".into(), "Contributo ENPAM".into()));
        assert_eq!((withholding_name("RT01"), withholding_name("RT04")), ("Ritenuta d'acconto", "Contributo Enasarco"));
    }

    #[test]
    fn lookups() {
        assert_eq!(describe(TIPO_DOCUMENTO, "TD04"), "Nota di credito");
        assert!(is_valid(NATURA, "N2.2"));
        assert!(!is_valid(NATURA, "N2"));
        assert!(is_valid(REGIME_FISCALE, "RF20"));
        assert_eq!(MODALITA_PAGAMENTO.len(), 23);
    }
}
