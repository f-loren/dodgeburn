# Prove di colore sui RAW (C1, C2, C8)

Il nostro sviluppo di serie di un RAW contro quello di darktable 5.6.2 (SPEC §4 e §5). Il giudice è darktable di serie
(flusso scene-referred, sigmoide) con due cambi decisi in V2: bilanciamento del bianco «come scattato» e calibrazione
colore spenta. Uscita di tutti e due: Rec. 2020 lineare.

Due modi di lanciarle, con gli stessi numeri:

- **In CI e a mano, senza darktable**: `prove.py <cartella-raw> [<dodgeburn>]` confronta il nostro sviluppo con i
  **riferimenti ridotti** in `riferimenti/` (CLI compilata con `cargo build --release -p dodgeburn-cli`, librerie di
  `requirements.txt`, RAW scaricati con `scarica.sh <cartella>`). Esce con 1 se una soglia salta. La CI lo fa sui tre
  sistemi (passo «Prove di colore sui RAW pubblici» di `prove.yml`, circa mezzo minuto più lo scarico dei RAW, in cache).
- **Per rifare i riferimenti** (cambia darktable, cambia il nostro modo di sviluppare di proposito, si aggiunge un file):
  `prove.py --rigenera <cartella-raw> <cartella-di-lavoro>` su Linux con darktable 5.6.2 (repository OBS per
  Ubuntu 24.04), poi si committano `riferimenti/` e `sha256.txt` e si dice perché nella PR.

I pezzi:

- `dt.sh`: darktable-cli con l'XMP scritto da `xmp.py` (i moltiplicatori del bianco li dà `dodgeburn raw info`).
- `confronta.py` (C1, C8, C7; sette foto): il riferimento (`<raw>.npz`) è lo sviluppo di darktable già allineato al
  nostro al pixel (rawler e darktable ritagliano in modo diverso), ridotto 8 volte (media su blocchi, float16, circa
  1 MB), con la sua luminanza mediana, il ritaglio e lo spostamento. Il confronto dà la luminanza mediana (C8, senza
  pareggiare), il ΔE2000 mediano a esposizione pareggiata entro 0,03 EV (C1) e se l'orientamento, verticale o no, è
  quello di darktable (C7).
- `colorchecker.py` (C2, tre ColorChecker): il riferimento (`<raw>.json`) ha le 24 tacche di darktable, lette con i
  centri di V2; ΔE2000 sulle 24 tacche.
- `prove.py`: soglie (C1 ΔE sotto 2, C8 entro 0,1 EV, C2 sotto 2 e non peggiore di V2, C7 almeno due RAW verticali,
  tutti con l'orientamento di darktable; `mire1.cr2` lo prova già C2, perché le tacche sono alle coordinate di darktable), impronte, tabella nel riepilogo della CI.
- Impronte (sha256): `sha256.txt` per i RAW, `riferimenti/sha256.txt` per i riferimenti; se non tornano, le prove si
  fermano. `fonti.txt` dice da dove si scarica ogni RAW (commit fissati per i due repository GitHub). Nessun file è di
  Lorenzo.

I RAW, tutti pubblici: Nikon D500, D610 (`ESP_0352.NEF`), D3000, D200, Sony A7S e (verticale, orientamento EXIF 6) Sony
A450 `20170423_113243_A450_07665.ARW` e (verticale, 8) Canon EOS Digital Rebel XT `IMG_8728.CR2` da
<https://raw.pixls.us/data/>, `IMG_1967.CR2` e `IMG_2581.CR2` da colour-science/colour-checker-detection-examples-datasets
(cartella `detection`), `mire1.cr2` da darktable-org/darktable-tests (cartella `images`).

## Risultati (08/12/2026, cloud, darktable 5.6.2 senza OpenCL; i riferimenti vengono da qui)

| File | C8: luminanza mediana contro darktable | C1/C2: ΔE2000 mediano | soglia di V2 / SPEC |
|---|---|---|---|
| Sony A7S `DSC04125.ARW` | −0,004 EV | 0,24 | sotto 2 |
| Nikon D3000 `DSC_0009.NEF` | −0,008 EV | 0,13 | sotto 2 |
| Nikon D610 `ESP_0352.NEF` | +0,019 EV | 0,25 | sotto 2 |
| Nikon D500 | +0,007 EV | 0,22 | sotto 2 |
| Nikon D200 `pbs_7117.nef` | +0,003 EV | 0,16 | sotto 2 |
| Canon Rebel XT `IMG_8728.CR2` (verticale) | +0,008 EV | 0,24 | sotto 2 |
| Sony A450 `…A450_07665.ARW` (verticale) | +0,023 EV | 0,32 | sotto 2 |
| ColorChecker `mire1.cr2` | | 0,30 (grigi fino a 1,36) | non peggiore di 2,28 |
| ColorChecker `IMG_2581.CR2` | | 0,09 | non peggiore di 2,84 |
| ColorChecker `IMG_1967.CR2` | | 0,12 | non peggiore di 0,59 |

C8 chiede meno di 0,1 EV: tutti i file stanno sotto 0,03. Per arrivarci l'esposizione di serie dei RAW è quella di
darktable (+0,7 EV, meno la compensazione scritta nel file, più il suo scarto del nero): senza la compensazione
`IMG_2581` (scattata a −1 EV) usciva un EV più scura.

## Limiti

- Dieci file in tutto, di cui due verticali e tre ColorChecker; C1 dice «dieci file con quattro ritratti»: i ritratti di V2
  non sono pubblici, qui ci sono sette foto (due verticali).
- C7 provato su due orientamenti (EXIF 6 e 8, uno per verso); il capovolto (3) e gli specchiati non hanno un file pubblico
  provato. Un orientamento sbagliato fa saltare la prova perché cambia il ΔE (30 e oltre) o la forma dell'immagine.
- Il riferimento ridotto non vede ciò che si perde a 8 volte (grana, nitidezza): il colore e l'esposizione sì.
- Fatte su Linux (riferimenti) e in CI sui tre sistemi (confronto): lo sviluppo del RAW è tutto su CPU, non dipende dalla scheda grafica.
