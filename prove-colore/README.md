# Prove di colore sui RAW (C1, C2, C8)

Il nostro sviluppo di serie di un RAW contro quello di darktable 5.6.2 (SPEC §4 e §5). Il giudice è darktable di serie
(flusso scene-referred, sigmoide) con due cambi decisi in V2: bilanciamento del bianco «come scattato» e calibrazione
colore spenta. Uscita di tutti e due: Rec. 2020 lineare.

- `dt.sh`: darktable-cli con l'XMP scritto da `xmp.py` (i moltiplicatori del bianco li dà `dodgeburn raw info`).
- `confronta.py` (C1 e C8, cinque foto): allinea i due sviluppi al pixel (rawler e darktable ritagliano in modo diverso),
  confronta la luminanza mediana (C8, senza pareggiare) e il ΔE2000 mediano sull'immagine ridotta 8 volte, a esposizione
  pareggiata entro 0,03 EV (C1).
- `colorchecker.py` (C2, tre ColorChecker): ΔE2000 sulle 24 tacche, con i centri letti da V2.
- `esegui.sh`: li lancia tutti. `sha256.txt` ha le impronte dei file; nessuno è di Lorenzo.

I RAW, tutti pubblici: Nikon D500, D610 (`ESP_0352.NEF`), D3000, D200 e Sony A7S da <https://raw.pixls.us/data/>,
`IMG_1967.CR2` e `IMG_2581.CR2` da colour-science/colour-checker-detection-examples-datasets (cartella `detection`),
`mire1.cr2` da darktable-org/darktable-tests (cartella `images`).

## Risultati (07/12/2026, cloud, darktable 5.6.2 senza OpenCL)

| File | C8: luminanza mediana contro darktable | C1/C2: ΔE2000 mediano | soglia di V2 / SPEC |
|---|---|---|---|
| Sony A7S `DSC04125.ARW` | −0,004 EV | 0,24 | sotto 2 |
| Nikon D3000 `DSC_0009.NEF` | −0,008 EV | 0,13 | sotto 2 |
| Nikon D610 `ESP_0352.NEF` | +0,019 EV | 0,25 | sotto 2 |
| Nikon D500 | +0,007 EV | 0,22 | sotto 2 |
| Nikon D200 `pbs_7117.nef` | +0,003 EV | 0,16 | sotto 2 |
| ColorChecker `mire1.cr2` | | 0,30 (grigi fino a 1,36) | non peggiore di 2,28 |
| ColorChecker `IMG_2581.CR2` | | 0,09 | non peggiore di 2,84 |
| ColorChecker `IMG_1967.CR2` | | 0,12 | non peggiore di 0,59 |

C8 chiede meno di 0,1 EV: tutti i file stanno sotto 0,02. Per arrivarci l'esposizione di serie dei RAW è quella di
darktable (+0,7 EV, meno la compensazione scritta nel file, più il suo scarto del nero): senza la compensazione
`IMG_2581` (scattata a −1 EV) usciva un EV più scura.

## Limiti

- Dieci file con quattro ritratti, come dice C1: qui ce ne sono cinque, i ritratti di V2 non sono pubblici.
- La CI non gira queste prove (servono darktable e i RAW): si lanciano a mano con `esegui.sh`. I riferimenti ridotti da
  conservare con le impronte, per girare sui tre sistemi, sono un lavoro a parte.
- Fatte solo su Linux: lo sviluppo del RAW è tutto su CPU, non dipende dalla scheda grafica.
