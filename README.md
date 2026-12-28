# openFatt

**Gestionale open source per la piccola impresa italiana**: anagrafiche, articoli e magazzino, documenti di vendita e acquisto, vendita al banco con registratore telematico, **fattura elettronica completa** (FatturaPA via PEC con lo SdI), scadenzario, banca, previsione di liquidità, registri e liquidazione IVA, scadenze fiscali, statistiche, agenti, più utenti in rete.

Scritto in Rust, applicazione desktop nativa per Windows. Licenza **AGPL-3.0-or-later**.

openFatt è gratuito e open source. Se ti è utile, puoi sostenerne lo sviluppo con una donazione su Ko-fi (il collegamento c'è anche nel programma: nell'invito che compare all'avvio, in «Sostieni openFatt» in basso e in Opzioni):

[![ko-fi](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/P4P02BM5IS)

> Stato: versione 0.1, in sviluppo. Tutte le funzioni hanno test automatici e i file fiscali sono validati con gli schemi ufficiali, ma il programma **non è ancora stato usato in produzione** (vedi «Cosa non è ancora verificato»). Prima di usarlo per dati veri, provarlo su un archivio dimostrativo e tenere le copie di sicurezza.

![Scrivania](design/risultato/1-scrivania.png)

## Funzioni

**Anagrafiche e articoli**
- Clienti e fornitori con controllo di P.IVA, codice fiscale, codice destinatario e IBAN; referenti con ruolo; condizioni di pagamento, listino e sconti abituali; agente; dichiarazioni d'intento con plafond; carta fedeltà; allegati.
- **Sedi tipizzate** (legale, operativa, amministrativa, destinazioni della merce): la destinazione proposta compare da sola nei DDT, le altre si scelgono dal documento.
- **Fido e clienti bloccati**: esposizione (scadenze aperte meno note di credito) e scaduto nella scheda; all'emissione il programma chiede conferma se il cliente è bloccato o il fido è superato.
- **Avviso sulle posizioni aperte**: aprendo un preventivo, un ordine, un DDT o una fattura per un cliente con insoluti, scadenze non pagate, fido superato o blocco, una finestra elenca le scadenze prima di preparare la merce. Sotto il nome del cliente resta una fascia con il riepilogo, anche al Banco. Prima di emettere un documento che fa uscire merce si chiede conferma, se l'avviso non è già stato letto in quel documento.
- **Ritenute abituali del cliente** (ritenuta d'acconto 20%, agente di commercio): proposte nelle nuove fatture e parcelle.
- **Estratto conto** di clienti e fornitori: documenti, incassi e saldo progressivo nel periodo, scadenze aperte, abitudini di pagamento ("paga in media 12 giorni dopo la scadenza"). Interessi di mora fra imprese, professionisti e Pubblica Amministrazione (tasso della BCE più 8 punti, D.Lgs. 231/2002). Stampa sulla carta intestata con il QR per pagare lo scaduto, Excel, email; si può allegare ai solleciti.
- **Controllo VIES** accanto alla partita IVA: chiede al servizio della Commissione europea se l'azienda è iscritta, per le vendite senza IVA nell'Unione. L'esito resta nella scheda con data e numero di consultazione.
- Articoli e servizi: listini multipli, scaglioni, condizioni per cliente; varianti (taglia/colore) con codici a barre; lotti e scadenze; numeri di serie; foto e allegati; pezzi per confezione; contributo ambientale (RAEE, pile...); **gruppi di articoli** (kit) e **prodotti con distinta base**.
- Importazione di listini **Metel** (materiale elettrico), di articoli dalla **fattura elettronica del fornitore**, CSV ed Easyfatt-XML; prezzi e costi si aggiornano anche da un CSV con solo codice e prezzo.
- **Clienti e fornitori da CSV**, con anteprima: gli enti pubblici si riconoscono dal codice ufficio di 6 caratteri, i codici dubbi si segnalano con il numero di riga.
- **Variazione dei prezzi** in percentuale, sul prezzo di vendita o sul costo, per gli articoli in elenco o solo per quelli selezionati: arrotondamento, anteprima e copia di sicurezza prima di cominciare.
- Elenchi con colonne a scelta, ordinamento, raggruppamenti con subtotali, totali, selezione multipla, modifica di più schede insieme, esportazione in Excel.

**Vendite e acquisti**
- Preventivi, ordini, DDT, fatture immediate, accompagnatorie e differite, note di credito e debito, acconti, parcelle, proforma, autofatture TD16–TD29; ordini a fornitore, arrivi merce, fatture di acquisto.
- Trasformazioni ed evasioni parziali (anche da preventivo e proforma a parcella), numerazione per registro, serie e anno con controllo cronologico.
- **QR del bonifico** (standard europeo EPC069-12) su fatture e proforma da incassare con bonifico: il cliente lo inquadra con l'app della banca e trova già scritti beneficiario, IBAN, importo e causale. Si accende in *Opzioni > Stampe*.
- **Cronologia del documento**: le versioni precedenti (le ultime 30) si guardano e si può tornare a una di queste.
- **Includi documenti (n)**: nel documento il pulsante mostra quanti documenti del cliente (o fornitore) sono ancora da riprendere ed è in evidenza quando ce ne sono. La finestra elenca solo quelli in sospeso:
  - preventivi, ordini, DDT e arrivi con righe non ancora riprese (anche in parte), esclusi quelli annullati, conclusi a mano o di altri soggetti;
  - per le fatture, le fatture d'acconto ancora da detrarre.

  Le righe riprese restano collegate a quelle di origine: il documento di origine risulta evaso, la merce di un DDT non si scarica di nuovo in fattura e la fattura fatta di soli DDT diventa differita (TD24). *Cerca in tutti i documenti...* resta per copiare righe da qualunque documento.
- **Fatturazione differita dei DDT** (*Documenti > Fatturazione differita DDT...* o dall'elenco dei DDT): i DDT emessi e non ancora fatturati di un periodo, di un cliente o di tutti (fine mese), diventano una fattura per cliente, condizione di pagamento e mese di consegna, datata a scelta, in bozza o già emessa, con TD24 e DatiDDT. I DDT in conto visione, riparazione, reso e simili non si propongono; quelli fatturati in parte si fatturano per il residuo. Anche selezionando nell'elenco DDT di clienti diversi.
- **Stato dei DDT nell'elenco**: "Fatt. 295 del 25/11/2026" (con un clic si apre la fattura) se il DDT è stato fatturato, "In parte: ..." se fatturato in parte, "Seguirà doc. di vendita" se è ancora da fatturare; vuoto per conto lavorazione, visione, riparazione, reso e simili.
- **Note ad uso interno dall'elenco**: nella colonna *Note interne* di DDT, preventivi, ordini e fatture si scrive con un clic sulla cella, anche a documento emesso (non vanno in stampa né nella fattura elettronica).
- **Nota di credito sulla fattura da stornare**: *Storna fattura...* elenca le fatture emesse del cliente; si storna tutta la fattura, solo alcune righe o si cita soltanto (rettifica di prezzo o sconto). La fattura va nei riferimenti (DatiFattureCollegate, anche se nasce da DDT), in testa alle righe ("Storno fattura n. ... del ...") e nella causale. Lo stesso dalla trasformazione fattura → nota di credito. Emettendo una nota senza fattura collegata il programma avvisa.
- **Acconto su preventivo o ordine**: dal preventivo (o dall'ordine) *Fattura d'acconto...* crea la fattura d'acconto in percentuale o per importo, con la riga "Acconto su preventivo n. 84 del 15/11/2026" divisa per aliquota. La fattura di saldo si fa in due modi:
  - dal preventivo, o dall'ordine o dal DDT che ne derivano: l'acconto si detrae da solo;
  - dall'acconto (*Fattura di saldo*): si riprende anche il lavoro del preventivo ancora da fatturare.

  *Includi documenti* sul preventivo fa lo stesso in una fattura già aperta.

  L'acconto si può fare anche partendo da una nuova fattura d'acconto: *Includi documenti* propone i preventivi e gli ordini del cliente, si sceglie quello giusto e si scrive l'importo.

  Nella fattura di saldo *Includi documenti* propone il preventivo e i suoi acconti. Si sceglie il preventivo, che porta con sé l'acconto: la fattura avrà «Rif. Preventivo n. … del …», le righe del lavoro e «Acconto rif. fattura n. … del …» in negativo. Scegliendo solo l'acconto di un preventivo ancora da fatturare, il programma avvisa di scegliere il preventivo.
- **Fatture d'acconto e saldo**: nella fattura di saldo *Detrai acconti...* spunta una o più fatture d'acconto del cliente: per ognuna il riferimento alla fattura d'acconto e una riga con l'imponibile in negativo per aliquota (con ritenuta e cassa come nell'acconto). Si propone solo quanto resta da detrarre; annullando il saldo l'acconto torna disponibile. Dall'elenco delle fatture d'acconto si crea direttamente la *Fattura di saldo*. Nelle statistiche il saldo conta per l'intero lavoro; le provvigioni dell'agente maturano sulla fattura d'acconto e sul saldo si toglie quella già riconosciuta, con la stessa aliquota.
- **Scontrino → fattura**: dall'elenco delle vendite al banco *Fattura* crea la fattura con le stesse righe e la stessa data, gli estremi del documento commerciale in AltriDatiGestionali (`N.DOC.COMM`, FAQ AdE n. 45 del 21/12/2018), senza secondo scarico né nuove scadenze; la vendita esce dai corrispettivi del giorno, così l'IVA si conta una volta.
- **Commessa interna** sui documenti di vendita e di acquisto: in *Statistiche* ricavi, costi e margine per commessa.
- **Numero di spedizione** (lettera di vettura) nei dati di trasporto, in stampa e sull'etichetta.
- **Anagrafica dei vettori** (*Opzioni > Vettori*): nome, partita IVA, codice fiscale, albo e **indirizzo di tracciamento** con `{n}` al posto del numero di spedizione. Nel documento si sceglie il vettore dall'elenco; dalla scheda *Trasporto* *Traccia la spedizione* apre la pagina del corriere. Con la partita IVA il vettore va in stampa e nella fattura accompagnatoria (DatiAnagraficiVettore).
- Righe: subtotali, **righe calcolate** (percentuale delle righe precedenti), **calcolo inverso** (dal totale al prezzo, o sconto sul documento per arrivare a un totale), sconto merce, confezioni, gruppi che si espandono nei componenti, **ultimi prezzi praticati**, copia di righe da un altro documento, riordino.
- **Documenti ricorrenti** (canoni, abbonamenti) con il periodo nelle descrizioni.
- **Valuta estera** con cambio e controvalore in euro, anche in scadenzario, solleciti, fido e previsioni; agenti e provvigioni per documento, articolo o categoria.
- Allegati ai documenti, anche acquisiti con lo scanner.
- **Note fissate** su clienti, fornitori, articoli e documenti (pulsante *Nota fissata* accanto ad *Allegati*). La nota compare ben visibile al centro dello schermo ogni volta che si clicca sulla scheda (anche la stessa) o si apre il documento, quando si sceglie quel cliente in un documento o al banco e quando si aggiunge quell'articolo alle righe o allo scontrino. Con «Ok, visionato» non compare più (resta nell'elenco con chi l'ha vista e quando, e si può riattivare); con «Continua segnalazione» ricompare la volta dopo.

**Fattura elettronica**
- FatturaPA 1.2.3 con oltre 40 controlli preventivi (codici di errore dello SdI), invio e ricezione via PEC, notifiche e stati, fatture passive (anche `.p7m`), PDF leggibile, firma digitale CAdES-BES con smart card, token o file `.pfx`.
- **Importazione dal portale Fatture e Corrispettivi** (*Fatture elettr. > Importa fatture...*, o trascinando i file nella finestra): si legge lo ZIP così com'è, con le notifiche. Le fatture ricevute vanno fra quelle da registrare o subito fra gli acquisti; quelle emesse con un altro programma diventano documenti già emessi, con numero, scadenze ed esito, senza muovere il magazzino. Quelle già presenti si saltano e quelle intestate a un'altra azienda si segnalano: utile anche per chi cambia programma.
- **Più fatture in una volta**: *Genera le fatture* crea i file che mancano, l'invio di più fatture è in fila (se una non si può mandare le altre partono, e si dice perché), le ricevute si registrano in blocco scegliendo la data di registrazione IVA.
- **Ordini NSO** della Pubblica Amministrazione (UBL): importazione e tripletta dell'ordine in fattura.
- Dichiarazione d'intento in fattura (`AltriDatiGestionali` INTENTO), bollo virtuale, ritenute, cassa previdenziale, scissione dei pagamenti.
- **Fatture da gestire secondo l'esito SdI**, in cima alle fatture inviate, con la scadenza: da inviare (12 giorni dall'operazione), nessun esito dopo 5 giorni, scartata (correggere e reinviare con stesso numero e data entro 5 giorni, circ. 13/E/2018), non recapitata (copia di cortesia al cliente già pronta), consegnata alla PA (15 giorni per l'esito), rifiutata dalla PA (nota di credito che la storna).
- **Conservazione**: responsabile, delegato e conservatore nell'indice del pacchetto, bozza del manuale della conservazione inclusa, *Verifica pacchetto* che ricontrolla le impronte di un pacchetto salvato.
- **Pacchetto per la conservazione** a norma (fatture, ricevute SdI, indice con impronte SHA-256) da consegnare al conservatore. Le fatture ricevute firmate vi entrano con la busta `.p7m` originale.
- **Fatture per il commercialista** (*Prima nota > Per lo studio...*): uno ZIP del periodo con le fatture emesse già valide per lo SdI (con le ricevute), quelle arrivate nel periodo così come sono state ricevute, l'elenco in CSV, la prima nota e i registri IVA; *Invia allo studio...* prepara l'email con lo ZIP allegato all'indirizzo dello studio. Ogni fattura emessa va nel periodo in cui diventa valida (la più tarda fra data del documento e primo esito dello SdI): una fattura del 30/11 consegnata il 2/12 va con dicembre, una sola volta; quelle ancora senza esito sono elencate. Anche come **report programmato** mensile o settimanale.
- **Controlli per la PA**: forma del CIG (10 caratteri) e del CUP (15) in ordini, contratti, convenzioni e ricezioni; avviso se manca il CIG (art. 25 DL 66/2014).
- **Autofattura per gli acquisti da produttori agricoli esonerati** (art. 34 c. 6, *Autofatture > Nuova autofattura > TD01*): TD01 con l'agricoltore come cedente e SoggettoEmittente CC (FAQ AdE n. 62 e 85 del 19/7/2019), percentuali di compensazione come aliquote, dicitura proposta; va nel registro acquisti con l'IVA detraibile.

**Banco**
- **Lettore di codici a barre (pistola)**: le pistole USB, senza fili o Bluetooth in modalità tastiera si usano senza installare niente. Nella scheda dell'articolo il campo *Cod. a barre* è subito sotto il codice: si spara il codice, il programma dice se è un EAN valido o già usato da un altro articolo, e l'Invio del lettore passa alla descrizione senza salvare. Nella ricerca dei prodotti il codice letto apre l'articolo; un codice numerico che non c'è ne crea uno nuovo con quel codice. In **inventario** il campo del lettore è pronto appena si apre e dopo ogni lettura; un codice che non è in anagrafica si trasforma in un articolo nuovo o si assegna a uno esistente, e la lettura si conta. Un codice a barre appartiene a un solo articolo. *Opzioni > Lettore e bilance > Prova il lettore* mostra cosa arriva dal lettore e se manda l'Invio.
- **Codici a barre con dati variabili**: etichette delle bilance (EAN-13 20-29 con peso, prezzo o pezzi, disposizione delle cifre configurabile per prefisso in *Opzioni > Lettore e bilance*) e **GS1-128** (GTIN con lotto, scadenza, seriale, quantità, peso, importo; con FNC1, `]C1` o in forma leggibile con le parentesi), al banco, nei documenti e nell'inventario. I lettori a tastiera non possono mandare il separatore GS: si impostano per mandare un carattere come `|`, `~` o `#` e lo si indica in *Opzioni > Lettore e bilance*. Con peso e importo sulla stessa etichetta il prezzo unitario è importo ÷ peso, così la riga torna all'importo stampato.
- Cassa a tasselli: **catalogo con le categorie** a sinistra (un tassello per articolo con prezzo IVA compresa, colore della categoria), campo unico per leggere il codice a barre o cercare, **display del totale** e **scontrino** a destra (si tocca una riga per cambiarne quantità, prezzo, sconto, IVA e variante), **tastierino a video** per schermi touch, pagamento con *Contanti esatti*, *Carta / bancomat* e banconote da sommare, resto in evidenza; pagamenti misti, resi; documento commerciale emesso dal **registratore telematico** (adattatore nel formato INI pubblico, Epson XML in rete, comandi a modelli via file o HTTP, simulatore); corrispettivi giornalieri.
- **Carte fedeltà** a punti e **buoni regalo** (buoni multiuso).

**Magazzino**
- Più magazzini, trasferimenti, impegni e merce in arrivo, scorte minime, inventario fisico con Excel, **produzione** da distinta base, tracciabilità di lotti e seriali.
- **Carico dal DDT del fornitore** (*Arrivo merce*): la merce entra in magazzino quando arriva, senza aspettare la fattura. Dall'ordine o dal preventivo del fornitore *Arrivo merce* crea l'arrivo con le quantità ancora da ricevere; il numero del DDT va in *N. DDT fornitore*.
  - La fattura che riprende gli arrivi non carica di nuovo.
  - Quando arriva la **fattura elettronica del fornitore** che cita il DDT (DatiDDT), le sue righe si collegano all'arrivo e la merce non si carica una seconda volta; se era arrivata solo una parte, la differenza carica il magazzino ora. Lo dice una nota interna.
  - Se la fattura non cita i DDT ma ci sono arrivi aperti dello stesso fornitore, o se la fattura sembra già registrata, la nota interna avvisa.
- **Riordino sotto scorta**: disponibile previsto (giacenza − impegnato + in arrivo) contro la scorta minima, quantità al multiplo d'ordine, un ordine a fornitore in bozza per fornitore, con codice e prezzo del fornitore scelto.

**Contabilità**
- Scadenzario con incassi parziali e **solleciti** a tre livelli, prima nota.
- **Previsione di liquidità** (*Analisi > Previsione di liquidità*): il saldo dei conti giorno per giorno nei prossimi mesi, dalla prima nota, dalle scadenze aperte (spostate del ritardo con cui ogni cliente paga di solito), dai documenti ricorrenti, dagli F24 e dalle entrate e uscite previste scritte a mano (affitto, stipendi, rate). Avvisa del giorno in cui si va sotto la soglia scelta.
- **Scadenze fiscali** in *Agenda* e sulla scrivania: IVA, LIPE, dichiarazioni, ritenute, CU, 770, bolli, imposte sui redditi, contributi INPS fissi, conservazione, secondo il regime e la periodicità dell'azienda, con sabati, festivi e pausa d'agosto.
- **Regime forfettario** (RF19): nuove vendite senza IVA con natura N2.2, bollo automatico, nessuna ritenuta, IVA degli acquisti in reverse charge da versare ogni trimestre, dicitura dell'art. 1 c. 67 L. 190/2014 sulle parcelle. **IVA per cassa** (RF17): esigibilità differita sulle vendite a clienti che agiscono nell'esercizio d'impresa, arte o professione (verso i privati l'IVA resta esigibile subito) e sugli acquisti, con la dicitura dell'art. 32-bis DL 83/2012; vale anche per i documenti creati da trasformazioni, fatturazione differita, ricorrenti e fatture ricevute (la scissione dei pagamenti prevale).
- **Contributo Enasarco** dell'agente di commercio (RT04, 8,5% a carico dell'agente) con il **massimale annuo per preponente**: il residuo si calcola sulle fatture emesse dell'anno e limita il contributo; tabella per anno modificabile (2025 e 2026 già inseriti), mono o plurimandatario, società di capitali senza massimale.
- **Riepilogo delle ritenute per percipiente** nell'anno del pagamento (compensi pagati a professionisti e agenti, oppure ritenute subite) per le certificazioni e il commercialista, in Excel.
- **Piano dei conti** della prima nota (conti finanziari e voci di entrata e uscita, gruppi) con la **transcodifica** dei conti e dei codici IVA del programma dello studio; **esportazione** di prima nota e registri IVA in CSV; entrate e uscite per voce.
- **Saldi iniziali** dei conti e **giroconti** (due movimenti collegati, fuori da entrate e uscite).
- **Riconciliazione bancaria** dall'estratto conto camt.053 (ISO 20022), CSV, Excel o tabella HTML dell'home banking, con le colonne riconosciute dai titoli: le righe già in prima nota si riconoscono, gli incassi e i pagamenti si abbinano alle scadenze aperte (importo, nome, numero del documento), un bonifico anche a più fatture insieme, il resto si registra con la voce scelta; reimportare lo stesso estratto non crea doppioni.
- **Versamenti F24**: ritenute operate sui compensi pagati nel mese, anche in parte (1040), IVA del periodo e **imposta di bollo delle fatture elettroniche** per trimestre (2521-2524, ris. 42/E/2019) con le scadenze del 31/5, 30/9, 30/11 e fine febbraio e il rinvio sotto i 5.000 €; registro dei versamenti con il movimento di prima nota.
- **Regime del margine** (beni usati, art. 36 DL 41/1995, metodo analitico): prospetto del periodo dalle righe con natura N5, margine dal prezzo di acquisto della riga, imposta per scorporo; da riportare in liquidazione con il commercialista.
- Distinte **Ri.Ba.**, addebiti **SDD** e **bonifici** SEPA nei formati CBI per l'home banking.
- Registri IVA, **liquidazione** mensile o trimestrale e file della **Comunicazione LIPE**.
- **Prospetto per la dichiarazione IVA annuale** da dare al commercialista: quadri VE, VF, VJ, VL e VT (anche per regione) calcolati da registri e liquidazioni secondo le istruzioni ufficiali del modello IVA, in PDF ed Excel, con l'elenco delle voci da verificare a mano.
- **Operazioni di fine anno**: controlli, inventario valorizzato al 31/12, copia di sicurezza e blocco dell'anno. **Archivio pulito** per ripartire: anagrafiche, articoli, listini e impostazioni senza documenti, con giacenze (anche per variante, lotto e seriale) e saldi come valori iniziali.

**Analisi e organizzazione**
- **Statistiche** per cliente, articolo, categoria, agente, mese, fornitore e commessa con margini, **analisi ABC** (classi A 80%, B 95%, C); confronto con l'anno precedente; **flussi di cassa** previsti a 12 mesi.
- **Report programmati**: prima nota e registri IVA per lo studio, vendite per cliente o articolo, scadenze aperte, preparati da soli ogni settimana o mese nella cartella scelta all'apertura dell'archivio.
- **Agenti e provvigioni** sul fatturato o sull'incassato, insoluti, liquidazioni, estratto conto PDF/Excel.
- **Agenda** con appuntamenti, telefonate, attività, scadenze di pagamento e scadenze fiscali; calendario italiano con le festività.
- **Email** dei documenti in PDF e comunicazioni (SMTP, PEC o programma di posta).
- Stampe con tre modelli, logo e colore aziendale; etichette con codici a barre (A4 o rotolo). **Copie** con la loro dicitura (es. DDT per destinatario, mittente e vettore) e **stampa su rotolo** da 80 o 58 mm per le stampanti termiche.
- **WhatsApp**: dal documento si apre la chat del cliente (collegamento pubblico wa.me) con il messaggio pronto e la cartella del PDF da trascinare.
- **Editor grafico dei modelli di stampa**: ogni elemento (dati dell'azienda e del cliente, numero, data, righe, totali, scadenze, testi fissi, logo, riquadri) si sposta e si ridimensiona col mouse, in millimetri; le righe continuano nelle pagine seguenti. **Moduli prestampati**: si carica la scansione del modulo come sfondo, si posizionano i campi sopra le caselle e si stampano solo i dati, con la correzione dell'allineamento della stampante.

**Lavoro quotidiano**
- **Ricerca e comandi con Ctrl+K**: una casella sola trova clienti, fornitori, articoli, documenti e più di 80 comandi del programma. F1 mostra le scorciatoie da tastiera.
- **Ricerca che capisce quello che si scrive**, in ogni casella: parole in qualunque ordine, senza accenti e senza punti ("bianchi mario", "rossi spa", "fattura 3"), un importo, un telefono, il codice del fornitore. Se nessun risultato è esatto si propongono i più vicini.
- **Cestino** (*Archivi > Cestino*): clienti, fornitori, articoli e documenti eliminati si ripristinano per 90 giorni, con allegati e note.
- **Controllo dell'archivio** (*Archivi > Controllo dell'archivio*): ventidue controlli (file danneggiato, numeri mancanti o doppi, fatture non inviate in tempo, acquisti doppi, scadenze che non tornano, DDT dimenticati, schede doppie, giacenze negative, prezzi sotto costo, copie ferme...). Per ogni problema dice perché conta e apre il punto in cui si corregge; non modifica niente.
- **Lavoro ripreso dopo una chiusura improvvisa**: il documento o la vendita al banco non salvati si possono riaprire. Un errore in una schermata non chiude il programma.
- **Tema chiaro, scuro o come Windows** (*Opzioni > Aspetto...*).
- **Scrivania a schede**: riepiloghi (da incassare, crediti scaduti, fatturato dell'anno, da pagare ai fornitori), *Da fare*, scorciatoie, post-it, incassi in arrivo, prossimi impegni, fatturato per mese, fatture elettroniche, articoli sotto scorta e ultimi documenti. Con **Personalizza** ogni scheda si sposta trascinandola, si allarga o si stringe, prende un colore o si nasconde; le **scorciatoie** si scelgono fra una trentina di funzioni e i **post-it** si scrivono direttamente sulla scrivania (cinque colori, spunta "fatto").
- **Aspetto personale**: colore di ogni sezione, ordine e visibilità dei pulsanti della barra, finestre che si riaprono dove le si è lasciate (con il pulsante per rimetterle al centro). Scrivania e aspetto sono salvati nell'archivio per ogni utente, quindi seguono l'utente su ogni postazione.
- Barra centrale con le sezioni sempre visibili (HOME, Banco, Clienti, Fornitori, Prodotti, Documenti, Fatture elettr., Pagamenti, Magazzino, Agenda, Analisi, Strumenti, Opzioni, Archivi), ognuna con il suo colore: l'indicatore della sezione aperta scivola da un pulsante all'altro, i menu scendono con una dissolvenza e le schermate entrano con una breve transizione (le animazioni si spengono da Opzioni); elenchi fitti con raggruppamenti, colonne ed esportazione; finestra del documento con schede e pulsanti in basso.
- **Si adatta a ogni dimensione della finestra**, da 800 × 480 punti (portatile con lo zoom di Windows al 150%) agli schermi grandi:
  - la barra delle sezioni passa alle sole icone;
  - le barre dei comandi vanno a capo;
  - le tabelle e le schermate scorrono invece di essere tagliate;
  - le finestre di dialogo non superano mai lo schermo e i loro pulsanti restano in vista;
  - il totale del documento è sempre visibile.

  Un test disegna tutte le schermate, schede e finestre (276 situazioni, aperte con clic veri) a 14 dimensioni e controlla che nulla si sovrapponga, si tagli o resti fuori; un altro apre tutti i menu; un terzo, da lanciare a parte, prova 57 larghezze.
- **Pulsanti d'azione ben visibili**: le azioni di ogni sezione (Includi documenti, Detrai acconti, Etichette, Allegati, Altro, Utilità, le azioni sulle righe selezionate degli elenchi...) sono pulsanti con fondo chiaro e bordo nel colore della sezione, non più solo testo; i menu a tendina hanno la freccia. *Esporta in Excel* in ogni elenco.
- **Scheda laterale di clienti e fornitori**, modificabile direttamente, con *Documenti* e *Pagamenti* collegati e *Nuovo Doc.*
- **Prezzo di acquisto, prezzo netto e margine** riga per riga in preventivi e documenti, con il margine totale in fondo; non compaiono in stampa e le colonne si scelgono da *Colonne...*. **Listino a tendina** nel documento e prezzi netti o ivati.
- **Scheda prodotto** a destra dell'elenco (Prodotto, Caratteristiche, Dim. e peso, Magazzino, Fornitori): prezzo di acquisto, aliquota e prezzi di ogni listino, netti o ivati, con margine e ricarichi rapidi. L'elenco mostra il listino scelto.
- **Preventivi fornitori**, da trasformare in ordine, arrivo merce o fattura di acquisto.
- **Stato degli ordini** clienti e fornitori: da confermare, confermato, parzialmente concluso, concluso, con il collegamento ai documenti che li hanno evasi, data prevista in rosso se in ritardo e commento interno.
- **Più fornitori per articolo**, ciascuno con il proprio codice e prezzo: nei documenti di acquisto si propongono quelli del fornitore scelto.
- **Numero e scadenze già dal salvataggio in bozza**: le Ri.Ba. si possono emettere anche da una fattura non ancora confermata.
- **Incassi e acconti**: un incasso (o pagamento) con data, modalità (contanti, assegno, bonifico, carta, RiBa...), conto e riferimento (numero dell'assegno, CRO...) si ripartisce su una o più fatture dello stesso cliente partendo dalla più vecchia; per ogni fattura si corregge la quota o si scrive quanto resterà da saldare, anche con abbuono. Elenco degli incassi registrati con annullamento della singola registrazione, storico dei pagamenti di ogni scadenza, residuo spostabile a una nuova data; un movimento di prima nota per fattura (vale anche per l'IVA per cassa). Lo stato del pagamento si aggiorna anche dalla fattura aperta (scheda *Pagamento*: *Segna come incassata*, *Registra acconto*, storico), raggiungibile dalla scheda del cliente.
- **Note di credito nello scadenzario**: valgono in negativo (riducono il residuo del cliente, la scrivania e i solleciti) e si **compensano** con le fatture aperte dello stesso cliente o fornitore, senza movimenti di denaro (in prima nota due movimenti sul conto *Compensazioni* che si annullano); in alternativa si registra il rimborso.
- **Menu Pagamenti**: registra incasso o acconto, incassi registrati, tutti, entrate, uscite, da saldare al..., solleciti, RIBA da emettere, bonifici da pagare; *Esporta file per home banking* e *Stampa distinta* sulla voce corrente o su tutte le voci visibili.
- **Aliquote con scissione dei pagamenti** (22sp, 10sp, 5sp, 4sp) proposte da sole per la Pubblica Amministrazione, anche emettendo una bozza scritta prima di segnare il cliente come ente.
- **Autofatture e integrazioni** (TD16-TD29) dal menu Fatture elettr. o direttamente dalla fattura di acquisto, con tipo proposto, estremi della fattura originale e IVA da integrare.

**Copie di sicurezza automatiche** (*Archivi > Copie di sicurezza*)
- Su **hard disk esterno o NAS**, sul **cloud** tramite la cartella di OneDrive, Google Drive o Dropbox, oppure via **WebDAV** (Nextcloud e simili, solo https). Più destinazioni insieme: un guasto a una non ferma le altre.
- Ogni due ore mentre si lavora (intervallo a scelta) e a ogni chiusura, senza fermare il lavoro. Alla chiusura il programma attende la copia e avvisa se una destinazione è ferma da troppi giorni; un avviso resta visibile anche durante il lavoro.
- **Prima di importare** clienti, articoli, documenti o fatture, e prima di variare i prezzi, si salva da sola una copia dell'archivio.
- **Ogni copia è verificata**: istantanea coerente con controllo di integrità, scrittura sotto nome provvisorio, rilettura con impronta SHA-256, solo allora il nome definitivo. Le copie interrotte non vengono mai scambiate per buone.
- Rotazione con copie recenti, giornaliere, settimanali, mensili e annuali, più la più vecchia; si elimina solo dopo aver verificato la nuova. Se i documenti calano bruscamente non si elimina nulla.
- Il disco si riconosce da un file proprio, non dalla lettera di unità: su una chiavetta diversa non si scrive. Le copie già fatte sui dischi vengono ricontrollate a rotazione per scoprire un guasto in tempo.
- Cifratura facoltativa AES-256 con password dell'utente. Senza password le copie cifrate non si recuperano.
- Il **ripristino** crea sempre un archivio nuovo, controllato, e non tocca quello in uso. Si fa anche dalla schermata iniziale (*Ripristina una copia...*), su un computer nuovo o con l'archivio rovinato, partendo dal solo file. Una copia scelta con *Apri* si ripristina invece di lavorarci sopra; un archivio chiuso all'improvviso si apre invece di ripristinarlo, perché l'ultimo lavoro è ancora in un file a parte.
- **Dopo una chiusura improvvisa** l'archivio si controlla prima di aprirlo (non se è in una cartella di rete). Se intanto è stato sostituito con una copia, a mano o da un programma che sincronizza le cartelle, le modifiche in sospeso di quello di prima si mettono da parte: SQLite le scriverebbe nella copia.

**Passaggio da Easyfatt**
- **Importazione diretta dell'archivio** (file `.eft`): azienda, aliquote, pagamenti, agenti, clienti e fornitori, articoli con distinte base, tutti i documenti con righe, spese, cassa previdenziale e ritenute, scadenze con incassi e pagamenti, movimenti di magazzino e spese fuori campo IVA. Le fatture importate restano bloccate perché la fattura elettronica l'ha già trasmessa Easyfatt. Provata sui due archivi dimostrativi distribuiti con Easyfatt: tutti i documenti importati e tutti i totali ricalcolati uguali a quelli di Easyfatt, tranne gli acquisti in reverse charge (l'integrazione IVA va registrata a parte).
- L'archivio si legge **in sola lettura, da una copia**, con il motore Firebird già installato insieme a Easyfatt (a 32 bit), tramite il piccolo lettore `openfatt-easyfatt.exe`. Anche da riga di comando: `openfatt.exe --importa-easyfatt archivio.eft nuovo.gadb`.

**Più utenti e negozi online**
- Utenti con password e **permessi per area** (nessuno, lettura, modifica), registro delle operazioni firmato con l'utente (chi, che cosa, quando, con ricerca ed esportazione), postazioni collegate, documento aperto altrove in sola lettura.
- **Più negozi online** nello stesso archivio: **WooCommerce**, **Shopify**, **PrestaShop** e **Magento / Adobe Commerce**. Gli ordini, dalla data che si sceglie, diventano ordini cliente in bozza (tutte le pagine, mai due volte); su WooCommerce e Shopify si pubblicano anche gli articoli, aggiornando quelli già presenti con lo stesso codice. Quali piattaforme si possono collegare e perché: `docs/richieste-2026-12-14.md`.

## Dove sono i dati

| Cosa | Dove |
|---|---|
| Archivio di un'azienda | un unico file `.gadb` (database SQLite); i nuovi archivi vanno in `Documenti\openFatt`, ma si può aprire o creare un archivio in qualunque cartella, anche di rete |
| Copie di sicurezza automatiche | `Documenti\openFatt\Copie di sicurezza`: una al giorno alla chiusura del programma, si tengono le ultime 15 per archivio |
| Preferenze del programma (archivi recenti, tema) | `%APPDATA%\openFatt\config.json` |
| Documento o vendita non ancora salvati, da riprendere dopo una chiusura improvvisa | `%APPDATA%\openFatt\lavoro in corso`; si toglie da solo quando non serve più |
| Registro degli errori del programma | `%APPDATA%\openFatt\registro\errori.txt`, solo su questo computer |
| Password di PEC, email e negozio online | Gestore credenziali di Windows, **mai** nell'archivio |
| Logo, foto degli articoli, allegati, fatture elettroniche e ricevute | dentro l'archivio `.gadb` |

La variabile d'ambiente `OPENFATT_DATA` sostituisce la cartella `Documenti\openFatt`. Per spostare un archivio basta copiare il file a programma chiuso. In *Opzioni > Dati, utenti e postazioni* si vedono i percorsi in uso.

## Quanti dati regge

Prova di carico ripetibile (`cargo test --release -p openfatt-store --test carico -- --ignored --nocapture`) su un archivio con **100.000 articoli, 20.000 clienti e 30.000 fatture** da 5 righe:

| Operazione | Tempo misurato |
|---|---|
| Elenco completo degli articoli (100.000) | 0,22 s |
| Ricerca mentre si scrive (prime 60) | 0,02 s |
| Lettura di un codice a barre / ricerca per codice | meno di 1 ms |
| Giacenze di tutti gli articoli | 0,29 s |
| Ricerca clienti | 0,01 s |
| Elenco delle fatture (30.000) | 0,06 s |
| Ricerca di fatture per cliente | 0,25 s |
| Apertura di un documento | meno di 1 ms |
| Emissione di una nuova fattura | 0,02 s |
| Scadenzario aperto | 0,06 s |
| Controllo completo dell'archivio | 4,5 s |

Archivio risultante: 381 MB. Misure sul PC di sviluppo (Windows 11), compilazione release, mediana di cinque prove (una sola per il controllo dell'archivio): su computer più lenti i tempi crescono in proporzione. Il programma si apre su questo archivio in 1,7 secondi e a riposo non consuma processore.

Gli elenchi a video si leggono una volta e restano in memoria finché l'archivio non cambia (anche da un'altra postazione); le ricerche mentre si scrive leggono al massimo 60 risultati. Il limite pratico è lo spazio su disco: SQLite gestisce file fino a diversi terabyte.

## Più postazioni in rete

Si mette l'archivio in una cartella condivisa (`\\server\dati` o un'unità di rete) e lo si apre da ogni computer. In rete il programma usa il registro classico di SQLite, compatibile con la condivisione di file, e scritture sincronizzate. Ogni salvataggio controlla la versione del record: nessuna sovrascrittura silenziosa. Chi apre un documento già aperto da un'altra postazione lo vede in sola lettura. Con molte postazioni contemporanee (oltre 5-6) conviene un server con disco veloce e una rete cablata.

**Le postazioni che usano lo stesso archivio vanno aggiornate insieme.** Una versione più recente adegua l'archivio alla prima apertura; una più vecchia non conosce i dati nuovi e, salvando, li perderebbe. Le versioni successive alla 0.1.26 rifiutano di aprire un archivio aggiornato da una versione più recente della loro.

## Installazione e aggiornamento

Il file `openFatt-Setup-<versione>.exe` si scarica dalle [Releases](https://github.com/m1k3-shell/openFatt/releases). Non chiede diritti di amministratore. Il programma non è firmato digitalmente: al primo avvio Windows può mostrare "Windows ha protetto il PC", si prosegue con *Ulteriori informazioni* → *Esegui comunque*.

All'avvio il programma chiede a GitHub qual è l'ultima versione e, se ce n'è una più recente, mostra un avviso. Con **Aggiorna ora** scarica il nuovo installatore, ne controlla la firma digitale (Ed25519), salva una copia dell'archivio, si aggiorna e si riapre: GitHub riceve l'indirizzo di rete del computer, nessun dato dell'archivio. Si disattiva in *Opzioni* → *Dati, utenti e postazioni*.

Per aggiornare basta eseguire il file di una versione più recente con openFatt chiuso. Archivi e impostazioni stanno in `Documenti\openFatt` e `%APPDATA%\openFatt`, fuori dalla cartella del programma: né l'aggiornamento né la disinstallazione li toccano.

L'installatore si crea con `tools\crea-installatore.ps1` (serve anche NSIS 3); la versione è quella indicata in `Cargo.toml`. Ogni versione va firmata: la chiave privata non fa parte del progetto. Chi compila una propria versione deve generare una propria chiave con `openfatt-firma-rilascio genera` e sostituire la chiave pubblica in `app/src/updates.rs`.

## Compilazione e avvio

Serve Rust (stabile) per Windows.

```bash
cargo build --release
```

```bash
target/release/openfatt.exe
```

Il lettore degli archivi Easyfatt è a 32 bit come il motore Firebird di Easyfatt, e va messo accanto a `openfatt.exe`:

```bash
rustup target add i686-pc-windows-msvc
```

```bash
cargo build --release --target i686-pc-windows-msvc -p openfatt-fbread
```

Al primo avvio si crea un archivio vuoto oppure un **archivio dimostrativo** con dati di prova. Da riga di comando: `openfatt.exe --crea-demo prova.gadb`.

## Sicurezza

- **Permessi controllati nell'archivio**: ogni modifica verifica l'area dell'utente collegato (anagrafiche, documenti per tipo, banco, contabilità, magazzino, fattura elettronica, impostazioni), non solo le schermate; «sola lettura» non permette modifiche; gli utenti li gestisce solo un amministratore (un utente normale cambia solo la propria password). **Esci** in basso a destra e blocco automatico dopo un periodo di inattività scelto su ogni PC (predefinito 15 minuti).
- **Archivio condiviso, decisioni sul singolo PC**: nessun valore scritto nell'archivio basta da solo a far partire un programma o a mandare dati fuori. Il collegamento al registratore (configurazione e impronta SHA-256 dell'eseguibile; tutti i driver tranne il manuale) e le cartelle dei report programmati vanno autorizzati su ogni computer; le password salvate di PEC ed email si usano solo verso i server con cui sono state salvate. Il file dei comandi del driver a modelli non può essere un eseguibile né stare nelle cartelle di avvio automatico.
- **PEC**: notifiche SdI e fatture si acquisiscono da sole solo se il gestore PEC certifica che arrivano dallo SdI (`daticert.xml`); le altre restano in `Documenti\openFatt\Da controllare`. Una notifica con un IdentificativoSdI diverso da quello della fattura viene rifiutata.
- **Archivi ricevuti da fuori**: SQLite in modalità difensiva; trigger e viste che non sono del programma, o modificati, vengono tolti all'apertura e segnalati.
- **Accesso utenti**: password con PBKDF2-SHA256 a 600.000 giri e sale casuale (le password più vecchie si aggiornano al primo accesso), stesso messaggio e stesso tempo di risposta per utente inesistente o password sbagliata, attesa crescente dopo tre tentativi sbagliati. Le funzioni di prova che saltano l'accesso esistono solo nelle build compilate con `--features strumenti-prova`.
- **File ricevuti**: gli allegati delle fatture elettroniche e delle email si aprono solo se di tipo innocuo (PDF, immagini, XML, documenti Office senza macro...); i tipi che possono contenere programmi (.exe, .js, .hta, .lnk, .docm...) non vengono aperti e si propone di salvarli per l'antivirus. Ogni file aperto viene segnato come "scaricato da Internet", così Windows e Office lo aprono in modalità protetta. I file si aprono con ShellExecute, senza passare dal prompt dei comandi.
- **Lettura robusta**: fatture, buste .p7m, notifiche SdI (4.000 varianti a ogni prova) e fogli Excel (400) alterati a caso non bloccano il programma; l'XML non risolve entità esterne.
- **Archivio**: tutte le interrogazioni SQL usano parametri (nessuna SQL injection); i CSV esportati neutralizzano le formule nascoste nei nomi arrivati da fuori.
- **Rete**: PEC ed email solo con TLS verificato, copie su WebDAV, negozio online e controllo VIES solo in https, aggiornamenti firmati con Ed25519 e controllati prima dell'installazione.
- **Controllo VIES**: parte solo con un clic e manda al servizio della Commissione europea la partita IVA da controllare e quella della propria azienda, nient'altro.
- **Librerie**: controllate con `cargo audit` (banca dati RustSec) il 28/12/2026: nessuna vulnerabilità nota in quelle che entrano nel programma per Windows. `cargo audit` ne segnala una in `zbus`, che è usata solo su Linux.
- L'archivio `.gadb` non è cifrato: per proteggere i dati del PC usare un account Windows con password e la cifratura del disco (BitLocker); le copie di sicurezza esterne possono essere cifrate (AES-GCM).

## Verifiche

- **624 test automatici** (`cargo test --workspace`), tra cui gli esempi numerici dell'Elenco controlli SdI, la rilettura degli esempi ufficiali FatturaPA e delle notifiche SdI, il percorso completo sull'archivio dimostrativo, il ciclo SdI simulato con le notifiche ufficiali di esempio (scarto, mancata consegna, rifiuto della PA), la riconciliazione da estratti conto sintetici (camt.053, CSV, Excel, HTML), l'importazione degli ZIP del portale, il lavoro ripreso dopo una chiusura improvvisa e tutte le schermate disegnate a 14 dimensioni di finestra.
- **Collaudo completo** (`cargo test -p openfatt collaudo -- --nocapture`): percorre tutte le funzioni (righe speciali, valuta, dichiarazione d'intento, NSO, produzione, distinte bancarie, LIPE, agenti, statistiche, ricorrenti, carte, negozio online, utenti e blocchi, fine anno, conservazione, interscambio, copie di sicurezza) e salva i file prodotti in `target/collaudo` con un rapporto.
- **Confronto fra versioni** (`tools/confronta-versioni.ps1`): 24 archivi scritti dalla versione pubblicata si riaprono con quella nuova, e si elenca ogni conto che cambia: documenti, fatture XML, liquidazioni, scadenze, giacenze, provvigioni. Da fare prima di ogni pubblicazione.
- I file prodotti sono **validi contro gli schemi ufficiali**: fatture elettroniche (`tools/valida-xsd.ps1`, schema VFPR12 1.2.3), bonifici e SDD CBI (`tools/valida-cbi.ps1`), Comunicazione LIPE (`tools/valida-lipe.ps1`).
- Movimenti bancari letti da fogli salvati con Excel in cinque formati (xlsx, xls, xls 95, xlsb, ods).
- Codici a barre riletti con un decodificatore indipendente (ZXing); QR del bonifico riletto dalla stampa con OpenCV (`tools/pdf-in-png.ps1`, `tools/verifica-qr.py`); firme verificate con il validatore di .NET.
- Controllo VIES provato con il servizio di prova ufficiale della Commissione europea e i suoi numeri di prova.
- Interfaccia controllata con catture dello schermo (`tools/screenshot.ps1`) e PDF controllati a vista.

### Cosa non è ancora verificato

- Invio reale allo SdI e lettura di una casella PEC reale; invio email reale.
- Firma con un certificato qualificato (le prove usano un certificato di test autofirmato, `crates/openfatt-sign/tests/data`).
- Registratori telematici reali: i driver Epson e a modelli vanno collaudati sul modello in uso.
- Pistole per codici a barre reali: le letture sono provate simulando la tastiera.
- Caricamento delle distinte in un home banking reale, invio della LIPE all'Agenzia, ordini NSO reali da un intermediario PEPPOL, negozi WooCommerce, Shopify, PrestaShop e Magento reali (i collegamenti sono provati solo con risposte costruite sugli esempi della documentazione).
- Più postazioni su una vera cartella di rete (provato con due connessioni sullo stesso file).
- Importazione da Easyfatt su archivi reali diversi dai due dimostrativi e da versioni di Easyfatt con motore Firebird diverso dal 2.5.
- Stampa dei moduli prestampati su una stampante e un modulo reali (va regolata la correzione dell'allineamento).
- ZIP scaricati davvero dal portale Fatture e Corrispettivi: il formato dei metadati non è pubblicato e si riconosce dai nomi dei campi. Fatture emesse con un altro programma: provate solo con file costruiti per le prove.
- QR del bonifico con l'app di una banca: non tutte le app italiane leggono lo standard europeo.
- Controllo VIES di una partita IVA vera sul servizio reale.
- Scadenze fiscali del 2027: le date vengono dalle regole generali e da fonti pubblicate, non da un calendario ufficiale dell'Agenzia delle Entrate; la legge di bilancio può cambiarne alcune.
- Controllo dell'archivio sull'archivio di un'azienda vera; tema scuro su schede grafiche diverse da quella di sviluppo.
- Riconciliazione con estratti conto di banche reali (provata con file costruiti secondo lo standard ISO 20022 e con tabelle CSV, Excel e HTML inventate), invio con WhatsApp, stampa su una stampante termica reale.
- Copie su un cloud WebDAV reale (provate con un server di prova che simula guasti) e caricamento effettivo da parte di OneDrive, Google Drive o Dropbox.
- Caricamento dei file delle distinte in un portale bancario reale (InBank o altri): i file seguono gli standard CBI ma non sono stati provati con una banca.

## Struttura

```
crates/openfatt-core       modello dati, codici FatturaPA, controlli P.IVA/CF/IBAN, motore di calcolo, IVA, interessi di mora, calendario, ricerca
crates/openfatt-fatturapa  FatturaPA: costruzione, XML, lettura, controlli SdI, notifiche, .p7m
crates/openfatt-store      archivio SQLite: documenti, magazzino, scadenze, IVA, agenti, utenti, statistiche, previsione, cestino e cronologia, controllo dell'archivio...
crates/openfatt-pec        PEC (SMTP/IMAP) ed email ordinaria
crates/openfatt-sign       firma digitale CAdES-BES (API di Windows)
crates/openfatt-bank       Ri.Ba. CBI, SDD e bonifici SEPA in XML CBI, estratti conto della banca, contenuto del QR per i bonifici
crates/openfatt-pos        registratori telematici (INI, Epson XML, comandi a modelli, simulatore)
crates/openfatt-pdf        stampe PDF, estratto conto, etichette, codici a barre e QR
crates/openfatt-interop    Easyfatt-XML, CSV, Excel, Metel, ordini NSO, WooCommerce/Shopify/PrestaShop/Magento
crates/openfatt-backup     copie di sicurezza verificate: disco, cartella cloud, WebDAV
crates/openfatt-fbread     lettura in sola lettura degli archivi Firebird (lettore openfatt-easyfatt, 32 bit)
app/                       applicazione desktop (egui)
specs/                     schemi XSD ufficiali ed esempi (vedi specs/README.md)
tools/                     validatori XSD, catture dello schermo, controllo dei PDF e del QR, confronto fra versioni
```

## Origine del progetto e limiti legali

openFatt è una **reimplementazione indipendente** («stanza pulita») delle funzioni tipiche di un gestionale commerciale italiano. Fonti usate:

| Fonte | Uso |
|---|---|
| Specifiche pubbliche dell'Agenzia delle Entrate (FatturaPA, SdI, LIPE, servizi massivi del portale) e del MEF (NSO) | formati, regole di calcolo e controlli |
| Standard CBI, SEPA, EPC069-12 (QR dei bonifici), Metel, UBL/PEPPOL, API pubbliche WooCommerce, Shopify, PrestaShop e Magento, servizio VIES della Commissione europea | file e collegamenti |
| Formato pubblico Easyfatt-XML | importazione ed esportazione (interoperabilità) |
| Interfaccia pubblica di Firebird e struttura dell'archivio letta dal catalogo del database | importazione dei propri dati da Easyfatt (interoperabilità, art. 64-quater L. 633/1941) |
| Modello e istruzioni ufficiali IVA 2026 dell'Agenzia delle Entrate | prospetto della dichiarazione annuale |
| Manuale pubblico e uso della versione di prova di un programma commerciale | solo l'elenco delle funzioni da offrire |

Non sono stati usati codice, codice decompilato, risorse grafiche, testi o marchi di software commerciali. I protocolli proprietari non pubblicati dei registratori non sono stati ricostruiti: il driver «a modelli» va configurato con il manuale del produttore.

*Danea*, *Easyfatt* e gli altri nomi citati sono marchi dei rispettivi titolari; sono nominati solo per indicare la compatibilità dei formati. openFatt non è collegato a Danea Soft né a TeamSystem.

## Componenti di terzi

- Carattere **Geist** (SIL Open Font License 1.1, `app/assets/fonts/OFL-Geist.txt`); icone **Phosphor** (MIT) tramite `egui-phosphor`.
- Il motore **Firebird** (licenza IPL/IDPL) non è incluso: il lettore usa quello installato con Easyfatt.
- Schemi XSD CBI come pubblicati nel progetto OCA/l10n-italy (AGPL-3.0); schemi ed esempi dell'Agenzia delle Entrate (documenti pubblici).
- Librerie Rust elencate nei `Cargo.toml`, con le rispettive licenze.

## Licenza

GNU Affero General Public License v3.0 o successiva (`LICENSE`). Chi distribuisce il programma modificato, anche come servizio in rete, deve renderne disponibile il codice sorgente.
