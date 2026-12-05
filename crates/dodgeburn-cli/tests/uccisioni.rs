//! F3 (SPEC §3.7): uccidere il processo in 200 momenti casuali durante il salvataggio. Dopo ogni uccisione
//! il file accanto è la versione vecchia o la nuova per intero (mai illeggibile), e non resta nessuna copia
//! «illeggibile» né temporaneo dopo il salvataggio seguente.

use dodgeburn_motore::sidecar::{self, Esito};
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
fn uccisioni_a_caso_durante_il_salvataggio() {
    let cartella = std::env::temp_dir().join(format!("dodgeburn-f3-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cartella);
    std::fs::create_dir_all(&cartella).unwrap();
    let foto = cartella.join("IMG.NEF");

    let mut seme = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
        | 1;
    for giro in 0..200 {
        let mut figlio = Command::new(env!("CARGO_BIN_EXE_dodgeburn"))
            .args(["ricetta", "scrivi", foto.to_str().unwrap(), "1000000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        seme = seme
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        // da subito fino a circa 80 ms: dentro l'avvio e dentro i primi salvataggi
        std::thread::sleep(Duration::from_micros((seme >> 33) % 80_000));
        figlio.kill().unwrap();
        figlio.wait().unwrap();
        match sidecar::apri(&foto).unwrap() {
            Esito::Nuovo | Esito::Letta(_) => {}
            altro => panic!("giro {giro}: dopo l'uccisione il file è {altro:?}"),
        }
    }
    // un salvataggio finito pulisce i temporanei lasciati dalle uccisioni
    sidecar::salva(&foto, &Default::default()).unwrap();
    let rimasti: Vec<_> = std::fs::read_dir(&cartella)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "IMG.NEF.xmp")
        .collect();
    assert!(
        rimasti.is_empty(),
        "restano file oltre all'XMP: {rimasti:?}"
    );
}
