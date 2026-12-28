# Richiesta del 27/12/2026: revisione, miglioramenti e funzioni nuove

La richiesta: rivedere il programma da capo, valutare che cosa manca e che cosa si può migliorare, renderlo più professionale e aggiungere funzioni che servono davvero. Le funzioni che c'erano già devono restare tutte.

Ogni voce ha uno di questi stati:
- **nuovo**: non c'era;
- **completato**: c'era in parte, ora è finito;
- **corretto**: era un difetto, ora è risolto.

**Non è stata tolta nessuna funzione.** Cambia solo il posto di qualche comando; i casi sono in fondo, in «Che cosa cambia per chi aggiorna».

## In breve

- **11 funzioni nuove**: estratto conto, QR del bonifico, previsione di liquidità, scadenze fiscali, ricerca con Ctrl+K, cestino e cronologia, importazione delle fatture dal portale dell'Agenzia, controllo VIES, controllo dell'archivio, tema scuro, ricerca che capisce quello che si scrive.
- **Difetti corretti in ogni parte del programma.** I più seri: totali diversi di un centesimo dai prezzi scritti, IVA registrata due volte, fatture di chi è in regime forfettario emesse con l'IVA, giacenze raddoppiate chiudendo un inventario, modifiche perse senza avviso, copie di sicurezza date per buone quando il file non c'era più.
- **Tutte le schermate riviste** una per una, poi provate a 14 dimensioni di finestra e a 57 larghezze, anche sui portatili con lo zoom di Windows.
- **Conti confrontati con la versione pubblicata** su 24 archivi: cambia solo quello che doveva cambiare.
- **Il programma non è ancora stato usato in produzione**: in fondo c'è l'elenco preciso di che cosa non è stato provato con servizi e apparecchi veri.

## Funzioni nuove

| Funzione | Dove si trova | Che cosa fa |
|---|---|---|
| **Estratto conto** di clienti e fornitori | Scheda del cliente o fornitore, *Estratto conto* | Documenti, incassi e saldo progressivo nel periodo scelto, scadenze ancora aperte, abitudini di pagamento. Interessi di mora fra imprese, professionisti e Pubblica Amministrazione: tasso della BCE più 8 punti (D.Lgs. 231/2002). Stampa sulla carta intestata, Excel, email. Si può allegare ai solleciti. |
| **QR del bonifico** | Fatture e proforma da incassare con bonifico: si accende in *Opzioni > Stampe*. Estratto conto: già acceso, si toglie nella finestra | Un codice sulla stampa: il cliente lo inquadra con l'app della banca e trova già scritti beneficiario, IBAN, importo e causale. È lo standard europeo EPC069-12. Non tutte le app delle banche italiane lo leggono: è un aiuto in più, l'IBAN resta scritto. |
| **Previsione di liquidità** | *Analisi > Previsione di liquidità* | Il saldo dei conti giorno per giorno nei prossimi mesi. Parte dalla prima nota e aggiunge scadenze aperte (spostate del ritardo con cui ogni cliente paga di solito), documenti ricorrenti, F24 e spese previste scritte a mano (affitto, stipendi, rate). Avvisa del giorno in cui si va sotto la soglia scelta. |
| **Scadenze fiscali** | *Agenda* e *HOME* | Liquidazioni e acconto IVA, LIPE, dichiarazioni, ritenute, CU, 770, bolli, imposte sui redditi, contributi INPS fissi di artigiani e commercianti, conservazione. Le date dipendono dal regime e dalla periodicità dell'azienda e tengono conto di sabati, festivi e pausa d'agosto. Si segnano come fatte. |
| **Ricerca e comandi con Ctrl+K** | Ovunque | Una casella sola trova clienti, fornitori, articoli, documenti e più di 80 comandi del programma. F1 mostra tutte le scorciatoie da tastiera. |
| **Cestino e cronologia** | *Archivi > Cestino*; nel documento *Altro > Cronologia delle modifiche* | Clienti, fornitori, articoli e documenti eliminati restano nel cestino per 90 giorni e si ripristinano con allegati e note. Di ogni documento si vedono le versioni precedenti (le ultime 30) e si può tornare a una di queste. |
| **Importazione delle fatture dal portale** | *Fatture elettr. > Importa fatture...*, o trascinando i file nella finestra | Legge lo ZIP del portale Fatture e Corrispettivi e le fatture emesse con un altro programma, con le notifiche. Riconosce quelle già presenti e avvisa se una è intestata a un'altra azienda. Prima di cominciare salva una copia dell'archivio. Le ricevute vanno fra quelle da registrare; le emesse con un altro programma diventano documenti già emessi, con le scadenze. |
| **Controllo VIES** | Accanto alla partita IVA di clienti e fornitori | Chiede al servizio della Commissione europea se l'azienda è iscritta: serve per vendere senza IVA in un altro paese dell'Unione. Parte solo con un clic e manda la partita IVA del cliente e quella della propria azienda, nient'altro. L'esito resta nella scheda, con la data e il numero di consultazione. |
| **Controllo dell'archivio** | *Archivi > Controllo dell'archivio* | Ventidue controlli: file danneggiato, numeri mancanti o doppi, fatture non inviate in tempo, acquisti registrati due volte, scadenze che non tornano, DDT dimenticati, schede doppie, giacenze negative, prezzi sotto costo, copie di sicurezza ferme. Per ogni problema dice perché conta e apre il punto in cui si corregge. Non modifica niente. |
| **Tema scuro** | *Opzioni > Aspetto...* o Ctrl+K «tema» | Chiaro, scuro o come Windows, su ogni schermata. Foto e colori scelti restano com'erano. |
| **Ricerca che capisce** | In ogni casella di ricerca | Le parole possono stare in qualunque ordine, senza accenti e senza punti: «bianchi mario», «rossi spa», «fattura 3», un importo, un telefono, il codice del fornitore. Se nessun risultato è esatto si propongono i più vicini. |

### Aggiunte più piccole

- **Lavoro ripreso dopo una chiusura improvvisa** (corrente mancata, errore, computer spento): il documento o la vendita al banco non salvati si possono riaprire. Un errore in una schermata non chiude più il programma e resta annotato in un registro sul computer.
- **Ripristino dalla schermata iniziale**: su un computer nuovo, o con l'archivio rovinato, una copia di sicurezza si ripristina subito. Prima bisognava creare un archivio vuoto per arrivare al comando. Una copia scelta con *Apri* si ripristina in un archivio nuovo: lavorandoci sopra finiva fra quelle eliminate con il tempo. Chi per errore sceglie l'archivio stesso, chiuso all'improvviso, lo apre: nel ripristino sarebbe mancato l'ultimo lavoro.
- **Errori dell'archivio in italiano**, con che cosa fare: file danneggiato, occupato da un'altra postazione, disco pieno, cartella non raggiungibile.
- **Estratto conto della banca** anche in Excel e nelle tabelle scaricate dall'home banking, oltre a CSV e camt.053. Le colonne si riconoscono dai titoli. Un bonifico si abbina anche a più fatture insieme.
- **Variazione dei prezzi** in percentuale su vendita o costo, con arrotondamento, anteprima e copia di sicurezza prima di cominciare. Prezzi e costi si aggiornano anche da un CSV con solo codice e prezzo.
- **Proforma e preventivo → parcella**, con ritenuta e cassa.
- **Fatture elettroniche**: *Genera le fatture* crea in una volta i file che mancano, l'invio di più fatture è in fila, le ricevute si registrano in blocco e si sceglie la data di registrazione IVA con scritto in quale mese contano.
- **Negozi online**: si sceglie da quale data scaricare gli ordini.
- **Copia di sicurezza automatica** prima di importare clienti, articoli, documenti, fatture dal portale o l'archivio di Easyfatt.
- **Listini**: la tabella dei prezzi si ordina, si filtra e si esporta in Excel.
- **Opzioni**: le sezioni sono raggruppate per argomento, un puntino segna quelle con modifiche non salvate, *Annulla modifiche* le toglie, le aliquote IVA mai usate si possono eliminare.
- **Registro delle operazioni** leggibile (chi, che cosa, quando), con ricerca, filtri ed esportazione.
- **Calendario italiano** con le festività, compreso il 4 ottobre; selettore dei colori in italiano.
- **Tastiera**: Ctrl+Invio aggiunge una riga al documento, le frecce scorrono elenchi e proposte, Invio ed Esc rispondono alle domande. **Arrivando in un campo con Tab, o cliccando su un numero, il valore è già scelto**: si scrive quello nuovo senza cancellare.
- **Banco**: resto sempre in vista, la riga si corregge dentro lo scontrino.
- **Nuovo cliente direttamente dal documento**; date scritte a mano oltre che scelte dal calendario.

## Difetti corretti

### Conti e fisco

- **Totale diverso di un centesimo** dai prezzi IVA inclusa mostrati, nei documenti e al banco.
- **Fattura di acquisto registrabile due volte**, con l'IVA detratta due volte.
- **Regime forfettario**: gli articoli aggiunti a una bozza già salvata, i preventivi, gli ordini, i DDT e le vendite al banco potevano avere l'IVA al 22%; anche gli ordini dei negozi online.
- **Regime forfettario con acquisti dall'estero**: l'IVA in reverse charge non risultava mai da versare, e con fornitori in regime di IVA per cassa compariva un credito che non spetta. Ora il versamento c'è, trimestre per trimestre, con la scadenza del 16 del secondo mese dopo.
- **Fatture in valuta estera**: scadenzario, solleciti, fido, flussi e provvigioni contavano dollari e franchi come euro.
- **Codice tributo 1038** per le provvigioni: è stato soppresso, ora si usa 1040.
- **IVA sotto la soglia minima** proposta da versare invece che riportata al periodo dopo.
- **Righi VP2 e VP3** con somme escluse e acquisti in reverse charge contati due volte.
- **Fatture differite di gennaio** per consegne di dicembre: dal 2027 l'IVA va nel mese giusto.
- **Dichiarazione annuale**: mancavano VL23, VL36 e i versamenti F24 registrati.
- **IVA per cassa con ritenuta**: quota incassata sbagliata.
- **Ritenute sui compensi pagati a rate**: ora contano per la parte pagata nel periodo.
- **Enasarco** perso in alcuni passaggi e nature IVA scelte a mano riscritte per gli agenti in regime forfettario.
- **Scadenze** che ignoravano festivi e pausa d'agosto; termine di invio allo SdI contato dalla data della fattura invece che dalle consegne.
- **Scissione dei pagamenti** mancante nelle fatture alla PA nate da DDT, ordini, preventivi, fatturazione differita e acconti; proposta per errore ai professionisti con ritenuta.
- **San Marino**: codice destinatario e tipo di documento.
- **TD28** contato in liquidazione.

### Dati che si potevano perdere o rovinare

- **Chiudere un inventario raddoppiava la giacenza** degli articoli per cui era stata tolta la gestione a lotti. Due persone che contavano lo stesso articolo potevano perdere una lettura.
- **Modifiche perse senza avviso**: cambiando scheda nelle Opzioni, aprendo la scheda completa di un cliente mentre si scriveva in quella laterale, con *Riporta in bozza*, chiudendo il programma. Ora si chiede sempre se salvare.
- **Copie di sicurezza** contate anche quando il file non c'era più, scartate dopo un errore di lettura passeggero, ferme quando due computer usavano la stessa cartella.
- **Salvataggi a metà**: scheda cliente, scheda articolo, emissione di un buono regalo e variazione dei prezzi ora si completano per intero o non cambiano niente.
- **Fattura di acquisto eliminata**: la fattura elettronica ricevuta restava «registrata» e non si poteva registrare di nuovo. Quelle rimaste così si possono riportare fra quelle da registrare.
- **Vendita al banco eliminata dall'elenco dei documenti**: restavano l'incasso e lo scarico di magazzino.
- **Ricevuta bancaria tornata insoluta**: cancellava anche gli acconti già incassati sulla stessa scadenza.
- **Archivio sostituito con una copia dopo uno spegnimento**: le modifiche in sospeso di quello di prima finivano nella copia. La rovinavano, oppure tornavano i dati vecchi senza nessun errore. Ora si riconoscono prima di aprire, si mettono da parte e il programma lo dice.
- **Documenti ricorrenti del 29, 30 e 31**: dopo febbraio restavano al 28.
- **Partite IVA salvate con «IT» davanti**: il fornitore non si trovava registrando le fatture ricevute.
- **Importazioni**: documenti attribuiti a un cliente sbagliato con lo stesso codice, acquisti ripetuti importando due volte lo stesso file.

### Fattura elettronica e PEC

- **Ogni invio dalla PEC finiva con un avviso di falso allarme** («Potrebbero essere falsi»).
- **Invio interrotto a metà** (rete caduta, programma chiuso): la fattura restava «da inviare» e poteva partire due volte. Ora resta in sospeso, senza poterla modificare o eliminare, finché le ricevute della PEC chiariscono se è partita. Lo si può dire anche a mano, con *È partita* e *Non è partita*.
- **Notifiche di un altro file**: quelle di una vecchia fattura con lo stesso nome non cambiano più lo stato della nuova. Gli scarti di fatture che non sono in archivio vengono segnalati.
- **Una password sbagliata salvata** impediva ogni invio successivo.
- **Lettere straniere** (č, ł, ő...) che diventavano «?» nelle fatture elettroniche e nei file per la banca.
- **Controlli prima dell'invio** sbagliati o troppo severi; pesi oltre 9.999,99 kg e sconti a importo sui resi che facevano scartare il file.
- **Avvisi persi** generando una fattura dalla scrivania, rigenerandone una scartata o facendone più insieme.
- **Nomi dei file** già usati dal programma precedente.
- **Importazione da Easyfatt**: ogni cassa previdenziale diventava TC22 (INPS); ora si riconosce dal nome.

### Documenti, articoli e banco

- **Gruppi di articoli**: duplicando, spostando, regalando o eliminando un gruppo i componenti restavano indietro. Al banco un gruppo non scaricava i componenti.
- **Cambiando cliente** a un documento restavano pagamento, agente, ritenute, sconto e perfino la dichiarazione d'intento di quello di prima.
- **Al banco**: lo sconto del cliente creava una riga nuova a ogni lettura, il reso cancellava una vendita in corso, l'esito del registratore si perdeva cambiando schermata, mancava il bollo con merce esente.
- **Elenchi**: scegliendo un documento in fondo, l'elenco tornava alla prima riga. Modifiche in blocco ed etichette toccavano anche le righe nascoste da un filtro.
- **Duplica articolo** copiava anche il codice a barre.

### Stampe

- **Testi sovrapposti o tagliati**: intestazione, destinatario, titolo, piè di pagina, descrizioni lunghe, nota IVA, codici e prezzi.
- **Pagine**: «pagina x di y», intestazione della tabella solo dove c'è la tabella, testo leggibile anche su un colore aziendale chiaro.
- **Carta termica**: importo e modalità di pagamento erano scambiati.
- **Codici interni stampati al cliente** («Contributo TC04 4%»): ora sono scritti a parole.

### Schermate

- **Importi allineati a destra e con i centesimi** ovunque, anche nei campi; mesi, date e plurali in italiano corretto («1 fattura creata»).
- **Finestre** tutte uguali: titolo nel colore della sezione, si aprono al centro, si chiudono con la croce, pulsante principale ben visibile.
- **Portatili con lo zoom di Windows**: il totale del documento finiva fuori vista, ora compare nella barra del titolo. *Salva* e *Annulla* delle finestre lunghe restavano sotto il bordo dello schermo, ora sono sempre in vista.
- **Schermata iniziale**: con molti archivi recenti gli ultimi restavano fuori dalla finestra, senza modo di raggiungerli.
- **Finestre strette**: campi e pulsanti tagliati a destra in una ventina di finestre, menu più alti dello schermo (le ultime colonne non si potevano scegliere), riga dei comandi del documento fuori vista. Da 800 punti in su nessuna schermata scorre più di lato.
- **Allineamenti**: testi più alti o più bassi del pulsante accanto, pulsanti di due altezze diverse nella stessa riga.
- **Elenchi vuoti** che non dicevano niente; elenchi che scorrevano di lato per pochi punti sui portatili comuni; destinazioni delle copie poco leggibili.
- **File CSV** aperti in Excel con gli accenti sbagliati.

### Velocità

- **Fermo sulla scrivania, il programma teneva occupato quasi un intero processore**: si ridisegnava senza sosta. Ora da fermo non consuma niente, su nessuna schermata: lo controlla una prova automatica.
- **Molte schermate rileggevano l'archivio a ogni ridisegno**: inventario, listini, magazzino, banca, scrivania, righe del documento. Ora leggono una volta sola finché i dati non cambiano.
- **Apertura** con 30.000 fatture: da 2,2 a 1,7 secondi.

## Che cosa cambia per chi aggiorna

- **Archivio condiviso fra più computer: aggiornare tutte le postazioni insieme.** L'archivio si adegua da solo alla prima apertura. Le versioni fino alla 0.1.26 lo aprono ancora, ma non conoscono i dati nuovi: salvando una scheda o un documento li cancellerebbero, e quello che eliminano non va nel cestino. Da questa versione in poi il programma rifiuta un archivio aggiornato da una versione più recente della sua.
- **Due computer con la stessa cartella delle copie**: se compare «disco diverso», togliere la destinazione e aggiungerla di nuovo.
- **Totali**: la regola nuova sui centesimi vale per i documenti nuovi. Quelli già emessi restano identici.
- **Fatture in valuta estera**: gli importi aperti sono in euro, al cambio della fattura. L'incasso si registra ancora nella valuta della fattura.
- **IVA per cassa con ritenuta**: i documenti del 2026 tengono la quota di prima, per non cambiare liquidazioni già versate.
- **Bozze già scritte alla PA** con ritenuta e scissione dei pagamenti: restano com'erano, con un avviso.
- **Posto dei comandi**: *Impostazioni* si chiama sempre *Opzioni*; nella *Prima nota* i pulsanti sono nella barra del titolo; al *Banco* la riga scelta si modifica dentro lo scontrino invece che sotto.

## Valutazione: che cosa conviene fare dopo

In ordine di utilità, secondo questa revisione.

| Proposta | Perché | Impegno |
|---|---|---|
| **Prova con dati veri** su PEC, SdI, registratore telematico e home banking | È la mancanza più importante: tutto è provato solo con simulazioni e file di esempio | serve un'azienda che lo usi in parallelo al programma attuale |
| **Unisci schede doppie** | Il controllo dell'archivio le trova; ora si sistemano a mano | medio |
| **Previsione delle imposte** (IRPEF, INPS, forfettario) | Completerebbe la previsione di liquidità | medio; regole che cambiano ogni anno |
| **Documenti in altre lingue** (inglese, tedesco) | Per chi vende all'estero | piccolo |
| **Rapporti di intervento con firma sul posto** | Per chi fa assistenza e installazioni | grande |
| **Trattative e preventivi da richiamare** | Per non dimenticare i preventivi inviati | medio |
| **Comuni e CAP** proposti dal nome | Meno errori negli indirizzi; va trovato un elenco con licenza adatta | piccolo |

Non le consiglio adesso: partita doppia, cespiti, INTRASTAT, versione per telefono. Cambiano la natura del programma e servono solo se le chiede chi lo usa.

## Verifiche

- **Test automatici: 614, tutti superati** (erano 320).
- **Chiusure improvvise**: 12.960 spegnimenti simulati, 8.707 a metà di una scrittura nel file. Il programma non ha mai scambiato l'ultimo lavoro per quello di un altro archivio; nei 3.240 archivi riaperti e confrontati c'era tutto. Il programma vero, chiuso di colpo 13 volte, ha sempre ritrovato il lavoro salvato; con l'archivio sostituito ha avvisato e aperto la copia giusta.
- **Nessuna funzione tolta**: uno script ha confrontato pulsanti, menu, schede, schermate, impostazioni, tabelle dell'archivio e opzioni da riga di comando con quelli della 0.1.26. Ci sono tutti, ognuno nella sua schermata; in 12 casi è cambiato solo il testo.
- **Confronto con la versione 0.1.26**: 24 archivi scritti dalla versione pubblicata e riaperti con questa, 22.343 documenti in tutto, nei regimi ordinario, forfettario e IVA per cassa. Documenti, registri IVA, fatture XML, giacenze, statistiche, bolli e saldi dei conti sono identici. Cambiano solo le voci corrette qui sopra: fatture in valuta, ritenute a rate, codici e scadenze degli F24, righi VP2 e VP3, dichiarazione annuale. Il confronto si rifà con `tools/confronta-versioni.ps1`.
- **Tre riletture indipendenti** di tutto il codice cambiato: 34 punti trovati e corretti. Molti erano difetti nati proprio con le novità di questa revisione, fermati prima della pubblicazione.
- **Dimensioni**: 273 situazioni (ogni schermata, scheda, finestra e domanda) a 14 dimensioni di finestra, e a 57 larghezze da 800 a 1.920 punti. Fra queste ci sono quelle che restano davvero alla finestra su un portatile 1366×768 con lo zoom di Windows al 100, 125 e 150%. La prova controlla che niente si sovrapponga, si tagli, si sposti da solo o scorra senza bisogno, che il totale del documento e i pulsanti delle finestre siano sempre in vista. Apre davvero le finestre con i clic e fallisce se una finestra nuova non è mai stata aperta. Una seconda prova apre tutti i menu.
- **Fotografie**: tutte le schermate guardate una per una, e le principali anche dal programma vero, con i due temi.
- **Archivio grande** (100.000 articoli, 20.000 clienti, 30.000 fatture, 381 MB): elenco completo degli articoli 0,20 secondi, ricerca mentre si scrive 0,02, elenco di tutti i documenti 0,11, emissione di una fattura 0,01, controllo di tutto l'archivio 3,5.
- **Fogli di calcolo**: la stessa lista di movimenti salvata da Excel in cinque formati (xlsx, xls, xls 95, xlsb, ods) si legge sempre uguale. 15.000 copie rovinate a caso non hanno mai bloccato il programma.
- **Librerie esterne** controllate il 28/12/2026 con la banca dati RustSec: quelle che leggono Excel, mandano la posta e leggono i dati dei negozi avevano difetti di sicurezza pubblicati fra novembre e dicembre. Sono aggiornate.
- **QR del bonifico**: letto dalla stampa con un decodificatore diverso da quello che lo scrive; contenuto giusto.
- **VIES**: provato con il servizio di prova ufficiale della Commissione e i suoi numeri di prova.

### Che cosa non è stato verificato

- Il **QR** con l'app di una banca vera.
- **VIES** con una partita IVA vera sul servizio reale.
- Lo **ZIP del portale**: non ne ho mai visto uno vero. Il formato dei metadati non è pubblicato e si riconosce dai nomi dei campi.
- Le **fatture emesse con un altro programma**: solo file creati da openFatt o scritti per le prove.
- Gli **estratti conto delle banche** in CSV ed Excel: solo elenchi inventati per le prove, mai quello di una banca vera.
- Il **codice tributo dell'IVA trimestrale dei forfettari**: l'Agenzia non ne ha indicato uno. Il programma propone quelli dell'IVA trimestrale (6031-6034): va confermato dal commercialista.
- Il **controllo dell'archivio** sull'archivio di un'azienda vera.
- Il **tema scuro** su altre schede grafiche.
- Le **date fiscali del 2027**: vengono dalle regole generali e da fonti pubblicate, non da un calendario ufficiale dell'Agenzia. La data del 770 non ha una conferma. Il tasso di mora del primo semestre 2027 è quello della BCE in vigore dal 23/12/2026: il comunicato del Ministero esce a gennaio.
- **Legge di bilancio 2027**: soglie del forfettario, reverse charge (N6.5, N6.6, N6.8, in scadenza il 31/12/2026) e aliquote vanno ricontrollati quando esce in Gazzetta.
- Restano da provare **PEC, SdI, registratori, pistole, negozi online ed email** con servizi e apparecchi veri, come già scritto nel README.

### Lasciato com'è, di proposito

- Il bollo automatico non conta il contributo della cassa previdenziale: anche il controllo dello SdI guarda solo le righe.
- Le liquidazioni delle provvigioni coprono tutto il periodo scelto.
- Il controllo delle modifiche in sospeso di un altro archivio non c'è per gli archivi in una cartella di rete: lì il file che le contiene resta solo se il computer si spegne proprio durante un salvataggio.
- Lo sconto sul totale di una fattura ricevuta non diventa una riga: il programma avvisa che il totale non torna.
- Gli elenchi con molte colonne e le righe di DDT e ordini, nelle finestre strette, scorrono di lato al loro interno: stringere ancora le colonne taglierebbe i dati.

## Fonti

- **Interessi di mora**: D.Lgs. 231/2002; tassi BCE pubblicati ogni semestre; [tabella dei tassi](https://www.avvocatoandreani.it/servizi/tab_interessi_moratori.php), [IPSOA](https://www.ipsoa.it/documents/quotidiano/2022/08/25/ritardo-pagamenti-transazioni-commerciali-tasso-interesse-0-secondo-semestre-2022), [Fiscal Focus](https://www.fiscal-focus.it/quotidiano/il-quotidiano/articoli-fisco/ritardi-nei-pagamenti-interessi-di-mora-al-10-40-dal-1deg-luglio-2026,3,186713)
- **IVA trimestrale dei forfettari** (D.Lgs. 81/2025): [Ratio Quotidiano](https://www.ratioquotidiano.it/fatture-in-reverse-charge-per-i-forfetari-iva-al-16022026), [Beneggi e Associati](https://beneggiassociati.com/reverse-charge-per-forfettari-versamento-iva-trimestrale-e-adempimenti/), [DK Post](https://www.dkpost.it/reverse-charge-per-i-forfettari-iva-a-debito-versata-trimestralmente/); codici tributo mancanti: [iForfettari](https://iforfettari.it/forfettari-nel-caos-nuovo-obbligo-iva-ma-mancano-i-codici-tributo-cosa-fare-intanto-per-non-sbagliare/)
- **Librerie esterne**: [banca dati RustSec](https://rustsec.org/advisories/)
- **Codice 1040**: [edotto.com](https://edotto.com/articolo/codici-tributo-nuovi-o-ridenominati), [NT+ Fisco](https://ntplusfisco.ilsole24ore.com/art/codici-tributo-effetto-accorpamento-ADWpxRYC), [Fisco e Tasse](https://www.fiscoetasse.com/normativa-prassi/12218-razionalizzazione-dei-codici-tributo-dal-1-gennaio-2017.html)
- **LIPE e reverse charge**: [Studio Pizzano](https://www.studiopizzano.it/lipe-terzo-trimestre-2026-reverse-charge-split-payment-vp2-vp4-vp5/)
- **VL23, VL30, VL36**: [Informazione Fiscale](https://www.informazionefiscale.it/interessi-trimestrali-IVA-dichiarazione-quadro-VL-23-36), [Euroconference News](https://www.ecnews.it/fiscale/in-pratica/guida-agli-adempimenti/i-versamenti-da-indicare-nel-rigo-vl30/)
- **CU dei professionisti al 30 aprile** (art. 4 D.Lgs. 81/2025): [Informazione Fiscale](https://www.informazionefiscale.it/scadenza-certificazione-unica-2026-autonomi-30-aprile), [edotto.com](https://www.edotto.com/articolo/cu-2026-per-lavoratori-autonomi-e-provvigioni-invio-entro-il-30-aprile), [Assolombarda](https://www.assolombarda.it/servizi/fisco/scadenze/certificazione-unica-2026-2013-lavoratori-autonomi-professionali)
- **Calendario 2027**: [economia-italia.com](https://www.economia-italia.com/scadenze-fiscali-partite-iva-2027), [tot.money](https://tot.money/blog/scadenze-fiscali-2027)
- **Conservazione delle fatture 2025**: [PMI.it](https://www.pmi.it/impresa/contabilita-e-fisco/505670/conservazione-digitale-scadenze-inizio-2027.html), [NT+ Fisco](https://ntplusfisco.ilsole24ore.com/art/fatture-2025-termine-la-conservazione-digitale-slitta-febbraio-2027-AJGieZhB)
- **4 ottobre festivo** (L. 151/2025): [Normattiva](https://www.normattiva.it/eli/id/2025/10/10/25G00153/ORIGINAL)
- **San Marino**: [edotto.com](https://edotto.com/articolo/e-fatture-italia-e-san-marino-al-via-il-periodo-transitorio-pronto-il-codice-destinatario), [Fisco7](https://www.fisco7.it/2023/09/operazioni-con-san-marino-le-regole-da-seguire/), [Euroconference News](https://www.ecnews.it/fiscale/fisco-e-patrimonio/iva/come-comunicare-allo-sdi-la-fattura-cartacea-sammarinese/)
- **Fattura differita di gennaio**: [QuiFinanza](https://quifinanza.it/fisco-tasse/fattura-differita-cessione-beni-servizi-regole/1023801/)
- **Download massivo dal portale**: [specifiche di formato](https://www.agenziaentrate.gov.it/portale/documents/20143/4845817/Servizi_Massivi_Specifiche_Tecniche_di_formato_+file_v1.3.pdf/322f65b6-ed51-0297-5d29-46127d1a23b2) e [specifiche tecniche](https://www.agenziaentrate.gov.it/portale/documents/20143/4845817/Servizi_Massivi_Specifiche_Tecniche_v1.3.pdf/9c2513a0-88f3-fa95-f871-c1a41ed7fe28) dell'Agenzia delle Entrate
- **VIES**: [servizio della Commissione europea](https://ec.europa.eu/taxation_customs/vies/)
