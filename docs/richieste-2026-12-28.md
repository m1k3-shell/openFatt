# Richiesta del 28/12/2026: enti pubblici importati da un file CSV

La richiesta: correggere i clienti della Pubblica Amministrazione importati da CSV, partendo dalla [proposta di enricofedeli](https://github.com/m1k3-shell/openFatt/pull/17), che ha trovato il difetto e scritto la prima correzione.

## Per chi ha già importato enti pubblici da un CSV

Aggiornare non basta: le schede che ci sono non si modificano da sole.

1. **Trovare gli enti.** *Archivi > Controllo dell'archivio* li elenca con «Codice destinatario di 6 caratteri». Non trova quelli il cui codice era in una colonna chiamata «Codice univoco ufficio», «Codice ufficio» o «Cod. destinatario»: fino alla 0.1.27 non si leggeva, e la scheda ne è priva. Per questi importare di nuovo un file con le sole righe degli enti: le schede che ci sono non cambiano, e alla fine il programma dice che cosa manca a ognuna.
2. **Correggere le schede.** Spuntare **Pubblica Amministrazione**, controllare il codice ufficio e salvare. Se un ente aveva più uffici era entrato solo il primo: le schede degli altri si creano a mano, e importando di nuovo le righe degli enti il programma li elenca.
3. **Fatture non ancora inviate.** *Riporta in bozza*, emettere di nuovo e rigenerare la fattura elettronica. La scissione dei pagamenti si aggiunge da sola; numero e data restano gli stessi. Fa eccezione una fattura emessa quando la casella era già spuntata: nella bozza la scissione va messa a mano, in *Proprietà fattura elettr. > Esigibilità IVA*. Il controllo dell'archivio le elenca come «Fatture alla PA senza scissione dei pagamenti».
4. **Fatture già inviate.** Guardare l'esito. Quelle scartate con il codice 00399 si rifanno come al punto 3, entro 5 giorni dallo scarto. Per le altre chiedere al commercialista: il programma non le corregge.

Al punto 1 servono solo le righe degli enti. Importando di nuovo il file intero tornerebbero i clienti eliminati nel frattempo, e si ripeterebbero quelli senza partita IVA, codice fiscale e codice cliente.

## Il difetto

Il programma leggeva il codice ufficio di 6 caratteri, ma non segnava il cliente come ente pubblico. Seguendo una fattura dal file CSV fino all'XML è venuto fuori il resto.

| Che cosa succedeva | Conseguenza |
|---|---|
| L'ente entrava come un'azienda | La fattura usciva nel formato per privati (`FPR12`), con il codice `0000000` e senza scissione dei pagamenti. Creandola non compariva **nessun avviso**. Se l'ente ha un ufficio attivo nell'Indice PA, lo SdI la rifiuta con il codice 00399. |
| Si spuntava la casella dopo aver scritto la fattura | La bozza, o la fattura riportata in bozza, prendeva il formato giusto ma **restava senza scissione**: all'ente si chiedeva anche l'IVA. |
| Nel file c'erano due uffici dello stesso ente | Il secondo non entrava, perché ha lo stesso codice fiscale, e non lo si diceva. |
| Un cliente aveva un codice della lunghezza sbagliata | La fattura partiva senza quel codice, e non lo si diceva. |

L'importazione da Easyfatt e gli ordini NSO non avevano il primo difetto: segnavano già gli enti.

## Che cosa cambia

- **Importazione da CSV.** Un cliente italiano con un codice ufficio di 6 caratteri entra come Pubblica Amministrazione. L'anteprima dice quanti enti ha riconosciuto e li segna con «PA» nell'elenco.
- **Codici dubbi.** Sei cifre senza lettere possono essere un codice di 7 a cui Excel ha tolto lo zero iniziale, e una persona fisica non è un ente. In questi casi il cliente non si segna e l'anteprima lo dice, con il numero di riga. Fa eccezione `999999`, usato per gli enti che non sono nell'Indice PA.
- **Nome della colonna.** Oltre a «Codice destinatario», «Codice SdI» e «Codice univoco» si riconoscono «Codice univoco ufficio», «Codice ufficio» e «Cod. destinatario».
- **Emissione.** Se il cliente è stato segnato come ente dopo la bozza, emettendo si aggiunge la scissione dei pagamenti e le scadenze si rifanno senza l'IVA. Il messaggio lo dice. Vale anche per le fatture riportate in bozza, i DDT consegnati prima, i duplicati e i documenti ricorrenti.
- **Che cosa resta com'era.** Le note di credito ripetono la fattura che stornano. I compensi con ritenuta d'acconto sono esclusi per legge. Non cambiano le fatture con pagamenti già registrati o in distinta, né la scissione tolta a mano a un cliente che era già segnato.
- **IVA per cassa.** Quando si mette la scissione dei pagamenti, la dicitura dell'art. 32-bis si toglie.
- **Fattura elettronica.** Un avviso nuovo, `GA-DEST`, dice quando il codice del cliente non è stato usato perché ha la lunghezza sbagliata, e che cosa fare.
- **Più uffici dello stesso ente.** Alla fine dell'importazione si dice quale ufficio non è entrato: la sua scheda si crea a mano. Il controllo dell'archivio non la segnala come doppia, e gli ordini NSO vanno alla scheda dell'ufficio giusto.
- **Controllo dell'archivio.** Indica gli enti senza la spunta. Per le fatture a un ente senza scissione dice anche che cosa fare se non sono state inviate o sono state scartate: prima parlava solo di nota di credito.
- **Negozi online.** Se chi compra ha scritto un codice da ufficio pubblico, l'ordine lo segnala. A decidere è chi vende.

## Limiti

- **Controllare le righe «PA» nell'anteprima.** Se a un'azienda manca un carattere del suo codice di 7, il codice sembra quello di un ufficio pubblico.
- L'importazione da Easyfatt e quella delle fatture emesse con un altro programma riuniscono gli uffici di uno stesso ente in una scheda sola, come prima.
- **Nessuna fattura è stata inviata davvero allo SdI.** Lo scarto 00399 viene dall'*Elenco dei controlli effettuati sul file fattura*, versione 2.0 dell'Agenzia delle Entrate, ed è provato con una notifica costruita.
- I file CSV delle prove sono costruiti: non è stato provato un file esportato da un altro programma.
- Il codice `999999` è indicato nelle [prime specifiche dello SdI](https://www.fatturapa.gov.it/export/documenti/Specifiche_tecniche_SdI_v1.1.pdf); quelle attuali non lo nominano.

## Verifiche

- **624 test automatici superati** (erano 614). Uno segue un ente dal file CSV alla fattura elettronica, compreso lo scarto dello SdI e la fattura rifatta con lo stesso numero.
- **Scissione dei pagamenti e IVA per cassa provate anche senza la correzione**, per essere sicuri che le prove scoprano il difetto: davano 610 € da pagare invece di 500, e la dicitura dell'art. 32-bis restava.
- **Dimensioni**: 276 situazioni a 14 dimensioni di finestra, a 57 larghezze e alle 8 misure dei portatili più comuni.
- **Conti confrontati con la 0.1.27** su 24 archivi: nessuna differenza.
- Una prova sulla velocità di lettura dei CSV poteva fallire solo perché il computer era occupato da tutte le altre: il suo limite di tempo ora è più largo, ma scopre ancora il difetto per cui era nata.
