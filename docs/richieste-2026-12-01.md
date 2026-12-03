# Richieste del 01/12/2026: flusso documentale e carico di magazzino

Segnalazioni dei clienti sulla 0.1.14, più la richiesta di rendere ben visibili i pulsanti funzionali di ogni sezione. Le modifiche portano il programma alla **0.1.17**.

Ogni voce ha uno di questi stati:
- **già presente**: c'era già prima di queste richieste;
- **completato**: c'era in parte, ora è finito;
- **nuovo**: fatto da zero;
- **corretto**: era un difetto, ora è risolto.

## 1. «Includi documento» (preventivi e acconti)

| Voce | Stato | Cosa c'è |
|---|---|---|
| Mostrare solo i documenti in sospeso del cliente | nuovo | La finestra **Includi documenti** elenca solo i documenti del cliente (o fornitore) del documento aperto che hanno ancora righe da riprendere: <br>• preventivi, ordini, DDT e arrivi, anche evasi in parte, con il numero di righe residue; <br>• per le fatture, anche gli acconti ancora da detrarre. <br>Esclusi: documenti di altri soggetti, annullati, già ripresi, ordini chiusi a mano, DDT non ancora emessi o in conto visione, riparazione, reso. Si possono spuntare più documenti insieme. *Cerca in tutti i documenti...* resta per copiare righe da qualunque documento dell'archivio. |
| Pulsante visibile con contatore | nuovo | Il pulsante diventa **Includi documenti (2)** e prende il colore pieno della sezione quando ci sono documenti da includere. Senza cliente è disattivato e lo spiega. Compare solo dove serve: fatture, DDT, ordini, arrivi e fatture d'acquisto, non nei preventivi. |
| Acconto dal preventivo con il riferimento | nuovo | Nel preventivo (o nell'ordine) **Fattura d'acconto...** chiede la percentuale o l'importo e crea la fattura d'acconto con la riga «Acconto su preventivo n. 84 del 15/11/2026», non più la descrizione delle righe. <br>Se il preventivo ha più aliquote l'acconto si divide in proporzione e la somma torna esatta. Ritenuta, cassa, pagamento e agente sono quelli del preventivo. |
| Fattura di saldo: acconti e preventivo proposti | nuovo | Tre strade, che arrivano allo stesso risultato: <br>• **dal preventivo** → *Fattura*: si riprende il lavoro e gli acconti emessi su quel preventivo si detraggono da soli; <br>• **dalla fattura d'acconto** → *Fattura di saldo*: si detrae l'acconto e si riprende il lavoro del preventivo ancora da fatturare, con gli altri suoi acconti; <br>• **in una fattura già aperta** → *Includi documenti*: preventivo e acconti sono proposti, e scegliendo il preventivo i suoi acconti si detraggono. <br>Il messaggio dice quali acconti sono stati detratti. |
| Righe incluse collegate al documento di origine | corretto | Prima «Includi doc.» copiava le righe senza collegarle. Così includere un DDT in una fattura **scaricava il magazzino una seconda volta**, il DDT restava «da fatturare» e la fattura non riportava i DatiDDT. Ora le righe restano collegate, come nella trasformazione: <br>• il documento di origine risulta evaso; <br>• la merce non si scarica due volte; <br>• una fattura fatta di soli DDT diventa differita (TD24). <br>Lo stesso vale per *Cerca in tutti i documenti...* quando il documento scelto si può evadere. |

## 2. Carico di magazzino dal DDT del fornitore

| Voce | Stato | Cosa c'è |
|---|---|---|
| Caricare la merce quando arriva, senza aspettare la fattura | già presente, ora più visibile | L'**Arrivo merce** carica il magazzino all'emissione, e la fattura d'acquisto creata dagli arrivi non carica di nuovo. Ora si trova meglio: <br>• nell'ordine e nel preventivo del fornitore c'è il pulsante **Arrivo merce**, in evidenza, che crea l'arrivo con le quantità ancora da ricevere; <br>• nell'arrivo il campo del numero si chiama **N. DDT fornitore**. <br>I preventivi e gli ordini dei clienti non muovono il magazzino in entrata, quindi non c'è un «carico da preventivo cliente». |
| La fattura elettronica del fornitore non ricarica la merce già entrata | corretto | Era il motivo concreto per aspettare la fattura: registrando la fattura elettronica arrivata via PEC, il programma **caricava di nuovo** gli articoli già entrati con l'arrivo merce, e la giacenza raddoppiava. Ora: <br>• se la fattura cita il DDT (DatiDDT, obbligatori nelle fatture differite), le sue righe si collegano all'arrivo con lo stesso numero di DDT, la stessa data (±15 giorni) e lo stesso articolo, e la merce non si carica una seconda volta. Il numero si riconosce anche scritto in modo diverso («DDT 77», «N. 0077», «77»); <br>• se con quel DDT era arrivata solo una parte (es. 60 arrivati, 100 fatturati), la parte arrivata si collega all'arrivo e la differenza carica il magazzino. Gli importi restano quelli della fattura del fornitore; <br>• una nota interna sulla fattura dice a quale arrivo è stata collegata; <br>• se la fattura non cita i DDT ma ci sono arrivi aperti dello stesso fornitore, il programma non tira a indovinare: carica e avvisa nella nota interna; <br>• se la stessa fattura del fornitore risulta già registrata a mano, la nota avvisa del possibile doppione. |

## 3. Pulsanti funzionali ben visibili

| Voce | Stato | Cosa c'è |
|---|---|---|
| Pulsanti d'azione di ogni sezione | completato | Le azioni secondarie erano solo testo, visibile come pulsante solo passandoci sopra con il mouse. Ora sono **pulsanti con fondo chiaro e bordo nel colore della sezione**, in tutto il programma: <br>• le azioni del documento (Stampa, Allegati, Rit. acconto, Detrai acconti, Storna, trasformazioni); <br>• le azioni sulle righe selezionate degli elenchi; <br>• le barre degli strumenti. <br>I menu a tendina (Etichette, Concludi ordine, Altro, Utilità, Colonne) hanno lo stesso aspetto e la freccia. Negli elenchi *Excel* diventa **Esporta in Excel**. L'azione principale di ogni schermata (Nuova fattura, Emetti) resta piena. |

## Verifiche

**Test automatici**: 282, tutti superati. I nuovi provano:
- elenco dei sospesi: esclusi altri clienti, documenti annullati, conclusi, già ripresi e DDT non emessi; ordine evaso in parte segnalato;
- un DDT incluso in fattura e poi emesso scarica il magazzino una sola volta, e la fattura riporta i DatiDDT;
- acconto del 30% su un preventivo a due aliquote (300 + 150 di imponibile, 81 di IVA);
- saldo nei tre percorsi, sempre a 1.050 di imponibile;
- fattura elettronica del fornitore con DatiDDT dopo l'arrivo: giacenza invariata; senza DatiDDT: carico e avviso;
- arrivo parziale (60 arrivati, 100 fatturati, DDT scritto «DDT 77» e «0077»): giacenza finale 100, imponibile invariato;
- preventivo a prezzi IVA compresa incluso in una fattura a prezzi netti: stesso imponibile; documento in altra valuta rifiutato.

**Prova di carico**: con 1.500 DDT già fatturati dello stesso cliente, i documenti in sospeso si calcolano in circa 40 millisecondi. Il contatore si ricalcola solo quando l'archivio cambia.

**Collaudo completo** superato, con acconto e saldo. Tutte le 11 fatture elettroniche prodotte, compresi l'acconto TD02 e il saldo con DatiFattureCollegate, sono valide contro lo schema FatturaPA 1.2.3.

**Catture dello schermo** controllate a vista:
- barra del documento con «Includi documenti (1)» in evidenza;
- finestra Includi documenti con il solo DDT ancora da fatturare;
- barra del preventivo con «Fattura d'acconto...»;
- finestra della fattura d'acconto, con l'anteprima dell'importo;
- fattura d'acquisto con i pulsanti nel colore della sezione;
- barre dell'elenco fatture, del banco, della prima nota, del magazzino e dell'IVA.

**Non verificato a vista**: il pulsante «Arrivo merce» sull'ordine fornitore, perché l'archivio dimostrativo non ha ordini fornitori aperti. Il percorso ordine → arrivo → carico è coperto dai test.

## Correzioni dopo la prova sul PC (0.1.18)

Provando la 0.1.17 sul PC dopo l'aggiornamento automatico sono emerse due cose, ora sistemate:
- **Acconto lungo la catena dei documenti**: se il preventivo aveva l'acconto e poi diventava ordine e DDT, la fattura fatta dal DDT non detraeva l'acconto da sola (lo proponeva solo fra i documenti da includere). Ora il programma risale la catena delle righe collegate (fattura ← DDT ← ordine ← preventivo) e detrae gli acconti emessi su qualunque documento di partenza, sia trasformando sia con *Includi documenti*.
- **Pulsanti sulle barre chiare**: nella barra delle righe selezionate degli elenchi i pulsanti si distinguevano poco dallo sfondo. Ora hanno il fondo bianco e un bordo più deciso nel colore della sezione, in tutto il programma.

Test automatici: 283. Collaudo e validazione XSD superati.

## Preventivo, acconto e saldo come li usa il cliente; link Ko-fi (0.1.19)

Nota del cliente: preventivo «maglia» da € 20, fattura d'acconto da € 5, poi fattura di saldo (una fattura normale) che riprende il preventivo e detrae l'acconto.

| Voce | Stato | Cosa c'è |
|---|---|---|
| *Includi documenti* nella fattura d'acconto | completato | Prima, creando la fattura d'acconto da *Nuovo* o da Opzioni, il pulsante spariva. Ora c'è: propone i preventivi e gli ordini del cliente; si sceglie quello su cui è l'acconto e si scrive l'importo (in euro o in percentuale). La riga diventa «Acconto su preventivo n. … del …», divisa per aliquota IVA come nel preventivo. |
| Saldo con preventivo e acconto | completato | Nella fattura di saldo *Includi documenti* mostra **sia il preventivo sia la fattura d'acconto**; accanto all'acconto c'è scritto su quale preventivo è stato fatto e quanto resta da detrarre. Includendo il preventivo il documento riporta: <br>• «Rif. Preventivo n. … del …»; <br>• le righe del preventivo (maglia € 20); <br>• «Acconto rif. fattura n. … del …» a −€ 5 con la stessa IVA. <br>Il totale netto è già 15 + IVA, e poi si aggiungono le altre righe. |
| Solo l'acconto selezionato | completato | Se si seleziona soltanto la fattura d'acconto, compare un messaggio di errore: è un acconto sul preventivo, quindi va selezionato il preventivo, che porta con sé l'acconto. Selezionando entrambi, l'acconto si detrae una volta sola. |
| Link Ko-fi nel programma | completato | «♥ Sostieni openFatt» in fondo a destra nella barra di stato, un pulsante uguale in Opzioni e un link nella schermata di benvenuto. Aprono https://ko-fi.com/P4P02BM5IS nel browser. |

**Verifiche**:
- 284 test automatici, tutti superati. Il nuovo test rifà il percorso del cliente: preventivo 20, acconto 5, solo acconto → errore, saldo a 15 di imponibile e 3,30 di IVA, preventivo con acconto → stesso risultato.
- Collaudo completo superato e 11 fatture elettroniche valide contro lo schema.
- Catture controllate a vista: *Includi documenti* nella fattura d'acconto (preventivo da € 24,40 e campo per l'importo); *Includi documenti* nel saldo (DDT, preventivo e acconto con «da detrarre: € 5,00»); barra di stato con «Sostieni openFatt».

## Note fissate

Richiesta: fissare una nota a un fornitore, cliente, articolo o documento. La nota deve comparire ben visibile ogni volta che lo si apre, con la scelta fra «Ok, visionato» e «Continua segnalazione».

| Voce | Stato | Cosa c'è |
|---|---|---|
| Scrivere la nota | completato | C'è un pulsante **Nota fissata** accanto ad *Allegati* nella scheda di clienti e fornitori, degli articoli e nella barra di ogni documento. Quando ci sono note attive il pulsante diventa giallo e mostra quante sono. Nella finestra si scrive la nota e la si può correggere, riattivare o eliminare. Le note già viste restano in grigio, con chi le ha viste e quando. |
| L'avviso | completato | Al centro dello schermo compare un foglietto giallo con il fondo scurito, che porta il nome della cosa e il testo di ogni nota attiva. Ogni nota ha i suoi due pulsanti. Finché non si risponde, il resto del programma non riceve clic. <br>• **Ok, visionato**: la nota non compare più, per nessun utente, ma resta nell'elenco. <br>• **Continua segnalazione**: l'avviso si chiude e la nota ricompare la volta dopo. |
| Quando compare | completato | L'avviso compare: <br>• cliccando su un cliente o fornitore nell'elenco, anche se è già selezionato; <br>• tornando all'elenco da un'altra schermata; <br>• aprendolo dalla ricerca generale; <br>• allo stesso modo per gli articoli; <br>• aprendo un documento; <br>• scegliendo quel cliente in un documento o al banco; <br>• quando quell'articolo entra nelle righe di un documento (da *Prodotti* o con il codice a barre) o nello scontrino del banco. Qui compare una volta per documento o vendita. <br>Non ricompare quando la scheda si ricarica da sola dopo un salvataggio. |
| Archivio | completato | Le note stanno in una tabella propria, quindi si possono aggiungere anche ai documenti già emessi. Eliminando un soggetto, un articolo o un documento si eliminano anche le sue note. Il nuovo archivio di inizio anno tiene quelle di soggetti e articoli. |

**Verifiche**:
- 287 test automatici, tutti superati. I nuovi provano tre cose: <br>• nell'archivio la nota resta attiva finché non è visionata, si riattiva, si corregge e sparisce con il soggetto o il documento eliminato, senza mescolarsi fra cose diverse con lo stesso numero; <br>• sull'interfaccia, premendo davvero i pulsanti, «Ok, visionato» spegne la nota e «Continua segnalazione» la lascia attiva e la fa ricomparire; <br>• nella finestra delle note si scrive una nota, la si fissa, la si segna come visionata e la si riattiva.
- Il test sull'interfaccia ha trovato un difetto, ora corretto: il suggerimento che compariva passando sopra i pulsanti dell'avviso prendeva il clic.
- Collaudo completo superato.
- Catture controllate a vista: avviso con due note sul cliente, avviso sull'articolo e sul documento, finestra delle note con una nota attiva e una visionata, pulsanti nelle barre.

## Grafica della vendita al banco

Richiesta: migliorare l'aspetto della vendita al banco, prendendo spunto (senza copiarla) dalla schermata di un altro programma con categorie, tasselli degli articoli, visore e tastierino.

| Voce | Stato | Cosa c'è |
|---|---|---|
| Catalogo a tasselli | completato | A sinistra l'elenco delle categorie («Tutti» e una per categoria, con un filo colorato e il numero di articoli). Al centro un tassello per articolo con codice, prezzo IVA compresa ben in vista, descrizione su tre righe e una banda del colore della categoria. Un tocco aggiunge l'articolo, un altro tocco aggiunge un pezzo. |
| Codice e ricerca nello stesso campo | completato | Il campo in alto legge il codice a barre (anche «3*codice» e le etichette delle bilance) e, mentre si scrive, filtra i tasselli. Con Invio si aggiunge il codice letto oppure l'unico articolo trovato. |
| Display e scontrino | completato | A destra un visore scuro con il totale grande, righe e pezzi, imponibile e IVA per aliquota. Sotto c'è lo scontrino: una riga per articolo con importo, quantità × prezzo, sconto e variante o lotto. Toccando una riga si apre il riquadro per cambiarne descrizione, quantità (− / +), prezzo, sconto, IVA e variante, o per toglierla. |
| Pagamento | completato | Due pulsanti grandi, *Contanti esatti* e *Carta / bancomat*; le banconote da 5 a 100 € si sommano ai contanti ricevuti. Resto o importo mancante sono scritti in grande. Cliente sempre a vista; carta o buono, lotteria, codice fiscale e reso stanno in una sezione che si apre. *Chiudi vendita* (F12) è largo quanto il conto e mostra l'importo. |
| Tastierino a video | completato | Pulsante *Tastierino* per gli schermi touch: si battono le cifre e poi si sceglie dove vanno (quantità, prezzo o sconto della riga scelta, oppure contanti ricevuti), con *Cancella* e *Togli riga*. |
| Schede del banco | corretto | Le schede *Cassa*, *Vendite* e *Corrispettivi* e il nome del registratore finivano fuori dalla finestra, a destra della barra del titolo. Ora stanno dentro la barra. |

**Verifiche**:
- 288 test automatici, tutti superati. Il nuovo test disegna la cassa senza finestra e controlla che nulla esca dallo schermo. Poi preme davvero: un tassello due volte (2 pezzi), 3 e *Quantità* sul tastierino, la banconota da 50 € (resto 26,21) e *Chiudi vendita*, e verifica che la vendita sia registrata e lo scontrino torni vuoto. Controlla anche che la banconota non azzeri l'importo elettronico già scritto (pagamenti misti) e che una maglia con varianti, toccata nel catalogo, si possa chiudere solo dopo aver scelto la variante.
- Un codice di sole cifre che non corrisponde a nessun articolo (lettura del lettore) dà «non trovato», come prima: la ricerca per somiglianza vale solo per il testo scritto a mano. *Svuota* non interrompe più l'invio al registratore della vendita appena chiusa.
- Il test ha trovato un difetto, ora corretto: la riga della descrizione nel riquadro della riga era più larga dello spazio disponibile e tagliava il bordo destro del conto.
- Catture controllate a vista: cassa con tre righe, riga scelta e tastierino; schede *Vendite* e *Corrispettivi*.

## Analisi di sicurezza

Richiesta: analizzare il programma come farebbe un attaccante, trovare tutte le falle possibili, scrivere un report su cosa migliorare e implementare le difese per tutelare i clienti.

Il report completo è in [sicurezza-2026-12-01.md](sicurezza-2026-12-01.md): undici punti deboli, nove corretti e due raccomandazioni.

| ID | Gravità | Punto debole | Stato |
|---|---|---|---|
| A1 | Critica | Programma del registratore indicato nell'archivio eseguito da ogni cassa | corretto: autorizzazione su ogni PC |
| A2 | Alta | «Sola lettura» non rispettata; chi vede le Impostazioni si crea un amministratore | corretto: permessi controllati nell'archivio |
| A3 | Alta | Documenti nuovi senza controllo dei permessi | corretto |
| A4 | Alta | Password PEC ed email dirottabili cambiando il server nell'archivio | corretto: password legata al server |
| A5 | Alta | Notifiche SdI e fatture accettate da qualunque mittente PEC | corretto: solo dallo SdI certificato, il resto da controllare |
| A6 | Media | Report programmati verso una cartella esterna | corretto: cartelle autorizzate su ogni PC |
| A7 | Media | Nessun blocco né «Esci» | corretto |
| A8 | Media | Archivio con trigger nascosti | corretto |
| A9 | Bassa | Copia cifrata che blocca il ripristino | corretto |
| A10 | Bassa | Registro delle operazioni modificabile | raccomandazione |
| A11 | Bassa | Chiave degli aggiornamenti non protetta | raccomandazione |

**Verifiche**: 299 test automatici, tutti superati, collaudo compreso. Undici test nuovi rifanno gli attacchi e controllano che falliscano.

## Scritte sovrapposte nelle Impostazioni

Segnalazione di un cliente: nelle Impostazioni le ultime schede (*Registratore di cassa*, *Vettori*, *Dati, utenti e postazioni*) finivano sotto «Animazioni» e «Aspetto...» e non si leggevano.

| Voce | Stato | Cosa c'è |
|---|---|---|
| Impostazioni | corretto | «Animazioni», «Aspetto...» e «Sostieni openFatt» sono passati nella barra del titolo: la riga delle schede contiene solo le schede e va a capo se serve. Il difetto compariva intorno ai 1600 punti di larghezza, quando le schede riempivano quasi tutta la riga. |
| Barre del titolo | corretto | Stesso difetto in *Clienti*, *Fornitori*, *Prodotti* e *IVA* fino a 1366 punti, una larghezza comune nei portatili: i pulsanti coprivano titolo e numero di voci. Ora, se titolo e pulsanti non stanno sulla stessa riga, i pulsanti scendono sulla riga sotto. |
| Elenchi dei documenti | corretto | I filtri rapidi (*Tutti*, *Da incassare*, *Bozze*...) finivano sotto *Esporta in Excel*, *Raggruppa* e *Colonne*. Stessa soluzione. |
| Banco | corretto | A finestra stretta il campo del codice copriva *Voce libera* e *Svuota*: ora prende lo spazio che lasciano i pulsanti, e il suggerimento si accorcia. |
| Agenda | corretto | Gli impegni con nomi lunghi uscivano dalla colonna: ora vanno a capo. |

**Verifiche**: i test disegnano senza finestra le Impostazioni e tutte le schermate principali a 7 larghezze, da 1024 a 1920 punti, e controllano che nella parte alta nessuna scritta ne copra un'altra. Per controllare il test stesso: rimettendo per un momento la vecchia barra del titolo, segnala 49 sovrapposizioni.

## Adattamento a qualsiasi dimensione della finestra

Richiesta: il programma deve adattarsi a qualsiasi dimensione dello schermo, senza sovrapposizioni.

**Verifica**. Un test disegna l'intero programma, senza finestra, in 127 situazioni:
- tutte le schermate con tutte le loro schede;
- il documento aperto in modifica, per sette tipi e sette schede;
- le finestre che si aprono sopra (incasso, includi documenti, fatturazione differita, aspetto, accesso, password PEC, note fissate, messaggi, ricerca, avviso di nuova versione).

Ogni situazione è provata a 11 dimensioni, da 800 × 480 (un portatile 1366 × 768 con lo zoom di Windows al 150%) a 2560 × 1300. Il test controlla tre cose:
- nessun contenuto deve uscire dalla finestra;
- nessuna scritta deve coprirne un'altra;
- dai 1280 punti di larghezza nessuna schermata deve scorrere in orizzontale, e dai 1000 di altezza nessuna in verticale.

Il test gira con tutti gli altri a ogni `cargo test`.

| Voce | Cosa c'è |
|---|---|
| Barra delle sezioni | Era larga 1170 punti fissi e già a 1024 veniva tagliata. Ora, se con i nomi non entra, mostra solo le icone e il nome compare passandoci sopra. |
| Ricerca e barra di stato | La ricerca si accorcia senza coprire le icone. La barra di stato toglie, nell'ordine, percorso, testi di PEC e copie e versione: restano visibili nei suggerimenti. |
| Avvisi in alto | Copie di sicurezza e nuova versione: il testo va a capo e i pulsanti scendono sotto. |
| Schermate | Ogni schermata, se non entra, scorre invece di essere tagliata. Lo spazio disponibile resta quello visibile, quindi gli elenchi lo riempiono come prima. |
| Tabelle | Con molte colonne scorre la sola tabella, come in un foglio di calcolo, e titolo e filtri restano fermi. L'altezza si misura da sola, perché prima tutti gli elenchi sconfinavano di 34 punti. |
| Barre di filtri e comandi | Nella barra del titolo di ogni schermata e in altre 26 barre, i comandi a destra (Esporta, Raggruppa, Colonne, Filtri, Salva/Emetti/Chiudi del documento...) scendono sulla riga sotto quando non c'è spazio, e se serve vanno a capo. |
| Finestre | Tutte le 74 finestre non superano mai lo schermo. Su schermi bassi o stretti il contenuto scorre al loro interno, così i pulsanti in fondo restano raggiungibili. |
| Banco | Il riquadro del pagamento scorre a finestra bassa, mentre «Chiudi vendita» resta sempre visibile. |
| Casi singoli | Dichiarazione IVA annuale: righi che vanno a capo. Schede della Home in modalità personalizza. Pannelli di clienti, fornitori e articoli che non si allargano più oltre la loro misura. |
| Finestra del programma | Dimensione minima 800 × 480, prima 1000 × 640. All'avvio, se la finestra è più grande dello schermo, su uno schermo piccolo si apre a tutto schermo; altrimenti si ridimensiona e si centra. |

**Verifiche**:
- 302 test automatici, tutti superati.
- Catture a dimensione normale di Home, Fatture e Banco con tastierino. Nel Banco però il bordo sinistro e quello destro del pagamento erano tagliati: corretti dopo la 0.1.23, vedi sotto.
- Le dimensioni piccole sono verificate dal test; lo strumento delle catture non sa ridurre la finestra.

## Avviso sulle posizioni aperte del cliente

Richiesta: facendo un nuovo preventivo o documento, il programma deve avvisare se il cliente ha posizioni aperte (insoluti e simili), in tempo prima di inviare merce.

| Situazione del cliente | Come avvisa |
|---|---|
| Cliente bloccato, RiBa o SDD insoluti, scadenze non pagate, fido superato | finestra all'apertura del documento, con l'elenco delle scadenze, e fascia rossa sotto il nome |
| Importi in banca in attesa di esito, da incassare non ancora scaduti, DDT da fatturare, note di credito aperte | solo fascia grigia sotto il nome |
| Nessuna posizione aperta | niente |

- L'avviso guarda il documento, non la scelta del cliente: vale anche per i documenti creati dalla scheda cliente, duplicati o ricavati da un altro documento.
- La finestra si apre una volta per bozza. Se c'è una nota fissata, aspetta che sia letta.
- **Emetti** chiede conferma quando il documento fa uscire merce verso un cliente con arretrati, se l'avviso non è già stato letto in quel documento. Lo stesso dall'elenco, emettendo più bozze insieme.
- Al **Banco** compare la sola fascia, quando c'è qualcosa di urgente.
- Le note di credito aperte si tolgono dagli arretrati. Non avvisano le note di credito, le autofatture e gli acquisti.
- Non chiedono conferma la fatturazione differita (la merce è già partita) e i documenti ricorrenti.

**Difetti corretti lavorando a questa funzione**, presenti nella 0.1.23:
- tutto il programma sfarfallava con la finestra larga circa 1310-1336 punti; *Clienti*, *Fornitori* e *Prodotti* anche ad altre larghezze;
- Banco: bordo sinistro e bordo destro del pagamento tagliati; a 800 punti con il tastierino non c'era posto per gli articoli;
- Magazzino: le due tabelle si scambiavano le larghezze delle colonne;
- Statistiche: importi dell'asse del grafico tagliati;
- scheda del cliente: campo del numero civico tagliato a destra.

**Verifiche**: 307 test automatici, tutti superati. Il test delle dimensioni ora controlla anche le scritte tagliate a sinistra, i pulsanti e i campi tagliati a destra (dai 1280 punti di larghezza, alla cassa sempre: sotto, le altre schermate scorrono) e che la schermata stia ferma; una versione più lunga prova 57 larghezze, da 800 a 1920 punti.
