# dodgeburn

Fotoritocco open source per Mac, Windows e Linux: sviluppo RAW, livelli e maschere su GPU.

Stato: scheletro vuoto, nessuna funzione dell'app. Serve a provare che compilazione e prove automatiche
reggono sui tre sistemi (wgpu 30 e Slint 1.19, con GPU software nelle azioni di GitHub).

## Parti

| crate | che cosa è |
|---|---|
| `dodgeburn-motore` | libreria Rust su wgpu, senza interfaccia (una prova fa fallire `cargo test` se dipende da Slint) |
| `dodgeburn-cli` | il motore senza finestra, per le prove automatiche: `dodgeburn info`, `dodgeburn prova <file.png>` |
| `dodgeburn-app` | la finestra, in Slint: l'unica parte che conosce l'interfaccia |

## Provare

```
cargo test --workspace
cargo run -p dodgeburn-cli -- prova quadro.png
cargo run -p dodgeburn-app
```

`DODGEBURN_SOFTWARE=1` chiede la GPU software (lavapipe su Linux, WARP su Windows). Su Linux servono
`libfontconfig1-dev` e `libxkbcommon-dev`; per la GPU software anche `mesa-vulkan-drivers`.
Le azioni di GitHub (`.github/workflows/prove.yml`) fanno compilazione, prove e una cattura su ciascun sistema.

## Licenza

GPL 3 o successiva (vedi `LICENSE`).
