# Dodgeburn: DESIGN

Fase: 2 · Skill: manutenzione-progetto (2026-11-28), direzione-visiva (2026-11-18), impeccable (esterna), frontend-design (esterna), apple-hig (1.0.0).
03/12/2026 · thread «Disegnare le schermate di Dodgeburn». Vale per la v0.1 (`docs/SPEC-v0.1.md`). Nessun codice dell'app.

## 1. Direzione

Scelta da Lorenzo il 03/12/2026 fra tre proposte (`design/direzioni/confronto.png`): **«Classico» con i cursori di «Zone»**, nelle sue parole «un C con i cursori di B, ovvero i colori e le tacchette».

- I controlli sono pannelli di vetro scuro, non una cornice. Senza zoom la foto sta intera nello spazio libero fra pannelli, barra e striscia e nessun comando la copre (R42, 05/12); solo ingrandendo un dettaglio la foto passa sotto i pannelli, che restano di vetro proprio per questo.
- L'aspetto è lo standard della categoria, quello di Photomator e Pixelmator Pro, eseguito con cura: niente tratti decorativi propri.
- L'unico pezzo nostro è il cursore: la traccia mostra i toni o i colori che il cursore tocca, con le tacchette sotto.
- Tema solo scuro. Si lavora la sera su uno schermo P3 e un'interfaccia chiara o colorata falsa il giudizio sul colore della foto. Un tema chiaro non è previsto nella v0.1.

Scartate: «Provino» (giallo da matita grassa, cursori a righello, striscia con numeri di fotogramma) e «Zone» intera (interfaccia senza alcun colore d'accento).

## 2. Riferimenti visti

- Prova V1 di Slint con il vetro sfocato: `ricerca/f3-interfaccia/prove/slint/schermata.png`.
- Photomator e Pixelmator Pro: valgono le misure riportate in `passaggio.md` §3. Le scansioni del 03-04/11 (colori, misure, tabelle dei cursori) stanno ancora nel progetto vecchio e non sono state viste in questo thread.
- Foto dei mockup: pubbliche, da Unsplash, elenco e autori in `design/foto/crediti.txt`. Mai foto di Lorenzo.

## 3. Valori

Stanno tutti in `design/src/dodgeburn.css`, in cima. Nell'app andranno in un solo file di tema di Slint, convertiti per l'uscita Display P3 (R23): nessun colore o misura scritti a mano nei componenti.

### Colori

| Nome | Valore (sRGB) | Uso |
|---|---|---|
| fondo | `#1e1e1e` | finestra dove la foto non arriva |
| vetro | `rgba(34,34,36,.78)` su sfocatura 40 px | pannelli, barre, striscia |
| vetro pieno | `rgba(28,28,30,.92)` su sfocatura 40 px | menu, fogli, avvisi, pillole di attesa |
| giunto | `rgba(255,255,255,.10)` | bordo dei pannelli e separatori |
| giunto forte | `rgba(255,255,255,.18)` | bordo di miniature e pulsanti senza fondo |
| testo | bianco al 94% | valori, nomi, titoli |
| testo 2 | bianco al 72% | etichette |
| testo 3 | bianco al 55% | valori a zero, scorciatoie |
| campo | bianco all'8% | menu a comparsa, campi |
| campo attivo | bianco al 15% | pulsante premuto, riga sotto il puntatore |
| accento | `#006edb` | fondi con testo bianco: pulsante principale, riga selezionata, voce di menu (4,9:1) |
| accento linea | `#4aa3ff` | anello di selezione e di fuoco, maniglie del ritaglio |
| maschera | `#ff3b30` al 50% | velo della maschera sulla foto, segno «sottrae» |
| avviso | `#ffb020` | solo icone e stato «modifiche non salvate» |
| errore | `#ff6961` | solo il rifiuto del foglio di esportazione e il guasto della pillola |

Regole: un solo accento, usato per ciò che è selezionato o principale. Il rosso è la maschera (`#ff3b30` al 50% sulla foto) e, più chiaro, il rifiuto o il guasto dell'esportazione. L'ambra è solo un avviso. Il vetro è scuro quanto basta perché il testo regga 4,5:1 anche sopra una zona bianca della foto; nell'app va verificato con una foto tutta bianca.

### Carattere

Inter (licenza OFL), incluso nell'app: lo stesso su Mac, Windows e Linux, così le catture automatiche dei tre sistemi sono confrontabili (G1 della SPEC). Differenza voluta rispetto alle linee guida Apple, che vorrebbero il carattere di sistema.

| Ruolo | Corpo | Peso |
|---|---|---|
| titolo di foglio o avviso | 15 px | 650 |
| testo, nomi, valori | 12,5 px | 400, 500 per valori e nomi |
| titolo di pannello e di blocco | 12,5 px | 650 |
| etichette secondarie, dati di scatto | 11 px | 400 |
| avvio: nome dell'app | 30 px | 650 |

Cifre tabulari ovunque. Virgola decimale italiana, segno meno vero (−), punto per le migliaia. Niente maiuscolo per le etichette.

### Misure

- Base 2 px. Margine interno dei pannelli 14 px, distanza fra pannelli e dal bordo della finestra 8 px.
- Altezza di riga 28 px (minimo per il puntatore su Mac), riga di livello 44 px, riga di sottomaschera 34 px.
- Raggi: pannello 12 px, barre e striscia 10 px, controllo 6 px, miniatura 5 px (3 px nei livelli).
- Ombra unica dei pannelli: `0 12px 32px -8px rgba(0,0,0,.45)`.
- Pannello Livelli 280 px, pannello Regolazioni 304 px, barra in alto 44 px, barra di contesto 40 px, striscia 80 px con miniature 90 × 60.
- Icone: Lucide (licenza ISC), tratto 1,6 su 16 px. Gli SF Symbols non si possono usare fuori dai sistemi Apple.

## 4. Componenti

Uno per tipo, come chiede la SPEC §3.9.

- **Cursore.** Riga con etichetta a sinistra e valore a destra; sotto, traccia alta 6 px che mostra che cosa cambia (blu-ambra per la temperatura, verde-magenta per la tinta, dal nero al bianco per l'esposizione, solo i toni scuri per le ombre, e così via); sotto ancora 21 tacchette, una lunga ogni cinque; indice bianco largo 4 px. Valore a zero in testo 3, valore cambiato in testo pieno. Doppio clic riporta a zero, le frecce muovono di un passo, il valore si può scrivere. Dove non c'è un tono o un colore da mostrare (opacità, dimensione, morbidezza, flusso, qualità, angolo) la traccia è neutra. Forma compatta in linea nelle barre di contesto, con cinque tacchette. Nota: nella proposta «Zone» vista da Lorenzo le tacchette non c'erano; qui sono quelle di «Provino» messe sotto la traccia.
- **Pulsante.** Principale (fondo accento), normale (campo attivo), senza fondo con bordo (azione secondaria in un foglio). Solo icona: 28 × 28, sempre con nome per l'accessibilità.
- **Selettore a segmenti** per scelte brevi che si escludono (strumenti, formato, profilo, metadati).
- **Menu a comparsa** per scelte lunghe (fusione, rapporto, lato lungo, bilanciamento predefinito).
- **Riga di livello**: occhio, miniatura, nome e riga secondaria, miniatura della maschera. Il livello di base ha il lucchetto al posto dell'occhio.
- **Riga di sottomaschera**: cerchio «somma» o «sottrae» (il secondo pieno, in rosso maschera), icona del tipo, nome, anteprima.
- **Pillola di attesa**: indicatore, forma neutra («Riparazione in corso…»), pulsante «Ferma». Non blocca niente. Sta sempre nello stesso posto, al centro sopra la striscia, così non copre il punto in cui si lavora. Stessa forma per Seleziona soggetto e per l'esportazione.
- **Avviso fisso**: striscia di vetro pieno sotto la barra in alto, con icona ambra; resta finché dura la causa. Se c'è anche la barra di contesto, l'avviso sta sopra e la barra scende sotto di lui (schermata 09).

## 5. Schermate

Finestra di riferimento 1440 × 900. Sorgenti in `design/mockup/`, catture in `design/catture/`, tavola d'insieme `design/catture/tavola.png`.

| n | File | Che cosa mostra | SPEC |
|---|---|---|---|
| 01 | `01-regola` | schermata principale: Livelli, barra, Regolazioni con istogramma, striscia | §2, §3.2 |
| 02 | `02-maschere` | livello di regolazione con Soggetto meno Pennello, velo rosso, barra del pennello | §3.3, §3.4 |
| 03 | `03-menu-maschere` | i sette tipi di sottomaschera | §3.4 |
| 04 | `04-modello` | richiesta prima di scaricare un modello, con dimensione e licenza | §3.4, L10, F7 |
| 05 | `05-ripara` | toppa in calcolo con «Ferma», sorgente collegata, cursori ancora usabili | §3.5, T3 |
| 06 | `06-ritaglia` | riquadro con terzi, rapporto, rotazione di 90°, angolo | §3.2 |
| 07 | `07-esporta` | foglio di esportazione | §3.8 |
| 08 | `08-avvio` | nessuna cartella aperta, cartelle recenti | §2 |
| 09 | `09-sola-lettura` | caso peggiore: nomi lunghi, «modifiche non salvate», «fotocamera non provata» | §3.1, §3.7, F9 |

Impianto, uguale in ogni schermata:

- **Sinistra, Livelli.** Albero dei livelli; sotto, fusione e opacità del livello scelto; sotto ancora, la sua maschera con le sottomaschere. In fondo, nome della cartella e numero di foto.
- **Destra, Regolazioni** del livello scelto: istogramma, dati di scatto, poi i blocchi Bilanciamento del bianco, Luce, Colore. Su un livello di regolazione temperatura e tinta partono da zero perché sono scarti.
- **In alto.** Nome del file e stato del salvataggio, strumenti (Regola, Ritaglia, Ripara), Annulla e Ripeti, Mostra originale, zoom, Esporta.
- **Barra di contesto**, sotto la barra in alto: le opzioni dello strumento attivo, e solo quelle. È l'unico posto dove compaiono.
- **In basso, striscia** delle foto della cartella. Le foto modificate hanno un piccolo segno in basso a destra.

Barra dei menu del Mac (non disegnata, da costruire): File (Apri cartella, Esporta), Modifica (Annulla, Ripeti), Livello (Nuovo livello di regolazione, Aggiungi immagine, Duplica, Elimina), Maschera (i sette tipi, Mostra maschera), Vista (Mostra originale, zoom, Nascondi pannelli con Tab), Finestra, Aiuto. Ogni comando delle schermate deve esistere anche lì.

## 6. Movimento

Quasi nessuno, come misurato su Photomator (`passaggio.md` §3): la fluidità è la risposta immediata.

- Si anima: comparsa e scomparsa di pannelli, menu, fogli e pillole, in 150-250 ms con uscita rallentata; l'indicatore di attesa.
- Non si anima: la foto mentre si trascina un cursore, il cambio di foto, il cambio di strumento, i valori.
- Con «Riduci movimento» attivo restano solo dissolvenze.

## 7. Testi

Italiano, frasi normali con l'iniziale maiuscola solo alla prima parola. I pulsanti dicono l'azione («Scarica», «Non scaricare», «Esporta», «Ferma», «Fine»). Su Mac «clic», mai «tocca». I testi di stato non parlano in prima persona. Gli avvisi dicono che cosa è successo e che cosa si può fare: «Modifiche non salvate. La cartella è in sola lettura: puoi continuare a lavorare ed esportare in un'altra cartella.»

## 8. Vietato

- Colori o misure scritti nei componenti invece che nel tema.
- Un secondo accento, sfumature decorative, testo in maiuscoletto sopra i titoli, numeri di sezione.
- Finestre modali per ciò che può aspettare in una pillola o stare in un pannello. Sono fogli solo l'esportazione e le conferme che non si possono rimandare.
- Opzioni di uno strumento fuori dalla barra di contesto.
- Icone senza nome leggibile, controlli sotto 28 × 28.
- Animare la foto.

## 9. Differenze volute e punti da verificare nell'app

- La SPEC (L10) dice «Sì e No» per lo scaricamento del modello: i pulsanti sono «Scarica» e «Non scaricare», che dicono la stessa cosa nominando l'azione.
- Carattere incluso al posto di quello di sistema (vedi sopra).
- Dimensione e provenienza del modello nella schermata 04 sono d'esempio; anche intervalli e passi dei cursori lo sono, finché non arrivano le tabelle di Photomator (`parametri.md`).
- Non disegnati, con la loro collocazione: nel foglio di esportazione, per TIFF e PNG la riga «Qualità» diventa «Profondità» con i segmenti 8 bit e 16 bit (S8); se la destinazione coincide con l'originale, il foglio lo rifiuta con una riga rossa sotto «Salva in» e «Esporta» resta spento (F2); un livello di pixel scelto mostra sulla foto un riquadro con otto maniglie e una per ruotare, come quello del ritaglio (§3.3, L8); «Mostra originale» tenuto premuto mostra la foto senza livelli.
- Foglio di esportazione nell'app (27/12, scelte provvisorie di Claude da riconfermare): «Qualità» è il cursore di sempre a tutta larghezza (etichetta e valore sopra la traccia, non nella colonna delle etichette); la riga rossa del rifiuto usa un rosso più chiaro (`errore`) perché regge sul vetro scuro; «Esporta» diventa «Sostituisci» e la riga sotto «Salva in» è ambra quando il file c'è già; dopo un'esportazione riuscita la pillola dice «Esportata: nome» per sei secondi, un guasto resta con «Chiudi»; con Ritaglia aperto, «Esporta…» applica il riquadro come lasciando lo strumento. Esc chiude il foglio e Invio esporta; gli altri controlli del foglio non si raggiungono ancora con Tab.
- Altre scene non disegnate: stati dei controlli (puntatore sopra, premuto, fuoco, valore in scrittura), tema chiaro (non previsto), finestra più stretta di 1100 px (i pannelli laterali si devono poter nascondere, da decidere come), pillola di esportazione in corso, avvisi «file accanto illeggibile» e «GPU non adatta» (stessa forma dell'avviso fisso).
- Revisione a occhi freschi fatta una volta (revisore di Impeccable) e otto correzioni applicate; non c'è stato un secondo giro. DESIGN.md scritto a mano, senza il documentatore di Impeccable.
- La prova con testo grande (+25%) è stata fatta sui mockup 02, 07 e 09 e regge; nell'app va rifatta.
- Da verificare su Slint: sfocatura a 40 px sopra la foto a 60 Hz mentre si trascina un cursore; tracce a sfumatura dei cursori; bande nelle sfumature a 8 bit.

## 10. Come rifare i mockup

```
cd design
python3 src/build.py              # scrive mockup/*.html
node src/shot.js mockup/*.html --scale 2    # scrive catture/*.png (serve Playwright)
```
