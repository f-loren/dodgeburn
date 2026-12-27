# dodgeburn

Fotoritocco open source per Mac, Windows e Linux: sviluppo RAW, livelli e maschere su GPU.

Stato: v0.1 in costruzione. L'app apre una cartella di RAW, JPEG, PNG e TIFF, sviluppa la foto sulla GPU mentre si
muovono i cursori, ritaglia e raddrizza, annulla e ripete, e salva le modifiche in un file XMP accanto alla foto.
Livelli e maschere ci sono nel motore ma non ancora nella finestra (il pannello Livelli mostra solo la base);
mancano Ripara e le maschere con i modelli. «Esporta…» dalla finestra scrive JPEG, TIFF e PNG con le regolazioni e il ritaglio della foto (sRGB o Display P3, lato lungo, metadati); i livelli non ci sono ancora.
Senza argomenti l'app parte con foto pubbliche d'esempio (`crates/dodgeburn-app/demo/`).
Aspetto: `docs/DESIGN.md`; prima schermata: `docs/riferimenti/01-regola.png` (mockup) e `01-regola-app.png` (cattura del 03/12).

## Parti

| crate | che cosa è |
|---|---|
| `dodgeburn-motore` | libreria Rust su wgpu, senza interfaccia (una prova fa fallire `cargo test` se dipende da Slint) |
| `dodgeburn-cli` | il motore senza finestra, per le prove automatiche: `dodgeburn info`, `dodgeburn esporta <foto> <uscita>`, `dodgeburn raw info <file>` |
| `dodgeburn-app` | la finestra, in Slint: l'unica parte che conosce l'interfaccia |

## Provare

```
cargo test --workspace
cargo run -p dodgeburn-cli -- prova quadro.png
cargo run -p dodgeburn-app -- <foto o cartella>
```

`DODGEBURN_SOFTWARE=1` chiede la GPU software (lavapipe su Linux, WARP su Windows). Su Linux servono
`libfontconfig1-dev` e `libxkbcommon-dev`; per la GPU software anche `mesa-vulkan-drivers`.
Le azioni di GitHub (`.github/workflows/prove.yml`) fanno compilazione, prove e una cattura su ciascun sistema.

## Licenza

GPL 3 o successiva (vedi `LICENSE`).
