# Richieste del 14/12/2026: più negozi online e invito alla donazione

Due richieste: collegare diversi e-commerce (dopo aver verificato quali si possono collegare) e mostrare a ogni avvio un invito cordiale a sostenere il progetto con una piccola donazione, chiudibile con un pulsante.

Ogni voce ha uno di questi stati:
- **già presente**: c'era già prima di queste richieste;
- **completato**: c'era in parte, ora è finito;
- **nuovo**: fatto da zero;
- **corretto**: era un difetto, ora è risolto.

## 1. Quali e-commerce si possono collegare

Verifica fatta sulla documentazione ufficiale delle piattaforme (dicembre 2026). Il criterio: il negoziante deve poter creare da solo, nel pannello del suo negozio, una chiave che openFatt usa direttamente, senza un server di openFatt in mezzo e senza far approvare un'applicazione dalla piattaforma.

Quote di mercato in Italia (AfterShip): WooCommerce 47,7%, Shopify 23%, PrestaShop 6,8%, Wix 2,9%, Magento 2,1%.

| Piattaforma | Accesso | Cosa deve fare il negoziante | Esito |
|---|---|---|---|
| **WooCommerce** | Chiave REST (consumer key e secret) in https | WooCommerce > Impostazioni > Avanzate > REST API > Aggiungi chiave | collegata: ordini, articoli e giacenze |
| **Shopify** | App del Dev Dashboard: Client ID e Client secret, token di 24 ore chiesto a ogni collegamento | Crea l'app con read_orders (e write_products per pubblicare), chiede l'accesso ai dati protetti dei clienti, la installa sul negozio. Dal 1° gennaio 2026 le app personalizzate non si creano più nel pannello: chi ne ha una di prima usa ancora il suo token | collegata: ordini e articoli (le giacenze no, vedi sotto). Le API REST degli articoli sono «deprecate» dalla versione 2024-04: sono ancora documentate nella 2026-10 e non c'è una data di ritiro, ma in una versione futura la pubblicazione su Shopify potrebbe smettere di funzionare |
| **PrestaShop** | Chiave del webservice | Parametri avanzati > Webservice: attivarlo e creare una chiave con lettura su ordini, indirizzi, clienti, paesi, province e valute | collegata: solo ordini |
| **Magento / Adobe Commerce** | Token di un'integrazione | Sistema > Estensioni > Integrazioni; dalla 2.4.4 va permesso l'uso del token come «Bearer» nelle impostazioni OAuth | collegata: solo ordini |
| Shopware 6 | Token con client_credentials | | non collegata: la ricerca degli ordini e i loro campi non sono verificati sulla documentazione |
| Wix | Chiave API del sito | | non collegata: non è chiaro dalla documentazione se le chiavi API possono leggere gli ordini |
| Squarespace | Chiave API Commerce | Solo con il piano Commerce Advanced | non collegata: poco usata in Italia, si può aggiungere se serve |
| Amazon, eBay, Etsy | OAuth con approvazione dell'applicazione | | non collegati: serve un'app registrata e approvata dalla piattaforma (Amazon chiede anche ruoli speciali per i dati dei clienti), con un indirizzo di ritorno: non si può fare con una chiave del venditore |

## 2. Più negozi online

| Voce | Stato | Cosa c'è |
|---|---|---|
| Più negozi nello stesso archivio | nuovo | La schermata **Negozi online** (prima «Negozio online», uno solo) tiene un elenco: si aggiunge un negozio, gli si dà un nome e si sceglie la piattaforma. Per ogni piattaforma il modulo chiede solo i dati che servono e spiega dove creare la chiave. **Scarica da tutti i negozi** scarica gli ordini di tutti in un colpo. Il negozio dell'archivio di prima diventa il primo dell'elenco e riconosce gli ordini già importati. |
| PrestaShop | nuovo | Ordini validi (pagamento accettato), o di uno stato preciso, dai più recenti; per ogni ordine nuovo si leggono indirizzo, cliente, provincia, paese e valuta, una volta sola ciascuno. |
| Magento / Adobe Commerce | nuovo | Ordini nello stato scelto («processing» se non lo si cambia, «*» per tutti), dai più recenti. Dei prodotti configurabili si prende una riga sola, con il prezzo; gli sconti di riga sono nel prezzo unitario. |
| Shopify con le app del Dev Dashboard | nuovo | Client ID e Client secret: il programma chiede da sé il token di accesso a ogni collegamento. Versione delle API aggiornata alla 2026-10 (era la 2024-10, ormai ritirata). |
| Ordini di negozi diversi tenuti distinti | corretto | Prima gli ordini già importati si riconoscevano dalla piattaforma: due negozi WooCommerce con lo stesso numero d'ordine si sarebbero confusi. Ora ogni negozio ha la sua chiave, mai riusata (anche togliendo un negozio e aggiungendone un altro), e l'ordine cliente riporta il nome del negozio. |
| Tutti gli ordini, non solo i primi 50 | corretto | Prima si leggeva solo la prima pagina (50 ordini). Ora si leggono le pagine successive, fino a 10: su WooCommerce, PrestaShop e Magento, che danno prima gli ordini più recenti, ci si ferma alla prima pagina senza ordini nuovi; su Shopify (che senza un permesso in più dà solo gli ultimi 60 giorni) si leggono tutte. Gli ordini già importati non si importano di nuovo, e su PrestaShop non se ne rileggono nemmeno indirizzi e clienti. |
| Pubblicazione senza doppioni | corretto | Prima «Pubblica gli articoli» creava ogni volta un articolo nuovo sul negozio. Ora cerca l'articolo con lo stesso codice: se c'è aggiorna prezzo (e giacenza, su WooCommerce), altrimenti lo crea. Su Shopify si aggiorna il prezzo della variante: le giacenze non si possono più impostare in quel modo. |

## 3. Invito alla donazione

| Voce | Stato | Cosa c'è |
|---|---|---|
| Finestra a ogni avvio | nuovo | All'apertura del programma compare al centro la finestra **Sostieni openFatt**: ringrazia, spiega che il programma è libero e gratuito e quanto lavoro c'è dietro ogni versione, e invita a una piccola donazione «anche solo il prezzo di un caffè». **Fai una piccola donazione su Ko-fi** apre la pagina Ko-fi e chiude l'invito; **Chiudi** lo chiude. Ricompare all'avvio successivo. |
| Non disturba l'accesso | nuovo | Se l'archivio ha gli utenti l'invito compare dopo l'accesso, non sopra; aspetta anche che siano lette le note fissate. Aprendo un altro archivio nella stessa sessione non ricompare. |

## Verifiche

- **Test automatici**: tutti superati (vedi il totale nel README). I nuovi provano: ordini Magento con prodotto configurabile e sconto; ordini PrestaShop in XML con indirizzi letti una volta e ordini già importati saltati; pagine successive di Shopify, token di Shopify e suo errore, articoli già presenti su Shopify e WooCommerce; lo stesso numero d'ordine da due negozi diversi; il negozio unico di prima che diventa il primo dell'elenco; un negozio nuovo che non eredita gli ordini di uno tolto; l'aggiornamento su WooCommerce che manda solo prezzo e giacenza; l'invito alla donazione, che non compare sopra l'accesso, compare anche senza archivio aperto e si chiude con il pulsante.
- **Dimensioni**: la prova di tutte le schermate a 11 dimensioni comprende ora la schermata con due negozi e l'invito alla donazione.
- **Non provato su negozi veri**: i collegamenti seguono la documentazione ufficiale e sono provati con risposte costruite sui suoi esempi, ma **nessuno è stato provato con un negozio reale**. Prima di usarli conviene scaricare gli ordini da un negozio di prova e controllarli.
