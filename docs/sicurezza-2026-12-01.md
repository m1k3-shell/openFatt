# Analisi di sicurezza di openFatt (1-2 dicembre 2026)

Prova condotta pensando come un attaccante, sul codice della versione 0.1.21: tredici moduli, circa 68.000 righe. Per ogni punto debole si descrive l'attacco, cosa ottiene chi lo porta a termine e la correzione. Ogni attacco corretto ha un test automatico che lo ripete e deve fallire (vedi «Verifiche»).

## Il punto chiave: l'archivio condiviso

Con più postazioni, il file `.gadb` sta in una cartella di rete che **ogni utente di Windows delle postazioni deve poter scrivere**. Chiunque abbia accesso a quella cartella può quindi modificare l'archivio con un qualunque programma per SQLite, senza passare da openFatt: utenti, impostazioni, documenti.

Ne seguono due regole, alla base delle correzioni:

1. **I permessi degli utenti di openFatt proteggono da un collega che usa il programma, non da chi apre il file.** Contro questo servono i permessi di Windows sulla cartella condivisa e la cifratura del disco (BitLocker).
2. **Nessun valore scritto nell'archivio deve bastare, da solo, a far succedere su un PC qualcosa di pericoloso.** Questo vale per:
   - avviare un programma;
   - scrivere file in una cartella qualsiasi;
   - mandare una password a un server;
   - spedire dati fuori dall'azienda.

   La decisione va confermata sul singolo computer e conservata fuori dall'archivio.

## Riepilogo

| ID | Gravità | Punto debole | Stato |
|---|---|---|---|
| A1 | Critica | Il programma del registratore di cassa indicato nell'archivio viene eseguito da ogni cassa | corretto |
| A2 | Alta | «Sola lettura» vale come «modifica» in quasi tutte le schermate; chi vede le Impostazioni può crearsi un amministratore | corretto |
| A3 | Alta | Creare un documento nuovo non controlla i permessi (un utente del solo banco può emettere fatture) | corretto |
| A4 | Alta | Cambiando nell'archivio il server PEC o email, la password salvata parte verso il server dell'attaccante | corretto |
| A5 | Alta | Notifiche SdI e fatture accettate da qualunque mittente PEC (ricevute di consegna false, fatture false) | corretto |
| A6 | Media | I report programmati si scrivono nella cartella indicata nell'archivio, anche su un PC esterno | corretto |
| A7 | Media | Nessun blocco per inattività e nessun «Esci»: una cassa lasciata aperta resta usabile | corretto |
| A8 | Media | Un archivio ricevuto da fuori può contenere istruzioni nascoste (trigger) che alterano i dati | corretto |
| A9 | Bassa | Una copia cifrata costruita ad arte può bloccare il programma durante il ripristino | corretto |
| A10 | Bassa | Il registro delle operazioni si può modificare senza che resti traccia | raccomandazione |
| A11 | Bassa | La chiave privata degli aggiornamenti è un file non protetto, senza chiave di riserva | raccomandazione |

## Dettaglio

### A1 — Esecuzione di programmi su tutte le casse (critica)

**Attacco.** Nelle impostazioni del registratore, scelte salvate nell'archivio condiviso, c'è il percorso dell'eseguibile dell'adattatore. Ogni cassa lo avvia alla chiusura dello scontrino. Chi modifica l'archivio indica `\\suopc\x\virus.exe` e il programma parte su ogni cassa a ogni vendita.

C'è anche una variante con il driver «Comandi a modelli»: indica come file dei comandi `...\Esecuzione automatica\avvio.cmd` e come modello un comando a piacere. Il file viene riscritto a ogni vendita e Windows lo esegue al prossimo accesso.

**Impatto.** Controllo completo di tutte le postazioni di cassa.

**Correzione.** Il collegamento al registratore va autorizzato **su ogni computer**: l'autorizzazione resta nella cartella delle preferenze di quel PC e non nell'archivio. Vengono fissati:
- l'intera configurazione del driver;
- l'impronta SHA-256 dell'eseguibile.

Se l'archivio cambia la configurazione, o se l'eseguibile viene sostituito, la cassa non lo avvia. La vendita resta registrata «da emettere», come per un errore del registratore. In *Impostazioni > Registratore* si vedono percorso e impronta, e un utente con permesso sulle Impostazioni può autorizzarli su quel PC.

L'autorizzazione vale per tutti i collegamenti tranne il manuale:
- adattatore (avvia un programma);
- comandi a modelli (scrive un file);
- registratore Epson in rete (manda le vendite a un indirizzo);
- simulatore, se la sua cartella non è quella dei documenti di openFatt: una cartella di rete estranea riceverebbe ogni vendita.

In più, il file dei comandi non può avere un'estensione eseguibile (.cmd, .bat, .exe, .ps1, .vbs, .js…, anche con un punto finale come `comandi.exe.`) né stare nelle cartelle di sistema o di avvio automatico.

Le casse già in uso autorizzano da sole, una volta sola, la configurazione che hanno al primo avvio della nuova versione, così il giorno dopo l'aggiornamento non si fermano. «Già in uso» si decide all'avvio, prima che il programma scriva le sue preferenze: un PC nuovo chiede sempre conferma.

### A2 — Permessi «sola lettura» non rispettati (alta)

**Attacco.** Il permesso di scrittura era controllato solo nell'elenco dei documenti e nel documento aperto. Nelle altre schermate (anagrafiche, articoli, banco, scadenzario, banca, IVA, magazzino, impostazioni) bastava poterle vedere per modificarle.

Le Impostazioni contengono la gestione degli utenti: un utente con sola lettura sulle Impostazioni poteva creare un nuovo utente amministratore e accedere con quello.

**Impatto.** Ogni utente con almeno la lettura delle Impostazioni poteva diventare amministratore.

**Correzione.** I permessi ora sono controllati **nell'archivio stesso**, non solo nelle schermate. Ogni operazione che modifica i dati verifica l'area a cui appartiene: anagrafiche, documenti per tipo, banco, pagamenti e prima nota, magazzino, fattura elettronica, impostazioni. Così un pulsante dimenticato in una schermata non apre più una scorciatoia.

Le operazioni consentite portano con sé i loro effetti in altre aree: lo scontrino scarica il magazzino e scrive la prima nota anche per chi ha solo il banco. Per modificare un documento esistente servono i permessi sia del suo tipo sia di quello nuovo, così una fattura non si cambia facendola passare per una vendita al banco.

Le operazioni avviate prima di «Esci» si concludono comunque: lettura e invio PEC, esito del registratore. Erano state autorizzate quando sono partite, e lasciarle a metà farebbe perdere notifiche o emettere due volte lo stesso scontrino. La riga di comando (importazioni) la usa chi ha già il file dell'archivio, quindi i permessi del programma non vi si applicano.

Gli utenti li crea, modifica ed elimina solo un amministratore. Un utente normale può cambiare soltanto la propria password, non i permessi né il ruolo.

### A3 — Documenti nuovi senza controllo dei permessi (alta)

**Attacco.** Aprendo un documento il programma verificava i permessi; creandone uno nuovo da «Nuovo», o modificando una copia, no. Un utente abilitato solo al banco poteva creare ed emettere fatture o documenti d'acquisto e mandarle allo SdI.

**Correzione.** Controllo in tutte le vie d'ingresso:
- nuovo documento e documento duplicato o trasformato, secondo il tipo;
- invio e ricezione PEC (fattura elettronica);
- incassi e pagamenti (contabilità);
- prove di connessione PEC ed email (impostazioni);
- nell'archivio, ogni salvataggio, emissione, annullamento ed eliminazione del documento secondo il suo tipo.

### A4 — Furto della password PEC ed email (alta)

**Attacco.** La password della PEC sta nel Gestore credenziali di Windows, cercata con l'indirizzo email. Il server a cui collegarsi, però, è scritto nell'archivio. Chi modifica l'archivio sostituisce `imaps.pec.aruba.it` con un server suo, che ha un certificato valido per il proprio dominio. Alla prossima lettura della posta il programma gli consegna la password. Lo stesso valeva per la casella email dei solleciti.

**Impatto.** Accesso alla casella PEC dell'azienda: si possono leggere le fatture e spedire PEC a nome dell'azienda.

**Correzione.** La password salvata è legata, su quel PC, ai server con cui è stata usata. Se l'archivio indica server diversi, la password salvata non viene usata: il programma avvisa che il server è cambiato e la chiede di nuovo. La finestra che chiede la password dice a quali server verrà mandata, così un cambio di indirizzo **e** di server insieme non passa inosservato.

### A5 — Notifiche SdI e fatture false via PEC (alta)

**Attacco.** Chiunque abbia una PEC può scrivere alla casella dell'azienda. Il programma acquisiva gli allegati con nome da notifica SdI o da fattura senza guardare il mittente.

- **Ricevuta di consegna falsa**: la fattura risulta consegnata mentre lo SdI l'aveva scartata. L'azienda crede di aver fatturato e il cliente non riceve nulla.
- **Scarto falso**: la fattura risulta scartata e si rischia di emetterla due volte.
- **Fattura fornitore falsa**: compare tra le fatture ricevute come se fosse passata dallo SdI.

**Correzione.**
- Si acquisisce in automatico solo ciò che arriva **dallo SdI**. Il mittente si legge dalla certificazione del gestore PEC (`daticert.xml`, compilato dal gestore e non da chi scrive; in mancanza, il «Per conto di:» della busta del gestore). Il messaggio deve essere davvero di posta certificata (`X-Trasporto: posta-certificata`): le email normali arrivate nella casella non bastano.
- Gli altri messaggi con allegati da fattura non vengono buttati. I file finiscono in `Documenti\openFatt\Da controllare`, segnati come scaricati da Internet, e una finestra spiega cosa è successo. Se sono legittimi si importano a mano da *Fatture elettr. > Importa*.
- Una notifica il cui IdentificativoSdI è diverso da quello già ricevuto per quella fattura viene rifiutata: lo SdI ne assegna uno solo per file.

### A6 — Report programmati verso una cartella esterna (media)

**Attacco.** All'apertura dell'archivio, i report programmati scrivono nella cartella indicata nell'archivio:
- prima nota;
- registri IVA;
- pacchetto di tutte le fatture.

Chi la cambia in `\\suopc\condivisa` riceve i dati contabili a ogni scadenza. Per di più, collegandosi a quella cartella Windows gli invia l'impronta della password di rete dell'utente.

**Correzione.** Ogni cartella dei report va autorizzata sul singolo computer. Una cartella cambiata nell'archivio non viene usata finché non la si conferma su quel PC: si controlla e si salva in *Strumenti > Operazioni di fine anno > Report programmati*. Come per il registratore, i PC già in uso accettano una volta sola le cartelle che hanno al primo avvio della nuova versione.

### A7 — Postazione lasciata aperta (media)

**Attacco.** Non c'era modo di uscire né di bloccare il programma. Una cassa o un PC d'ufficio rimasto acceso con l'amministratore collegato era usabile da chiunque passasse.

**Correzione.**
- **Esci** in basso a destra, accanto al nome dell'utente collegato: blocca il programma e chiede di nuovo nome e password.
- **Blocco automatico** dopo un periodo di inattività: predefinito 15 minuti, regolabile su ogni PC in *Impostazioni > Dati, utenti e postazioni* (5, 10, 15, 30, 60 minuti o mai).
- Mentre il programma è bloccato l'archivio non accetta modifiche.

Se rientra lo stesso utente, ritrova il lavoro aperto (documento in modifica, scontrino). Se accede un utente diverso, il documento lasciato aperto si chiude e le schermate ripartono pulite: nessuno continua il lavoro di un altro con il suo nome.

### A8 — Archivio con istruzioni nascoste (media)

**Attacco.** Un archivio `.gadb` ricevuto da fuori, per esempio da un consulente o in una «copia» per posta, può contenere trigger SQL. Sono istruzioni che il database esegue da solo a ogni modifica, per esempio per cambiare l'IBAN su ogni fattura salvata.

**Correzione.**
- All'apertura il programma attiva la modalità difensiva di SQLite.
- Controlla trigger e viste: quelli che non sono suoi, o che sono stati modificati, vengono rimossi e ricreati com'erano, e l'operazione resta nel registro.

### A9 — Copia cifrata costruita ad arte (bassa)

**Attacco.** Il numero di giri della derivazione della chiave era letto dal file della copia, senza limiti: un file preparato con quattro miliardi di giri bloccava il programma durante il ripristino.

**Correzione.** Si accettano solo valori ragionevoli.

### A10 — Registro delle operazioni modificabile (raccomandazione)

Il registro di chi ha fatto cosa sta nell'archivio: chi apre il file con un altro programma può cancellarne le righe. Per renderlo verificabile si può concatenare ogni riga alla precedente con un'impronta, così una riga tolta o cambiata si vede.

### A11 — Chiave degli aggiornamenti (raccomandazione)

La firma degli aggiornamenti è solida (vedi sotto), ma tutto dipende da un solo file: `chiave-aggiornamenti\openfatt-firma.key`, non protetto da password. Se un virus lo copia dal PC di sviluppo, può distribuire un «aggiornamento» a tutti i clienti. Consigli:
- tenerla su una chiavetta cifrata o su un token, collegata solo per firmare;
- aggiungere al programma una **seconda chiave pubblica di riserva**, conservata offline, per poter sostituire la prima se fosse compromessa.

## Verifiche

**299 test automatici, tutti superati**, collaudo completo compreso. Gli undici nuovi rifanno gli attacchi e controllano che falliscano:

| Attacco | Test |
|---|---|
| A1 programma estraneo, eseguibile sostituito, PC nuovo (anche dopo che il programma ha scritto le sue preferenze), simulatore verso una cartella di rete, Epson | `registratore_cambiato_nell_archivio_non_parte`, `pc_nuovo_chiede_conferma`, `pc_nuovo_resta_nuovo_anche_dopo_le_preferenze` |
| A1 file dei comandi .cmd, .bat, .exe. (punto finale), cartella di avvio | `file_dei_comandi_pericolosi_rifiutati` |
| A2 e A3 sola lettura, utente che si crea un amministratore o si allarga i permessi, fattura creata, emessa o «travestita» da vendita al banco, modifiche senza accesso | `i_permessi_valgono_nell_archivio` |
| A4 password PEC verso un altro server | `password_legata_al_server` |
| A5 PEC falsa di un estraneo, email normale, busta senza certificazione | `notifiche_false_non_risultano_dallo_sdi`, `pec_non_dallo_sdi_in_quarantena` |
| A5 scarto falso con un altro IdentificativoSdI | `f11_duplicate_notification_is_ignored` |
| A6 cartella dei report cambiata | `cartelle_dei_report` |
| A8 archivio con trigger e vista estranei e trigger del programma riscritto | `archivio_con_trigger_nascosti` |
| A9 copia cifrata con quattro miliardi di giri | `giri_fuori_misura_rifiutati_subito` |

I test hanno trovato due casi in più, ora coperti:
- `comandi.exe.` con il punto finale, che Windows esegue come `.exe`;
- una fattura salvata come «vendita al banco» passava il controllo del tipo salvato, perché il secondo controllo era annidato nel primo. Ora le aree si controllano tutte insieme.

La revisione del lavoro ha trovato altri punti, corretti prima di chiudere:
- un PC nuovo risultava «già in uso» appena il programma scriveva le sue preferenze;
- il blocco per inattività non scattava riaprendo la finestra dopo ore;
- lavori PEC e scontrini in corso al momento di «Esci» andavano persi;
- l'emissione e il ritorno in bozza dei documenti non passavano dal controllo.

Prova a vista: con l'archivio modificato per avviare `C:\Users\Public\aggiornamento-cassa.exe`, *Impostazioni > Registratore di cassa* mostra l'avviso, il percorso, l'impronta e il pulsante *Autorizza su questo computer*. Alla chiusura dello scontrino non parte nulla: la vendita resta registrata con l'errore del registratore, da emettere da *Vendite* dopo l'autorizzazione.

## Limiti che restano

- **Fiducia al primo uso.** Sulle postazioni già in uso prima dell'aggiornamento vengono accettati una volta, al primo avvio della nuova versione, la configurazione del registratore, le cartelle dei report e i server delle password. Se un attaccante li avesse già cambiati prima dell'aggiornamento, verrebbero accettati. Conviene controllarli dopo l'aggiornamento (vedi sotto). Un PC nuovo invece non si fida mai: chiede conferma.
- **Copie di cortesia e solleciti** partono solo su comando dell'utente, verso l'email dell'anagrafica. Chi può modificare l'archivio può cambiare quell'indirizzo: è un caso del limite qui sotto.
- **La firma della busta PEC non viene verificata crittograficamente.** Il mittente certificato si legge da `daticert.xml` e dalle intestazioni del gestore, che un estraneo non può scrivere passando dalla rete PEC. Il gestore firma però anche la busta (`smime.p7s`), e verificare quella firma renderebbe il controllo indipendente dal gestore della propria casella. È un possibile passo successivo.
- **Chi può scrivere il file dell'archivio può comunque cambiare i dati** (importi, anagrafiche, utenti): i permessi di openFatt non lo fermano. Lo fermano solo i permessi della cartella condivisa e la cifratura del disco.

## Difese già solide (verificate)

- **Aggiornamenti**:
  - manifesto firmato Ed25519;
  - mai una versione precedente;
  - nome del file controllato;
  - installatore scaricato solo da `github.com/m1k3-shell/openFatt`;
  - impronta ricontrollata subito prima dell'avvio;
  - installazione per utente, senza diritti di amministratore.
- **SQL**: tutte le interrogazioni usano parametri; i pochi frammenti composti sono costanti o segnaposto.
- **XML**: nessuna DTD né entità esterne (fatture, notifiche, estratti conto, NSO).
- **Numeri**: una fattura ricevuta con quantità e prezzi giganti (79.228.162.514.264.337.593.543.950.335) si importa, si stampa e si registra senza bloccare il programma. È stato provato davvero.
- **File ricevuti**:
  - gli allegati pericolosi non si aprono;
  - i file aperti sono segnati come scaricati da Internet;
  - i nomi dei file temporanei sono ripuliti;
  - i file si aprono con ShellExecute, senza passare dal prompt dei comandi.
- **Collegamenti**: il link di tracciamento del corriere deve iniziare con https://, e il numero di spedizione è codificato.
- **Segreti**: PEC, email, negozio online e copie WebDAV hanno le password nel Gestore credenziali di Windows. Le destinazioni delle copie di sicurezza sono nelle preferenze del PC, non nell'archivio.
- **Rete**: TLS sempre verificato; negozio online solo in https.
- **Password degli utenti**:
  - PBKDF2-SHA256 a 600.000 giri;
  - confronto a tempo costante;
  - stessa risposta per utente inesistente o password sbagliata;
  - attesa crescente dopo tre errori.
- **Esportazioni CSV**: le formule nei nomi vengono neutralizzate.
- **Pagamenti ai fornitori**: l'IBAN dei bonifici viene dall'anagrafica e non dalla fattura ricevuta, quindi una fattura falsa da sola non devia i pagamenti.

## Cosa fare sui computer dei clienti

1. **Cartella condivisa**: dare accesso solo agli account Windows delle postazioni che usano openFatt (permessi NTFS e di condivisione), non a «Everyone».
2. **BitLocker** sui PC e sul server o NAS dove sta l'archivio. Le copie di sicurezza esterne vanno cifrate (opzione già presente).
3. **Account Windows separati** con password per ogni persona, e utenti openFatt attivati appena c'è più di una persona.
4. Dopo l'aggiornamento:
   - in *Impostazioni > Registratore di cassa* controllare che percorso e impronta dell'adattatore siano quelli attesi;
   - in *Impostazioni > PEC* controllare i server;
   - in *Strumenti > Operazioni di fine anno > Report programmati* controllare le cartelle.
5. Su un PC nuovo che apre un archivio esistente: autorizzare il registratore in *Impostazioni > Registratore di cassa* prima del primo scontrino, e salvare i report programmati se si vogliono preparare da quel PC.
