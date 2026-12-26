# Dodgeburn

Fotoritocco open source in Rust (wgpu, Slint) per Mac, Windows e Linux. Il repository è **pubblico**: niente segreti, dati personali o fotografie di Lorenzo; per le prove solo foto pubbliche con la fonte scritta.

## Progetto
- Skill: secondo la carta (plugin carta-skill) · Stato, consegna e decisioni (R1…): `docs/INTENZIONI.md` nei file del progetto Claude «App DodgeBurn» (`/mnt/project-files/`), non nel repository
- Sessioni: chiudere verso 200k con consegna; dopo un'ora di pausa, sopra 150k sessione nuova
- Stack: Rust, Slint, WGSL · Uso: computer · Avvio: `cargo run -p dodgeburn-app -- <foto o cartella>` · Test: `cargo test --workspace` · Vedere l'app: opzione `--cattura <file.png>`
- Spec: `docs/SPEC-v0.1.md` nei file del progetto · Aspetto: `docs/DESIGN.md` · Log modelli: `docs/log-modelli.md` · Ultimo tagliando: 2026-12-26

## Regole nate dal lavoro
- L'originale non si scrive mai; ogni scrittura va su un file temporaneo e poi si rinomina.
- Il motore non dipende dall'interfaccia: una prova lo controlla.
- Dopo ogni unione di PR parallele si ricompila `main`: un campo nuovo in una struct può romperlo senza conflitti di testo.
- Tempi e gesti si provano sul Mac mini; test automatici nel cloud e in CI. Nel cloud, senza GPU: `mesa-vulkan-drivers` e `DODGEBURN_SOFTWARE=1`.
