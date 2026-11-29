# Richieste del 29/11/2026: analisi voce per voce

Il riepilogo del cliente parte dalla v0.1.12. Il repository era già alla **v0.1.13**, che aveva aggiunto gli avvisi nella barra di stato e il menu HOME. Queste modifiche portano il programma alla **v0.1.14**.

Molte voci erano già state esaminate nell'[analisi del 28/11](richieste-2026-11-28.md). Per ognuna si indica se è cambiato qualcosa.

Gli stati sono gli stessi della volta scorsa:
- **già presente**: c'era già prima di queste richieste;
- **completato**: c'era in parte, ora è finito;
- **nuovo**: fatto da zero;
- **parziale**: fatta la parte sicura, il resto va verificato con il commercialista;
- **fuori portata**: non si può fare da qui senza contratti, account, apparecchi o un file di esempio; il motivo è indicato.

## Fonti usate

- **FAQ AdE n. 62 e n. 85 del 19/7/2019**: autofattura per gli acquisti da agricoltori esonerati. Va emessa come TD01, con l'agricoltore come cedente e SoggettoEmittente «CC», e con le percentuali di compensazione come aliquote.
- **Ris. AdE 42/E/2019** e banca dati dei codici tributo dell'Agenzia: codici 2521-2524 per il bollo sulle fatture elettroniche, uno per trimestre.
- **Art. 6 DM 17/06/2014**, con la soglia di 5.000 € del **DL 73/2022** per le fatture dal 2023:
  - scadenze del bollo: 31/5, 30/9, 30/11 e ultimo giorno di febbraio;
  - il primo trimestre fino a 5.000 € si versa con il secondo;
  - primo e secondo trimestre insieme fino a 5.000 € si versano con il terzo.
- **Art. 25 DL 66/2014**: CIG nelle fatture alla PA. Forma del CIG e del CUP secondo ANAC e CIPE.
- **Art. 36 DL 41/1995**: regime del margine con il metodo analitico.
- **GS1 General Specifications**: identificatori di applicazione dei codici GS1-128 e prefissi 20-29 per i codici interni del punto vendita.

## P0: collaudo reale

| Voce | Stato | Cosa c'è |
|---|---|---|
| Invio e ricezione SdI/PEC, firma qualificata, flussi bancari, registratori fisici, e-commerce, rete e desktop remoto | fuori portata | Come il 28/11: servono casella PEC, certificato qualificato, conto in banca, registratore, negozio e rete reali. Restano le **prove virtuali**: ciclo SdI con le notifiche ufficiali, camt.053 sintetici, XML validati con lo schema, simulatore del registratore. |
| Migrazione degli archivi storici e disaster recovery | già presente | Importazione Easyfatt, copie verificate, ripristino, «Trasferisci su un altro computer». Manca la prova su archivi veri del cliente. |
| **Invio massivo al commercialista: flussi XML e ZIP** | nuovo | Da *Prima nota > Per lo studio...* si prepara uno ZIP del periodo con: <br>• fatture **emesse** già valide per lo SdI, con le ricevute (consegnate, messe a disposizione, accettate o rifiutate dalla PA, decorrenza termini). Ognuna va nel periodo in cui diventa valida, cioè la più tarda fra la data del documento e il primo esito: una fattura del 30/11 consegnata il 2/12 va con dicembre, una sola volta, in qualunque giorno si prepari il pacchetto; <br>• fatture **ricevute** arrivate nel periodo, anche con data precedente, così non se ne perde nessuna fra un invio e l'altro; <br>• file originali, anche `.p7m`; <br>• `elenco.csv` con le impronte SHA-256, prima nota e registri IVA in CSV. <br>Le emesse ancora senza esito restano fuori, sono elencate in `LEGGIMI.txt` ed entrano da sole nel pacchetto del periodo in cui arriva l'esito. *Invia allo studio...* prepara l'email con lo ZIP allegato, all'indirizzo dello studio indicato nel piano dei conti, e la fa rivedere prima dell'invio. Lo ZIP si può anche preparare da solo, ogni settimana o ogni mese, come **report programmato**. |
| Invio al commercialista: connettori dedicati | fuori portata | Ogni programma per commercialisti ha un tracciato o un'API proprietaria, che serve con un contratto. Lo ZIP e i CSV si importano come i file del cassetto fiscale. |

Nel preparare lo ZIP è emerso un **difetto già esistente**: nel pacchetto di conservazione le fatture ricevute firmate finivano con il nome `.p7m` ma senza la firma, cioè con il solo XML estratto. Ora vi entra la busta originale.

## P1: fiscalità e contabilità

| Voce | Stato | Cosa c'è |
|---|---|---|
| Regime del margine | parziale | Il 28/11 era indicato come «già presente», ma c'erano solo il codice N5 e la dicitura dell'art. 36. **Nuovo**: scheda *IVA > Regime del margine* con il prospetto del periodo calcolato con il metodo analitico. <br>• Il margine è il prezzo di vendita meno il prezzo di acquisto, riga per riga, sulle righe con natura N5. <br>• L'imposta si calcola per scorporo, con l'aliquota del bene. <br>• Le vendite sotto costo non riducono gli altri margini; le note di credito sì. <br>• Si segnalano i beni senza prezzo di acquisto. <br>L'imposta **non entra da sola nella liquidazione**: va riportata con il commercialista. Il metodo globale e quello forfettario non sono stati fatti. |
| Acquisti fuori campo IVA | già presente | Come il 28/11: spese fuori campo IVA in prima nota, importate anche da Easyfatt. Nessuna modifica. |
| Contabilità separate (art. 36 DPR 633/72) | fuori portata in questo giro | Vanno tenuti registri separati per attività, con liquidazioni sommate: tocca registri, liquidazione, LIPE e dichiarazione da capo a fondo. Va definita con il commercialista e proposta come lavoro a parte. |
| Omaggi, CONAI, eco-contributi | già presente | Come il 28/11: sconto merce al 100%, autofattura TD27 e contributo ambientale per articolo con etichetta libera. |
| «Bonus» | da chiarire | Non è chiaro quale bonus si intenda (sconto in fattura per i bonus edilizi? bonus a clienti? premi?). Serve un esempio dal cliente. |
| Certificazioni dei percipienti | già presente | Riepilogo per percipiente in Excel, nell'anno del pagamento. Il file telematico CU/770 resta **fuori portata**: lo prepara il commercialista con questi dati. |
| Versamenti F24 completi | completato | Oltre a ritenute (1040, 1038) e IVA, ora c'è anche l'**imposta di bollo delle fatture elettroniche**. <br>• Si calcola per trimestre dalle fatture inviate con BolloVirtuale SI; scartate e da inviare sono escluse. <br>• Codici 2521-2524, con la scadenza giusta e il rinvio sotto i 5.000 €. <br>• Sabato, domenica e festività nazionali spostano la scadenza al primo giorno lavorativo (es. 31/5/2031 → 3/6). <br>Prima di versare va confrontato con l'importo che l'Agenzia mostra nel portale Fatture e Corrispettivi. |
| Autofatture per acquisti da agricoltori esonerati | nuovo | *Autofatture > Nuova autofattura > TD01*: <br>• l'agricoltore è il cedente e chi acquista il cessionario, con SoggettoEmittente CC (FAQ AdE n. 62 e 85); <br>• dicitura dell'art. 34 c. 6 proposta; <br>• va nel **registro acquisti** con l'IVA detraibile, e quindi nella liquidazione, non nelle vendite. <br>Le **percentuali di compensazione** si aggiungono come aliquote in *Impostazioni > Aliquote IVA*: cambiano per prodotto e con i decreti annuali, quindi non sono precaricate. Il regime fiscale del cedente è RF04 (artt. 34 e 34-bis): **da confermare con il commercialista**. Il pagamento all'agricoltore si registra in prima nota (l'autofattura non crea scadenze) e il carico di magazzino si fa a parte. |

## P1/P2: logistica, retail, agenti

| Voce | Stato | Cosa c'è |
|---|---|---|
| Trasporto e tracking: URL dei corrieri e dati del vettore | nuovo | *Impostazioni > Vettori*: nome, partita IVA, codice fiscale, albo o note e indirizzo di tracciamento con `{n}` al posto del numero di spedizione. <br>• Sono accettati solo indirizzi https/http, e il numero viene cifrato nell'indirizzo. <br>• Nel documento il vettore si sceglie dall'elenco, che compila nome, P.IVA e C.F. <br>• *Traccia la spedizione* apre la pagina del corriere, anche a documento emesso. <br>• La P.IVA del vettore va in stampa e, nella fattura accompagnatoria, in **DatiAnagraficiVettore** (XML validato con lo schema; senza P.IVA il blocco si omette, perché lo schema la richiede). <br>Gli indirizzi dei singoli corrieri non sono precaricati: cambiano nel tempo e vanno copiati dal sito del corriere. Le API dei corrieri restano **fuori portata** (servono contratti). |
| Codici a barre variabili / UCC-EAN-128 | nuovo | **Etichette delle bilance**: EAN-13 con prefisso 20-29 e peso, prezzo o pezzi. <br>• Per ogni prefisso si configurano cifre dell'articolo, cifre da saltare, valore e decimali. <br>• Il controllo dell'EAN deve tornare, altrimenti il codice non si interpreta. <br>• L'articolo si trova dal codice a barre con la parte variabile a zero o dal codice articolo. <br>**GS1-128**: GTIN (01/02), lotto (10), scadenza (17/15, giorno 00 = fine mese), seriale (21), quantità (30/37), peso netto (310n) e importo (392n). Si leggono sia con FNC1/GS sia con `]C1` sia in forma leggibile con le parentesi. I lettori «a tastiera» non possono mandare il GS, che l'interfaccia scarta: si impostano per mandare `|`, `~` o `#` al suo posto e lo si indica in *Impostazioni > Registratore di cassa*. Con **peso e importo sulla stessa etichetta** il prezzo unitario è importo ÷ peso, così la riga torna all'importo stampato. <br>Funziona **al banco**, **nei documenti** e **nell'inventario**: <br>• ogni lettura è una riga a parte; <br>• il prezzo dell'etichetta non viene ricalcolato con il listino; <br>• lotto, scadenza e seriale vanno nella riga. <br>Un codice esatto già registrato vince sempre. |
| Terminalini | già presente | Importazione dell'inventario da file; ora anche i codici letti dai terminalini vengono scomposti (etichette e GS1-128). |
| Codice fiscale sullo scontrino parlante e lotteria degli scontrini | già presente | Campi nel banco e segnaposto `{cf}` e `{lottery}` per il registratore. Nessuna modifica: le regole di validazione del codice lotteria non sono state verificate su una fonte ufficiale. |
| App mobile per agenti | fuori portata | Va sviluppata come applicazione a parte. |
| Importazione delle conferme d'ordine | fuori portata per ora | Serve un file di esempio dei fornitori reali (CSV, EDI, UBL OrderResponse...) per non inventare un tracciato. |
| Accorgimenti e codifiche per la PA | completato | **Già presenti**: split payment, NSO, codice ufficio, firma obbligatoria, esito e rifiuto. **Nuovi**: <br>• avviso se la forma del CIG non è di 10 caratteri o quella del CUP non è di 15 (in ordini, contratti, convenzioni, ricezioni e fatture collegate); <br>• il CIG mancante si cerca in tutti questi blocchi, con il riferimento all'art. 25 DL 66/2014. <br>Sono avvisi, non blocchi: il CIG non è sempre obbligatorio. |

## Verifiche

**Test automatici**: 277 (erano 263), tutti superati. I nuovi provano:
- ZIP per lo studio: esiti SdI diversi, ricevuta firmata con la busta originale, periodi vuoti, fattura con l'esito arrivato dopo la fine del suo periodo;
- vettori e tracciamento: indirizzi non validi rifiutati, numero cifrato;
- fattura accompagnatoria con vettore, riletta dall'XML;
- etichette delle bilance a peso e a prezzo, GS1-128 con separatori, con separatore sostitutivo, in forma leggibile e con peso e importo insieme;
- inventario con peso, lotto e quantità per confezione;
- CIG e CUP;
- bollo per trimestre con scadenze, soglia e fine settimana;
- autofattura dell'agricoltore nell'XML e nei registri IVA;
- regime del margine con vendita sotto costo, costo mancante e nota di credito.

**Schema ufficiale**: tutti gli XML prodotti sono validi contro lo schema FatturaPA 1.2.3 (16 esempi di prova e 9 fatture del collaudo), comprese la fattura accompagnatoria con vettore, la fattura alla PA con CIG e CUP e l'autofattura dell'agricoltore.

**Collaudo completo**: superato, con i nuovi passi (ZIP per lo studio dopo le ricevute di consegna, bollo, margine, vettori, etichetta della bilancia).

**Catture dello schermo** controllate a vista: Vettori, etichette delle bilance e separatore, finestra per lo studio, Regime del margine. La tabella dei vettori aveva le caselle troppo strette ed è stata corretta.

**Non verificato**:
- a vista: la scheda Trasporto del documento con la scelta del vettore e il pulsante di tracciamento, e il banco con le etichette (provati solo con i test);
- invio reale dell'email allo studio;
- pagine di tracciamento di corrieri veri;
- letture con bilance e lettori fisici.
