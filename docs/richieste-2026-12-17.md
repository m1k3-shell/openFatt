# Richiesta del 17/12/2026: codici a barre letti con la pistola

La richiesta: i prodotti possono avere un codice a barre, il programma deve funzionare con le pistole che leggono i codici a barre, e chi aggiunge un articolo nuovo deve poter inserire il codice con la pistola. Così l'inventario diventa più facile e veloce.

Ogni voce ha uno di questi stati:
- **già presente**: c'era già prima di questa richiesta;
- **completato**: c'era in parte, ora è finito;
- **nuovo**: fatto da zero;
- **corretto**: era un difetto, ora è risolto.

## Come si collega la pistola

Le pistole USB, senza fili (con la chiavetta) o Bluetooth funzionano come una tastiera: battono le cifre del codice e poi Invio. Non serve un driver e non c'è niente da installare nel programma. Il lettore deve essere:
- in **modalità tastiera** (USB HID), quella di fabbrica di quasi tutti i modelli;
- impostato per mandare **Invio** dopo il codice (suffisso «CR» o «Enter»);
- impostato sulla **tastiera italiana**, se arrivano lettere o simboli diversi da quelli stampati sotto le barre.

I lettori che si collegano come porta seriale (COM) non sono gestiti: quasi tutti si possono rimettere in modalità tastiera con un codice di configurazione del manuale.

## Cosa c'è

| Voce | Stato | Cosa c'è |
|---|---|---|
| Codice a barre dell'articolo | già presente | Ogni articolo ha un codice a barre, e ogni variante (taglia/colore) può averne di suoi. Il banco, le righe dei documenti e l'inventario trovavano già gli articoli dal codice letto. |
| Campo nella scheda dell'articolo | completato | Il campo **Cod. a barre** era nella seconda scheda (*Caratteristiche*) e non si trovava. Ora è nella prima, subito sotto *Cod. prodotto*, con il pulsante della pistola che attiva il campo. Con *Nuovo > Articolo* il campo è già pronto: si spara il codice e si scrive la descrizione. |
| Invio del lettore | nuovo | L'Invio che la pistola manda dopo il codice non salva e non chiude l'articolo ancora da compilare: porta il cursore sulla descrizione. |
| Controllo del codice letto | nuovo | Sotto il campo il programma dice subito se il codice è un **EAN-13, EAN-8, UPC-A o GTIN-14 valido**, se la **cifra di controllo** non torna (la lettura è sbagliata: si legge di nuovo) o se il codice è **già usato** da un altro articolo, con il suo codice e la descrizione. La cifra di controllo sbagliata è solo un avviso: i codici interni del negozio si possono usare lo stesso. |
| Un codice, un articolo | nuovo | Prima due articoli potevano avere lo stesso codice a barre, e la lettura ne trovava uno a caso. Ora il salvataggio lo rifiuta e dice quale articolo ha già quel codice. Il controllo c'era già per i codici delle varianti. Negli archivi di prima due articoli con lo stesso codice restano modificabili (si controlla solo un codice nuovo o cambiato). L'importazione dei listini Metel non assegna un EAN che è già di un altro articolo; l'importazione degli articoli da file importa l'articolo senza quel codice e lo segnala. |
| Ricerca dei prodotti con la pistola | nuovo | Nella ricerca dei *Prodotti* si può sparare il codice. Un codice noto apre l'articolo. Un codice numerico (da 6 a 14 cifre, come EAN e UPC) che non c'è apre un articolo nuovo con quel codice a barre, pronto per la descrizione; una parola scritta male non crea niente. Se la ricerca scritta a mano trova un solo articolo, l'Invio lo apre. |
| Inventario con la pistola | completato | Il campo **Conteggio con lettore** c'era già, ma un codice sconosciuto dava solo un avviso. Ora il campo è pronto appena si apre l'inventario e dopo ogni lettura, con la scritta «Pronto: spara il codice con la pistola». Un codice che non è in anagrafica suona e apre la finestra **Codice a barre sconosciuto**: si crea l'articolo nuovo (descrizione, unità, IVA, prezzo, costo) o si assegna il codice a un articolo esistente. In tutti e due i casi la lettura si conta subito. Per sostituire il codice che un articolo ha già si chiede conferma. |
| Prova del lettore | nuovo | Nuova scheda **Impostazioni > Lettore e bilance**. *Prova il lettore* mostra esattamente cosa è arrivato, quanti caratteri, se c'era l'Invio finale, se la cifra di controllo è giusta e quale articolo ha quel codice. Spiega anche come impostare il lettore se qualcosa non va. |
| Bilance e GS1-128 | già presente | Le etichette delle bilance e il separatore GS1-128 erano nella scheda *Registratore di cassa*; ora sono in *Lettore e bilance*, insieme alla prova del lettore. |

## Verifiche

- **Test automatici**: tutti superati, 320 (erano 314). I nuovi:
  - la cifra di controllo di EAN-13, EAN-8, UPC-A e GTIN-14;
  - il codice a barre unico (anche contro i codici delle varianti) e il suo spostamento da un articolo a un altro; un archivio di prima con due articoli con lo stesso codice, che restano modificabili;
  - nella scheda dell'articolo nuovo, codice e Invio di seguito, come li manda la pistola: il codice entra nel campo, l'articolo non si salva, si scrive subito la descrizione; un codice già usato e uno con la cifra sbagliata danno l'avviso;
  - la ricerca dei prodotti con un codice noto, uno sconosciuto, una parola che trova un solo articolo e una scritta male, che non crea niente;
  - l'inventario: letture contate, codice sconosciuto trasformato in articolo nuovo o assegnato a uno esistente, sostituzione solo dopo la conferma, annullamento che non conta niente;
  - la prova del lettore, con e senza l'Invio finale.
- **Dimensioni**: la prova di tutte le schermate a 11 dimensioni (e quella a 57 larghezze) comprende ora l'inventario aperto, la finestra del codice sconosciuto nelle due schede e l'articolo nuovo con il codice letto.
- **Non provato con una pistola vera**: nelle prove la pistola è simulata con gli stessi eventi di tastiera che manda un lettore in modalità tastiera (le cifre e poi Invio, tutti di seguito). **Nessuna prova è stata fatta con un lettore fisico.** Prima dell'inventario conviene sparare qualche codice in *Impostazioni > Lettore e bilance > Prova il lettore*.
