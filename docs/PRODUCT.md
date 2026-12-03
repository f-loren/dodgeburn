# Product

<!-- impeccable:product-schema 1 -->

Fonte: `docs/INTENZIONI.md` (R1-R38) e `docs/SPEC-v0.1.md`, confermate da Lorenzo il 02-03/12/2026. Qui non c'è niente di nuovo: è il riassunto che serve a chi disegna.

## Platform

web

(Valore tecnico per gli strumenti di Impeccable: i mockup sono pagine HTML. L'app vera è un'app da scrivania, vedi Stack.)

## Stack

App da scrivania in Rust: interfaccia Slint 1.19 su wgpu, foto e controlli nella stessa superficie, uscita Display P3 (R23, R31, R32). Mac per primo, poi Windows e Linux (R1, R10). I mockup della fase 2 sono HTML statico, solo per decidere l'aspetto.

## Users

Una persona sola, fotografo per passione, al proprio computer (Mac mini M2 Pro con schermo esterno, MacBook Air M4). Sviluppa RAW da 10 a 24 MP di Nikon D610, D500, D200, D3000 e Sony A7S. Conosce Photomator e Pixelmator Pro e li considera il riferimento. Lavora in italiano.

## Product Purpose

Dodgeburn è un'app open source di fotoritocco: sviluppo RAW, livelli, maschere e ritocco in un'app sola. La v0.1 dimostra una foto dall'apertura all'esportazione: aprire una cartella, regolare, limitare una regolazione con una maschera, togliere un difetto con Ripara, esportare. Riesce se il colore è giusto, la risposta è immediata, l'originale non si tocca e Annulla copre tutto.

## Positioning

L'unica app aperta che mette insieme facilità ed estetica alla Photomator con livelli e maschere veri, su tre sistemi. La foto occupa tutta la finestra e i controlli sono pannelli di vetro sopra di lei; la fluidità è risposta immediata, non animazione.

## Operating Context

- Flusso della v0.1: cartella → striscia di miniature in basso → foto al centro → pannello delle regolazioni a destra → livelli e maschere → Ripara → esportazione (SPEC §2).
- Salvataggio automatico in un file accanto alla foto; nessun catalogo fino alla v0.2 (R35).
- Lavoro lungo e attento su una foto alla volta, spesso la sera, su schermo P3.

## Capabilities and Constraints

- Regolazioni v0.1: bilanciamento del bianco (temperatura, tinta, contagocce), luce (esposizione, contrasto, alte luci, ombre, luminosità, punto nero), colore (saturazione, vividezza), ritaglia e raddrizza.
- Livelli: di regolazione, di pixel, sette metodi di fusione, opacità. Testo nella v0.2 (R38).
- Maschere: sottomaschere che si sommano e si sottraggono: pennello, lineare, radiale, luminanza, colore, oggetto al clic (SAM 2.1), Seleziona soggetto (BiRefNet) (R36).
- Ripara: pennello sul difetto, attesa non modale, annullabile anche a metà.
- Esportazione: JPEG, TIFF e PNG, sRGB o Display P3, lato lungo, metadati.
- Nessun modello scaricato senza chiedere, con dimensione e licenza mostrate prima.
- L'originale non si scrive mai. Avviso fisso «modifiche non salvate» se la cartella è in sola lettura.
- Tutto in italiano. Un solo componente per tipo di controllo.
- Quasi nessuna animazione: scatti in 1-2 fotogrammi, pannello in circa 260 ms (misure su Photomator).
- Slint accetta texture a 8 bit; la sfocatura dietro i pannelli (`backdrop-blur`) è provata (V1).
- Aperto: tabelle dei cursori di Photomator (`parametri.md`) ancora nel progetto vecchio; intervalli e passi dei cursori nei mockup sono indicativi.

## Brand Commitments

- Nome: Dodgeburn (R6). Nessun logo ancora.
- Riferimento estetico e funzionale: Photomator e Pixelmator Pro, ma app nostra e originale (R15).
- Pannelli semitrasparenti con la foto sfocata dietro (passaggio.md §4).
- Licenza GPL 3 o successiva, open source pubblico, niente vendita (R4, R32).

## Evidence on Hand

- Prova V1 di Slint con vetro sfocato: `ricerca/f3-interfaccia/prove/slint/schermata.png`.
- Studio delle app esistenti: `ricerca/f6-app-esistenti/`.
- Le scansioni di Photomator e Pixelmator Pro (colori, misure, comportamento a 60 fps) stanno nel progetto vecchio e non sono qui.
- Foto di esempio: solo pubbliche, mai di Lorenzo.

## Product Principles

1. La foto prima di tutto: i controlli stanno sopra, non intorno.
2. Risposta immediata al posto dell'animazione.
3. Un solo modo per fare ogni cosa, poche scelte fisse e curate (E2, E3 di F6).
4. Niente che possa far perdere lavoro: originale intoccabile, Annulla su tutto, attese che si possono fermare.
5. Il colore dell'interfaccia non deve falsare il giudizio sul colore della foto.

## Accessibility & Inclusion

Ogni controllo ha un nome leggibile e risponde alla tastiera (L4, L5 della SPEC). Testo in italiano (L6).
